//! Progressive search: each update is a complete view of verified package heads
//! under the current social policy, never an append-only list of old results.
use super::*;
use futures::{
    FutureExt, StreamExt,
    stream::{self, LocalBoxStream, SelectAll},
};
use haps::{
    discovery::{SOFTWARE_KIND, is_deleted_software_event},
    event_catalog::{INDEX_KIND, IndexAnnouncement},
    lookup::Lookup,
};
use nostr::{Filter, PublicKey};
use std::{io::Write, time::Duration};

const LIMIT: usize = 2048;

fn newer(event: &Event, old: &Event) -> bool {
    event.created_at > old.created_at || (event.created_at == old.created_at && event.id < old.id)
}

fn matches(query: &str, name: &str, description: &str) -> bool {
    let text = format!("{name} {description}").to_lowercase();
    query
        .split_whitespace()
        .all(|word| text.contains(&word.to_lowercase()))
}

#[derive(Default)]
struct Results {
    heads: BTreeMap<(String, String), Announcement>,
    head_events: BTreeMap<(String, String), Event>,
    releases: BTreeMap<EventId, Release>,
    indexes: BTreeMap<(String, String), IndexAnnouncement>,
    catalogs: BTreeMap<(String, String), Vec<Release>>,
    profiles: BTreeMap<String, Event>,
    profiles_dirty: bool,
    seen: BTreeSet<EventId>,
}

impl Results {
    fn ingest(&mut self, events: &[Event], trust: &mut Trust) -> (Vec<Event>, bool) {
        let now = Timestamp::now();
        let now_limit = now.as_secs().saturating_add(300);
        let fact_kind = Kind::from(nostr_identity::FACT_SNAPSHOT_KIND);
        let mut discovery_events = Vec::new();
        let mut trust_events = Vec::new();
        for event in events {
            if self.seen.len() >= 10_000 || self.seen.contains(&event.id) {
                continue;
            }
            let relevant_kind = event.kind == SOFTWARE_KIND
                || event.kind == INDEX_KIND
                || event.kind == APP_KIND
                || event.kind == Kind::Metadata
                || event.kind == Kind::ContactList
                || event.kind == Kind::MuteList
                || event.kind == fact_kind;
            if !relevant_kind
                || event.created_at.as_secs() > now_limit
                || serde_json::to_vec(event).map_or(true, |bytes| bytes.len() > 32_768)
            {
                continue;
            }
            if event.kind == SOFTWARE_KIND {
                if is_deleted_software_event(event) {
                    if let Ok(name) = tag_value(event, "d") {
                        self.seen.insert(event.id);
                        let key = (event.pubkey.to_hex(), name.to_owned());
                        if self
                            .head_events
                            .get(&key)
                            .is_none_or(|old| newer(event, old))
                        {
                            self.head_events.insert(key.clone(), event.clone());
                            self.heads.remove(&key);
                        }
                        discovery_events.push(event.clone());
                    }
                } else if let Ok(head) = Announcement::verify(event.clone()) {
                    self.seen.insert(event.id);
                    let key = (head.author(), head.name.clone());
                    if self
                        .head_events
                        .get(&key)
                        .is_none_or(|old| newer(event, old))
                    {
                        self.head_events.insert(key.clone(), event.clone());
                        self.heads.insert(key, head);
                    }
                    discovery_events.push(event.clone());
                }
            } else if event.kind == INDEX_KIND {
                if let Ok(index) = IndexAnnouncement::verify(event.clone()) {
                    self.seen.insert(event.id);
                    self.record_index(index);
                    discovery_events.push(event.clone());
                }
            } else if event.kind == APP_KIND {
                if let Ok(release) = Release::verify(event.clone()) {
                    self.seen.insert(event.id);
                    self.releases.insert(event.id, release);
                    discovery_events.push(event.clone());
                } else if let Ok(index) = IndexAnnouncement::verify(event.clone()) {
                    self.seen.insert(event.id);
                    self.record_index(index);
                    discovery_events.push(event.clone());
                } else if tag_value(event, "d").is_ok_and(|d| d.starts_with("haps/attestation/")) {
                    trust_events.push(event.clone());
                }
            } else if event.kind == Kind::Metadata {
                if haps::profile::valid_profile_event(event, now) {
                    self.seen.insert(event.id);
                    self.profiles_dirty |= merge_profile_event(&mut self.profiles, event.clone());
                }
            } else if event.kind == Kind::ContactList
                || event.kind == Kind::MuteList
                || event.kind == fact_kind
            {
                trust_events.push(event.clone());
            }
        }
        let mut trust_changed = false;
        if !trust_events.is_empty() {
            let ids: Vec<_> = trust_events.iter().map(|event| event.id).collect();
            let mut rejected = BTreeSet::new();
            match trust.ingest_valid(trust_events, |id, error| {
                rejected.insert(id);
                if haps::verbose_diagnostics() {
                    eprintln!("Invalid social event: {error:#}");
                }
            }) {
                Ok(changed) => trust_changed = changed,
                Err(error) => {
                    if haps::verbose_diagnostics() {
                        eprintln!("Invalid social event: {error:#}");
                    }
                }
            }
            for id in ids {
                if !rejected.contains(&id) && self.seen.len() < 10_000 {
                    self.seen.insert(id);
                }
            }
        }
        (discovery_events, trust_changed)
    }

