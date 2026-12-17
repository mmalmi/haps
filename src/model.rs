mod desktop_tag;
mod release_meta_tag;
use anyhow::{Context, Result, bail, ensure};
use nostr::{Event, EventBuilder, Keys, Kind, PublicKey, Tag, nips::nip19::ToBech32};
pub use release_meta_tag::{RELEASE_META_TAG, ReleaseAsset, ReleaseMeta, is_valid_release_version};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub const APP_KIND: Kind = Kind::Custom(30078);
pub const MAX_METADATA: usize = 8 * 1024 * 1024;
pub const MAX_FILES: usize = 100_000;
pub const MAX_PACKAGE_BYTES: u64 = 8 * 1024 * 1024 * 1024;

pub fn target() -> &'static str {
    env!("HAPS_TARGET")
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PackageSpec {
    pub name: String,
    pub version: Version,
    pub target: String,
    pub description: String,
    #[serde(default)]
    pub commands: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dependencies: Vec<crate::dependencies::Dependency>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceInfo>,
    /// Relative macOS application bundle path, launched with Launch Services.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    /// Desktop launcher metadata; commands are declared separately, never shell snippets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop: Option<DesktopEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct DesktopEntry {
    pub name: String,
    pub command: String,
    pub icon: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uri_schemes: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SourceInfo {
    pub git: String,
    pub rev: String,
}

impl SourceInfo {
    pub fn validate(&self) -> Result<()> {
        ensure!(self.git.len() <= 2048, "source URL is too long");
        ensure!(
            self.git.starts_with("https://")
                || self.git.starts_with("htree://")
                || self.git.starts_with("file://"),
            "source must use an https://, htree://, or file:// Git URL"
        );
        let url = reqwest::Url::parse(&self.git)?;
        ensure!(
            url.scheme() == "file"
                || (!self.git[url.scheme().len() + 3..].starts_with('/')
                    && url.host_str().is_some_and(|h| !h.is_empty())),
            "source URL is missing a host"
        );
        ensure!(
            url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "source URL cannot contain credentials, query, or fragment"
        );
        ensure!(
            [40, 64].contains(&self.rev.len()) && self.rev.bytes().all(|b| b.is_ascii_hexdigit()),
            "source revision must be a full Git commit hash"
        );
        Ok(())
    }
}

impl PackageSpec {
    pub fn validate(&self) -> Result<()> {
        safe_name(&self.name)?;
        safe_name(&self.target)?;
        ensure!(self.version.to_string().len() <= 100, "version is too long");
        ensure!(self.description.len() <= 4096, "description is too long");
        ensure!(self.commands.len() <= 100, "too many commands");
        ensure!(self.dependencies.len() <= 64, "too many dependencies");
        let mut dependencies = BTreeSet::new();
        for dependency in &self.dependencies {
            dependency.validate()?;
            ensure!(
                dependencies.insert(dependency.identity()?),
                "duplicate dependency identity"
            );
        }
        if let Some(source) = &self.source {
            source.validate()?;
        }
        if let Some(app) = &self.app {
            safe_path(app)?;
            ensure!(
                app.ends_with(".app") && self.target.ends_with("apple-darwin"),
                "app must identify a macOS .app bundle"
            );
        }
        if let Some(desktop) = &self.desktop {
            ensure!(
                self.target.contains("-linux-") || self.target.ends_with("-windows-msvc"),
                "desktop entries require a Linux or Windows target"
            );
            ensure!(
                !desktop.name.trim().is_empty()
                    && desktop.name.len() <= 200
                    && !desktop.name.chars().any(char::is_control),
                "invalid desktop name"
            );
            ensure!(
                self.commands.contains_key(&desktop.command),
                "desktop command is not declared"
            );
            ensure!(
                desktop.uri_schemes.is_empty() || self.target.ends_with("-windows-msvc"),
                "URI schemes currently require Windows"
            );
            if self.target.ends_with("-windows-msvc") {
                ensure!(
                    self.commands[&desktop.command].ends_with(".exe"),
                    "Windows desktop command must be an EXE"
                );
            }
            let mut schemes = std::collections::BTreeSet::new();
            for scheme in &desktop.uri_schemes {
                ensure!(
                    scheme.len() >= 2
                        && scheme.len() <= 64
                        && scheme.as_bytes()[0].is_ascii_lowercase()
                        && scheme
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                        && schemes.insert(scheme),
                    "invalid or duplicate URI scheme"
                );
                ensure!(
                    ![
                        "http",
                        "https",
                        "file",
                        "ftp",
                        "mailto",
                        "shell",
                        "ms-settings",
                        "javascript",
                        "data"
                    ]
                    .contains(&scheme.as_str()),
                    "reserved URI scheme"
                );
            }
            safe_path(&desktop.icon)?;
            ensure!(
                (self.target.contains("-linux-")
                    && (desktop.icon.ends_with(".png") || desktop.icon.ends_with(".svg")))
                    || (self.target.ends_with("-windows-msvc") && desktop.icon.ends_with(".ico")),
                "desktop icon must be PNG/SVG on Linux or ICO on Windows"
            );
        }
        for (name, path) in &self.commands {
            safe_name(name)?;
            safe_path(path)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseData {
    pub schema: String,
    pub package: PackageSpec,
    pub manifest: String,
}

#[derive(Clone, Debug)]
pub struct Release {
    pub event: Event,
    pub data: ReleaseData,
    pub meta: Option<ReleaseMeta>,
}

impl Release {
    pub fn verify(event: Event) -> Result<Self> {
        verify_event(&event)?;
        let mut data: ReleaseData = serde_json::from_str(&event.content)?;
        ensure!(
            data.schema == "haps.release.v1",
            "unsupported release schema"
        );
        desktop_tag::hydrate(&event, &mut data.package)?;
        data.package.validate()?;
        ensure!(
            tag_value(&event, "d")? == release_tag(&data.package),
            "release tag does not match package"
        );
        hashtree_core::Cid::parse(&data.manifest)?;
        let meta = release_meta_tag::parse(&event)?;
        Ok(Self { event, data, meta })
    }
    pub fn author(&self) -> String {
        self.event.pubkey.to_hex()
    }
    pub fn identity(&self) -> String {
        format!("{}/{}", self.author(), self.data.package.name)
    }
    pub fn coordinate(&self) -> String {
        format!(
            "{}@{}#{}",
            self.identity(),
            self.data.package.version,
            self.data.package.target
        )
    }
}

pub fn release_tag(package: &PackageSpec) -> String {
    format!(
        "haps/release/{}/{}/{}",
        package.name, package.version, package.target
    )
}

pub(crate) const IRIS_GAME_TARGET: &str = "iris-game-v1";

pub(crate) fn game_page_url(publisher: &PublicKey, name: &str) -> Result<String> {
    safe_name(name)?;
    Ok(format!(
        "https://games.iris.to/{}/{}",
        publisher.to_bech32()?,
        name
    ))
}

/// Sign release metadata with backward-readable platform extensions.
pub fn sign_release(keys: &Keys, data: &ReleaseData) -> Result<Event> {
    sign_release_with_meta(keys, data, None)
}

/// Sign release metadata with optional `haps/release-meta-v1` release metadata
/// and attached OS installer assets.
pub fn sign_release_with_meta(
    keys: &Keys,
    data: &ReleaseData,
    meta: Option<&ReleaseMeta>,
) -> Result<Event> {
    let package = &data.package;
    package.validate()?;
    let mut content = data.clone();
    let mut tags = vec![Tag::identifier(release_tag(package))];
    tags.extend(desktop_tag::extract(&mut content.package)?);
    if let Some(meta) = meta.filter(|m| !m.is_empty()) {
        tags.push(release_meta_tag::encode(meta)?);
    }
    if package.target == IRIS_GAME_TARGET {
        // Validate the manifest CID and link to the canonical, updatable game page.
        let _ = hashtree_core::Cid::parse(&data.manifest)?;
        tags.push(Tag::reference(game_page_url(
            &keys.public_key(),
            &package.name,
        )?));
    }
    Ok(
        EventBuilder::new(APP_KIND, serde_json::to_string(&content)?)
            .tags(tags)
            .sign_with_keys(keys)?,
    )
}

pub fn sign(keys: &Keys, identifier: &str, content: &impl Serialize) -> Result<Event> {
    Ok(EventBuilder::new(APP_KIND, serde_json::to_string(content)?)
        .tags([Tag::identifier(identifier)])
        .sign_with_keys(keys)?)
}

pub fn verify_event(event: &Event) -> Result<()> {
    ensure!(
        event.content.len() <= MAX_METADATA,
        "event exceeds metadata limit"
    );
    event
        .verify()
        .context("invalid Nostr event signature or ID")?;
    ensure!(event.kind == APP_KIND, "unexpected Nostr event kind");
    Ok(())
}

pub fn tag_value<'a>(event: &'a Event, name: &str) -> Result<&'a str> {
    let tags: Vec<_> = event
        .tags
        .iter()
        .filter(|t| t.as_slice().first().is_some_and(|v| v == name))
        .collect();
    ensure!(
        tags.len() == 1 && tags[0].as_slice().len() == 2,
        "expected exactly one {name} tag"
    );
    Ok(&tags[0].as_slice()[1])
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: String,
    pub files: Vec<PackageFile>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackageFile {
    pub path: String,
    pub cid: String,
    pub size: u64,
    pub executable: bool,
}

impl Manifest {
    pub fn validate(&self, spec: &PackageSpec) -> Result<()> {
        ensure!(self.schema == "haps.files.v1", "unsupported file manifest");
        ensure!(
            !self.files.is_empty() && self.files.len() <= MAX_FILES,
            "invalid file count"
        );
        let mut paths = BTreeSet::new();
        let mut by_path = BTreeMap::new();
        let mut total = 0u64;
        for file in &self.files {
            safe_path(&file.path)?;
            hashtree_core::Cid::parse(&file.cid)?;
            ensure!(
                paths.insert(file.path.to_lowercase()),
                "duplicate or case-colliding path: {}",
                file.path
            );
            by_path.insert(file.path.as_str(), file.executable);
            total = total
                .checked_add(file.size)
                .context("package size overflow")?;
        }
        ensure!(total <= MAX_PACKAGE_BYTES, "package exceeds 8 GiB limit");
        for file in &self.files {
            let mut parent = Path::new(&file.path).parent();
            while let Some(p) = parent {
                ensure!(
                    !paths.contains(&p.to_string_lossy().to_lowercase()),
                    "file used as directory"
                );
                parent = p.parent();
            }
        }
        for path in spec.commands.values() {
            let executable = by_path
                .get(path.as_str())
                .copied()
                .context("command is missing from package")?;
            ensure!(executable, "command is not executable: {path}");
        }
        if let Some(desktop) = &spec.desktop {
            ensure!(
                by_path.contains_key(desktop.icon.as_str()),
                "desktop icon is missing from package"
            );
        }
        if let Some(app) = &spec.app {
            let plist = format!("{app}/Contents/Info.plist");
            ensure!(
                by_path.contains_key(plist.as_str()),
                "application bundle Info.plist is missing"
            );
        }
        Ok(())
    }
}

pub fn safe_name(name: &str) -> Result<()> {
    ensure!(!name.is_empty() && name.len() <= 100, "invalid name length");
    ensure!(
        name.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_'),
        "names must use lowercase letters, digits, hyphens or underscores"
    );
    safe_path(name)?;
    Ok(())
}

/// Validate on every OS, including Windows drive paths and reserved devices.
pub fn safe_path(path: &str) -> Result<PathBuf> {
    ensure!(
        !path.is_empty() && path.len() <= 4096,
        "invalid path length"
    );
    for part in path.split('/') {
        ensure!(
            !part.is_empty() && part != "." && part != "..",
            "unsafe path: {path}"
        );
        ensure!(!part.ends_with(['.', ' ']), "non-portable path: {path}");
        ensure!(
            !part
                .chars()
                .any(|c| c.is_control() || "\\:<>\"|?*".contains(c)),
            "unsafe path: {path}"
        );
        let base = part
            .split('.')
            .next()
            .unwrap()
            .trim_end_matches(' ')
            .to_ascii_uppercase();
        if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&base.as_str())
            || (base.len() == 4
                && (base.starts_with("COM") || base.starts_with("LPT"))
                && base.as_bytes()[3].is_ascii_digit())
        {
            bail!("reserved path: {path}");
        }
    }
    Ok(PathBuf::from(path))
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let parent = path.parent().context("path has no parent")?;
    std::fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|e| e.error)?;
    Ok(())
}

pub fn read_bounded(path: &Path, limit: usize) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut data = Vec::new();
    std::fs::File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut data)?;
    ensure!(data.len() <= limit, "metadata exceeds limit");
    Ok(data)
}

