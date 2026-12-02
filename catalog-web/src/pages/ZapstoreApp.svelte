<script lang="ts">
  import Identity from '../components/Identity.svelte'
  import Statements from '../components/Statements.svelte'
  import { catalog } from '../lib/catalog.svelte'
  import { SOFTWARE_KIND } from '../lib/haps/model'
  import { readZapstore } from '../lib/net/nostr'
  import { ASSET_KIND, INDEXER, RELEASE_KIND, latestByAddress, parseApp, parseAsset, parseRelease, type ZapApp, type ZapRelease } from '../lib/zapstore'

  let { signer, id }: { signer: string; id: string } = $props()
  let app = $state.raw<ZapApp>()
  let releases = $state.raw<ZapRelease[]>([])
  let assets = $state.raw<NonNullable<ReturnType<typeof parseAsset>>[]>([])
  let status = $state<'loading' | 'ready' | 'error'>('loading')
  let assetStatus = $state<'loading' | 'ready' | 'error'>('loading')
  let selected = $state('')
  let retry = $state(0)
  let assetRetry = $state(0)
  const release = $derived(releases.find(r => r.event.id === selected))

  $effect(() => {
    const author = signer, identifier = id
    void retry
    const controller = new AbortController()
    async function load() {
      status = 'loading'
      try {
        const [apps, versions] = await Promise.all([
          readZapstore({ kinds: [SOFTWARE_KIND], authors: [author], '#d': [identifier], limit: 1 }, controller.signal),
          readZapstore({ kinds: [RELEASE_KIND], authors: [...new Set([author, INDEXER])], '#i': [identifier], limit: 48 }, controller.signal),
        ])
        if (controller.signal.aborted) return
        const current = apps.map(parseApp).find(a => a?.id === identifier && a.event.pubkey === author)
        app = current
        releases = current ? latestByAddress(versions.map(e => parseRelease(e, current))) : []
        selected = (releases.find(r => r.channel === 'main') ?? releases[0])?.event.id ?? ''
        status = 'ready'
      } catch {
        if (!controller.signal.aborted) status = 'error'
      }
    }
    void load()
    return () => controller.abort()
  })

  $effect(() => {
    const current = release
    void assetRetry
    if (!current) return
    const controller = new AbortController()
    assetStatus = 'loading'
    assets = []
    readZapstore({ kinds: [ASSET_KIND], ids: current.assets, limit: current.assets.length }, controller.signal).then(events => {
      if (controller.signal.aborted) return
      const matches = events.map(e => parseAsset(e, current)).filter(a => a !== undefined)
      assets = matches
      assetStatus = 'ready'
      void catalog.loadClaims(matches.map(a => a.event.id))
    }).catch(() => { if (!controller.signal.aborted) assetStatus = 'error' })
    return () => controller.abort()
  })
</script>

<section>
  <a class="muted" href="/?os=Android">← Android apps</a>
  {#if status === 'error'}
    <p>Couldn’t load this listing. <button class="secondary" onclick={() => retry++}>Retry</button></p>
  {:else if status === 'loading'}
    <p class="muted" role="status">Reading the signed listing…</p>
  {:else if !app}
    <h1>Listing unavailable</h1>
    <p>No signed Android listing was found for this identifier and signer.</p>
  {:else}
    <h1>{app.name}</h1>
    <code class="muted">{app.id}</code>
    <p>{app.summary}</p>
    <a class="primary" href={'https://zapstore.dev/apps/' + encodeURIComponent(app.id)}>Open in Zapstore ↗</a>
    <h2>Listing signer</h2>
    {#if signer === INDEXER}<p>Zapstore indexer</p>{/if}
    <Identity pubkey={signer} link={false} />
    <Statements pubkey={signer} role="publisher" />
    <h2>Android releases</h2>
    {#if !releases.length}
      <p class="muted">No matching signed release found.</p>
    {:else}
      <label>Release
        <select bind:value={selected}>
          {#each releases as r (r.event.id)}
            <option value={r.event.id}>{r.version}{r.channel ? ' · ' + r.channel : ''}{r.event.pubkey !== signer ? ' · Zapstore indexer' : ''}</option>
          {/each}
        </select>
      </label>
      {#if release}
        <p>Release signed by {release.event.pubkey === INDEXER ? 'the Zapstore indexer' : 'the listing signer'}.</p>
        {#if assetStatus === 'loading'}<p class="muted" role="status">Reading signed file details…</p>
        {:else if assetStatus === 'error'}<p>File details unavailable. <button class="secondary" onclick={() => assetRetry++}>Retry</button></p>
        {:else}
          {#if assets.length < release.assets.length}<p class="muted">Some referenced files have no verified Android metadata available.</p>{/if}
          {#each assets as asset (asset.event.id)}
            <article>
              <h3>{asset.filename || 'Android APK'}</h3>
              <p>{asset.platforms.join(' · ')}</p>
              <dl>
                <dt>Published SHA-256</dt><dd><code>{asset.hash}</code></dd>
                {#each asset.certificates as fingerprint (fingerprint)}
                  <dt>Published APK signing certificate SHA-256</dt><dd><code>{fingerprint}</code></dd>
                {/each}
                {#if asset.commit}<dt>Source commit reported by the file signer</dt><dd><code>{asset.commit}</code></dd>{/if}
              </dl>
              <h4>Haps evidence for this file</h4>
              {#if catalog.claimStatus.get(asset.event.id) !== 'ready'}
                <p class="muted">Checking signed statements…</p>
              {:else}
                {#each [...(catalog.claims.get(asset.event.id)?.values() ?? [])] as claim (claim.event.id)}
                  <p><Identity pubkey={claim.signer} link={false} /> ·
                    {#if claim.warning}Warned about this file
                    {:else if claim.audit?.method === 'source-review'}Reported a source review
                    {:else if claim.approved && claim.audit?.binary_match}Reported a matching build
                    {:else if claim.approved}Vouched for this file
                    {:else}Withdrew their endorsement{/if}
                  </p>
                  <Statements pubkey={claim.signer} role={claim.warning ? 'warner' : claim.audit ? 'auditor' : 'voucher'} />
                  {#if claim.note}<p>{claim.note}</p>{/if}
                  {#if claim.audit}<p class="muted">{claim.audit.method} · {claim.audit.provenance}</p>{/if}
                {:else}
                  <p class="muted">No signed Haps audit or build evidence found for this file.</p>
                {/each}
              {/if}
            </article>
          {/each}
        {/if}
      {/if}
    {/if}
  {/if}
</section>

<style>
  section { max-width: 760px; padding: 28px 0 42px; }
  h1 { font-size: clamp(32px, 5vw, 48px); margin: 18px 0 4px; }
  h2 { font-size: 21px; margin: 30px 0 10px; }
  h3, h4 { margin: 14px 0 6px; }
  p { overflow-wrap: anywhere; }
  select { max-width: 100%; background: var(--control-bg); color: var(--text); border: 1px solid var(--line); padding: 6px; }
  article { border-top: 1px solid var(--line); padding: 5px 0; }
  dt { color: var(--text-muted); font-size: 13px; }
  dd { margin: 4px 0 12px; }
</style>
