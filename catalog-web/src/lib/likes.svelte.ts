// NIP-25 (kind 7) public package likes on addressable kind-32267 listings (`32267:<publisher>:<id>`),
// paired with NIP-09 (kind 5) unlikes, strictly filtered and counted within the viewer's
// non-overmuted social graph (matching Iris Games and nostreddit).
import type { Event, EventTemplate } from 'nostr-tools/pure'
import { accounts } from './accounts.svelte'
import {
  buildDeletionTombstones,
  buildUnlikeDraft,
  COMMENT_KIND,
  DELETION_KIND,
  isDeletedByAuthor,
  parseDeletion,
  REACTION_KIND,
  type ParsedDeletion,
} from './comments'
import { SOFTWARE_KIND, verifySigned } from './haps/model'
import { isCanonicalEventId } from './haps/validate'
import { lookup, publishEvent } from './net/nostr'
import { inNetwork } from './relationships'
import { social, type Relationship } from './social.svelte'

const FUTURE_SLACK = 300
const SOFTWARE_KIND_STR = String(SOFTWARE_KIND)
const COMMENT_KIND_STR = String(COMMENT_KIND)
const HEX_KEY = /^[0-9a-f]{64}$/
const POSITIVE_LIKE_CONTENT = new Set(['', '+', '❤️', '❤', '♥', '👍', '🤙', '🔥'])
const MAX_RAW_LIKES = 4000
const MAX_RAW_DELETIONS = 2000
const DAY_SECONDS = 86_400

export const PUBLIC_LIKE_ACK_KEY = 'haps-catalog.public-like-ack.v1'
export const LIKE_SCORE_WEIGHT = 1.6
export const LIKE_SCORE_CAP = 6.4

export interface PackageLikeTarget {
  publisher: string
  appId: string
  eventId?: string
}

export interface ParsedPackageLike {
  id: string
  pubkey: string
  coordinate: string
  createdAt: number
  event: Event
}

export interface PackageLikeSummary {
  count: number
  likers: string[]
  likedByViewer: boolean
  viewerReactions: Array<{ id: string; createdAt: number }>
}

export function packageLikeCoordinate(publisher: string, appId: string): string {
  const pub = publisher.toLowerCase()
  const id = appId.trim()
  if (!HEX_KEY.test(pub) || !id) throw new Error('invalid package like target')
  return `${SOFTWARE_KIND_STR}:${pub}:${id}`
}

export function parsePackageLikeCoordinate(coordinate: string): { publisher: string; appId: string } | null {
  if (typeof coordinate !== 'string') return null
  const first = coordinate.indexOf(':')
  if (first === -1) return null
  const second = coordinate.indexOf(':', first + 1)
  if (second === -1) return null
  const kind = coordinate.slice(0, first)
  const publisher = coordinate.slice(first + 1, second)
  const appId = coordinate.slice(second + 1).trim()
  if (kind !== SOFTWARE_KIND_STR || !HEX_KEY.test(publisher) || !appId || appId.length > 256) return null
  return { publisher, appId }
}

export function buildPackageLikeDraft(
  target: PackageLikeTarget,
  nowSeconds = Math.floor(Date.now() / 1000),
): EventTemplate {
  const coordinate = packageLikeCoordinate(target.publisher, target.appId)
  const pub = target.publisher.toLowerCase()
  const tags: string[][] = [['a', coordinate]]
  if (target.eventId && isCanonicalEventId(target.eventId)) {
    tags.push(['e', target.eventId, '', pub])
  }
  tags.push(['p', pub], ['k', SOFTWARE_KIND_STR])
  return {
    kind: REACTION_KIND,
    created_at: nowSeconds,
    tags,
    content: '+',
  }
}

export const buildPackageUnlikeDraft = buildUnlikeDraft

