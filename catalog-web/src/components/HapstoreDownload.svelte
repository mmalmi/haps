<script lang="ts">
  import { onMount, onDestroy, type Snippet } from 'svelte'
  import Icon from './Icon.svelte'
  import { downloadDevice, downloadDeviceOnClick, type DownloadPlatform } from '../lib/download-device'
  import type { HapstoreDownload } from '../lib/hapstore-downloads'
  import type { DownloadProgress } from '../lib/release-files'

  let { children, preview }: { children?: Snippet; preview?: Snippet } = $props()
  const platforms: DownloadPlatform[] = ['macOS', 'Windows', 'Linux', 'Android']
  let dialog: HTMLDialogElement
  let platform = $state<DownloadPlatform>()
  let phase = $state<'loading' | 'choices' | 'saving' | 'saved' | 'error'>('loading')
  let items = $state<HapstoreDownload[]>([])
  let choicePlatform = $state<DownloadPlatform>()
  let choiceHint = $state('')
  let selected = $state<HapstoreDownload>()
  let progress = $state<DownloadProgress>()
  let request: AbortController | undefined

  onMount(() => { platform = downloadDevice(navigator).platform })
  onDestroy(() => request?.abort())

  function title(os: DownloadPlatform) { return os === 'macOS' ? 'Mac' : os }
  function instructions(item: HapstoreDownload) {
    const renamed = item.filename.startsWith('Iris-App-Store.')
    return {
    macOS: 'Open the disk image and drag the app to Applications.',
    Windows: `Extract all files from the ZIP, then open ${renamed ? 'Iris App Store.exe' : 'Hapstore.exe'}.`,
    Linux: `Extract all files from the archive, then open ${renamed ? 'iris-app-store' : 'Hapstore'}.`,
    Android: 'Open the APK and follow the Android installation prompts.',
    }[item.platform]
  }
  function edition(item: HapstoreDownload) {
    if (item.platform === 'macOS') return 'Apple silicon'
    if (item.platform === 'Android') return 'Android 12 or later · Arm64'
    return item.arch === 'aarch64' ? 'Arm64' : 'Intel or AMD · 64-bit'
  }

  async function save(item: HapstoreDownload, controller: AbortController) {
    selected = item
    progress = undefined
    phase = 'saving'
    try {
      const { downloadHapstore } = await import('../lib/hapstore-downloads')
      await downloadHapstore(item, {
        signal: controller.signal,
        onProgress: (next) => { if (!controller.signal.aborted) progress = next },
      })
      if (!controller.signal.aborted) phase = 'saved'
    } catch {
      if (!controller.signal.aborted) phase = 'error'
    }
  }

  async function open(all: boolean) {
    request?.abort()
    const controller = new AbortController()
    request = controller
    selected = undefined
    items = []
    choicePlatform = undefined
    choiceHint = ''
    phase = 'loading'
    if (!dialog.open) dialog.showModal()
    try {
      const { resolveHapstoreDownloads, matchHapstoreDownload } = await import('../lib/hapstore-downloads')
      const [available, device] = await Promise.all([
        resolveHapstoreDownloads(controller.signal),
        all ? Promise.resolve(undefined) : downloadDeviceOnClick(navigator),
      ])
      if (controller.signal.aborted) return
      items = available
      const match = device?.platform && matchHapstoreDownload(available, device.platform, device.arch)
      if (match) await save(match, controller)
      else {
        if (device?.platform && !device.unsupportedArchitecture && !device.arch && available.some(i => i.platform === device.platform)) {
          choicePlatform = device.platform
          choiceHint = 'Choose the edition for your device.'
        } else if (device?.platform && available.length) {
          choiceHint = 'An edition for this device is unavailable. You can download one for another device.'
        }
        phase = 'choices'
      }
    } catch { if (!controller.signal.aborted) phase = 'error' }
  }
</script>

