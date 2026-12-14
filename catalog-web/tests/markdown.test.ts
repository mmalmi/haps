import { finalizeEvent, generateSecretKey } from 'nostr-tools/pure'
import { noteEncode, npubEncode, nprofileEncode } from 'nostr-tools/nip19'
import { describe, expect, it } from 'vitest'
import { hasMarkdownSyntax, resolvePackageDescriptions } from '../src/lib/listing-metadata'
import {
  collectMentionPubkeys,
  markdownImage,
  markdownLink,
  parseMarkdown,
  type MarkdownNode,
} from '../src/lib/markdown'
import { plainSummary } from '../src/lib/names.svelte'
import { parseApp, parseRelease } from '../src/lib/zapstore'

function flatten(nodes: MarkdownNode[]): MarkdownNode[] {
  return nodes.flatMap((node) => [node, ...('children' in node ? flatten(node.children) : [])])
}

describe('catalog-web Markdown parser', () => {
  it('preserves Markdown structure, nesting, tables, and literal code', () => {
    const nodes = flatten(
      parseMarkdown(`# Heading

## Reports on exits

Text with **bold**, *emphasis* and ~~removed~~.

- **Report a problem**, on the shop's new *Reports* card:
  - Nested bullet with \`fips-exit-pay find\`.

5. Ordered
6. Next

> A quotation.

| Column | Value |
| --- | --- |
| One | Two |

\`literal <b>&</b>\`

\`\`\`html
<script>alert(1)</script>
\`\`\`

---
`),
    )
    const elements = nodes.filter((node) => node.type === 'element')
    expect(elements.map((node) => node.tag)).toEqual(
      expect.arrayContaining(['h1', 'h2', 'strong', 'em', 's', 'ul', 'ol', 'li', 'blockquote', 'table', 'th', 'td']),
    )
    expect(elements.find((node) => node.tag === 'ol')?.start).toBe(5)
    const list = elements.find((node) => node.tag === 'ul')
    expect(list && flatten(list.children).filter((node) => node.type === 'element' && node.tag === 'ul')).toHaveLength(1)
    expect(nodes.filter((node) => node.type === 'code')).toEqual([
      { type: 'code', block: false, text: 'fips-exit-pay find' },
      { type: 'code', block: false, text: 'literal <b>&</b>' },
      { type: 'code', block: true, text: '<script>alert(1)</script>\n' },
    ])
    expect(nodes.some((node) => node.type === 'rule')).toBe(true)
  })

  it('never turns untrusted HTML or executable URL schemes into active nodes', () => {
    const unsafe = [
      'javascript:alert(1)',
      'JaVaScRiPt:alert(1)',
      'java\tscript:alert(1)',
      'data:text/html,<script>alert(1)</script>',
      'vbscript:alert(1)',
      'file:///private/file',
      'blob:https://example.test/untrusted',
      '//example.test/relative',
      '/relative',
      'https://user:pass@example.test/secret',
    ]
    for (const url of unsafe) {
      expect(markdownLink(url), url).toBeNull()
      expect(markdownImage(url), url).toBeNull()
    }
    expect(markdownImage('http://example.test/insecure.png')).toBeNull()

    const nodes = flatten(
      parseMarkdown(`<script>window.catalogXss = 1</script>

<img src=x onerror="window.catalogXss = 2">

[run](jav&#x61;script:alert%281%29)
![run](data:image/png;base64,abcd)
[run](vbscript:alert%281%29)
`),
    )
    expect(nodes.filter((node) => node.type === 'link' || node.type === 'image')).toEqual([])
    expect(nodes.some((node) => node.type === 'text' && node.text.includes('<script>'))).toBe(true)
    expect(nodes.some((node) => node.type === 'text' && node.text === 'run')).toBe(true)
  })

  it('retains verified Nostr routes, safe external links, and https images without fuzzy-linking bare domains', () => {
    const pubA = 'a'.repeat(64)
    const pubB = 'c'.repeat(64)
    const npub = npubEncode(pubA)
    const nprofile = nprofileEncode({ pubkey: pubB })
    const note = noteEncode('b'.repeat(64))

    const tree = parseMarkdown(`nostr:${npub}, @${npub} and [profile](nostr:${nprofile}) and [post](nostr:${note})

Check org.fips.android and relay.primal.net or https://example.test/read?a=1&b=2

[safe](https://example.test/docs "Docs")

![photo](https://cdn.iris.to/photo.png "A title")`)
    const nodes = flatten(tree)
    const hrefs = nodes.filter((node) => node.type === 'link').map((node) => node.link.href)
    expect(hrefs).toEqual([
      `/#/${npub}`,
      `/#/${npub}`,
      `/#/${npubEncode(pubB)}`,
      `https://social.iris.to/${note}`,
      'https://example.test/read?a=1&b=2',
      'https://example.test/docs',
    ])
    expect(hrefs.some((href) => href.includes('org.fips.android') || href.includes('relay.primal.net'))).toBe(false)
    expect(collectMentionPubkeys(tree)).toEqual([pubA])
    expect(nodes.filter((node) => node.type === 'image')).toEqual([
      { type: 'image', src: 'https://cdn.iris.to/photo.png', alt: 'photo', title: 'A title' },
    ])
    expect(markdownLink('mailto:reader@example.test')).toEqual({
      href: 'mailto:reader@example.test',
      external: true,
    })
  })
})

