//! Signed release metadata and optional OS installer asset references live in
//! an event tag so older v1 readers continue to parse and install releases.
use super::*;

pub const RELEASE_META_TAG: &str = "haps/release-meta-v1";
const MAX_BYTES: usize = 16 * 1024;
const MAX_ASSETS: usize = 32;
const MAX_NOTES_BYTES: usize = 8 * 1024;
const MAX_TARGETS: usize = 16;

const VALID_ASSET_KINDS: &[&str] = &[
    "binary",
    "app-bundle",
    "appimage",
    "binary-archive",
    "deb",
    "rpm",
    "nsis",
    "msi",
    "archive",
];

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ReleaseMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_version: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assets: Vec<ReleaseAsset>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ReleaseAsset {
    pub name: String,
    pub cid: String,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub targets: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executable: Option<String>,
}

impl ReleaseMeta {
    pub fn is_empty(&self) -> bool {
        self.tag.is_none()
            && self.channel.is_none()
            && self.notes.is_none()
            && self.published_at.is_none()
            && self.min_version.is_none()
            && self.assets.is_empty()
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(!self.is_empty(), "release metadata extension is empty");
        if let Some(tag) = &self.tag {
            ensure!(
                !tag.is_empty()
                    && tag.trim() == tag
                    && tag.len() <= 100
                    && !tag.chars().any(char::is_control)
                    && is_valid_release_version(tag),
                "invalid release metadata tag"
            );
        }
        if let Some(channel) = &self.channel {
            ensure!(channel.len() <= 64, "release channel is too long");
            safe_name(channel)?;
        }
        if let Some(notes) = &self.notes {
            ensure!(
                notes.len() <= MAX_NOTES_BYTES
                    && !notes
                        .chars()
                        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')),
                "invalid release notes"
            );
        }
        if let Some(published_at) = self.published_at {
            ensure!(published_at >= 0, "invalid release published_at timestamp");
        }
        if let Some(min_version) = &self.min_version {
            ensure!(
                !min_version.is_empty()
                    && min_version.trim() == min_version
                    && min_version.len() <= 100
                    && !min_version.chars().any(char::is_control)
                    && is_valid_release_version(min_version),
                "invalid release min_version"
            );
        }
        ensure!(
            self.assets.len() <= MAX_ASSETS,
            "too many release metadata assets"
        );
        let mut names = BTreeSet::new();
        for asset in &self.assets {
            asset.validate()?;
            ensure!(
                names.insert(asset.name.to_ascii_lowercase()),
                "duplicate release metadata asset: {}",
                asset.name
            );
        }
        Ok(())
    }
}

impl ReleaseAsset {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.name.contains('/') && self.name.trim() == self.name,
            "release asset name must be a single file name"
        );
        safe_path(&self.name)?;
        hashtree_core::Cid::parse(&self.cid)?;
        ensure!(
            self.size <= MAX_PACKAGE_BYTES,
            "release asset exceeds package size limit"
        );
        if let Some(kind) = &self.kind {
            ensure!(
                VALID_ASSET_KINDS.contains(&kind.as_str()),
                "unknown release asset kind: {kind}"
            );
        }
        ensure!(
            self.targets.len() <= MAX_TARGETS,
            "too many release asset targets"
        );
        let mut seen = BTreeSet::new();
        for target in &self.targets {
            safe_name(target)?;
            ensure!(seen.insert(target.as_str()), "duplicate asset target");
        }
        if let Some(executable) = &self.executable {
            safe_path(executable)?;
        }
        Ok(())
    }
}

/// Accept SemVer (`v?X.Y.Z...`) or calendar versions (`v?YYYY.M.D[.N]`).
pub fn is_valid_release_version(raw: &str) -> bool {
    let trimmed = raw.strip_prefix('v').unwrap_or(raw);
    if semver::Version::parse(trimmed).is_ok() {
        return true;
    }
    if let Some((base, revision)) = trimmed.rsplit_once('.')
        && let Ok(base) = semver::Version::parse(base)
        && (2000..=9999).contains(&base.major)
        && (1..=12).contains(&base.minor)
        && (1..=31).contains(&base.patch)
        && base.pre.is_empty()
        && base.build.is_empty()
        && !revision.is_empty()
        && !revision.starts_with('0')
        && revision.bytes().all(|b| b.is_ascii_digit())
        && revision.parse::<u64>().is_ok()
    {
        return true;
    }
    false
}

