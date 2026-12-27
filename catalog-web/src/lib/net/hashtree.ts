// Read Haps repositories from Hashtree over HTTPS. A package head's payload is an
// immutable Hashtree directory; Haps stores its content-addressed metadata blocks
// at blobs/aa/bb/rest inside it (src/store.rs). Every block is checked against
// its SHA-256 hash, and release events are verified again after decoding.
import { HashTree, decryptObject, fromHex, nhashDecode, objectKeyFromHex, sha256, toHex, type CID, type Store } from '@hashtree/core'
import type { Event } from 'nostr-tools/pure'
import { BLOB_SERVERS } from '../config'
import { parseCid } from '../haps/validate'

const MAX_BLOCK = 4 * 1024 * 1024
const MAX_CACHE_BLOCK = 256 * 1024
const MAX_METADATA = 8 * 1024 * 1024
const CACHE_LIMIT = 2048
const BLOB_CACHE_NAME = 'haps-blobs-v1'

type BlockCache = Map<string, Promise<Uint8Array | null>>
const blocks: BlockCache = new Map()
let cachePromise: Promise<Cache | null> | null = null

function openBlobCache(): Promise<Cache | null> {
  if (cachePromise) return cachePromise
  if (typeof caches === 'undefined') return (cachePromise = Promise.resolve(null))
  cachePromise = caches.open(BLOB_CACHE_NAME).catch(() => null)
  return cachePromise
}

