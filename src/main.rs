mod cli_audit;
mod cli_catalogs;
mod cli_dependencies;
mod cli_hash;
mod cli_install;
mod cli_repair;
mod cli_search;
mod cli_source;

use anyhow::{Context, Result, ensure};
use clap::{Args, Parser, Subcommand};
use haps::comments::{self, Comments, Scope};
use haps::{
    discovery::{Announcement, Discovery},
    install::{
        Installation, ensure_public_key, list_local_signing_keys, load_keys,
        load_local_publish_config, load_local_publish_config_in, resolve_publisher_keys,
        save_local_git_publisher,
    },
    model::*,
    repository::{Repository, Snapshot},
    trust::{Trust, attest_at, warn_at},
};
use nostr::{Event, EventBuilder, EventId, Keys, Kind, Tag, Timestamp};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Arc,
};

#[derive(Parser)]
#[command(version, about = "Haps — Hashtree Package System")]
struct Cli {
    #[arg(long, global = true, env = "HAPS_HOME")]
    home: Option<PathBuf>,
    /// Start a fresh configuration without discovery presets or a trust seed.
    #[arg(long, global = true, env = "HAPS_NO_DEFAULTS")]
    no_defaults: bool,
    /// Never prompt; require publisher/name when installing a package.
    #[arg(long, global = true, env = "HAPS_NON_INTERACTIVE")]
    non_interactive: bool,
    /// Show detailed transport and source diagnostics on stderr.
    #[arg(long, global = true, env = "HAPS_VERBOSE")]
    verbose: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Args)]
struct ClaimArgs {
    /// Release event ID, or publisher/package with --version.
    release: String,
    /// Required with a package name. Uses this machine's platform by default.
    #[arg(long)]
    version: Option<semver::Version>,
    /// Select another platform when using a package name and --version.
    #[arg(long, requires = "version")]
    target: Option<String>,
    #[arg(long)]
    note: String,
    /// Explicitly record a completed audit of this exact release.
    #[arg(long, requires = "provenance", conflicts_with = "revoke")]
    audited: bool,
    /// State how the binary relates to reviewed source, including unverified claims.
    #[arg(long, requires = "audited")]
    provenance: Option<String>,
    /// Withdraw your previous claim without endorsing or warning.
    #[arg(long)]
    revoke: bool,
    #[arg(long)]
    out: Option<PathBuf>,
    /// Emit the signed event as JSON and never prompt.
    #[arg(long)]
    json: bool,
}

#[derive(Args, Clone, Default)]
struct BuildExecutionArgs {
    /// Allow build downloads and access to host/local-network services; files remain isolated.
    #[arg(long, conflicts_with = "allow_host_build")]
    allow_build_network: bool,
    /// Run a trusted build with full host permissions and environment, without isolation.
    #[arg(long)]
    allow_host_build: bool,
}

impl BuildExecutionArgs {
    fn execution(&self) -> haps::build::sandbox::Execution {
        haps::build::sandbox::Execution {
            allow_host: self.allow_host_build,
            allow_network: self.allow_build_network,
        }
    }
}

#[derive(Args, Clone, Default)]
struct AuditReviewArgs {
    /// Reviewer: codex, claude, or manual (defaults to your audit settings).
    #[arg(long)]
    audit_agent: Option<String>,
    /// Request a model and record it in the signed audit evidence.
    #[arg(long)]
    audit_model: Option<String>,
    /// Publish this audit, overriding the saved preference for this operation.
    #[arg(long, num_args = 0..=1, default_missing_value = "true")]
    publish_audit: Option<bool>,
    #[command(flatten)]
    build_execution: BuildExecutionArgs,
}

