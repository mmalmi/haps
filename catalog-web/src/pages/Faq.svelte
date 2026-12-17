<script lang="ts">
  import SocialDistanceBadge from '@iris/svelte-ui/SocialDistanceBadge.svelte'
  import Icon from '../components/Icon.svelte'
  import { HAPS_PUBLISH_URL, INSTALL_PATH } from '../lib/config'
  import { routeHref } from '../lib/router.svelte'
</script>

<svelte:head>
  <title>FAQ · Iris App Store</title>
</svelte:head>

<nav class="crumbs" aria-label="Breadcrumb">
  <a href={routeHref('/')}>Apps</a><span>/</span>
  <span aria-current="page">FAQ</span>
</nav>

<article class="faq">
  <header>
    <h1>How Haps works</h1>
    <p class="lead">
      Get desktop and Android apps straight from their makers—no app store lock-in, with safety checks from people you trust.
    </p>
    <div class="cta-row">
      <a class="primary" href={INSTALL_PATH}><Icon name="download" size={15} />Install Haps</a>
      <a class="secondary" href={HAPS_PUBLISH_URL}>Publish an app</a>
    </div>
  </header>

  <section class="highlights" aria-label="Highlights">
    <div class="hi-card">
      <span class="hi-icon"><Icon name="box" size={18} /></span>
      <h2>Direct from makers</h2>
      <p>No app store approval queue, middleman cut, or sudden takedowns.</p>
    </div>
    <div class="hi-card">
      <span class="hi-icon"><Icon name="shield" size={18} /></span>
      <h2>Checked by people you trust</h2>
      <p>Safety reviews come from your own network instead of a gatekeeper.</p>
    </div>
    <div class="hi-card">
      <span class="hi-icon"><Icon name="download" size={18} /></span>
      <h2>Install or download</h2>
      <p>Use <code>haps install</code> for auto-updates, or download verified files right here.</p>
    </div>
  </section>

  <section class="qa">
    <h2><Icon name="people" size={18} /> What do the profile checkmarks mean?</h2>
    <p class="sub">Hover any publisher or commenter to see who in your network follows them.</p>
    <div class="badge-grid">
      <div class="badge-row">
        <SocialDistanceBadge distance={1} size={18} />
        <div>
          <strong>Blue check</strong>
          <span>Someone you follow directly (or your own account).</span>
        </div>
      </div>
      <div class="badge-row">
        <SocialDistanceBadge distance={2} followedByFriends={12} size={18} />
        <div>
          <strong>Gold check</strong>
          <span>Widely followed across your network (10+ people you follow).</span>
        </div>
      </div>
      <div class="badge-row">
        <SocialDistanceBadge distance={2} followedByFriends={2} size={18} />
        <div>
          <strong>Grey check</strong>
          <span>Followed by people you follow.</span>
        </div>
      </div>
      <div class="badge-row">
        <span class="badge-pair">
          <SocialDistanceBadge overmuted={true} size={18} />
          <SocialDistanceBadge muted={true} size={18} />
        </span>
        <div>
          <strong>Orange / Red</strong>
          <span>Flagged by mutes in your network, or muted directly by you.</span>
        </div>
      </div>
    </div>
  </section>

  <section class="qa">
    <h2><Icon name="download" size={18} /> How do I install or download apps?</h2>
    <ul class="bullets">
      <li><strong>Desktop apps (recommended)</strong> — Run the <code>haps install</code> command shown on any app or release page for verified installs, desktop shortcuts, updates, and rollbacks.</li>
      <li><strong>Direct desktop files</strong> — Every app and release page also offers a browser download (single binary or <code>.tar</code> archive), verified by SHA-256 before saving.</li>
      <li><strong>Android APKs</strong> — Tap <strong>Download APK</strong> on any Android app page, with exact SHA-256 and signing certificate hashes listed below.</li>
    </ul>
  </section>

  <section class="qa">
    <h2><Icon name="shield" size={18} /> How do trust and safety checks work?</h2>
    <ul class="bullets">
      <li><strong>Every file is hash-checked</strong> — Publishers sign releases with Nostr keys; files are fetched by SHA-256 so nothing can be swapped in transit.</li>
      <li><strong>No blind installs</strong> — By default, <code>haps install</code> requires at least one signed audit from your network, or offers to review and build from source locally.</li>
      <li><strong>No name squatting</strong> — Package names belong to each publisher, so two makers can ship an app with the same name without colliding.</li>
      <li><strong>Sign in for your own view</strong> — Sign in with Nostr to filter badges, rankings, and muted accounts using your own follow and mute lists.</li>
    </ul>
  </section>

  <section class="qa">
    <h2><Icon name="key" size={18} /> Publisher vs. listing signer</h2>
    <div class="compare">
      <div class="compare-card">
        <p class="section-label">Haps publisher</p>
        <ul class="bullets compact">
          <li>Signs the package head, every release, and every file hash directly.</li>
          <li>Their Nostr key <strong>is</strong> the package authority.</li>
        </ul>
      </div>
      <div class="compare-card">
        <p class="section-label">Android listing signer</p>
        <ul class="bullets compact">
          <li>Either the developer directly or a catalog indexer mirroring upstream releases.</li>
          <li>Android verifies app updates by the <strong>APK signing certificate</strong>.</li>
        </ul>
      </div>
    </div>
  </section>

  <section class="qa">
    <h2><Icon name="comment" size={18} /> Comments &amp; privacy</h2>
    <ul class="bullets">
      <li><strong>Open Nostr comments &amp; likes</strong> — Threaded NIP-22 comments and NIP-25 app &amp; comment likes sync across compatible Nostr catalogs, boosting popular apps and top comments.</li>
      <li><strong>Social-graph filtering</strong> — Only comments and likes from non-overmuted accounts within your active social graph are shown, counted, and factored into ranking.</li>
      <li><strong>Private browsing</strong> — Browsing and searching are completely anonymous; signing in never publishes anything unless you post a comment or publish a public like.</li>
      <li><strong>Image proxy</strong> — External icons, avatars, and screenshots load through an image proxy by default, configurable in <a href={routeHref('/settings')}>Settings</a>.</li>
    </ul>
  </section>