    fn record_index(&mut self, index: IndexAnnouncement) {
        let key = (
            index.event.pubkey.to_hex(),
            tag_value(&index.event, "d").unwrap().into(),
        );
        if self
            .indexes
            .get(&key)
            .is_none_or(|old| newer(&index.event, &old.event))
        {
            self.indexes.insert(key, index);
        }
    }

    fn releases(&self, query: &str) -> Result<Vec<Release>> {
        let mut found = BTreeMap::new();
        for announcement in self.heads.values() {
            let Some(head) = &announcement.head else {
                continue;
            };
            if !matches(query, &announcement.name, &head.description) {
                continue;
            }
            let author = announcement.author();
            for pointer in &head.releases {
                let id = EventId::from_hex(&pointer.id)?;
                if let Some(release) = self.releases.get(&id) {
                    head.matches_verified_release(pointer, release, &author, &announcement.name)?;
                    found.insert(release.coordinate(), release.clone());
                }
            }
        }
        for release in self.catalogs.values().flatten() {
            // The latest signed direct head is authoritative for this package.
            // A slower legacy catalog must not restore releases it has replaced.
            if self
                .heads
                .get(&(release.author(), release.data.package.name.clone()))
                .is_some_and(|head| head.head.is_some())
            {
                continue;
            }
            if !matches(
                query,
                &release.data.package.name,
                &release.data.package.description,
            ) {
                continue;
            }
            if let Some(old) = found.insert(release.coordinate(), release.clone()) {
                ensure!(
                    old.event.id == release.event.id,
                    "conflicting signed releases at {}",
                    release.coordinate()
                );
            }
        }
        Ok(found.into_values().collect())
    }

    fn visible(&self, query: &str, trust: &Trust) -> Result<Vec<Release>> {
        let mut releases = self.releases(query)?;
        releases.retain(|release| trust.socially_trusted(release));
        releases.sort_by_key(|release| {
            (
                trust.distance(&release.author()).unwrap_or(u32::MAX),
                std::cmp::Reverse(trust.attesters(release).len()),
                release.identity(),
                std::cmp::Reverse(release.data.package.version.clone()),
                release.event.id,
            )
        });
        Ok(releases)
    }

    fn sources(&self, config: &mut Config, trust: &Trust, query: &str) -> Result<()> {
        sync_social_indexes(config, trust, self.indexes.values())?;
        for announcement in self.heads.values() {
            if announcement.head.is_none()
                && matches(query, &announcement.name, &announcement.event.content)
            {
                record_legacy_source(config, announcement);
            }
        }
        Ok(())
    }
}

enum Update {
    Events(Vec<Event>),
    Catalog {
        author: String,
        location: String,
        snapshot: Box<Snapshot>,
        releases: Vec<Release>,
    },
    Relay(Option<Arc<nostr_pubsub_relay::RelayEventBus>>),
}

