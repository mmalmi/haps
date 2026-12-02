// Read Haps repositories from Hashtree over HTTPS. A package head's payload is an
// immutable Hashtree directory; Haps stores its content-addressed metadata blocks
// at blobs/aa/bb/rest inside it (src/store.rs). Every block is checked against
// its SHA-256 hash, and release events are verified again after decoding.
import { HashTree, fromHex, nhashDecode, objectKeyFromHex, sha256, toHex, type CID, type Store } from '@hashtree/core'
import type { Event } from 'nostr-tools/pure'
import { BLOB_SERVERS } from '../config'
import { parseCid } from '../haps/validate'

const MAX_BLOCK = 4 * 1024 * 1024
const MAX_CACHE_BLOCK = 256 * 1024
const MAX_METADATA = 8 * 1024 * 1024
const CACHE_LIMIT = 2048
const BLOB_CACHE_NAME = 'haps-blobs-v1'

const blocks = new Map<string, Promise<Uint8Array | null>>()
let cachePromise: Promise<Cache | null> | null = null

function openBlobCache(): Promise<Cache | null> {
  if (cachePromise) return cachePromise
  if (typeof caches === 'undefined') return (cachePromise = Promise.resolve(null))
  cachePromise = caches.open(BLOB_CACHE_NAME).catch(() => null)
  return cachePromise
}

function remember(key: string, value: Promise<Uint8Array | null>) {
  if (blocks.size >= CACHE_LIMIT) blocks.delete(blocks.keys().next().value!)
  blocks.set(key, value)
  return value
}

async function readCachedBlock(hex: string): Promise<Uint8Array | null> {
  const cache = await openBlobCache()
  if (!cache) return null
  try {
    const response = await cache.match(`https://haps-blob.invalid/${hex}.bin`)
    if (!response) return null
    const data = new Uint8Array(await response.arrayBuffer())
    if (data.byteLength <= MAX_BLOCK && toHex(await sha256(data)) === hex) return data
    void cache.delete(`https://haps-blob.invalid/${hex}.bin`)
  } catch {
    // Ignore storage read failures.
  }
  return null
}

function writeCachedBlock(hex: string, data: Uint8Array) {
  if (data.byteLength > MAX_CACHE_BLOCK) return
  void openBlobCache().then((cache) => {
    if (!cache) return
    const copy = new Uint8Array(data.byteLength)
    copy.set(data)
    return cache.put(
      `https://haps-blob.invalid/${hex}.bin`,
      new Response(copy, { headers: { 'Content-Type': 'application/octet-stream' } }),
    )
  }).catch(() => {
    // Cache storage is optional.
  })
}

async function fetchBlock(hex: string, servers: string[]): Promise<Uint8Array | null> {
  const cached = await readCachedBlock(hex)
  if (cached) return cached
  for (const server of servers) {
    // `.bin` hits Cloudflare edge cache on cdn.iris.to (cf-cache-status: HIT);
    // fall back to extensionless only if a mirror returns 404 for `.bin`.
    for (const suffix of ['.bin', '']) {
      try {
        const response = await fetch(`${server}/${hex}${suffix}`, {
          credentials: 'omit', referrerPolicy: 'no-referrer', signal: AbortSignal.timeout(10_000),
        })
        if (!response.ok) {
          if (suffix === '.bin' && response.status === 404) continue
          break
        }
        const length = Number(response.headers.get('content-length') ?? 0)
        if (length > MAX_BLOCK || !response.body) {
          await response.body?.cancel()
          break
        }
        const reader = response.body.getReader()
        const chunks: Uint8Array<ArrayBuffer>[] = []
        let received = 0
        while (true) {
          const part = await reader.read()
          if (part.done) break
          received += part.value.byteLength
          if (received > MAX_BLOCK) {
            await reader.cancel()
            break
          }
          chunks.push(part.value)
        }
        if (received > MAX_BLOCK) break
        const data = chunks.length === 1 ? chunks[0] : new Uint8Array(await new Blob(chunks).arrayBuffer())
        if (toHex(await sha256(data)) === hex) {
          writeCachedBlock(hex, data)
          return data
        }
        break
      } catch {
        break
      }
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
    // Share in-flight reads. Release large executable chunks once their readers have them.
    promise.then((value) => {
      if ((!value || value.byteLength > MAX_CACHE_BLOCK) && blocks.get(key) === promise) blocks.delete(key)
    })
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