<div class="buttons">
  <button class="primary" onclick={() => open(false)}>
    <Icon name="download" size={18} />
    Get Iris App Store{platform ? ' for ' + title(platform) : ''}
  </button>
  {@render preview?.()}
  {#if platform}<button class="alternatives" onclick={() => open(true)}>All downloads <Icon name="chevron" size={16} /></button>{/if}
  {@render children?.()}
</div>

<dialog bind:this={dialog} onclose={(event) => { if (!event.currentTarget.open) request?.abort() }} aria-labelledby="hapstore-download-title">
  <div class="sheet">
    <img class="mark" src="/mark.svg" alt="" width="42" height="42" />
    <h2 id="hapstore-download-title">Download Iris App Store</h2>
    <div aria-live="polite">
      {#if phase === 'loading'}
        <p>Finding official downloads…</p>
      {:else if phase === 'choices'}
        {#if items.length}
          {#if choiceHint}<p>{choiceHint}</p>{/if}
          {#each platforms as os}
            {const editions = $derived(items.filter((item) => item.platform === os))}
            {#if editions.length && (!choicePlatform || choicePlatform === os)}
              <h3>{title(os)}</h3>
              <div class="editions">
                {#each editions as item (item.target)}
                  <button class="secondary" aria-label={'Iris App Store for ' + title(os) + ', ' + edition(item)} onclick={() => request && save(item, request)}>
                    <Icon name="download" size={15} />{edition(item)}
                  </button>
                {/each}
              </div>
            {/if}
          {/each}
          {#if choicePlatform && items.some(item => item.platform !== choicePlatform)}
            <button class="alternatives" onclick={() => { choicePlatform = undefined; choiceHint = '' }}>All downloads</button>
          {/if}
        {:else}
          <p>There are no verified Iris App Store downloads available right now.</p>
          <button class="secondary" onclick={() => open(true)}>Check again</button>
        {/if}
      {:else if phase === 'saving'}
        <p>Checking and downloading Iris App Store for {selected && title(selected.platform)}…</p>
        <progress aria-label="Download progress" max={progress?.totalBytes || 1} value={progress?.doneBytes}></progress>
      {:else if phase === 'saved' && selected}
        <p><strong>Your download is ready.</strong></p>
        <p>{instructions(selected)}</p>
      {:else}
        <p>{selected ? 'The download could not be completed. Please try again.' : 'Official downloads could not be checked. Please try again.'}</p>
        <button class="secondary" onclick={() => open(true)}>Try again</button>
      {/if}
    </div>
    <form method="dialog"><button class="secondary">{phase === 'saving' || phase === 'loading' ? 'Cancel' : 'Close'}</button></form>
  </div>
</dialog>

<style>
  .buttons, .editions { display: flex; flex-wrap: wrap; align-items: center; gap: 10px 16px; }
  .buttons { row-gap: 4px; }
  .buttons .primary { justify-content: center; padding: 14px 20px; font-size: 16px; font-weight: 600; border-radius: 12px; }
  .alternatives { padding: 10px 0; color: var(--text); background: transparent; border: 0; font-size: 14px; }
  .alternatives:hover { color: var(--accent); }
  @media (max-width: 930px) {
    .buttons .primary { width: 100%; font-size: 15px; padding: 13px 15px; }
    .buttons .alternatives { color: var(--text-muted); }
  }
  @media (max-width: 700px) {
    .buttons { justify-content: center; max-width: 390px; margin-inline: auto; gap: 4px 12px; }
    .buttons .primary { flex: 1 0 calc(100% - 58px); padding-inline: 6px; }
  }
  @media (max-width: 374px) {
    .buttons .primary { font-size: 14px; }
    .buttons .alternatives { font-size: 13px; }
  }
  dialog { width: min(440px, calc(100% - 32px)); max-height: 85dvh; overflow-y: auto; padding: 0; border: 1px solid var(--control-border); border-radius: 20px; background: var(--surface); color: var(--text); }
  dialog::backdrop { background: rgb(0 0 0 / 70%); }
  .sheet { padding: 26px; }
  .mark { display: block; margin-bottom: 14px; }
  h2 { margin: 0 0 16px; font-size: 26px; letter-spacing: -.8px; }
  h3 { margin: 18px 0 8px; font-size: 15px; }
  p { margin: 8px 0 14px; color: var(--text-muted); }
  strong { color: var(--text); }
  progress { width: 100%; accent-color: var(--accent); }
  form { margin-top: 24px; text-align: right; }
</style>
