<script lang="ts">
  import CopyButton from '@iris/svelte-ui/CopyButton.svelte'
  import Icon from './Icon.svelte'
  import { installCommand } from '../lib/haps/install'
  import { platformName } from '../lib/haps/platforms'
  import { npub, shortId } from '../lib/names.svelte'
  import { INSTALL_PATH } from '../lib/config'

  let {
    publisher,
    name,
    version,
    releaseId,
    target,
  }: { publisher: string; name: string; version: string; releaseId: string; target: string } = $props()
  const command = $derived(installCommand({ publisher, name, version, releaseId }))
  // Wrap between arguments, never inside a flag and its value.
  const parts = $derived(command.split(/ (?=npub1|--)/))
</script>

<div class="install">
  <div class="command" data-testid="install-command">
    <code>{#each parts as part, i}{#if i}{' '}{/if}<span>{part}</span>{/each}</code>
    <CopyButton text={command} class="copy" label="Copy" copiedLabel="Copied" ariaLabel="Copy install command" />
  </div>
  <dl class="selects">
    <div><dt>Publisher</dt><dd class="mono" title={npub(publisher)}>{npub(publisher)}</dd></div>
    <div><dt>Release</dt><dd><span class="mono" title={releaseId}>{shortId(releaseId)}</span> · {version} · {platformName(target)}</dd></div>
  </dl>
  <p class="fine">
    <Icon name="info" size={13} />
    <span>
      This command installs only this signed release. Haps checks the signature, file hashes, warnings and audits on
      your computer first. With no audit from your network, it offers to review the source before installing.
      <a href={INSTALL_PATH}>Get Haps</a> if you do not have it yet.
    </span>
  </p>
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
  dd.mono {
    font-size: 12px;
  }
  .fine {
    display: flex;
    gap: 8px;
    margin: 0;
    font-size: 13px;
    color: var(--text-muted);
  }
  .fine :global(.icon) {
    margin-top: 4px;
  }
  .fine a {
    color: var(--accent);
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
