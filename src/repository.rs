use crate::{
    model::*,
    store::{VerifiedStore, download},
    transport::CatalogTransport,
};
use anyhow::{Context, Result, bail, ensure};
use hashtree_core::{Cid, Hash, LinkType, Store, StoreError};
use hashtree_index::{BTree, BTreeOptions, SearchIndex, SearchIndexOptions, SearchOptions};
use nostr::{Event, Keys};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogRoot {
    pub schema: String,
    pub sequence: u64,
    pub root: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    pub releases: Vec<String>,
    pub search: Option<String>,
    #[serde(default)]
    pub packages: BTreeMap<String, String>,
}

pub struct Snapshot {
    pub event: Event,
    pub head: CatalogRoot,
    pub catalog: Catalog,
}

pub struct Repository {
    location: Location,
    pub store: Arc<VerifiedStore>,
}

/// Content addressing mode for package payloads and metadata blocks.
///
/// New public releases default to [`PackingMode::Public`] (keyless SHA-256
/// Hashtree DAGs shared directly across Haps, `hashtree-updater`, Blossom,
/// and P2P peers). Existing CHK-encrypted releases preserve their original
/// mode during deterministic rebuild checks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PackingMode {
    #[default]
    Public,
    VersionedChk,
    LegacyChk,
}

/// Optional installer/download asset file to pack alongside a package payload
/// in the same public Hashtree blob store and record in `haps/release-meta-v1`.
#[derive(Clone, Debug)]
pub struct ReleaseAssetInput {
    pub name: String,
    pub path: PathBuf,
    pub kind: Option<String>,
    pub targets: Vec<String>,
    pub executable: Option<String>,
}

/// Optional release metadata and installer asset files attached to a release.
#[derive(Clone, Debug, Default)]
pub struct ReleaseMetaInput {
    pub tag: Option<String>,
    pub channel: Option<String>,
    pub notes: Option<String>,
    pub published_at: Option<i64>,
    pub min_version: Option<String>,
    pub assets: Vec<ReleaseAssetInput>,
}

impl ReleaseMetaInput {
    pub fn is_empty(&self) -> bool {
        self.tag.is_none()
            && self.channel.is_none()
            && self.notes.is_none()
            && self.published_at.is_none()
            && self.min_version.is_none()
            && self.assets.is_empty()
    }
}

/// Determine the content-addressing mode needed to reproduce an existing release.
pub fn rebuild_mode(release: &Release) -> Result<PackingMode> {
    use hashtree_core::EncryptionMode;
    let cid = Cid::parse(&release.data.manifest)?;
    Ok(match cid.key {
        None => PackingMode::Public,
        Some(key) if key.mode() == EncryptionMode::LegacyChk => PackingMode::LegacyChk,
        Some(_) => PackingMode::VersionedChk,
    })
}

enum Location {
    Local(PathBuf),
    Http(reqwest::Url),
    Hashtree(Arc<CatalogTransport>),
}

/// BTree::get treats an absent value block like an absent key. For an
/// authenticated index, every referenced block must be readable before an
/// exact lookup may report no matching key or advance a catalog checkpoint.
struct RequiredIndexBlocks(Arc<VerifiedStore>);

#[async_trait::async_trait]
impl Store for RequiredIndexBlocks {
    async fn get(&self, hash: &Hash) -> Result<Option<Vec<u8>>, StoreError> {
        self.0
            .get(hash)
            .await?
            .map(Some)
            .ok_or_else(|| StoreError::Other("referenced catalog index block unavailable".into()))
    }

    async fn has(&self, hash: &Hash) -> Result<bool, StoreError> {
        self.0.has(hash).await
    }

    async fn put(&self, _hash: Hash, _data: Vec<u8>) -> Result<bool, StoreError> {
        Err(StoreError::Other(
            "catalog index lookup is read-only".into(),
        ))
    }

    async fn delete(&self, _hash: &Hash) -> Result<bool, StoreError> {
        Err(StoreError::Other(
            "catalog index lookup is read-only".into(),
        ))
    }
}

