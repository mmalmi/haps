<script lang="ts">
  import CopyButton from '@iris/svelte-ui/CopyButton.svelte'
  import Identity from './Identity.svelte'
  import { immutableInstallCommand, installCommand } from '../lib/haps/install'
  import { platformName } from '../lib/haps/platforms'
  import { noteId, shortNoteId } from '../lib/names.svelte'

  let {
    publisher,
    name,
    version,
    releaseId,
    target,
    nhash,
    includeSelect = true,
  }: {
    publisher: string
    name: string
    version: string
    releaseId: string
    target: string
    nhash?: string
    includeSelect?: boolean
  } = $props()
  const command = $derived(
    nhash
      ? immutableInstallCommand(nhash, { publisher, name, version, releaseId }, includeSelect)
      : installCommand({ publisher, name, version, releaseId }),
  )
  // Wrap between arguments, never inside a flag and its value.
  const parts = $derived(command.split(/ (?=npub1|nhash1|--)/))
</script>

<div class="install">
  <div class="command" data-testid="install-command">
    <code>{#each parts as part, i}{#if i}{' '}{/if}<span>{part}</span>{/each}</code>
    <CopyButton text={command} class="copy" label="Copy" copiedLabel="Copied" ariaLabel="Copy install command" />
  </div>
  <dl class="selects">
    <div><dt>Publisher</dt><dd><Identity pubkey={publisher} size={20} actions /></dd></div>
    <div><dt>Release</dt><dd><span class="mono" title={noteId(releaseId)}>{shortNoteId(releaseId)}</span> · {version} · {platformName(target)}</dd></div>
  </dl>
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
  .command :global(.copy) {
    flex: 0 0 auto;
    border: 1px solid #36402e;
    background: transparent;
    color: var(--text);
    border-radius: 7px;
    padding: 6px 12px;
    font-size: 13px;
  }
  .command :global(.copy[data-copy-state='copied']) {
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
    .command :global(.copy) {
      align-self: flex-end;
    }
  }
</style>
