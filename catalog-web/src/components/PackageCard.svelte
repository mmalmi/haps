<script lang="ts">
  import Identity from './Identity.svelte'
  import PackageTile from './PackageTile.svelte'
  import Platforms from './Platforms.svelte'
  import type { Listing } from '../lib/listing'
  import { formatRelative } from '../lib/names.svelte'

  let { item, sameName = 0 }: { item: Listing; sameName?: number } = $props()
</script>

<article class="card">
  <PackageTile author={item.author} name={item.name} src={item.icon} />
  <div class="body">
    <div class="head-row">
      <h3><a class="stretched" href={item.href}>{item.name}</a></h3>
      <span class="time muted" title={new Date(item.updatedAt * 1000).toLocaleDateString()}>{formatRelative(item.updatedAt)}</span>
    </div>
    {#if item.description}<p class="description">{item.description}</p>{/if}
    <div class="meta">
      {#if item.version}<span class="version mono">{item.version}</span>{/if}
      <Platforms targets={item.targets} />
    </div>
    <div class="by">
      <span class="by-label">by</span>
      <Identity pubkey={item.author} size={22} />
      {#if item.source === 'zapstore'}<span class="chip" title="Listed on Zapstore for Android.">Zapstore</span>{/if}
      {#if sameName}<span class="chip" title="Package names belong to publishers. Check the publisher before installing.">{sameName + 1} publishers use this name</span>{/if}
    </div>
  </div>
</article>

<style>
  .card {
    position: relative;
    display: flex;
    gap: 16px;
    padding: 20px 0;
    border-top: 1px solid var(--line);
  }
  .body {
    min-width: 0;
    flex: 1;
  }
  .head-row {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 12px;
  }
  .time {
    font-size: 12px;
    flex: 0 0 auto;
  }
  h3 {
    margin: 2px 0 4px;
    font-size: 18px;
    font-weight: 600;
    letter-spacing: -0.3px;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .stretched::after {
    content: '';
    position: absolute;
    inset: 0;
  }
  .card:hover h3 a {
    color: var(--accent);
  }
  .description {
    margin: 0 0 10px;
    color: var(--text-muted);
    font-size: 14px;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .meta {
    display: flex;
    align-items: center;
    gap: 14px;
    flex-wrap: wrap;
    margin-bottom: 10px;
  }
  .version {
    font-size: 12px;
    color: var(--command);
  }
  .by {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    font-size: 13px;
  }
  .by :global(.identity-row) {
    position: relative;
    z-index: 1;
  }
  .by-label {
    color: var(--text-muted);
  }
</style>
