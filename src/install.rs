pub(crate) mod environment;
mod graph;
mod payload;
pub use graph::InstallRequest;

use crate::{model::*, repository::Repository};
use anyhow::{Context, Result, bail, ensure};
use nostr::Event;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Receipt {
    pub current: Event,
    pub previous: Option<Event>,
    #[serde(default)]
    pub minimum_attestations: usize,
    /// Remember positive evidence even when a later lookup loses it.
    #[serde(default)]
    pub audited: bool,
    #[serde(default)]
    pub previous_audited: bool,
}

pub struct Installation {
    home: PathBuf,
    desktop_dir: Option<PathBuf>,
    progress: crate::progress::Progress,
}

impl Installation {
    pub fn new(home: PathBuf) -> Result<Self> {
        fs::create_dir_all(&home)?;
        let desktop_dir = if cfg!(target_os = "linux") {
            dirs::data_dir().map(|p| p.join("applications"))
        } else if cfg!(windows) {
            dirs::data_dir().map(|p| p.join("Microsoft/Windows/Start Menu/Programs"))
        } else {
            None
        };
        Ok(Self {
            home: home.canonicalize()?,
            desktop_dir,
            progress: crate::progress::Progress::default(),
        })
    }
    pub fn with_progress(mut self, progress: crate::progress::Progress) -> Self {
        self.progress = progress;
        self
    }
    /// Override desktop registration for isolated installations and tests.
    pub fn with_desktop_dir(mut self, directory: Option<PathBuf>) -> Self {
        self.desktop_dir = directory;
        self
    }
    fn save_change(
        &self,
        before: Option<&Event>,
        after: Option<&Event>,
        receipts: &BTreeMap<String, Receipt>,
    ) -> Result<()> {
        self.change(before, after, || self.save(receipts))
    }
    fn change(
        &self,
        before: Option<&Event>,
        after: Option<&Event>,
        commit: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let old = before.cloned().map(Release::verify).transpose()?;
        let new = after.cloned().map(Release::verify).transpose()?;
        let release = new.as_ref().or(old.as_ref()).context("missing release")?;
        if let Some(directory) = crate::links::bindings(&self.home)?.get(&release.identity()) {
            return crate::links::transaction(
                &self.home,
                directory,
                old.as_ref(),
                new.as_ref(),
                |r| self.version_dir(r),
                || self.desktop_change(before, after, commit),
            );
        }
        self.desktop_change(before, after, commit)
    }
    /// Put stable command launchers in an explicitly selected directory.
    pub fn link(&self, name: &str, directory: Option<&Path>) -> Result<PathBuf> {
        let _guard = lock(&self.home.join(".install.lock"))?;
        let release = Release::verify(self.receipt(name)?.current)?;
        ensure!(
            !release.data.package.commands.is_empty(),
            "package provides no commands"
        );
        let directory = directory
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.home.join("bin"));
        fs::create_dir_all(&directory)?;
        let directory = crate::links::shell_path(directory.canonicalize()?);
        let mut bindings = crate::links::bindings(&self.home)?;
        if let Some(old) = bindings.get(&release.identity()) {
            ensure!(
                old.directory() == directory,
                "package already linked in {}",
                old.directory().display()
            );
        }
        crate::links::transaction(
            &self.home,
            &crate::links::Binding::Directory(directory.clone()),
            None,
            Some(&release),
            |r| self.version_dir(r),
            || {
                bindings.insert(
                    release.identity(),
                    crate::links::Binding::Directory(directory.clone()),
                );
                atomic_write(
                    &self.home.join("linked.json"),
                    &serde_json::to_vec_pretty(&bindings)?,
                )
            },
        )?;
        Ok(directory)
    }
    /// Activate a verified package at the exact command owned by the installer.
    /// A failed activation retains the old bundle and restores its symlink.
    pub fn adopt_installer(
        &self,
        name: &str,
        installer: &crate::bootstrap::Installer,
    ) -> Result<()> {
        let _guard = lock(&self.home.join(".install.lock"))?;
        let release = Release::verify(self.receipt(name)?.current)?;
        let mut bindings = crate::links::bindings(&self.home)?;
        ensure!(
            bindings
                .get(&release.identity())
                .is_none_or(|binding| binding.directory() == installer.directory()),
            "Haps is already linked in a different directory"
        );
        let binding = installer.binding(&release)?;
        crate::links::adopt_installer(
            &self.home,
            installer,
            &binding,
            &release,
            |r| self.version_dir(r),
            || {
                bindings.insert(release.identity(), binding.clone());
                atomic_write(
                    &self.home.join("linked.json"),
                    &serde_json::to_vec_pretty(&bindings)?,
                )
            },
        )
    }
    #[cfg(all(test, unix))]
    fn save_desktop_change(
        &self,
        before: Option<&Event>,
        after: Option<&Event>,
        receipts: &BTreeMap<String, Receipt>,
    ) -> Result<()> {
        self.desktop_change(before, after, || self.save(receipts))
    }
    fn desktop_change(
        &self,
        before: Option<&Event>,
        after: Option<&Event>,
        commit: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let Some(directory) = &self.desktop_dir else {
            return commit();
        };
        let old = before.cloned().map(Release::verify).transpose()?;
        let new = after.cloned().map(Release::verify).transpose()?;
        #[cfg(windows)]
        return crate::desktop::windows::transaction(
            &self.home,
            directory,
            old.as_ref(),
            new.as_ref(),
            |r| self.version_dir(r),
            commit,
        );
        #[cfg(not(windows))]
        {
            let release = new
                .as_ref()
                .or(old.as_ref())
                .context("missing desktop release")?;
            let mut old_text = old
                .as_ref()
                .map(|r| self.render_desktop(r))
                .transpose()?
                .flatten();
            let new_text = new
                .as_ref()
                .map(|r| self.render_desktop(r))
                .transpose()?
                .flatten();
            let path = directory.join(crate::desktop::filename(&self.home, release));
            // Migrate only an exact launcher previously generated for this signed
            // release. User edits still fail the transaction's ownership check.
            if let Some(previous) = old.as_ref().or(new.as_ref()) {
                let existing = read_regular_text(&path).ok().flatten();
                for legacy in
                    crate::desktop::previous_entries(previous, &self.version_dir(previous))?
                        .into_iter()
                        .flatten()
                {
                    if existing.as_ref() == Some(&legacy) {
                        old_text = Some(legacy);
                        break;
                    }
                }
            }
            crate::desktop::transaction(&path, old_text.as_deref(), new_text.as_deref(), commit)
        }
    }
    #[cfg(not(windows))]
    fn render_desktop(&self, release: &Release) -> Result<Option<String>> {
        let environment = (!release.data.package.dependencies.is_empty())
            .then(|| environment::directory(&self.home, release));
        crate::desktop::render_with_environment(
            release,
            &self.version_dir(release),
            environment.as_deref(),
        )
    }
    pub fn receipts(&self) -> Result<BTreeMap<String, Receipt>> {
        let file = self.home.join("installed.json");
        if file.exists() {
            read_json(&file)
        } else {
            Ok(BTreeMap::new())
        }
    }
    fn save(&self, receipts: &BTreeMap<String, Receipt>) -> Result<()> {
        atomic_write(
            &self.home.join("installed.json"),
            &serde_json::to_vec_pretty(receipts)?,
        )
    }
    fn version_dir(&self, release: &Release) -> PathBuf {
        self.home
            .join("packages")
            .join(release.author())
            .join(&release.data.package.name)
            .join(release.event.id.to_hex())
    }
    pub fn release_dir(&self, release: &Release) -> PathBuf {
        self.version_dir(release)
    }
    fn find<'a>(
        receipts: &'a BTreeMap<String, Receipt>,
        name: &str,
    ) -> Result<(&'a String, &'a Receipt)> {
        let matches: Vec<_> = receipts
            .iter()
            .filter(|(id, _)| *id == name || id.rsplit('/').next() == Some(name))
            .collect();
        ensure!(
            matches.len() == 1,
            "package is missing or ambiguous; use its full publisher/name"
        );
        Ok(matches[0])
    }
    pub fn receipt(&self, name: &str) -> Result<Receipt> {
        Ok(Self::find(&self.receipts()?, name)?.1.clone())
    }
    pub fn path(&self, name: &str) -> Result<PathBuf> {
        Ok(self.version_dir(&Release::verify(self.receipt(name)?.current)?))
    }
    pub fn command(&self, name: &str, command: Option<&str>) -> Result<PathBuf> {
        let release = Release::verify(self.receipt(name)?.current)?;
        let commands = &release.data.package.commands;
        let path = if let Some(command) = command {
            commands
                .get(command)
                .context("command not provided by this package")?
        } else if let Some(desktop) = &release.data.package.desktop {
            &commands[&desktop.command]
        } else if commands.len() == 1 {
            commands.values().next().unwrap()
        } else {
            bail!("choose a command with --command; for GUI bundles use `haps path`");
        };
        Ok(self.version_dir(&release).join(safe_path(path)?))
    }
    pub async fn install(&self, repo: &Repository, release: &Release) -> Result<()> {
        self.install_with_policy(repo, release, 0).await
    }
    pub async fn install_with_policy(
        &self,
        repo: &Repository,
        release: &Release,
        minimum_attestations: usize,
    ) -> Result<()> {
        self.install_plan(&[InstallRequest {
            repository: repo,
            release,
            minimum_attestations,
        }])
        .await
    }
    pub fn rollback(&self, name: &str) -> Result<()> {
        self.rollback_dependencies(name, None, None)
    }
    /// Activate only the exact rollback closure the caller has authorized.
    pub fn rollback_checked(&self, name: &str, expected: &[Release]) -> Result<()> {
        self.rollback_dependencies(name, Some(expected), None)
    }
    pub fn remove(&self, name: &str) -> Result<()> {
        self.remove_checked(name, None)
    }
    pub fn remove_checked(&self, name: &str, expected: Option<nostr::EventId>) -> Result<()> {
        let _guard = lock(&self.home.join(".install.lock"))?;
        let mut receipts = self.receipts()?;
        let id = Self::find(&receipts, name)?.0.clone();
        let removed = receipts.remove(&id).unwrap();
        ensure!(
            expected.is_none_or(|id| id == removed.current.id),
            "installed release changed; refresh and review the package"
        );
        Self::validate_receipts(&receipts)?;
        self.save_change(Some(&removed.current), None, &receipts)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalPublishConfig {
    pub publisher: Option<nostr::PublicKey>,
    pub catalog: Option<String>,
}

#[derive(Clone, Debug)]
pub struct LocalSigningKey {
    pub keys: nostr::Keys,
    pub label: String,
}

fn find_git_config_path(start: &Path) -> Option<PathBuf> {
    let mut current = start.canonicalize().ok()?;
    loop {
        let dot_git = current.join(".git");
        if dot_git.is_dir() {
            let config = dot_git.join("config");
            return config.is_file().then_some(config);
        }
        if dot_git.is_file() {
            let text = fs::read_to_string(&dot_git).ok()?;
            let raw = text.trim().strip_prefix("gitdir:")?.trim();
            let git_dir = if Path::new(raw).is_absolute() {
                PathBuf::from(raw)
            } else {
                current.join(raw)
            };
            let config = git_dir.join("config");
            if config.is_file() {
                return Some(config);
            }
            if let Ok(common) = fs::read_to_string(git_dir.join("commondir")) {
                let common = common.trim();
                let common_dir = if Path::new(common).is_absolute() {
                    PathBuf::from(common)
                } else {
                    git_dir.join(common)
                };
                let common_config = common_dir.join("config");
                if common_config.is_file() {
                    return Some(common_config);
                }
            }
            return None;
        }
        if !current.pop() {
            return None;
        }
    }
}

fn read_git_config_file_value(path: &Path, section: &str, key: &str) -> Option<String> {
    let content = fs::read_to_string(path).ok()?;
    let mut in_section = false;
    let mut found = None;
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let header = line[1..line.len() - 1].trim();
            in_section = header.eq_ignore_ascii_case(section);
            continue;
        }
        if !in_section {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        if !k.trim().eq_ignore_ascii_case(key) {
            continue;
        }
        let mut value = v.trim();
        if let Some(unquoted) = value.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
            value = unquoted;
        } else if let Some((before, _)) = value.split_once(['#', ';']) {
            value = before.trim();
        }
        if !value.is_empty() {
            found = Some(value.to_string());
        }
    }
    found
}

