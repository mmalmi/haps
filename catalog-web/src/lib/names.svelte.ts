import { npubEncode } from 'nostr-tools/nip19'
import { getProfileDisplayName } from '@iris/svelte-ui/profile'
import { catalog } from './catalog.svelte'
import { DEFAULT_STARTING_POINT, DEFAULT_STARTING_POINT_NAME } from './config'

export function npub(pubkey: string) {
  return npubEncode(pubkey)
}

export function shortNpub(pubkey: string) {
  const value = npubEncode(pubkey)
  return `${value.slice(0, 10)}…${value.slice(-6)}`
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
