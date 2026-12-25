# Publish with Haps

Haps signs software with your Nostr key. Your public key and package name identify your app. You can build and test locally without an account or a public upload.

## Set up the tools

Use Git and the current [Haps CLI](https://appstore.iris.to/install/). On macOS or Linux with glibc, this installs `haps`, `htree` and `git-remote-htree` if needed.

```sh
curl -fsSL https://appstore.iris.to/install.sh | sh
export PATH="$HOME/.local/bin:$PATH"
```

Choose **one** of the following two paths in your project folder. Keep source, credentials and `haps.toml` outside the `stage` folder. Use 1–100 lowercase letters, digits, hyphens or underscores for the package name.

## Native apps

Build your app first. Copy the executable and required runtime files into `stage`. For a command called `my-app` on this computer, replace the example path before running these commands.

```sh
mkdir -p stage/bin
cp path/to/my-app stage/bin/my-app
haps init --name my-app --command bin/my-app --payload stage
```

Review the generated `haps.toml`. Check the version and description. Run `haps target` to confirm the platform. See [platform details](#platforms-and-manifests) for Windows, macOS bundles and cross-compilation.

## Browser games

[Set up the tools](#set-up-the-tools) first. Use the tested `stage` folder from [Iris Games](https://games.iris.to/create). Include only `game.json`, plus `game.wasm` and declared assets for `wasm-v1`. All files must be non-executable.

Save this as `haps.toml` beside `stage`. Replace the name and description. Omit native commands, app bundles, desktop entries and dependencies.

```toml
name = "my-game"
version = "0.1.0"
target = "iris-game-v1"
description = "Catch five stars in a row."
```

## Sign and test locally

For a **new project**, use the same key for Haps and Iris Git. `htree user` creates a key on first use. Git stores only the publisher’s public key in this checkout. Back up the private key separately.

```sh
git init
owner=$(htree user | awk 'NR==1 {print $1}')
git config haps.publisher "$owner"
```

For **existing releases**, keep the original publisher and catalog. Check `git config --get haps.publisher` or see [signing keys](#signing-keys). Run just the command for your package. Packing signs a local catalog without uploading.

```sh
# Native app
haps pack haps.toml --payload stage --out catalog
```

```sh
# Browser game
haps pack haps.toml --target iris-game-v1 --payload stage --out catalog
```

Test native apps in an isolated environment. Before publishing, commit your changes and run a pre-release self-audit so consumers' Haps audits pass too:

```sh
haps audit check --payload stage --audit-agent codex
```

Fix any blocked or incomplete findings before publishing. Check the [audit requirements](#release-audits) for build recipes, lockfiles and reproducibility. For a game's first release, open `catalog` in Iris Games with **Open game folder**. Keep the publisher (`npub`) and package name to form the [game page URL](#browser-game-links) (`https://games.iris.to/<npub>/<name>`).

## Publish and verify

Only publish with the owner's approval. Choose a unique hosting name for the catalog and reuse it for updates. This command uploads the files and publicly announces the signed releases.

```sh
haps publish catalog --name my-packages
```

For **Iris Games**, check `haps publish --help` first. If it lists `--verify-cdn`, use this command **instead of** the basic command above when publishing to Iris storage, especially with a new hosting key. Keep the same catalog name and signer.

```sh
haps publish catalog --name my-packages --verify-cdn https://cdn.iris.to
```

- Haps wraps uploaded catalogs in Hashtree CHK encryption and compresses compressible encrypted leaves with raw DEFLATE (suite `03`) by default when `htree` supports `--compress`, so Blossom servers that reject plaintext blocks (`415 Data not encrypted`) accept every upload and compressible artifacts shrink automatically. The public catalog link carries the decryption key; game files and signed releases stay the same. Pass `--no-compress` for uncompressed CHK (suite `01`) or `--unencrypted` for plaintext blocks.
- `--verify-cdn` fetches every reachable catalog block from that origin, checks HTTP 200 and SHA-256, and decrypts CHK blocks. A failure stops Haps package announcements. The hosting name may already have been published by Hashtree. Fix the missing data and retry. A second write server can accept only part of a catalog, so a successful combined upload does not prove any single mirror has all the files.
- If the flags are missing, use a build that supports them or verify the upload independently. Check the intended mirror for every block, including directory nodes, release, manifest and assets. For Iris, a block URL is `https://cdn.iris.to/<sha256>.bin`. Report unresolved upload errors and withhold the link. Always playtest the public version.

- **Native app** — Check `haps info PACKAGE_KEY/my-app` from a separate profile. Replace `PACKAGE_KEY` with the publisher’s public key. Share `haps install PACKAGE_KEY/my-app` after verification.
- **Browser game** — Open the [game page](#browser-game-links) (`https://games.iris.to/<npub>/<name>`) in a fresh browser profile. Confirm the published version, **press Play** and verify that a real input changes gameplay. A relay acknowledgement or visible listing alone cannot prove the game loads. Only then give the user the game page first and describe the input and result. If you cannot verify play, report the blocker and withhold the release link. A pinned build cannot replace this check. Offer a ZIP only on request.
- **Updates** — Keep the same publisher, package name and catalog. Increment the version, rebuild, test and repeat the pack and publish steps.

## Reference

### Platforms and manifests

On Windows, use `New-Item -ItemType Directory -Force stage/bin` and
`Copy-Item path/to/my-app.exe stage/bin/my-app.exe`, and set the command path in the manifest to
`bin/my-app.exe`. Include required DLLs and resources in the
locations your app expects. Haps does not resolve system dependencies yet.

For a macOS app, stage the whole bundle as `stage/MyApp.app` and use
`app = "MyApp.app"` in the manifest instead of `[commands]`. The current package format supports
regular files and directories; bundles requiring symlinks are not supported.
Preserve the app's platform signing when preparing it.

You can also write the manifest by hand:

```toml
name = "my-app"
version = "0.1.0"
target = "aarch64-apple-darwin"
description = "What your app does"

[commands]
my-app = "bin/my-app"
```

Use the target printed by `haps target`, or the platform you built for when
cross-compiling. Package names use lowercase letters, numbers, hyphens, or
underscores. Versions use SemVer. Unknown manifest fields are rejected.

`init` never overwrites an existing manifest, creates a signing identity, uploads
files, or prompts for input. It checks that the executable (or bundle metadata)
exists. The target defaults to this machine; override it with `--target`.
Use `--version`, `--description`, and `--out` to set metadata and the output path,
and add `--json` for machine-readable output. Review the description before packing.

Linux GUI packages can also add launcher metadata:

```toml
[desktop]
name = "My App"
command = "my-app"
icon = "share/icons/my-app.png"
```

The command names a key in `[commands]`; the icon is a packaged PNG or SVG.
Windows GUI packages use the same `[desktop]` fields with a packaged `.ico`
icon and a declared `.exe` command. They get a per-user Start menu shortcut.
Optionally add `uri_schemes = ["my-app"]` to handle `my-app://` links; Haps passes
one URI argument directly to the executable. Schemes must be lowercase ASCII
letters, digits or hyphens, beginning with a letter; common system schemes are
reserved. URI registration currently supports Windows only.

Haps updates and removes only its own shortcuts and handlers, scoped to the
publisher and Haps home. Existing handlers (including a previous installer’s)
are preserved and block registration; remove or migrate those explicitly first.
Windows desktop declarations are carried in a signed `haps/windows-desktop-v1`
event tag, so older Haps versions can still read a mixed-platform catalog. New
clients validate the declaration before using it; older clients install commands
without registering Windows desktop integration.
A failed install restores the previous integration. No administrator privileges
or package-provided installation scripts are used.

Declared commands run directly, with no shell or install hooks.

### Signing keys

For a standalone Haps identity, check `haps identity show` and use `haps identity init` only if you need a new identity. A discovery-only identity cannot sign. The catalog signer can differ from the hosting identity.

Each checkout can optionally configure its own local publishing key and default
managed catalog in `.git/config` (untracked by Git, so different owners and
forks keep their own publisher without modifying `haps.toml`; never store a
secret key in Git config):

```sh
git config haps.publisher npub1...
git config haps.catalog my-catalog
```

When `haps.publisher` is set in `.git/config`, `haps pack` and
`haps add --payload` enforce that public key instead of auto-generating a new
identity or signing with a different key. Without `--key-file` /
`HAPS_KEY_FILE`, Haps checks `<HAPS_HOME>/identity.key` first and then
`~/.hashtree/keys` (`HTREE_CONFIG_DIR/keys`) for the matching secret key;
`haps publish`, `haps catalog publish`, and `haps import-release` use the same
lookup against the existing catalog signer or `haps-release.json` publisher.
When `haps.catalog` is set in `.git/config`, `haps add --payload` and
`haps catalog publish` default to that catalog when none is passed on the
command line. If `haps.publisher` is not set and multiple local signing keys
exist across `<HAPS_HOME>/identity.key` and `~/.hashtree/keys` (without an
explicit `--key-file` or initialized `--home`/`HAPS_HOME`), an interactive
terminal prompts you to pick one and saves it to `.git/config`; non-interactive
runs fail fast listing the available public keys and the `git config` command.

To publish an already prepared catalog with an external signing key, use
`haps catalog publish NAME --key-file PATH` (or `HAPS_KEY_FILE`, also accepted
by `pack`, `add`, `publish`, `import-release`, and `index build`). The key file
may be a single raw secret key (`identity.key`) or a multi-key `~/.hashtree/keys`
file; the selected key must match the catalog signer. This preserves the
prepared releases and does not create or change the local publishing identity.
Keep the same Haps home, uploader, storage, and file-server configuration to
reuse upload checkpoints.

### Release audits

Try the staged app's basic functionality inside a VM or container before sharing.
After publishing, test discovery and installation from a separate Haps profile as
shown below. A successful install alone does not prove the app works.

From 0.1.13, installation requires an explicit audit of the exact release by default (`--allow-unaudited` bypasses it for one operation; interactive CLI installs and Iris App Store also allow skipping an unaudited check after an explicit warning when no active warnings or mutes apply). Another reader needs an audit from their social graph; your publisher self-audit does not count as an independent audit for other users, **but you should still self-audit before every release** so consumer audits and sandboxed builds succeed:

```sh
haps audit check --payload stage --audit-agent codex
```

`haps audit check` clones the committed `HEAD` cleanly, runs the same source and recipe review consumers run, builds inside Haps's sandbox, and compares the rebuilt output against `--payload` (add `--require-match` in CI to fail on binary mismatch). Provide pinned source and a matching `[build]` section in the same `haps.toml` to support automatic binary reproduction (legacy `haps-build.toml` is also accepted). Source installation audits and builds the pinned source without requiring a publisher-binary match. See the
[audit workflow](README.md#release-audits) for source review,
rebuild comparison, and approvals with unverified reproducibility stated. Before
sharing, follow [Preparing a package for audit](README.md#preparing-a-package-for-audit)
for dependency locks, verified downloads, prerequisites, and review coverage.

To publish a fork after a failed audit, use the optional
[repair workflow](README.md#repairing-a-failed-audit): preserve the findings with
`haps audit repair prepare`, then either run `haps audit repair fix` (with optional
`--push-htree`, `--open-pr`, `--install`, and `--publish`) or fix and commit manually
and run `haps audit repair build` for a fresh review and locally signed build.
`haps audit repair publish` shares only that selected repair and its audit.
Stop and publish a warning instead if the audit flags a package as malicious or beyond repair.

### Managed event catalogs

For routine publishing, Haps can maintain the output directory and selected
Nostr event index itself:

```sh
haps add haps.toml --payload stage
haps catalog show
haps catalog publish
```

The default catalog is `default`; use `--catalog NAME` on `add` for another
collection and `haps catalog publish NAME` to share it. A local publishing
identity is created on the first staged `add` if none is configured. Keep that
identity for subsequent releases. An identity configured with `identity use`
contains only a public key and cannot sign releases.

Adding a staged release does not upload or install it. Publishing uploads its
content, signs package heads that reference exact releases and immutable
Hashtree roots, and publishes an ordinary `hashtree-nostr` event index. Its root
uses the existing Hashtree kind-30064 announcement format, so other Nostr index
readers can query it without Haps-specific metadata. `haps install
publisher/package` can then resolve the package directly through Nostr relays or
Hashtree event indexes, without resolving a mutable directory catalog.

To include an existing publisher's package, use `haps add publisher/package`
without `--payload`. Its original signed events are preserved. Repeat the
command to refresh the selected records. `haps catalog remove publisher/package`
removes the selection from the next catalog publication; it does not revoke the
publisher's release or uninstall anything.
Empty collections are not published.

The directory-based workflow below remains supported. `haps publish` also
produces direct package heads using the uploaded directory's immutable hash.
Existing readers can still use its named directory catalog.

### Publication and discovery

The hosting identity can differ from the package publisher. Haps discovers the
location from signed announcements and pins it to the original publisher;
readers find your package automatically. Keep both
signing keys private.

`haps publish` also announces the catalog on your configured Nostr relays using
the Haps publisher's key. It must match the catalog signer; use `--key-file` when
you packed with a separate key. The hosting identity remains independent.
Announcements that do not receive a relay acknowledgement stay queued locally;
retry them with `haps sync`. A publication exits unsuccessfully until its own
required announcements receive positive relay acknowledgements. Older unrelated
outbox entries remain queued and are reported separately. `haps sync` retries
the whole queue and exits unsuccessfully if anything remains unacknowledged.

Package announcements include up to 64 recent release references, preserving the
latest release and latest stable release for each platform. The signed catalog
and event index retain the complete history. Haps 0.1.27 can resolve older
versions outside that announcement window with `--version`; earlier readers can
install them from the immutable catalog URL.

Managed catalogs and `import-release --publish` keep private upload checkpoints
outside the published directory. With a compatible `htree`, later publications
reuse unchanged source-file addresses and upload only changes since the last
successfully uploaded root. An unchanged retry preserves signed release and head
events. Failed uploads never advance that checkpoint. Changing the catalog,
helper path or bytes, storage directory, or file-server configuration starts a
separate scope. Restoring the same helper at the same path preserves the
checkpoint even when its modification time changes. The first publication after
upgrading from metadata-based checkpoints addresses the complete catalog once.
An execute-only helper can publish without checkpoints.

Haps probes optional helper capabilities: directory addressing caches require the
new Unix `htree add --cache` option; retained-root delta upload is available from
`htree` 0.2.152. Older bundled or installed helpers remain supported, with a clear
notice when these speedups are unavailable. The addressing cache trusts stable
Unix file identity/change metadata and immutable local content-addressed storage;
upload checkpoints trust retention on the same previously successful file-server
configuration. These caches do not perform a full payload-integrity or remote
retention audit on every publication.

Readers can find your package by name or publisher:

```sh
haps search my-app
haps info PACKAGE_KEY/my-app
haps install PACKAGE_KEY/my-app
# Optional local shortcut:
haps alias add maker PACKAGE_KEY
```

Readers choose their own trust policy. If they want to follow your publishing
key, they can create a Haps signing identity once and follow it:

```sh
haps identity init # skip if already configured
haps follow PACKAGE_KEY
haps install PACKAGE_KEY/my-app
haps run my-app
```

Alternatively, readers can require release attestations from keys they already
trust. See [release attestations](README.md#social-discovery-and-release-attestations).
Adding a source or alias alone does not authorize installing its packages.

You can also share the immutable Hashtree hash of the uploaded directory catalog:
`haps install nhash1…` (or `htree://nhash1…`). A catalog containing several
packages needs `--select PACKAGE_KEY/my-app`. This pins the catalog contents;
normal signatures, audit requirements, and release warnings still apply. Share
the package directory hash, not the Nostr event-index root or a bare payload hash.

Share `haps install PACKAGE_KEY/my-app`. Discovery uses preset indexes and
signed announcements, with results ranked by the reader's social graph. No
manual catalog setup is required. A relay or index may not have every package;
failed publication acknowledgements can be retried with `haps sync`.

### Browser game links

Build the game page URL from the signing publisher’s npub and the package
name in `haps.toml`. The catalog host and display title can differ. The page
supports link previews and follows updates.

```text
https://games.iris.to/<npub>/<name>
```

Verify the game from that page on every release. If verification fails,
fix the cause and repeat the test in a fresh profile before sharing the release link.

- **“This game couldn’t be found” or an old version.** Check that the signed package head (kind 32267, `d` = package name, `t` = `iris-game`) points to the intended release and is readable on the Iris Games directory relays. A single relay accepting a release event (kind 30078) does not establish this. Check [publication and discovery](#publication-and-discovery) for queued announcements.
- **The listing loads but Play fails.** Check the player error and public availability of the signed release, manifest, WASM and assets. A local catalog or cached copy can mask missing files.

**Sharing an exact build.** Share a `#/nhash` link when requested or when an exact build matters, such as for debugging or reproducing a result. Label it as a pinned build. It bypasses publisher discovery and stays on that build across updates. Never use it as a fallback or as proof of publication.

If the user requests direct launch, test the following URL separately before sharing it.

```text
https://games.iris.to/<npub>/<name>/play
```

### Updates and other platforms

Keep the same signing key, catalog directory, and Hashtree name. The local catalog
retains previous releases; replacing it with a fresh directory would lose that
history. A publisher/name/version/target coordinate cannot be republished. Use a
new version even for a small binary fix. Readers run `haps update my-app` and can
use `haps rollback my-app` to return to their previous installed version.

Build and test each platform separately. Use a separate manifest with the same
name and version and the correct `target`, then pack it into the same catalog.
Haps selects the reader's platform. Pre-release versions require an explicit
`--version` when installing.

For source-based installation, provide an inspected build recipe and a pinned
Git commit instead. [The source build guide](README.md#build-from-a-git-repository)
covers HTTPS and Hashtree Git URLs.

### Legacy catalogs

Haps 0.1.24 reads both legacy Hashtree keys and the versioned keys used by
Hashtree 0.3. New packages and catalogs use versioned CHK references. Readers
through Haps 0.1.23 need a legacy catalog to install their upgrade. Publish
that transition package with the previous verified Haps publisher, or upgrade
the CLI using its prebuilt installer or Cargo. When checking a previously
signed Haps payload, 0.1.24 reproduces the original CHK encoding so an
unchanged legacy release keeps its exact manifest ID.

### Files included in a package

Packing respects `.gitignore` and `.ignore` files inside the payload, including
nested rules and negation. It skips Git metadata, OS junk, root build/dependency
caches, and local `.env` files. Rules outside the payload and global Git ignores
do not affect the package. Runtime dependencies nested inside an app remain
included unless its own ignore rules exclude them. All symlinks and special
files are currently rejected.

Keep the manifest, catalog output, signing keys, and source working tree outside
the staged payload. Source recipes copy only declared build outputs into a fresh
payload before packing.

Installed versions live in Haps's per-user data directory. Haps verifies files
before activation and keeps prior versions for rollback. On Windows it uses the
user's Local AppData directory; on macOS app bundles stay in their versioned slot
and open through Launch Services. Haps does not add commands to PATH or copy apps
into system application directories. Use `haps run`, `haps path`, and `haps list`
to run and inspect installations.

### Existing release flows: build once, publish through Haps

From Haps 0.1.37, new packages pack payloads as native public (unencrypted) Hashtree blocks (`blobs/aa/bb/rest`), while catalog uploads wrap the outer directory in CHK encryption with raw DEFLATE leaf compression by default (`--no-compress` writes suite `01` uncompressed CHK; `--unencrypted` writes plaintext blocks). Optional `haps/release-meta-v1` tags on `kind 30078` release events carry display/calendar tags (`vYYYY.M.D.N`), channel, release notes, timestamp, and single-file OS installer asset CIDs (`installer_assets` in `haps-release.json`, or `--asset` / `--release-tag` / `--notes-file` / `--channel` on `haps add` and `haps pack`).

Iris Git and `htree release publish` still share the legacy release directory (`releases/<repo>/<tag>/release.json`, `notes.md`, and `assets/`) during transition for older app binaries and release pages. New publishers only need Haps (`haps add` / `haps pack` / `haps catalog publish`, or `haps import-release` with `installer_assets`). `haps.release.v1` events and `haps.files.v1` manifests remain the authoritative package format for installation.

The repository's `haps-release.json` maps those existing assets to package
names, targets, commands and app/desktop metadata. It pins the publishing key,
source repository and catalog name. Each selected `release.json` asset needs
its exact size and SHA-256. Asset paths are relative to that release directory;
`{tag}` in mappings substitutes only the explicitly requested tag.

```sh
# Requires Haps with the import-release subcommand, Python 3.9+, and htree for upload.
# HAPS_KEY_FILE may select an existing secret-key file; otherwise Haps uses
# its existing identity.key. Never generate a new identity during a release.
haps import-release stage --config haps-release.json --tag v1.2.3 --check
# Publish and cold-verify the pinned source before making binary assets public:
haps import-release stage --config haps-release.json --tag v1.2.3 --publish-source
# After the project's existing release gates and canonical publication:
haps import-release stage --config haps-release.json --tag v1.2.3 --publish
```

`--check` validates the signer, stable tag, checksums and payload layout without
signing or uploading; a draft can be checked but cannot be published. Preparation uses tar/zip/Debian payloads without executing
install scripts. Symlinks and special files fail explicitly, matching Haps'
current package format. The adapter retains regular-file bytes and executable
permissions, including signed macOS bundles. Map desktop and CLI packages to
files that Haps can install directly. For a first download that the OS opens,
the Hapstore website can deliver an opaque installer as one verified file.
Hapstore uses that route for its signed Android APK, notarized Mac disk image
and standalone Linux and Windows archives. Its [distribution guide](hapstore/desktop/distribution/README.md)
describes the native acceptance and publication steps.

`--publish-source` pushes the exact owned Hashtree source revision and verifies
its full Git history from an empty cache before binary publication. Missing,
shallow or corrupt history fails that explicit check. Run it in release CI.

Regular `publish`, `catalog publish` and `import-release --publish` skip the
history download. They still push available local source commits to the
publisher's repository and stop if a push fails. Releases already identified
by their exact signed event ID in the current listing skip that push as well.

For a full catalog check, pass `--verify-source` to `haps publish` or
`haps catalog publish`. Haps checks every retained source revision in one
fresh clone per Hashtree repository. A failed check stops the upload.

See [source publication](README.md#package-discovery-and-event-catalogs)
for checkout and identity requirements. CI can independently run
`scripts/verify-public-source.py` with checksum-pinned Git helpers, without a
signing key, before creating a public binary release.
Large repositories can set `--clone-timeout 2700` (seconds; default 300,
maximum 3600). Allow additional time in the CI job for the revision and
complete-history checks, which retain their own command deadlines.

To select established public read servers explicitly:

```sh
python3 scripts/verify-public-source.py --commit FULL_COMMIT --helpers PATH_TO_HELPERS \
  --read-server https://cdn.iris.to --read-server https://upload.iris.to \
  --clone-timeout 2700
```

Only these two exact HTTPS origins are accepted. With both selected, the pinned
helper tries CDN then upload. Without `--read-server`, helper defaults remain
unchanged. Selection writes a temporary isolated configuration; the local data
cache starts empty and helper pins, hash checks and full-history checks remain
unchanged. Shared public caches may already be warm: this proves availability
through the selected servers, not cold public-cache speed or default-route
performance. A first fetch of large histories can still take many minutes.

Publication keeps original release events on a byte-identical retry, refuses
changed bytes at an existing version, uploads immutable packages and a native
Hashtree Nostr event index, and requires relay acknowledgement. Failed events
remain queued for `haps sync`; a nonzero release result is not a completed
release. Source commits and package publishers stay pinned during updates.

For date tags, `version_scheme: "date-revision"` maps `v2026.10.5.2` to
`2026.10.502`, retaining ordering and compatibility with existing Iris packages.
Other repositories use stable SemVer tags. Haps' own release mirror runs this
adapter on the same five checksum-verified binary bundles, including helpers.

### Update listing text and artwork for an existing release

Keep one reviewed JSON file per publisher and app identifier in the product repository. A suggested layout is
`listings/<id>.json` with artwork in `listings/media/`. The
[listing source schema](catalog-web/scripts/listing.schema.json) applies to both Haps and Android Zapstore.
Use `channel: "haps"` for a native package and `channel: "zapstore"` for its Android app identifier.
Each coordinate can have its own display name, summary, full description, official icon and ordered screenshots.
Supply only the fields you intend to change. An icon-only edit needs the four coordinate fields and `icon`.
Set `repository` to the public source, for example `htree://<npub>/<repo>`, so people can find the code and make their own version.
Set it to `null` to clear the tag.
The native package name and Android identifier still determine URLs, installs and release selection.
For desktop-specific instructions within one coordinate, use labelled paragraphs in the description.

Haps defaults to Hashtree artwork for both native and Android listings. Give each icon and screenshot a relative file, for example
`{"file":"media/cover.png"}`. Keep each PNG, JPEG or WebP within 2 MiB and 4096 × 4096 pixels.
For Iris Games use PNG or WebP within 2048 × 2048 pixels. With Haps 0.1.43 or later, run this once
per reviewed image before signing, using the intended upload identity from `htree user`.

```sh
haps upload-artwork listings/media/cover.png
```

This uploads one CHK-encrypted object to `https://upload.iris.to`, checks the exact bytes through
`cdn.iris.to` and prints the immutable `htree://nhash1…` that belongs in the signed tag.
Compare the printed address with the offline draft below. The address includes the key and **publicly
reveals the image**. Clients without Hashtree support may omit it. No plaintext copy is required.
You may pin the same address in the source's optional `url` field. Keep paths and server hints out of it.

Existing HTTPS entries still work. Supply an explicit immutable `url` on an approved CDN with the
lowercase SHA-256 of the file as its filename. For Android compatibility with clients that only
display HTTPS artwork, supply explicit Zapstore CDN URLs or existing Iris CDN PNG screenshots.
Omit an artwork field to retain it. Set `icon` to `null` or `images` to `[]` to clear it.

With the catalog's frozen dependencies installed, prepare a draft from a **fresh signed** kind-32267 event.
Supply its independently checked full ID as the expected predecessor.

```sh
node catalog-web/scripts/prepare-listing.mjs \
  --source "$LISTING" --head "$SIGNED_CURRENT_HEAD" --expect-head "$EXPECTED_HEAD_ID" > draft.json
```

Preparation runs offline. Matching metadata produces an empty output. A change produces exactly one unsigned
kind-32267 event. The native head content (including every historical release pointer, card and payload)
stays byte-identical. Display fields are signed tags. For Android, the full description is the app event
content, with name, summary and media in the standard tags. Both retain unrelated tags and the original
author and identifier. Readers predating native listing tags still select the same signed releases.

For a shared publisher, prepare the draft before requesting the signer. Give the publisher coordinator
the coordinates, expected head IDs, release/file pin list, source revision, reviewed artwork hashes and
draft digest. After the existing writer hands back the slot, acquire the usual publisher lock. Under the
lock, re-read each current head and the pinned releases and files. If the predecessor changed, prepare a
fresh draft and review its diff. Sign only the reviewed draft with the existing coordinate's identity,
verify the signed body against the draft, and publish just that event to the established product relays.
For example, `iris-nostr events sign --signer "$PUBLISHER" --unsigned draft.json` signs a single draft.
Read back the exact new head from a fresh connection, check the website and current release selection,
and compare every pinned release and file ID before handing the slot back. For an artwork change, open
the public catalog in a fresh browser. Check the icon on its search card and detail page and confirm the
gallery displays the reviewed screenshots. For Android check both Haps and Zapstore. When a catalog
uses an image proxy, check the source and confirm the browser decoded the image. A Hashtree tag maps to
`https://appstore.iris.to/artwork/<nhash>` with the same immutable address.
A partial relay write can
be retried with the identical signed event. Keep the reviewed source for later edits.

When publishing a new native release, Haps reads signed software listings from the configured sources
and its cache. It carries the current display name, summary, description, icon and ordered screenshots
into the new package head before building the index and relay announcements. For a coordinated release,
pass `--expect-listing-head EVENT_ID` to `haps import-release … --publish` for each reviewed predecessor.
Publication stops if an expected ID differs from the current verified listing for the imported package.
