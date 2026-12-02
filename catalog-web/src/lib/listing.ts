// One row of the app list, from a Haps package head or a Zapstore listing.
import { latestGroup, packageKey } from './catalog.svelte'
import { packagePath } from './haps/install'
import type { Announcement } from './haps/model'
import { plainSummary } from './names.svelte'
import type { ZapApp } from './zapstore'

export interface Listing {
  key: string
  source: 'haps' | 'zapstore'
  href: string
  name: string
  description: string
  version?: string
  targets: string[]
  author: string
  /** A Zapstore listing names its icon; Haps icons come from the signed release. */
  icon?: string
  updatedAt: number
}

export function hapsListing(a: Announcement): Listing {
  const latest = latestGroup(a)
  return {
    key: 'haps:' + packageKey(a.author, a.name),
    source: 'haps',
    href: packagePath(a.author, a.name),
    name: a.name,
    description: plainSummary(a.head.description),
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
