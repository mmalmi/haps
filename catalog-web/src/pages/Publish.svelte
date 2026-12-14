<script lang="ts">
  import { onMount } from 'svelte'
  import guide from 'virtual:publishing-guide'
  import { enhanceGuide } from '../lib/publishing'

  let root: HTMLElement
  onMount(() => enhanceGuide(root))
</script>

<svelte:head>
  <title>{guide.title} · Iris App Store</title>
  <link rel="alternate" type="text/markdown" href="/publish.md" />
  <link rel="stylesheet" href="/publish.css" />
</svelte:head>

<div class="publish-guide" bind:this={root}>
  {@html guide.content}
</div>
