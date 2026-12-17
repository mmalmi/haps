// NIP-22 (kind 1111) comments matching Zapstore's exact tag format
// (zapstore/webapp modules/apps/social-tags.ts) so comments interoperate across
// Iris App Store, Iris Games, zapstore.dev, and the Zapstore Android app.
// Also supports NIP-25 (kind 7) comment likes, NIP-09 (kind 5) unlikes/deletions,
// legacy Haps 30078 package/release comments, and strict social-graph filtering.
import type { Event, EventTemplate } from 'nostr-tools/pure'
import { APP_KIND, SOFTWARE_KIND, verifySigned } from './haps/model'
import { isCanonicalEventId } from './haps/validate'
import type { Relationship } from './social-graph-model'

export const COMMENT_KIND = 1111
export const REACTION_KIND = 7
export const DELETION_KIND = 5
export const MAX_COMMENT_LENGTH = 4000
export const MAX_RAW_COMMENTS = 400
export const MAX_RAW_REACTIONS = 2000
export const MAX_RAW_DELETIONS = 1000
const FUTURE_SLACK = 300
const SOFTWARE_KIND_STR = String(SOFTWARE_KIND)
const COMMENT_KIND_STR = String(COMMENT_KIND)
const REACTION_KIND_STR = String(REACTION_KIND)
const HEX_KEY = /^[0-9a-f]{64}$/

const POSITIVE_LIKE_CONTENT = new Set(['', '+', '❤️', '❤', '♥', '👍', '🤙', '🔥'])

export type CommentSort = 'top' | 'new'

export interface CommentAnchor {
  coordinate: string
  pubkey: string
  appId: string
}

export interface CommentParent {
  id: string
  pubkey: string
}

export interface ParsedComment {
  id: string
  pubkey: string
  createdAt: number
  content: string
  parentId?: string
  version?: string
  event: Event
}

export interface ParsedCommentLike {
  id: string
  pubkey: string
  targetId: string
  createdAt: number
  event: Event
}

export interface ParsedDeletion {
  id: string
  pubkey: string
  targetIds: string[]
  createdAt: number
}

export interface CommentLikeSummary {
  count: number
  likers: string[]
  likedByViewer: boolean
  viewerReactions: Array<{ id: string; createdAt: number }>
}

export interface CommentThreadItem {
  comment: ParsedComment
  replies: ParsedComment[]
}

export interface BuildThreadOptions {
  order?: CommentSort
  likes?: ReadonlyMap<string, CommentLikeSummary>
  proximityFor?: (pubkey: string) => number
}

export function appAnchor(pubkey: string, appId: string): CommentAnchor {
  if (!HEX_KEY.test(pubkey) || !appId.trim()) throw new Error('invalid comment anchor')
  return { coordinate: `${SOFTWARE_KIND_STR}:${pubkey}:${appId}`, pubkey, appId }
}

/**
 * Exact Zapstore NIP-22 comment tags on a kind 32267 software listing:
 * top-level comments target `A`/`K`/`P` + `a`/`k`/`p` + `i` (+ optional `v`);
 * replies keep the app root in `A`/`K`/`P` and point `e`/`k`/`p` at the parent comment.
 */
export function commentTags(anchor: CommentAnchor, parent?: CommentParent, version = ''): string[][] {
  const tags: string[][] = [
    ['A', anchor.coordinate],
    ['K', SOFTWARE_KIND_STR],
    ['P', anchor.pubkey],
    ...(parent
      ? [
          ['e', parent.id],
          ['k', COMMENT_KIND_STR],
          ['p', parent.pubkey],
        ]
      : [
          ['a', anchor.coordinate],
          ['k', SOFTWARE_KIND_STR],
          ['p', anchor.pubkey],
        ]),
    ['i', anchor.appId],
  ]
  if (!parent && version.trim()) tags.push(['v', version.trim().slice(0, 100)])
  return tags
}