pub fn read_text(path: &Path) -> Result<String> {
    Ok(String::from_utf8(read_bounded(path, MAX_METADATA)?)?)
}

/// Read an existing regular file without following symlinks, bounded by MAX_METADATA.
/// Returns `Ok(None)` if the path does not exist, and fails on symlinks or special files.
pub fn read_regular_text(path: &Path) -> Result<Option<String>> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            ensure!(
                meta.is_file(),
                "path is not an owned regular file: {}",
                path.display()
            );
            Ok(Some(read_text(path)?))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    Ok(serde_json::from_slice(&read_bounded(path, MAX_METADATA)?)?)
}

pub fn lock(path: &Path) -> Result<std::fs::File> {
    lock_with_wait(path, || {})
}

pub fn lock_with_wait(path: &Path, on_wait: impl FnOnce()) -> Result<std::fs::File> {
    std::fs::create_dir_all(path.parent().context("lock has no parent")?)?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?;
    match fs2::FileExt::try_lock_exclusive(&file) {
        Ok(()) => {}
        Err(error) if error.raw_os_error() == fs2::lock_contended_error().raw_os_error() => {
            on_wait();
            fs2::FileExt::lock_exclusive(&file)?;
        }
        Err(error) => return Err(error.into()),
    }
    Ok(file)
}

/// Remove an unlocked, empty legacy lockfile left inside a published directory
/// so unencrypted `htree add` does not publish a 0-byte lockfile to Blossom.
pub(crate) fn cleanup_legacy_lock(path: &Path) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    if !meta.is_file() || meta.len() != 0 {
        return;
    }
    let Ok(file) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
    else {
        return;
    };
    if fs2::FileExt::try_lock_exclusive(&file).is_ok() {
        drop(file);
        let _ = std::fs::remove_file(path);
    }
}
