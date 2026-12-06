<script lang="ts">
  import Avatar from '@iris/svelte-ui/Avatar.svelte'
  import CopyButton from '@iris/svelte-ui/CopyButton.svelte'
  import Icon from '../components/Icon.svelte'
  import { accounts, type Account } from '../lib/accounts.svelte'
  import { catalog } from '../lib/catalog.svelte'
  import { imgproxy } from '../lib/imgproxy.svelte'
  import { displayName, npub } from '../lib/names.svelte'
  import { router } from '../lib/router.svelte'
  import { getSharedLoginBackupUrl, getSharedLoginOrigin } from '../lib/sharedLogin'

  let showSecret = $state(false)
  let secret = $state('')
  let secretError = $state('')
  let error = $state('')
  let busy = $state(false)
  let confirming = $state<string | null>(null)
  let hasExtension = $state(accounts.hasExtension())

  const sorted = $derived([...accounts.list].sort((a, b) => a.addedAt - b.addedAt))
  const METHOD: Record<Account['type'], string> = {
    extension: 'Extension',
    nip46: 'Remote signer',
    nsec: 'Secret key on this device',
    shared: 'Iris Login',
  }

  $effect(() => {
    void catalog.loadProfiles(accounts.list.map((a) => a.pubkey))
  })
  $effect(() => {
    if (hasExtension) return
    let cancelled = false
    void accounts.waitForExtension().then((found) => {
      if (!cancelled) hasExtension = found
    })
    return () => {
      cancelled = true
    }
  })

  /** Return to the page the visitor came from. */
  function done() {
    const from = router.url.searchParams.get('from')
    router.navigate(from && from.startsWith('/') && !from.startsWith('//') ? from : '/')
  }

  async function run(action: () => Promise<boolean | void> | boolean | void) {
    error = ''
    busy = true
    try {
      if ((await action()) !== false) done()
    } catch (e) {
      error = e instanceof Error ? e.message : 'Sign-in failed.'
    } finally {
      busy = false
    }
  }

  async function addSecret(event: SubmitEvent) {
    event.preventDefault()
    if (busy) return
    secretError = ''
    busy = true
    try {
      await accounts.addSecretKey(secret)
      secret = ''
      showSecret = false
      done()
    } catch (e) {
      secretError = e instanceof Error ? e.message : 'Invalid nsec'
    } finally {
      busy = false
    }
  }

  function switchTo(account: Account) {
    if (confirming) return
    if (account.pubkey !== accounts.active) accounts.activate(account.pubkey)
    done()
  }
</script>

<svelte:head>
  <title>Profiles · Iris App Store</title>
</svelte:head>

