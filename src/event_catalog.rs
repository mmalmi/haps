//! A catalog is a selected index of original Nostr events, advertised by its owner.
use crate::{
    discovery::{Announcement, Discovery},
    model::*,
};
use anyhow::{Context, Result, ensure};
use hashtree_core::Cid;
use nostr::{Event, EventBuilder, Keys, Kind, Tag, Timestamp};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub const INDEX_KIND: Kind = Kind::Custom(hashtree_nostr::HASHTREE_ROOT_KIND as u16);
pub const INDEX_LABEL: &str = "nostr-event-index";
pub struct IndexAnnouncement {
    pub event: Event,
    pub name: String,
    pub location: String,
}
impl IndexAnnouncement {
    pub fn verify(event: Event) -> Result<Self> {
        let parsed = hashtree_nostr::parse_verified_hashtree_root_event(&event)?
            .context("not a Hashtree root announcement")?;
        tag_value(&event, "d")?;
        ensure!(
            parsed.encrypted_key.is_none() && parsed.self_encrypted_key.is_none(),
            "index must have a public root"
        );
        let name = if parsed.tree_name == INDEX_LABEL {
            INDEX_LABEL.to_string()
        } else {
            parsed
                .tree_name
                .strip_prefix("nostr-event-index/")
                .context("not a Nostr event index announcement")?
                .to_string()
        };
        safe_name(&name)?;
        let location = root_url(&parsed.root_cid)?;
        Ok(Self {
            event,
            name,
            location,
        })
    }
    pub fn sign(keys: &Keys, name: &str, location: &str) -> Result<Event> {
        safe_name(name)?;
        let root = decode_root(location)?;
        // Keep a curated collection distinct from a daemon's general archive.
        let tree = format!("{INDEX_LABEL}/{name}");
        // Same public-root wire format as htree's ordinary Nostr event indexes.
        let mut tags = vec![
            Tag::identifier(tree),
            Tag::parse(["l", "hashtree"])?,
            Tag::parse(["l", INDEX_LABEL])?,
            Tag::parse(["hash", &hex::encode(root.hash)])?,
        ];
        if let Some(key) = root.key {
            tags.push(Tag::parse(["key", &hex::encode(key)])?);
        }
        let event = EventBuilder::new(INDEX_KIND, "")
            .tags(tags)
            .sign_with_keys(keys)?;
        Self::verify(event.clone())?;
        Ok(event)
    }
}

pub fn decode_root(location: &str) -> Result<Cid> {
    let hash = location.strip_prefix("htree://").unwrap_or(location);
    let decoded = hashtree_core::nhash_decode(hash)?;
    Ok(Cid {
        hash: decoded.hash,
        key: decoded.decrypt_key,
    })
}

pub fn root_url(root: &Cid) -> Result<String> {
    Ok(format!("htree://{}", root_hash(root)?))
}

pub(crate) fn root_hash(root: &Cid) -> Result<String> {
    Ok(hashtree_core::nhash_encode_full(
        &hashtree_core::NHashData {
            hash: root.hash,
            decrypt_key: root.key,
        },
    )?)
}