fn read_local_git_config(directory: &Path, key: &str) -> Option<String> {
    match std::process::Command::new("git")
        .arg("-C")
        .arg(directory)
        .args(["config", "--local", "--get", key])
        .output()
    {
        Ok(output) => {
            if !output.status.success() {
                return None;
            }
            let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
            (!value.is_empty()).then_some(value)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            let (section, field) = key.split_once('.')?;
            let config = find_git_config_path(directory)?;
            read_git_config_file_value(&config, section, field)
        }
        Err(_) => None,
    }
}

/// Read local-only per-checkout publishing settings from `.git/config`
/// (`haps.publisher`, `haps.catalog`), never from tracked repository files.
pub fn load_local_publish_config_in(directory: &Path) -> Result<LocalPublishConfig> {
    let publisher = match read_local_git_config(directory, "haps.publisher") {
        Some(raw) => {
            ensure!(
                !raw.to_ascii_lowercase().starts_with("nsec1"),
                "git config haps.publisher must be a public key (npub1... or 64-char hex), never a secret key"
            );
            Some(
                nostr::PublicKey::parse(&raw)
                    .context("invalid public key in git config haps.publisher")?,
            )
        }
        None => None,
    };
    let catalog = match read_local_git_config(directory, "haps.catalog") {
        Some(raw) => {
            safe_name(&raw).context("invalid catalog name in git config haps.catalog")?;
            Some(raw)
        }
        None => None,
    };
    Ok(LocalPublishConfig { publisher, catalog })
}

