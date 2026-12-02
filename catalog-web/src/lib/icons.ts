// App logos from signed releases. A release's desktop entry names its icon file
// (PNG or SVG on Linux, ICO on Windows); the signed file manifest pins that file
// by hash, so the logo is as authentic as the release itself.
import type { Release } from './haps/model'
import { object, string, safePath, parseCid } from './haps/validate'
import { payloadRepository, toCid } from './net/hashtree'

const MAX_ICON = 1024 * 1024
const MAX_MANIFEST = 8 * 1024 * 1024
const manifestCache = new Map<string, Promise<Map<string, { cid: string; size: number }> | null>>()

const TYPES: [suffix: string, type: string, sniff: (bytes: Uint8Array) => boolean][] = [
  ['.png', 'image/png', (b) => b[0] === 0x89 && b[1] === 0x50 && b[2] === 0x4e && b[3] === 0x47],
  ['.ico', 'image/x-icon', (b) => b[0] === 0 && b[1] === 0 && b[2] === 1 && b[3] === 0],
  ['.svg', 'image/svg+xml', (b) => /<svg[\s>]/i.test(new TextDecoder().decode(b.subarray(0, 4096)))],
]

async function loadManifest(payload: string, manifest: string): Promise<Map<string, { cid: string; size: number }> | null> {
  const bytes = await payloadRepository(payload).readFile(toCid(manifest), { maxBytes: MAX_MANIFEST })
  if (!bytes) return null
  const record = object(JSON.parse(new TextDecoder().decode(bytes)), ['schema', 'files'], ['schema', 'files'], 'manifest')
  if (record.schema !== 'haps.files.v1' || !Array.isArray(record.files)) return null
  const entries = new Map<string, { cid: string; size: number }>()
  for (const entry of record.files) {
    const file = object(entry, ['path', 'cid', 'size', 'executable'], ['path', 'cid', 'size', 'executable'], 'file')
    const p = string(file.path, 'path')
    safePath(p)
    parseCid(string(file.cid, 'cid'))
    if (typeof file.size !== 'number' || !Number.isSafeInteger(file.size) || file.size < 0) return null
    entries.set(p, { cid: file.cid as string, size: file.size })
  }
  return entries
}

/** Path, CID and size of one file in a `haps.files.v1` manifest. */
async function manifestEntry(payload: string, manifest: string, path: string) {
  const key = `${payload}:${manifest}`
  let promise = manifestCache.get(key)
  if (!promise) {
    promise = loadManifest(payload, manifest)
    manifestCache.set(key, promise)
    promise.then((value) => { if (!value) manifestCache.delete(key) }, () => manifestCache.delete(key))
  }
  const entries = await promise
  return entries?.get(path) ?? null
}

/** An object URL for the release's desktop icon, or null when it has none. */
export async function releaseIcon(payload: string, release: Release): Promise<string | null> {
  const path = release.package.desktop?.icon
  if (!path) return null
  const kind = TYPES.find(([suffix]) => path.toLowerCase().endsWith(suffix))
  if (!kind) return null
  const entry = await manifestEntry(payload, release.manifest, path)
  if (!entry || entry.size === 0 || entry.size > MAX_ICON) return null
  const bytes = await payloadRepository(payload).readFile(toCid(entry.cid), { maxBytes: entry.size })
  if (!bytes || bytes.length !== entry.size || !kind[2](bytes)) return null
  return URL.createObjectURL(new Blob([bytes as BlobPart], { type: kind[1] }))
}