pub(super) fn parse(event: &Event) -> Result<Option<ReleaseMeta>> {
    let extensions: Vec<_> = event
        .tags
        .iter()
        .filter(|tag| {
            tag.as_slice()
                .first()
                .is_some_and(|name| name == RELEASE_META_TAG)
        })
        .collect();
    ensure!(
        extensions.len() <= 1,
        "duplicate release metadata extension"
    );
    let Some(tag) = extensions.first() else {
        return Ok(None);
    };
    let fields = tag.as_slice();
    ensure!(fields.len() == 2, "malformed release metadata extension");
    ensure!(
        fields[1].len() <= MAX_BYTES,
        "release metadata extension exceeds limit"
    );
    let meta: ReleaseMeta =
        serde_json::from_str(&fields[1]).context("invalid release metadata extension")?;
    meta.validate()?;
    Ok(Some(meta))
}

pub(super) fn encode(meta: &ReleaseMeta) -> Result<Tag> {
    meta.validate()?;
    let value = serde_json::to_string(meta)?;
    ensure!(
        value.len() <= MAX_BYTES,
        "release metadata extension exceeds limit"
    );
    Ok(Tag::parse([RELEASE_META_TAG, &value])?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_data() -> ReleaseData {
        ReleaseData {
            schema: "haps.release.v1".into(),
            package: PackageSpec {
                name: "example".into(),
                version: "1.2.3".parse().unwrap(),
                target: "aarch64-apple-darwin".into(),
                description: "Example".into(),
                commands: BTreeMap::from([("example".into(), "bin/example".into())]),
                dependencies: vec![],
                source: None,
                app: None,
                desktop: None,
            },
            manifest: "11".repeat(32),
        }
    }

    #[test]
    fn signed_release_meta_roundtrip_preserves_v1_content() -> Result<()> {
        let data = sample_data();
        let meta = ReleaseMeta {
            tag: Some("v2026.12.15.2".into()),
            channel: Some("stable".into()),
            notes: Some("Unified release notes\nLine 2".into()),
            published_at: Some(1_765_830_000),
            min_version: Some("2026.1.1".into()),
            assets: vec![ReleaseAsset {
                name: "example-v2026.12.15.2-macos-arm64.dmg".into(),
                cid: "22".repeat(32),
                size: 4096,
                kind: Some("archive".into()),
                targets: vec!["aarch64-apple-darwin".into()],
                executable: None,
            }],
        };
        let event = sign_release_with_meta(&Keys::generate(), &data, Some(&meta))?;
        let wire: ReleaseData = serde_json::from_str(&event.content)?;
        assert_eq!(wire.package, data.package);
        assert_eq!(wire.manifest, data.manifest);
        let verified = Release::verify(event)?;
        assert_eq!(verified.meta.as_ref(), Some(&meta));
        Ok(())
    }

    #[test]
    fn rejects_invalid_release_meta_extensions() {
        let data = sample_data();
        let keys = Keys::generate();
        let make = |tags: Vec<Vec<String>>| {
            EventBuilder::new(APP_KIND, serde_json::to_string(&data).unwrap())
                .tags(
                    std::iter::once(Tag::identifier(release_tag(&data.package)))
                        .chain(tags.into_iter().map(|t| Tag::parse(t).unwrap())),
                )
                .sign_with_keys(&keys)
                .unwrap()
        };
        let valid = serde_json::to_string(&ReleaseMeta {
            tag: Some("v1.2.3".into()),
            ..Default::default()
        })
        .unwrap();
        for tags in [
            vec![
                vec![RELEASE_META_TAG.into(), valid.clone()],
                vec![RELEASE_META_TAG.into(), valid.clone()],
            ],
            vec![vec![RELEASE_META_TAG.into()]],
            vec![vec![RELEASE_META_TAG.into(), valid.clone(), "extra".into()]],
            vec![vec![RELEASE_META_TAG.into(), "{}".into()]],
            vec![vec![RELEASE_META_TAG.into(), r#"{"tag":"not-a-ver"}"#.into()]],
            vec![vec![RELEASE_META_TAG.into(), r#"{"channel":"Bad/Chan"}"#.into()]],
            vec![vec![RELEASE_META_TAG.into(), r#"{"published_at":-1}"#.into()]],
            vec![vec![
                RELEASE_META_TAG.into(),
                r#"{"assets":[{"name":"../bad.dmg","cid":"1111111111111111111111111111111111111111111111111111111111111111","size":1}]}"#.into(),
            ]],
            vec![vec![
                RELEASE_META_TAG.into(),
                r#"{"assets":[{"name":"ok.dmg","cid":"bad","size":1}]}"#.into(),
            ]],
            vec![vec![
                RELEASE_META_TAG.into(),
                r#"{"assets":[{"name":"ok.dmg","cid":"1111111111111111111111111111111111111111111111111111111111111111","size":1,"kind":"bogus"}]}"#.into(),
            ]],
            vec![vec![RELEASE_META_TAG.into(), r#"{"unknown":1}"#.into()]],
        ] {
            assert!(Release::verify(make(tags)).is_err());
        }
    }
}
