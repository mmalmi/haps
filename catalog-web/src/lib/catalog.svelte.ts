// Catalog state: verified package heads, releases, claims and profiles.
// Relays and CDNs are untrusted transport; nothing enters this state without
// passing the Haps verifiers in ./haps.
import { SvelteMap } from 'svelte/reactivity'
import type { Event } from 'nostr-tools/pure'
import { latestClaims, parseClaim, FACT_SNAPSHOT_KIND, type Claim } from './haps/claims'
import {
  APP_KIND,
  isDeletedSoftwareEvent,
  isHapsHeadEvent,
  matchesPointer,
  newerEvent,
  SOFTWARE_KIND,
  verifyAnnouncement,
  verifyRelease,
  verifySigned,
  type Announcement,
  type Release,
  type ReleasePointer,
} from './haps/model'
import { compareVersions, isStable } from './haps/semver'
import { HapsValidationError, safeName, tagValue } from './haps/validate'
import { readEventAt } from './net/hashtree'
import { releaseIcon } from './icons'
import { osFamily } from './haps/platforms'
import { lookup } from './net/nostr'

export type ReleaseState =
  | { status: 'loading' }
  | { status: 'verified'; release: Release; source: 'hashtree' | 'nostr' }
  | { status: 'unavailable' }
  | { status: 'invalid'; reason: string }

export interface Profile {
  name?: string
  display_name?: string
  picture?: string
  nip05?: string
  about?: string
  created_at: number
}

export const packageKey = (author: string, name: string) => `${author}/${name}`
const FUTURE_SLACK = 600

export interface VersionGroup {
  version: ReleasePointer['version']
  pointers: ReleasePointer[]
}

/** Group pointers by version, newest first (stable and pre-release alike). */
export function versionGroups(announcement: Announcement): VersionGroup[] {
  const groups = new Map<string, VersionGroup>()
  for (const pointer of announcement.head.releases) {
    const group = groups.get(pointer.version.raw) ?? { version: pointer.version, pointers: [] }
    group.pointers.push(pointer)
    groups.set(pointer.version.raw, group)
  }
  return [...groups.values()].sort((a, b) => compareVersions(b.version, a.version))
}

/** The version Haps installs by default: the newest stable release, else the newest. */
export function latestGroup(announcement: Announcement): VersionGroup {
  const groups = versionGroups(announcement)
  return groups.find((group) => isStable(group.version)) ?? groups[0]
}

class Catalog {
  packages = new SvelteMap<string, Announcement>()
  releases = new SvelteMap<string, ReleaseState>()
  claims = new SvelteMap<string, Map<string, Claim>>()
  claimStatus = new SvelteMap<string, 'loading' | 'ready'>()
  profiles = new SvelteMap<string, Profile>()
  profileStatus = new SvelteMap<string, 'loading' | 'ready'>()
  indexStatus = $state<'idle' | 'loading' | 'ready'>('idle')
  packageStatus = new SvelteMap<string, 'loading' | 'ready'>()
  rejected = $state(0)
  /** App logo object URLs by package key; null when no signed release has one. */
  icons = new SvelteMap<string, string | null>()

  private latestHeads = new Map<string, Event>()
  private profileRequests = new Set<string>()
  private pendingProfiles = new Set<string>()
  private profileTimer: ReturnType<typeof setTimeout> | undefined
  private iconRequests = new Set<string>()
  private collisionRequests = new Set<string>()

  /** The newest version's signed desktop icon: Linux PNG/SVG first, then Windows ICO. */
  async loadIcon(announcement: Announcement) {
    const key = packageKey(announcement.author, announcement.name)
    if (this.iconRequests.has(key)) return
    this.iconRequests.add(key)
    const rank = (target: string) => ['Linux', 'Windows'].indexOf(osFamily(target))
    const candidates = latestGroup(announcement)
      .pointers.filter((p) => rank(p.target) >= 0)
      .sort((a, b) => rank(a.target) - rank(b.target) || Number(a.target.endsWith('-musl')) - Number(b.target.endsWith('-musl')))
      .slice(0, 2)
    for (const pointer of candidates) {
      await this.loadRelease(announcement, pointer)
      const state = this.releases.get(pointer.id)
      if (state?.status !== 'verified') continue
      try {
        const url = await releaseIcon(announcement.head.payload, state.release)
        if (url) return void this.icons.set(key, url)
      } catch {
        // A missing or malformed icon falls back to the monogram.
      }
    }
    this.icons.set(key, null)
  }

