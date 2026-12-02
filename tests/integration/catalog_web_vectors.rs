//! The public web catalog (catalog-web/) reimplements Haps' verifiers in
//! TypeScript. Its shared vectors must get the same verdicts from Haps itself.
use haps::{discovery::Announcement, model::Release, trust};
use nostr::Event;
use serde::Deserialize;
use std::path::Path;

#[derive(Deserialize)]
struct Vectors {
    releases: Vec<Verdict>,
    heads: Vec<Verdict>,
    pointers: Vec<PointerCase>,
    claims: Vec<ClaimCase>,
}

#[derive(Deserialize)]
struct Verdict {
    name: String,
    event: Event,
    ok: bool,
}

#[derive(Deserialize)]
struct PointerCase {
    name: String,
    head: Event,
    release: Event,
    pointer: usize,
    matches: bool,
}

#[derive(Deserialize)]
struct ClaimCase {
    name: String,
    event: Event,
    ok: bool,
    approved: Option<bool>,
    warning: Option<bool>,
    audit: Option<bool>,
}

fn pointer_matches(case: &PointerCase) -> bool {
    let Ok(announcement) = Announcement::verify(case.head.clone()) else {
        return false;
    };
    let Some(head) = announcement.head.as_ref() else {
        return false;
    };
    let Ok(release) = Release::verify(case.release.clone()) else {
        return false;
    };
    head.matches_verified_release(
        &head.releases[case.pointer],
        &release,
        &announcement.event.pubkey.to_hex(),
        &announcement.name,
    )
    .is_ok()
}

#[test]
fn catalog_web_vectors_match_haps_verifiers() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("catalog-web/tests/vectors/haps-conformance.json");
    // Published crates do not ship the web catalog.
    let Ok(text) = std::fs::read_to_string(&path) else {
        eprintln!("skipping: {} is not present", path.display());
        return;
    };
    let vectors: Vectors = serde_json::from_str(&text).unwrap();
    let mut failures = Vec::new();
    for case in &vectors.releases {
        if Release::verify(case.event.clone()).is_ok() != case.ok {
            failures.push(format!("release: {}", case.name));
        }
    }
    for case in &vectors.heads {
        // The web catalog shows direct package heads only.
        let ok = Announcement::verify(case.event.clone()).is_ok_and(|a| a.head.is_some());
        if ok != case.ok {
            failures.push(format!("head: {}", case.name));
        }
    }
    for case in &vectors.pointers {
        if pointer_matches(case) != case.matches {
            failures.push(format!("pointer: {}", case.name));
        }
    }
    for case in &vectors.claims {
        let parsed = trust::parse_attestation(&case.event);
        let actual = (
            parsed.is_ok(),
            parsed.as_ref().ok().map(|c| c.approved),
            parsed.as_ref().ok().map(|c| c.warning),
            parsed
                .as_ref()
                .ok()
                .map(|_| trust::parse_audit(&case.event).is_ok()),
        );
        if actual != (case.ok, case.approved, case.warning, case.audit) {
            failures.push(format!("claim: {} (haps: {actual:?})", case.name));
        }
    }
    let total = vectors.releases.len()
        + vectors.heads.len()
        + vectors.pointers.len()
        + vectors.claims.len();
    assert!(total >= 40, "too few vectors: {total}");
    assert!(
        failures.is_empty(),
        "verdicts differ from Haps:\n{}",
        failures.join("\n")
    );
}
