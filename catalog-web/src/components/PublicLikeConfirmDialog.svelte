<script lang="ts">
  let {
    open = false,
    onCancel,
    onConfirm,
  }: {
    open: boolean
    onCancel: () => void
    onConfirm: () => void
  } = $props()

  let dialog = $state<HTMLDialogElement>()

  $effect(() => {
    const el = dialog
    if (!el) return
    if (open) {
      if (!el.open) el.showModal()
    } else if (el.open) {
      el.close()
    }
  })
</script>

{#if open}
  <!-- svelte-ignore a11y_click_events_have_key_events a11y_no_noninteractive_element_interactions -->
  <dialog
    bind:this={dialog}
    aria-label="Likes are public on Nostr"
    data-testid="public-like-confirm"
    onclick={(e) => {
      if (e.target === dialog) onCancel()
    }}
    oncancel={(e) => {
      e.preventDefault()
      onCancel()
    }}
  >
    <div class="sheet">
      <h2>Likes are public on Nostr</h2>
      <p>
        Your like is published as a signed public Nostr event visible to others. You can unlike it later, though relays may keep a copy.
      </p>
      <div class="actions">
        <button type="button" class="secondary" onclick={onCancel}>Cancel</button>
        <button type="button" class="primary" onclick={onConfirm}>Like publicly</button>
      </div>
    </div>
  </dialog>
{/if}

<style>
  dialog {
    width: min(420px, calc(100% - 32px));
    padding: 0;
    border: 1px solid var(--control-border);
    border-radius: 16px;
    background: var(--surface);
    color: var(--text);
  }
  dialog::backdrop {
    background: rgb(0 0 0 / 70%);
  }
  .sheet {
    padding: 22px 24px;
    display: grid;
    gap: 12px;
  }
  h2 {
    margin: 0;
    font-size: 19px;
    letter-spacing: -0.4px;
  }
  p {
    margin: 0;
    font-size: 14px;
    line-height: 1.5;
    color: var(--text-muted);
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 6px;
  }
</style>
