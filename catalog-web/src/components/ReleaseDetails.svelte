<script lang="ts">
  import { onDestroy } from 'svelte'
  import {
    clearCopyReset,
    copyToClipboard,
    DEFAULT_COPY_RESET_MS,
    scheduleCopyReset,
    type CopyResetTimer,
  } from '@iris/svelte-ui/clipboard'
  import Icon from './Icon.svelte'
  import { catalog } from '../lib/catalog.svelte'
  import type { Announcement, ReleasePointer } from '../lib/haps/model'
  import { nhashPath, sourceLinks } from '../lib/haps/install'
  import { formatBytes, formatDate, noteId, shortId, shortNoteId } from '../lib/names.svelte'
  import {
    downloadSingleFile,
    loadReleaseManifest,
    totalManifestBytes,
    type ManifestFile,
  } from '../lib/release-files'

  let { pointer, announcement }: { pointer: ReleasePointer; announcement: Announcement } = $props()
  const releaseState = $derived(catalog.releases.get(pointer.id) ?? { status: 'loading' as const })
  const verifiedRelease = $derived(releaseState.status === 'verified' ? releaseState.release : undefined)

  let files = $state.raw<ManifestFile[] | null>(null)
  let manifestLoading = $state(false)
  let busyFile = $state<string | null>(null)
  let fileError = $state('')
  let controller: AbortController | null = null
  let copiedId = $state(false)
  let copyTimer: CopyResetTimer = null
  let destroyed = false

  $effect(() => {
    void pointer.id
    copiedId = false
    clearCopyReset(copyTimer)
    copyTimer = null
  })

  $effect(() => {
    const payload = announcement.head.payload
    const rel = verifiedRelease
    controller?.abort()
    controller = null
    busyFile = null
    fileError = ''
    if (!rel) {
      files = null
      manifestLoading = false
      return
    }
    let cancelled = false
    manifestLoading = true
    void loadReleaseManifest(payload, rel.manifest)
      .then((list) => {
        if (!cancelled) {
          files = list
          manifestLoading = false
        }
      })
      .catch(() => {
        if (!cancelled) {
          files = null
          manifestLoading = false
        }
      })
    return () => {
      cancelled = true
    }
  })

  onDestroy(() => {
    destroyed = true
    controller?.abort()
    clearCopyReset(copyTimer)
    copyTimer = null
  })

  const totalSize = $derived(files ? totalManifestBytes(files) : 0)
  const snapshotNhash = $derived(
    announcement.head.payload.startsWith('htree://nhash1')
      ? announcement.head.payload.slice('htree://'.length)
      : '',
  )

  async function saveOne(file: ManifestFile) {
    if (busyFile) return
    fileError = ''
    busyFile = file.path
    const next = new AbortController()
    controller = next
    try {
      await downloadSingleFile(announcement.head.payload, file, next.signal)
    } catch (e) {
      if (!(e instanceof DOMException && e.name === 'AbortError')) {
        fileError = e instanceof Error ? e.message : `Could not download ${file.path}.`
      }
    } finally {
      if (controller === next) controller = null
      busyFile = null
    }
  }

  async function copyReleaseId() {
    const result = await copyToClipboard(noteId(pointer.id))
    if (destroyed || result !== 'copied') return
    copiedId = true
    copyTimer = scheduleCopyReset(
      copyTimer,
      () => {
        copiedId = false
        copyTimer = null
      },
      DEFAULT_COPY_RESET_MS,
    )
  }
</script>

