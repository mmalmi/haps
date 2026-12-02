<script lang="ts">
  import { SvelteSet } from 'svelte/reactivity'
  import CopyButton from '@iris/svelte-ui/CopyButton.svelte'
  import ClaimCard from '../components/ClaimCard.svelte'
  import Comments from '../components/Comments.svelte'
  import Icon from '../components/Icon.svelte'
  import Identity from '../components/Identity.svelte'
  import PackageTile from '../components/PackageTile.svelte'
  import Platforms from '../components/Platforms.svelte'
  import Statements from '../components/Statements.svelte'
  import { catalog, latestGroup, packageKey, versionGroups } from '../lib/catalog.svelte'
  import { classifyClaim } from '../lib/haps/claims'
  import { packagePath, releasePath } from '../lib/haps/install'
  import { isStable } from '../lib/haps/semver'
  import { displayName, formatBytes, formatDate, npub, plainSummary, shortId } from '../lib/names.svelte'
  import { INDEXER } from '../lib/zapstore'
  import { zapAppKey, zapstore } from '../lib/zapstore-list.svelte'

  let { publisher, name }: { publisher: string; name: string } = $props()

  let selectedZapReleaseId = $state('')
  let showFullNotes = $state(false)
  const loadedImages = new SvelteSet<string>()
  const probedImages = new Set<string>()

  $effect(() => {
    void catalog.loadPackage(publisher, name)
    void catalog.loadNameCollisions(name)
    void zapstore.loadApp(publisher, name)
  })

  const announcement = $derived(catalog.packages.get(packageKey(publisher, name)))
  const hapsLoaded = $derived(catalog.packageStatus.get(packageKey(publisher, name)) === 'ready')
  const groups = $derived(announcement ? versionGroups(announcement) : [])
  const latest = $derived(announcement && latestGroup(announcement))
  const others = $derived([...catalog.packages.values()].filter((a) => a.name === name && a.author !== publisher))

  const zKey = $derived(zapAppKey(publisher, name))
  const zapApp = $derived(zapstore.byKey.get(zKey))
  const zapStatus = $derived(zapstore.appStatus.get(zKey) ?? (zapApp ? 'ready' : 'loading'))
  const zapReleases = $derived(zapstore.releases.get(zKey) ?? [])
  const zapReleaseStatus = $derived(zapstore.releaseStatus.get(zKey) ?? 'loading')

  $effect(() => {
    if (!zapReleases.length) {
      selectedZapReleaseId = ''
      return
    }
    if (!zapReleases.some((r) => r.event.id === selectedZapReleaseId)) {
      selectedZapReleaseId = (zapReleases.find((r) => r.channel === 'main') ?? zapReleases[0]).event.id
    }
  })

  const selectedZapRelease = $derived(zapReleases.find((r) => r.event.id === selectedZapReleaseId))
  const zapAssets = $derived(selectedZapRelease ? (zapstore.assets.get(selectedZapRelease.event.id) ?? []) : [])
  const zapAssetStatus = $derived(selectedZapRelease ? (zapstore.assetStatus.get(selectedZapRelease.event.id) ?? 'loading') : 'ready')

  $effect(() => {
    if (announcement) void catalog.loadClaims(announcement.head.releases.map((p) => p.id))
  })
  $effect(() => {
    const rel = selectedZapRelease
    if (!rel) return
    showFullNotes = false
    void zapstore.loadAssets(rel).then((loaded) => {
      if (loaded.length) void catalog.loadClaims(loaded.map((a) => a.event.id))
    })
  })
  $effect(() => {
    void catalog.loadProfiles([publisher, ...others.map((a) => a.author)])
  })

  $effect(() => {
    const urls = zapApp?.images ?? []
    for (const src of urls) {
      if (probedImages.has(src)) continue
      probedImages.add(src)
      const probe = new Image()
      probe.referrerPolicy = 'no-referrer'
      probe.onload = () => {
        if (probe.naturalWidth > 0) loadedImages.add(src)
      }
      probe.src = src
    }
  })

  const displayTitle = $derived(zapApp?.name ?? name)
  const visibleImages = $derived((zapApp?.images ?? []).filter((src) => loadedImages.has(src)))
  const summaryText = $derived(announcement?.head.description || (zapApp ? plainSummary(zapApp.summary, 360) : ''))
  const primaryAsset = $derived(zapAssets[0])
  const allLoaded = $derived(hapsLoaded && zapStatus !== 'loading')
  const notFound = $derived(allLoaded && !announcement && !zapApp)
  const signerLabel = $derived(
    announcement && zapApp
      ? 'Publisher & listing signer'
      : announcement
        ? 'Publisher'
        : publisher === INDEXER
          ? 'Listing signer · Zapstore indexer'
          : 'Listing signer',
  )
  const commentVersion = $derived(latest?.version.raw ?? selectedZapRelease?.version ?? '')

  function tally(ids: string[]) {
    let audits = 0
    let warnings = 0
    for (const id of ids) {
      for (const claim of catalog.claims.get(id)?.values() ?? []) {
        const kind = classifyClaim(claim, { author: publisher })
        if (kind === 'audit' || kind === 'unchecked-build') audits++
        if (kind === 'warning') warnings++
      }
    }
    return { audits, warnings }
  }

  function hostOf(url: string) {
    try {
      return new URL(url).hostname.replace(/^www\./, '')
    } catch {
      return url
    }
  }
