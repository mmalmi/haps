<script lang="ts">
  import Icon from './Icon.svelte'
  import { comparePlatforms, osFamily, platformName, PLATFORM_ICON } from '../lib/haps/platforms'

  let { targets, compact = false }: { targets: string[]; compact?: boolean } = $props()
  const sorted = $derived([...new Set(targets)].sort(comparePlatforms))
</script>

<span class={['platforms', { compact }]}>
  {#each sorted as target (target)}
    <span class="platform" title={target}>
      <Icon name={PLATFORM_ICON[osFamily(target)]} size={13} />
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
  /* Let targets wrap alongside the version on each app listing. */
  .compact { display: contents; }
  .compact .platform {
    gap: 4px;
    white-space: normal;
    overflow-wrap: anywhere;
  }
</style>
