<script lang="ts">
  const screenshots = [
    { file: '/iris-app-store-browse.png', title: 'Browse', alt: 'Iris App Store showing apps from the public catalog.' },
    { file: '/iris-app-store-installed.png', title: 'Installed', alt: 'Iris App Store showing a sample installed app with an update available.' },
  ]
  let viewport: HTMLDivElement
  let active = $state(0)

  function show(index: number) {
    viewport.scrollTo({ left: index * viewport.clientWidth })
  }

  function updateActive() {
    if (viewport.clientWidth) {
      active = Math.max(0, Math.min(screenshots.length - 1, Math.round(viewport.scrollLeft / viewport.clientWidth)))
    }
  }
</script>

<section class="screenshots" aria-label="Iris App Store screenshots" aria-roledescription="carousel">
  <div class="viewport" id="store-screenshots" bind:this={viewport} onscroll={updateActive}>
    {#each screenshots as shot, index}
      <img src={shot.file} alt={shot.alt} aria-hidden={active !== index} width="1050" height="678"
        loading={index === 0 ? 'eager' : 'lazy'} draggable="false" />
    {/each}
  </div>
  <div class="choices" role="group" aria-label="Choose screenshot">
    {#each screenshots as shot, index}
      <button type="button" aria-pressed={active === index} aria-controls="store-screenshots"
        onclick={() => show(index)}>{shot.title}</button>
    {/each}
  </div>
</section>

<style>
  .screenshots { min-width: 0; }
  .viewport {
    display: flex;
    overflow-x: auto;
    scroll-snap-type: x mandatory;
    scrollbar-width: none;
  }
  .viewport img { display: block; flex: 0 0 100%; width: 100%; height: auto; scroll-snap-align: start; }
  .choices { display: flex; justify-content: center; gap: 4px; margin-top: 10px; }
  button {
    padding: 6px 12px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: 0.875rem;
    cursor: pointer;
  }
  button:hover, button[aria-pressed='true'] { color: var(--text); }
  button[aria-pressed='true'] { background: var(--surface); }
</style>
