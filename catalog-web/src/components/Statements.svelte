<script lang="ts">
  import AvatarGroup from '@iris/svelte-ui/AvatarGroup.svelte'
  import type { AvatarGroupItem } from '@iris/svelte-ui/avatarGroup'
  import SocialDistanceBadge from '@iris/svelte-ui/SocialDistanceBadge.svelte'
  import Icon from './Icon.svelte'
  import PeopleModal from './PeopleModal.svelte'
  import { catalog } from '../lib/catalog.svelte'
  import { displayName, npub } from '../lib/names.svelte'
  import {
    badgeDistance,
    followedByPresentation,
    hasSocialBadge,
    socialBadgeTitle,
    type Role,
  } from '../lib/relationships'
  import { social, type ConnectionKind } from '../lib/social.svelte'

  let {
    pubkey,
    role: _role = 'publisher',
    showStats = true,
  }: {
    pubkey: string
    role?: Role
    showStats?: boolean
  } = $props()

  let modalTab = $state<ConnectionKind | null>(null)

  $effect(() => {
    void _role
    if (showStats) {
      void social.observeProfile(pubkey)
    } else {
      void social.loadSubjects([pubkey])
    }
  })

  const rel = $derived(social.relationship(pubkey))
  const ready = $derived(social.status === 'ready' || social.status === 'unavailable')
  const presentation = $derived(followedByPresentation(rel, ready, 3))
  const dist = $derived(badgeDistance(rel))
  const showBadge = $derived(hasSocialBadge(rel))
  const badgeTitle = $derived(socialBadgeTitle(rel))

  $effect(() => {
    const needed = [...presentation.avatars, ...presentation.names, ...(rel.overmuted ? rel.friendMuters.slice(0, 3) : [])]
    if (needed.length) catalog.loadProfiles(needed)
  })

  const avatarItems = $derived(
    presentation.avatars.map(
      (key): AvatarGroupItem => ({
        pubkey: key,
        profile: catalog.profiles.get(key) ?? null,
        name: displayName(key),
        href: `/${npub(key)}`,
        label: displayName(key),
      }),
    ),
  )

  const muterSample = $derived(rel.friendMuters.slice(0, 3))
  const muterRemaining = $derived(Math.max(0, rel.friendMuters.length - muterSample.length))

  const hasKnownFollowers = $derived((rel.followersCount ?? 0) > 0)
  const followingLabel = $derived(rel.followingCount !== null ? rel.followingCount.toLocaleString() : '–')
  const followersLabel = $derived(rel.followersCount !== null ? rel.followersCount.toLocaleString() : ready ? '0' : '–')

  function openModal(kind: ConnectionKind) {
    void social.observeProfile(pubkey)
    modalTab = kind
  }
</script>

