<script lang="ts">
  import { onDestroy } from 'svelte'
  import GamePlayLink from './GamePlayLink.svelte'
  import Icon from './Icon.svelte'
  import InstallBox from './InstallBox.svelte'
  import { catalog } from '../lib/catalog.svelte'
  import { INSTALL_PATH } from '../lib/config'
  import type { Announcement, ReleasePointer } from '../lib/haps/model'
  import { GAME_TARGET, osFamily, platformName, PLATFORM_ICON } from '../lib/haps/platforms'
  import { formatBytes } from '../lib/names.svelte'
  import {
    downloadReleaseFiles,
    loadReleaseManifest,
    MAX_ARCHIVE_BYTES,
    totalManifestBytes,
    type DownloadProgress,
    type ManifestFile,
  } from '../lib/release-files'
  import { releaseDownloadLabel, type PointerEvidenceCount } from '../lib/release-install'

  let {
    announcement,
    pointers,
    selected,
    counts,
    onSelect,
    showMeta = true,
    hideSingleGameTab = false,
    detailsHref,
    ariaLabelledBy,
  }: {
    announcement: Announcement
    pointers: ReleasePointer[]
    selected: ReleasePointer | undefined
    counts?: Map<string, PointerEvidenceCount>
    onSelect: (target: string) => void
    showMeta?: boolean
    hideSingleGameTab?: boolean
    detailsHref?: string
    ariaLabelledBy?: string
  } = $props()

  const singleGame = $derived(hideSingleGameTab && pointers.length === 1 && pointers[0].target === GAME_TARGET)
  const selectedState = $derived(selected ? catalog.releases.get(selected.id) : undefined)
  const selectedRelease = $derived(selectedState?.status === 'verified' ? selectedState.release : undefined)
  const selectedCount = $derived(selected ? counts?.get(selected.id) : undefined)
  const hasWarnings = $derived(Boolean(selectedCount?.warnings))

  let manifestFiles = $state.raw<ManifestFile[] | null>(null)
  let manifestState = $state<'idle' | 'loading' | 'ready' | 'error'>('idle')
  let downloading = $state(false)
  let downloadProgress = $state<DownloadProgress | null>(null)
  let downloadError = $state('')
  let downloadController: AbortController | null = null

  $effect(() => {
    const payload = announcement.head.payload
    const rel = selectedRelease
    const target = selected?.target
    downloadController?.abort()
    downloadController = null
    downloading = false
    downloadProgress = null
    downloadError = ''
    if (!payload || !rel || target === GAME_TARGET) {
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
  const downloadLabel = $derived(releaseDownloadLabel(manifestFiles))

  async function startDownload() {
    if (downloading || !selected || !selectedRelease || !manifestFiles?.length || tooLarge) return
    downloadError = ''
    downloading = true
    downloadProgress = null
    const controller = new AbortController()
    downloadController = controller
    try {
      await downloadReleaseFiles(announcement.head.payload, manifestFiles, {
        rootDir: `${announcement.name}-${selected.version.raw}`,
        archiveName: `${announcement.name}-${selected.version.raw}-${selected.target}.tar`,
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
</script>

{#if !singleGame}
  <div class="tabs" role="tablist" aria-labelledby={ariaLabelledBy} aria-label={ariaLabelledBy ? undefined : 'Platforms'}>
    {#each pointers as pointer (pointer.id)}
      {const count = $derived(counts?.get(pointer.id))}
      <button
        type="button"
        role="tab"
        class="tab"
        aria-selected={selected?.id === pointer.id}
        onclick={() => onSelect(pointer.target)}
      >
        <Icon name={pointer.target === GAME_TARGET ? 'play' : PLATFORM_ICON[osFamily(pointer.target)]} size={13} />
        <span>{platformName(pointer.target)}</span>
        {#if count?.warnings}
          <span class="badge danger" title="Warnings"><Icon name="warning" size={12} />{count.warnings}</span>
        {:else if count?.audits}
          <span class="badge positive" title="Audits"><Icon name="shield" size={12} />{count.audits}</span>
        {/if}
      </button>
    {/each}
  </div>
{/if}

{#if selected}
  {#if selected.target === GAME_TARGET}
    <div class="game-row">
      <GamePlayLink {announcement} pointer={selected} />
      {#if hasWarnings}
        <p class="danger-text small">
          {#if detailsHref}
            Has warnings — <a class="danger-link" href={detailsHref}>check audit evidence</a> before playing.
          {:else}
            Check the warnings below before playing.
          {/if}
        </p>
      {/if}
    </div>
  {:else if selectedState?.status === 'invalid'}
    <p class="download-error" role="alert">
      <Icon name="warning" size={14} /> Release signature verification failed: {selectedState.reason}
    </p>
  {:else}
    <div class="methods">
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
        {:else if selectedRelease && manifestState === 'ready' && manifestFiles?.length}
          <button
            type="button"
            class={hasWarnings ? 'secondary' : 'primary'}
            onclick={startDownload}
            disabled={tooLarge}
          >
            <Icon name="download" size={15} />{downloadLabel}
          </button>
          <span class="muted small">
            {#if tooLarge}
              Too large for browser download — use <code>haps install</code> below.
            {:else if hasWarnings}
              <span class="danger-text">
                {#if detailsHref}
                  Has warnings — <a class="danger-link" href={detailsHref}>check audit evidence</a> first.
                {:else}
                  Has warnings — check audit evidence below first.
                {/if}
              </span>
            {:else}
              Verified by SHA-256 in your browser.
            {/if}
          </span>
        {:else if !selectedState || selectedState.status === 'loading' || (selectedRelease && (manifestState === 'idle' || manifestState === 'loading'))}
          <button type="button" class="secondary" disabled>
            <Icon name="download" size={15} />Checking download…
          </button>
          <span class="muted small" role="status">
            {selectedRelease ? 'Loading file list…' : 'Verifying signed release…'}
          </span>
        {:else}
          <span class="muted small">Direct download unavailable right now — use <code>haps install</code> below.</span>
        {/if}
      </div>
      {#if downloadError}<p class="download-error" role="alert">{downloadError}</p>{/if}

      <div class="cli-block">
        <div class="cli-head">
          <span class="muted small">Or install with Haps CLI</span>
          <a class="cli-link" href={INSTALL_PATH}>Get Haps <Icon name="arrow" size={12} /></a>
        </div>
        <InstallBox
          publisher={announcement.author}
          name={announcement.name}
          version={selected.version.raw}
          releaseId={selected.id}
          target={selected.target}
          showDetails={showMeta}
        />
      </div>
    </div>
  {/if}
{/if}

<style>
  .tabs {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
    margin-bottom: 16px;
  }
  .tab {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    border: 1px solid var(--line);
    background: var(--surface);
    color: var(--text-muted);
    border-radius: 9px;
    padding: 8px 12px;
    font-size: 13px;
  }
  .tab:hover {
    color: var(--text);
    border-color: var(--control-border);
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
  .methods {
    display: grid;
    gap: 16px;
  }
  .game-row {
    display: grid;
    justify-items: start;
    gap: 8px;
    min-height: 40px;
  }
  .direct-download {
    display: flex;
    align-items: center;
    gap: 10px 14px;
    flex-wrap: wrap;
    min-height: 40px;
  }
  .cli-block {
    display: grid;
    gap: 8px;
  }
  .cli-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
  }
  .cli-link {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 12px;
    color: var(--accent);
  }
  .cli-link:hover {
    text-decoration: underline;
  }
  .small {
    font-size: 13px;
  }
  .small-btn {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 13px;
    padding: 6px 12px;
  }
  .danger-text {
    color: var(--danger-text);
    font-weight: 600;
  }
  .danger-link {
    color: inherit;
    text-decoration: underline;
  }
  .download-error {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 0;
    font-size: 13px;
    color: var(--danger-text);
  }
  @media (max-width: 640px) {
    .direct-download {
      flex-direction: column;
      align-items: flex-start;
      gap: 8px;
      min-height: 67px;
    }
  }
</style>
