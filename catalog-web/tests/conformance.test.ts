// Shared conformance vectors. The Rust test tests/integration/catalog_web_vectors.rs
// runs the same events through Haps' own verifiers, so both sides must agree.
// Regenerate with UPDATE_VECTORS=1 pnpm test (signatures change; outcomes must not).
import { existsSync, readFileSync, writeFileSync } from 'node:fs'
import { finalizeEvent, type Event } from 'nostr-tools'
import { hexToBytes } from 'nostr-tools/utils'
import { buildFactSnapshotDraft } from 'nostr-social-graph'
import { describe, expect, it } from 'vitest'
import { matchesPointer, verifyAnnouncement, verifyRelease } from '../src/lib/haps/model'
import { parseClaim } from '../src/lib/haps/claims'

const dir = new URL('./vectors/', import.meta.url)
const VECTORS = new URL('haps-conformance.json', dir)
// Test-only keys. They sign nothing outside these fixtures.
const PUBLISHER = hexToBytes('7f1c3b0a5e2d4c6b8a9f0e1d2c3b4a5968778695a4b3c2d1e0f1a2b3c4d5e6f7')
const AUDITOR = hexToBytes('1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90a')

interface ReleaseCase { name: string; event: Event; ok: boolean }
interface HeadCase { name: string; event: Event; ok: boolean }
interface PointerCase { name: string; head: Event; release: Event; pointer: number; matches: boolean }
interface ClaimCase { name: string; event: Event; ok: boolean; approved?: boolean; warning?: boolean; audit?: boolean }
interface Vectors { releases: ReleaseCase[]; heads: HeadCase[]; pointers: PointerCase[]; claims: ClaimCase[] }

const releaseOk = (event: Event) => attempt(() => verifyRelease(event))
const headOk = (event: Event) => attempt(() => verifyAnnouncement(event))
function attempt(run: () => unknown) {
  try {
    run()
    return true
  } catch {
    return false
  }
}
function pointerMatches(head: Event, release: Event, index: number) {
  try {
    const announcement = verifyAnnouncement(head)
    return matchesPointer(announcement.head.releases[index], verifyRelease(release), announcement.author, announcement.name)
  } catch {
    return false
  }
}
function claimOutcome(event: Event): Omit<ClaimCase, 'name' | 'event'> {
  try {
    const claim = parseClaim(event)
    // trust::parse_audit: an approving, non-warning claim with valid evidence.
    return { ok: true, approved: claim.approved, warning: claim.warning, audit: claim.approved && !claim.warning && !!claim.audit }
  } catch {
    return { ok: false }
  }
}