pub fn load_local_publish_config(manifest_path: &Path) -> Result<LocalPublishConfig> {
    let directory = manifest_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    load_local_publish_config_in(directory)
}

/// Save a chosen publisher public key into the repository's local `.git/config` (`haps.publisher`).
/// Returns `Ok(true)` if saved, or `Ok(false)` when not inside a Git repository.
pub fn save_local_git_publisher(manifest_path: &Path, publisher: nostr::PublicKey) -> Result<bool> {
    use nostr::nips::nip19::ToBech32;
    let directory = manifest_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if find_git_config_path(directory).is_none() {
        return Ok(false);
    }
    let npub = publisher.to_bech32()?;
    let status = match std::process::Command::new("git")
        .arg("-C")
        .arg(directory)
        .args(["config", "--local", "haps.publisher", &npub])
        .status()
    {
        Ok(status) => status,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(err.into()),
    };
    Ok(status.success())
}

/// List distinct local signing keys available across `<home>/identity.key` and
/// `~/.hashtree/keys` (`HTREE_CONFIG_DIR/keys`), without exposing secrets.
pub fn list_local_signing_keys(home: &Path) -> Vec<LocalSigningKey> {
    let mut found: Vec<LocalSigningKey> = Vec::new();
    let mut hashtree_entries: Vec<(nostr::Keys, Option<String>)> = Vec::new();
    let hashtree_keys = hashtree_config::get_keys_path();
    if let Ok(content) = fs::read_to_string(&hashtree_keys) {
        for entry in hashtree_config::parse_keys_file(&content) {
            if entry.secret.starts_with("npub1") {
                continue;
            }
            if let Ok(parsed) = nostr::Keys::parse(&entry.secret) {
                hashtree_entries.push((parsed, entry.alias.filter(|a| !a.is_empty())));
            }
        }
    }

    let identity_path = home.join("identity.key");
    if identity_path.exists()
        && let Ok(keys) = load_keys(&identity_path)
    {
        let alias = hashtree_entries
            .iter()
            .find(|(other, _)| other.public_key() == keys.public_key())
            .and_then(|(_, alias)| alias.clone());
        let label = match alias {
            Some(alias) => format!("Haps home, {alias}"),
            None => "Haps home".to_string(),
        };
        found.push(LocalSigningKey { keys, label });
    }

    for (keys, alias) in hashtree_entries {
        if found
            .iter()
            .any(|existing| existing.keys.public_key() == keys.public_key())
        {
            continue;
        }
        let label = alias.unwrap_or_else(|| "~/.hashtree/keys".to_string());
        found.push(LocalSigningKey { keys, label });
    }

    found
}

