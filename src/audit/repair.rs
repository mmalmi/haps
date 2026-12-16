//! Optional repair sessions preserve failed evidence outside the editable source.
use crate::{
    audit::{Finding, recipe_sha256},
    build::{Checkout, Recipe, SourceCheckout},
    model::{Release, SourceInfo, atomic_write, read_json},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize)]
pub struct Failure {
    pub schema: String,
    pub error: String,
    pub recipe: Recipe,
    #[serde(default)]
    pub finding: Option<Finding>,
    #[serde(default)]
    pub release: Option<nostr::Event>,
}

#[derive(Serialize)]
pub struct ReviewContext {
    pub original_revision: String,
    pub original_recipe_sha256: String,
    pub original_release: Option<String>,
    pub prior_finding: String,
    pub summary: String,
}

impl ReviewContext {
    /// Only public identifiers and the explicitly supplied summary enter signed evidence.
    pub fn provenance(&self) -> String {
        format!(
            "Repair of source commit {} (recipe SHA-256 {}; upstream release {}). Repair summary: {}.",
            self.original_revision,
            self.original_recipe_sha256,
            self.original_release.as_deref().unwrap_or("not recorded"),
            self.summary
        )
    }
}

pub struct Session {
    pub directory: PathBuf,
    pub failure: Failure,
}

impl Session {
    pub fn load(home: &Path, name: &str) -> Result<Self> {
        session_name(name)?;
        let directory = home.join("audits/repairs").join(name);
        let failure = read_failure(&directory.join("audit-failure.json"))?;
        Ok(Self { directory, failure })
    }

    pub fn review_context(&self, summary: String) -> Result<ReviewContext> {
        ensure!(
            !summary.trim().is_empty()
                && summary.len() <= 1024
                && !summary.chars().any(char::is_control),
            "provide a public repair summary of 1–1024 bytes without control characters"
        );
        Ok(ReviewContext {
            original_revision: self.original_source()?.rev.clone(),
            original_recipe_sha256: recipe_sha256(&self.failure.recipe)?,
            original_release: self.failure.release.as_ref().map(|event| event.id.to_hex()),
            prior_finding: self.failure.finding.as_ref().map_or_else(
                || "The previous audit or build did not complete. Review all source and build inputs afresh; consult the retained local report separately.".into(),
                |finding| format!("{}: {}", finding.verdict, finding.note),
            ),
            summary,
        })
    }

    pub fn original_source(&self) -> Result<&SourceInfo> {
        self.failure
            .recipe
            .package
            .source
            .as_ref()
            .context("failed audit has no pinned source")
    }

    pub fn repo_dir(&self) -> PathBuf {
        self.directory.join("repo")
    }

    pub fn suggested_next_version(&self) -> semver::Version {
        let current = &self.failure.recipe.package.version;
        if !current.pre.is_empty() {
            semver::Version::new(current.major, current.minor, current.patch)
        } else {
            semver::Version::new(
                current.major,
                current.minor,
                current.patch.saturating_add(1),
            )
        }
    }

    pub fn default_htree_repo_name(&self) -> String {
        let base = self.failure.recipe.package.name.as_str();
        let candidate = format!("{base}-repair");
        if candidate.len() <= 100 {
            candidate
        } else {
            base.to_owned()
        }
    }

    pub fn has_changes(&self) -> Result<bool> {
        let output = crate::build::git()
            .current_dir(self.repo_dir())
            .args(["status", "--porcelain"])
            .output()
            .context("could not inspect repair checkout status")?;
        ensure!(
            output.status.success(),
            "git status failed in repair checkout"
        );
        Ok(!output.stdout.is_empty())
    }

    pub fn diff_stat(&self) -> Result<String> {
        let repo = self.repo_dir();
        let diff = crate::build::git()
            .current_dir(&repo)
            .args(["diff", "--stat", "--no-ext-diff"])
            .output()
            .context("could not inspect repair diff")?;
        ensure!(diff.status.success(), "git diff failed in repair checkout");
        let untracked = crate::build::git()
            .current_dir(&repo)
            .args(["ls-files", "--others", "--exclude-standard"])
            .output()
            .context("could not inspect new files in repair checkout")?;
        ensure!(
            untracked.status.success(),
            "git ls-files failed in repair checkout"
        );
        let mut out = String::from_utf8_lossy(&diff.stdout).trim().to_owned();
        let new_files = String::from_utf8_lossy(&untracked.stdout).trim().to_owned();
        if !new_files.is_empty() {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str("New files:\n");
            for line in new_files.lines() {
                out.push_str("  + ");
                out.push_str(line);
                out.push('\n');
            }
        }
        Ok(out.trim().to_owned())
    }

