import { noteEncode, npubEncode } from 'nostr-tools/nip19'
import { describe, expect, it } from 'vitest'
import { classifyClaim, type Claim, type Evidence } from '../src/lib/haps/claims'
import { installCommand, releasePath } from '../src/lib/haps/install'
import { guessVisitorPlatform, platformName, preferredTarget } from '../src/lib/haps/platforms'
import { compareVersions, isStable, parseVersion } from '../src/lib/haps/semver'
import { parseCid, parsePublicKey, safeName } from '../src/lib/haps/validate'
import { describe as describeRelationship, inNetwork } from '../src/lib/relationships'
import type { Relationship } from '../src/lib/social.svelte'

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

describe('relationship statements', () => {
  const none: Relationship = { self: false, follows: false, muted: false, friends: [], friendMuters: [], overmuted: false }
  const viewer = { viewer: true, rootName: 'Root', ready: true }
  const name = (key: string) => (key === A ? 'Alice' : 'Bob')
  const text = (r: Partial<Relationship>, role: Parameters<typeof describeRelationship>[1], p = viewer) =>
    describeRelationship({ ...none, ...r }, role, p, name).map((s) => s.text)
  it('names the role in each statement', () => {
    expect(text({ follows: true }, 'auditor')).toEqual(['You follow this auditor.'])
    expect(text({ follows: true }, 'publisher')).toEqual(['You follow this publisher.'])
    expect(text({ friends: [A, B] }, 'auditor')).toEqual(['Followed by 2 people you follow: Alice and Bob.'])
    expect(text({ friendMuters: [A] }, 'publisher')).toEqual(['Muted by 1 person you follow: Alice.'])
    expect(text({}, 'auditor')).toEqual(['Not followed by you or by anyone you follow.'])
  })
  it('speaks for the default starting point when anonymous', () => {
    const anonymous = { viewer: false, rootName: 'Root', ready: true }
    expect(text({ follows: true }, 'publisher', anonymous)).toEqual(["Root, Haps' default starting point, follows this publisher."])
    expect(text({}, 'publisher', { ...anonymous, ready: false })).toEqual(['Checking the default network…'])
  })
  it('keeps muted and overmuted signers out of the network', () => {
    expect(inNetwork({ ...none, friends: [A] })).toBe(true)
    expect(inNetwork({ ...none, follows: true, muted: true })).toBe(false)
    expect(inNetwork({ ...none, friends: [A], overmuted: true })).toBe(false)
  })
})