export function parsePackageLike(
  event: Event,
  knownCoordinates?: ReadonlySet<string>,
  nowSec = Math.floor(Date.now() / 1000),
): ParsedPackageLike | null {
  if (!event || event.kind !== REACTION_KIND) return null
  if (!isCanonicalEventId(event.id) || !HEX_KEY.test(event.pubkey)) return null
  if (!Number.isSafeInteger(event.created_at) || event.created_at < 0 || event.created_at > nowSec + FUTURE_SLACK) {
    return null
  }
  if (typeof event.content !== 'string' || event.content.length > 64) return null
  if (!POSITIVE_LIKE_CONTENT.has(event.content.trim())) return null
  if (!Array.isArray(event.tags) || event.tags.length > 64) return null
  for (const tag of event.tags) {
    if (!Array.isArray(tag) || tag.length > 16) return null
    for (const part of tag) {
      if (typeof part !== 'string' || part.length > 1024) return null
    }
  }
  if (event.tags.some((t) => t[0] === 'k' && t[1] === COMMENT_KIND_STR)) return null

  const aTags = event.tags
    .filter((t) => t[0] === 'a' && typeof t[1] === 'string' && parsePackageLikeCoordinate(t[1]) !== null)
    .map((t) => t[1])
  const coordinate = aTags.at(-1)
  if (!coordinate) return null
  if (knownCoordinates && !knownCoordinates.has(coordinate)) return null

  const clean: Event = {
    id: event.id,
    pubkey: event.pubkey,
    created_at: event.created_at,
    kind: event.kind,
    tags: event.tags.map((t) => t.slice()),
    content: event.content,
    sig: event.sig,
  }
  try {
    verifySigned(clean)
  } catch {
    return null
  }
  return {
    id: clean.id,
    pubkey: clean.pubkey,
    coordinate,
    createdAt: clean.created_at,
    event: clean,
  }
}

export function summarizePackageLikes(
  likes: Iterable<ParsedPackageLike>,
  tombstones: ReadonlyMap<string, number>,
  isLikerAllowed: (pubkey: string) => boolean,
  viewerPubkey: string | null = null,
): Map<string, PackageLikeSummary> {
  const byCoord = new Map<
    string,
    { likers: Set<string>; viewerReactions: Array<{ id: string; createdAt: number }> }
  >()
  for (const like of likes) {
    if (isDeletedByAuthor(like.pubkey, like.id, like.createdAt, tombstones)) continue
    if (!isLikerAllowed(like.pubkey)) continue
    let bucket = byCoord.get(like.coordinate)
    if (!bucket) {
      bucket = { likers: new Set<string>(), viewerReactions: [] }
      byCoord.set(like.coordinate, bucket)
    }
    bucket.likers.add(like.pubkey)
    if (viewerPubkey && like.pubkey === viewerPubkey) {
      bucket.viewerReactions.push({ id: like.id, createdAt: like.createdAt })
    }
  }
  const out = new Map<string, PackageLikeSummary>()
  for (const [coordinate, bucket] of byCoord) {
    const likers = [...bucket.likers]
    out.set(coordinate, {
      count: likers.length,
      likers,
      likedByViewer: bucket.viewerReactions.length > 0,
      viewerReactions: bucket.viewerReactions,
    })
  }
  return out
}

/** Logarithmic, capped popularity boost matching Iris Games (`1.6 * log2(1 + likes)`, capped at `6.4`). */
export function popularityLift(likeCount: number): number {
  if (!Number.isFinite(likeCount) || likeCount <= 0) return 0
  return Math.min(LIKE_SCORE_CAP, Math.log2(1 + likeCount) * LIKE_SCORE_WEIGHT)
}

export interface RankableCatalogItem {
  key: string
  author: string
  name: string
  updatedAt: number
}

/**
 * Rank catalog apps by social-graph proximity tier (`inNetwork` first), then
 * freshness + verified in-graph like popularity boost (with deterministic tie-break).
 * When all items have 0 likes, reduces identically to `inNetwork` then newest-first.
 */
export function rankCatalogItems<T extends RankableCatalogItem>(
  items: readonly T[],
  relationshipFor: (author: string) => Relationship,
  likesFor: (author: string, name: string) => number,
  nowSec = Math.floor(Date.now() / 1000),
): T[] {
  return items
    .map((item) => {
      const rel = relationshipFor(item.author)
      const near = inNetwork(rel) ? 0 : 1
      const deprioritized = !rel.self && !rel.isRoot && (rel.muted || rel.overmuted)
      const ageDays = item.updatedAt > 0 ? Math.max(0, (nowSec - item.updatedAt) / DAY_SECONDS) : 30
      const freshness = item.updatedAt > 0 ? 3.2 * Math.pow(0.5, ageDays / 14) : 0.6
      const likes = deprioritized ? 0 : likesFor(item.author, item.name)
      const score = freshness + popularityLift(likes)
      return { item, near, score }
    })
    .sort((x, y) => x.near - y.near || y.score - x.score || y.item.updatedAt - x.item.updatedAt || x.item.key.localeCompare(y.item.key))
    .map((x) => x.item)
}

