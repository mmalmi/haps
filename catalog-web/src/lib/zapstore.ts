import type { Event } from 'nostr-tools'
import { npubEncode } from 'nostr-tools/nip19'
import { newerEvent, SOFTWARE_KIND, verifySigned } from './haps/model'
import { isCanonicalEventId } from './haps/validate'

export const RELEASE_KIND = 30063
export const ASSET_KIND = 3063
// The catalog operator's NIP-11 key at https://relay.zapstore.dev.
export const INDEXER = '44dc0ab0606436c14454d7ecf3581b7b4f1b48857fd9851896a07dcf2b72b2bb'

const values = (event: Event, name: string) => event.tags.filter(t => t[0] === name && typeof t[1] === 'string').map(t => t[1])
function field(event: Event, name: string) {
  const matches = values(event, name)
  return matches.length === 1 && typeof matches[0] === 'string' ? matches[0] : ''
}

function valid(event: Event, kind: number) {
  if (event.kind !== kind || event.created_at > Date.now() / 1000 + 300) return false
  try { verifySigned(event); return true } catch { return false }
}

export function parseApp(event: Event) {
  if (!valid(event, SOFTWARE_KIND) || event.tags.some(t => t[0] === 'haps_head')) return
  const id = field(event, 'd')
  const name = field(event, 'name')
  if (!/^[a-zA-Z0-9_][a-zA-Z0-9._-]{0,254}$/.test(id) || !name.trim() || name.length > 200) return
  if (!values(event, 'f').some(f => f?.startsWith('android-'))) return
  const icon = field(event, 'icon')
  return {
    event, id, name, summary: (field(event, 'summary') || event.content).slice(0, 360),
    icon: /^https:\/\/cdn\.zapstore\.dev\/[a-f0-9]{64}(?:\.[a-z0-9]+)?$/.test(icon) ? icon : undefined,
    path: '/zapstore/' + npubEncode(event.pubkey) + '/' + encodeURIComponent(id),
  }
}
export type ZapApp = NonNullable<ReturnType<typeof parseApp>>

export function parseRelease(event: Event, app: ZapApp) {
  if (!valid(event, RELEASE_KIND) || field(event, 'i') !== app.id) return
  if (event.pubkey !== app.event.pubkey && event.pubkey !== INDEXER) return
  const address = '32267:' + app.event.pubkey + ':' + app.id
  const appLinks = values(event, 'a').filter(a => a?.startsWith('32267:'))
  if (appLinks.some(link => link !== address)) return
  const version = field(event, 'version')
  if (!version || version.length > 160 || field(event, 'd') !== app.id + '@' + version) return
  const assets = [...new Set(values(event, 'e').filter(isCanonicalEventId))]
  if (!assets.length || assets.length > 64) return
  return { event, version, channel: field(event, 'c'), assets }
}
export type ZapRelease = NonNullable<ReturnType<typeof parseRelease>>

export function parseAsset(event: Event, release: ZapRelease) {
  if (!valid(event, ASSET_KIND) || !release.assets.includes(event.id)) return
  const hash = field(event, 'x')
  if (!isCanonicalEventId(hash) || field(event, 'm') !== 'application/vnd.android.package-archive') return
  const platforms = [...new Set(values(event, 'f').filter(f => /^android-[a-zA-Z0-9_-]+$/.test(f)))]
  if (!platforms.length) return
  const certificates = [...new Set(values(event, 'apk_certificate_hash').filter(isCanonicalEventId))]
  return { event, hash, platforms, certificates, filename: field(event, 'filename'), commit: field(event, 'commit') }
}

/** Addressable events sharing a version or identifier retain their signer. */
export function latestByAddress<T extends { event: Event }>(items: (T | undefined)[]) {
  const found = new Map<string, T>()
  for (const item of items) {
    if (!item) continue
    const key = item.event.pubkey + ':' + field(item.event, 'd')
    const old = found.get(key)
    if (!old || newerEvent(item.event, old.event)) found.set(key, item)
  }
  return [...found.values()].sort((a, b) => b.event.created_at - a.event.created_at || a.event.id.localeCompare(b.event.id))
}
