<script lang="ts">
  import CopyButton from '@iris/svelte-ui/CopyButton.svelte'
  import Icon from './Icon.svelte'
  import { catalog } from '../lib/catalog.svelte'
  import type { Announcement, ReleasePointer } from '../lib/haps/model'
  import { formatDate, shortId } from '../lib/names.svelte'

  let { pointer, announcement }: { pointer: ReleasePointer; announcement: Announcement } = $props()
  const state = $derived(catalog.releases.get(pointer.id) ?? { status: 'loading' as const })

  /** Hashtree Git URLs open on git.iris.to; HTTPS URLs open as they are. */
  function sourceLink(git: string) {
    if (git.startsWith('https://')) return git
    if (git.startsWith('htree://')) return `https://git.iris.to/#/${git.slice('htree://'.length)}`
    return undefined
  }
</script>

<div class="details">
  {#if state.status === 'loading'}
    <p class="status muted"><Icon name="info" size={14} />Fetching the signed release from Hashtree…</p>
  {:else if state.status === 'verified'}
    <p class="status ok">
      <Icon name="check" size={15} />
      <span>Signature verified. This release event is signed by the publisher and matches their package head.</span>
    </p>
  {:else if state.status === 'invalid'}
    <p class="status bad">
      <Icon name="warning" size={15} />
      <span>This release failed verification: {state.reason}. Do not install it.</span>
    </p>
  {:else}
    <p class="status muted">
      <Icon name="info" size={14} />
      <span>The signed release could not be fetched right now. The package head still names it, and Haps verifies it before installing.</span>
    </p>
  {/if}

  <dl>
    <div>
      <dt>Release event</dt>
      <dd class="id">
        <code title={pointer.id}>{pointer.id}</code>
        <CopyButton text={pointer.id} class="mini-copy" label="Copy" ariaLabel="Copy release event ID" />
      </dd>
    </div>
    <div><dt>Platform</dt><dd><code>{pointer.target}</code></dd></div>
    {#if state.status === 'verified'}
      {@const pkg = state.release.package}
      <div><dt>Signed</dt><dd>{formatDate(state.release.event.created_at)}</dd></div>
      {#if pkg.source}
        {@const link = sourceLink(pkg.source.git)}
        <div>
          <dt>Source</dt>
          <dd>
            {#if link}<a href={link} rel="noopener noreferrer">{pkg.source.git}</a>{:else}<code>{pkg.source.git}</code>{/if}
            <br /><span class="muted">commit</span> <code title={pkg.source.rev}>{pkg.source.rev}</code>
          </dd>
        </div>
      {:else}
        <div><dt>Source</dt><dd class="muted">Not declared. Source audits and builds are not possible.</dd></div>
      {/if}
      {#if Object.keys(pkg.commands).length}
        <div>
          <dt>Commands</dt>
          <dd>{#each Object.keys(pkg.commands) as command, i (command)}{#if i}, {/if}<code>{command}</code>{/each}</dd>
        </div>
      {/if}
      {#if pkg.app}<div><dt>App bundle</dt><dd><code>{pkg.app}</code></dd></div>{/if}
      {#if pkg.desktop}<div><dt>Desktop entry</dt><dd>{pkg.desktop.name}</dd></div>{/if}
      {#if pkg.dependencies.length}
        <div>
          <dt>Dependencies</dt>
          <dd>
            {#each pkg.dependencies as dep (dep.release)}
              <div><code>{dep.package}</code> <span class="muted">release</span> <code title={dep.release}>{shortId(dep.release)}</code></div>
            {/each}
          </dd>
        </div>
      {/if}
      <div><dt>Files</dt><dd><code title={state.release.manifest}>{shortId(state.release.manifest)}</code> <span class="muted">signed file manifest</span></dd></div>
    {/if}
    <div><dt>Package head</dt><dd>Signed {formatDate(announcement.event.created_at)} · <code title={announcement.event.id}>{shortId(announcement.event.id)}</code></dd></div>
  </dl>
</div>

<style>
  .details {
    display: grid;
    gap: 12px;
  }
  .status {
    display: flex;
    gap: 8px;
    align-items: flex-start;
    margin: 0;
    font-size: 14px;
  }
  .status :global(.icon) {
    margin-top: 3px;
  }
  .ok {
    color: var(--positive);
  }
  .bad {
    color: var(--danger-text);
  }
  dl {
    margin: 0;
    display: grid;
    gap: 8px;
    font-size: 13px;
  }
  dl > div {
    display: grid;
    grid-template-columns: 120px 1fr;
    gap: 10px;
  }
  dt {
    color: var(--text-muted);
  }
  dd {
    margin: 0;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  dd a {
    color: var(--accent);
  }
  code {
    font-size: 12px;
  }
  .id {
    display: flex;
    gap: 10px;
    align-items: flex-start;
  }
  .id :global(.mini-copy) {
    flex: 0 0 auto;
    border: 1px solid var(--line);
    background: transparent;
    color: var(--text-muted);
    border-radius: 6px;
    padding: 2px 8px;
    font-size: 12px;
  }
  @media (max-width: 560px) {
    dl > div {
      grid-template-columns: 1fr;
      gap: 2px;
    }
  }
</style>
