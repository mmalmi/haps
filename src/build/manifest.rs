//! A Haps project keeps package metadata and optional build steps in one file.
use super::{Recipe, Steps};
use crate::model::PackageSpec;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PublishConfig {
    /// Expected public Nostr publisher key (`npub1...` or 64-char hex). Never a secret key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publisher: Option<String>,
    /// Default managed catalog name for `haps add` when `--catalog` is omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog: Option<String>,
}

impl PublishConfig {
    pub fn publisher_key(&self) -> Result<Option<nostr::PublicKey>> {
        let Some(raw) = self.publisher.as_deref() else {
            return Ok(None);
        };
        let trimmed = raw.trim();
        ensure!(!trimmed.is_empty(), "publish.publisher cannot be empty");
        ensure!(
            !trimmed.to_ascii_lowercase().starts_with("nsec1"),
            "publish.publisher must be a public key (npub1... or 64-char hex), never a secret key"
        );
        Ok(Some(
            nostr::PublicKey::parse(trimmed).context("invalid publish.publisher public key")?,
        ))
    }

    pub fn validate(&self) -> Result<()> {
        self.publisher_key()?;
        if let Some(catalog) = &self.catalog {
            crate::model::safe_name(catalog)?;
        }
        Ok(())
    }

    fn merge_override(base: Option<Self>, child: Option<Self>) -> Option<Self> {
        match (base, child) {
            (None, None) => None,
            (Some(base), None) => Some(base),
            (None, Some(child)) => Some(child),
            (Some(base), Some(child)) => Some(Self {
                publisher: child.publisher.or(base.publisher),
                catalog: child.catalog.or(base.catalog),
            }),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Manifest {
    pub package: PackageSpec,
    pub build: Option<Steps>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publish: Option<PublishConfig>,
}

impl Manifest {
    pub fn publisher_key(&self) -> Result<Option<nostr::PublicKey>> {
        self.publish
            .as_ref()
            .and_then(|publish| publish.publisher_key().transpose())
            .transpose()
    }

    pub fn parse(text: &str) -> Result<Self> {
        Self::for_target(text, crate::model::target())
    }

    pub fn for_target(text: &str, target: &str) -> Result<Self> {
        Self::select(text, target, None)
    }

    pub fn select(text: &str, target: &str, package: Option<&str>) -> Result<Self> {
        let mut document: toml::Table = toml::from_str(text)?;
        let root_publish = document
            .remove("publish")
            .map(PublishConfig::deserialize)
            .transpose()?;
        let packages = document.remove("packages");
        let mut selected_publish = None;
        if let Some(name) = package {
            let default = document
                .get("package")
                .and_then(|p| p.get("name"))
                .or_else(|| document.get("name"))
                .and_then(|n| n.as_str());
            if default != Some(name) {
                document = packages
                    .as_ref()
                    .and_then(|p| p.get(name))
                    .and_then(|p| p.as_table())
                    .with_context(|| format!("source manifest has no package named {name}"))?
                    .clone();
                selected_publish = document
                    .remove("publish")
                    .map(PublishConfig::deserialize)
                    .transpose()?;
            }
        }
        let publish = PublishConfig::merge_override(root_publish, selected_publish);
        if let Some(publish) = &publish {
            publish.validate()?;
        }
        if let Some(targets) = document.remove("targets") {
            let targets = targets.as_table().context("targets must be a table")?;
            for (name, value) in targets {
                crate::model::safe_name(name)?;
                let section = value
                    .as_table()
                    .context("target configuration must be a table")?;
                ensure!(
                    section.keys().all(|key| key == "package" || key == "build"),
                    "target overrides support package and build sections only"
                );
            }
            if let Some(selected) = targets.get(target) {
                for (section, values) in selected
                    .as_table()
                    .context("invalid target configuration")?
                {
                    let values = values
                        .as_table()
                        .context("target section must be a table")?;
                    let base = if section == "package" && !document.contains_key("package") {
                        &mut document
                    } else {
                        document
                            .entry(section)
                            .or_insert_with(|| toml::Value::Table(toml::Table::new()))
                            .as_table_mut()
                            .context("manifest section must be a table")?
                    };
                    for (key, value) in values {
                        base.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        let mut build = document
            .remove("build")
            .map(Steps::deserialize)
            .transpose()?;
        let mut package = if let Some(package) = document.remove("package") {
            ensure!(document.is_empty(), "unknown project manifest fields");
            PackageSpec::deserialize(package)?
        } else {
            PackageSpec::deserialize(toml::Value::Table(document))?
        };
        if package.target == "host" {
            package.target = target.into();
        }
        let expand = |value: String| {
            value.replace("{target}", &package.target).replace(
                "{exe}",
                if package.target.contains("windows") {
                    ".exe"
                } else {
                    ""
                },
            )
        };
        package.commands = package
            .commands
            .into_iter()
            .map(|(name, path)| (name, expand(path)))
            .collect();
        if let Some(build) = &mut build {
            build.commands = std::mem::take(&mut build.commands)
                .into_iter()
                .map(|args| args.into_iter().map(&expand).collect())
                .collect();
            build.artifacts = std::mem::take(&mut build.artifacts)
                .into_iter()
                .map(|(destination, path)| (expand(destination), expand(path)))
                .collect();
        }
        Ok(Self {
            package,
            build,
            publish,
        })
    }

    pub fn recipe(self) -> Result<Recipe> {
        Ok(Recipe {
            package: self.package,
            build: self.build.context("no build instructions declared; use an existing project build recipe or ask a reviewer to prepare one from the project's instructions")?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_manifest_selects_package_target_and_expands_paths() {
        let text = r#"
[package]
name = "gui"
version = "1.0.0"
target = "host"
description = "Fixture"
commands = { gui = "gui{exe}" }
[build]
commands = [["cargo", "build", "--target", "{target}"]]
artifacts = { "gui{exe}" = "target/{target}/gui{exe}" }
[targets.x86_64-unknown-linux-gnu.package]
commands = { gui = "usr/bin/gui" }
[targets.x86_64-unknown-linux-gnu.build]
artifacts = { "usr/bin/gui" = "target/{target}/gui" }
[packages.cli.package]
name = "cli"
version = "1.0.0"
target = "host"
description = "CLI fixture"
commands = { cli = "cli{exe}" }
[packages.cli.build]
commands = [["cargo", "build"]]
artifacts = { "cli{exe}" = "cli{exe}" }
"#;
        let linux = Manifest::for_target(text, "x86_64-unknown-linux-gnu").unwrap();
        assert_eq!(linux.package.commands["gui"], "usr/bin/gui");
        assert_eq!(
            linux.build.unwrap().commands[0][3],
            "x86_64-unknown-linux-gnu"
        );
        let windows = Manifest::select(text, "x86_64-pc-windows-msvc", Some("cli")).unwrap();
        assert_eq!(windows.package.commands["cli"], "cli.exe");
        assert_eq!(windows.build.unwrap().artifacts["cli.exe"], "cli.exe");
        assert!(Manifest::select(text, "x86_64-pc-windows-msvc", Some("missing")).is_err());
    }

    #[test]
    fn metadata_only_and_explicit_unavailability_are_distinct() {
        let text = "name='hello'\nversion='1.0.0'\ntarget='host'\ndescription='Fixture'\n";
        assert!(Manifest::parse(text).unwrap().build.is_none());
        let manifest = Manifest::parse(&format!(
            "{text}[build]\nunavailable='Requires the documented platform signing setup'\n"
        ))
        .unwrap();
        assert!(manifest.build.unwrap().unavailable.is_some());
        assert!(Manifest::parse(&format!("{text}unknown=true\n")).is_err());
    }

    #[test]
    fn publish_section_validates_public_key_inherits_and_preserves_recipe_hash() {
        use nostr::nips::nip19::ToBech32;

        let keys = nostr::Keys::generate();
        let npub = keys.public_key().to_bech32().unwrap();
        let other_npub = nostr::Keys::generate().public_key().to_bech32().unwrap();
        let nsec = keys.secret_key().to_bech32().unwrap();

        let base = r#"
[package]
name = "game"
version = "1.0.0"
target = "host"
description = "Fixture"
commands = { game = "game{exe}" }
[build]
commands = [["cargo", "build"]]
artifacts = { "game{exe}" = "target/game{exe}" }
"#;
        let with_publish =
            format!("{base}\n[publish]\npublisher = \"{npub}\"\ncatalog = \"iris-games\"\n");
        let plain_manifest = Manifest::for_target(base, "x86_64-unknown-linux-gnu").unwrap();
        let pub_manifest = Manifest::for_target(&with_publish, "x86_64-unknown-linux-gnu").unwrap();
        assert_eq!(
            pub_manifest.publisher_key().unwrap(),
            Some(keys.public_key())
        );
        assert_eq!(
            pub_manifest
                .publish
                .as_ref()
                .and_then(|p| p.catalog.as_deref()),
            Some("iris-games")
        );
        // Recipe hash and PackageSpec must stay byte-identical when [publish] is added.
        assert_eq!(plain_manifest.package, pub_manifest.package);
        assert_eq!(
            crate::audit::recipe_sha256(&plain_manifest.recipe().unwrap()).unwrap(),
            crate::audit::recipe_sha256(&pub_manifest.recipe().unwrap()).unwrap()
        );

        // Multi-package inheritance and per-package override.
        let multi = format!(
            r#"
[package]
name = "main"
version = "1.0.0"
target = "iris-game-v1"
description = "Main"
[publish]
publisher = "{npub}"
catalog = "games"
[packages.other.package]
name = "other"
version = "1.0.0"
target = "iris-game-v1"
description = "Other"
[packages.other.publish]
catalog = "alt"
[packages.third.package]
name = "third"
version = "1.0.0"
target = "iris-game-v1"
description = "Third"
[packages.third.publish]
publisher = "{other_npub}"
"#
        );
        let inherited = Manifest::select(&multi, "iris-game-v1", Some("other")).unwrap();
        assert_eq!(inherited.publisher_key().unwrap(), Some(keys.public_key()));
        assert_eq!(
            inherited
                .publish
                .as_ref()
                .and_then(|p| p.catalog.as_deref()),
            Some("alt")
        );
        let overridden = Manifest::select(&multi, "iris-game-v1", Some("third")).unwrap();
        assert_eq!(
            overridden
                .publisher_key()
                .unwrap()
                .unwrap()
                .to_bech32()
                .unwrap(),
            other_npub
        );
        assert_eq!(
            overridden
                .publish
                .as_ref()
                .and_then(|p| p.catalog.as_deref()),
            Some("games")
        );

        // Secret keys and unsafe catalog names are rejected immediately.
        let secret_err = Manifest::parse(&format!(
            "name='hello'\nversion='1.0.0'\ntarget='iris-game-v1'\ndescription='x'\n[publish]\npublisher='{nsec}'\n"
        ))
        .unwrap_err()
        .to_string();
        assert!(
            secret_err.contains("never a secret key"),
            "unexpected error: {secret_err}"
        );
        assert!(
            Manifest::parse(&format!(
                "name='hello'\nversion='1.0.0'\ntarget='iris-game-v1'\ndescription='x'\n[publish]\npublisher='{npub}'\ncatalog='../escape'\n"
            ))
            .is_err()
        );
    }
}
