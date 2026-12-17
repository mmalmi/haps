// Pure social graph projection model (no DOM or Worker dependencies).
// Adapted from nostreddit's graph-model.ts and iris-social's socialGraphProfileQuery.ts.
import type { SocialGraph } from 'nostr-social-graph'
import { PUBLIC_MOBILE_MIN_USERS } from 'nostr-social-graph/hashtreeSnapshot'
import provenance from '../../public/socialGraphSnapshot.provenance.json'

export const snapshotRoot = provenance.root
export const snapshotHash = provenance.snapshot.sha256
export const snapshotUsers = provenance.snapshot.users

/** Haps' nearest-distance overmute rule (src/trust.rs, Iris feeds). */
export const OVERMUTE_THRESHOLD = 3
export const MAX_VISIBLE_FOLLOW_DISTANCE = 5
export const UNKNOWN_FOLLOW_DISTANCE = 1000

const HEX_PUBKEY = /^[0-9a-f]{64}$/
const FRIENDS_PREVIEW_LIMIT = 12
const KNOWN_FOLLOWERS_SAMPLE_LIMIT = 6

export type ConnectionKind = 'followers' | 'following'

export interface Relationship {
  /** Subject is the signed-in viewer. */
  self: boolean
  /** Subject is the active discovery root (e.g. center of public graph when anonymous). */
  isRoot: boolean
  /** Effective root follows the subject directly. */
  follows: boolean
  /** Viewer (or effective root when anonymous) publicly mutes the subject. */
  muted: boolean
  /** Shortest follow distance from the effective root (0..N), or null if unreachable. */
  distance: number | null
  /** Top usable accounts followed by effective root who follow this subject (sorted by popularity). */
  friends: string[]
  /** Total usable accounts followed by effective root who follow this subject. */
  friendsCount: number
  /** Usable accounts followed by effective root who publicly mute this subject. */
  friendMuters: string[]
  /** Known followers count from the graph (usable accounts), or null before graph is ready. */
  followersCount: number | null
  /** Known following count from the subject's follow list, or null when not loaded. */
  followingCount: number | null
  /** Whether the subject follows the signed-in viewer. */
  followsViewer: boolean
  /** Sample of known followers (friends first, then closest/most-followed) for avatar stacks. */
  knownFollowersSample: string[]
  /** nostr-social-graph verdict at threshold 3, matching Haps. */
  overmuted: boolean
  /** True when projecting from the public social graph rather than a personal follow graph. */
  publicGraph: boolean
}

export interface ConnectionsResult {
  subject: string
  kind: ConnectionKind
  pubkeys: string[]
  total: number
  known: boolean
}

export function emptyRelationship(subject: string, viewer: string | null, publicGraph: boolean): Relationship {
  return {
    self: viewer !== null && subject === viewer,
    isRoot: subject === (viewer ?? snapshotRoot),
    follows: false,
    muted: false,
    distance: null,
    friends: [],
    friendsCount: 0,
    friendMuters: [],
    followersCount: null,
    followingCount: null,
    followsViewer: false,
    knownFollowersSample: [],
    overmuted: false,
    publicGraph,
  }
}

/**
 * Whether an author is visible in social-graph-filtered surfaces (matches Iris Games & nostreddit):
 * - Always allows the signed-in viewer (`self`).
 * - Always hides directly muted authors.
 * - Allows `isOfficial` (e.g. a package's own publisher in its thread) unless directly muted.
 * - Allows the active discovery root and direct follows (unless directly muted).
 * - Hides overmuted authors and authors outside the social graph (beyond `maxDistance`).
 */
export function isAuthorVisible(
  relationship: Pick<Relationship, 'self' | 'muted' | 'isRoot' | 'follows' | 'overmuted' | 'distance'>,
  isOfficial = false,
  maxDistance = MAX_VISIBLE_FOLLOW_DISTANCE,
): boolean {
  if (relationship.self) return true
  if (relationship.muted) return false
  if (isOfficial) return true
  if (relationship.isRoot || relationship.follows) return true
  if (relationship.overmuted) return false
  return relationship.distance !== null && relationship.distance <= maxDistance
}

export function discoveryGraphMinimum(embeddedUsers = 0): number {
  return Math.max(PUBLIC_MOBILE_MIN_USERS, Math.ceil(embeddedUsers / 2))
}

