<script lang="ts">
  import { onDestroy, untrack } from 'svelte'
  import Icon from '../components/Icon.svelte'
  import HapstoreDownload from '../components/HapstoreDownload.svelte'
  import PackageCard from '../components/PackageCard.svelte'
  import { catalog } from '../lib/catalog.svelte'
  import { HAPS_PUBLISH_URL } from '../lib/config'
  import { osFamily, type OsFamily } from '../lib/haps/platforms'
  import { ListPresentation } from '../lib/list-presentation.svelte'
  import { hapsListing, zapstoreListing } from '../lib/listing'
  import { inNetwork } from '../lib/relationships'
  import { router } from '../lib/router.svelte'
  import { social } from '../lib/social.svelte'
  import { zapstore } from '../lib/zapstore-list.svelte'

  void catalog.loadIndex()

  let query = $state(router.url.searchParams.get('q') ?? '')
  let searchInput = $state<HTMLInputElement>()
  const os = $derived((router.url.searchParams.get('os') ?? '') as OsFamily | '')
  const FILTERS = ['macOS', 'Linux', 'Windows', 'Android'] as const
  const android = $derived(!os || os === 'Android')
  const filtering = $derived(Boolean(query.trim() || os))

  $effect(() => {
    const value = query.trim()
    if ((router.url.searchParams.get('q') ?? '') !== value) router.setParam('q', value || null)
  })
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
    const scope = `${os}\n${query.trim()}`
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

  function showUpdated() {
    presentation.reveal()
    if (list && list.getBoundingClientRect().top < 0) scrollTo({ top: scrollY + list.getBoundingClientRect().top - 100 })
  }

  let focusSearchOnKeyup = false

  function onKeydown(event: KeyboardEvent) {
    if (document.querySelector('dialog[open]')) return
    const target = event.target as HTMLElement | null
    const typing = target && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.isContentEditable)
    if (event.key === 'k' && (event.metaKey || event.ctrlKey)) {
      event.preventDefault()
      searchInput?.focus()
      searchInput?.select()
    } else if (event.key === '/' && !typing && !event.metaKey && !event.ctrlKey && !event.altKey) {
      event.preventDefault()
      focusSearchOnKeyup = true
    }
  }

  function onKeyup(event: KeyboardEvent) {
    if (focusSearchOnKeyup && event.key === '/') {
      focusSearchOnKeyup = false
      searchInput?.focus()
      searchInput?.select()
    }
  }
</script>

<svelte:head>
  <title>Iris App Store — software without gatekeepers</title>
</svelte:head>

<svelte:window onscroll={presentation.viewportChanged} onresize={presentation.viewportChanged} onkeydown={onKeydown} onkeyup={onKeyup} />

{#if !filtering}
  <section class="intro">
    <div>
      <h1>Apps without <em>gatekeepers.</em></h1>
      <p class="lead">
        Get desktop and Android apps straight from their makers—no app store lock-in, with safety checks from people you trust.
      </p>
      <HapstoreDownload />
      <div class="intro-actions">
        <a class="text-link" href="/faq">How it works</a>
        <a class="text-link" href={HAPS_PUBLISH_URL} target="_blank" rel="noopener noreferrer">Publish <Icon name="external" size={12} /></a>
      </div>
    </div>
    <div class="preview">
      <img src="/hapstore-desktop.png" width="1050" height="678" alt="Iris App Store’s Installed screen showing an app update." />
    </div>
  </section>
{:else}
  <h1 class="visually-hidden">Apps</h1>
{/if}

<section class="controls">
  <label class="search">
    <Icon name="search" size={18} />
    <span class="visually-hidden">Search apps</span>
    <input
      bind:this={searchInput}
      type="search"
      bind:value={query}
      placeholder="Search apps"
      autocomplete="off"
      spellcheck="false"
    />
    <kbd class="kbd" aria-hidden="true">⌘K</kbd>
  </label>
  <div class="filters" role="group" aria-label="Platform">
    <button class="filter" aria-pressed={!os} onclick={() => router.setParam('os', null)}>All</button>
    {#each FILTERS as family (family)}
      <button class="filter" aria-pressed={os === family} onclick={() => router.setParam('os', os === family ? null : family)}>{family}</button>
    {/each}
  </div>
</section>

<section>
  <p class="summary muted" role="status">
    {#if !presentation.painted || (!shown.length && settling)}Loading…{:else}{shown.length} {shown.length === 1 ? 'app' : 'apps'}{/if}
  </p>
  {#if presentation.pending}
    <button class="updated" onclick={showUpdated}>Show updated list</button>
  {/if}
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
    padding: 26px 0 25px;
  }
  .preview { overflow: hidden; border-radius: 16px; border: 1px solid var(--line); background: #302333; padding: 20px 0 0 20px; }
  .preview img { display: block; width: 100%; height: auto; border-radius: 7px 0 0 0; }
  @media (max-width: 760px) {
    .intro { display: block; padding: 18px 0 6px; }
    .preview { display: none; }
  }
  .intro h1 {
    margin: 0 0 10px;
    font-size: clamp(32px, 5vw, 48px);
    letter-spacing: -1.5px;
    line-height: 1.06;
    font-weight: 700;
  }
  .intro h1 em {
    font-style: italic;
    font-weight: 500;
    color: var(--accent);
  }
  .lead {
    margin: 0 0 18px;
    font-size: 16px;
    color: var(--text-muted);
    max-width: 58ch;
  }
  .intro-actions {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }
  .text-link {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 8px 0;
    font-size: 13px;
    color: var(--text-muted);
  }
  .text-link:hover {
    color: var(--accent);
  }
  .controls {
    padding: 20px 0 14px;
    max-width: 720px;
  }
  .search {
    display: flex;
    align-items: center;
    gap: 10px;
    border: 1px solid var(--control-border);
    background: var(--control-bg);
    border-radius: 10px;
    padding: 0 12px 0 14px;
    color: var(--text-muted);
  }
  .search:focus-within {
    border-color: var(--accent);
  }
  .search input {
    border: 0;
    background: transparent;
    padding: 12px 0;
    outline: none;
    font-size: 16px;
  }
  .kbd {
    flex: 0 0 auto;
    font: 11px var(--mono);
    color: var(--text-muted);
    border: 1px solid var(--line);
    border-radius: 5px;
    padding: 2px 6px;
  }
  .filters {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
    margin-top: 14px;
  }
  .filter {
    border: 1px solid var(--line);
    background: transparent;
    color: var(--text-muted);
    border-radius: 999px;
    padding: 5px 13px;
    font-size: 13px;
  }
  .filter[aria-pressed='true'] {
    border-color: var(--accent);
    color: var(--accent);
  }
  .summary {
    font-size: 13px;
    margin: 10px 0 6px;
  }
  .empty {
    padding: 30px 0;
    color: var(--text-muted);
  }
  .updated {
    position: fixed;
    z-index: 5;
    bottom: max(20px, env(safe-area-inset-bottom));
    left: 50%;
    transform: translateX(-50%);
    border: 1px solid var(--accent);
    background: var(--surface);
    color: var(--accent);
    border-radius: 999px;
    padding: 7px 16px;
    font-size: 13px;
    font-weight: 600;
    box-shadow: 0 6px 24px rgb(0 0 0 / 0.35);
  }
  .more {
    display: block;
    margin: 8px auto 32px;
  }
  .small {
    font-size: 13px;
  }
  @media (max-width: 640px) {
    .kbd {
      display: none;
    }
  }
</style>
