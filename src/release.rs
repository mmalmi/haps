//! Adapt the shared Hashtree/Iris Git release directory to signed Haps packages.
use crate::{install::resolve_publisher_keys, model::*, repository::Repository};
use anyhow::{Context, Result, ensure};
use clap::Args;
use nostr::Keys;
use serde::Deserialize;
use std::{
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Args)]
pub struct ReleaseArgs {
    /// Existing verified release directory containing release.json and assets.
    pub directory: PathBuf,
    /// Declarative package-to-asset mappings checked into the releasing project.
    #[arg(long)]
    pub config: PathBuf,
    /// Explicit immutable release tag; never selects latest implicitly.
    #[arg(long)]
    pub tag: String,
    #[arg(long, env = "HAPS_KEY_FILE")]
    pub key_file: Option<PathBuf>,
    /// Validate signer, checksums and package layouts without signing or publishing.
    #[arg(long, conflicts_with_all = ["publish", "publish_source"])]
    pub check: bool,
    /// Push and cold-fetch the pinned Hashtree source before publishing release assets.
    #[arg(long, conflicts_with = "publish")]
    pub publish_source: bool,
    /// Upload and announce the signed packages after preparation.
    #[arg(long)]
    pub publish: bool,
    /// Require this signed listing head to be current for a package in the import (repeatable).
    #[arg(long, requires = "publish", value_name = "EVENT_ID")]
    pub expect_listing_head: Vec<nostr::EventId>,
}

#[derive(Deserialize)]
struct Config {
    catalog: String,
    publisher: String,
}
#[derive(Deserialize)]
struct PreparedAsset {
    name: String,
    path: PathBuf,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    targets: Vec<String>,
    #[serde(default)]
    executable: Option<String>,
}

#[derive(Deserialize)]
struct PreparedMeta {
    #[serde(default)]
    tag: Option<String>,
    #[serde(default)]
    channel: Option<String>,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    published_at: Option<i64>,
    #[serde(default)]
    min_version: Option<String>,
    #[serde(default)]
    assets: Vec<PreparedAsset>,
}

impl PreparedMeta {
    fn into_input(self) -> crate::repository::ReleaseMetaInput {
        crate::repository::ReleaseMetaInput {
            tag: self.tag,
            channel: self.channel,
            notes: self.notes,
            published_at: self.published_at,
            min_version: self.min_version,
            assets: self
                .assets
                .into_iter()
                .map(|asset| crate::repository::ReleaseAssetInput {
                    name: asset.name,
                    path: asset.path,
                    kind: asset.kind,
                    targets: asset.targets,
                    executable: asset.executable,
                })
                .collect(),
        }
    }
}

#[derive(Deserialize)]
struct Prepared {
    spec: PackageSpec,
    payload: PathBuf,
    #[serde(default)]
    meta: Option<PreparedMeta>,
}

pub struct PreparedRelease {
    pub directory: PathBuf,
    pub catalog: String,
    pub keys: Keys,
    pub releases: std::collections::BTreeSet<nostr::EventId>,
    pub packages: std::collections::BTreeSet<String>,
}

pub async fn prepare(args: &ReleaseArgs, home: &Path) -> Result<Option<PreparedRelease>> {
    let config: Config = read_json(&args.config)?;
    safe_name(&config.catalog)?;
    ensure!(
        !config
            .publisher
            .trim()
            .to_ascii_lowercase()
            .starts_with("nsec1"),
        "release config publisher must be a public key (npub1... or 64-char hex), never a secret key"
    );
    let expected_publisher = nostr::PublicKey::parse(config.publisher.trim())?;
    let keys = resolve_publisher_keys(home, args.key_file.as_deref(), Some(expected_publisher))?;
    let stage = tempfile::tempdir()?;
    let python = std::env::var_os("HAPS_PYTHON").unwrap_or_else(|| "python3".into());
    let status = Command::new(python)
        .arg("-c")
        .arg(include_str!("integrations/release.py"))
        .arg(&args.directory)
        .arg(&args.config)
        .arg(stage.path())
        .arg(&args.tag)
        .arg(if args.check { "check" } else { "final" })
        .status()
        .context("release preparation needs Python 3.9 or newer")?;
    ensure!(status.success(), "release preparation failed");
    let plan: Vec<Prepared> = read_json(&stage.path().join("plan.json"))?;
    let directory = home.join("catalogs").join(&config.catalog);
    let mut coordinates = std::collections::BTreeSet::new();
    for package in &plan {
        package.spec.validate()?;
        ensure!(
            coordinates.insert((
                &package.spec.name,
                &package.spec.version,
                &package.spec.target
            )),
            "duplicate package target in release mapping"
        );
    }
    if args.publish_source {
        ensure!(
            plan.iter().all(|p| p
                .spec
                .source
                .as_ref()
                .is_some_and(|s| s.git.starts_with("htree://"))),
            "source publication requires an explicit htree:// source URL for every package"
        );
        crate::source_publication::publish(
            plan.iter().filter_map(|p| p.spec.source.as_ref()),
            keys.public_key(),
            args.config
                .canonicalize()?
                .parent()
                .context("release config has no parent")?,
            crate::source_publication::Mode::PublishAndVerify,
        )?;
        println!("Published and verified source for {}", args.tag);
        return Ok(None);
    }
    let plan_len = plan.len();
    if args.check {
        let temporary = Repository::local(stage.path().join("verified"))?;
        let existing = if directory.join("packages/catalog.json").exists() {
            let repo = Repository::local(directory.join("packages"))?;
            repo.releases(&repo.catalog(&keys.public_key().to_hex()).await?)
                .await?
        } else {
            Vec::new()
        };
        for package in plan {
            let previous = existing.iter().find(|r| {
                r.data.package.name == package.spec.name
                    && r.data.package.version == package.spec.version
                    && r.data.package.target == package.spec.target
            });
            let mode = previous
                .map(crate::repository::rebuild_mode)
                .transpose()?
                .unwrap_or_default();
            let manifest = temporary
                .pack_payload_with_mode(&package.spec, &package.payload, mode)
                .await?;
            let meta_input = package.meta.map(PreparedMeta::into_input);
            let meta = match meta_input.as_ref().filter(|m| !m.is_empty()) {
                Some(input) => Some(temporary.pack_release_meta_with_mode(input, mode).await?),
                None => None,
            };
            if let Some(previous) = previous {
                ensure!(
                    previous.data.package == package.spec
                        && previous.data.manifest == manifest
                        && previous.meta == meta,
                    "immutable release differs from its existing package; publish a new version"
                );
            }
        }
        println!("Verified {} package payloads for {}", plan_len, args.tag);
        return Ok(None);
    }
    let repo = Repository::local(directory.join("packages"))?;
    let discovery = crate::discovery::Discovery::open(&directory)?;
    let mut releases = std::collections::BTreeSet::new();
    let mut packages = std::collections::BTreeSet::new();
    for package in plan {
        let meta_input = package.meta.map(PreparedMeta::into_input);
        let release = repo
            .publish_reusable_with_meta(&keys, package.spec, &package.payload, meta_input.as_ref())
            .await?;
        println!(
            "Prepared {} {} {}",
            release.data.package.name, release.data.package.version, release.data.package.target
        );
        releases.insert(release.event.id);
        packages.insert(release.data.package.name.clone());
        discovery.ingest([release.event]).await?;
    }
    Ok(Some(PreparedRelease {
        directory: directory.join("packages"),
        catalog: config.catalog,
        keys,
        releases,
        packages,
    }))
}
