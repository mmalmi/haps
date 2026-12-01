use crate::model::{APP_KIND, Release, tag_value};
use anyhow::{Context, Result, ensure};
use nostr::{Event, EventId, Keys, Kind};
use nostr_identity::{
    FACT_SNAPSHOT_KIND, build_fact_snapshot_event_with_created_at_ms, compare_fact_snapshots, fact,
    parse_fact_snapshot_event,
};
use nostr_social_graph::SocialGraph;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

// Match Iris feed/recommendation visibility; the algorithm lives in the shared graph.
const SOCIAL_GRAPH_OVERMUTE_THRESHOLD: f64 = 3.0;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attestation {
    pub schema: String,
    pub release: String,
    pub approved: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub warning: bool,
    pub note: String,
}

fn is_false(value: &bool) -> bool {
    !value
}

/// Write a fact snapshot about the exact signed release, using its event hash as subject.
pub fn attest(keys: &Keys, release: EventId, approved: bool, note: String) -> Result<Event> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis();
    attest_at(keys, release, approved, note, u64::try_from(now)?)
}

pub fn attest_at(
    keys: &Keys,
    release: EventId,
    approved: bool,
    note: String,
    at_ms: u64,
) -> Result<Event> {
    claim_at(keys, release, approved, false, note, at_ms)
}

/// Explicit audit approval, replacing the signer's previous claim for this release.
pub fn attest_audit_at(
    keys: &Keys,
    release: EventId,
    note: String,
    evidence: &crate::audit::Evidence,
    at_ms: u64,
) -> Result<Event> {
    evidence.validate()?;
    ensure!(
        !note.trim().is_empty() && note.len() <= 4096,
        "describe the audit with --note"
    );
    let audit = serde_json::to_string(evidence)?;
    build_fact_snapshot_event_with_created_at_ms(
        keys,
        release.to_hex(),
        [
            fact("type", &["haps_release_attestation"]),
            fact("schema", &["1"]),
            // Older clients must also reject source-only evidence as approval.
            fact(
                "approved",
                &[if evidence.method == "source-review" {
                    "false"
                } else {
                    "true"
                }],
            ),
            fact("warning", &["false"]),
            fact("note", &[&note]),
            fact("audit", &[&audit]),
        ],
        [],
        at_ms / 1000,
        at_ms,
    )
}

pub fn parse_audit(event: &Event) -> Result<crate::audit::Evidence> {
    event.verify()?;
    let (claim, audit, _) = parse_attestation_verified(event)?;
    ensure!(
        claim.approved && !claim.warning,
        "claim does not approve an audit"
    );
    audit.context("claim needs one audit record")
}

pub fn parse_source_review(event: &Event) -> Result<crate::audit::Evidence> {
    event.verify()?;
    let (claim, audit, _) = parse_attestation_verified(event)?;
    ensure!(
        !claim.approved && !claim.warning,
        "source review cannot approve the binary"
    );
    let evidence = audit.context("claim needs one audit record")?;
    ensure!(
        evidence.method == "source-review",
        "not a source-only review"
    );
    Ok(evidence)
}

pub fn warn(keys: &Keys, release: EventId, active: bool, note: String) -> Result<Event> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis();
    warn_at(keys, release, active, note, u64::try_from(now)?)
}

pub fn warn_at(
    keys: &Keys,
    release: EventId,
    active: bool,
    note: String,
    at_ms: u64,
) -> Result<Event> {
    claim_at(keys, release, false, active, note, at_ms)
}

fn claim_at(
    keys: &Keys,
    release: EventId,
    approved: bool,
    warning: bool,
    note: String,
    at_ms: u64,
) -> Result<Event> {
    ensure!(note.len() <= 4096, "attestation note is too long");
    build_fact_snapshot_event_with_created_at_ms(
        keys,
        release.to_hex(),
        [
            fact("type", &["haps_release_attestation"]),
            fact("schema", &["1"]),
            fact("approved", &[if approved { "true" } else { "false" }]),
            fact("warning", &[if warning { "true" } else { "false" }]),
            fact("note", &[&note]),
        ],
        [],
        at_ms / 1000,
        at_ms,
    )
}