#[derive(Default)]
struct Pending {
    streaming: bool,
    streams: SelectAll<LocalBoxStream<'static, Result<Update>>>,
    lookups: Vec<(Lookup, Arc<tokio::sync::Semaphore>)>,
    queries: Vec<Vec<Filter>>,
    indexes: BTreeSet<(String, String)>,
    catalogs: BTreeSet<(String, String)>,
    social: BTreeSet<PublicKey>,
    index_authors: BTreeSet<PublicKey>,
    profile_authors: BTreeSet<PublicKey>,
    pointers: BTreeSet<String>,
    fetches: BTreeMap<EventId, futures::future::AbortHandle>,
    feedback: BTreeSet<EventId>,
}

impl Pending {
    fn enqueue(
        &mut self,
        updates: LocalBoxStream<'static, nostr_pubsub::Result<Vec<Event>>>,
        permits: Arc<tokio::sync::Semaphore>,
    ) {
        self.streams.push(
            stream::once(async move {
                let permit = permits
                    .acquire_owned()
                    .await
                    .expect("search semaphore remains open");
                updates
                    .map(move |result| {
                        let _permit = &permit;
                        result.map(Update::Events).map_err(Into::into)
                    })
                    .boxed_local()
            })
            .flatten()
            .boxed_local(),
        );
    }

    fn lookup(&mut self, lookup: Lookup) {
        // Bound requests to each source independently. An offline index must
        // never occupy the slots needed by another index or the live relays.
        let permits = Arc::new(tokio::sync::Semaphore::new(4));
        for filters in self.queries.clone() {
            self.enqueue(lookup.query_updates(filters), permits.clone());
        }
        self.lookups.push((lookup, permits));
    }

    fn query(&mut self, filters: Vec<Filter>) {
        let updates: Vec<_> = self
            .lookups
            .iter()
            .map(|(lookup, permits)| (lookup.query_updates(filters.clone()), permits.clone()))
            .collect();
        for (updates, permits) in updates {
            self.enqueue(updates, permits);
        }
        self.queries.push(filters);
    }

