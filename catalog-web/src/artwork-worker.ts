import { decryptObject, sha256 } from '@hashtree/core'
import { artworkCid, maxArtworkBytes } from './lib/artwork'

function rasterType(data: Uint8Array) {
  const starts = (...bytes: number[]) => bytes.every((value, i) => data[i] === value)
  if (starts(137, 80, 78, 71, 13, 10, 26, 10)) return 'image/png'
  if (starts(255, 216, 255)) return 'image/jpeg'
  if (starts(82, 73, 70, 70) && String.fromCharCode(...data.slice(8, 12)) === 'WEBP') return 'image/webp'
}

async function readObject(response: Response) {
  const limit = maxArtworkBytes + 16
  if (response.status !== 200 || !response.body || Number(response.headers.get('Content-Length')) > limit) {
    await response.body?.cancel()
    throw new Error('Artwork unavailable')
  }
  const reader = response.body.getReader()
  const chunks: Uint8Array[] = []
  let length = 0
  for (;;) {
    const { done, value } = await reader.read()
    if (done) break
    length += value.length
    if (length > limit) {
      await reader.cancel()
      throw new Error('Artwork too large')
    }
    chunks.push(value)
  }
  const bytes = new Uint8Array(length)
  let offset = 0
  for (const chunk of chunks) {
    bytes.set(chunk, offset)
    offset += chunk.length
  }
  return bytes
}

// Give social crawlers and thumbnail services a fetchable HTTPS representation.
// Only the ciphertext digest goes upstream. Never fetch a URL supplied by a listing.
export async function serveArtwork(request: Request, get = fetch) {
  if (!['GET', 'HEAD'].includes(request.method)) return new Response(null, { status: 405 })
  const { pathname, search } = new URL(request.url)
  const cid = !search && artworkCid('htree://' + pathname.slice('/artwork/'.length))
  if (!cid) return new Response(null, { status: 404 })
  try {
    const hex = Array.from(cid.hash, b => b.toString(16).padStart(2, '0')).join('')
    const data = await readObject(await get('https://cdn.iris.to/' + hex + '.bin', {
      redirect: 'manual', signal: AbortSignal.timeout(8000),
    }))
    if (!(await sha256(data)).every((b, i) => b === cid.hash[i])) throw new Error('Digest mismatch')
    const bytes = await decryptObject(data, cid.key, { maxSize: maxArtworkBytes })
    const type = rasterType(bytes)
    if (!type) return new Response(null, { status: 415 })
    return new Response(request.method === 'HEAD' ? null : new Uint8Array(bytes), { headers: {
      'Content-Type': type,
      'Content-Length': String(bytes.length),
      'X-Content-Type-Options': 'nosniff',
      'Content-Security-Policy': "default-src 'none'; sandbox",
      'Cache-Control': 'public, max-age=31536000, immutable',
    } })
  } catch {
    return new Response(null, { status: 502, headers: { 'Cache-Control': 'no-store' } })
  }
}

export default {
  fetch(request: Request, env: { ASSETS: { fetch: typeof fetch } }) {
    return new URL(request.url).pathname.startsWith('/artwork/') ? serveArtwork(request) : env.ASSETS.fetch(request)
  },
}
