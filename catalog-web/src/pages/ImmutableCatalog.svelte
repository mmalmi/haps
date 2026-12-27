<script lang="ts">
  import { onDestroy } from 'svelte'
  import Icon from '../components/Icon.svelte'
  import Identity from '../components/Identity.svelte'
  import InstallBox from '../components/InstallBox.svelte'
  import MarkdownContent from '../components/MarkdownContent.svelte'
  import PackageTile from '../components/PackageTile.svelte'
  import { loadImmutableCatalog, type ImmutableCatalogSnapshot } from '../lib/haps/immutable'
  import { directGamePlayUrl } from '../lib/haps/install'
  import type { Release } from '../lib/haps/model'
  import { GAME_TARGET, guessVisitorPlatform, platformName, preferredTarget } from '../lib/haps/platforms'
  import { compareVersions, isStable } from '../lib/haps/semver'
  import { formatBytes, shortId } from '../lib/names.svelte'
  import {
    downloadReleaseFiles,
    loadReleaseManifest,
    MAX_ARCHIVE_BYTES,
    totalManifestBytes,
    type DownloadProgress,
    type ManifestFile,
  } from '../lib/release-files'
  import { routeHref, router } from '../lib/router.svelte'

  let { nhash }: { nhash: string } = $props()

  let status = $state<'loading' | 'ready' | 'error'>('loading')
  let snapshot = $state.raw<ImmutableCatalogSnapshot | null>(null)
  let errorMessage = $state('')
  let loadController: AbortController | null = null

  let manifestFiles = $state.raw<ManifestFile[] | null>(null)
  let manifestState = $state<'idle' | 'loading' | 'ready' | 'unavailable'>('idle')
  let downloading = $state(false)
  let downloadProgress = $state<DownloadProgress | null>(null)
  let downloadError = $state('')
  let downloadController: AbortController | null = null

  $effect(() => {
    const hash = nhash
    loadController?.abort()
    const controller = new AbortController()
    loadController = controller
    status = 'loading'
    snapshot = null
    errorMessage = ''
    void loadImmutableCatalog(hash, controller.signal)
      .then((loaded) => {
        if (controller.signal.aborted) return
        snapshot = loaded
        status = 'ready'
      })
      .catch((err) => {
        if (controller.signal.aborted) return
        errorMessage = err instanceof Error ? err.message : 'Could not read immutable package snapshot.'
        status = 'error'
      })
    return () => controller.abort()
  })

  onDestroy(() => {
    loadController?.abort()
    downloadController?.abort()
  })

  const packageNames = $derived.by(() => {
    if (!snapshot) return [] as string[]
    return [...new Set(snapshot.releases.map((r) => r.package.name))].sort()
  })
  const requestedPkg = $derived(router.url.searchParams.get('package'))
  const selectedPkg = $derived(
    requestedPkg && packageNames.includes(requestedPkg) ? requestedPkg : (packageNames[0] ?? ''),
  )

  const pkgReleases = $derived.by(() => {
    if (!snapshot || !selectedPkg) return [] as Release[]
    return snapshot.releases.filter((r) => r.package.name === selectedPkg)
  })
  const versionList = $derived.by(() => {
    const seen = new Map<string, Release['package']['version']>()
    for (const rel of pkgReleases) {
      if (!seen.has(rel.package.version.raw)) seen.set(rel.package.version.raw, rel.package.version)
    }
    return [...seen.values()].sort((a, b) => compareVersions(b, a))
  })
  const requestedVersion = $derived(router.url.searchParams.get('version'))
  const selectedVersion = $derived.by(() => {
    if (requestedVersion && versionList.some((v) => v.raw === requestedVersion)) return requestedVersion
    return (versionList.find((v) => isStable(v)) ?? versionList[0])?.raw ?? ''
  })

  const versionReleases = $derived(pkgReleases.filter((r) => r.package.version.raw === selectedVersion))
  const visitor = guessVisitorPlatform(typeof navigator === 'undefined' ? '' : navigator.userAgent)
  const requestedPlatform = $derived(router.url.searchParams.get('platform'))
  const selectedRelease = $derived.by(() => {
    if (!versionReleases.length) return undefined
    if (requestedPlatform) {
      const exact = versionReleases.find((r) => r.package.target === requestedPlatform)
      if (exact) return exact
    }
    const target = preferredTarget(
      versionReleases.map((r) => r.package.target),
      visitor,
    )
    return versionReleases.find((r) => r.package.target === target) ?? versionReleases[0]
  })

  const playUrl = $derived(
    selectedRelease ? directGamePlayUrl(selectedRelease, new URL(typeof location === 'undefined' ? 'https://appstore.iris.to/' : location.href)) : null,
  )

  $effect(() => {
    const payload = snapshot?.payload
    const rel = selectedRelease
    downloadController?.abort()
    downloadController = null
    downloading = false
    downloadProgress = null
    downloadError = ''
    if (!payload || !rel || rel.package.target === GAME_TARGET) {
      manifestFiles = null
      manifestState = 'idle'
      return
    }
    let cancelled = false
    manifestState = 'loading'
    manifestFiles = null
    void loadReleaseManifest(payload, rel.manifest)
      .then((files) => {
        if (cancelled) return
        manifestFiles = files
        manifestState = files ? 'ready' : 'unavailable'
      })
      .catch(() => {
        if (cancelled) return
        manifestFiles = null
        manifestState = 'unavailable'
      })
    return () => {
      cancelled = true
    }
  })

  const totalBytes = $derived(manifestFiles ? totalManifestBytes(manifestFiles) : 0)
  const tooLarge = $derived(totalBytes > MAX_ARCHIVE_BYTES)
  const downloadLabel = $derived.by(() => {
    if (!manifestFiles?.length) return ''
    const size = totalBytes ? ` (${formatBytes(totalBytes)})` : ''
    return manifestFiles.length === 1 ? `Download binary${size}` : `Download .tar (${manifestFiles.length} files${size})`
  })

  async function startDownload() {
    if (!snapshot || !selectedRelease || !manifestFiles || downloading || tooLarge) return
    downloadError = ''
    downloading = true
    downloadProgress = null
    const controller = new AbortController()
    downloadController = controller
    try {
      await downloadReleaseFiles(snapshot.payload, manifestFiles, {
        rootDir: `${selectedPkg}-${selectedVersion}`,
        archiveName: `${selectedPkg}-${selectedVersion}-${selectedRelease.package.target}.tar`,
        mtimeSec: selectedRelease.event.created_at,
        signal: controller.signal,
        onProgress: (p) => {
          downloadProgress = p
        },
      })
    } catch (e) {
      if (!(e instanceof DOMException && e.name === 'AbortError')) {
        downloadError = e instanceof Error ? e.message : 'Download failed.'
      }
    } finally {
      if (downloadController === controller) downloadController = null
      downloading = false
    }
  }
  function selectPackage(pkgName: string) {
    const next = new URL(router.url)
    next.searchParams.set('package', pkgName)
    next.searchParams.delete('version')
    next.searchParams.delete('platform')
    router.navigate(next.pathname + next.search, { replace: true, keepScroll: true })
  }

  function selectVersion(ver: string) {
    const next = new URL(router.url)
    next.searchParams.set('version', ver)
    next.searchParams.delete('platform')
    router.navigate(next.pathname + next.search, { replace: true, keepScroll: true })
  }
