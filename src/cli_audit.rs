//! Auditing has a separate poll frame from unrelated command handlers.
use crate::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum UnauditedAction {
    Cancel,
    Audit,
    InstallUnaudited,
}

pub(super) enum FailureResolution {
    Abort,
    InstallUnaudited,
    Repaired(Box<Candidate>),
}

/// Interactive choice when a release lacks trusted audits.
/// Always defaults to Cancel. Never offers unaudited bypass when minimum > 1.
pub(super) fn prompt_unaudited(
    release: &Release,
    aliases: &std::collections::BTreeMap<String, String>,
    minimum: usize,
) -> Result<UnauditedAction> {
    let label = terminal_text(&release_label(release, aliases));
    let version = &release.data.package.version;
    let has_source = release.data.package.source.is_some();
    if minimum > 1 {
        if !has_source {
            return Ok(UnauditedAction::Cancel);
        }
        let items = ["Cancel", "Audit and install"];
        let choice = dialoguer::Select::new()
            .with_prompt("This release needs an audit. How do you want to proceed?")
            .items(items)
            .default(0)
            .interact_opt()?;
        return Ok(match choice {
            Some(1) => UnauditedAction::Audit,
            _ => UnauditedAction::Cancel,
        });
    }
    if has_source {
        eprintln!("Warning: {label} {version} has no trusted audits in your network.");
        let items = [
            "Cancel",
            "Audit and install",
            "Install without audit (also allows unaudited updates by default)",
        ];
        let choice = dialoguer::Select::new()
            .with_prompt("This release needs an audit. How do you want to proceed?")
            .items(items)
            .default(0)
            .interact_opt()?;
        Ok(match choice {
            Some(1) => UnauditedAction::Audit,
            Some(2) => UnauditedAction::InstallUnaudited,
            _ => UnauditedAction::Cancel,
        })
    } else {
        eprintln!(
            "Warning: {label} {version} has no trusted audits and no pinned source to audit."
        );
        let items = [
            "Cancel",
            "Install without audit (also allows unaudited updates by default)",
        ];
        let choice = dialoguer::Select::new()
            .with_prompt("This release has no trusted audits. How do you want to proceed?")
            .items(items)
            .default(0)
            .interact_opt()?;
        Ok(match choice {
            Some(1) => UnauditedAction::InstallUnaudited,
            _ => UnauditedAction::Cancel,
        })
    }
}

/// Publishing a failed review is separate from the install decision and from
/// the saved preference for successful audit publication.
pub(super) async fn offer_warning_finding(
    home: &Path,
    config: &mut Config,
    trust: &mut Trust,
    release: &Release,
    finding: &haps::audit::Finding,
    interactive: bool,
) -> Result<()> {
    if !interactive || !finding.is_warnable() {
        return Ok(());
    }
    let note = finding.warning_note();
    eprintln!(
        "Public warning preview for {} {}:\n{}",
        release.data.package.name,
        release.data.package.version,
        terminal_text(&note)
    );
    eprintln!(
        "This will be signed with your identity and shared with your configured relays. Check that the text contains no private information."
    );
    if !dialoguer::Confirm::new()
        .with_prompt("Publish this warning?")
        .default(false)
        .interact()?
    {
        return Ok(());
    }
    let keys = publishing_keys(home, config)?;
    let at = next_claim_time_ms(trust, &keys.public_key(), &release.event.id)?;
    let event = haps::trust::warn_at(&keys, release.event.id, true, note, at)?;
    trust.ingest(event.clone())?;
    save_trust(home, trust)?;
    atomic_write(
        &home.join("attestations").join(format!("{}.json", event.id)),
        &serde_json::to_vec_pretty(&event)?,
    )?;
    publish_feedback(home, config, &event).await?;
    Ok(())
}

/// Interactive disposition-aware triage after an audit fails.
#[allow(clippy::too_many_arguments)]
pub(super) fn handle_failure<'a>(
    home: &'a Path,
    config: &'a mut Config,
    trust: &'a mut Trust,
    release: &'a Release,
    error: &'a anyhow::Error,
    review_args: &'a AuditReviewArgs,
    minimum: usize,
    interactive: bool,
    allow_repair: bool,
) -> BoxFuture<'a, Result<FailureResolution>> {
    Box::pin(async move {
        handle_failure_inner(
            home,
            config,
            trust,
            release,
            error,
            review_args,
            minimum,
            interactive,
            allow_repair,
        )
        .await
    })
}