<section class="profiles">
  <h1>Profiles</h1>

  {#if sorted.length}
    <ul class="list">
      {#each sorted as account (account.pubkey)}
        {@const active = account.pubkey === accounts.active}
        <li class="row" class:active data-testid="account-item">
          <button class="pick" onclick={() => switchTo(account)} aria-current={active ? 'true' : undefined}>
            <Avatar pubkey={account.pubkey} profile={catalog.profiles.get(account.pubkey) ?? null} size={40} imgProxy={imgproxy.settings} />
            <span class="who">
              <span class="name">{displayName(account.pubkey)}</span>
              <span class="meta">{METHOD[account.type]}</span>
            </span>
            {#if active}<span class="current"><Icon name="check" size={18} /></span>{/if}
          </button>
          <CopyButton text={npub(account.pubkey)} class="ghost small" labelClass="copy-id-label" label="Copy ID" copiedLabel="Copied" ariaLabel={`Copy Nostr ID for ${displayName(account.pubkey)}`} />
          {#if account.type === 'shared'}
            <a
              class="ghost small backup-link"
              href={getSharedLoginBackupUrl(npub(account.pubkey), getSharedLoginOrigin())}
              target="_blank"
              rel="noopener noreferrer"
              title="Back up or manage key on login.iris.to"
            >
              Backup
            </a>
          {:else if confirming === account.pubkey}
            <button class="danger small" onclick={() => { accounts.remove(account.pubkey); confirming = null }}>Remove</button>
            <button class="ghost small" onclick={() => (confirming = null)}>Cancel</button>
          {:else}
            <button class="ghost icon" title="Remove saved profile" aria-label="Remove saved profile" onclick={() => (confirming = account.pubkey)}>
              <Icon name="trash" size={16} />
            </button>
          {/if}
        </li>
      {/each}
    </ul>
    {#if accounts.active}
      <button class="ghost wide signout" onclick={() => { accounts.signOut(); done() }}><Icon name="exit" size={16} />Sign out</button>
    {/if}
  {/if}

  <div class="actions">
    <button class="primary wide" onclick={() => run(() => accounts.create())} disabled={busy} data-testid="create-profile">
      <Icon name="plus" size={16} />Create profile
    </button>
    {#if hasExtension}
      <button class="secondary wide" onclick={() => run(() => accounts.loginWithExtension())} disabled={busy} data-testid="extension-login">
        <Icon name="puzzle" size={16} />Login with Extension
      </button>
    {/if}
    <button class="secondary wide" onclick={() => run(() => accounts.loginWithRemoteSigner())} disabled={busy}>
      <Icon name="signer" size={16} />Sign in with remote signer
    </button>
    {#if error}<p class="error" role="alert">{error}</p>{/if}

    {#if showSecret}
      <form class="secret" onsubmit={addSecret}>
        <label for="nsec">Add profile with secret key</label>
        <input id="nsec" type="password" bind:value={secret} placeholder="nsec1…" autocomplete="off" spellcheck="false" />
        {#if secretError}<p class="error" role="alert">{secretError}</p>{/if}
        <div class="secret-actions">
          <button type="button" class="ghost" onclick={() => { showSecret = false; secret = ''; secretError = '' }}>Cancel</button>
          <button type="submit" class="primary" disabled={busy}>Add</button>
        </div>
      </form>
    {:else}
      <button class="ghost wide" onclick={() => (showSecret = true)} data-testid="add-with-nsec">
        <Icon name="key" size={16} />Add with Secret Key
      </button>
    {/if}
  </div>
</section>

<style>
  .profiles {
    max-width: 520px;
    margin: 0 auto;
    padding: 24px 0 40px;
  }
  h1 {
    margin: 0 0 8px;
    font-size: 32px;
    letter-spacing: -1px;
  }
  .list {
    list-style: none;
    margin: 0 0 12px;
    padding: 0;
    display: grid;
    gap: 8px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 4px 8px 4px 4px;
    border: 1px solid var(--line);
    border-radius: 12px;
    background: var(--surface);
  }
  .row.active {
    border-color: var(--accent);
  }
  .pick {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px;
    border: 0;
    background: none;
    color: var(--text);
    text-align: left;
    border-radius: 9px;
  }
  .pick:hover {
    background: var(--control-hover);
  }
  .who {
    flex: 1;
    min-width: 0;
    display: grid;
    gap: 2px;
  }
  .name {
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .meta {
    font-size: 12px;
    color: var(--text-muted);
  }
  .current {
    color: var(--positive);
    display: inline-flex;
  }
  .actions {
    display: grid;
    gap: 8px;
    margin-top: 8px;
  }
  .wide {
    width: 100%;
    justify-content: center;
    display: inline-flex;
    align-items: center;
    gap: 8px;
  }
  .ghost {
    border: 0;
    background: none;
    color: var(--text-muted);
    padding: 10px 12px;
    border-radius: 9px;
  }
  .ghost:hover {
    color: var(--text);
    background: var(--control-hover);
  }
  .icon {
    display: inline-flex;
    padding: 8px;
  }
  .small {
    font-size: 13px;
    padding: 6px 10px;
  }
  .backup-link {
    text-decoration: none;
    white-space: nowrap;
  }
  .danger {
    border: 1px solid var(--danger-line);
    background: var(--danger-bg);
    color: var(--danger-text);
    border-radius: 8px;
  }
  .signout {
    margin-bottom: 12px;
  }
  .error {
    color: var(--danger-text);
    font-size: 13px;
    margin: 0;
    text-align: center;
  }
  .secret {
    display: grid;
    gap: 10px;
    padding: 16px;
    border: 1px solid var(--line);
    border-radius: 12px;
    background: var(--surface);
  }
  .secret label {
    font-weight: 600;
  }
  .secret p {
    margin: 0;
    font-size: 12px;
    line-height: 1.5;
  }
  .secret .error {
    text-align: left;
  }
  .secret input {
    width: 100%;
    box-sizing: border-box;
    font-family: var(--mono);
  }
  .secret-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
</style>