export function buildCommentDraft(
  anchor: CommentAnchor,
  content: string,
  parent?: CommentParent,
  version = '',
  nowSeconds = Math.floor(Date.now() / 1000),
): EventTemplate {
  const body = content.trim()
  if (!body || body.length > MAX_COMMENT_LENGTH) {
    throw new Error(`Comment must be 1–${MAX_COMMENT_LENGTH} characters.`)
  }
  return {
    kind: COMMENT_KIND,
    created_at: nowSeconds,
    tags: commentTags(anchor, parent, version),
    content: body,
  }
}

/** NIP-25 like on a NIP-22 comment, matching Iris Games & nostreddit conventions. */
export function buildCommentLikeDraft(
  comment: { id: string; pubkey: string },
  nowSeconds = Math.floor(Date.now() / 1000),
): EventTemplate {
  if (!isCanonicalEventId(comment.id) || !HEX_KEY.test(comment.pubkey)) {
    throw new Error('Invalid comment target.')
  }
  return {
    kind: REACTION_KIND,
    created_at: nowSeconds,
    tags: [
      ['e', comment.id, '', comment.pubkey],
      ['p', comment.pubkey],
      ['k', COMMENT_KIND_STR],
    ],
    content: '+',
  }
}

/** NIP-09 deletion for unliking one or more of the viewer's own kind-7 reaction events. */
export function buildUnlikeDraft(
  reactions: ReadonlyArray<{ id: string; createdAt: number }>,
  nowSeconds = Math.floor(Date.now() / 1000),
): EventTemplate {
  const valid = reactions.filter((r) => isCanonicalEventId(r.id))
  if (!valid.length) throw new Error('No like event to remove.')
  const createdAt = Math.max(nowSeconds, ...valid.map((r) => r.createdAt))
  return {
    kind: DELETION_KIND,
    created_at: createdAt,
    tags: [...valid.map((r) => ['e', r.id]), ['k', REACTION_KIND_STR]],
    content: '',
  }
}

function tagValue(event: Event, name: string): string | undefined {
  const match = event.tags.find((t) => t[0] === name && typeof t[1] === 'string')
  return match?.[1]
}

function verifyBounded(
  event: Event,
  expectedKind: number,
  maxContent: number,
  maxTags: number,
  nowSec: number,
): Event | null {
  if (!event || event.kind !== expectedKind) return null
  if (!isCanonicalEventId(event.id) || !HEX_KEY.test(event.pubkey)) return null
  if (!Number.isSafeInteger(event.created_at) || event.created_at < 0 || event.created_at > nowSec + FUTURE_SLACK) {
    return null
  }
  if (typeof event.content !== 'string' || event.content.length > maxContent) return null
  if (!Array.isArray(event.tags) || event.tags.length > maxTags) return null
  for (const tag of event.tags) {
    if (!Array.isArray(tag) || tag.length > 16) return null
    for (const part of tag) {
      if (typeof part !== 'string' || part.length > 1024) return null
    }
  }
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
    return clean
  } catch {
    return null
  }
}

export function legacyHapsCoordinate(publisher: string, name: string): string {
  return `${APP_KIND}:${publisher}:haps/package/${name}`
}

/** Verify signature and check that a kind 1111 comment belongs to this app/release scope. */
export function parseComment(
  event: Event,
  coordinates: ReadonlySet<string>,
  releaseEventIds?: ReadonlySet<string>,
  nowSec = Math.floor(Date.now() / 1000),
): ParsedComment | null {
  const clean = verifyBounded(event, COMMENT_KIND, MAX_COMMENT_LENGTH, 64, nowSec)
  if (!clean) return null
  const content = clean.content.trim()
  if (!content || content.length > MAX_COMMENT_LENGTH) return null

  const rootCoord = tagValue(clean, 'A')
  const rootEvent = tagValue(clean, 'E')
  const matchesCoord = Boolean(rootCoord && coordinates.has(rootCoord))
  const matchesRelease = Boolean(rootEvent && releaseEventIds?.has(rootEvent))
  if (!matchesCoord && !matchesRelease) return null

  const parentKind = tagValue(clean, 'k')
  const parentEvent = tagValue(clean, 'e')
  const parentId =
    parentKind === COMMENT_KIND_STR && parentEvent && isCanonicalEventId(parentEvent) && parentEvent !== clean.id
      ? parentEvent
      : undefined
  const version = tagValue(clean, 'v')?.trim().slice(0, 100) || undefined

  return {
    id: clean.id,
    pubkey: clean.pubkey,
    createdAt: clean.created_at,
    content,
    parentId,
    version,
    event: clean,
  }
}