    fn plan(
        &mut self,
        home: &Path,
        config: &Config,
        trust: &Trust,
        results: &Results,
        query: &str,
        permits: &Arc<tokio::sync::Semaphore>,
    ) -> Result<()> {
        let index_timeout = Duration::from_secs(if self.streaming { 15 } else { 3 });
        for source in config.indexes.values() {
            if self.indexes.len() >= 256 {
                break;
            }
            if !self
                .indexes
                .insert((source.author.clone(), source.location.clone()))
            {
                continue;
            }
            let reader = Arc::new(
                haps::index_reader::IndexReader::new(home, &source.location, &source.author)
                    .with_timeout(index_timeout),
            );
            self.lookup(
                Lookup::default()
                    .index(&format!("{}:{}", source.author, source.location), reader)?,
            );
        }
        let remaining = 256usize.saturating_sub(self.social.len());
        let authors: Vec<_> = trust
            .discovery_authors(1)
            .into_iter()
            .filter(|author| self.social.insert(*author))
            .take(remaining)
            .collect();
        if !authors.is_empty() {
            self.query(vec![
                Filter::new()
                    .kinds([Kind::ContactList, Kind::MuteList])
                    .authors(authors)
                    .limit(512),
            ]);
        }
        let remaining = 256usize.saturating_sub(self.index_authors.len());
        let authors: Vec<_> = trust
            .discovery_authors(2)
            .into_iter()
            .filter(|author| self.index_authors.insert(*author))
            .take(remaining)
            .collect();
        if !authors.is_empty() {
            self.query(vec![
                Filter::new()
                    .kinds([INDEX_KIND, APP_KIND])
                    .authors(authors)
                    .custom_tag(
                        nostr::SingleLetterTag::lowercase(nostr::Alphabet::L),
                        "hashtree",
                    )
                    .limit(256),
            ]);
        }
        let mut ids = Vec::new();
        let mut findings = Vec::new();
        for announcement in results.heads.values() {
            let Some(head) = &announcement.head else {
                continue;
            };
            if !matches(query, &announcement.name, &head.description) {
                continue;
            }
            for pointer in &head.releases {
                if self.pointers.len() >= LIMIT {
                    break;
                }
                if !self.pointers.insert(pointer.id.clone()) {
                    continue;
                }
                let id = EventId::from_hex(&pointer.id)?;
                if self.feedback.len() < LIMIT && self.feedback.insert(id) {
                    findings.push(id.to_hex());
                }
                if results.releases.contains_key(&id) {
                    continue;
                }
                ids.push(id);
                let location = head.payload.clone();
                let cid = pointer.cid.clone();
                let home = home.to_path_buf();
                let permits = permits.clone();
                let (abort, registration) = futures::future::AbortHandle::new_pair();
                self.fetches.insert(id, abort);
                let fetch = futures::future::Abortable::new(
                    async move {
                        let _permit = permits.acquire().await?;
                        query_metadata(async {
                            let repo = Repository::open(&location, &home.join("cache"))?;
                            let event: Event = repo.json(&cid).await?;
                            ensure!(
                                event.id == id,
                                "package pointer returned a different release"
                            );
                            Ok(Update::Events(vec![event]))
                        })
                        .await
                    },
                    registration,
                );
                self.streams.push(
                    stream::once(async move {
                        fetch
                            .await
                            .unwrap_or_else(|_| Ok(Update::Events(Vec::new())))
                    })
                    .boxed_local(),
                );
            }
        }
        for ids in ids.chunks(128) {
            self.query(vec![Filter::new().ids(ids.to_vec()).limit(LIMIT)]);
        }
        let remaining = LIMIT.saturating_sub(self.feedback.len());
        findings.extend(
            results
                .releases(query)?
                .into_iter()
                .filter(|release| self.feedback.insert(release.event.id))
                .take(remaining)
                .map(|release| release.event.id.to_hex()),
        );
        for ids in findings.chunks(128) {
            self.query(vec![
                Filter::new()
                    .kind(Kind::from(nostr_identity::FACT_SNAPSHOT_KIND))
                    .identifiers(ids.to_vec())
                    .limit(512),
                Filter::new()
                    .kind(APP_KIND)
                    .identifiers(ids.iter().map(|id| format!("haps/attestation/{id}")))
                    .limit(512),
            ]);
        }
        let remaining_profiles = 256usize.saturating_sub(self.profile_authors.len());
        let mut profile_keys = Vec::new();
        for author in results
            .heads
            .values()
            .map(|a| a.event.pubkey)
            .chain(results.releases.values().map(|r| r.event.pubkey))
            .chain(results.catalogs.values().flatten().map(|r| r.event.pubkey))
        {
            if profile_keys.len() >= remaining_profiles {
                break;
            }
            if self.profile_authors.insert(author) {
                profile_keys.push(author);
            }
        }
        for chunk in profile_keys.chunks(128) {
            self.query(vec![
                Filter::new()
                    .kind(Kind::Metadata)
                    .authors(chunk.to_vec())
                    .limit(256),
            ]);
        }
        for source in config.sources.values() {
            if !self
                .catalogs
                .insert((source.author.clone(), source.location.clone()))
            {
                continue;
            }
            let (author, location) = (source.author.clone(), source.location.clone());
            let home = home.to_path_buf();
            let query = query.to_owned();
            let permits = permits.clone();
            self.streams.push(
                stream::once(async move {
                    let _permit = permits.acquire().await?;
                    query_metadata(async {
                        let repo = Repository::open(&location, &home.join("cache"))?;
                        let snapshot = repo.catalog(&author).await?;
                        let releases = if query.trim().is_empty() {
                            repo.releases(&snapshot).await?
                        } else {
                            repo.search(&snapshot, &query).await?
                        };
                        Ok(Update::Catalog {
                            author,
                            location,
                            snapshot: Box::new(snapshot),
                            releases,
                        })
                    })
                    .await
                })
                .boxed_local(),
            );
        }
        Ok(())
    }
}

