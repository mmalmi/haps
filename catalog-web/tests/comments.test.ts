import { finalizeEvent, generateSecretKey, getPublicKey } from 'nostr-tools/pure'
import { npubEncode } from 'nostr-tools/nip19'
import { describe, expect, it } from 'vitest'
import {
  appAnchor,
  buildCommentDraft,
  buildThread,
  COMMENT_KIND,
  commentTags,
  legacyHapsCoordinate,
  parseComment,
} from '../src/lib/comments'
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