/** Verify signature and parse a positive NIP-25 like targeting a comment (last lowercase `e` tag). */
export function parseCommentLike(
  event: Event,
  knownCommentIds?: ReadonlySet<string>,
  nowSec = Math.floor(Date.now() / 1000),
): ParsedCommentLike | null {
  const clean = verifyBounded(event, REACTION_KIND, 64, 64, nowSec)
  if (!clean) return null
  if (!POSITIVE_LIKE_CONTENT.has(clean.content.trim())) return null

  const eTags = clean.tags.filter((t) => t[0] === 'e' && isCanonicalEventId(t[1]))
  const targetId = eTags.at(-1)?.[1]
  if (!targetId) return null
  if (knownCommentIds && !knownCommentIds.has(targetId)) return null

  return {
    id: clean.id,
    pubkey: clean.pubkey,
    targetId,
    createdAt: clean.created_at,
    event: clean,
  }
}

/** Verify signature and parse a NIP-09 deletion event referencing one or more event IDs. */
export function parseDeletion(
  event: Event,
  nowSec = Math.floor(Date.now() / 1000),
): ParsedDeletion | null {
  const clean = verifyBounded(event, DELETION_KIND, 1024, 128, nowSec)
  if (!clean) return null
  const targetIds = [
    ...new Set(clean.tags.filter((t) => t[0] === 'e' && isCanonicalEventId(t[1])).map((t) => t[1])),
  ]
  if (!targetIds.length) return null
  return {
    id: clean.id,
    pubkey: clean.pubkey,
    targetIds,
    createdAt: clean.created_at,
  }
}

export function buildDeletionTombstones(deletions: Iterable<ParsedDeletion>): Map<string, number> {
  const tombstones = new Map<string, number>()
  for (const del of deletions) {
    for (const targetId of del.targetIds) {
      const key = `${del.pubkey}:${targetId}`
      const prev = tombstones.get(key)
      if (prev === undefined || del.createdAt > prev) {
        tombstones.set(key, del.createdAt)
      }
    }
  }
  return tombstones
}

export function isDeletedByAuthor(
  pubkey: string,
  eventId: string,
  createdAt: number,
  tombstones: ReadonlyMap<string, number>,
): boolean {
  const deletedAt = tombstones.get(`${pubkey}:${eventId}`)
  return deletedAt !== undefined && deletedAt >= createdAt
}

/**
 * Filter active (non-deleted) comments to only authors allowed by the social graph,
 * also excluding replies whose known in-memory ancestor was filtered out.
 */
export function filterVisibleComments(
  comments: Iterable<ParsedComment>,
  tombstones: ReadonlyMap<string, number>,
  isAuthorAllowed: (pubkey: string) => boolean,
): ParsedComment[] {
  const activeById = new Map<string, ParsedComment>()
  for (const comment of comments) {
    if (!isDeletedByAuthor(comment.pubkey, comment.id, comment.createdAt, tombstones)) {
      activeById.set(comment.id, comment)
    }
  }

  const allowedMemo = new Map<string, boolean>()
  const check = (comment: ParsedComment): boolean => {
    const cached = allowedMemo.get(comment.id)
    if (cached !== undefined) return cached
    if (!isAuthorAllowed(comment.pubkey)) {
      allowedMemo.set(comment.id, false)
      return false
    }
    const seen = new Set<string>([comment.id])
    let parentId = comment.parentId
    while (parentId) {
      if (seen.has(parentId)) break
      seen.add(parentId)
      const parent = activeById.get(parentId)
      if (!parent) break
      if (!isAuthorAllowed(parent.pubkey)) {
        allowedMemo.set(comment.id, false)
        return false
      }
      parentId = parent.parentId
    }
    allowedMemo.set(comment.id, true)
    return true
  }

  const out: ParsedComment[] = []
  for (const comment of activeById.values()) {
    if (check(comment)) out.push(comment)
  }
  return out
}

