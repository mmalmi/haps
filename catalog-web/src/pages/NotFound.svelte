<script lang="ts">
  import { routeHref } from '../lib/router.svelte'
</script>

<section class="empty">
  <h1>Page not found</h1>
  <p class="muted">
    Package links look like <code>#/npub1…/package</code>, <code>#/npub1…/package/1.2.3</code>, or <code>#/nhash1…</code>.
  </p>
  <a class="primary" href={routeHref('/')}>Browse apps</a>
</section>

<style>
  .empty {
    padding: 80px 0;
    text-align: center;
  }
</style>
