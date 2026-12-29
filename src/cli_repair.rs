//! Repair publication is explicit and limited to one freshly reviewed build.
use crate::*;
use haps::audit::repair::{self, Session};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ready {
    attempt: String,
    release: String,
}

fn select_coding_agent(
    explicit: Option<&str>,
    config_default: Option<&str>,
    interactive: bool,
) -> Result<String> {
    if let Some(agent) = explicit {
        ensure!(
            matches!(agent, "codex" | "claude"),
            "agent-driven repair supports codex or claude"
        );
        return Ok(agent.to_owned());
    }
    if let Some(agent) = config_default
        && matches!(agent, "codex" | "claude")
    {
        return Ok(agent.to_owned());
    }
    let available: Vec<_> = haps::audit::agents()
        .unwrap_or_default()
        .into_iter()
        .filter(|agent| matches!(agent.as_str(), "codex" | "claude"))
        .collect();
    ensure!(
        !available.is_empty(),
        "agent-driven repair requires Codex or Claude Code on PATH"
    );
    if available.len() == 1 || !interactive {
        return Ok(available[0].clone());
    }
    let labels: Vec<_> = available
        .iter()
        .map(|agent| format!("Repair with {agent}"))
        .collect();
    let choice = dialoguer::Select::new()
        .with_prompt("Choose coding agent for repair")
        .items(&labels)
        .default(0)
        .interact_opt()?
        .context("repair cancelled")?;
    Ok(available[choice].clone())
}

fn resolve_htree_fork_url(spec: &str) -> Result<String> {
    if spec.starts_with("htree://") {
        repair::validate_public_htree_url(spec)?;
        return Ok(spec.to_owned());
    }
    safe_name(spec)?;
    let npub = repair::htree_user_npub()?;
    Ok(format!("htree://{npub}/{spec}"))
}

fn default_repair_branch(session_name: &str) -> String {
    let short: String = session_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(24)
        .collect();
    format!("haps-repair-{short}")
}

#[allow(clippy::too_many_arguments)]
async fn build_fork(
    home: &Path,
    config: &mut Config,
    trust: &mut Trust,
    session: &Session,
    repository: String,
    rev: String,
    note: String,
    audit_agent: Option<String>,
    audit_model: Option<String>,
    build_execution: BuildExecutionArgs,
    non_interactive: bool,
) -> Result<Candidate> {
    // A failed new attempt must not leave an older build selected for publication.
    // Its catalog and receipt remain in builds/ for inspection.
    atomic_write(&session.directory.join("ready.json"), b"null")?;
    let review = session.review_context(note)?;
    build_execution.execution().preflight()?;
    let source = haps::build::SourceCheckout::fetch(
        SourceInfo {
            git: repository,
            rev,
        },
        &home.join("audits/work"),
    )?;
    let recipe = source
        .recipe_for(None, Some(&session.failure.recipe.package.name))?
        .context(
            "commit build instructions in the fork's haps.toml or haps-build.toml before rebuilding",
        )?;
    let checkout = haps::build::Checkout::with_recipe(source, recipe)?;
    session.validate_fork(&checkout)?;
    let attempts = session.directory.join("builds");
    fs::create_dir_all(&attempts)?;
    let attempt = tempfile::Builder::new()
        .prefix("build-")
        .tempdir_in(&attempts)?
        .keep();
    let repair = cli_source::RepairBuild {
        catalog: attempt.join("catalog"),
        review,
    };
    let options = AuditReviewArgs {
        audit_agent,
        audit_model,
        publish_audit: Some(false),
        build_execution,
    };
    let candidate = cli_source::build_repair(
        home,
        config,
        trust,
        checkout,
        &options,
        non_interactive,
        &repair,
    )
    .await?;
    let ready = Ready {
        attempt: attempt
            .file_name()
            .context("build name missing")?
            .to_string_lossy()
            .into_owned(),
        release: candidate.release.event.id.to_hex(),
    };
    let bytes = serde_json::to_vec_pretty(&ready)?;
    atomic_write(&attempt.join("ready.json"), &bytes)?;
    atomic_write(&session.directory.join("ready.json"), &bytes)?;
    Ok(candidate)
}

