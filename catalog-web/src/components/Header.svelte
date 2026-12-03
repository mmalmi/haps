<script lang="ts">
  import Avatar from '@iris/svelte-ui/Avatar.svelte'
  import Icon from './Icon.svelte'
  import { accounts } from '../lib/accounts.svelte'
  import { catalog } from '../lib/catalog.svelte'
  import { imgproxy } from '../lib/imgproxy.svelte'
  import { displayName } from '../lib/names.svelte'
  import { router } from '../lib/router.svelte'
  import { INSTALL_PATH } from '../lib/config'

  const onProfiles = $derived(router.route.page === 'profiles')
  const onSettings = $derived(router.route.page === 'settings')
  const profilesHref = $derived(
    onProfiles ? '/profiles' : `/profiles?from=${encodeURIComponent(router.url.pathname + router.url.search)}`,
  )
  $effect(() => {
    if (accounts.active) void catalog.loadProfiles([accounts.active])
  })
</script>

<header class="wrap header">
  <a class="brand" href="/" aria-label="Iris App Store home">
    <img src="/mark.svg" width="30" height="30" alt="" />
    <span>Iris</span><span class="brand-sub">App Store</span>
  </a>
  <nav aria-label="Main">
    <a class="get" href="/faq">FAQ</a>
    <a class="get" href={INSTALL_PATH}>CLI</a>
    <a class="icon-link" class:active={onSettings} href="/settings" title="Settings" aria-label="Settings">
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
    height: 84px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
  }
  .brand {
    display: inline-flex;
    align-items: center;
    gap: 9px;
    font-size: 26px;
    font-weight: 760;
    letter-spacing: -1.1px;
    color: var(--text);
  }
  .brand-sub {
    color: var(--accent);
    font-weight: 560;
    letter-spacing: -0.6px;
  }
  nav {
    display: flex;
    align-items: center;
    gap: 22px;
    font-size: 13px;
  }
  .get {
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
  @media (max-width: 560px) {
    .header {
      height: auto;
      min-height: 68px;
      flex-wrap: wrap;
      padding-block: 12px;
    }
    .brand {
      font-size: 23px;
      white-space: nowrap;
    }
    .brand img {
      width: 26px;
      height: 26px;
    }
    nav {
      gap: 14px;
    }
  }
</style>
