<script lang="ts">
  import Icon from '../components/Icon.svelte'
  import Identity from '../components/Identity.svelte'
  import PackageTile from '../components/PackageTile.svelte'
  import Platforms from '../components/Platforms.svelte'
  import Statements from '../components/Statements.svelte'
  import { catalog, latestGroup, packageKey, versionGroups } from '../lib/catalog.svelte'
  import { classifyClaim } from '../lib/haps/claims'
  import { packagePath, releasePath } from '../lib/haps/install'
  import { isStable } from '../lib/haps/semver'
  import { displayName, npub } from '../lib/names.svelte'

  let { publisher, name }: { publisher: string; name: string } = $props()

  $effect(() => {
    void catalog.loadPackage(publisher, name)
  })
  void catalog.loadIndex()
  const announcement = $derived(catalog.packages.get(packageKey(publisher, name)))
  const loaded = $derived(catalog.packageStatus.get(packageKey(publisher, name)) === 'ready')
  const groups = $derived(announcement ? versionGroups(announcement) : [])
  const latest = $derived(announcement && latestGroup(announcement))
  const others = $derived([...catalog.packages.values()].filter((a) => a.name === name && a.author !== publisher))

  $effect(() => {
    if (announcement) void catalog.loadClaims(announcement.head.releases.map((p) => p.id))
  })
  $effect(() => {
    void catalog.loadProfiles([publisher, ...others.map((a) => a.author)])
  })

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
</script>

<svelte:head>
  <title>{name} by {displayName(publisher)} · Haps apps</title>
</svelte:head>

<nav class="crumbs" aria-label="Breadcrumb">
  <a href="/">Apps</a><span>/</span>
  <a href={`/${npub(publisher)}`}>{displayName(publisher)}</a><span>/</span>
  <span aria-current="page">{name}</span>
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
{:else}
  <header class="title">
    <PackageTile author={publisher} {name} size={64} />
    <div>
      <h1>{name}</h1>
      {#if announcement.head.description}<p class="description">{announcement.head.description}</p>{/if}
    </div>
  </header>

  <section class="block">
    <p class="section-label">Publisher</p>
    <Identity pubkey={publisher} size={40} />
    <Statements pubkey={publisher} role="publisher" />
    {#if others.length}
      <p class="collision">
        <Icon name="info" size={14} />
        <span>
          {others.length === 1 ? 'Another publisher also uses' : `${others.length} other publishers also use`} the name
          <code>{name}</code>:
          {#each others as other, i (other.author)}{#if i}, {/if}<a href={packagePath(other.author, name)}>{displayName(other.author)}</a>{/each}.
          Haps identifies a package by its publisher and name, so install commands here always include the publisher.
        </span>
      </p>
    {/if}
  </section>

  {#if latest}
    <section class="block latest">
      <div>
        <p class="section-label">{isStable(latest.version) ? 'Latest release' : 'Latest pre-release'}</p>
        <p class="latest-version mono">{latest.version.raw}</p>
        <Platforms targets={latest.pointers.map((p) => p.target)} />
      </div>
      <a class="primary" href={releasePath(publisher, name, latest.version)}>Install <Icon name="arrow" size={15} /></a>
    </section>
  {/if}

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
    <p class="muted small">The package head lists recent releases for each platform, signed {new Date(announcement.event.created_at * 1000).toLocaleDateString()}.</p>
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
    margin: 0 0 6px;
    font-size: clamp(30px, 4.6vw, 44px);
    letter-spacing: -1.4px;
    font-weight: 650;
    overflow-wrap: anywhere;
  }
  .description {
    color: var(--text-muted);
    margin: 0;
  }
  .block {
    max-width: 820px;
    padding: 22px 0;
    border-top: 1px solid var(--line);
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
  .small {
    font-size: 12px;
  }
</style>
