<script lang="ts">
  import Header from './components/Header.svelte'
  import Home from './pages/Home.svelte'
  import Publisher from './pages/Publisher.svelte'
  import Package from './pages/Package.svelte'
  import ReleasePage from './pages/Release.svelte'
  import NotFound from './pages/NotFound.svelte'
  import { routeHref, router } from './lib/router.svelte'
  import { accounts } from './lib/accounts.svelte'
  import { HAPS_PUBLISH_URL, HAPS_SOURCE_URL, INSTALL_PATH } from './lib/config'

  accounts.restore()
  const route = $derived(router.route)
</script>

<Header />
<main class="wrap">
  {#if route.page === 'home'}
    <Home />
  {:else if route.page === 'publish'}
    {#await import('./pages/Publish.svelte') then { default: Publish }}<Publish />{/await}
  {:else if route.page === 'faq'}
    {#await import('./pages/Faq.svelte') then { default: Faq }}<Faq />{/await}
  {:else if route.page === 'settings'}
    {#await import('./pages/Settings.svelte') then { default: Settings }}<Settings />{/await}
  {:else if route.page === 'profiles'}
    {#await import('./pages/Profiles.svelte') then { default: Profiles }}<Profiles />{/await}
  {:else if route.page === 'publisher'}
    {#key route.publisher}<Publisher publisher={route.publisher} />{/key}
  {:else if route.page === 'package'}
    {#key `${route.publisher}/${route.name}`}<Package publisher={route.publisher} name={route.name} />{/key}
  {:else if route.page === 'release'}
    {#key `${route.publisher}/${route.name}/${route.version}`}
      <ReleasePage publisher={route.publisher} name={route.name} version={route.version} />
    {/key}
  {:else if route.page === 'nhash'}
    {#await import('./pages/ImmutableCatalog.svelte') then { default: ImmutableCatalog }}
      {#key route.nhash}<ImmutableCatalog nhash={route.nhash} />{/key}
    {/await}
  {:else}
    <NotFound />
  {/if}
</main>
<footer class="wrap footer">
  <a href={routeHref('/')} class="foot-brand"><img src="/mark.svg" width="20" height="20" alt="" />Iris App Store</a>
  <span class="muted">Powered by Haps</span>
  <div class="foot-links">
    <a href={routeHref('/faq')}>FAQ</a>
    <a href={routeHref('/settings')}>Settings</a>
    <a href={INSTALL_PATH}>CLI</a>
    <a href={HAPS_PUBLISH_URL}>Publish</a>
    <a href={HAPS_SOURCE_URL} target="_blank" rel="noopener noreferrer">Source</a>
  </div>
</footer>

<style>
  main {
    min-height: calc(100vh - 220px);
    padding-bottom: 64px;
  }
  .footer {
    display: flex;
    align-items: center;
    gap: 18px;
    flex-wrap: wrap;
    border-top: 1px solid var(--line);
    padding-top: 24px;
    padding-bottom: 32px;
    font-size: 12px;
  }
  .foot-brand {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    font-weight: 700;
    font-size: 15px;
  }
  .foot-links {
    margin-left: auto;
    display: flex;
    gap: 18px;
    color: var(--text-muted);
  }
  .foot-links a:hover {
    color: var(--accent);
  }
  @media (max-width: 640px) {
    .foot-links {
      margin-left: 0;
    }
  }
</style>
