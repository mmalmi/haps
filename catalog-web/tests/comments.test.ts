import { SocialGraph } from 'nostr-social-graph'
import { finalizeEvent, generateSecretKey, getPublicKey } from 'nostr-tools/pure'
import { npubEncode } from 'nostr-tools/nip19'
import { describe, expect, it } from 'vitest'
import {
  appAnchor,
  buildCommentDraft,
  buildCommentLikeDraft,
  buildDeletionTombstones,
  buildThread,
  buildUnlikeDraft,
  COMMENT_KIND,
  commentProximityRank,
  commentTags,
  DELETION_KIND,
  filterVisibleComments,
  legacyHapsCoordinate,
  parseComment,
  parseCommentLike,
  parseDeletion,
  REACTION_KIND,
  summarizeCommentLikes,
} from '../src/lib/comments'
import { computeRelationship, isAuthorVisible, snapshotRoot } from '../src/lib/social-graph-model'
import { parseRoute } from '../src/lib/router.svelte'
import { plainSummary, socialProfileUrl } from '../src/lib/names.svelte'
import { validateImgProxyInput } from '../src/lib/imgproxy.svelte'

const pubKey = generateSecretKey()
const pubHex = getPublicKey(pubKey)
const aliceKey = generateSecretKey()
const bobKey = generateSecretKey()

