import { describe, expect, it } from 'vitest'
import { finalizeEvent, generateSecretKey, type Event } from 'nostr-tools'
import { latestByAddress, parseApp, parseRelease, parseAsset, preferredApkUrl } from '../src/lib/zapstore'

const signer = generateSecretKey(), other = generateSecretKey()
function sign(kind: number, tags: string[][], key = signer, content = '', created_at = 100): Event {
  return finalizeEvent({ kind, tags, content, created_at }, key)
}
const id = 'org.example.notes'
const appTags = [
  ['d', id],
  ['name', 'Notes'],
  ['f', 'android-arm64-v8a'],
  ['image', 'https://cdn.zapstore.dev/' + 'a'.repeat(64)],
  ['image', 'https://evil.example/track.png'],
  ['url', 'https://notes.example'],
  ['repository', 'javascript:alert(1)'],
  ['license', 'MIT'],
]
const announcement = sign(32267, appTags)
const app = parseApp(announcement)!
const fileTags = [
  ['i', id + '.android'],
  ['version', '35'],
  ['m', 'application/vnd.android.package-archive'],
  ['f', 'android-arm64-v8a'],
  ['x', 'f'.repeat(64)],
  ['size', '1048576'],
  ['min_platform_version', '8.0'],
  ['url', 'https://cdn.example.org/' + 'f'.repeat(64)],
  ['url', 'https://files.example.org/notes-2026.1.apk'],
  ['url', 'javascript:alert(1)'],
]
const asset = sign(3063, fileTags, other)
const releaseTags = [['i', id], ['version', '2026.1'], ['d', id + '@2026.1'], ['e', asset.id]]
const release = parseRelease(sign(30063, releaseTags), app)!

describe('Zapstore signed catalog', () => {
  it('displays verified-origin Iris artwork links only at immutable image paths', () => {
    const hash = 'b'.repeat(64)
    const url = 'https://cdn.iris.to/' + hash + '.png'
    const urls = [url, url, url + '?tracking=1', url + '#x', url.replace('cdn.', 'upload.'),
      url.replace('cdn.iris.to', 'cdn.iris.to.example'), url.replace(hash, hash.toUpperCase()), url.slice(0, -4)]
    const event = sign(32267, [...appTags, ['icon', url], ...urls.map(u => ['image', u])])
    expect(parseApp(event)?.images).toEqual(['https://cdn.zapstore.dev/' + 'a'.repeat(64), url])
    expect(parseApp(event)?.icon).toBe(url)
    expect(parseApp(sign(32267, [...appTags, ['icon', url.replace('cdn.', 'upload.')]]))?.icon).toBeUndefined()
    expect(parseApp(sign(32267, [...appTags, ['icon', url + '?tracking=1']]))?.icon).toBeUndefined()
  })
  it('resolves a release to the exact APK event, including different asset IDs, versions, and signers', () => {
    expect(app.name).toBe('Notes')
    expect(app.path).toMatch(/^\/#\/npub1[a-z0-9]+\/org\.example\.notes$/)
    expect(app.images).toEqual(['https://cdn.zapstore.dev/' + 'a'.repeat(64)])
    expect(app.url).toBe('https://notes.example/')
    expect(app.repository).toBeUndefined()
    expect(app.license).toBe('MIT')
    expect(release.version).toBe('2026.1')
    const parsedAsset = parseAsset(asset, release)
    expect(parsedAsset?.hash).toBe('f'.repeat(64))
    expect(parsedAsset?.size).toBe(1048576)
    expect(parsedAsset?.minPlatform).toBe('8.0')
    expect(parsedAsset?.urls).toEqual([
      'https://cdn.example.org/' + 'f'.repeat(64),
      'https://files.example.org/notes-2026.1.apk',
    ])
    expect(preferredApkUrl(parsedAsset)).toBe('https://files.example.org/notes-2026.1.apk')
    expect(parseAsset(sign(3063, fileTags), release)).toBeUndefined()
  })
  it('renders signed Android CHK icons and screenshots through the same artwork endpoint', () => {
    const url = "htree://nhash1qqsyf9e9lzwa60evkuewc8rxygfcquv7uq2ye4ezdg8mpaq7wxff24q9yyq4u0fc9k6dmq74n2jhgfun444hjq6qn6r9eqauh32gx5zf7ppmc9gufux7q"
    const parsed = parseApp(sign(32267, [...appTags, ['icon', url], ['image', url], ['image', url + '/path']]))!
    expect(parsed.icon).toBe(url.replace('htree://', 'https://appstore.iris.to/artwork/'))
    expect(parsed.images).toEqual([...app.images, parsed.icon])
  })
  it('rejects altered signatures, future dates, ambiguous identifiers, and Haps heads', () => {
    expect(parseApp({ ...announcement, content: 'changed' })).toBeUndefined()
    expect(parseApp(sign(32267, appTags, signer, '', Math.floor(Date.now()/1000) + 3600))).toBeUndefined()
    expect(parseApp(sign(32267, [...appTags, ['d', 'other']]))).toBeUndefined()
    expect(parseApp(sign(32267, [...appTags, ['haps_head', '1']]))).toBeUndefined()
    expect(parseApp(sign(32267, [['d', '../apps'], ...appTags.slice(1)]))).toBeUndefined()
  })
  it('keeps listings by different keys distinct and rejects an unrelated signer or app coordinate', () => {
    const otherApp = parseApp(sign(32267, appTags, other))!
    const updated = parseApp(sign(32267, appTags, signer, 'changed', 110))!
    expect(latestByAddress([app, otherApp, updated]).map(a => a.event.id)).toEqual([updated.event.id, otherApp.event.id])
    expect(parseRelease(sign(30063, releaseTags, other), app)).toBeUndefined()
    expect(parseRelease(sign(30063, [...releaseTags, ['a', '32267:' + otherApp.event.pubkey + ':' + id]]), app)).toBeUndefined()
  })
  it('does not present a non-APK or invalid digest as an Android artifact', () => {
    for (const [field, value] of [['x', 'wrong'], ['m', 'text/html']]) {
      const file = sign(3063, fileTags.map(t => t[0] === field ? [field, value] : t))
      const ownerRelease = parseRelease(sign(30063, [...releaseTags.slice(0, -1), ['e', file.id]]), app)!
      expect(parseAsset(file, ownerRelease)).toBeUndefined()
    }
  })
})
