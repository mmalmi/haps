<script lang="ts">
  import ZapstoreList from '../components/ZapstoreList.svelte'
  import Icon from '../components/Icon.svelte'
  import PackageCard from '../components/PackageCard.svelte'
  import { catalog, latestGroup } from '../lib/catalog.svelte'
  import { osFamily, type OsFamily } from '../lib/haps/platforms'
  import { inNetwork } from '../lib/relationships'
  import { router } from '../lib/router.svelte'
  import { social } from '../lib/social.svelte'

  void catalog.loadIndex()

  let query = $state(router.url.searchParams.get('q') ?? '')
  const os = $derived((router.url.searchParams.get('os') ?? '') as OsFamily | 'Android' | '')
  const FILTERS = ['macOS', 'Linux', 'Windows', 'Android'] as const

  $effect(() => {
    const value = query.trim()
    if ((router.url.searchParams.get('q') ?? '') !== value) router.setParam('q', value || null)
  })

  const all = $derived([...catalog.packages.values()])
  const publishers = $derived(new Set(all.map((a) => a.author)))
  const byName = $derived.by(() => {
    const counts = new Map<string, number>()
    for (const a of all) counts.set(a.name, (counts.get(a.name) ?? 0) + 1)
    return counts
  })

  $effect(() => {
    void social.loadSubjects(publishers)
    void catalog.loadProfiles(publishers)
  })

  // Same matching as `haps search`: every term appears in the name or description.
  const results = $derived.by(() => {
    const terms = query.toLowerCase().split(/\s+/).filter(Boolean)
    void social.version
    return all
      .filter((a) => {
        const text = `${a.name} ${a.head.description}`.toLowerCase()
        return terms.every((t) => text.includes(t))
      })
      .filter((a) => !os || latestGroup(a).pointers.some((p) => osFamily(p.target) === os))
      .map((a) => ({ a, near: inNetwork(social.relationship(a.author)) ? 0 : 1 }))
      .sort((x, y) => x.near - y.near || x.a.name.localeCompare(y.a.name) || y.a.event.created_at - x.a.event.created_at)
      .map((x) => x.a)
  })
</script>

<section class="hero">
  <h1>Native apps with<br /> <em>visible</em> trust.</h1>
  <p class="intro">
    Browse signed desktop and Android releases. See who listed an app, which files a release includes, and what auditors in your network have reported.
  </p>
  <label class="search">
    <Icon name="search" size={18} />
    <span class="visually-hidden">Search packages</span>
    <input type="search" bind:value={query} placeholder="Search apps" autocomplete="off" spellcheck="false" />
  </label>
  <div class="filters" role="group" aria-label="Platform">
    <button class="filter" aria-pressed={!os} onclick={() => router.setParam('os', null)}>All</button>
    {#each FILTERS as family (family)}
      <button class="filter" aria-pressed={os === family} onclick={() => router.setParam('os', os === family ? null : family)}>{family}</button>
    {/each}
  </div>
</section>

{#if os !== 'Android'}
<section aria-live="polite">
  <p class="summary muted">
    {#if catalog.indexStatus !== 'ready' && all.length === 0}
      Reading signed package heads…
    {:else}
      {results.length} of {all.length} Haps packages · {publishers.size} publishers
      {#if catalog.indexStatus !== 'ready'}· still loading{/if}
    {/if}
  </p>
  {#each results as announcement (announcement.event.id)}
    <PackageCard {announcement} sameName={(byName.get(announcement.name) ?? 1) - 1} />
  {:else}
    {#if catalog.indexStatus === 'ready'}
      <p class="empty">No Haps packages match. Try another search or platform.</p>
    {/if}
  {/each}
  <p class="note muted">
    Anyone can publish. Packages from publishers in {social.isDefaultRoot ? "Haps' default network" : 'your network'} are
    listed first. Check the publisher and audits before installing.
  </p>
</section>
{/if}
{#if !os || os === 'Android'}<ZapstoreList {query} />{/if}

<style>
  .hero {
    padding: 36px 0 28px;
    max-width: 720px;
  }
  h1 {
    font-size: clamp(40px, 6vw, 64px);
    line-height: 1.04;
    letter-spacing: -2.6px;
    margin: 0 0 18px;
    font-weight: 650;
  }
  h1 em {
    font-style: normal;
    color: var(--accent);
  }
  .intro {
    color: var(--text-muted);
    font-size: 16px;
    margin: 0 0 26px;
    max-width: 600px;
  }
  .search {
    display: flex;
    align-items: center;
    gap: 10px;
    border: 1px solid var(--control-border);
    background: var(--control-bg);
    border-radius: 10px;
    padding: 0 14px;
    color: var(--text-muted);
  }
  .search:focus-within {
    border-color: var(--accent);
  }
  .search input {
    border: 0;
    background: transparent;
    padding: 13px 0;
    outline: none;
    font-size: 16px;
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
  .note {
    border-top: 1px solid var(--line);
    padding-top: 18px;
    font-size: 13px;
  }
</style>
