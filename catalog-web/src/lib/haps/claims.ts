// Release attestations, audits and warnings, ported from src/trust.rs and
// src/audit.rs. Fact snapshots use the shared nostr-social-graph parser, the
// TypeScript sibling of the nostr-identity crate Haps uses.
import { verifyEvent, type Event } from 'nostr-tools/pure'
import { compareFactSnapshots, FACT_SNAPSHOT_KIND, parseFactSnapshotEvent, type FactSnapshot } from 'nostr-social-graph'
import { APP_KIND, type Release } from './model'
import { boolean, byteLength, ensure, hasControl, isCanonicalEventId, object, parseCid, string, tagValue } from './validate'

export { FACT_SNAPSHOT_KIND }

export interface Reviewer {
  agent: string
  requested_model?: string
  reported_model?: string
}
export interface Evidence {
  schema: string
  method: string
  provenance: string
  binary_match: boolean
  reviewer?: Reviewer
  build?: { recipe_sha256: string; manifest: string }
}
export interface Claim {
  event: Event
  signer: string
  release: string
  approved: boolean
  warning: boolean
  note: string
  audit?: Evidence
  timeMs: number
  snapshot?: FactSnapshot
}

/** `audit::Evidence` deserialization plus `Evidence::validate`. */
export function parseEvidence(value: unknown): Evidence {
  const record = object(
    value,
    ['schema', 'method', 'provenance', 'binary_match', 'reviewer', 'build'],
    ['schema', 'method', 'provenance', 'binary_match'],
    'audit evidence',
  )
  const evidence: Evidence = {
    schema: string(record.schema, 'schema'),
    method: string(record.method, 'method'),
    provenance: string(record.provenance, 'provenance'),
    binary_match: boolean(record.binary_match, 'binary_match'),
  }
  if (record.reviewer !== undefined && record.reviewer !== null) {
    const reviewer = object(record.reviewer, ['agent', 'requested_model', 'reported_model'], ['agent'], 'reviewer')
    evidence.reviewer = { agent: string(reviewer.agent, 'agent') }
    for (const key of ['requested_model', 'reported_model'] as const) {
      if (reviewer[key] !== undefined && reviewer[key] !== null) evidence.reviewer[key] = string(reviewer[key], key)
    }
    for (const text of [evidence.reviewer.agent, evidence.reviewer.requested_model, evidence.reviewer.reported_model]) {
      if (text === undefined) continue
      ensure(
        text.trim() !== '' && !text.startsWith('-') && byteLength(text) <= 200 && !hasControl(text),
        'invalid audit agent or model',
      )
    }
  }
  if (record.build !== undefined && record.build !== null) {
    const build = object(record.build, ['recipe_sha256', 'manifest'], ['recipe_sha256', 'manifest'], 'build identity')
    evidence.build = { recipe_sha256: string(build.recipe_sha256, 'recipe'), manifest: string(build.manifest, 'manifest') }
    ensure(/^[0-9a-f]{64}$/.test(evidence.build.recipe_sha256), 'invalid audited recipe hash')
    parseCid(evidence.build.manifest)
  }
  ensure(evidence.schema === 'haps.audit.v1', 'unsupported audit evidence')
  ensure(evidence.method !== 'source-review' || !evidence.binary_match, 'source-only review cannot claim a binary match')
  ensure(evidence.method.trim() !== '' && byteLength(evidence.method) <= 100, 'audit method is required')
  ensure(evidence.provenance.trim() !== '' && byteLength(evidence.provenance) <= 4096, 'audit provenance is required')
  return evidence
}

function parseBool(value: string, label: string) {
  ensure(value === 'true' || value === 'false', `attestation ${label} must be true or false`)
  return value === 'true'
}

