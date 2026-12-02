// Bootstrap is anchored to the same official publisher the CLI uses for its own updates.
import type { Event } from 'nostr-tools/pure'
import mapping from '../../../haps-release.json'
import { APP_KIND, SOFTWARE_KIND, matchesPointer, newerEvent, verifyAnnouncement, verifyRelease,
  type Announcement, type ReleasePointer } from './haps/model'
import { compareVersions, isStable, parseVersion } from './haps/semver'
import { parsePublicKey } from './haps/validate'
import { readEventAt } from './net/hashtree'
import { lookup } from './net/nostr'
import { downloadReleaseFiles, loadReleaseManifest, MAX_ARCHIVE_BYTES, totalManifestBytes,
  type DownloadProgress, type ManifestFile } from './release-files'

export type HapstorePlatform = 'macOS' | 'Windows' | 'Linux' | 'Android'
export type HapstoreArch = 'aarch64' | 'x86_64'
export type HapstoreDownloadProgress = DownloadProgress
export interface HapstoreDownloadOptions {
  signal?: AbortSignal
  onProgress?: (progress: HapstoreDownloadProgress) => void
}

interface PlatformBuild {
  platform: HapstorePlatform
  arch: HapstoreArch
  packageName: 'haps' | 'hapstore'
}
const targets: Record<string, PlatformBuild> = {
  'aarch64-apple-darwin': { platform: 'macOS', arch: 'aarch64', packageName: 'haps' },
  'x86_64-apple-darwin': { platform: 'macOS', arch: 'x86_64', packageName: 'haps' },
  'aarch64-unknown-linux-gnu': { platform: 'Linux', arch: 'aarch64', packageName: 'haps' },
  'x86_64-unknown-linux-gnu': { platform: 'Linux', arch: 'x86_64', packageName: 'haps' },
  'x86_64-pc-windows-msvc': { platform: 'Windows', arch: 'x86_64', packageName: 'haps' },
  'aarch64-linux-android': { platform: 'Android', arch: 'aarch64', packageName: 'hapstore' },
}
const publisher = parsePublicKey(mapping.publisher)
const minimum = { haps: parseVersion('0.1.30'), hapstore: parseVersion('0.1.0') }
const verified = Symbol('verified release files')

export interface HapstoreDownload {
  readonly target: string
  readonly platform: HapstorePlatform
  readonly arch: HapstoreArch
  readonly version: string
  readonly size: number
  readonly filename: string
  readonly [verified]: { payload: string; files: ManifestFile[]; timestamp: number }
}

/** An unknown architecture requires a choice, even when only one build has been released. */
export function matchHapstoreDownload(items: readonly HapstoreDownload[], platform: string, arch?: string) {
  return items.find(item => item.platform === platform && item.arch === arch)
}

function hasLauncher(build: PlatformBuild, files: ManifestFile[], target: string): boolean {
  const paths = new Map(files.map(file => [file.path, file]))
  const has = (path: string, executable = false) => {
    const file = paths.get(path)
    return !!file && file.size > 0 && (!executable || file.executable)
  }
  if (build.platform === 'Android') return files.length === 1 && has('Hapstore.apk')
  const bundle = mapping.packages.find(pkg => pkg.name === build.packageName && pkg.target === target)
  if (!bundle || !has('bundle.json') || !Object.values(bundle.commands).every(path => has(path, build.platform !== 'Windows'))) return false
  switch (build.platform) {
    case 'macOS': return has('Hapstore.app/Contents/MacOS/Hapstore', true) &&
      has('Hapstore.app/Contents/Info.plist') && has('Hapstore.app/Contents/Resources/Hapstore.icns')
    case 'Linux': return has('Hapstore.desktop', true)
    case 'Windows': return has('Hapstore.cmd')
  }
}

function compatibleFiles(files: ManifestFile[]): boolean {
  // Desktop extraction must be unambiguous on case-insensitive, normalizing filesystems.
  const paths = files.map(file => file.path.normalize('NFC').toLowerCase())
  const entries = new Set(paths)
  return files.length < 65535 && paths.length === entries.size && paths.every(path => {
    let slash = path.indexOf('/')
    while (slash >= 0) {
      if (entries.has(path.slice(0, slash))) return false
      slash = path.indexOf('/', slash + 1)
    }
    return true
  })
}

function selectHeads(events: Event[]): Map<string, Announcement> {
  const heads = new Map<string, Announcement>()
  for (const event of events) {
    if (event.pubkey !== publisher || event.created_at > Date.now() / 1000 + 600) continue
    try {
      const head = verifyAnnouncement(event)
      if (!Object.hasOwn(minimum, head.name) || !head.head.payload.startsWith('htree://nhash')) continue
      const old = heads.get(head.name)
      if (!old || newerEvent(event, old.event)) heads.set(head.name, head)
    } catch { /* An untrusted transport may return unrelated or invalid events. */ }
  }
  return heads
}