#[derive(Args)]
struct AuditCheckArgs {
    /// Local Git repository path to check (defaults to current directory).
    #[arg(default_value = ".")]
    path: PathBuf,
    /// Select an additional package declared in the project manifest.
    #[arg(long)]
    package: Option<String>,
    /// Manifest path inside the repository (defaults to haps.toml, then haps-build.toml).
    #[arg(long)]
    recipe: Option<String>,
    /// Compare the rebuilt output against this staged payload directory.
    #[arg(long)]
    payload: Option<PathBuf>,
    /// Fail if --payload differs from the rebuilt output.
    #[arg(long, requires = "payload")]
    require_match: bool,
    /// Run only the source review without executing the build recipe.
    #[arg(long, conflicts_with = "payload")]
    no_build: bool,
    #[arg(long)]
    audit_agent: Option<String>,
    #[arg(long)]
    audit_model: Option<String>,
    #[command(flatten)]
    build_execution: BuildExecutionArgs,
    /// Emit JSON and never prompt.
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct AuditPrepareArgs {
    package: String,
    #[arg(long)]
    version: Option<semver::Version>,
}

#[derive(Args)]
struct AuditFinishArgs {
    session: String,
    #[arg(long)]
    note: String,
    /// Name of the external reviewer, recorded as user-supplied metadata.
    #[arg(long, default_value = "manual")]
    reviewer: String,
    /// Model used by the external reviewer (user-supplied, not verified).
    #[arg(long)]
    model: Option<String>,
    #[arg(long, num_args = 0..=1, default_missing_value = "true")]
    publish: Option<bool>,
    #[command(flatten)]
    build_execution: BuildExecutionArgs,
}

#[derive(Args)]
struct AuditSettingsArgs {
    #[arg(long)]
    agent: Option<String>,
    #[arg(long)]
    model: Option<String>,
    #[arg(long)]
    publish: Option<bool>,
}

#[derive(Subcommand)]
enum AuditAction {
    /// Self-audit a local Git checkout before releasing so consumer audits pass.
    Check(Box<AuditCheckArgs>),
    /// Optionally repair a failed audit, review the fork, and publish under your own key.
    Repair {
        #[command(subcommand)]
        action: Box<RepairAction>,
    },
    /// Clone pinned source to a private directory for a person or external agent.
    Prepare(AuditPrepareArgs),
    /// Approve your completed source review, rebuild, and require a binary match.
    Finish(Box<AuditFinishArgs>),
    /// Show or set review and publication defaults. Use --model default to clear it.
    Settings(AuditSettingsArgs),
}

#[derive(Args)]
struct RepairPrepareArgs {
    /// Retained audit directory or audit-failure.json printed by a failed audit.
    failed: PathBuf,
}

#[derive(Args)]
struct RepairBuildArgs {
    session: String,
    /// Fork Git URL. Use a public https:// or htree:// URL before publication.
    #[arg(long)]
    repository: String,
    #[arg(long)]
    rev: String,
    /// Public summary of the fix, included in signed audit evidence.
    #[arg(long)]
    note: String,
    #[arg(long)]
    audit_agent: Option<String>,
    #[arg(long)]
    audit_model: Option<String>,
    #[command(flatten)]
    build_execution: BuildExecutionArgs,
}

#[derive(Args)]
struct RepairPublishArgs {
    session: String,
    /// Stable Hashtree publication name for this package's repaired versions.
    #[arg(long)]
    name: String,
}

#[derive(Args)]
struct RepairFixShareArgs {
    /// Branch name to commit the fix onto inside the repair checkout.
    #[arg(long)]
    branch: Option<String>,
    /// Push the committed fork to a public Hashtree URL (htree://npub1.../<repo>) or repo name under your htree user.
    #[arg(long, value_name = "URL_OR_REPO")]
    push_htree: Option<String>,
    /// Open a NIP-34 pull request against an htree:// upstream after pushing the fork.
    #[arg(long, requires = "push_htree")]
    open_pr: bool,
    /// Install the locally built, re-audited package after the build succeeds.
    #[arg(long)]
    install: bool,
    /// Publish the repaired package under your key using this stable Hashtree name (requires --push-htree).
    #[arg(long, requires = "push_htree")]
    publish: Option<String>,
}

#[derive(Args)]
struct RepairFixArgs {
    session: String,
    /// Coding agent that edits the prepared checkout (codex or claude).
    #[arg(long)]
    agent: Option<String>,
    #[arg(long)]
    model: Option<String>,
    /// Public summary override for the fix (defaults to the agent's summary).
    #[arg(long)]
    note: Option<String>,
    /// Independent reviewer for the fresh post-repair audit (codex, claude, or manual).
    #[arg(long)]
    audit_agent: Option<String>,
    #[arg(long)]
    audit_model: Option<String>,
    /// Allow attempting repair even when the prior audit marked the package malicious or unrepairable.
    #[arg(long)]
    force: bool,
    #[command(flatten)]
    share: RepairFixShareArgs,
    #[command(flatten)]
    build_execution: BuildExecutionArgs,
}

#[derive(Subcommand)]
enum RepairAction {
    /// Preserve a failed report and create an editable checkout. Does not run package code.
    Prepare(RepairPrepareArgs),
    /// Run a coding agent on a prepared repair checkout, commit, re-audit, and build locally.
    Fix(Box<RepairFixArgs>),
    /// Review a new pinned fork and build a locally signed package without installing.
    Build(Box<RepairBuildArgs>),
    /// Share the latest successfully reviewed repair and its audit under your key.
    Publish(RepairPublishArgs),
}

#[derive(Args, Default)]
struct ReleaseMetaArgs {
    /// Display or calendar release tag (e.g. v2026.12.15.2) recorded in haps/release-meta-v1.
    #[arg(long)]
    release_tag: Option<String>,
    /// Release channel name (e.g. stable, beta) recorded in haps/release-meta-v1.
    #[arg(long)]
    channel: Option<String>,
    /// UTF-8 release notes file (up to 8 KiB) recorded in haps/release-meta-v1.
    #[arg(long)]
    notes_file: Option<PathBuf>,
    /// Optional single-file OS installer asset to pack alongside this release (repeatable).
    #[arg(long = "asset", value_name = "PATH")]
    assets: Vec<PathBuf>,
}

impl ReleaseMetaArgs {
    fn into_input(self, target: &str) -> Result<Option<haps::repository::ReleaseMetaInput>> {
        let notes = match self.notes_file {
            Some(path) => Some(read_text(&path)?),
            None => None,
        };
        let mut assets = Vec::with_capacity(self.assets.len());
        for path in self.assets {
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .context("release asset path has no valid file name")?
                .to_string();
            assets.push(haps::repository::ReleaseAssetInput {
                name,
                path,
                kind: None,
                targets: vec![target.to_string()],
                executable: None,
            });
        }
        let input = haps::repository::ReleaseMetaInput {
            tag: self.release_tag,
            channel: self.channel,
            notes,
            published_at: None,
            min_version: None,
            assets,
        };
        Ok((!input.is_empty()).then_some(input))
    }
}

#[derive(Args)]
struct AddArgs {
    package: String,
    /// With a manifest path, sign a release from this staged directory.
    #[arg(long)]
    payload: Option<PathBuf>,
    /// Managed catalog name (defaults to local `git config haps.catalog`, else "default").
    #[arg(long)]
    catalog: Option<String>,
    /// Use an existing publisher key without changing the local identity.
    #[arg(long, env = "HAPS_KEY_FILE")]
    key_file: Option<PathBuf>,
    #[command(flatten)]
    release_meta: ReleaseMetaArgs,
}

#[derive(Args)]
struct PackArgs {
    manifest: PathBuf,
    #[arg(long)]
    package: Option<String>,
    #[arg(long)]
    target: Option<String>,
    #[arg(long)]
    payload: PathBuf,
    #[arg(long)]
    out: PathBuf,
    #[arg(long, env = "HAPS_KEY_FILE")]
    key_file: Option<PathBuf>,
    #[command(flatten)]
    release_meta: ReleaseMetaArgs,
}

#[derive(Args)]
struct ManifestArgs {
    path: PathBuf,
    #[arg(long)]
    package: Option<String>,
    #[arg(long)]
    target: Option<String>,
}

#[derive(Args)]
struct PublishArgs {
    /// Wrap the public catalog in CHK encryption (default; kept for compatibility).
    #[arg(long, conflicts_with = "unencrypted")]
    encrypted: bool,
    /// Upload the catalog as raw plaintext blocks instead of default CHK encryption.
    #[arg(long, conflicts_with_all = ["encrypted", "compress"])]
    unencrypted: bool,
    /// Compress compressible encrypted leaf chunks with raw DEFLATE (suite 03; default when encrypted).
    #[arg(long, conflicts_with_all = ["unencrypted", "no_compress"])]
    compress: bool,
    /// Upload encrypted CHK blocks without raw DEFLATE leaf compression (suite 01).
    #[arg(long, conflicts_with = "compress")]
    no_compress: bool,
    /// Fetch and hash every catalog block from this HTTPS origin before announcing packages.
    #[arg(long, value_name = "HTTPS_ORIGIN")]
    verify_cdn: Option<reqwest::Url>,
    /// Verify the full Git history of locally packaged Hashtree sources before upload.
    #[arg(long)]
    verify_source: bool,
    /// Require a specific signed listing for a package in this catalog before upload (repeatable).
    #[arg(long, value_name = "EVENT_ID")]
    expect_listing_head: Vec<nostr::EventId>,
    #[arg(value_name = "DIRECTORY")]
    catalog: PathBuf,
    /// Hashtree name to create or update under your hosting identity.
    #[arg(long)]
    name: String,
    /// Catalog publisher's signing key (defaults to the local Haps identity or matching ~/.hashtree/keys entry).
    #[arg(long, env = "HAPS_KEY_FILE")]
    key_file: Option<PathBuf>,
}

#[derive(Args)]
pub(crate) struct BuildArgs {
    pub(crate) repository: String,
    #[arg(long)]
    pub(crate) rev: String,
    /// Manifest inside the source (defaults to haps.toml, then haps-build.toml).
    #[arg(long)]
    pub(crate) recipe: Option<String>,
    /// Reviewed local manifest for third-party packaging.
    #[arg(long, conflicts_with = "recipe")]
    pub(crate) recipe_file: Option<PathBuf>,
    /// Select an additional package declared in the project manifest.
    #[arg(long)]
    pub(crate) package: Option<String>,
    /// Run the recipe in a build sandbox, with network access disabled by default.
    #[arg(long)]
    pub(crate) execute: bool,
    /// Install the locally signed build after it succeeds.
    #[arg(long, requires = "execute")]
    pub(crate) install: bool,
    #[command(flatten)]
    pub(crate) audit_review: AuditReviewArgs,
    /// Share the passing source scan after a successful build and installation.
    #[arg(long, requires = "install")]
    pub(crate) attest_scan: bool,
}

#[derive(Args)]
pub(crate) struct SearchArgs {
    pub(crate) query: String,
    /// Emit one JSON array and never prompt.
    #[arg(long)]
    pub(crate) json: bool,
    /// Emit complete verified JSON result snapshots as sources respond.
    #[arg(long, requires = "json")]
    pub(crate) stream: bool,
    /// Finish a streaming search after this network observation window.
    #[arg(long, requires = "stream", value_parser = clap::value_parser!(u64).range(1..=120))]
    pub(crate) wait_seconds: Option<u64>,
}

#[derive(Args)]
struct InfoArgs {
    package: String,
    #[arg(long)]
    version: Option<semver::Version>,
    /// Emit JSON and never prompt.
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
pub(crate) struct InstallArgs {
    pub(crate) package: String,
    /// Select a package when an immutable hash contains several packages.
    #[arg(long = "select", value_name = "PUBLISHER/NAME")]
    pub(crate) select_package: Option<String>,
    /// Build and install reviewed source instead of downloading the publisher's binary.
    #[arg(long, conflicts_with = "allow_unaudited")]
    pub(crate) from_source: bool,
    /// Use a local haps.toml for the source build.
    #[arg(long, requires = "from_source")]
    pub(crate) recipe_file: Option<PathBuf>,
    #[arg(long)]
    pub(crate) version: Option<semver::Version>,
    /// Require this exact signed release event (for selections from a live list).
    #[arg(long = "release")]
    pub(crate) release_id: Option<EventId>,
    #[arg(long)]
    pub(crate) allow_untrusted: bool,
    /// Override trusted release warnings for this operation only.
    #[arg(long)]
    pub(crate) allow_warnings: bool,
    /// Require this many explicit audits (at least one unless explicitly bypassed).
    #[arg(long, default_value_t = 1)]
    pub(crate) require_attestations: usize,
    /// Skip this audit. At the default threshold, unaudited releases can keep updating without audits.
    #[arg(long, conflicts_with_all = ["audit", "audit_agent", "audit_model", "publish_audit"])]
    pub(crate) allow_unaudited: bool,
    /// Audit source and build it; install matching published bytes or the reviewed local output.
    #[arg(long)]
    pub(crate) audit: bool,
    #[command(flatten)]
    pub(crate) audit_review: AuditReviewArgs,
    /// Emit JSON and never prompt.
    #[arg(long)]
    pub(crate) json: bool,
}

#[derive(Args)]
struct ArtworkArgs {
    url: String,
    edge: u32,
    #[arg(long)]
    avatar: bool,
}

#[derive(Args)]
struct UpdateArgs {
    package: String,
    /// Inspect the installed and newest observed release without changing the installation.
    #[arg(long, requires = "json", conflicts_with_all = ["audit", "allow_unaudited", "allow_warnings"])]
    check: bool,
    /// Require that the newest observed release matches the one selected.
    #[arg(long = "release")]
    release_id: Option<EventId>,
    /// Require this signed release to still be installed.
    #[arg(long)]
    if_current: Option<EventId>,
    #[arg(long)]
    allow_untrusted: bool,
    /// Override trusted release warnings for this operation only.
    #[arg(long)]
    allow_warnings: bool,
    /// Skip this audit. At the default threshold, unaudited releases can keep updating without audits.
    #[arg(long, conflicts_with_all = ["audit", "audit_agent", "audit_model", "publish_audit"])]
    allow_unaudited: bool,
    #[arg(long)]
    audit: bool,
    #[command(flatten)]
    audit_review: AuditReviewArgs,
    /// Emit JSON and never prompt.
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct SecurityArgs {
    /// Enable scans using a local Semgrep rules file; its contents are pinned.
    #[arg(long, conflicts_with = "disable")]
    rules: Option<PathBuf>,
    /// Semgrep executable (defaults to semgrep on PATH).
    #[arg(long, requires = "rules")]
    scanner: Option<PathBuf>,
    /// Disable the scan requirement, retaining private reports.
    #[arg(long)]
    disable: bool,
}

#[derive(Args)]
struct RunArgs {
    package: String,
    #[arg(long)]
    command: Option<String>,
    #[arg(last = true)]
    args: Vec<String>,
}

#[derive(Args)]
struct CommentArgs {
    package: String,
    text: String,
    /// Target an exact release event ID instead of the whole package.
    #[arg(long)]
    release: Option<String>,
    #[arg(long)]
    reply_to: Option<String>,
    /// Also export the signed comment to a file.
    #[arg(long)]
    out: Option<PathBuf>,
}

#[derive(Args)]
struct StartingPointArgs {
    public_key: Option<String>,
    #[arg(long, conflicts_with = "public_key")]
    clear: bool,
}

#[derive(Args)]
struct LinkArgs {
    package: String,
    #[arg(long)]
    bin_dir: Option<PathBuf>,
}

#[derive(Args)]
struct PathArgs {
    package: String,
}

#[cfg(target_os = "linux")]
#[derive(Args)]
struct OmarchyArgs {
    /// Remove only the menu entries installed by Haps.
    #[arg(long)]
    remove: bool,
    /// Open the terminal package picker without changing desktop menus.
    #[arg(long, conflicts_with = "remove")]
    menu: bool,
}

#[derive(Args)]
struct ListArgs {
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct RollbackArgs {
    package: String,
    /// Skip this audit. At the default threshold, unaudited releases can keep updating without audits.
    #[arg(long)]
    allow_unaudited: bool,
}

#[derive(Args)]
struct RemoveArgs {
    package: String,
    /// Remove only if this signed release is still installed.
    #[arg(long)]
    if_current: Option<EventId>,
}

#[derive(Args)]
struct FollowArgs {
    public_key: String,
    #[arg(long)]
    export: Option<PathBuf>,
}

#[derive(Args)]
struct ImportArgs {
    events: PathBuf,
}

#[derive(Args)]
struct CommentsArgs {
    package: String,
    #[arg(long)]
    release: Option<String>,
}

#[derive(Subcommand)]
enum Command {
    /// Prepare an external audit, complete it, or configure audit defaults.
    Audit {
        #[command(subcommand)]
        action: Box<AuditAction>,
    },
    /// Show, replace, or disable the local social-graph starting point.
    StartingPoint(StartingPointArgs),
    /// Create or use a Nostr publishing identity. No account registration.
    Identity {
        #[command(subcommand)]
        action: IdentityAction,
    },
    /// Give a publisher a local name, such as alice/package.
    Alias {
        #[command(subcommand)]
        action: AliasAction,
    },
    /// Show this machine's package target.
    Target,
    /// Create a package manifest for a staged binary or macOS app.
    Init(haps::init::InitArgs),
    /// Add a staged package or another publisher's package to your event catalog.
    Add(AddArgs),
    /// Maintain and discover searchable catalogs of signed package events.
    Catalog {
        #[command(subcommand)]
        action: CatalogAction,
    },
    /// Sign staged files and prepare your package for publication.
    Pack(PackArgs),
    /// Inspect package metadata and build instructions without fetching or executing source.
    Manifest(ManifestArgs),
    /// Prepare or publish packages from a verified Hashtree/Iris Git release directory.
    ImportRelease(haps::release::ReleaseArgs),
    /// Share signed packages through Hashtree and announce them on Nostr.
    Publish(PublishArgs),
    /// Retry queued announcements and refresh the private discovery cache.
    Sync,
    /// Configure shared signed indexes or build one from the local event cache.
    #[command(hide = true)]
    Index {
        #[command(subcommand)]
        action: IndexAction,
    },
    /// Inspect or explicitly execute a build recipe from a pinned Git checkout.
    Build(BuildArgs),
    /// Advanced compatibility controls for package sources.
    #[command(hide = true)]
    Source {
        #[command(subcommand)]
        action: SourceAction,
    },
    /// Search packages authored or vouched for by your social graph.
    Search(SearchArgs),
    /// Inspect the publisher, exact release ID, and social evidence.
    Info(InfoArgs),
    /// Install by name, publisher/name, or immutable nhash / htree://nhash.
    Install(InstallArgs),
    /// Open Iris App Store (Python 3 with Tk required).
    Gui,
    #[command(hide = true)]
    Artwork(ArtworkArgs),
    /// Encrypt a listing image, upload it and verify it through the public Iris CDN.
    UploadArtwork {
        file: PathBuf,
        #[arg(long, default_value = "https://upload.iris.to")]
        server: String,
    },
    /// Update an installed package while retaining its publisher and attestation policy.
    Update(UpdateArgs),
    /// Link installed commands into a directory; links follow updates and rollback.
    Link(LinkArgs),
    /// Configure automatic local scans before executing source builds.
    Security(SecurityArgs),
    /// Run an installed command without changing your system PATH.
    Run(RunArgs),
    /// Show an installed directory (including native app bundles).
    Path(PathArgs),
    /// Add Haps to Omarchy's package menus (requires Python 3 and fzf 0.71+).
    #[cfg(target_os = "linux")]
    Omarchy(OmarchyArgs),
    List(ListArgs),
    /// Activate the previous installed version.
    Rollback(RollbackArgs),
    /// Remove from the installed set. Retain cached files for recovery.
    Remove(RemoveArgs),
    /// Follow a publisher locally; optionally export the signed Nostr follow event.
    Follow(FollowArgs),
    /// Import verified Nostr follows, mutes, and release attestations.
    Import(ImportArgs),
    /// Publish a signed endorsement of an exact release.
    Attest(ClaimArgs),
    /// Publish a signed warning about an exact release.
    Warn(ClaimArgs),
    /// Publish a signed package comment, release comment, or reply.
    Comment(CommentArgs),
    /// Find comments, with social context and local mutes applied.
    Comments(CommentsArgs),
}

impl Command {
    fn json(&self) -> bool {
        match self {
            Self::Init(args) => args.json,
            Self::Search(args) => args.json,
            Self::Info(args) => args.json,
            Self::Install(args) => args.json,
            Self::Update(args) => args.json,
            Self::List(args) => args.json,
            Self::Attest(args) | Self::Warn(args) => args.json,
            Self::Audit { action } => match action.as_ref() {
                AuditAction::Check(args) => args.json,
                _ => false,
            },
            _ => false,
        }
    }
}

#[derive(Subcommand)]
enum IdentityAction {
    Init,
    /// Use a public key for discovery without storing its secret key.
    Use {
        public_key: String,
    },
    Show,
}

#[derive(Subcommand)]
enum CatalogAction {
    /// List your catalogs and the indexes searched by Haps.
    List,
    /// Show the original signed events in one of your catalogs.
    Show {
        #[arg(default_value = "default")]
        name: String,
    },
    /// Remove a package from your catalog; installed packages are unaffected.
    Remove {
        package: String,
        #[arg(long, default_value = "default")]
        catalog: String,
    },
    /// Include a published event index in searches.
    Add {
        name: String,
        location: String,
        #[arg(long)]
        author: String,
    },
    /// Find event catalogs published by people in your social graph.
    Discover,
    /// Upload your catalog and announce its immutable index on Nostr.
    Publish {
        /// Wrap the public catalog in CHK encryption (default; kept for compatibility).
        #[arg(long, conflicts_with = "unencrypted")]
        encrypted: bool,
        /// Upload the catalog as raw plaintext blocks instead of default CHK encryption.
        #[arg(long, conflicts_with_all = ["encrypted", "compress"])]
        unencrypted: bool,
        /// Compress compressible encrypted leaf chunks with raw DEFLATE (suite 03; default when encrypted).
        #[arg(long, conflicts_with_all = ["unencrypted", "no_compress"])]
        compress: bool,
        /// Upload encrypted CHK blocks without raw DEFLATE leaf compression (suite 01).
        #[arg(long, conflicts_with = "compress")]
        no_compress: bool,
        /// Fetch and hash every catalog block from this HTTPS origin before announcing packages.
        #[arg(long, value_name = "HTTPS_ORIGIN")]
        verify_cdn: Option<reqwest::Url>,
        /// Verify the full Git history of locally packaged Hashtree sources before upload.
        #[arg(long)]
        verify_source: bool,
        /// Catalog name (defaults to local `git config haps.catalog`, else "default").
        name: Option<String>,
        /// Use an existing publisher key without changing the local identity.
        #[arg(long, env = "HAPS_KEY_FILE")]
        key_file: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum SourceAction {
    Add {
        name: String,
        location: String,
        #[arg(long)]
        author: String,
    },
    List,
    Remove {
        name: String,
    },
}

#[derive(Subcommand)]
enum IndexAction {
    Add {
        name: String,
        location: String,
        #[arg(long)]
        author: String,
    },
    List,
    Remove {
        name: String,
    },
    /// Collect signed announcements and export a shareable Hashtree index.
    Build {
        #[arg(long)]
        out: PathBuf,
        #[arg(long, env = "HAPS_KEY_FILE")]
        key_file: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum AliasAction {
    Add { name: String, public_key: String },
    List,
    Remove { name: String },
}

#[derive(Default, Serialize, Deserialize)]
struct Config {
    identity: Option<String>,
    sources: BTreeMap<String, Source>,
    #[serde(default)]
    indexes: BTreeMap<String, Source>,
    #[serde(skip)]
    aliases: BTreeMap<String, String>,
    #[serde(default)]
    starting_point: Option<String>,
    #[serde(default)]
    discovery_defaults_version: u32,
    #[serde(default)]
    audit: AuditSettings,
}

#[derive(Default, Serialize, Deserialize)]
struct AuditSettings {
    agent: Option<String>,
    model: Option<String>,
    publish: Option<bool>,
}

const DISCOVERY_DEFAULTS_VERSION: u32 = 2;
const LEGACY_INDEX_LOCATION: &str =
    "htree://npub1q6g6t3yk0m2ppp5mrqsze4xg6uqhw5p29kjutet5m3uk637xjfaqac3p2a/package-index";
const LEGACY_INDEX_AUTHOR: &str =
    "731fd6f74667cac0e86b7b4f7cd2c828996db866c3044368a2f26d87cb571ad0";

fn discovery_presets(config: &mut Config) -> Result<()> {
    // A signed immutable bootstrap makes a cold install independent of mutable
    // root availability. Social root announcements can add newer indexes later.
    let event: Event = serde_json::from_str(include_str!("../packages/catalog-root.json"))?;
    let announcement = haps::event_catalog::IndexAnnouncement::verify(event)?;
    config
        .indexes
        .entry("haps".into())
        .or_insert_with(|| Source {
            location: announcement.location,
            author: announcement.event.pubkey.to_hex(),
            sequence: 0,
            event_id: announcement.event.id.to_hex(),
        });
    Ok(())
}

fn fresh_config(no_defaults: bool) -> Result<Config> {
    let mut config = Config {
        discovery_defaults_version: DISCOVERY_DEFAULTS_VERSION,
        ..Default::default()
    };
    if !no_defaults {
        discovery_presets(&mut config)?;
        let npub = hashtree_config::DEFAULT_SOCIALGRAPH_ENTRYPOINT_NPUB;
        let key = ensure_public_key(npub)?;
        config.starting_point = Some(key.clone());
    }
    Ok(config)
}

fn resolve_key(config: &Config, key: &str) -> Result<String> {
    ensure_public_key(config.aliases.get(key).map(String::as_str).unwrap_or(key))
}

fn resolve_package(config: &Config, package: &str) -> Result<String> {
    if let Some((key, name)) = package.split_once('/') {
        safe_name(name)?;
        return Ok(format!("{}/{}", resolve_key(config, key)?, name));
    }
    Ok(package.into())
}

fn publisher_label(aliases: &BTreeMap<String, String>, author: &str) -> String {
    use nostr::nips::nip19::ToBech32;
    aliases
        .iter()
        .find(|(_, key)| key.as_str() == author)
        .map(|(alias, _)| alias.clone())
        .unwrap_or_else(|| {
            nostr::PublicKey::parse(author)
                .map(|p| p.to_bech32().unwrap())
                .unwrap_or_else(|_| author.into())
        })
}

#[derive(Serialize, Deserialize)]
struct Source {
    location: String,
    author: String,
    sequence: u64,
    event_id: String,
}

impl Source {
    fn new(location: String, author: String) -> Self {
        Self {
            location,
            author,
            sequence: 0,
            event_id: String::new(),
        }
    }
}

fn normalize_package(package: &str) -> Result<String> {
    if let Some((key, name)) = package.split_once('/') {
        return Ok(format!("{}/{}", ensure_public_key(key)?, name));
    }
    Ok(package.to_owned())
}

fn parse_publisher(package: &str) -> Result<Option<nostr::PublicKey>> {
    package
        .split_once('/')
        .map(|(key, _)| nostr::PublicKey::parse(key))
        .transpose()
        .map_err(Into::into)
}

fn sync_social_indexes<'a>(
    config: &mut Config,
    trust: &Trust,
    indexes: impl IntoIterator<Item = &'a haps::event_catalog::IndexAnnouncement>,
) -> Result<()> {
    config.indexes.retain(|name, source| {
        !name.starts_with("social-") || trust.eligible_index_author(&source.author)
    });
    for announcement in indexes {
        let author = announcement.event.pubkey.to_hex();
        if !trust.eligible_index_author(&author) {
            continue;
        }
        let name = format!(
            "social-{author}-{}",
            hex::encode(tag_value(&announcement.event, "d")?)
        );
        config
            .indexes
            .insert(name, Source::new(announcement.location.clone(), author));
    }
    Ok(())
}

fn record_legacy_source(config: &mut Config, announcement: &Announcement) {
    let author = announcement.author();
    if config
        .sources
        .values()
        .any(|s| s.author == author && s.location == announcement.location)
    {
        return;
    }
    let name = format!("discovered-{author}-{}", announcement.name);
    config
        .sources
        .entry(name)
        .or_insert_with(|| Source::new(announcement.location.clone(), author))
        .location = announcement.location.clone();
}

async fn add_index(
    home: &Path,
    config: &mut Config,
    name: String,
    location: String,
    author: String,
    require_new: bool,
) -> Result<()> {
    safe_name(&name)?;
    ensure!(
        !require_new || !config.indexes.contains_key(&name),
        "index already exists"
    );
    let author = resolve_key(config, &author)?;
    Discovery::open(home)?
        .import_index(&location, &author)
        .await?;
    config.indexes.insert(name, Source::new(location, author));
    save_config(home, config)
}

fn ingest_feedback_events(home: &Path, trust: &mut Trust, events: Vec<Event>) -> Result<()> {
    let mut comments = load_comments(home)?;
    let mut profiles = load_profiles(home)?;
    let mut trust_events = Vec::new();
    let mut comments_changed = false;
    let mut profiles_changed = false;
    let now = Timestamp::now();
    for event in events {
        if event.kind == Kind::Comment {
            comments.ingest(event)?;
            comments_changed = true;
        } else if event.kind == Kind::Metadata {
            ensure!(
                haps::profile::valid_profile_event(&event, now),
                "invalid profile event"
            );
            profiles_changed |= merge_profile_event(&mut profiles, event);
        } else {
            trust_events.push(event);
        }
    }
    if !trust_events.is_empty() && trust.ingest_many(trust_events)? {
        save_trust(home, trust)?;
    }
    if comments_changed {
        save_comments(home, &comments)?;
    }
    if profiles_changed {
        save_profiles(home, &profiles)?;
    }
    Ok(())
}

fn merge_profile_event(profiles: &mut BTreeMap<String, Event>, event: Event) -> bool {
    let key = event.pubkey.to_hex();
    let replace = profiles.get(&key).is_none_or(|old| {
        event.created_at > old.created_at
            || (event.created_at == old.created_at && event.id < old.id)
    });
    if !replace {
        return false;
    }
    if !profiles.contains_key(&key) && profiles.len() >= 512 {
        return false;
    }
    profiles.insert(key, event);
    true
}

fn load_profiles(home: &Path) -> Result<BTreeMap<String, Event>> {
    let file = home.join("profiles.json");
    let mut profiles = BTreeMap::new();
    if file.exists() {
        let events: Vec<Event> = read_json(&file)?;
        ensure!(events.len() <= 512, "profile cache limit exceeded");
        let now = Timestamp::now();
        for event in events {
            if haps::profile::valid_profile_event(&event, now) {
                merge_profile_event(&mut profiles, event);
            }
        }
    }
    Ok(profiles)
}

fn save_profiles(home: &Path, profiles: &BTreeMap<String, Event>) -> Result<()> {
    let events: Vec<_> = profiles.values().cloned().collect();
    atomic_write(&home.join("profiles.json"), &serde_json::to_vec(&events)?)
}

#[derive(Clone)]
struct Candidate {
    repository: Arc<Repository>,
    package_card: Option<String>,
    release: Release,
}

fn save_config(home: &Path, config: &Config) -> Result<()> {
    atomic_write(
        &home.join("config.json"),
        &serde_json::to_vec_pretty(config)?,
    )
}

fn load_trust(home: &Path, config: &Config) -> Result<Trust> {
    // An unset identity has no author relationships; explicit installs can still
    // proceed with --allow-untrusted after inspection.
    let mut trust = Trust::new(
        config
            .identity
            .clone()
            .unwrap_or_else(|| "unconfigured".into()),
    );
    trust.set_starting_point(config.starting_point.clone())?;
    let file = home.join("social.json");
    if file.exists() {
        let events: Vec<Event> = read_json(&file)?;
        ensure!(events.len() <= 10_000, "social event limit exceeded");
        trust.ingest_many(events)?;
    }
    Ok(trust)
}

fn save_trust(home: &Path, trust: &Trust) -> Result<()> {
    atomic_write(
        &home.join("social.json"),
        &serde_json::to_vec_pretty(&trust.events())?,
    )
}

/// Relays replace addressable events by whole seconds, not fact snapshots' ms field.
/// Advance past any prior claim by the same signer for this release.
fn next_claim_time_ms(
    trust: &Trust,
    signer: &nostr::PublicKey,
    release_id: &EventId,
) -> Result<u64> {
    let now = u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_millis(),
    )?;
    if let Some(previous) = trust.latest_claim_time_ms(&signer.to_hex(), &release_id.to_hex())
        && previous / 1000 >= now / 1000
    {
        return (previous / 1000)
            .checked_add(1)
            .and_then(|seconds| seconds.checked_mul(1000))
            .context("attestation timestamp overflow");
    }
    Ok(now)
}

fn is_interactive(non_interactive: bool) -> bool {
    use std::io::IsTerminal;
    !non_interactive && std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
}

fn audit_agent(selected: Option<&str>, interactive: bool) -> Result<String> {
    if let Some(agent) = selected {
        ensure!(
            matches!(agent, "codex" | "claude" | "manual"),
            "supported audit agents: codex, claude, manual"
        );
        return Ok(agent.into());
    }
    ensure!(
        interactive,
        "choose --audit-agent codex or claude for a non-interactive audit; install and sign in to the chosen agent first"
    );
    let agents = haps::audit::agents().unwrap_or_else(|_| {
        eprintln!("Agent detection needs Python 3; manual review is still available.");
        vec!["manual".into()]
    });
    let labels: Vec<_> = agents
        .iter()
        .map(|agent| {
            if agent == "manual" {
                "Review it myself".to_owned()
            } else {
                format!("Review with {agent}")
            }
        })
        .collect();
    let choice = dialoguer::Select::new()
        .with_prompt("Choose how to audit")
        .items(&labels)
        .default(0)
        .interact_opt()?
        .context("audit cancelled")?;
    Ok(agents[choice].clone())
}

async fn record_audit(
    home: &Path,
    config: &mut Config,
    trust: &mut Trust,
    keys: &Keys,
    release: &Release,
    report: (&haps::audit::Evidence, String),
    publication: (Option<bool>, bool),
) -> Result<()> {
    let (evidence, note) = report;
    let at = next_claim_time_ms(trust, &keys.public_key(), &release.event.id)?;
    let event = haps::trust::attest_audit_at(keys, release.event.id, note, evidence, at)?;
    trust.ingest(event.clone())?;
    save_trust(home, trust)?;
    atomic_write(
        &home.join("audits").join(format!("{}.json", event.id)),
        &serde_json::to_vec_pretty(&event)?,
    )?;
    eprintln!(
        "Audit passed. Full report: {}",
        home.join("audits")
            .join(format!("{}.json", event.id))
            .display()
    );
    let publish = if let Some(value) = publication.0.or(config.audit.publish) {
        value
    } else if publication.1 {
        let value = dialoguer::Confirm::new()
            .with_prompt("Publish this and future audits (signed note, provenance, agent/model) to your configured relays?")
            .default(false).interact()?;
        config.audit.publish = Some(value);
        save_config(home, config)?;
        value
    } else {
        false
    };
    if publish {
        publish_feedback(home, config, &event).await?;
        eprintln!("Audit saved and queued for publication.");
    } else {
        eprintln!(
            "Audit saved locally. Change the default with haps audit settings --publish true."
        );
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct AuditOptions<'a> {
    requested: bool,
    review: &'a AuditReviewArgs,
    non_interactive: bool,
    allow_untrusted: bool,
    allow_warnings: bool,
    allow_unaudited: bool,
    inherit_unaudited: bool,
    minimum: usize,
}

async fn ensure_audited(
    home: &Path,
    config: &mut Config,
    trust: &mut Trust,
    candidate: &Candidate,
    options: AuditOptions<'_>,
) -> Result<bool> {
    let release = &candidate.release;
    trust.authorize_with_policy(release, options.allow_untrusted, 0, options.allow_warnings)?;
    if options.allow_unaudited {
        eprintln!(
            "Warning: bypassing the audit requirement. Unaudited releases can keep updating without audits at the default threshold."
        );
        return Ok(true);
    }
    let enough = trust.audits(release).len() >= options.minimum.max(1);
    let requested = options.requested
        || options.review.audit_agent.is_some()
        || options.review.audit_model.is_some();
    ensure!(
        requested || options.review.publish_audit.is_none(),
        "--publish-audit requires --audit or --audit-agent"
    );
    if enough && !requested {
        return Ok(false);
    }
    if !requested && options.inherit_unaudited && options.minimum <= 1 {
        eprintln!(
            "Note: updating without audit because the currently installed release is unaudited."
        );
        return Ok(true);
    }
    let interactive = is_interactive(options.non_interactive);
    if !requested {
        if interactive {
            match cli_audit::prompt_unaudited(release, &config.aliases, options.minimum.max(1))? {
                cli_audit::UnauditedAction::Cancel => {
                    return trust
                        .authorize_install(
                            release,
                            options.allow_untrusted,
                            options.minimum,
                            options.allow_warnings,
                        )
                        .map(|()| false);
                }
                cli_audit::UnauditedAction::InstallUnaudited => {
                    eprintln!(
                        "Warning: bypassing the audit requirement. Unaudited releases can keep updating without audits at the default threshold."
                    );
                    return Ok(true);
                }
                cli_audit::UnauditedAction::Audit => {}
            }
        } else {
            if release.data.package.source.is_none() {
                return trust
                    .authorize_install(
                        release,
                        options.allow_untrusted,
                        options.minimum,
                        options.allow_warnings,
                    )
                    .context("Audit and install requires pinned source. A completed manual audit can be recorded with its provenance")
                    .map(|()| false);
            }
            return trust
                .authorize_install(
                    release,
                    options.allow_untrusted,
                    options.minimum,
                    options.allow_warnings,
                )
                .map(|()| false);
        }
    }
    if release.data.package.source.is_none() {
        anyhow::bail!(
            "Audit and install requires pinned source. A completed manual audit can be recorded with its provenance"
        );
    }
    let agent = audit_agent(
        options
            .review
            .audit_agent
            .as_deref()
            .or(config.audit.agent.as_deref()),
        interactive,
    )?;
    let model = options.review.audit_model.clone().or_else(|| {
        (agent != "manual")
            .then(|| config.audit.model.clone())
            .flatten()
    });
    // An explicit choice to audit locally also creates an identity if needed.
    let keys = publishing_keys(home, config)?;
    *trust = load_trust(home, config)?;
    let other_audits = trust
        .audits(release)
        .iter()
        .filter(|e| e.pubkey != keys.public_key())
        .count();
    ensure!(
        other_audits + 1 >= options.minimum.max(1),
        "a self-audit adds one reviewer; more independent audits are required by this installation's policy"
    );
    let result = haps::audit::review_and_rebuild(
        home,
        release,
        &candidate.repository,
        &agent,
        model.as_deref(),
        interactive,
        options.review.build_execution.execution(),
    )
    .await;
    let (evidence, note) = match result {
        Ok(report) => report,
        Err(error) => {
            match cli_audit::handle_failure(
                home,
                config,
                trust,
                release,
                &error,
                options.review,
                options.minimum.max(1),
                interactive,
                false,
            )
            .await
            {
                Ok(cli_audit::FailureResolution::InstallUnaudited) => {
                    eprintln!(
                        "Warning: bypassing the audit requirement. Unaudited releases can keep updating without audits at the default threshold."
                    );
                    return Ok(true);
                }
                Ok(cli_audit::FailureResolution::Abort)
                | Ok(cli_audit::FailureResolution::Repaired(_)) => {}
                Err(handling_error) => {
                    eprintln!("Audit failure action did not complete: {handling_error:#}");
                }
            }
            return Err(error);
        }
    };
    record_audit(
        home,
        config,
        trust,
        &keys,
        release,
        (&evidence, note),
        (options.review.publish_audit, interactive),
    )
    .await?;
    trust.authorize_install(
        release,
        options.allow_untrusted,
        options.minimum,
        options.allow_warnings,
    )?;
    Ok(false)
}

fn load_comments(home: &Path) -> Result<Comments> {
    let mut comments = Comments::default();
    let path = home.join("comments.json");
    if path.exists() {
        for event in read_json::<Vec<Event>>(&path)? {
            comments.ingest(event)?;
        }
    }
    Ok(comments)
}

fn save_comments(home: &Path, comments: &Comments) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(&comments.events())?;
    ensure!(
        bytes.len() <= MAX_METADATA,
        "local comments exceed metadata limit"
    );
    atomic_write(&home.join("comments.json"), &bytes)
}

fn select_discussion(
    candidates: Vec<Candidate>,
    package: &str,
    release: Option<&str>,
) -> Result<Candidate> {
    let normalized = normalize_package(package)?;
    let matches = |c: &Candidate| {
        c.release.identity() == normalized || c.release.data.package.name == normalized
    };
    if let Some(id) = release {
        let id = EventId::parse(id)?;
        return candidates
            .into_iter()
            .find(|c| c.release.event.id == id && matches(c))
            .context("release does not belong to this package or is unavailable");
    }
    // Package discussion is shared across operating systems and versions.
    let mut filtered: Vec<_> = candidates.into_iter().filter(matches).collect();
    let authors: BTreeSet<_> = filtered.iter().map(|c| c.release.author()).collect();
    ensure!(
        authors.len() == 1,
        "package missing or ambiguous; use publisher/name"
    );
    filtered.sort_by(|a, b| {
        b.release
            .data
            .package
            .version
            .cmp(&a.release.data.package.version)
    });
    Ok(filtered.remove(0))
}

fn own_keys(home: &Path, config: &Config) -> Result<Keys> {
    let keys = load_keys(&home.join("identity.key"))?;
    ensure!(
        config.identity.as_deref() == Some(keys.public_key().to_hex().as_str()),
        "active identity does not match local signing key"
    );
    Ok(keys)
}

fn create_identity_key(home: &Path, config: &mut Config) -> Result<Keys> {
    use std::io::Write;
    let keys = Keys::generate();
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(home.join("identity.key"))?;
    file.write_all(keys.secret_key().to_secret_hex().as_bytes())?;
    file.sync_all()?;
    config.identity = Some(keys.public_key().to_hex());
    save_config(home, config)?;
    Ok(keys)
}

fn publishing_keys(home: &Path, config: &mut Config) -> Result<Keys> {
    if config.identity.is_none() && !home.join("identity.key").exists() {
        create_identity_key(home, config)?;
    }
    own_keys(home, config)
}

fn check_checkpoint(source: &mut Source, snapshot: &Snapshot) -> Result<()> {
    ensure!(
        snapshot.head.sequence >= source.sequence,
        "catalog rollback detected"
    );
    ensure!(
        source.event_id.is_empty()
            || snapshot.head.sequence != source.sequence
            || snapshot.event.id.to_hex() == source.event_id,
        "catalog changed at the same sequence"
    );
    source.sequence = snapshot.head.sequence;
    source.event_id = snapshot.event.id.to_hex();
    Ok(())
}

async fn query_metadata<T>(read: impl std::future::Future<Output = Result<T>>) -> Result<T> {
    query_metadata_until(
        tokio::time::Instant::now() + std::time::Duration::from_secs(3),
        read,
    )
    .await
}

async fn query_metadata_until<T>(
    deadline: tokio::time::Instant,
    read: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    tokio::time::timeout_at(deadline, read)
        .await
        .context("package metadata response deadline elapsed")?
}

#[derive(Clone, Copy)]
struct PackageSelection<'a> {
    identity: &'a str,
    version: Option<&'a semver::Version>,
    target: &'a str,
    release_id: Option<EventId>,
}

#[derive(Default)]
struct ObservedLatest(std::sync::Mutex<BTreeMap<String, semver::Version>>);

impl ObservedLatest {
    fn record(&self, identity: &str, version: &semver::Version) {
        let mut observed = self.0.lock().expect("observed version lock");
        if observed.get(identity).is_none_or(|old| version > old) {
            observed.insert(identity.to_owned(), version.clone());
        }
    }