#[allow(clippy::too_many_arguments)]
async fn handle_failure_inner(
    home: &Path,
    config: &mut Config,
    trust: &mut Trust,
    release: &Release,
    error: &anyhow::Error,
    review_args: &AuditReviewArgs,
    minimum: usize,
    interactive: bool,
    allow_repair: bool,
) -> Result<FailureResolution> {
    if !interactive {
        return Ok(FailureResolution::Abort);
    }
    let Some(finding) = error.downcast_ref::<haps::audit::Finding>() else {
        return Ok(FailureResolution::Abort);
    };
    let retained = error.downcast_ref::<haps::audit::RetainedAudit>();
    let name = terminal_text(&release.data.package.name);
    let version = &release.data.package.version;
    let summary = terminal_text(&haps::audit::summary(&finding.note));
    match finding.disposition {
        Some(haps::audit::Disposition::Malicious) => {
            eprintln!("Audit flagged {name} {version} as MALICIOUS: {summary}");
            eprintln!("Automated repair is disabled for malicious packages.");
        }
        Some(haps::audit::Disposition::Unrepairable) => {
            eprintln!("Audit flagged {name} {version} as BEYOND REPAIR: {summary}");
            eprintln!("Automated repair is disabled for packages beyond repair.");
        }
        _ if finding.verdict == "block" => {
            eprintln!("Audit blocked {name} {version}: {summary}");
        }
        _ => {
            eprintln!("Audit incomplete for {name} {version}: {summary}");
        }
    }

    #[derive(Clone, Copy)]
    enum Choice {
        Stop,
        Warn,
        Repair,
        Bypass,
    }
    let mut actions = vec![(Choice::Stop, "Stop (do not install)")];
    if finding.is_warnable() {
        actions.push((Choice::Warn, "Publish a public warning"));
    }
    if allow_repair && !finding.is_beyond_repair() && retained.is_some() {
        actions.push((
            Choice::Repair,
            "Repair with agent (fix, re-audit, and install)",
        ));
    }
    if !finding.is_warnable() && !finding.is_beyond_repair() && minimum == 1 {
        actions.push((
            Choice::Bypass,
            "Install without audit (also allows unaudited updates by default)",
        ));
    }
    if actions.len() == 1 {
        return Ok(FailureResolution::Abort);
    }
    let labels: Vec<_> = actions.iter().map(|(_, label)| *label).collect();
    let selected = dialoguer::Select::new()
        .with_prompt("How do you want to handle this audit failure?")
        .items(&labels)
        .default(0)
        .interact_opt()?;
    match selected.map(|index| actions[index].0) {
        Some(Choice::Warn) => {
            offer_warning_finding(home, config, trust, release, finding, true).await?;
            Ok(FailureResolution::Abort)
        }
        Some(Choice::Repair) => {
            let report = &retained.expect("checked retained").report_path;
            match Box::pin(crate::cli_repair::interactive_repair(
                home,
                config,
                trust,
                release,
                report,
                review_args,
                false,
            ))
            .await?
            {
                Some(candidate) => Ok(FailureResolution::Repaired(Box::new(candidate))),
                None => Ok(FailureResolution::Abort),
            }
        }
        Some(Choice::Bypass) => Ok(FailureResolution::InstallUnaudited),
        Some(Choice::Stop) | None => Ok(FailureResolution::Abort),
    }
}