function generate(): Vectors {
  const recorded = JSON.parse(readFileSync(new URL('recorded-events.json', dir), 'utf8')) as { head: Event; releases: Event[] }
  const sign = (key: Uint8Array, template: Pick<Event, 'kind' | 'tags' | 'content'>, created_at = 1_790_000_000) =>
    finalizeEvent({ ...template, created_at }, key)
  const base = recorded.releases[0]
  const content = JSON.parse(base.content)
  const resign = (change: (data: typeof content) => void, tags = base.tags) => {
    const data = structuredClone(content)
    change(data)
    return sign(PUBLISHER, { kind: base.kind, tags, content: JSON.stringify(data) })
  }
  const head = JSON.parse(recorded.head.content)
  const resignHead = (change: (data: typeof head) => void, tags = recorded.head.tags) => {
    const data = structuredClone(head)
    change(data)
    return sign(PUBLISHER, { kind: recorded.head.kind, tags, content: JSON.stringify(data) })
  }
  const releaseCases: Omit<ReleaseCase, 'ok'>[] = [
    ...recorded.releases.map((event, i) => ({ name: `recorded release ${i}`, event })),
    { name: 'resigned release', event: resign(() => {}) },
    { name: 'unknown release field', event: resign((d) => (d.extra = true)) },
    { name: 'unknown package field', event: resign((d) => (d.package.extra = 1)) },
    { name: 'wrong release schema', event: resign((d) => (d.schema = 'haps.release.v2')) },
    { name: 'invalid manifest', event: resign((d) => (d.manifest = 'not-a-cid')) },
    { name: 'non-semver version', event: resign((d) => (d.package.version = '1.0')) },
    { name: 'unsafe package name', event: resign((d) => (d.package.name = '../iris-chat')) },
    {
      name: 'release tag mismatch',
      event: resign(() => {}, base.tags.map((t) => (t[0] === 'd' ? ['d', `${t[1]}x`] : t))),
    },
    { name: 'tampered content', event: { ...base, content: base.content.replace('"iris-chat"', '"iris-chaT"') } },
    { name: 'wrong release kind', event: sign(PUBLISHER, { kind: 1, tags: base.tags, content: base.content }) },
  ]
  const headCases: Omit<HeadCase, 'ok'>[] = [
    { name: 'recorded head', event: recorded.head },
    { name: 'resigned head', event: resignHead(() => {}) },
    { name: 'unknown head field', event: resignHead((d) => (d.extra = true)) },
    { name: 'wrong head schema', event: resignHead((d) => (d.schema = 'haps.package-head.v2')) },
    { name: 'empty head', event: resignHead((d) => (d.releases = [])) },
    { name: 'invalid head pointer id', event: resignHead((d) => (d.releases[0].id = d.releases[0].id.toUpperCase())) },
    {
      name: 'head name mismatch',
      event: resignHead(() => {}, recorded.head.tags.map((t) => (t[0] === 'name' ? ['name', 'other-app'] : t))),
    },
    { name: 'tampered head', event: { ...recorded.head, content: recorded.head.content.replace('Private', 'Public') } },
  ]
  const pointerCases: Omit<PointerCase, 'matches'>[] = [
    ...recorded.releases.map((release, i) => ({ name: `recorded pointer ${i}`, head: recorded.head, release, pointer: i })),
    { name: 'pointer to another release', head: recorded.head, release: recorded.releases[1], pointer: 0 },
    { name: 'same content by another key', head: recorded.head, release: resign(() => {}), pointer: 0 },
  ]
  const releaseId = base.id
  const facts = (approved: boolean, warning: boolean, note: string, audit?: unknown) => [
    { predicate: 'type', values: ['haps_release_attestation'] },
    { predicate: 'schema', values: ['1'] },
    { predicate: 'approved', values: [String(approved)] },
    { predicate: 'warning', values: [String(warning)] },
    { predicate: 'note', values: [note] },
    ...(audit === undefined ? [] : [{ predicate: 'audit', values: [typeof audit === 'string' ? audit : JSON.stringify(audit)] }]),
  ]
  const snapshot = (claimFacts: ReturnType<typeof facts>, subject = releaseId, at = 1_790_000_000_123) =>
    sign(AUDITOR, buildFactSnapshotDraft(subject, claimFacts, [], undefined, { createdAtMs: at }), Math.floor(at / 1000))
  const evidence = {
    schema: 'haps.audit.v1',
    method: 'explicit-review',
    provenance: 'Reviewed the pinned source and compared the published payload.',
    binary_match: true,
    reviewer: { agent: 'test-agent' },
  }
  const legacy = (record: unknown, d = `haps/attestation/${releaseId}`) =>
    sign(AUDITOR, { kind: 30078, tags: [['d', d]], content: JSON.stringify(record) })
  const claimCases: Pick<ClaimCase, 'name' | 'event'>[] = [
    { name: 'audit', event: snapshot(facts(true, false, 'Audited.', evidence)) },
    { name: 'audit with build', event: snapshot(facts(true, false, 'Rebuilt.', { ...evidence, build: { recipe_sha256: 'a'.repeat(64), manifest: content.manifest } })) },
    { name: 'warning', event: snapshot(facts(false, true, 'Do not install.')) },
    { name: 'vouch without audit', event: snapshot(facts(true, false, 'Looks fine.')) },
    { name: 'withdrawn', event: snapshot(facts(false, false, 'Withdrawn.')) },
    { name: 'invalid evidence schema', event: snapshot(facts(true, false, 'Audited.', { ...evidence, schema: 'haps.audit.v2' })) },
    { name: 'unknown evidence field', event: snapshot(facts(true, false, 'Audited.', { ...evidence, extra: 1 })) },
    { name: 'source review claiming binary match', event: snapshot(facts(true, false, 'Read it.', { ...evidence, method: 'source-review' })) },
    { name: 'malformed evidence json', event: snapshot(facts(true, false, 'Audited.', '{not json')) },
    { name: 'invalid build manifest', event: snapshot(facts(true, false, 'Rebuilt.', { ...evidence, build: { recipe_sha256: 'a'.repeat(64), manifest: 'nope' } })) },
    { name: 'approve and warn', event: snapshot(facts(true, true, 'Both.')) },
    { name: 'non-canonical release', event: snapshot(facts(true, false, 'Audited.', evidence), releaseId.toUpperCase()) },
    { name: 'other fact profile', event: snapshot([{ predicate: 'type', values: ['something_else'] }, ...facts(true, false, 'x').slice(1)]) },
    { name: 'legacy approval', event: legacy({ schema: 'haps.attestation.v1', release: releaseId, approved: true, note: 'Old client.' }) },
    { name: 'legacy warning', event: legacy({ schema: 'haps.attestation.v1', release: releaseId, approved: false, warning: true, note: 'Old.' }) },
    { name: 'legacy target mismatch', event: legacy({ schema: 'haps.attestation.v1', release: releaseId, approved: true, note: 'x' }, 'haps/attestation/other') },
    { name: 'legacy unknown field', event: legacy({ schema: 'haps.attestation.v1', release: releaseId, approved: true, note: 'x', extra: 1 }) },
  ]
  return {
    releases: releaseCases.map((c) => ({ ...c, ok: releaseOk(c.event) })),
    heads: headCases.map((c) => ({ ...c, ok: headOk(c.event) })),
    pointers: pointerCases.map((c) => ({ ...c, matches: pointerMatches(c.head, c.release, c.pointer) })),
    claims: claimCases.map((c) => ({ ...c, ...claimOutcome(c.event) })),
  }
}