fn parse_attestation_verified(
    event: &Event,
) -> Result<(Attestation, Option<crate::audit::Evidence>, u64)> {
    let seconds_ms = event
        .created_at
        .as_secs()
        .checked_mul(1000)
        .context("attestation timestamp overflow")?;
    let (claim, audit, time_ms) = if event.kind == Kind::from(FACT_SNAPSHOT_KIND) {
        let snapshot = parse_fact_snapshot_event(event)?;
        let scalar = |predicate: &str| -> Result<&str> {
            let matches: Vec<_> = snapshot
                .facts
                .iter()
                .filter(|f| f.predicate == predicate)
                .collect();
            ensure!(
                matches.len() == 1 && matches[0].values.len() == 1,
                "attestation needs one {predicate}"
            );
            Ok(matches[0].values[0].as_str())
        };
        ensure!(
            scalar("type")? == "haps_release_attestation" && scalar("schema")? == "1",
            "unsupported attestation profile"
        );
        let approved = match scalar("approved")? {
            "true" => true,
            "false" => false,
            _ => anyhow::bail!("attestation approved must be true or false"),
        };
        let warning = if snapshot.facts.iter().any(|f| f.predicate == "warning") {
            match scalar("warning")? {
                "true" => true,
                "false" => false,
                _ => anyhow::bail!("attestation warning must be true or false"),
            }
        } else {
            false
        };
        ensure!(
            !(approved && warning),
            "a claim cannot approve and warn simultaneously"
        );
        let audit = parse_audit_from_snapshot(&snapshot).ok();
        let time_ms = snapshot.created_at_ms.unwrap_or(seconds_ms);
        (
            Attestation {
                schema: "haps.attestation.v1".into(),
                release: snapshot.subject.clone(),
                approved,
                warning,
                note: scalar("note")?.into(),
            },
            audit,
            time_ms,
        )
    } else {
        ensure!(
            event.kind == APP_KIND,
            "expected a Haps release attestation"
        );
        let claim: Attestation = serde_json::from_str(&event.content)?;
        ensure!(!claim.warning, "warnings require a fact snapshot");
        ensure!(
            tag_value(event, "d")? == format!("haps/attestation/{}", claim.release),
            "attestation target mismatch"
        );
        (claim, None, seconds_ms)
    };
    ensure!(
        claim.schema == "haps.attestation.v1" && claim.note.len() <= 4096,
        "invalid attestation"
    );
    ensure!(
        EventId::from_hex(&claim.release)?.to_hex() == claim.release,
        "attestation release must be a canonical event hash"
    );
    Ok((claim, audit, time_ms))
}

fn parse_audit_from_snapshot(
    snapshot: &nostr_identity::FactSnapshot,
) -> Result<crate::audit::Evidence> {
    let facts: Vec<_> = snapshot
        .facts
        .iter()
        .filter(|f| f.predicate == "audit")
        .collect();
    ensure!(
        facts.len() == 1 && facts[0].values.len() == 1,
        "claim needs one audit record"
    );
    let evidence: crate::audit::Evidence = serde_json::from_str(&facts[0].values[0])?;
    evidence.validate()?;
    Ok(evidence)
}

/// Decode the Haps profile; other kinds of facts never authorize installation.
pub fn parse_attestation(event: &Event) -> Result<Attestation> {
    event.verify()?;
    Ok(parse_attestation_verified(event)?.0)
}

pub fn attestation_time_ms(event: &Event) -> Result<u64> {
    let seconds_ms = event
        .created_at
        .as_secs()
        .checked_mul(1000)
        .context("attestation timestamp overflow")?;
    if event.kind == Kind::from(FACT_SNAPSHOT_KIND) {
        Ok(parse_fact_snapshot_event(event)?
            .created_at_ms
            .unwrap_or(seconds_ms))
    } else {
        Ok(seconds_ms)
    }
}

