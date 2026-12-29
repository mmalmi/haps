//! Installation runs behind a boxed boundary to bound the command dispatch stack.
use crate::*;

pub(super) fn install<'a>(
    home: &'a Path,
    config: &'a mut Config,
    trust: &'a mut Trust,
    installation: &'a Installation,
    progress: &'a haps::progress::Progress,
    args: InstallArgs,
    non_interactive: bool,
) -> BoxFuture<'a, Result<()>> {
    Box::pin(async move {
        install_inner(
            home,
            config,
            trust,
            installation,
            progress,
            args,
            non_interactive,
        )
        .await
    })
}

async fn install_inner(
    home: &Path,
    config: &mut Config,
    trust: &mut Trust,
    installation: &Installation,
    progress: &haps::progress::Progress,
    args: InstallArgs,
    non_interactive: bool,
) -> Result<()> {
    let InstallArgs {
        package,
        select_package,
        from_source,
        recipe_file,
        version,
        release_id,
        allow_untrusted,
        allow_warnings,
        require_attestations,
        mut allow_unaudited,
        mut audit,
        audit_review,
        json,
    } = args;

    let immutable = cli_hash::reference(&package)?;
    ensure!(
        immutable.is_some() || select_package.is_none(),
        "--select is only used when installing by hash"
    );
    progress.stage("Reading package catalogs");
    let mut choices = if let Some(reference) = &immutable {
        cli_hash::candidates(home, reference).await?
    } else {
        candidates_for_version(
            home,
            config,
            &package,
            version.as_ref(),
            target(),
            release_id,
        )
        .await?
    };
    if let Some(expected) = release_id {
        choices.retain(|candidate| candidate.release.event.id == expected);
        if choices.is_empty() {
            anyhow::bail!(
                "{}",
                missing_release(home, config, &package, version.as_ref(), &expected).await
            );
        }
    }
    let package = if immutable.is_some() {
        let selected = select_package
            .as_deref()
            .map(|name| resolve_package(config, name))
            .transpose()?;
        cli_hash::package(&choices, selected.as_deref(), version.as_ref())?
    } else {
        package
    };
    let pinned_candidates = if immutable.is_some() {
        choices.clone()
    } else {
        Vec::new()
    };
    let releases: Vec<_> = choices.iter().map(|c| c.release.clone()).collect();
    progress.stage("Checking release attestations and warnings");
    refresh_feedback(home, config, trust, &releases).await?;
    progress.clear();
    let candidate = select(
        choices,
        &package,
        version.as_ref(),
        &config.aliases,
        trust,
        target(),
        Selection {
            non_interactive,
            include_untrusted: allow_untrusted,
            confirm_install: true,
        },
    )?;
    ensure!(
        !from_source || candidate.release.data.package.source.is_some(),
        "this release does not declare pinned source"
    );
    let require_attestations = require_attestations.max(1).max(
        installation
            .receipts()?
            .get(&candidate.release.identity())
            .map_or(0, |r| r.minimum_attestations),
    );
    let interactive = is_interactive(non_interactive || json);
    let requested =
        audit || audit_review.audit_agent.is_some() || audit_review.audit_model.is_some();
    let enough = trust.audits(&candidate.release).len() >= require_attestations;
    let reuse_review = !requested
        && !allow_unaudited
        && !enough
        && trust.source_build_reviews(&candidate.release).len() >= require_attestations;
    if !from_source && !requested && !reuse_review && !allow_unaudited && interactive && !enough {
        trust.authorize_with_policy(
            &candidate.release,
            allow_untrusted || package.contains('/'),
            0,
            allow_warnings,
        )?;
        match cli_audit::prompt_unaudited(
            &candidate.release,
            &config.aliases,
            require_attestations,
        )? {
            cli_audit::UnauditedAction::Audit => audit = true,
            cli_audit::UnauditedAction::InstallUnaudited => allow_unaudited = true,
            cli_audit::UnauditedAction::Cancel => {
                trust.authorize_install(
                    &candidate.release,
                    allow_untrusted || package.contains('/'),
                    require_attestations,
                    allow_warnings,
                )?;
            }
        }
    }
    let mut built = candidate.release.data.package.source.is_some()
        && (from_source || requested || audit || reuse_review);
    let mut repaired_local = false;
    let candidate = if built {
        trust.authorize_with_policy(
            &candidate.release,
            allow_untrusted || package.contains('/'),
            0,
            allow_warnings,
        )?;
        ensure!(
            !from_source || require_attestations == 1,
            "a local source build provides one reviewer; more independent audits are required by this installation's policy"
        );
        let other_audits = trust
            .audits(&candidate.release)
            .into_iter()
            .filter(|event| Some(event.pubkey.to_hex()) != config.identity)
            .count();
        ensure!(
            other_audits + 1 >= require_attestations,
            "a self-audit adds one reviewer; more independent audits are required by this installation's policy"
        );
        let result = cli_source::from_release(
            home,
            config,
            trust,
            &candidate,
            &audit_review,
            recipe_file.as_deref(),
            non_interactive,
            cli_source::InstallMode {
                prefer_published: !from_source,
                reuse_review,
                allow_source_fallback: require_attestations == 1,
            },
        )
        .await;
        match result {
            Ok(candidate) => candidate,
            Err(error) => {
                match cli_audit::handle_failure(
                    home,
                    config,
                    trust,
                    &candidate.release,
                    &error,
                    &audit_review,
                    require_attestations,
                    interactive,
                    true,
                )
                .await
                {
                    Ok(cli_audit::FailureResolution::Repaired(repaired)) => {
                        repaired_local = true;
                        *repaired
                    }
                    Ok(cli_audit::FailureResolution::InstallUnaudited) => {
                        allow_unaudited = true;
                        built = false;
                        audit = false;
                        candidate
                    }
                    Ok(cli_audit::FailureResolution::Abort) => return Err(error),
                    Err(handling_error) => {
                        eprintln!("Audit failure action did not complete: {handling_error:#}");
                        return Err(error);
                    }
                }
            }
        }
    } else {
        candidate
    };
    let completed_review = AuditReviewArgs::default();
    let effective_minimum = if repaired_local {
        1
    } else {
        require_attestations
    };
    let effective_allow_untrusted = allow_untrusted || package.contains('/') || repaired_local;
    let bypassed = ensure_audited(
        home,
        config,
        trust,
        &candidate,
        AuditOptions {
            requested: !built && requested,
            review: if built {
                &completed_review
            } else {
                &audit_review
            },
            non_interactive,
            allow_untrusted: effective_allow_untrusted,
            allow_warnings,
            allow_unaudited,
            inherit_unaudited: false,
            minimum: effective_minimum,
        },
    )
    .await?;
    allow_unaudited |= bypassed;
    install_authorized_candidate(
        home,
        config,
        trust,
        installation,
        &candidate,
        AuditOptions {
            requested: audit && !from_source && !repaired_local,
            review: if from_source || repaired_local {
                &completed_review
            } else {
                &audit_review
            },
            non_interactive,
            allow_untrusted: effective_allow_untrusted,
            allow_warnings,
            allow_unaudited,
            inherit_unaudited: false,
            minimum: effective_minimum,
        },
        allow_untrusted,
        if repaired_local {
            &[]
        } else {
            &pinned_candidates
        },
        None,
        json,
    )
    .await?;
    progress.clear();
    print_installed(
        installation,
        &candidate.release,
        trust,
        &config.aliases,
        json,
    )?;
    Ok(())
}