function readAckedPubkeys(): Set<string> {
  try {
    const raw = globalThis.localStorage?.getItem(PUBLIC_LIKE_ACK_KEY)
    if (!raw) return new Set()
    const parsed = JSON.parse(raw)
    if (Array.isArray(parsed)) {
      return new Set(parsed.filter((v): v is string => typeof v === 'string' && HEX_KEY.test(v)))
    }
  } catch {
    /* Storage optional. */
  }
  return new Set()
}

let viewerSeenLikeFor: string | null = null

export function acknowledgePublicLike(viewer: string | null): void {
  if (!viewer || !HEX_KEY.test(viewer)) return
  viewerSeenLikeFor = viewer
  try {
    const set = readAckedPubkeys()
    if (set.has(viewer)) return
    set.add(viewer)
    globalThis.localStorage?.setItem(PUBLIC_LIKE_ACK_KEY, JSON.stringify([...set].slice(-16)))
  } catch {
    /* Storage optional. */
  }
}

export function needsPublicLikeConfirm(viewer: string | null, extraKnownLiked = false): boolean {
  if (!viewer || !HEX_KEY.test(viewer)) return false
  if (extraKnownLiked || viewerSeenLikeFor === viewer) return false
  return !readAckedPubkeys().has(viewer)
}

class PackageLikesStore {
  version = $state(0)
  busyCoords = $state.raw<Set<string>>(new Set())

  private rawLikes = new Map<string, ParsedPackageLike>()
  private rawDeletions = new Map<string, ParsedDeletion>()
  private ownReactionTime = new Map<string, number>()
  private queriedCoords = new Set<string>()
  private queriedDelIds = new Set<string>()
  private pendingCoords = new Set<string>()
  private queryTimer: ReturnType<typeof setTimeout> | undefined
  private delTimer: ReturnType<typeof setTimeout> | undefined

  private get tombstones(): Map<string, number> {
    void this.version
    return buildDeletionTombstones(this.rawDeletions.values())
  }

  private get summaries(): Map<string, PackageLikeSummary> {
    void this.version
    void social.version
    const viewer = accounts.active
    const map = summarizePackageLikes(
      this.rawLikes.values(),
      this.tombstones,
      (pk) => social.isAuthorVisible(pk, false),
      viewer,
    )
    if (viewer) {
      for (const summary of map.values()) {
        if (summary.likedByViewer) {
          acknowledgePublicLike(viewer)
          break
        }
      }
    }
    return map
  }

  summary(publisher: string, appId: string): PackageLikeSummary | undefined {
    try {
      const coord = packageLikeCoordinate(publisher, appId)
      return this.summaries.get(coord)
    } catch {
      return undefined
    }
  }

  count(publisher: string, appId: string): number {
    return this.summary(publisher, appId)?.count ?? 0
  }

  isBusy(publisher: string, appId: string): boolean {
    try {
      return this.busyCoords.has(packageLikeCoordinate(publisher, appId))
    } catch {
      return false
    }
  }

  observe(targets: Iterable<{ publisher: string; appId: string }>) {
    let added = false
    for (const target of targets) {
      try {
        const coord = packageLikeCoordinate(target.publisher, target.appId)
        if (this.queriedCoords.has(coord) || this.pendingCoords.has(coord)) continue
        this.pendingCoords.add(coord)
        added = true
      } catch {
        /* Ignore invalid coordinates. */
      }
    }
    if (!added || this.queryTimer !== undefined) return
    this.queryTimer = setTimeout(() => {
      this.queryTimer = undefined
      void this.flushQueries()
    }, 90)
  }