describe('package description resolution and Zapstore long release notes', () => {
  it('routes markdown descriptions to longDescription while keeping plain summaries concise', () => {
    expect(hasMarkdownSyntax('Private messaging without a phone number.')).toBe(false)
    expect(hasMarkdownSyntax('Uses snake_case_identifier cleanly.')).toBe(false)
    expect(hasMarkdownSyntax('Fast **mesh** tool')).toBe(true)
    expect(hasMarkdownSyntax('Line 1\n- bullet')).toBe(true)

    expect(
      resolvePackageDescriptions(
        {
          zapSummary: 'Reach the FIPS mesh from your phone, on the apps you choose',
          zapDescription: 'fips2go runs a **FIPS** mesh node.\n\n- **Per-app split tunnel.**',
        },
        plainSummary,
      ),
    ).toEqual({
      summaryText: 'Reach the FIPS mesh from your phone, on the apps you choose',
      longDescription: 'fips2go runs a **FIPS** mesh node.\n\n- **Per-app split tunnel.**',
    })

    expect(
      resolvePackageDescriptions(
        {
          headDescription: 'Private messaging without a phone number.',
        },
        plainSummary,
      ),
    ).toEqual({
      summaryText: 'Private messaging without a phone number.',
      longDescription: undefined,
    })

    expect(
      resolvePackageDescriptions(
        {
          headDescription: '## Features\n\n- Fast **mesh** networking',
        },
        plainSummary,
      ),
    ).toEqual({
      summaryText: '',
      longDescription: '## Features\n\n- Fast **mesh** networking',
    })

    expect(plainSummary('- **Per-app split tunnel.** Fast\n- `code` item')).toBe('Per-app split tunnel. Fast code item')
  })

  it('preserves Zapstore descriptions and release notes longer than 4096 characters', () => {
    const key = generateSecretKey()
    const longNotes = '## Changes\n\n' + '- **Item** with details.\n'.repeat(250)
    expect(longNotes.length).toBeGreaterThan(4096)

    const appEvent = finalizeEvent(
      {
        kind: 32267,
        created_at: 100,
        tags: [
          ['d', 'org.fips.android'],
          ['name', 'fips2go'],
          ['summary', 'Reach the FIPS mesh'],
          ['f', 'android-arm64-v8a'],
        ],
        content: longNotes,
      },
      key,
    )
    const app = parseApp(appEvent)!
    expect(app.description.length).toBe(longNotes.trim().length)

    const releaseEvent = finalizeEvent(
      {
        kind: 30063,
        created_at: 101,
        tags: [
          ['i', 'org.fips.android'],
          ['version', '0.21.0'],
          ['d', 'org.fips.android@0.21.0'],
          ['e', 'f'.repeat(64)],
        ],
        content: longNotes,
      },
      key,
    )
    const release = parseRelease(releaseEvent, app)!
    expect(release.notes.length).toBe(longNotes.trim().length)
  })
})