async fn publish_session_locked(
    home: &Path,
    config: &mut Config,
    trust: &mut Trust,
    session: &Session,
    name: &str,
) -> Result<()> {
    safe_name(name)?;
    let ready: Option<Ready> = read_json(&session.directory.join("ready.json"))
        .context("no completed repair build; run haps audit repair build first")?;
    let ready = ready
        .context("latest repair attempt did not complete; review and rebuild before publishing")?;
    repair::session_name(&ready.attempt)?;
    let path = session
        .directory
        .join("builds")
        .join(&ready.attempt)
        .join("catalog");
    let keys = own_keys(home, config)?;
    let repo = Repository::local(path.clone())?;
    let snapshot = repo.catalog(&keys.public_key().to_hex()).await?;
    let releases = repo.releases(&snapshot).await?;
    ensure!(
        releases.len() == 1,
        "repair publication must contain exactly one reviewed release"
    );
    let release = &releases[0];
    ensure!(
        release.event.id.to_hex() == ready.release && release.event.pubkey == keys.public_key(),
        "repair release differs from the completed build or current publisher"
    );
    repair::require_shareable(release)?;
    *trust = load_trust(home, config)?;
    let audit = trust
        .audits(release)
        .into_iter()
        .find(|event| event.pubkey == keys.public_key())
        .context(
            "repair no longer has a passing local audit; review and rebuild before publishing",
        )?
        .clone();
    let evidence = haps::trust::parse_audit(&audit)?;
    ensure!(
        evidence
            .build
            .as_ref()
            .is_some_and(|build| build.manifest == release.data.manifest),
        "repair audit does not cover this payload"
    );
    ensure!(
        trust.warnings(release).is_empty(),
        "repair has an active trusted warning; resolve it before publishing"
    );
    let discovery = refresh_publisher_listings(home, config, &keys).await?;
    let mut events = haps::event_catalog::package_events_from_discovery(
        &discovery,
        home,
        &path,
        &keys,
        Some(name),
        &std::env::current_dir()?,
    )
    .await?;
    events.push(audit);
    discovery.queue(&events)?;
    discovery.ingest(events.clone()).await?;
    flush_discovery(home, &discovery, &events).await?;
    println!(
        "Published repaired package {} {}",
        release.identity(),
        release.data.package.version
    );
    println!(
        "Readers still need their own trusted audit; your publisher self-review does not count for others."
    );
    Ok(())
}

fn pr_details(session: &Session, summary: &str) -> Result<(String, String)> {
    let pkg = &session.failure.recipe.package;
    let orig_rev = &session.original_source()?.rev;
    let title = format!("Fix Haps audit findings for {}", pkg.name);
    let description = format!(
        "Repair for {} {} (audited commit {}).\n\nSummary: {}",
        pkg.name, pkg.version, orig_rev, summary
    );
    Ok((title, description))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn interactive_repair<'a>(
    home: &'a Path,
    config: &'a mut Config,
    trust: &'a mut Trust,
    release: &'a Release,
    report_path: &'a Path,
    review_args: &'a AuditReviewArgs,
    non_interactive: bool,
) -> BoxFuture<'a, Result<Option<Candidate>>> {
    Box::pin(async move {
        interactive_repair_inner(
            home,
            config,
            trust,
            release,
            report_path,
            review_args,
            non_interactive,
        )
        .await
    })
}

