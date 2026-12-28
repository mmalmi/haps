<script module lang="ts">
  interface ReadyShot {
    status: 'ready'
    src: string
    url: string
    width: number
    height: number
  }
  type ShotResult = ReadyShot | { status: 'error' }

  // Module-level decoded screenshot cache so revisiting an app renders frame-0 with zero flicker.
  const shotCache = new Map<string, ShotResult>()

  function decodeUrl(url: string, timeoutMs = 8000): Promise<{ width: number; height: number } | null> {
    if (typeof Image === 'undefined') return Promise.resolve(null)
    return new Promise((resolve) => {
      const img = new Image()
      img.referrerPolicy = 'no-referrer'
      let settled = false
      const finish = (dims: { width: number; height: number } | null) => {
        if (settled) return
        settled = true
        clearTimeout(timer)
        resolve(dims)
      }
      const timer = setTimeout(() => finish(null), timeoutMs)
      img.onload = () => {
        const w = img.naturalWidth
        const h = img.naturalHeight
        if (!w || !h) return finish(null)
        void img.decode().catch(() => {}).finally(() => finish({ width: w, height: h }))
      }
      img.onerror = () => finish(null)
      img.src = url
    })
  }
</script>

<script lang="ts">
  import { untrack } from 'svelte'
  import CopyButton from '@iris/svelte-ui/CopyButton.svelte'
  import ClaimCard from '../components/ClaimCard.svelte'
  import Comments from '../components/Comments.svelte'
  import Icon from '../components/Icon.svelte'
  import Identity from '../components/Identity.svelte'
  import MarkdownContent, { isMarkdownSettled, preloadMarkdown } from '../components/MarkdownContent.svelte'
  import PackageTile from '../components/PackageTile.svelte'
  import Platforms from '../components/Platforms.svelte'
  import PublicLikeConfirmDialog from '../components/PublicLikeConfirmDialog.svelte'
  import ReleaseInstall from '../components/ReleaseInstall.svelte'
  import Statements from '../components/Statements.svelte'
  import { accounts } from '../lib/accounts.svelte'
  import { catalog, latestGroup, packageKey, versionGroups } from '../lib/catalog.svelte'
  import { acknowledgePublicLike, needsPublicLikeConfirm, packageLikes } from '../lib/likes.svelte'
  import { classifyClaim } from '../lib/haps/claims'
  import { packagePath, publisherPath, releasePath } from '../lib/haps/install'
  import { routeHref, router } from '../lib/router.svelte'
  import { guessVisitorPlatform, platformName } from '../lib/haps/platforms'
  import { isStable } from '../lib/haps/semver'
  import { nativeListingMetadata, resolvePackageDescriptions } from '../lib/listing-metadata'
  import { imgproxy } from '../lib/imgproxy.svelte'
  import { displayName, formatBytes, formatDate, plainSummary, shortId } from '../lib/names.svelte'
  import { countPointerClaims, selectReleasePointer, sortedPointers } from '../lib/release-install'
  import { social } from '../lib/social.svelte'
  import { INDEXER, preferredApkUrl, type ZapAsset } from '../lib/zapstore'
  import { zapAppKey, zapstore } from '../lib/zapstore-list.svelte'

  const INITIAL_VERSIONS = 5
  const SHOT_HEIGHT = 280
  const DIRECT_SETTLE_GRACE_MS = 450

  let { publisher, name }: { publisher: string; name: string } = $props()

  const hadInitialData = untrack(() =>
    Boolean(catalog.packages.get(packageKey(publisher, name)) || zapstore.byKey.get(zapAppKey(publisher, name))),
  )
  let settleExpired = $state(false)
  let selectedZapReleaseId = $state('')
  let selectedZapAssetId = $state('')
  let showFullNotes = $state(false)
  let showAllVersions = $state(false)
  let shotsForKey = $state('')
  let shots = $state.raw<ReadyShot[]>([])
  let lightboxIndex = $state<number | null>(null)
  let lightboxUrl = $state('')
  let likeError = $state('')
  let confirmPublicLike = $state(false)

  $effect(() => {
    void preloadMarkdown()
    void catalog.loadPackage(publisher, name)
    void catalog.loadNameCollisions(name)
    void catalog.loadProfiles([publisher], { immediate: true })
    void social.observeProfile(publisher)
    void zapstore.loadApp(publisher, name)
    packageLikes.observe([{ publisher, appId: name }])
    likeError = ''
    confirmPublicLike = false
  })

  const announcement = $derived(catalog.packages.get(packageKey(publisher, name)))
  const nativeListing = $derived(announcement && nativeListingMetadata(announcement.event.tags))
  const hapsLoaded = $derived(catalog.packageStatus.get(packageKey(publisher, name)) === 'ready')
  const groups = $derived(announcement ? versionGroups(announcement) : [])
  const visibleGroups = $derived(showAllVersions ? groups : groups.slice(0, INITIAL_VERSIONS))
  const latest = $derived(announcement && latestGroup(announcement))
  const visitor =
    typeof navigator === 'undefined'
      ? { os: 'Other' as const }
      : guessVisitorPlatform(
          navigator.userAgent,
          (navigator as { userAgentData?: { platform?: string } }).userAgentData?.platform,
        )
  const latestPointers = $derived(latest ? sortedPointers(latest.pointers) : [])
  const requestedPlatform = $derived(router.url.searchParams.get('platform'))
  const selectedLatest = $derived(selectReleasePointer(latestPointers, requestedPlatform, visitor))
  const latestDetailsHref = $derived(
    latest ? releasePath(publisher, name, latest.version, selectedLatest?.target) : '',
  )
  const latestCounts = $derived(
    countPointerClaims(
      latestPointers,
      publisher,
      (id) => {
        const state = catalog.releases.get(id)
        return state?.status === 'verified' ? state.release : undefined
      },
      (id) => catalog.claims.get(id)?.values() ?? [],
    ),
  )
  const others = $derived([...catalog.packages.values()].filter((a) => a.name === name && a.author !== publisher))

  const zKey = $derived(zapAppKey(publisher, name))
  const zapApp = $derived(zapstore.byKey.get(zKey))
  const listingImages = $derived(nativeListing?.images.length ? nativeListing.images : zapApp?.images ?? [])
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

  function defaultAsset(assets: ZapAsset[]): ZapAsset | undefined {
    const withUrl = assets.filter((a) => a.urls.length > 0)
    const pool = withUrl.length ? withUrl : assets
    return (
      pool.find((a) => a.platforms.includes('android-arm64-v8a') && a.platforms.length === 1) ??
      pool.find((a) => a.platforms.includes('android-arm64-v8a')) ??
      pool[0]
    )
  }

  $effect(() => {
    if (!zapAssets.length) {
      selectedZapAssetId = ''
      return
    }
    if (!zapAssets.some((a) => a.event.id === selectedZapAssetId)) {
      selectedZapAssetId = defaultAsset(zapAssets)?.event.id ?? ''
    }
  })

  $effect(() => {
    if (!announcement || !latest) return
    for (const pointer of latest.pointers) void catalog.loadRelease(announcement, pointer)
  })
  $effect(() => {
    if (!announcement) return
    const ids = new Set(visibleGroups.flatMap((g) => g.pointers.map((p) => p.id)))
    if (latest) for (const pointer of latest.pointers) ids.add(pointer.id)
    void catalog.loadClaims([...ids])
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
    const otherAuthors = others.map((a) => a.author)
    if (otherAuthors.length) void catalog.loadProfiles(otherAuthors)
  })

  async function resolveAndDecodeShot(src: string, proxyKey: string): Promise<ShotResult> {
    const key = `${proxyKey}|${src}`
    const cached = shotCache.get(key)
    if (cached) return cached
    const proxied = await imgproxy.resolve(src, { width: 640, height: SHOT_HEIGHT, dpr: 2 })
    let dims = await decodeUrl(proxied)
    let finalUrl = proxied
    if (!dims && imgproxy.settings.enabled && imgproxy.settings.fallbackToOriginal && proxied !== src) {
      dims = await decodeUrl(src)
      finalUrl = src
    }
    const result: ShotResult = dims
      ? { status: 'ready', src, url: finalUrl, width: dims.width, height: dims.height }
      : { status: 'error' }
    shotCache.set(key, result)
    return result
  }

  const shotsKey = $derived(`${imgproxy.cacheKey}|${listingImages.join('|')}`)
  const cachedShots = $derived.by(() => {
    const urls = listingImages
    const proxyKey = imgproxy.cacheKey
    if (!urls.length) return [] as ReadyShot[]
    if (!urls.every((u) => shotCache.has(`${proxyKey}|${u}`))) return null
    return urls
      .map((u) => shotCache.get(`${proxyKey}|${u}`))
      .filter((r): r is ReadyShot => r?.status === 'ready')
  })
  const visibleShots = $derived(cachedShots ?? (shotsForKey === shotsKey ? shots : []))
  const shotsLoading = $derived(listingImages.length > 0 && cachedShots === null && shotsForKey !== shotsKey)
  const portraitShots = $derived(Boolean(zapApp && !announcement))

  $effect(() => {
    const urls = listingImages
    const proxyKey = imgproxy.cacheKey
    const currentKey = shotsKey
    if (!urls.length) {
      shots = []
      shotsForKey = currentKey
      return
    }
    if (cachedShots !== null) {
      shots = cachedShots
      shotsForKey = currentKey
      return
    }
    let cancelled = false
    shots = []
    void Promise.all(urls.map((u) => resolveAndDecodeShot(u, proxyKey))).then((results) => {
      if (cancelled) return
      shots = results.filter((r): r is ReadyShot => r.status === 'ready')
      shotsForKey = currentKey
    })
    return () => {
      cancelled = true
    }
  })

  $effect(() => {
    const idx = lightboxIndex
    if (idx === null || !visibleShots[idx]) {
      lightboxUrl = ''
      return
    }
    const shot = visibleShots[idx]
    lightboxUrl = shot.url
    let cancelled = false
    void imgproxy.resolve(shot.src, { width: 1600, height: 1200, dpr: 2 }).then(async (hiUrl) => {
      if (cancelled || hiUrl === shot.url) return
      const dims = await decodeUrl(hiUrl)
      if (!cancelled && dims) lightboxUrl = hiUrl
    })
    return () => {
      cancelled = true
    }
  })

  function onWindowKeydown(event: KeyboardEvent) {
    if (lightboxIndex === null) return
    if (event.key === 'Escape') {
      lightboxIndex = null
    } else if (event.key === 'ArrowRight' && visibleShots.length > 1) {
      lightboxIndex = (lightboxIndex + 1) % visibleShots.length
    } else if (event.key === 'ArrowLeft' && visibleShots.length > 1) {
      lightboxIndex = (lightboxIndex - 1 + visibleShots.length) % visibleShots.length
    }
  }

  const displayTitle = $derived(nativeListing?.name && nativeListing.name !== name ? nativeListing.name : zapApp?.name ?? name)
  const descriptions = $derived(
    resolvePackageDescriptions(
      {
        nativeSummary: nativeListing?.summary,
        nativeDescription: nativeListing?.description,
        headDescription: announcement?.head.description,
        zapSummary: zapApp?.summary,
        zapDescription: zapApp?.description,
      },
      plainSummary,
    ),
  )
  const summaryText = $derived(descriptions.summaryText)
  const longDescription = $derived(descriptions.longDescription)
  const isLongNotes = $derived(
    Boolean(selectedZapRelease?.notes && (selectedZapRelease.notes.length > 320 || selectedZapRelease.notes.split('\n').length > 5)),
  )
  const primaryAsset = $derived(zapAssets.find((a) => a.event.id === selectedZapAssetId) ?? defaultAsset(zapAssets))
  const downloadUrl = $derived(preferredApkUrl(primaryAsset))
  const downloadName = $derived(
    primaryAsset?.filename || (zapApp && selectedZapRelease ? `${zapApp.id}-${selectedZapRelease.version}.apk` : 'app.apk'),
  )
  const allLoaded = $derived(hapsLoaded && zapStatus !== 'loading')
  const notFound = $derived(allLoaded && !announcement && !zapApp)

  $effect(() => {
    if (hadInitialData || (!announcement && !zapApp)) return
    const timer = setTimeout(() => {
      settleExpired = true
    }, DIRECT_SETTLE_GRACE_MS)
    return () => clearTimeout(timer)
  })
  const needsMarkdown = $derived(Boolean((longDescription && longDescription !== summaryText) || selectedZapRelease?.notes))
  const markdownReady = $derived(!needsMarkdown || isMarkdownSettled())
  const publisherProfileReady = $derived(
    catalog.profiles.has(publisher) || catalog.profileStatus.get(publisher) === 'ready',
  )
  const hapsSettled = $derived(!announcement || hapsLoaded)
  const showContent = $derived(
    Boolean(announcement || zapApp) &&
      (hadInitialData || (markdownReady && (settleExpired || (hapsSettled && publisherProfileReady)))),
  )
  const zapDetailsLoading = $derived(zapReleaseStatus === 'loading' || zapAssetStatus === 'loading')
  const signerLabel = $derived(
    announcement && zapApp
      ? 'Publisher & listing signer'
      : announcement
        ? 'Publisher'
        : publisher === INDEXER
          ? 'Listing signer · Catalog indexer'
          : 'Listing signer',
  )

  function assetLabel(asset: ZapAsset): string {
    if (asset.platforms.length >= 3) return 'Universal (all Android ABIs)'
    if (asset.platforms.length) return asset.platforms.map(platformName).join(', ')
    return asset.filename || shortId(asset.hash)
  }
  const commentVersion = $derived(latest?.version.raw ?? selectedZapRelease?.version ?? '')
  const likeSummary = $derived(packageLikes.summary(publisher, name))
  const likeCount = $derived(likeSummary?.count ?? 0)
  const likedByMe = $derived(Boolean(likeSummary?.likedByViewer))
  const likeBusy = $derived(packageLikes.isBusy(publisher, name))
  const signInHref = $derived(routeHref(`/profiles?from=${encodeURIComponent(router.currentRoute)}`))

  async function performAppLike() {
    likeError = ''
    try {
      await packageLikes.toggle({
        publisher,
        appId: name,
        eventId: announcement?.event.id ?? zapApp?.event.id,
      })
    } catch (e) {
      likeError = e instanceof Error ? e.message : 'Could not update like.'
    }
  }

  function onAppLikeClick() {
    if (likeBusy) return
    likeError = ''
    if (!likedByMe && needsPublicLikeConfirm(accounts.active)) {
      confirmPublicLike = true
      return
    }
    void performAppLike()
  }

  function confirmAndLikeApp() {
    confirmPublicLike = false
    acknowledgePublicLike(accounts.active)
    void performAppLike()
  }

  function tally(ids: string[]) {
    let audits = 0
    let warnings = 0
    for (const id of ids) {
      const state = catalog.releases.get(id)
      const release = state?.status === 'verified' ? state.release : undefined
      for (const claim of catalog.claims.get(id)?.values() ?? []) {
        const kind = classifyClaim(claim, { author: publisher, release })
        if (kind === 'audit' || kind === 'unchecked-build') audits++
        if (kind === 'warning') warnings++
      }
    }
    return { audits, warnings }
  }

  function chooseLatestPlatform(target: string) {
    router.setParam('platform', target)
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
  <title>{displayTitle} by {displayName(publisher)} · Iris App Store</title>
</svelte:head>

<svelte:window onkeydown={onWindowKeydown} />

<nav class="crumbs" aria-label="Breadcrumb">
  <a href={routeHref('/')}>Apps</a>
  {#if showContent || notFound}
    <span>/</span>
    <a href={publisherPath(publisher)}>{displayName(publisher)}</a><span>/</span>
    <span aria-current="page">{displayTitle}</span>
  {/if}
</nav>

{#if !showContent}
  <section class="state">
    {#if notFound}
      <h1>App not found</h1>
      <p class="muted">No signed app for <code>{name}</code> by this account was found.</p>
      {#if zapStatus === 'error'}
        <p><button class="secondary" onclick={() => void zapstore.loadApp(publisher, name, true)}>Retry</button></p>
      {/if}
    {:else}
      <p class="muted" role="status">Reading signed app metadata…</p>
    {/if}
  </section>
{:else}
  <header class="title">
    <PackageTile author={publisher} {name} src={nativeListing?.icon ?? zapApp?.icon} size={64} />
    <div class="title-body">
      <div class="title-row">
        <h1>{displayTitle}</h1>
        {#if accounts.active}
          <button
            type="button"
            class={['secondary like-app-btn', { liked: likedByMe }]}
            aria-pressed={likedByMe}
            aria-label={likedByMe
              ? `Unlike ${displayTitle}${likeCount ? ` (${likeCount})` : ''}`
              : `Like ${displayTitle}${likeCount ? ` (${likeCount})` : ''}`}
            title={likedByMe ? 'Remove public like' : 'Public Nostr like'}
            disabled={likeBusy}
            data-testid="package-like-button"
            onclick={onAppLikeClick}
          >
            <Icon name={likedByMe ? 'heart' : 'heartOutline'} size={15} />
            <span>{likedByMe ? 'Liked' : 'Like'}</span>
            {#if likeCount > 0}<span class="like-count">{likeCount}</span>{/if}
          </button>
        {:else}
          <a
            class="secondary like-app-btn"
            href={signInHref}
            aria-label={`Sign in to like ${displayTitle}${likeCount ? ` (${likeCount})` : ''}`}
            title="Sign in to publish a public Nostr like"
            data-testid="package-like-button"
          >
            <Icon name="heartOutline" size={15} />
            <span>Like</span>
            {#if likeCount > 0}<span class="like-count">{likeCount}</span>{/if}
          </a>
        {/if}
      </div>
      {#if summaryText}<p class="description">{summaryText}</p>{/if}
      {#if likeError}<p class="like-error" role="alert">{likeError}</p>{/if}
      {#if zapApp && (zapApp.name !== zapApp.id || zapApp.license || !announcement)}
        <div class="title-chips">
          {#if zapApp.name !== zapApp.id}<span class="chip mono">{zapApp.id}</span>{/if}
          {#if zapApp.license}<span class="chip positive">{zapApp.license}</span>{/if}
          {#if !announcement}<span class="chip">Android</span>{/if}
        </div>
      {/if}
    </div>
  </header>

  {#if shotsLoading}
    <section class="shots" aria-label="Loading screenshots">
      {#each listingImages.slice(0, 4) as placeholder (placeholder)}
        <div class={['shot-skeleton', { portrait: portraitShots }]} aria-hidden="true"></div>
      {/each}
    </section>
  {:else if visibleShots.length}
    <section class="shots shots-ready" aria-label="Screenshots">
      {#each visibleShots as shot, i (shot.src)}
        <button
          type="button"
          class="shot-btn"
          onclick={() => (lightboxIndex = i)}
          aria-label={`View ${displayTitle} screenshot ${i + 1}`}
        >
          <img
            src={shot.url}
            alt={`${displayTitle} screenshot ${i + 1}`}
            width={Math.max(96, Math.round((SHOT_HEIGHT * shot.width) / shot.height))}
            height={SHOT_HEIGHT}
            decoding="sync"
            referrerpolicy="no-referrer"
          />
        </button>
      {/each}
    </section>
  {/if}

  {#if longDescription && longDescription !== summaryText}
    <section class="block about-text">
      <MarkdownContent text={longDescription} />
    </section>
  {/if}

  <section class="block">
    <p class="section-label">{signerLabel}</p>
    <Identity pubkey={publisher} size={40} actions />
    <Statements pubkey={publisher} role="publisher" />
    {#if !announcement && zapApp}
      <p class="muted small signer-note">
        {#if publisher === INDEXER}
          Indexed automatically from upstream releases. Android verifies updates using the APK signing certificate below.
        {:else}
          Signed this Android listing directly. Android verifies updates using the APK signing certificate below.
        {/if}
      </p>
    {/if}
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
      <div class="latest-head">
        <div>
          <p class="section-label" id="latest-release-label">
            {isStable(latest.version) ? 'Latest Haps release' : 'Latest pre-release'}
          </p>
          <div class="release-meta">
            <span class="latest-version mono">{latest.version.raw}</span>
            {#if !isStable(latest.version)}<span class="chip accent">Pre-release</span>{/if}
          </div>
        </div>
        <a class="details-link" href={latestDetailsHref}>
          Audits &amp; details <Icon name="arrow" size={14} />
        </a>
      </div>
      <ReleaseInstall
        {announcement}
        pointers={latestPointers}
        selected={selectedLatest}
        counts={latestCounts}
        onSelect={chooseLatestPlatform}
        showMeta={false}
        hideSingleGameTab
        detailsHref={latestDetailsHref}
        ariaLabelledBy="latest-release-label"
      />
    </section>

    <section class="block">
      <p class="section-label">Versions {#if groups.length > 1}<span class="muted">({groups.length})</span>{/if}</p>
      <ul class={['versions', { scrollable: showAllVersions && groups.length > INITIAL_VERSIONS }]}>
        {#each visibleGroups as group (group.version.raw)}
          {const t = $derived(tally(group.pointers.map((p) => p.id)))}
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
      {#if groups.length > INITIAL_VERSIONS}
        <button type="button" class="secondary small-btn more-versions" onclick={() => (showAllVersions = !showAllVersions)}>
          {showAllVersions ? 'Show fewer' : `Show all ${groups.length} versions`}
        </button>
      {/if}
    </section>
  {/if}

  {#if zapApp}
    <section class="block">
      <div class="release-card">
        <div class="release-card-head">
          <div class="release-card-title">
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
          {#if downloadUrl}
            <a
              class="primary"
              href={downloadUrl}
              download={downloadName}
              target="_blank"
              rel="noopener noreferrer"
            >
              <Icon name="download" size={15} />Download APK{#if primaryAsset?.size} · {formatBytes(primaryAsset.size)}{/if}
            </a>
          {:else if zapDetailsLoading}
            <button type="button" class="secondary" disabled aria-busy="true">
              <Icon name="download" size={15} />Preparing download…
            </button>
          {/if}
        </div>

        {#if zapReleases.length > 1 || zapAssets.length > 1}
          <div class="pickers">
            {#if zapReleases.length > 1}
              <label class="release-picker">
                <span class="muted small">Version</span>
                <select bind:value={selectedZapReleaseId}>
                  {#each zapReleases as r (r.event.id)}
                    <option value={r.event.id}>{r.version}{r.channel ? ` · ${r.channel}` : ''}{r.event.pubkey !== publisher ? ' · catalog indexer' : ''}</option>
                  {/each}
                </select>
              </label>
            {/if}
            {#if zapAssets.length > 1}
              <label class="release-picker">
                <span class="muted small">Build</span>
                <select bind:value={selectedZapAssetId}>
                  {#each zapAssets as asset (asset.event.id)}
                    <option value={asset.event.id}>{assetLabel(asset)}{asset.size ? ` · ${formatBytes(asset.size)}` : ''}</option>
                  {/each}
                </select>
              </label>
            {/if}
          </div>
        {/if}

        {#if selectedZapRelease}
          <p class="muted small">
            Release signed by {selectedZapRelease.event.pubkey === INDEXER ? 'a catalog indexer' : 'the listing signer'}.
          </p>
          {#if selectedZapRelease.notes}
            <div class={['notes', { clamped: !showFullNotes && isLongNotes }]}>
              <MarkdownContent text={selectedZapRelease.notes} compact />
            </div>
            {#if isLongNotes}
              <button type="button" class="ghost small-btn" onclick={() => (showFullNotes = !showFullNotes)}>
                {showFullNotes ? 'Show less' : 'Show full release notes'}
              </button>
            {/if}
          {/if}
        {:else if zapReleaseStatus === 'loading'}
          <p class="muted small">Checking release signer…</p>
        {/if}
      </div>

      {#if selectedZapRelease || zapReleaseStatus === 'loading'}
        <div class="details-card">
          <p class="section-label">Details</p>
          {#if selectedZapRelease && zapAssetStatus === 'error'}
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
              {:else if zapDetailsLoading}
                <div><dt>Size</dt><dd class="muted">–</dd></div>
              {/if}
              {#if primaryAsset?.minPlatform}
                <div><dt>Requires</dt><dd>Android {primaryAsset.minPlatform}+</dd></div>
              {:else if zapDetailsLoading}
                <div><dt>Requires</dt><dd class="muted">–</dd></div>
              {/if}
              {#if primaryAsset?.versionCode}
                <div><dt>Version code</dt><dd class="mono">{primaryAsset.versionCode}</dd></div>
              {:else if zapDetailsLoading}
                <div><dt>Version code</dt><dd class="muted">–</dd></div>
              {/if}
              {#if primaryAsset?.platforms.length}
                <div><dt>Platforms</dt><dd><Platforms targets={primaryAsset.platforms} /></dd></div>
              {:else if zapDetailsLoading}
                <div><dt>Platforms</dt><dd class="muted">–</dd></div>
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
              {#if primaryAsset}
                <div>
                  <dt>APK SHA-256</dt>
                  <dd class="copy-val">
                    <code title={primaryAsset.hash}>{shortId(primaryAsset.hash)}</code>
                    <CopyButton text={primaryAsset.hash} class="mini-copy" label="Copy" copiedLabel="Copied" ariaLabel="Copy APK SHA-256" />
                  </dd>
                </div>
                {#each primaryAsset.certificates as cert (cert)}
                  <div>
                    <dt>Signing certificate</dt>
                    <dd class="copy-val">
                      <code title={cert}>{shortId(cert)}</code>
                      <CopyButton text={cert} class="mini-copy" label="Copy" copiedLabel="Copied" ariaLabel="Copy APK signing certificate SHA-256" />
                    </dd>
                  </div>
                {/each}
                {#if primaryAsset.commit}
                  <div>
                    <dt>Source commit</dt>
                    <dd class="copy-val">
                      <code title={primaryAsset.commit}>{shortId(primaryAsset.commit)}</code>
                      <CopyButton text={primaryAsset.commit} class="mini-copy" label="Copy" copiedLabel="Copied" ariaLabel="Copy source commit hash" />
                    </dd>
                  </div>
                {/if}
                {#if primaryAsset.urls.length > 1}
                  <div>
                    <dt>Download mirrors</dt>
                    <dd class="mirrors">
                      {#each primaryAsset.urls as mirrorUrl (mirrorUrl)}
                        <a class="ext-link" href={mirrorUrl} download={downloadName} target="_blank" rel="noopener noreferrer">{hostOf(mirrorUrl)} <Icon name="external" size={12} /></a>
                      {/each}
                    </dd>
                  </div>
                {/if}
              {:else if zapDetailsLoading}
                <div><dt>APK SHA-256</dt><dd class="muted">Loading…</dd></div>
                <div><dt>Signing certificate</dt><dd class="muted">Loading…</dd></div>
              {/if}
            </dl>
            {#if selectedZapRelease && !zapDetailsLoading && zapAssets.length < selectedZapRelease.assets.length}
              <p class="muted small">Some referenced files have no verified Android metadata available.</p>
            {/if}
          {/if}
        </div>

        {#if primaryAsset || zapDetailsLoading}
          {const claims = $derived(primaryAsset ? [...(catalog.claims.get(primaryAsset.event.id)?.values() ?? [])] : [])}
          <div class="apk-evidence">
            <p class="section-label">Haps evidence for this APK</p>
            {#if !primaryAsset || catalog.claimStatus.get(primaryAsset.event.id) !== 'ready'}
              <p class="muted small">Checking signed statements…</p>
            {:else if claims.length}
              <div class="claims">
                {#each claims as claim (claim.event.id)}
                  <ClaimCard {claim} kind={classifyClaim(claim, { author: publisher })} />
                {/each}
              </div>
            {:else}
              <p class="muted small">No signed Haps audit or build evidence found for this APK yet.</p>
            {/if}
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

<PublicLikeConfirmDialog
  open={confirmPublicLike}
  onCancel={() => (confirmPublicLike = false)}
  onConfirm={confirmAndLikeApp}
/>

{#if lightboxIndex !== null && visibleShots[lightboxIndex] && lightboxUrl}
  {const shot = $derived(visibleShots[lightboxIndex])}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
  <div class="lightbox" role="dialog" aria-modal="true" tabindex="-1" aria-label={`${displayTitle} screenshot preview`} onclick={() => (lightboxIndex = null)}>
    <button type="button" class="lightbox-close" aria-label="Close preview" onclick={() => (lightboxIndex = null)}>
      <Icon name="close" size={20} />
    </button>
    <img
      class="lightbox-img"
      style:--shot-ratio={shot.width / shot.height}
      src={lightboxUrl}
      alt={`${displayTitle} screenshot ${lightboxIndex + 1}`}
      referrerpolicy="no-referrer"
      onclick={(e) => e.stopPropagation()}
    />
  </div>
{/if}

<style>
  .crumbs {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    min-height: 44px;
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
    max-width: 820px;
    margin-bottom: 22px;
  }
  .title-body {
    min-width: 0;
    flex: 1;
  }
  .title-row {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 10px 14px;
    flex-wrap: wrap;
    margin-bottom: 6px;
  }
  h1 {
    margin: 0;
    font-size: clamp(28px, 4.4vw, 42px);
    letter-spacing: -1.3px;
    font-weight: 650;
    line-height: 1.1;
    overflow-wrap: anywhere;
  }
  .like-app-btn {
    flex: 0 0 auto;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    min-width: 96px;
    padding: 7px 12px;
    font-size: 13px;
    text-decoration: none;
    margin-top: 4px;
  }
  .like-app-btn.liked {
    color: var(--danger-text, #e11d48);
    border-color: color-mix(in srgb, var(--danger-text, #e11d48) 45%, var(--control-border));
  }
  .like-count {
    font-variant-numeric: tabular-nums;
  }
  .like-error {
    color: var(--danger-text);
    font-size: 13px;
    margin: 6px 0 0;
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
    align-items: flex-start;
    gap: 12px;
    overflow-x: auto;
    overflow-y: hidden;
    padding: 4px 0 0;
    height: 302px;
    max-width: 820px;
    scroll-snap-type: x proximity;
  }
  .shots-ready {
    animation: fade-in 160ms ease-out both;
  }
  @keyframes fade-in {
    from {
      opacity: 0;
    }
    to {
      opacity: 1;
    }
  }
  .shot-skeleton {
    height: 280px;
    width: min(448px, 100%);
    border-radius: 12px;
    border: 1px solid var(--line);
    background: var(--surface);
    flex: 0 0 auto;
  }
  .shot-skeleton.portrait {
    width: 158px;
  }
  .shot-btn {
    padding: 0;
    border: 0;
    background: none;
    flex: 0 0 auto;
    scroll-snap-align: start;
    border-radius: 12px;
    overflow: hidden;
    display: block;
    line-height: 0;
  }
  .shot-btn:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  .shot-btn img {
    display: block;
    height: 280px;
    width: auto;
    border-radius: 12px;
    border: 1px solid var(--line);
    background: var(--surface);
    object-fit: cover;
  }
  .lightbox {
    position: fixed;
    inset: 0;
    z-index: 80;
    background: rgb(0 0 0 / 0.86);
    display: grid;
    place-items: center;
  }
  .lightbox-close {
    position: fixed;
    top: 18px;
    right: 18px;
    width: 38px;
    height: 38px;
    border-radius: 999px;
    border: 1px solid var(--control-border);
    background: var(--surface);
    color: var(--text);
    display: inline-grid;
    place-items: center;
  }
  .lightbox-img {
    /* Keep the same frame when the full-resolution image replaces the thumbnail. */
    width: min(92vw, 1280px, 88vh * var(--shot-ratio));
    aspect-ratio: var(--shot-ratio);
    object-fit: contain;
    border-radius: 12px;
    border: 1px solid var(--line);
    background: var(--surface);
    box-shadow: 0 20px 60px rgb(0 0 0 / 0.65);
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
    display: grid;
    gap: 16px;
  }
  .latest-head {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
    gap: 12px 20px;
    flex-wrap: wrap;
  }
  .details-link {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-size: 13px;
    color: var(--accent);
    padding-top: 2px;
  }
  .details-link:hover {
    text-decoration: underline;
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
  .versions.scrollable {
    max-height: 360px;
    overflow-y: auto;
    border: 1px solid var(--line);
    border-radius: 10px;
    background: var(--surface);
    padding: 2px 14px;
  }
  .versions.scrollable li:last-child {
    border-bottom: 0;
  }
  .more-versions {
    margin-top: 12px;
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
  .release-card-title {
    min-height: 50px;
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
  .pickers {
    display: flex;
    align-items: center;
    gap: 10px 16px;
    flex-wrap: wrap;
  }
  .release-picker {
    display: inline-flex;
    align-items: center;
    gap: 10px;
  }
  .mirrors {
    display: inline-flex;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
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
  .notes {
    min-width: 0;
  }
  .notes.clamped {
    max-height: 11rem;
    overflow: hidden;
    -webkit-mask-image: linear-gradient(to bottom, #000 68%, transparent);
    mask-image: linear-gradient(to bottom, #000 68%, transparent);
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
