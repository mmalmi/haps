<script lang="ts">
  import Avatar from '@iris/svelte-ui/Avatar.svelte'
  import { catalog } from '../lib/catalog.svelte'
  import { displayName, npub, shortNpub } from '../lib/names.svelte'

  let {
    pubkey,
    size = 36,
    link = true,
    showKey = true,
  }: { pubkey: string; size?: number; link?: boolean; showKey?: boolean } = $props()

  const profile = $derived(catalog.profiles.get(pubkey))
  const name = $derived(displayName(pubkey))
  $effect(() => {
    void catalog.loadProfiles([pubkey])
  })
</script>

{#snippet body()}
  <Avatar {pubkey} profile={profile ?? null} {size} class="identity-avatar" />
  <span class="identity-text">
    <span class="identity-name">{name}</span>
    {#if showKey}<span class="identity-key mono" title={npub(pubkey)}>{shortNpub(pubkey)}</span>{/if}
  </span>
{/snippet}

{#if link}
  <a class="identity" href={`/${npub(pubkey)}`}>{@render body()}</a>
{:else}
  <span class="identity">{@render body()}</span>
{/if}

<style>
  .identity {
    display: inline-flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
    color: inherit;
  }
  .identity-text {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }
  .identity-name {
    font-weight: 560;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .identity-key {
    color: var(--text-muted);
    font-size: 11px;
  }
  a.identity:hover .identity-name {
    color: var(--accent);
  }
</style>
