<script lang="ts">
  import { onDestroy } from 'svelte'
  import Avatar from '@iris/svelte-ui/Avatar.svelte'
  import CopyButton from '@iris/svelte-ui/CopyButton.svelte'
  import SocialDistanceBadge from '@iris/svelte-ui/SocialDistanceBadge.svelte'
  import Icon from './Icon.svelte'
  import { catalog } from '../lib/catalog.svelte'
  import { DEFAULT_STARTING_POINT_NAME } from '../lib/config'
  import { imgproxy } from '../lib/imgproxy.svelte'
  import { displayName, npub, socialProfileUrl } from '../lib/names.svelte'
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
  const distance = $derived(relation.self ? 0 : relation.follows ? 1 : relation.friends.length ? 2 : null)
  const badgeSize = $derived(Math.max(12, Math.min(20, Math.round(size * 0.48))))

  const badgeTitle = $derived.by(() => {
    const viewer = !social.isDefaultRoot
    if (relation.muted) return viewer ? 'Muted' : `Muted by ${DEFAULT_STARTING_POINT_NAME}`
    if (relation.self) return viewer ? 'You' : `${DEFAULT_STARTING_POINT_NAME} (default starting point)`
    if (relation.follows) return viewer ? 'Following' : `Followed by ${DEFAULT_STARTING_POINT_NAME}`
    if (relation.overmuted) return 'More mutes than follows in network'
    if (relation.friends.length) {
      const n = relation.friends.length
      return viewer
        ? `Followed by ${n} ${n === 1 ? 'person' : 'people'} you follow`
        : `Followed by ${n} in ${DEFAULT_STARTING_POINT_NAME}'s network`
    }
    return ''
  })

  const hoverRelation = $derived.by(() => {
    const viewer = !social.isDefaultRoot
    if (relation.muted) return { tone: 'danger', text: viewer ? 'You mute this account' : `Muted by ${DEFAULT_STARTING_POINT_NAME}` }
    if (relation.self) return { tone: 'accent', text: viewer ? 'Your profile' : `Default starting point (${DEFAULT_STARTING_POINT_NAME})` }
    if (relation.follows) return { tone: 'positive', text: viewer ? 'You follow this account' : `Followed by ${DEFAULT_STARTING_POINT_NAME}` }
    if (relation.overmuted) return { tone: 'danger', text: 'More mutes than follows in network' }
    if (relation.friends.length) {
      const sample = relation.friends.slice(0, 2).map(displayName)
      const rest = relation.friends.length - sample.length
      const who = rest > 0 ? `${sample.join(', ')} +${rest}` : sample.join(' and ')
      return { tone: 'positive', text: `Followed by ${who}` }
    }
    if (social.status !== 'ready') return null
    return {
      tone: 'muted',
      text: viewer ? 'Not followed by anyone you follow' : `Not in ${DEFAULT_STARTING_POINT_NAME}'s network`,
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
  })

  $effect(() => {
    if (!open) return
    void social.loadSubjects([pubkey])
    if (relation.friends.length) {
      void catalog.loadProfiles(relation.friends.slice(0, 3))
    }
  })

  function positionCard() {
    if (!trigger || typeof window === 'undefined') return
    const rect = trigger.getBoundingClientRect()
    const cardWidth = 300
    const pad = 12
    const left = Math.max(pad, Math.min(rect.left, window.innerWidth - cardWidth - pad))
    const spaceBelow = window.innerHeight - rect.bottom
    const above = spaceBelow < 210 && rect.top > spaceBelow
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
        followedByFriends={relation.friends.length}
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

<div class="identity-row" class:with-actions={actions}>
  {#if link}
    <a
      bind:this={trigger}
      class="identity"
      href={`/${key}`}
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
    class="hover-card"
    class:above={cardPos.above}
    role="dialog"
    aria-label={`${name} profile preview`}
    tabindex="-1"
    style={`left:${cardPos.left}px;top:${cardPos.top}px`}
    onmouseenter={keepOpen}
    onmouseleave={scheduleClose}
    onkeydown={(e) => { if (e.key === 'Escape') closeNow() }}
  >
    <div class="hc-head">
      <a class="hc-who" href={`/${key}`} onclick={closeNow}>
        {@render avatarBox(44, 16)}
        <span class="hc-name">{name}</span>
      </a>
    </div>
    {#if profile?.about}
      <p class="hc-about">{profile.about}</p>
    {/if}
    {#if hoverRelation}
      <p class={`hc-rel ${hoverRelation.tone}`}>
        {#if relation.friends.length > 0 && !relation.follows && !relation.self && !relation.muted}
          <span class="hc-friends">
            {#each relation.friends.slice(0, 3) as friend (friend)}
              <Avatar pubkey={friend} profile={catalog.profiles.get(friend) ?? null} size={18} imgProxy={imgproxy.settings} />
            {/each}
          </span>
        {/if}
        <span>{hoverRelation.text}</span>
      </p>
    {/if}
    <div class="hc-actions">
      <a class="id-action" href={`/${key}`} onclick={closeNow}>View apps</a>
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
    position: fixed;
    z-index: 60;
    width: 300px;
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
  .hc-rel {
    margin: 0;
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: 12px;
    line-height: 1.4;
  }
  .hc-rel.positive {
    color: var(--positive);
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
    display: inline-flex;
    align-items: center;
    flex: 0 0 auto;
  }
  .hc-friends :global(.iris-avatar + .iris-avatar) {
    margin-left: -5px;
    box-shadow: 0 0 0 1.5px var(--surface);
  }
  .hc-actions {
    padding-top: 4px;
    border-top: 1px solid var(--line);
  }
</style>