fn newer_attestation(event: &Event, old: &Event) -> Result<bool> {
    if event.kind == Kind::from(FACT_SNAPSHOT_KIND) && old.kind == event.kind {
        return Ok(compare_fact_snapshots(
            &parse_fact_snapshot_event(event)?,
            &parse_fact_snapshot_event(old)?,
        )
        .is_gt());
    }
    if event.kind == APP_KIND && old.kind == APP_KIND {
        // Preserve the legacy replaceable-event tie break when reading old stores.
        return Ok(event.created_at > old.created_at
            || (event.created_at == old.created_at && event.id < old.id));
    }
    Ok((
        attestation_time_ms(event)?,
        event.kind == Kind::from(FACT_SNAPSHOT_KIND),
    ) > (
        attestation_time_ms(old)?,
        old.kind == Kind::from(FACT_SNAPSHOT_KIND),
    ))
}

struct ParsedClaim {
    key: String,
    claim: Attestation,
    audit: Option<crate::audit::Evidence>,
    time_ms: u64,
}

pub struct Trust {
    root: String,
    graph: SocialGraph,
    events: BTreeMap<String, Event>,
    claims: BTreeMap<String, BTreeMap<String, ParsedClaim>>,
    reachable: BTreeSet<String>,
    root_muted: BTreeSet<String>,
    starting_point: Option<String>,
}

enum IngestEffect {
    Unchanged,
    ClaimChanged,
    GraphAdded,
    GraphReplaced,
}

impl Trust {
    pub fn new(root: String) -> Self {
        Self {
            graph: SocialGraph::new(&root),
            reachable: BTreeSet::from([root.clone()]),
            root_muted: BTreeSet::new(),
            root,
            events: BTreeMap::new(),
            claims: BTreeMap::new(),
            starting_point: None,
        }
    }

    pub fn ingest(&mut self, event: Event) -> Result<()> {
        self.ingest_many([event]).map(|_| ())
    }

    /// Ingest a batch of verified events, recalculating the social graph at most once.
    pub fn ingest_many(&mut self, events: impl IntoIterator<Item = Event>) -> Result<bool> {
        let mut first_error = None;
        let changed = self.ingest_batch(events, true, |_, error| first_error = Some(error))?;
        if let Some(error) = first_error {
            return Err(error);
        }
        Ok(changed)
    }

    /// Ingest valid events from untrusted batches, reporting invalid ones without aborting.
    pub fn ingest_valid(
        &mut self,
        events: impl IntoIterator<Item = Event>,
        on_error: impl FnMut(EventId, anyhow::Error),
    ) -> Result<bool> {
        self.ingest_batch(events, false, on_error)
    }

    fn ingest_batch(
        &mut self,
        events: impl IntoIterator<Item = Event>,
        stop_on_error: bool,
        mut on_error: impl FnMut(EventId, anyhow::Error),
    ) -> Result<bool> {
        let (mut changed, mut graph_added, mut graph_replaced) = (false, false, false);
        for event in events {
            let id = event.id;
            match self.insert_event(event) {
                Ok(IngestEffect::Unchanged) => {}
                Ok(IngestEffect::ClaimChanged) => changed = true,
                Ok(IngestEffect::GraphAdded) => (changed, graph_added) = (true, true),
                Ok(IngestEffect::GraphReplaced) => (changed, graph_replaced) = (true, true),
                Err(error) => {
                    on_error(id, error);
                    if stop_on_error {
                        break;
                    }
                }
            }
        }
        if graph_replaced {
            self.rebuild()?;
        } else if graph_added {
            self.apply_starting_point()?;
        }
        Ok(changed)
    }

