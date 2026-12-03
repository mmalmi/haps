import { HashTree, LinkType, MemoryStore, nhashEncode, toHex, type DirEntry } from '@hashtree/core'
import { finalizeEvent, type Event } from 'nostr-tools/pure'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import mapping from '../../haps-release.json'
import { downloadHapstore, matchHapstoreDownload, resolveHapstoreDownloads } from '../src/lib/hapstore-downloads'
import { lookup } from '../src/lib/net/nostr'

vi.mock('../src/lib/net/nostr', () => ({ lookup: vi.fn() }))
// The production build takes its pin directly from the CLI release mapping.
vi.mock('../../haps-release.json', async importOriginal => {
  const original = await importOriginal<{ default: typeof mapping }>()
  return { default: { ...original.default, publisher: '79be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798' } }
})

const encoder = new TextEncoder()
const key = (n: number) => Uint8Array.from({ length: 32 }, (_, i) => i === 31 ? n : 0)
const android = 'aarch64-linux-android'
const windows = 'x86_64-pc-windows-msvc'
const linux = 'aarch64-unknown-linux-gnu'
const mac = 'aarch64-apple-darwin'
const stamp = 1_765_000_000
let heads: Event[], releases: Event[], blocks: Map<string, Uint8Array>
let salt = 0

beforeEach(() => {
  heads = []
  releases = []
  blocks = new Map()
  vi.mocked(lookup).mockImplementation(async ([filter]) => filter.kinds?.includes(32267) ? heads : releases)
  vi.stubGlobal('fetch', async (url: string) => {
    const hash = url.match(/\/([0-9a-f]{64})(?:\.bin)?$/)?.[1]
    const bytes = hash && blocks.get(hash)
    return bytes ? new Response(bytes as BodyInit) : new Response(null, { status: 404 })
  })
})
afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

interface Fixture {
  target?: string
  version?: string
  path?: string
  extraPath?: string
  content?: Uint8Array
  signedSize?: number
  encrypt?: boolean
  releaseSigner?: number
  relayRelease?: boolean
}

async function makePackage(builds: Fixture[] = [{}], name = 'hapstore', issuer = 1, chunkSize = 1024) {
  const inner = new MemoryStore(), tree = new HashTree({ store: inner, chunkSize })
  const put = async (value: string | Uint8Array, encrypt = false) => {
    const data = typeof value === 'string' ? encoder.encode(value) : value
    const { cid } = await tree.putFile(data, { unencrypted: !encrypt })
    return toHex(cid.hash) + (cid.key ? ':' + toHex(cid.key) : '')
  }
  const records = []
  for (const fixture of builds) {
    const target = fixture.target ?? android
    const version = fixture.version ?? (target === android ? '0.1.0' : '0.1.30')
    const path = fixture.path ?? (target === android ? 'Hapstore.apk' : target.includes('darwin') ? 'Hapstore.dmg' :
      target.includes('windows') ? 'Hapstore.zip' : 'Hapstore.tar.gz')
    const content = fixture.content ?? encoder.encode('official artifact ' + (++salt) + ' ' + path)
    const cid = await put(content, fixture.encrypt)
    const file = { path, cid, size: fixture.signedSize ?? content.length, executable: false }
    const files = [file]
    if (fixture.extraPath) files.push({ ...file, path: fixture.extraPath })
    const manifest = await put(JSON.stringify({ schema: 'haps.files.v1', files }))
    const release = finalizeEvent({
      created_at: stamp, kind: 30078, tags: [['d', 'haps/release/' + [name, version, target].join('/')]],
      content: JSON.stringify({ schema: 'haps.release.v1', package: { name, version, target, description: 'Sample' }, manifest }),
    }, key(fixture.releaseSigner ?? issuer))
    const pointer = { id: release.id, cid: await put(JSON.stringify(release)), target, version }
    records.push({ release, file, content, manifest, pointer })
    if (fixture.relayRelease !== false) releases.push(release)
  }
  // Publish a real two-level Haps payload. The test only replaces the relay
  // and HTTPS transport; the signed events, CID reads and file checks are real.
  const outer = new MemoryStore(), outerTree = new HashTree({ store: outer })
  async function directory(name: string, entries: DirEntry[]): Promise<DirEntry> {
    return { name, ...await outerTree.putDirectory(entries, { unencrypted: true }), type: LinkType.Dir }
  }
  const prefixes = new Map<string, Map<string, DirEntry[]>>()
  for (const hash of inner.keys()) {
    const hex = toHex(hash)
    const first = hex.slice(0, 2), second = hex.slice(2, 4)
    if (!prefixes.has(first)) prefixes.set(first, new Map())
    const sub = prefixes.get(first)!
    if (!sub.has(second)) sub.set(second, [])
    const data = (await inner.get(hash))!
    const entry = await outerTree.putFile(data, { unencrypted: true })
    sub.get(second)!.push({ name: hex.slice(4), ...entry, type: LinkType.Blob })
  }
  const shards: DirEntry[] = []
  for (const [first, sub] of prefixes) {
    const children = await Promise.all([...sub].map(([second, entries]) => directory(second, entries)))
    shards.push(await directory(first, children))
  }
  const root = await directory('', [await directory('blobs', shards)])
  for (const hash of outer.keys()) blocks.set(toHex(hash), (await outer.get(hash))!)
  const head = finalizeEvent({
    kind: 32267, created_at: stamp, tags: [['d', name], ['haps_head', '1'], ['name', 'Hapstore']],
    content: JSON.stringify({ schema: 'haps.package-head.v1', description: 'Sample', card: records[0].manifest,
      payload: 'htree://' + nhashEncode(root.cid), releases: records.map(record => record.pointer) }),
  }, key(issuer))
  heads.push(head)
  return records
}

