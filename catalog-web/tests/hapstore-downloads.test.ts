import { HashTree, LinkType, MemoryStore, nhashEncode, toHex, type DirEntry } from '@hashtree/core'
import { finalizeEvent, type Event } from 'nostr-tools/pure'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import mapping from '../../haps-release.json'
import { downloadHapstore, matchHapstoreDownload, resolveHapstoreDownloads } from '../src/lib/hapstore-downloads'
import { lookup } from '../src/lib/net/nostr'
import { buildStoredZip } from '../src/lib/zip'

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
  name?: string
  version?: string
  headSigner?: number
  releaseSigner?: number
  remove?: string
  extraPath?: string
  relayRelease?: boolean
  disableExecutable?: string
}

async function makeRelease(options: Fixture = {}) {
  const target = options.target ?? android
  const windowsBuild = target.includes('windows')
  const name = options.name ?? (target === android ? 'hapstore' : 'haps')
  const version = options.version ?? (name === 'hapstore' ? '0.1.0' : '0.1.30')
  const commands = mapping.packages.find(pkg => pkg.target === target)?.commands ?? {}
  const paths = name === 'hapstore' ? ['Hapstore.apk'] : [
    'bundle.json', ...Object.values(commands),
    ...(windowsBuild ? ['Hapstore.cmd'] : target.includes('linux') ? ['Hapstore.desktop'] : [
      'Hapstore.app/Contents/MacOS/Hapstore', 'Hapstore.app/Contents/Info.plist', 'Hapstore.app/Contents/Resources/Hapstore.icns',
    ]),
  ]
  if (options.extraPath) paths.push(options.extraPath)
  const inner = new MemoryStore(), tree = new HashTree({ store: inner })
  const put = async (value: string) => {
    const file = await tree.putFile(encoder.encode(value), { unencrypted: true })
    return toHex(file.cid.hash)
  }
  const saltForRelease = ++salt
  const files = await Promise.all(paths.filter(path => path !== options.remove).map(async path => {
    const content = 'fixture ' + saltForRelease + ' ' + path
    const cid = await put(content)
    return { path, cid, size: encoder.encode(content).length,
      executable: !windowsBuild && path !== 'bundle.json' && path !== options.disableExecutable }
  }))
  const manifest = await put(JSON.stringify({ schema: 'haps.files.v1', files }))
  const release = finalizeEvent({
    created_at: stamp, kind: 30078, tags: [['d', 'haps/release/' + [name, version, target].join('/')]],
    content: JSON.stringify({ schema: 'haps.release.v1', package: { name, version, target, description: 'Sample', commands }, manifest }),
  }, key(options.releaseSigner ?? 1))
  const releaseCid = await put(JSON.stringify(release))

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
    content: JSON.stringify({ schema: 'haps.package-head.v1', description: 'Sample', card: manifest,
      payload: 'htree://' + nhashEncode(root.cid), releases: [{ id: release.id, cid: releaseCid, target, version }] }),
  }, key(options.headSigner ?? 1))
  heads.push(head)
  if (options.relayRelease !== false) releases.push(release)
  return { files, head, release }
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
  it('recovers the signed Android release from its immutable repository and saves exactly its verified APK', async () => {
    const { files } = await makeRelease({ relayRelease: false })
    const saved = interceptSave()
    const items = await resolveHapstoreDownloads()
    expect(items).toHaveLength(1)
    expect(items[0]).toMatchObject({ platform: 'Android', version: '0.1.0', filename: 'Hapstore.apk', size: files[0].size })
    expect(matchHapstoreDownload(items, 'Android', 'aarch64')).toBe(items[0])
    expect(matchHapstoreDownload(items, 'Android')).toBeUndefined()
    expect(matchHapstoreDownload(items, 'Android', 'x86_64')).toBeUndefined()
    expect(matchHapstoreDownload(items, 'Linux', 'aarch64')).toBeUndefined()
    const progress = vi.fn()
    await downloadHapstore(items[0], { onProgress: progress })
    expect(saved.anchor.click).toHaveBeenCalledOnce()
    expect(saved.anchor.download).toBe('Hapstore.apk')
    expect(saved.file().type).toBe('application/vnd.android.package-archive')
    expect(new Uint8Array(await saved.file().arrayBuffer())).toEqual(blocks.get(files[0].cid))
    expect(progress).toHaveBeenLastCalledWith({ doneFiles: 1, totalFiles: 1, doneBytes: files[0].size, totalBytes: files[0].size })
  })

  it('refuses same-length corrupted bytes and cancellation before saving', async () => {
    const { files } = await makeRelease()
    const saved = interceptSave()
    const [item] = await resolveHapstoreDownloads()
    const bytes = blocks.get(files[0].cid)!
    blocks.set(files[0].cid, bytes.map(b => b ^ 0xff))
    await expect(downloadHapstore(item)).rejects.toThrow()
    blocks.set(files[0].cid, bytes)
    const controller = new AbortController()
    await expect(downloadHapstore(item, {
      signal: controller.signal, onProgress: p => { if (p.doneFiles) controller.abort() },
    })).rejects.toMatchObject({ name: 'AbortError' })
    expect(saved.anchor.click).not.toHaveBeenCalled()
  })

  it('keeps a valid mobile download when a desktop release lacks its launcher', async () => {
    await makeRelease()
    await makeRelease({ target: windows, remove: 'Hapstore.cmd' })
    expect((await resolveHapstoreDownloads()).map(i => i.target)).toEqual([android])
  })

  it('recovers the authentic release when a relay claims the same ID on altered content', async () => {
    const { release } = await makeRelease()
    releases[0] = { ...release, content: release.content.replace('Sample', 'Altered') }
    expect((await resolveHapstoreDownloads()).map(i => i.target)).toEqual([android])
  })

  it('keeps a valid desktop release when an Android announcement has been altered', async () => {
    const { head } = await makeRelease()
    heads[0] = { ...head, content: head.content.replace('Sample', 'Altered') }
    await makeRelease({ target: linux })
    expect((await resolveHapstoreDownloads()).map(i => i.target)).toEqual([linux])
  })

  it.each([
    { target: windows, version: '0.1.29' },
    { target: windows, version: '0.1.31-beta.1' },
    { target: 'x86_64-linux-android', name: 'hapstore' },
    { target: android, name: 'haps' },
  ])('excludes older CLI-only, prerelease and undeclared coordinates %o', async fixture => {
    await makeRelease(fixture)
    expect(await resolveHapstoreDownloads()).toEqual([])
  })

  it.each([
    { releaseSigner: 2 },
    { extraPath: 'another.apk' },
    { target: windows, remove: 'libexec/htree.exe' },
    { target: windows, extraPath: 'HAPSTORE.CMD' },
    { target: windows, extraPath: 'libexec' },
    { target: 'x86_64-apple-darwin', remove: 'Hapstore.app/Contents/Info.plist' },
    { target: linux, disableExecutable: 'Hapstore.desktop' },
  ])('rejects mixed publishers and incomplete or ambiguous archives %o', async fixture => {
    await makeRelease(fixture)
    await expect(resolveHapstoreDownloads()).rejects.toThrow('could not be verified')
  })

  it('treats a missing official head as unavailable and rejects an unpinned publisher', async () => {
    await expect(resolveHapstoreDownloads()).rejects.toThrow('unavailable')
    await makeRelease({ headSigner: 2, releaseSigner: 2 })
    await expect(resolveHapstoreDownloads()).rejects.toThrow('unavailable')
  })

  it('makes an Explorer-readable ZIP with all verified release files under a single folder', async () => {
    const { files } = await makeRelease({ target: windows })
    const saved = interceptSave()
    const [item] = await resolveHapstoreDownloads()
    await downloadHapstore(item)
    expect(saved.anchor.download).toBe('Hapstore-0.1.30-' + windows + '.zip')
    expect(saved.file().type).toBe('application/zip')
    const data = new Uint8Array(await saved.file().arrayBuffer())
    const view = new DataView(data.buffer)
    let offset = 0
    for (const file of files) {
      expect(view.getUint32(offset, true)).toBe(0x04034b50)
      const nameSize = view.getUint16(offset + 26, true)
      const start = offset + 30 + nameSize
      expect(new TextDecoder().decode(data.subarray(offset + 30, start))).toBe('Hapstore-0.1.30/' + file.path)
      expect(data.subarray(start, start + file.size)).toEqual(blocks.get(file.cid))
      offset = start + file.size
    }
    const end = data.byteLength - 22
    expect(view.getUint32(end, true)).toBe(0x06054b50)
    expect(view.getUint16(end + 10, true)).toBe(files.length)
    expect(view.getUint32(end + 16, true)).toBe(offset)
    expect(view.getUint32(offset, true)).toBe(0x02014b50)
  })

  it('encodes the standard ZIP CRC-32 check value in both headers', async () => {
    const data = await buildStoredZip([{ path: 'a', data: encoder.encode('123456789') }], stamp).arrayBuffer()
    const view = new DataView(data)
    expect(view.getUint32(14, true)).toBe(0xcbf43926)
    expect(view.getUint32(40 + 16, true)).toBe(0xcbf43926)
  })

  it('saves the signed Mac app bundle with its launcher executable in the tar archive', async () => {
    await makeRelease({ target: 'aarch64-apple-darwin' })
    const saved = interceptSave()
    const [item] = await resolveHapstoreDownloads()
    await downloadHapstore(item)
    expect(saved.file().type).toBe('application/x-tar')
    const data = new Uint8Array(await saved.file().arrayBuffer())
    const decoder = new TextDecoder()
    const files = new Map<string, number>()
    for (let offset = 0; data[offset];) {
      const field = (start: number, len: number) => decoder.decode(data.subarray(offset + start, offset + start + len)).split('\0')[0]
      files.set(field(0, 100), parseInt(field(100, 8), 8))
      offset += 512 + 512 * Math.ceil(parseInt(field(124, 12), 8) / 512)
    }
    expect(files.get('Hapstore-0.1.30/Hapstore.app/Contents/MacOS/Hapstore')).toBe(0o755)
    expect(files.has('Hapstore-0.1.30/Hapstore.app/Contents/Info.plist')).toBe(true)
    expect(files.get('Hapstore-0.1.30/haps')).toBe(0o755)
  })
})
