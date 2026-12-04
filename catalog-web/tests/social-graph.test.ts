import { createHash } from 'node:crypto'
import { readFile } from 'node:fs/promises'
import { SocialGraph } from 'nostr-social-graph'
import { describe, expect, it } from 'vitest'
import provenance from '../public/socialGraphSnapshot.provenance.json'
import {
  computeConnections,
  computeRelationship,
  discoveryRoot,
  snapshotHash,
  snapshotRoot,
} from '../src/lib/social-graph-model'

const key = (n: number) => n.toString(16).padStart(64, '0')
const ROOT = snapshotRoot
const VIEWER = key(10)
const FRIEND_POPULAR = key(20)
const FRIEND_QUIET = key(21)
const FRIEND_MUTED = key(22)
const FOLLOWER_A = key(30)
const FOLLOWER_B = key(31)
const TARGET = key(40)
const DIST3 = key(50)
const UNKNOWN = key(99)

function listEvent(pubkey: string, kind: 3 | 10000, targets: string[], created_at = 1_700_000_000) {
  const id = createHash('sha256').update(`${pubkey}:${kind}:${created_at}:${targets.join(',')}`).digest('hex')
  return {
    id,
    pubkey,
    kind,
    created_at,
    tags: targets.map((p) => ['p', p]),
    content: '',
    sig: '0'.repeat(128),
  }
}

describe('social-graph-model', () => {
  it('computes known followers, ranks popular friends first, and stays read-only on unknown keys', async () => {
    const graph = new SocialGraph(ROOT)
    graph.handleEvent(
      [
        listEvent(ROOT, 3, [FRIEND_POPULAR, FRIEND_QUIET, FRIEND_MUTED]),
        listEvent(ROOT, 10000, [FRIEND_MUTED]),
        // FRIEND_POPULAR has 2 followers (FOLLOWER_A, FOLLOWER_B) so it ranks ahead of FRIEND_QUIET.
        listEvent(FOLLOWER_A, 3, [FRIEND_POPULAR, TARGET, DIST3]),
        listEvent(FOLLOWER_B, 3, [FRIEND_POPULAR, TARGET]),
        listEvent(FRIEND_POPULAR, 3, [TARGET, FOLLOWER_A]),
        listEvent(FRIEND_QUIET, 3, [TARGET]),
        listEvent(FRIEND_MUTED, 3, [TARGET]),
        listEvent(TARGET, 3, [ROOT, VIEWER]),
      ],
      true,
    )
    graph.recalculateFollowDistancesSync()

    const idsBefore = graph.getInternalData().ids.size
    const unknownRel = computeRelationship(graph, UNKNOWN, null, ROOT)
    expect(unknownRel.distance).toBeNull()
    expect(unknownRel.followersCount).toBe(0)
    expect(unknownRel.followingCount).toBeNull()
    // Read-only lookup must not grow the graph ID table.
    expect(graph.getInternalData().ids.size).toBe(idsBefore)

    const targetRel = computeRelationship(graph, TARGET, null, ROOT)
    expect(targetRel.publicGraph).toBe(true)
    expect(targetRel.distance).toBe(2)
    expect(targetRel.friends).toEqual([FRIEND_POPULAR, FRIEND_QUIET])
    expect(targetRel.friendsCount).toBe(2)
    // FRIEND_MUTED is excluded; remaining followers are FRIEND_POPULAR, FRIEND_QUIET, FOLLOWER_A, FOLLOWER_B.
    expect(targetRel.followersCount).toBe(4)
    expect(targetRel.followingCount).toBe(2)
    expect(targetRel.knownFollowersSample.slice(0, 2)).toEqual([FRIEND_POPULAR, FRIEND_QUIET])

    const dist3Rel = computeRelationship(graph, DIST3, null, ROOT)
    expect(dist3Rel.distance).toBe(3)
    expect(dist3Rel.friendsCount).toBe(0)
    expect(dist3Rel.followersCount).toBe(1)
    expect(dist3Rel.knownFollowersSample).toEqual([FOLLOWER_A])

    const connections = computeConnections(graph, TARGET, 'followers', null, ROOT)
    expect(connections.known).toBe(true)
    expect(connections.total).toBe(targetRel.followersCount)
    expect(connections.pubkeys.slice(0, 2)).toEqual([FRIEND_POPULAR, FRIEND_QUIET])
    expect(connections.pubkeys).not.toContain(FRIEND_MUTED)

    const following = computeConnections(graph, TARGET, 'following', null, ROOT)
    expect(following.known).toBe(true)
    expect(following.total).toBe(targetRel.followingCount)
  })

  it('falls back to snapshotRoot when a signed-in viewer has zero follows, and switches once follows exist', async () => {
    const graph = new SocialGraph(ROOT)
    graph.handleEvent([listEvent(ROOT, 3, [FRIEND_POPULAR])], true)
    graph.recalculateFollowDistancesSync()

    expect(discoveryRoot(graph, null)).toBe(ROOT)
    expect(discoveryRoot(graph, VIEWER)).toBe(ROOT)

    graph.handleEvent([listEvent(VIEWER, 3, [TARGET]), listEvent(TARGET, 3, [VIEWER])], true)
    expect(discoveryRoot(graph, VIEWER)).toBe(VIEWER)

    await graph.setRoot(VIEWER)
    const rel = computeRelationship(graph, TARGET, VIEWER, VIEWER)
    expect(rel.publicGraph).toBe(false)
    expect(rel.follows).toBe(true)
    expect(rel.followsViewer).toBe(true)
    expect(rel.distance).toBe(1)
  })

  it('ships a verified v4 public social graph snapshot matching its provenance', async () => {
    const bytes = new Uint8Array(await readFile(new URL('../public/socialGraph.bin', import.meta.url)))
    const sha256 = createHash('sha256').update(bytes).digest('hex')
    expect(bytes[0]).toBe(4)
    expect(bytes.byteLength).toBe(provenance.snapshot.bytes)
    expect(sha256).toBe(snapshotHash)

    const graph = await SocialGraph.fromBinary(snapshotRoot, bytes)
    const size = graph.size()
    expect(size.users).toBeGreaterThanOrEqual(10_000)
    expect(size.users).toBe(provenance.snapshot.users)
    expect(size.follows).toBe(provenance.snapshot.follows)
    const revisions = graph.getListRevisions()
    expect(revisions.some((r) => r.kind === 3)).toBe(true)
    expect(revisions.some((r) => r.kind === 10000)).toBe(true)
  })
})