impl Repository {
    pub fn local(path: PathBuf) -> Result<Self> {
        let store = VerifiedStore::new(&path.join("blobs"), None)?;
        Ok(Self {
            location: Location::Local(path),
            store,
        })
    }
    pub fn open(location: &str, cache: &Path) -> Result<Self> {
        if location.starts_with("htree://") {
            return Self::from_transport(Arc::new(CatalogTransport::new(location, cache)?), cache);
        }
        if location.starts_with("http://") || location.starts_with("https://") {
            let mut url = reqwest::Url::parse(location)?;
            ensure!(
                url.username().is_empty()
                    && url.password().is_none()
                    && url.query().is_none()
                    && url.fragment().is_none(),
                "repository URL cannot contain credentials, query, or fragment"
            );
            if !url.path().ends_with('/') {
                url.set_path(&format!("{}/", url.path()));
            }
            let store = VerifiedStore::new(cache, Some(url.clone()))?;
            Ok(Self {
                location: Location::Http(url),
                store,
            })
        } else {
            let path = Path::new(location)
                .canonicalize()
                .context("repository does not exist")?;
            Self::local(path)
        }
    }
    pub fn hashtree(
        location: &str,
        cache: &Path,
        config: hashtree_client::ClientConfig,
    ) -> Result<Self> {
        let transport = Arc::new(CatalogTransport::with_config(location, cache, config)?);
        Self::from_transport(transport, cache)
    }
    fn from_transport(transport: Arc<CatalogTransport>, cache: &Path) -> Result<Self> {
        Ok(Self {
            store: VerifiedStore::hashtree(cache, transport.clone())?,
            location: Location::Hashtree(transport),
        })
    }
    pub fn path(&self) -> Option<&Path> {
        match &self.location {
            Location::Local(p) => Some(p),
            _ => None,
        }
    }
    pub async fn catalog(&self, author: &str) -> Result<Snapshot> {
        let event: Event = self.metadata("catalog.json").await?;
        self.verify_catalog(event, author).await
    }
    /// Verify a catalog whose bytes the caller has already pinned by content hash.
    /// Its signer is authenticated, but is not automatically trusted.
    pub async fn signed_catalog(&self) -> Result<Snapshot> {
        let event: Event = self.metadata("catalog.json").await?;
        let author = event.pubkey.to_hex();
        self.verify_catalog(event, &author).await
    }
    /// Read bounded metadata from the same immutable directory as its blocks.
    pub async fn metadata<T: serde::de::DeserializeOwned>(&self, name: &str) -> Result<T> {
        safe_path(name)?;
        Ok(match &self.location {
            Location::Local(path) => read_json(&path.join(name))?,
            Location::Hashtree(transport) => {
                serde_json::from_slice(&transport.read(name, MAX_METADATA).await?)?
            }
            Location::Http(url) => serde_json::from_slice(
                &download(crate::store::http_client()?, url.join(name)?, MAX_METADATA).await?,
            )?,
        })
    }
    async fn verify_catalog(&self, event: Event, author: &str) -> Result<Snapshot> {
        verify_event(&event)?;
        ensure!(
            event.pubkey.to_hex() == author,
            "catalog publisher does not match pinned public key"
        );
        ensure!(
            tag_value(&event, "d")? == "haps/catalog/v1",
            "not a Haps catalog"
        );
        let head: CatalogRoot = serde_json::from_str(&event.content)?;
        ensure!(
            head.schema == "haps.catalog.v1",
            "unsupported catalog schema"
        );
        let catalog: Catalog = self.json(&head.root).await?;
        ensure!(catalog.releases.len() <= 10_000, "catalog is too large");
        Ok(Snapshot {
            event,
            head,
            catalog,
        })
    }
    pub async fn json<T: serde::de::DeserializeOwned>(&self, cid: &str) -> Result<T> {
        let bytes = self
            .store
            .tree()
            .get(&Cid::parse(cid)?, Some(MAX_METADATA as u64))
            .await?
            .context("metadata block unavailable")?;
        Ok(serde_json::from_slice(&bytes)?)
    }
    pub async fn put_json(&self, value: &impl Serialize) -> Result<String> {
        self.put_json_with_mode(value, PackingMode::default()).await
    }

