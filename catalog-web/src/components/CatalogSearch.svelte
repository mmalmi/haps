<script lang="ts">
  import Icon from './Icon.svelte'
  import { router } from '../lib/router.svelte'

  let searchInput: HTMLInputElement
  const query = $derived(router.url.searchParams.get('q') ?? '')

  function search(value: string) {
    const term = value.trim()
    if (term !== query) router.setParam('q', term || null)
  }

  let focusSearchOnKeyup = false

  function onKeydown(event: KeyboardEvent) {
    if (document.querySelector('dialog[open]')) return
    const target = event.target as HTMLElement | null
    const typing = target && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.isContentEditable)
    if (event.key === 'k' && (event.metaKey || event.ctrlKey)) {
      event.preventDefault()
      searchInput.focus()
      searchInput.select()
    } else if (event.key === '/' && !typing && !event.metaKey && !event.ctrlKey && !event.altKey) {
      event.preventDefault()
      focusSearchOnKeyup = true
    }
  }

  function onKeyup(event: KeyboardEvent) {
    if (focusSearchOnKeyup && event.key === '/') {
      focusSearchOnKeyup = false
      searchInput.focus()
      searchInput.select()
    }
  }
</script>

<svelte:window onkeydown={onKeydown} onkeyup={onKeyup} />

<label class="search">
  <Icon name="search" size={18} />
  <span class="visually-hidden">Search apps</span>
  <input
    bind:this={searchInput}
    type="search"
    value={query}
    oninput={(event) => search(event.currentTarget.value)}
    placeholder="Search apps"
    autocomplete="off"
    spellcheck="false"
  />
  <kbd aria-hidden="true">⌘K</kbd>
</label>

<style>
  .search {
    display: flex;
    align-items: center;
    gap: 10px;
    flex: 1;
    min-width: 0;
    max-width: 440px;
    border: 1px solid var(--control-border);
    background: var(--control-bg);
    border-radius: 12px;
    padding: 0 12px 0 14px;
    color: var(--text-muted);
  }
  .search:focus-within {
    border-color: var(--accent);
    box-shadow: 0 0 0 3px rgb(231 160 212 / 12%);
  }
  .search input {
    min-width: 0;
    border: 0;
    background: transparent;
    padding: 11px 0;
    outline: none;
  }
  input::placeholder {
    color: var(--text-muted);
    opacity: 1;
  }
  kbd {
    flex: 0 0 auto;
    font: 12px var(--mono);
    border: 1px solid var(--control-border);
    border-radius: 5px;
    padding: 2px 6px;
  }
  @media (max-width: 820px) {
    .search {
      order: 1;
      flex-basis: 100%;
      max-width: none;
    }
    .search input { font-size: 16px; }
  }
  @media (hover: none), (max-width: 640px) {
    kbd { display: none; }
  }
</style>
