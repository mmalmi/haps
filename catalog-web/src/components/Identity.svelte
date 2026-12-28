<script lang="ts">
  import { onDestroy } from 'svelte'
  import Avatar from '@iris/svelte-ui/Avatar.svelte'
  import AvatarGroup from '@iris/svelte-ui/AvatarGroup.svelte'
  import type { AvatarGroupItem } from '@iris/svelte-ui/avatarGroup'
  import CopyButton from '@iris/svelte-ui/CopyButton.svelte'
  import SocialDistanceBadge from '@iris/svelte-ui/SocialDistanceBadge.svelte'
  import Icon from './Icon.svelte'
  import { catalog } from '../lib/catalog.svelte'
  import { imgproxy } from '../lib/imgproxy.svelte'
  import { displayName, npub, socialProfileUrl } from '../lib/names.svelte'
  import { badgeDistance, followedByPresentation, socialBadgeTitle } from '../lib/relationships'
  import { routeHref } from '../lib/router.svelte'
  import { social } from '../lib/social.svelte'

  let {
    pubkey,
    size = 36,
    link = true,
    actions = false,
    showBadge = true,
    hoverCard = true,
  }: {
    pubkey: string
    size?: number
    link?: boolean
    actions?: boolean
    showBadge?: boolean
    hoverCard?: boolean
  } = $props()

  const profile = $derived(catalog.profiles.get(pubkey))
  const name = $derived(displayName(pubkey))
  const key = $derived(npub(pubkey))
  const relation = $derived(social.relationship(pubkey))
  const ready = $derived(social.status === 'ready' || social.status === 'unavailable')
  const distance = $derived(badgeDistance(relation))
  const badgeSize = $derived(Math.max(12, Math.min(20, Math.round(size * 0.48))))
  const badgeTitle = $derived(socialBadgeTitle(relation))
  const presentation = $derived(followedByPresentation(relation, ready, 2))

  const hoverAvatarItems = $derived(
    presentation.avatars.slice(0, 3).map(
      (friend): AvatarGroupItem => ({
        pubkey: friend,
        profile: catalog.profiles.get(friend) ?? null,
        name: displayName(friend),
        label: displayName(friend),
      }),
    ),
  )

  const hoverTone = $derived(
    presentation.kind === 'muted' || presentation.kind === 'overmuted'
      ? 'danger'
      : presentation.kind === 'self'
        ? 'accent'
        : presentation.kind === 'followed-by-friends' || presentation.kind === 'following'
          ? 'positive'
          : 'muted',
  )

  const hoverText = $derived.by(() => {
    switch (presentation.kind) {
      case 'loading':
        return ''
      case 'self':
        return 'Your profile'
      case 'muted':
        return relation.publicGraph ? 'Muted in the public graph' : 'Muted by you'
      case 'overmuted':
        return relation.publicGraph
          ? 'More mutes than follows in the public graph'
          : 'More mutes than follows in your network'
      case 'followed-by-friends':
      case 'known-followers': {
        const names = presentation.names.map(displayName)
        const rest = presentation.remaining
        if (!names.length) {
          const n = relation.friendsCount || (relation.followersCount ?? 0)
          return relation.publicGraph
            ? `Followed by ${n.toLocaleString()} in the public graph`
            : `Followed by ${n.toLocaleString()} ${n === 1 ? 'person' : 'people'} you follow`
        }
        const who =
          rest > 0
            ? `${names.join(', ')} and ${rest.toLocaleString()} ${rest === 1 ? 'other' : 'others'}`
            : names.join(' and ')
        return `Followed by ${who}`
      }
      case 'following':
        return relation.publicGraph ? 'Direct connection in the public graph' : 'Followed by you'
      case 'friends-of-friends':
        return 'Followed by friends of friends'
      case 'distant':
        return `${presentation.distance} follow steps away`
      case 'none':
        return relation.publicGraph ? 'No known followers' : 'Not followed by anyone you follow'
    }
  })

  const canHover = $derived(link && hoverCard)
  let trigger = $state<HTMLElement>()
  let open = $state(false)
  let cardPos = $state<{ left: number; top: number; above: boolean }>({ left: 0, top: 0, above: false })
  let openTimer: ReturnType<typeof setTimeout> | undefined
  let closeTimer: ReturnType<typeof setTimeout> | undefined

  $effect(() => {
    void catalog.loadProfiles([pubkey])
    void social.loadSubjects([pubkey])
  })

  $effect(() => {
    if (!open) return
    void social.observeProfile(pubkey)
    const needed = [...presentation.avatars, ...presentation.names]
    if (needed.length) {
      void catalog.loadProfiles(needed)
    }
  })

  function positionCard() {
    if (!trigger || typeof window === 'undefined') return
    const rect = trigger.getBoundingClientRect()
    const cardWidth = 316
    const pad = 12
    const left = Math.max(pad, Math.min(rect.left, window.innerWidth - cardWidth - pad))
    const spaceBelow = window.innerHeight - rect.bottom
    const above = spaceBelow < 230 && rect.top > spaceBelow
    const top = above ? Math.max(pad, rect.top - 8) : Math.min(window.innerHeight - pad, rect.bottom + 8)
    cardPos = { left, top, above }
  }

  function scheduleOpen() {
    if (!canHover) return
    clearTimeout(closeTimer)
    if (open) return
    openTimer = setTimeout(() => {
      positionCard()
      open = true
    }, 220)
  }

  function scheduleClose() {
    clearTimeout(openTimer)
    if (!open) return
    closeTimer = setTimeout(() => {
      open = false
    }, 160)
  }

  function keepOpen() {
    clearTimeout(closeTimer)
    clearTimeout(openTimer)
  }

  function closeNow() {
    clearTimeout(openTimer)
    clearTimeout(closeTimer)
    open = false
  }

  onDestroy(() => {
    clearTimeout(openTimer)
    clearTimeout(closeTimer)
  })