    async fn put_json_with_mode(
        &self,
        value: &impl Serialize,
        mode: PackingMode,
    ) -> Result<String> {
        let bytes = serde_json::to_vec(value)?;
        ensure!(bytes.len() <= MAX_METADATA, "metadata is too large");
        Ok(self
            .store
            .tree_with_mode(mode)
            .put(&bytes)
            .await?
            .0
            .to_string())
    }
    pub async fn releases(&self, snapshot: &Snapshot) -> Result<Vec<Release>> {
        let mut results = Vec::new();
        let mut coordinates = BTreeSet::new();
        for cid in &snapshot.catalog.releases {
            let release = Release::verify(self.json(cid).await?)?;
            ensure!(
                coordinates.insert(release.coordinate()),
                "duplicate release coordinate in catalog"
            );
            results.push(release);
        }
        Ok(results)
    }

    /// Resolve one coordinate through the authenticated catalog index before
    /// fetching release records. The caller retains its overall query deadline.
    /// This validates the selected record, not unrelated catalog contents.
    pub async fn exact_release(
        &self,
        snapshot: &Snapshot,
        identity: &str,
        version: &semver::Version,
        target: &str,
    ) -> Result<Option<Release>> {
        let (_, name) = identity
            .split_once('/')
            .context("expected publisher/package")?;
        safe_name(name)?;
        let coordinate = format!("{identity}@{version}#{target}");
        let index = SearchIndex::new(self.store.clone(), SearchIndexOptions::default());
        let keywords = index.parse_keywords(name);
        let Some(root) = snapshot
            .catalog
            .search
            .as_deref()
            .filter(|_| !keywords.is_empty())
        else {
            // Legacy or unindexable names keep the existing bounded scan. A
            // missing index must not be mistaken for an absent release.
            return Ok(self
                .releases(snapshot)
                .await?
                .into_iter()
                .find(|release| release.coordinate() == coordinate));
        };
        let root = Cid::parse(root)?;
        let allowed: BTreeSet<_> = snapshot.catalog.releases.iter().collect();
        ensure!(
            allowed.len() == snapshot.catalog.releases.len(),
            "duplicate release in catalog"
        );
        let tree = BTree::new(
            Arc::new(RequiredIndexBlocks(self.store.clone())),
            BTreeOptions::default(),
        );
        let mut selected = BTreeSet::new();
        for keyword in keywords {
            // SearchIndex stores `<keyword>:<coordinate>` keys. An exact read
            // avoids its ranked-result limit and unrelated index branches.
            if let Some(cid) = tree
                .get(Some(&root), &format!("{keyword}:{coordinate}"))
                .await
                .context("catalog index unavailable or invalid")?
            {
                ensure!(
                    allowed.contains(&cid),
                    "search index references a release outside its catalog"
                );
                selected.insert(cid);
            }
        }
        ensure!(
            selected.len() <= 1,
            "conflicting release coordinates in catalog index"
        );
        let Some(cid) = selected.into_iter().next() else {
            return Ok(None);
        };
        let event = self
            .json(&cid)
            .await
            .context("selected release metadata unavailable or invalid")?;
        let release = Release::verify(event)?;
        ensure!(
            release.coordinate() == coordinate,
            "search identity mismatch"
        );
        Ok(Some(release))
    }

    /// Select the newest observed stable coordinate for one package and target.
    /// Read authenticated index keys before fetching the selected value/release;
    /// historical values and releases are not needed to compare versions.
    pub async fn latest_release(
        &self,
        snapshot: &Snapshot,
        identity: &str,
        target: &str,
        observe: impl Fn(&semver::Version),
    ) -> Result<Option<Release>> {
        ensure!(identity.contains('/'), "expected publisher/package");
        Ok(self
            .latest_releases(snapshot, identity, target, |_, version| observe(version))
            .await?
            .pop())
    }