/// Import selected events into an isolated native htree store and push its DAG.
/// No directory wrapper, Haps manifest, or private browsing records are included.
pub fn upload_index(home: &Path, events: &[Event]) -> Result<String> {
    ensure!(
        !events.is_empty(),
        "catalog is empty; add a package before publishing"
    );
    let helper = crate::helpers::find("htree").context("Publishing needs htree. Install the Haps bundle or run `cargo install hashtree-cli --locked`.")?;
    let scope = crate::publication::helper_scope(
        home,
        &events.iter().map(|event| event.id).collect::<Vec<_>>(),
        &helper,
    )?;
    let _guard = scope
        .as_ref()
        .map(|scope| lock(&scope.join("publish.lock")))
        .transpose()?;
    if let Some(root) = scope.as_deref().and_then(crate::publication::uploaded) {
        return Ok(root);
    }
    let staging = tempfile::tempdir()?;
    let input = staging.path().join("events.json");
    std::fs::write(&input, serde_json::to_vec(events)?)?;
    let data = staging.path().join("data");
    let output = std::process::Command::new(&helper)
        .arg("--data-dir")
        .arg(&data)
        .args(["nostr-index", "import", "--events"])
        .arg(input)
        .output()?;
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    ensure!(
        output.status.success(),
        "Hashtree event index import failed"
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let hash = report["root"]
        .as_str()
        .context("htree did not return an index root")?;
    let root = decode_root(hash)?;
    let output = std::process::Command::new(helper)
        .arg("--data-dir")
        .arg(data)
        .args(["push", hash])
        .output()?;
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    ensure!(
        output.status.success(),
        "Hashtree content upload failed; catalog was not announced"
    );
    let location = root_url(&root)?;
    if let Some(scope) = &scope {
        crate::publication::remember(scope, &location)?;
    }
    Ok(location)
}

pub fn directory(home: &Path, name: &str) -> Result<PathBuf> {
    safe_name(name)?;
    Ok(home.join("catalogs").join(name))
}

/// Preserve current events when several user operations occur within one second.
pub fn advance(keys: &Keys, event: Event, previous: &[Event]) -> Result<Event> {
    let identifier = tag_value(&event, "d")?;
    let latest = previous
        .iter()
        .filter(|old| {
            old.pubkey == event.pubkey
                && old.kind == event.kind
                && tag_value(old, "d").ok() == Some(identifier)
        })
        .max_by_key(|old| (old.created_at, std::cmp::Reverse(old.id)));
    if let Some(latest) = latest {
        if latest.content == event.content && latest.tags == event.tags {
            return Ok(latest.clone());
        }
        if latest.created_at >= event.created_at {
            return Ok(EventBuilder::new(event.kind, event.content)
                .tags(event.tags)
                .custom_created_at(Timestamp::from(
                    latest
                        .created_at
                        .as_secs()
                        .checked_add(1)
                        .context("timestamp overflow")?,
                ))
                .sign_with_keys(keys)?);
        }
    }
    Ok(event)
}

pub async fn add_package(home: &Path, name: &str, package: &str) -> Result<usize> {
    let source = Discovery::open(home)?;
    let cached: BTreeMap<_, _> = source
        .events(vec![nostr::Filter::new().kind(APP_KIND)])
        .await?
        .into_iter()
        .map(|event| (event.id.to_hex(), event))
        .collect();
    let matches: Vec<_> = source
        .announcements(None)
        .await?
        .into_iter()
        .filter(|a| package == a.name || package == format!("{}/{}", a.author(), a.name))
        .collect();
    ensure!(!matches.is_empty(), "package announcement unavailable");
    ensure!(
        matches
            .iter()
            .map(Announcement::author)
            .collect::<BTreeSet<_>>()
            .len()
            == 1,
        "package is ambiguous; use publisher/name"
    );
    let mut events = Vec::new();
    for announcement in matches {
        if let Some(ref head) = announcement.head {
            let repo = crate::repository::Repository::open(&head.payload, &home.join("cache"))?;
            for pointer in &head.releases {
                let event = match cached.get(&pointer.id) {
                    Some(event) => event.clone(),
                    None => repo.json(&pointer.cid).await?,
                };
                let release = head.verify_release(
                    pointer,
                    event,
                    &announcement.author(),
                    &announcement.name,
                )?;
                events.push(release.event);
            }
        }
        events.push(announcement.event);
    }
    drop(source);
    Discovery::open(&directory(home, name)?)?
        .ingest(events)
        .await
}

/// Confirm upload before using the immutable root in signed discovery events.
pub fn upload(home: &Path, path: &Path, legacy_name: Option<&str>) -> Result<String> {
    upload_catalog(home, path, legacy_name, true, true, false)
}

fn upload_catalog(
    home: &Path,
    path: &Path,
    legacy_name: Option<&str>,
    encrypted: bool,
    compress: bool,
    require_compress: bool,
) -> Result<String> {
    ensure!(
        !compress || encrypted,
        "--compress requires encrypted upload"
    );
    let helper = crate::helpers::find("htree").context("Publishing needs htree. Install the Haps bundle or run `cargo install hashtree-cli --locked`.")?;
    let Some(name) = legacy_name else {
        return crate::publication::upload_directory(
            home,
            &helper,
            path,
            encrypted,
            compress,
            require_compress,
        );
    };
    ensure!(
        !name.is_empty() && !name.starts_with('-'),
        "invalid catalog name"
    );
    crate::model::cleanup_legacy_lock(&path.join(".publish.lock"));
    crate::model::cleanup_legacy_lock(&path.join("index.lock"));
    let mut command = std::process::Command::new(&helper);
    command.arg("add").arg(path);
    if !encrypted && crate::publication::supports(&helper, "add", "--unencrypted") {
        command.arg("--unencrypted");
    }
    if encrypted && compress {
        if crate::publication::supports(&helper, "add", "--compress") {
            command.arg("--compress");
        } else {
            ensure!(
                !require_compress,
                "This htree helper does not support --compress; update hashtree-cli."
            );
            eprintln!(
                "This htree helper does not support leaf compression; uploading uncompressed CHK blocks. Update htree to enable --compress."
            );
        }
    }
    let output = command.args(["--publish", name]).output()?;
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    crate::publication::print_blossom_push_summary(&output.stdout);
    ensure!(
        output.status.success(),
        "Hashtree catalog publication failed"
    );
    uploaded_root(&output.stdout)
}

pub(crate) fn uploaded_root(output: &[u8]) -> Result<String> {
    let text = std::str::from_utf8(output)?;
    let hash = text
        .lines()
        .find_map(|line| {
            let (label, value) = line.trim().split_once(':')?;
            if !matches!(label, "url" | "permalink") {
                return None;
            }
            let value = value.trim();
            let hash = value
                .strip_prefix("htree://")
                .or_else(|| value.strip_prefix("https://drive.iris.to/#/"))
                .unwrap_or(value);
            hash.starts_with("nhash").then_some(hash)
        })
        .context("htree did not return an immutable nhash; update hashtree-cli")?;
    hashtree_core::nhash_decode(hash)?;
    Ok(format!("htree://{hash}"))
}

pub async fn package_events(
    home: &Path,
    path: &Path,
    keys: &Keys,
    legacy_name: Option<&str>,
) -> Result<Vec<Event>> {
    package_events_from(home, path, keys, legacy_name, &std::env::current_dir()?).await
}

pub async fn package_events_from(
    home: &Path,
    path: &Path,
    keys: &Keys,
    legacy_name: Option<&str>,
    source_repository: &Path,
) -> Result<Vec<Event>> {
    let discovery = Discovery::open(home)?;
    package_events_from_discovery(&discovery, home, path, keys, legacy_name, source_repository)
        .await
}

pub async fn package_events_from_discovery(
    discovery: &Discovery,
    home: &Path,
    path: &Path,
    keys: &Keys,
    legacy_name: Option<&str>,
    source_repository: &Path,
) -> Result<Vec<Event>> {
    package_events_with_heads(
        discovery,
        home,
        path,
        keys,
        legacy_name,
        source_repository,
        &[],
    )
    .await
}

pub async fn package_events_with_heads(
    discovery: &Discovery,
    home: &Path,
    path: &Path,
    keys: &Keys,
    legacy_name: Option<&str>,
    source_repository: &Path,
    expected: &[nostr::EventId],
) -> Result<Vec<Event>> {
    package_events_with_options(
        discovery,
        home,
        path,
        keys,
        legacy_name,
        source_repository,
        PublishOptions {
            expected_heads: expected,
            ..Default::default()
        },
    )
    .await
}

pub struct PublishOptions<'a> {
    pub expected_heads: &'a [nostr::EventId],
    pub verify_source: bool,
    pub encrypted: bool,
    pub compress: bool,
    pub require_compress: bool,
    pub verify_cdn: Option<&'a reqwest::Url>,
}