</script>

<svelte:head>
  <title>{selectedPkg ? `${selectedPkg} (immutable) · Iris App Store` : 'Immutable snapshot · Iris App Store'}</title>
</svelte:head>

<nav class="crumbs" aria-label="Breadcrumb">
  <a href={routeHref('/')}>Apps</a><span>/</span>
  <span class="mono" aria-current="page" title={nhash}>{shortId(nhash)}</span>
</nav>

{#if status === 'loading'}
  <section class="state">
    <p class="muted" role="status">Reading verified immutable snapshot…</p>
  </section>
{:else if status === 'error' || !snapshot}
  <section class="state">
    <h1>Immutable snapshot unavailable</h1>
    <p class="muted" role="alert">{errorMessage || 'Could not read catalog.json from this nhash.'}</p>
    <p class="muted small">
      Direct links require an immutable Haps catalog <code>nhash1…</code> pushed to Blossom/Hashtree.
    </p>
    <a class="secondary" href={routeHref('/')}>Browse apps</a>
  </section>
{:else if !selectedRelease}
  <section class="state">
    <h1>Empty snapshot</h1>
    <p class="muted">This signed Haps catalog contains no releases.</p>
  </section>
{:else}
  <header class="title">
    <PackageTile author={snapshot.publisher} name={selectedPkg} size={64} />
    <div class="title-body">
      <h1>{selectedPkg} <span class="ver mono">{selectedVersion}</span></h1>
      <div class="chips">
        <span class="chip accent">Immutable snapshot</span>
        <span class="chip" title="No Nostr relay query needed; decryption key stays in URL fragment">Direct Hashtree</span>
        {#if snapshot.truncated}<span class="chip">Latest {snapshot.releases.length} releases</span>{/if}
      </div>
      {#if selectedRelease.package.description}
        <div class="description"><MarkdownContent text={selectedRelease.package.description} /></div>
      {/if}
    </div>
  </header>

  <section class="block">
    <p class="section-label">Signer</p>
    <Identity pubkey={snapshot.publisher} size={40} actions />
    <p class="muted small note">
      Verified directly from <code>{shortId(nhash)}</code> with no Nostr relay lookup. Signatures and file hashes are checked locally.
    </p>
  </section>

  {#if packageNames.length > 1}
    <section class="block">
      <p class="section-label">Packages in this snapshot</p>
      <div class="tabs" role="tablist">
        {#each packageNames as pkgName (pkgName)}
          <button
            type="button"
            role="tab"
            class="tab"
            aria-selected={pkgName === selectedPkg}
            onclick={() => selectPackage(pkgName)}
          >
            {pkgName}
          </button>
        {/each}
      </div>
    </section>
  {/if}

  {#if versionList.length > 1}
    <section class="block">
      <p class="section-label">Versions</p>
      <div class="tabs" role="tablist">
        {#each versionList as ver (ver.raw)}
          <button
            type="button"
            role="tab"
            class="tab mono"
            aria-selected={ver.raw === selectedVersion}
            onclick={() => selectVersion(ver.raw)}
          >
            {ver.raw}
          </button>
        {/each}
      </div>
    </section>
  {/if}

  <section class="block">
    <p class="section-label">Platforms</p>
    <div class="tabs" role="tablist">
      {#each versionReleases as rel (rel.event.id)}
        <button
          type="button"
          role="tab"
          class="tab"
          aria-selected={selectedRelease.event.id === rel.event.id}
          onclick={() => router.setParam('platform', rel.package.target)}
        >
          {platformName(rel.package.target)}
        </button>
      {/each}
    </div>

    {#if playUrl}
      <div class="play-row">
        <a class="primary" href={playUrl} target="_blank" rel="noopener noreferrer">
          <Icon name="play" size={16} />Play on Iris Games
        </a>
        <span class="muted small">Opens the exact pinned revision directly via <code>#/nhash1…</code>.</span>
      </div>
    {:else}
      <InstallBox
        publisher={snapshot.publisher}
        name={selectedPkg}
        version={selectedVersion}
        releaseId={selectedRelease.event.id}
        target={selectedRelease.package.target}
        {nhash}
        includeSelect={packageNames.length > 1}
      />
      <div class="direct-download">
        {#if downloading}
          <span class="muted small" role="status">
            {#if downloadProgress}
              Verifying &amp; downloading {downloadProgress.doneFiles}/{downloadProgress.totalFiles}
              {downloadProgress.totalFiles === 1 ? 'file' : 'files'}
              ({formatBytes(downloadProgress.doneBytes)} / {formatBytes(downloadProgress.totalBytes)})…
            {:else}
              Preparing download…
            {/if}
          </span>
          <button type="button" class="ghost small-btn" onclick={() => downloadController?.abort()}>Cancel</button>
        {:else if manifestState === 'ready' && manifestFiles?.length}
          <button type="button" class="secondary small-btn" onclick={startDownload} disabled={tooLarge}>
            <Icon name="download" size={14} />{downloadLabel}
          </button>
          <span class="muted small">
            {tooLarge ? 'Too large for browser download — use haps install above.' : 'Verified by SHA-256 in your browser.'}
          </span>
        {:else if manifestState === 'loading'}
          <span class="muted small">Loading file list…</span>
        {/if}
      </div>
      {#if downloadError}<p class="download-error" role="alert">{downloadError}</p>{/if}
    {/if}
  </section>
{/if}

<style>
  .crumbs {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    font-size: 13px;
    color: var(--text-muted);
    padding: 8px 0 20px;
  }
  .crumbs a:hover { color: var(--accent); }
  .crumbs [aria-current] { color: var(--text); }
  .state { padding: 40px 0; max-width: 560px; }
  .state h1 { margin: 0 0 10px; font-size: 28px; letter-spacing: -0.6px; }
  .title {
    display: flex;
    align-items: flex-start;
    gap: 18px;
    padding-bottom: 24px;
  }
  .title-body { min-width: 0; flex: 1; }
  .title h1 {
    margin: 0 0 8px;
    font-size: clamp(26px, 4vw, 36px);
    letter-spacing: -1px;
    overflow-wrap: anywhere;
  }
  .ver { font-size: 0.68em; color: var(--command); font-weight: 500; }
  .chips { display: flex; gap: 6px; flex-wrap: wrap; margin-bottom: 10px; }
  .description { margin: 0; color: var(--text-secondary); line-height: 1.5; max-width: 62ch; }
  .block { padding: 20px 0; border-top: 1px solid var(--line); }
  .note { margin: 10px 0 0; }
  .small { font-size: 13px; }
  .tabs { display: flex; flex-wrap: wrap; gap: 8px; margin-bottom: 16px; }
  .tab {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    border: 1px solid var(--control-border);
    background: var(--surface);
    color: var(--text-muted);
    border-radius: 9px;
    padding: 8px 13px;
    font-size: 13px;
  }
  .tab:hover { color: var(--text); border-color: var(--accent); }
  .tab[aria-selected='true'] {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--accent-contrast);
    font-weight: 600;
  }
  .play-row {
    display: flex;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
  }
  .direct-download {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
    min-height: 34px;
    margin-top: 14px;
  }
  .small-btn {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 13px;
    padding: 7px 12px;
  }
  .download-error {
    color: var(--danger-text);
    font-size: 13px;
    margin: 8px 0 0;
  }
</style>