    /// Resolve a bare name independently for each publisher. Catalog signers
    /// can carry other authors' releases, including catalogs without cards.
    pub async fn latest_releases(
        &self,
        snapshot: &Snapshot,
        package: &str,
        target: &str,
        observe: impl Fn(&str, &semver::Version),
    ) -> Result<Vec<Release>> {
        let qualified = package.contains('/');
        let name = package.split_once('/').map_or(package, |(_, name)| name);
        safe_name(name)?;
        let keywords = SearchIndex::new(self.store.clone(), SearchIndexOptions::default())
            .parse_keywords(name);
        let Some(root) = snapshot
            .catalog
            .search
            .as_deref()
            .filter(|_| !keywords.is_empty())
        else {
            let mut releases: BTreeMap<String, Release> = BTreeMap::new();
            for release in self.releases(snapshot).await? {
                let spec = &release.data.package;
                let identity = release.identity();
                if spec.name == name
                    && (!qualified || identity == package)
                    && spec.target == target
                    && spec.version.pre.is_empty()
                    && releases
                        .get(&identity)
                        .is_none_or(|old| spec.version > old.data.package.version)
                {
                    releases.insert(identity, release);
                }
            }
            for (identity, release) in &releases {
                observe(identity, &release.data.package.version);
            }
            return Ok(releases.into_values().collect());
        };
        let root = Cid::parse(root)?;
        let mut latest: BTreeMap<String, semver::Version> = BTreeMap::new();
        ensure!(
            snapshot
                .catalog
                .releases
                .iter()
                .collect::<BTreeSet<_>>()
                .len()
                == snapshot.catalog.releases.len(),
            "duplicate release in catalog"
        );
        for keyword in keywords {
            let keyword_prefix = format!("{keyword}:");
            let (prefix, end) = if qualified {
                (
                    format!("{keyword_prefix}{package}@"),
                    format!("{keyword_prefix}{package}A"),
                )
            } else {
                (keyword_prefix.clone(), format!("{keyword};"))
            };
            for key in self
                .package_index_keys(&root, &prefix, &end, snapshot.catalog.releases.len())
                .await?
            {
                let coordinate = key
                    .strip_prefix(&keyword_prefix)
                    .context("catalog index keyword mismatch")?;
                let (identity, suffix) = coordinate
                    .rsplit_once('@')
                    .context("invalid indexed release coordinate")?;
                let (_, indexed_name) = identity
                    .split_once('/')
                    .context("invalid indexed release identity")?;
                if indexed_name != name || (qualified && package != identity) {
                    continue;
                }
                let (version, indexed_target) = suffix
                    .rsplit_once('#')
                    .context("invalid indexed release coordinate")?;
                let parsed: semver::Version =
                    version.parse().context("invalid indexed release version")?;
                ensure!(
                    parsed.to_string() == version,
                    "noncanonical indexed release version"
                );
                safe_name(indexed_target)?;
                if indexed_target == target
                    && parsed.pre.is_empty()
                    && latest.get(identity).is_none_or(|old| &parsed > old)
                {
                    latest.insert(identity.to_owned(), parsed);
                }
            }
        }
        for (identity, version) in &latest {
            observe(identity, version);
        }
        let mut releases = Vec::new();
        for (identity, version) in latest {
            releases.push(
                self.exact_release(snapshot, &identity, &version, target)
                    .await?
                    .context("selected release missing from authenticated index")?,
            );
        }
        Ok(releases)
    }

