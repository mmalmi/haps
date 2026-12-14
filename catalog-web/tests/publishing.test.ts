import { browserUrl, catalogUrl } from '../src/lib/router.svelte'
import { siteLinks } from '../src/lib/site-links'
import { describe, expect, it } from 'vitest'
import { publishingFiles } from '../scripts/publishing'

describe('Haps publishing guide', () => {
  it('builds the walkthrough and reference for non-JS readers from the same Markdown', () => {
    const files = publishingFiles()
    const html = files['publish/index.html']
    const md = files['publish.md']
    for (const token of ['#browser-games', 'haps pack haps.toml --target iris-game-v1', 'git config haps.publisher', 'haps publish catalog', 'Update listing text and artwork']) {
      expect(html).toContain(token)
      if (!token.startsWith('#')) expect(md).toContain(token)
    }
    expect(html).toContain('id="browser-games"')
    expect(html).toContain('<details id="signing-keys">')
    expect(html).toContain('rel="alternate" type="text/markdown" href="/publish.md"')
    expect(html).not.toContain('href="README.md')
    expect(md).not.toContain('](README.md')
    for (const text of [html, md]) {
      expect(text).toContain('/haps/README.md?anchor=release-audits')
      expect(text).not.toContain('/haps/README.md#')
    }
    for (const [, id] of html.matchAll(/href="#([^"]+)"/g)) expect(html).toContain('id="' + id + '"')
    for (const file of ['publish/', 'publish.md']) expect(files['llms.txt']).toContain('https://appstore.iris.to/' + file)
  })

  it('regenerates both formats and the page title when the source changes', () => {
    const files = publishingFiles('# A new guide\n\nA unique instruction.\n\n## Reference\n\n### Topic\n\nExample.')
    expect(files['publish/index.html']).toContain('<title>A new guide')
    for (const file of ['publish/index.html', 'publish.md'] as const) {
      expect(files[file]).toContain('A unique instruction.')
      expect(files[file]).toContain('Example.')
    }
  })
})


it('stays on Drive for local guides and uses the launcher from hosted trees', () => {
  const drive = siteLinks(new URL('http://test.iris.localhost:19181/'))
  expect(drive.games).toMatch(/^http:\/\/games\.npub1\w{58}\.iris\.localhost:19181\/create.html$/)
  expect(drive.install).toBe('/install/index.html')
  expect(drive.publish).toBe('/publish/index.html')
  const hosted = siteLinks(new URL('https://test.hashtree.cc/'))
  expect(hosted.games).toMatch(/^https:\/\/apps.iris.to\/#\/npub1\w{58}\/games\/create.html$/)
  expect(siteLinks(new URL('https://appstore.iris.to/')).games).toBe('https://games.iris.to/create')
})

it('keeps release selection on refresh without exposing transport parameters', () => {
  const route = new URL('http://store.iris.localhost:19181/publisher/game/0.1.1?platform=iris-game-v1')
  const browser = browserUrl(route)
  expect(browser.pathname).toBe('/index.html')
  expect(catalogUrl(browser).href).toBe(route.href)
  const frame = new URL('https://store.hashtree.cc/htree/owner/appstore/index.html?htree_c=private&htree_r=2')
  expect(catalogUrl(frame).href).toBe('https://store.hashtree.cc/')
  const web = new URL('https://appstore.iris.to/faq')
  expect(browserUrl(web).href).toBe(web.href)
})
