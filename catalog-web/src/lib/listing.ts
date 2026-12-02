// One row of the app list, from a Haps package head or a Zapstore listing.
import { latestGroup, packageKey } from './catalog.svelte'
import { packagePath } from './haps/install'
import type { Announcement } from './haps/model'
import { plainSummary } from './names.svelte'
import type { ZapApp } from './zapstore'
import { nativeListingMetadata } from './listing-metadata'

export interface Listing {
  key: string
  source: 'haps' | 'zapstore'
  href: string
  name: string
  displayName?: string
  description: string
  version?: string
  targets: string[]
  author: string
  /** Signed listing artwork takes precedence over a native release icon. */
  icon?: string
  updatedAt: number
}

export function hapsListing(a: Announcement): Listing {
  const latest = latestGroup(a)
  const metadata = nativeListingMetadata(a.event.tags)
  return {
    key: 'haps:' + packageKey(a.author, a.name),
    source: 'haps',
    href: packagePath(a.author, a.name),
    name: a.name,
    displayName: metadata.name,
    description: plainSummary(metadata.summary ?? a.head.description),
    icon: metadata.icon,
    version: latest.version.raw,
    targets: latest.pointers.map((p) => p.target),
    author: a.author,
    updatedAt: a.event.created_at,
  }
}

export function zapstoreListing(app: ZapApp): Listing {
  const targets = app.event.tags.filter((t) => t[0] === 'f' && /^android-[a-zA-Z0-9_-]+$/.test(t[1] ?? '')).map((t) => t[1])
  return {
    key: 'zapstore:' + app.event.pubkey + ':' + app.id,
    source: 'zapstore',
    href: app.path,
    name: app.name,
    description: plainSummary(app.summary),
    targets: [...new Set(targets)],
    author: app.event.pubkey,
    icon: app.icon,
    updatedAt: app.event.created_at,
  }
}