    fn insert_event(&mut self, event: Event) -> Result<IngestEffect> {
        event.verify()?;
        ensure!(
            event.created_at.as_secs() <= nostr::Timestamp::now().as_secs().saturating_add(300),
            "social event is too far in the future"
        );
        let author = event.pubkey.to_hex();
        let is_graph = event.kind == Kind::ContactList || event.kind == Kind::MuteList;
        let (identifier, parsed_claim) = if is_graph {
            (event.kind.as_u16().to_string(), None)
        } else {
            let parsed = parse_attestation_verified(&event)?;
            (
                format!("haps/attestation/{}", parsed.0.release),
                Some(parsed),
            )
        };
        let key = format!("{author}/{identifier}");
        let mut replaced = false;
        if let Some(old) = self.events.get(&key) {
            let newer = if is_graph {
                event.created_at > old.created_at
                    || (event.created_at == old.created_at && event.id < old.id)
            } else {
                newer_attestation(&event, old)?
            };
            if !newer {
                return Ok(IngestEffect::Unchanged);
            }
            replaced = true;
        }
        if let Some((claim, audit, time_ms)) = parsed_claim {
            let release = claim.release.clone();
            self.events.insert(key.clone(), event);
            self.claims.entry(release).or_default().insert(
                author,
                ParsedClaim {
                    key,
                    claim,
                    audit,
                    time_ms,
                },
            );
            return Ok(IngestEffect::ClaimChanged);
        }
        if !replaced {
            Self::add_graph_relations(&mut self.graph, &author, &event)?;
        }
        self.events.insert(key, event);
        Ok(if replaced {
            IngestEffect::GraphReplaced
        } else {
            IngestEffect::GraphAdded
        })
    }

    fn add_graph_relations(graph: &mut SocialGraph, author: &str, event: &Event) -> Result<()> {
        let timestamp = event.created_at.as_secs();
        for key in event.tags.public_keys() {
            if event.kind == Kind::ContactList {
                graph.add_positive_relation(author, &key.to_hex(), timestamp)?;
            } else {
                graph.add_negative_relation(author, &key.to_hex(), timestamp)?;
            }
        }
        Ok(())
    }

