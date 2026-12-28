<script lang="ts">
  import { onDestroy } from 'svelte'
  import Avatar from '@iris/svelte-ui/Avatar.svelte'
  import UserRow from '@iris/svelte-ui/UserRow.svelte'
  import Icon from './Icon.svelte'
  import { catalog } from '../lib/catalog.svelte'
  import { imgproxy } from '../lib/imgproxy.svelte'
  import { displayName, npub } from '../lib/names.svelte'
  import { badgeDistance, hasSocialBadge, socialBadgeTitle } from '../lib/relationships'
  import { social, type ConnectionKind } from '../lib/social.svelte'

  const PAGE_SIZE = 40

  let {
    open = false,
    pubkey,
    initialTab = 'followers',
    followersCount = null,
    followingCount = null,
    onClose,
  }: {
    open?: boolean
    pubkey: string
    initialTab?: ConnectionKind
    followersCount?: number | null
    followingCount?: number | null
    onClose: () => void
  } = $props()

  let tab = $state<ConnectionKind>('followers')
  let pubkeys = $state<string[]>([])
  let loading = $state(false)
  let known = $state(false)
  let visibleLimit = $state(PAGE_SIZE)
  let requestGen = 0

  const subjectProfile = $derived(catalog.profiles.get(pubkey) ?? null)
  const subjectName = $derived(displayName(pubkey))
  const visiblePubkeys = $derived(pubkeys.slice(0, visibleLimit))

  $effect(() => {
    if (!open) return
    tab = initialTab
    visibleLimit = PAGE_SIZE
  })

  $effect(() => {
    if (!open) return
    const currentTab = tab
    void social.version
    const gen = ++requestGen
    if (pubkeys.length === 0) loading = true
    void social.loadConnections(pubkey, currentTab).then((result) => {
      if (gen !== requestGen || !open || tab !== currentTab) return
      pubkeys = result.pubkeys
      known = result.known
      loading = false
    })
  })

  $effect(() => {
    if (!open || !visiblePubkeys.length) return
    catalog.loadProfiles(visiblePubkeys)
    void social.loadSubjects(visiblePubkeys)
  })

  $effect(() => {
    if (!open || typeof document === 'undefined') return
    const prevOverflow = document.body.style.overflow
    document.body.style.overflow = 'hidden'
    return () => {
      document.body.style.overflow = prevOverflow
    }
  })

  function switchTab(next: ConnectionKind) {
    if (tab === next) return
    tab = next
    pubkeys = []
    visibleLimit = PAGE_SIZE
    loading = true
  }

  function showMore() {
    visibleLimit = Math.min(visibleLimit + PAGE_SIZE, pubkeys.length)
  }

  function onKeydown(event: KeyboardEvent) {
    if (open && event.key === 'Escape') {
      event.preventDefault()
      onClose()
    }
  }

  function handleRowClick(event: MouseEvent) {
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || event.button !== 0) return
    onClose()
  }

  onDestroy(() => {
    requestGen++
  })
</script>

<svelte:window onkeydown={onKeydown} />