#[allow(clippy::too_many_arguments)]
async fn interactive_repair_inner(
    home: &Path,
    config: &mut Config,
    trust: &mut Trust,
    release: &Release,
    report_path: &Path,
    review_args: &AuditReviewArgs,
    non_interactive: bool,
) -> Result<Option<Candidate>> {
    let directory = repair::prepare(home, report_path)?;
    let session_name = directory
        .file_name()
        .context("repair session missing")?
        .to_string_lossy()
        .into_owned();
    let session = Session::load(home, &session_name)?;
    let _guard = lock(&session.directory.join("repair.lock"))?;
    eprintln!("Repair session: {session_name}");
    eprintln!("Editable source: {}", session.repo_dir().display());
    let agent = match select_coding_agent(
        review_args
            .audit_agent
            .as_deref()
            .filter(|a| matches!(*a, "codex" | "claude")),
        config.audit.agent.as_deref(),
        true,
    ) {
        Ok(agent) => agent,
        Err(err) => {
            eprintln!("{err:#}");
            eprintln!(
                "Edit the prepared checkout manually, commit a version bump, and run: haps audit repair build {session_name} --repository FORK_URL --rev FULL_COMMIT --note \"What was fixed\""
            );
            return Ok(None);
        }
    };
    if !dialoguer::Confirm::new()
        .with_prompt(format!(
            "Run {agent} with write access to {} to attempt a fix?",
            session.repo_dir().display()
        ))
        .default(false)
        .interact()?
    {
        eprintln!(
            "Repair agent skipped. Prepared checkout kept at {}",
            session.repo_dir().display()
        );
        return Ok(None);
    }
    let model = review_args
        .audit_model
        .as_deref()
        .or(config.audit.model.as_deref());
    let repaired = haps::audit::repair_with_agent(&session, &agent, model)?;
    if repaired.status != "fixed" {
        let disposition = if repaired.status == "malicious" {
            haps::audit::Disposition::Malicious
        } else {
            haps::audit::Disposition::Unrepairable
        };
        let finding = haps::audit::Finding {
            verdict: "block".into(),
            disposition: Some(disposition),
            note: repaired.summary.clone(),
        };
        eprintln!(
            "Repair agent classified {} {} as {}: {}",
            release.data.package.name,
            release.data.package.version,
            repaired.status,
            terminal_text(&repaired.summary)
        );
        eprintln!("Nothing was committed, built, or installed.");
        if let Err(err) =
            cli_audit::offer_warning_finding(home, config, trust, release, &finding, true).await
        {
            eprintln!("Warning publication did not complete: {err:#}");
        }
        return Ok(None);
    }
    ensure!(
        session.has_changes()?,
        "repair agent reported fixed, but made no changes in the checkout"
    );
    let diff = session.diff_stat()?;
    eprintln!("Repair summary: {}", terminal_text(&repaired.summary));
    if !diff.is_empty() {
        eprintln!("Changed files:\n{diff}");
    }
    if !dialoguer::Confirm::new()
        .with_prompt("Commit this repair and run a separate read-only audit and build?")
        .default(false)
        .interact()?
    {
        eprintln!(
            "Repair not committed. Inspect or edit {}",
            session.repo_dir().display()
        );
        return Ok(None);
    }
    let branch = default_repair_branch(&session_name);
    let rev = session.commit_changes(&branch, &repaired.summary)?;
    let mut repository = reqwest::Url::from_directory_path(session.repo_dir())
        .map_err(|()| anyhow::anyhow!("could not convert repair directory to file:// URL"))?
        .to_string();
    let mut pushed_public = false;
    if haps::helpers::find("git-remote-htree").is_some()
        && let Ok(npub) = repair::htree_user_npub()
    {
        let default_repo = session.default_htree_repo_name();
        let fork_url = format!("htree://{npub}/{default_repo}");
        if dialoguer::Confirm::new()
            .with_prompt(format!("Push repaired fork to {fork_url}?"))
            .default(false)
            .interact()?
        {
            session.push_htree_fork(&fork_url, &branch, &rev)?;
            eprintln!("Pushed fork to {fork_url} (branch {branch}, commit {rev}).");
            repository = fork_url.clone();
            pushed_public = true;
            let upstream = session.original_source()?.git.clone();
            if upstream.starts_with("htree://")
                && dialoguer::Confirm::new()
                    .with_prompt(format!(
                        "Open a pull request against {upstream} via `htree pr create`?"
                    ))
                    .default(false)
                    .interact()?
            {
                let (title, description) = pr_details(&session, &repaired.summary)?;
                match session.open_htree_pr(&upstream, &fork_url, &branch, &title, &description) {
                    Ok(output) => {
                        if !output.is_empty() {
                            eprintln!("{output}");
                        } else {
                            eprintln!("Pull request created against {upstream}.");
                        }
                    }
                    Err(err) => eprintln!("Pull request creation did not complete: {err:#}"),
                }
            }
        }
    }
    let candidate = build_fork(
        home,
        config,
        trust,
        &session,
        repository,
        rev,
        repaired.summary,
        review_args.audit_agent.clone().or(Some(agent)),
        review_args.audit_model.clone(),
        review_args.build_execution.clone(),
        non_interactive,
    )
    .await?;
    eprintln!(
        "Re-audited and built repaired {} {}",
        candidate.release.identity(),
        candidate.release.data.package.version
    );
    let install_now = dialoguer::Confirm::new()
        .with_prompt("Install this repaired local build now?")
        .default(true)
        .interact()?;
    if pushed_public
        && dialoguer::Confirm::new()
            .with_prompt("Publish this repaired package under your Haps key?")
            .default(false)
            .interact()?
    {
        let default_name = session.failure.recipe.package.name.clone();
        let pub_name = dialoguer::Input::<String>::new()
            .with_prompt("Hashtree publication name")
            .default(default_name)
            .interact_text()?;
        publish_session_locked(home, config, trust, &session, &pub_name).await?;
    }
    Ok(install_now.then_some(candidate))
}

