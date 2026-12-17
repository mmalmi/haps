import type { Event } from 'nostr-tools/pure'
import { npubEncode } from 'nostr-tools/nip19'
import { isDeletedSoftwareEvent, newerEvent, SOFTWARE_KIND, verifySigned } from './haps/model'
import { isCanonicalEventId } from './haps/validate'
import { isIrisIcon, isIrisScreenshot } from './listing-metadata'
import { routeHref } from './router.svelte'

export const RELEASE_KIND = 30063
export const ASSET_KIND = 3063
// The catalog operator's NIP-11 key at https://relay.zapstore.dev.
export const INDEXER = '44dc0ab0606436c14454d7ecf3581b7b4f1b48857fd9851896a07dcf2b72b2bb'

const CDN_IMAGE = /^https:\/\/cdn\.zapstore\.dev\/[a-f0-9]{64}(?:\.[a-z0-9]+)?$/

const values = (event: Event, name: string) => event.tags.filter(t => t[0] === name && typeof t[1] === 'string').map(t => t[1])
function field(event: Event, name: string) {
  const matches = values(event, name)
  return matches.length === 1 && typeof matches[0] === 'string' ? matches[0] : ''
}

function safeHttps(raw: string): string | undefined {
  if (!raw || raw.length > 2048) return undefined
  try {
    const parsed = new URL(raw)
    return parsed.protocol === 'https:' && parsed.hostname && !parsed.username && !parsed.password
      ? parsed.toString()
      : undefined
  } catch {
    return undefined
  }
}

function valid(event: Event, kind: number) {
  if (event.kind !== kind || event.created_at > Date.now() / 1000 + 300) return false
  try { verifySigned(event); return true } catch { return false }
}

export function parseApp(event: Event) {
  if (!valid(event, SOFTWARE_KIND) || event.tags.some(t => t[0] === 'haps_head') || isDeletedSoftwareEvent(event)) return
  const id = field(event, 'd')
  const name = field(event, 'name')
  if (!/^[a-zA-Z0-9_][a-zA-Z0-9._-]{0,254}$/.test(id) || !name.trim() || name.length > 200) return
  if (!values(event, 'f').some(f => f?.startsWith('android-'))) return
  const icon = field(event, 'icon')
  const images = [...new Set(values(event, 'image').filter(u => CDN_IMAGE.test(u) || isIrisScreenshot(u)))].slice(0, 8)
  const license = field(event, 'license').trim().slice(0, 100) || undefined
  const tags = [...new Set(values(event, 't').map(t => t.trim()).filter(t => t && t.length <= 40))].slice(0, 8)
  return {
    event,
    id,
    name,
    summary: (field(event, 'summary') || event.content).slice(0, 360),
    description: event.content.trim().slice(0, 16384),
    icon: CDN_IMAGE.test(icon) || isIrisIcon(icon) ? icon : undefined,
    images,
    license,
    url: safeHttps(field(event, 'url')),
    repository: safeHttps(field(event, 'repository')),
    tags,
    // Unified canonical URL: /#/<npub>/<id>, same structure as Haps packages.
    path: routeHref('/' + npubEncode(event.pubkey) + '/' + encodeURIComponent(id)),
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
  return { event, version, channel: field(event, 'c'), notes: event.content.trim().slice(0, 16384), assets }
}
export type ZapRelease = NonNullable<ReturnType<typeof parseRelease>>

export function parseAsset(event: Event, release: ZapRelease) {
  if (!valid(event, ASSET_KIND) || !release.assets.includes(event.id)) return
  const hash = field(event, 'x')
  if (!isCanonicalEventId(hash) || field(event, 'm') !== 'application/vnd.android.package-archive') return
  const platforms = [...new Set(values(event, 'f').filter(f => /^android-[a-zA-Z0-9_-]+$/.test(f)))]
  if (!platforms.length) return
  const certificates = [...new Set(values(event, 'apk_certificate_hash').filter(isCanonicalEventId))]
  const urls = [...new Set(values(event, 'url').map(safeHttps).filter((u): u is string => u !== undefined))].slice(0, 8)
  const rawSize = Number(field(event, 'size'))
  const size = Number.isSafeInteger(rawSize) && rawSize > 0 ? rawSize : undefined
  return {
    event,
    hash,
    platforms,
    certificates,
    urls,
    filename: field(event, 'filename'),
    commit: field(event, 'commit'),
    size,
    versionCode: field(event, 'version_code').slice(0, 40),
    minPlatform: field(event, 'min_platform_version').slice(0, 40),
  }
}
export type ZapAsset = NonNullable<ReturnType<typeof parseAsset>>

/** Prefer a signed URL ending in `.apk` so browsers and Android recognize the package immediately. */
export function preferredApkUrl(asset: ZapAsset | undefined): string | undefined {
  if (!asset?.urls.length) return undefined
  return asset.urls.find((u) => {
    try {
      return new URL(u).pathname.toLowerCase().endsWith('.apk')
    } catch {
      return false
    }
  }) ?? asset.urls[0]
}

/** Resolve newest verified kind-32267 per (pubkey, d) first so null/deleted replacements hide older apps. */
export function latestApps(events: readonly Event[]): ZapApp[] {
  const latest = new Map<string, Event>()
  for (const event of events) {
    if (event.kind !== SOFTWARE_KIND) continue
    const id = field(event, 'd')
    if (!id) continue
    const key = event.pubkey + ':' + id
    const old = latest.get(key)
    if (old && !newerEvent(event, old)) continue
    if (!valid(event, SOFTWARE_KIND)) continue
    latest.set(key, event)
  }
  const apps: ZapApp[] = []
  for (const event of latest.values()) {
    const app = parseApp(event)
    if (app) apps.push(app)
  }
  return apps.sort((a, b) => b.event.created_at - a.event.created_at || a.event.id.localeCompare(b.event.id))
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