    fn rebuild(&mut self) -> Result<()> {
        // Rebuild from the latest signed records, independent of import order.
        self.graph = SocialGraph::new(&self.root);
        for event in self
            .events
            .values()
            .filter(|e| e.kind == Kind::ContactList || e.kind == Kind::MuteList)
        {
            // Reconstruct all verified latest records before applying visibility.
            // handle_event's admission filter depends on a partially built graph
            // and can otherwise discard lists based on public-key iteration order.
            Self::add_graph_relations(&mut self.graph, &event.pubkey.to_hex(), event)?;
        }
        self.apply_starting_point()
    }
    /// An explicit local trust preference, not a fabricated signed follow event.
    pub fn set_starting_point(&mut self, key: Option<String>) -> Result<()> {
        if self.starting_point == key {
            return Ok(());
        }
        self.starting_point = key;
        self.rebuild()
    }
    fn apply_starting_point(&mut self) -> Result<()> {
        if let Some(key) = &self.starting_point {
            self.graph.add_positive_relation(&self.root, key, 0)?;
        }
        self.graph.recalculate_follow_distances();
        self.reachable = self
            .graph
            .users_in_distance_order(None)
            .into_iter()
            .collect();
        self.root_muted = self
            .graph
            .get_muted_by_user(&self.root)
            .into_iter()
            .collect();
        Ok(())
    }
    pub fn events(&self) -> Vec<Event> {
        self.events.values().cloned().collect()
    }
    pub fn distance(&self, author: &str) -> Option<u32> {
        self.reachable
            .contains(author)
            .then(|| self.graph.get_follow_distance(author))
    }
    /// Bounded social discovery; known nearer authors take priority.
    pub fn discovery_authors(&self, distance: u32) -> Vec<nostr::PublicKey> {
        let mut authors: Vec<_> = self
            .reachable
            .iter()
            .filter(|key| self.relevant_signer(key))
            .filter_map(|key| Some((self.distance(key)?, nostr::PublicKey::parse(key).ok()?)))
            .filter(|(d, _)| *d <= distance)
            .collect();
        authors.sort();
        authors.into_iter().take(256).map(|(_, key)| key).collect()
    }
    pub fn muted(&self, author: &str) -> bool {
        self.root_muted.contains(author)
    }
    pub fn overmuted(&self, author: &str) -> bool {
        self.graph
            .is_overmuted(author, SOCIAL_GRAPH_OVERMUTE_THRESHOLD)
    }
    /// Eligible index owner: reachable within two follow hops, neither muted nor overmuted.
    pub fn eligible_index_author(&self, author: &str) -> bool {
        self.relevant_signer(author) && self.distance(author).is_some_and(|d| d <= 2)
    }
    /// Shared default for discovery and installation. Curation alone is not a vouch.
    pub fn socially_trusted(&self, release: &Release) -> bool {
        let author = release.author();
        !self.muted(&author)
            && (self.relevant_signer(&author) || self.approved_claims(release).next().is_some())
    }
    /// Unmuted direct connections that follow this publisher, as in Iris Contacts.
    pub fn followed_by_friends(&self, author: &str) -> Vec<String> {
        let mut friends: Vec<_> = self
            .graph
            .get_followed_by_user(&self.root)
            .into_iter()
            .filter(|key| {
                key != &self.root
                    && self.relevant_signer(key)
                    && self.graph.is_following(key, author)
            })
            .collect();
        friends.sort();
        friends
    }
    fn release_claims(&self, release: &Release) -> impl Iterator<Item = (&str, &ParsedClaim)> {
        self.claims
            .get(&release.event.id.to_hex())
            .into_iter()
            .flat_map(|by_signer| {
                by_signer
                    .iter()
                    .map(|(signer, entry)| (signer.as_str(), entry))
            })
    }
    fn approved_claims(&self, release: &Release) -> impl Iterator<Item = &ParsedClaim> {
        let publisher = release.author();
        self.release_claims(release)
            .filter(move |(author, entry)| {
                *author != publisher && entry.claim.approved && self.relevant_signer(author)
            })
            .map(|(_, entry)| entry)
    }
    pub fn latest_claim_time_ms(&self, signer: &str, release_id: &str) -> Option<u64> {
        self.claims
            .get(release_id)
            .and_then(|by_signer| by_signer.get(signer))
            .map(|entry| entry.time_ms)
    }
    pub fn attesters(&self, release: &Release) -> Vec<String> {
        self.attestations(release)
            .into_iter()
            .map(|event| event.pubkey.to_hex())
            .collect()
    }
    /// Current positive attestations counted by the installation policy.
    pub fn attestations(&self, release: &Release) -> Vec<&Event> {
        self.approved_claims(release)
            .map(|entry| &self.events[&entry.key])
            .collect()
    }
    /// Current positive attestations with their pre-verified claim and optional audit evidence.
    pub fn attestation_records(
        &self,
        release: &Release,
    ) -> Vec<(&Event, &Attestation, Option<&crate::audit::Evidence>)> {
        self.approved_claims(release)
            .map(|entry| (&self.events[&entry.key], &entry.claim, entry.audit.as_ref()))
            .collect()
    }
    fn relevant_signer(&self, author: &str) -> bool {
        !self.muted(author) && !self.overmuted(author) && self.distance(author).is_some()
    }
    /// Explicit audits only; publisher self-approvals count only for that user's
    /// own local installation, never as an independent audit for other readers.
    pub fn audits(&self, release: &Release) -> Vec<&Event> {
        self.audit_records(release)
            .into_iter()
            .map(|(event, _)| event)
            .collect()
    }
    pub fn audit_records(&self, release: &Release) -> Vec<(&Event, &crate::audit::Evidence)> {
        let publisher = release.author();
        self.release_claims(release)
            .filter_map(|(author, entry)| {
                if !((author != publisher || author == self.root)
                    && entry.claim.approved
                    && !entry.claim.warning
                    && self.relevant_signer(author))
                {
                    return None;
                }
                let audit = entry.audit.as_ref()?;
                (audit.method != "source-review"
                    && (audit.method != "trusted-source-build" || author == self.root)
                    && audit.build.as_ref().is_none_or(|build| {
                        build.manifest == release.data.manifest
                            && release.data.package.source.is_some()
                    }))
                .then_some((&self.events[&entry.key], audit))
            })
            .collect()
    }

