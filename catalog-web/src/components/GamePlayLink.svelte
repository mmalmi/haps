<script lang="ts">
  import { untrack } from 'svelte'
  import { catalog } from '../lib/catalog.svelte'
  import { gamePlayUrl } from '../lib/haps/install'
  import type { Announcement, ReleasePointer } from '../lib/haps/model'
  import Icon from './Icon.svelte'

  let { announcement, pointer }: { announcement: Announcement; pointer: ReleasePointer } = $props()

  $effect(() => {
    const head = announcement
    const release = pointer
    untrack(() => void catalog.loadRelease(head, release))
  })
  const state = $derived(catalog.releases.get(pointer.id))
  const href = $derived(state?.status === 'verified'
    ? gamePlayUrl(announcement.author, announcement.name, pointer, state.release, new URL(location.href))
    : null)
</script>

{#if href}
  <a class="primary" {href} target="_blank" rel="noopener noreferrer"><Icon name="play" size={16} />Play on Iris Games</a>
{:else if !state || state.status === 'loading'}
  <button type="button" class="secondary" disabled aria-busy="true"><Icon name="play" size={16} />Verifying game…</button>
{:else}
  <span class="danger-text small game-status" role="status">Couldn’t verify this game release.</span>
{/if}

<style>
  .game-status {
    display: inline-flex;
    align-items: center;
    min-height: 40px;
  }
</style>
