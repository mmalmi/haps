<script lang="ts">
  import type { Component } from 'svelte'
  import Header from './components/Header.svelte'
  import { isMarkdownSettled, preloadMarkdown } from './components/MarkdownContent.svelte'
  import Home from './pages/Home.svelte'
  import Publisher from './pages/Publisher.svelte'
  import Package from './pages/Package.svelte'
  import ReleasePage from './pages/Release.svelte'
  import NotFound from './pages/NotFound.svelte'
  import { routeHref, router, type Route } from './lib/router.svelte'
  import { accounts } from './lib/accounts.svelte'
  import { HAPS_PUBLISH_URL, HAPS_SOURCE_URL, INSTALL_PATH } from './lib/config'

  let PublishPage = $state<Component>()
  let FaqPage = $state<Component>()
  let SettingsPage = $state<Component>()
  let ProfilesPage = $state<Component>()
  let ImmutableCatalogPage = $state<Component<{ nhash: string }>>()
  const pending = new Map<Route['page'], Promise<void>>()

  function loadLazy(page: Route['page']): Promise<void> | void {
    const load =
      page === 'publish'
        ? !PublishPage && (() => import('./pages/Publish.svelte').then((m) => { PublishPage = m.default }))
        : page === 'faq'
          ? !FaqPage && (() => import('./pages/Faq.svelte').then((m) => { FaqPage = m.default }))
          : page === 'settings'
            ? !SettingsPage && (() => import('./pages/Settings.svelte').then((m) => { SettingsPage = m.default }))
            : page === 'profiles'
              ? !ProfilesPage && (() => import('./pages/Profiles.svelte').then((m) => { ProfilesPage = m.default }))
              : page === 'package'
                ? !isMarkdownSettled() && (() => preloadMarkdown())
                : page === 'nhash'
                  ? (!ImmutableCatalogPage || !isMarkdownSettled()) &&
                    (() =>
                      Promise.all([
                        ImmutableCatalogPage
                          ? Promise.resolve()
                          : import('./pages/ImmutableCatalog.svelte').then((m) => {
                              ImmutableCatalogPage = m.default
                            }),
                        preloadMarkdown(),
                      ]).then(() => {}))
                  : false
    if (!load) return
    let promise = pending.get(page)
    if (!promise) {
      promise = load().finally(() => {
        pending.delete(page)
      })
      pending.set(page, promise)
    }
    return promise
  }

  router.prepare((next) => loadLazy(next.page))
  accounts.restore()
  const route = $derived(router.route)
  void loadLazy(router.route.page)?.catch(() => {})

  $effect(() => {
    void loadLazy(route.page)?.catch(() => {})
  })
</script>

<Header />
<main class="wrap">
  {#if route.page === 'home'}
    <Home />
  {:else if route.page === 'publish'}
    {#if PublishPage}<PublishPage />{/if}
  {:else if route.page === 'faq'}
    {#if FaqPage}<FaqPage />{/if}
  {:else if route.page === 'settings'}
    {#if SettingsPage}<SettingsPage />{/if}
  {:else if route.page === 'profiles'}
    {#if ProfilesPage}<ProfilesPage />{/if}
  {:else if route.page === 'publisher'}
    {#key route.publisher}<Publisher publisher={route.publisher} />{/key}
  {:else if route.page === 'package'}
    {#key `${route.publisher}/${route.name}`}<Package publisher={route.publisher} name={route.name} />{/key}
  {:else if route.page === 'release'}
    {#key `${route.publisher}/${route.name}/${route.version}`}
      <ReleasePage publisher={route.publisher} name={route.name} version={route.version} />
    {/key}
  {:else if route.page === 'nhash'}
    {#if ImmutableCatalogPage}
      {#key route.nhash}<ImmutableCatalogPage nhash={route.nhash} />{/key}
    {/if}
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
    min-height: calc(100vh - 84px);
    min-height: calc(100dvh - 84px);
    padding-bottom: 64px;
  }
  @media (max-width: 820px) {
    main {
      min-height: calc(100vh - 68px);
      min-height: calc(100dvh - 68px);
    }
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