    fn require_available(&self, candidates: &mut Vec<Candidate>) -> Result<()> {
        let observed = self.0.lock().expect("observed version lock");
        candidates.retain(|candidate| {
            observed
                .get(&candidate.release.identity())
                .is_none_or(|version| candidate.release.data.package.version >= *version)
        });
        if candidates.is_empty()
            && let Some((identity, version)) = observed.first_key_value()
        {
            anyhow::bail!(
                "newest observed release {version} for {identity} is unavailable or incomplete; refusing an older release"
            );
        }
        Ok(())
    }
}

async fn candidates_for_version(
    home: &Path,
    config: &mut Config,
    package: &str,
    version: Option<&semver::Version>,
    target: &str,
    release_id: Option<EventId>,
) -> Result<Vec<Candidate>> {
    let selection = PackageSelection {
        identity: package,
        version,
        target,
        release_id,
    };
    candidates_matching(home, config, None, Some(package), Some(selection)).await
}

async fn direct_candidates(
    home: &Path,
    query: Option<&str>,
    package: Option<&str>,
    deadline: tokio::time::Instant,
    selection: Option<PackageSelection<'_>>,
    observed: &ObservedLatest,
) -> Result<(Vec<Candidate>, bool)> {
    let discovery = Discovery::open(home)?;
    let announcements = discovery.announcements(None).await?;
    let cached: BTreeMap<_, _> = discovery
        .events(vec![nostr::Filter::new().kind(APP_KIND)])
        .await?
        .into_iter()
        .map(|event| (event.id.to_hex(), event))
        .collect();
    drop(discovery);
    let mut reads = Vec::new();
    for announcement in announcements {
        let Some(ref head) = announcement.head else {
            continue;
        };
        let author = announcement.author();
        let identity = format!("{author}/{}", announcement.name);
        if package.is_some_and(|p| p != identity && p != announcement.name) {
            continue;
        }
        if let Some(query) = query {
            let text = format!("{} {}", announcement.name, head.description).to_lowercase();
            if !query
                .split_whitespace()
                .all(|term| text.contains(&term.to_lowercase()))
            {
                continue;
            }
        }
        let selected_version = selection.and_then(|selected| {
            if selected.release_id.is_some() || selected.version.is_some() {
                return selected.version.cloned();
            }
            let latest = head
                .releases
                .iter()
                .filter(|pointer| {
                    pointer.target == selected.target && pointer.version.pre.is_empty()
                })
                .map(|pointer| &pointer.version)
                .max()?;
            observed.record(&identity, latest);
            Some(latest.clone())
        });
        reads.push((identity, author, announcement, selected_version));
    }
    use futures::StreamExt;
    let mut responses = futures::stream::iter(reads)
        .map(|(identity, author, announcement, selected_version)| {
            let cached = &cached;
            async move {
                let head = announcement.head.expect("direct announcement");
                let result = query_metadata_until(deadline, async {
                    let repo = Arc::new(Repository::open(&head.payload, &home.join("cache"))?);
                    let mut releases = Vec::new();
                    if let Some(selection) = selection
                        && let Some(version) = selection.version
                        && !head.releases.iter().any(|pointer| {
                            pointer.version == *version && pointer.target == selection.target
                        })
                    {
                        let snapshot = repo.catalog(&author).await?;
                        if let Some(release) = repo
                            .exact_release(&snapshot, &identity, version, selection.target)
                            .await?
                        {
                            releases.push(Candidate {
                                repository: repo.clone(),
                                package_card: Some(head.card.clone()),
                                release,
                            });
                        }
                        return Ok(releases);
                    }
                    for pointer in &head.releases {
                        if selection.is_some_and(|selection| {
                            pointer.target != selection.target
                                || if let Some(id) = selection.release_id {
                                    pointer.id != id.to_hex()
                                        || selection.version.is_some_and(|v| v != &pointer.version)
                                } else {
                                    selected_version.as_ref() != Some(&pointer.version)
                                }
                        }) {
                            continue;
                        }
                        let event: Event = match cached.get(&pointer.id) {
                            Some(event) => event.clone(),
                            None => repo.json(&pointer.cid).await?,
                        };
                        let release =
                            head.verify_release(pointer, event, &author, &announcement.name)?;
                        releases.push(Candidate {
                            repository: repo.clone(),
                            package_card: Some(head.card.clone()),
                            release,
                        });
                    }
                    Ok(releases)
                })
                .await;
                (identity, result)
            }
        })
        .buffer_unordered(8);
    let mut found = Vec::new();
    let mut available = false;
    let mut warned_unavailable = false;
    while let Ok(Some((identity, result))) =
        tokio::time::timeout_at(deadline, responses.next()).await
    {
        match result {
            Ok(releases) => {
                // A verified, readable head also proves a requested ID/target was absent.
                available = true;
                found.extend(releases);
            }
            Err(error) => {
                if haps::verbose_diagnostics() {
                    eprintln!(
                        "Package {identity} unavailable or invalid; results may be incomplete: {error:#}"
                    );
                } else if !warned_unavailable {
                    warned_unavailable = true;
                    eprintln!("Some package sources were unavailable; results may be incomplete.");
                }
            }
        }
    }
    Ok((found, available))
}

async fn candidates(
    home: &Path,
    config: &mut Config,
    query: Option<&str>,
    package: Option<&str>,
) -> Result<Vec<Candidate>> {
    candidates_matching(home, config, query, package, None).await
}

async fn candidates_matching(
    home: &Path,
    config: &mut Config,
    query: Option<&str>,
    package: Option<&str>,
    selection: Option<PackageSelection<'_>>,
) -> Result<Vec<Candidate>> {
    // A selected package can need several authenticated directory/index reads
    // on a cold connection. Allow those round trips to finish without extending
    // browsing's short response budget. Both return as soon as reads complete;
    // one absolute deadline still bounds direct heads and queued catalogs.
    let budget = if selection
        .is_some_and(|selected| selected.identity.contains('/') || selected.version.is_some())
    {
        10
    } else {
        3
    };
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(budget);
    let observed = ObservedLatest::default();
    let (mut found, direct_available) =
        direct_candidates(home, query, package, deadline, selection, &observed).await?;
    let mut available = usize::from(direct_available);
    let mut seen: BTreeMap<_, _> = found
        .iter()
        .map(|c| (c.release.coordinate(), c.release.event.id))
        .collect();
    let direct_authors: BTreeSet<_> = found.iter().map(|c| c.release.author()).collect();
    use futures::StreamExt;
    let sources: Vec<_> = config
        .sources
        .iter()
        .filter(|(_, source)| {
            selection.is_some_and(|selection| {
                selection.version.is_none() && selection.release_id.is_none()
            }) || !(package.is_some() && direct_authors.contains(&source.author))
        })
        .map(|(name, source)| (name.clone(), source.location.clone(), source.author.clone()))
        .collect();
    let mut responses = futures::stream::iter(sources)
        .map(|(name, location, author)| {
            let observed = &observed;
            async move {
                let result = query_metadata_until(deadline, async {
                    let repo = Arc::new(Repository::open(&location, &home.join("cache"))?);
                    let snapshot = repo.catalog(&author).await?;
                    let releases = if let Some(selection) = selection {
                        if let Some(version) = selection.version {
                            let identity = if selection.identity.contains('/') {
                                selection.identity.to_owned()
                            } else {
                                format!("{author}/{}", selection.identity)
                            };
                            repo.exact_release(&snapshot, &identity, version, selection.target)
                                .await?
                                .into_iter()
                                .collect()
                        } else if let Some(id) = selection.release_id {
                            repo.releases(&snapshot)
                                .await?
                                .into_iter()
                                .filter(|release| release.event.id == id)
                                .collect()
                        } else {
                            repo.latest_releases(
                                &snapshot,
                                selection.identity,
                                selection.target,
                                |identity, version| observed.record(identity, version),
                            )
                            .await?
                        }
                    } else if let Some(query) = query {
                        repo.search(&snapshot, query).await?
                    } else {
                        repo.releases(&snapshot).await?
                    };
                    Ok((repo, snapshot, releases))
                })
                .await;
                (name, result)
            }
        })
        .buffer_unordered(8);
    while let Ok(Some((name, result))) = tokio::time::timeout_at(deadline, responses.next()).await {
        let (repo, snapshot, releases) = match result {
            Ok(response) => response,
            Err(error) => {
                if haps::verbose_diagnostics() {
                    eprintln!("Package source {name} unavailable or invalid: {error:#}");
                } else {
                    eprintln!("Package source {name} unavailable; results may be incomplete.");
                }
                continue;
            }
        };
        check_checkpoint(
            config
                .sources
                .get_mut(&name)
                .expect("source remains configured"),
            &snapshot,
        )?;
        available += 1;
        for release in releases {
            if let Some(id) = seen.insert(release.coordinate(), release.event.id) {
                ensure!(
                    id == release.event.id,
                    "conflicting signed releases at {}",
                    release.coordinate()
                );
                continue;
            }
            found.push(Candidate {
                repository: repo.clone(),
                package_card: snapshot.catalog.packages.get(&release.identity()).cloned(),
                release,
            });
        }
    }
    observed.require_available(&mut found)?;
    save_config(home, config)?;
    ensure!(
        available > 0,
        "package discovery is unavailable or incomplete. Check your connection and try haps sync"
    );
    Ok(found)
}

struct Selection {
    non_interactive: bool,
    include_untrusted: bool,
    confirm_install: bool,
}

fn select(
    mut candidates: Vec<Candidate>,
    package: &str,
    version: Option<&semver::Version>,
    aliases: &BTreeMap<String, String>,
    trust: &Trust,
    target_filter: &str,
    selection: Selection,
) -> Result<Candidate> {
    use std::io::IsTerminal;
    let interactive = !selection.non_interactive
        && std::io::stdin().is_terminal()
        && std::io::stdout().is_terminal()
        && std::io::stderr().is_terminal()
        && !std::env::var("TERM").is_ok_and(|term| term == "dumb");
    let package = normalize_package(package)?;
    candidates.retain(|c| {
        (c.release.identity() == package || c.release.data.package.name == package)
            && c.release.data.package.target == target_filter
            && version.is_none_or(|v| &c.release.data.package.version == v)
            && (version.is_some() || c.release.data.package.version.pre.is_empty())
    });
    // Choose the newest matching version before trust filtering. An endorsement
    // of an older release must never silently pin or downgrade a bare install.
    let mut latest = BTreeMap::new();
    for candidate in &candidates {
        let version = &candidate.release.data.package.version;
        let current = latest.entry(candidate.release.author()).or_insert(version);
        *current = (*current).max(version);
    }
    let latest: BTreeMap<_, _> = latest.into_iter().map(|(k, v)| (k, v.clone())).collect();
    candidates.retain(|c| latest[&c.release.author()] == c.release.data.package.version);
    if !selection.include_untrusted && !package.contains('/') {
        candidates.retain(|c| trust.socially_trusted(&c.release));
    }
    let authors: BTreeSet<_> = candidates.iter().map(|c| c.release.author()).collect();
    let confirm_single = selection.confirm_install && !package.contains('/') && authors.len() == 1;
    if candidates.is_empty() {
        let requested = version.map(|v| format!(" version {v}")).unwrap_or_default();
        if package.contains('/') {
            anyhow::bail!(
                "no matching release for {package}{requested} on {target_filter} was observed; discovery may be incomplete"
            );
        }
        anyhow::bail!(
            "no matching release for {target_filter} in the selected scope was observed; discovery may be incomplete. Packages outside your social graph require an explicit npub/package"
        );
    }
    if authors.len() > 1 {
        let mut choices: Vec<_> = authors.into_iter().collect();
        let approvals = |author: &str| {
            candidates
                .iter()
                .filter(|c| c.release.author() == author)
                .max_by(|a, b| {
                    a.release
                        .data
                        .package
                        .version
                        .cmp(&b.release.data.package.version)
                })
                .map_or(0, |c| trust.attesters(&c.release).len())
        };
        choices.sort_by_key(|author| {
            (
                trust.muted(author),
                trust.distance(author).unwrap_or(u32::MAX),
                std::cmp::Reverse(approvals(author)),
                publisher_label(aliases, author),
            )
        });
        let releases: Vec<_> = choices
            .iter()
            .map(|author| {
                &candidates
                    .iter()
                    .filter(|c| c.release.author() == *author)
                    .max_by_key(|c| &c.release.data.package.version)
                    .unwrap()
                    .release
            })
            .collect();
        let options: Vec<_> = releases
            .iter()
            .map(|release| {
                let author = release.author();
                format!(
                    "{} {} · {}{}\n    {}",
                    release_label(release, aliases),
                    release.data.package.version,
                    relationship(trust, &author, aliases),
                    if trust.muted(&author) {
                        " · muted"
                    } else {
                        ""
                    },
                    attestation_summary(release, trust, aliases),
                )
            })
            .collect();
        if !interactive {
            return Err(AmbiguousPublishers {
                candidates: releases
                    .iter()
                    .map(|r| release_json(r, trust, aliases))
                    .collect(),
            }
            .into());
        }
        eprintln!("Several publishers match. Choose one:");
        eprintln!("↑/↓ move · Enter select · Esc cancel");
        let theme = dialoguer::theme::ColorfulTheme {
            active_item_style: dialoguer::console::Style::new().for_stderr().green(),
            ..Default::default()
        };
        let index = dialoguer::Select::with_theme(&theme)
            .items(&options)
            .default(0)
            .max_length(5)
            .interact_opt()?
            .context("cancelled; no publisher selected")?;
        candidates.retain(|c| c.release.author() == choices[index]);
    }
    candidates.sort_by(|a, b| {
        b.release
            .data
            .package
            .version
            .cmp(&a.release.data.package.version)
    });
    let candidate = candidates.remove(0);
    if confirm_single {
        let release = &candidate.release;
        if !interactive {
            return Err(PublisherConfirmationRequired {
                candidate: release_json(release, trust, aliases),
            }
            .into());
        }
        use nostr::nips::nip19::ToBech32;
        eprintln!(
            "Found {} {} · {}",
            release_label(release, aliases),
            release.data.package.version,
            relationship(trust, &release.author(), aliases),
        );
        eprintln!("Publisher: {}", release.event.pubkey.to_bech32()?);
        eprintln!("  {}", attestation_summary(release, trust, aliases));
        ensure!(
            dialoguer::Confirm::new()
                .with_prompt("Install this package?")
                .default(false)
                .interact()?,
            "cancelled; nothing was installed"
        );
    }
    Ok(candidate)
}

// Terminal text must not execute control sequences from shared aliases or signed notes.
fn terminal_text(value: &str) -> String {
    value
        .chars()
        .flat_map(|c| {
            if c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
                c.escape_default().collect::<Vec<_>>()
            } else {
                vec![c]
            }
        })
        .collect()
}

fn release_label(release: &Release, aliases: &BTreeMap<String, String>) -> String {
    format!(
        "{}/{}",
        terminal_text(&publisher_label(aliases, &release.author())),
        release.data.package.name
    )
}

fn relationship(trust: &Trust, author: &str, aliases: &BTreeMap<String, String>) -> String {
    if trust.distance(author) == Some(0) {
        return "You".into();
    }
    let mut names: Vec<_> = trust
        .followed_by_friends(author)
        .iter()
        .map(|key| terminal_text(&publisher_label(aliases, key)))
        .collect();
    names.sort();
    if !names.is_empty() {
        let remaining = names.len().saturating_sub(3);
        names.truncate(3);
        let suffix = match remaining {
            0 => String::new(),
            1 => " and 1 other you follow".into(),
            n => format!(" and {n} others you follow"),
        };
        return format!("Followed by {}{suffix}", names.join(", "));
    }
    match trust.distance(author) {
        Some(1) => "Followed by you".into(),
        Some(_) => "In your extended graph".into(),
        None => "outside your graph".into(),
    }
}

fn attestation_summary(
    release: &Release,
    trust: &Trust,
    aliases: &BTreeMap<String, String>,
) -> String {
    let mut names: Vec<_> = trust
        .attesters(release)
        .iter()
        .map(|key| terminal_text(&publisher_label(aliases, key)))
        .collect();
    names.sort();
    let mut summary = if names.is_empty() {
        "No trusted attestations".into()
    } else {
        format!("Attested by {}", names.join(", "))
    };
    summary.push_str(&format!(
        "; {} trusted audit(s)",
        trust.audits(release).len()
    ));
    let mut warning_names: Vec<_> = trust
        .warnings(release)
        .iter()
        .map(|event| terminal_text(&publisher_label(aliases, &event.pubkey.to_hex())))
        .collect();
    warning_names.sort();
    if !warning_names.is_empty() {
        summary.push_str(&format!("; Warning from {}", warning_names.join(", ")));
    }
    summary
}

fn claim_json(
    event: &Event,
    aliases: &BTreeMap<String, String>,
    evidence: Option<&haps::audit::Evidence>,
) -> serde_json::Value {
    let signer = event.pubkey.to_hex();
    let label = publisher_label(aliases, &signer);
    match evidence {
        Some(evidence) => serde_json::json!({
            "signer": signer, "label": label, "evidence": evidence, "event": event
        }),
        None => serde_json::json!({
            "signer": signer, "label": label, "event": event
        }),
    }
}

fn release_json(
    release: &Release,
    trust: &Trust,
    aliases: &BTreeMap<String, String>,
) -> serde_json::Value {
    let author = release.author();
    let raw_attestations = trust.attestations(release);
    let attesters: Vec<_> = raw_attestations
        .iter()
        .map(|event| event.pubkey.to_hex())
        .collect();
    let attestations: Vec<_> = raw_attestations
        .iter()
        .map(|event| claim_json(event, aliases, None))
        .collect();
    let warnings: Vec<_> = trust
        .warnings(release)
        .iter()
        .map(|event| claim_json(event, aliases, None))
        .collect();
    let audits: Vec<_> = trust
        .audit_records(release)
        .iter()
        .map(|(event, evidence)| claim_json(event, aliases, Some(evidence)))
        .collect();
    let source_reviews: Vec<_> = trust
        .source_review_records(release)
        .iter()
        .map(|(event, evidence)| claim_json(event, aliases, Some(evidence)))
        .collect();
    serde_json::json!({
        "identity": release.identity(),
        "label": release_label(release, aliases),
        "package": release.data.package, "publisher": author,
        "release_id": release.event.id.to_hex(), "manifest": release.data.manifest,
        "follow_distance": trust.distance(&author), "muted": trust.muted(&author),
        "overmuted": trust.overmuted(&author), "socially_trusted": trust.socially_trusted(release),
        "followed_by": trust.followed_by_friends(&author).iter().map(|key| serde_json::json!({"pubkey": key, "label": publisher_label(aliases, key)})).collect::<Vec<_>>(),
        "attesters": attesters, "attestations": attestations,
        "warnings": warnings, "audits": audits, "source_reviews": source_reviews, "minimum_audits": 1,
    })
}

#[derive(Debug)]
struct AmbiguousPublishers {
    candidates: Vec<serde_json::Value>,
}

impl std::fmt::Display for AmbiguousPublishers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(
            f,
            "multiple publishers use this name; choose an explicit publisher/name:"
        )?;
        for candidate in &self.candidates {
            writeln!(
                f,
                "  {} ({})",
                candidate["label"].as_str().unwrap(),
                candidate["identity"].as_str().unwrap()
            )?;
        }
        Ok(())
    }
}
impl std::error::Error for AmbiguousPublishers {}

#[derive(Debug)]
struct PublisherConfirmationRequired {
    candidate: serde_json::Value,
}

impl std::fmt::Display for PublisherConfirmationRequired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "bare-name installation needs publisher confirmation; use an interactive terminal or specify publisher/name:\n  haps install {}",
            self.candidate["identity"].as_str().unwrap()
        )
    }
}
impl std::error::Error for PublisherConfirmationRequired {}