impl Default for PublishOptions<'_> {
    fn default() -> Self {
        Self {
            expected_heads: &[],
            verify_source: false,
            encrypted: true,
            compress: true,
            require_compress: false,
            verify_cdn: None,
        }
    }
}

pub async fn package_events_with_options(
    discovery: &Discovery,
    home: &Path,
    path: &Path,
    keys: &Keys,
    legacy_name: Option<&str>,
    source_repository: &Path,
    options: PublishOptions<'_>,
) -> Result<Vec<Event>> {
    if let Some(origin) = options.verify_cdn {
        crate::cdn::validate_origin(origin)?;
    }
    let repo = crate::repository::Repository::local(path.to_path_buf())?;
    let snapshot = repo.catalog(&keys.public_key().to_hex()).await?;
    let releases = repo.releases(&snapshot).await?;
    let listings = discovery.announcements(Some(keys.public_key())).await?;
    let mut events: Vec<_> = releases.iter().map(|r| r.event.clone()).collect();
    let names: BTreeSet<_> = releases
        .iter()
        .filter(|r| r.event.pubkey == keys.public_key())
        .map(|r| r.data.package.name.as_str())
        .collect();
    for id in options.expected_heads {
        ensure!(
            listings
                .iter()
                .any(|a| a.head.is_some() && names.contains(a.name.as_str()) && a.event.id == *id),
            "expected listing head {id} is not current for a package in this catalog"
        );
    }
    // A cold or disconnected publisher may see no listing even though it has
    // the game's release history. Never replace that listing with bare defaults.
    let mut games = BTreeSet::new();
    for release in releases.iter().filter(|r| {
        r.event.pubkey == keys.public_key() && r.data.package.target == IRIS_GAME_TARGET
    }) {
        let name = &release.data.package.name;
        ensure!(
            games.insert(name) || listings.iter().any(|listing| listing.name == *name),
            "missing previous listing for {name}; refresh from the game's publishing relays before retrying"
        );
    }
    // A verified listing pins exact signed release IDs. Reposting the catalog
    // or updating its artwork should not push those source tags again.
    let listed: BTreeSet<_> = listings
        .iter()
        .filter_map(|listing| listing.head.as_ref())
        .flat_map(|head| head.releases.iter().map(|pointer| pointer.id.as_str()))
        .collect();
    crate::source_publication::publish(
        releases
            .iter()
            .filter(|release| {
                options.verify_source || !listed.contains(release.event.id.to_hex().as_str())
            })
            .filter_map(|release| release.data.package.source.as_ref()),
        keys.public_key(),
        source_repository,
        if options.verify_source {
            crate::source_publication::Mode::PublishAndVerify
        } else {
            crate::source_publication::Mode::Catalog
        },
    )?;
    ensure!(
        !options.compress || options.encrypted,
        "--compress cannot be combined with --unencrypted"
    );
    let location = upload_catalog(
        home,
        path,
        legacy_name,
        options.encrypted,
        options.compress,
        options.require_compress,
    )?;
    let root = decode_root(&location)?;
    ensure!(
        !options.encrypted || root.key.is_some(),
        "htree returned a plaintext catalog for encrypted upload"
    );
    if let Some(origin) = options.verify_cdn {
        let count = crate::cdn::verify(origin, root)
            .await
            .context("CDN verification failed; Haps package announcements withheld")?;
        eprintln!("Verified {count} catalog blocks on {origin}");
    }
    for name in names {
        let listing = listings.iter().find(|a| a.name == name);
        let event = Announcement::sign_direct_with_listing(
            keys, &repo, &snapshot, name, &location, listing,
        )
        .await?;
        events.push(match listing {
            Some(prior) => advance(keys, event, std::slice::from_ref(&prior.event))?,
            None => event,
        });
    }
    Ok(events)
}
