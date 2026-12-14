import { nhashEncode, sha256 } from '@hashtree/core'
import { finalizeEvent, generateSecretKey } from 'nostr-tools/pure'
import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  DEFAULT_BLOB_SERVERS,
  DEFAULT_RELAYS,
  ZAPSTORE_RELAY,
  resolveBlobServers,
  resolveRelays,
} from '../src/lib/config'
import { cdnStore, readRootFile } from '../src/lib/net/hashtree'
import {
  configureNostrForTests,
  createCatalogNostrRuntime,
  lookup,
  publishEvent,
  readZapstore,
} from '../src/lib/net/nostr'

afterEach(() => {
  configureNostrForTests(null)
  vi.unstubAllGlobals()
})

describe('network config and empty relay/blossom handling', () => {
  it('preserves defaults when env vars are unset and honors explicit empty values', () => {
    expect(resolveRelays({})).toEqual([...DEFAULT_RELAYS])
    expect(resolveBlobServers({})).toEqual([...DEFAULT_BLOB_SERVERS])

    expect(resolveRelays({ VITE_NOSTR_RELAYS: '' })).toEqual([])
    expect(resolveRelays({ VITE_NOSTR_RELAYS: ' ,  , ' })).toEqual([])
    expect(resolveBlobServers({ VITE_BLOSSOM_SERVERS: '' })).toEqual([])
    expect(resolveBlobServers({ VITE_BLOSSOM_SERVERS: ' , ' })).toEqual([])
  })

  it('normalizes custom relay and blossom server lists and filters invalid schemes', () => {
    expect(
      resolveRelays({
        VITE_NOSTR_RELAYS: ' wss://relay.one , ws://127.0.0.1:7777, https://not-a-relay.example , wss://relay.one ',
      }),
    ).toEqual(['wss://relay.one', 'ws://127.0.0.1:7777'])

    expect(
      resolveBlobServers({
        VITE_BLOSSOM_SERVERS: ' https://cdn.example/// , http://127.0.0.1:8080/ , wss://bad.example , https://cdn.example ',
      }),
    ).toEqual(['https://cdn.example', 'http://127.0.0.1:8080'])
  })

  it('avoids network fetches when blossom servers are explicitly empty', async () => {
    const fetchSpy = vi.fn(() => {
      throw new Error('fetch should not be called with empty blossom servers')
    })
    vi.stubGlobal('fetch', fetchSpy)

    const hash = await sha256(Uint8Array.of(1, 2, 3, 4))
    expect(await cdnStore([]).get(hash)).toBeNull()

    const payload = `htree://${nhashEncode(hash)}`
    await expect(readRootFile(payload, 'catalog.json', undefined, [])).rejects.toThrow('Payload block unavailable')
    expect(fetchSpy).not.toHaveBeenCalled()
  })

  it('runs the upgraded nostr-pubsub runtime cleanly with zero relays and zero blossom servers', async () => {
    const fetchSpy = vi.fn(() => {
      throw new Error('unexpected HTTP fetch in relay/blossom-free mode')
    })
    const wsSpy = vi.fn(() => {
      throw new Error('unexpected WebSocket connection in relay-free mode')
    })
    vi.stubGlobal('fetch', fetchSpy)
    vi.stubGlobal('WebSocket', wsSpy)

    const directRuntime = createCatalogNostrRuntime({ relays: [], blobServers: [] })
    try {
      expect(directRuntime.getRelayStats()).toEqual([])
    } finally {
      directRuntime.close()
    }

    configureNostrForTests({ relays: [], blobServers: [] })

    const started = Date.now()
    const lookedUp = await lookup([{ kinds: [32267], limit: 10 }], { timeoutMs: 2000 })
    expect(lookedUp).toEqual([])
    expect(Date.now() - started).toBeLessThan(1500)

    const zapstore = await readZapstore({ kinds: [32267], limit: 10 })
    expect(zapstore).toEqual([])

    const signed = finalizeEvent(
      { kind: 1, created_at: Math.floor(Date.now() / 1000), tags: [], content: 'hello' },
      generateSecretKey(),
    )
    await expect(publishEvent(signed, [ZAPSTORE_RELAY])).rejects.toThrow('No Nostr relays are configured.')

    expect(fetchSpy).not.toHaveBeenCalled()
    expect(wsSpy).not.toHaveBeenCalled()
  })
})
