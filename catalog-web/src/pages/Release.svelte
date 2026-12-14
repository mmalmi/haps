<script lang="ts">
  import { onDestroy } from 'svelte'
  import ClaimCard from '../components/ClaimCard.svelte'
  import Comments from '../components/Comments.svelte'
  import Icon from '../components/Icon.svelte'
  import Identity from '../components/Identity.svelte'
  import GamePlayLink from '../components/GamePlayLink.svelte'
  import InstallBox from '../components/InstallBox.svelte'
  import { nativeListingMetadata } from '../lib/listing-metadata'
  import PackageTile from '../components/PackageTile.svelte'
  import Statements from '../components/Statements.svelte'
  import ReleaseDetails from '../components/ReleaseDetails.svelte'
  import { catalog, latestGroup, packageKey, versionGroups } from '../lib/catalog.svelte'
  import { classifyClaim, type Claim, type ClaimKind } from '../lib/haps/claims'
  import { packagePath, publisherPath, releasePath } from '../lib/haps/install'
  import { GAME_TARGET, comparePlatforms, guessVisitorPlatform, platformName, preferredTarget } from '../lib/haps/platforms'
  import { isStable } from '../lib/haps/semver'
  import { displayName, formatBytes, plainSummary } from '../lib/names.svelte'
  import {
    downloadReleaseFiles,
    fileBasename,
    loadReleaseManifest,
    MAX_ARCHIVE_BYTES,
    totalManifestBytes,
    type DownloadProgress,
    type ManifestFile,
  } from '../lib/release-files'
  import { inNetwork } from '../lib/relationships'
  import { routeHref, router } from '../lib/router.svelte'
  import { social } from '../lib/social.svelte'

  let { publisher, name, version }: { publisher: string; name: string; version: string } = $props()

  $effect(() => {
    void catalog.loadPackage(publisher, name)
  })
  const announcement = $derived(catalog.packages.get(packageKey(publisher, name)))
  const listing = $derived(announcement && nativeListingMetadata(announcement.event.tags))
  const rawSummary = $derived(listing?.summary ?? announcement?.head.description)
  const summary = $derived(rawSummary ? plainSummary(rawSummary, 360) : undefined)
  const loaded = $derived(catalog.packageStatus.get(packageKey(publisher, name)) === 'ready')
  const group = $derived(announcement && versionGroups(announcement).find((g) => g.version.raw === version))
  const latest = $derived(announcement && latestGroup(announcement))
  const pointers = $derived(group ? [...group.pointers].sort((a, b) => comparePlatforms(a.target, b.target)) : [])
  const visitor = guessVisitorPlatform(navigator.userAgent, (navigator as { userAgentData?: { platform?: string } }).userAgentData?.platform)
  const requested = $derived(router.url.searchParams.get('platform'))
  const selected = $derived(
    pointers.find((p) => p.target === requested) ??
      pointers.find((p) => p.target === preferredTarget(pointers.map((x) => x.target), visitor)),
  )

  $effect(() => {
    if (!announcement || !group) return
    for (const pointer of group.pointers) void catalog.loadRelease(announcement, pointer)
    void catalog.loadClaims(group.pointers.map((p) => p.id))
  })

  const ORDER: ClaimKind[] = ['warning', 'audit', 'unchecked-build', 'self-audit', 'local-build', 'mismatched-build', 'source-review', 'vouch']
  function evidenceFor(releaseId: string) {
    const state = catalog.releases.get(releaseId)
    const release = state?.status === 'verified' ? state.release : undefined
    const claims = [...(catalog.claims.get(releaseId)?.values() ?? [])]
    return claims
      .map((claim) => ({ claim, kind: classifyClaim(claim, { author: publisher, release }) }))
      .filter((entry) => entry.kind !== 'withdrawn')
      .sort((a, b) => ORDER.indexOf(a.kind) - ORDER.indexOf(b.kind) || b.claim.timeMs - a.claim.timeMs)
  }
  const evidence = $derived(selected ? evidenceFor(selected.id) : [])
  const claimsReady = $derived(selected ? catalog.claimStatus.get(selected.id) === 'ready' : false)
  const counts = $derived.by(() => {
    void social.version
    const out = new Map<string, { audits: number; network: number; warnings: number }>()
    for (const pointer of pointers) {
      const list = evidenceFor(pointer.id)
      const audits = list.filter((e) => e.kind === 'audit')
      out.set(pointer.id, {
        audits: audits.length,
        network: audits.filter((e) => inNetwork(social.relationship(e.claim.signer))).length,
        warnings: list.filter((e) => e.kind === 'warning').length,
      })
    }
    return out
  })
  const selectedCount = $derived(selected ? counts.get(selected.id) : undefined)
  const networkWord = $derived(social.isPublicGraph ? 'the public network' : 'your network')
  const signers = $derived(evidence.map((e: { claim: Claim }) => e.claim.signer))
  $effect(() => {
    void catalog.loadProfiles([publisher, ...signers])
    void social.loadSubjects([publisher, ...signers])
  })

  const selectedState = $derived(selected ? catalog.releases.get(selected.id) : undefined)
  const selectedRelease = $derived(selectedState?.status === 'verified' ? selectedState.release : undefined)
  let manifestFiles = $state.raw<ManifestFile[] | null>(null)
  let manifestState = $state<'idle' | 'loading' | 'ready' | 'error'>('idle')
  let downloading = $state(false)
  let downloadProgress = $state<DownloadProgress | null>(null)
  let downloadError = $state('')
  let downloadController: AbortController | null = null

  $effect(() => {
    const payload = announcement?.head.payload
    const rel = selectedRelease
    downloadController?.abort()
    downloadController = null
    downloading = false
    downloadProgress = null
    downloadError = ''
    if (!payload || !rel || selected?.target === GAME_TARGET) {
      manifestFiles = null
      manifestState = 'idle'
      return
    }
    let cancelled = false
    manifestFiles = null
    manifestState = 'loading'
    void loadReleaseManifest(payload, rel.manifest)
      .then((files) => {
        if (cancelled) return
        manifestFiles = files
        manifestState = files ? 'ready' : 'error'
      })
      .catch(() => {
        if (cancelled) return
        manifestFiles = null
        manifestState = 'error'
      })
    return () => {
      cancelled = true
    }
  })

  onDestroy(() => {
    downloadController?.abort()
  })

  const totalBytes = $derived(manifestFiles ? totalManifestBytes(manifestFiles) : 0)
  const tooLarge = $derived(totalBytes > MAX_ARCHIVE_BYTES)
  const downloadLabel = $derived.by(() => {
    if (!manifestFiles?.length) return 'Download files'
    if (manifestFiles.length === 1) return `Download ${fileBasename(manifestFiles[0].path)} · ${formatBytes(totalBytes)}`
    return `Download files (.tar · ${formatBytes(totalBytes)})`
  })

  async function startDownload() {
    if (downloading || !announcement || !selected || !selectedRelease || !manifestFiles?.length || tooLarge) return
    downloadError = ''
    downloading = true
    downloadProgress = null
    const controller = new AbortController()
    downloadController = controller
    try {
      await downloadReleaseFiles(announcement.head.payload, manifestFiles, {
        rootDir: `${name}-${version}`,
        archiveName: `${name}-${version}-${selected.target}.tar`,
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

  function cancelDownload() {
    downloadController?.abort()
  }

  function choose(target: string) {
    router.setParam('platform', target)
  }
</script>

<svelte:head>
  <title>{name} {version} · Iris App Store</title>
</svelte:head>

<nav class="crumbs" aria-label="Breadcrumb">
  <a href={routeHref('/')}>Apps</a><span>/</span>
  <a href={publisherPath(publisher)}>{displayName(publisher)}</a><span>/</span>
  <a href={packagePath(publisher, name)}>{name}</a><span>/</span>
  <span aria-current="page">{version}</span>
</nav>

{#if !announcement}
  <section class="state">
    {#if loaded}
      <h1>Package not found</h1>
      <p class="muted">No signed package head for <code>{name}</code> by this publisher was found on Nostr.</p>
    {:else}
      <p class="muted">Reading the publisher's signed package head…</p>
    {/if}
  </section>
{:else if !group}
  <section class="state">
    <h1>{name} {version}</h1>
    <p class="muted">The current package head does not list this version.</p>
    {#if latest}<a class="primary" href={releasePath(publisher, name, latest.version)}>View {latest.version.raw}</a>{/if}
  </section>
{:else}
  <header class="title">
    <PackageTile author={publisher} {name} src={listing?.icon} size={64} />
    <div>
      <h1>{listing?.name ?? name} <span class="ver mono">{version}</span></h1>
      <div class="chips">
        {#if latest && latest.version.raw === version}<span class="chip positive">Latest</span>{/if}
        {#if !isStable(group.version)}<span class="chip accent">Pre-release</span>{/if}
        <span class="chip">{pointers.length} {pointers.length === 1 ? 'platform' : 'platforms'}</span>
      </div>
      {#if summary}<p class="description">{summary}</p>{/if}
    </div>
  </header>

  <section class="publisher block">
    <p class="section-label">Publisher</p>
    <Identity pubkey={publisher} size={40} actions />
    <Statements pubkey={publisher} role="publisher" />
  </section>

  <section class="block">
    <p class="section-label" id="platforms-label">Platforms</p>
    <div class="tabs" role="tablist" aria-labelledby="platforms-label">
      {#each pointers as pointer (pointer.id)}
        {@const count = counts.get(pointer.id)}
        <button
          role="tab"
          class="tab"
          aria-selected={selected?.id === pointer.id}
          onclick={() => choose(pointer.target)}>
          <span>{platformName(pointer.target)}</span>
          {#if count?.warnings}
            <span class="badge danger" title="Warnings"><Icon name="warning" size={12} />{count.warnings}</span>
          {:else if count?.audits}
            <span class="badge positive" title="Audits"><Icon name="shield" size={12} />{count.audits}</span>
          {/if}
        </button>
      {/each}
    </div>
    {#if selected}
      {#if selected.target === GAME_TARGET}
        <GamePlayLink {announcement} pointer={selected} />
        {#if selectedCount?.warnings}
          <p class="danger-text">Check the warnings below before playing.</p>
        {/if}
      {:else}
        <InstallBox {publisher} {name} {version} releaseId={selected.id} target={selected.target} />
      {/if}
      {#if selectedRelease && selected.target !== GAME_TARGET}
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
            <button type="button" class="ghost small-btn" onclick={cancelDownload}>Cancel</button>
          {:else if manifestState === 'ready' && manifestFiles?.length}
            <button type="button" class="secondary small-btn" onclick={startDownload} disabled={tooLarge}>
              <Icon name="download" size={14} />{downloadLabel}
            </button>
            <span class="muted small">
              {#if tooLarge}
                Too large for browser download — use <code>haps install</code> above.
              {:else if selectedCount?.warnings}
                <span class="danger-text">Has warnings — check audit evidence below first.</span>
              {:else}
                Verified by SHA-256 in your browser.
              {/if}
            </span>
          {:else if manifestState === 'loading'}
            <span class="muted small">Loading file list…</span>
          {/if}
        </div>
        {#if downloadError}<p class="download-error" role="alert">{downloadError}</p>{/if}
      {/if}
    {/if}
  </section>

  {#if selected}
    <section class="block" aria-labelledby="audits-title">
      <div class="audit-head">
        <h2 id="audits-title">Audit evidence</h2>
        <span class="muted small">{platformName(selected.target)}</span>
      </div>
      <p class="summary">
        {#if !claimsReady}
          Looking for signed audits and warnings…
        {:else if selectedCount?.warnings}
          <span class="danger-text"><Icon name="warning" size={14} /> {selectedCount.warnings} {selectedCount.warnings === 1 ? 'warning' : 'warnings'}</span>
        {:else if selectedCount?.audits}
          {selectedCount.audits} {selectedCount.audits === 1 ? 'audit' : 'audits'} of this exact release,
          {selectedCount.network} from {networkWord}.
        {:else}
          No signed audits of this exact release yet.
        {/if}
      </p>
      <div class="claims">
        {#each evidence as entry (entry.claim.event.id)}
          <ClaimCard claim={entry.claim} kind={entry.kind} />
        {/each}
      </div>
    </section>

    <section class="block">
      <p class="section-label">Signed release</p>
      <ReleaseDetails pointer={selected} announcement={announcement} />
    </section>

    <section class="block">
      <Comments
        pubkey={publisher}
        appId={name}
        {version}
        includeLegacyHaps
        releaseIds={[selected.id]}
      />
    </section>
  {/if}

  <section class="block others">
    <a href={packagePath(publisher, name)}>All versions of {name} <Icon name="arrow" size={14} /></a>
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
  .crumbs a:hover {
    color: var(--accent);
  }
  .crumbs [aria-current] {
    color: var(--text);
  }
  .state {
    padding: 40px 0;
  }
  .title {
    display: flex;
    gap: 18px;
    align-items: flex-start;
    margin-bottom: 26px;
  }
  h1 {
    margin: 0 0 8px;
    font-size: clamp(30px, 4.6vw, 44px);
    letter-spacing: -1.4px;
    font-weight: 650;
    line-height: 1.1;
    overflow-wrap: anywhere;
  }
  .ver {
    color: var(--command);
    font-size: 0.55em;
    letter-spacing: 0;
    font-weight: 500;
  }
  .chips {
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
  }
  .description {
    color: var(--text-muted);
    margin: 10px 0 0;
  }
  .block {
    max-width: 820px;
    padding: 22px 0;
    border-top: 1px solid var(--line);
  }
  .tabs {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
    margin-bottom: 16px;
  }
  .tab {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    border: 1px solid var(--line);
    background: var(--surface);
    color: var(--text-muted);
    border-radius: 9px;
    padding: 8px 12px;
    font-size: 13px;
  }
  .tab[aria-selected='true'] {
    border-color: var(--accent);
    color: var(--text);
  }
  .badge {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    font-size: 12px;
  }
  .badge.positive {
    color: var(--positive);
  }
  .badge.danger {
    color: var(--danger-text);
  }
  .audit-head {
    display: flex;
    align-items: baseline;
    gap: 12px;
    justify-content: space-between;
  }
  h2 {
    margin: 0 0 6px;
    font-size: 22px;
    letter-spacing: -0.5px;
  }
  .summary {
    margin: 4px 0;
    font-size: 15px;
  }
  .danger-text {
    color: var(--danger-text);
    font-weight: 600;
  }
  .claims {
    display: grid;
    gap: 12px;
  }
  .small {
    font-size: 13px;
  }
  .direct-download {
    display: flex;
    align-items: center;
    gap: 10px 14px;
    flex-wrap: wrap;
    margin-top: 14px;
  }
  .small-btn {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 13px;
    padding: 6px 12px;
  }
  .download-error {
    margin: 8px 0 0;
    font-size: 13px;
    color: var(--danger-text);
  }
  .others a {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--accent);
    font-size: 14px;
  }
  @media (max-width: 560px) {
    .title :global(.tile) {
      width: 48px !important;
      height: 48px !important;
      font-size: 22px !important;
    }
  }
</style>
