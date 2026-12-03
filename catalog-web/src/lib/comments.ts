// NIP-22 (kind 1111) comments matching Zapstore's exact tag format
// (zapstore/webapp modules/apps/social-tags.ts) so comments interoperate across
// Iris App Store, zapstore.dev, and the Zapstore Android app. Also reads legacy Haps
// 30078 package/release comments.
import type { Event, EventTemplate } from 'nostr-tools/pure'
import { APP_KIND, SOFTWARE_KIND, verifySigned } from './haps/model'
import { isCanonicalEventId } from './haps/validate'

export const COMMENT_KIND = 1111
export const MAX_COMMENT_LENGTH = 4000
const FUTURE_SLACK = 300
const SOFTWARE_KIND_STR = String(SOFTWARE_KIND)
const COMMENT_KIND_STR = String(COMMENT_KIND)
const HEX_KEY = /^[0-9a-f]{64}$/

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

export interface CommentThreadItem {
  comment: ParsedComment
  replies: ParsedComment[]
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

function tagValue(event: Event, name: string): string | undefined {
  const match = event.tags.find((t) => t[0] === name && typeof t[1] === 'string')
  return match?.[1]
}

export function legacyHapsCoordinate(publisher: string, name: string): string {
  return `${APP_KIND}:${publisher}:haps/package/${name}`
}

/** Verify signature and check that a kind 1111 comment belongs to this app/release scope. */
export function parseComment(
  event: Event,
  coordinates: ReadonlySet<string>,
  releaseEventIds?: ReadonlySet<string>,
): ParsedComment | null {
  if (event.kind !== COMMENT_KIND) return null
  if (event.created_at > Math.floor(Date.now() / 1000) + FUTURE_SLACK) return null
  const content = event.content.trim()
  if (!content || content.length > MAX_COMMENT_LENGTH) return null
  if (event.tags.length > 64) return null

  const rootCoord = tagValue(event, 'A')
  const rootEvent = tagValue(event, 'E')
  const matchesCoord = Boolean(rootCoord && coordinates.has(rootCoord))
  const matchesRelease = Boolean(rootEvent && releaseEventIds?.has(rootEvent))
  if (!matchesCoord && !matchesRelease) return null

  try {
    verifySigned(event)
  } catch {
    return null
  }

  const parentKind = tagValue(event, 'k')
  const parentEvent = tagValue(event, 'e')
  const parentId =
    parentKind === COMMENT_KIND_STR && parentEvent && isCanonicalEventId(parentEvent) && parentEvent !== event.id
      ? parentEvent
      : undefined
  const version = tagValue(event, 'v')?.trim().slice(0, 100) || undefined

  return {
    id: event.id,
    pubkey: event.pubkey,
    createdAt: event.created_at,
    content,
    parentId,
    version,
    event,
  }
}

/** Group verified comments into newest-first top-level threads with chronological replies. */
export function buildThread(comments: Iterable<ParsedComment>): CommentThreadItem[] {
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

  roots.sort((a, b) => b.createdAt - a.createdAt || a.id.localeCompare(b.id))
  return roots.map((comment) => {
    const replies = (repliesByRoot.get(comment.id) ?? []).sort((a, b) => a.createdAt - b.createdAt || a.id.localeCompare(b.id))
    return { comment, replies }
  })
}
