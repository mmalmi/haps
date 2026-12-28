<script lang="ts">
  import { onMount } from 'svelte'

  const screenshots = [
    { file: '/iris-app-store-browse.png', title: 'Browse', alt: 'Browse shows Haps, Hashtree, and Iris Market, with Hashtree selected.' },
    { file: '/iris-app-store-installed.png', title: 'Installed', alt: 'Installed shows an update from Haps 0.1.29 to 0.1.30 and lists Hashtree as up to date.' },
  ]

  let viewport: HTMLDivElement
  let active = $state(0)
  let dragOffset = $state(0)
  let dragging = $state(false)
  let hovered = false
  let focused = false
  let reduceMotion = false
  let autoTimer: ReturnType<typeof setTimeout> | undefined
  let pointerId: number | undefined
  let startX = 0
  let startY = 0
  let lastX = 0
  let lastAt = 0
  let velocityX = 0
  let axis: 'unknown' | 'horizontal' | 'vertical' = 'unknown'

  function stopAuto() {
    clearTimeout(autoTimer)
    autoTimer = undefined
  }

  function startAuto() {
    stopAuto()
    if (hovered || focused || dragging || reduceMotion || document.hidden) return
    autoTimer = setTimeout(() => show(active + 1), 5000)
  }

  function show(index: number) {
    active = (index + screenshots.length) % screenshots.length
    startAuto()
  }

  function onPointerDown(event: PointerEvent) {
    if (pointerId !== undefined || (event.pointerType === 'mouse' && event.button !== 0)) return
    pointerId = event.pointerId
    viewport.setPointerCapture(pointerId)
    startX = lastX = event.clientX
    startY = event.clientY
    lastAt = performance.now()
    velocityX = dragOffset = 0
    axis = 'unknown'
    dragging = true
    stopAuto()
  }

  function onPointerMove(event: PointerEvent) {
    if (pointerId !== event.pointerId) return
    const dx = event.clientX - startX
    const dy = event.clientY - startY
    if (axis === 'unknown' && (Math.abs(dx) > 8 || Math.abs(dy) > 8)) {
      axis = Math.abs(dx) > Math.abs(dy) ? 'horizontal' : 'vertical'
    }
    if (axis !== 'horizontal') return
    event.preventDefault()
    dragOffset = dx
    const now = performance.now()
    if (now > lastAt) velocityX = (event.clientX - lastX) / (now - lastAt)
    lastX = event.clientX
    lastAt = now
  }

  function finishDrag(event: PointerEvent, cancelled = false) {
    if (pointerId !== event.pointerId) return
    const distance = dragOffset
    const quickSwipe = performance.now() - lastAt < 100 && Math.abs(velocityX) > 0.35 && Math.abs(distance) > 24
    const changeSlide =
      !cancelled &&
      axis === 'horizontal' &&
      (Math.abs(distance) > Math.max(24, viewport.clientWidth * 0.25) || quickSwipe)
    pointerId = undefined
    dragging = false
    dragOffset = 0
    if (viewport.hasPointerCapture(event.pointerId)) viewport.releasePointerCapture(event.pointerId)
    if (changeSlide) show(active + ((quickSwipe ? velocityX : distance) < 0 ? 1 : -1))
    else startAuto()
  }

  function onFocusOut(event: FocusEvent) {
    if (
      event.currentTarget instanceof HTMLElement &&
      event.relatedTarget instanceof Node &&
      event.currentTarget.contains(event.relatedTarget)
    )
      return
    focused = false
    startAuto()
  }

  function onKeydown(event: KeyboardEvent, index: number) {
    if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return
    event.preventDefault()
    const next = (index + (event.key === 'ArrowRight' ? 1 : -1) + screenshots.length) % screenshots.length
    show(next)
    const button = event.currentTarget as HTMLButtonElement
    button.parentElement?.querySelectorAll('button')[next]?.focus()
  }

  onMount(() => {
    const preference = window.matchMedia('(prefers-reduced-motion: reduce)')
    const updatePreference = () => {
      reduceMotion = preference.matches
      startAuto()
    }
    updatePreference()
    preference.addEventListener('change', updatePreference)
    const holdHorizontalSwipe = (event: TouchEvent) => {
      if (dragging && axis === 'horizontal' && event.cancelable) event.preventDefault()
    }
    viewport.addEventListener('touchmove', holdHorizontalSwipe, { passive: false })
    return () => {
      stopAuto()
      preference.removeEventListener('change', updatePreference)
      viewport.removeEventListener('touchmove', holdHorizontalSwipe)
    }
  })
