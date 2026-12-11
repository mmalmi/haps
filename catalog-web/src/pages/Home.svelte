<script lang="ts">
  import { onDestroy, untrack } from 'svelte'
  import { MediaQuery } from 'svelte/reactivity'
  import Icon from '../components/Icon.svelte'
  import HapstoreDownload from '../components/HapstoreDownload.svelte'
  import StoreScreenshots from '../components/StoreScreenshots.svelte'
  import PackageCard from '../components/PackageCard.svelte'
  import { catalog } from '../lib/catalog.svelte'
  import { HAPS_PUBLISH_URL } from '../lib/config'
  import { osFamily, PLATFORM_ICON, type OsFamily } from '../lib/haps/platforms'
  import { ListPresentation } from '../lib/list-presentation.svelte'
  import { hapsListing, zapstoreListing } from '../lib/listing'
  import { inNetwork } from '../lib/relationships'
  import { router } from '../lib/router.svelte'
  import { social } from '../lib/social.svelte'
  import { zapstore } from '../lib/zapstore-list.svelte'

  void catalog.loadIndex()

  const narrow = new MediaQuery('max-width: 700px')
  let previewOpen = $state(false)
  const query = $derived(router.url.searchParams.get('q')?.trim() ?? '')
  const os = $derived((router.url.searchParams.get('os') ?? '') as OsFamily | '')
  const FILTERS = ['macOS', 'Linux', 'Windows', 'Android'] as const
  const android = $derived(!os || os === 'Android')
  const filtering = $derived(Boolean(query || os))

  $effect(() => {
    if (android) zapstore.search(query)
  })

  const announcements = $derived([...catalog.packages.values()])
  const items = $derived([...announcements.map(hapsListing), ...(android ? zapstore.apps.map(zapstoreListing) : [])])
  const publishers = $derived(new Set(items.map((item) => item.author)))
  const byName = $derived.by(() => {
    const counts = new Map<string, number>()
    for (const a of announcements) counts.set(a.name, (counts.get(a.name) ?? 0) + 1)
    return counts
  })

  $effect(() => {
    void social.loadSubjects(publishers)
    catalog.loadProfiles(publishers)
  })

  // Haps packages match as `haps search` does: every term in the name or
  // description. Zapstore's relay already searched its listings.
  const ranked = $derived.by(() => {
    const terms = query.toLowerCase().split(/\s+/).filter(Boolean)
    void social.version
    return items
      .filter((item) => item.source === 'zapstore' || terms.every((t) => `${item.name} ${item.displayName ?? ''} ${item.description}`.toLowerCase().includes(t)))
      .filter((item) => !os || item.targets.some((t) => osFamily(t) === os))
      .map((item) => ({ item, near: inNetwork(social.relationship(item.author)) ? 0 : 1 }))
      .sort((x, y) => x.near - y.near || y.item.updatedAt - x.item.updatedAt || x.item.key.localeCompare(y.item.key))
      .map((x) => x.item)
  })
  const byKey = $derived(new Map(ranked.map((item) => [item.key, item])))
  const settling = $derived(catalog.indexStatus !== 'ready' || social.status !== 'ready' || (android && zapstore.status === 'loading'))

  let list = $state<HTMLElement>()
  /** Cards that start above the bottom of the viewport. */
  function viewportSlots() {
    if (!list || document.hidden) return 0
    const cards = list.children
    let start = 0
    let end = cards.length
    while (start < end) {
      const middle = (start + end) >> 1
      if (cards[middle].getBoundingClientRect().top < innerHeight) start = middle + 1
      else end = middle
    }
    return start
  }
  const presentation = new ListPresentation(viewportSlots)
  const shown = $derived(presentation.ids.map((key) => byKey.get(key)).filter((item) => item !== undefined))

  $effect(() => {
    const scope = `${os}\n${query}`
    const keys = ranked.map((item) => item.key)
    const loading = settling
    untrack(() => presentation.update(scope, keys, loading))
  })
  $effect(() => {
    if (!list) return
    const observer = new ResizeObserver(presentation.viewportChanged)
    observer.observe(list)
    return () => observer.disconnect()
  })
  onDestroy(() => {
    presentation.destroy()
  })
</script>

<svelte:head>
  <title>Iris App Store — software without gatekeepers</title>
</svelte:head>

<svelte:window onscroll={presentation.viewportChanged} onresize={presentation.viewportChanged} />

