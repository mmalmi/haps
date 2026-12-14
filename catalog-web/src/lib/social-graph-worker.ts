// Dedicated module worker for the 25k-user public social graph, IndexedDB cache,
// background signed-snapshot bootstrap, and NIP-77 relay catch-up.
// Adapted from nostreddit's graph-worker.ts.
import { SocialGraph } from 'nostr-social-graph'
import { loadGraphBootstrap, startGraphSync } from 'nostr-social-graph/publicGraphSync'
import type { Event as NostrEvent } from 'nostr-tools/pure'
import { RELAYS } from './config'
import {
  computeConnections,
  computeRelationship,
  discoveryGraphMinimum,
  discoveryRoot,
  snapshotHash,
  snapshotRoot,
  snapshotUsers,
  type ConnectionKind,
  type ConnectionsResult,
  type Relationship,
} from './social-graph-model'
import { boundedGraphResponse, readGraph, saveGraph } from './social-graph-storage'

export type GraphWorkerRequest =
  | { type: 'warm'; viewer: string | null }
  | { type: 'setViewer'; viewer: string | null; subjects: string[] }
  | { type: 'query'; subjects: string[] }
  | { type: 'events'; events: NostrEvent[]; subjects: string[] }
  | { type: 'connections'; requestId: number; subject: string; kind: ConnectionKind }
  | { type: 'syncActive'; active: boolean }

export type GraphWorkerReply =
  | {
      type: 'snapshot'
      effectiveRoot: string
      publicGraph: boolean
      following: string[]
      relationships: Record<string, Relationship>
    }
  | {
      type: 'connections'
      requestId: number
      result: ConnectionsResult
    }
  | { type: 'error' }

interface WorkerScope {
  onmessage: ((event: MessageEvent<GraphWorkerRequest>) => void) | null
  postMessage: (message: GraphWorkerReply) => void
}

const workerScope = self as unknown as WorkerScope

const SYNC_RELAYS = RELAYS.length ? [...new Set(['wss://graph-relay.iris.to', ...RELAYS])] : []

let authoritative: SocialGraph | undefined
let authoritativeVersion = 0
let loadedVersion = 0
let renderedVersion = -1
let activeViewer: string | null = null
let watchedSubjects = new Set<string>()
let loaded: Promise<void> | undefined
let processing = Promise.resolve()

let stopSync: (() => void) | undefined
let syncActive = true
let bootstrapAbort: AbortController | undefined
let bootstrapUpdates: SocialGraph | undefined
let bootstrapUpdatesVersion = 0
let persistedGraph: Uint8Array | undefined
let canPersist = true
let persistable = false
let saveTimer: ReturnType<typeof setTimeout> | undefined
let saving = Promise.resolve()

function rememberUpdates(events: readonly NostrEvent[]) {
  if (events.length && bootstrapUpdates?.handleEvent([...events], true)) {
    bootstrapUpdatesVersion++
  }
}

function persistChange() {
  authoritativeVersion++
  clearTimeout(saveTimer)
  saveTimer = setTimeout(() => {
    saving = saving
      .then(async () => {
        if (!authoritative || !canPersist || !persistable) return
        const version = authoritativeVersion
        const bytes = await authoritative.toBinary()
        if (version !== authoritativeVersion) return
        if (await saveGraph(bytes, persistedGraph)) persistedGraph = bytes
        else canPersist = false
      })
      .catch(() => {})
  }, 1500)
}

function startSync() {
  stopSync?.()
  stopSync = undefined
  if (!syncActive || !authoritative || !SYNC_RELAYS.length) return
  stopSync = startGraphSync({
    getGraph: () => authoritative!,
    relays: SYNC_RELAYS,
    maxAuthors: 500,
    maxBytes: 2 * 1024 * 1024,
    onEvent: (event) => {
      rememberUpdates([event as NostrEvent])
      persistable = true
      authoritativeVersion++
    },
    onChange: () => {
      persistChange()
      queueTask(() => emitSnapshot([...watchedSubjects]))
    },
    onError: () => {
      // Relay catch-up is optional; bundled/local graph remains available.
    },
  })
}

