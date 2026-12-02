<script lang="ts">
  import Icon from '../components/Icon.svelte'
  import { INSTALL_PATH } from '../lib/config'
</script>

<svelte:head>
  <title>FAQ · Haps apps</title>
</svelte:head>

<nav class="crumbs" aria-label="Breadcrumb">
  <a href="/">Apps</a><span>/</span>
  <span aria-current="page">FAQ</span>
</nav>

<article class="faq">
  <header>
    <h1>How Haps works</h1>
    <p class="lead">
      Get desktop and Android apps straight from the people who make them—no central app store deciding what you can install, and safety checks from people you trust.
    </p>
    <div class="cta-row">
      <a class="primary" href={INSTALL_PATH}><Icon name="download" size={15} />Install Haps</a>
      <a class="secondary" href="https://github.com/mmalmi/haps/blob/master/PUBLISHING.md" target="_blank" rel="noopener noreferrer">
        Publish an app <Icon name="external" size={14} />
      </a>
    </div>
  </header>

  <section>
    <h2>What is Haps?</h2>
    <p>
      Haps lets you find and install macOS, Linux, and Windows apps straight from their makers, without an app store approval queue or middleman.
      Under the hood, publishers sign releases with Nostr keys and every file is verified by hash on Hashtree before it installs.
    </p>
  </section>

  <section>
    <h2>How do trust and audits work?</h2>
    <p>
      Package names belong to their publishers: two publishers can both ship an app called <code>iris-chat</code>, and every link names the publisher key.
      By default, Haps requires at least one signed audit from your social graph (or offers to review and build from source locally) before installing a published binary.
      Sign in with your Nostr key to see how publishers and auditors connect to your own follow and mute lists.
    </p>
  </section>

  <section>
    <h2>What is the difference between a publisher and a listing signer?</h2>
    <p>
      A <strong>Haps publisher</strong> signs the package head, every release event, and the file manifest directly with their own key—that key is the package authority.
    </p>
    <p>
      An Android listing from <strong>Zapstore</strong> shows a <strong>listing signer</strong>: the Nostr key that signed the kind <code>32267</code> app listing on Zapstore’s relay.
      For developer-claimed apps, that is the developer’s key; for un-claimed apps mirrored from GitHub or F-Droid, it is the Zapstore indexer.
      Either way, Android verifies app updates by the APK signing certificate, and Haps audits can still target the exact signed APK event ID.
    </p>
  </section>

  <section>
    <h2>How do comments work?</h2>
    <p>
      Comments use standard Nostr <strong>NIP-22</strong> (kind <code>1111</code>) events anchored to the app’s <code>32267</code> coordinate—the exact same format used by Zapstore.
      Comments posted here sync with Zapstore and other compatible Nostr clients, and accounts you mute in your social graph are hidden automatically.
    </p>
  </section>

  <section>
    <h2>Does this site ever sign anything automatically?</h2>
    <p>
      No. Browsing and searching work completely anonymously. Signing in only reads your public follow and mute lists unless you explicitly post a comment.
    </p>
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
    max-width: 720px;
    padding-bottom: 24px;
  }
  h1 {
    margin: 0 0 12px;
    font-size: clamp(28px, 4.5vw, 40px);
    letter-spacing: -1.2px;
    line-height: 1.1;
  }
  .lead {
    color: var(--text-muted);
    font-size: 16px;
    margin: 0 0 18px;
  }
  .cta-row {
    display: flex;
    gap: 10px;
    flex-wrap: wrap;
    margin-bottom: 12px;
  }
  section {
    padding: 20px 0;
    border-top: 1px solid var(--line);
  }
  h2 {
    margin: 0 0 8px;
    font-size: 18px;
    letter-spacing: -0.3px;
  }
  p {
    margin: 0 0 10px;
    font-size: 14px;
    color: var(--text-muted);
  }
  p:last-child {
    margin-bottom: 0;
  }
  strong {
    color: var(--text);
  }
</style>