    /// Source reviews are visible evidence, but never binary approval or a vouch.
    pub fn source_reviews(&self, release: &Release) -> Vec<&Event> {
        self.source_review_records(release)
            .into_iter()
            .map(|(event, _)| event)
            .collect()
    }
    pub fn source_review_records(
        &self,
        release: &Release,
    ) -> Vec<(&Event, &crate::audit::Evidence)> {
        self.release_claims(release)
            .filter_map(|(author, entry)| {
                if entry.claim.approved || entry.claim.warning || !self.relevant_signer(author) {
                    return None;
                }
                let audit = entry.audit.as_ref()?;
                (audit.method == "source-review").then_some((&self.events[&entry.key], audit))
            })
            .collect()
    }

    /// Reviews usable for a local build, never approval of different publisher bytes.
    pub fn source_build_reviews(&self, release: &Release) -> Vec<&Event> {
        if release.data.package.source.is_none() {
            return Vec::new();
        }
        let publisher = release.author();
        self.source_review_records(release)
            .into_iter()
            .filter(|(event, audit)| {
                let author = event.pubkey.to_hex();
                (author != publisher || author == self.root) && audit.build.is_some()
            })
            .map(|(event, _)| event)
            .collect()
    }

    /// Default installation policy. Trust overrides and a zero legacy threshold
    /// do not remove the audit requirement; a CLI audit bypass is separate.
    pub fn authorize_install(
        &self,
        release: &Release,
        allow_untrusted: bool,
        minimum_audits: usize,
        allow_warnings: bool,
    ) -> Result<()> {
        self.authorize_with_policy(release, allow_untrusted, 0, allow_warnings)?;
        let minimum_audits = minimum_audits.max(1);
        let count = self.audits(release).len();
        ensure!(
            count >= minimum_audits,
            "release requires {minimum_audits} audit(s) from your social graph; found {count}. Use Audit and install, record an explicit audit with haps attest --audited --provenance TEXT --note TEXT, or bypass for this operation with --allow-unaudited"
        );
        Ok(())
    }
    /// Current warnings from reachable, non-overmuted graph members.
    /// A followed publisher may warn about its own release (a recall).
    pub fn warnings(&self, release: &Release) -> Vec<&Event> {
        self.warning_records(release)
            .into_iter()
            .map(|(event, _)| event)
            .collect()
    }
    pub fn warning_records(&self, release: &Release) -> Vec<(&Event, &Attestation)> {
        self.release_claims(release)
            .filter(|(author, entry)| entry.claim.warning && self.relevant_signer(author))
            .map(|(_, entry)| (&self.events[&entry.key], &entry.claim))
            .collect()
    }
    pub fn authorize(
        &self,
        release: &Release,
        allow_untrusted: bool,
        minimum_attestations: usize,
    ) -> Result<()> {
        self.authorize_with_policy(release, allow_untrusted, minimum_attestations, false)
    }
    pub fn authorize_with_policy(
        &self,
        release: &Release,
        allow_untrusted: bool,
        minimum_attestations: usize,
        allow_warnings: bool,
    ) -> Result<()> {
        ensure!(!self.muted(&release.author()), "publisher is muted");
        let warnings = self.warning_records(release);
        if !allow_warnings && !warnings.is_empty() {
            let findings: Vec<_> = warnings
                .iter()
                .map(|(event, claim)| {
                    format!("{}: {}", event.pubkey.to_hex(), claim.note.escape_debug())
                })
                .collect();
            anyhow::bail!(
                "trusted release warnings: {}. Inspect with haps info; use --allow-warnings only to explicitly override for this operation",
                findings.join("; ")
            );
        }
        let attestations = self.attesters(release).len();
        ensure!(
            attestations >= minimum_attestations,
            "release requires {minimum_attestations} attestations from non-overmuted members of your social graph; found {attestations}"
        );
        ensure!(
            allow_untrusted || self.socially_trusted(release),
            "release is not authored or vouched for by your social graph; inspect the public key and use npub/package explicitly, or --allow-untrusted"
        );
        Ok(())
    }
}
