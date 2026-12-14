# Iris App Store

The public web catalog for Haps packages at <https://appstore.iris.to>. Anyone can
browse and search without signing in. Every package and release has a link that
names its publisher, so two publishers can use the same package name.

A release page shows its platforms, the signed audits and warnings for that exact
release with their authors, and an install command that selects the publisher,
version and release event:

```sh
haps install npub1…/iris-chat --version 2026.12.103 --release 4c3a…6de6
```

For a browser game, **Play on Iris Games** opens the selected release using the verified manifest hash.

Visitors can connect a Nostr identity (a NIP-07 extension or a public key) to see
how audit and warning authors relate to them, such as "You follow this auditor."
Nothing is signed or published. Without a connection, the page speaks for Haps'
default starting point.

## Get Iris App Store

The home page downloads Iris App Store for Android, macOS, GNU/Linux and Windows.
It checks the official publisher from `../haps-release.json`, the signed release
named by that publisher, its file manifest and the downloaded bytes. Visitors
can choose any available edition. A device-specific download starts automatically
only when the browser supplies a matching system and 64-bit processor on click.

All editions use the official `hapstore` package. Its signed manifest must
contain exactly one installer for the selected target. The browser saves the
original installer bytes and shows progress as it verifies the file.

| Platform | Open the download |
| --- | --- |
| macOS, Apple silicon | Open the disk image and drag the app to Applications. |
| Windows, Intel or AMD 64-bit | Extract the ZIP and open `Iris App Store.exe`. |
| GNU/Linux, Arm64 or x86-64 | Extract the archive and open `iris-app-store`. |
| Android 12 or later, Arm64 | Open the APK and confirm installation with Android. |

Older downloads carry the Hapstore name.

Production packaging checks the Android app identity `to.iris.hapstore` before
publication. The current package head must retain the still-supported Android
and desktop releases. An unavailable artifact affects only its own target.

## Data and trust

All reads go through one `nostr-pubsub` runtime, which queries the relays and the
Hashtree Nostr event indexes together (`src/lib/net/nostr.ts`). Release events
are read from each package's Hashtree payload first. Relays, indexes and CDNs are
untrusted transport: `src/lib/haps/` ports Haps' own verifiers for package heads,
releases, attestations and audit evidence, and nothing is shown unless it passes.

`tests/vectors/haps-conformance.json` holds real and test-key-signed events with
their expected verdicts. `pnpm test` checks them here, and the Rust test
`tests/integration/catalog_web_vectors.rs` checks the same file with Haps itself.
Regenerate the vectors with `UPDATE_VECTORS=1 pnpm test`, then run both.

## Zapstore compatibility

The Android catalog reads existing [Zapstore software events](https://zapstore.dev/help/protocols)
from its public relay. Searches on All or Android query the catalog by search term.
Haps verifies the Nostr signature of each app (32267), release (30063) and APK
record (3063). Listings retain their signer and app ID. A release must match the
app and come from its signer or the Zapstore indexer. Only asset IDs referenced
by that release can supply a file hash. The APK and its signing certificate are
checked at installation by the Android installer.

The social graph describes the signed listing or statement author. Haps fact
snapshots targeting the exact signed asset event ID can provide warnings, reviews
and reported build matches. A hash or an APK certificate by itself establishes
no build match. Android installation opens Zapstore. Native Haps packages retain
their existing payload, release, audit and installation formats.

## Publishing guide

Edit [PUBLISHING.md](../PUBLISHING.md) to update the [publishing guide](https://appstore.iris.to/publish/). The catalog generates the static HTML, `/publish.md`, `/llms.txt` and sitemap at build time. Keep reference topics under `## Reference` as level-three headings. The catalog lazy-loads the same article on the Publish route. Direct visits get complete HTML, with JavaScript for clipboard shortcuts, Drive links and opening reference sections.

## Develop

```sh
pnpm install --frozen-lockfile
pnpm dev        # http://localhost:5178
pnpm test
pnpm build      # svelte-check, then vite build into dist/
```

## Deploy

Set `IRIS_NATIVE_RELEASE_GATE` to the approved Iris Apps `scripts/native-release-gate.mjs` and `IRIS_DRIVE_BIN` to the pinned Iris Drive CLI.
`pnpm run deploy` tests, builds, verifies the catalog and publishing guide in a fresh Drive profile, promotes the tested `appstore` tree and deploys the same `dist/` to Cloudflare Workers static
assets as `haps-catalog` on the `appstore.iris.to` custom domain. Unknown paths serve
the app, which routes shared links in the browser. `public/_headers` sets the
content security policy. The build serves the release-owned `website/public/install.sh`
at `/install.sh` and the installation guide at `/install/`. Deploy the catalog
first and verify the installer bytes before deploying the legacy redirect in `website/`.
The legacy worker reads `/install.sh` from the live catalog, so existing install
commands pick up each installer update when the catalog deploys.
