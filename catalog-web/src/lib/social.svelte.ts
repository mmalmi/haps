// Social context for decisions about installing. The visitor's public key (or,
// for anonymous visitors, Haps' default starting point) is the graph root. Only
// public follow and mute lists are read; nothing is signed or published.
import { SocialGraph } from 'nostr-social-graph'
import { verifyEvent, type Event } from 'nostr-tools'
import { DEFAULT_STARTING_POINT } from './config'
import { lookup } from './net/nostr'

/** Haps' nearest-distance overmute rule (src/trust.rs, Iris feeds). */
export const OVERMUTE_THRESHOLD = 3
const BATCH = 200

export interface Relationship {
  /** The subject is the root itself. */
  self: boolean
  /** The root follows the subject directly. */
  follows: boolean
  /** The root publicly mutes the subject. */
  muted: boolean
  /** People the root follows who follow the subject. */
  friends: string[]
  /** People the root follows who publicly mute the subject. */
  friendMuters: string[]
  /** nostr-social-graph's verdict at threshold 3, as in Haps. */
  overmuted: boolean
}

function newest(events: Event[]) {
  const latest = new Map<string, Event>()
  for (const event of events) {
    const key = `${event.pubkey}:${event.kind}`
    const old = latest.get(key)
    if (!old || event.created_at > old.created_at || (event.created_at === old.created_at && event.id < old.id)) {
      latest.set(key, event)
    }
  }
  return [...latest.values()]
}

const valid = (event: Event) =>
  (event.kind === 3 || event.kind === 10000) &&
  event.created_at <= Date.now() / 1000 + 300 &&
  verifyEvent({ ...event })

class Social {
  /** Signed-in visitor, or null for an anonymous visitor. */
  viewer = $state<string | null>(null)
  status = $state<'idle' | 'loading' | 'ready'>('idle')
  /** Bumped whenever the graph changes so derived views recompute. */
  version = $state(0)
  following = $state<Set<string>>(new Set())

  private graph = new SocialGraph(DEFAULT_STARTING_POINT)
  private events = new Map<string, Event>()
  private loadedSubjects = new Set<string>()
  private generation = 0

  get root() {
    return this.viewer ?? DEFAULT_STARTING_POINT
  }

  get isDefaultRoot() {
    return this.viewer === null
  }

  /** Set by the active profile (accounts.svelte.ts); null for anonymous visitors. */
  setViewer(pubkey: string | null) {
    if (this.viewer === pubkey && this.status !== 'idle') return
    this.viewer = pubkey
    this.reset()
  }

  private reset() {
    this.generation++
    this.graph = new SocialGraph(this.root)
    this.events.clear()
    this.loadedSubjects.clear()
    this.following = new Set()
    this.status = 'idle'
    this.version++
    void this.loadRoot()
  }

  private ingest(events: Event[]) {
    let changed = false
    for (const event of newest(events.filter(valid))) {
      const key = `${event.pubkey}:${event.kind}`
      const old = this.events.get(key)
      if (old && (old.created_at > event.created_at || (old.created_at === event.created_at && old.id <= event.id))) continue
      this.events.set(key, event)
      changed = true
    }
    if (!changed) return
    // Rebuild from the latest verified lists, independent of arrival order (Trust::rebuild).
    const graph = new SocialGraph(this.root)
    graph.handleEvent([...this.events.values()], true, Infinity)
    graph.recalculateFollowDistancesSync()
    this.graph = graph
    this.following = graph.getFollowedByUser(this.root)
    this.version++
  }

  /** The root's own follow and mute lists. */
  private async loadRoot() {
    const generation = this.generation
    this.status = 'loading'
    const events = await lookup([{ kinds: [3, 10000], authors: [this.root] }], { timeoutMs: 6000 })
    if (generation !== this.generation) return
    this.ingest(events)
    this.status = 'ready'
    const pending = [...this.loadedSubjects]
    this.loadedSubjects.clear()
    if (pending.length) await this.loadSubjects(pending)
  }

  /**
   * Follow and mute lists of the root's follows that mention these subjects.
   * Relays keep only the newest list per author, so a `#p` query is exact.
   */
  async loadSubjects(subjects: Iterable<string>) {
    const wanted = [...new Set(subjects)].filter((key) => !this.loadedSubjects.has(key))
    if (!wanted.length) return
    for (const key of wanted) this.loadedSubjects.add(key)
    if (this.status !== 'ready') return // loadRoot retries pending subjects.
    const generation = this.generation
    const follows = [...this.following].filter((key) => key !== this.root)
    const filters = []
    for (let i = 0; i < follows.length; i += BATCH) {
      filters.push({ kinds: [3, 10000], authors: follows.slice(i, i + BATCH), '#p': wanted })
    }
    const events = await lookup(filters, { timeoutMs: 7000 })
    if (generation !== this.generation) return
    this.ingest(events)
  }

  relationship(subject: string): Relationship {
    void this.version
    const graph = this.graph
    const root = this.root
    const usable = (key: string) => key !== root && !graph.isMuting(root, key) && !graph.isOvermuted(key, OVERMUTE_THRESHOLD)
    const friends = [...graph.followedByFriends(subject)].filter(usable).sort()
    const friendMuters = [...this.following]
      .filter((key) => usable(key) && graph.isMuting(key, subject))
      .sort()
    return {
      self: subject === root,
      follows: subject !== root && graph.isFollowing(root, subject),
      muted: graph.isMuting(root, subject),
      friends,
      friendMuters,
      overmuted: subject !== root && graph.isOvermuted(subject, OVERMUTE_THRESHOLD),
    }
  }
}

export const social = new Social()
