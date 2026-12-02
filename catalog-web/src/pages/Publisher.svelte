<script lang="ts">
  import Identity from '../components/Identity.svelte'
  import PackageCard from '../components/PackageCard.svelte'
  import Statements from '../components/Statements.svelte'
  import { catalog } from '../lib/catalog.svelte'
  import { displayName } from '../lib/names.svelte'
  import { hapsListing } from '../lib/listing'

  let { publisher }: { publisher: string } = $props()
  $effect(() => {
    void catalog.loadPackage(publisher)
  })
  const packages = $derived([...catalog.packages.values()].filter((a) => a.author === publisher).sort((a, b) => a.name.localeCompare(b.name)))
  const loaded = $derived(catalog.packageStatus.get(publisher) === 'ready')
  const about = $derived(catalog.profiles.get(publisher)?.about)
</script>

<svelte:head>
  <title>{displayName(publisher)} · Haps apps</title>
</svelte:head>

<nav class="crumbs" aria-label="Breadcrumb"><a href="/">Apps</a><span>/</span><span aria-current="page">{displayName(publisher)}</span></nav>

<section class="who">
  <Identity pubkey={publisher} size={64} link={false} />
  {#if about}<p class="about">{about}</p>{/if}
  <Statements pubkey={publisher} role="publisher" />
</section>

<section>
  <p class="section-label">Packages</p>
  {#each packages as announcement (announcement.event.id)}
    <PackageCard item={hapsListing(announcement)} />
  {:else}
    <p class="muted">{loaded ? 'No Haps packages from this publisher were found.' : 'Reading signed package heads…'}</p>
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
</style>
