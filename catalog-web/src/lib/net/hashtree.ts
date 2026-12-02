// Read Haps repositories from Hashtree over HTTPS. A package head's payload is an
// immutable Hashtree directory; Haps stores its content-addressed metadata blocks
// at blobs/aa/bb/rest inside it (src/store.rs). Every block is checked against
// its SHA-256 hash, and release events are verified again after decoding.
import { HashTree, fromHex, nhashDecode, objectKeyFromHex, sha256, toHex, type CID, type Store } from '@hashtree/core'
import type { Event } from 'nostr-tools'
import { BLOB_SERVERS } from '../config'
import { parseCid } from '../haps/validate'

const MAX_BLOCK = 2 * 1024 * 1024
const MAX_METADATA = 8 * 1024 * 1024
const CACHE_LIMIT = 2048

const blocks = new Map<string, Promise<Uint8Array | null>>()

function remember(key: string, value: Promise<Uint8Array | null>) {
  if (blocks.size >= CACHE_LIMIT) blocks.delete(blocks.keys().next().value!)
  blocks.set(key, value)
  return value
}

async function fetchBlock(hex: string, servers: string[]): Promise<Uint8Array | null> {
  for (const server of servers) {
    try {
      const response = await fetch(`${server}/${hex}`, { credentials: 'omit', referrerPolicy: 'no-referrer' })
      if (!response.ok) continue
      const length = Number(response.headers.get('content-length') ?? 0)
      if (length > MAX_BLOCK) continue
      const data = new Uint8Array(await response.arrayBuffer())
      if (data.byteLength <= MAX_BLOCK && toHex(await sha256(data)) === hex) return data
    } catch {
      // Try the next server.
    }
  }
  return null
}

function readOnly(get: (hash: Uint8Array) => Promise<Uint8Array | null>): Store {
  return {
    get,
    has: async (hash) => (await get(hash)) !== null,
    put: async () => {
      throw new Error('read-only store')
    },
    delete: async () => false,
  } as Store
}

/** Public Blossom/CDN block store shared by every payload. */
export function cdnStore(servers = BLOB_SERVERS): Store {
  return readOnly((hash) => {
    const hex = toHex(hash)
    const key = `cdn:${hex}`
    const promise = blocks.get(key) ?? remember(key, fetchBlock(hex, servers))
    // Do not keep failures: a later read may succeed once a mirror has the block.
    promise.then((value) => value ?? blocks.delete(key))
    return promise
  })
}

export function toCid(value: string): CID {
  const { hash, key } = parseCid(value)
  return { hash: fromHex(hash), key: key ? objectKeyFromHex(key) : undefined }
}

const repositories = new Map<string, HashTree>()

/** The Haps repository rooted at a package head's immutable payload. */
export function payloadRepository(payload: string, outerStore = cdnStore()): HashTree {
  const existing = repositories.get(payload)
  if (existing) return existing
  if (!payload.startsWith('htree://nhash')) throw new Error('Only immutable Hashtree payloads can be read in the browser')
  const root = nhashDecode(payload.slice('htree://'.length)) as CID
  const outer = new HashTree({ store: outerStore })
  const inner = new HashTree({
    store: readOnly(async (hash) => {
      const hex = toHex(hash)
      const entry = await outer.resolvePath(root, `blobs/${hex.slice(0, 2)}/${hex.slice(2, 4)}/${hex.slice(4)}`)
      if (!entry) return null
      const data = await outer.readFile(entry.cid, { maxBytes: MAX_BLOCK })
      return data && toHex(await sha256(data)) === hex ? data : null
    }),
  })
  repositories.set(payload, inner)
  return inner
}

/** Read one signed Nostr event stored as JSON at a Haps metadata CID. */
export async function readEventAt(payload: string, cid: string): Promise<Event | null> {
  const bytes = await payloadRepository(payload).readFile(toCid(cid), { maxBytes: MAX_METADATA })
  if (!bytes) return null
  return JSON.parse(new TextDecoder().decode(bytes)) as Event
}
