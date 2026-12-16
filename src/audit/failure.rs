//! Failed reviews remain local evidence; publication requires a separate choice.
use crate::{build::Checkout, model::atomic_write};
use std::{fmt, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Disposition {
    None,
    Repairable,
    Malicious,
    Unrepairable,
    CoverageGap,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Finding {
    pub verdict: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disposition: Option<Disposition>,
    pub note: String,
}

impl Finding {
    pub fn is_beyond_repair(&self) -> bool {
        matches!(
            self.disposition,
            Some(Disposition::Malicious | Disposition::Unrepairable)
        )
    }

    pub fn is_warnable(&self) -> bool {
        self.verdict == "block" || self.is_beyond_repair()
    }

    pub fn warning_note(&self) -> String {
        let prefix = match self.disposition {
            Some(Disposition::Malicious) => "Source review blocked this release as malicious",
            Some(Disposition::Unrepairable) => {
                "Source review blocked this release as severely flawed / beyond repair"
            }
            _ => "Source review blocked this release",
        };
        let mut note = format!("{prefix}: {}", self.note);
        while note.len() > 4096 {
            note.pop();
        }
        note
    }
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.disposition {
            Some(Disposition::Malicious) => {
                write!(
                    f,
                    "audit rejected malicious package: {}",
                    super::summary(&self.note)
                )
            }
            Some(Disposition::Unrepairable) => write!(
                f,
                "audit rejected package beyond repair: {}",
                super::summary(&self.note)
            ),
            _ => write!(f, "audit did not pass: {}", super::summary(&self.note)),
        }
    }
}

impl std::error::Error for Finding {}

#[derive(Clone, Debug)]
pub struct RetainedAudit {
    pub report_path: PathBuf,
    pub checkout_dir: PathBuf,
}

impl fmt::Display for RetainedAudit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "audit source retained at {}",
            self.checkout_dir.join("repo").display()
        )
    }
}

pub fn retain_failed(checkout: Checkout, error: anyhow::Error) -> anyhow::Error {
    retain_failed_release(checkout, error, None)
}

pub fn retain_failed_release(
    checkout: Checkout,
    error: anyhow::Error,
    release: Option<&crate::model::Release>,
) -> anyhow::Error {
    let finding = error.downcast_ref::<Finding>().cloned();
    let report = serde_json::json!({
        "schema": "haps.failed-audit.v1",
        "error": format!("{error:#}"),
        "recipe": checkout.recipe,
        "finding": finding,
        "release": release.map(|release| &release.event),
    });
    let directory = checkout.keep();
    let report_path = directory.join("audit-failure.json");
    let saved = serde_json::to_vec_pretty(&report)
        .map_err(anyhow::Error::from)
        .and_then(|bytes| atomic_write(&report_path, &bytes));
    if let Err(save_error) = saved {
        eprintln!("Could not save audit findings: {save_error:#}");
    } else {
        eprintln!("Audit findings retained: {}", report_path.display());
        if finding.as_ref().is_some_and(Finding::is_beyond_repair) {
            eprintln!(
                "Audit classified this package as malicious or beyond repair. Stop using this package; do not repair it."
            );
        } else {
            eprintln!(
                "You can stop using this package. If the findings are repairable, run haps audit repair prepare with the report path above (quoted if it contains spaces)."
            );
        }
    }
    error.context(RetainedAudit {
        report_path,
        checkout_dir: directory,
    })
}