</article>

<style>
  .crumbs {
    display: flex;
    gap: 6px;
    font-size: 13px;
    color: var(--text-muted);
    padding: 8px 0 20px;
  }
  .crumbs a:hover {
    color: var(--accent);
  }
  .crumbs [aria-current] {
    color: var(--text);
  }
  .faq {
    max-width: 820px;
    padding-bottom: 32px;
  }
  h1 {
    margin: 0 0 12px;
    font-size: clamp(28px, 4.5vw, 42px);
    letter-spacing: -1.3px;
    line-height: 1.08;
  }
  .lead {
    color: var(--text-muted);
    font-size: 16px;
    max-width: 60ch;
    margin: 0 0 18px;
  }
  .cta-row {
    display: flex;
    gap: 10px;
    flex-wrap: wrap;
    margin-bottom: 24px;
  }
  .highlights {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 12px;
    padding-bottom: 24px;
  }
  .hi-card {
    border: 1px solid var(--line);
    background: var(--surface);
    border-radius: 12px;
    padding: 16px 18px;
    display: grid;
    align-content: start;
    gap: 8px;
  }
  .hi-icon {
    width: 34px;
    height: 34px;
    border-radius: 9px;
    background: color-mix(in srgb, var(--accent) 16%, transparent);
    color: var(--accent);
    display: inline-grid;
    place-items: center;
  }
  .hi-card h2 {
    margin: 2px 0 0;
    font-size: 15px;
    letter-spacing: -0.2px;
  }
  .hi-card p {
    margin: 0;
    font-size: 13px;
    line-height: 1.5;
    color: var(--text-muted);
  }
  .qa {
    padding: 22px 0;
    border-top: 1px solid var(--line);
    display: grid;
    gap: 12px;
  }
  .qa h2 {
    margin: 0;
    font-size: 18px;
    letter-spacing: -0.3px;
    display: inline-flex;
    align-items: center;
    gap: 9px;
  }
  .qa h2 :global(.icon) {
    color: var(--accent);
  }
  .sub {
    margin: -4px 0 2px;
    font-size: 13px;
    color: var(--text-muted);
  }
  .bullets {
    margin: 0;
    padding-left: 18px;
    display: grid;
    gap: 9px;
    font-size: 14px;
    line-height: 1.55;
    color: var(--text-muted);
  }
  .bullets.compact {
    font-size: 13px;
    gap: 7px;
  }
  .bullets li::marker {
    color: var(--accent);
  }
  .bullets strong {
    color: var(--text);
    font-weight: 560;
  }
  .bullets a {
    color: var(--accent);
  }
  .bullets a:hover {
    text-decoration: underline;
  }
  .badge-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 10px;
  }
  .badge-row {
    display: flex;
    align-items: flex-start;
    gap: 12px;
    border: 1px solid var(--line);
    background: var(--surface);
    border-radius: 10px;
    padding: 12px 14px;
  }
  .badge-row > :global(.iris-social-distance-badge),
  .badge-pair {
    margin-top: 2px;
  }
  .badge-pair {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    flex: 0 0 auto;
  }
  .badge-row div {
    display: grid;
    gap: 2px;
    font-size: 13px;
    line-height: 1.45;
  }
  .badge-row strong {
    color: var(--text);
    font-weight: 580;
  }
  .badge-row span {
    color: var(--text-muted);
  }
  .compare {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 12px;
  }
  .compare-card {
    border: 1px solid var(--line);
    background: var(--surface);
    border-radius: 12px;
    padding: 16px 18px;
    display: grid;
    align-content: start;
    gap: 8px;
  }
  .compare-card .section-label {
    margin: 0;
  }
  @media (max-width: 720px) {
    .highlights,
    .badge-grid,
    .compare {
      grid-template-columns: 1fr;
    }
  }
</style>
