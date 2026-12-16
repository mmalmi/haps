//! Release audit evidence. A review and a reproducible-build check are distinct.
use crate::progress::Progress;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{path::Path, process::Command};
mod failure;
pub mod repair;
pub use failure::{Disposition, Finding, RetainedAudit, retain_failed, retain_failed_release};

pub const REVIEW_SCOPE: &str = "Inspect the exact source, recipe, and direct/transitive runtime and build dependencies, including install hooks and build scripts. Read pinned dependency source independently; do not run npm install, builds, hooks, or project/dependency scripts during review. Check that downloads are content-pinned and verified before use. Record dependency versions, sources, findings, unreviewed parts, and OS/toolchain assumptions; a hash alone is not a code audit.";

/// Terminal summaries are bounded; the signed or retained report keeps the note.
pub fn summary(note: &str) -> String {
    let clean = note.split_whitespace().collect::<Vec<_>>().join(" ");
    let clean: String = clean.chars().filter(|c| !c.is_control()).collect();
    if clean.chars().count() <= 280 {
        return clean;
    }
    let prefix: String = clean.chars().take(280).collect();
    format!(
        "{}…",
        prefix
            .rsplit_once(' ')
            .map_or(prefix.as_str(), |(words, _)| words)
    )
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reviewer {
    pub agent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_model: Option<String>,
}

#[derive(Deserialize)]
pub struct Review {
    verdict: String,
    #[serde(default)]
    pub disposition: Option<Disposition>,
    pub note: String,
    pub reviewer: Reviewer,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AgentRepairResult {
    pub status: String,
    pub summary: String,
    pub reviewer: Reviewer,
}

#[derive(Clone, Debug, Serialize)]
pub struct LocalCheckResult {
    pub package: String,
    pub version: String,
    pub target: String,
    pub commit: String,
    pub recipe_sha256: String,
    pub note: String,
    pub reviewer: Reviewer,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub built_manifest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub staged_manifest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payload_match: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub schema: String,
    pub method: String,
    pub provenance: String,
    pub binary_match: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<Reviewer>,
    /// Exact reviewed recipe and the complete output manifest, including file modes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<BuildIdentity>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildIdentity {
    pub recipe_sha256: String,
    pub manifest: String,
}

pub fn recipe_sha256(recipe: &crate::build::Recipe) -> Result<String> {
    use sha2::{Digest, Sha256};
    Ok(hex::encode(Sha256::digest(serde_json::to_vec(recipe)?)))
}

pub fn local_build_metadata(recipe_hash: &str, manifest: &str) -> Result<semver::BuildMetadata> {
    use sha2::{Digest, Sha256};
    let build_id = hex::encode(Sha256::digest(format!("{recipe_hash}:{manifest}")));
    Ok(semver::BuildMetadata::new(&format!(
        "haps.{}",
        &build_id[..20]
    ))?)
}

/// A published local build retains the committed version plus an identifier
/// derived from the exact recipe and payload. No other metadata may differ.
pub fn recipe_matches_release(
    recipe: &crate::build::Recipe,
    release: &crate::model::Release,
) -> Result<bool> {
    if recipe.package == release.data.package {
        return Ok(true);
    }
    let mut package = recipe.package.clone();
    package.version.build = local_build_metadata(&recipe_sha256(recipe)?, &release.data.manifest)?;
    Ok(package == release.data.package)
}

fn runner() -> Command {
    let mut command =
        Command::new(std::env::var_os("HAPS_PYTHON").unwrap_or_else(|| "python3".into()));
    command.arg("-c").arg(include_str!("integrations/audit.py"));
    command
}

pub fn agents() -> Result<Vec<String>> {
    let output = runner()
        .arg("agents")
        .output()
        .context("agent detection needs Python 3")?;
    ensure!(output.status.success(), "agent detection failed");
    Ok(serde_json::from_slice(&output.stdout)?)
}

/// Propose commands from project instructions; this does not approve or execute them.
pub fn plan_build(
    source: &crate::build::SourceCheckout,
    package: &crate::model::PackageSpec,
    agent: &str,
    model: Option<&str>,
) -> Result<crate::build::Recipe> {
    ensure!(
        matches!(agent, "codex" | "claude"),
        "manual source builds need build instructions in haps.toml or --recipe-file FILE"
    );
    let (progress, _reporter) = Progress::stderr(true)?;
    progress.stage(format!("Reading project build instructions with {agent}"));
    let mut input = tempfile::NamedTempFile::new()?;
    std::io::Write::write_all(
        input.as_file_mut(),
        &serde_json::to_vec(&serde_json::json!({"package": package, "build": null}))?,
    )?;
    input.as_file().sync_all()?;
    let output = runner()
        .arg("plan")
        .arg(source.root())
        .arg(input.path())
        .arg(agent)
        .arg(model.unwrap_or(""))
        .output()
        .context("could not start build planning agent")?;
    ensure!(
        output.status.success(),
        "build planning incomplete: {}",
        String::from_utf8_lossy(&output.stderr)
            .trim()
            .escape_debug()
    );
    #[derive(Deserialize)]
    struct Plan {
        verdict: String,
        note: String,
        build: Option<Build>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Build {
        builder: crate::build::Builder,
        commands: Vec<Vec<String>>,
        artifacts: Vec<Artifact>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Artifact {
        destination: String,
        path: String,
    }
    let plan: Plan = serde_json::from_slice(&output.stdout).context("invalid build plan")?;
    ensure!(
        plan.verdict == "ready",
        "build instructions incomplete: {}",
        plan.note.escape_debug()
    );
    let build = plan
        .build
        .context("agent did not provide build instructions")?;
    let mut artifacts = std::collections::BTreeMap::new();
    for artifact in build.artifacts {
        ensure!(
            artifacts
                .insert(artifact.destination, artifact.path)
                .is_none(),
            "duplicate build artifact destination"
        );
    }
    source.ensure_pristine()?;
    Ok(crate::build::Recipe {
        package: package.clone(),
        build: crate::build::Steps {
            unavailable: None,
            builder: build.builder,
            commands: build.commands,
            artifacts,
        },
    })
}

/// A user-selected agent reviews a bounded source snapshot without executing it.
/// Manual reviewers inspect the checkout before confirming in the terminal.
pub fn review(
    checkout: &crate::build::Checkout,
    agent: &str,
    model: Option<&str>,
    interactive: bool,
) -> Result<Review> {
    let (progress, _reporter) = Progress::stderr(true)?;
    review_with_progress(checkout, agent, model, interactive, &progress, None)
}

pub fn review_repair(
    checkout: &crate::build::Checkout,
    agent: &str,
    model: Option<&str>,
    interactive: bool,
    repair: &repair::ReviewContext,
) -> Result<Review> {
    let (progress, _reporter) = Progress::stderr(true)?;
    review_with_progress(checkout, agent, model, interactive, &progress, Some(repair))
}

fn review_with_progress(
    checkout: &crate::build::Checkout,
    agent: &str,
    model: Option<&str>,
    interactive: bool,
    progress: &Progress,
    repair: Option<&repair::ReviewContext>,
) -> Result<Review> {
    progress.clear();
    let root = checkout.root();
    eprintln!("Audit source: {}", root.display());
    if let Some(repair) = repair {
        eprintln!("Repair review: {}", serde_json::to_string(repair)?);
        eprintln!(
            "Check the original findings are resolved and review the complete fork. Stop if it is unsafe or the evidence is incomplete."
        );
    }
    let review = if agent == "manual" {
        ensure!(model.is_none(), "a model applies only to an agent review");
        ensure!(
            interactive,
            "manual audits need a terminal; use haps attest --audited to record a completed review"
        );
        eprintln!("{REVIEW_SCOPE}");
        let passed = dialoguer::Confirm::new()
            .with_prompt(
                "Review this source and recipe. Pass the review and continue to the build?",
            )
            .default(false)
            .interact()?;
        ensure!(passed, "audit not approved; nothing installed");
        let note = dialoguer::Input::<String>::new()
            .with_prompt("What did you check?")
            .interact_text()?;
        Review {
            verdict: "pass".into(),
            disposition: Some(Disposition::None),
            note,
            reviewer: Reviewer {
                agent: "manual".into(),
                requested_model: None,
                reported_model: None,
            },
        }
    } else {
        ensure!(
            matches!(agent, "codex" | "claude"),
            "supported audit agents: codex, claude, manual"
        );
        eprintln!(
            "Reviewing with {agent}; source is sent to its configured service. A passing review permits a separate build step."
        );
        progress.stage(format!("Reviewing source with {agent}"));
        let mut input = tempfile::NamedTempFile::new()?;
        let mut packet = serde_json::to_value(&checkout.recipe)?;
        if let Some(repair) = repair {
            packet["repair_review"] = serde_json::to_value(repair)?;
        }
        std::io::Write::write_all(input.as_file_mut(), &serde_json::to_vec(&packet)?)?;
        input.as_file().sync_all()?;
        let output = runner()
            .arg("review")
            .arg(&root)
            .arg(input.path())
            .arg(agent)
            .arg(model.unwrap_or(""))
            .output()
            .context("could not start audit agent")?;
        ensure!(
            output.status.success(),
            "audit incomplete: {}",
            String::from_utf8_lossy(&output.stderr)
                .trim()
                .escape_debug()
        );
        let report: Review = serde_json::from_slice(&output.stdout)
            .context("agent returned an invalid audit report")?;
        ensure!(
            !report.note.trim().is_empty() && report.note.len() <= 4096,
            "audit needs a review note of at most 4096 bytes"
        );
        if report.verdict != "pass" {
            return Err(Finding {
                verdict: report.verdict,
                disposition: report.disposition,
                note: report.note,
            }
            .into());
        }
        report
    };
    ensure!(
        !review.note.trim().is_empty() && review.note.len() <= 4096,
        "audit needs a review note of at most 4096 bytes"
    );
    checkout.ensure_pristine()?;
    progress.clear();
    Ok(review)
}

/// Ask a user-selected coding agent to repair a prepared checkout after a failed audit.
/// This never commits, builds, or approves the result; a separate review_repair is required.
pub fn repair_with_agent(
    session: &repair::Session,
    agent: &str,
    model: Option<&str>,
) -> Result<AgentRepairResult> {
    ensure!(
        matches!(agent, "codex" | "claude"),
        "agent-driven repair supports codex or claude"
    );
    let repo = session.repo_dir();
    ensure!(repo.is_dir(), "repair checkout directory is missing");
    let (progress, _reporter) = Progress::stderr(true)?;
    progress.stage(format!("Repairing prepared checkout with {agent}"));
    let mut input = tempfile::NamedTempFile::new()?;
    let context = serde_json::json!({
        "package": session.failure.recipe.package,
        "original_recipe": session.failure.recipe,
        "suggested_version": session.suggested_next_version().to_string(),
        "prior_finding": session.failure.finding,
        "error": session.failure.error,
    });
    std::io::Write::write_all(input.as_file_mut(), &serde_json::to_vec(&context)?)?;
    input.as_file().sync_all()?;
    let output = runner()
        .arg("repair")
        .arg(&repo)
        .arg(input.path())
        .arg(agent)
        .arg(model.unwrap_or(""))
        .output()
        .context("could not start repair agent")?;
    progress.clear();
    ensure!(
        output.status.success(),
        "repair agent incomplete: {}",
        String::from_utf8_lossy(&output.stderr)
            .trim()
            .escape_debug()
    );
    let result: AgentRepairResult = serde_json::from_slice(&output.stdout)
        .context("repair agent returned an invalid report")?;
    ensure!(
        matches!(
            result.status.as_str(),
            "fixed" | "unrepairable" | "malicious"
        ),
        "invalid repair agent status"
    );
    ensure!(
        !result.summary.trim().is_empty()
            && result.summary.len() <= 1024
            && !result.summary.chars().any(char::is_control),
        "repair agent returned an invalid summary"
    );
    Ok(result)
}

/// Pre-release self-audit on a local Git project before publishing.
/// Runs the exact clean-clone review and optional sandboxed build consumers will perform.
#[allow(clippy::too_many_arguments)]
pub async fn check_local(
    home: &Path,
    project_root: &Path,
    package: Option<&str>,
    recipe_path: Option<&str>,
    payload: Option<&Path>,
    agent: &str,
    model: Option<&str>,
    interactive: bool,
    run_build: bool,
    execution: crate::build::sandbox::Execution,
) -> Result<LocalCheckResult> {
    if run_build {
        execution.preflight()?;
    }
    let root = project_root
        .canonicalize()
        .with_context(|| format!("project path does not exist: {}", project_root.display()))?;
    ensure!(root.is_dir(), "project path must be a directory");
    let status = crate::build::git()
        .current_dir(&root)
        .args(["status", "--porcelain"])
        .output()
        .context("project path must be a Git repository")?;
    ensure!(
        status.status.success(),
        "project path is not a Git repository: {}",
        String::from_utf8_lossy(&status.stderr).trim()
    );
    ensure!(
        status.stdout.is_empty(),
        "working tree has uncommitted changes; commit them before running haps audit check so the audited snapshot matches what consumers will fetch"
    );
    let head = crate::build::git()
        .current_dir(&root)
        .args(["rev-parse", "HEAD"])
        .output()
        .context("could not resolve Git HEAD commit")?;
    ensure!(
        head.status.success(),
        "could not resolve HEAD commit; create a commit first"
    );
    let rev = String::from_utf8(head.stdout)?.trim().to_owned();
    let url = reqwest::Url::from_directory_path(&root)
        .map_err(|()| anyhow::anyhow!("could not convert project path to a file:// URL"))?;
    let source = crate::model::SourceInfo {
        git: url.to_string(),
        rev: rev.clone(),
    };
    let (progress, _reporter) = Progress::stderr(true)?;
    progress.stage("Cloning committed HEAD for pre-release audit");
    let fetched = crate::build::SourceCheckout::fetch(source, &home.join("audits/work"))?;
    let recipe = fetched
        .recipe_for(recipe_path, package)?
        .context("no [build] recipe found in haps.toml or haps-build.toml; add [build] instructions so consumers can audit and reproduce releases")?;
    ensure!(
        recipe.build.unavailable.is_none(),
        "build recipe is marked unavailable ({}); consumers cannot automatically reproduce this release",
        recipe.build.unavailable.as_deref().unwrap_or("")
    );
    let checkout = crate::build::Checkout::with_recipe(fetched, recipe)?;
    let result = async {
        let recipe_hash = recipe_sha256(&checkout.recipe)?;
        let review = review_with_progress(&checkout, agent, model, interactive, &progress, None)?;
        let (built_manifest, staged_manifest, payload_match) = if run_build {
            if crate::security::enabled(home) {
                progress.stage("Scanning source before pre-release build");
                crate::security::scan_source(
                    home,
                    checkout
                        .recipe
                        .package
                        .source
                        .as_ref()
                        .context("source missing")?,
                    &checkout.root(),
                )?;
            }
            progress.stage("Building reviewed source in sandbox");
            progress.clear();
            let built_dir = checkout.execute_with(execution)?;
            progress.stage("Packing rebuilt payload");
            let temp_repo = crate::repository::Repository::local(
                checkout.root().parent().unwrap().join("check-build"),
            )?;
            let built = temp_repo
                .pack_payload(&checkout.recipe.package, &built_dir)
                .await?;
            let (staged, matched) = if let Some(payload_dir) = payload {
                progress.stage("Comparing rebuilt payload with staged payload");
                let staged_repo = crate::repository::Repository::local(
                    checkout.root().parent().unwrap().join("check-staged"),
                )?;
                let staged_cid = staged_repo
                    .pack_payload(&checkout.recipe.package, payload_dir)
                    .await?;
                let is_match = staged_cid == built;
                (Some(staged_cid), Some(is_match))
            } else {
                (None, None)
            };
            progress.clear();
            (Some(built), staged, matched)
        } else {
            (None, None, None)
        };
        Ok(LocalCheckResult {
            package: checkout.recipe.package.name.clone(),
            version: checkout.recipe.package.version.to_string(),
            target: checkout.recipe.package.target.clone(),
            commit: rev,
            recipe_sha256: recipe_hash,
            note: review.note,
            reviewer: review.reviewer,
            built_manifest,
            staged_manifest,
            payload_match,
        })
    }
    .await;
    result.map_err(|error| retain_failed(checkout, error))
}

pub async fn review_and_rebuild(
    home: &Path,
    release: &crate::model::Release,
    repository: &crate::repository::Repository,
    agent: &str,
    model: Option<&str>,
    interactive: bool,
    execution: crate::build::sandbox::Execution,
) -> Result<(Evidence, String)> {
    execution.preflight()?;
    let source = release.data.package.source.clone().context("this release has no pinned source; Audit and install cannot reproduce it. A reviewer can record an explicit audit with provenance instead")?;
    let (progress, _reporter) = Progress::stderr(true)?;
    progress.stage("Fetching pinned source for audit");
    let checkout = crate::build::Checkout::project_for(
        source.clone(),
        &home.join("audits/work"),
        Some(&release.data.package.name),
    )?;
    let result = async {
        ensure!(
            recipe_matches_release(&checkout.recipe, release)?,
            "source recipe does not describe the exact published package"
        );
        progress.stage("Checking published package manifest");
        let manifest: crate::model::Manifest = repository.json(&release.data.manifest).await?;
        manifest.validate(&release.data.package)?;
        let review = review_with_progress(&checkout, agent, model, interactive, &progress, None)?;
        let evidence = rebuild(
            home,
            release,
            &checkout,
            review.reviewer,
            &progress,
            execution,
        )
        .await?;
        Ok((evidence, review.note))
    }
    .await;
    result.map_err(|error| retain_failed_release(checkout, error, Some(release)))
}

async fn rebuild(
    home: &Path,
    release: &crate::model::Release,
    checkout: &crate::build::Checkout,
    reviewer: Reviewer,
    progress: &Progress,
    execution: crate::build::sandbox::Execution,
) -> Result<Evidence> {
    execution.preflight()?;
    if crate::security::enabled(home) {
        progress.stage("Scanning source before the audit build");
        let report = crate::security::scan_source(
            home,
            release
                .data
                .package
                .source
                .as_ref()
                .context("source missing")?,
            &checkout.root(),
        )?;
        crate::security::bind_report(home, release, report)?;
    }
    progress.stage("Rebuilding the audited source");
    progress.clear(); // Build commands own the terminal while they run.
    let payload = checkout.execute_with(execution)?;
    progress.stage("Comparing rebuilt files with the published package");
    let rebuilt_repo =
        crate::repository::Repository::local(checkout.root().parent().unwrap().join("comparison"))?;
    let rebuilt = rebuilt_repo
        .pack_payload_with_mode(
            &release.data.package,
            &payload,
            crate::repository::rebuild_mode(release)?,
        )
        .await?;
    let binary_match = rebuilt == release.data.manifest;
    progress.clear();
    eprintln!(
        "{}",
        if binary_match {
            "Rebuilt payload matches the published release."
        } else {
            "Published binary differs from the audited build; only the source review is recorded."
        }
    );
    Ok(Evidence {
        schema: "haps.audit.v1".into(),
        method: if binary_match {
            format!("{}-review-and-rebuild", reviewer.agent)
        } else {
            "source-review".into()
        },
        provenance: format!(
            "Reviewed pinned source {}; rebuilt with the committed recipe and local toolchain. {} Built payload manifest: {}. Publisher binary match: {binary_match}. Dependencies and toolchain are not independently verified.",
            release
                .data
                .package
                .source
                .as_ref()
                .context("source missing")?
                .rev,
            execution.description(),
            rebuilt
        ),
        binary_match,
        reviewer: Some(reviewer),
        build: Some(BuildIdentity {
            recipe_sha256: recipe_sha256(&checkout.recipe)?,
            manifest: rebuilt,
        }),
    })
}

/// A persistent, private checkout. Preparation never executes the build recipe.
pub fn prepare(home: &Path, release: &crate::model::Release) -> Result<std::path::PathBuf> {
    let source = release.data.package.source.clone().context("this release has no pinned source; record an explicit completed audit with provenance instead")?;
    let (progress, _reporter) = Progress::stderr(true)?;
    progress.stage("Fetching pinned source for audit");
    let checkout = crate::build::SourceCheckout::fetch(source, &home.join("audits/pending"))?;
    let directory = checkout
        .root()
        .parent()
        .context("checkout parent missing")?
        .to_owned();
    crate::model::atomic_write(
        &directory.join("release.json"),
        &serde_json::to_vec_pretty(&release.event)?,
    )?;
    Ok(checkout.keep())
}

fn source_fingerprint(
    root: &Path,
) -> Result<std::collections::BTreeMap<std::path::PathBuf, String>> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut files = std::collections::BTreeMap::new();
    let mut total_bytes = 0u64;
    let mut pending = vec![root.to_owned()];
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(directory)? {
            let path = entry?.path();
            let relative = path.strip_prefix(root)?;
            if relative == Path::new(".git") {
                continue;
            }
            let metadata = std::fs::symlink_metadata(&path)?;
            let value = if metadata.is_dir() {
                pending.push(path.clone());
                "directory".to_owned()
            } else if metadata.is_symlink() {
                format!("symlink:{:?}", std::fs::read_link(&path)?)
            } else {
                ensure!(metadata.is_file(), "unsupported file in prepared source");
                total_bytes = total_bytes
                    .checked_add(metadata.len())
                    .context("prepared source size overflow")?;
                ensure!(
                    total_bytes <= crate::model::MAX_PACKAGE_BYTES,
                    "prepared source exceeds size limit"
                );
                let mut file = std::fs::File::open(&path)?;
                let mut hash = Sha256::new();
                let mut buffer = [0_u8; 65536];
                let mut read_bytes = 0u64;
                loop {
                    let count = file.read(&mut buffer)?;
                    if count == 0 {
                        break;
                    }
                    read_bytes = read_bytes
                        .checked_add(count as u64)
                        .context("prepared source size overflow")?;
                    ensure!(
                        read_bytes <= metadata.len(),
                        "prepared source changed while hashing"
                    );
                    hash.update(&buffer[..count]);
                }
                #[cfg(unix)]
                let executable = {
                    use std::os::unix::fs::PermissionsExt;
                    metadata.permissions().mode() & 0o111 != 0
                };
                #[cfg(not(unix))]
                let executable = false;
                format!("file:{executable}:{}", hex::encode(hash.finalize()))
            };
            files.insert(relative.to_owned(), value);
            ensure!(files.len() <= 100_000, "too many source files");
        }
    }
    Ok(files)
}

/// Finish an external review by comparing to a fresh pinned checkout, so edited
/// Git configuration, hooks, or untracked files cannot become build inputs.
pub async fn finish(
    home: &Path,
    session: &str,
    note: &str,
    reviewer: Reviewer,
    execution: crate::build::sandbox::Execution,
) -> Result<(crate::model::Release, Evidence)> {
    ensure!(
        !session.is_empty()
            && session.len() <= 100
            && session
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
        "invalid audit session name"
    );
    ensure!(
        !note.trim().is_empty() && note.len() <= 4096,
        "audit needs a review note of at most 4096 bytes"
    );
    let directory = home.join("audits/pending").join(session);
    let release =
        crate::model::Release::verify(crate::model::read_json(&directory.join("release.json"))?)?;
    let source = release
        .data
        .package
        .source
        .clone()
        .context("pinned source missing")?;
    let (progress, _reporter) = Progress::stderr(true)?;
    progress.stage("Fetching pinned source for audit");
    let checkout = crate::build::SourceCheckout::fetch(source, &home.join("audits/work"))?;
    progress.stage("Checking prepared source has not changed");
    ensure!(
        source_fingerprint(&directory.join("repo"))? == source_fingerprint(&checkout.root())?,
        "prepared source has changed; start a new audit instead of approving different files"
    );
    let recipe = checkout
        .recipe_for(None, Some(&release.data.package.name))?
        .filter(|recipe| recipe.build.unavailable.is_none());
    let evidence = if let Some(recipe) = recipe {
        let checkout = crate::build::Checkout::with_recipe(checkout, recipe)?;
        ensure!(
            recipe_matches_release(&checkout.recipe, &release)?,
            "source recipe does not describe the exact published package"
        );
        rebuild(home, &release, &checkout, reviewer, &progress, execution).await?
    } else {
        Evidence {
            schema: "haps.audit.v1".into(),
            method: "source-review".into(),
            provenance: format!(
                "Reviewed pinned source {}. No build was executed; the published binary has not been verified or audited by this source review.",
                checkout.source.rev
            ),
            binary_match: false,
            reviewer: Some(reviewer),
            build: None,
        }
    };
    Ok((release, evidence))
}

impl Evidence {
    pub fn manual(provenance: String) -> Result<Self> {
        let value = Self {
            schema: "haps.audit.v1".into(),
            method: "explicit-review".into(),
            provenance,
            binary_match: false,
            reviewer: None,
            build: None,
        };
        value.validate()?;
        Ok(value)
    }

    pub fn validate(&self) -> Result<()> {
        if let Some(build) = &self.build {
            ensure!(
                build.recipe_sha256.len() == 64
                    && build
                        .recipe_sha256
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
                "invalid audited recipe hash"
            );
            hashtree_core::Cid::parse(&build.manifest)?;
        }
        if let Some(reviewer) = &self.reviewer {
            for value in std::iter::once(&reviewer.agent)
                .chain(reviewer.requested_model.iter())
                .chain(reviewer.reported_model.iter())
            {
                ensure!(
                    !value.trim().is_empty()
                        && !value.starts_with('-')
                        && value.len() <= 200
                        && !value.chars().any(char::is_control),
                    "invalid audit agent or model"
                );
            }
        }
        ensure!(self.schema == "haps.audit.v1", "unsupported audit evidence");
        ensure!(
            self.method != "source-review" || !self.binary_match,
            "source-only review cannot claim a binary match"
        );
        ensure!(
            !self.method.trim().is_empty() && self.method.len() <= 100,
            "audit method is required"
        );
        ensure!(
            !self.provenance.trim().is_empty() && self.provenance.len() <= 4096,
            "describe the audited artifact's provenance (including any unverified source-to-binary relationship)"
        );
        Ok(())
    }
}
