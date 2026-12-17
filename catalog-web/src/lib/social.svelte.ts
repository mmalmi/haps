// Social context for publishers, signers, auditors, and commenters.
// Backed by a dedicated Web Worker running the verified 25k-user public social graph
// (with IndexedDB persistence, background signed-snapshot bootstrap, and NIP-77 catch-up)
// combined with live verified Nostr kind-3 / kind-10000 events.
import { SvelteMap } from 'svelte/reactivity'
import type { Event } from 'nostr-tools/pure'
import { verifySigned } from './haps/model'
import { lookup } from './net/nostr'
import {
  emptyRelationship,
  isAuthorVisible as isAuthorVisibleModel,
  snapshotRoot,
  type ConnectionKind,
  type ConnectionsResult,
  type Relationship,
} from './social-graph-model'
import type { GraphWorkerReply, GraphWorkerRequest } from './social-graph-worker'

export {
  MAX_VISIBLE_FOLLOW_DISTANCE,
  OVERMUTE_THRESHOLD,
  isAuthorVisible,
  snapshotRoot,
  type ConnectionKind,
  type ConnectionsResult,
  type Relationship,
} from './social-graph-model'

const HEX_PUBKEY = /^[0-9a-f]{64}$/
const BATCH = 200
const MAX_WATCHED_SUBJECTS = 4096

function validGraphEvent(event: Event): boolean {
  if ((event.kind !== 3 && event.kind !== 10000) || event.created_at > Date.now() / 1000 + 300) return false
  if (event.tags.length > 20_000) return false
  try {
    verifySigned(event)
    return true
  } catch {
    return false
  }
}

function newestEvents(events: Event[]): Event[] {
  const latest = new Map<string, Event>()
  for (const event of events) {
    const key = `${event.pubkey}:${event.kind}`
    const old = latest.get(key)
    if (!old || event.created_at > old.created_at || (event.created_at === old.created_at && event.id < old.id)) {
      latest.set(key, event)
    }
  }
  return [...latest.values()]
}

class Social {
  /** Signed-in visitor, or null for an anonymous visitor. */
  viewer = $state<string | null>(null)
  status = $state<'idle' | 'loading' | 'ready' | 'unavailable'>('idle')
  /** Bumped whenever the graph updates so derived views recompute. */
  version = $state(0)
  /** Active root of the graph (viewer when signed in with follows, else public snapshotRoot). */
  effectiveRoot = $state<string>(snapshotRoot)
  /** True when projecting from the public social graph rather than a signed-in personal follow graph. */
  isPublicGraph = $state(true)
  following = $state<Set<string>>(new Set())

  private worker: Worker | undefined
  private relationships = new SvelteMap<string, Relationship>()
  private watchedSubjects = new Set<string>()
  private pendingSubjects = new Set<string>()
  private subjectTimer: ReturnType<typeof setTimeout> | undefined
  private observedProfiles = new Set<string>()
  private observedViewerFollowsFor = new Set<string>()
  private observedReverseFollowers = new Set<string>()
  private focusedProfiles = new Set<string>()
  private nextRequestId = 1
  private pendingConnections = new Map<number, (result: ConnectionsResult) => void>()
  private generation = 0
  private visibilityBound = false

  get root() {
    return this.effectiveRoot
  }

  get isDefaultRoot() {
    return this.isPublicGraph
  }

  private ensureWorker(): Worker | undefined {
    if (this.worker || this.status === 'unavailable' || typeof Worker === 'undefined') return this.worker
    try {
      const worker = new Worker(new URL('./social-graph-worker.ts', import.meta.url), { type: 'module' })
      worker.onerror = () => this.markUnavailable()
      worker.onmessage = ({ data }: MessageEvent<GraphWorkerReply>) => this.handleWorkerMessage(data)
      this.worker = worker
      if (!this.visibilityBound && typeof document !== 'undefined') {
        this.visibilityBound = true
        document.addEventListener('visibilitychange', () => {
          this.post({ type: 'syncActive', active: !document.hidden })
        })
      }
      return worker
    } catch {
      this.markUnavailable()
      return undefined
    }
  }

  private markUnavailable() {
    this.worker?.terminate()
    this.worker = undefined
    this.status = 'unavailable'
    for (const [id, resolve] of this.pendingConnections) {
      this.pendingConnections.delete(id)
      resolve({ subject: '', kind: 'followers', pubkeys: [], total: 0, known: false })
    }
    this.version++
  }

