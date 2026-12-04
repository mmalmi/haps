import { mkdir, readFile, rename, rm, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { SocialGraph } from 'nostr-social-graph'
import {
  DEFAULT_GRAPH_SNAPSHOT,
  MOBILE_GRAPH_MAX_BYTES,
  PUBLIC_MOBILE_MIN_USERS,
  mobileGraphFile,
  openGraphSnapshot,
} from 'nostr-social-graph/hashtreeSnapshot'

export const DEFAULT_PUBLIC_GRAPH_ROOT = '4523be58d395b1b196a9b8c82b038b6895cb02b683d0c253a955068dba1facd0'

function assertCoverage(size, minUsers) {
  if (![size.users, size.follows, size.mutes].every((n) => Number.isSafeInteger(n) && n >= 0) || size.users < minUsers) {
    throw new Error('Public discovery graph has insufficient coverage')
  }
  if (size.users > 30_000 || size.follows + size.mutes > 180_000) {
    throw new Error('Public discovery graph exceeds the mobile budget')
  }
}

export async function refreshSocialGraph({
  directory = process.cwd(),
  root = DEFAULT_PUBLIC_GRAPH_ROOT,
  openSnapshot = openGraphSnapshot,
} = {}) {
  const provenancePath = join(directory, 'public/socialGraphSnapshot.provenance.json')
  let previousUsers = 0
  let previousCompletedAt = 0
  try {
    const previous = JSON.parse(await readFile(provenancePath, 'utf8'))
    if (previous?.root) root = previous.root
    previousUsers = previous?.snapshot?.users ?? 0
    previousCompletedAt = previous?.source?.graphCompletedAt ?? 0
  } catch {
    // Initial bootstrap: no existing provenance file yet.
  }

  const signal = AbortSignal.timeout(45_000)
  const snapshot = await openSnapshot({ signal })
  const file = mobileGraphFile(snapshot.manifest, root)
  const bytes = await snapshot.readFile(file, { signal, maxBytes: MOBILE_GRAPH_MAX_BYTES })
  if (bytes[0] !== 4) throw new Error('Expected a v4 mobile graph')
  const graph = await SocialGraph.fromBinary(root, bytes)
  const minUsers = Math.max(PUBLIC_MOBILE_MIN_USERS, Math.ceil(previousUsers / 2))
  assertCoverage(graph.size(), minUsers)
  const revisions = graph.getListRevisions()
  if (![3, 10000].every((kind) => revisions.some((revision) => revision.kind === kind))) {
    throw new Error('Expected follow and mute list revisions in the discovery graph')
  }
  const { generated_at, graph_completed_at } = snapshot.manifest
  if (previousCompletedAt > graph_completed_at) {
    throw new Error('Refusing to downgrade to an older social graph snapshot')
  }
  const metadata = file === 'mobile.bin' ? snapshot.manifest.files[file] : snapshot.manifest.mobile_roots?.[root]
  if (!metadata) throw new Error(`Missing manifest metadata for ${file}`)

  const provenance = {
    format: 'haps-catalog/public-social-graph-snapshot@1',
    root,
    source: {
      tree: `htree://${DEFAULT_GRAPH_SNAPSHOT.publisher}/${DEFAULT_GRAPH_SNAPSHOT.treeName}`,
      eventId: snapshot.eventId,
      directoryHash: snapshot.directoryHash,
      file,
      generatedAt: generated_at,
      graphCompletedAt: graph_completed_at,
    },
    snapshot: {
      sha256: metadata.sha256,
      bytes: bytes.length,
      ...graph.size(),
      revisions: revisions.length,
      completeRevisions: revisions.filter((revision) => revision.complete).length,
      rootFollow: graph.getListRevision(root, 3),
      rootMute: graph.getListRevision(root, 10000),
    },
  }

  const stage = join(directory, '.tmp-refresh-social-graph')
  await rm(stage, { recursive: true, force: true })
  await mkdir(stage, { recursive: true })
  try {
    await writeFile(join(stage, 'graph.bin'), bytes)
    await writeFile(join(stage, 'provenance.json'), JSON.stringify(provenance, null, 2) + '\n')
    await rename(join(stage, 'graph.bin'), join(directory, 'public/socialGraph.bin'))
    await rename(join(stage, 'provenance.json'), provenancePath)
  } finally {
    await rm(stage, { recursive: true, force: true })
  }

  console.log(`Verified signed graph ${snapshot.eventId}, ${bytes.length} bytes, ${provenance.snapshot.users} users`)
  return provenance
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  await refreshSocialGraph()
}