    /// SearchIndex's string-value BTree has no key-only range API. Traverse only
    /// intersecting directory nodes, using the same decoded-key ordering and
    /// half-open child ranges as BTree::prefix, without reading value blobs.
    async fn package_index_keys(
        &self,
        root: &Cid,
        prefix: &str,
        end: &str,
        limit: usize,
    ) -> Result<Vec<String>> {
        use hashtree_index::unescape_key;
        let tree = self.store.tree();
        let mut pending = vec![(root.clone(), None::<String>, None::<String>, 0)];
        let mut visited = BTreeSet::new();
        let mut found = BTreeSet::new();
        while let Some((cid, lower, upper, depth)) = pending.pop() {
            ensure!(
                depth <= 64 && visited.len() < 10_000 && visited.insert(cid.to_string()),
                "invalid or oversized catalog index traversal"
            );
            let mut entries = tree
                .list_directory_required(&cid)
                .await
                .context("catalog index unavailable or invalid")?;
            entries.sort_by_key(|entry| unescape_key(&entry.name));
            let keys: Vec<_> = entries
                .iter()
                .map(|entry| unescape_key(&entry.name))
                .collect();
            ensure!(
                keys.windows(2).all(|pair| pair[0] < pair[1]),
                "duplicate catalog index keys"
            );
            if let Some(lower) = lower {
                ensure!(
                    keys.first() == Some(&lower),
                    "catalog index child boundary mismatch"
                );
            }
            ensure!(
                upper
                    .as_ref()
                    .is_none_or(|upper| keys.last().is_none_or(|key| key < upper)),
                "catalog index child range mismatch"
            );
            let leaf = entries
                .iter()
                .all(|entry| entry.link_type == LinkType::Blob);
            ensure!(
                leaf || entries.iter().all(|entry| entry.link_type == LinkType::Dir),
                "invalid catalog index node type"
            );
            for (i, entry) in entries.iter().enumerate() {
                let key = &keys[i];
                if key.as_str() >= end {
                    break;
                }
                if leaf {
                    if key.as_str() >= prefix {
                        ensure!(
                            found.insert(key.clone()),
                            "duplicate catalog index coordinate"
                        );
                        ensure!(found.len() <= limit, "catalog index exceeds release count");
                    }
                } else {
                    let child_end = keys.get(i + 1).cloned().or_else(|| upper.clone());
                    if child_end.as_ref().is_some_and(|end| end.as_str() <= prefix) {
                        continue;
                    }
                    pending.push((
                        Cid {
                            hash: entry.hash,
                            key: entry.key,
                        },
                        Some(key.clone()),
                        child_end,
                        depth + 1,
                    ));
                }
            }
        }
        Ok(found.into_iter().collect())
    }

    pub async fn search(&self, snapshot: &Snapshot, query: &str) -> Result<Vec<Release>> {
        let index = SearchIndex::new(self.store.clone(), SearchIndexOptions::default());
        let root = snapshot
            .catalog
            .search
            .as_deref()
            .map(Cid::parse)
            .transpose()?;
        let results = index
            .search(
                root.as_ref(),
                "",
                query,
                SearchOptions {
                    limit: Some(100),
                    full_match: false,
                },
            )
            .await?;
        let allowed: BTreeSet<_> = snapshot.catalog.releases.iter().collect();
        let mut releases = Vec::new();
        for result in results {
            ensure!(
                allowed.contains(&result.value),
                "search index references a release outside its catalog"
            );
            let release = Release::verify(self.json(&result.value).await?)?;
            ensure!(
                result.id == release.coordinate(),
                "search identity mismatch"
            );
            releases.push(release);
        }
        Ok(releases)
    }
    /// Write a shareable repository. This does not upload or announce anything.
    pub async fn publish(&self, keys: &Keys, spec: PackageSpec, payload: &Path) -> Result<Release> {
        self.publish_inner(keys, spec, payload, None, false).await
    }

    /// A release flow may retry only when the entire package is byte-identical.
    pub async fn publish_reusable(
        &self,
        keys: &Keys,
        spec: PackageSpec,
        payload: &Path,
    ) -> Result<Release> {
        self.publish_inner(keys, spec, payload, None, true).await
    }

    /// Write a shareable release with optional `haps/release-meta-v1` metadata
    /// and attached single-file installer assets packed into the same store.
    pub async fn publish_with_meta(
        &self,
        keys: &Keys,
        spec: PackageSpec,
        payload: &Path,
        meta: Option<&ReleaseMetaInput>,
    ) -> Result<Release> {
        self.publish_inner(keys, spec, payload, meta, false).await
    }

    /// Reusable variant of [`Self::publish_with_meta`].
    pub async fn publish_reusable_with_meta(
        &self,
        keys: &Keys,
        spec: PackageSpec,
        payload: &Path,
        meta: Option<&ReleaseMetaInput>,
    ) -> Result<Release> {
        self.publish_inner(keys, spec, payload, meta, true).await
    }

