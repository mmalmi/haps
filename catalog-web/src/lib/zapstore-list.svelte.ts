// Shared cached store for signed Android listings, releases and APKs from Zapstore's relay.
// Kept at module scope so navigating to an app and pressing Back is instant.
import { untrack } from 'svelte'
import { SvelteMap } from 'svelte/reactivity'
import { DEFAULT_STARTING_POINT } from './config'
import { readZapstore } from './net/nostr'
import { ASSET_KIND, INDEXER, RELEASE_KIND, latestApps, latestByAddress, parseAsset, parseRelease, type ZapApp, type ZapAsset, type ZapRelease } from './zapstore'
import { SOFTWARE_KIND } from './haps/model'

const PAGE = 24
const MAX = 256

export const zapAppKey = (signer: string, id: string) => `${signer}/${id}`

export class ZapstoreListing {
  apps = $state.raw<ZapApp[]>([])
  status = $state<'idle' | 'loading' | 'ready' | 'error'>('idle')
  more = $state(false)

  /** Cached individual listings by `<signer>/<id>`, populated from home, author or detail queries. */
  byKey = new SvelteMap<string, ZapApp>()
  appStatus = new SvelteMap<string, 'loading' | 'ready' | 'error'>()
  authorApps = new SvelteMap<string, ZapApp[]>()
  authorStatus = new SvelteMap<string, 'loading' | 'ready' | 'error'>()
  releases = new SvelteMap<string, ZapRelease[]>()
  releaseStatus = new SvelteMap<string, 'loading' | 'ready' | 'error'>()
  assets = new SvelteMap<string, ZapAsset[]>()
  assetStatus = new SvelteMap<string, 'loading' | 'ready' | 'error'>()

  private limit = PAGE
  private term = ''
  private hasSearched = false
  private controller: AbortController | undefined
  private timer: ReturnType<typeof setTimeout> | undefined

  private rememberApps(list: ZapApp[]) {
    for (const app of list) {
      const key = zapAppKey(app.event.pubkey, app.id)
      const old = this.byKey.get(key)
      if (!old || app.event.created_at >= old.event.created_at) this.byKey.set(key, app)
    }
  }

  /** Searches on the relay; typing waits briefly before each query. Reuses cached list on Back. */
  search(term: string) {
    untrack(() => {
      term = term.trim()
      if (this.hasSearched && term === this.term && (this.status === 'ready' || this.status === 'loading')) return
      this.hasSearched = true
      this.term = term
      this.limit = PAGE
      this.load(term ? 300 : 0)
    })
  }

  showMore() {
    if (!this.more) return
    this.limit = Math.min(MAX, this.limit * 2)
    this.load(0)
  }

  retry() {
    this.load(0)
  }

  cancelPending() {
    clearTimeout(this.timer)
    this.controller?.abort()
    this.controller = undefined
  }

  destroy() {
    this.cancelPending()
  }

  /** Fetch one listing + its releases by signer & app ID, reusing cached listing immediately if present. */
  async loadApp(signer: string, id: string, force = false) {
    const key = zapAppKey(signer, id)
    const state = untrack(() => ({ status: this.releaseStatus.get(key), existing: this.byKey.get(key) }))
    if (!force && (state.status === 'ready' || state.status === 'loading')) return
    const existing = state.existing
    untrack(() => {
      if (!existing) this.appStatus.set(key, 'loading')
      this.releaseStatus.set(key, 'loading')
    })
    try {
      const [appEvents, releaseEvents] = await Promise.all([
        existing && !force
          ? Promise.resolve([existing.event])
          : readZapstore({ kinds: [SOFTWARE_KIND], authors: [signer], '#d': [id], limit: 1 }),
        readZapstore({ kinds: [RELEASE_KIND], authors: [...new Set([signer, INDEXER])], '#i': [id], limit: 48 }),
      ])
      const current =
        existing && !force
          ? existing
          : latestApps(appEvents).find((a) => a.id === id && a.event.pubkey === signer)
      if (current) {
        const parsedReleases = latestByAddress(releaseEvents.map((e) => parseRelease(e, current)))
        const defaultRelease = parsedReleases.find((r) => r.channel === 'main') ?? parsedReleases[0]
        if (defaultRelease) {
          await this.loadAssets(defaultRelease, force)
        }
        this.rememberApps([current])
        this.releases.set(key, parsedReleases)
      } else {
        if (force) this.byKey.delete(key)
        this.releases.set(key, [])
      }
      this.appStatus.set(key, 'ready')
      this.releaseStatus.set(key, 'ready')
    } catch {
      if (!existing) this.appStatus.set(key, 'error')
      this.releaseStatus.set(key, 'error')
    }
  }