  private ingestLike(event: Event, known?: ReadonlySet<string>): boolean {
    if (this.rawLikes.has(event.id) || this.rawLikes.size >= MAX_RAW_LIKES) return false
    const parsed = parsePackageLike(event, known)
    if (!parsed) return false
    this.rawLikes.set(parsed.id, parsed)
    if (accounts.active && parsed.pubkey === accounts.active) {
      const k = `${parsed.pubkey}:${parsed.coordinate}`
      this.ownReactionTime.set(k, Math.max(this.ownReactionTime.get(k) ?? 0, parsed.createdAt))
    }
    void social.loadSubjects([parsed.pubkey])
    this.scheduleDeletionFetch()
    return true
  }

  private ingestDeletion(event: Event): boolean {
    if (this.rawDeletions.has(event.id) || this.rawDeletions.size >= MAX_RAW_DELETIONS) return false
    const parsed = parseDeletion(event)
    if (!parsed) return false
    this.rawDeletions.set(parsed.id, parsed)
    return true
  }

  private async flushQueries() {
    const batch = [...this.pendingCoords].slice(0, 100)
    for (const coord of batch) {
      this.pendingCoords.delete(coord)
      this.queriedCoords.add(coord)
    }
    if (!batch.length) return
    const known = new Set(batch)
    await lookup([{ kinds: [REACTION_KIND], '#a': batch, limit: 500 }], {
      timeoutMs: 6000,
      settle: { sources: 3, graceMs: 400 },
      onEvent: (ev) => {
        if (this.ingestLike(ev, known)) this.version++
      },
    })
    if (this.pendingCoords.size > 0 && this.queryTimer === undefined) {
      this.queryTimer = setTimeout(() => {
        this.queryTimer = undefined
        void this.flushQueries()
      }, 90)
    }
  }

  private scheduleDeletionFetch() {
    if (this.delTimer !== undefined) return
    this.delTimer = setTimeout(() => {
      this.delTimer = undefined
      const ids: string[] = []
      for (const like of this.rawLikes.values()) {
        if (!this.queriedDelIds.has(like.id)) {
          ids.push(like.id)
          this.queriedDelIds.add(like.id)
          if (ids.length >= 120) break
        }
      }
      if (!ids.length) return
      void lookup([{ kinds: [DELETION_KIND], '#e': ids, limit: 200 }], {
        timeoutMs: 5000,
        settle: { sources: 3, graceMs: 350 },
        onEvent: (ev) => {
          if (this.ingestDeletion(ev)) this.version++
        },
      })
    }, 180)
  }

  async toggle(target: PackageLikeTarget): Promise<'liked' | 'unliked'> {
    const viewer = accounts.active
    if (!viewer) throw new Error('Sign in with Nostr to like apps.')
    const coord = packageLikeCoordinate(target.publisher, target.appId)
    if (this.busyCoords.has(coord)) throw new Error('Like update already in progress.')

    const nextBusy = new Set(this.busyCoords)
    nextBusy.add(coord)
    this.busyCoords = nextBusy
    const reactKey = `${viewer}:${coord}`

    try {
      const existing = this.summaries.get(coord)
      if (existing?.likedByViewer && existing.viewerReactions.length > 0) {
        const nowSec = Math.max(Math.floor(Date.now() / 1000), this.ownReactionTime.get(reactKey) ?? 0)
        const event = await accounts.signEvent(buildPackageUnlikeDraft(existing.viewerReactions, nowSec))
        await publishEvent(event)
        this.ownReactionTime.set(reactKey, event.created_at)
        if (this.ingestDeletion(event)) this.version++
        return 'unliked'
      } else {
        const nowSec = Math.max(Math.floor(Date.now() / 1000), (this.ownReactionTime.get(reactKey) ?? 0) + 1)
        const event = await accounts.signEvent(buildPackageLikeDraft(target, nowSec))
        await publishEvent(event)
        this.ownReactionTime.set(reactKey, event.created_at)
        acknowledgePublicLike(viewer)
        if (this.ingestLike(event)) this.version++
        return 'liked'
      }
    } finally {
      const cleaned = new Set(this.busyCoords)
      cleaned.delete(coord)
      this.busyCoords = cleaned
    }
  }
}

export const packageLikes = new PackageLikesStore()