    async fn publish_inner(
        &self,
        keys: &Keys,
        spec: PackageSpec,
        payload: &Path,
        meta_input: Option<&ReleaseMetaInput>,
        reuse: bool,
    ) -> Result<Release> {
        spec.validate()?;
        let path = self
            .path()
            .context("publish requires a local output directory")?;
        let _guard = lock(&path.join("._publish.lock"))?;
        crate::model::cleanup_legacy_lock(&path.join(".publish.lock"));
        let mut catalog = Catalog::default();
        let mut sequence = 1;
        let mut existing = None;
        if path.join("catalog.json").exists() {
            let publisher = keys.public_key().to_hex();
            let previous = self.catalog(&publisher).await?;
            let identity = format!("{publisher}/{}", spec.name);
            if let Some(found) = self
                .exact_release(&previous, &identity, &spec.version, &spec.target)
                .await?
            {
                ensure!(reuse, "release already exists; publish a new version");
                existing = Some(found);
            }
            sequence = previous
                .head
                .sequence
                .checked_add(1)
                .context("catalog sequence overflow")?;
            catalog = previous.catalog;
        }
        ensure!(catalog.releases.len() < 10_000, "catalog is full");
        let mode = existing
            .as_ref()
            .map(rebuild_mode)
            .transpose()?
            .unwrap_or_default();
        let manifest = self.pack_payload_with_mode(&spec, payload, mode).await?;
        let meta = match meta_input.filter(|m| !m.is_empty()) {
            Some(input) => Some(self.pack_release_meta_with_mode(input, mode).await?),
            None => None,
        };
        let data = ReleaseData {
            schema: "haps.release.v1".into(),
            package: spec.clone(),
            manifest,
        };
        if let Some(existing) = existing {
            ensure!(
                existing.data.package == data.package
                    && existing.data.manifest == data.manifest
                    && existing.meta == meta,
                "immutable release differs from its existing package; publish a new version"
            );
            return Ok(existing);
        }
        let event = sign_release_with_meta(keys, &data, meta.as_ref())?;
        let release = Release::verify(event.clone())?;
        let cid = self.put_json(&event).await?;
        let card = sign(
            keys,
            &format!("haps/package/{}", spec.name),
            &serde_json::json!({
                "schema": "haps.package.v1", "name": spec.name, "description": spec.description,
            }),
        )?;
        catalog
            .packages
            .insert(release.identity(), self.put_json(&card).await?);
        let index = SearchIndex::new(self.store.clone(), SearchIndexOptions::default());
        let terms = index.parse_keywords(&format!("{} {}", spec.name, spec.description));
        let terms = if terms.is_empty() {
            vec![spec.name.clone()]
        } else {
            terms
        };
        let previous = catalog.search.as_deref().map(Cid::parse).transpose()?;
        catalog.search = Some(
            index
                .index(previous.as_ref(), "", &terms, &release.coordinate(), &cid)
                .await?
                .to_string(),
        );
        catalog.releases.push(cid);
        let head = CatalogRoot {
            schema: "haps.catalog.v1".into(),
            sequence,
            root: self.put_json(&catalog).await?,
        };
        let event = sign(keys, "haps/catalog/v1", &head)?;
        atomic_write(
            &path.join("catalog.json"),
            &serde_json::to_vec_pretty(&event)?,
        )?;
        Ok(release)
    }

    /// Pack optional release metadata and attached installer assets into the
    /// same content-addressed blob store without creating a signed event.
    pub async fn pack_release_meta_with_mode(
        &self,
        input: &ReleaseMetaInput,
        mode: PackingMode,
    ) -> Result<ReleaseMeta> {
        let tree = self.store.tree_with_mode(mode);
        let mut assets = Vec::with_capacity(input.assets.len());
        let mut total = 0u64;
        for asset in &input.assets {
            let source = asset
                .path
                .canonicalize()
                .with_context(|| format!("release asset is missing: {}", asset.path.display()))?;
            let metadata = fs::symlink_metadata(&source)?;
            ensure!(
                metadata.is_file(),
                "release asset must be a regular file: {}",
                asset.name
            );
            total = total.checked_add(metadata.len()).context("size overflow")?;
            ensure!(
                total <= MAX_PACKAGE_BYTES,
                "release assets exceed package size limit"
            );
            let (cid, size) = tree
                .put_stream(futures::io::AllowStdIo::new(fs::File::open(&source)?))
                .await?;
            ensure!(
                size == metadata.len(),
                "release asset changed while being packed: {}",
                asset.name
            );
            assets.push(ReleaseAsset {
                name: asset.name.clone(),
                cid: cid.to_string(),
                size,
                kind: asset.kind.clone(),
                targets: asset.targets.clone(),
                executable: asset.executable.clone(),
            });
        }
        let meta = ReleaseMeta {
            tag: input.tag.clone(),
            channel: input.channel.clone(),
            notes: input.notes.clone(),
            published_at: input.published_at,
            min_version: input.min_version.clone(),
            assets,
        };
        meta.validate()?;
        Ok(meta)
    }

