// Build one unsigned software-listing update from a verified predecessor. No network or signing.
import { createHash } from 'node:crypto'
import { readFileSync, realpathSync, statSync } from 'node:fs'
import { dirname, isAbsolute, relative, resolve, sep } from 'node:path'
import { parseArgs } from 'node:util'
import { pathToFileURL } from 'node:url'
import { encryptObject, nhashEncode, sha256 } from '@hashtree/core'
import { artworkCid, maxArtworkBytes } from '../src/lib/artwork.ts'
import { verifyEvent } from 'nostr-tools/pure'
import { isIrisScreenshot, listingImage } from '../src/lib/listing-metadata.ts'

function requireThat(value, message) {
  if (!value) throw new Error(message)
}
function fields(value, allowed, label) {
  requireThat(value && typeof value === 'object' && !Array.isArray(value) &&
    Object.keys(value).every(key => allowed.includes(key)), 'Invalid fields in ' + label)
}
function text(value, max, label) {
  requireThat(typeof value === 'string' && value.trim() && value.length <= max, 'Invalid ' + label)
  return value
}
// Public source only: a named Hashtree publisher (never `self` or a link key) or a plain HTTPS repository.
function repository(value) {
  requireThat(typeof value === 'string' && value.length <= 2048 &&
    (/^htree:\/\/npub1[ac-hj-np-z02-9]{58}(\/[A-Za-z0-9_-][A-Za-z0-9._-]*){1,5}$/.test(value) ||
      /^https:\/\/[a-z0-9.-]+\/[^\s?#@]+$/i.test(value)), 'Expected a public htree://npub1…/repo or https:// repository')
  return value
}
async function media(asset, dir, androidField) {
  fields(asset, ['file', 'url'], 'artwork')
  requireThat(typeof asset.file === 'string' && !isAbsolute(asset.file) &&
    (asset.url === undefined || (typeof asset.url === 'string' && listingImage(asset.url, androidField))), 'Expected a relative artwork file and immutable raster image URL')
  const root = realpathSync(dir)
  const file = realpathSync(resolve(root, asset.file))
  const rel = relative(root, file)
  requireThat(rel && rel !== '..' && !rel.startsWith('..' + sep) && !isAbsolute(rel), 'Artwork must be inside the listing source directory')
  const stat = statSync(file)
  requireThat(stat.isFile(), 'Expected a regular image file')
  const cid = asset.url && artworkCid(asset.url)
  if (asset.url === undefined || cid) requireThat(stat.size <= maxArtworkBytes, 'Artwork exceeds 2 MiB')
  const bytes = readFileSync(file)
  const isPng = bytes.subarray(0, 8).equals(Buffer.from('89504e470d0a1a0a', 'hex'))
  if (androidField === 'image' && isIrisScreenshot(asset.url)) requireThat(isPng, 'Expected PNG screenshot bytes')
  const isJpeg = bytes.subarray(0, 3).equals(Buffer.from('ffd8ff', 'hex'))
  const isWebp = bytes.toString('ascii', 0, 4) === 'RIFF' && bytes.toString('ascii', 8, 12) === 'WEBP'
  requireThat(isPng || isJpeg || isWebp, 'Artwork must be PNG, JPEG or WebP')
  if (asset.url === undefined || cid) {
    requireThat(bytes.length <= maxArtworkBytes, 'Artwork exceeds 2 MiB')
    const mode = cid?.key.length === 32 ? 'legacy-chk' : 'chk-v1'
    const { ciphertext, key } = await encryptObject(bytes, mode)
    const url = 'htree://' + nhashEncode({ hash: await sha256(ciphertext), key })
    requireThat(asset.url === undefined || asset.url === url, 'Artwork CHK differs from URL')
    return url
  }
  const hash = createHash('sha256').update(bytes).digest('hex')
  requireThat(new URL(asset.url).pathname.split('/')[1].split('.')[0] === hash, 'Artwork SHA-256 differs from URL')
  return asset.url
}

export async function prepareListing(source, previous, expectedHead, dir, now = Math.floor(Date.now() / 1000)) {
  fields(source, ['schema', 'channel', 'publisher', 'id', 'name', 'summary', 'description', 'repository', 'icon', 'images'], 'listing')
  requireThat(source.schema === 'haps.listing.v1' && ['haps', 'zapstore'].includes(source.channel), 'Unknown listing schema or channel')
  const android = source.channel === 'zapstore'
  requireThat(verifyEvent(structuredClone(previous)) && previous.id === expectedHead && previous.kind === 32267 &&
    previous.pubkey === source.publisher, 'Expected the signed predecessor of this publisher and kind')
  const d = previous.tags.filter(t => t[0] === 'd')
  requireThat(d.length === 1 && d[0][1] === source.id, 'Listing coordinate differs')
  const marker = previous.tags.filter(t => t[0] === 'haps_head')
  if (android) {
    requireThat(!marker.length && previous.tags.some(t => t[0] === 'f' && t[1]?.startsWith('android-')), 'Expected an Android app listing')
  } else {
    requireThat(marker.length === 1 && marker[0][1] === '1' && JSON.parse(previous.content).schema === 'haps.package-head.v1', 'Expected a Haps v1 package head')
  }
  requireThat(['name', 'summary', 'description', 'repository', 'icon', 'images'].some(key => Object.hasOwn(source, key)), 'Expected at least one listing change')
  const replacements = new Map()
  let content = previous.content
  for (const [key, limit] of [['name', 200], ['summary', 360], ['description', 4096]]) {
    if (!Object.hasOwn(source, key)) continue
    const value = text(source[key], limit, key)
    if (android && key === 'description') content = value
    else replacements.set(key, [value])
  }
  if ('repository' in source) replacements.set('repository', source.repository === null ? [] : [repository(source.repository)])
  if ('icon' in source) replacements.set('icon', source.icon === null ? [] : [await media(source.icon, dir, android ? 'icon' : undefined)])
  if ('images' in source) {
    requireThat(Array.isArray(source.images) && source.images.length <= 8, 'Expected up to eight screenshots')
    const urls = []
    for (const asset of source.images) urls.push(await media(asset, dir, android ? 'image' : undefined))
    requireThat(new Set(urls).size === urls.length, 'Duplicate screenshot')
    replacements.set('image', urls)
  }
  const changed = content !== previous.content || [...replacements].some(([key, values]) =>
    JSON.stringify(previous.tags.filter(t => t[0] === key)) !== JSON.stringify(values.map(v => [key, v])))
  if (!changed) return null
  requireThat(Number.isSafeInteger(previous.created_at) && previous.created_at < now, 'Wait for a timestamp newer than the predecessor')
  const tags = previous.tags.filter(t => !replacements.has(t[0]))
  for (const [key, values] of replacements) for (const value of values) tags.push([key, value])
  const draft = { pubkey: source.publisher, created_at: now, kind: 32267, tags, content }
  if (!android) requireThat(Buffer.byteLength(JSON.stringify({...draft, id: '0'.repeat(64), sig: '0'.repeat(128)})) <= 32768, 'Listing exceeds the Haps discovery limit')
  return draft
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  try {
    const { values } = parseArgs({ options: { source: {type: 'string'}, head: {type: 'string'}, 'expect-head': {type: 'string'} } })
    requireThat(values.source && values.head && values['expect-head'], 'Usage: prepare-listing.mjs --source LISTING.json --head SIGNED.json --expect-head EVENT_ID')
    const read = path => JSON.parse(readFileSync(path, 'utf8'))
    const draft = await prepareListing(read(values.source), read(values.head), values['expect-head'], dirname(resolve(values.source)))
    if (draft) console.log(JSON.stringify(draft))
    else console.error('Listing already matches. No draft emitted.')
  } catch (error) { console.error(error.message); process.exitCode = 1 }
}