/**
 * Use the signed-in viewer as root once they have at least one follow (or are the
 * snapshot root themselves); otherwise fall back to the public social graph root,
 * matching nostreddit's discoveryRoot.
 */
export function discoveryRoot(graph: SocialGraph, viewer: string | null): string {
  if (!viewer || !HEX_PUBKEY.test(viewer)) return snapshotRoot
  if (viewer === snapshotRoot) return viewer
  const { ids } = graph.getInternalData()
  return ids.has(viewer) && graph.getFollowedByUser(viewer).size > 0 ? viewer : snapshotRoot
}

function followerRank(graph: SocialGraph, key: string): number {
  const { ids } = graph.getInternalData()
  return ids.has(key) ? graph.followerCount(key) : 0
}

function followDistanceOrInf(graph: SocialGraph, key: string): number {
  const { ids } = graph.getInternalData()
  if (!ids.has(key)) return UNKNOWN_FOLLOW_DISTANCE
  const d = graph.getFollowDistance(key)
  return d < UNKNOWN_FOLLOW_DISTANCE ? d : UNKNOWN_FOLLOW_DISTANCE
}

function sortByPopularity(graph: SocialGraph, keys: string[]): string[] {
  const ranks = new Map<string, number>()
  for (const key of keys) ranks.set(key, followerRank(graph, key))
  return keys.sort((a, b) => (ranks.get(b) ?? 0) - (ranks.get(a) ?? 0) || (a < b ? -1 : a > b ? 1 : 0))
}

function sortByProximityThenPopularity(graph: SocialGraph, keys: string[], preferred: ReadonlySet<string>): string[] {
  const meta = new Map<string, { pref: number; dist: number; rank: number }>()
  for (const key of keys) {
    meta.set(key, {
      pref: preferred.has(key) ? 0 : 1,
      dist: followDistanceOrInf(graph, key),
      rank: followerRank(graph, key),
    })
  }
  return keys.sort((a, b) => {
    const ma = meta.get(a)!
    const mb = meta.get(b)!
    return ma.pref - mb.pref || ma.dist - mb.dist || mb.rank - ma.rank || (a < b ? -1 : a > b ? 1 : 0)
  })
}

/**
 * Compute a read-only Relationship projection without allocating IDs for unknown keys.
 */
