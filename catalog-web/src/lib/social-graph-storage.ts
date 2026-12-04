// One authoritative local social graph in IndexedDB; bundled/network snapshots
// are used only when this store is empty. Adapted from nostreddit's graph-storage.ts.

const DB_NAME = 'haps-catalog-social-graph'
const DB_VERSION = 1
const STORE_NAME = 'snapshots'
const RECORD_KEY = 'current'

function openDb(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const req = indexedDB.open(DB_NAME, DB_VERSION)
    req.onupgradeneeded = () => {
      const db = req.result
      if (!db.objectStoreNames.contains(STORE_NAME)) {
        db.createObjectStore(STORE_NAME)
      }
    }
    req.onsuccess = () => resolve(req.result)
    req.onerror = () => reject(req.error ?? new Error('Failed to open social graph IndexedDB'))
  })
}

function idbValue<T>(req: IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    req.onsuccess = () => resolve(req.result)
    req.onerror = () => reject(req.error ?? new Error('IndexedDB request failed'))
  })
}

function idbDone(tx: IDBTransaction): Promise<void> {
  return new Promise((resolve, reject) => {
    tx.oncomplete = () => resolve()
    tx.onerror = () => reject(tx.error ?? new Error('IndexedDB transaction failed'))
    tx.onabort = () => reject(tx.error ?? new Error('IndexedDB transaction aborted'))
  })
}

export async function readGraph(): Promise<Uint8Array | undefined> {
  if (typeof indexedDB === 'undefined') return undefined
  const db = await openDb()
  try {
    const raw = await idbValue(db.transaction(STORE_NAME).objectStore(STORE_NAME).get(RECORD_KEY))
    if (raw instanceof Uint8Array) return raw
    if (raw instanceof ArrayBuffer) return new Uint8Array(raw)
    return undefined
  } finally {
    db.close()
  }
}

function sameGraph(current: unknown, expected: Uint8Array | undefined): boolean {
  if (expected === undefined) return current === undefined
  const bytes = current instanceof Uint8Array ? current : current instanceof ArrayBuffer ? new Uint8Array(current) : null
  if (!bytes || bytes.length !== expected.length) return false
  for (let i = 0; i < expected.length; i++) {
    if (bytes[i] !== expected[i]) return false
  }
  return true
}

export async function saveGraph(bytes: Uint8Array, expected: Uint8Array | undefined): Promise<boolean> {
  if (typeof indexedDB === 'undefined') return false
  const db = await openDb()
  try {
    const tx = db.transaction(STORE_NAME, 'readwrite')
    const store = tx.objectStore(STORE_NAME)
    let saved = false
    const read = store.get(RECORD_KEY)
    read.onsuccess = () => {
      // Compare and write in one transaction so a delayed bootstrap never overwrites
      // a personal graph another tab persisted in the meantime.
      if (sameGraph(read.result, expected)) {
        store.put(bytes, RECORD_KEY)
        saved = true
      }
    }
    await idbDone(tx)
    return saved
  } finally {
    db.close()
  }
}

export async function boundedGraphResponse(response: Response, limit = 4 * 1024 * 1024): Promise<Uint8Array<ArrayBuffer>> {
  if (!response.ok || !response.body) throw new Error('Social graph snapshot unavailable')
  const reader = response.body.getReader()
  const chunks: Uint8Array[] = []
  let length = 0
  try {
    for (;;) {
      const { value, done } = await reader.read()
      if (done) break
      length += value.length
      if (length > limit) throw new Error('Social graph snapshot exceeds size budget')
      chunks.push(value)
    }
  } catch (error) {
    await reader.cancel().catch(() => {})
    throw error
  } finally {
    reader.releaseLock()
  }
  const result = new Uint8Array(length)
  let offset = 0
  for (const chunk of chunks) {
    result.set(chunk, offset)
    offset += chunk.length
  }
  return result
}
