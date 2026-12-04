// Social relationship presentation helpers matching nostreddit and iris-social.
import type { Relationship } from './social-graph-model'

export type Role = 'publisher' | 'auditor' | 'reviewer' | 'warner' | 'voucher'

export type FollowedByKind =
  | 'loading'
  | 'self'
  | 'muted'
  | 'overmuted'
  | 'followed-by-friends'
  | 'following'
  | 'friends-of-friends'
  | 'distant'
  | 'known-followers'
  | 'none'

export interface FollowedByPresentation {
  kind: FollowedByKind
  /** Pubkeys to show in the overlapping AvatarGroup (up to limit). */
  avatars: string[]
  /** Pubkeys to render as linked names (up to limit). */
  names: string[]
  /** Undisplayed count for "and N others" / "and 1 other". */
  remaining: number
  /** Follow distance when kind === 'distant'. */
  distance: number | null
  /** True when projecting from the public social graph rather than a personal follow graph. */
  publicGraph: boolean
}

export function listNames(names: string[], max = 3): string {
  if (names.length === 0) return ''
  const shown = names.slice(0, max)
  const rest = names.length - shown.length
  if (rest > 0) return `${shown.join(', ')} and ${rest} more`
  if (shown.length === 1) return shown[0]
  return `${shown.slice(0, -1).join(', ')} and ${shown.at(-1)}`
}

/** Distance passed to @iris/svelte-ui SocialDistanceBadge (never shows "You" for an anonymous public root). */
export function badgeDistance(relationship: Relationship): number | null {
  if (relationship.self) return 0
  if (relationship.isRoot && relationship.publicGraph) return null
  if (relationship.follows) return 1
  if (relationship.friendsCount > 0) return 2
  return relationship.distance !== null && relationship.distance > 0 ? relationship.distance : null
}

/** Whether SocialDistanceBadge will render a visible badge for this relationship. */
export function hasSocialBadge(relationship: Relationship): boolean {
  if (relationship.muted || relationship.self || relationship.follows || relationship.overmuted) return true
  const dist = badgeDistance(relationship)
  return dist !== null && dist <= 2
}

/** Concise hover/accessible label for SocialDistanceBadge (aligned with nostreddit and iris-social). */
export function socialBadgeTitle(relationship: Relationship): string {
  if (relationship.muted) return relationship.publicGraph ? 'Muted in the public graph' : 'Muted'
  if (relationship.self) return 'You'
  if (relationship.follows) {
    return relationship.publicGraph ? 'Direct connection in the public graph' : 'Following'
  }
  if (relationship.overmuted) {
    return relationship.publicGraph
      ? 'More mutes than follows in the public graph'
      : 'More mutes than follows in your network'
  }
  const n = relationship.friendsCount
  if (n > 0) {
    return relationship.publicGraph
      ? `Followed by ${n} ${n === 1 ? 'account' : 'accounts'} in the public graph`
      : `Followed by ${n} ${n === 1 ? 'person' : 'people'} you follow`
  }
  return ''
}

/**
 * Structured presentation for the "Followed by ..." social context row,
 * matching iris-social's ProfileSocialSummary and nostreddit's ProfileHeader.
 */
export function followedByPresentation(
  relationship: Relationship,
  ready: boolean,
  limit = 3,
): FollowedByPresentation {
  const max = Math.max(1, Math.min(limit, 6))
  const publicGraph = relationship.publicGraph

  if (relationship.self) {
    return { kind: 'self', avatars: [], names: [], remaining: 0, distance: 0, publicGraph }
  }
  if (relationship.muted) {
    return { kind: 'muted', avatars: [], names: [], remaining: 0, distance: relationship.distance, publicGraph }
  }
  if (relationship.overmuted && !relationship.follows) {
    return { kind: 'overmuted', avatars: [], names: [], remaining: 0, distance: relationship.distance, publicGraph }
  }
  if (relationship.friendsCount > 0) {
    const shown = relationship.friends.slice(0, max)
    return {
      kind: 'followed-by-friends',
      avatars: shown,
      names: shown,
      remaining: Math.max(0, relationship.friendsCount - shown.length),
      distance: relationship.distance,
      publicGraph,
    }
  }
  if (relationship.follows) {
    return { kind: 'following', avatars: [], names: [], remaining: 0, distance: 1, publicGraph }
  }
  if (relationship.distance === 3) {
    const shown = relationship.knownFollowersSample.slice(0, max)
    const total = Math.max(relationship.followersCount ?? 0, shown.length)
    return {
      kind: 'friends-of-friends',
      avatars: shown,
      names: shown,
      remaining: Math.max(0, total - shown.length),
      distance: 3,
      publicGraph,
    }
  }
  if (relationship.distance !== null && relationship.distance > 3) {
    const shown = relationship.knownFollowersSample.slice(0, max)
    const total = Math.max(relationship.followersCount ?? 0, shown.length)
    return {
      kind: 'distant',
      avatars: shown,
      names: shown,
      remaining: Math.max(0, total - shown.length),
      distance: relationship.distance,
      publicGraph,
    }
  }
  if ((relationship.followersCount ?? 0) > 0) {
    const shown = relationship.knownFollowersSample.slice(0, max)
    const total = Math.max(relationship.followersCount ?? 0, shown.length)
    return {
      kind: 'known-followers',
      avatars: shown,
      names: shown,
      remaining: Math.max(0, total - shown.length),
      distance: relationship.distance,
      publicGraph,
    }
  }
  if (!ready) {
    return { kind: 'loading', avatars: [], names: [], remaining: 0, distance: null, publicGraph }
  }
  return { kind: 'none', avatars: [], names: [], remaining: 0, distance: null, publicGraph }
}

/** Within two follow hops and not muted: used to prioritize familiar publishers and count network audits. */
export function inNetwork(relationship: Relationship): boolean {
  return (
    !relationship.muted &&
    !relationship.overmuted &&
    (relationship.self || relationship.isRoot || relationship.follows || relationship.friendsCount > 0)
  )
}
