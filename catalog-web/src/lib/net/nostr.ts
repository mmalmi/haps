import { createNostrRuntime, type NostrRuntime } from '@hashtree/nostr-pubsub'
import type { Event, Filter } from 'nostr-tools'
import { DEFAULT_STARTING_POINT, RELAYS } from '../config'
import { cdnStore } from './hashtree'

const SETTLE = { sources: RELAYS.length, graceMs: 1200 }

let runtime: NostrRuntime | null = null

function nostr() {
  return runtime ??= createNostrRuntime({
    relays: RELAYS,
    additionalIndexAuthors: [DEFAULT_STARTING_POINT],
    indexStore: cdnStore(),
  })
}

export interface LookupOptions {
  /** Stop waiting for sources that have not finished by then. */
  timeoutMs?: number
  /** Receive events as they arrive, before every source has finished. */
  onEvent?: (event: Event) => void
  signal?: AbortSignal
}

/** Find events matching the filters on every relay and event index. */
export function lookup(filters: Filter[], { timeoutMs = 8000, onEvent, signal }: LookupOptions = {}) {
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
      { deadline: Date.now() + timeoutMs, signal, settle: SETTLE },
    )
    if (done) subscription.close()
    signal?.addEventListener('abort', finish, { once: true })
  })
}

/** A catalog query stays on the relay which applies Zapstore's admission policy. */
export async function readZapstore(filter: Filter, signal?: AbortSignal) {
  const result = await nostr().queryTransientRelay('wss://relay.zapstore.dev', [filter], {
    limit: filter.limit ?? 64,
    deadline: Date.now() + 8000,
    signal,
  })
  if (!result.complete && !result.events.length) throw new Error('Zapstore catalog unavailable')
  return result.events as Event[]
}
