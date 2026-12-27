<script lang="ts">
  import { untrack } from 'svelte'
  import ClaimCard from '../components/ClaimCard.svelte'
  import Comments from '../components/Comments.svelte'
  import Icon from '../components/Icon.svelte'
  import Identity from '../components/Identity.svelte'
  import { nativeListingMetadata } from '../lib/listing-metadata'
  import PackageTile from '../components/PackageTile.svelte'
  import ReleaseInstall from '../components/ReleaseInstall.svelte'
  import Statements from '../components/Statements.svelte'
  import ReleaseDetails from '../components/ReleaseDetails.svelte'
  import { catalog, latestGroup, packageKey, versionGroups } from '../lib/catalog.svelte'
  import { classifyClaim, type Claim, type ClaimKind } from '../lib/haps/claims'
  import { packagePath, publisherPath, releasePath } from '../lib/haps/install'
  import { guessVisitorPlatform, platformName } from '../lib/haps/platforms'
  import { isStable } from '../lib/haps/semver'
  import { displayName, plainSummary } from '../lib/names.svelte'
  import { countPointerClaims, selectReleasePointer, sortedPointers } from '../lib/release-install'
  import { inNetwork } from '../lib/relationships'
  import { routeHref, router } from '../lib/router.svelte'
  import { social } from '../lib/social.svelte'

  const DIRECT_SETTLE_GRACE_MS = 450
  let { publisher, name, version }: { publisher: string; name: string; version: string } = $props()

  const hadInitialData = untrack(() => Boolean(catalog.packages.get(packageKey(publisher, name))))
  let settleExpired = $state(false)

  $effect(() => {
    void catalog.loadPackage(publisher, name)
    void catalog.loadProfiles([publisher], { immediate: true })
    void social.observeProfile(publisher)
  })
  const announcement = $derived(catalog.packages.get(packageKey(publisher, name)))
  const listing = $derived(announcement && nativeListingMetadata(announcement.event.tags))
  const rawSummary = $derived(listing?.summary ?? announcement?.head.description)
  const summary = $derived(rawSummary ? plainSummary(rawSummary, 360) : undefined)
  const loaded = $derived(catalog.packageStatus.get(packageKey(publisher, name)) === 'ready')
  const publisherProfileReady = $derived(
    catalog.profiles.has(publisher) || catalog.profileStatus.get(publisher) === 'ready',
  )
  $effect(() => {
    if (hadInitialData || !announcement) return
    const timer = setTimeout(() => {
      settleExpired = true
    }, DIRECT_SETTLE_GRACE_MS)
    return () => clearTimeout(timer)
  })
  const showContent = $derived(
    Boolean(announcement) && (hadInitialData || settleExpired || (loaded && publisherProfileReady)),
  )
  const group = $derived(announcement && versionGroups(announcement).find((g) => g.version.raw === version))
  const latest = $derived(announcement && latestGroup(announcement))
  const pointers = $derived(group ? sortedPointers(group.pointers) : [])
  const visitor =
    typeof navigator === 'undefined'
      ? { os: 'Other' as const }
      : guessVisitorPlatform(
          navigator.userAgent,
          (navigator as { userAgentData?: { platform?: string } }).userAgentData?.platform,
        )
  const requested = $derived(router.url.searchParams.get('platform'))
  const selected = $derived(selectReleasePointer(pointers, requested, visitor))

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
    return countPointerClaims(
      pointers,
      publisher,
      (id) => {
        const state = catalog.releases.get(id)
        return state?.status === 'verified' ? state.release : undefined
      },
      (id) => catalog.claims.get(id)?.values() ?? [],
      (signer) => inNetwork(social.relationship(signer)),
    )
  })
  const selectedCount = $derived(selected ? counts.get(selected.id) : undefined)
  const networkWord = $derived(social.isPublicGraph ? 'the public network' : 'your network')
  const signers = $derived(evidence.map((e: { claim: Claim }) => e.claim.signer))
  $effect(() => {
    void catalog.loadProfiles([publisher, ...signers])
    void social.loadSubjects([publisher, ...signers])
  })

  function choose(target: string) {
    router.setParam('platform', target)
  }
</script>

<svelte:head>
  <title>{name} {version} · Iris App Store</title>
</svelte:head>

<nav class="crumbs" aria-label="Breadcrumb">
  <a href={routeHref('/')}>Apps</a>
  {#if showContent || loaded}
    <span>/</span>
    <a href={publisherPath(publisher)}>{displayName(publisher)}</a><span>/</span>
    <a href={packagePath(publisher, name)}>{name}</a><span>/</span>
    <span aria-current="page">{version}</span>
  {/if}
</nav>

{#if !showContent}
  <section class="state">
    {#if loaded && !announcement}
      <h1>Package not found</h1>
      <p class="muted">No signed package head for <code>{name}</code> by this publisher was found on Nostr.</p>
    {:else}
      <p class="muted">Reading the publisher's signed package head…</p>
    {/if}
  </section>
{:else if !announcement || !group}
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
    <ReleaseInstall
      {announcement}
      {pointers}
      {selected}
      {counts}
      onSelect={choose}
      ariaLabelledBy="platforms-label"
    />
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
  .others a {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--accent);
    font-size: 14px;
  }
  @media (max-width: 560px) {
    .title :global(.tile),
    .title :global(.logo),
    .title :global(.logo-wrap) {
      width: 48px !important;
      height: 48px !important;
      font-size: 22px !important;
    }
  }
</style>