/** `trust::parse_attestation` (and the audit evidence it carries). */
export function parseClaim(event: Event): Claim {
  ensure(
    verifyEvent({
      id: event.id,
      pubkey: event.pubkey,
      created_at: event.created_at,
      kind: event.kind,
      tags: event.tags,
      content: event.content,
      sig: event.sig,
    }),
    'invalid Nostr event signature or ID',
  )
  const secondsMs = event.created_at * 1000
  let claim: Omit<Claim, 'event' | 'signer'>
  if (event.kind === FACT_SNAPSHOT_KIND) {
    const snapshot = parseFactSnapshotEvent(event)
    const scalar = (predicate: string) => {
      const matches = snapshot.facts.filter((fact) => fact.predicate === predicate)
      ensure(matches.length === 1 && matches[0].values.length === 1, `attestation needs one ${predicate}`)
      return matches[0].values[0]
    }
    ensure(scalar('type') === 'haps_release_attestation' && scalar('schema') === '1', 'unsupported attestation profile')
    const approved = parseBool(scalar('approved'), 'approved')
    const warning = snapshot.facts.some((fact) => fact.predicate === 'warning') ? parseBool(scalar('warning'), 'warning') : false
    ensure(!(approved && warning), 'a claim cannot approve and warn simultaneously')
    // Invalid evidence leaves an approval without audit status, as in Haps.
    let audit: Evidence | undefined
    const audits = snapshot.facts.filter((fact) => fact.predicate === 'audit')
    if (audits.length === 1 && audits[0].values.length === 1) {
      try {
        audit = parseEvidence(JSON.parse(audits[0].values[0]))
      } catch {
        audit = undefined
      }
    }
    claim = {
      release: snapshot.subject,
      approved,
      warning,
      note: scalar('note'),
      audit,
      timeMs: snapshot.createdAtMs ?? secondsMs,
      snapshot,
    }
  } else {
    ensure(event.kind === APP_KIND, 'expected a Haps release attestation')
    const record = object(JSON.parse(event.content), ['schema', 'release', 'approved', 'warning', 'note'], ['schema', 'release', 'approved', 'note'], 'attestation')
    ensure(string(record.schema, 'schema') === 'haps.attestation.v1', 'invalid attestation')
    const warning = record.warning === undefined ? false : boolean(record.warning, 'warning')
    ensure(!warning, 'warnings require a fact snapshot')
    const release = string(record.release, 'release')
    ensure(tagValue(event.tags, 'd') === `haps/attestation/${release}`, 'attestation target mismatch')
    claim = { release, approved: boolean(record.approved, 'approved'), warning, note: string(record.note, 'note'), timeMs: secondsMs }
  }
  ensure(byteLength(claim.note) <= 4096, 'invalid attestation')
  ensure(isCanonicalEventId(claim.release), 'attestation release must be a canonical event hash')
  return { ...claim, event, signer: event.pubkey }
}

/** `trust::newer_attestation`: the latest claim per signer and release wins. */
export function newerClaim(next: Claim, old: Claim): boolean {
  if (next.snapshot && old.snapshot) return compareFactSnapshots(next.snapshot, old.snapshot) > 0
  if (!next.snapshot && !old.snapshot) {
    return (
      next.event.created_at > old.event.created_at ||
      (next.event.created_at === old.event.created_at && next.event.id < old.event.id)
    )
  }
  if (next.timeMs !== old.timeMs) return next.timeMs > old.timeMs
  return Boolean(next.snapshot) && !old.snapshot
}

/** Keep one current claim per signer for each release. */
export function latestClaims(claims: Iterable<Claim>): Map<string, Map<string, Claim>> {
  const byRelease = new Map<string, Map<string, Claim>>()
  for (const claim of claims) {
    let bySigner = byRelease.get(claim.release)
    if (!bySigner) byRelease.set(claim.release, (bySigner = new Map()))
    const old = bySigner.get(claim.signer)
    if (!old || newerClaim(claim, old)) bySigner.set(claim.signer, claim)
  }
  return byRelease
}

export type ClaimKind =
  | 'audit' // Explicit audit of these exact bytes (Trust::audit_records)
  | 'self-audit' // The publisher's own audit: never counts for other readers
  | 'local-build' // trusted-source-build: counts only for its signer
  | 'mismatched-build' // Audited a different build output than this release
  | 'unchecked-build' // Names a build output, but the release event is not loaded yet
  | 'vouch' // Approval without audit evidence: does not satisfy the audit policy
  | 'source-review' // Source-only review: never approves the binary
  | 'warning' // Blocks install/update for readers who trust the signer
  | 'withdrawn' // Neutral: the signer withdrew an earlier claim

/**
 * Graph-independent classification of a signer's current claim. Social
 * eligibility (reachable, not muted or overmuted) is applied separately.
 */
export interface ClaimSubject {
  author: string
  /** Present once the signed release event has been verified. */
  release?: Pick<Release, 'manifest' | 'package'>
}

export function classifyClaim(claim: Claim, subject: ClaimSubject): ClaimKind {
  if (claim.warning) return 'warning'
  if (claim.approved) {
    const audit = claim.audit
    if (!audit) return 'vouch'
    if (audit.method === 'source-review') return 'source-review'
    if (claim.signer === subject.author) return 'self-audit'
    if (audit.method === 'trusted-source-build') return 'local-build'
    if (audit.build) {
      if (!subject.release) return 'unchecked-build'
      if (audit.build.manifest !== subject.release.manifest || !subject.release.package.source) return 'mismatched-build'
    }
    return 'audit'
  }
  if (claim.audit?.method === 'source-review') return 'source-review'
  return 'withdrawn'
}