<div class="details">
  {#if releaseState.status === 'loading'}
    <p class="status muted"><Icon name="info" size={14} />Loading release…</p>
  {:else if releaseState.status === 'verified'}
    <p class="status ok">
      <Icon name="check" size={15} />
      <span>Signature verified</span>
    </p>
  {:else if releaseState.status === 'invalid'}
    <p class="status bad">
      <Icon name="warning" size={15} />
      <span>Verification failed: {releaseState.reason}</span>
    </p>
  {:else}
    <p class="status muted">
      <Icon name="info" size={14} />
      <span>Release unavailable right now</span>
    </p>
  {/if}

  <dl>
    <div>
      <dt>Release event</dt>
      <dd class="id">
        <code title={noteId(pointer.id)}>{shortNoteId(pointer.id)}</code>
        <button
          type="button"
          class="mini-copy"
          data-copy-state={copiedId ? 'copied' : 'idle'}
          title={copiedId ? 'Copied' : 'Copy release event ID'}
          aria-label={copiedId ? 'Copied release event ID' : 'Copy release event ID'}
          aria-live={copiedId ? 'polite' : undefined}
          onclick={() => void copyReleaseId()}
        >
          <Icon name={copiedId ? 'check' : 'copy'} size={12} />
          <span>{copiedId ? 'Copied' : 'Copy'}</span>
        </button>
      </dd>
    </div>
    <div><dt>Platform</dt><dd><code>{pointer.target}</code></dd></div>
    <div><dt>Package head</dt><dd>Signed {formatDate(announcement.event.created_at)} · <code title={noteId(announcement.event.id)}>{shortNoteId(announcement.event.id)}</code></dd></div>
    {#if snapshotNhash}
      <div>
        <dt>Snapshot</dt>
        <dd>
          <a
            href={nhashPath(snapshotNhash, {
              package: announcement.name,
              version: pointer.version,
              platform: pointer.target,
            })}
            title={snapshotNhash}
          ><code>{shortId(snapshotNhash)}</code></a>
        </dd>
      </div>
    {/if}
    {#if releaseState.status === 'verified'}
      {const pkg = $derived(releaseState.release.package)}
      <div><dt>Signed</dt><dd>{formatDate(releaseState.release.event.created_at)}</dd></div>
      {#if pkg.source}
        {const source = $derived(sourceLinks(pkg.source))}
        <div>
          <dt>Source</dt>
          <dd>
            {#if source.repo}<a href={source.repo} target="_blank" rel="noopener noreferrer">{source.repo}</a>{:else}<code>{pkg.source.git}</code>{/if}
            <br /><span class="muted">commit</span>
            {#if source.commit}
              <a href={source.commit} target="_blank" rel="noopener noreferrer" title={pkg.source.rev}><code>{pkg.source.rev}</code></a>
            {:else}
              <code title={pkg.source.rev}>{pkg.source.rev}</code>
            {/if}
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
              <div><code>{dep.package}</code> <span class="muted">release</span> <code title={noteId(dep.release)}>{shortNoteId(dep.release)}</code></div>
            {/each}
          </dd>
        </div>
      {/if}
      <div>
        <dt>Files</dt>
        <dd class="files-cell">
          <div>
            {#if files}
              <span>{files.length} {files.length === 1 ? 'file' : 'files'} · {formatBytes(totalSize)}</span>
              <span class="muted"> · </span>
            {/if}
            <code title={releaseState.release.manifest}>{shortId(releaseState.release.manifest)}</code>
          </div>
          <div class="file-browser-slot">
            {#if files?.length}
              <details class="file-browser">
                <summary>Browse &amp; download individual files</summary>
                {#if fileError}<p class="file-err" role="alert">{fileError}</p>{/if}
                <ul class="file-list">
                  {#each files as file (file.path)}
                    <li>
                      <span class="file-path mono" title={file.path}>{file.path}</span>
                      <span class="file-meta">
                        {#if file.executable}<span class="chip">exec</span>{/if}
                        <span class="muted">{formatBytes(file.size)}</span>
                        <button
                          type="button"
                          class="mini-dl"
                          disabled={busyFile !== null}
                          onclick={() => void saveOne(file)}
                        >
                          <Icon name="download" size={12} />{busyFile === file.path ? 'Saving…' : 'Save'}
                        </button>
                      </span>
                    </li>
                  {/each}
                </ul>
              </details>
            {:else if manifestLoading}
              <span class="muted file-browser-status">Loading file list…</span>
            {/if}
          </div>
        </dd>
      </div>
    {:else if releaseState.status === 'loading'}
      <div><dt>Signed</dt><dd class="muted">–</dd></div>
      <div><dt>Source</dt><dd class="muted">Loading…<br /><span aria-hidden="true">&nbsp;</span></dd></div>
      <div>
        <dt>Files</dt>
        <dd class="files-cell">
          <div class="muted">Loading…</div>
          <div class="file-browser-slot"><span class="muted file-browser-status">Loading file list…</span></div>
        </dd>
      </div>
    {/if}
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
    align-content: start;
    gap: 8px;
    min-height: 222px;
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
  dd a:hover {
    text-decoration: underline;
  }
  code {
    font-size: 12px;
  }
  .id {
    display: flex;
    gap: 8px;
    align-items: center;
    flex-wrap: wrap;
  }
  .mini-copy {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    flex: 0 0 auto;
    border: 1px solid var(--line);
    background: transparent;
    color: var(--text-muted);
    border-radius: 6px;
    padding: 2px 8px;
    font-size: 12px;
    line-height: 1.4;
  }
  .mini-copy:hover {
    border-color: var(--control-border);
    color: var(--text);
    background: var(--control-hover);
  }
  .mini-copy[data-copy-state='copied'] {
    border-color: #3b4a31;
    color: var(--positive);
  }
  .files-cell {
    display: grid;
    gap: 8px;
  }
  .file-browser-slot {
    min-height: 18px;
  }
  .file-browser-status {
    font-size: 12px;
  }
  .file-browser summary {
    cursor: pointer;
    color: var(--accent);
    font-size: 12px;
  }
  .file-browser summary:hover {
    text-decoration: underline;
  }
  .file-err {
    margin: 8px 0 0;
    color: var(--danger-text);
    font-size: 12px;
  }
  .file-list {
    list-style: none;
    margin: 8px 0 0;
    padding: 4px 10px;
    max-height: 280px;
    overflow-y: auto;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--surface);
    display: grid;
  }
  .file-list li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 6px 0;
    border-bottom: 1px solid var(--line);
    font-size: 12px;
  }
  .file-list li:last-child {
    border-bottom: 0;
  }
  .file-path {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .file-meta {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    flex: 0 0 auto;
  }
  .mini-dl {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    border: 1px solid var(--line);
    background: transparent;
    color: var(--text-muted);
    border-radius: 6px;
    padding: 2px 8px;
    font-size: 11px;
  }
  .mini-dl:hover:not(:disabled) {
    border-color: var(--control-border);
    color: var(--text);
    background: var(--control-hover);
  }
  @media (max-width: 560px) {
    dl > div {
      grid-template-columns: 1fr;
      gap: 2px;
    }
  }
</style>
