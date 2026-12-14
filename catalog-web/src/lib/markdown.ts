import MarkdownIt from 'markdown-it'
import { decode } from 'nostr-tools/nip19'
import { SOCIAL_ORIGIN } from './config'
import { publisherPath } from './haps/install'

const markdown = new MarkdownIt({ html: false, linkify: true, maxNesting: 32 })

const TAGS = [
  'p',
  'h1',
  'h2',
  'h3',
  'h4',
  'h5',
  'h6',
  'ul',
  'ol',
  'li',
  'blockquote',
  'em',
  'strong',
  's',
  'table',
  'thead',
  'tbody',
  'tr',
  'th',
  'td',
] as const

export type MarkdownTag = (typeof TAGS)[number]
export type MarkdownLink = { href: string; external: boolean; pubkey?: string }
export type MarkdownNode =
  | { type: 'text'; text: string }
  | { type: 'code'; text: string; block: boolean }
  | { type: 'break' | 'rule' }
  | { type: 'image'; src: string; alt: string; title?: string }
  | { type: 'link'; link: MarkdownLink; children: MarkdownNode[]; title?: string; mention?: boolean }
  | { type: 'element'; tag: MarkdownTag; children: MarkdownNode[]; start?: number }

const hasControlCharacters = (value: string) =>
  [...value].some((char) => char.charCodeAt(0) < 32 || char.charCodeAt(0) === 127)

const NOSTR_ENTITY_RE =
  /(^|[^a-zA-Z0-9._%+-])(?:nostr:|@)((?:npub|nprofile|note|nevent|naddr)1[02-9ac-hj-np-z]{20,})/gi

function parseNostrLink(raw: string): (MarkdownLink & { label: string; mention: boolean }) | null {
  const match = /^(?:nostr:|@)((?:npub|nprofile|note|nevent|naddr)1[02-9ac-hj-np-z]{20,})$/i.exec(raw)
  if (!match) return null
  const bech32 = match[1].toLowerCase()
  try {
    const decoded = decode(bech32)
    if (decoded.type === 'npub') {
      return { href: publisherPath(decoded.data), external: false, pubkey: decoded.data, label: `@${bech32.slice(0, 10)}…${bech32.slice(-6)}`, mention: true }
    }
    if (decoded.type === 'nprofile') {
      return {
        href: publisherPath(decoded.data.pubkey),
        external: false,
        pubkey: decoded.data.pubkey,
        label: `@${bech32.slice(0, 12)}…${bech32.slice(-6)}`,
        mention: true,
      }
    }
    if (decoded.type === 'note' || decoded.type === 'nevent' || decoded.type === 'naddr') {
      return {
        href: `${SOCIAL_ORIGIN}/${bech32}`,
        external: true,
        label: `${bech32.slice(0, 11)}…${bech32.slice(-6)}`,
        mention: false,
      }
    }
  } catch {
    return null
  }
  return null
}

/** Markdown URLs have no document base. Reject executable, credentialed, and ambiguous relative URLs. */
export function markdownLink(raw: string): MarkdownLink | null {
  const value = raw.trim()
  if (!value || value.length > 2048 || hasControlCharacters(value)) return null
  if (/^mailto:[^\s<>]+$/i.test(value)) {
    return { href: value, external: true }
  }
  if (/^(?:nostr:|@)/i.test(value)) {
    const parsed = parseNostrLink(value)
    return parsed ? { href: parsed.href, external: parsed.external, pubkey: parsed.pubkey } : null
  }
  try {
    const parsed = new URL(value)
    if ((parsed.protocol === 'https:' || parsed.protocol === 'http:') && parsed.hostname && !parsed.username && !parsed.password) {
      return { href: parsed.href, external: true }
    }
  } catch {
    return null
  }
  return null
}

export function markdownImage(raw: string): string | null {
  const value = raw.trim()
  if (!value || value.length > 2048 || hasControlCharacters(value)) return null
  try {
    const parsed = new URL(value)
    if (parsed.protocol === 'https:' && parsed.hostname && !parsed.username && !parsed.password) {
      return parsed.href
    }
  } catch {
    return null
  }
  return null
}

