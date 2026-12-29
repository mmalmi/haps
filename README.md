# Haps

**HAshtree Package System** — packages published with your Nostr key, stored in
hashtree, and discovered through your social graph.

Haps is the command-line package manager and shared Rust library. **Iris App Store** is
its graphical app store for Android, macOS, Linux, and Windows.
There is no central account registration or globally owned package-name registry:
a package's identity is its publisher public key plus its name.

Publishing is permissionless. People, organizations, and agents use the same
key-based identity and signed package format. Agents can use qualified package
names and explicit trust policies without an interactive chooser or account signup.

## Status

This is an experimental, working prototype for native programs and regular-file
application directories. It is not yet a replacement for a system package manager,
pip, npm, or Cargo. The manifest and wire formats are not stable.

Implemented:

- Local Nostr identities, signed package cards, immutable release coordinates,
  and signed, publisher-pinned catalogs.
- Content-addressed package files and search indexes using `hashtree-core`,
  `hashtree-fs`, and `hashtree-index`. Every retrieved block is hash-verified.
- Directory and static HTTP(S) sources. Any mirror can serve the signed data.
- Author ranking using the actual `nostr-social-graph` library, imported signed
  follow/mute events, and explicit handling of ambiguous package names.
- Release-specific signed audits, vouches, trusted warnings, and revocation. At least
  one audit from your social graph is required by default; higher thresholds persist on updates.
- Staged installation, target checks, publisher-preserving updates, previous-version
  rollback, and local removal. Downloads must finish before activation changes.
- Native package dependencies pinned to a publisher and exact signed release,
  with transitive installation, per-release audits, and protected update/removal.
