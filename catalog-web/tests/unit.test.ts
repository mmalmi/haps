import { finalizeEvent, generateSecretKey } from 'nostr-tools/pure'
import { noteEncode, npubEncode } from 'nostr-tools/nip19'
import { describe, expect, it } from 'vitest'
import { classifyClaim, type Claim, type Evidence } from '../src/lib/haps/claims'
import { installCommand, releasePath, sourceLinks } from '../src/lib/haps/install'
import { APP_KIND, verifyRelease } from '../src/lib/haps/model'
import { guessVisitorPlatform, platformName, preferredTarget } from '../src/lib/haps/platforms'
import { compareVersions, isStable, parseVersion } from '../src/lib/haps/semver'
import { parseCid, parsePublicKey, safeName } from '../src/lib/haps/validate'
import {
  badgeDistance,
  followedByPresentation,
  hasSocialBadge,
  inNetwork,
  socialBadgeTitle,
} from '../src/lib/relationships'
import type { Relationship } from '../src/lib/social-graph-model'

const A = 'a'.repeat(64)
const B = 'b'.repeat(64)
const ID = 'c'.repeat(64)
const MANIFEST = `${'d'.repeat(64)}:${'e'.repeat(64)}`

describe('semver', () => {
  it('orders like the Rust semver crate', () => {
    const sorted = ['1.0.0', '1.0.0-alpha', '1.0.0-alpha.1', '1.0.0-beta', '0.9.9', '1.0.0+build.2', '1.0.0-alpha.beta', '2026.12.103', '2026.12.99']
      .map(parseVersion)
      .sort(compareVersions)
      .map((v) => v.raw)
    expect(sorted).toEqual(['0.9.9', '1.0.0-alpha', '1.0.0-alpha.1', '1.0.0-alpha.beta', '1.0.0-beta', '1.0.0', '1.0.0+build.2', '2026.12.99', '2026.12.103'])
  })
  it('rejects loose versions', () => {
    for (const raw of ['1.0', 'v1.0.0', '01.0.0', '1.0.0-01', '1.0.0-', '1.0.0+']) expect(() => parseVersion(raw), raw).toThrow()
    expect(isStable(parseVersion('1.2.3+meta'))).toBe(true)
    expect(isStable(parseVersion('1.2.3-rc.1'))).toBe(false)
  })
})

describe('validation', () => {
  it('accepts Haps CIDs and public keys only', () => {
    expect(parseCid(MANIFEST).key).toBe('e'.repeat(64))
    expect(() => parseCid(`${'d'.repeat(64)}:${'e'.repeat(10)}`)).toThrow()
    expect(parsePublicKey('npub1399g0q2gtwjcglyjcg3jw3rcllqhm375pwases5hkvqa56aqe5wsz2eaap')).toMatch(/^[0-9a-f]{64}$/)
    expect(() => parsePublicKey('nsec1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqhgc7l4')).toThrow()
    for (const name of ['../x', 'a/b', '', '.hidden']) expect(() => safeName(name), name).toThrow()
  })
})

describe('install command', () => {
  it('selects the publisher, version and exact release in note1 bech32 format', () => {
    expect(installCommand({ publisher: A, name: 'iris-chat', version: '1.2.3', releaseId: ID })).toBe(
      `haps install ${npubEncode(A)}/iris-chat --version 1.2.3 --release ${noteEncode(ID)}`,
    )
  })
  it('refuses anything that is not a safe selection', () => {
    expect(() => installCommand({ publisher: A, name: 'x;rm -rf ~', version: '1.2.3', releaseId: ID })).toThrow()
    expect(() => installCommand({ publisher: A, name: 'x', version: '1.2.3 && echo', releaseId: ID })).toThrow()
    expect(() => installCommand({ publisher: A, name: 'x', version: '1.2.3', releaseId: ID.toUpperCase() })).toThrow()
    expect(() => installCommand({ publisher: 'npub1', name: 'x', version: '1.2.3', releaseId: ID })).toThrow()
  })
  it('links to a release and platform', () => {
    expect(releasePath(A, 'app', '1.0.0+b', 'aarch64-apple-darwin')).toMatch(/\/app\/1\.0\.0%2Bb\?platform=aarch64-apple-darwin$/)
  })
  it('builds web repository and commit links for htree and https sources', () => {
    const owner = npubEncode(A)
    const rev = 'b56accbdcef1ea66ca4bb41aa5a153a3a4f6215a'
    expect(sourceLinks({ git: `htree://${owner}/iris-games`, rev })).toEqual({
      repo: `https://git.iris.to/#/${owner}/iris-games`,
      commit: `https://git.iris.to/#/${owner}/iris-games?commit=${rev}`,
    })
    expect(sourceLinks({ git: `htree://${owner}/iris-games/`, rev })).toEqual({
      repo: `https://git.iris.to/#/${owner}/iris-games`,
      commit: `https://git.iris.to/#/${owner}/iris-games?commit=${rev}`,
    })
    expect(sourceLinks({ git: 'htree://nhash1qqsexample', rev })).toEqual({
      repo: 'https://git.iris.to/#/nhash1qqsexample',
      commit: undefined,
    })
    expect(sourceLinks({ git: 'https://github.com/mmalmi/haps.git', rev })).toEqual({
      repo: 'https://github.com/mmalmi/haps.git',
      commit: `https://github.com/mmalmi/haps/commit/${rev}`,
    })
    expect(sourceLinks({ git: 'https://gitlab.com/group/sub/repo.git', rev })).toEqual({
      repo: 'https://gitlab.com/group/sub/repo.git',
      commit: `https://gitlab.com/group/sub/repo/-/commit/${rev}`,
    })
    expect(sourceLinks({ git: 'https://codeberg.org/alice/demo', rev })).toEqual({
      repo: 'https://codeberg.org/alice/demo',
      commit: `https://codeberg.org/alice/demo/commit/${rev}`,
    })
    expect(sourceLinks({ git: 'https://bitbucket.org/alice/demo.git', rev })).toEqual({
      repo: 'https://bitbucket.org/alice/demo.git',
      commit: `https://bitbucket.org/alice/demo/commits/${rev}`,
    })
    expect(sourceLinks({ git: 'file:///tmp/repo', rev })).toEqual({})
  })
})