if (process.env.UPDATE_VECTORS === '1' || !existsSync(VECTORS)) {
  writeFileSync(VECTORS, `${JSON.stringify(generate(), null, 2)}\n`)
}
const vectors = JSON.parse(readFileSync(VECTORS, 'utf8')) as Vectors

describe('Haps conformance vectors', () => {
  it('cover accepted and rejected cases', () => {
    for (const list of [vectors.releases, vectors.heads]) {
      expect(list.some((c) => c.ok)).toBe(true)
      expect(list.some((c) => !c.ok)).toBe(true)
    }
    expect(vectors.pointers.some((c) => c.matches) && vectors.pointers.some((c) => !c.matches)).toBe(true)
    expect(vectors.claims.some((c) => c.audit) && vectors.claims.some((c) => !c.ok)).toBe(true)
  })
  it.each(vectors.releases.map((c) => [c.name, c] as const))('release: %s', (_, c) => expect(releaseOk(c.event)).toBe(c.ok))
  it.each(vectors.heads.map((c) => [c.name, c] as const))('head: %s', (_, c) => expect(headOk(c.event)).toBe(c.ok))
  it.each(vectors.pointers.map((c) => [c.name, c] as const))('pointer: %s', (_, c) =>
    expect(pointerMatches(c.head, c.release, c.pointer)).toBe(c.matches),
  )
  it.each(vectors.claims.map((c) => [c.name, c] as const))('claim: %s', (_, c) => {
    const { name: _name, event, ...expected } = c
    expect(claimOutcome(event)).toEqual(expected)
  })
})