function interceptSave() {
  const anchor = { download: '', click: vi.fn(), remove: vi.fn() }
  vi.stubGlobal('document', { createElement: () => anchor, body: { appendChild() {} } })
  let blob: Blob | undefined
  vi.spyOn(URL, 'createObjectURL').mockImplementation(value => {
    if (!(value instanceof Blob)) throw new Error('Expected file bytes')
    blob = value
    return 'blob:verified'
  })
  return { anchor, file: () => blob! }
}

describe('official Hapstore downloads', () => {
  it.each([
    [android, 'Hapstore.apk', 'application/vnd.android.package-archive'],
    [mac, 'Hapstore.dmg', 'application/x-apple-diskimage'],
    [linux, 'Hapstore.tar.gz', 'application/gzip'],
    ['x86_64-unknown-linux-gnu', 'Hapstore.tar.gz', 'application/gzip'],
    [windows, 'Hapstore.zip', 'application/zip'],
    [android, 'Iris-App-Store.apk', 'application/vnd.android.package-archive'],
    [mac, 'Iris-App-Store.dmg', 'application/x-apple-diskimage'],
    [linux, 'Iris-App-Store.tar.gz', 'application/gzip'],
    [windows, 'Iris-App-Store.zip', 'application/zip'],
  ])('delivers the exact signed artifact for %s without repackaging', async (target, filename, mimeType) => {
    const [record] = await makePackage([{ target, path: filename, relayRelease: false }])
    const saved = interceptSave()
    const items = await resolveHapstoreDownloads()
    expect(items).toHaveLength(1)
    expect(items[0]).toMatchObject({ filename, target, size: record.content.length })
    await downloadHapstore(items[0])
    expect(saved.anchor.click).toHaveBeenCalledOnce()
    expect(saved.anchor.download).toBe(filename)
    expect(saved.file().type).toBe(mimeType)
    expect(new Uint8Array(await saved.file().arrayBuffer())).toEqual(record.content)
  })

  it('resolves all targets from the same head and requires an exact platform and architecture', async () => {
    await makePackage([{ target: android }, { target: mac }, { target: linux }, { target: windows }])
    const items = await resolveHapstoreDownloads()
    expect(items.map(i => i.target)).toEqual([mac, linux, windows, android])
    expect(matchHapstoreDownload(items, 'Android', 'aarch64')?.target).toBe(android)
    expect(matchHapstoreDownload(items, 'Android')).toBeUndefined()
    expect(matchHapstoreDownload(items, 'Android', 'x86_64')).toBeUndefined()
    expect(matchHapstoreDownload(items, 'Linux', 'x86_64')).toBeUndefined()
  })

  it('keeps verified targets available when another has the wrong artifact', async () => {
    await makePackage([{ target: linux }, { target: windows, path: 'Hapstore.cmd' }, { target: android }])
    expect((await resolveHapstoreDownloads()).map(i => i.target)).toEqual([linux, android])
  })

  it('recovers the authentic release when a relay claims the same ID on altered content', async () => {
    const [{ release }] = await makePackage()
    releases[0] = { ...release, content: release.content.replace('Sample', 'Altered') }
    expect((await resolveHapstoreDownloads()).map(i => i.target)).toEqual([android])
  })

  it('uses the newest stable release for each target while keeping Android at its independent version', async () => {
    await makePackage([{ target: mac }, { target: mac, version: '0.1.31' },
      { target: mac, version: '0.1.32-beta.1' }, { target: android }])
    expect((await resolveHapstoreDownloads()).map(i => i.version)).toEqual(['0.1.31', '0.1.0'])
  })

  it.each([
    { target: windows, version: '0.1.29' },
    { target: windows, version: '0.1.31-beta.1' },
    { target: 'x86_64-linux-android' },
    { target: 'x86_64-apple-darwin' },
  ])('excludes older desktop, prerelease and undeclared coordinates %o', async fixture => {
    await makePackage([fixture])
    expect(await resolveHapstoreDownloads()).toEqual([])
  })

  it.each([
    { releaseSigner: 2 },
    { extraPath: 'another.apk' },
    { target: windows, path: 'Hapstore.dmg' },
    { target: linux, path: 'nested/Hapstore.tar.gz' },
    { target: android, path: 'hapstore.apk' },
    { signedSize: 0 }, { signedSize: 512 * 1024 * 1024 + 1 },
  ])('rejects mixed publishers and wrong or additional artifacts %o', async fixture => {
    await makePackage([fixture])
    await expect(resolveHapstoreDownloads()).rejects.toThrow('could not be verified')
  })

  it('rejects missing heads, an unpinned publisher, the legacy CLI package and altered signed announcements', async () => {
    await expect(resolveHapstoreDownloads()).rejects.toThrow('unavailable')
    await makePackage([{}], 'hapstore', 2)
    await makePackage([{ target: windows }], 'haps')
    await makePackage()
    const head = heads[2]
    heads[2] = { ...head, content: head.content.replace('Sample', 'Altered') }
    await expect(resolveHapstoreDownloads()).rejects.toThrow('unavailable')
  })

  it('never saves corrupt transport bytes or a file with a different size than its manifest', async () => {
    const [record] = await makePackage([{}, { target: windows, signedSize: 610 }])
    const saved = interceptSave()
    const items = await resolveHapstoreDownloads()
    const bytes = blocks.get(record.file.cid)!
    blocks.set(record.file.cid, bytes.map(b => b ^ 0xff))
    for (const item of items) await expect(downloadHapstore(item)).rejects.toThrow()
    expect(saved.anchor.click).not.toHaveBeenCalled()
  })

  it('reports real verified intermediate bytes and cancellation in an encrypted multi-chunk artifact', async () => {
    const content = crypto.getRandomValues(new Uint8Array(12_461))
    await makePackage([{ target: mac, content, encrypt: true }])
    const [item] = await resolveHapstoreDownloads()
    const saved = interceptSave()
    const controller = new AbortController()
    await expect(downloadHapstore(item, {
      signal: controller.signal, onProgress: p => { if (p.doneBytes > 0) controller.abort() },
    })).rejects.toMatchObject({ name: 'AbortError' })
    expect(saved.anchor.click).not.toHaveBeenCalled()
    const bytes: number[] = []
    await downloadHapstore(item, { onProgress: p => { bytes.push(p.doneBytes); expect(p.totalBytes).toBe(content.length) } })
    expect(bytes[0]).toBe(0)
    expect(bytes.at(-1)).toBe(content.length)
    expect(bytes.some(n => n > 0 && n < content.length)).toBe(true)
    expect(bytes).toEqual([...bytes].sort((a, b) => a - b))
    expect(new Uint8Array(await saved.file().arrayBuffer())).toEqual(content)
  })

  it('honors cancellation from the last progress callback before saving', async () => {
    await makePackage()
    const [item] = await resolveHapstoreDownloads()
    const saved = interceptSave(), controller = new AbortController()
    await expect(downloadHapstore(item, {
      signal: controller.signal, onProgress: p => { if (p.doneFiles) controller.abort() },
    })).rejects.toMatchObject({ name: 'AbortError' })
    expect(saved.anchor.click).not.toHaveBeenCalled()
  })

  it('saves a 64 MiB image with its original digest and advances progress for every verified chunk', async () => {
    const bytes = new Uint8Array(64 * 1024 * 1024)
    for (let offset = 0; offset < bytes.length; offset += 65_536) {
      crypto.getRandomValues(bytes.subarray(offset, offset + 65_536))
    }
    const hash = async (data: ArrayBuffer) => toHex(new Uint8Array(await crypto.subtle.digest('SHA-256', data)))
    const expected = await hash(bytes.buffer)
    await makePackage([{ target: mac, content: bytes }], 'hapstore', 1, 2 * 1024 * 1024)
    const [item] = await resolveHapstoreDownloads()
    const saved = interceptSave()
    const updates = new Set<number>()
    await downloadHapstore(item, { onProgress: p => { if (p.doneBytes) updates.add(p.doneBytes) } })
    expect(updates.size).toBe(32)
    expect(saved.file().size).toBe(bytes.length)
    expect(await hash(await saved.file().arrayBuffer())).toBe(expected)
  })
})
