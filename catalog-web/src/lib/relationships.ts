// Plain-language relationship statements. Each one names the role being
// described, so following a publisher is never presented as an audit, and an
// auditor's connection is never presented as approval of the publisher.
import type { Relationship } from './social.svelte'

export type Role = 'publisher' | 'auditor' | 'reviewer' | 'warner' | 'voucher'
export type Tone = 'positive' | 'neutral' | 'negative'
export interface Statement {
  tone: Tone
  text: string
}

const ROLE_NOUN: Record<Role, string> = {
  publisher: 'publisher',
  auditor: 'auditor',
  reviewer: 'source reviewer',
  warner: 'person who warned',
  voucher: 'person who vouched',
}

export function listNames(names: string[], max = 3) {
  if (names.length === 0) return ''
  const shown = names.slice(0, max)
  const rest = names.length - shown.length
  if (rest > 0) return `${shown.join(', ')} and ${rest} more`
  if (shown.length === 1) return shown[0]
  return `${shown.slice(0, -1).join(', ')} and ${shown.at(-1)}`
}

export interface Perspective {
  /** True when the visitor connected their own key. */
  viewer: boolean
  /** Display name of the default starting point when the visitor is anonymous. */
  rootName: string
  /** Lists of the root's follows have been loaded for this subject. */
  ready: boolean
}

export function describe(
  relationship: Relationship,
  role: Role,
  perspective: Perspective,
  nameOf: (pubkey: string) => string,
): Statement[] {
  const noun = ROLE_NOUN[role]
  const v = perspective.viewer
  const root = perspective.rootName
  if (relationship.self) {
    return [{ tone: 'neutral', text: v ? `This ${noun} is you.` : `This ${noun} is ${root}, Haps' default starting point.` }]
  }
  const out: Statement[] = []
  if (relationship.muted) {
    out.push({
      tone: 'negative',
      text: v ? `You muted this ${noun}.` : `${root}, Haps' default starting point, muted this ${noun}.`,
    })
  } else if (relationship.follows) {
    out.push({
      tone: 'positive',
      text: v ? `You follow this ${noun}.` : `${root}, Haps' default starting point, follows this ${noun}.`,
    })
  }
  const friends = relationship.friends
  if (friends.length) {
    const names = listNames(friends.map(nameOf))
    const who = v ? (friends.length === 1 ? 'person you follow' : 'people you follow') : `${friends.length === 1 ? 'account' : 'accounts'} ${root} follows`
    out.push({ tone: 'positive', text: `Followed by ${friends.length} ${who}: ${names}.` })
  }
  const muters = relationship.friendMuters
  if (muters.length) {
    const who = v ? (muters.length === 1 ? 'person you follow' : 'people you follow') : `${muters.length === 1 ? 'account' : 'accounts'} ${root} follows`
    out.push({ tone: 'negative', text: `Muted by ${muters.length} ${who}: ${listNames(muters.map(nameOf))}.` })
  }
  if (relationship.overmuted && !relationship.muted && !relationship.follows) {
    out.push({
      tone: 'negative',
      text: v
        ? `Haps ignores this ${noun} for you: more of your connections mute them than its threshold allows.`
        : `A fresh Haps install ignores this ${noun}: too many of ${root}'s connections mute them.`,
    })
  }
  if (!out.length) {
    if (!perspective.ready) return [{ tone: 'neutral', text: v ? 'Checking your network…' : 'Checking the default network…' }]
    out.push({
      tone: 'neutral',
      text: v
        ? `Not followed by you or by anyone you follow.`
        : `Not followed by ${root} or by anyone ${root} follows.`,
    })
  }
  return out
}

/** Within two follow hops and not muted: the evidence a visitor can see here. */
export function inNetwork(relationship: Relationship) {
  return (
    !relationship.muted &&
    !relationship.overmuted &&
    (relationship.self || relationship.follows || relationship.friends.length > 0)
  )
}
