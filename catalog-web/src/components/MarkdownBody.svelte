<script lang="ts">
  import MarkdownNodes from './MarkdownNodes.svelte'
  import { catalog } from '../lib/catalog.svelte'
  import { collectMentionPubkeys, parseMarkdown } from '../lib/markdown'

  let { text, compact = false }: { text: string; compact?: boolean } = $props()

  const nodes = $derived(parseMarkdown(text))
  const mentions = $derived(collectMentionPubkeys(nodes))

  $effect(() => {
    if (mentions.length) void catalog.loadProfiles(mentions)
  })
</script>

<div class={['md-content', { compact }]}>
  <MarkdownNodes {nodes} />
</div>

<style>
  .md-content {
    min-width: 0;
    max-width: 100%;
    font-size: 14px;
    line-height: 1.65;
    color: var(--text-secondary);
    overflow-wrap: anywhere;
  }
  .md-content.compact {
    font-size: 13px;
    line-height: 1.6;
    color: var(--text-muted);
  }
  .md-content :global(> :first-child) {
    margin-top: 0;
  }
  .md-content :global(> :last-child) {
    margin-bottom: 0;
  }
  .md-content :global(p) {
    margin: 0 0 0.85em;
    line-height: inherit;
  }
  .md-content.compact :global(p) {
    margin: 0 0 0.65em;
  }
  .md-content :global(h1),
  .md-content :global(h2),
  .md-content :global(h3),
  .md-content :global(h4),
  .md-content :global(h5),
  .md-content :global(h6) {
    margin: 1.25em 0 0.45em;
    font-weight: 650;
    line-height: 1.3;
    letter-spacing: -0.015em;
    color: var(--text);
  }
  .md-content :global(h1) {
    font-size: 1.35em;
  }
  .md-content :global(h2) {
    font-size: 1.18em;
  }
  .md-content :global(h3) {
    font-size: 1.06em;
  }
  .md-content :global(h4),
  .md-content :global(h5),
  .md-content :global(h6) {
    font-size: 1em;
  }
  .md-content.compact :global(h1) {
    font-size: 1.2em;
  }
  .md-content.compact :global(h2) {
    font-size: 1.12em;
  }
  .md-content.compact :global(h3) {
    font-size: 1.04em;
  }
  .md-content.compact :global(h1),
  .md-content.compact :global(h2),
  .md-content.compact :global(h3) {
    margin: 1em 0 0.4em;
  }
  .md-content :global(strong) {
    font-weight: 650;
    color: var(--text);
  }
  .md-content :global(em) {
    font-style: italic;
  }
  .md-content :global(s) {
    text-decoration: line-through;
  }
  .md-content :global(ul),
  .md-content :global(ol) {
    margin: 0.45em 0 0.85em;
    padding-left: 1.45em;
  }
  .md-content.compact :global(ul),
  .md-content.compact :global(ol) {
    margin: 0.35em 0 0.65em;
  }
  .md-content :global(ul) {
    list-style: disc;
  }
  .md-content :global(ol) {
    list-style: decimal;
  }
  .md-content :global(li) {
    margin: 0.25em 0;
  }
  .md-content :global(li > p) {
    margin: 0 0 0.35em;
  }
  .md-content :global(li > p:last-child) {
    margin-bottom: 0;
  }
  .md-content :global(li > ul),
  .md-content :global(li > ol) {
    margin: 0.22em 0;
  }
  .md-content :global(blockquote) {
    margin: 0.85em 0;
    padding: 0.1em 0 0.1em 0.9em;
    border-left: 2px solid var(--control-border);
    color: var(--text-muted);
  }
  .md-content :global(code) {
    border-radius: 4px;
    background: var(--surface-raised);
    padding: 0.1em 0.35em;
    font-size: 0.9em;
    font-family: var(--mono);
    color: var(--text);
  }
  .md-content :global(pre) {
    max-width: 100%;
    overflow-x: auto;
    margin: 0.85em 0;
    border-radius: 8px;
    border: 1px solid var(--line);
    padding: 10px 12px;
    background: var(--bg);
    line-height: 1.5;
  }
  .md-content :global(pre code) {
    padding: 0;
    background: none;
    overflow-wrap: normal;
    white-space: pre;
    font-size: 0.88em;
  }
  .md-content :global(a) {
    color: var(--accent);
    text-underline-offset: 0.18em;
  }
  .md-content :global(a:hover) {
    text-decoration: underline;
  }
  .md-content :global(hr) {
    margin: 1.1em 0;
    border: 0;
    border-top: 1px solid var(--line);
  }
  .md-content :global(table) {
    display: block;
    max-width: 100%;
    overflow-x: auto;
    border-collapse: collapse;
    margin: 0.85em 0;
    font-size: 0.94em;
  }
  .md-content :global(th),
  .md-content :global(td) {
    padding: 6px 10px;
    border: 1px solid var(--line);
    text-align: left;
  }
  .md-content :global(th) {
    font-weight: 650;
    color: var(--text);
    background: var(--surface-raised);
  }
  .md-content :global(.md-image) {
    display: inline-block;
    max-width: 100%;
    margin: 0.45em 0;
    vertical-align: middle;
  }
  .md-content :global(.md-img) {
    display: block;
    max-width: 100%;
    max-height: 420px;
    width: auto;
    height: auto;
    border-radius: 8px;
    border: 1px solid var(--line);
    background: var(--surface);
  }
</style>