function remember(cache: BlockCache, key: string, value: Promise<Uint8Array | null>) {
  if (cache.size >= CACHE_LIMIT) cache.delete(cache.keys().next().value!)
  cache.set(key, value)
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

const BLOCK_IDLE_MS = 15_000
const BLOCK_LIMIT_MS = 120_000

async function fetchBlock(hex: string, servers: readonly string[], signal?: AbortSignal): Promise<Uint8Array | null> {
  const cached = await readCachedBlock(hex)
  if (signal?.aborted) return null
  if (cached) return cached
  if (!servers.length) return null
  for (const server of servers) {
    // `.bin` hits Cloudflare edge cache on cdn.iris.to (cf-cache-status: HIT);
    // fall back to extensionless only if a mirror returns 404 for `.bin`.
    for (const suffix of ['.bin', '']) {
      if (signal?.aborted) return null
      const request = new AbortController()
      const abort = () => request.abort()
      let idle = setTimeout(abort, BLOCK_IDLE_MS)
      const limit = setTimeout(abort, BLOCK_LIMIT_MS)
      signal?.addEventListener('abort', abort, { once: true })
      try {
        const response = await fetch(`${server}/${hex}${suffix}`, {
          credentials: 'omit', referrerPolicy: 'no-referrer', signal: request.signal,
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
          clearTimeout(idle)
          idle = setTimeout(abort, BLOCK_IDLE_MS)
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
      } finally {
        clearTimeout(idle)
        clearTimeout(limit)
        signal?.removeEventListener('abort', abort)
        abort()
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
export function cdnStore(servers: readonly string[] = BLOB_SERVERS, signal?: AbortSignal): Store {
  // Cancelling a download must never interrupt another download or the catalog.
  const cache: BlockCache = signal ? new Map() : blocks
  return readOnly((hash) => {
    if (signal?.aborted) return Promise.resolve(null)
    const hex = toHex(hash)
    const key = `cdn:${hex}`
    const promise = cache.get(key) ?? remember(cache, key, fetchBlock(hex, servers, signal))
    // Share in-flight reads. Release large executable chunks once their readers have them.
    promise.then((value) => {
      if ((!value || value.byteLength > MAX_CACHE_BLOCK) && cache.get(key) === promise) cache.delete(key)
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
export function payloadRepository(
  payload: string,
  signal?: AbortSignal,
  servers: readonly string[] = BLOB_SERVERS,
): HashTree {
  const useDefaultCache = !signal && servers === BLOB_SERVERS
  const existing = useDefaultCache && repositories.get(payload)
  if (existing) return existing
  if (!payload.startsWith('htree://nhash')) throw new Error('Only immutable Hashtree payloads can be read in the browser')
  const root = nhashDecode(payload.slice('htree://'.length)) as CID
  const cdn = cdnStore(servers, signal)
  const outer = new HashTree({ store: readOnly(async hash => {
    // The CDN has already exhausted its mirrors. Directory traversal normally
    // waits for a new P2P block indefinitely when a store returns null.
    const bytes = await cdn.get(hash)
    if (!bytes) throw new Error('Payload block unavailable')
    return bytes
  }) })
  const inner = new HashTree({
    store: readOnly(async (hash) => {
      const hex = toHex(hash)
      try {
        // Native public catalogs store raw SHA-256 blocks directly on Blossom/CDN
        // without an outer CHK wrapper, avoiding multi-hop blobs/ path traversal.
        if (!root.key) {
          const direct = await cdn.get(hash)
          if (direct && direct.byteLength <= MAX_BLOCK) return direct
        }
        const entry = await outer.resolvePath(root, `blobs/${hex.slice(0, 2)}/${hex.slice(2, 4)}/${hex.slice(4)}`, signal)
        if (!entry) return null
        // Public multi-chunk payloads store plaintext TreeNode blocks inside
        // `blobs/aa/bb/rest` (which may itself be CHK-encrypted or compressed in
        // the outer catalog). Reading via `outer.readFile` would parse that inner
        // TreeNode as an outer chunk tree instead of returning the raw block.
        // Decrypt and hash-check the resolved single block directly first, and
        // fall back to `outer.readFile` only when the outer catalog itself
        // chunked the block (e.g. a >2 MiB ciphertext block).
        const raw = await cdn.get(entry.cid.hash)
        if (raw) {
          const block = entry.cid.key
            ? await decryptObject(raw, entry.cid.key, { maxSize: MAX_BLOCK })
            : raw
          if (block.byteLength <= MAX_BLOCK && toHex(await sha256(block)) === hex) return block
        }
        const data = await outer.readFile(entry.cid, { maxBytes: MAX_BLOCK })
        return data && toHex(await sha256(data)) === hex ? data : null
      } catch {
        // A prefetched but unused chunk may finish after cancellation.
        // Report unavailable bytes through Store's normal missing-block result.
        return null
      }
    }),
  })
  if (useDefaultCache) repositories.set(payload, inner)
  return inner
}

/** Read one signed Nostr event stored as JSON at a Haps metadata CID. */
export async function readEventAt(payload: string, cid: string): Promise<Event | null> {
  const bytes = await payloadRepository(payload).readFile(toCid(cid), { maxBytes: MAX_METADATA })
  if (!bytes) return null
  return JSON.parse(new TextDecoder().decode(bytes)) as Event
}

/** Read a bounded file at the root of an immutable Hashtree payload directory (e.g. `catalog.json`). */
export async function readRootFile(
  payload: string,
  path: string,
  signal?: AbortSignal,
  servers: readonly string[] = BLOB_SERVERS,
): Promise<Uint8Array | null> {
  if (!payload.startsWith('htree://nhash')) {
    throw new Error('Only immutable Hashtree payloads can be read in the browser')
  }
  const root = nhashDecode(payload.slice('htree://'.length)) as CID
  const cdn = cdnStore(servers, signal)
  const outer = new HashTree({
    store: readOnly(async (hash) => {
      const bytes = await cdn.get(hash)
      if (!bytes) throw new Error('Payload block unavailable')
      return bytes
    }),
  })
  const entry = await outer.resolvePath(root, path, signal)
  if (!entry) return null
  return await outer.readFile(entry.cid, { maxBytes: MAX_METADATA })
}

/** Read a JSON object stored at a Haps metadata CID inside an immutable payload repository. */
export async function readJsonAt(payload: string, cid: string, signal?: AbortSignal): Promise<unknown | null> {
  const bytes = await payloadRepository(payload, signal).readFile(toCid(cid), { maxBytes: MAX_METADATA })
  if (!bytes) return null
  return JSON.parse(new TextDecoder().decode(bytes))
}