fn emit(
    results: &Results,
    query: &str,
    trust: &Trust,
    config: &Config,
    previous: &mut Option<String>,
    output: &mut impl Write,
) -> Result<()> {
    let rows: Vec<_> = results
        .visible(query, trust)?
        .iter()
        .map(|release| {
            let mut row = release_json(release, trust, &config.aliases);
            let author = release.author();
            if let Some(profile) = results
                .profiles
                .get(&author)
                .and_then(haps::profile::parse_profile_event)
            {
                row["publisher_profile"] = serde_json::json!(profile);
            }
            let coordinate = (author, release.data.package.name.clone());
            if let Some(head) = results
                .heads
                .get(&coordinate)
                .filter(|head| head.head.is_some())
            {
                let (icon, images) = head.listing_artwork();
                if icon.is_some() || !images.is_empty() {
                    row["artwork"] = serde_json::json!({"icon": icon, "images": images});
                }
                let (name, summary, description) = head.listing_metadata();
                if name.is_some() || summary.is_some() || description.is_some() {
                    row["listing"] = serde_json::json!({
                        "name": name,
                        "summary": summary,
                        "description": description,
                    });
                }
            }
            row
        })
        .collect();
    let snapshot = serde_json::to_string(&rows)?;
    if previous.as_ref() != Some(&snapshot) {
        writeln!(output, "{snapshot}")?;
        output.flush()?;
        *previous = Some(snapshot);
    }
    Ok(())
}

