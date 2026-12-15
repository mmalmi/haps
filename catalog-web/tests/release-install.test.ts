import { describe, expect, it } from 'vitest'
import type { Claim, Evidence } from '../src/lib/haps/claims'
import type { Release, ReleasePointer } from '../src/lib/haps/model'
import { parseVersion } from '../src/lib/haps/semver'
import {
  countPointerClaims,
  releaseDownloadLabel,
  selectReleasePointer,
  sortedPointers,
} from '../src/lib/release-install'

const PUBLISHER = 'a'.repeat(64)
const AUDITOR = 'b'.repeat(64)
const OTHER = 'c'.repeat(64)
const MANIFEST = `${'d'.repeat(64)}:${'e'.repeat(64)}`
const OTHER_MANIFEST = `${'1'.repeat(64)}:${'e'.repeat(64)}`

function pointer(idChar: string, target: string, version = '1.0.0'): ReleasePointer {
  return {
    id: idChar.repeat(64),
    cid: 'f'.repeat(64),
    version: parseVersion(version),
    target,
  }
}

describe('release install helpers', () => {
  it('orders targets by OS family and selects requested or visitor platform', () => {
    const linux = pointer('1', 'x86_64-unknown-linux-gnu')
    const win = pointer('2', 'x86_64-pc-windows-msvc')
    const mac = pointer('3', 'aarch64-apple-darwin')
    const ordered = sortedPointers([win, linux, mac])
    expect(ordered.map((p) => p.target)).toEqual([
      'aarch64-apple-darwin',
      'x86_64-unknown-linux-gnu',
      'x86_64-pc-windows-msvc',
    ])

    expect(selectReleasePointer([win, linux, mac], null, { os: 'Linux', arch: 'x86_64' })?.id).toBe(linux.id)
    expect(selectReleasePointer([win, linux, mac], 'x86_64-pc-windows-msvc', { os: 'macOS', arch: 'aarch64' })?.id).toBe(win.id)
    expect(selectReleasePointer([win, linux, mac], 'unknown-target', { os: 'macOS', arch: 'aarch64' })?.id).toBe(mac.id)
    expect(selectReleasePointer([], null, { os: 'macOS', arch: 'aarch64' })).toBeUndefined()
  })

  it('formats browser download labels for single binaries and multi-file archives', () => {
    expect(releaseDownloadLabel(null)).toBe('Download files')
    expect(releaseDownloadLabel([])).toBe('Download files')
    expect(
      releaseDownloadLabel([{ path: 'bin/iris', cid: MANIFEST, size: 1_572_864, executable: true }]),
    ).toBe('Download iris · 1.5 MB')
    expect(
      releaseDownloadLabel([
        { path: 'bin/haps', cid: MANIFEST, size: 1024, executable: true },
        { path: 'README.md', cid: MANIFEST, size: 1024, executable: false },
      ]),
    ).toBe('Download files (.tar · 2.0 KB)')
  })

  it('counts only verified audits and warnings per release pointer', () => {
    const mac = pointer('1', 'aarch64-apple-darwin')
    const linux = pointer('2', 'x86_64-unknown-linux-gnu')
    const release = {
      manifest: MANIFEST,
      package: { source: { git: 'htree://x', rev: 'f'.repeat(40) } },
    } as unknown as Release
    const evidence: Evidence = {
      schema: 'haps.audit.v1',
      method: 'explicit-review',
      provenance: 'p',
      binary_match: true,
      build: { recipe_sha256: '0'.repeat(64), manifest: MANIFEST },
    }
    const mkClaim = (over: Partial<Claim>): Claim =>
      ({
        signer: AUDITOR,
        release: mac.id,
        approved: true,
        warning: false,
        note: '',
        timeMs: 0,
        audit: evidence,
        ...over,
      }) as Claim

    const claimsByRelease = new Map<string, Claim[]>([
      [
        mac.id,
        [
          mkClaim({ signer: AUDITOR }),
          mkClaim({ signer: PUBLISHER }), // self-audit: excluded
          mkClaim({ signer: OTHER, audit: { ...evidence, build: { recipe_sha256: '0'.repeat(64), manifest: OTHER_MANIFEST } } }), // mismatched build: excluded
        ],
      ],
      [
        linux.id,
        [
          mkClaim({ release: linux.id, signer: OTHER, approved: false, warning: true, audit: undefined }),
          mkClaim({ release: linux.id, signer: AUDITOR, approved: false, warning: false, audit: undefined }), // withdrawn
        ],
      ],
    ])

    const counts = countPointerClaims(
      [mac, linux],
      PUBLISHER,
      (id) => (id === mac.id ? release : undefined),
      (id) => claimsByRelease.get(id) ?? [],
      (signer) => signer === AUDITOR,
    )

    expect(counts.get(mac.id)).toEqual({ audits: 1, network: 1, warnings: 0 })
    expect(counts.get(linux.id)).toEqual({ audits: 0, network: 0, warnings: 1 })
  })
})