</script>

{#snippet avatarBox(avatarSize: number, bSize: number)}
  <span class="avatar-wrap" style={`--avatar-size:${avatarSize}px`}>
    <Avatar {pubkey} profile={profile ?? null} size={avatarSize} imgProxy={imgproxy.settings} class="identity-avatar" />
    {#if showBadge}
      <SocialDistanceBadge
        {distance}
        followedByFriends={relation.friendsCount}
        muted={relation.muted}
        overmuted={relation.overmuted}
        size={bSize}
        title={badgeTitle}
        class="identity-badge"
      />
    {/if}
  </span>
{/snippet}

{#snippet body()}
  {@render avatarBox(size, badgeSize)}
  <span class="identity-name">{name}</span>
{/snippet}

<div class={['identity-row', { 'with-actions': Boolean(actions) }]}>
  {#if link}
    <a
      bind:this={trigger}
      class="identity"
      href={routeHref(`/${key}`)}
      onmouseenter={scheduleOpen}
      onmouseleave={scheduleClose}
      onfocus={scheduleOpen}
      onblur={scheduleClose}
      onclick={closeNow}
    >
      {@render body()}
    </a>
  {:else}
    <span class="identity">{@render body()}</span>
  {/if}
  {#if actions}
    <span class="identity-actions">
      <CopyButton
        text={key}
        class="id-action"
        labelClass="copy-id-label"
        label="Copy ID"
        copiedLabel="Copied"
        title="Copy Nostr public key (npub)"
        ariaLabel={`Copy Nostr ID for ${name}`}
      />
      <a
        class="id-action"
        href={socialProfileUrl(pubkey)}
        target="_blank"
        rel="noopener noreferrer"
        title="Open profile on social.iris.to"
      >
        <span>Iris Social</span>
        <Icon name="external" size={12} />
      </a>
    </span>
  {/if}
</div>

{#if open && canHover}
  <div
    class={['hover-card', { above: cardPos.above }]}
    role="dialog"
    aria-label={`${name} profile preview`}
    tabindex="-1"
    style={`left:${cardPos.left}px;top:${cardPos.top}px`}
    onmouseenter={keepOpen}
    onmouseleave={scheduleClose}
    onkeydown={(e) => {
      if (e.key === 'Escape') closeNow()
    }}
  >
    <div class="hc-head">
      <a class="hc-who" href={routeHref(`/${key}`)} onclick={closeNow}>
        {@render avatarBox(44, 16)}
        <span class="hc-name">{name}</span>
      </a>
      {#if !relation.self && relation.followsViewer}
        <span class="hc-pill">Follows you</span>
      {/if}
    </div>
    {#if profile?.about}
      <p class="hc-about">{profile.about}</p>
    {/if}
    {#if relation.followingCount !== null || relation.followersCount !== null}
      <div class="hc-stats">
        {#if relation.followingCount !== null}
          <span><strong>{relation.followingCount.toLocaleString()}</strong> follows</span>
        {/if}
        {#if relation.followersCount !== null}
          <span><strong>{relation.followersCount.toLocaleString()}</strong> known followers</span>
        {/if}
      </div>
    {/if}
    {#if hoverText}
      <div class={`hc-rel ${hoverTone}`}>
        {#if hoverAvatarItems.length > 0}
          <AvatarGroup items={hoverAvatarItems} size={20} overlap={6} max={3} ariaLabel="Known followers" class="hc-friends" />
        {/if}
        <span class="hc-rel-text">{hoverText}</span>
      </div>
    {/if}
    <div class="hc-actions">
      <a class="id-action" href={routeHref(`/${key}`)} onclick={closeNow}>View profile</a>
      <CopyButton
        text={key}
        class="id-action"
        labelClass="copy-id-label"
        label="Copy ID"
        copiedLabel="Copied"
        title="Copy Nostr public key (npub)"
        ariaLabel={`Copy Nostr ID for ${name}`}
      />
      <a
        class="id-action"
        href={socialProfileUrl(pubkey)}
        target="_blank"
        rel="noopener noreferrer"
        title="Open profile on social.iris.to"
      >
        <span>Iris Social</span>
        <Icon name="external" size={12} />
      </a>
    </div>
  </div>
{/if}

<style>
  .identity-row {
    display: inline-flex;
    align-items: center;
    gap: 10px 12px;
    flex-wrap: wrap;
    min-width: 0;
  }
  .identity-row.with-actions {
    display: flex;
  }
  .identity {
    display: inline-flex;
    align-items: center;
    gap: 9px;
    min-width: 0;
    color: inherit;
  }
  .avatar-wrap {
    position: relative;
    display: inline-grid;
    width: var(--avatar-size, 36px);
    height: var(--avatar-size, 36px);
    place-items: center;
    flex: 0 0 auto;
    line-height: 1;
    border-radius: 999px;
    background: var(--surface-raised);
  }
  .avatar-wrap :global(.identity-badge) {
    position: absolute;
    top: -2px;
    right: -3px;
    box-shadow: 0 0 0 1.5px var(--bg);
  }
  .identity-name {
    font-weight: 560;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  a.identity:hover .identity-name {
    color: var(--accent);
  }
  .identity-actions,
  .hc-actions {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }
  .identity-actions :global(.id-action),
  .hc-actions :global(.id-action) {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    border: 1px solid var(--line);
    background: var(--surface);
    color: var(--text-muted);
    border-radius: 999px;
    padding: 3px 10px;
    font-size: 12px;
    line-height: 1.4;
  }
  .identity-actions :global(.id-action:hover),
  .hc-actions :global(.id-action:hover) {
    border-color: var(--control-border);
    color: var(--text);
    background: var(--control-hover);
  }
  .identity-actions :global(.id-action[data-copy-state='copied']),
  .hc-actions :global(.id-action[data-copy-state='copied']) {
    border-color: #3b4a31;
    color: var(--positive);
  }
  .hover-card {
    --iris-surface-rgb: 22 23 26;
    position: fixed;
    z-index: 60;
    width: 316px;
    max-width: calc(100vw - 24px);
    border: 1px solid var(--control-border);
    background: var(--surface);
    border-radius: 12px;
    padding: 14px;
    box-shadow: 0 14px 36px rgb(0 0 0 / 0.55);
    display: grid;
    gap: 10px;
    color: var(--text);
  }
  .hover-card.above {
    transform: translateY(-100%);
  }
  .hc-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    min-width: 0;
  }
  .hc-who {
    display: inline-flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
    color: inherit;
  }
  .hc-who:hover .hc-name {
    color: var(--accent);
  }
  .hc-name {
    font-weight: 640;
    font-size: 15px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .hc-pill {
    flex: 0 0 auto;
    border: 1px solid var(--line);
    background: var(--surface-raised);
    color: var(--text-muted);
    border-radius: 999px;
    padding: 2px 8px;
    font-size: 11px;
    font-weight: 560;
  }
  .hc-about {
    margin: 0;
    font-size: 12px;
    line-height: 1.45;
    color: var(--text-muted);
    display: -webkit-box;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    -webkit-box-orient: vertical;
    overflow: hidden;
    overflow-wrap: anywhere;
  }
  .hc-stats {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 12px;
    font-size: 12px;
    color: var(--text-muted);
  }
  .hc-stats strong {
    color: var(--text);
    font-weight: 620;
    font-variant-numeric: tabular-nums;
  }
  .hc-rel {
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: 12px;
    line-height: 1.4;
    min-width: 0;
  }
  .hc-rel-text {
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .hc-rel.positive {
    color: var(--text-muted);
  }
  .hc-rel.accent {
    color: var(--accent);
  }
  .hc-rel.danger {
    color: var(--danger-text);
  }
  .hc-rel.muted {
    color: var(--text-muted);
  }
  .hc-friends {
    flex: 0 0 auto;
    height: 20px;
  }
  .hc-friends :global(.iris-avatar-group-item) {
    width: 20px;
    height: 20px;
  }
  .hc-friends :global(.iris-avatar-group-item a) {
    display: block;
    width: 20px;
    height: 20px;
    line-height: 0;
    border-radius: 999px;
    background: var(--surface-raised);
  }
  .hc-friends :global(.iris-minidenticon) {
    display: block;
  }
  .hc-actions {
    padding-top: 4px;
    border-top: 1px solid var(--line);
  }
</style>