- Signed [NIP-22](https://github.com/nostr-protocol/nips/blob/master/22.md) comments
  and replies on a package or an exact release. Local mutes hide comments; social
  distance is shown. Comments do not automatically authorize installing software.

The CLI and file layout are designed for macOS, Linux, and Windows. The test suite
compiles and installs a native executable, runs it with arguments, updates it,
rolls back, and exchanges signed comments between separate identities over a local
HTTP source. CI runs that suite on all three operating systems.

## Iris App Store

Get Iris App Store from [appstore.iris.to](https://appstore.iris.to). The download button
checks the official publisher's signed release for your platform and verifies
the app before saving it. The standalone desktop download includes Python/Tk.
If you already use the CLI, run `haps gui` with Python 3 and Tk 8.6 or newer.
Set `HAPS_PYTHON` to select an interpreter for the CLI.
Browse shows signed releases for the native target in your configured discovery
scope. Select a release to review its publisher, audits, and warnings before
installing. Installed shows Haps receipts and offers update checks and confirmed
removal. The GUI runs the same CLI against the same home, including
`--home` or `HAPS_HOME`. Audits, exact dependency pins, and publisher continuity
apply to GUI actions. Removal retains the same recovery cache as the CLI.
The interface inside a Haps-managed CLI updates with `haps update haps`.
To update a standalone download, get the current edition from the website
and replace the app. Your installed packages stay in the shared Haps profile.

On Android, Iris App Store browses signed Zapstore listings for the device ABI. The
release identifies the APK by event ID, content hash, package ID, version code,
and signing certificates. Iris App Store checks the download and asks Android to
confirm installation or update. Android supplies the current profile’s visible
user apps. Select an externally installed app in Installed and choose **Find
updates** to look it up by its Android identity. For a newer release signed with
the installed app’s certificate, Iris App Store shows the publisher and asks whether
to manage future updates. Android then confirms the update. A successful update
records the publisher. Later updates must keep that publisher and an
Android-compatible signing identity. Externally installed user apps can also be
removed through Android’s confirmation dialog. Haps desktop audits are a separate
trust signal. The Android build currently targets ARM64 on Android 12 and later.

Build and test instructions are in [the Iris App Store development guide](hapstore/README.md).

## Build and use

Install a prebuilt CLI on macOS (Intel/Apple silicon) or Linux (x86-64/ARM64):

```sh
curl -fsSL https://appstore.iris.to/install.sh | sh
```

The installer downloads the published archive from Hashtree, checks SHA-256 and
checks all three executables before activation. The bundle includes `haps`, `htree`,
and `git-remote-htree`. It keeps versioned files under `~/.local/bin/.haps` and adds
command links in `~/.local/bin`; separately installed helpers are preserved. On Linux
it also registers the Iris App Store launcher and icon under `~/.local/share`
(pass `--no-desktop` to skip). Add `~/.local/bin` to your `PATH` if needed. It does not use sudo or edit shell startup
files. The checksum verifies the download against the release manifest; it is
served by the same publisher, not a separate trust authority.

Rerunning the installer reports the existing Haps version and location. It reuses
a script-managed installation found on `PATH`, skips the same version, and keeps
a newer version unless you explicitly pin an older release or use `--force`.
Cargo and other installations keep their original update method by default;
choose `--bin-dir DIR` to install a separate copy. Replacing an unmanaged command
at the destination requires `--force`. The installer explains when another copy
still takes precedence on `PATH`. Use `--force` to repair a script-managed install.

From 0.1.16, `haps update haps` migrates an installer-managed copy to a normal
Haps package. It pins the official publisher, applies the usual signature and
audit checks, and switches the existing command only after installation succeeds.
Future updates and rollback use the normal package receipts. Installer-owned
`htree` and `git-remote-htree` commands follow managed updates; separately installed
helpers are preserved. The old installer bundle stays available; the initial
migration does not create a signed rollback receipt for the old bootstrap binary. Older Haps copies
need one installer update to gain this command. Cargo-installed copies instead
explain that you should run `cargo install haps --locked`; Haps never starts a
Cargo build automatically.

To inspect first or pin a version:

```sh
curl -fsSL https://appstore.iris.to/install.sh -o install-haps.sh
less install-haps.sh
sh install-haps.sh --version v0.1.14 --bin-dir "$HOME/.local/bin"
```

[Windows x64 zip and all release downloads](#downloads) are also available. Extract the entire zip, keeping `haps.exe`, `bundle.json`, and `libexec/` together,
into a directory on your `PATH`. Haps finds its bundled helpers automatically.
The prebuilt Linux CLI requires glibc 2.35 or newer; application packages have
separate runtime requirements below.

Cargo remains supported on all three operating systems:

```sh
cargo install haps hashtree-cli git-remote-htree --locked
haps install iris-drive
haps run iris-drive
```

This installs Haps and the companion tools for publishing and Hashtree Git builds.
For normal package installs, `cargo install haps --locked` alone is enough: the
shared Hashtree client is compiled into Haps. Cargo and prebuilt installs both
reuse an existing daemon and compatible tools on `PATH`. Git itself and build
toolchains remain separate prerequisites for source builds.

`haps install` and `haps update` report their current step immediately, with
updates every five seconds during waits. Downloads show verified bytes, percentage,
and completed files before registration. Progress goes to stderr; `--json` keeps
its existing machine-readable output without progress messages.

Website: [appstore.iris.to](https://appstore.iris.to).
[Source and documentation](https://git.iris.to/#/npub1xdhnr9mrv47kkrn95k6cwecearydeh8e895990n3acntwvmgk2dsdeeycm/haps)
live on Hashtree, with an additional [GitHub mirror](https://github.com/mmalmi/haps).

Fresh configurations include discovery presets and **Sirius Business Ltd**, the
project-maintenance identity, as a local social-graph starting point. The first
Iris Chat, Iris Drive, and Nostr VPN GUI packages target Apple silicon Macs and
x86-64 Linux (current Arch/Omarchy).
Inspect the starting point with `haps starting-point`, replace it with
`haps starting-point PUBLIC_KEY`, or disable it with `haps starting-point --clear`.
It is a local trust preference, not a published follow event. Explicit local mutes
still block a publisher. Use `--no-defaults` on the first invocation to start with
no discovery presets or starting point. Discovery and trust remain separate preferences.

The bundled discovery preset is a signed, immutable native Nostr event index.
It contains publisher-signed package heads and release references, so a fresh
installation does not need a relay to return the old mutable `haps-packages`
directory root. Relay announcements and social indexes supply newer records.
Version 0.1.11 replaces the exact old automatic preset once; custom sources and
publisher pins are retained.

```sh
cargo build --locked
cargo run --locked -- --help
cargo test --locked
```

To install the development CLI into Cargo's binary directory:

```sh
cargo install --path . --locked
```

State defaults to the operating system's local application-data directory under
`haps`. Set `HAPS_HOME` or pass `--home` to isolate a publisher, reader, or test.
`haps target` prints the exact build target accepted on this machine.

### Linux desktop and Omarchy

#### Omarchy package menus

Omarchy uses pacman for Arch and Omarchy packages, and yay for AUR packages.
Haps fits alongside those sources in the existing **Install**, **Update**, and
**Remove** menus. Enable the integration after installing Haps:

```sh
haps omarchy
# Undo the menu integration:
haps omarchy --remove
# Open the terminal picker directly (also works outside Omarchy):
haps omarchy --menu
```

Choose **Install > Haps** to filter packages for this computer with `fzf`,
preview the publisher, description, version, audits, and warnings, then press
Enter to install the selected version. **Update > Haps** and **Remove > Haps**
show installed packages in the same picker. These actions retain Haps' normal
signature, audit, and trust checks. System packages remain managed by Omarchy.

From Haps 0.1.22, the install picker opens immediately and displays verified
cached packages while index and relay updates arrive. The list changes as package
heads and social trust change; it does not wait for every source to finish.
Press **Ctrl-R** to refresh. Installation pins both the selected version and its
signed release ID and runs fresh trust checks.
After upgrading Haps, run `haps omarchy` again to update the installed menu helper.

This integration needs Omarchy v4, Python 3, Bash, and `fzf` 0.71 or newer
to keep the selected package stable while results update. It preserves
custom menu entries and comments, saves the original as
`omarchy-menu.jsonc.haps-backup`, and migrates older Haps-owned menu entries.
It adds no bar button or background updates. The package menus are available in Haps 0.1.21 and newer; older releases
use a top-level Haps menu. The integration was tested on Omarchy 4.0.6.

#### Desktop applications

Linux GUI packages register a launcher in `$XDG_DATA_HOME/applications` (normally
`~/.local/share/applications`). Omarchy, GNOME, and other desktop launchers can
then discover them. Updates and rollbacks switch the launcher; removal removes
it. Publisher-qualified, installation-specific filenames prevent name collisions.
Reinstalling repairs a missing entry. Haps refuses to overwrite externally edited
entries. Icons and executables stay inside the verified package directory.
Both desktop launchers and `haps run` add the package's `usr/share` and `share`
directories to the app's resource search path, preserving your existing data
directories. This lets relocated apps find their bundled icons and other data.
After upgrading Haps, reinstall an existing package to refresh its launcher.

For the Iris apps on current Arch/Omarchy, install system libraries first:

```sh
sudo pacman -S --needed libadwaita fuse3 gst-libav gst-plugin-pipewire gst-plugins-base gst-plugins-good xdg-utils zbar curl
haps install iris-chat
haps install iris-drive
haps install nostr-vpn
```

These Linux binaries require a recent distribution (Iris Chat requires glibc
2.43 or newer). Haps does not yet resolve system dependencies or run installer
hooks. Drive and VPN include their companion CLI binaries; system service setup
and privileged VPN operations remain the apps' responsibility.

### Updating Haps itself

Use the same installation route you started with:

- **Cargo:** run `cargo install haps --locked` again. Cargo checks the registry
  version and rebuilds when needed.
- **Prebuilt on macOS or Linux:** rerun the installer. It verifies the downloaded
  archive and executable before replacing Haps. If you originally used a custom
  directory, pass the same `--bin-dir` or `HAPS_INSTALL_DIR` again.
- **Windows zip:** close running Haps processes, extract the new release, and
  replace the complete bundle, including `libexec/`, in the directory where you installed it.
- **Source checkout:** update the source and repeat `cargo install --path . --locked`.

```sh
curl -fsSL https://appstore.iris.to/install.sh | sh
haps --version
```

Haps can also manage its own signed package. Adopt it once, then put the printed
command directory first on your PATH:

```sh
haps install haps
haps link haps
# Add the printed directory to PATH, then open a new terminal.
haps update haps
haps rollback haps
```

`haps link PACKAGE` creates owned command launchers in the Haps data directory's
`bin/` (or an explicit `--bin-dir`). They follow updates and rollbacks and are
removed when the package is removed. Haps refuses to overwrite unrelated or
edited commands. Existing Cargo, Homebrew, or manually installed executables
remain managed by their original installer until you select the Haps launcher
on PATH. Windows launchers use `.cmd`; package executables remain in immutable
version directories, so updates do not replace a running executable.

### Downloads

Download Haps 0.1.24 from Hashtree.

| Platform | Archive |
| --- | --- |
| macOS Apple silicon | [Download](https://upload.iris.to/npub1xdhnr9mrv47kkrn95k6cwecearydeh8e895990n3acntwvmgk2dsdeeycm/releases%2Fhaps/v0.1.24/assets/haps-v0.1.24-aarch64-apple-darwin.tar.gz) |
| macOS Intel | [Download](https://upload.iris.to/npub1xdhnr9mrv47kkrn95k6cwecearydeh8e895990n3acntwvmgk2dsdeeycm/releases%2Fhaps/v0.1.24/assets/haps-v0.1.24-x86_64-apple-darwin.tar.gz) |
| Linux x86-64 | [Download](https://upload.iris.to/npub1xdhnr9mrv47kkrn95k6cwecearydeh8e895990n3acntwvmgk2dsdeeycm/releases%2Fhaps/v0.1.24/assets/haps-v0.1.24-x86_64-unknown-linux-gnu.tar.gz) |
| Linux ARM64 | [Download](https://upload.iris.to/npub1xdhnr9mrv47kkrn95k6cwecearydeh8e895990n3acntwvmgk2dsdeeycm/releases%2Fhaps/v0.1.24/assets/haps-v0.1.24-aarch64-unknown-linux-gnu.tar.gz) |
| Windows x64 | [Download](https://upload.iris.to/npub1xdhnr9mrv47kkrn95k6cwecearydeh8e895990n3acntwvmgk2dsdeeycm/releases%2Fhaps/v0.1.24/assets/haps-v0.1.24-x86_64-pc-windows-msvc.zip) |

The [release manifest](https://upload.iris.to/npub1xdhnr9mrv47kkrn95k6cwecearydeh8e895990n3acntwvmgk2dsdeeycm/releases%2Fhaps/v0.1.24/release.json) records archive sizes and SHA-256 checksums.

### Publish your package

Start with a built program and stage its runtime files in `stage/`. Generate
`haps.toml`, review its metadata, then sign your catalog:

```sh
haps init --name my-app --command bin/my-app --payload stage
haps identity init # once; keep the same key for future releases
haps pack haps.toml --payload stage --out catalog
```

`pack` signs a local catalog. Test it locally, then publish it
with `haps publish catalog --name my-packages` or serve the directory over HTTPS.

When updating a listing, Haps reads the publisher’s signed listings from the
configured publishing relays, indexes and cache. It keeps the display name,
description, artwork, screenshot order and categories, and updates the game’s
Play link. Use `haps publish catalog --name my-packages --expect-listing-head EVENT_ID`
to require the signed listing you reviewed. Repeat the flag for each package.
A missing or mismatched ID stops publication before upload. A game catalog
containing multiple versions also needs a previous listing. If it is missing,
check that your publishing relays carry the existing listing.

The **[publishing guide](https://appstore.iris.to/publish/)** ([Markdown](PUBLISHING.md)) covers staging, testing, Hashtree setup,
sharing install commands, multiple platforms, ignore rules, and updates. No
registry account or submission is required. Readers find packages by name or publisher through preset indexes and signed
announcements. No manual catalog setup is required.

`haps init` generates a manifest without prompts and never overwrites an existing
one. The guide also covers writing the manifest by hand.

### Names and shared aliases

```sh
haps alias add alice npub1...
haps install alice/editor
haps install npub1.../editor
haps install editor
```

Aliases use the existing public `~/.hashtree/aliases` file and parser from
`hashtree-config`, shared with `git-remote-htree`. `HTREE_CONFIG_DIR` selects another
shared configuration directory. Haps does not copy aliases into its own settings
or read signing keys to resolve public aliases. Aliases do not imply trust.

From Haps 0.1.14, when a bare name matches one socially trusted publisher, installation shows the
package, version, full publisher key, social relationship, and attestations, then asks
for confirmation (default: no). This happens before any audit, build, or installation.
An explicit `npub/package`, public-key/package, or local alias/package already selects
a publisher and needs no extra confirmation.

When a bare name matches multiple socially trusted publishers, a terminal offers an arrow-key chooser
ordered by social distance, then trusted attestations of each publisher's newest
matching release. Enter selects; Escape cancels. Each choice shows a local alias
(or full public key), the version, social distance, and attesters. Selection does
not bypass trust policy and needs no second confirmation. Existing installations retain
their publisher on update.
The chooser shows up to three connections who follow each publisher and how many
more there are, using the same rule as Iris Contacts. Local aliases label the keys;
JSON output includes every matching public key in `followed_by`. Muted connections
are excluded. Numeric distances remain available in JSON for ranking.

For agents and scripts, `--non-interactive` (or `HAPS_NON_INTERACTIVE=true`) disables
prompts even in a terminal. Redirected stdin, stdout, or stderr also disables prompts.
Non-interactive installation requires an explicit publisher even if only one matches;
`--allow-unaudited` does not bypass publisher confirmation.
`search`, `info`, `install`, `update`, `list`, `attest`, and `warn` accept `--json`, which
implies non-interactive mode. Search and list return one JSON array; info returns
one release object; install/update return `{ "status": "installed", "release": ... }`.
`attest` and `warn` return the signed event. Runtime failures return a JSON `error` object and
a nonzero exit status. Ambiguous names return `code: "ambiguous_package"` and a
socially ranked `candidates` array, including full publisher keys, release IDs,
and signed attestations and warnings. A single bare-name install returns
`code: "publisher_confirmation_required"` and a `candidate` release object.
Read-only `info` still resolves a single bare-name match without confirmation.
Diagnostics stay on stderr. CLI argument errors use
the normal usage message on stderr.

```sh
haps search hello --json
haps install npub1.../hello --version 1.0.0 --require-attestations 2 --json
haps list --json
```

Choose an explicit publisher after inspecting the candidates; Haps never silently
accepts the first match for an agent. Use public keys for reproducible automation;
local aliases are conveniences, not global identities.

### Native package dependencies

A package manifest can declare other Haps packages as runtime dependencies:

```toml
[[dependencies]]
package = "PUBLISHER_PUBLIC_KEY/helper"
release = "SIGNED_RELEASE_EVENT_ID"
```

Replace the placeholders with the publisher's hex public key or `npub`, and the
64-character hexadecimal release ID shown by `haps info`. Local aliases are not
accepted in signed dependencies. The release ID pins the version, platform, and
content manifest; Haps never substitutes the newest release. Dependencies must
target the same platform as their parent. Packages without dependencies keep
their existing signed representation.

`haps install`, `haps update`, and `haps build --execute --install` discover and
check the complete dependency graph. Every release needs its own audit under the
installation's policy. Selecting a publisher explicitly does not automatically
trust other publishers it references. Explicit trust, warning, and audit bypasses
apply to the requested operation; they do not weaken saved audit thresholds.
Build recipes still manage their own build-time toolchains and dependencies.

All payloads are verified before activation. A failed download or registration
preserves the installed receipt set and restores changed command launchers.
`haps run`, linked commands, and generated Linux desktop launchers receive a
private command directory containing the pinned dependencies, including transitive
dependencies. Dependency commands do not claim names on the user's global PATH;
ambiguous command names fail explicitly. On macOS, `haps run` also passes this
PATH when opening an application (an already-running application retains its environment).

There is one active release per publisher/package. An update or removal that
would break another installed package's pin is rejected. Rollback restores the
parent and its retained dependency releases together, provided this does not
break another package. Removing a parent leaves its dependencies installed;
remove those explicitly when no remaining package uses them.

This first version supports exact native runtime dependencies, up to 128 packages
and 32 dependency edges in a chain. It rejects cycles, conflicting release pins,
wrong-platform dependencies, and publisher substitution. Version ranges, optional
dependencies, system libraries, automatic orphan removal, and Python/Node/Rust
dependency resolution are not implemented. Older Haps clients reject manifests
containing dependencies; use a client with dependency support to consume them.

### Build from a Git repository

```sh
# Cargo-only install: cargo install git-remote-htree --locked
haps identity init
haps build htree://npub1.../project --rev FULL_COMMIT_HASH
haps build htree://npub1.../project --rev FULL_COMMIT_HASH --execute --install
```

The first command previews the optional `[build]` section in the pinned `haps.toml`.
The older `haps-build.toml` format remains supported. Building requires
`--execute`. Builds use an OS sandbox with a private home, temporary files, and
cache. Host writes are limited to the checkout and build scratch space; installed system
tools and supported toolchains are readable. Host credentials, environment
variables, and filesystem control sockets are not passed through. Linux requires bubblewrap
with unprivileged namespaces; macOS uses `sandbox-exec`. Unsupported or unavailable
isolation stops the build; Haps never silently falls back to host execution.
On Ubuntu with AppArmor user-namespace restrictions, the administrator must also
enable the distribution's `bwrap-userns-restrict` profile for `/usr/bin/bwrap`
(provided by `apparmor-profiles` on Ubuntu 24.04).
Haps does not change host security policy; its preflight reports setup failures.

Network is disabled by default. If the reviewed build needs downloads, add
`--allow-build-network`. This retains file/environment isolation but allows network
access **including services on the host and local network** (and Linux abstract
Unix sockets). It does not verify
downloaded dependencies; the reviewer must check pinned inputs and enforced hashes.
For a trusted build needing host access, signing credentials, or an unsupported
platform, `--allow-host-build` explicitly runs with the host environment and user
permissions. These permissions are user choices, never recipe or agent settings;
the selected mode is included in local-build and reproduction audit evidence.

Isolation contains build commands and their children; it does not sandbox the
installed app, establish that reviewed code is safe, or isolate the kernel like a
VM. Resource exhaustion is not contained. Audits tied to exact content remain the
basis for deciding whether to install. Install system tools and dependencies
separately; build recipes are not a way to run privileged host installers.
Haps delegates `htree://` Git transport to `git-remote-htree` and also accepts HTTPS
and local `file://` Git URLs. Full commit hashes are required; moving branches and
tags are not sufficient build pins. Toolchains must already be available. Submodule
and language dependency resolution are not managed by this initial recipe runner.

See [haps.toml](haps.toml) for a working manifest containing package metadata and build instructions together. Build commands are
argument arrays, followed by an explicit mapping of output files or directories into the package. Directory staging preserves executable bits, resolves links only inside the checkout, and rejects escapes and cycles. Use `"." = "output-directory"` to stage a directory’s contents at the package root; overlapping files are rejected.
`{exe}` expands to the platform executable suffix, and `target = "host"` selects
the current build target. Haps signs local build results with the builder's identity
and records the original Git URL and commit in the signed package metadata.

To build an existing Haps package locally instead of installing its published binary:

```sh
haps install alice/hello --from-source --audit-agent codex
# Inspect a manifest without downloading or executing source:
haps manifest haps.toml --target x86_64-unknown-linux-gnu
```

Source installation reviews the exact pinned source and build instructions **before**
execution. It installs the local output under the builder's identity, records its
source revision and recipe hash, and gives it a distinct local build version. It
never substitutes local bytes under the publisher's signature and does not need to
match a publisher binary. A local source build contributes one review; it cannot
satisfy a policy requiring additional independent reviewers. Installed local builds
are available in the local build catalog. Repeat source installation from the
original publisher/package to build a newer upstream release.

A Haps-enabled repository normally has **one `haps.toml`**, with `[package]` and
an optional `[build]` section. Root-level package fields are also accepted. Use
`[targets."TRIPLE".package]` and `[targets."TRIPLE".build]` for platform overrides;
each override replaces that package/build field, including whole command/artifact
maps. Additional packages in the same repository use `[packages.NAME.package]`,
`[packages.NAME.build]`, and corresponding nested `targets` sections. Use
`haps build ... --package NAME`, `haps manifest ... --package NAME`, or `haps pack ... --package NAME --target TRIPLE`
to select one. Add `# https://appstore.iris.to` as a helpful header comment.

Haps itself temporarily includes a generated `haps-build.toml` so clients through
0.1.17 retain their recipe-based self-update path. `haps.toml` is its only editable source;
after changing it (including a release version bump), run
`python3 scripts/sync-legacy-recipe.py`. Release checks reject a stale copy.
The 0.1.17 automatic reviewer still rejects repositories larger than 512 KiB;
use its manual review flow or update through Cargo/the installer for those repositories.

Build commands can invoke Cargo, CMake, npm, or any existing project tooling.
For Arch recipes, `[build] builder = "makepkg"` uses the pinned checkout's
`PKGBUILD` with `makepkg --holdver --log --noarchive`; omit `build.commands` and
map the declared files/directories under `pkg/` into Haps artifacts. Install the
Arch build tools and declared system dependencies first. Haps does not run pacman
installation hooks or treat an AUR listing as an audit. Keeping `PKGBUILD`, its
supporting files, and `haps.toml` in the same pinned repository also lets Hashtree
store and distribute the recipe without requiring AUR to be online. This first
makepkg integration expects the primary application source in the audited checkout;
an imported AUR recipe alone does not audit source downloaded later. Automatic AUR
import and separate downloaded-source review are not implemented.

Without a declared build section, a selected agent can propose commands and output
paths from the project's existing instructions. This proposal executes nothing;
a separate source-and-recipe review must pass before the build runs. A human can
instead supply a local `haps.toml` with `--from-source --recipe-file FILE` (or
`haps build ... --recipe-file FILE`). The exact executed recipe is content-addressed
and included in the local build's audit provenance. A known unsupported platform
can set `[build] unavailable = "Reason and public build documentation"` so Haps
stops with that explanation instead of proposing a fallback.

Discovered package locations can be `htree://` directories, resolved from signed
Hashtree roots and read as verified content. This is separate from Git source builds. Catalog signatures, publisher pins, content hashes, and
rollback checks remain enforced.

### Automatic checks for source builds

On Omarchy, other Linux distributions, or macOS, install Semgrep and enable a local rules
file once for your Haps home:

```sh
haps security --rules /path/to/reviewed-security-rules.yaml
# Optionally select the Semgrep executable with --scanner /path/to/semgrep.
haps build REPOSITORY --rev FULL_COMMIT_HASH --execute --install
# Explicitly share the passing scan after the build and installation succeed:
haps build REPOSITORY --rev FULL_COMMIT_HASH --execute --install --attest-scan
haps security             # Show the policy.
haps security --disable   # Retain reports, but stop requiring scans.
```

Haps copies and hash-pins the selected rules, then scans the pinned source before
any build command runs. Findings, scanner errors, timeouts, empty scans, and
unsupported source symlinks/submodules stop the build. Package ignore files and
`nosemgrep` comments cannot suppress the review. Prebuilt binary installs and
updates are unaffected. Python 3.9+ is required; `HAPS_PYTHON` can select it.

Reports stay private under `HAPS_HOME/security`. `--attest-scan` shares a signed
NIP-22 release comment containing the source commit, release/manifest identifiers,
scanner version, rules/report hashes, time, and coverage counts. It shares no
source excerpts or local paths. This evidence does **not** count as an endorsement
or satisfy the audit requirement; a scan reports no findings under its selected
rules, not a safety guarantee. Scanner telemetry and version checks are disabled.
Scans do not audit unvendored dependencies, sandbox builds, or establish binary
provenance. Agent source review and rebuild comparison are described below. A scan alone does not satisfy the audit requirement.

### Install by immutable hash

Use a shared Haps catalog’s Hashtree hash instead of package lookup:

```sh
haps install nhash1…
haps install htree://nhash1…
# If the hash contains several packages:
haps install nhash1… --select PUBLISHER/my-app
# Optionally choose an older version within that exact catalog:
haps install nhash1… --version 1.2.3
```

Haps verifies the immutable directory, signed catalog, release signatures, and
payload. It selects your platform and the newest stable version within that hash;
it never substitutes a newer named catalog. The hash must contain Haps catalog
metadata, not just executable bytes, a raw payload manifest, or an event index.
The publisher is explicit in the pinned metadata, as with `publisher/name`;
audits, mutes, warnings, and dependency checks still apply. Supplying a hash does
not count as an audit. Exact dependency releases contained in the same catalog
are usable without name discovery. Installed packages retain their normal
publisher/name identity for subsequent commands.

### Release audits

By default, a fresh install requires at least one **explicit audit of the
exact signed release** from your social graph. Ordinary vouches and clean scanner
reports do not count. Your own completed review counts for you; a publisher's own
audit does not count for other readers. Muted reviewers, withdrawals, and audits
of another version or platform do not count. At the default threshold, an unaudited installation can update or roll back to
another unaudited release of the same package and publisher. Haps checks for
current audits, warnings and mutes first. An audited installation, a higher
threshold or a new dependency still requires audits. This also applies to
non-interactive updates. Haps remembers audited installs in new receipts and
checks available audit records for older ones.

To explicitly bypass the audit threshold, use `--allow-unaudited`:

```sh
haps install alice/hello --allow-unaudited
haps update alice/hello --allow-unaudited
haps rollback alice/hello --allow-unaudited
```

This records no audit and preserves your configured threshold for future operations.
Signatures, payload integrity, social filtering, direct mutes, and release warnings
still apply. It cannot be combined with audit-review options.

When an interactive install or update needs an audit and lacks one (with default threshold 1, no active warnings, and no mute), Haps warns that the release is unaudited and offers a choice menu defaulting to **Cancel**: **Cancel**, **Audit and install** (when pinned source is declared), or **Install without audit (also allows unaudited updates by default)**. Non-interactive runs and installations with `--require-attestations` > 1 never offer an interactive skip. In Iris App Store (desktop GUI), unaudited apps similarly show a warning banner and an unchecked opt-in checkbox to install/update unaudited, while keeping active warnings and muted publishers blocked.

Choosing **Audit and install** runs:

1. Choose an installed Codex or Claude Code agent, or review the source yourself.
   On Omarchy, its supported default agent is shown first. Lazy mise launchers are
   resolved to an already-installed executable without installing or updating it. Haps does not install
   agents or sign you in. Python 3 and Git are required.
2. Haps clones the exact source commit into a private temporary directory and
   prints its location. `haps.toml` is preferred;
   `haps-build.toml` is supported for older projects. Source preparation does
   not run build commands. Agent review sends the supplied source snapshot to the
   selected agent's configured service. The reviewer can read public dependency
   source online, but has no shell, local-file, editing, or execution tools.
3. After a passing review, Haps runs the recipe in the build sandbox, with network
   disabled unless you explicitly allowed it. Haps records the exact recipe hash and
   built payload hash, covering every packaged file, its bytes, and executable metadata.
   If that output matches the publisher’s payload, Haps can install the published
   binary. Otherwise it installs the reviewed local output as a separately signed
   local release; it never approves the different publisher bytes. `--from-source`
   always keeps the local build. Higher audit thresholds still require independent
   reviews of the exact output; one local review cannot satisfy them.
   Failed builds, unavailable agents, and blocked or incomplete reviews stop installation.
4. Haps signs the result and installs only after the audit policy is satisfied.
   On first interactive completion, it asks whether to publish this and future
   audits. It remembers the answer. Without a saved choice, non-interactive
   audits stay local.

Another reader who trusts a matching binary audit can install that exact published
payload. A trusted source review with a recorded build recipe hash can instead be
reused to build the same pinned source and recipe locally without another agent
review. Reused-build records stay local and do not count as independent audits
for other readers. A changed or unavailable recipe requires a fresh review. Manual source
reviews without build identity cannot authorize this automatic build. Dependency
release pins are never replaced by differently signed local builds. Local source
builds belong to your own publishing key and include a `+haps.…` build identifier.
To build a later upstream version, repeat `haps install ORIGINAL_PUBLISHER/app
--audit`; `haps update` on the local identity checks your local build catalog.

Failed automatic reviews retain their checkout and `audit-failure.json` under
`HAPS_HOME/audits/work`; Haps prints the location. Successful temporary checkouts
are removed. Retained source and findings stay local. Reviews also classify failures
by `disposition` (`repairable`, `malicious`, `unrepairable`, or `coverage_gap`).
On an interactive failure, Haps offers a menu defaulting to **Stop**:

- **Publish a public warning** (on blocking, malicious, or unrepairable findings) — previews the signed warning and asks **Publish this warning? y/N** (No is always the default, even when successful audit publication is enabled).
- **Repair with agent** (on repairable or actionable failures, disabled for `malicious` or `unrepairable` packages) — prepares a repair checkout, runs the chosen coding agent with explicit confirmation, previews the diff, optionally pushes a public `htree://npub.../<repo>` fork and opens a NIP-34 PR (`htree pr create`), then runs a **separate** read-only audit and sandboxed build before installing locally.
- **Install without audit (also allows unaudited updates by default)** (only on non-blocking `incomplete` results with threshold 1).

Non-interactive failures never publish warnings, start repairs, or bypass audits.

```sh
haps install alice/hello --audit --audit-agent codex
haps install alice/hello --audit --audit-agent claude --audit-model MODEL
haps audit settings --agent codex --model MODEL --publish true
haps audit settings --model default       # Use the agent's default model.
haps audit settings --publish false       # Keep subsequent audits local.
haps install alice/hello --audit --publish-audit false  # Override once.
```

Audit evidence records the agent, requested model, and model reported by the CLI
when available. Missing model information stays unspecified; the requested model
is not presented as independently verified. Model identity and a passing LLM
review are claims, not guarantees of safety. Reports and signed events are saved
under `HAPS_HOME/audits`. Publication shares the signed review note, provenance,
and agent/model metadata through the existing relay outbox; it does not upload
the source checkout. Inspect what the note contains before sharing it.
The terminal shows a short result and the report location rather than printing
the build recipe or full audit report. Detailed findings remain in the saved report.

For a separate person or agent to review at their own pace:

```sh
haps audit prepare alice/hello --version 1.0.0
# Inspect source, build instructions, and pinned dependencies without running scripts.
# Use the printed session name and the same Haps home:
haps audit finish SESSION --note "What I reviewed" --publish false
haps install alice/hello --version 1.0.0
```

Prepared checkouts remain in `HAPS_HOME/audits/pending` until you remove them.
They are private directories, **not execution sandboxes**. Keep the source
unchanged. `finish` compares it with a fresh checkout of the pinned commit,
rebuilds from that fresh checkout when instructions are declared, and approves
the published binary only if the payload matches. A mismatch records a source
review with the recipe and output hashes for a subsequent source installation.
With no recipe it records only a source review; that review cannot authorize a
binary installation or an automatic build.
External agents can use `--reviewer NAME --model MODEL`; these are recorded as
user-supplied metadata. They cannot set `binary_match` without Haps doing the
comparison. Haps does not automatically install after `finish`.

For an exact binary release that cannot be reproduced, a completed review may
still be explicitly approved with its limits stated:

```sh
haps attest RELEASE_EVENT_ID --audited \
  --provenance "Inspected this binary; source-to-binary relationship unverified" \
  --note "What was reviewed, findings, and limitations"
```

This explicit `attest` command publishes the signed claim and records
`binary_match: false`. It does not claim a rebuild succeeded. In contrast,
**Verifying a published binary by rebuilding requires a match**. Recipes must describe the exact
published package. Timestamps, signatures, dependencies, or toolchain differences
can prevent identical output; Haps does not strip differences to manufacture a
match. A match connects the reviewed source and build inputs to the payload; it
does not prove the code safe or independently verify the compiler and dependencies.

#### Repairing a failed audit

A failed audit is a valid reason to stop using a package. Repair is optional:
reject packages flagged as `malicious` or `unrepairable`, or where missing source,
dependency risks, or maintenance burden make a trustworthy fix impractical. Haps
never starts a repair automatically, and refuses automated repair for `malicious`
or `unrepairable` findings (steering toward **Stop** and optionally publishing a warning).

For a repairable finding you choose to fix, prepare a separate editable checkout from the
exact audited commit. Pass the retained directory or its `audit-failure.json`:

```sh
haps audit repair prepare FAILED_AUDIT_DIRECTORY
```

The command prints a session name and source directory. It preserves the original
report and recipe outside the checkout and runs no package code. You can either run
agent-assisted repair end-to-end:

```sh
haps audit repair fix SESSION --agent codex --audit-agent codex \
  --push-htree my-fixed-project --open-pr --install
```

The fixing agent edits only the prepared checkout (and stops without committing if
deeper inspection reveals malware or an unrepairable package), then Haps commits the
changes on a repair branch, optionally pushes the fork to `htree://npub1.../<repo>`
and opens a NIP-34 PR via `htree pr create`, and always runs a **separate** read-only
`review_repair` and sandboxed `build_repair` before installing or publishing (`--publish NAME`).

Or edit and commit manually, keeping the original audited commit in the fork's history,
bumping the package version in `haps.toml`, and running `build`:

```sh
haps audit repair build SESSION --repository https://example.com/you/project.git \
  --rev FULL_FIXED_COMMIT --note "Pinned and verified the build-time download" \
  --audit-agent codex
```

This fetches the exact committed fork into a fresh checkout and requests a new
source and recipe review informed by the prior findings, then builds only after
a passing review. The normal agent review coverage limits still apply. A version
bump or claimed fix alone is not approval. Blocked or incomplete reviews still
stop execution. The usual source scans and build isolation apply; downloads need
`--allow-build-network`. Manual review uses `--audit-agent manual` in a terminal.
The committed source must include build instructions.

The result is signed with your own publishing key and a distinct `+haps.…` build
identifier. Its audit links the original commit, recipe hash, and original release
when recorded. It approves only the repaired payload. The command prints an exact
local installation command for testing; building does not install or publish,
even when automatic audit publication is enabled.

After testing, share that repair explicitly:

```sh
haps audit repair publish SESSION --name my-fixed-project
```

Publication includes only that build's package catalog and signed audit. Original
failure reports and editable source stay local. Local `file://` source references
cannot be published: publish the fork source first, then rebuild and review using
its public `https://` or `htree://` URL. Review package metadata and the public
repair summary before sharing. A failed newer build clears the publication
selection while preserving previous catalogs and receipts for inspection. A
withdrawn audit or active trusted warning also blocks publication. Upload or relay
failures are reported; retry the publish command, or `haps sync` for queued events.

Readers choose your qualified `PUBLISHER/package` explicitly. Existing upstream
installations keep their publisher, and your publisher self-review does not count
as an independent audit for other readers.

#### Preparing a package for audit

Human and agent reviewers should include the exact direct and transitive dependency
tree used by the selected platform and features: runtime and build dependencies,
install hooks, build scripts, procedural macros, and native code. Follow manifests
and lockfiles to independently inspect pinned dependency source. During review,
do not run `npm install`, builds, hooks, or project/dependency scripts. Check every
build-time download for a content hash or exact commit that the build verifies
before use. Mutable URLs or tags, skipped checksums, and a hash fetched alongside
the file from the same mutable source do not bind a build to reviewed bytes.
Block unverified downloads; report incomplete when the pin or verification cannot
be established. Hash verification and a clean vulnerability report do not replace
source inspection. Record dependency versions and source references, findings,
unreviewed or inaccessible parts, and OS/toolchain assumptions in the review note.

Before publishing a release, commit your changes and run a pre-release self-audit so
you catch unpinned downloads, broken recipes, or audit findings before consumers hit them:

```sh
haps audit check --payload stage --audit-agent codex
```

`haps audit check` clones the committed `HEAD` cleanly, runs the same source/recipe review
and sandboxed build consumers run, and compares the built output against `--payload`
(pass `--require-match` to fail on binary mismatch, or `--no-build` to run review only).
A publisher self-audit validates auditability before release, but other readers still require
an independent audit from their social graph.

To make a package reviewable, include its application source and `haps.toml`, commit
dependency lockfiles, and use locked installs or builds. Every input downloaded by
the selected build must have an expected hash or full commit fixed in the reviewed
source and checked before use. If that build uses a container, pin its image by
digest and pin and verify the packages it downloads; a mutable image tag or an
unconstrained package install is not a content pin. List tools and system libraries
that must already be installed as prerequisites instead of installing them with
privileged commands in the recipe.

Reviewers follow the selected platform's commands and reachable dependencies.
A development Dockerfile referenced only for its prerequisite list does not become
part of a native Cargo build. Report unrelated workflow concerns separately;
uncertain reachability needs investigation. Malicious or compromised inputs and
serious exploitable vulnerabilities block installation. Findings should identify
the pinned version, evidence or advisory, reachable path, impact, and uncertainty.
Passing is a review result, not something a manifest or checksum can guarantee.

Haps's integration with the installed agent inventories up to 20,000 tracked files and reads at
most 512 KiB of text from pinned Git objects. For large trees it starts with build
metadata and project instructions, then lets the reviewer request more tracked
files for up to six inspection rounds within ten minutes. It never follows source
symlinks or grants access to host files. Binary contents and omitted files are
explicit in the inventory; every review records its checkout snapshot coverage.
Codex can use live web reads/search and Claude Code can use only WebFetch/WebSearch
to inspect external dependency source. Fetched content is untrusted evidence;
it cannot authorize execution. Build planning remains tool-free. These tools do
not clone arbitrary repositories or unpack archives, and a web page does not
prove that its source matches a locked package's bytes. The reviewer must report
such gaps rather than claim complete dependency verification. Haps records those
claims but does not independently verify external dependency coverage. Insufficient
or failed reviews stop without approval. Manual/external review remains available.
`haps build ... --execute --install` also requires a selected source reviewer;
its result is marked as a local build with no publisher-binary comparison.

### Social discovery and release attestations

```sh
haps identity use YOUR_NPUB                # discovery with an existing public identity
haps import signed-follow-events.json      # one Nostr event or an array
haps search editor
```

A public-only identity can search and install but cannot sign. With a local signing
identity, `haps follow PUBLIC_KEY --export follow.json` updates its local follow
list and exports a signed kind-3 event. It is not automatically sent to relays.

Search and bare-name installation only include releases authored or vouched for by
your social graph. Authors and vouchers must be reachable and not overmuted. Haps
uses `nostr-social-graph`'s nearest-distance mute rule with threshold `3`, matching
Iris feeds and recommendations: at the nearest distance with opinions, hide when
`muters * 3 > followers`. Your own follow takes precedence over more distant
opinions; your direct mute always blocks installation.

An explicit `haps install npub.../package` (or public key/alias plus package)
can install outside that filter, with a warning. It does not add trust or change
future bare-name updates. `--allow-untrusted` remains an explicit override. Neither
form bypasses direct mutes, release warnings, or the audit requirement. `--require-attestations N` can raise the audit threshold; zero never disables it.
A vouch approves only the exact signed release; a publisher's self-attestation does
not count. A new version needs its own vouches if its publisher is outside the
eligible graph. Haps never silently chooses an older vouched-for version instead.

```sh
haps attest alice/hello --version 1.0.0 --audited \
  --provenance "Reviewed source and payload; reproducibility unverified" \
  --note "Describe the completed review" --out attestation.json
haps install PUBLIC_KEY/hello --require-attestations 1
haps warn alice/hello --version 1.0.0 --note "Unexpected outbound connection; report: https://example.org/report" --out warning.json
haps attest RELEASE_EVENT_ID --revoke --note "Withdrawing my earlier endorsement" --out revoked.json
```

The shortcut requires an explicit version and resolves the exact signed release
for the current platform. Use `--target TARGET` for another platform, or pass a
release event ID directly. Without `--out`, the signed event is saved under
`HAPS_HOME/attestations/EVENT_ID.json`. It is also kept locally and queued for relay publication. Failed sends remain
queued until acknowledged; retry with `haps sync`. Readers fetch findings when
searching, inspecting or installing that release.

Install output shows **Attested by**, the number of trusted audits, signed notes, and audit provenance. `info --json` includes
the full signed events and signer keys. Only current positive attestations from
reachable, non-overmuted members of your graph count; publisher self-attestations, muted signers,
revocations, and attestations of a different release do not count. A future version
or another platform needs its own attestations.

#### Warn about a release

`haps warn` is a negative finding, distinct from withdrawing an endorsement. It
accepts the same exact-release selector, `--target`, `--out`, and `--json` options
as `attest`. It requires Haps 0.1.6 or later.

Only **your key and reachable, non-overmuted graph members** contribute endorsements
or warnings. Strangers do not appear as trusted findings or affect installation.
Findings are retrieved from configured Nostr event indexes and relays before
filtering results or choosing a publisher. The configured starting point counts as a direct connection.
A publisher cannot endorse its own release for your approval threshold, but a
followed publisher can warn about its own release, for example to recall a build.

An active trusted warning blocks `install` and `update`, even with
`--allow-untrusted` or enough other endorsements. Inspect the signer, note, and
signed event with `haps info PACKAGE --version VERSION --json`; its `warnings`
array uses the same social filter. A deliberate `--allow-warnings` override applies
only to that operation and never lowers the endorsement requirement.

```sh
haps warn RELEASE_EVENT_ID --revoke --note "Finding withdrawn after investigation"
```

Withdrawing leaves a neutral claim: it does not endorse the release. For each
signer and release, the latest signed claim wins across `attest`, `warn`, and
withdrawals. A new endorsement replaces that signer's earlier warning; an old
replayed event cannot restore it. Other signers' findings are unaffected. Warnings
never silently remove or stop an installed app. `rollback` also checks the retained release against the current audit and warning policy.

For discussion applying to a package across versions, use `haps comment`.
Endorsements and install-blocking warnings remain tied to exact release hashes.
Haps 0.1.5 reads a warning as a withdrawn endorsement but does not enforce its
warning policy; readers need 0.1.6 for that.

#### Set up an agent to scan releases

Give the agent its own signing identity and the packages it should scan, then run
it using your scheduler or agent service. Other users can follow its public key
and see its signed findings automatically. It gains no special authority: the same social
filter applies to people and agents.

For example, create a persistent agent profile once (POSIX shell):

```sh
export HAPS_HOME="$HOME/.local/share/haps-scan-agent"
haps identity init
haps identity show
haps search my-app
```

Use that same `HAPS_HOME` in the scheduled job. Back up its signing key and share
only its public key and exported events.

A job should select an exact release with `haps info --json`, inspect that release's
files and source in an isolated test environment, and record the checks performed
and evidence. Pin the result to `release_id`, never a moving package name. Sign an
endorsement only after the declared checks complete; sign a warning for a concrete
finding. A timeout, unavailable scanner, or incomplete analysis is not a pass.

The following shell example uses `jq` and **your own** `scan-release` program.
That program takes the release JSON, verifies it is scanning the referenced
payload, writes a JSON `summary` and matching `release_id`, and exits 0 for a pass,
1 for a finding, or another status for an incomplete scan. Haps does not include a
scanner or scheduler.

```sh
set -eu
haps --non-interactive info PUBLISHER/my-app --version 1.0.0 --json > release.json
release=$(jq -er '.release_id' release.json)
result=0
./scan-release release.json > scan.json || result=$?
# Reject results for a different release or without an evidence summary.
jq -e --arg release "$release" '.release_id == $release and (.summary | type == "string" and length > 0)' scan.json >/dev/null
note=$(jq -er '.summary' scan.json)
case "$result" in
  0) haps attest "$release" --note "$note" --out claim.json --json ;;
  1) haps warn "$release" --note "$note" --out claim.json --json ;;
  *) echo "Scan incomplete; no new claim signed" >&2; exit 1 ;;
esac
```

The signing command publishes its event through the same durable outbox as
package announcements. Readers follow the agent and inspect its exact-release
findings with `haps info`. These scanner vouches do not satisfy the default audit
requirement; only a completed explicit audit with provenance does.
Exports remain useful for offline transfer, but are not required for discovery.
Keep prior findings unless new evidence changes them; use `--revoke` to withdraw
your claim. Include scanner versions, checks and evidence in the note.

An attestation is a signed claim by a person or agent about an exact release, such
as tests run or code audited. It is not a product rating or automatic proof of a
security audit. Haps verifies the signature and scope, not the claimed work.
Social distance is context, not a security guarantee.

### Package and release comments

From Haps 0.1.11, comments, endorsements and warnings publish automatically and
readers retrieve them through Nostr. Signed exports and imports remain available
for offline use. Discovery is bounded; a quiet or unavailable relay does not prove
that there are no findings.

```sh
haps comment hello "Does this support Wayland?"
haps comment hello "This build works here" --release RELEASE_EVENT_ID
haps comment hello "Yes, it does" --reply-to COMMENT_EVENT_ID
haps comments hello
haps comments hello --release RELEASE_EVENT_ID
```

Haps retrieves package and release comments before displaying a thread or replying. Package discussions use the stable package
address across versions and platforms. Release discussions use an exact event ID,
including its target and content manifest. Replies cannot change their root thread.
Events contain plain text and signatures, suitable for reuse by Iris App Store or other
Nostr clients. App-store star ratings, abuse reporting, and moderation beyond local
mutes are not implemented yet.

## One system, several installation environments

The intended scope is cross-platform native apps **and** language packages. Shared
identity, distribution, discovery, comments, and verification belong in Haps core;
dependency solving and environment construction need ecosystem-specific adapters.

| Layer | Responsibility |
| --- | --- |
| Identity and trust | Nostr publisher keys, signed releases, `nostr-social-graph`, attestations, comments |
| Distribution | Hashtree files and indexes, mirrors, eventual Blossom/peer transport |
| Native environment | OS/CPU/ABI selection, app bundles, command exposure, dependencies, rollback |
| Python environment | Python version, wheel tags, markers/extras, isolated environments, build isolation |
| Node environment | Package exports, peer/optional dependencies, workspace and dependency-tree layout |
| Rust environment | Crate versions, features, target dependencies, build scripts, reproducible compiler inputs |
| Iris App Store | Discovery, screenshots, reviews, install/update controls over the same core |

Do not flatten Python, Node, and Rust semantics into one generic version solver.
Import existing manifests and support gradual migration. Using Haps to distribute a
Python/Node/Rust runtime is different from resolving that runtime's library packages.

## Reference implementations and feature comparison

These are design references, not runtime dependencies or code copied into Haps.

| Reference | Features to learn from | Consequence for Haps |
| --- | --- | --- |
| [Homebrew](https://github.com/Homebrew/brew) | Versioned Cellar, install receipts, binary bottles, declarative Casks, native app integration | Keep immutable install slots; add explicit app/command integration rather than arbitrary install scripts |
| [pacman/libalpm](https://gitlab.archlinux.org/pacman/pacman) | Dependency/conflict handling, build vs runtime dependencies, transaction lifecycle, preserved config files | Resolve and validate a whole environment before activation; system-package replacement needs much more than downloading files |
| [aurweb](https://github.com/archlinux/aurweb) | Community recipes, comments, votes, outdated flags, maintainer requests | Add signed feedback and curation with social context; distinguish recipe authors, software authors, and reviewers |
| [Zapstore](https://github.com/zapstore/zapstore) | Nostr app identity, app discovery, APK hash/certificate verification, NIP-22 comments | Reuse comment conventions and investigate software-event interoperability before stabilizing Haps metadata |
| [zsp](https://github.com/zapstore/zsp) | Software events 32267/30063/3063, existing-release import, Blossom uploads, remote/browser signers | Support existing release pipelines and signer choices; avoid requiring a new signing account |
| [uv](https://github.com/astral-sh/uv) | Python projects/tools, locking, environments, dependency resolution | Reference for the Python adapter and reproducibility semantics |
| [pnpm](https://github.com/pnpm/pnpm) | Shared content store, isolated dependency layouts, workspaces | Deduplicate content without losing Node's dependency-resolution behavior |
| [Cargo](https://github.com/rust-lang/cargo) | Feature resolution, lockfiles, registries, build plans | Preserve Cargo manifest semantics and compiler integration when adding a Rust adapter |
| [Nix](https://github.com/NixOS/nix) | Build derivations, input-addressed and content-addressed outputs, dependency closures, binary caches | Keep build recipe identity distinct from output content identity; eventually lock the complete environment |
| [OSTree](https://github.com/ostreedev/ostree) / [Flatpak](https://docs.flatpak.org/en/latest/under-the-hood.html) | Hashed file/tree objects, incremental transfer, retained deployments, atomic upgrades | Closest reference for delivering native application trees; preserve file metadata and activate complete verified deployments |
| [gx](https://github.com/whyrusleeping/gx) | IPFS package hashes, hash-pinned dependencies, language adapters | Closest historical reference for decentralized universal packages; study compatibility costs before replacing language tooling |
| [Tangram](https://github.com/tangramdotdev/tangram) | Content-addressed objects, toolchain lockfiles, reusable build steps, lazy filesystem access | Reference for future reproducible builds and environment composition without eagerly downloading everything |

### Content-addressed systems: what to adopt

**OSTree and Tangram are the strongest additional implementation references.**
OSTree's [object model](https://ostreedev.github.io/ostree/repo/) hashes file content
and filesystem metadata, with separate directory objects. Flatpak uses that model
for apps and runtimes. Haps can use hashtree for the storage while adopting the
discipline of verified, complete deployments and explicit filesystem semantics.
Tangram's [object model](https://www.tangram.dev/docs/objects) includes files,
directories, symlinks, and commands with lazy access; its [build and environment
model](https://www.tangram.dev/) locks toolchains alongside libraries.

Nix is useful for dependency closures, immutable environments, and reproducibility,
but a hash in a store path does **not** always mean a hash of the resulting bytes.
Its [manual distinguishes input-addressed outputs from content-addressed outputs](https://nix.dev/manual/nix/2.30/store/derivation/outputs/).
[Floating content-addressed derivations remain experimental](https://github.com/NixOS/nix/blob/master/doc/manual/source/store/derivation/outputs/content-address.md).
Guix is another useful functional-package-system reference, particularly for
[derivations and fixed-output downloads](https://guix.gnu.org/manual/en/guix.pdf).

gx is especially relevant to Haps's original idea: a universal package layer over
IPFS. Its checked-out upstream tip dates to 2020, so treat it as a historical
design reference. The IPFS developers' [2018 reassessment](https://github.com/ipfs/kubo/issues/5850)
records friction around transitive updates, keeping manifests synchronized, and
compatibility with Go modules. Haps should preserve familiar ecosystem workflows
while introducing a new identity/distribution layer, with exact release and content
pins in future lockfiles.

Even [npm already uses a content-addressable cache](https://docs.npmjs.com/cli/v11/commands/npm-cache/),
and pnpm is a useful reference for shared content storage. The intended Haps
combination is hashtree distribution **and search**, Nostr publisher identities,
social-graph discovery, and signed release attestations. Content hashes verify bytes;
signatures identify who published them; social context informs the user's choice.
Availability still requires retained copies and replication.

## Catalogs and mirrors

Discovery sources are preset or learned from signed announcements. Search uses
those sources automatically and ranks publishers using your social graph. Catalog signatures and package signatures
are checked separately: hosting or indexing a package does not make its host the
package author.

Catalogs, search indexes, and files are content addressed. Copies keep the same
content hashes, so the data can move between servers or be mirrored unchanged.
Keep `catalog.json` and its referenced `blobs/` together. A mirror keeps the
original catalog signer; changing a catalog requires signing a new catalog under
your own key. Use `haps add publisher/package --catalog NAME` to curate original signed
package events in a named catalog.

The reader supports local directories, HTTP(S), mutable `htree://npub/name`
catalogs, and immutable `htree://nhash...` payloads and indexes. Hashtree
reads use `hashtree-client`: an existing local daemon supplies signed root events
through its relay and raw blocks through its shared cache and peer connections.
Without a daemon, the same binary uses the relays and Blossom servers from the
shared Hashtree configuration. No public directory gateway is required.

Haps reads one immutable catalog snapshot as soon as a signed root is available.
Discovery streams available results while response deadlines bound unavailable sources.
Hosting signatures, catalog signatures, publisher pins, block hashes,
and catalog rollback protection remain separate checks. No daemon is started
and no identity is created just to download a package.

`HTREE_CONFIG_DIR` selects the shared configuration. `HTREE_DAEMON_URL` can select
a loopback HTTP endpoint; otherwise the configured server port is used.
`HTREE_PREFER_LOCAL_DAEMON=0` skips the daemon. `HTREE_LOCAL_DAEMON_ONLY=1` disables
external fallback. `NOSTR_RELAYS` overrides standalone relays (comma-separated).
When the shared configuration keeps Hashtree's default relays, Haps also uses
`vault.iris.to`, `relay.primal.net` and `relay.damus.io`, which carry package heads.
An explicit `NOSTR_RELAYS` or a customized relay list is used as given.

Haps keeps verified download caches and installed/rollback files in its own data
directory. Daemon cache eviction is safe: Haps retains the bytes it needs and never
opens the daemon's database or alters pins belonging to another application.

## Protocol and current limits

Legacy directory catalogs, package cards, and releases use kind-30078 app-data events with
`d` tags `haps/catalog/v1`, `haps/package/NAME`, and
`haps/release/NAME/VERSION/TARGET`. Their content and search indexes are Hashtree
CIDs. Package comments use NIP-22 kind 1111 with an `A` root; release comments use
an `E` root. This is not yet Zapstore software-event compatibility.
Package heads use kind 32267; event catalogs use the native Hashtree Nostr index
and kind-30064 root events described below.

Release attestations use the shared [fact-event format](https://git.iris.to/#/npub1xdhnr9mrv47kkrn95k6cwecearydeh8e895990n3acntwvmgk2dsdeeycm/nostr-social-graph/nips/fact-events.md?g=):
kind `37368`, empty content, and the exact release event hash in both
`["i", "<hash>", "subject"]` and `["d", "<hash>"]`. Required facts are
`type=haps_release_attestation`, `schema=1`, `approved=true|false`, and a `note`.
An optional `warning=true|false` defaults to false for older events; approval and
a warning cannot both be true. An explicit audit also carries one `audit` fact
containing JSON evidence with `schema="haps.audit.v1"`, `method`, `provenance`,
`binary_match`, and optional `reviewer` metadata. Only valid explicit audit
evidence satisfies the install threshold; legacy approvals remain vouches.
New snapshots include millisecond metadata; Haps compares timestamp, milliseconds,
then event ID as defined by the shared helpers. `warn` writes `approved=false` and
`warning=true`; `--revoke` writes both false.
Each signer counts at most once per release, regardless of how many copies are
imported. One signer cannot replace another's decision.

Existing kind-30078 `haps/attestation/RELEASE_ID` events remain readable and share
the same signer/release slot with new snapshots. They use their second timestamp
when compared with new snapshots; an exact time tie prefers the fact snapshot.
Legacy-only ties retain the original ordering. Older Haps versions cannot read
the new format. Other fact profiles, identity links, ratings, and disputes do not
authorize installation. Signatures prove authorship, not the claimed testing or
audit work.

Discovery pins package locations to the signed publisher identity. Saved sequence/event checkpoints
reject older catalogs and changes at an already-seen sequence. This cannot prove
global freshness or prevent a first-time reader receiving an old signed snapshot.
Installed publisher identities and release IDs remain pinned. Missing or corrupt
data is an error, not an empty search result or successful installation.

Remaining work, in order:

1. Live Nostr discovery/comment subscriptions and Blossom replication using the
   existing Hashtree transport/resolver libraries; stable software-event interoperability.
2. Native integration: safe preservation of symlinks and executable metadata,
   broader platform signing/quarantine coverage, installer formats, user command launchers,
   system-library dependencies, garbage collection, and transactional environment locks.
3. Richer Iris App Store metadata, screenshots, reviewer context, reports,
   and package/release discussion over this core.
4. Python, Node, and Rust adapters with their own compatibility and resolution tests.

Current payloads support regular files only: symbolic links, special files, extended
attributes, and installer packages are rejected or unsupported. Desktop OS
integration includes Linux launchers, the optional Omarchy menu, macOS app
launching, and Windows Start Menu registration.
Only bundles whose required files and metadata fit this format can be published;
verify each installed macOS bundle with `codesign --verify --deep --strict`.
Installed native code is not sandboxed by Haps. Build commands use the containment
described above unless you explicitly select host execution. Ordinary binary
installation runs no build or install hooks. `rollback` restores a retained local
version only after checking its current audit and warning policy.

## Package discovery and event catalogs

A package is identified by its publisher and name. Haps queries signed Nostr
package events by kind **32267**, publisher, and `d` tag. The current package
head names exact release event IDs, versions, platforms, and an immutable
Hashtree payload root. Installation verifies the original release signature and
file hashes; it does not need a mutable catalog root for these package heads.
Existing catalog-location announcements and signed directory catalogs remain
readable for compatibility.

The same event filters query Hashtree-backed Nostr indexes and relays. Verified
batches arrive independently; one slow source does not hold up another's
results. Search starts with the existing discovery cache, then updates packages
and social trust as responses arrive. `haps search --json --stream QUERY` emits
one full result array per update. Duplicates are merged and addressable events
use newest timestamp/lowest-event-ID ordering. Connections are shared across
discovery, trust, and feedback queries. EOSE ends a relay's current response,
not a mandatory waiting period or proof of global completeness. Unavailable
sources are reported; a quiet relay cannot establish that a package does not exist.
After all relays but one have answered, the last relay gets one more second, so a
relay that never sends EOSE does not hold each lookup until its deadline.
Index reads share the lookup's short response deadline (three seconds by default),
including their background reader. A stalled index cannot keep a command waiting
for the longer package-download timeout; verified results from other sources remain usable.
Release metadata and legacy catalog lookups use the same short deadline. Legacy
catalogs are read concurrently, so their timeouts do not accumulate one by one.
Snapshot searches share one three-second network budget across queued sources
and follow-up queries, then return the verified results available so far.
Streaming searches continue delivering updates. Cancelling a query also stops
its background index readers.

Your catalog is an ordinary `hashtree-nostr` event index containing a selected
collection of original signed events, separate from
your browsing cache and installed-package list. Add your own staged package:

```sh
haps add haps.toml --payload stage
haps catalog show
haps catalog publish
```

`add` creates a local Haps publishing identity if none is configured. It signs
the staged release and adds it to the `default` catalog. It does not upload,
install, or execute the package. `catalog publish` uploads content, exports the
selected Nostr event index, and announces its immutable address. Publication
uses the existing `htree` helper, included in the Haps bundle.

Ordinary package and catalog publishes skip the Git history download. Haps
checks the signed release metadata and skips source tags for exact release IDs
already in the publisher's current listing. For other releases with
`htree://` source, Haps pushes locally available commits owned by the publisher
to `refs/tags/haps-source/<commit>`. A failed push stops publication. The URL
must identify the owner by public key. Haps leaves branches, existing tags and
uncommitted files alone.

Run these commands from the source repository when publishing local commits.
`import-release --publish` uses the repository containing its release config.
An ordinary publish can succeed without a local checkout, so its success alone
does not establish that the source is retrievable. Use
`import-release --publish-source` to push and verify the configured release
from an empty cache. It also checks other publishers' sources read-only.

For a full catalog check, pass `--verify-source` to `haps publish` or
`haps catalog publish`. Haps checks every retained source revision in one
fresh clone per Hashtree repository. A failed check stops the upload.

Source pushes prefer the qualified bundled Git helper. Separately installed
helpers must match a pinned companion binary or report the
`complete-blob-dag-v1` publication capability. Unsupported helpers stop
publication before any source refs change. Source reading retains its existing
helper compatibility.

You can also curate other publishers' packages without changing their signatures:

```sh
haps add npub1.../editor --catalog favorites
haps catalog show favorites
haps catalog publish favorites
haps catalog remove npub1.../editor --catalog favorites
```

Repeat `add` to refresh a curated package's records. Removing a selection affects
future publications of that catalog; it does not uninstall the package or revoke
the original publisher's release. Publishing shares the selected events, not
private identity keys, browsing history, or installed-package receipts.

Catalog roots use ordinary signed Hashtree kind-30064 events with `l=hashtree`,
`hash`, optional `key`, and `d=nostr-event-index` for general indexes. Haps publishes
curated collections under `nostr-event-index/<name>`, including `/default`, so
they do not replace an existing general archive. No Haps-specific `index.json`
wrapper is required. Haps can query mixed Nostr indexes maintained by existing
Hashtree indexers; it filters for package events itself. Root announcements and
signed follow/mute records are queried through the same `nostr-pubsub` router,
using known indexes and relays. Catalogs from known people up to two follow hops
away are discovered with bounded author queries. Muted and overmuted owners are excluded. The social graph
filters and ranks package publishers; an index owner's signature does not grant installation
trust to the packages they collect.

```sh
haps catalog discover
haps catalog list
haps search editor
# Explicitly include another signed index:
haps catalog add community htree://npub1.../nostr-event-index --author npub1...
```

Search combines configured indexes, socially discovered indexes, the local event
cache, and available relays. `--no-defaults` stays offline unless networking is
explicitly configured. The shared Hashtree daemon is used when available;
`NOSTR_RELAYS` selects standalone relays. Failed publications remain in a durable
outbox until a relay acknowledges them; retry with `haps sync`.

The existing public Haps index remains a discovery preset. Its configured
worker refreshes roughly every 30 minutes and retains up to 2,048 recent
records; it is not a complete directory. The advanced `haps index build --out
package-index` command still exports a broad discovery-cache index for workers.
For personal curation, use `haps add` and `haps catalog publish` instead.
Older directory-based Haps indexes remain readable for compatibility.

For a dedicated Linux worker, `scripts/index-worker.py` refreshes and publishes
only changed indexes, retries failed uploads, refuses empty publications and
stops at a time, storage or free-space limit. The example units in
`integrations/systemd/` use a separate service account, 25% of one CPU, 256 MiB
RAM, a 90-second deadline, a 128 MiB state budget and a 30-minute cadence. They
are templates, not an enabled service. Set up the worker identity, networking
and executable paths before a single manual canary run; enable the timer only
after measuring its effect. A process limit does not bound work delegated to a
shared Hashtree daemon.
If the local daemon does not carry package announcements, set
`HTREE_PREFER_LOCAL_DAEMON=false` for the worker to query its configured relays
directly. Give publication its own `HTREE_CONFIG_DIR`, identity and storage.

## Development checks

```sh
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

The regular suite uses temporary identities, repositories and homes, with loopback
relays and HTTP servers. It covers announcement retries, publisher discovery,
signed shared indexes and an install by `npub/package` without a registered catalog.
The two-user CLI test packs and publishes as one identity, then searches by name,
installs and runs the package as another identity with an empty discovery cache.
It uses a local relay and blob server; only the external `htree` upload helper is
substituted, and no publisher keys, catalogs or caches are given to the reader.
A three-user relay test covers discovery, comments and replies, socially filtered
endorsements and warnings, installation blocking, and revoked findings without
manual event imports. A separate opt-in `tests/public_discovery_e2e.py` runs the
publisher and reader in different disposable containers against public relays
and Hashtree; its public proof file contains no secret keys or catalog URL. The `review` and
`read-feedback` roles extend that check to three users, checking remote comments,
socially relevant warnings and installation blocking. Run each role in a fresh
container with Haps installed; pass only the previous role’s JSON output on stdin.

CI additionally installs **Iris Chat, Iris Drive and Nostr VPN from the public
catalog** on Apple silicon macOS and x86-64 Linux. This downloads the actual signed
releases into an isolated home, verifies the executable and receipt, checks macOS
code signatures and Linux desktop launchers, then removes the temporary install.
It does not launch the apps or prove that their platform dependencies are present.
Windows has native installer/lifecycle tests; these example packages do not yet
have Windows releases in the catalog.

Run the public-network smoke test **inside a VM, container, or CI runner**, never
on a personal desktop (Iris Chat alone by default):

```sh
HAPS_TEST_ISOLATED=1 cargo test --locked --test published_apps -- --ignored --nocapture
HAPS_TEST_ISOLATED=1 HAPS_TEST_APPS=iris-chat,iris-drive,nostr-vpn cargo test --locked --test published_apps -- --ignored --nocapture
```

Public catalog or transport outages fail this acceptance check. A signed release
without a trusted audit must first be blocked without creating an installation.
The test then uses `--allow-unaudited` for one operation in its disposable home
to check the actual payload, executable, receipt, and applicable platform
signature or launcher.
This bypass creates no audit and does not change the default installation policy.
Ordinary `cargo test` remains independent of public services.

The catalog and installation instructions at <https://appstore.iris.to> live in
`catalog-web/`. Its build includes the release installer from
`website/public/install.sh` at `/install.sh`. See [the catalog README](catalog-web/README.md)
for build and deployment instructions. The legacy domain redirects to the catalog
and still serves existing installer requests directly.

Package input manifests and upstream archive checksums live in `packages/`.

### Binary releases

`.github/workflows/release.yml` builds native archives on five platforms from an
existing stable version tag. It requires green Linux/macOS/Windows CI for that
exact commit, checks the crate version against the tag, then extracts each archive
and tests publishing, installing, and running its binary before creating a GitHub
release. Binaries are built once and promoted unchanged to every download channel.

CI and binary releases install Rust/Cargo 1.99.1 from the native archives pinned
by SHA-256 in `scripts/build-inputs.json`; verification precedes extraction and
execution. The compiler lives under the normal `.rustup/toolchains` directory,
which the existing source-build isolation exposes read-only. On macOS, setup
links the bundled LLVM library into the object-copy helper's relative library
path and checks that the helper starts without rustup's library environment.
Workflow actions
use full commits. Builds use default Cargo features,
`--release --locked`, and the selected native target. The five release targets
are Linux GNU x86_64/aarch64, macOS x86_64/aarch64, and Windows x86_64 MSVC.
Linux release runners use Ubuntu 22.04 and its preinstalled GNU linker/glibc;
macOS uses Xcode/Apple SDKs on standard macOS 15 ARM or macOS 15 Intel with
`MACOSX_DEPLOYMENT_TARGET=11.0`; Windows uses the preinstalled Visual Studio/MSVC
and Windows SDK on Windows Server 2025. Git, Python 3 (with tar extraction
filters), Bash, curl, archive tools, and the platform C toolchain must already be
installed. Ubuntu's source-check job additionally requires Python 3.11+.
Runner OS images and system libraries are external prerequisites, recorded in
the hosted job logs; this does not claim bit-for-bit OS or compiler bootstrapping.

Each binary-release job has a 35-minute deadline. Native builds use two Cargo
workers, disable incremental compilation, and clear compiler wrappers and flags.
On Windows, Cargo's cache, temporary files, and the pinned compiler share the runner's work drive. Before input acquisition,
compilation, packaging, artifact transfers, and indexing, capacity checks require
20 GiB free reserve on every output filesystem, plus the phase's planned growth,
2 GiB for background writers, and 1 GiB response margin. The build entry plan is
12 GiB: 4 GiB for authenticated Rust extraction and installation overlap, plus
8 GiB for Cargo caches/targets, helper downloads, archive creation and the
temporary extraction, signed package and installed payload copies. Source-helper
staging and cold history share a 4 GiB plan; the publisher also allows 4 GiB for
all five artifacts, overlapping download/extraction copies, indexing and upload
scratch. Fresh checks precede each phase and record each job's final boundary.
These are phase observations and planning allowances, not continuous quotas or
free-space guarantees. A failed check stops the job without deleting runner data.

Linux CI uses Ubuntu 24.04 with its existing AppArmor parser and runtime libraries.
Its two additional test-tool packages are hash-pinned and installed without
downloading dependencies. The Arch acceptance container is pinned by digest;
fixed repository database hashes pin the downloaded package versions and
checksums, which pacman verifies without refreshing the databases. These are CI
setup steps. The canonical `haps.toml` source-build recipe installs no privileged
host prerequisites and uses the caller's preinstalled Rust/Python tools and
explicit build permissions. Different tools or system libraries can produce a
different local payload; only Haps's complete payload comparison establishes a
published-binary match.

After bumping the version (`python3 scripts/release.py bump --version X.Y.Z`), committing, pushing `master`, and waiting for CI:

```sh
python3 scripts/bundle.py --target "$(haps target)" --destination work/release-helpers
git tag vX.Y.Z
PATH="$PWD/work/release-helpers/libexec:$PATH" git push origin master
git push github vX.Y.Z
gh workflow run release.yml --repo mmalmi/haps -f tag=vX.Y.Z
# Once the workflow succeeds, mirror its exact assets using the maintainer's htree identity:
python3 scripts/publish-hashtree-release.py --tag vX.Y.Z --expected-root VERIFIED_RELEASES_ROOT_CID --expect-listing-head CURRENT_HAPS_LISTING_EVENT_ID
```

To pin bulk uploads to a specific origin, put its URL in a JSON array in
`~/.config/haps/release-write-servers.json` on the publishing machine. The
mirror checks the selected htree profile before downloading or uploading. Its
`[blossom].write_servers` must match that array and its legacy `servers`
list must be empty. Configure public readback endpoints in `read_servers`.
This optional check uses Python 3.11 or newer.

GitHub release workflow first cold-fetches the tagged commit from the configured
Hashtree source and refuses to publish binaries if its history is incomplete.
The `origin` push above uses the checksum-pinned Git helper to upload source
through this repository's Hashtree remote.
Resolve and verify the current `releases/haps` root before mirroring; the
`--expected-root` check protects existing release history. The mirror command
verifies asset sizes/checksums and the tag's source commit,
publishes and cold-fetches its source through `haps import-release --publish-source`,
then uses `htree release publish` to retain previous versions and move `latest`.
The publisher requires `gh`, `htree`, Python 3.11+, and the release identity already
configured locally. Crates.io publication and website deployment remain separate
steps after their checks. Never replace the files behind an existing release tag.

Installer checks can be run without downloading or executing public binaries:

```sh
python3 scripts/run-python-tests.py --exclude omarchy_test.py
# Optional full terminal audit/rebuild/install with an installed, signed-in agent:
HAPS_LIVE_AUDIT=1 python3 -m unittest discover -s tests -p audit_live_test.py
actionlint .github/workflows/release.yml .github/workflows/ci.yml
```