pub(super) async fn run(
    home: &Path,
    config: &mut Config,
    trust: &mut Trust,
    query: &str,
    json: bool,
    streaming: bool,
    wait_seconds: Option<u64>,
) -> Result<()> {
    let discovery = Discovery::open(home)?;
    let cached = discovery.events(vec![Filter::new()]).await?;
    let mut results = Results {
        profiles: load_profiles(home)?,
        ..Default::default()
    };
    results.ingest(&cached, trust);
    let mut previous = None;
    if streaming {
        emit(
            &results,
            query,
            trust,
            config,
            &mut previous,
            &mut std::io::stdout(),
        )?;
    }
    // A snapshot has one network budget, including queued follow-up queries.
    // Streaming callers already receive ready rows and can keep discovering.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(wait_seconds.unwrap_or(3));
    let mut pending = Pending {
        streaming,
        ..Default::default()
    };
    // Do not wait for relay setup before starting independent index readers.
    if networking_enabled(config) {
        let home = home.to_path_buf();
        pending.streams.push(
            stream::once(async move {
                Ok(Update::Relay(
                    haps::discovery::relay_bus(&home).await?.map(Arc::new),
                ))
            })
            .boxed_local(),
        );
    }
    pending.query(vec![
        Filter::new()
            .kind(SOFTWARE_KIND)
            .hashtag("haps")
            .limit(LIMIT),
    ]);
    let permits = Arc::new(tokio::sync::Semaphore::new(8));
    results.sources(config, trust, query)?;
    pending.plan(home, config, trust, &results, query, &permits)?;
    let mut pending_discovery = Vec::new();
    let mut trust_dirty = false;
    let mut warned_unavailable = false;
    let mut last_persisted = tokio::time::Instant::now();
    loop {
        let update = if streaming && wait_seconds.is_none() {
            pending.streams.next().await
        } else {
            match tokio::time::timeout_at(deadline, pending.streams.next()).await {
                Ok(update) => update,
                Err(_) => {
                    eprintln!("Showing available results; some sources are still pending.");
                    break;
                }
            }
        };
        let Some(update) = update else { break };
        // Drain only already-ready work: no quiet timer and no wait for another
        // source. This coalesces relay bursts before planning follow-up queries.
        let mut updates = vec![update];
        for _ in 0..127 {
            match pending.streams.next().now_or_never() {
                Some(Some(update)) => updates.push(update),
                _ => break,
            }
        }
        let mut events = BTreeMap::new();
        for update in updates {
            match update {
                Ok(Update::Events(batch)) => {
                    events.extend(batch.into_iter().map(|event| (event.id, event)))
                }
                Ok(Update::Catalog {
                    author,
                    location,
                    snapshot,
                    releases,
                }) => {
                    for source in config
                        .sources
                        .values_mut()
                        .filter(|source| source.author == author && source.location == location)
                    {
                        check_checkpoint(source, &snapshot)?;
                    }
                    results.catalogs.insert((author, location), releases);
                }
                Ok(Update::Relay(Some(bus))) => {
                    pending.lookup(Lookup::default().relays(bus, Duration::from_secs(3))?)
                }
                Ok(Update::Relay(None)) => {}
                Err(error) => {
                    if haps::verbose_diagnostics() {
                        eprintln!(
                            "Search source unavailable; results may be incomplete: {error:#}"
                        );
                    } else if !warned_unavailable {
                        warned_unavailable = true;
                        eprintln!(
                            "Some search sources were unavailable; results may be incomplete."
                        );
                    }
                }
            }
        }
        let events: Vec<_> = events
            .into_values()
            .filter(|event| !results.seen.contains(&event.id))
            .collect();
        let (new_discovery, new_trust) = results.ingest(&events, trust);
        pending_discovery.extend(new_discovery);
        trust_dirty |= new_trust;
        // A relay/index response makes its slower block fallback redundant.
        for event in &events {
            if results.releases.contains_key(&event.id)
                && let Some(fetch) = pending.fetches.remove(&event.id)
            {
                fetch.abort();
            }
        }
        // Emit before persistence; disk writes must not hide ready rows.
        if streaming {
            emit(
                &results,
                query,
                trust,
                config,
                &mut previous,
                &mut std::io::stdout(),
            )?;
            // Coalesce cache/trust writes during streaming so relay bursts do not
            // stall behind repeated discovery-store rebuilds and fsyncs.
            if (!pending_discovery.is_empty() || trust_dirty || results.profiles_dirty)
                && last_persisted.elapsed() >= Duration::from_millis(500)
            {
                if !pending_discovery.is_empty() {
                    discovery
                        .ingest(std::mem::take(&mut pending_discovery))
                        .await?;
                }
                if trust_dirty {
                    save_trust(home, trust)?;
                    trust_dirty = false;
                }
                if results.profiles_dirty {
                    save_profiles(home, &results.profiles)?;
                    results.profiles_dirty = false;
                }
                last_persisted = tokio::time::Instant::now();
            }
        }
        results.sources(config, trust, query)?;
        pending.plan(home, config, trust, &results, query, &permits)?;
    }
    drop(pending);
    if !pending_discovery.is_empty() {
        discovery.ingest(pending_discovery).await?;
    }
    if trust_dirty {
        save_trust(home, trust)?;
    }
    if results.profiles_dirty {
        save_profiles(home, &results.profiles)?;
    }
    save_config(home, config)?;
    if !streaming {
        if json {
            emit(
                &results,
                query,
                trust,
                config,
                &mut previous,
                &mut std::io::stdout(),
            )?;
        } else {
            for release in results.visible(query, trust)? {
                print_release(&release, trust, &config.aliases)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use haps::package_head::{PackageHead, ReleasePointer};

    fn release(keys: &Keys, version: &str, manifest: u8) -> Release {
        let data = ReleaseData {
            schema: "haps.release.v1".into(),
            package: PackageSpec {
                name: "hello".into(),
                version: version.parse().unwrap(),
                target: target().into(),
                description: "Friendly package".into(),
                commands: BTreeMap::new(),
                dependencies: vec![],
                source: None,
                app: None,
                desktop: None,
            },
            manifest: hashtree_core::Cid {
                hash: [manifest; 32],
                key: None,
            }
            .to_string(),
        };
        Release::verify(sign_release(keys, &data).unwrap()).unwrap()
    }

    fn head(keys: &Keys, release: &Release, at: u64) -> Event {
        head_with_artwork(keys, release, at, [])
    }

    fn head_with_artwork(
        keys: &Keys,
        release: &Release,
        at: u64,
        artwork: impl IntoIterator<Item = Tag>,
    ) -> Event {
        let head = PackageHead {
            schema: "haps.package-head.v1".into(),
            description: "Friendly package".into(),
            payload: "https://packages.example.org".into(),
            card: release.data.manifest.clone(),
            releases: vec![ReleasePointer {
                id: release.event.id.to_hex(),
                cid: release.data.manifest.clone(),
                version: release.data.package.version.clone(),
                target: release.data.package.target.clone(),
            }],
        };
        EventBuilder::new(SOFTWARE_KIND, serde_json::to_string(&head).unwrap())
            .tags(
                [
                    Tag::identifier("hello"),
                    Tag::parse(["name", "hello"]).unwrap(),
                    Tag::hashtag("haps"),
                    Tag::parse(["haps_head", "1"]).unwrap(),
                ]
                .into_iter()
                .chain(artwork),
            )
            .custom_created_at(Timestamp::from(at))
            .sign_with_keys(keys)
            .unwrap()
    }

    fn relations(keys: &Keys, kind: Kind, people: &[&Keys], at: u64) -> Event {
        EventBuilder::new(kind, "")
            .tags(people.iter().map(|key| Tag::public_key(key.public_key())))
            .custom_created_at(Timestamp::from(at))
            .sign_with_keys(keys)
            .unwrap()
    }

    #[test]
    fn snapshots_start_empty_then_add_verified_release_and_remove_revoked_trust() {
        let publisher = Keys::generate();
        let me = Keys::generate();
        let release = release(&publisher, "1.0.0", 1);
        let at = Timestamp::now().as_secs() - 3;
        let mut results = Results::default();
        let mut trust = Trust::new(me.public_key().to_hex());
        let mut previous = None;
        let mut output = Vec::new();
        let config = Config::default();
        emit(
            &results,
            "hello friendly",
            &trust,
            &config,
            &mut previous,
            &mut output,
        )
        .unwrap();
        results.ingest(
            &[head(&publisher, &release, at), release.event.clone()],
            &mut trust,
        );
        emit(
            &results,
            "hello friendly",
            &trust,
            &config,
            &mut previous,
            &mut output,
        )
        .unwrap();
        assert_eq!(String::from_utf8(output.clone()).unwrap(), "[]\n");
        let icon = format!("https://cdn.iris.to/{}.png", "ae".repeat(32));
        let screenshot = format!("https://upload.iris.to/{}.png", "bc".repeat(32));
        let profile = EventBuilder::new(
            Kind::Metadata,
            r#"{"display_name":"Field Notes Studio","picture":"https://blossom.primal.net/avatar.jpg","about":"Tools for surveys."}"#,
        )
        .custom_created_at(Timestamp::from(at))
        .sign_with_keys(&publisher)
        .unwrap();
        results.ingest(
            &[
                relations(&me, Kind::ContactList, &[&publisher], at),
                profile,
                head_with_artwork(
                    &publisher,
                    &release,
                    at + 1,
                    [
                        Tag::parse(["icon", &icon]).unwrap(),
                        Tag::parse(["image", &screenshot]).unwrap(),
                        Tag::parse(["image", &screenshot]).unwrap(),
                        Tag::parse(["image", "https://unrelated.example/screenshot.png"]).unwrap(),
                        Tag::parse(["summary", "Field survey notebook"]).unwrap(),
                    ],
                ),
            ],
            &mut trust,
        );
        emit(
            &results,
            "hello friendly",
            &trust,
            &config,
            &mut previous,
            &mut output,
        )
        .unwrap();
        results.ingest(
            &[relations(&me, Kind::MuteList, &[&publisher], at + 1)],
            &mut trust,
        );
        emit(
            &results,
            "hello friendly",
            &trust,
            &config,
            &mut previous,
            &mut output,
        )
        .unwrap();
        let output = String::from_utf8(output).unwrap();
        let snapshots: Vec<serde_json::Value> = output
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(snapshots.len(), 3);
        assert_eq!(snapshots[0], serde_json::json!([]));
        assert_eq!(snapshots[1][0]["release_id"], release.event.id.to_hex());
        assert_eq!(
            snapshots[1][0]["artwork"],
            serde_json::json!({"icon": icon, "images": [screenshot]})
        );
        assert_eq!(
            snapshots[1][0]["publisher_profile"],
            serde_json::json!({
                "name": "Field Notes Studio",
                "picture": "https://blossom.primal.net/avatar.jpg",
                "about": "Tools for surveys."
            })
        );
        assert_eq!(
            snapshots[1][0]["listing"]["summary"],
            serde_json::json!("Field survey notebook")
        );
        assert_eq!(snapshots[2], serde_json::json!([]));
    }

    #[test]
    fn newer_head_replaces_same_version_id_without_reviving_slow_catalog_or_head() {
        let publisher = Keys::generate();
        let old = release(&publisher, "1.0.0", 1);
        let new = release(&publisher, "1.0.0", 2);
        let at = Timestamp::now().as_secs() - 3;
        let old_head = head(&publisher, &old, at);
        let new_head = head(&publisher, &new, at + 1);
        let mut trust = Trust::new(publisher.public_key().to_hex());
        let mut results = Results::default();
        results.ingest(&[old_head.clone(), old.event.clone()], &mut trust);
        assert_eq!(
            results.visible("hello", &trust).unwrap()[0].event.id,
            old.event.id
        );
        results.ingest(&[new_head], &mut trust);
        assert!(
            results.visible("hello", &trust).unwrap().is_empty(),
            "a head alone must not display an unverified pointer"
        );
        results.catalogs.insert(
            (publisher.public_key().to_hex(), "legacy".into()),
            vec![old.clone()],
        );
        results.ingest(&[old_head, new.event.clone()], &mut trust);
        let visible = results.visible("hello", &trust).unwrap();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].event.id, new.event.id);
    }

    #[test]
    fn withdrawing_the_only_vouch_removes_a_release_from_the_next_snapshot() {
        let publisher = Keys::generate();
        let friend = Keys::generate();
        let me = Keys::generate();
        let release = release(&publisher, "2.0.0", 1);
        let at = Timestamp::now().as_secs() - 3;
        let mut trust = Trust::new(me.public_key().to_hex());
        let mut results = Results::default();
        results.ingest(
            &[
                head(&publisher, &release, at),
                release.event.clone(),
                relations(&me, Kind::ContactList, &[&friend], at),
                attest_at(&friend, release.event.id, true, "Checked".into(), at * 1000).unwrap(),
            ],
            &mut trust,
        );
        assert_eq!(results.visible("hello", &trust).unwrap().len(), 1);
        results.ingest(
            &[attest_at(
                &friend,
                release.event.id,
                false,
                "Withdrawn".into(),
                (at + 1) * 1000,
            )
            .unwrap()],
            &mut trust,
        );
        assert!(results.visible("hello", &trust).unwrap().is_empty());
    }

    #[test]
    fn invalid_signed_pointer_or_forged_event_cannot_become_a_result() {
        let publisher = Keys::generate();
        let release = release(&publisher, "1.0.0", 1);
        let at = Timestamp::now().as_secs() - 3;
        let mut forged = serde_json::to_value(&release.event).unwrap();
        forged["content"] = "forged".into();
        let mut trust = Trust::new(publisher.public_key().to_hex());
        let mut results = Results::default();
        results.ingest(
            &[
                head(&publisher, &release, at),
                serde_json::from_value(forged).unwrap(),
            ],
            &mut trust,
        );
        assert!(results.visible("hello", &trust).unwrap().is_empty());
        let mut wrong = head(&publisher, &release, at);
        let mut data: PackageHead = serde_json::from_str(&wrong.content).unwrap();
        data.releases[0].version = "9.0.0".parse().unwrap();
        wrong = EventBuilder::new(SOFTWARE_KIND, serde_json::to_string(&data).unwrap())
            .tags(wrong.tags.iter().cloned())
            .custom_created_at(Timestamp::from(at + 1))
            .sign_with_keys(&publisher)
            .unwrap();
        results.ingest(&[wrong, release.event], &mut trust);
        assert!(results.visible("hello", &trust).is_err());
    }

    #[test]
    fn stream_requires_json_and_plain_json_remains_supported() {
        assert!(Cli::try_parse_from(["haps", "search", "--stream", ""]).is_err());
        assert!(matches!(
            Cli::try_parse_from(["haps", "search", "--json", "--stream", ""])
                .unwrap()
                .command,
            Command::Search(SearchArgs {
                json: true,
                stream: true,
                ..
            })
        ));
        assert!(matches!(
            Cli::try_parse_from(["haps", "search", "--json", ""])
                .unwrap()
                .command,
            Command::Search(SearchArgs {
                json: true,
                stream: false,
                ..
            })
        ));
    }
}