pub(super) fn run<'a>(
    home: &'a Path,
    config: &'a mut Config,
    trust: &'a mut Trust,
    installation: &'a Installation,
    action: AuditAction,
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
    action: AuditAction,
    non_interactive: bool,
) -> Result<()> {
    match action {
        AuditAction::Check(args) => {
            let AuditCheckArgs {
                path,
                package,
                recipe,
                payload,
                require_match,
                no_build,
                audit_agent: requested_agent,
                audit_model,
                build_execution,
                json,
            } = *args;
            let interactive = is_interactive(non_interactive || json);
            let agent = audit_agent(
                requested_agent.as_deref().or(config.audit.agent.as_deref()),
                interactive,
            )?;
            let model = audit_model.or_else(|| {
                (agent != "manual")
                    .then(|| config.audit.model.clone())
                    .flatten()
            });
            let result = haps::audit::check_local(
                home,
                &path,
                package.as_deref(),
                recipe.as_deref(),
                payload.as_deref(),
                &agent,
                model.as_deref(),
                interactive,
                !no_build,
                build_execution.execution(),
            )
            .await?;
            if require_match {
                ensure!(
                    result.payload_match == Some(true),
                    "rebuilt payload differs from staged payload; fix reproducibility or omit --require-match"
                );
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&result)?);
            } else {
                println!(
                    "Pre-release audit passed: {} {} ({}) at {}",
                    result.package, result.version, result.target, result.commit
                );
                println!("Reviewer: {}", result.reviewer.agent);
                println!("Note: {}", terminal_text(&result.note));
                if let Some(built) = &result.built_manifest {
                    println!("Built manifest: {built}");
                }
                match result.payload_match {
                    Some(true) => println!("Payload match: exact match with staged payload"),
                    Some(false) => println!(
                        "Payload match: DIFFERS from staged payload (consumers verifying binaries will fall back to local source builds)"
                    ),
                    None => {}
                }
                println!(
                    "Note: this pre-release self-audit checks auditability before publishing; other readers still require an independent audit from their social graph."
                );
            }
        }
        AuditAction::Repair { action } => {
            Box::pin(crate::cli_repair::run(
                home,
                config,
                trust,
                installation,
                *action,
                non_interactive,
            ))
            .await?;
        }
        AuditAction::Settings(AuditSettingsArgs {
            agent,
            model,
            publish,
        }) => {
            if let Some(agent) = agent {
                config.audit.agent = Some(audit_agent(Some(&agent), false)?);
            }
            if let Some(model) = model {
                ensure!(
                    !model.trim().is_empty()
                        && !model.starts_with('-')
                        && model.len() <= 200
                        && !model.chars().any(char::is_control),
                    "invalid audit model"
                );
                config.audit.model = (model != "default").then_some(model);
            }
            if publish.is_some() {
                config.audit.publish = publish;
            }
            save_config(home, config)?;
            println!("{}", serde_json::to_string_pretty(&config.audit)?);
        }
        AuditAction::Prepare(AuditPrepareArgs { package, version }) => {
            let package = resolve_package(config, &package)?;
            let choices =
                candidates_for_version(home, config, &package, version.as_ref(), target(), None)
                    .await?;
            let releases = choices
                .iter()
                .map(|c| c.release.clone())
                .collect::<Vec<_>>();
            refresh_feedback(home, config, trust, &releases).await?;
            let candidate = select(
                choices,
                &package,
                version.as_ref(),
                &config.aliases,
                trust,
                target(),
                Selection {
                    non_interactive,
                    include_untrusted: package.contains('/'),
                    confirm_install: false,
                },
            )?;
            let directory = haps::audit::prepare(home, &candidate.release)?;
            println!("Source to review: {}", directory.join("repo").display());
            println!("Pinned release: {}", candidate.release.event.id);
            println!(
                "Preparation has not executed build commands. Review the source, project instructions, and optional haps.toml build section; keep the checkout unchanged."
            );
            println!("{}", haps::audit::REVIEW_SCOPE);
            println!(
                "After review, run with the same Haps home: haps audit finish {} --note \"What you checked\"",
                directory
                    .file_name()
                    .context("session name missing")?
                    .to_string_lossy()
            );
            println!(
                "With a recipe, finishing rebuilds and compares the published binary. Without one it records only a source review, which cannot approve a binary installation. Package: {} version {}.",
                release_label(&candidate.release, &config.aliases),
                candidate.release.data.package.version
            );
        }
        AuditAction::Finish(args) => {
            let AuditFinishArgs {
                session,
                note,
                reviewer,
                model,
                publish,
                build_execution,
            } = *args;
            let interactive = is_interactive(non_interactive);
            let reviewer = haps::audit::Reviewer {
                agent: reviewer,
                requested_model: model,
                reported_model: None,
            };
            // Validate metadata and signing capability before running a build.
            let mut validation = haps::audit::Evidence::manual("External review".into())?;
            validation.reviewer = Some(reviewer.clone());
            validation.validate()?;
            let keys = publishing_keys(home, config)?;
            *trust = load_trust(home, config)?;
            let (release, evidence) =
                haps::audit::finish(home, &session, &note, reviewer, build_execution.execution())
                    .await?;
            record_audit(
                home,
                config,
                trust,
                &keys,
                &release,
                (&evidence, note),
                (publish, interactive),
            )
            .await?;
            println!(
                "Reviewed {} ({}): {}.",
                release_label(&release, &config.aliases),
                release.event.id,
                if evidence.binary_match {
                    "rebuilt binary matches; ready to install"
                } else {
                    "source reviewed; binary has not been verified"
                }
            );
        }
    }
    Ok(())
}
