<script lang="ts">
  import Icon from '../components/Icon.svelte'
  import { DEFAULT_IMGPROXY_CONFIG, imgproxy } from '../lib/imgproxy.svelte'
  import { routeHref } from '../lib/router.svelte'

  let enabled = $state(imgproxy.settings.enabled)
  let fallbackToOriginal = $state(imgproxy.settings.fallbackToOriginal)
  let url = $state(imgproxy.settings.url)
  let key = $state(imgproxy.settings.key)
  let salt = $state(imgproxy.settings.salt)
  let error = $state('')
  let saved = $state(false)
  let showCustom = $state(
    imgproxy.settings.url !== DEFAULT_IMGPROXY_CONFIG.url ||
      imgproxy.settings.key !== DEFAULT_IMGPROXY_CONFIG.key ||
      imgproxy.settings.salt !== DEFAULT_IMGPROXY_CONFIG.salt,
  )

  const isCustom = $derived(
    url.trim() !== DEFAULT_IMGPROXY_CONFIG.url ||
      key.trim() !== DEFAULT_IMGPROXY_CONFIG.key ||
      salt.trim() !== DEFAULT_IMGPROXY_CONFIG.salt,
  )

  function toggleEnabled() {
    enabled = !enabled
    error = imgproxy.update({ enabled }) ?? ''
    flashSaved()
  }

  function toggleFallback() {
    fallbackToOriginal = !fallbackToOriginal
    error = imgproxy.update({ fallbackToOriginal }) ?? ''
    flashSaved()
  }

  function saveServer(event: SubmitEvent) {
    event.preventDefault()
    error = imgproxy.update({ enabled, fallbackToOriginal, url, key, salt }) ?? ''
    if (!error) {
      url = imgproxy.settings.url
      key = imgproxy.settings.key
      salt = imgproxy.settings.salt
      flashSaved()
    }
  }

  function resetDefaults() {
    imgproxy.reset()
    enabled = imgproxy.settings.enabled
    fallbackToOriginal = imgproxy.settings.fallbackToOriginal
    url = imgproxy.settings.url
    key = imgproxy.settings.key
    salt = imgproxy.settings.salt
    error = ''
    flashSaved()
  }

  let savedTimer: ReturnType<typeof setTimeout> | undefined
  function flashSaved() {
    if (error) return
    saved = true
    clearTimeout(savedTimer)
    savedTimer = setTimeout(() => (saved = false), 1800)
  }
</script>

<svelte:head>
  <title>Settings · Iris App Store</title>
</svelte:head>

<nav class="crumbs" aria-label="Breadcrumb">
  <a href={routeHref('/')}>Apps</a><span>/</span>
  <span aria-current="page">Settings</span>
</nav>

<section class="settings">
  <header>
    <h1>Settings</h1>
    <p class="lead">Stored only in this browser. Changes apply immediately.</p>
  </header>

  <div class="card">
    <div class="card-head">
      <h2>Image proxy</h2>
      {#if saved}<span class="chip positive"><Icon name="check" size={12} />Saved</span>{/if}
    </div>
    <p class="muted desc">
      Routes external app icons, avatars, and screenshots through an imgproxy server for smaller downloads, faster loading, and hiding your IP from third-party image hosts.
    </p>

    <label class="toggle">
      <input type="checkbox" checked={enabled} onchange={toggleEnabled} />
      <span>
        <strong>Use image proxy</strong>
        <span class="muted sub">Recommended. Default server: <code>{DEFAULT_IMGPROXY_CONFIG.url}</code></span>
      </span>
    </label>

    <label class={['toggle', { dim: !enabled }]}>
      <input type="checkbox" checked={fallbackToOriginal} disabled={!enabled} onchange={toggleFallback} />
      <span>
        <strong>Load original image if proxy fails</strong>
        <span class="muted sub">Off by default so your browser never contacts third-party hosts directly unless you allow it.</span>
      </span>
    </label>

    <details class="custom" bind:open={showCustom}>
      <summary>Custom proxy server {#if isCustom}<span class="chip accent">Custom</span>{/if}</summary>
      <form class="server-form" onsubmit={saveServer}>
        <div class="field">
          <label for="imgproxy-url">Server URL</label>
          <input id="imgproxy-url" type="url" bind:value={url} placeholder={DEFAULT_IMGPROXY_CONFIG.url} autocomplete="off" spellcheck="false" />
        </div>
        <div class="field">
          <label for="imgproxy-key">Signing key (hex)</label>
          <input id="imgproxy-key" type="text" class="mono" bind:value={key} autocomplete="off" spellcheck="false" />
        </div>
        <div class="field">
          <label for="imgproxy-salt">Signing salt (hex)</label>
          <input id="imgproxy-salt" type="text" class="mono" bind:value={salt} autocomplete="off" spellcheck="false" />
        </div>
        {#if error}<p class="error" role="alert">{error}</p>{/if}
        <div class="form-actions">
          <button type="button" class="ghost small" onclick={resetDefaults}>Reset to defaults</button>
          <button type="submit" class="primary small">Save server</button>
        </div>
      </form>
    </details>
  </div>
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
  .crumbs [aria-current] {
    color: var(--text);
  }
  .settings {
    max-width: 640px;
    display: grid;
    gap: 20px;
  }
  h1 {
    margin: 0 0 6px;
    font-size: 32px;
    letter-spacing: -1px;
  }
  .lead {
    margin: 0;
    color: var(--text-muted);
    font-size: 14px;
  }
  .card {
    border: 1px solid var(--line);
    background: var(--surface);
    border-radius: 12px;
    padding: 20px 22px;
    display: grid;
    gap: 14px;
  }
  .card-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
  }
  h2 {
    margin: 0;
    font-size: 18px;
    letter-spacing: -0.3px;
  }
  .desc {
    margin: 0;
    font-size: 14px;
    line-height: 1.5;
  }
  .toggle {
    display: flex;
    align-items: flex-start;
    gap: 12px;
    padding: 12px 14px;
    border: 1px solid var(--line);
    border-radius: 10px;
    background: var(--bg);
    cursor: pointer;
  }
  .toggle.dim {
    opacity: 0.55;
    cursor: default;
  }
  .toggle input {
    margin-top: 3px;
    accent-color: var(--accent);
    width: 16px;
    height: 16px;
    flex: 0 0 auto;
  }
  .toggle span {
    display: grid;
    gap: 3px;
    font-size: 14px;
  }
  .sub {
    font-size: 12px;
    line-height: 1.45;
  }
  .custom {
    border-top: 1px solid var(--line);
    padding-top: 12px;
  }
  .custom summary {
    cursor: pointer;
    font-size: 13px;
    font-weight: 560;
    color: var(--text-muted);
    display: inline-flex;
    align-items: center;
    gap: 8px;
  }
  .custom summary:hover {
    color: var(--text);
  }
  .server-form {
    display: grid;
    gap: 12px;
    margin-top: 14px;
  }
  .field {
    display: grid;
    gap: 5px;
  }
  .field label {
    font-size: 12px;
    color: var(--text-muted);
    font-weight: 560;
  }
  .field input {
    width: 100%;
    box-sizing: border-box;
    border: 1px solid var(--control-border);
    background: var(--control-bg);
    color: var(--text);
    border-radius: 8px;
    padding: 8px 10px;
    font-size: 13px;
  }
  .field input.mono {
    font-family: var(--mono);
    font-size: 12px;
  }
  .error {
    margin: 0;
    color: var(--danger-text);
    font-size: 13px;
  }
  .form-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    flex-wrap: wrap;
  }
  .small {
    font-size: 13px;
    padding: 6px 12px;
  }
</style>