/// Explain a `--release` that matches no candidate. A release the package head
/// lists for another platform or version is named; the head is only a hint
/// here, since nothing is installed from it.
async fn missing_release(
    home: &Path,
    config: &Config,
    package: &str,
    version: Option<&semver::Version>,
    expected: &EventId,
) -> String {
    let id = expected.to_hex();
    let pointer = async {
        let package = resolve_package(config, package)?;
        let announcements = Discovery::open(home)?.announcements(None).await?;
        Ok::<_, anyhow::Error>(
            announcements
                .into_iter()
                .filter(|a| package == a.name || package == format!("{}/{}", a.author(), a.name))
                .filter_map(|a| a.head)
                .flat_map(|head| head.releases)
                .find(|pointer| pointer.id == id),
        )
    }
    .await
    .ok()
    .flatten();
    match pointer {
        Some(pointer) if pointer.target != target() => format!(
            "release {id} is {} for {}, but this platform is {}; use the {} release ID or omit --release",
            pointer.version,
            pointer.target,
            target(),
            target()
        ),
        Some(pointer) if version.is_some_and(|version| *version != pointer.version) => format!(
            "release {id} is version {}, not {}; use the matching --version or omit --release",
            pointer.version,
            version.expect("checked version")
        ),
        _ => "the selected release changed; refresh the package list before installing".into(),
    }
}