fn print_release(
    release: &Release,
    trust: &Trust,
    aliases: &BTreeMap<String, String>,
) -> Result<()> {
    println!(
        "{}",
        serde_json::to_string_pretty(&release_json(release, trust, aliases))?
    );
    Ok(())
}

fn print_install_start(release: &Release, trust: &Trust, aliases: &BTreeMap<String, String>) {
    eprintln!(
        "Installing {} {}",
        release_label(release, aliases),
        release.data.package.version
    );
    eprintln!("  Signature verified");
    eprintln!("  {}", attestation_summary(release, trust, aliases));
    for (event, claim, evidence) in trust.attestation_records(release).into_iter().chain(
        trust
            .warning_records(release)
            .into_iter()
            .map(|(event, claim)| (event, claim, None)),
    ) {
        eprintln!(
            "    {}: {}",
            terminal_text(&publisher_label(aliases, &event.pubkey.to_hex())),
            terminal_text(&claim.note)
        );
        if let Some(evidence) = evidence {
            eprintln!(
                "      Binary match: {}. {}",
                if evidence.binary_match {
                    "verified by auditor"
                } else {
                    "unverified"
                },
                terminal_text(&evidence.provenance)
            );
            if let Some(reviewer) = &evidence.reviewer {
                eprintln!(
                    "      {} · requested model: {} · reported model: {}",
                    terminal_text(&reviewer.agent),
                    terminal_text(reviewer.requested_model.as_deref().unwrap_or("default")),
                    terminal_text(reviewer.reported_model.as_deref().unwrap_or("not reported"))
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn install_authorized_candidate(
    home: &Path,
    config: &mut Config,
    trust: &mut Trust,
    installation: &Installation,
    candidate: &Candidate,
    options: AuditOptions<'_>,
    allow_foreign_untrusted: bool,
    pinned_candidates: &[Candidate],
    if_current: Option<EventId>,
    json: bool,
) -> Result<()> {
    if !trust.socially_trusted(&candidate.release) {
        eprintln!(
            "Warning: {} is not authored or vouched for by your social graph (or its author/vouchers are overmuted); proceeding with your explicit choice.",
            release_label(&candidate.release, &config.aliases)
        );
    }
    if !json {
        print_install_start(&candidate.release, trust, &config.aliases);
    }
    cli_dependencies::install(
        home,
        config,
        trust,
        installation,
        candidate,
        options,
        allow_foreign_untrusted,
        pinned_candidates,
        if_current,
    )
    .await
}

fn print_installed(
    installation: &Installation,
    release: &Release,
    trust: &Trust,
    aliases: &BTreeMap<String, String>,
    json: bool,
) -> Result<()> {
    if json {
        let install_dir = installation.release_dir(release);
        let app_path = release
            .data
            .package
            .app
            .as_deref()
            .and_then(|rel| safe_path(rel).ok())
            .map(|rel| install_dir.join(rel));
        let mut command_paths = BTreeMap::new();
        for (name, rel) in &release.data.package.commands {
            if let Ok(rel) = safe_path(rel) {
                command_paths.insert(name.clone(), install_dir.join(rel));
            }
        }
        println!(
            "{}",
            serde_json::json!({
                "status": "installed",
                "release": release_json(release, trust, aliases),
                "install_dir": install_dir,
                "app_path": app_path,
                "command_paths": command_paths,
            })
        );
    } else {
        println!(
            "Installed {} {}",
            release_label(release, aliases),
            release.data.package.version
        );
        if release.data.package.app.is_some() || !release.data.package.commands.is_empty() {
            println!("Run with: haps run {}", release_label(release, aliases));
        }
    }
    Ok(())
}

fn report_error(json: bool, error: anyhow::Error) {
    if json {
        let mut value =
            serde_json::json!({"code": "operation_failed", "message": format!("{error:#}")});
        if let Some(ambiguous) = error.downcast_ref::<AmbiguousPublishers>() {
            value["code"] = "ambiguous_package".into();
            value["candidates"] = serde_json::json!(ambiguous.candidates);
        }
        if let Some(unconfirmed) = error.downcast_ref::<PublisherConfirmationRequired>() {
            value["code"] = "publisher_confirmation_required".into();
            value["candidate"] = unconfirmed.candidate.clone();
        }
        println!("{}", serde_json::json!({"error": value}));
    } else {
        eprintln!("haps: {error:#}");
    }
}

fn main() -> ExitCode {
    // Parse CLI arguments before creating the Tokio runtime so clap's builder
    // frame and async command dispatch never share the 1 MiB Windows main stack.
    let cli = Cli::parse();
    let json = cli.command.json();
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            report_error(json, anyhow::Error::from(error));
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(Box::pin(execute(cli))) {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            report_error(json, error);
            ExitCode::FAILURE
        }
    }
}

async fn run_artwork(args: ArtworkArgs) -> Result<()> {
    use std::io::Write;
    let bytes = if args.avatar {
        haps::artwork::download_avatar(&args.url, args.edge).await?
    } else {
        haps::artwork::download(&args.url, args.edge).await?
    };
    std::io::stdout().write_all(&bytes)?;
    Ok(())
}

async fn existing_catalog_signer(path: &Path) -> Result<Option<nostr::PublicKey>> {
    if !path.join("catalog.json").exists() {
        return Ok(None);
    }
    Ok(Some(
        Repository::local(path.to_path_buf())?
            .signed_catalog()
            .await?
            .event
            .pubkey,
    ))
}

fn merge_expected_publisher(
    configured_publisher: Option<nostr::PublicKey>,
    catalog_signer: Option<nostr::PublicKey>,
) -> Result<Option<nostr::PublicKey>> {
    if let (Some(configured_pub), Some(catalog_pub)) = (configured_publisher, catalog_signer) {
        ensure!(
            configured_pub == catalog_pub,
            "configured publisher does not match existing catalog signer"
        );
    }
    Ok(configured_publisher.or(catalog_signer))
}

fn select_unpinned_publisher_keys(
    home: &Path,
    manifest_path: &Path,
    explicit_home: bool,
    non_interactive: bool,
) -> Result<Option<Keys>> {
    use nostr::nips::nip19::ToBech32;
    if explicit_home && home.join("identity.key").exists() {
        return Ok(None);
    }
    let candidates = list_local_signing_keys(home);
    if candidates.len() <= 1 {
        return Ok(None);
    }
    let options: Vec<String> = candidates
        .iter()
        .map(|candidate| {
            let npub = candidate
                .keys
                .public_key()
                .to_bech32()
                .unwrap_or_else(|_| candidate.keys.public_key().to_hex());
            format!("{npub} ({})", candidate.label)
        })
        .collect();
    if !is_interactive(non_interactive) {
        let lines = options
            .iter()
            .map(|line| format!("  {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        anyhow::bail!(
            "multiple local signing keys are available; choose one explicitly:\n{lines}\nSet `git config haps.publisher <npub>` in this repository, or pass --key-file / HAPS_KEY_FILE (or --home / HAPS_HOME)."
        );
    }
    eprintln!("Multiple local signing keys found. Choose publisher:");
    eprintln!("↑/↓ move · Enter select · Esc cancel");
    let theme = dialoguer::theme::ColorfulTheme {
        active_item_style: dialoguer::console::Style::new().for_stderr().green(),
        ..Default::default()
    };
    let index = dialoguer::Select::with_theme(&theme)
        .items(&options)
        .default(0)
        .max_length(8)
        .interact_opt()?
        .context("cancelled; no publisher selected")?;
    let chosen = &candidates[index].keys;
    if save_local_git_publisher(manifest_path, chosen.public_key()).unwrap_or(false) {
        let npub = chosen
            .public_key()
            .to_bech32()
            .unwrap_or_else(|_| chosen.public_key().to_hex());
        eprintln!("Saved publisher {npub} to .git/config (haps.publisher)");
    }
    Ok(Some(chosen.clone()))
}

async fn run_add(
    home: &Path,
    config: &mut Config,
    trust: &mut Trust,
    args: AddArgs,
    explicit_home: bool,
    non_interactive: bool,
) -> Result<()> {
    let AddArgs {
        package,
        payload,
        catalog,
        key_file,
        release_meta,
    } = args;
    let catalog = if let Some(payload) = payload {
        let manifest_path = Path::new(&package);
        let spec = haps::build::manifest::Manifest::parse(&read_text(manifest_path)?)?.package;
        let meta = release_meta.into_input(&spec.target)?;
        let local_publish = load_local_publish_config(manifest_path)?;
        let catalog = catalog
            .or(local_publish.catalog)
            .unwrap_or_else(|| "default".into());
        let directory = haps::event_catalog::directory(home, &catalog)?;
        let packages_dir = directory.join("packages");
        let expected = merge_expected_publisher(
            local_publish.publisher,
            existing_catalog_signer(&packages_dir).await?,
        )?;
        let keys = if key_file.is_some() || expected.is_some() {
            resolve_publisher_keys(home, key_file.as_deref(), expected)?
        } else if let Some(chosen) =
            select_unpinned_publisher_keys(home, manifest_path, explicit_home, non_interactive)?
        {
            chosen
        } else {
            publishing_keys(home, config)?
        };
        let repo = Repository::local(packages_dir)?;
        let release = repo
            .publish_with_meta(&keys, spec, &payload, meta.as_ref())
            .await?;
        Discovery::open(&directory)?.ingest([release.event]).await?;
        catalog
    } else {
        let catalog = catalog.unwrap_or_else(|| "default".into());
        let _directory = haps::event_catalog::directory(home, &catalog)?;
        let package = resolve_package(config, &package)?;
        refresh_discovery(
            home,
            config,
            trust,
            parse_publisher(&package)?,
            Some(package.rsplit('/').next().unwrap()),
            None,
        )
        .await?;
        haps::event_catalog::add_package(home, &catalog, &package).await?;
        catalog
    };
    println!("Added to catalog {catalog}. Publish with: haps catalog publish {catalog}");
    Ok(())
}

async fn run_pack(
    home: &Path,
    args: PackArgs,
    explicit_home: bool,
    non_interactive: bool,
) -> Result<()> {
    let PackArgs {
        manifest,
        package,
        target: selected_target,
        payload,
        out,
        key_file,
        release_meta,
    } = args;
    let spec = haps::build::manifest::Manifest::select(
        &read_text(&manifest)?,
        selected_target.as_deref().unwrap_or(target()),
        package.as_deref(),
    )?
    .package;
    let meta = release_meta.into_input(&spec.target)?;
    let local_publish = load_local_publish_config(&manifest)?;
    let expected = merge_expected_publisher(
        local_publish.publisher,
        existing_catalog_signer(&out).await?,
    )?;
    let keys = if key_file.is_some() || expected.is_some() {
        resolve_publisher_keys(home, key_file.as_deref(), expected)?
    } else if let Some(chosen) =
        select_unpinned_publisher_keys(home, &manifest, explicit_home, non_interactive)?
    {
        chosen
    } else {
        resolve_publisher_keys(home, None, None)?
    };
    let repo = Repository::local(out)?;
    let release = repo
        .publish_with_meta(&keys, spec, &payload, meta.as_ref())
        .await?;
    println!("{}", serde_json::to_string_pretty(&release.event)?);
    Ok(())
}

async fn run_import_release(
    home: &Path,
    config: &Config,
    args: haps::release::ReleaseArgs,
) -> Result<()> {
    if let Some(prepared) = haps::release::prepare(&args, home).await? {
        let haps::release::PreparedRelease {
            directory: path,
            catalog: name,
            keys,
            releases,
            packages,
        } = prepared;
        if args.publish {
            let discovery = refresh_publisher_listings(home, config, &keys).await?;
            if !args.expect_listing_head.is_empty() {
                let heads = discovery.announcements(Some(keys.public_key())).await?;
                for expected in &args.expect_listing_head {
                    ensure!(
                        heads.iter().any(|a| a.head.is_some()
                            && packages.contains(&a.name)
                            && a.event.id == *expected),
                        "expected listing head {expected} is not current for an imported package"
                    );
                }
            }
            let mut events = haps::event_catalog::package_events_from_discovery(
                &discovery,
                home,
                &path,
                &keys,
                None,
                args.config
                    .canonicalize()?
                    .parent()
                    .context("release config has no parent")?,
            )
            .await?;
            let location = haps::event_catalog::upload_index(home, &events)?;
            let previous = discovery.events(vec![nostr::Filter::new()]).await?;
            events.push(haps::event_catalog::advance(
                &keys,
                haps::event_catalog::IndexAnnouncement::sign(&keys, &name, &location)?,
                &previous,
            )?);
            let required: Vec<_> = events
                .iter()
                .filter(|event| {
                    releases.contains(&event.id)
                        || (event.kind == haps::discovery::SOFTWARE_KIND
                            && haps::model::tag_value(event, "d")
                                .is_ok_and(|name| packages.contains(name)))
                        || event.kind == haps::event_catalog::INDEX_KIND
                })
                .cloned()
                .collect();
            discovery.queue(&required)?;
            discovery.ingest(events).await?;
            flush_announcements(
                home,
                &discovery,
                &required,
                "Release announcements acknowledged by a relay",
                |_| {
                    "release announcements remain queued; run haps sync before considering publication complete".into()
                },
            )
            .await?;
        } else {
            println!("Prepared catalog {name}; publish with haps catalog publish {name}");
        }
    }
    Ok(())
}

async fn run_publish(home: &Path, config: &Config, args: PublishArgs) -> Result<()> {
    let PublishArgs {
        encrypted: _,
        unencrypted,
        compress,
        no_compress,
        verify_cdn,
        verify_source,
        expect_listing_head,
        catalog,
        name,
        key_file,
    } = args;
    let path = catalog
        .canonicalize()
        .context("catalog directory is missing")?;
    let expected = existing_catalog_signer(&path).await?;
    let keys = resolve_publisher_keys(home, key_file.as_deref(), expected)?;
    let discovery = refresh_publisher_listings(home, config, &keys).await?;
    let events = haps::event_catalog::package_events_with_options(
        &discovery,
        home,
        &path,
        &keys,
        Some(&name),
        &std::env::current_dir()?,
        haps::event_catalog::PublishOptions {
            expected_heads: &expect_listing_head,
            verify_source,
            encrypted: !unencrypted,
            compress: !unencrypted && !no_compress,
            require_compress: compress,
            verify_cdn: verify_cdn.as_ref(),
        },
    )
    .await?;
    discovery.queue(&events)?;
    discovery.ingest(events.clone()).await?;
    flush_discovery(home, &discovery, &events).await
}

async fn run_sync(home: &Path, config: &mut Config, trust: &mut Trust) -> Result<()> {
    let discovery = Discovery::open(home)?;
    if let Some(bus) = haps::discovery::relay_bus(home).await? {
        let pending = discovery.flush(&bus).await?;
        ensure!(
            pending == 0,
            "{pending} announcements remain queued; retry with haps sync"
        );
        println!("Announcements acknowledged by a relay");
    } else {
        let pending = discovery.pending()?;
        ensure!(
            pending == 0,
            "{pending} announcements remain queued and no Nostr relays are configured; configure NOSTR_RELAYS or a local daemon and retry with haps sync"
        );
    }
    drop(discovery);
    refresh_discovery(home, config, trust, None, None, None).await
}

async fn run_index(
    home: &Path,
    config: &mut Config,
    trust: &mut Trust,
    action: IndexAction,
) -> Result<()> {
    match action {
        IndexAction::Add {
            name,
            location,
            author,
        } => add_index(home, config, name, location, author, false).await?,
        IndexAction::Remove { name } => {
            ensure!(config.indexes.remove(&name).is_some(), "index not found");
            save_config(home, config)?;
        }
        IndexAction::List => println!("{}", serde_json::to_string_pretty(&config.indexes)?),
        IndexAction::Build { out, key_file } => {
            refresh_discovery(home, config, trust, None, None, None).await?;
            let keys = load_keys(&key_file.unwrap_or_else(|| home.join("identity.key")))?;
            Discovery::open(home)?.export_index(&out, &keys).await?;
            println!(
                "Built signed index in {}. Publish with htree add <directory> --publish <name>.",
                out.display()
            );
        }
    }
    Ok(())
}

async fn run_source(home: &Path, config: &mut Config, action: SourceAction) -> Result<()> {
    match action {
        SourceAction::Add {
            name,
            location,
            author,
        } => {
            safe_name(&name)?;
            ensure!(
                !config.sources.contains_key(&name),
                "source already exists; remove it explicitly before replacing its publisher pin"
            );
            let author = resolve_key(config, &author)?;
            let location = if location.starts_with("https://")
                || location.starts_with("http://")
                || location.starts_with("htree://")
            {
                location
            } else {
                Path::new(&location)
                    .canonicalize()?
                    .to_str()
                    .context("non-UTF8 source path")?
                    .to_string()
            };
            let repo = Repository::open(&location, &home.join("cache"))?;
            let snapshot = repo.catalog(&author).await?;
            config.sources.insert(
                name.clone(),
                Source {
                    location,
                    author,
                    sequence: snapshot.head.sequence,
                    event_id: snapshot.event.id.to_hex(),
                },
            );
            save_config(home, config)?;
            println!("Added {name}");
        }
        SourceAction::List => println!("{}", serde_json::to_string_pretty(&config.sources)?),
        SourceAction::Remove { name } => {
            ensure!(config.sources.remove(&name).is_some(), "source not found");
            save_config(home, config)?;
        }
    }
    Ok(())
}

async fn run_info(
    home: &Path,
    config: &mut Config,
    trust: &mut Trust,
    args: InfoArgs,
    non_interactive: bool,
) -> Result<()> {
    let InfoArgs {
        package, version, ..
    } = args;
    let choices =
        candidates_for_version(home, config, &package, version.as_ref(), target(), None).await?;
    let releases: Vec<_> = choices.iter().map(|c| c.release.clone()).collect();
    refresh_feedback(home, config, trust, &releases).await?;
    let candidate = select(
        choices,
        &package,
        version.as_ref(),
        &config.aliases,
        trust,
        target(),
        Selection {
            non_interactive,
            include_untrusted: false,
            confirm_install: false,
        },
    )?;
    print_release(&candidate.release, trust, &config.aliases)
}

#[allow(clippy::too_many_arguments)]
async fn run_update(
    home: &Path,
    config: &mut Config,
    trust: &mut Trust,
    installation: &Installation,
    progress: &haps::progress::Progress,
    bootstrap: Option<haps::bootstrap::Installer>,
    args: UpdateArgs,
    non_interactive: bool,
) -> Result<()> {
    let UpdateArgs {
        package,
        check,
        release_id,
        if_current,
        allow_untrusted,
        allow_warnings,
        allow_unaudited,
        audit,
        audit_review,
        json,
    } = args;
    let receipt = if bootstrap.is_some() {
        installation.receipts()?.remove(&package)
    } else {
        Some(installation.receipt(&package)?)
    };
    let minimum_attestations = receipt
        .as_ref()
        .map_or(1, |r| r.minimum_attestations.max(1));
    let was_audited = receipt.as_ref().is_some_and(|r| r.audited);
    let current = receipt.map(|r| Release::verify(r.current)).transpose()?;
    ensure!(
        if_current.is_none_or(|id| current.as_ref().is_some_and(|r| r.event.id == id)),
        "installed release changed; refresh and review the package"
    );
    let identity = current
        .as_ref()
        .map(Release::identity)
        .unwrap_or(package.clone());
    progress.stage("Reading package catalogs");
    let choices = candidates_for_version(home, config, &identity, None, target(), None).await?;
    let mut releases: Vec<_> = choices.iter().map(|c| c.release.clone()).collect();
    if let Some(cur) = &current
        && !releases.iter().any(|r| r.event.id == cur.event.id)
    {
        releases.push(cur.clone());
    }
    progress.stage("Checking release attestations and warnings");
    let refreshed = refresh_feedback(home, config, trust, &releases).await?;
    progress.clear();
    let candidate = select(
        choices,
        &identity,
        None,
        &config.aliases,
        trust,
        target(),
        Selection {
            non_interactive,
            include_untrusted: true,
            confirm_install: false,
        },
    )?;
    ensure!(
        release_id.is_none_or(|id| id == candidate.release.event.id),
        "available release changed; check for updates again"
    );
    let can_inherit = refreshed
        && !was_audited
        && minimum_attestations <= 1
        && current
            .as_ref()
            .is_some_and(|cur| can_continue_unaudited(trust, cur, &candidate.release));
    if check {
        let current = current.context("no signed receipt for this installation")?;
        let unchanged = current.event.id == candidate.release.event.id;
        if !unchanged {
            haps::update_policy::validate_upgrade(
                &current.author(),
                &current.data.package.version,
                &candidate.release.author(),
                &candidate.release.data.package.version,
            )
            .map_err(anyhow::Error::msg)?;
        }
        println!(
            "{}",
            serde_json::json!({
                "status": if unchanged { "current" } else { "available" },
                "current": release_json(&current, trust, &config.aliases),
                "release": release_json(&candidate.release, trust, &config.aliases),
                "minimum_attestations": minimum_attestations,
                "inherit_unaudited": can_inherit,
            })
        );
        return Ok(());
    }
    if let Some(installer) = &bootstrap {
        installer.validate_release(&candidate.release)?;
    }
    let audit_requested = audit
        || audit_review.audit_agent.is_some()
        || audit_review.audit_model.is_some()
        || audit_review.publish_audit.is_some();
    let inherit_unaudited = !allow_unaudited && !audit_requested && can_inherit;
    let options = AuditOptions {
        requested: audit,
        review: &audit_review,
        non_interactive,
        allow_untrusted: allow_untrusted || package.contains('/'),
        allow_warnings,
        allow_unaudited,
        inherit_unaudited,
        minimum: minimum_attestations,
    };
    let root_allow_unaudited = ensure_audited(home, config, trust, &candidate, options).await?;
    let options = AuditOptions {
        // An inherited exception is never a blanket dependency override.
        allow_unaudited: root_allow_unaudited && !inherit_unaudited,
        ..options
    };
    install_authorized_candidate(
        home,
        config,
        trust,
        installation,
        &candidate,
        options,
        allow_untrusted,
        &[],
        if_current.or_else(|| current.as_ref().map(|cur| cur.event.id)),
        json,
    )
    .await?;
    if let Some(installer) = &bootstrap {
        progress.stage("Switching to Haps-managed updates");
        installation.adopt_installer(&identity, installer)?;
    }
    progress.clear();
    print_installed(
        installation,
        &candidate.release,
        trust,
        &config.aliases,
        json,
    )
}

fn can_continue_unaudited(trust: &Trust, current: &Release, next: &Release) -> bool {
    current.identity() == next.identity()
        && trust.audits(current).is_empty()
        && trust.warnings(current).is_empty()
        && trust.warnings(next).is_empty()
        && !trust.muted(&next.author())
        && !trust.overmuted(&next.author())
}

async fn run_rollback(
    home: &Path,
    config: &Config,
    trust: &mut Trust,
    installation: &Installation,
    package: String,
    allow_unaudited: bool,
) -> Result<()> {
    let plan = installation.rollback_plan(&package)?;
    let receipts = installation.receipts()?;
    let mut to_refresh = plan.clone();
    let mut current_states = Vec::with_capacity(plan.len());
    for release in &plan {
        let receipt = receipts
            .get(&release.identity())
            .context("missing rollback receipt")?;
        let current = Release::verify(receipt.current.clone())?;
        if !to_refresh.iter().any(|r| r.event.id == current.event.id) {
            to_refresh.push(current.clone());
        }
        current_states.push((receipt, current));
    }
    let refreshed = refresh_feedback(home, config, trust, &to_refresh).await?;
    for (release, (receipt, current)) in plan.iter().zip(&current_states) {
        let inherit_unaudited = refreshed
            && !receipt.audited
            && receipt.minimum_attestations <= 1
            && can_continue_unaudited(trust, current, release);
        if allow_unaudited || inherit_unaudited {
            trust.authorize_with_policy(release, true, 0, false)?;
        } else {
            trust.authorize_install(release, true, receipt.minimum_attestations, false)?;
        }
    }
    if allow_unaudited {
        eprintln!(
            "Warning: bypassing the audit requirement. Unaudited releases can keep updating without audits at the default threshold."
        );
    }
    installation.rollback_dependencies(&package, Some(&plan), Some((&receipts, trust)))?;
    println!("Rolled back {package}");
    Ok(())
}

async fn run_claim(
    home: &Path,
    config: &mut Config,
    trust: &mut Trust,
    args: ClaimArgs,
    is_warning: bool,
    non_interactive: bool,
) -> Result<()> {
    let ClaimArgs {
        release,
        version,
        target: requested_target,
        note,
        audited,
        provenance,
        revoke,
        out,
        json,
    } = args;
    let keys = own_keys(home, config)?;
    ensure!(
        !is_warning || !audited,
        "--audited is only valid for an approval"
    );
    let audit_evidence = provenance.map(haps::audit::Evidence::manual).transpose()?;
    ensure!(
        !note.trim().is_empty(),
        "describe your finding or checked work with --note"
    );
    let release_id = if let Ok(id) = EventId::parse(&release) {
        ensure!(
            version.is_none(),
            "--version is only used with a package name"
        );
        id
    } else {
        let version = version
            .context("use publisher/package --version VERSION, or an exact release event ID")?;
        let package = resolve_package(config, &release)?;
        let candidate = select(
            candidates_for_version(
                home,
                config,
                &package,
                Some(&version),
                requested_target.as_deref().unwrap_or(target()),
                None,
            )
            .await?,
            &package,
            Some(&version),
            &config.aliases,
            trust,
            requested_target.as_deref().unwrap_or(target()),
            Selection {
                non_interactive,
                include_untrusted: false,
                confirm_install: false,
            },
        )?;
        if !json {
            eprintln!(
                "{} {} {} ({})",
                if revoke {
                    "Withdrawing claim for"
                } else if is_warning {
                    "Warning about"
                } else {
                    "Attesting to"
                },
                release_label(&candidate.release, &config.aliases),
                version,
                candidate.release.data.package.target
            );
            eprintln!("  Release: {}", candidate.release.event.id);
            eprintln!("  Claim: {}", terminal_text(&note));
        }
        candidate.release.event.id
    };
    let at = next_claim_time_ms(trust, &keys.public_key(), &release_id)?;
    let event = if let Some(evidence) = audit_evidence {
        haps::trust::attest_audit_at(&keys, release_id, note, &evidence, at)?
    } else if is_warning {
        warn_at(&keys, release_id, !revoke, note, at)?
    } else {
        attest_at(&keys, release_id, !revoke, note, at)?
    };
    trust.ingest(event.clone())?;
    save_trust(home, trust)?;
    let out = out.unwrap_or_else(|| home.join("attestations").join(format!("{}.json", event.id)));
    atomic_write(&out, &serde_json::to_vec_pretty(&event)?)?;
    publish_feedback(home, config, &event).await?;
    if json {
        println!("{}", serde_json::to_string(&event)?);
    } else {
        println!("{}", event.id);
        eprintln!("Saved signed claim: {}", out.display());
    }
    Ok(())
}

async fn run_comment(
    home: &Path,
    config: &mut Config,
    trust: &mut Trust,
    args: CommentArgs,
) -> Result<()> {
    let CommentArgs {
        package,
        text,
        release,
        reply_to,
        out,
    } = args;
    let candidate = select_discussion(
        candidates(home, config, None, Some(&package)).await?,
        &package,
        release.as_deref(),
    )?;
    refresh_feedback(
        home,
        config,
        trust,
        std::slice::from_ref(&candidate.release),
    )
    .await?;
    let mut comments = load_comments(home)?;
    let parent = reply_to.as_deref().map(EventId::parse).transpose()?;
    let parent = parent
        .map(|id| {
            comments
                .get(&id)
                .context("reply target is unavailable; try haps comments first")
        })
        .transpose()?;
    let root = if release.is_some() {
        candidate.release.event.clone()
    } else {
        let cid = candidate
            .package_card
            .as_ref()
            .context("package card is missing")?;
        let event: Event = candidate.repository.json(cid).await?;
        ensure!(
            event.pubkey == candidate.release.event.pubkey
                && tag_value(&event, "d")?
                    == format!("haps/package/{}", candidate.release.data.package.name),
            "package card publisher/name mismatch"
        );
        event
    };
    let event = comments::create(
        &own_keys(home, config)?,
        &root,
        release.is_some(),
        parent,
        text,
    )?;
    comments.ingest(event.clone())?;
    save_comments(home, &comments)?;
    if let Some(out) = out {
        atomic_write(&out, &serde_json::to_vec_pretty(&event)?)?;
    }
    publish_feedback(home, config, &event).await?;
    println!("{}", event.id);
    Ok(())
}

async fn run_comments(
    home: &Path,
    config: &mut Config,
    trust: &mut Trust,
    package: String,
    release: Option<String>,
) -> Result<()> {
    let candidate = select_discussion(
        candidates(home, config, None, Some(&package)).await?,
        &package,
        release.as_deref(),
    )?;
    refresh_feedback(
        home,
        config,
        trust,
        std::slice::from_ref(&candidate.release),
    )
    .await?;
    let scope = if release.is_some() {
        Scope::release(&candidate.release)
    } else {
        Scope::package(&candidate.release)
    };
    let comments = load_comments(home)?;
    for event in comments.thread(&scope) {
        if trust.muted(&event.pubkey.to_hex()) {
            continue;
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "event": event, "follow_distance": trust.distance(&event.pubkey.to_hex()),
            }))?
        );
    }
    Ok(())
}

fn run_list(
    home: &Path,
    config: &Config,
    trust: &Trust,
    installation: &Installation,
    json: bool,
) -> Result<()> {
    let profiles = if json {
        load_profiles(home)?
    } else {
        BTreeMap::new()
    };
    let mut releases = Vec::new();
    for (id, receipt) in installation.receipts()? {
        let release = Release::verify(receipt.current)?;
        if json {
            let mut row = release_json(&release, trust, &config.aliases);
            if let Some(profile) = profiles
                .get(&release.author())
                .and_then(haps::profile::parse_profile_event)
            {
                row["publisher_profile"] = serde_json::json!(profile);
            }
            releases.push(row);
        } else {
            println!(
                "{id}\t{}\t{}",
                release.data.package.version, release.event.id
            );
        }
    }
    if json {
        println!("{}", serde_json::to_string(&releases)?);
    }
    Ok(())
}

fn run_follow(
    home: &Path,
    config: &Config,
    trust: &mut Trust,
    public_key: String,
    export: Option<PathBuf>,
) -> Result<()> {
    let keys = own_keys(home, config)?;
    let public_key = nostr::PublicKey::parse(&resolve_key(config, &public_key)?)?;
    let old = trust
        .events()
        .into_iter()
        .find(|e| e.kind == Kind::ContactList && e.pubkey == keys.public_key());
    let mut tags: Vec<Tag> = old
        .as_ref()
        .map(|e| e.tags.iter().cloned().collect())
        .unwrap_or_default();
    if !tags.iter().any(|t| {
        t.as_slice().first().is_some_and(|v| v == "p")
            && t.as_slice().get(1) == Some(&public_key.to_hex())
    }) {
        tags.push(Tag::public_key(public_key));
    }
    let previous_next = old
        .as_ref()
        .map(|e| {
            e.created_at
                .as_secs()
                .checked_add(1)
                .context("follow timestamp overflow")
        })
        .transpose()?
        .unwrap_or(0);
    let timestamp = Timestamp::from(Timestamp::now().as_secs().max(previous_next));
    let event = EventBuilder::new(
        Kind::ContactList,
        old.as_ref().map(|e| e.content.as_str()).unwrap_or(""),
    )
    .tags(tags)
    .custom_created_at(timestamp)
    .sign_with_keys(&keys)?;
    trust.ingest(event.clone())?;
    save_trust(home, trust)?;
    if let Some(path) = export {
        atomic_write(&path, &serde_json::to_vec_pretty(&event)?)?;
    }
    println!("Following {} locally", public_key.to_hex());
    Ok(())
}

fn run_installed(
    home: &Path,
    installation: &Installation,
    guard: std::fs::File,
    args: RunArgs,
) -> Result<u8> {
    let RunArgs {
        package,
        command,
        args,
    } = args;
    #[cfg(target_os = "macos")]
    if command.is_none() {
        let release = Release::verify(installation.receipt(&package)?.current)?;
        if let Some(app) = release.data.package.app {
            let path = installation.path(&package)?.join(safe_path(&app)?);
            let mut process = std::process::Command::new("open");
            if let Some(runtime) = installation.runtime_path(&package)? {
                let mut value = std::ffi::OsString::from("PATH=");
                value.push(runtime);
                process.arg("--env").arg(value);
            }
            drop(guard);
            let status = process
                .arg("-a")
                .arg(path)
                .arg("--args")
                .args(args)
                .status()?;
            return Ok(if status.success() { 0 } else { 1 });
        }
    }
    let executable = installation.command(&package, command.as_deref())?;
    let mut process = std::process::Command::new(executable);
    if let Some(path) = installation.runtime_path(&package)? {
        process.env("PATH", path);
    }
    process.env("HAPS_HOME", home);
    #[cfg(target_os = "linux")]
    process.env(
        "XDG_DATA_DIRS",
        haps::launch::linux_data_dirs(
            &installation.path(&package)?,
            std::env::var_os("XDG_DATA_DIRS").as_deref(),
        )?,
    );
    drop(guard);
    let status = process.args(args).status()?;
    Ok(status
        .code()
        .and_then(|c| u8::try_from(c).ok())
        .unwrap_or(1))
}

type BoxFuture<'a, T = Result<()>> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + 'a>>;

#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn dispatch_command<'a>(
    home: &'a Path,
    config: &'a mut Config,
    trust: &'a mut Trust,
    installation: &'a Installation,
    progress: &'a haps::progress::Progress,
    bootstrap: Option<haps::bootstrap::Installer>,
    guard: std::fs::File,
    command: Command,
    explicit_home: bool,
    non_interactive: bool,
) -> BoxFuture<'a, Result<u8>> {
    match command {
        Command::Audit { action } => Box::pin(async move {
            cli_audit::run(home, config, trust, installation, *action, non_interactive).await?;
            Ok(0)
        }),
        Command::Target
        | Command::Gui
        | Command::Artwork(_)
        | Command::UploadArtwork { .. }
        | Command::Init(_) => {
            unreachable!()
        }
        Command::Add(args) => Box::pin(async move {
            run_add(home, config, trust, args, explicit_home, non_interactive).await?;
            Ok(0)
        }),
        Command::Catalog { action } => Box::pin(async move {
            cli_catalogs::run(home, config, trust, action).await?;
            Ok(0)
        }),
        Command::StartingPoint(StartingPointArgs { public_key, clear }) => {
            let result = (|| -> Result<u8> {
                if clear {
                    config.starting_point = None;
                    save_config(home, config)?;
                    println!("Starting point disabled");
                } else if let Some(key) = public_key {
                    config.starting_point = Some(resolve_key(config, &key)?);
                    save_config(home, config)?;
                }
                println!("{}", config.starting_point.as_deref().unwrap_or("none"));
                Ok(0)
            })();
            Box::pin(std::future::ready(result))
        }
        Command::Alias { action } => {
            let result = (|| -> Result<u8> {
                match action {
                    AliasAction::Add { name, public_key } => {
                        let key = ensure_public_key(&public_key)?;
                        haps::aliases::add(&name, &key)?;
                        println!("{name}: {key}");
                    }
                    AliasAction::List => {
                        println!("{}", serde_json::to_string_pretty(&config.aliases)?)
                    }
                    AliasAction::Remove { name } => {
                        haps::aliases::remove(&name)?;
                    }
                }
                Ok(0)
            })();
            Box::pin(std::future::ready(result))
        }
        Command::Identity { action } => {
            let result = (|| -> Result<u8> {
                match action {
                    IdentityAction::Init => {
                        let path = home.join("identity.key");
                        ensure!(
                            !path.exists(),
                            "identity already exists; use `haps identity show`"
                        );
                        let keys = create_identity_key(home, config)?;
                        println!("{}", keys.public_key().to_hex());
                    }
                    IdentityAction::Use { public_key } => {
                        config.identity = Some(ensure_public_key(&public_key)?);
                        save_config(home, config)?;
                        println!("{}", config.identity.as_deref().unwrap());
                    }
                    IdentityAction::Show => {
                        println!(
                            "{}",
                            config
                                .identity
                                .as_deref()
                                .context("no identity configured")?
                        )
                    }
                }
                Ok(0)
            })();
            Box::pin(std::future::ready(result))
        }
        Command::Pack(args) => Box::pin(async move {
            run_pack(home, args, explicit_home, non_interactive).await?;
            Ok(0)
        }),
        Command::Manifest(ManifestArgs {
            path,
            package,
            target: selected_target,
        }) => {
            let result = (|| -> Result<u8> {
                let manifest = haps::build::manifest::Manifest::select(
                    &read_text(&path)?,
                    selected_target.as_deref().unwrap_or(target()),
                    package.as_deref(),
                )?;
                manifest.package.validate()?;
                println!("{}", serde_json::to_string_pretty(&manifest)?);
                Ok(0)
            })();
            Box::pin(std::future::ready(result))
        }
        Command::Link(LinkArgs { package, bin_dir }) => {
            let result = (|| -> Result<u8> {
                let package = resolve_package(config, &package)?;
                let directory = installation.link(&package, bin_dir.as_deref())?;
                println!(
                    "Linked commands in {}. Add this directory to PATH before other installations.",
                    directory.display()
                );
                Ok(0)
            })();
            Box::pin(std::future::ready(result))
        }
        Command::Security(SecurityArgs {
            rules,
            scanner,
            disable,
        }) => {
            let result =
                haps::security::configure(home, rules.as_deref(), scanner.as_deref(), disable)
                    .map(|()| 0);
            Box::pin(std::future::ready(result))
        }
        Command::ImportRelease(args) => Box::pin(async move {
            run_import_release(home, config, args).await?;
            Ok(0)
        }),
        Command::Publish(args) => Box::pin(async move {
            run_publish(home, config, args).await?;
            Ok(0)
        }),
        Command::Sync => Box::pin(async move {
            run_sync(home, config, trust).await?;
            Ok(0)
        }),
        Command::Index { action } => Box::pin(async move {
            run_index(home, config, trust, action).await?;
            Ok(0)
        }),
        Command::Build(args) => Box::pin(async move {
            cli_source::execute_build(home, config, trust, installation, args, non_interactive)
                .await?;
            Ok(0)
        }),
        Command::Source { action } => Box::pin(async move {
            run_source(home, config, action).await?;
            Ok(0)
        }),
        Command::Search(SearchArgs {
            query,
            json,
            stream,
            wait_seconds,
        }) => Box::pin(async move {
            cli_search::run(home, config, trust, &query, json, stream, wait_seconds).await?;
            Ok(0)
        }),
        Command::Info(args) => Box::pin(async move {
            run_info(home, config, trust, args, non_interactive).await?;
            Ok(0)
        }),
        Command::Install(args) => Box::pin(async move {
            cli_install::install(
                home,
                config,
                trust,
                installation,
                progress,
                args,
                non_interactive,
            )
            .await?;
            Ok(0)
        }),
        Command::Update(args) => Box::pin(async move {
            run_update(
                home,
                config,
                trust,
                installation,
                progress,
                bootstrap,
                args,
                non_interactive,
            )
            .await?;
            Ok(0)
        }),
        Command::Run(args) => {
            let result = run_installed(home, installation, guard, args);
            Box::pin(std::future::ready(result))
        }
        Command::Path(PathArgs { package }) => {
            let result = installation.path(&package).map(|p| {
                println!("{}", p.display());
                0
            });
            Box::pin(std::future::ready(result))
        }
        #[cfg(target_os = "linux")]
        Command::Omarchy(OmarchyArgs { remove, menu }) => {
            let result = (|| -> Result<u8> {
                let mut process = std::process::Command::new("python3");
                process
                    .arg("-c")
                    .arg(include_str!("integrations/omarchy.py"))
                    .arg(std::env::current_exe()?)
                    .arg(home);
                if remove {
                    process.arg("--remove");
                } else if menu {
                    process.arg("--menu");
                }
                // Picker actions invoke Haps again with the same home.
                drop(guard);
                ensure!(
                    process.status()?.success(),
                    "Omarchy menu integration failed"
                );
                Ok(0)
            })();
            Box::pin(std::future::ready(result))
        }
        Command::List(ListArgs { json }) => {
            let result = run_list(home, config, trust, installation, json).map(|()| 0);
            Box::pin(std::future::ready(result))
        }
        Command::Rollback(RollbackArgs {
            package,
            allow_unaudited,
        }) => Box::pin(async move {
            run_rollback(home, config, trust, installation, package, allow_unaudited).await?;
            Ok(0)
        }),
        Command::Remove(RemoveArgs {
            package,
            if_current,
        }) => {
            let result = installation.remove_checked(&package, if_current).map(|()| {
                println!("Removed {package}");
                0
            });
            Box::pin(std::future::ready(result))
        }
        Command::Follow(FollowArgs { public_key, export }) => {
            let result = run_follow(home, config, trust, public_key, export).map(|()| 0);
            Box::pin(std::future::ready(result))
        }
        Command::Import(ImportArgs { events }) => {
            let result = (|| -> Result<u8> {
                let value: serde_json::Value = read_json(&events)?;
                let events: Vec<Event> = if value.is_array() {
                    serde_json::from_value(value)?
                } else {
                    vec![serde_json::from_value(value)?]
                };
                ensure!(events.len() <= 10_000, "too many events");
                let count = events.len();
                ingest_feedback_events(home, trust, events)?;
                println!("Imported {count} signed events");
                Ok(0)
            })();
            Box::pin(std::future::ready(result))
        }
        Command::Attest(args) => Box::pin(async move {
            run_claim(home, config, trust, args, false, non_interactive).await?;
            Ok(0)
        }),
        Command::Warn(args) => Box::pin(async move {
            run_claim(home, config, trust, args, true, non_interactive).await?;
            Ok(0)
        }),
        Command::Comment(args) => Box::pin(async move {
            run_comment(home, config, trust, args).await?;
            Ok(0)
        }),
        Command::Comments(CommentsArgs { package, release }) => Box::pin(async move {
            run_comments(home, config, trust, package, release).await?;
            Ok(0)
        }),
    }
}

