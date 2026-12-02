<script module lang="ts">
  import { SvelteMap } from 'svelte/reactivity'
  import type { ParsedComment } from '../lib/comments'

  // Cache comments per thread key across navigations so Back/Forward is instant.
  const commentCache = new SvelteMap<string, Map<string, ParsedComment>>()
  const threadStatus = new SvelteMap<string, 'loading' | 'ready'>()
</script>

<script lang="ts">
  import { untrack } from 'svelte'
  import Icon from './Icon.svelte'
  import Identity from './Identity.svelte'
  import { accounts } from '../lib/accounts.svelte'
  import { catalog } from '../lib/catalog.svelte'
  import {
    appAnchor,
    buildCommentDraft,
    buildThread,
    COMMENT_KIND,
    legacyHapsCoordinate,
    MAX_COMMENT_LENGTH,
    parseComment,
  } from '../lib/comments'
  import { ZAPSTORE_RELAY } from '../lib/config'
  import { formatRelative } from '../lib/names.svelte'
  import { lookup, publishEvent, readZapstore } from '../lib/net/nostr'
  import { router } from '../lib/router.svelte'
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
  const cacheKey = $derived(`${anchor.coordinate}|${includeZapstore ? 'z' : ''}|${includeLegacyHaps ? 'h' : ''}|${releaseIds.join(',')}`)

  let draft = $state('')
  let replyTo = $state<{ id: string; pubkey: string } | null>(null)
  let replyDraft = $state('')
  let busy = $state(false)
  let error = $state('')
  let showMuted = $state(false)

  $effect(() => {
    const key = cacheKey
    const coord = anchor.coordinate
    const coordSet = coordinates
    const relSet = releaseSet
    const coords = [...coordSet]
    const relIds = [...relSet]
    const zap = includeZapstore
    if (untrack(() => threadStatus.get(key))) return
    untrack(() => threadStatus.set(key, 'loading'))
    const controller = new AbortController()
    const ingest = (events: import('nostr-tools/pure').Event[]) => {
      if (controller.signal.aborted) return
      const current = new Map(untrack(() => commentCache.get(key)) ?? [])
      let changed = false
      for (const ev of events) {
        if (current.has(ev.id)) continue
        const parsed = parseComment(ev, coordSet, relSet)
        if (parsed) {
          current.set(parsed.id, parsed)
          changed = true
        }
      }
      if (changed) commentCache.set(key, current)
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
  const authors = $derived([...new Set(allComments.map((c) => c.pubkey))])
  $effect(() => {
    if (!authors.length) return
    catalog.loadProfiles(authors)
    void social.loadSubjects(authors)
  })

  const isHidden = (author: string) => {
    void social.version
    if (author === accounts.active) return false
    const rel = social.relationship(author)
    return rel.muted || rel.overmuted
  }

  const visibleComments = $derived(showMuted ? allComments : allComments.filter((c) => !isHidden(c.pubkey)))
  const hiddenCount = $derived(allComments.length - allComments.filter((c) => !isHidden(c.pubkey)).length)
  const threads = $derived(buildThread(visibleComments))
  const ready = $derived(threadStatus.get(cacheKey) === 'ready')
  const signInHref = $derived(`/profiles?from=${encodeURIComponent(router.url.pathname + router.url.search)}`)

  function authorBadge(author: string): { tone: string; text: string } | null {
    if (author === pubkey) return { tone: 'accent', text: 'Publisher' }
    void social.version
    const rel = social.relationship(author)
    if (rel.follows) return { tone: 'positive', text: social.isDefaultRoot ? 'Default network' : 'Following' }
    if (rel.friends.length) return { tone: 'positive', text: social.isDefaultRoot ? 'Default network' : 'Followed by friend' }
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

<section class="comments" aria-labelledby="comments-heading">
  <div class="comments-head">
    <h2 id="comments-heading"><Icon name="comment" size={18} /> Comments {#if visibleComments.length}<span class="count muted">{visibleComments.length}</span>{/if}</h2>
    {#if hiddenCount > 0}
      <button class="ghost small" onclick={() => (showMuted = !showMuted)}>
        {showMuted ? 'Hide muted' : `${hiddenCount} muted hidden · Show`}
      </button>
    {/if}
  </div>

  {#if accounts.active}
    <form class="composer" onsubmit={(e) => { e.preventDefault(); void post(draft) }}>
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
        <button type="submit" class="primary small" disabled={busy || !draft.trim()}>{busy ? 'Posting…' : 'Comment'}</button>
      </div>
    </form>
  {:else}
    <div class="signin-prompt">
      <span class="muted">Sign in with Nostr to comment or reply.</span>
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
        {@const c = thread.comment}
        {@const badge = authorBadge(c.pubkey)}
        <li class="comment-card">
          <div class="comment-meta">
            <Identity pubkey={c.pubkey} size={26} />
            {#if badge}<span class={`chip ${badge.tone}`}>{badge.text}</span>{/if}
            {#if c.version}<span class="chip mono">{c.version}</span>{/if}
            <span class="muted time" title={new Date(c.createdAt * 1000).toLocaleString()}>{formatRelative(c.createdAt)}</span>
          </div>
          <p class="comment-body">{c.content}</p>
          {#if accounts.active}
            <div class="comment-actions">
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
            </div>
          {/if}

          {#if replyTo?.id === c.id}
            <form class="composer reply-box" onsubmit={(e) => { e.preventDefault(); void post(replyDraft, replyTo!) }}>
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
                <button type="button" class="ghost small" onclick={() => { replyTo = null; replyDraft = '' }}>Cancel</button>
                <button type="submit" class="primary small" disabled={busy || !replyDraft.trim()}>{busy ? 'Posting…' : 'Reply'}</button>
              </div>
            </form>
          {/if}

          {#if thread.replies.length}
            <ul class="replies">
              {#each thread.replies as reply (reply.id)}
                {@const rBadge = authorBadge(reply.pubkey)}
                <li class="reply-item">
                  <div class="comment-meta">
                    <Identity pubkey={reply.pubkey} size={22} />
                    {#if rBadge}<span class={`chip ${rBadge.tone}`}>{rBadge.text}</span>{/if}
                    <span class="muted time" title={new Date(reply.createdAt * 1000).toLocaleString()}>{formatRelative(reply.createdAt)}</span>
                  </div>
                  <p class="comment-body">{reply.content}</p>
                </li>
              {/each}
            </ul>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</section>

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
    padding: 3px 6px;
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
    gap: 8px;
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
