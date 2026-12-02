<script lang="ts">
  // A deterministic monogram. Package names are not unique, so the colour mixes
  // in the publisher key: two publishers' "iris-chat" never look identical.
  import ProxyImg from '@iris/svelte-ui/ProxyImg.svelte'
  import { catalog, packageKey } from '../lib/catalog.svelte'
  import { imgproxy } from '../lib/imgproxy.svelte'

  let { author, name, size = 52, src }: { author: string; name: string; size?: number; src?: string } = $props()
  const key = $derived(packageKey(author, name))
  let failed = $state(false)
  $effect(() => {
    void src
    void imgproxy.cacheKey
    failed = false
  })
  const icon = $derived(src && !failed ? src : catalog.icons.get(key))
  const isLocal = $derived(Boolean(icon && (icon.startsWith('blob:') || icon.startsWith('data:') || icon.startsWith('/'))))
  $effect(() => {
    if (src) return
    const announcement = catalog.packages.get(key)
    if (announcement) void catalog.loadIcon(announcement)
  })
  const hue = $derived.by(() => {
    let h = 0
    for (const c of `${author}/${name}`) h = (h * 31 + c.charCodeAt(0)) >>> 0
    return h % 360
  })
  const letter = $derived(name.replace(/[^a-z0-9]/gi, '').charAt(0).toUpperCase() || '?')
</script>

{#if icon && isLocal}
  <img
    class="logo"
    src={icon}
    alt=""
    width={size}
    height={size}
    style={`width:${size}px;height:${size}px`}
    loading="lazy"
    decoding="async"
    referrerpolicy="no-referrer"
    onerror={() => (failed = true)} />
{:else if icon}
  <span class="logo-wrap" style={`width:${size}px;height:${size}px`}>
    <ProxyImg
      src={icon}
      alt=""
      ariaHidden={true}
      width={size}
      height={size}
      square={true}
      imgProxy={imgproxy.settings}
      loadTimeoutMs={6000}
      class="logo"
      style={`width:${size}px;height:${size}px;display:block`}
      onError={() => (failed = true)}
    />
  </span>
{:else}
<span
  class="tile"
  aria-hidden="true"
  style={`width:${size}px;height:${size}px;font-size:${Math.round(size * 0.46)}px;--h:${hue}`}>{letter}</span>
{/if}

<style>
  .logo-wrap {
    flex: 0 0 auto;
    display: inline-block;
    border-radius: 22%;
    overflow: hidden;
    background: var(--surface);
  }
  .logo,
  .logo-wrap :global(.logo) {
    flex: 0 0 auto;
    border-radius: 22%;
    object-fit: contain;
  }
  .tile {
    display: inline-grid;
    place-items: center;
    flex: 0 0 auto;
    border-radius: 24%;
    font-weight: 700;
    color: hsl(var(--h) 60% 86%);
    background: linear-gradient(145deg, hsl(var(--h) 38% 30%), hsl(calc(var(--h) + 40) 34% 20%));
    border: 1px solid hsl(var(--h) 30% 36% / 0.6);
  }
</style>