describe('NIP-22 Zapstore-compatible comments', () => {
  it('builds exact Zapstore kind 1111 tags for top-level comments and replies', () => {
    const anchor = appAnchor(pubHex, 'org.skatespots.app')
    expect(anchor.coordinate).toBe(`32267:${pubHex}:org.skatespots.app`)

    const topTags = commentTags(anchor, undefined, '1.7.130')
    expect(topTags).toEqual([
      ['A', `32267:${pubHex}:org.skatespots.app`],
      ['K', '32267'],
      ['P', pubHex],
      ['a', `32267:${pubHex}:org.skatespots.app`],
      ['k', '32267'],
      ['p', pubHex],
      ['i', 'org.skatespots.app'],
      ['v', '1.7.130'],
    ])

    const parentId = '1'.repeat(64)
    const aliceHex = getPublicKey(aliceKey)
    const replyTags = commentTags(anchor, { id: parentId, pubkey: aliceHex }, '1.7.130')
    expect(replyTags).toEqual([
      ['A', `32267:${pubHex}:org.skatespots.app`],
      ['K', '32267'],
      ['P', pubHex],
      ['e', parentId],
      ['k', '1111'],
      ['p', aliceHex],
      ['i', 'org.skatespots.app'],
    ])
  })

  it('verifies signatures, scopes, legacy Haps coordinates, and builds threads', () => {
    const anchor = appAnchor(pubHex, 'iris-chat')
    const coords = new Set([anchor.coordinate, legacyHapsCoordinate(pubHex, 'iris-chat')])
    const topEvent = finalizeEvent(buildCommentDraft(anchor, 'Great release!', undefined, '1.0.0', 1000), aliceKey)
    expect(topEvent.kind).toBe(COMMENT_KIND)

    const replyEvent = finalizeEvent(
      buildCommentDraft(anchor, 'Thanks!', { id: topEvent.id, pubkey: topEvent.pubkey }, '', 1010),
      bobKey,
    )
    const legacyEvent = finalizeEvent(
      {
        kind: COMMENT_KIND,
        created_at: 990,
        tags: [
          ['A', legacyHapsCoordinate(pubHex, 'iris-chat')],
          ['K', '30078'],
          ['P', pubHex],
          ['a', legacyHapsCoordinate(pubHex, 'iris-chat')],
          ['k', '30078'],
          ['p', pubHex],
        ],
        content: 'From Haps CLI',
      },
      bobKey,
    )
    const unrelatedEvent = finalizeEvent(
      buildCommentDraft(appAnchor(pubHex, 'other-app'), 'Wrong app', undefined, '', 1020),
      aliceKey,
    )

    const parsedTop = parseComment(topEvent, coords)
    const parsedReply = parseComment(replyEvent, coords)
    const parsedLegacy = parseComment(legacyEvent, coords)
    expect(parsedTop?.version).toBe('1.0.0')
    expect(parsedReply?.parentId).toBe(topEvent.id)
    expect(parsedLegacy?.content).toBe('From Haps CLI')
    expect(parseComment(unrelatedEvent, coords)).toBeNull()
    expect(parseComment({ ...topEvent, content: 'tampered' }, coords)).toBeNull()

    const thread = buildThread([parsedReply!, parsedLegacy!, parsedTop!])
    expect(thread.map((t) => t.comment.id)).toEqual([topEvent.id, legacyEvent.id])
    expect(thread[0].replies.map((r) => r.id)).toEqual([replyEvent.id])
  })

  it('supports NIP-25 comment likes, NIP-09 unlikes, strict in-graph non-overmuted filtering, and Top/Newest sorting', async () => {
    const now = Math.floor(Date.now() / 1000)
    const rootSk = generateSecretKey()
    const rootPk = getPublicKey(rootSk)
    const publisherSk = generateSecretKey()
    const publisherPk = getPublicKey(publisherSk)
    const directSk = generateSecretKey()
    const directPk = getPublicKey(directSk)
    const fofSk = generateSecretKey()
    const fofPk = getPublicKey(fofSk)
    const hop3Sk = generateSecretKey()
    const hop3Pk = getPublicKey(hop3Sk)
    const mutedSk = generateSecretKey()
    const mutedPk = getPublicKey(mutedSk)
    const overmutedSk = generateSecretKey()
    const overmutedPk = getPublicKey(overmutedSk)
    const outsiderSk = generateSecretKey()
    const outsiderPk = getPublicKey(outsiderSk)
    const muterSks = [generateSecretKey(), generateSecretKey(), generateSecretKey(), generateSecretKey()]
    const muterPks = muterSks.map((sk) => getPublicKey(sk))

    const graph = new SocialGraph(snapshotRoot)
    await graph.setRoot(rootPk)
    graph.handleEvent(
      [
        finalizeEvent(
          { kind: 3, created_at: now - 500, tags: [publisherPk, directPk, ...muterPks].map((pk) => ['p', pk]), content: '' },
          rootSk,
        ),
        finalizeEvent({ kind: 10000, created_at: now - 500, tags: [['p', mutedPk]], content: '' }, rootSk),
        finalizeEvent(
          { kind: 3, created_at: now - 500, tags: [['p', fofPk], ['p', mutedPk], ['p', overmutedPk]], content: '' },
          directSk,
        ),
        finalizeEvent({ kind: 3, created_at: now - 500, tags: [['p', hop3Pk]], content: '' }, fofSk),
        ...muterSks.map((sk) =>
          finalizeEvent({ kind: 10000, created_at: now - 500, tags: [['p', overmutedPk]], content: '' }, sk),
        ),
      ],
      true,
    )

    const relFor = (pk: string) => computeRelationship(graph, pk, rootPk, rootPk)
    expect(isAuthorVisible(relFor(directPk))).toBe(true)
    expect(isAuthorVisible(relFor(fofPk))).toBe(true)
    expect(isAuthorVisible(relFor(hop3Pk))).toBe(true)
    expect(isAuthorVisible(relFor(mutedPk))).toBe(false)
    expect(isAuthorVisible(relFor(overmutedPk))).toBe(false)
    expect(isAuthorVisible(relFor(outsiderPk))).toBe(false)

    const anchor = appAnchor(publisherPk, 'iris-chat')
    const coords = new Set([anchor.coordinate])

    const cDirect = parseComment(finalizeEvent(buildCommentDraft(anchor, 'Direct note', undefined, '1.0.0', now - 300), directSk), coords, undefined, now)!
    const cFof = parseComment(finalizeEvent(buildCommentDraft(anchor, 'FoF helpful review', undefined, '1.0.0', now - 200), fofSk), coords, undefined, now)!
    const cHop3 = parseComment(finalizeEvent(buildCommentDraft(anchor, 'Hop3 newest', undefined, '1.0.0', now - 10), hop3Sk), coords, undefined, now)!
    const cMuted = parseComment(finalizeEvent(buildCommentDraft(anchor, 'Muted', undefined, '', now - 5), mutedSk), coords, undefined, now)!
    const cOvermuted = parseComment(finalizeEvent(buildCommentDraft(anchor, 'Overmuted', undefined, '', now - 4), overmutedSk), coords, undefined, now)!
    const cOutsider = parseComment(finalizeEvent(buildCommentDraft(anchor, 'Outsider', undefined, '', now - 3), outsiderSk), coords, undefined, now)!
    const cReplyToOutsider = parseComment(
      finalizeEvent(buildCommentDraft(anchor, 'Reply to hidden spam', { id: cOutsider.id, pubkey: outsiderPk }, '', now - 2), directSk),
      coords,
      undefined,
      now,
    )!
    const cReplyToFof = parseComment(
      finalizeEvent(buildCommentDraft(anchor, 'Publisher reply', { id: cFof.id, pubkey: fofPk }, '', now - 50), publisherSk),
      coords,
      undefined,
      now,
    )!

    // Likes: 2 valid in-graph likes on cFof; 3 invalid likes (muted/overmuted/outsider) on cHop3;
    // 1 like + NIP-09 unlike on cDirect; 1 negative '-' reaction ignored.
    const lFof1 = parseCommentLike(finalizeEvent(buildCommentLikeDraft(cFof, now - 150), directSk), undefined, now)!
    const lFof1Dup = parseCommentLike(finalizeEvent(buildCommentLikeDraft(cFof, now - 145), directSk), undefined, now)!
    const lFof2 = parseCommentLike(finalizeEvent(buildCommentLikeDraft(cFof, now - 140), hop3Sk), undefined, now)!
    const lHop3Muted = parseCommentLike(finalizeEvent(buildCommentLikeDraft(cHop3, now - 8), mutedSk), undefined, now)!
    const lHop3Overmuted = parseCommentLike(finalizeEvent(buildCommentLikeDraft(cHop3, now - 7), overmutedSk), undefined, now)!
    const lHop3Outsider = parseCommentLike(finalizeEvent(buildCommentLikeDraft(cHop3, now - 6), outsiderSk), undefined, now)!
    const lDirect = parseCommentLike(finalizeEvent(buildCommentLikeDraft(cDirect, now - 120), fofSk), undefined, now)!
    const delDirectLike = parseDeletion(
      finalizeEvent(buildUnlikeDraft([{ id: lDirect.id, createdAt: lDirect.createdAt }], now - 110), fofSk),
      now,
    )!
    const negativeReaction = finalizeEvent(
      { kind: REACTION_KIND, created_at: now - 100, tags: [['e', cFof.id]], content: '-' },
      hop3Sk,
    )
    expect(parseCommentLike(negativeReaction, undefined, now)).toBeNull()
    expect(lFof1.event.kind).toBe(REACTION_KIND)
    expect(delDirectLike.targetIds).toEqual([lDirect.id])

    const forgedDel = parseDeletion(
      finalizeEvent({ kind: DELETION_KIND, created_at: now - 90, tags: [['e', lFof1.id]], content: '' }, outsiderSk),
      now,
    )!
    const tombstones = buildDeletionTombstones([delDirectLike, forgedDel])

    const visible = filterVisibleComments(
      [cDirect, cFof, cHop3, cMuted, cOvermuted, cOutsider, cReplyToOutsider, cReplyToFof],
      tombstones,
      (pk) => isAuthorVisible(relFor(pk), pk === publisherPk),
    )
    expect(visible.map((c) => c.id).sort()).toEqual([cDirect.id, cFof.id, cHop3.id, cReplyToFof.id].sort())

    const likes = summarizeCommentLikes(
      [lFof1, lFof1Dup, lFof2, lHop3Muted, lHop3Overmuted, lHop3Outsider, lDirect],
      tombstones,
      (pk) => isAuthorVisible(relFor(pk), false),
      directPk,
    )
    expect(likes.get(cFof.id)?.count).toBe(2)
    expect(likes.get(cFof.id)?.likedByViewer).toBe(true)
    expect(likes.get(cHop3.id)?.count ?? 0).toBe(0)
    expect(likes.get(cDirect.id)?.count ?? 0).toBe(0)

    const proximityFor = (pk: string) => commentProximityRank(relFor(pk), pk === publisherPk)
    const topOrder = buildThread(visible, { order: 'top', likes, proximityFor })
    expect(topOrder.map((t) => t.comment.id)).toEqual([cFof.id, cDirect.id, cHop3.id])
    expect(topOrder[0].replies.map((r) => r.id)).toEqual([cReplyToFof.id])

    const newestOrder = buildThread(visible, { order: 'new', likes, proximityFor })
    expect(newestOrder.map((t) => t.comment.id)).toEqual([cHop3.id, cFof.id, cDirect.id])
  })
})