<div class="social-summary" class:compact={!showStats} data-testid="social-summary">
  {#if showStats}
    <div class="stats-row" data-testid="social-stats">
      <button
        type="button"
        class="stat-btn"
        onclick={() => openModal('following')}
        data-testid="follows-count-button"
      >
        <strong class="stat-num">{followingLabel}</strong>
        <span class="stat-label">follows</span>
      </button>
      <button
        type="button"
        class="stat-btn"
        onclick={() => openModal('followers')}
        data-testid="known-followers-button"
      >
        <strong class="stat-num">{followersLabel}</strong>
        <span class="stat-label">known followers</span>
      </button>
      {#if !rel.self && !rel.publicGraph && rel.follows}
        <span class="pill" data-testid="following-pill">Following</span>
      {/if}
      {#if !rel.self && rel.followsViewer}
        <span class="pill" data-testid="follows-you-pill">Follows you</span>
      {/if}
    </div>
  {/if}

  {#if presentation.kind !== 'loading'}
    <div
      class="follow-row"
      class:danger={presentation.kind === 'muted' || presentation.kind === 'overmuted'}
      data-testid="followed-by-row"
    >
      {#if showBadge}
        <SocialDistanceBadge
          distance={dist}
          followedByFriends={rel.friendsCount}
          muted={rel.muted}
          overmuted={rel.overmuted}
          size={16}
          title={badgeTitle}
          class="row-badge"
        />
      {/if}

      {#if presentation.kind === 'self'}
        <span class="row-text">You</span>
      {:else if presentation.kind === 'muted'}
        <span class="row-text">{rel.publicGraph ? 'Muted in the public graph' : 'Muted by you'}</span>
      {:else if presentation.kind === 'overmuted'}
        <span class="row-text">
          {rel.publicGraph ? 'More mutes than follows in the public graph' : 'More mutes than follows in your network'}
        </span>
      {:else if presentation.kind === 'followed-by-friends' || presentation.kind === 'known-followers'}
        {#if avatarItems.length > 0}
          <AvatarGroup
            items={avatarItems}
            size={22}
            overlap={7}
            max={3}
            ariaLabel="Known followers"
            class="row-avatars"
          />
        {/if}
        <span class="row-text">
          <button type="button" class="inline-btn" onclick={() => openModal('followers')}>Followed by</button>{#if presentation.names.length > 0}{' '}{#each presentation.names as key, i (key)}{#if i > 0}{', '}{/if}<a class="person-link" href={`/${npub(key)}`}>{displayName(key)}</a>{/each}{#if presentation.remaining > 0}{' '}<button
              type="button"
              class="inline-btn"
              onclick={() => openModal('followers')}
              data-testid="followed-by-others"
            >and {presentation.remaining.toLocaleString()} {presentation.remaining === 1 ? 'other' : 'others'}</button>{/if}{:else}{' '}<button type="button" class="inline-btn" onclick={() => openModal('followers')}>{(rel.friendsCount || (rel.followersCount ?? 0)).toLocaleString()} {rel.publicGraph ? 'in the public graph' : 'people you follow'}</button>{/if}
        </span>
      {:else if presentation.kind === 'following'}
        <span class="row-text">
          {rel.publicGraph ? 'Direct connection in the public graph' : 'Followed by you'}
        </span>
      {:else if presentation.kind === 'friends-of-friends'}
        {#if avatarItems.length > 0}
          <AvatarGroup
            items={avatarItems}
            size={22}
            overlap={7}
            max={3}
            ariaLabel="Known followers"
            class="row-avatars"
          />
        {/if}
        <span class="row-text">
          <button type="button" class="inline-btn" onclick={() => openModal('followers')}>
            Followed by friends of friends
          </button>
        </span>
      {:else if presentation.kind === 'distant'}
        {#if avatarItems.length > 0}
          <AvatarGroup
            items={avatarItems}
            size={22}
            overlap={7}
            max={3}
            ariaLabel="Known followers"
            class="row-avatars"
          />
        {/if}
        <span class="row-text">
          <button type="button" class="inline-btn" onclick={() => openModal('followers')}>
            {presentation.distance} follow steps away
          </button>
        </span>
      {:else}
        <span class="row-text">
          {rel.publicGraph ? 'No known followers' : 'Not followed by anyone you follow'}
        </span>
      {/if}

      {#if !showStats && hasKnownFollowers && presentation.kind !== 'known-followers'}
        <span class="sep" aria-hidden="true">·</span>
        <button type="button" class="inline-btn compact-count" onclick={() => openModal('followers')}>
          {(rel.followersCount ?? 0).toLocaleString()} known {rel.followersCount === 1 ? 'follower' : 'followers'}
        </button>
      {/if}
    </div>
  {:else}
    <div class="follow-row follow-row-placeholder" aria-hidden="true"></div>
  {/if}

  {#if rel.overmuted && muterSample.length > 0 && !rel.muted}
    <div class="follow-row danger" data-testid="muted-by-row">
      <Icon name="block" size={14} />
      <span class="row-text">
        Muted by{' '}{#each muterSample as key, i (key)}{#if i > 0}{', '}{/if}<a class="person-link danger-link" href={`/${npub(key)}`}>{displayName(key)}</a>{/each}{#if muterRemaining > 0}{' '}and {muterRemaining} {muterRemaining === 1 ? 'other' : 'others'}{/if}
      </span>
    </div>
  {/if}
</div>

{#if modalTab !== null}
  <PeopleModal
    open={true}
    {pubkey}
    initialTab={modalTab}
    followersCount={rel.followersCount}
    followingCount={rel.followingCount}
    onClose={() => (modalTab = null)}
  />
{/if}

<style>
  .social-summary {
    display: grid;
    gap: 8px;
    margin-top: 10px;
  }
  .social-summary.compact {
    gap: 5px;
    margin-top: 2px;
  }
  .stats-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 16px;
    min-height: 22px;
    font-size: 13.5px;
    line-height: 1.4;
  }
  .stat-btn {
    display: inline-flex;
    align-items: baseline;
    gap: 5px;
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--text-muted);
    font-size: inherit;
    line-height: inherit;
  }
  .stat-btn:hover .stat-num,
  .stat-btn:hover .stat-label {
    text-decoration: underline;
  }
  .stat-btn:hover .stat-label {
    color: var(--text);
  }
  .stat-num {
    display: inline-block;
    min-width: 1ch;
    font-weight: 660;
    color: var(--text);
    font-variant-numeric: tabular-nums;
  }
  .pill {
    display: inline-flex;
    align-items: center;
    border-radius: 999px;
    background: var(--surface-raised);
    border: 1px solid var(--line);
    padding: 1px 8px;
    font-size: 11.5px;
    font-weight: 560;
    color: var(--text-muted);
  }
  .follow-row {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px 8px;
    min-height: 22px;
    font-size: 13px;
    line-height: 1.45;
    color: var(--text-muted);
    min-width: 0;
  }
  .follow-row-placeholder {
    visibility: hidden;
  }
  .follow-row.danger {
    color: var(--danger-text);
  }
  .follow-row :global(.row-badge) {
    flex: 0 0 auto;
  }
  .follow-row :global(.row-avatars) {
    flex: 0 0 auto;
    height: 22px;
  }
  .follow-row :global(.row-avatars .iris-avatar-group-item) {
    width: 22px;
    height: 22px;
  }
  .follow-row :global(.row-avatars .iris-avatar-group-item a) {
    display: block;
    width: 22px;
    height: 22px;
    line-height: 0;
    border-radius: 999px;
    background: var(--surface-raised);
  }
  .follow-row :global(.row-avatars .iris-minidenticon) {
    display: block;
  }
  .row-text {
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .inline-btn {
    display: inline;
    padding: 0;
    border: 0;
    background: transparent;
    color: inherit;
    font: inherit;
  }
  .inline-btn:hover {
    color: var(--text);
    text-decoration: underline;
  }
  .person-link {
    color: var(--text);
    font-weight: 540;
  }
  .person-link:hover {
    color: var(--accent);
    text-decoration: underline;
  }
  .danger-link {
    color: var(--danger-text);
  }
  .sep {
    color: var(--text-muted);
    opacity: 0.6;
  }
  .compact-count {
    font-size: 12.5px;
  }
</style>