async fn execute(mut cli: Cli) -> Result<u8> {
    haps::set_verbose_diagnostics(cli.verbose);
    let non_interactive = cli.non_interactive || cli.command.json();
    haps::progress::Progress::plain_output(non_interactive);
    let bootstrap = if matches!(&cli.command, Command::Update(args) if args.package == "haps") {
        let installer = haps::bootstrap::Installer::current()?;
        if installer.is_none() && haps::bootstrap::cargo_installation()? {
            anyhow::bail!(
                "This Haps installation is managed by Cargo. To update it, run `cargo install haps --locked`. No changes made."
            );
        }
        installer
    } else {
        None
    };
    if bootstrap.is_some()
        && let Command::Update(args) = &mut cli.command
    {
        args.package = haps::bootstrap::package()?;
    }
    let (progress, _reporter) = haps::progress::Progress::stderr(
        !cli.command.json() && matches!(cli.command, Command::Install(_) | Command::Update(_)),
    )?;
    match &cli.command {
        Command::Install(args) => {
            progress.stage(format!(
                "Preparing to install {}",
                terminal_text(&args.package)
            ));
        }
        Command::Update(args) => {
            progress.stage(format!(
                "Checking for updates to {}",
                terminal_text(&args.package)
            ));
        }
        _ => {}
    }
    if let Command::Init(args) = &cli.command {
        let spec = haps::init::create(args)?;
        if args.json {
            println!(
                "{}",
                serde_json::to_string(
                    &serde_json::json!({"status": "created", "manifest": args.out, "package": spec})
                )?
            );
        } else {
            println!("Created {}", args.out.display());
            println!(
                "Check the metadata, then pack it with `haps pack <manifest> --payload <directory> --out <catalog>`."
            );
        }
        return Ok(0);
    }
    if matches!(cli.command, Command::Target) {
        println!("{}", target());
        return Ok(0);
    }
    if let Command::UploadArtwork { file, server } = cli.command {
        println!("{}", Box::pin(haps::artwork::upload(&file, &server)).await?);
        return Ok(0);
    }
    if let Command::Artwork(args) = cli.command {
        Box::pin(run_artwork(args)).await?;
        return Ok(0);
    }
    let explicit_home = cli.home.is_some();
    let home = cli
        .home
        .or_else(|| dirs::data_local_dir().map(|p| p.join("haps")))
        .context("set HAPS_HOME or --home")?;
    if matches!(cli.command, Command::Gui) {
        let python = if cfg!(windows) { "python" } else { "python3" };
        let python = std::env::var_os("HAPS_PYTHON").unwrap_or_else(|| python.into());
        let script = tempfile::Builder::new()
            .suffix(".py")
            .tempfile()?
            .into_temp_path();
        fs::write(&script, include_bytes!("../hapstore/desktop/hapstore.py"))?;
        let mut gui = std::process::Command::new(python);
        gui.arg("-I")
            .arg(&script)
            .arg("--haps")
            .arg(std::env::current_exe()?);
        gui.arg("--home").arg(&home);
        if cli.no_defaults {
            gui.env("HAPS_NO_DEFAULTS", "true");
        }
        let status = gui
            .status()
            .context("Iris App Store requires Python 3 with Tk")?;
        return Ok(if status.success() { 0 } else { 1 });
    }
    fs::create_dir_all(&home)?;
    let home = home.canonicalize()?;
    let guard = lock_with_wait(&home.join(".cli.lock"), || {
        progress.stage("Waiting for another Haps command");
    })?;
    progress.stage("Loading saved social graph");
    let config_file = home.join("config.json");
    let mut config: Config = if config_file.exists() {
        read_json(&config_file)?
    } else {
        fresh_config(cli.no_defaults)?
    };
    if config.discovery_defaults_version < DISCOVERY_DEFAULTS_VERSION {
        let legacy_index = config.indexes.get("haps").is_some_and(|source| {
            source.location == LEGACY_INDEX_LOCATION && source.author == LEGACY_INDEX_AUTHOR
        });
        let original_defaults = config.discovery_defaults_version == 0
            && (config.starting_point.is_some() || config.sources.contains_key("iris"));
        if !cli.no_defaults && (legacy_index || original_defaults) {
            if legacy_index {
                config.indexes.remove("haps");
            }
            discovery_presets(&mut config)?;
            let npub = hashtree_config::DEFAULT_SOCIALGRAPH_ENTRYPOINT_NPUB;
            let author = ensure_public_key(npub)?;
            // Replace only the exact old automatic source, retaining custom
            // source locations, publisher pins, and explicitly removed presets.
            if config.sources.get("iris").is_some_and(|source| {
                source.location == format!("htree://{npub}/haps-packages")
                    && source.author == author
            }) {
                config.sources.remove("iris");
            }
        }
        config.discovery_defaults_version = DISCOVERY_DEFAULTS_VERSION;
        save_config(&home, &config)?;
    }
    config.aliases = haps::aliases::read()?;
    if !config_file.exists() {
        if config.starting_point.is_some() {
            let name = hashtree_config::DEFAULT_SOCIALGRAPH_ENTRYPOINT_ALIAS;
            if !config.aliases.contains_key(name) {
                haps::aliases::add(name, hashtree_config::DEFAULT_SOCIALGRAPH_ENTRYPOINT_NPUB)?;
                config.aliases = haps::aliases::read()?;
            }
            eprintln!(
                "Starting point: Sirius Business Ltd (maintainer). Use `haps starting-point` to inspect or change it; `haps starting-point --clear` disables it."
            );
        }
        save_config(&home, &config)?;
    }
    let mut trust = load_trust(&home, &config)?;
    match &mut cli.command {
        Command::Install(args) if cli_hash::reference(&args.package)?.is_some() => {}
        Command::Install(InstallArgs { package, .. })
        | Command::Info(InfoArgs { package, .. })
        | Command::Update(UpdateArgs { package, .. })
        | Command::Run(RunArgs { package, .. })
        | Command::Path(PathArgs { package })
        | Command::Rollback(RollbackArgs { package, .. })
        | Command::Remove(RemoveArgs { package, .. })
        | Command::Comment(CommentArgs { package, .. })
        | Command::Comments(CommentsArgs { package, .. }) => {
            *package = resolve_package(&config, package)?;
        }
        _ => {}
    }
    match &cli.command {
        Command::Install(args) if cli_hash::reference(&args.package)?.is_some() => {}
        Command::Install(InstallArgs { package, .. })
        | Command::Info(InfoArgs { package, .. })
        | Command::Update(UpdateArgs { package, .. })
        | Command::Comment(CommentArgs { package, .. })
        | Command::Comments(CommentsArgs { package, .. }) => {
            progress.stage("Looking up packages and social trust");
            Box::pin(refresh_discovery(
                &home,
                &mut config,
                &mut trust,
                parse_publisher(package)?,
                Some(package.rsplit('/').next().unwrap()),
                None,
            ))
            .await?;
        }
        _ => {}
    }
    let installation = Installation::new(home.clone())?.with_progress(progress.clone());
    dispatch_command(
        &home,
        &mut config,
        &mut trust,
        &installation,
        &progress,
        bootstrap,
        guard,
        cli.command,
        explicit_home,
        non_interactive,
    )
    .await
}

