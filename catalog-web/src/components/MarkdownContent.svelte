<script module lang="ts">
  import type MarkdownBodyComponent from './MarkdownBody.svelte'

  let cached: typeof MarkdownBodyComponent | null = null
  let pending: Promise<typeof MarkdownBodyComponent> | null = null

  function loadRenderer(): Promise<typeof MarkdownBodyComponent> {
    if (cached) return Promise.resolve(cached)
    pending ??= import('./MarkdownBody.svelte')
      .then((mod) => {
        cached = mod.default
        return mod.default
      })
      .finally(() => {
        pending = null
      })
    return pending
  }
</script>

<script lang="ts">
  let { text, compact = false }: { text: string; compact?: boolean } = $props()

  let Renderer = $state<typeof MarkdownBodyComponent | null>(cached)

  $effect(() => {
    if (Renderer || !text.trim()) return
    let cancelled = false
    void loadRenderer()
      .then((component) => {
        if (!cancelled) Renderer = component
      })
      .catch(() => {})
    return () => {
      cancelled = true
    }
  })
</script>

{#if Renderer}
  <Renderer {text} {compact} />
{:else}
  <p class="md-fallback" class:compact>{text}</p>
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
