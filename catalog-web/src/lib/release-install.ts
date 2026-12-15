import { classifyClaim, type Claim } from './haps/claims'
import type { Release, ReleasePointer } from './haps/model'
import { comparePlatforms, preferredTarget, type VisitorPlatform } from './haps/platforms'
import { formatBytes } from './names.svelte'
import { fileBasename, totalManifestBytes, type ManifestFile } from './release-files'

export interface PointerEvidenceCount {
  audits: number
  network: number
  warnings: number
}

/** Sort release pointers consistently by OS family and target triple. */
export function sortedPointers(pointers: readonly ReleasePointer[]): ReleasePointer[] {
  return [...pointers].sort((a, b) => comparePlatforms(a.target, b.target))
}

/** Pick an explicitly requested target when present, else the best match for the visitor. */
export function selectReleasePointer(
  pointers: readonly ReleasePointer[],
  requestedPlatform: string | null | undefined,
  visitor: VisitorPlatform,
): ReleasePointer | undefined {
  if (!pointers.length) return undefined
  const ordered = sortedPointers(pointers)
  if (requestedPlatform) {
    const exact = ordered.find((p) => p.target === requestedPlatform)
    if (exact) return exact
  }
  const preferred = preferredTarget(
    ordered.map((p) => p.target),
    visitor,
  )
  return ordered.find((p) => p.target === preferred) ?? ordered[0]
}

/** Human-readable browser download button label for a verified Haps manifest. */
export function releaseDownloadLabel(files: readonly ManifestFile[] | null | undefined): string {
  if (!files?.length) return 'Download files'
  const totalBytes = totalManifestBytes(files)
  if (files.length === 1) return `Download ${fileBasename(files[0].path)} · ${formatBytes(totalBytes)}`
  return `Download files (.tar · ${formatBytes(totalBytes)})`
}

/** Tally verified audits, in-network audits, and warnings per release pointer. */
export function countPointerClaims(
  pointers: readonly ReleasePointer[],
  publisher: string,
  getRelease: (releaseId: string) => Release | undefined,
  getClaims: (releaseId: string) => Iterable<Claim>,
  isInNetwork: (signer: string) => boolean = () => false,
): Map<string, PointerEvidenceCount> {
  const counts = new Map<string, PointerEvidenceCount>()
  for (const pointer of pointers) {
    const release = getRelease(pointer.id)
    let audits = 0
    let network = 0
    let warnings = 0
    for (const claim of getClaims(pointer.id)) {
      const kind = classifyClaim(claim, { author: publisher, release })
      if (kind === 'audit') {
        audits++
        if (isInNetwork(claim.signer)) network++
      } else if (kind === 'warning') {
        warnings++
      }
    }
    counts.set(pointer.id, { audits, network, warnings })
  }
  return counts
}