pub fn ensure_public_key(value: &str) -> Result<String> {
    Ok(nostr::PublicKey::parse(value)?.to_hex())
}

fn parse_signing_keys(content: &str, strict: bool) -> Result<Vec<nostr::Keys>> {
    let mut keys = Vec::new();
    for entry in hashtree_config::parse_keys_file(content) {
        // Ignore read-only public aliases stored alongside signing keys.
        if entry.secret.starts_with("npub1") {
            continue;
        }
        match nostr::Keys::parse(&entry.secret) {
            Ok(parsed) => keys.push(parsed),
            Err(err) if strict => {
                return Err(err).context("invalid secret key file");
            }
            Err(_) => {}
        }
    }
    Ok(keys)
}

pub fn load_keys(path: &Path) -> Result<nostr::Keys> {
    let content = fs::read_to_string(path)
        .context("signing key unavailable; run `haps identity init` or provide --key-file")?;
    parse_signing_keys(&content, true)?
        .into_iter()
        .next()
        .context("invalid secret key file")
}

fn load_matching_key(
    path: &Path,
    expected: nostr::PublicKey,
    strict: bool,
) -> Result<Option<nostr::Keys>> {
    let content = fs::read_to_string(path)
        .context("signing key unavailable; run `haps identity init` or provide --key-file")?;
    Ok(parse_signing_keys(&content, strict)?
        .into_iter()
        .find(|keys| keys.public_key() == expected))
}