    pub fn commit_changes(&self, branch: &str, message: &str) -> Result<String> {
        ensure!(
            !branch.is_empty()
                && branch.len() <= 100
                && !branch.starts_with('-')
                && !branch.starts_with('/')
                && !branch.ends_with('/')
                && !branch.contains("..")
                && branch
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'/' | b'.')),
            "invalid repair branch name"
        );
        ensure!(
            !message.trim().is_empty()
                && message.len() <= 1024
                && !message.chars().any(char::is_control),
            "invalid repair commit message"
        );
        let repo = self.repo_dir();
        let checkout = crate::build::git()
            .current_dir(&repo)
            .args(["checkout", "-B", branch])
            .output()
            .context("could not switch repair branch")?;
        ensure!(
            checkout.status.success(),
            "git checkout failed: {}",
            String::from_utf8_lossy(&checkout.stderr).trim()
        );
        let add = crate::build::git()
            .current_dir(&repo)
            .args(["add", "-A"])
            .output()
            .context("could not stage repair changes")?;
        ensure!(
            add.status.success(),
            "git add failed: {}",
            String::from_utf8_lossy(&add.stderr).trim()
        );
        let staged = crate::build::git()
            .current_dir(&repo)
            .args(["diff", "--cached", "--quiet", "--no-ext-diff"])
            .output()?;
        ensure!(
            staged.status.code() == Some(1),
            "repair made no changes to commit"
        );
        let commit = crate::build::git()
            .current_dir(&repo)
            .args([
                "-c",
                "user.name=Haps Repair",
                "-c",
                "user.email=haps-repair@invalid",
                "commit",
                "-m",
                message,
            ])
            .output()
            .context("could not commit repair changes")?;
        ensure!(
            commit.status.success(),
            "git commit failed: {}",
            String::from_utf8_lossy(&commit.stderr).trim()
        );
        let rev = crate::build::git()
            .current_dir(&repo)
            .args(["rev-parse", "HEAD"])
            .output()
            .context("could not read committed repair revision")?;
        ensure!(rev.status.success(), "git rev-parse HEAD failed");
        Ok(String::from_utf8(rev.stdout)?.trim().to_owned())
    }

    pub fn push_htree_fork(&self, fork_url: &str, branch: &str, rev: &str) -> Result<()> {
        validate_public_htree_url(fork_url)?;
        let mut push = crate::build::git();
        crate::helpers::configure_git_publisher(&mut push)?;
        let branch_ref = format!("HEAD:refs/heads/{branch}");
        let tag_ref = format!("{rev}:refs/tags/haps-source/{rev}");
        let output = push
            .current_dir(self.repo_dir())
            .args(["push", "--", fork_url, &branch_ref, &tag_ref])
            .output()
            .context("could not push repair fork to Hashtree")?;
        ensure!(
            output.status.success(),
            "Hashtree fork push failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
        Ok(())
    }

    pub fn open_htree_pr(
        &self,
        upstream_url: &str,
        fork_url: &str,
        branch: &str,
        title: &str,
        description: &str,
    ) -> Result<String> {
        validate_public_htree_url(upstream_url)?;
        validate_public_htree_url(fork_url)?;
        let htree = crate::helpers::find("htree").context(
            "opening a Hashtree pull request requires htree on PATH or in the Haps bundle",
        )?;
        let output = std::process::Command::new(htree)
            .current_dir(self.repo_dir())
            .args([
                "pr",
                "create",
                upstream_url,
                "--title",
                title,
                "--description",
                description,
                "--branch",
                branch,
                "--clone-url",
                fork_url,
            ])
            .output()
            .context("could not run htree pr create")?;
        ensure!(
            output.status.success(),
            "htree pr create failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    /// Check a freshly fetched, committed fork before any review or execution.
    pub fn validate_fork(&self, checkout: &Checkout) -> Result<()> {
        let original = self.original_source()?;
        let package = &checkout.recipe.package;
        let source = package
            .source
            .as_ref()
            .context("fork has no pinned source")?;
        ensure!(
            package.name == self.failure.recipe.package.name,
            "repair must keep the original package name"
        );
        ensure!(
            package.target == self.failure.recipe.package.target,
            "repair must keep the original target"
        );
        ensure!(
            package
                .version
                .cmp_precedence(&self.failure.recipe.package.version)
                .is_gt(),
            "repair needs a newer package version; commit a version bump in the fork manifest"
        );
        ensure!(
            !source.rev.eq_ignore_ascii_case(&original.rev),
            "repair must use a new committed revision"
        );
        let ancestor = crate::build::git()
            .current_dir(checkout.root())
            .args(["merge-base", "--is-ancestor", &original.rev, &source.rev])
            .output()?;
        ensure!(
            ancestor.status.success(),
            "fork must contain the audited commit in its history"
        );
        let diff = crate::build::git()
            .current_dir(checkout.root())
            .args([
                "diff",
                "--quiet",
                "--no-ext-diff",
                &original.rev,
                &source.rev,
                "--",
            ])
            .output()?;
        ensure!(
            diff.status.code() == Some(1),
            "repair must change the audited source tree"
        );
        checkout.ensure_pristine()
    }
}

pub fn session_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= 100
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
        "invalid repair session or build name"
    );
    Ok(())
}