{#if open}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
  <div
    class="backdrop"
    role="presentation"
    onclick={(e) => {
      if (e.target === e.currentTarget) onClose()
    }}
  >
    <div
      class="modal"
      role="dialog"
      aria-modal="true"
      aria-label={`${tab === 'followers' ? 'Known followers of' : 'Followed by'} ${subjectName}`}
      data-testid="people-modal"
    >
      <header class="modal-head">
        <a class="subject" href={`/${npub(pubkey)}`} onclick={handleRowClick}>
          <Avatar {pubkey} profile={subjectProfile} size={38} imgProxy={imgproxy.settings} />
          <span class="subject-text">
            <span class="subject-sub">{tab === 'followers' ? 'Known followers of' : 'Followed by'}</span>
            <span class="subject-name">{subjectName}</span>
          </span>
        </a>
        <button type="button" class="close-btn" aria-label="Close" onclick={onClose} data-testid="people-modal-close">
          <Icon name="close" size={18} />
        </button>
      </header>

      <div class="tabs" role="tablist" aria-label="Connections">
        <button
          type="button"
          role="tab"
          aria-selected={tab === 'followers'}
          class="tab"
          onclick={() => switchTab('followers')}
          data-testid="people-tab-followers"
        >
          <span>Known followers</span>
          {#if followersCount !== null}
            <span class="count">{followersCount.toLocaleString()}</span>
          {/if}
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={tab === 'following'}
          class="tab"
          onclick={() => switchTab('following')}
          data-testid="people-tab-following"
        >
          <span>Following</span>
          {#if followingCount !== null}
            <span class="count">{followingCount.toLocaleString()}</span>
          {/if}
        </button>
      </div>

      <div class="body">
        {#if loading && visiblePubkeys.length === 0}
          <p class="empty" role="status">Loading {tab === 'followers' ? 'known followers' : 'follows'}…</p>
        {:else if visiblePubkeys.length === 0}
          <p class="empty">
            {#if tab === 'followers'}
              No known followers found yet.
            {:else if !known}
              No public follow list found yet.
            {:else}
              Not following anyone.
            {/if}
          </p>
        {:else}
          <ul class="list" data-testid="people-modal-list">
            {#each visiblePubkeys as person (person)}
              {const rel = $derived(social.relationship(person))}
              {const profile = $derived(catalog.profiles.get(person) ?? null)}
              <li class="row-item">
                <!-- svelte-ignore a11y_click_events_have_key_events -->
                <!-- svelte-ignore a11y_no_static_element_interactions -->
                <div class="row-wrap" onclick={handleRowClick}>
                  <UserRow
                    pubkey={person}
                    {profile}
                    name={displayName(person)}
                    description={profile?.about ?? ''}
                    href={`/${npub(person)}`}
                    avatarSize={40}
                    showBadge={hasSocialBadge(rel)}
                    badgeDistance={badgeDistance(rel)}
                    badgeFollowedByFriends={rel.friendsCount}
                    badgeMuted={rel.muted}
                    badgeTitle={socialBadgeTitle(rel)}
                    badgeSize={14}
                    class="modal-user-row"
                    nameClass="modal-user-name"
                    descriptionClass="modal-user-desc"
                  />
                </div>
                {#if !rel.self && !rel.publicGraph && rel.follows}
                  <span class="row-pill">Following</span>
                {/if}
              </li>
            {/each}
          </ul>
          {#if visibleLimit < pubkeys.length}
            <button type="button" class="show-more" onclick={showMore}>
              Show more ({(pubkeys.length - visibleLimit).toLocaleString()} remaining)
            </button>
          {/if}
        {/if}
      </div>
    </div>
  </div>
{/if}

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 90;
    background: rgb(0 0 0 / 0.72);
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 16px;
  }
  .modal {
    width: 100%;
    max-width: 440px;
    height: min(680px, calc(100dvh - 32px));
    background: var(--surface);
    border: 1px solid var(--control-border);
    border-radius: 16px;
    box-shadow: 0 24px 64px rgb(0 0 0 / 0.65);
    display: flex;
    flex-direction: column;
    overflow: hidden;
    color: var(--text);
  }
  .modal-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 14px 16px;
    border-bottom: 1px solid var(--line);
    flex: 0 0 auto;
  }
  .subject {
    display: inline-flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
    color: inherit;
  }
  .subject:hover .subject-name {
    color: var(--accent);
  }
  .subject-text {
    display: grid;
    gap: 1px;
    min-width: 0;
  }
  .subject-sub {
    font-size: 12px;
    color: var(--text-muted);
  }
  .subject-name {
    font-size: 15px;
    font-weight: 640;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .close-btn {
    width: 34px;
    height: 34px;
    flex: 0 0 auto;
    border: 0;
    border-radius: 999px;
    background: transparent;
    color: var(--text-muted);
    display: inline-grid;
    place-items: center;
  }
  .close-btn:hover {
    background: var(--control-hover);
    color: var(--text);
  }
  .tabs {
    display: flex;
    border-bottom: 1px solid var(--line);
    padding: 0 12px;
    gap: 4px;
    flex: 0 0 auto;
  }
  .tab {
    flex: 1;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    padding: 11px 10px;
    border: 0;
    border-bottom: 2px solid transparent;
    background: transparent;
    color: var(--text-muted);
    font-size: 13px;
    font-weight: 600;
  }
  .tab:hover {
    color: var(--text);
  }
  .tab[aria-selected='true'] {
    color: var(--text);
    border-bottom-color: var(--accent);
  }
  .count {
    font-size: 12px;
    font-variant-numeric: tabular-nums;
    color: var(--text-muted);
    font-weight: 500;
  }
  .body {
    flex: 1 1 auto;
    min-height: 0;
    overflow-y: auto;
    overscroll-behavior: contain;
  }
  .empty {
    margin: 0;
    padding: 28px 18px;
    color: var(--text-muted);
    font-size: 14px;
    text-align: center;
  }
  .list {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .row-item {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 10px 16px;
    border-bottom: 1px solid var(--line);
  }
  .row-item:hover {
    background: var(--control-hover);
  }
  .row-wrap {
    flex: 1;
    min-width: 0;
  }
  .row-wrap :global(.modal-user-row) {
    width: 100%;
    gap: 11px;
  }
  .row-wrap :global(.modal-user-name) {
    font-size: 14px;
    font-weight: 600;
    color: var(--text);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .row-wrap :global(.modal-user-row:hover .modal-user-name) {
    color: var(--accent);
  }
  .row-wrap :global(.modal-user-desc) {
    font-size: 12px;
    color: var(--text-muted);
    line-height: 1.35;
  }
  .row-wrap :global(.iris-user-row-avatar) {
    border-radius: 999px;
    background: var(--surface-raised);
  }
  .row-wrap :global(.iris-user-row-avatar-badge) {
    box-shadow: 0 0 0 1.5px var(--surface);
  }
  .row-pill {
    flex: 0 0 auto;
    font-size: 11px;
    font-weight: 560;
    color: var(--text-muted);
    border: 1px solid var(--line);
    border-radius: 999px;
    padding: 2px 8px;
  }
  .show-more {
    width: 100%;
    padding: 14px 16px;
    border: 0;
    background: transparent;
    color: var(--accent);
    font-size: 13px;
    font-weight: 560;
  }
  .show-more:hover {
    background: var(--control-hover);
  }
</style>
