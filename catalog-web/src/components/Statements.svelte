<script lang="ts">
  import Icon from './Icon.svelte'
  import { social } from '../lib/social.svelte'
  import { describe, type Role } from '../lib/relationships'
  import { displayName } from '../lib/names.svelte'
  import { DEFAULT_STARTING_POINT_NAME } from '../lib/config'

  let { pubkey, role }: { pubkey: string; role: Role } = $props()

  $effect(() => {
    void social.loadSubjects([pubkey])
  })
  const statements = $derived(
    describe(
      social.relationship(pubkey),
      role,
      { viewer: !social.isDefaultRoot, rootName: DEFAULT_STARTING_POINT_NAME, ready: social.status === 'ready' },
      displayName,
    ),
  )
  const ICON = { positive: 'people', neutral: 'info', negative: 'block' } as const
</script>

<ul class="statements">
  {#each statements as statement (statement.text)}
    <li class={statement.tone}><Icon name={ICON[statement.tone]} size={14} />{statement.text}</li>
  {/each}
</ul>

<style>
  .statements {
    list-style: none;
    margin: 6px 0 0;
    padding: 0;
    display: grid;
    gap: 4px;
    font-size: 13px;
  }
  li {
    display: flex;
    gap: 7px;
    align-items: baseline;
    color: var(--text-muted);
    line-height: 1.45;
  }
  li :global(.icon) {
    position: relative;
    top: 2px;
  }
  .positive {
    color: var(--positive);
  }
  .negative {
    color: var(--danger-text);
  }
</style>