fn read_failure(path: &Path) -> Result<Failure> {
    let failure: Failure = read_json(path)?;
    ensure!(
        failure.schema == "haps.failed-audit.v1",
        "unsupported failed audit report"
    );
    failure.recipe.package.validate()?;
    let source = failure
        .recipe
        .package
        .source
        .as_ref()
        .context("failed audit has no pinned source")?;
    source.validate()?;
    if let Some(finding) = &failure.finding {
        ensure!(
            finding.note.len() <= 4096 && finding.verdict.len() <= 100,
            "invalid retained finding"
        );
    }
    if let Some(event) = &failure.release {
        let release = Release::verify(event.clone())?;
        ensure!(
            release.data.package.source.as_ref() == Some(source),
            "failed report's source differs from its signed release"
        );
    }
    Ok(failure)
}

pub fn prepare(home: &Path, failed: &Path) -> Result<PathBuf> {
    let report = if failed.is_dir() {
        failed.join("audit-failure.json")
    } else {
        failed.to_owned()
    };
    let failure = read_failure(&report)?;
    let source = failure
        .recipe
        .package
        .source
        .clone()
        .context("failed audit has no pinned source")?;
    let checkout = SourceCheckout::fetch(source, &home.join("audits/repairs"))?;
    let directory = checkout
        .root()
        .parent()
        .context("checkout parent missing")?
        .to_owned();
    atomic_write(
        &directory.join("audit-failure.json"),
        &serde_json::to_vec_pretty(&failure)?,
    )?;
    atomic_write(
        &directory.join("original-recipe.toml"),
        toml::to_string_pretty(&failure.recipe)?.as_bytes(),
    )?;
    Ok(checkout.keep())
}

/// Local source URLs must never be advertised as a shareable repair.
pub fn require_shareable(release: &Release) -> Result<()> {
    let source = release
        .data
        .package
        .source
        .as_ref()
        .context("repair has no pinned source")?;
    source.validate()?;
    ensure!(
        (source.git.starts_with("https://") || source.git.starts_with("htree://"))
            && !source.git.starts_with("htree://self/"),
        "publish the fork source first, then rebuild with its public https:// or htree://npub.../ URL and exact commit; local source paths cannot be published"
    );
    Ok(())
}

pub fn validate_public_htree_url(url: &str) -> Result<()> {
    let parsed = reqwest::Url::parse(url).context("invalid Hashtree URL")?;
    ensure!(parsed.scheme() == "htree", "expected an htree:// URL");
    let host = parsed
        .host_str()
        .context("Hashtree URL is missing npub host")?;
    ensure!(
        !host.eq_ignore_ascii_case("self"),
        "use an explicit htree://npub1.../<repo> URL instead of htree://self/"
    );
    nostr::PublicKey::parse(host)
        .context("Hashtree URL host must be a valid npub or public key")?;
    ensure!(
        !parsed.path().trim_matches('/').is_empty(),
        "Hashtree URL is missing repository name"
    );
    Ok(())
}

pub fn htree_user_npub() -> Result<String> {
    let htree = crate::helpers::find("htree")
        .context("Hashtree operations require htree on PATH or in the Haps bundle")?;
    let output = std::process::Command::new(htree)
        .arg("user")
        .output()
        .context("could not run htree user")?;
    ensure!(
        output.status.success(),
        "htree user failed: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let token = stdout
        .split_whitespace()
        .find(|word| word.starts_with("npub1"))
        .context("could not find an npub in `htree user` output")?;
    nostr::PublicKey::parse(token).context("invalid npub from `htree user`")?;
    Ok(token.to_owned())
}
