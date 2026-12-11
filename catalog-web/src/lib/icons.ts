// App logos from signed releases. A release's desktop entry names its icon file
// (PNG or SVG on Linux, ICO on Windows); the signed file manifest pins that file
// by hash, so the logo is as authentic as the release itself.
import type { Release } from './haps/model'
import { payloadRepository, toCid } from './net/hashtree'
import { loadReleaseManifest } from './release-files'

const MAX_ICON = 1024 * 1024

const TYPES: [suffix: string, type: string, sniff: (bytes: Uint8Array) => boolean][] = [
  ['.png', 'image/png', (b) => b[0] === 0x89 && b[1] === 0x50 && b[2] === 0x4e && b[3] === 0x47],
  ['.ico', 'image/x-icon', (b) => b[0] === 0 && b[1] === 0 && b[2] === 1 && b[3] === 0],
  ['.svg', 'image/svg+xml', (b) => /<svg[\s>]/i.test(new TextDecoder().decode(b.subarray(0, 4096)))],
]

function bytesToBase64(bytes: Uint8Array): string {
  let binary = ''
  const chunkSize = 0x8000
  for (let i = 0; i < bytes.length; i += chunkSize) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunkSize))
  }
  return btoa(binary)
}

export function iconUrlForBytes(type: string, bytes: Uint8Array): string {
  if (type === 'image/svg+xml') {
    // Keep untrusted SVG icons on an opaque origin instead of a same-origin blob URL.
    return `data:image/svg+xml;base64,${bytesToBase64(bytes)}`
  }
  return URL.createObjectURL(new Blob([bytes as BlobPart], { type }))
}

/** An image URL for the release's desktop icon, or null when it has none. */
export async function releaseIcon(payload: string, release: Release): Promise<string | null> {
  const path = release.package.desktop?.icon
  if (!path) return null
  const kind = TYPES.find(([suffix]) => path.toLowerCase().endsWith(suffix))
  if (!kind) return null
  const files = await loadReleaseManifest(payload, release.manifest)
  const entry = files?.find((f) => f.path === path)
  if (!entry || entry.size === 0 || entry.size > MAX_ICON) return null
  const bytes = await payloadRepository(payload).readFile(toCid(entry.cid), { maxBytes: entry.size })
  if (!bytes || bytes.length !== entry.size || !kind[2](bytes)) return null
  return iconUrlForBytes(kind[1], bytes)
}
