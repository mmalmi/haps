<script lang="ts">
  import Avatar from '@iris/svelte-ui/Avatar.svelte'
  import CopyButton from '@iris/svelte-ui/CopyButton.svelte'
  import Icon from './Icon.svelte'
  import { catalog } from '../lib/catalog.svelte'
  import { displayName, npub, socialProfileUrl } from '../lib/names.svelte'

  let {
    pubkey,
    size = 36,
    link = true,
    actions = false,
  }: { pubkey: string; size?: number; link?: boolean; actions?: boolean } = $props()

  const profile = $derived(catalog.profiles.get(pubkey))
  const name = $derived(displayName(pubkey))
  const key = $derived(npub(pubkey))
  $effect(() => {
    void catalog.loadProfiles([pubkey])
  })
</script>

{#snippet body()}
  <Avatar {pubkey} profile={profile ?? null} {size} class="identity-avatar" />
  <span class="identity-name">{name}</span>
{/snippet}

<div class="identity-row" class:with-actions={actions}>
  {#if link}
    <a class="identity" href={`/${key}`}>{@render body()}</a>
  {:else}
    <span class="identity">{@render body()}</span>
  {/if}
  {#if actions}
    <span class="identity-actions">
      <CopyButton
        text={key}
        class="id-action"
        label="Copy ID"
        copiedLabel="Copied"
        title="Copy Nostr public key (npub)"
        ariaLabel={`Copy Nostr ID for ${name}`}
      />
      <a
        class="id-action"
        href={socialProfileUrl(pubkey)}
        target="_blank"
        rel="noopener noreferrer"
        title="Open profile on social.iris.to"
      >
        <span>Iris Social</span>
        <Icon name="external" size={12} />
      </a>
    </span>
  {/if}
</div>

<style>
  .identity-row {
    display: inline-flex;
    align-items: center;
    gap: 10px 12px;
    flex-wrap: wrap;
    min-width: 0;
  }
  .identity-row.with-actions {
    display: flex;
  }
  .identity {
    display: inline-flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
    color: inherit;
  }
  .identity-name {
    font-weight: 560;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  a.identity:hover .identity-name {
    color: var(--accent);
  }
  .identity-actions {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }
  .identity-actions :global(.id-action) {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    border: 1px solid var(--line);
    background: var(--surface);
    color: var(--text-muted);
    border-radius: 999px;
    padding: 3px 10px;
    font-size: 12px;
    line-height: 1.4;
  }
  .identity-actions :global(.id-action:hover) {
    border-color: var(--control-border);
    color: var(--text);
    background: var(--control-hover);
  }
  .identity-actions :global(.id-action[data-copy-state='copied']) {
    border-color: #3b4a31;
    color: var(--positive);
  }
</style>
