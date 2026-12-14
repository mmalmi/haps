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
  <span class="muted small" role="status">Verifying game release…</span>
{:else}
  <span class="danger-text small" role="status">Couldn’t verify this game release.</span>
{/if}
