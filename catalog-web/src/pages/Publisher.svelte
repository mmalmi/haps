<script lang="ts">
  import Identity from '../components/Identity.svelte'
  import PackageCard from '../components/PackageCard.svelte'
  import Statements from '../components/Statements.svelte'
  import { catalog } from '../lib/catalog.svelte'
  import { packageLikes } from '../lib/likes.svelte'
  import { displayName } from '../lib/names.svelte'
  import { hapsListing, zapstoreListing } from '../lib/listing'
  import { INDEXER } from '../lib/zapstore'
  import { routeHref } from '../lib/router.svelte'
  import { zapstore } from '../lib/zapstore-list.svelte'

  let { publisher }: { publisher: string } = $props()
  $effect(() => {
    void catalog.loadPackage(publisher)
    void zapstore.loadAuthor(publisher)
  })
  const hapsItems = $derived(
    [...catalog.packages.values()]
      .filter((a) => a.author === publisher)
      .map(hapsListing),
  )
  const zapItems = $derived((zapstore.authorApps.get(publisher) ?? []).map(zapstoreListing))
  const items = $derived(
    [...hapsItems, ...zapItems].sort((a, b) => b.updatedAt - a.updatedAt || a.name.localeCompare(b.name)),
  )
  $effect(() => {
    packageLikes.observe(items.map((item) => ({ publisher: item.author, appId: item.name })))
  })
  const loading = $derived(
    catalog.packageStatus.get(publisher) !== 'ready' || zapstore.authorStatus.get(publisher) === 'loading',
  )
  const about = $derived(catalog.profiles.get(publisher)?.about)
</script>

<svelte:head>
  <title>{displayName(publisher)} · Iris App Store</title>
</svelte:head>

<nav class="crumbs" aria-label="Breadcrumb"><a href={routeHref('/')}>Apps</a><span>/</span><span aria-current="page">{displayName(publisher)}</span></nav>

<section class="who">
  <Identity pubkey={publisher} size={64} link={false} actions />
  {#if publisher === INDEXER}
    <p class="muted small">Catalog indexer — signs Android listings mirrored from upstream repositories when developers have not claimed them directly.</p>
  {/if}
  {#if about}<p class="about">{about}</p>{/if}
  <Statements pubkey={publisher} role="publisher" />
</section>

<section>
  <p class="section-label">Apps {#if items.length}({items.length}){/if}</p>
  {#each items as item (item.key)}
    <PackageCard {item} likes={packageLikes.count(item.author, item.name)} />
  {:else}
    <p class="muted">{loading ? 'Reading signed apps…' : 'No signed apps from this account were found.'}</p>
  {/each}
</section>

<style>
  .crumbs {
    display: flex;
    gap: 6px;
    font-size: 13px;
    color: var(--text-muted);
    padding: 8px 0 20px;
  }
  .crumbs a:hover {
    color: var(--accent);
  }
  .who {
    padding-bottom: 26px;
    max-width: 720px;
  }
  .who :global(.identity-name) {
    font-size: 26px;
    letter-spacing: -0.6px;
  }
  .about {
    color: var(--text-muted);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .small {
    font-size: 13px;
  }
</style>
