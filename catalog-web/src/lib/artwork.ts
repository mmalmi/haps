import { encryptionMode, nhashDecode, nhashEncode } from '@hashtree/core'

export const maxArtworkBytes = 2 * 1024 * 1024

// One immutable CHK object. No paths, alternate origins, named trees or keyless hashes.
export function artworkCid(url: string) {
  if (typeof url !== 'string' || url.length > 140 || !url.startsWith('htree://nhash1')) return
  const hash = url.slice('htree://'.length)
  try {
    const cid = nhashDecode(hash)
    if (cid.key && !encryptionMode(cid.key)?.startsWith('rnd-') && nhashEncode(cid) === hash) {
      return { hash: cid.hash, key: cid.key }
    }
  } catch { /* malformed listing */ }
}

export function artworkSource(url: string) {
  return artworkCid(url) ? 'https://appstore.iris.to/artwork/' + url.slice('htree://'.length) : url
}