  /** Fetch verified APK asset records referenced by a signed Zapstore release. */
  async loadAssets(release: ZapRelease, force = false) {
    const id = release.event.id
    const cached = untrack(() => ({ status: this.assetStatus.get(id), list: this.assets.get(id) ?? [] }))
    if (!force && (cached.status === 'ready' || cached.status === 'loading')) return cached.list
    untrack(() => this.assetStatus.set(id, 'loading'))
    try {
      const events = await readZapstore({ kinds: [ASSET_KIND], ids: release.assets, limit: release.assets.length })
      const matches = events.map((e) => parseAsset(e, release)).filter((a): a is ZapAsset => a !== undefined)
      this.assets.set(id, matches)
      this.assetStatus.set(id, 'ready')
      return matches
    } catch {
      this.assetStatus.set(id, 'error')
      return []
    }
  }

  /** Fetch all Zapstore listings signed by one publisher/signer for `/<npub>`. */
  async loadAuthor(signer: string, force = false) {
    const status = untrack(() => this.authorStatus.get(signer))
    if (!force && (status === 'ready' || status === 'loading')) return
    untrack(() => this.authorStatus.set(signer, 'loading'))
    try {
      const events = await readZapstore({ kinds: [SOFTWARE_KIND], authors: [signer], limit: 64 })
      const parsed = latestApps(events)
      this.rememberApps(parsed)
      this.authorApps.set(signer, parsed)
      this.authorStatus.set(signer, 'ready')
    } catch {
      this.authorStatus.set(signer, 'error')
    }
  }

  private load(delay: number) {
    this.cancelPending()
    const controller = (this.controller = new AbortController())
    const term = this.term
    const size = this.limit
    this.status = 'loading'
    this.timer = setTimeout(async () => {
      try {
        const queries = term
          ? [readZapstore({ kinds: [SOFTWARE_KIND], search: term, limit: size }, controller.signal)]
          : [
              readZapstore({ kinds: [SOFTWARE_KIND], limit: size }, controller.signal),
              readZapstore({ kinds: [SOFTWARE_KIND], authors: [DEFAULT_STARTING_POINT], limit: 32 }, controller.signal)
                .catch(() => []),
            ]
        const batches = await Promise.all(queries)
        if (controller.signal.aborted) return
        const byId = new Map<string, (typeof batches)[number][number]>()
        for (const batch of batches) for (const event of batch) byId.set(event.id, event)
        const events = [...byId.values()]
        const words = term.toLowerCase().split(/\s+/).filter(Boolean)
        const parsed = latestApps(events)
        this.rememberApps(parsed)
        this.apps = parsed.filter((app) => {
          const tags = app.event.tags.filter((t) => t[0] === 't').map((t) => t[1])
          const text = [app.name, app.id, app.summary, app.event.content, ...tags].join(' ').toLowerCase()
          return words.every((word) => text.includes(word))
        })
        this.more = batches[0].length >= size && size < MAX
        this.status = 'ready'
      } catch {
        if (!controller.signal.aborted) {
          this.apps = []
          this.status = 'error'
        }
      }
    }, delay)
  }
}

export const zapstore = new ZapstoreListing()