  ingestHead(event: Event) {
    if (event.kind !== SOFTWARE_KIND || event.created_at > Date.now() / 1000 + FUTURE_SLACK) return
    const isHead = isHapsHeadEvent(event)
    const isDeleted = isDeletedSoftwareEvent(event)
    if (!isHead && !isDeleted) return
    let name: string
    try {
      name = tagValue(event.tags, 'd')
      safeName(name)
    } catch {
      if (isHead) this.rejected++
      return
    }
    const key = packageKey(event.pubkey, name)
    const prev = this.latestHeads.get(key)
    if (prev && !newerEvent(event, prev)) return

    if (isDeleted) {
      try {
        verifySigned(event)
      } catch {
        this.rejected++
        return
      }
      this.latestHeads.set(key, event)
      this.packages.delete(key)
      return
    }

    let announcement: Announcement
    try {
      announcement = verifyAnnouncement(event)
    } catch {
      this.rejected++
      return
    }
    this.latestHeads.set(key, event)
    this.packages.set(key, announcement)
  }

  /** Every direct Haps package head the relays return. */
  async loadIndex() {
    if (this.indexStatus !== 'idle') return
    this.indexStatus = 'loading'
    await lookup([{ kinds: [SOFTWARE_KIND], '#t': ['haps'], limit: 1000 }], {
      timeoutMs: 10000,
      settle: { sources: 3, graceMs: 400 },
      onEvent: (event) => this.ingestHead(event),
    })
    this.indexStatus = 'ready'
  }

  /** Targeted check for other publishers using the same Haps package name. */
  async loadNameCollisions(name: string) {
    if (this.indexStatus === 'ready' || this.collisionRequests.has(name)) return
    this.collisionRequests.add(name)
    await lookup([{ kinds: [SOFTWARE_KIND], '#d': [name], '#t': ['haps'], limit: 20 }], {
      timeoutMs: 5000,
      settle: { sources: 3, graceMs: 350 },
      onEvent: (event) => this.ingestHead(event),
    })
  }

  /** A shared link must work without the global listing. */
  async loadPackage(author: string, name?: string) {
    const key = name ? packageKey(author, name) : author
    if (this.packageStatus.get(key)) return
    this.packageStatus.set(key, 'loading')
    await lookup([{ kinds: [SOFTWARE_KIND], authors: [author], ...(name ? { '#d': [name] } : {}), limit: 200 }], {
      timeoutMs: 6000,
      settle: { sources: 3, graceMs: 350 },
      onEvent: (event) => this.ingestHead(event),
    })
    this.packageStatus.set(key, 'ready')
  }

  /** Fetch and verify the signed release a head points to (PackageHead::verify_release). */
  async loadRelease(announcement: Announcement, pointer: ReleasePointer) {
    const current = this.releases.get(pointer.id)
    if (current && current.status !== 'unavailable') return
    this.releases.set(pointer.id, { status: 'loading' })
    const accept = (event: Event | null | undefined, source: 'hashtree' | 'nostr') => {
      if (!event) return false
      const release = verifyRelease(event)
      if (!matchesPointer(pointer, release, announcement.author, announcement.name)) {
        throw new HapsValidationError('package head and signed release disagree')
      }
      this.releases.set(pointer.id, { status: 'verified', release, source })
      return true
    }
    try {
      if (accept(await readEventAt(announcement.head.payload, pointer.cid), 'hashtree')) return
    } catch (error) {
      if (error instanceof SyntaxError || error instanceof HapsValidationError) {
        this.releases.set(pointer.id, { status: 'invalid', reason: (error as Error).message })
        return
      }
      // Fall back to relays below; the Hashtree mirror may be incomplete.
    }
    const [event] = await lookup([{ ids: [pointer.id], kinds: [APP_KIND] }], {
      timeoutMs: 5000,
      settle: { ids: true, sources: 2, graceMs: 250 },
    })
    try {
      if (accept(event, 'nostr')) return
      this.releases.set(pointer.id, { status: 'unavailable' })
    } catch (error) {
      this.releases.set(pointer.id, { status: 'invalid', reason: (error as Error).message })
    }
  }

