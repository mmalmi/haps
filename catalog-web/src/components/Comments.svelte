<script module lang="ts">
  import { SvelteMap } from 'svelte/reactivity'
  import type { ParsedComment, ParsedCommentLike, ParsedDeletion } from '../lib/comments'

  // Cache comments, likes, and deletions per thread key across navigations so Back/Forward is instant.
  const commentCache = new SvelteMap<string, Map<string, ParsedComment>>()
  const likeCache = new SvelteMap<string, Map<string, ParsedCommentLike>>()
  const deletionCache = new SvelteMap<string, Map<string, ParsedDeletion>>()
  const threadStatus = new SvelteMap<string, 'loading' | 'ready'>()
</script>

<script lang="ts">
  import { untrack } from 'svelte'
  import Icon from './Icon.svelte'
  import Identity from './Identity.svelte'
  import PublicLikeConfirmDialog from './PublicLikeConfirmDialog.svelte'
  import { accounts } from '../lib/accounts.svelte'
  import { catalog } from '../lib/catalog.svelte'
  import { acknowledgePublicLike, needsPublicLikeConfirm } from '../lib/likes.svelte'
  import {
    appAnchor,
    buildCommentDraft,
    buildCommentLikeDraft,
    buildDeletionTombstones,
    buildThread,
    buildUnlikeDraft,
    COMMENT_KIND,
    commentProximityRank,
    DELETION_KIND,
    filterVisibleComments,
    legacyHapsCoordinate,
    MAX_COMMENT_LENGTH,
    MAX_RAW_COMMENTS,
    MAX_RAW_DELETIONS,
    MAX_RAW_REACTIONS,
    parseComment,
    parseCommentLike,
    parseDeletion,
    REACTION_KIND,
    summarizeCommentLikes,
    type CommentLikeSummary,
    type CommentSort,
  } from '../lib/comments'
  import { ZAPSTORE_RELAY } from '../lib/config'
  import { formatRelative } from '../lib/names.svelte'
  import { lookup, publishEvent, readZapstore } from '../lib/net/nostr'
  import { routeHref, router } from '../lib/router.svelte'
  import { social } from '../lib/social.svelte'

  let {
    pubkey,
    appId,
    version = '',
    includeZapstore = false,
    includeLegacyHaps = false,
    releaseIds = [],
  }: {
    pubkey: string
    appId: string
    version?: string
    includeZapstore?: boolean
    includeLegacyHaps?: boolean
    releaseIds?: string[]
  } = $props()

  const anchor = $derived(appAnchor(pubkey, appId))
  const coordinates = $derived.by(() => {
    const set = new Set<string>([anchor.coordinate])
    if (includeLegacyHaps) set.add(legacyHapsCoordinate(pubkey, appId))
    return set
  })
  const releaseSet = $derived(new Set(releaseIds))
  const cacheKey = $derived(
    `${anchor.coordinate}|${includeZapstore ? 'z' : ''}|${includeLegacyHaps ? 'h' : ''}|${releaseIds.join(',')}`,
  )

  let sort = $state<CommentSort>('top')
  let draft = $state('')
  let replyTo = $state<{ id: string; pubkey: string } | null>(null)
  let replyDraft = $state('')
  let busy = $state(false)
  let likingIds = $state.raw<Set<string>>(new Set())
  let pendingConfirmLike = $state<ParsedComment | null>(null)
  let error = $state('')
  const ownReactionTime = new Map<string, number>()

  function ingestCommentEvents(
    key: string,
    events: import('nostr-tools/pure').Event[],
    coordSet: ReadonlySet<string>,
    relSet: ReadonlySet<string>,
  ) {
    const current = new Map(untrack(() => commentCache.get(key)) ?? [])
    let changed = false
    for (const ev of events) {
      if (current.has(ev.id) || current.size >= MAX_RAW_COMMENTS) continue
      const parsed = parseComment(ev, coordSet, relSet)
      if (parsed) {
        current.set(parsed.id, parsed)
        changed = true
      }
    }
    if (changed) commentCache.set(key, current)
  }

  function ingestReactionOrDeletion(
    key: string,
    events: import('nostr-tools/pure').Event[],
    knownIds?: ReadonlySet<string>,
  ) {
    const currentLikes = new Map(untrack(() => likeCache.get(key)) ?? [])
    const currentDels = new Map(untrack(() => deletionCache.get(key)) ?? [])
    let likesChanged = false
    let delsChanged = false
    for (const ev of events) {
      if (ev.kind === REACTION_KIND) {
        if (currentLikes.has(ev.id) || currentLikes.size >= MAX_RAW_REACTIONS) continue
        const parsed = parseCommentLike(ev, knownIds)
        if (parsed) {
          if (accounts.active && parsed.pubkey === accounts.active) {
            const reactKey = `${parsed.pubkey}:${parsed.targetId}`
            ownReactionTime.set(reactKey, Math.max(ownReactionTime.get(reactKey) ?? 0, parsed.createdAt))
          }
          currentLikes.set(parsed.id, parsed)
          likesChanged = true
        }
      } else if (ev.kind === DELETION_KIND) {
        if (currentDels.has(ev.id) || currentDels.size >= MAX_RAW_DELETIONS) continue
        const parsed = parseDeletion(ev)
        if (parsed) {
          currentDels.set(parsed.id, parsed)
          delsChanged = true
        }
      }
    }
    if (likesChanged) likeCache.set(key, currentLikes)
    if (delsChanged) deletionCache.set(key, currentDels)
  }

  $effect(() => {
    const key = cacheKey
    const coord = anchor.coordinate
    const coordSet = coordinates
    const relSet = releaseSet
    const coords = [...coordSet]
    const relIds = [...relSet]
    const zap = includeZapstore
    social.warm()
    if (untrack(() => threadStatus.get(key))) return
    untrack(() => threadStatus.set(key, 'loading'))
    const controller = new AbortController()
    const ingest = (events: import('nostr-tools/pure').Event[]) => {
      if (controller.signal.aborted) return
      ingestCommentEvents(key, events, coordSet, relSet)
    }

    const filters = [
      { kinds: [COMMENT_KIND], '#A': coords, limit: 200 },
      ...(relIds.length ? [{ kinds: [COMMENT_KIND], '#E': relIds, limit: 200 }] : []),
    ]
    const tasks: Promise<unknown>[] = [
      lookup(filters, {
        timeoutMs: 6000,
        signal: controller.signal,
        settle: { sources: 3, graceMs: 400 },
        onEvent: (ev) => ingest([ev]),
      }),
    ]
    if (zap) {
      tasks.push(
        readZapstore({ kinds: [COMMENT_KIND], '#A': [coord], limit: 200 }, controller.signal)
          .then(ingest)
          .catch(() => {
            // Public relays may still have comments if Zapstore relay is slow.
          }),
      )
    }
    void Promise.all(tasks).finally(() => {
      if (!controller.signal.aborted) threadStatus.set(key, 'ready')
    })
    return () => {
      controller.abort()
      untrack(() => {
        if (threadStatus.get(key) === 'loading') threadStatus.delete(key)
      })
    }
  })

  const allComments = $derived([...(commentCache.get(cacheKey)?.values() ?? [])])
  const allLikes = $derived([...(likeCache.get(cacheKey)?.values() ?? [])])
  const allDeletions = $derived([...(deletionCache.get(cacheKey)?.values() ?? [])])
  const tombstones = $derived(buildDeletionTombstones(allDeletions))

  // Load social-graph relationships for every raw comment author and liker so we can strictly filter by graph.
  const graphSubjectKey = $derived.by(() => {
    const set = new Set<string>([pubkey])
    for (const c of allComments) set.add(c.pubkey)
    for (const l of allLikes) set.add(l.pubkey)
    return [...set].sort().join(',')
  })
  $effect(() => {
    if (!graphSubjectKey) return
    void social.loadSubjects(graphSubjectKey.split(','))
  })

  // Strictly show comments from non-muted, non-overmuted accounts within the active social graph
  // (always allowing the signed-in viewer and the app's own publisher unless directly muted).
  const visibleComments = $derived.by(() => {
    void social.version
    return filterVisibleComments(allComments, tombstones, (author) =>
      social.isAuthorVisible(author, author === pubkey),
    )
  })

  // Load display profiles ONLY for visible, in-graph comment authors (never for filtered spam).
  const visibleAuthorKey = $derived([...new Set(visibleComments.map((c) => c.pubkey))].sort().join(','))
  $effect(() => {
    if (!visibleAuthorKey) return
    catalog.loadProfiles(visibleAuthorKey.split(','))
  })

  // Fetch NIP-25 likes (kind 7) and comment deletions (kind 5) for visible comments only.
  const visibleCommentIdKey = $derived(
    visibleComments
      .map((c) => c.id)
      .sort()
      .slice(0, 120)
      .join(','),
  )
  $effect(() => {
    const key = cacheKey
    const idKey = visibleCommentIdKey
    if (!idKey) return
    const ids = idKey.split(',')
    const idSet = new Set(ids)
    const controller = new AbortController()
    const timer = setTimeout(() => {
      if (controller.signal.aborted) return
      void lookup([{ kinds: [REACTION_KIND, DELETION_KIND], '#e': ids, limit: 400 }], {
        timeoutMs: 6000,
        signal: controller.signal,
        settle: { sources: 3, graceMs: 400 },
        onEvent: (ev) => {
          if (!controller.signal.aborted) ingestReactionOrDeletion(key, [ev], idSet)
        },
      })
    }, 80)
    return () => {
      clearTimeout(timer)
      controller.abort()
    }
  })

  // Fetch NIP-09 deletions (kind 5) referencing active reaction events so unlikes persist across reloads.
  const activeReactionIdKey = $derived.by(() => {
    void social.version
    const visibleSet = new Set(visibleCommentIdKey ? visibleCommentIdKey.split(',') : [])
    const ids: string[] = []
    for (const like of allLikes) {
      if (!visibleSet.has(like.targetId)) continue
      if (!social.isAuthorVisible(like.pubkey, false)) continue
      ids.push(like.id)
    }
    return ids.sort().slice(0, 120).join(',')
  })
  $effect(() => {
    const key = cacheKey
    const idKey = activeReactionIdKey
    if (!idKey) return
    const ids = idKey.split(',')
    const controller = new AbortController()
    const timer = setTimeout(() => {
      if (controller.signal.aborted) return
      void lookup([{ kinds: [DELETION_KIND], '#e': ids, limit: 200 }], {
        timeoutMs: 5000,
        signal: controller.signal,
        settle: { sources: 3, graceMs: 350 },
        onEvent: (ev) => {
          if (!controller.signal.aborted) ingestReactionOrDeletion(key, [ev])
        },
      })
    }, 160)
    return () => {
      clearTimeout(timer)
      controller.abort()
    }
  })

  // Strictly count likes ONLY from non-muted, non-overmuted accounts within the active social graph (or self).
  const likeMap = $derived.by((): Map<string, CommentLikeSummary> => {
    void social.version
    const visibleSet = new Set(visibleCommentIdKey ? visibleCommentIdKey.split(',') : [])
    const scopedLikes = allLikes.filter((like) => visibleSet.has(like.targetId))
    return summarizeCommentLikes(
      scopedLikes,
      tombstones,
      (pk) => social.isAuthorVisible(pk, false),
      accounts.active,
    )
  })

  const viewerHasLikedAnyComment = $derived.by(() => {
    for (const info of likeMap.values()) {
      if (info.likedByViewer) return true
    }
    return false
  })
  $effect(() => {
    if (viewerHasLikedAnyComment && accounts.active) {
      acknowledgePublicLike(accounts.active)
    }
  })

  const threads = $derived.by(() => {
    void social.version
    return buildThread(visibleComments, {
      order: sort,
      likes: likeMap,
      proximityFor: (pk) => commentProximityRank(social.relationship(pk), pk === pubkey),
    })
  })

  const graphPending = $derived.by(() => {
    void social.version
    if (social.status === 'idle' || social.status === 'loading') return true
    if (social.status !== 'ready') return false
    return allComments.some((c) => !social.hasRelationship(c.pubkey))
  })

  const ready = $derived(threadStatus.get(cacheKey) === 'ready' && !graphPending)
  const signInHref = $derived(routeHref(`/profiles?from=${encodeURIComponent(router.currentRoute)}`))

  function authorBadge(author: string): { tone: string; text: string } | null {
    if (author === pubkey) return { tone: 'accent', text: 'Publisher' }
    return null
  }

  async function post(text: string, parent?: { id: string; pubkey: string }) {
    if (busy || !text.trim()) return
    error = ''
    busy = true
    try {
      const event = await accounts.signEvent(buildCommentDraft(anchor, text, parent, parent ? '' : version))
      await publishEvent(event, includeZapstore ? [ZAPSTORE_RELAY] : [])
      const parsed = parseComment(event, coordinates, releaseSet)
      if (parsed) {
        const next = new Map(commentCache.get(cacheKey) ?? [])
        next.set(parsed.id, parsed)
        commentCache.set(cacheKey, next)
      }
      if (parent) {
        replyDraft = ''
        replyTo = null
      } else {
        draft = ''
      }
    } catch (e) {
      error = e instanceof Error ? e.message : 'Could not publish comment.'
    } finally {
      busy = false
    }
  }

  async function toggleLike(comment: ParsedComment) {
    const viewer = accounts.active
    if (!viewer || likingIds.has(comment.id)) return
    error = ''
    const nextBusy = new Set(likingIds)
    nextBusy.add(comment.id)
    likingIds = nextBusy
    const key = cacheKey
    const reactKey = `${viewer}:${comment.id}`

    try {
      const summary = likeMap.get(comment.id)
      if (summary?.likedByViewer && summary.viewerReactions.length > 0) {
        const nowSec = Math.max(Math.floor(Date.now() / 1000), ownReactionTime.get(reactKey) ?? 0)
        const event = await accounts.signEvent(buildUnlikeDraft(summary.viewerReactions, nowSec))
        await publishEvent(event)
        ownReactionTime.set(reactKey, event.created_at)
        ingestReactionOrDeletion(key, [event])
      } else {
        const nowSec = Math.max(Math.floor(Date.now() / 1000), (ownReactionTime.get(reactKey) ?? 0) + 1)
        const event = await accounts.signEvent(
          buildCommentLikeDraft({ id: comment.id, pubkey: comment.pubkey }, nowSec),
        )
        await publishEvent(event)
        ownReactionTime.set(reactKey, event.created_at)
        acknowledgePublicLike(viewer)
        ingestReactionOrDeletion(key, [event])
      }
    } catch (e) {
      error = e instanceof Error ? e.message : 'Could not update like.'
    } finally {
      const cleaned = new Set(likingIds)
      cleaned.delete(comment.id)
      likingIds = cleaned
    }
  }

  function onCommentLikeClick(comment: ParsedComment, liked: boolean) {
    if (!accounts.active || likingIds.has(comment.id)) return
    if (!liked && needsPublicLikeConfirm(accounts.active, viewerHasLikedAnyComment)) {
      pendingConfirmLike = comment
      return
    }
    void toggleLike(comment)
  }

  function confirmCommentLike() {
    const target = pendingConfirmLike
    pendingConfirmLike = null
    acknowledgePublicLike(accounts.active)
    if (target) void toggleLike(target)
  }

  function handleKey(event: KeyboardEvent, text: string, parent?: { id: string; pubkey: string }) {
    if (event.key === 'Enter' && (event.metaKey || event.ctrlKey)) {
      event.preventDefault()
      void post(text, parent)
    } else if (event.key === 'Escape' && parent) {
      replyTo = null
      replyDraft = ''
    }
  }