function textNodes(text: string, inLink: boolean): MarkdownNode[] {
  if (inLink || (!text.includes('nostr:') && !text.includes('@'))) {
    return [{ type: 'text', text }]
  }
  const nodes: MarkdownNode[] = []
  let lastIndex = 0
  NOSTR_ENTITY_RE.lastIndex = 0
  let match: RegExpExecArray | null
  while ((match = NOSTR_ENTITY_RE.exec(text)) !== null) {
    const prefix = match[1]
    const entityStart = match.index + prefix.length
    const token = text.slice(entityStart, match.index + match[0].length)
    const parsed = parseNostrLink(token)
    if (!parsed) continue
    if (entityStart > lastIndex) {
      nodes.push({ type: 'text', text: text.slice(lastIndex, entityStart) })
    }
    nodes.push({
      type: 'link',
      link: { href: parsed.href, external: parsed.external, pubkey: parsed.pubkey },
      children: [{ type: 'text', text: parsed.label }],
      mention: parsed.mention,
    })
    lastIndex = match.index + match[0].length
  }
  if (lastIndex < text.length) {
    nodes.push({ type: 'text', text: text.slice(lastIndex) })
  }
  return nodes.length ? nodes : [{ type: 'text', text }]
}

/** Markdown-it owns Markdown parsing; only this fixed Svelte-rendered vocabulary is admitted. */
function tokenNodes(tokens: ReturnType<typeof markdown.parse>, insideLink = false): MarkdownNode[] {
  const result: MarkdownNode[] = []
  const stack: Array<{ children: MarkdownNode[]; inLink: boolean }> = [{ children: result, inLink: insideLink }]
  for (const token of tokens) {
    if (token.hidden) continue
    const current = stack.at(-1)!
    if (token.nesting === -1) {
      if (stack.length > 1) stack.pop()
    } else if (token.nesting === 1) {
      if (token.type === 'link_open') {
        const link = markdownLink(String(token.attrGet('href') ?? ''))
        if (link) {
          const children: MarkdownNode[] = []
          current.children.push({ type: 'link', link, children, title: token.attrGet('title')?.toString() || undefined })
          stack.push({ children, inLink: true })
        } else {
          stack.push({ children: current.children, inLink: current.inLink })
        }
      } else if ((TAGS as readonly string[]).includes(token.tag)) {
        const children: MarkdownNode[] = []
        const start = token.tag === 'ol' ? Number(token.attrGet('start') ?? 1) : undefined
        current.children.push({
          type: 'element',
          tag: token.tag as MarkdownTag,
          children,
          start: start !== undefined && Number.isSafeInteger(start) && start !== 1 ? start : undefined,
        })
        stack.push({ children, inLink: current.inLink })
      } else {
        stack.push({ children: [], inLink: current.inLink })
      }
    } else if (token.type === 'inline') {
      current.children.push(...tokenNodes(token.children ?? [], current.inLink))
    } else if (token.type === 'text') {
      current.children.push(...textNodes(token.content, current.inLink))
    } else if (token.type === 'code_inline' || token.type === 'code_block' || token.type === 'fence') {
      current.children.push({ type: 'code', text: token.content, block: token.type !== 'code_inline' })
    } else if (token.type === 'image') {
      const src = markdownImage(String(token.attrGet('src') ?? ''))
      const alt = markdown.renderer.renderInlineAsText(token.children ?? [], markdown.options, {})
      current.children.push(
        src ? { type: 'image', src, alt, title: token.attrGet('title')?.toString() || undefined } : { type: 'text', text: alt },
      )
    } else if (token.type === 'softbreak') {
      current.children.push({ type: 'text', text: '\n' })
    } else if (token.type === 'hardbreak' || token.type === 'hr') {
      current.children.push({ type: token.type === 'hr' ? 'rule' : 'break' })
    } else if (token.content) {
      current.children.push({ type: 'text', text: token.content })
    }
  }
  return result
}

export function parseMarkdown(content: string): MarkdownNode[] {
  if (!content.trim()) return []
  return tokenNodes(markdown.parse(content, {}))
}

export function collectMentionPubkeys(nodes: MarkdownNode[]): string[] {
  const pubkeys = new Set<string>()
  const visit = (entries: MarkdownNode[]) => {
    for (const node of entries) {
      if (node.type === 'link' && node.mention && node.link.pubkey) pubkeys.add(node.link.pubkey)
      if ('children' in node) visit(node.children)
    }
  }
  visit(nodes)
  return [...pubkeys]
}
