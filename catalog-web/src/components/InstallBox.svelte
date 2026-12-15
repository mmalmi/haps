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
  import Identity from './Identity.svelte'
  import { immutableInstallCommand, installCommand } from '../lib/haps/install'
  import { platformName } from '../lib/haps/platforms'

  let {
    publisher,
    name,
    version,
    releaseId,
    target,
    nhash,
    includeSelect = true,
    showDetails = true,
  }: {
    publisher: string
    name: string
    version: string
    releaseId: string
    target: string
    nhash?: string
    includeSelect?: boolean
    showDetails?: boolean
  } = $props()
  const command = $derived(
    nhash
      ? immutableInstallCommand(nhash, { publisher, name, version, releaseId }, includeSelect)
      : installCommand({ publisher, name, version, releaseId }),
  )
  // Wrap between arguments, never inside a flag and its value.
  const parts = $derived(command.split(/ (?=npub1|nhash1|--)/))

  let copied = $state(false)
  let copyTimer: CopyResetTimer = null
  let destroyed = false

  $effect(() => {
    void command
    copied = false
    clearCopyReset(copyTimer)
    copyTimer = null
  })

  onDestroy(() => {
    destroyed = true
    clearCopyReset(copyTimer)
    copyTimer = null
  })

  async function copyCommand() {
    const result = await copyToClipboard(command)
    if (destroyed || result !== 'copied') return
    copied = true
    copyTimer = scheduleCopyReset(
      copyTimer,
      () => {
        copied = false
        copyTimer = null
      },
      DEFAULT_COPY_RESET_MS,
    )
  }
</script>

<div class="install">
  <div class="command" data-testid="install-command">
    <code>{#each parts as part, i}{#if i}{' '}{/if}<span>{part}</span>{/each}</code>
    <button
      type="button"
      class="copy"
      data-copy-state={copied ? 'copied' : 'idle'}
      title={copied ? 'Copied' : 'Copy install command'}
      aria-label={copied ? 'Copied install command' : 'Copy install command'}
      aria-live={copied ? 'polite' : undefined}
      onclick={() => void copyCommand()}
    >
      <Icon name={copied ? 'check' : 'copy'} size={13} />
      <span>{copied ? 'Copied' : 'Copy'}</span>
    </button>
  </div>
  {#if showDetails}
    <dl class="selects">
      <div><dt>Publisher</dt><dd><Identity pubkey={publisher} size={20} actions /></dd></div>
      <div><dt>Release</dt><dd>{version} · {platformName(target)}</dd></div>
    </dl>
  {/if}
</div>

<style>
  .install {
    display: grid;
    gap: 12px;
  }
  .command {
    display: flex;
    align-items: center;
    gap: 12px;
    justify-content: space-between;
    padding: 16px 16px 16px 18px;
    background: #1b1e1a;
    border: 1px solid #36402e;
    border-radius: 10px;
  }
  .command code {
    color: var(--command);
    font-size: 13px;
    line-height: 1.7;
    user-select: all;
    -webkit-user-select: all;
    min-width: 0;
  }
  .command code span {
    display: inline-block;
    max-width: 100%;
    overflow-wrap: anywhere;
  }
  .copy {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex: 0 0 auto;
    border: 1px solid #36402e;
    background: transparent;
    color: var(--text);
    border-radius: 7px;
    padding: 6px 12px;
    font-size: 13px;
  }
  .copy:hover {
    background: rgb(255 255 255 / 0.04);
    border-color: #4c5b41;
  }
  .copy[data-copy-state='copied'] {
    color: var(--command);
    border-color: var(--command);
  }
  .selects {
    margin: 0;
    display: grid;
    gap: 4px;
    font-size: 13px;
  }
  .selects div {
    display: grid;
    grid-template-columns: 84px 1fr;
    gap: 8px;
  }
  dt {
    color: var(--text-muted);
  }
  dd {
    margin: 0;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  @media (max-width: 640px) {
    .command {
      flex-direction: column;
      align-items: stretch;
    }
    .copy {
      align-self: flex-end;
    }
  }
</style>