export function computeRelationship(
  graph: SocialGraph,
  subject: string,
  viewer: string | null,
  effectiveRoot = graph.getRoot(),
): Relationship {
  const publicGraph = !viewer || effectiveRoot !== viewer
  if (!HEX_PUBKEY.test(subject)) return emptyRelationship(subject, viewer, publicGraph)

  const { ids } = graph.getInternalData()
  const known = ids.has(subject)
  const viewerKnown = viewer !== null && ids.has(viewer)
  const rootKnown = ids.has(effectiveRoot)
  const muteOwner = viewer ?? effectiveRoot
  const muteOwnerKnown = viewer !== null ? viewerKnown : rootKnown
  const mutedSet = muteOwnerKnown ? graph.getMutedByUser(muteOwner) : new Set<string>()
  const rootFollows = rootKnown ? graph.getFollowedByUser(effectiveRoot) : new Set<string>()

  const self = viewer !== null && subject === viewer
  const isRoot = subject === effectiveRoot
  const muted = known && mutedSet.has(subject)
  const follows = !isRoot && known && rootKnown && graph.isFollowing(effectiveRoot, subject)
  const overmuted = !self && !isRoot && known && graph.isOvermuted(subject, OVERMUTE_THRESHOLD)
  const rawDistance = isRoot ? 0 : known ? graph.getFollowDistance(subject) : UNKNOWN_FOLLOW_DISTANCE
  const distance = rawDistance < UNKNOWN_FOLLOW_DISTANCE ? rawDistance : null

  const usableFollower = (key: string) =>
    HEX_PUBKEY.test(key) &&
    key !== subject &&
    !mutedSet.has(key) &&
    (key === viewer || key === effectiveRoot || !graph.isOvermuted(key, OVERMUTE_THRESHOLD))

  const usableFriend = (key: string) => key !== effectiveRoot && key !== viewer && usableFollower(key)

  const allFriends: string[] = []
  const allFollowers: string[] = []
  if (known) {
    for (const follower of graph.getFollowersByUser(subject)) {
      if (!usableFollower(follower)) continue
      allFollowers.push(follower)
      if (rootFollows.has(follower) && usableFriend(follower)) {
        allFriends.push(follower)
      }
    }
  }

  sortByPopularity(graph, allFriends)

  const friendMuters: string[] = []
  if (known && rootFollows.size > 0) {
    for (const muter of graph.getUserMutedBy(subject)) {
      if (rootFollows.has(muter) && usableFriend(muter)) {
        friendMuters.push(muter)
      }
    }
    sortByPopularity(graph, friendMuters)
  }

  let knownFollowersSample: string[]
  if (allFriends.length >= KNOWN_FOLLOWERS_SAMPLE_LIMIT) {
    knownFollowersSample = allFriends.slice(0, KNOWN_FOLLOWERS_SAMPLE_LIMIT)
  } else if (allFollowers.length > 0) {
    const friendSet = new Set(allFriends)
    const others = allFollowers.filter((k) => !friendSet.has(k) && k !== viewer)
    sortByProximityThenPopularity(graph, others, friendSet)
    knownFollowersSample = [...allFriends, ...others].slice(0, KNOWN_FOLLOWERS_SAMPLE_LIMIT)
  } else {
    knownFollowersSample = []
  }

  const subjectFollows = known ? graph.getFollowedByUser(subject) : null
  const hasFollowList = known && (graph.getFollowListCreatedAt(subject) !== undefined || (subjectFollows?.size ?? 0) > 0)
  let followingCount: number | null = null
  if (hasFollowList && subjectFollows) {
    let count = 0
    for (const key of subjectFollows) {
      if (usableFollower(key)) count++
    }
    followingCount = count
  }
  const followsViewer = Boolean(viewer && viewer !== subject && known && viewerKnown && graph.isFollowing(subject, viewer))

  return {
    self,
    isRoot,
    follows,
    muted,
    distance,
    friends: allFriends.slice(0, FRIENDS_PREVIEW_LIMIT),
    friendsCount: allFriends.length,
    friendMuters: friendMuters.slice(0, FRIENDS_PREVIEW_LIMIT),
    followersCount: allFollowers.length,
    followingCount,
    followsViewer,
    knownFollowersSample,
    overmuted,
    publicGraph,
  }
}

/**
 * Full sorted list of known followers or public follows for the connections modal.
 * People followed by the effective root appear first (sorted by follower count),
 * followed by remaining accounts ordered by follow distance then follower count.
 */
export function computeConnections(
  graph: SocialGraph,
  subject: string,
  kind: ConnectionKind,
  viewer: string | null,
  effectiveRoot = graph.getRoot(),
): ConnectionsResult {
  if (!HEX_PUBKEY.test(subject)) {
    return { subject, kind, pubkeys: [], total: 0, known: false }
  }
  const { ids } = graph.getInternalData()
  const known = ids.has(subject)
  if (!known) {
    return { subject, kind, pubkeys: [], total: 0, known: false }
  }

  const viewerKnown = viewer !== null && ids.has(viewer)
  const rootKnown = ids.has(effectiveRoot)
  const muteOwner = viewer ?? effectiveRoot
  const muteOwnerKnown = viewer !== null ? viewerKnown : rootKnown
  const mutedSet = muteOwnerKnown ? graph.getMutedByUser(muteOwner) : new Set<string>()
  const rootFollows = rootKnown ? graph.getFollowedByUser(effectiveRoot) : new Set<string>()

  const usable = (key: string) =>
    HEX_PUBKEY.test(key) &&
    key !== subject &&
    !mutedSet.has(key) &&
    (key === viewer || key === effectiveRoot || !graph.isOvermuted(key, OVERMUTE_THRESHOLD))

  if (kind === 'following') {
    const raw = graph.getFollowedByUser(subject)
    const listKnown = graph.getFollowListCreatedAt(subject) !== undefined || raw.size > 0
    const keys = [...raw].filter(usable)
    sortByProximityThenPopularity(graph, keys, rootFollows)
    return { subject, kind, pubkeys: keys, total: keys.length, known: listKnown }
  }

  const raw = graph.getFollowersByUser(subject)
  const keys = [...raw].filter(usable)
  const preferred = new Set(rootFollows)
  if (viewer) preferred.add(viewer)
  sortByProximityThenPopularity(graph, keys, preferred)
  return { subject, kind, pubkeys: keys, total: keys.length, known: true }
}
