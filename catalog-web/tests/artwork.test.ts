import { describe, expect, it, vi } from 'vitest'
import { encryptObject, nhashEncode, sha256 } from '@hashtree/core'
import { serveArtwork } from '../src/artwork-worker'
import { listingImage, nativeListingMetadata } from '../src/lib/listing-metadata'

const png = Uint8Array.from(atob('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+ip1sAAAAASUVORK5CYII='), c => c.charCodeAt(0))
const endpoint = 'https://appstore.iris.to/artwork/'

async function fixture(bytes: Uint8Array, mode: 'legacy-chk' | 'chk-v1' | 'rnd-v1' | 'rnd-deflate-v1' = 'chk-v1') {
  const { ciphertext, key } = await encryptObject(bytes, mode)
  const hash = await sha256(ciphertext)
  const id = nhashEncode({ hash, key })
  return { hash, key, id, url: 'htree://' + id, request: new Request(endpoint + id), ciphertext }
}

describe('encrypted listing artwork', () => {
  it('shows up to sixteen screenshots in the order of the listing', () => {
    const urls = Array.from({ length: 20 }, (_, i) => `https://cdn.iris.to/${i.toString(16).padStart(64, '0')}.png`)
    expect(nativeListingMetadata(urls.map(url => ['image', url])).images).toEqual(urls.slice(0, 16))
  })

  for (const mode of ['legacy-chk', 'chk-v1'] as const) {
    it('serves verified ' + mode + ' rasters to image clients', async () => {
      const { id, url, request, ciphertext, hash } = await fixture(png, mode)
      expect(listingImage(url)).toBe(true)
      expect(listingImage(url, 'image')).toBe(true)
      expect(nativeListingMetadata([['image',url],['image',url]]).images).toEqual([endpoint + id])
      const get = vi.fn(async () => new Response(new Uint8Array(ciphertext)))
      const response = await serveArtwork(request, get)
      expect(get).toHaveBeenCalledWith('https://cdn.iris.to/' + Array.from(hash, b => b.toString(16).padStart(2, '0')).join('') + '.bin', expect.objectContaining({ redirect: 'manual' }))
      expect(response.headers.get('Content-Type')).toBe('image/png')
      expect(new Uint8Array(await response.arrayBuffer())).toEqual(png)
      const head = await serveArtwork(new Request(request, {method:'HEAD'}), get)
      expect(head.status).toBe(200)
      expect(head.body).toBeNull()
    })
  }
  it('rejects invalid addresses before fetching', async () => {
    const { id, hash } = await fixture(png)
    const rnd = await fixture(png, 'rnd-v1')
    const rndDeflate = await fixture(png, 'rnd-deflate-v1')
    const get = vi.fn()
    for (const invalid of [nhashEncode(hash), id + '/file', id + '?server=evil', id.toUpperCase(), id.slice(1), rnd.id, rndDeflate.id]) {
      expect(listingImage('htree://' + invalid)).toBe(false)
      expect((await serveArtwork(new Request(endpoint + invalid), get)).status).toBe(404)
    }
    expect(get).not.toHaveBeenCalled()
  })
  it('rejects oversized, redirected, tampered, wrong-key and non-image responses', async () => {
    const { request, ciphertext, hash } = await fixture(png)
    for (const response of [new Response(new Uint8Array(2 * 1024 * 1024 + 17)), new Response(null, {status:302}), new Response(png)]) {
      expect((await serveArtwork(request, async () => response)).status).toBe(502)
    }
    const wrong = new Request(endpoint + nhashEncode({ hash, key: new Uint8Array(32) }))
    expect((await serveArtwork(wrong, async () => new Response(new Uint8Array(ciphertext)))).status).toBe(502)
    const svg = await fixture(new TextEncoder().encode('<svg/>'))
    expect((await serveArtwork(svg.request, async () => new Response(new Uint8Array(svg.ciphertext)))).status).toBe(415)
  })
})