describe('platforms', () => {
  it('names targets and preselects the visitor platform', () => {
    expect(platformName('aarch64-apple-darwin')).toBe('macOS · Apple silicon')
    expect(platformName('x86_64-unknown-linux-musl')).toBe('Linux · x86-64 (musl)')
    const targets = ['x86_64-unknown-linux-gnu', 'aarch64-apple-darwin', 'x86_64-pc-windows-msvc']
    const windows = guessVisitorPlatform('Mozilla/5.0 (Windows NT 10.0; Win64; x64)')
    expect(preferredTarget(targets, windows)).toBe('x86_64-pc-windows-msvc')
    const phone = guessVisitorPlatform('Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X)')
    expect(phone.os).toBe('Other')
    expect(preferredTarget(targets, phone)).toBe('aarch64-apple-darwin')
  })
})

describe('claim classification', () => {
  const evidence: Evidence = { schema: 'haps.audit.v1', method: 'explicit-review', provenance: 'p', binary_match: true }
  const claim = (over: Partial<Claim>): Claim =>
    ({ signer: B, release: ID, approved: true, warning: false, note: '', timeMs: 0, audit: evidence, ...over }) as Claim
  const release = { manifest: MANIFEST, package: { source: { location: 'htree://x', commit: 'f'.repeat(40) } } } as never
  it('separates audits from other claims', () => {
    const subject = { author: A, release }
    expect(classifyClaim(claim({}), subject)).toBe('audit')
    expect(classifyClaim(claim({ signer: A }), subject)).toBe('self-audit')
    expect(classifyClaim(claim({ audit: undefined }), subject)).toBe('vouch')
    expect(classifyClaim(claim({ audit: { ...evidence, method: 'source-review', binary_match: false } }), subject)).toBe('source-review')
    expect(classifyClaim(claim({ audit: { ...evidence, method: 'trusted-source-build' } }), subject)).toBe('local-build')
    expect(classifyClaim(claim({ approved: false, warning: true, audit: undefined }), subject)).toBe('warning')
    expect(classifyClaim(claim({ approved: false, audit: undefined }), subject)).toBe('withdrawn')
  })
  it('checks audited builds against the release', () => {
    const build = { ...evidence, build: { recipe_sha256: '0'.repeat(64), manifest: MANIFEST } }
    expect(classifyClaim(claim({ audit: build }), { author: A, release })).toBe('audit')
    expect(classifyClaim(claim({ audit: build }), { author: A })).toBe('unchecked-build')
    const other = { ...build, build: { ...build.build, manifest: `${'1'.repeat(64)}:${'e'.repeat(64)}` } }
    expect(classifyClaim(claim({ audit: other }), { author: A, release })).toBe('mismatched-build')
  })
})

