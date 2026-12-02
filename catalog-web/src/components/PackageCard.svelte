<script lang="ts">
  import Identity from './Identity.svelte'
  import PackageTile from './PackageTile.svelte'
  import Platforms from './Platforms.svelte'
  import { latestGroup } from '../lib/catalog.svelte'
  import { packagePath } from '../lib/haps/install'
  import type { Announcement } from '../lib/haps/model'
  import { social } from '../lib/social.svelte'
  import { DEFAULT_STARTING_POINT_NAME } from '../lib/config'

  let { announcement, sameName = 0 }: { announcement: Announcement; sameName?: number } = $props()
  const latest = $derived(latestGroup(announcement))
  const href = $derived(packagePath(announcement.author, announcement.name))
  const relation = $derived(social.relationship(announcement.author))
  const chip = $derived.by(() => {
    const viewer = !social.isDefaultRoot
    if (relation.muted) return { tone: 'danger', text: viewer ? 'You muted the publisher' : 'Muted publisher' }
    if (relation.self) return { tone: 'accent', text: viewer ? 'Your package' : 'Default starting point' }
    if (relation.follows) return { tone: 'positive', text: viewer ? 'You follow the publisher' : `Followed by ${DEFAULT_STARTING_POINT_NAME}` }
    if (relation.friends.length) {
      const n = relation.friends.length
      return { tone: 'positive', text: viewer ? `Publisher followed by ${n} you follow` : `Publisher in the default network` }
    }
    return null
  })
</script>

<article class="card">
  <PackageTile author={announcement.author} name={announcement.name} />
  <div class="body">
    <h3><a class="stretched" {href}>{announcement.name}</a></h3>
    <p class="description">{announcement.head.description || 'No description.'}</p>
    <div class="meta">
      <span class="version mono">{latest.version.raw}</span>
      <Platforms targets={latest.pointers.map((p) => p.target)} />
    </div>
    <div class="by">
      <span class="by-label">by</span>
      <Identity pubkey={announcement.author} size={22} showKey={false} />
      {#if chip}<span class={`chip ${chip.tone}`}>{chip.text}</span>{/if}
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
  h3 {
    margin: 2px 0 4px;
    font-size: 18px;
    font-weight: 600;
    letter-spacing: -0.3px;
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
  .by :global(.identity) {
    position: relative;
    z-index: 1;
  }
  .by-label {
    color: var(--text-muted);
  }
</style>
