<script lang="ts">
  import Avatar from '@iris/svelte-ui/Avatar.svelte'
  import CatalogSearch from './CatalogSearch.svelte'
  import Icon from './Icon.svelte'
  import { accounts } from '../lib/accounts.svelte'
  import { catalog } from '../lib/catalog.svelte'
  import { imgproxy } from '../lib/imgproxy.svelte'
  import { displayName } from '../lib/names.svelte'
  import { routeHref, router } from '../lib/router.svelte'
  import { INSTALL_PATH } from '../lib/config'

  const onProfiles = $derived(router.route.page === 'profiles')
  const onSettings = $derived(router.route.page === 'settings')
  const profilesHref = $derived(
    onProfiles ? routeHref('/profiles') : routeHref(`/profiles?from=${encodeURIComponent(router.currentRoute)}`),
  )
  $effect(() => {
    if (accounts.active) void catalog.loadProfiles([accounts.active])
  })
</script>

<header class="wrap header">
  <a class="brand" href={routeHref('/')} aria-label="Iris App Store home">
    <img src="/mark.svg" width="36" height="36" alt="" />
    <span>Iris</span><span class="brand-sub">App Store</span>
  </a>
  {#if router.route.page === 'home'}
    <CatalogSearch />
  {/if}
  <nav aria-label="Main">
    <a class="get" href={routeHref('/faq')}>FAQ</a>
    <a class="get" href={INSTALL_PATH}>CLI</a>
    <a class={['icon-link', { active: onSettings }]} href={routeHref('/settings')} title="Settings" aria-label="Settings">
      <Icon name="settings" size={18} />
    </a>
    {#if accounts.active}
      <a class="me" href={profilesHref} title={`${displayName(accounts.active)} · switch profiles`} aria-label="Your profiles">
        <Avatar pubkey={accounts.active} profile={catalog.profiles.get(accounts.active) ?? null} size={34} imgProxy={imgproxy.settings} />
      </a>
    {:else if accounts.restored && !onProfiles}
      <a class="secondary sign-in" href={profilesHref}><Icon name="person" size={15} />Sign in</a>
    {/if}
  </nav>
</header>

<style>
  .header {
    min-height: 84px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 20px;
  }
  .brand {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    font-size: 24px;
    white-space: nowrap;
    font-weight: 760;
    letter-spacing: -.035em;
    color: var(--text);
  }
  .brand-sub {
    color: var(--accent);
    font-weight: 560;
    letter-spacing: -.02em;
  }
  nav {
    display: flex;
    align-items: center;
    gap: 20px;
    font-size: 14px;
  }
  .get {
    padding-block: 10px;
    color: var(--text-muted);
  }
  .get:hover {
    color: var(--accent);
  }
  .icon-link {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 32px;
    height: 32px;
    border-radius: 8px;
    color: var(--text-muted);
  }
  .icon-link:hover,
  .icon-link.active {
    color: var(--text);
    background: var(--control-hover);
  }
  .me {
    display: inline-flex;
    border-radius: 999px;
    outline-offset: 3px;
  }
  .me:hover {
    box-shadow: 0 0 0 2px var(--accent);
  }
  .sign-in {
    display: inline-flex;
    align-items: center;
    gap: 7px;
  }
  @media (max-width: 960px) {
    nav { gap: 12px; }
  }
  @media (max-width: 820px) {
    .header {
      min-height: 68px;
      flex-wrap: wrap;
      gap: 10px;
      padding-block: 12px;
    }
  }
  @media (max-width: 490px) {
    .brand {
      gap: 6px;
      font-size: 20px;
    }
    .brand img {
      width: 30px;
      height: 30px;
    }
    nav {
      gap: 10px;
      font-size: 13px;
    }
    .sign-in { padding: 9px 10px; font-size: 13px; }
    .sign-in :global(svg) { display: none; }
  }
  @media (max-width: 389px) {
    .brand { font-size: 18px; gap: 5px; }
    nav { gap: 7px; }
    .sign-in { padding-inline: 7px; }
  }
  @media (max-width: 350px) {
    .header { padding-inline: 12px; }
    .brand { font-size: 16px; gap: 4px; }
    .brand img { width: 26px; height: 26px; }
    nav { gap: 5px; }
  }
</style>
