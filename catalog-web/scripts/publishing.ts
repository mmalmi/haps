import { readFileSync } from 'node:fs'
import { Marked } from 'marked'
import { CATALOG_ORIGIN, HAPS_SOURCE_URL, HAPS_PUBLISH_URL } from '../src/lib/config'

const canonical = CATALOG_ORIGIN + HAPS_PUBLISH_URL

// Only repository-owned Markdown enters the build. Code examples stay inert.
export function publishingGuide(source = readFileSync(new URL('../../PUBLISHING.md', import.meta.url), 'utf8')) {
  // Iris Git already routes on the fragment and reads section IDs from ?anchor=.
  const markdown = source.replace(/\]\(((?:[\w.-]+\/)*[\w.-]+\.(?:md|json))(?:#([\w-]+))?\)/g,
    (_, file, anchor) => `](${HAPS_SOURCE_URL}/${file}${anchor ? '?anchor=' + anchor : ''})`)
  const sections: string[] = []
  let title = ''
  let referenceOpen = false
  const renderer = new Marked({
    renderer: {
      html() { throw new Error('Use Markdown instead of embedded HTML in PUBLISHING.md') },
      heading({ tokens, text, depth }) {
        const label = this.parser.parseInline(tokens)
        const id = text.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '')
        if (depth === 1) {
          title = label
          return `<h1>${label}</h1>`
        }
        if (depth === 2) sections.push(`<a href="#${id}">${label}</a>`)
        if (depth === 3) {
          const close = referenceOpen ? '</details>' : ''
          referenceOpen = true
          return `${close}<details id="${id}"><summary>${label}</summary>`
        }
        return `<h${depth} id="${id}">${label}</h${depth}>`
      },
    },
  })
  const article = renderer.parse(markdown, { async: false }) + (referenceOpen ? '</details>' : '')
  const content = `    <nav aria-label="On this page">${sections.join('\n')}</nav>
    <article>
      <div class="actions">
        <button type="button" id="prompt" hidden>Copy agent prompt</button>
        <button type="button" id="link" hidden>Copy URL</button>
        <a href="/publish.md">Raw Markdown</a>
        <span role="status"></span>
      </div>
      ${article}
    </article>`
  return { title, content, markdown }
}

export function publishingFiles(source?: string) {
  const { title, content, markdown } = publishingGuide(source)
  const description = 'Package and test native apps and Iris Games locally, then sign, publish and verify releases with Haps.'
  const html = `<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>${title} · Iris App Store</title>
  <meta name="description" content="${description}">
  <meta name="color-scheme" content="dark">
  <meta name="theme-color" content="#101113">
  <link rel="canonical" href="${canonical}">
  <link rel="alternate" type="text/markdown" href="/publish.md">
  <link rel="alternate" type="text/plain" href="/llms.txt">
  <link rel="icon" href="/haps.svg">
  <link rel="stylesheet" href="/publish.css">
  <script type="module" src="/publish.js"></script>
</head>
<body class="publish-page">
  <header>
    <a class="brand" href="/"><img src="/mark.svg" width="28" height="28" alt="">Iris App Store</a>
    <a href="/install/">Get Haps</a>
  </header>
  <main class="publish-guide">
${content}
  </main>
</body>
</html>
`
  return {
    'publish/index.html': html,
    'publish.md': markdown,
    'llms.txt': `# Iris App Store

- [Publish with Haps](${canonical}) — ${description}
- [Browser games](${canonical}#browser-games)
- [Publishing guide in Markdown](${CATALOG_ORIGIN}/publish.md)
- [Install Haps](${CATALOG_ORIGIN}/install/)
- [Haps source](${HAPS_SOURCE_URL})
`,
    'sitemap.xml': `<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
${['/', '/install/', HAPS_PUBLISH_URL].map(path => `  <url><loc>${CATALOG_ORIGIN}${path}</loc></url>`).join('\n')}
</urlset>\n`,
  }
}