  private post(message: GraphWorkerRequest) {
    this.ensureWorker()?.postMessage(message)
  }

  private handleWorkerMessage(message: GraphWorkerReply) {
    if (message.type === 'error') {
      this.markUnavailable()
      return
    }
    if (message.type === 'connections') {
      const resolve = this.pendingConnections.get(message.requestId)
      if (resolve) {
        this.pendingConnections.delete(message.requestId)
        resolve(message.result)
      }
      return
    }
    if (message.type === 'snapshot') {
      this.effectiveRoot = message.effectiveRoot
      this.isPublicGraph = message.publicGraph
      this.following = new Set(message.following)
      for (const [subject, rel] of Object.entries(message.relationships)) {
        this.relationships.set(subject, rel)
      }
      const wasReady = this.status === 'ready'
      this.status = 'ready'
      this.version++
      if (!wasReady && this.pendingSubjects.size > 0) {
        this.flushSubjects()
      }
      for (const subject of this.focusedProfiles) {
        this.maybeEnrichFocused(subject)
      }
    }
  }

  /** Eagerly start loading the bundled social graph snapshot on app startup. */
  warm() {
    if (this.status !== 'idle') return
    this.status = 'loading'
    this.post({ type: 'warm', viewer: this.viewer })
  }

  /** Set by the active profile (accounts.svelte.ts); null for anonymous visitors. */
  setViewer(pubkey: string | null) {
    const normalized = pubkey && HEX_PUBKEY.test(pubkey) ? pubkey : null
    if (this.viewer === normalized && this.status !== 'idle') return
    this.generation++
    this.viewer = normalized
    this.observedViewerFollowsFor.clear()
    this.relationships.clear()
    if (this.status === 'idle') this.status = 'loading'
    this.version++
    this.post({ type: 'setViewer', viewer: normalized, subjects: [...this.watchedSubjects] })
    if (normalized) {
      void this.loadViewerLists(normalized, this.generation)
    }
  }

  private async loadViewerLists(viewer: string, generation: number) {
    const events = await lookup([{ kinds: [3, 10000], authors: [viewer] }], {
      timeoutMs: 5000,
      settle: { sources: 3, graceMs: 350 },
    })
    if (generation !== this.generation) return
    const verified = newestEvents(events.filter(validGraphEvent))
    if (verified.length) {
      this.post({ type: 'events', events: verified, subjects: [...this.watchedSubjects] })
    }
  }

  /** Register pubkeys whose social relationships should be projected from the worker graph. */
  async loadSubjects(subjects: Iterable<string>) {
    let added = false
    for (const key of subjects) {
      if (!HEX_PUBKEY.test(key)) continue
      if (this.watchedSubjects.has(key) && this.relationships.has(key)) continue
      if (!this.watchedSubjects.has(key)) {
        if (this.watchedSubjects.size >= MAX_WATCHED_SUBJECTS) {
          const oldest = this.watchedSubjects.values().next().value
          if (oldest) {
            this.watchedSubjects.delete(oldest)
            this.relationships.delete(oldest)
          }
        }
        this.watchedSubjects.add(key)
      }
      this.pendingSubjects.add(key)
      added = true
    }
    if (!added || this.subjectTimer !== undefined) return
    this.subjectTimer = setTimeout(() => {
      this.subjectTimer = undefined
      this.flushSubjects()
    }, 20)
  }

  private flushSubjects() {
    const wanted = [...this.pendingSubjects]
    this.pendingSubjects.clear()
    if (!wanted.length) return
    if (this.status === 'idle') this.status = 'loading'
    this.post({ type: 'query', subjects: wanted })
  }

