<script lang="ts">
  import ProxyImg from '@iris/svelte-ui/ProxyImg.svelte'
  import MarkdownNodes from './MarkdownNodes.svelte'
  import { imgproxy } from '../lib/imgproxy.svelte'
  import type { MarkdownNode } from '../lib/markdown'
  import { displayName } from '../lib/names.svelte'

  let { nodes }: { nodes: MarkdownNode[] } = $props()
</script>

{#each nodes as node, i (i)}
  {#if node.type === 'text'}
    {node.text}
  {:else if node.type === 'code'}
    {#if node.block}<pre><code>{node.text}</code></pre>{:else}<code>{node.text}</code>{/if}
  {:else if node.type === 'break'}
    <br />
  {:else if node.type === 'rule'}
    <hr />
  {:else if node.type === 'element'}
    <svelte:element this={node.tag} start={node.start}>
      <MarkdownNodes nodes={node.children} />
    </svelte:element>
  {:else if node.type === 'link'}
    <a
      href={node.link.href}
      title={node.title}
      target={node.link.external ? '_blank' : undefined}
      rel={node.link.external ? 'noopener noreferrer' : undefined}
    >
      {#if node.mention && node.link.pubkey}
        @{displayName(node.link.pubkey)}
      {:else}
        <MarkdownNodes nodes={node.children} />
      {/if}
    </a>
  {:else if node.type === 'image'}
    <span class="md-image" title={node.title}>
      <ProxyImg
        src={node.src}
        alt={node.alt}
        title={node.title ?? null}
        width={820}
        imgProxy={imgproxy.settings}
        loadOriginalIfProxyFails={false}
        hideBroken={true}
        loadTimeoutMs={6000}
        class="md-img"
      />
    </span>
  {/if}
{/each}