pub(super) fn run<'a>(
    home: &'a Path,
    config: &'a mut Config,
    trust: &'a mut Trust,
    installation: &'a Installation,
    action: RepairAction,
    non_interactive: bool,
) -> BoxFuture<'a, Result<()>> {
    Box::pin(
        async move { run_inner(home, config, trust, installation, action, non_interactive).await },
    )
}

async fn run_inner(
    home: &Path,
    config: &mut Config,
    trust: &mut Trust,
    installation: &Installation,
    action: RepairAction,
    non_interactive: bool,
) -> Result<()> {
    match action {
        RepairAction::Prepare(RepairPrepareArgs { failed }) => {
            let directory = repair::prepare(home, &failed)?;
            let session = directory
                .file_name()
                .context("repair session missing")?
                .to_string_lossy();
            println!("Repair session: {session}");
            println!("Editable source: {}", directory.join("repo").display());
            println!(
                "Original findings: {}",
                directory.join("audit-failure.json").display()
            );
            println!(
                "Original build recipe: {}",
                directory.join("original-recipe.toml").display()
            );
            println!(
                "Nothing built, installed, or published. Stop here if the package is not worth repairing."
            );
            println!(
                "If proceeding, either run `haps audit repair fix {session}` to attempt an agent-assisted repair, or fix the source manually, commit a newer package version and build instructions in haps.toml, and publish the fork source to your own repository. Keep the audited commit in its history."
            );
            println!(
                "Then run: haps audit repair build {session} --repository FORK_URL --rev FULL_COMMIT --note \"What was fixed\" --audit-agent codex"
            );
        }
        RepairAction::Fix(args) => {
            let RepairFixArgs {
                session: session_name,
                agent,
                model,
                note,
                audit_agent,
                audit_model,
                force,
                share:
                    RepairFixShareArgs {
                        branch,
                        push_htree,
                        open_pr,
                        install,
                        publish,
                    },
                build_execution,
            } = *args;
            let interactive = is_interactive(non_interactive);
            let session = Session::load(home, &session_name)?;
            let _guard = lock(&session.directory.join("repair.lock"))?;
            if !force
                && session
                    .failure
                    .finding
                    .as_ref()
                    .is_some_and(haps::audit::Finding::is_beyond_repair)
            {
                anyhow::bail!(
                    "audit classified this package as malicious or beyond repair; refusing automated repair (stop using it and consider publishing a warning, or pass --force only if you explicitly choose to override)"
                );
            }
            let coding_agent =
                select_coding_agent(agent.as_deref(), config.audit.agent.as_deref(), interactive)?;
            let repair_model = model.as_deref().or(config.audit.model.as_deref());
            let repaired = haps::audit::repair_with_agent(&session, &coding_agent, repair_model)?;
            if repaired.status != "fixed" {
                let disposition = if repaired.status == "malicious" {
                    haps::audit::Disposition::Malicious
                } else {
                    haps::audit::Disposition::Unrepairable
                };
                let finding = haps::audit::Finding {
                    verdict: "block".into(),
                    disposition: Some(disposition),
                    note: repaired.summary.clone(),
                };
                if interactive
                    && let Some(event) = &session.failure.release
                    && let Ok(release) = Release::verify(event.clone())
                {
                    let _ = cli_audit::offer_warning_finding(
                        home, config, trust, &release, &finding, true,
                    )
                    .await;
                }
                return Err(finding.into());
            }
            ensure!(
                session.has_changes()?,
                "repair agent reported fixed, but made no changes in the checkout"
            );
            let summary = note.unwrap_or(repaired.summary);
            let diff = session.diff_stat()?;
            if !diff.is_empty() {
                eprintln!("Repair diff:\n{diff}");
            }
            let branch = branch.unwrap_or_else(|| default_repair_branch(&session_name));
            let rev = session.commit_changes(&branch, &summary)?;
            let repository = if let Some(spec) = &push_htree {
                let fork_url = resolve_htree_fork_url(spec)?;
                session.push_htree_fork(&fork_url, &branch, &rev)?;
                println!("Pushed repair fork to {fork_url} (branch {branch}, commit {rev})");
                if open_pr {
                    let upstream = session.original_source()?.git.clone();
                    if upstream.starts_with("htree://") {
                        let (title, description) = pr_details(&session, &summary)?;
                        let pr_out = session.open_htree_pr(
                            &upstream,
                            &fork_url,
                            &branch,
                            &title,
                            &description,
                        )?;
                        if !pr_out.is_empty() {
                            println!("{pr_out}");
                        } else {
                            println!("Opened pull request against {upstream}");
                        }
                    } else {
                        eprintln!(
                            "Upstream {upstream} is not an htree:// repository; skipped `htree pr create`. Fork is at {fork_url} ({branch} @ {rev})."
                        );
                    }
                }
                fork_url
            } else {
                reqwest::Url::from_directory_path(session.repo_dir())
                    .map_err(|()| {
                        anyhow::anyhow!("could not convert repair directory to file:// URL")
                    })?
                    .to_string()
            };
            let review_agent = audit_agent.or(Some(coding_agent));
            let candidate = build_fork(
                home,
                config,
                trust,
                &session,
                repository,
                rev,
                summary,
                review_agent,
                audit_model.or(model),
                build_execution.clone(),
                non_interactive,
            )
            .await?;
            println!(
                "Reviewed and built {} {}",
                candidate.release.identity(),
                candidate.release.data.package.version
            );
            println!("Release: {}", candidate.release.event.id);
            if install {
                let review_opts = AuditReviewArgs {
                    audit_agent: None,
                    audit_model: None,
                    publish_audit: Some(false),
                    build_execution,
                };
                install_authorized_candidate(
                    home,
                    config,
                    trust,
                    installation,
                    &candidate,
                    AuditOptions {
                        requested: false,
                        review: &review_opts,
                        non_interactive,
                        allow_untrusted: true,
                        allow_warnings: false,
                        allow_unaudited: false,
                        inherit_unaudited: false,
                        minimum: 1,
                    },
                    false,
                    &[],
                    None,
                    false,
                )
                .await?;
                print_installed(
                    installation,
                    &candidate.release,
                    trust,
                    &config.aliases,
                    false,
                )?;
            } else {
                println!(
                    "Install locally: haps install {} --version {}",
                    candidate.release.identity(),
                    candidate.release.data.package.version
                );
            }
            if let Some(pub_name) = publish {
                publish_session_locked(home, config, trust, &session, &pub_name).await?;
            } else if !install {
                println!(
                    "Nothing installed or published. Test the repaired application before sharing."
                );
                println!(
                    "Publish explicitly: haps audit repair publish {session_name} --name YOUR_PUBLICATION_NAME"
                );
            }
        }
        RepairAction::Build(args) => {
            let RepairBuildArgs {
                session,
                repository,
                rev,
                note,
                audit_agent,
                audit_model,
                build_execution,
            } = *args;
            let session = Session::load(home, &session)?;
            let _guard = lock(&session.directory.join("repair.lock"))?;
            let candidate = build_fork(
                home,
                config,
                trust,
                &session,
                repository,
                rev,
                note,
                audit_agent,
                audit_model,
                build_execution,
                non_interactive,
            )
            .await?;
            let name = session
                .directory
                .file_name()
                .context("session name missing")?
                .to_string_lossy();
            println!(
                "Reviewed and built {} {}",
                candidate.release.identity(),
                candidate.release.data.package.version
            );
            println!("Release: {}", candidate.release.event.id);
            println!(
                "Nothing installed or published. Test the repaired application before sharing."
            );
            println!(
                "Install locally: haps install {} --version {}",
                candidate.release.identity(),
                candidate.release.data.package.version
            );
            println!(
                "Publish explicitly: haps audit repair publish {name} --name YOUR_PUBLICATION_NAME"
            );
        }
        RepairAction::Publish(RepairPublishArgs { session, name }) => {
            let session = Session::load(home, &session)?;
            let _guard = lock(&session.directory.join("repair.lock"))?;
            publish_session_locked(home, config, trust, &session, &name).await?;
        }
    }
    Ok(())
}
