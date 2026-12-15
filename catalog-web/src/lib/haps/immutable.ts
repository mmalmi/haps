// Read and verify an immutable Haps catalog directly from an nhash1... Hashtree root
// (matching `haps install nhash1...` in src/cli_hash.rs and src/repository.rs).
// Never queries Nostr relays, so private CHK-encrypted releases stay local to the fragment.
import { nhashDecode } from '@hashtree/core'
import type { Event } from 'nostr-tools/pure'
import { readJsonAt, readRootFile } from '../net/hashtree'
import { APP_KIND, verifyRelease, verifySigned, type Release } from './model'
import { compareVersions } from './semver'
import { ensure, object, parseCid, string, tagValue } from './validate'

const MAX_IMMUTABLE_RELEASES = 128
const MAX_CONCURRENT_READS = 8

export interface ImmutableCatalogSnapshot {
  nhash: string
  payload: string
  publisher: string
  sequence: number
  releases: Release[]
  truncated: boolean
}

export interface ImmutableReader {
  readRoot: (path: string, signal?: AbortSignal) => Promise<Uint8Array | null>
  readJson: (cid: string, signal?: AbortSignal) => Promise<unknown | null>
}

export function verifyCatalogEvent(event: Event): { publisher: string; sequence: number; root: string } {
  verifySigned(event)
  ensure(event.kind === APP_KIND, 'unexpected catalog event kind')
  ensure(tagValue(event.tags, 'd') === 'haps/catalog/v1', 'not a Haps catalog')
  const parsed = object(JSON.parse(event.content), ['schema', 'sequence', 'root'], ['schema', 'sequence', 'root'], 'catalog root')
  ensure(parsed.schema === 'haps.catalog.v1', 'unsupported catalog schema')
  ensure(typeof parsed.sequence === 'number' && Number.isSafeInteger(parsed.sequence) && parsed.sequence >= 0, 'invalid catalog sequence')
  const root = string(parsed.root, 'catalog root cid')
  parseCid(root)
  return { publisher: event.pubkey, sequence: parsed.sequence, root }
}

export async function loadImmutableCatalog(
  nhash: string,
  signal?: AbortSignal,
  reader?: ImmutableReader,
): Promise<ImmutableCatalogSnapshot> {
  ensure(/^nhash1[a-z0-9]{1,220}$/.test(nhash), 'immutable link must use a valid nhash1… address')
  nhashDecode(nhash)
  const payload = `htree://${nhash}`
  const io: ImmutableReader = reader ?? {
    readRoot: (path, sig) => readRootFile(payload, path, sig),
    readJson: (cid, sig) => readJsonAt(payload, cid, sig),
  }

  const catalogBytes = await io.readRoot('catalog.json', signal)
  ensure(catalogBytes !== null, 'catalog.json not found in this immutable snapshot')
  const catalogEvent = JSON.parse(new TextDecoder().decode(catalogBytes)) as Event
  const { publisher, sequence, root } = verifyCatalogEvent(catalogEvent)

  const rawCatalog = await io.readJson(root, signal)
  ensure(rawCatalog !== null, 'catalog metadata block unavailable')
  const catalog = object(rawCatalog, ['releases', 'search', 'packages'], ['releases'], 'catalog')
  ensure(Array.isArray(catalog.releases), 'catalog releases must be a list')
  ensure(catalog.releases.length <= 10_000, 'catalog is too large')

  const truncated = catalog.releases.length > MAX_IMMUTABLE_RELEASES
  // Catalog releases are appended chronologically, so keep the newest entries when bounded.
  const cids = catalog.releases.slice(-MAX_IMMUTABLE_RELEASES).map((entry) => {
    const cid = string(entry, 'release cid')
    parseCid(cid)
    return cid
  })
  const releases: Release[] = []
  let nextIndex = 0
  let failed = false
  const worker = async () => {
    while (!failed) {
      const idx = nextIndex++
      if (idx >= cids.length) return
      if (signal?.aborted) throw new DOMException('Aborted', 'AbortError')
      try {
        const rawEvent = await io.readJson(cids[idx], signal)
        if (signal?.aborted) throw new DOMException('Aborted', 'AbortError')
        if (!rawEvent || typeof rawEvent !== 'object') continue
        const release = verifyRelease(rawEvent as Event)
        ensure(release.event.pubkey === publisher, 'release signer does not match catalog publisher')
        releases.push(release)
      } catch (error) {
        failed = true
        throw error
      }
    }
  }
  await Promise.all(Array.from({ length: Math.min(MAX_CONCURRENT_READS, cids.length) }, worker))
  releases.sort(
    (a, b) =>
      a.package.name.localeCompare(b.package.name) ||
      compareVersions(b.package.version, a.package.version) ||
      a.package.target.localeCompare(b.package.target),
  )
  return { nhash, payload, publisher, sequence, releases, truncated }
}