  /**
   * Enrich a focused profile (Publisher, Package, Release, or PeopleModal):
   * - Fetches the profile's own latest kind-3 (Following count & Follows you)
   * - For signed-in viewers with follows, checks live kind-3/10000 of viewer's follows mentioning subject
   * - If the profile has 0 known followers in the graph, runs a verified 2-step relay check
   */
  async observeProfile(subject: string) {
    if (!HEX_PUBKEY.test(subject)) return
    const generation = this.generation
    this.focusedProfiles.add(subject)
    if (this.focusedProfiles.size > 32) {
      const oldest = this.focusedProfiles.values().next().value
      if (oldest) this.focusedProfiles.delete(oldest)
    }
    void this.loadSubjects([subject])

    if (!this.observedProfiles.has(subject)) {
      this.observedProfiles.add(subject)
      void lookup([{ kinds: [3], authors: [subject], limit: 1 }], {
        timeoutMs: 5000,
        settle: { sources: 3, graceMs: 350 },
      }).then((events) => {
        if (generation !== this.generation) return
        const verified = newestEvents(events.filter(validGraphEvent))
        if (verified.length) {
          this.post({ type: 'events', events: verified, subjects: [subject] })
        }
      })
    }

    this.maybeEnrichFocused(subject)
  }

  private maybeEnrichFocused(subject: string) {
    if (this.status !== 'ready') return
    const generation = this.generation

    if (this.viewer && !this.isPublicGraph && this.following.size > 0 && !this.observedViewerFollowsFor.has(subject)) {
      this.observedViewerFollowsFor.add(subject)
      const follows = [...this.following].filter((k) => k !== this.viewer)
      const filters = []
      for (let i = 0; i < follows.length; i += BATCH) {
        filters.push({ kinds: [3, 10000], authors: follows.slice(i, i + BATCH), '#p': [subject] })
      }
      if (filters.length) {
        void lookup(filters, { timeoutMs: 6000, settle: { sources: 3, graceMs: 350 } }).then((events) => {
          if (generation !== this.generation) return
          const verified = newestEvents(events.filter(validGraphEvent))
          if (verified.length) {
            this.post({ type: 'events', events: verified, subjects: [subject] })
          }
        })
      }
    }

    // For brand-new profiles with 0 followers in the bundled graph, verify candidate followers via relays.
    if (!this.observedReverseFollowers.has(subject)) {
      const existing = this.relationships.get(subject)
      if (existing && (existing.followersCount ?? 0) === 0) {
        this.observedReverseFollowers.add(subject)
        void this.verifyRelayFollowers(subject, generation)
      }
    }
  }

  private async verifyRelayFollowers(subject: string, generation: number) {
    const candidates = await lookup([{ kinds: [3], '#p': [subject], limit: 30 }], {
      timeoutMs: 5000,
      settle: { sources: 2, graceMs: 350 },
    })
    if (generation !== this.generation) return
    const authors = [...new Set(candidates.filter(validGraphEvent).map((e) => e.pubkey).filter((k) => k !== subject))].slice(0, 30)
    if (!authors.length) return
    // Verify each candidate's latest untagged kind-3 so unfollowed stale events are never admitted.
    const latest = await lookup([{ kinds: [3], authors }], {
      timeoutMs: 5000,
      settle: { sources: 2, graceMs: 350 },
    })
    if (generation !== this.generation) return
    const verified = newestEvents(latest.filter(validGraphEvent))
    if (verified.length) {
      this.post({ type: 'events', events: verified, subjects: [subject] })
    }
  }

  /** Fetch the full sorted known followers or following list from the worker. */
  loadConnections(subject: string, kind: ConnectionKind): Promise<ConnectionsResult> {
    if (!HEX_PUBKEY.test(subject) || !this.ensureWorker()) {
      return Promise.resolve({ subject, kind, pubkeys: [], total: 0, known: false })
    }
    const requestId = this.nextRequestId++
    return new Promise((resolve) => {
      this.pendingConnections.set(requestId, resolve)
      this.post({ type: 'connections', requestId, subject, kind })
    })
  }

  relationship(subject: string): Relationship {
    void this.version
    return this.relationships.get(subject) ?? emptyRelationship(subject, this.viewer, this.isPublicGraph)
  }

  hasRelationship(subject: string): boolean {
    void this.version
    return this.relationships.has(subject)
  }

  isAuthorVisible(subject: string, isOfficial = false): boolean {
    void this.version
    if (!HEX_PUBKEY.test(subject)) return false
    if (this.viewer !== null && subject === this.viewer) return true
    if (this.status !== 'ready') return isOfficial
    const rel = this.relationships.get(subject)
    if (!rel) return isOfficial
    return isAuthorVisibleModel(rel, isOfficial)
  }
}

export const social = new Social()