  /** Signed claims about exact releases: audits, vouches, source reviews and warnings. */
  async loadClaims(releaseIds: string[]) {
    const wanted = releaseIds.filter((id) => !this.claimStatus.get(id))
    if (!wanted.length) return
    for (const id of wanted) this.claimStatus.set(id, 'loading')
    const events = await lookup(
      [
        { kinds: [FACT_SNAPSHOT_KIND], '#d': wanted },
        { kinds: [APP_KIND], '#d': wanted.map((id) => `haps/attestation/${id}`) },
      ],
      { timeoutMs: 6000, settle: { sources: 3, graceMs: 400 } },
    )
    const parsed: Claim[] = []
    for (const event of events) {
      try {
        const claim = parseClaim(event)
        if (wanted.includes(claim.release) && event.created_at <= Date.now() / 1000 + 300) parsed.push(claim)
      } catch {
        // Other fact profiles and malformed claims never count.
      }
    }
    const latest = latestClaims([...wanted.flatMap((id) => [...(this.claims.get(id)?.values() ?? [])]), ...parsed])
    for (const id of wanted) {
      this.claims.set(id, latest.get(id) ?? new Map())
      this.claimStatus.set(id, 'ready')
    }
  }

  loadProfiles(pubkeys: Iterable<string>, options: { immediate?: boolean } = {}) {
    let added = false
    for (const key of pubkeys) {
      if (!/^[0-9a-f]{64}$/.test(key) || this.profileRequests.has(key)) continue
      this.profileRequests.add(key)
      this.profileStatus.set(key, 'loading')
      this.pendingProfiles.add(key)
      added = true
    }
    if (options.immediate && this.pendingProfiles.size > 0) {
      clearTimeout(this.profileTimer)
      this.profileTimer = undefined
      void this.flushProfiles()
      return
    }
    if (!added || this.profileTimer !== undefined) return
    this.profileTimer = setTimeout(() => {
      this.profileTimer = undefined
      void this.flushProfiles()
    }, 25)
  }

  private async flushProfiles() {
    const wanted = [...this.pendingProfiles]
    this.pendingProfiles.clear()
    if (!wanted.length) return
    const chunks: string[][] = []
    for (let i = 0; i < wanted.length; i += 100) chunks.push(wanted.slice(i, i + 100))
    await Promise.all(
      chunks.map(async (authors) => {
        try {
          await lookup([{ kinds: [0], authors }], {
            timeoutMs: 5000,
            settle: { sources: 3, graceMs: 350 },
            onEvent: (event) => {
              if (event.kind !== 0) return
              try {
                verifySigned(event)
              } catch {
                return
              }
              const old = this.profiles.get(event.pubkey)
              if (old && old.created_at >= event.created_at) return
              try {
                const content = JSON.parse(event.content)
                if (!content || typeof content !== 'object') return
                const text = (value: unknown, max: number) =>
                  typeof value === 'string' && value.trim() ? value.trim().slice(0, max) : undefined
                const picture = text(content.picture, 2048)
                this.profiles.set(event.pubkey, {
                  name: text(content.name, 100),
                  display_name: text(content.display_name ?? content.displayName, 100),
                  picture: picture && /^https:\/\//.test(picture) ? picture : undefined,
                  nip05: text(content.nip05, 200),
                  about: text(content.about, 500),
                  created_at: event.created_at,
                })
              } catch {
                // Ignore malformed profiles.
              }
            },
          })
        } finally {
          for (const key of authors) this.profileStatus.set(key, 'ready')
        }
      }),
    )
  }
}

export const catalog = new Catalog()