interface Selection { head: Announcement; pointer: ReleasePointer; build: PlatformBuild }
async function verifyDownload({ head, pointer, build }: Selection, events: Map<string, Event>, signal?: AbortSignal) {
  signal?.throwIfAborted()
  const payload = head.head.payload
  let release
  const relayed = events.get(pointer.id)
  if (relayed) {
    try { release = verifyRelease(relayed) } catch { /* Retry using the signed head's immutable repository. */ }
  }
  if (!release) {
    const stored = await readEventAt(payload, pointer.cid)
    if (!stored) throw new Error('Release unavailable.')
    release = verifyRelease(stored)
  }
  if (!matchesPointer(pointer, release, publisher, build.packageName)) throw new Error('Release mismatch.')
  signal?.throwIfAborted()
  const files = await loadReleaseManifest(payload, release.manifest)
  signal?.throwIfAborted()
  if (!files || !compatibleFiles(files) || !hasLauncher(build, files, pointer.target)) throw new Error('Incomplete app bundle.')
  const size = totalManifestBytes(files)
  if (!Number.isSafeInteger(size) || size <= 0 || size > MAX_ARCHIVE_BYTES) throw new Error('Unsupported app size.')
  const { platform, arch } = build
  const version = pointer.version.raw
  const filename = platform === 'Android' ? 'Hapstore.apk' :
    `Hapstore-${version}-${pointer.target}.${platform === 'Windows' ? 'zip' : 'tar'}`
  return {
    target: pointer.target, platform, arch, version, size, filename,
    [verified]: { payload, files: files.map(file => ({ ...file })), timestamp: release.event.created_at },
  } satisfies HapstoreDownload
}

/** Discover eligible signed releases without fetching their executable bytes. */
export async function resolveHapstoreDownloads(signal?: AbortSignal): Promise<HapstoreDownload[]> {
  const events = await lookup([{ kinds: [SOFTWARE_KIND], authors: [publisher], '#d': Object.keys(minimum), limit: 16 }], { signal, timeoutMs: 6500 })
  signal?.throwIfAborted()
  const heads = selectHeads(events)
  if (!heads.size) throw new Error('Hapstore releases are unavailable. Please try again.')
  const selected: Selection[] = []
  for (const [target, build] of Object.entries(targets)) {
    const head = heads.get(build.packageName)
    if (!head) continue
    const pointer = head.head.releases.filter(p => p.target === target && isStable(p.version) &&
      compareVersions(p.version, minimum[build.packageName]) >= 0)
      .sort((a, b) => compareVersions(b.version, a.version))[0]
    if (pointer) selected.push({ head, pointer, build })
  }
  if (!selected.length) return []
  const releases = await lookup([{ kinds: [APP_KIND], authors: [publisher], ids: selected.map(s => s.pointer.id) }], { signal, timeoutMs: 4000 }).catch(() => [])
  const byId = new Map(releases.map(e => [e.id, e]))
  signal?.throwIfAborted()
  // A slow or unreachable payload must not hold up the other platform's verified release.
  const verification = new AbortController()
  const stop = () => verification.abort()
  const deadline = setTimeout(stop, 24_000)
  signal?.addEventListener('abort', stop, { once: true })
  const available: HapstoreDownload[] = []
  try {
    await Promise.race([
      Promise.allSettled(selected.map(async selection => {
        const result = await verifyDownload(selection, byId, verification.signal)
        if (!verification.signal.aborted) available.push(result)
      })),
      new Promise<void>(resolve => verification.signal.addEventListener('abort', () => resolve(), { once: true })),
    ])
    signal?.throwIfAborted()
    if (!available.length) throw new Error('Hapstore downloads could not be verified. Please try again.')
    return available.sort((a, b) => Object.keys(targets).indexOf(a.target) - Object.keys(targets).indexOf(b.target))
  } finally {
    clearTimeout(deadline)
    signal?.removeEventListener('abort', stop)
    stop()
  }
}

export async function downloadHapstore(item: HapstoreDownload, options: HapstoreDownloadOptions = {}): Promise<void> {
  options.signal?.throwIfAborted()
  const release = item[verified]
  await downloadReleaseFiles(release.payload, release.files, {
    rootDir: `Hapstore-${item.version}`, archiveName: item.filename,
    archiveFormat: item.platform === 'Windows' ? 'zip' : 'tar',
    singleFileType: item.platform === 'Android' ? 'application/vnd.android.package-archive' : undefined,
    mtimeSec: release.timestamp, signal: options.signal, onProgress: options.onProgress,
  })
}