{#if !filtering}
  <section class="intro">
    <div>
      <h1>Apps without <em>gatekeepers.</em></h1>
      <p class="lead">
        Get desktop and Android apps straight from their makers—no app store lock-in, with safety checks from people you trust.
      </p>
      <HapstoreDownload>
        {#snippet preview()}
          {#if narrow.current}
            <button class="preview" aria-label="Iris App Store screenshots" aria-expanded={previewOpen} onclick={() => previewOpen = !previewOpen}>
              <Icon name="image" size={20} />
            </button>
          {/if}
        {/snippet}
        <div class="intro-actions">
          <a class="text-link" href="/faq">How it works</a>
          <a class="text-link" href={HAPS_PUBLISH_URL} target="_blank" rel="noopener noreferrer">Publish <Icon name="external" size={12} /></a>
        </div>
      </HapstoreDownload>
    </div>
    {#if !narrow.current || previewOpen}
      <StoreScreenshots />
    {/if}
  </section>
{:else}
  <h1 class="visually-hidden">Apps</h1>
{/if}

<section>
  <div class="controls">
    <div class="heading">
      <h2 class="summary">
        <span role="status">{#if !presentation.painted || (!shown.length && settling)}Loading…{:else}{shown.length} {shown.length === 1 ? 'app' : 'apps'}{/if}</span>
      </h2>
      {#if presentation.pending}
        <button class="updated" onclick={() => presentation.reveal()}>Show updated list</button>
      {/if}
    </div>
    <div class="filters" role="group" aria-label="Platform">
      <button class="filter" aria-pressed={!os} onclick={() => router.setParam('os', null)}>All</button>
      {#each FILTERS as family (family)}
        <button class="filter" aria-pressed={os === family} onclick={() => router.setParam('os', os === family ? null : family)}>
          <Icon name={PLATFORM_ICON[family]} size={14} />{family}
        </button>
      {/each}
    </div>
  </div>
  <div class="list" bind:this={list}>
    {#each shown as item (item.key)}
      <PackageCard {item} sameName={item.source === 'haps' ? (byName.get(item.name) ?? 1) - 1 : 0} />
    {/each}
  </div>
  {#if presentation.painted && !shown.length && !settling}
    <p class="empty">No apps match.</p>
  {/if}
  {#if android && zapstore.status === 'error'}
    <p class="muted small">Some Android apps could not be loaded. <button class="secondary" onclick={() => zapstore.retry()}>Retry</button></p>
  {:else if android && zapstore.more && presentation.painted}
    <button class="secondary more" onclick={() => zapstore.showMore()} disabled={zapstore.status === 'loading'}>Show more</button>
  {/if}
</section>

<style>
  .intro {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, .9fr);
    gap: clamp(24px, 5vw, 64px);
    align-items: center;
    padding: 40px 0 24px;
  }
  .intro h1 {
    margin: 0;
    font-size: clamp(42px, 5.4vw, 62px);
    letter-spacing: -.03em;
    word-spacing: .045em;
    line-height: 1.04;
    font-weight: 650;
  }
  .intro h1 em {
    display: block;
    font-family: Georgia, 'Times New Roman', serif;
    font-weight: 400;
    font-size: 1.12em;
    letter-spacing: -.045em;
    color: var(--accent);
  }
  .lead {
    margin: 18px 0 24px;
    font-size: clamp(16px, 1.6vw, 18px);
    color: var(--text-secondary);
    max-width: 46ch;
    line-height: 1.5;
    text-wrap: balance;
  }
  .intro-actions {
    display: flex;
    gap: 20px;
    width: 100%;
  }
  .text-link {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 10px 0;
    font-size: 14px;
    color: var(--text-muted);
  }
  .text-link:hover { color: var(--accent); }
  .preview {
    display: grid;
    place-items: center;
    width: 46px;
    height: 46px;
    border: 1px solid var(--control-border);
    border-radius: 12px;
    color: var(--text);
    background: var(--control-bg);
  }
  .preview[aria-expanded='true'] {
    border-color: var(--accent);
    color: var(--accent);
  }
  .controls, .heading, .filters, .filter {
    display: flex;
    align-items: center;
  }
  .controls {
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 16px;
    padding: 28px 0 16px;
  }
  .heading { gap: 18px; min-height: 34px; }
  .summary {
    margin: 0;
    font-size: 25px;
    letter-spacing: -.025em;
    font-weight: 640;
    font-variant-numeric: tabular-nums;
  }
  .filters {
    gap: 4px;
    flex-wrap: wrap;
  }
  .filter {
    justify-content: center;
    gap: 6px;
    min-width: 40px;
    min-height: 40px;
    padding-inline: 14px;
    border: 0;
    border-radius: 10px;
    background: transparent;
    color: var(--text-muted);
    font-size: 14px;
    font-weight: 540;
  }
  .filter:hover {
    color: var(--text);
    background: var(--control-hover);
  }
  .filter[aria-pressed='true'] {
    background: var(--accent);
    color: var(--accent-contrast);
  }
  .list {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    column-gap: clamp(28px, 4vw, 40px);
  }
  @media (max-width: 930px) {
    .intro-actions { display: contents; }
  }
  @media (max-width: 820px) {
    .list { grid-template-columns: minmax(0, 1fr); }
    .controls { gap: 12px; }
    .heading { width: 100%; }
    .filters { width: 100%; justify-content: space-between; }
  }
  @media (max-width: 700px) {
    .intro {
      grid-template-columns: minmax(0, 1fr);
      padding: 24px 0 0;
      gap: 12px;
      text-align: center;
    }
    .intro h1 { font-size: clamp(38px, 10.8vw, 50px); }
    .lead { margin: 14px auto 20px; }
    .controls { padding: 20px 0 10px; gap: 8px; }
    .summary { font-size: 22px; }
  }
  @media (max-width: 520px) {
    .filters { gap: 2px; }
    .filter {
      flex: 1 0 auto;
      gap: 4px;
      padding-inline: 3px;
      font-size: 13px;
    }
  }
  @media (max-width: 374px) {
    .filter :global(svg) { display: none; }
    .text-link { font-size: 13px; }
  }
  .empty {
    padding: 30px 0;
    color: var(--text-muted);
  }
  .updated {
    margin-left: auto;
    border: 0;
    background: transparent;
    color: var(--accent);
    padding: 8px 0;
    font-size: 13px;
  }
  .updated:hover { text-decoration: underline; }
  .more {
    display: block;
    margin: 8px auto 32px;
  }
  .small {
    font-size: 13px;
  }
</style>