/** Count unique active likes per comment strictly from non-overmuted in-graph likers. */
export function summarizeCommentLikes(
  likes: Iterable<ParsedCommentLike>,
  tombstones: ReadonlyMap<string, number>,
  isLikerAllowed: (pubkey: string) => boolean,
  viewerPubkey: string | null = null,
): Map<string, CommentLikeSummary> {
  const byTarget = new Map<
    string,
    { likers: Set<string>; viewerReactions: Array<{ id: string; createdAt: number }> }
  >()

  for (const like of likes) {
    if (isDeletedByAuthor(like.pubkey, like.id, like.createdAt, tombstones)) continue
    if (!isLikerAllowed(like.pubkey)) continue
    let bucket = byTarget.get(like.targetId)
    if (!bucket) {
      bucket = { likers: new Set<string>(), viewerReactions: [] }
      byTarget.set(like.targetId, bucket)
    }
    bucket.likers.add(like.pubkey)
    if (viewerPubkey && like.pubkey === viewerPubkey) {
      bucket.viewerReactions.push({ id: like.id, createdAt: like.createdAt })
    }
  }

  const result = new Map<string, CommentLikeSummary>()
  for (const [targetId, bucket] of byTarget) {
    const likers = [...bucket.likers]
    result.set(targetId, {
      count: likers.length,
      likers,
      likedByViewer: bucket.viewerReactions.length > 0,
      viewerReactions: bucket.viewerReactions,
    })
  }
  return result
}

/** Lower score means closer in the social graph (tie-breaker for equal like counts in Top order). */
export function commentProximityRank(
  relationship: Pick<Relationship, 'self' | 'isRoot' | 'follows' | 'friendsCount' | 'distance'>,
  isPublisher = false,
): number {
  if (relationship.self || isPublisher) return 0
  if (relationship.isRoot || relationship.follows) return 1
  if (relationship.friendsCount > 0 || relationship.distance === 2) return 2
  if (relationship.distance !== null && relationship.distance > 0) return relationship.distance
  return 99
}

/** Group verified comments into Top- or Newest-ordered threads with chronological replies. */
export function buildThread(
  comments: Iterable<ParsedComment>,
  options: BuildThreadOptions = {},
): CommentThreadItem[] {
  const order = options.order ?? 'top'
  const likes = options.likes
  const proximityFor = options.proximityFor

  const byId = new Map<string, ParsedComment>()
  for (const c of comments) byId.set(c.id, c)

  const roots: ParsedComment[] = []
  const repliesByRoot = new Map<string, ParsedComment[]>()

  const findRootId = (comment: ParsedComment): string | null => {
    let cur: ParsedComment | undefined = comment
    const seen = new Set<string>([comment.id])
    while (cur?.parentId) {
      if (seen.has(cur.parentId)) return null
      seen.add(cur.parentId)
      const parent = byId.get(cur.parentId)
      if (!parent) return null
      if (!parent.parentId) return parent.id
      cur = parent
    }
    return null
  }

  for (const comment of byId.values()) {
    const rootId = comment.parentId ? findRootId(comment) : null
    if (rootId) {
      const list = repliesByRoot.get(rootId) ?? []
      list.push(comment)
      repliesByRoot.set(rootId, list)
    } else {
      roots.push(comment)
    }
  }

  roots.sort((a, b) => {
    if (order === 'top') {
      const likesDiff = (likes?.get(b.id)?.count ?? 0) - (likes?.get(a.id)?.count ?? 0)
      if (likesDiff !== 0) return likesDiff
      if (proximityFor) {
        const proxDiff = proximityFor(a.pubkey) - proximityFor(b.pubkey)
        if (proxDiff !== 0) return proxDiff
      }
    }
    return b.createdAt - a.createdAt || a.id.localeCompare(b.id)
  })

  return roots.map((comment) => {
    const replies = (repliesByRoot.get(comment.id) ?? []).sort(
      (a, b) => a.createdAt - b.createdAt || a.id.localeCompare(b.id),
    )
    return { comment, replies }
  })
}