    /// Validate and address a payload without creating any signed event.
    pub async fn pack_payload(&self, spec: &PackageSpec, payload: &Path) -> Result<String> {
        self.pack_payload_with_mode(spec, payload, PackingMode::default())
            .await
    }

    pub async fn pack_payload_with_mode(
        &self,
        spec: &PackageSpec,
        payload: &Path,
        mode: PackingMode,
    ) -> Result<String> {
        spec.validate()?;
        let payload = payload
            .canonicalize()
            .context("payload directory is missing")?;
        ensure!(payload.is_dir(), "payload must be a directory");
        let repo_path = self
            .path()
            .context("packing requires a local directory")?
            .canonicalize()?;
        ensure!(
            !repo_path.starts_with(&payload),
            "output repository must be outside payload"
        );
        let mut files = Vec::new();
        let mut total = 0u64;
        let tree = self.store.tree_with_mode(mode);
        let mut overrides = ignore::overrides::OverrideBuilder::new(&payload);
        for pattern in [
            "!**/.git",
            "!**/.DS_Store",
            "!**/._*",
            "!**/Thumbs.db",
            "!**/desktop.ini",
            "!**/__MACOSX",
            "!/node_modules",
            "!/target",
            "!/.venv",
            "!/venv",
            "!/__pycache__",
            "!/.pytest_cache",
            "!/.mypy_cache",
            "!/.ruff_cache",
            "!/.cache",
            "!/.env",
            "!/.env.local",
            "!/.env.*.local",
        ] {
            overrides.add(pattern)?;
        }
        let entries = ignore::WalkBuilder::new(&payload)
            .hidden(false)
            .parents(false)
            .git_global(false)
            .git_exclude(false)
            .require_git(false)
            .follow_links(false)
            .overrides(overrides.build()?)
            .sort_by_file_name(|a, b| a.cmp(b))
            .build();
        for entry in entries {
            let entry = entry?;
            if let Some(error) = entry.error() {
                bail!("cannot apply payload ignore rules: {error}");
            }
            if entry.file_type().is_some_and(|t| t.is_dir()) {
                continue;
            }
            // Never silently rewrite a signed application's filesystem layout.
            let source = if entry.file_type().is_some_and(|t| t.is_file()) {
                entry.path().to_path_buf()
            } else {
                bail!(
                    "symlinks and special files are not yet supported; payload must contain regular files"
                );
            };
            let relative = entry
                .path()
                .strip_prefix(&payload)?
                .to_str()
                .context("non-UTF8 package path")?;
            #[cfg(windows)]
            let relative = relative.replace('\\', "/");
            #[cfg(not(windows))]
            let relative = relative.to_string();
            safe_path(&relative)?;
            let metadata = fs::metadata(&source)?;
            total = total.checked_add(metadata.len()).context("size overflow")?;
            ensure!(
                total <= MAX_PACKAGE_BYTES && files.len() < MAX_FILES,
                "package exceeds size or file limit"
            );
            #[cfg(unix)]
            let executable = {
                use std::os::unix::fs::PermissionsExt;
                metadata.permissions().mode() & 0o111 != 0
            };
            #[cfg(not(unix))]
            let executable = false;
            let executable = executable || spec.commands.values().any(|p| p == &relative);
            let (cid, size) = tree
                .put_stream(futures::io::AllowStdIo::new(fs::File::open(&source)?))
                .await?;
            ensure!(size == metadata.len(), "payload changed while being packed");
            files.push(PackageFile {
                path: relative,
                cid: cid.to_string(),
                size,
                executable,
            });
        }
        let manifest = Manifest {
            schema: "haps.files.v1".into(),
            files,
        };
        manifest.validate(spec)?;
        self.put_json_with_mode(&manifest, mode).await
    }
}
