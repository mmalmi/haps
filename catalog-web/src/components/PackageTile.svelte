<script lang="ts">
  // A deterministic monogram. Package names are not unique, so the colour mixes
  // in the publisher key: two publishers' "iris-chat" never look identical.
  import { catalog, packageKey } from '../lib/catalog.svelte'

  let { author, name, size = 52, src }: { author: string; name: string; size?: number; src?: string } = $props()
  const key = $derived(packageKey(author, name))
  let failed = $state(false)
  $effect(() => {
    void src
    failed = false
  })
  const icon = $derived(src && !failed ? src : catalog.icons.get(key))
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

{#if icon}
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
{:else}
<span
  class="tile"
  aria-hidden="true"
  style={`width:${size}px;height:${size}px;font-size:${Math.round(size * 0.46)}px;--h:${hue}`}>{letter}</span>
{/if}

<style>
  .logo {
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