fn networking_enabled(config: &Config) -> bool {
    config.starting_point.is_some() || std::env::var_os("NOSTR_RELAYS").is_some()
}

async fn publish_scan(home: &Path, config: &Config, event: Event) -> Result<()> {
    let mut comments = load_comments(home)?;
    comments.ingest(event.clone())?;
    save_comments(home, &comments)?;
    publish_feedback(home, config, &event).await?;
    eprintln!(
        "Signed source scan: {} (evidence only; no release endorsement)",
        event.id
    );
    Ok(())
}

async fn publish_feedback(home: &Path, config: &Config, event: &Event) -> Result<()> {
    let discovery = Discovery::open(home)?;
    discovery.queue(std::slice::from_ref(event))?;
    if networking_enabled(config) {
        let result = async {
            match haps::discovery::relay_bus(home).await? {
                Some(bus) => discovery.flush(&bus).await.map(Some),
                None => Ok(None),
            }
        }
        .await;
        match result {
            Ok(Some(0)) => eprintln!("Signed feedback acknowledged by a relay"),
            Ok(Some(_)) | Ok(None) => eprintln!("Signed feedback queued; retry with haps sync"),
            Err(error) => eprintln!("Signed feedback queued: {error:#}. Retry with haps sync"),
        }
    }
    Ok(())
}

