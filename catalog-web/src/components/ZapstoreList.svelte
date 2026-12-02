<script lang="ts">
  import { readZapstore } from '../lib/net/nostr'
  import { latestByAddress, parseApp, type ZapApp } from '../lib/zapstore'
  import { SOFTWARE_KIND } from '../lib/haps/model'

  let { query }: { query: string } = $props()
  let apps = $state<ZapApp[]>([])
  let status = $state<'loading' | 'ready' | 'error'>('loading')
  let limit = $state(24)
  let more = $state(false)
  let retry = $state(0)

  $effect(() => {
    const term = query.trim()
    const size = limit
    void retry
    const controller = new AbortController()
    status = 'loading'
    const timer = setTimeout(async () => {
      try {
        const events = await readZapstore({ kinds: [SOFTWARE_KIND], ...(term ? { search: term } : {}), limit: size }, controller.signal)
        if (controller.signal.aborted) return
        const words = term.toLowerCase().split(/\s+/).filter(Boolean)
        apps = latestByAddress(events.map(parseApp)).filter(app => {
          const text = [app.name, app.id, app.summary, app.event.content, ...app.event.tags.filter(t => t[0] === 't').map(t => t[1])].join(' ').toLowerCase()
          return words.every(word => text.includes(word))
        })
        more = events.length === size && size < 256
        status = 'ready'
      } catch {
        if (!controller.signal.aborted) { apps = []; status = 'error' }
      }
    }, term ? 350 : 0)
    return () => { clearTimeout(timer); controller.abort() }
  })
</script>

<section aria-label="Android apps on Zapstore">
  <h2>Android apps on Zapstore</h2>
  {#if status === 'error'}
    <p class="muted">Couldn’t load the Zapstore catalog. <button class="secondary" onclick={() => retry++}>Retry</button></p>
  {:else if status === 'loading'}
    <p class="muted" role="status">Reading signed Android listings…</p>
  {:else if !apps.length}
    <p class="muted">No matching Android apps.</p>
  {:else}
    {#each apps as app (app.event.id)}
      <a class="app" href={app.path}>
        {#if app.icon}<img src={app.icon} alt="" width="42" height="42" loading="lazy" referrerpolicy="no-referrer" />{/if}
        <span><strong>{app.name}</strong><small>{app.summary || app.id}</small></span>
      </a>
    {/each}
    {#if more}<button class="secondary" onclick={() => limit = Math.min(256, limit * 2)}>Show more Android apps</button>{/if}
  {/if}
</section>

<style>
  section { margin: 28px 0; }
  h2 { font-size: 20px; }
  .app { display: flex; align-items: center; gap: 14px; padding: 14px 0; border-top: 1px solid var(--line); }
  .app:hover strong { color: var(--accent); }
  img { border-radius: 9px; }
  small { display: block; color: var(--text-muted); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; margin-top: 3px; }
  .app span { min-width: 0; }
</style>
