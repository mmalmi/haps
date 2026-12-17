<script lang="ts">
  import Icon from './Icon.svelte'
  import Identity from './Identity.svelte'
  import PackageTile from './PackageTile.svelte'
  import Platforms from './Platforms.svelte'
  import type { Listing } from '../lib/listing'
  import { formatRelative } from '../lib/names.svelte'

  let { item, sameName = 0, likes = 0 }: { item: Listing; sameName?: number; likes?: number } = $props()
</script>

<article class="card">
  <PackageTile author={item.author} name={item.name} src={item.icon} />
  <div class="body">
    <a class="stretched" href={item.href} aria-label={item.displayName ?? item.name}>
      <div class="head-row">
        <h3>{item.displayName ?? item.name}</h3>
        <span class="time muted" title={new Date(item.updatedAt * 1000).toLocaleDateString()}>{formatRelative(item.updatedAt)}</span>
      </div>
      {#if item.description}<p class="description">{item.description}</p>{/if}
      <div class="meta">
        {#if item.version}<span class="version mono">{item.version}</span>{/if}
        <Platforms targets={item.targets} compact />
        {#if likes > 0}
          <span class="likes" aria-label={`${likes} ${likes === 1 ? 'like' : 'likes'}`}>
            <Icon name="heart" size={12} />{likes}
          </span>
        {/if}
      </div>
    </a>
    <div class="by">
      <span class="by-label">by</span>
      <Identity pubkey={item.author} size={22} />
      {#if sameName}<span class="chip" title="Package names belong to publishers. Check the publisher before installing.">{sameName + 1} publishers use this name</span>{/if}
    </div>
  </div>
</article>

<style>
  .card {
    position: relative;
    display: flex;
    gap: 15px;
    padding: 18px 0;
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
    margin: 0 0 4px;
    font-size: 18px;
    font-weight: 600;
    letter-spacing: -0.3px;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .stretched { display: block; }
  .stretched::before {
    content: '';
    position: absolute;
    inset: 0;
  }
  .stretched:hover h3 {
    color: var(--accent);
  }
  .description {
    margin: 0 0 9px;
    color: var(--text-secondary);
    font-size: 14px;
    line-height: 1.45;
    overflow-wrap: anywhere;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .meta, .time {
    position: relative;
  }
  .meta {
    display: flex;
    align-items: center;
    gap: 6px 16px;
    flex-wrap: wrap;
    margin-bottom: 10px;
  }
  .version {
    font-size: 12px;
    overflow-wrap: anywhere;
    color: var(--command);
  }
  .likes {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 12px;
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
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
    max-width: calc(100% - 26px);
  }
  .by .chip { white-space: normal; }
  .by-label {
    color: var(--text-muted);
  }
  @media (max-width: 520px) {
    .card { gap: 12px; }
    .meta { column-gap: 10px; }
    .head-row { gap: 6px; }
    h3 { font-size: 17px; }
  }
</style>
