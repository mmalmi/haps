// Bootstrap is anchored to the same official publisher the CLI uses for its own updates.
import type { Event } from 'nostr-tools/pure'
import mapping from '../../../haps-release.json'
import { APP_KIND, SOFTWARE_KIND, matchesPointer, newerEvent, verifyAnnouncement, verifyRelease,
  type Announcement, type ReleasePointer } from './haps/model'
import { compareVersions, isStable, parseVersion } from './haps/semver'
import { parsePublicKey } from './haps/validate'
import { readEventAt } from './net/hashtree'
import { lookup } from './net/nostr'
import { downloadSingleFile, loadReleaseManifest, MAX_ARCHIVE_BYTES,
  type DownloadProgress, type ManifestFile } from './release-files'

import type { DownloadPlatform as HapstorePlatform, DownloadArch as HapstoreArch } from './download-device'
export type { HapstorePlatform, HapstoreArch }
export type HapstoreDownloadProgress = DownloadProgress
export interface HapstoreDownloadOptions {
  signal?: AbortSignal
  onProgress?: (progress: HapstoreDownloadProgress) => void
}

interface PlatformBuild {
  platform: HapstorePlatform
  arch: HapstoreArch
}
const targets: Record<string, PlatformBuild> = {
  'aarch64-apple-darwin': { platform: 'macOS', arch: 'aarch64' },
  'aarch64-unknown-linux-gnu': { platform: 'Linux', arch: 'aarch64' },
  'x86_64-unknown-linux-gnu': { platform: 'Linux', arch: 'x86_64' },
  'x86_64-pc-windows-msvc': { platform: 'Windows', arch: 'x86_64' },
  'aarch64-linux-android': { platform: 'Android', arch: 'aarch64' },
}
const publisher = parsePublicKey(mapping.publisher)
const officialPackage = 'hapstore'
const desktopMinimum = parseVersion('0.1.30')
const artifacts = {
  macOS: { name: 'Hapstore.dmg', type: 'application/x-apple-diskimage', minimum: desktopMinimum },
  Linux: { name: 'Hapstore.tar.gz', type: 'application/gzip', minimum: desktopMinimum },
  Windows: { name: 'Hapstore.zip', type: 'application/zip', minimum: desktopMinimum },
  Android: { name: 'Hapstore.apk', type: 'application/vnd.android.package-archive', minimum: parseVersion('0.1.0') },
}
const verified = Symbol('verified release files')

export interface HapstoreDownload {
  readonly target: string
  readonly platform: HapstorePlatform
  readonly arch: HapstoreArch
  readonly version: string
  readonly size: number
  readonly filename: string
  readonly [verified]: { payload: string; file: ManifestFile }
}

/** An unknown architecture requires a choice, even when only one build has been released. */
export function matchHapstoreDownload(items: readonly HapstoreDownload[], platform: string, arch?: string) {
  return items.find(item => item.platform === platform && item.arch === arch)
}

function latestHead(events: Event[]): Announcement | undefined {
  let latest: Announcement | undefined
  for (const event of events) {
    if (event.pubkey !== publisher || event.created_at > Date.now() / 1000 + 600) continue
    try {
      const head = verifyAnnouncement(event)
      if (head.name === officialPackage && head.head.payload.startsWith('htree://nhash') &&
          (!latest || newerEvent(event, latest.event))) latest = head
    } catch { /* An untrusted transport may return unrelated or invalid events. */ }
  }
  return latest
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
  if (!matchesPointer(pointer, release, publisher, officialPackage)) throw new Error('Release mismatch.')
  signal?.throwIfAborted()
  const files = await loadReleaseManifest(payload, release.manifest)
  signal?.throwIfAborted()
  const artifact = artifacts[build.platform]
  if (files?.length !== 1 || ![artifact.name, artifact.name.replace('Hapstore', 'Iris-App-Store')].includes(files[0].path)) throw new Error('Incomplete Iris App Store release.')
  const file = files[0]
  if (file.size <= 0 || file.size > MAX_ARCHIVE_BYTES) throw new Error('Unsupported app size.')
  return {
    target: pointer.target, platform: build.platform, arch: build.arch, version: pointer.version.raw,
    size: file.size, filename: file.path, [verified]: { payload, file: { ...file } },
  } satisfies HapstoreDownload
}

/** Discover eligible signed releases without fetching their executable bytes. */
export async function resolveHapstoreDownloads(signal?: AbortSignal): Promise<HapstoreDownload[]> {
  const events = await lookup([{ kinds: [SOFTWARE_KIND], authors: [publisher], '#d': [officialPackage], limit: 16 }], { signal, timeoutMs: 6500 })
  signal?.throwIfAborted()
  const head = latestHead(events)
  if (!head) throw new Error('Iris App Store releases are unavailable. Please try again.')
  const selected: Selection[] = []
  for (const [target, build] of Object.entries(targets)) {
    const pointer = head.head.releases.filter(p => p.target === target && isStable(p.version) &&
      compareVersions(p.version, artifacts[build.platform].minimum) >= 0)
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
    if (!available.length) throw new Error('Iris App Store downloads could not be verified. Please try again.')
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
  await downloadSingleFile(release.payload, release.file, options.signal, {
    type: artifacts[item.platform].type, onProgress: options.onProgress,
  })
}