</script>

<svelte:document onvisibilitychange={startAuto} />

<section
  class="screenshots"
  aria-label="Iris App Store screenshots"
  aria-roledescription="carousel"
  onmouseenter={() => {
    hovered = true
    stopAuto()
  }}
  onmouseleave={() => {
    hovered = false
    startAuto()
  }}
  onfocusin={() => {
    focused = true
    stopAuto()
  }}
  onfocusout={onFocusOut}
>
  <div
    class={['viewport', { dragging }]}
    id="store-screenshots"
    bind:this={viewport}
    role="group"
    aria-label="App screenshots"
    onpointerdown={onPointerDown}
    onpointermove={onPointerMove}
    onpointerup={(event) => finishDrag(event)}
    onpointercancel={(event) => finishDrag(event, true)}
    onlostpointercapture={(event) => finishDrag(event, true)}
  >
    <div class={['slides', { dragging }]} style:transform={`translateX(calc(${-active * 100}% + ${dragOffset}px))`}>
      {#each screenshots as shot, index (shot.file)}
        <div
          class="slide"
          role="group"
          aria-roledescription="slide"
          aria-label={`${index + 1} of ${screenshots.length}: ${shot.title}`}
          aria-hidden={active !== index}
        >
          <img
            src={shot.file}
            alt={shot.alt}
            width="960"
            height="638"
            loading={index === 0 ? 'eager' : 'lazy'}
            draggable="false"
          />
        </div>
      {/each}
    </div>
  </div>
  <div class="choices" role="group" aria-label="Choose screenshot">
    {#each screenshots as shot, index (shot.file)}
      <button
        type="button"
        aria-pressed={active === index}
        aria-controls="store-screenshots"
        onclick={() => show(index)}
        onkeydown={(event) => onKeydown(event, index)}
      >
        {shot.title}
      </button>
    {/each}
  </div>
</section>

<style>
  .screenshots {
    min-width: 0;
    position: relative;
    isolation: isolate;
    padding-inline: 5%;
  }
  .screenshots::before {
    content: '';
    position: absolute;
    z-index: -1;
    inset: -18% -30px -8% -18%;
    background:
      radial-gradient(ellipse at 75% 32%, #8865ed66, transparent 56%),
      radial-gradient(ellipse at 30% 54%, #ff70b855, transparent 62%);
    mask-image: radial-gradient(ellipse, black 44%, transparent 71%);
  }
  .viewport {
    overflow: hidden;
    border-radius: 10px;
    box-shadow: 0 14px 28px rgb(0 0 0 / 28%);
    touch-action: pan-y pinch-zoom;
    user-select: none;
    cursor: grab;
  }
  .viewport.dragging {
    cursor: grabbing;
  }
  .slides {
    display: flex;
    transition: transform 400ms ease-in-out;
  }
  .slides.dragging {
    transition: none;
  }
  .slide {
    flex: 0 0 100%;
    min-width: 0;
  }
  .slide img {
    display: block;
    width: 100%;
    height: auto;
  }
  .choices {
    display: flex;
    width: fit-content;
    margin: 16px auto 0;
    border-radius: 10px;
    padding: 3px;
    background: var(--surface);
  }
  button {
    padding: 7px 14px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    font-size: 13px;
    cursor: pointer;
  }
  button:hover,
  button[aria-pressed='true'] {
    color: var(--text);
  }
  button[aria-pressed='true'] {
    background: var(--control-hover);
  }
  @media (max-width: 700px) {
    .screenshots { padding-inline: 0; }
    .screenshots::before { display: none; }
  }
  @media (prefers-reduced-motion: reduce) {
    .slides {
      transition: none;
    }
  }
</style>
