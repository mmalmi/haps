import { HashTree, LinkType, nhashEncode, sha256, toHex, type DirEntry, type Store } from '@hashtree/core'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { cdnStore, payloadRepository } from '../src/lib/net/hashtree'

function mapStore(map = new Map<string, Uint8Array>()): { store: Store; map: Map<string, Uint8Array> } {
  const store: Store = {
    get: async (hash) => map.get(toHex(hash)) ?? null,
    has: async (hash) => map.has(toHex(hash)),
    put: async (hash, data) => {
      const hex = toHex(hash)
      const existed = map.has(hex)
      map.set(hex, new Uint8Array(data))
      return !existed
    },
    delete: async (hash) => map.delete(toHex(hash)),
  }
  return { store, map }
}

afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('download block transport', () => {
  it('allows sustained delivery past the idle interval and verifies the completed bytes', async () => {
    const bytes = Uint8Array.of(7, 1, 2, 4)
    const hash = await sha256(bytes)
    vi.useFakeTimers()
    vi.stubGlobal('fetch', async (_url: string, init: RequestInit) => new Response(new ReadableStream({
      start(controller) {
        const onAbort = () => controller.error(new Error('Aborted'))
        init.signal?.addEventListener('abort', onAbort)
        bytes.forEach((value, i) => setTimeout(() => {
          controller.enqueue(Uint8Array.of(value))
          if (i === bytes.length - 1) {
            init.signal?.removeEventListener('abort', onAbort)
            controller.close()
          }
        }, (i + 1) * 7_000))
      },
    })))
    const result = cdnStore(['https://fixture.invalid']).get(hash)
    await vi.advanceTimersByTimeAsync(28_000)
    expect(await result).toEqual(bytes)
  })

  it('aborts an idle response', async () => {
    const hash = await sha256(Uint8Array.of(5))
    vi.useFakeTimers()
    const aborted = vi.fn()
    vi.stubGlobal('fetch', (_url: string, init: RequestInit) => new Promise((_resolve, reject) => {
      init.signal?.addEventListener('abort', () => { aborted(); reject(new Error('aborted')) })
    }))
    const result = cdnStore(['https://fixture.invalid']).get(hash)
    await vi.advanceTimersByTimeAsync(16_000)
    expect(await result).toBeNull()
    expect(aborted).toHaveBeenCalledOnce()
  })

  it('canceling one download leaves the catalog and another download of the same block active', async () => {
    const bytes = Uint8Array.of(7, 11)
    const hash = await sha256(bytes)
    const active: { signal: AbortSignal; deliver(): void }[] = []
    vi.stubGlobal('fetch', (_url: string, init: RequestInit) => new Promise<Response>((resolve, reject) => {
      const signal = init.signal!
      signal.addEventListener('abort', () => reject(new Error('aborted')), { once: true })
      active.push({ signal, deliver: () => resolve(new Response(bytes)) })
    }))
    const first = new AbortController(), second = new AbortController()
    const servers = ['https://fixture.invalid']
    const cancelled = cdnStore(servers, first.signal).get(hash)
    const catalog = cdnStore(servers).get(hash)
    const surviving = cdnStore(servers, second.signal).get(hash)
    await vi.waitFor(() => expect(active).toHaveLength(3))
    first.abort()
    expect(await cancelled).toBeNull()
    const others = active.filter(request => !request.signal.aborted)
    expect(others).toHaveLength(2)
    others.forEach(request => request.deliver())
    expect(await catalog).toEqual(bytes)
    expect(await surviving).toEqual(bytes)
  })

  it('reads multi-chunk public files and compressed leaves inside an encrypted outer catalog', async () => {
    // Reproduce a >4 MiB multi-chunk public binary stored under blobs/aa/bb/rest
    // inside a CHK-encrypted, compressed outer catalog (e.g. iris-games-desktop).
    const { store: innerStore, map: innerBlocks } = mapStore()
    const innerTree = new HashTree({ store: innerStore, chunkSize: 2 * 1024 * 1024 })
    const large = new Uint8Array(4 * 1024 * 1024 + 4096)
    // Distinct repeating byte per chunk so every chunk has a unique CID while remaining fast to compress.
    large.fill(0x41, 0, 2 * 1024 * 1024)
    large.fill(0x42, 2 * 1024 * 1024, 4 * 1024 * 1024)
    large.fill(0x43, 4 * 1024 * 1024)
    const { cid: largeCid } = await innerTree.putFile(large, { unencrypted: true })

    const compressible = new TextEncoder().encode('Haps license text line\n'.repeat(5000))
    const { cid: textCid } = await innerTree.putFile(compressible, { unencrypted: true })

    // Pack every inner block into an encrypted, compressed outer catalog under blobs/aa/bb/rest.
    const { store: outerStore, map: outerBlocks } = mapStore()
    const outerTree = new HashTree({ store: outerStore, encryptionMode: 'chk-v1', compress: true })
    const buckets = new Map<string, Map<string, DirEntry[]>>()
    for (const [hex, block] of innerBlocks.entries()) {
      const { cid: storedCid, size } = await outerTree.putFile(block)
      const a = hex.slice(0, 2), b = hex.slice(2, 4), rest = hex.slice(4)
      let sub = buckets.get(a)
      if (!sub) { sub = new Map(); buckets.set(a, sub) }
      let entries = sub.get(b)
      if (!entries) { entries = []; sub.set(b, entries) }
      entries.push({ name: rest, cid: storedCid, size, type: LinkType.Blob })
    }
    const level1: DirEntry[] = []
    for (const [a, sub] of buckets) {
      const level2: DirEntry[] = []
      for (const [b, entries] of sub) {
        const { cid } = await outerTree.putDirectory(entries)
        level2.push({ name: b, cid, size: 0, type: LinkType.Dir })
      }
      const { cid } = await outerTree.putDirectory(level2)
      level1.push({ name: a, cid, size: 0, type: LinkType.Dir })
    }
    const { cid: blobsDir } = await outerTree.putDirectory(level1)
    const { cid: rootCid } = await outerTree.putDirectory([{ name: 'blobs', cid: blobsDir, size: 0, type: LinkType.Dir }])
    const payload = `htree://${nhashEncode(rootCid)}`

    vi.stubGlobal('fetch', async (url: string) => {
      const match = /\/([0-9a-f]{64})(?:\.bin)?$/.exec(url)
      const data = match && outerBlocks.get(match[1])
      return data ? new Response(data as unknown as BodyInit) : new Response('not found', { status: 404 })
    })

    const repo = payloadRepository(payload, undefined, ['https://fixture.invalid'])
    const gotLarge = await repo.readFile(largeCid, { maxBytes: large.byteLength })
    expect(gotLarge).toEqual(large)
    const gotText = await repo.readFile(textCid, { maxBytes: compressible.byteLength })
    expect(gotText).toEqual(compressible)
    expect(toHex(await sha256(gotLarge!))).toBe(toHex(await sha256(large)))
  }, 15_000)
})
