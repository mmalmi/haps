import { noteEncode, npubEncode } from 'nostr-tools/nip19'
import { getProfileDisplayName } from '@iris/svelte-ui/profile'
import { catalog } from './catalog.svelte'
import { DEFAULT_STARTING_POINT, DEFAULT_STARTING_POINT_NAME, SOCIAL_ORIGIN } from './config'

const npubCache = new Map<string, string>()
const noteCache = new Map<string, string>()

export function npub(pubkey: string) {
  let encoded = npubCache.get(pubkey)
  if (!encoded) {
    encoded = npubEncode(pubkey)
    npubCache.set(pubkey, encoded)
  }
  return encoded
}

export function noteId(eventId: string) {
  if (!/^[0-9a-f]{64}$/.test(eventId)) return eventId
  let encoded = noteCache.get(eventId)
  if (!encoded) {
    encoded = noteEncode(eventId)
    noteCache.set(eventId, encoded)
  }
  return encoded
}

export function shortNoteId(eventId: string) {
  const value = noteId(eventId)
  return value.length > 20 ? `${value.slice(0, 11)}…${value.slice(-6)}` : value
}

export function shortNpub(pubkey: string) {
  const value = npub(pubkey)
  return `${value.slice(0, 10)}…${value.slice(-6)}`
}

export function socialProfileUrl(pubkey: string) {
  return `${SOCIAL_ORIGIN}/${npub(pubkey)}`
}

/** Profile name if published; otherwise the shared Iris generated name. */
export function displayName(pubkey: string) {
  const profile = catalog.profiles.get(pubkey)
  const fallback = pubkey === DEFAULT_STARTING_POINT ? DEFAULT_STARTING_POINT_NAME : undefined
  return getProfileDisplayName(profile, pubkey, profile?.display_name, fallback)
}

export function shortId(id: string) {
  return `${id.slice(0, 8)}…${id.slice(-4)}`
}

export function formatDate(seconds: number) {
  return new Date(seconds * 1000).toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' })
}

export function formatRelative(seconds: number, nowSeconds = Math.floor(Date.now() / 1000)) {
  const diff = nowSeconds - seconds
  if (diff < 60) return 'just now'
  if (diff < 3600) return `${Math.floor(diff / 60)}m ago`
  if (diff < 86400) return `${Math.floor(diff / 3600)}h ago`
  if (diff < 86400 * 30) return `${Math.floor(diff / 86400)}d ago`
  return formatDate(seconds)
}

export function formatBytes(bytes: number) {
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`
}

/** Strip markdown noise so listing cards stay readable plain text. */
export function plainSummary(raw: string, max = 240) {
  const cleaned = raw
    .replace(/!\[[^\]]*\]\([^)]*\)/g, '')
    .replace(/\[([^\]]+)\]\([^)]*\)/g, '$1')
    .replace(/^#{1,6}\s+/gm, '')
    .replace(/^\s*[-*+]\s+/gm, '')
    .replace(/[*_`~>]+/g, '')
    .replace(/\s+/g, ' ')
    .trim()
  return cleaned.length > max ? `${cleaned.slice(0, max - 1).trimEnd()}…` : cleaned
}
