<script module lang="ts">
  import type MarkdownBodyComponent from './MarkdownBody.svelte'

  let cached = $state.raw<typeof MarkdownBodyComponent | null>(null)
  let settled = $state(false)
  let pending: Promise<typeof MarkdownBodyComponent | null> | null = null

  function loadRenderer(): Promise<typeof MarkdownBodyComponent | null> {
    if (cached) {
      settled = true
      return Promise.resolve(cached)
    }
    pending ??= import('./MarkdownBody.svelte')
      .then((mod) => {
        cached = mod.default
        settled = true
        return mod.default
      })
      .catch(() => {
        settled = true
        return null
      })
      .finally(() => {
        pending = null
      })
    return pending
  }

  export function preloadMarkdown(): Promise<void> {
    return loadRenderer().then(() => {})
  }

  export function isMarkdownSettled(): boolean {
    return settled
  }
</script>

<script lang="ts">
  let { text, compact = false }: { text: string; compact?: boolean } = $props()

  $effect(() => {
    if (cached || !text.trim()) return
    void loadRenderer()
  })
</script>

{#if cached}
  {const Renderer = $derived(cached)}
  <Renderer {text} {compact} />
{:else}
  <p class={['md-fallback', { compact }]}>{text}</p>
{/if}

<style>
  .md-fallback {
    margin: 0;
    font-size: 14px;
    line-height: 1.65;
    color: var(--text-secondary);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .md-fallback.compact {
    font-size: 13px;
    line-height: 1.6;
    color: var(--text-muted);
  }
</style>