</script>

{#snippet likeControl(comment: ParsedComment)}
  {const info = $derived(likeMap.get(comment.id))}
  {const count = $derived(info?.count ?? 0)}
  {const liked = $derived(Boolean(info?.likedByViewer))}
  {const isLiking = $derived(likingIds.has(comment.id))}
  {#if accounts.active}
    <button
      type="button"
      class={['ghost tiny like-btn', { liked }]}
      aria-pressed={liked}
      aria-label={liked
        ? `Unlike comment${count ? ` (${count})` : ''}`
        : `Like comment${count ? ` (${count})` : ''}`}
      title={liked ? 'Remove public like' : 'Public Nostr like'}
      disabled={isLiking}
      data-testid={`comment-like-${comment.id}`}
      onclick={() => onCommentLikeClick(comment, liked)}
    >
      <Icon name={liked ? 'heart' : 'heartOutline'} size={13} />
      {#if count > 0}<span class="like-count">{count}</span>{/if}
    </button>
  {:else}
    <a
      class="ghost tiny like-btn"
      href={signInHref}
      aria-label={`Sign in to like comment${count ? ` (${count})` : ''}`}
      title="Sign in to publish a public Nostr like"
      data-testid={`comment-like-${comment.id}`}
    >
      <Icon name="heartOutline" size={13} />
      {#if count > 0}<span class="like-count">{count}</span>{/if}
    </a>
  {/if}
{/snippet}

<section class="comments" aria-labelledby="comments-heading" data-testid="comments-section">
  <div class="comments-head">
    <h2 id="comments-heading">
      <Icon name="comment" size={18} />
      Comments
      {#if visibleComments.length}
        <span class="count muted" data-testid="comments-count">{visibleComments.length}</span>
      {/if}
    </h2>
    {#if threads.length > 1}
      <div class="sort-tabs" role="group" aria-label="Sort comments">
        <button
          type="button"
          class={['sort-btn', { active: sort === 'top' }]}
          aria-pressed={sort === 'top'}
          onclick={() => (sort = 'top')}
        >
          Top
        </button>
        <button
          type="button"
          class={['sort-btn', { active: sort === 'new' }]}
          aria-pressed={sort === 'new'}
          onclick={() => (sort = 'new')}
        >
          Newest
        </button>
      </div>
    {/if}
  </div>

  {#if accounts.active}
    <form
      class="composer"
      onsubmit={(e) => {
        e.preventDefault()
        void post(draft)
      }}
    >
      <label class="visually-hidden" for="comment-input">Write a comment</label>
      <textarea
        id="comment-input"
        rows={3}
        maxlength={MAX_COMMENT_LENGTH}
        bind:value={draft}
        placeholder="Write a comment…"
        onkeydown={(e) => handleKey(e, draft)}
      ></textarea>
      <div class="composer-bar">
        <span class="muted hint">Signed with Nostr (NIP-22)</span>
        <button type="submit" class="primary small" disabled={busy || !draft.trim()}>
          {busy ? 'Posting…' : 'Comment'}
        </button>
      </div>
    </form>
  {:else}
    <div class="signin-prompt">
      <span class="muted">Sign in with Nostr to comment, reply, or like.</span>
      <a class="secondary small" href={signInHref}><Icon name="person" size={14} />Sign in</a>
    </div>
  {/if}

  {#if error}<p class="error" role="alert">{error}</p>{/if}

  {#if !ready && !threads.length}
    <p class="muted small">Loading comments…</p>
  {:else if !threads.length}
    <p class="muted small">No comments yet.</p>
  {:else}
    <ul class="thread-list">
      {#each threads as thread (thread.comment.id)}
        {const c = $derived(thread.comment)}
        {const badge = $derived(authorBadge(c.pubkey))}
        <li class="comment-card" data-comment-id={c.id}>
          <div class="comment-meta">
            <Identity pubkey={c.pubkey} size={26} />
            {#if badge}<span class={`chip ${badge.tone}`}>{badge.text}</span>{/if}
            {#if c.version}<span class="chip mono">{c.version}</span>{/if}
            <span class="muted time" title={new Date(c.createdAt * 1000).toLocaleString()}>
              {formatRelative(c.createdAt)}
            </span>
          </div>
          <p class="comment-body">{c.content}</p>
          <div class="comment-actions">
            {@render likeControl(c)}
            {#if accounts.active}
              <button
                type="button"
                class="ghost tiny"
                onclick={() => {
                  replyTo = replyTo?.id === c.id ? null : { id: c.id, pubkey: c.pubkey }
                  replyDraft = ''
                }}
              >
                <Icon name="reply" size={13} />Reply
              </button>
            {/if}
          </div>

          {#if replyTo?.id === c.id}
            <form
              class="composer reply-box"
              onsubmit={(e) => {
                e.preventDefault()
                void post(replyDraft, replyTo!)
              }}
            >
              <label class="visually-hidden" for={`reply-${c.id}`}>Write a reply</label>
              <textarea
                id={`reply-${c.id}`}
                rows={2}
                maxlength={MAX_COMMENT_LENGTH}
                bind:value={replyDraft}
                placeholder="Write a reply…"
                onkeydown={(e) => handleKey(e, replyDraft, replyTo!)}
              ></textarea>
              <div class="composer-bar">
                <button
                  type="button"
                  class="ghost small"
                  onclick={() => {
                    replyTo = null
                    replyDraft = ''
                  }}
                >
                  Cancel
                </button>
                <button type="submit" class="primary small" disabled={busy || !replyDraft.trim()}>
                  {busy ? 'Posting…' : 'Reply'}
                </button>
              </div>
            </form>
          {/if}

          {#if thread.replies.length}
            <ul class="replies">
              {#each thread.replies as reply (reply.id)}
                {const rBadge = $derived(authorBadge(reply.pubkey))}
                <li class="reply-item" data-comment-id={reply.id}>
                  <div class="comment-meta">
                    <Identity pubkey={reply.pubkey} size={22} />
                    {#if rBadge}<span class={`chip ${rBadge.tone}`}>{rBadge.text}</span>{/if}
                    <span class="muted time" title={new Date(reply.createdAt * 1000).toLocaleString()}>
                      {formatRelative(reply.createdAt)}
                    </span>
                  </div>
                  <p class="comment-body">{reply.content}</p>
                  <div class="comment-actions">
                    {@render likeControl(reply)}
                  </div>
                </li>
              {/each}
            </ul>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</section>

<PublicLikeConfirmDialog
  open={pendingConfirmLike !== null}
  onCancel={() => (pendingConfirmLike = null)}
  onConfirm={confirmCommentLike}
/>

<style>
  .comments {
    display: grid;
    gap: 14px;
  }
  .comments-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
  }
  h2 {
    margin: 0;
    font-size: 20px;
    letter-spacing: -0.4px;
    display: inline-flex;
    align-items: center;
    gap: 8px;
  }
  .count {
    font-size: 14px;
    font-weight: 500;
    font-variant-numeric: tabular-nums;
  }
  .sort-tabs {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 2px;
    border-radius: 999px;
    border: 1px solid var(--line);
    background: var(--surface);
  }
  .sort-btn {
    border: 0;
    border-radius: 999px;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: 12px;
    font-weight: 580;
    padding: 4px 10px;
    cursor: pointer;
  }
  .sort-btn:hover {
    color: var(--text);
  }
  .sort-btn.active {
    background: var(--surface-raised, var(--control-bg));
    color: var(--text);
  }
  .signin-prompt {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
    border: 1px solid var(--line);
    background: var(--surface);
    border-radius: 10px;
    padding: 12px 14px;
    font-size: 14px;
  }
  .composer {
    display: grid;
    gap: 8px;
  }
  textarea {
    width: 100%;
    resize: vertical;
    border: 1px solid var(--control-border);
    background: var(--control-bg);
    color: var(--text);
    border-radius: 10px;
    padding: 10px 12px;
    font: inherit;
    font-size: 14px;
    line-height: 1.5;
  }
  textarea:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
  .composer-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
  }
  .hint {
    font-size: 12px;
  }
  .small {
    font-size: 13px;
    padding: 6px 12px;
  }
  .tiny {
    font-size: 12px;
    padding: 3px 8px;
  }
  .error {
    color: var(--danger-text);
    font-size: 13px;
    margin: 0;
  }
  .thread-list,
  .replies {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 12px;
  }
  .comment-card {
    border: 1px solid var(--line);
    background: var(--surface);
    border-radius: 12px;
    padding: 14px 16px;
    display: grid;
    gap: 8px;
  }
  .comment-meta {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    font-size: 13px;
  }
  .time {
    font-size: 12px;
    margin-left: auto;
  }
  .comment-body {
    margin: 0;
    font-size: 14px;
    line-height: 1.55;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .comment-actions {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-left: -8px;
  }
  .like-btn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    text-decoration: none;
  }
  .like-btn.liked {
    color: var(--danger-text, #e11d48);
  }
  .like-count {
    font-variant-numeric: tabular-nums;
  }
  .reply-box {
    margin-top: 4px;
  }
  .replies {
    margin-top: 4px;
    padding-left: 16px;
    border-left: 2px solid var(--line);
    gap: 10px;
  }
  .reply-item {
    display: grid;
    gap: 5px;
  }
</style>