describe('relationship presentation', () => {
  const none: Relationship = {
    self: false,
    isRoot: false,
    follows: false,
    muted: false,
    distance: null,
    friends: [],
    friendsCount: 0,
    friendMuters: [],
    followersCount: 0,
    followingCount: null,
    followsViewer: false,
    knownFollowersSample: [],
    overmuted: false,
    publicGraph: false,
  }
  const rel = (over: Partial<Relationship>): Relationship => ({ ...none, ...over })

  it('presents followed-by friends with avatars, names, and remaining count', () => {
    const p = followedByPresentation(rel({ distance: 2, friends: [A, B, ID], friendsCount: 15, followersCount: 40 }), true, 2)
    expect(p.kind).toBe('followed-by-friends')
    expect(p.avatars).toEqual([A, B])
    expect(p.names).toEqual([A, B])
    expect(p.remaining).toBe(13)
    expect(socialBadgeTitle(rel({ distance: 2, friendsCount: 15 }))).toBe('Followed by 15 people you follow')
    expect(socialBadgeTitle(rel({ distance: 2, friendsCount: 15, publicGraph: true }))).toBe('Followed by 15 accounts in the public graph')
  })

  it('presents distance-3, distant, and known followers instead of only unknown text', () => {
    const fof = followedByPresentation(rel({ distance: 3, followersCount: 12, knownFollowersSample: [A, B] }), true)
    expect(fof.kind).toBe('friends-of-friends')
    expect(fof.avatars).toEqual([A, B])
    expect(fof.remaining).toBe(10)

    const distant = followedByPresentation(rel({ distance: 4, followersCount: 5, knownFollowersSample: [A] }), true)
    expect(distant.kind).toBe('distant')
    expect(distant.distance).toBe(4)

    const known = followedByPresentation(rel({ distance: null, followersCount: 3, knownFollowersSample: [A, B] }), true)
    expect(known.kind).toBe('known-followers')
    expect(known.remaining).toBe(1)

    expect(followedByPresentation(rel({ followersCount: null }), false).kind).toBe('loading')
    expect(followedByPresentation(rel({ followersCount: 0 }), true).kind).toBe('none')
  })

  it('never renders a "You" badge for the anonymous public graph root', () => {
    const anonRoot = rel({ isRoot: true, publicGraph: true, distance: 0, friendsCount: 0 })
    expect(badgeDistance(anonRoot)).toBeNull()
    expect(hasSocialBadge(anonRoot)).toBe(false)
    expect(socialBadgeTitle(anonRoot)).toBe('')

    const signedSelf = rel({ self: true, isRoot: true, publicGraph: false, distance: 0 })
    expect(badgeDistance(signedSelf)).toBe(0)
    expect(hasSocialBadge(signedSelf)).toBe(true)
    expect(socialBadgeTitle(signedSelf)).toBe('You')
  })

  it('keeps muted and overmuted signers out of the network', () => {
    expect(inNetwork(rel({ friendsCount: 1, friends: [A] }))).toBe(true)
    expect(inNetwork(rel({ isRoot: true, publicGraph: true }))).toBe(true)
    expect(inNetwork(rel({ follows: true, muted: true }))).toBe(false)
    expect(inNetwork(rel({ friendsCount: 1, friends: [A], overmuted: true }))).toBe(false)
  })
})

describe('release metadata extension', () => {
  it('verifies signed haps/release-meta-v1 tags and rejects malformed entries', () => {
    const sk = generateSecretKey()
    const content = JSON.stringify({
      schema: 'haps.release.v1',
      package: {
        name: 'demo',
        version: '1.2.3',
        target: 'aarch64-apple-darwin',
        description: 'Demo',
        commands: { demo: 'demo' },
      },
      manifest: '1'.repeat(64),
    })
    const meta = {
      tag: 'v2026.12.15.2',
      channel: 'stable',
      notes: 'Unified notes',
      published_at: 1765830000,
      assets: [
        {
          name: 'demo-v2026.12.15.2-macos-arm64.dmg',
          cid: '2'.repeat(64),
          size: 1234,
          kind: 'archive',
          targets: ['aarch64-apple-darwin'],
        },
      ],
    }
    const valid = finalizeEvent(
      {
        kind: APP_KIND,
        created_at: 1765830000,
        tags: [
          ['d', 'haps/release/demo/1.2.3/aarch64-apple-darwin'],
          ['haps/release-meta-v1', JSON.stringify(meta)],
        ],
        content,
      },
      sk,
    )
    const verified = verifyRelease(valid)
    expect(verified.meta).toEqual(meta)

    for (const bad of ['{}', '{"tag":"bad"}', '{"published_at":-1}', '{"assets":[{"name":"../x","cid":"' + '2'.repeat(64) + '","size":1}]}']) {
      const invalid = finalizeEvent(
        {
          kind: APP_KIND,
          created_at: 1765830000,
          tags: [
            ['d', 'haps/release/demo/1.2.3/aarch64-apple-darwin'],
            ['haps/release-meta-v1', bad],
          ],
          content,
        },
        sk,
      )
      expect(() => verifyRelease(invalid), bad).toThrow()
    }
  })
})