/// Resolve signing keys for publication, enforcing an expected public publisher key when pinned.
/// Explicit `--key-file` / `HAPS_KEY_FILE` is checked exclusively; otherwise checks
/// `<home>/identity.key` first and falls back to `~/.hashtree/keys` (`HTREE_CONFIG_DIR/keys`)
/// when an expected publisher public key is specified.
pub fn resolve_publisher_keys(
    home: &Path,
    key_file: Option<&Path>,
    expected: Option<nostr::PublicKey>,
) -> Result<nostr::Keys> {
    use nostr::nips::nip19::ToBech32;

    if let Some(path) = key_file {
        if let Some(expected) = expected {
            return load_matching_key(path, expected, true)?.with_context(|| {
                let npub = expected.to_bech32().unwrap_or_else(|_| expected.to_hex());
                format!(
                    "release signer does not match configured publisher {npub} (checked {})",
                    path.display()
                )
            });
        }
        return load_keys(path);
    }

    let identity_path = home.join("identity.key");
    let Some(expected) = expected else {
        return load_keys(&identity_path);
    };

    let identity_exists = identity_path.exists();
    if identity_exists && let Some(keys) = load_matching_key(&identity_path, expected, true)? {
        return Ok(keys);
    }

    let hashtree_keys = hashtree_config::get_keys_path();
    if hashtree_keys.exists()
        && let Some(keys) = load_matching_key(&hashtree_keys, expected, false)?
    {
        return Ok(keys);
    }

    let npub = expected.to_bech32().unwrap_or_else(|_| expected.to_hex());
    if identity_exists {
        bail!(
            "release signer does not match configured publisher {npub} (checked {} and {}); pass --key-file / HAPS_KEY_FILE or add the key to ~/.hashtree/keys",
            identity_path.display(),
            hashtree_keys.display()
        );
    }
    bail!(
        "signing key for configured publisher {npub} not found (checked {} and {}); pass --key-file / HAPS_KEY_FILE or add the key to ~/.hashtree/keys",
        identity_path.display(),
        hashtree_keys.display()
    );
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn reinstall_migrates_only_an_owned_legacy_launcher() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let home = tmp.path().join("home with spaces");
        let entries = tmp.path().join("applications");
        let installation = Installation::new(home)?.with_desktop_dir(Some(entries.clone()));
        let payload = tmp.path().join("payload");
        fs::create_dir_all(payload.join("bin"))?;
        fs::write(payload.join("bin/hello"), b"hello")?;
        fs::write(payload.join("icon.svg"), b"<svg/>")?;
        let spec = PackageSpec {
            name: "hello".into(),
            version: "1.0.0".parse()?,
            target: target().into(),
            description: "Launcher migration fixture".into(),
            commands: BTreeMap::from([("hello".into(), "bin/hello".into())]),
            app: None,
            dependencies: Vec::new(),
            source: None,
            desktop: Some(DesktopEntry {
                uri_schemes: Vec::new(),
                name: "Iris Chat".into(),
                command: "hello".into(),
                icon: "icon.svg".into(),
            }),
        };
        let repository = Repository::local(tmp.path().join("repo"))?;
        let release = repository
            .publish(&nostr::Keys::generate(), spec, &payload)
            .await?;
        installation.install(&repository, &release).await?;
        let path = entries.join(crate::desktop::filename(&installation.home, &release));
        let new = fs::read_to_string(&path)?;
        for legacy in crate::desktop::previous_entries(&release, &installation.path("hello")?)?
            .into_iter()
            .flatten()
        {
            fs::write(&path, &legacy)?;
            installation.install(&repository, &release).await?;
            assert_eq!(fs::read_to_string(&path)?, new);
            let modified = format!("{legacy}# user's edit\n");
            fs::write(&path, &modified)?;
            assert!(installation.install(&repository, &release).await.is_err());
            assert_eq!(fs::read_to_string(&path)?, modified);
        }
        Ok(())
    }

    // Exercise Linux registration on macOS too, without installing a Linux binary.
    #[tokio::test]
    async fn registration_repairs_space_escaped_names_and_preserves_user_edits() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let entries = tmp.path().join("applications");
        let installation = Installation::new(tmp.path().join("home with spaces"))?
            .with_desktop_dir(Some(entries.clone()));
        let payload = tmp.path().join("payload");
        fs::create_dir(&payload)?;
        fs::write(payload.join("iris-chat"), b"fixture")?;
        fs::write(payload.join("Iris Chat.svg"), b"<svg/>")?;
        let repository = Repository::local(tmp.path().join("repo"))?;
        let release = repository
            .publish(
                &nostr::Keys::generate(),
                PackageSpec {
                    name: "iris-chat".into(),
                    version: "1.0.0".parse()?,
                    target: "x86_64-unknown-linux-gnu".into(),
                    description: "Menu name fixture".into(),
                    commands: BTreeMap::from([("iris-chat".into(), "iris-chat".into())]),
                    app: None,
                    dependencies: Vec::new(),
                    source: None,
                    desktop: Some(DesktopEntry {
                        uri_schemes: Vec::new(),
                        name: "Iris Chat".into(),
                        command: "iris-chat".into(),
                        icon: "Iris Chat.svg".into(),
                    }),
                },
                &payload,
            )
            .await?;
        let receipts = BTreeMap::from([(
            release.identity(),
            Receipt {
                current: release.event.clone(),
                previous: None,
                minimum_attestations: 0,
                audited: false,
                previous_audited: false,
            },
        )]);
        installation.save_desktop_change(None, Some(&release.event), &receipts)?;
        let path = entries.join(crate::desktop::filename(&installation.home, &release));
        let expected = fs::read_to_string(&path)?;
        assert!(expected.contains("\nName=Iris Chat\n"));
        let icon = expected
            .lines()
            .find(|line| line.starts_with("Icon="))
            .unwrap();
        assert!(icon.ends_with("/Iris Chat.svg"));
        assert!(!icon.contains("\\s"));
        println!("Generated desktop entry:\n{expected}");
        let escaped: String = expected
            .lines()
            .map(|line| {
                let line = if line.starts_with("Name=") || line.starts_with("Icon=") {
                    line.replace(' ', "\\s")
                } else {
                    line.into()
                };
                format!("{line}\n")
            })
            .collect();
        assert_ne!(escaped, expected);
        let historical =
            crate::desktop::previous_entries(&release, &installation.version_dir(&release))?;
        assert_eq!(historical[0].as_ref(), Some(&escaped));
        assert!(
            historical[1]
                .as_ref()
                .unwrap()
                .contains("\nExec=/usr/bin/env -- ")
        );
        for legacy in historical.into_iter().flatten() {
            assert!(legacy.contains("\nName=Iris\\sChat\n"));
            fs::write(&path, &legacy)?;
            installation.save_desktop_change(
                Some(&release.event),
                Some(&release.event),
                &receipts,
            )?;
            assert_eq!(fs::read_to_string(&path)?, expected);
            for edited in [
                format!("{legacy}# user comment\n"),
                legacy.replace("Iris\\sChat", "My Chat"),
            ] {
                fs::write(&path, &edited)?;
                assert!(
                    installation
                        .save_desktop_change(Some(&release.event), Some(&release.event), &receipts)
                        .is_err()
                );
                assert_eq!(fs::read_to_string(&path)?, edited);
            }
        }
        Ok(())
    }
}