</script>

<svelte:head>
  <title>{displayTitle} by {displayName(publisher)} · Haps apps</title>
</svelte:head>

<nav class="crumbs" aria-label="Breadcrumb">
  <a href="/">Apps</a><span>/</span>
  <a href={`/${npub(publisher)}`}>{displayName(publisher)}</a><span>/</span>
  <span aria-current="page">{displayTitle}</span>
</nav>

{#if !announcement && !zapApp}
  <section class="state">
    {#if notFound}
      <h1>App not found</h1>
      <p class="muted">No signed Haps package or Zapstore listing for <code>{name}</code> by this account was found.</p>
      {#if zapStatus === 'error'}
        <p><button class="secondary" onclick={() => void zapstore.loadApp(publisher, name, true)}>Retry Zapstore</button></p>
      {/if}
    {:else}
      <p class="muted" role="status">Reading signed app metadata…</p>
    {/if}
  </section>
{:else}
  <header class="title">
    <PackageTile author={publisher} {name} src={zapApp?.icon} size={64} />
    <div class="title-body">
      <h1>{displayTitle}</h1>
      {#if summaryText}<p class="description">{summaryText}</p>{/if}
      <div class="title-chips">
        {#if zapApp && zapApp.name !== zapApp.id}<span class="chip mono">{zapApp.id}</span>{/if}
        {#if zapApp?.license}<span class="chip positive">{zapApp.license}</span>{/if}
        {#if zapApp && !announcement}<span class="chip">Zapstore · Android</span>{/if}
      </div>
    </div>
  </header>

  {#if visibleImages.length}
    <section class="shots" aria-label="Screenshots">
      {#each visibleImages as src (src)}
        <img {src} alt={`${displayTitle} screenshot`} decoding="async" referrerpolicy="no-referrer" />
      {/each}
    </section>
  {/if}

  {#if zapApp?.description && zapApp.description !== zapApp.summary}
    <section class="block about-text">
      <p class="long-desc">{zapApp.description}</p>
    </section>
  {/if}

  <section class="block">
    <p class="section-label">{signerLabel}</p>
    <Identity pubkey={publisher} size={40} actions />
    {#if !announcement && zapApp}
      <p class="muted small signer-note">
        {#if publisher === INDEXER}
          Indexed automatically by Zapstore from upstream releases. Android verifies updates using the APK signing certificate below.
        {:else}
          Signed this Android listing directly on Zapstore. Android verifies updates using the APK signing certificate below.
        {/if}
      </p>
    {/if}
    <Statements pubkey={publisher} role="publisher" />
    {#if others.length}
      <p class="collision">
        <Icon name="info" size={14} />
        <span>
          {others.length === 1 ? 'Another publisher also uses' : `${others.length} other publishers also use`} the name
          <code>{name}</code>:
          {#each others as other, i (other.author)}{#if i}, {/if}<a href={packagePath(other.author, name)}>{displayName(other.author)}</a>{/each}.
        </span>
      </p>
    {/if}
  </section>

  {#if announcement && latest}
    <section class="block latest">
      <div>
        <p class="section-label">{isStable(latest.version) ? 'Latest Haps release' : 'Latest pre-release'}</p>
        <p class="latest-version mono">{latest.version.raw}</p>
        <Platforms targets={latest.pointers.map((p) => p.target)} />
      </div>
      <a class="primary" href={releasePath(publisher, name, latest.version)}>Install <Icon name="arrow" size={15} /></a>
    </section>

    <section class="block">
      <p class="section-label">Versions</p>
      <ul class="versions">
        {#each groups as group (group.version.raw)}
          {@const t = tally(group.pointers.map((p) => p.id))}
          <li>
            <a class="version mono" href={releasePath(publisher, name, group.version)}>{group.version.raw}</a>
            {#if !isStable(group.version)}<span class="chip accent">Pre-release</span>{/if}
            <Platforms targets={group.pointers.map((p) => p.target)} />
            <span class="evidence">
              {#if t.warnings}<span class="chip danger"><Icon name="warning" size={12} />{t.warnings} {t.warnings === 1 ? 'warning' : 'warnings'}</span>{/if}
              {#if t.audits}<span class="chip positive"><Icon name="shield" size={12} />{t.audits} {t.audits === 1 ? 'audit' : 'audits'}</span>{/if}
            </span>
          </li>
        {/each}
      </ul>
    </section>
  {/if}

  {#if zapApp}
    <section class="block">
      <div class="release-card">
        <div class="release-card-head">
          <div>
            <p class="section-label">Android release</p>
            {#if selectedZapRelease}
              <div class="release-meta">
                <span class="latest-version mono">{selectedZapRelease.version}</span>
                {#if selectedZapRelease.channel}<span class="chip">{selectedZapRelease.channel}</span>{/if}
                <span class="muted small">{formatDate(selectedZapRelease.event.created_at)}</span>
              </div>
            {:else if zapReleaseStatus === 'loading'}
              <p class="muted small" role="status">Reading signed Android releases…</p>
            {:else if zapReleaseStatus === 'error'}
              <p class="muted small">Couldn’t load Android releases. <button class="secondary small-btn" onclick={() => void zapstore.loadApp(publisher, name, true)}>Retry</button></p>
            {:else}
              <p class="muted small">No matching signed release found.</p>
            {/if}
          </div>
          <a
            class="primary"
            href={`https://zapstore.dev/apps/${encodeURIComponent(zapApp.id)}`}
            target="_blank"
            rel="noopener noreferrer"
          >
            Open in Zapstore <Icon name="external" size={14} />
          </a>
        </div>

        {#if zapReleases.length > 1}
          <label class="release-picker">
            <span class="muted small">Version</span>
            <select bind:value={selectedZapReleaseId}>
              {#each zapReleases as r (r.event.id)}
                <option value={r.event.id}>{r.version}{r.channel ? ` · ${r.channel}` : ''}{r.event.pubkey !== publisher ? ' · Zapstore indexer' : ''}</option>
              {/each}
            </select>
          </label>
        {/if}

        {#if selectedZapRelease}
          <p class="muted small">
            Release signed by {selectedZapRelease.event.pubkey === INDEXER ? 'the Zapstore indexer' : 'the listing signer'}.
          </p>
          {#if selectedZapRelease.notes}
            <div class="notes" class:clamped={!showFullNotes && selectedZapRelease.notes.length > 320}>
              <p>{selectedZapRelease.notes}</p>
            </div>
            {#if selectedZapRelease.notes.length > 320}
              <button type="button" class="ghost small-btn" onclick={() => (showFullNotes = !showFullNotes)}>
                {showFullNotes ? 'Show less' : 'Show full release notes'}
              </button>
            {/if}
          {/if}
        {/if}
      </div>

      {#if selectedZapRelease}
        <div class="details-card">
          <p class="section-label">Details</p>
          {#if zapAssetStatus === 'loading'}
            <p class="muted small" role="status">Reading signed APK details…</p>
          {:else if zapAssetStatus === 'error'}
            <p class="muted small">
              APK details unavailable.
              <button class="secondary small-btn" onclick={() => void zapstore.loadAssets(selectedZapRelease, true)}>Retry</button>
            </p>
          {:else}
            <dl class="details-grid">
              <div>
                <dt>Package</dt>
                <dd class="copy-val">
                  <code>{zapApp.id}</code>
                  <CopyButton text={zapApp.id} class="mini-copy" label="Copy" copiedLabel="Copied" ariaLabel="Copy Android package ID" />
                </dd>
              </div>
              {#if primaryAsset?.size}
                <div><dt>Size</dt><dd>{formatBytes(primaryAsset.size)}</dd></div>
              {/if}
              {#if primaryAsset?.minPlatform}
                <div><dt>Requires</dt><dd>Android {primaryAsset.minPlatform}+</dd></div>
              {/if}
              {#if primaryAsset?.versionCode}
                <div><dt>Version code</dt><dd class="mono">{primaryAsset.versionCode}</dd></div>
              {/if}
              {#if primaryAsset?.platforms.length}
                <div><dt>Platforms</dt><dd><Platforms targets={primaryAsset.platforms} /></dd></div>
              {/if}
              {#if zapApp.license}
                <div><dt>License</dt><dd>{zapApp.license}</dd></div>
              {/if}
              {#if zapApp.repository}
                <div>
                  <dt>Source</dt>
                  <dd><a class="ext-link" href={zapApp.repository} target="_blank" rel="noopener noreferrer">{hostOf(zapApp.repository)} <Icon name="external" size={12} /></a></dd>
                </div>
              {/if}
              {#if zapApp.url}
                <div>
                  <dt>Website</dt>
                  <dd><a class="ext-link" href={zapApp.url} target="_blank" rel="noopener noreferrer">{hostOf(zapApp.url)} <Icon name="external" size={12} /></a></dd>
                </div>
              {/if}
              {#each zapAssets as asset (asset.event.id)}
                <div>
                  <dt>{zapAssets.length > 1 ? `APK SHA-256 (${asset.filename || asset.platforms[0]})` : 'APK SHA-256'}</dt>
                  <dd class="copy-val">
                    <code title={asset.hash}>{shortId(asset.hash)}</code>
                    <CopyButton text={asset.hash} class="mini-copy" label="Copy" copiedLabel="Copied" ariaLabel="Copy APK SHA-256" />
                  </dd>
                </div>
                {#each asset.certificates as cert (cert)}
                  <div>
                    <dt>Signing certificate</dt>
                    <dd class="copy-val">
                      <code title={cert}>{shortId(cert)}</code>
                      <CopyButton text={cert} class="mini-copy" label="Copy" copiedLabel="Copied" ariaLabel="Copy APK signing certificate SHA-256" />
                    </dd>
                  </div>
                {/each}
                {#if asset.commit}
                  <div>
                    <dt>Source commit</dt>
                    <dd class="copy-val">
                      <code title={asset.commit}>{shortId(asset.commit)}</code>
                      <CopyButton text={asset.commit} class="mini-copy" label="Copy" copiedLabel="Copied" ariaLabel="Copy source commit hash" />
                    </dd>
                  </div>
                {/if}
              {/each}
            </dl>
            {#if zapAssets.length < selectedZapRelease.assets.length}
              <p class="muted small">Some referenced files have no verified Android metadata available.</p>
            {/if}
          {/if}
        </div>

        {#if zapAssets.length}
          <div class="apk-evidence">
            <p class="section-label">Haps evidence for this APK</p>
            {#each zapAssets as asset (asset.event.id)}
              {@const claims = [...(catalog.claims.get(asset.event.id)?.values() ?? [])]}
              {#if catalog.claimStatus.get(asset.event.id) !== 'ready'}
                <p class="muted small">Checking signed statements…</p>
              {:else if claims.length}
                <div class="claims">
                  {#each claims as claim (claim.event.id)}
                    <ClaimCard {claim} kind={classifyClaim(claim, { author: publisher })} />
                  {/each}
                </div>
              {:else if zapAssets.length === 1}
                <p class="muted small">No signed Haps audit or build evidence found for this APK yet.</p>
              {/if}
            {/each}
          </div>
        {/if}
      {/if}
    </section>
  {/if}

  <section class="block">
    <Comments
      pubkey={publisher}
      appId={name}
      version={commentVersion}
      includeZapstore={Boolean(zapApp)}
      includeLegacyHaps={Boolean(announcement)}
    />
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
    margin-bottom: 22px;
  }
  .title-body {
    min-width: 0;
    flex: 1;
  }
  h1 {
    margin: 0 0 6px;
    font-size: clamp(28px, 4.4vw, 42px);
    letter-spacing: -1.3px;
    font-weight: 650;
    line-height: 1.1;
    overflow-wrap: anywhere;
  }
  .description {
    color: var(--text-muted);
    margin: 0;
  }
  .title-chips {
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
    margin-top: 10px;
  }
  .shots {
    display: flex;
    gap: 12px;
    overflow-x: auto;
    padding: 4px 0 18px;
    max-width: 820px;
    scroll-snap-type: x proximity;
  }
  .shots img {
    height: 280px;
    width: auto;
    border-radius: 12px;
    border: 1px solid var(--line);
    background: var(--surface);
    flex: 0 0 auto;
    scroll-snap-align: start;
    object-fit: cover;
  }
  .long-desc {
    margin: 0;
    font-size: 14px;
    color: var(--text-muted);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .block {
    max-width: 820px;
    padding: 22px 0;
    border-top: 1px solid var(--line);
  }
  .signer-note {
    margin: 8px 0 4px;
  }
  .collision {
    display: flex;
    gap: 8px;
    align-items: baseline;
    font-size: 13px;
    color: var(--text-muted);
    margin: 14px 0 0;
  }
  .collision a {
    color: var(--accent);
  }
  .latest {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 20px;
    flex-wrap: wrap;
  }
  .latest-version {
    font-size: 22px;
    color: var(--command);
    margin: 0 0 8px;
  }
  .versions {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .versions li {
    display: flex;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
    padding: 10px 0;
    border-bottom: 1px solid var(--line);
  }
  .version {
    min-width: 120px;
    color: var(--command);
    font-size: 14px;
  }
  .version:hover {
    text-decoration: underline;
  }
  .evidence {
    display: inline-flex;
    gap: 6px;
    margin-left: auto;
  }
  .release-card,
  .details-card {
    border: 1px solid var(--line);
    background: var(--surface);
    border-radius: 12px;
    padding: 18px 20px;
    display: grid;
    gap: 12px;
  }
  .details-card {
    margin-top: 16px;
  }
  .release-card-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 16px;
    flex-wrap: wrap;
  }
  .release-meta {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }
  .release-meta .latest-version {
    margin: 0;
  }
  .release-picker {
    display: inline-flex;
    align-items: center;
    gap: 10px;
  }
  select {
    max-width: 100%;
    background: var(--control-bg);
    color: var(--text);
    border: 1px solid var(--control-border);
    border-radius: 8px;
    padding: 6px 10px;
    font: inherit;
    font-size: 13px;
  }
  .notes p {
    margin: 0;
    font-size: 13px;
    color: var(--text-muted);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .notes.clamped p {
    display: -webkit-box;
    -webkit-line-clamp: 5;
    line-clamp: 5;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .details-grid {
    margin: 0;
    display: grid;
    gap: 10px;
    font-size: 13px;
  }
  .details-grid > div {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding-bottom: 10px;
    border-bottom: 1px solid var(--line);
  }
  .details-grid > div:last-child {
    padding-bottom: 0;
    border-bottom: 0;
  }
  .details-grid dt {
    color: var(--text-muted);
    flex: 0 0 auto;
  }
  .details-grid dd {
    margin: 0;
    min-width: 0;
    text-align: right;
  }
  .copy-val {
    display: inline-flex;
    align-items: center;
    gap: 8px;
  }
  .copy-val code {
    font-size: 12px;
  }
  .copy-val :global(.mini-copy) {
    flex: 0 0 auto;
    border: 1px solid var(--line);
    background: transparent;
    color: var(--text-muted);
    border-radius: 6px;
    padding: 2px 8px;
    font-size: 12px;
  }
  .copy-val :global(.mini-copy:hover) {
    color: var(--text);
    border-color: var(--control-border);
  }
  .copy-val :global(.mini-copy[data-copy-state='copied']) {
    color: var(--positive);
    border-color: #3b4a31;
  }
  .ext-link {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    color: var(--accent);
  }
  .ext-link:hover {
    text-decoration: underline;
  }
  .apk-evidence {
    margin-top: 18px;
  }
  .claims {
    display: grid;
    gap: 12px;
  }
  .small {
    font-size: 13px;
    margin: 0;
  }
  .small-btn {
    font-size: 12px;
    padding: 5px 10px;
    justify-self: start;
  }
  @media (max-width: 560px) {
    .details-grid > div {
      flex-direction: column;
      align-items: flex-start;
      gap: 4px;
    }
    .details-grid dd {
      text-align: left;
    }
  }
</style>