describe('unified routing, social links, imgproxy settings, and plain summaries', () => {
  it('routes unified /<npub>/<id>, /faq, and /settings without legacy /zapstore/ routes', () => {
    const key = npubEncode(pubHex)
    expect(parseRoute('/faq')).toEqual({ page: 'faq' })
    expect(parseRoute('/settings')).toEqual({ page: 'settings' })
    expect(parseRoute(`/${key}/org.skatespots.app`)).toEqual({
      page: 'package',
      publisher: pubHex,
      name: 'org.skatespots.app',
    })
    expect(parseRoute(`/zapstore/${key}/org.skatespots.app`)).toEqual({ page: 'not-found' })
    expect(socialProfileUrl(pubHex)).toBe(`https://social.iris.to/${key}`)
  })

  it('validates custom imgproxy URLs, keys, and salts', () => {
    expect(validateImgProxyInput({ url: 'https://proxy.example.com/', enabled: true }).error).toBeUndefined()
    expect(validateImgProxyInput({ url: 'https://proxy.example.com/', enabled: true }).settings.url).toBe('https://proxy.example.com')
    expect(validateImgProxyInput({ url: 'http://localhost:8080' }).error).toBeUndefined()
    expect(validateImgProxyInput({ url: 'http://evil.example.com' }).error).toMatch(/https/)
    expect(validateImgProxyInput({ key: 'not-hex' }).error).toMatch(/hex/)
    expect(validateImgProxyInput({ salt: 'abc' }).error).toMatch(/hex/)
  })

  it('strips markdown formatting from listing summaries', () => {
    expect(plainSummary('## Heading\nCheck [this **app**](https://example.com) ![img](https://x/y.png)\n\nnow')).toBe(
      'Heading Check this app now',
    )
  })
})