async fn optional_relay_bus(
    home: &Path,
    config: &Config,
    purpose: &str,
) -> Option<Arc<nostr_pubsub_relay::RelayEventBus>> {
    if !networking_enabled(config) {
        return None;
    }
    match haps::discovery::relay_bus(home).await {
        Ok(bus) => bus.map(Arc::new),
        Err(error) => {
            if haps::verbose_diagnostics() {
                eprintln!("Relay {purpose} unavailable; using indexes: {error:#}");
            } else {
                eprintln!("Relay {purpose} unavailable; using indexes.");
            }
            None
        }
    }
}

fn configured_indexes(config: &Config) -> Vec<(String, String)> {
    config
        .indexes
        .values()
        .map(|source| (source.location.clone(), source.author.clone()))
        .collect()
}

/// Listing edits can come from another publisher process after the last release.
/// Read only signed software heads here; package payloads are already prepared.
async fn refresh_publisher_listings(
    home: &Path,
    config: &Config,
    keys: &Keys,
) -> Result<Discovery> {
    let discovery = Discovery::open(home)?;
    // Publication explicitly writes to these relays even without discovery
    // presets. Read the same destinations before replacing a signed listing.
    let relay = haps::discovery::relay_bus(home).await?.map(Arc::new);
    let indexes = configured_indexes(config);
    if relay.is_some() || !indexes.is_empty() {
        let lookup = discovery
            .event_lookup(relay, &indexes, std::time::Duration::from_secs(3))
            .await?;
        let filter = nostr::Filter::new()
            .kind(haps::discovery::SOFTWARE_KIND)
            .author(keys.public_key());
        discovery.ingest(lookup.query(vec![filter]).await?).await?;
    }
    Ok(discovery)
}

