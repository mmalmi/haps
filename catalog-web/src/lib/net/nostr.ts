import { createNostrRuntime, type NostrRuntime } from '@hashtree/nostr-pubsub'
import type { Event, Filter } from 'nostr-tools'
import { DEFAULT_STARTING_POINT, RELAYS, ZAPSTORE_RELAY, resolveBlobServers, resolveRelays } from '../config'
import { cdnStore } from './hashtree'

const DEFAULT_SETTLE = { sources: 3, graceMs: 400 }

let runtime: NostrRuntime | null = null
let activeRelays: string[] | null = null

export interface CatalogNostrRuntimeOptions {
  relays?: string[]
  blobServers?: string[]
}

export function createCatalogNostrRuntime({
  relays = resolveRelays(),
  blobServers = resolveBlobServers(),
}: CatalogNostrRuntimeOptions = {}): NostrRuntime {
  return createNostrRuntime({
    relays,
    additionalIndexAuthors: [DEFAULT_STARTING_POINT],
    indexStore: cdnStore(blobServers),
  })
}

export function configureNostrForTests(options?: CatalogNostrRuntimeOptions | null): void {
  runtime?.close()
  runtime = null
  activeRelays = null
  if (options) {
    activeRelays = [...(options.relays ?? resolveRelays())]
    runtime = createCatalogNostrRuntime({
      relays: activeRelays,
      blobServers: options.blobServers ?? resolveBlobServers(),
    })
  }
}

function configuredRelays(): string[] {
  return activeRelays ?? RELAYS
}

function nostr(): NostrRuntime {
  return runtime ??= createCatalogNostrRuntime({
    relays: configuredRelays(),
  })
}

export interface LookupOptions {
  /** Stop waiting for sources that have not finished by then. */
  timeoutMs?: number
  /** Receive events as they arrive, before every source has finished. */
  onEvent?: (event: Event) => void
  signal?: AbortSignal
  /** Override early-settle thresholds for this lookup. */
  settle?: { sources?: number; graceMs?: number; ids?: boolean }
}

/** Find events matching the filters on every relay and event index. */
export function lookup(filters: Filter[], { timeoutMs = 8000, onEvent, signal, settle = DEFAULT_SETTLE }: LookupOptions = {}) {
  return new Promise<Event[]>((resolve) => {
    const events = new Map<string, Event>()
    if (!filters.length || signal?.aborted) return resolve([])
    let done = false
    let subscription: { close(): void } | null = null
    const finish = () => {
      if (done) return
      done = true
      subscription?.close()
      resolve([...events.values()])
    }
    subscription = nostr().subscribe(
      filters,
      {
        onEvent(event) {
          if (done || events.has(event.id)) return
          events.set(event.id, event as Event)
          onEvent?.(event as Event)
        },
        onEose: finish,
      },
      { deadline: Date.now() + timeoutMs, signal, settle },
    )
    if (done) subscription.close()
    signal?.addEventListener('abort', finish, { once: true })
  })
}

/** Publish a signed Nostr event to our relays (plus optional extra relays like Zapstore). */
export async function publishEvent(event: Event, extraRelays: string[] = []) {
  const baseRelays = configuredRelays()
  const relays = baseRelays.length ? [...new Set([...baseRelays, ...extraRelays])] : []
  if (!relays.length) {
    throw new Error('No Nostr relays are configured.')
  }
  const result = await nostr().publish(event, { relays, requireAck: true })
  if (!result.remoteAccepted) {
    const reason = result.sources.find((s) => s.error)?.error
    throw new Error(reason ? `No relay accepted the event: ${reason}` : 'No relay accepted the event. Try again in a moment.')
  }
  return result
}

/** Read Android catalog records across both Zapstore's relay and Iris public relays via nostr-pubsub. */
export async function readZapstore(filter: Filter, signal?: AbortSignal) {
  const publicFilter: Filter = { ...filter }
  if ('search' in publicFilter) {
    delete publicFilter.search
    publicFilter.limit = Math.max(publicFilter.limit ?? 64, 64)
  }
  const baseRelays = configuredRelays()
  if (!baseRelays.length) {
    return await lookup([publicFilter], { timeoutMs: 6000, signal })
  }
  const [zapResult, publicResult] = await Promise.allSettled([
    nostr().queryTransientRelay(ZAPSTORE_RELAY, [filter], {
      limit: filter.limit ?? 64,
      deadline: Date.now() + 8000,
      signal,
    }),
    lookup([publicFilter], { timeoutMs: 6000, signal }),
  ])
  const events = new Map<string, Event>()
  let anyComplete = false
  if (zapResult.status === 'fulfilled') {
    if (zapResult.value.complete || zapResult.value.events.length > 0) anyComplete = true
    for (const event of zapResult.value.events as Event[]) events.set(event.id, event)
  }
  if (publicResult.status === 'fulfilled') {
    anyComplete = true
    for (const event of publicResult.value) events.set(event.id, event)
  }
  if (!anyComplete && !events.size) throw new Error('Android catalog unavailable')
  return [...events.values()]
}