async function load(): Promise<void> {
  const local = await readGraph().catch(() => {
    canPersist = false
    return undefined
  })
  persistedGraph = local
  if (local) {
    try {
      authoritative = await SocialGraph.fromBinary(snapshotRoot, local)
      if (authoritative.size().users > 0) {
        persistable = true
      } else {
        authoritative = undefined
      }
    } catch {
      canPersist = false
    }
  }

  const shouldRefreshBootstrap = local === undefined && canPersist
  if (!authoritative) {
    const response = await fetch(`/socialGraph.bin?v=${snapshotHash.slice(0, 16)}`, { cache: 'force-cache' })
    const bytes = await boundedGraphResponse(response)
    const digest = Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256', bytes)), (n) =>
      n.toString(16).padStart(2, '0'),
    ).join('')
    if (digest !== snapshotHash) throw new Error('Social graph snapshot failed SHA-256 verification')
    authoritative = await SocialGraph.fromBinary(snapshotRoot, bytes)
  }

  if (shouldRefreshBootstrap) bootstrapUpdates = new SocialGraph(snapshotRoot)
  persistChange()
  loadedVersion = authoritativeVersion
  startSync()

  if (shouldRefreshBootstrap) {
    const controller = new AbortController()
    bootstrapAbort = controller
    void loadGraphBootstrap({
      root: snapshotRoot,
      signal: controller.signal,
      minUsers: discoveryGraphMinimum(snapshotUsers),
    })
      .then(async (fresh) => {
        if (controller.signal.aborted) return
        const install = processing.then(async () => {
          if (controller.signal.aborted) return
          stopSync?.()
          stopSync = undefined
          try {
            let replacement: SocialGraph
            let revision: number
            do {
              revision = bootstrapUpdatesVersion
              replacement = await SocialGraph.fromBinary(snapshotRoot, await bootstrapUpdates!.toBinary())
              await replacement.merge(fresh)
            } while (revision !== bootstrapUpdatesVersion)
            if (controller.signal.aborted) return
            authoritative = replacement
            persistable = true
            persistChange()
            await emitSnapshot([...watchedSubjects])
          } finally {
            startSync()
          }
        })
        processing = install.catch(() => {})
        await install
      })
      .catch(() => {
        // Bundled verified snapshot remains active if network bootstrap fails.
      })
      .finally(() => {
        if (bootstrapAbort === controller) {
          bootstrapAbort = undefined
          bootstrapUpdates = undefined
        }
      })
  }
}

async function ensureReady(events: readonly NostrEvent[] = []): Promise<{ graph: SocialGraph; effectiveRoot: string }> {
  await (loaded ??= load())
  const graph = authoritative!
  let changed = false
  if (events.length) {
    rememberUpdates(events)
    if (graph.handleEvent([...events], true)) {
      persistable = true
      persistChange()
      changed = true
    }
  }
  const effectiveRoot = discoveryRoot(graph, activeViewer)
  if (graph.getRoot() !== effectiveRoot) {
    await graph.setRoot(effectiveRoot)
    renderedVersion = authoritativeVersion
  } else if (changed || renderedVersion !== authoritativeVersion) {
    if (changed || renderedVersion >= 0 || authoritativeVersion !== loadedVersion) {
      await graph.recalculateFollowDistances(5000, 100000, () => {})
    }
    renderedVersion = authoritativeVersion
  }
  return { graph, effectiveRoot }
}

async function emitSnapshot(subjects: readonly string[], events: readonly NostrEvent[] = []) {
  try {
    const { graph, effectiveRoot } = await ensureReady(events)
    const { ids } = graph.getInternalData()
    const following = ids.has(effectiveRoot) ? [...graph.getFollowedByUser(effectiveRoot)] : []
    const relationships: Record<string, Relationship> = {}
    for (const subject of subjects) {
      relationships[subject] = computeRelationship(graph, subject, activeViewer, effectiveRoot)
    }
    workerScope.postMessage({
      type: 'snapshot',
      effectiveRoot,
      publicGraph: !activeViewer || effectiveRoot !== activeViewer,
      following,
      relationships,
    })
  } catch {
    workerScope.postMessage({ type: 'error' })
  }
}

function queueTask(fn: () => Promise<void>) {
  processing = processing.then(fn).catch(() => {
    workerScope.postMessage({ type: 'error' })
  })
}

workerScope.onmessage = ({ data }) => {
  if (data.type === 'syncActive') {
    syncActive = data.active
    startSync()
    return
  }
  if (data.type === 'warm') {
    activeViewer = data.viewer
    queueTask(() => emitSnapshot([...watchedSubjects]))
    return
  }
  if (data.type === 'setViewer') {
    activeViewer = data.viewer
    for (const key of data.subjects) watchedSubjects.add(key)
    queueTask(() => emitSnapshot([...watchedSubjects]))
    return
  }
  if (data.type === 'query') {
    const requested: string[] = []
    for (const key of data.subjects) {
      watchedSubjects.add(key)
      requested.push(key)
    }
    queueTask(() => emitSnapshot(requested))
    return
  }
  if (data.type === 'events') {
    for (const key of data.subjects) watchedSubjects.add(key)
    queueTask(() => emitSnapshot([...watchedSubjects], data.events))
    return
  }
  if (data.type === 'connections') {
    const { requestId, subject, kind } = data
    watchedSubjects.add(subject)
    queueTask(async () => {
      const { graph, effectiveRoot } = await ensureReady()
      const result = computeConnections(graph, subject, kind, activeViewer, effectiveRoot)
      workerScope.postMessage({ type: 'connections', requestId, result })
    })
  }
}
