<script lang="ts">
  import Icon from './Icon.svelte'
  import { comparePlatforms, osFamily, platformName } from '../lib/haps/platforms'

  let { targets, compact = false }: { targets: string[]; compact?: boolean } = $props()
  const sorted = $derived([...new Set(targets)].sort(comparePlatforms))
  const ICON = { macOS: 'apple', Linux: 'linux', Windows: 'windows', Android: 'android', Other: 'box' } as const
</script>

<span class="platforms" class:compact>
  {#each sorted as target (target)}
    <span class="platform" title={target}>
      <Icon name={ICON[osFamily(target)]} size={13} />
      <span>{platformName(target)}</span>
    </span>
  {/each}
</span>

<style>
  .platforms {
    display: inline-flex;
    flex-wrap: wrap;
    gap: 6px 12px;
    font-size: 12px;
    color: var(--text-muted);
  }
  .platform {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    white-space: nowrap;
  }
</style>