async fn refresh_feedback(
    home: &Path,
    config: &Config,
    trust: &mut Trust,
    releases: &[Release],
) -> Result<bool> {
    if releases.is_empty() {
        return Ok(false);
    }
    let result = async {
        let (relay, relay_failed) = if networking_enabled(config) {
            match haps::discovery::relay_bus(home).await {
                Ok(bus) => (bus.map(Arc::new), false),
                Err(error) => {
                    if haps::verbose_diagnostics() {
                        eprintln!("Relay feedback unavailable; using indexes: {error:#}");
                    } else {
                        eprintln!("Relay feedback unavailable; using indexes.");
                    }
                    (None, true)
                }
            }
        } else {
            (None, false)
        };
        let indexes = configured_indexes(config);
        if relay_failed && indexes.is_empty() {
            return Ok::<_, anyhow::Error>((Vec::new(), false));
        }
        let lookup = Discovery::open(home)?
            .event_lookup(relay, &indexes, std::time::Duration::from_secs(3))
            .await?;
        let batches = futures::future::try_join_all(
            releases
                .chunks(128)
                .map(|batch| haps::feedback::refresh_with_status(&lookup, batch)),
        )
        .await?;
        let available = batches.iter().all(|(_, ok)| *ok);
        let events = batches.into_iter().flat_map(|(events, _)| events).collect();
        Ok::<_, anyhow::Error>((events, available))
    }
    .await;
    let (events, available) = match result {
        Ok(result) => result,
        Err(error) => {
            if haps::verbose_diagnostics() {
                eprintln!(
                    "Feedback refresh unavailable; cached findings may be incomplete: {error:#}"
                );
            } else {
                eprintln!("Feedback refresh unavailable; cached findings may be incomplete.");
            }
            return Ok(false);
        }
    };
    ingest_feedback_events(home, trust, events)?;
    Ok(available)
}

async fn flush_announcements(
    home: &Path,
    discovery: &Discovery,
    events: &[Event],
    acknowledged: &str,
    pending_message: impl FnOnce(usize) -> String,
) -> Result<()> {
    let Some(bus) = haps::discovery::relay_bus(home).await? else {
        anyhow::bail!(
            "{} (no Nostr relays configured; configure NOSTR_RELAYS or start a local daemon)",
            pending_message(events.len())
        );
    };
    let pending = discovery.flush_events(&bus, events).await?;
    ensure!(pending == 0, "{}", pending_message(pending));
    println!("{acknowledged}");
    let historical = discovery.pending()?;
    if historical > 0 {
        eprintln!("{historical} unrelated announcements remain queued; retry with haps sync");
    }
    Ok(())
}

async fn flush_discovery(home: &Path, discovery: &Discovery, events: &[Event]) -> Result<()> {
    flush_announcements(
        home,
        discovery,
        events,
        "Announcements acknowledged by a relay",
        |pending| {
            format!("{pending} publication announcements remain queued; retry with haps sync")
        },
    )
    .await
}

async fn discover_social_indexes(
    home: &Path,
    config: &mut Config,
    trust: &mut Trust,
    discovery: &Discovery,
    relay: Option<&Arc<nostr_pubsub_relay::RelayEventBus>>,
) -> Result<()> {
    use haps::event_catalog::{INDEX_KIND, IndexAnnouncement};
    let indexes = configured_indexes(config);
    let lookup = discovery
        .event_lookup(relay.cloned(), &indexes, std::time::Duration::from_secs(2))
        .await?;
    let mut queried = BTreeSet::new();
    for _ in 0..2 {
        let authors: Vec<_> = trust
            .discovery_authors(1)
            .into_iter()
            .filter(|key| queried.insert(*key))
            .collect();
        if authors.is_empty() {
            break;
        }
        let events = lookup
            .query(vec![
                nostr::Filter::new()
                    .kinds([Kind::ContactList, Kind::MuteList])
                    .authors(authors)
                    .limit(512),
            ])
            .await?;
        if trust.ingest_valid(events, |_, error| {
            eprintln!("Invalid social event: {error:#}")
        })? {
            save_trust(home, trust)?;
        }
    }
    let authors = trust.discovery_authors(2);
    if !authors.is_empty() {
        let events = lookup
            .query(vec![
                nostr::Filter::new()
                    .kinds([INDEX_KIND, APP_KIND])
                    .custom_tag(
                        nostr::SingleLetterTag::lowercase(nostr::Alphabet::L),
                        "hashtree",
                    )
                    .authors(authors)
                    .limit(256),
            ])
            .await?;
        discovery.ingest(events).await?;
    }
    let discovered: Vec<_> = discovery
        .events(vec![nostr::Filter::new().kinds([INDEX_KIND, APP_KIND])])
        .await?
        .into_iter()
        .filter_map(|event| IndexAnnouncement::verify(event).ok())
        .collect();
    sync_social_indexes(config, trust, &discovered)
}

async fn refresh_discovery(
    home: &Path,
    config: &mut Config,
    trust: &mut Trust,
    publisher: Option<nostr::PublicKey>,
    package: Option<&str>,
    query: Option<&str>,
) -> Result<()> {
    let discovery = Discovery::open(home)?;
    let relay = optional_relay_bus(home, config, "discovery").await;
    discover_social_indexes(home, config, trust, &discovery, relay.as_ref()).await?;
    let indexes = configured_indexes(config);
    discovery
        .lookup_sources(
            relay,
            &indexes,
            publisher,
            package,
            query,
            std::time::Duration::from_secs(3),
        )
        .await?;
    for announcement in discovery.announcements(publisher).await? {
        if announcement.head.is_some() {
            continue;
        }
        if let Some(query) = query {
            let text =
                format!("{} {}", announcement.name, announcement.event.content).to_lowercase();
            if !query
                .split_whitespace()
                .any(|term| text.contains(&term.to_lowercase()))
            {
                continue;
            }
        }
        record_legacy_source(config, &announcement);
    }
    save_config(home, config)
}

#[cfg(test)]
mod stack_tests {
    use super::*;

    #[test]
    fn missing_explicit_release_reports_incomplete_observation_without_social_hint() {
        let keys = Keys::generate();
        let package = format!("{}/hello", keys.public_key().to_hex());
        let version = "2.0.0".parse().unwrap();
        let error = select(
            vec![],
            &package,
            Some(&version),
            &BTreeMap::new(),
            &Trust::new(keys.public_key().to_hex()),
            target(),
            Selection {
                non_interactive: true,
                include_untrusted: false,
                confirm_install: false,
            },
        )
        .err()
        .expect("no observed release")
        .to_string();
        assert!(error.contains("version 2.0.0"));
        assert!(error.contains("discovery may be incomplete"));
        assert!(!error.contains("require an explicit"));
    }

    #[test]
    fn command_dispatch_runs_on_a_small_stack() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_path_buf();
        // Exercise both CLI parsing and command execution inside half of
        // Windows's 1 MiB default main-thread stack.
        let code = std::thread::Builder::new()
            .stack_size(512 * 1024)
            .spawn(move || {
                let target_cli = Cli::try_parse_from(["haps", "--no-defaults", "target"]).unwrap();
                let init_cli = Cli::try_parse_from([
                    "haps",
                    "--no-defaults",
                    "--home",
                    home.to_str().unwrap(),
                    "identity",
                    "init",
                ])
                .unwrap();
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                assert_eq!(runtime.block_on(Box::pin(execute(target_cli))).unwrap(), 0);
                runtime.block_on(Box::pin(execute(init_cli))).unwrap()
            })
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(code, 0);
    }
}
