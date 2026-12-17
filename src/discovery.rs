//! Signed software announcements, a private Hashtree event cache, and relay outbox.
//! Index operators transport publisher signatures; they never become package authors.
use crate::{model::*, repository::Repository, store::VerifiedStore};
use anyhow::{Context, Result, ensure};
use futures::{StreamExt, stream::FuturesUnordered};
use hashtree_core::Cid;
use hashtree_index::{SearchIndex, SearchIndexOptions};
use hashtree_nostr::{NostrEventStore, stored_event_from_nostr_sdk_event};
use hashtree_nostr_pubsub::HashtreeNostrIndexEventBus;
use nostr::{Event, EventBuilder, Filter, Keys, Kind, PublicKey, Tag, nips::nip19::ToBech32};
use nostr_pubsub::{EventBus, EventSource, QueryOptions};
use nostr_pubsub_relay::RelayEventBus;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

pub const SOFTWARE_KIND: Kind = Kind::Custom(32267);
pub(crate) const MAX_SOFTWARE_CONTENT: usize = 16_384;
const LIMIT: usize = 2048;
const INDEX_ID: &str = "haps/discovery-index/v1";

/// True when a signed kind-32267 addressable event represents a null/deleted tombstone.
pub fn is_deleted_software_event(event: &Event) -> bool {
    if event.kind != SOFTWARE_KIND
        || event.content.len() > MAX_SOFTWARE_CONTENT
        || event.tags.len() > 100
    {
        return false;
    }
    let Ok(name) = tag_value(event, "d") else {
        return false;
    };
    if safe_name(name).is_err() || event.verify().is_err() {
        return false;
    }
    if event.tags.iter().any(|t| {
        t.as_slice().first().is_some_and(|k| k == "deleted")
            && t.content().is_none_or(|v| v != "0" && v != "false")
    }) {
        return true;
    }
    let trimmed = event.content.trim();
    if trimmed.is_empty() || trimmed == "{}" {
        let has_android_app = event.tags.iter().any(|t| {
            t.as_slice().first().is_some_and(|k| k == "name")
                && t.content().is_some_and(|v| !v.trim().is_empty())
        }) && event.tags.iter().any(|t| {
            t.as_slice().first().is_some_and(|k| k == "f")
                && t.content().is_some_and(|v| v.starts_with("android-"))
        });
        let has_legacy_catalog = event.tags.iter().any(|t| {
            t.as_slice().first().is_some_and(|k| k == "haps_catalog")
                && t.content().is_some_and(|v| !v.trim().is_empty())
        });
        return !has_android_app && !has_legacy_catalog;
    }
    if trimmed == "null" {
        return true;
    }
    match serde_json::from_str::<serde_json::Value>(trimmed) {
        Ok(serde_json::Value::Null) => true,
        Ok(serde_json::Value::Object(map)) => {
            map.get("deleted") == Some(&serde_json::Value::Bool(true))
                || (map.get("schema").and_then(serde_json::Value::as_str)
                    == Some("haps.package-head.v1")
                    && map
                        .get("releases")
                        .and_then(serde_json::Value::as_array)
                        .is_some_and(Vec::is_empty))
        }
        _ => false,
    }
}

#[derive(Clone, Debug)]
pub struct Announcement {
    pub event: Event,
    pub name: String,
    pub location: String,
    pub head: Option<crate::package_head::PackageHead>,
}
impl Announcement {
    pub fn verify(event: Event) -> Result<Self> {
        event.verify()?;
        ensure!(
            event.kind == SOFTWARE_KIND && event.content.len() <= MAX_SOFTWARE_CONTENT,
            "invalid software announcement"
        );
        let name = tag_value(&event, "d")?.to_owned();
        safe_name(&name)?;
        let head = if event
            .tags
            .iter()
            .any(|tag| tag.as_slice().first().is_some_and(|v| v == "haps_head"))
        {
            ensure!(
                tag_value(&event, "haps_head")? == "1",
                "unsupported package head tag"
            );
            let head: crate::package_head::PackageHead = serde_json::from_str(&event.content)?;
            head.validate()?;
            Some(head)
        } else {
            None
        };
        let location = if head.is_some() {
            String::new()
        } else {
            let location = tag_value(&event, "haps_catalog")?.to_owned();
            validate_location(&location)?;
            location
        };
        ensure!(
            !tag_value(&event, "name")?.is_empty(),
            "missing software name"
        );
        Ok(Self {
            event,
            name,
            location,
            head,
        })
    }
    pub fn listing_artwork(&self) -> (Option<&str>, Vec<String>) {
        let accepts = |url: &str| {
            crate::listing_artwork::supports(
                url,
                &[
                    "https://cdn.iris.to/",
                    "https://upload.iris.to/",
                    crate::listing_artwork::ZAPSTORE_CDN,
                ],
            )
        };
        let icon = tag_value(&self.event, "icon")
            .ok()
            .filter(|url| accepts(url));
        let images = crate::listing_artwork::screenshots(&self.event, accepts);
        (icon, images)
    }

    pub fn listing_metadata(&self) -> (Option<String>, Option<String>, Option<String>) {
        let name = tag_value(&self.event, "name")
            .ok()
            .filter(|value| *value != self.name)
            .and_then(|value| crate::profile::clean_text(value, 160, false));
        let summary = tag_value(&self.event, "summary")
            .ok()
            .and_then(|value| crate::profile::clean_text(value, 360, false));
        let description = tag_value(&self.event, "description")
            .ok()
            .and_then(|value| crate::profile::clean_text(value, 4000, true));
        (name, summary, description)
    }

    pub async fn sign_direct(
        keys: &Keys,
        repo: &Repository,
        snapshot: &crate::repository::Snapshot,
        name: &str,
        payload: &str,
    ) -> Result<Event> {
        Self::sign_direct_with_listing(keys, repo, snapshot, name, payload, None).await
    }

    pub(crate) async fn sign_direct_with_listing(
        keys: &Keys,
        repo: &Repository,
        snapshot: &crate::repository::Snapshot,
        name: &str,
        payload: &str,
        previous: Option<&Announcement>,
    ) -> Result<Event> {
        safe_name(name)?;
        let head = crate::package_head::PackageHead::from_catalog(
            repo,
            snapshot,
            &keys.public_key().to_hex(),
            name,
            payload,
        )
        .await?;
        let content = serde_json::to_string(&head)?;
        let mut tags = vec![
            Tag::identifier(name),
            Tag::parse(["name", name])?,
            Tag::hashtag("haps"),
            Tag::parse(["haps_head", "1"])?,
        ];
        let mut game_tags = Vec::new();
        if let Some(pointer) = head
            .releases
            .iter()
            .filter(|r| r.target == IRIS_GAME_TARGET)
            .max_by_key(|r| &r.version)
        {
            let game = head.verify_release(
                pointer,
                repo.json(&pointer.cid).await?,
                &keys.public_key().to_hex(),
                name,
            )?;
            game_tags.push(Tag::hashtag("iris-game"));
            // Listings follow the verified publisher's canonical, link-previewable game page.
            game_tags.push(Tag::reference(crate::model::game_page_url(
                &game.event.pubkey,
                &game.data.package.name,
            )?));
        }
        if let Some(listing) = previous {
            ensure!(
                listing.name == name && listing.event.pubkey == keys.public_key(),
                "listing predecessor belongs to a different package"
            );
            // Upgrade old Play links once even if the package head content is unchanged.
            if listing.head.is_some()
                && listing.event.content == content
                && game_tags
                    .iter()
                    .all(|tag| listing.event.tags.as_slice().contains(tag))
            {
                return Ok(listing.event.clone());
            }
            let publisher_npub = keys.public_key().to_bech32()?;
            tags[1] = Tag::parse(["name", tag_value(&listing.event, "name")?])?;
            // The publisher owns the listing. Replace the routing tags generated
            // above, keeping ordered artwork, categories and other metadata.
            tags.extend(
                listing
                    .event
                    .tags
                    .iter()
                    .filter(|tag| {
                        let fields = tag.as_slice();
                        let value = fields.get(1).map(String::as_str);
                        match fields[0].as_str() {
                            "d" | "name" | "haps_catalog" | "haps_head" => false,
                            "t" => !matches!(value, Some("haps" | "iris-game")),
                            "r" => !value
                                .is_some_and(|url| is_managed_game_url(url, &publisher_npub, name)),
                            _ => true,
                        }
                    })
                    .cloned(),
            );
        }
        tags.extend(game_tags);
        let event = EventBuilder::new(SOFTWARE_KIND, content)
            .tags(tags)
            .sign_with_keys(keys)?;
        ensure!(
            retained(&event),
            "generated package listing exceeds discovery limits or is invalid"
        );
        Ok(event)
    }
    pub fn sign(keys: &Keys, package: &PackageSpec, location: &str) -> Result<Event> {
        safe_name(&package.name)?;
        validate_location(location)?;
        let mut tags = vec![
            Tag::identifier(&package.name),
            Tag::parse(["name", &package.name])?,
            Tag::hashtag("haps"),
            Tag::parse(["haps_catalog", location])?,
        ];
        if let Some(source) = &package.source {
            tags.push(Tag::parse(["repository", &source.git])?);
        }
        let event = EventBuilder::new(SOFTWARE_KIND, &package.description)
            .tags(tags)
            .sign_with_keys(keys)?;
        Self::verify(event.clone())?;
        Ok(event)
    }
    pub fn author(&self) -> String {
        self.event.pubkey.to_hex()
    }
}

fn is_managed_game_url(url: &str, publisher_npub: &str, name: &str) -> bool {
    if url.starts_with("https://games.iris.to/?game=") {
        return true;
    }
    let Some(rest) = url.strip_prefix("https://games.iris.to/") else {
        return false;
    };
    let path = rest.strip_prefix("#/").unwrap_or(rest);
    let path = path.split('?').next().unwrap_or(path).trim_end_matches('/');
    path.strip_prefix(publisher_npub)
        .and_then(|tail| tail.strip_prefix('/'))
        .and_then(|tail| tail.strip_prefix(name))
        .is_some_and(|tail| tail.is_empty() || tail == "/play")
}

pub(crate) fn validate_location(location: &str) -> Result<()> {
    ensure!(location.len() <= 2048, "catalog location too long");
    if location.starts_with("htree://") {
        if let Some(hash) = location.strip_prefix("htree://nhash") {
            hashtree_core::nhash_decode(&format!("nhash{hash}"))?;
        } else {
            hashtree_client::Reference::parse(location)?;
        }
    } else {
        let url = reqwest::Url::parse(location)?;
        ensure!(
            matches!(url.scheme(), "https" | "http")
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "discovered catalog must be an HTTP or Hashtree URL without credentials"
        );
    }
    Ok(())
}

fn retained(event: &Event) -> bool {
    let index_kind = crate::event_catalog::INDEX_KIND;
    if event.kind != SOFTWARE_KIND && event.kind != APP_KIND && event.kind != index_kind {
        return false;
    }
    if event.created_at.as_secs() > nostr::Timestamp::now().as_secs().saturating_add(600)
        || serde_json::to_vec(event).map_or(true, |bytes| bytes.len() > 32_768)
    {
        return false;
    }
    if event.kind == SOFTWARE_KIND {
        Announcement::verify(event.clone()).is_ok() || is_deleted_software_event(event)
    } else if event.kind == index_kind {
        crate::event_catalog::IndexAnnouncement::verify(event.clone()).is_ok()
    } else {
        Release::verify(event.clone()).is_ok()
            || crate::event_catalog::IndexAnnouncement::verify(event.clone()).is_ok()
    }
}

#[derive(Default, Serialize, Deserialize)]
struct CacheHead {
    root: Option<String>,
}

struct CacheState {
    root: Option<Cid>,
    store: std::sync::Arc<VerifiedStore>,
}
pub struct Discovery {
    home: PathBuf,
    // Serialize independent readers/writers before retiring a private generation.
    _guard: std::fs::File,
    cache: tokio::sync::Mutex<CacheState>,
}
fn generation(home: &Path, root: Option<&Cid>) -> PathBuf {
    home.join("discovery/roots").join(
        root.map(|cid| hex::encode(cid.hash))
            .unwrap_or_else(|| "empty".into()),
    )
}
async fn cached_events(state: &CacheState, filters: Vec<Filter>) -> Result<Vec<Event>> {
    let bus = HashtreeNostrIndexEventBus::new(
        state.store.clone(),
        state.root.clone(),
        EventSource::local_index("haps-private"),
    );
    Ok(bus
        .query(filters, QueryOptions { limit: Some(LIMIT) })
        .await?
        .events
        .into_iter()
        .map(|e| e.event.into_event())
        .collect())
}
impl Discovery {
    pub fn open(home: &Path) -> Result<Self> {
        let guard = lock(&home.join("discovery/cache.lock"))?;
        let path = home.join("discovery/root.json");
        let head: CacheHead = if path.exists() {
            read_json(&path)?
        } else {
            CacheHead::default()
        };
        let root = head.root.as_deref().map(Cid::parse).transpose()?;
        let store = VerifiedStore::new(&generation(home, root.as_ref()), None)?;
        Ok(Self {
            home: home.into(),
            _guard: guard,
            cache: tokio::sync::Mutex::new(CacheState { root, store }),
        })
    }
    pub async fn ingest(&self, events: impl IntoIterator<Item = Event>) -> Result<usize> {
        self.write_events(events, false).await
    }
    pub async fn replace_events(&self, events: impl IntoIterator<Item = Event>) -> Result<usize> {
        self.write_events(events, true).await
    }
    async fn write_events(
        &self,
        events: impl IntoIterator<Item = Event>,
        replace: bool,
    ) -> Result<usize> {
        // Bound work on untrusted streams while preventing invalid/unrelated
        // events from starving valid discovery records out of the retention cap.
        let mut incoming = BTreeMap::new();
        for event in events.into_iter().take(LIMIT * 8) {
            if incoming.len() >= LIMIT {
                break;
            }
            if !incoming.contains_key(&event.id) && retained(&event) {
                incoming.insert(event.id, event);
            }
        }
        if incoming.is_empty() && !replace {
            return Ok(0);
        }
        let mut state = self.cache.lock().await;
        let previous = cached_events(&state, vec![Filter::new()]).await?;
        let mut merged: BTreeMap<_, _> = previous
            .iter()
            .filter(|_| !replace)
            .map(|event| (event.id, event.clone()))
            .collect();
        let mut count = 0;
        for (id, event) in incoming {
            if let std::collections::btree_map::Entry::Vacant(slot) = merged.entry(id) {
                slot.insert(event);
                count += 1;
            }
        }
        if count == 0 && !replace {
            return Ok(0);
        }
        // Keep the newest addressable record before applying the retention cap.
        let mut latest = BTreeMap::<(nostr::PublicKey, Kind, String), Event>::new();
        for event in merged.into_values() {
            let key = (event.pubkey, event.kind, tag_value(&event, "d")?.to_owned());
            if latest.get(&key).is_none_or(|old| newer(&event, old)) {
                latest.insert(key, event);
            }
        }
        let mut events: Vec<_> = latest.into_values().collect();
        events.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        events.truncate(LIMIT);
        if events
            .iter()
            .map(|e| e.id)
            .collect::<std::collections::BTreeSet<_>>()
            == previous.iter().map(|e| e.id).collect()
        {
            return Ok(0);
        }
        let roots = self.home.join("discovery/roots");
        fs::create_dir_all(&roots)?;
        let staging = tempfile::tempdir_in(&roots)?;
        let store = VerifiedStore::new(staging.path(), None)?;
        let root = NostrEventStore::new(store)
            .build(None, events.iter().map(stored_event_from_nostr_sdk_event))
            .await?;
        let destination = generation(&self.home, root.as_ref());
        if !destination.exists() {
            fs::rename(staging.path(), &destination)?;
        }
        let next = CacheState {
            store: VerifiedStore::new(&destination, None)?,
            root: root.clone(),
        };
        let verified = cached_events(&next, vec![Filter::new()]).await?;
        ensure!(
            verified
                .iter()
                .map(|e| e.id)
                .collect::<std::collections::BTreeSet<_>>()
                == events.iter().map(|e| e.id).collect(),
            "new discovery generation failed validation"
        );
        atomic_write(
            &self.home.join("discovery/root.json"),
            &serde_json::to_vec(&CacheHead {
                root: root.as_ref().map(ToString::to_string),
            })?,
        )?;
        let old = generation(&self.home, state.root.as_ref());
        *state = next;
        // Only regenerable private event-cache blocks are collected, after commit.
        if old != destination && old.exists() {
            fs::remove_dir_all(old)?;
        }
        Ok(count)
    }
    pub async fn events(&self, filters: Vec<Filter>) -> Result<Vec<Event>> {
        cached_events(&*self.cache.lock().await, filters).await
    }
    pub async fn announcements(&self, publisher: Option<PublicKey>) -> Result<Vec<Announcement>> {
        let mut filter = Filter::new().kind(SOFTWARE_KIND);
        if let Some(publisher) = publisher {
            filter = filter.author(publisher);
        }
        let mut latest = BTreeMap::<(String, String), Event>::new();
        for event in self.events(vec![filter]).await? {
            let Ok(name) = tag_value(&event, "d") else {
                continue;
            };
            let key = (event.pubkey.to_hex(), name.to_owned());
            if latest.get(&key).is_none_or(|old| newer(&event, old)) {
                latest.insert(key, event);
            }
        }
        let mut announcements = Vec::new();
        for event in latest.into_values() {
            if is_deleted_software_event(&event) {
                continue;
            }
            announcements.push(Announcement::verify(event)?);
        }
        Ok(announcements)
    }
    /// Query currently available records, never a proof of absence. The duration
    /// is a response deadline, not a mandatory observation period after EOSE.
    pub async fn refresh(
        &self,
        bus: &RelayEventBus,
        publisher: Option<PublicKey>,
        window: Duration,
    ) -> Result<usize> {
        self.lookup(
            Some(std::sync::Arc::new(bus.clone())),
            publisher,
            None,
            window,
        )
        .await
    }
    pub async fn lookup(
        &self,
        relay: Option<std::sync::Arc<RelayEventBus>>,
        publisher: Option<PublicKey>,
        name: Option<&str>,
        window: Duration,
    ) -> Result<usize> {
        self.lookup_sources(relay, &[], publisher, name, None, window)
            .await
    }
    pub async fn lookup_sources(
        &self,
        relay: Option<std::sync::Arc<RelayEventBus>>,
        indexes: &[(String, String)],
        publisher: Option<PublicKey>,
        name: Option<&str>,
        query: Option<&str>,
        window: Duration,
    ) -> Result<usize> {
        let lookup = self.event_lookup(relay, indexes, window).await?;
        let mut filter = Filter::new().kind(SOFTWARE_KIND).limit(LIMIT);
        if let Some(publisher) = publisher {
            filter = filter.author(publisher);
        }
        if let Some(name) = name {
            filter = filter.identifier(name);
        } else {
            filter = filter.hashtag("haps");
        }
        let mut latest_by_addr = BTreeMap::<(String, String), Event>::new();
        for event in lookup.query(vec![filter]).await? {
            let Ok(d) = tag_value(&event, "d") else {
                continue;
            };
            let key = (event.pubkey.to_hex(), d.to_owned());
            if latest_by_addr
                .get(&key)
                .is_none_or(|old| newer(&event, old))
            {
                latest_by_addr.insert(key, event);
            }
        }
        let mut announcements = Vec::new();
        let mut tombstones = Vec::new();
        for event in latest_by_addr.into_values() {
            if is_deleted_software_event(&event) {
                tombstones.push(event);
                continue;
            }
            let Ok(announcement) = Announcement::verify(event) else {
                continue;
            };
            if let Some(query) = query {
                // NIP-50 searches event content, but package names are in `d` tags.
                // Match the bounded package metadata locally, including queries
                // whose words span the name and description, before fetching releases.
                let description = announcement
                    .head
                    .as_ref()
                    .map(|head| head.description.as_str())
                    .unwrap_or(&announcement.event.content);
                let text = format!("{} {description}", announcement.name).to_lowercase();
                if !query
                    .split_whitespace()
                    .all(|term| text.contains(&term.to_lowercase()))
                {
                    continue;
                }
            }
            announcements.push(announcement);
        }
        let ids: Vec<_> = announcements
            .iter()
            .filter_map(|announcement| announcement.head.as_ref())
            .flat_map(|head| head.releases.iter())
            .filter_map(|pointer| nostr::EventId::from_hex(&pointer.id).ok())
            .collect();
        let mut events: Vec<_> = announcements
            .into_iter()
            .map(|a| a.event)
            .chain(tombstones)
            .collect();
        if !ids.is_empty() {
            events.extend(
                lookup
                    .query(vec![Filter::new().ids(ids).limit(LIMIT)])
                    .await?,
            );
        }
        self.ingest(events).await
    }
    /// Ordinary Nostr filters across cached events, known indexes, and relays.
    /// This also discovers index roots; package kinds are a caller concern.
    pub async fn event_lookup(
        &self,
        relay: Option<std::sync::Arc<RelayEventBus>>,
        indexes: &[(String, String)],
        window: Duration,
    ) -> Result<crate::lookup::Lookup> {
        let state = self.cache.lock().await;
        let bus = HashtreeNostrIndexEventBus::new(
            state.store.clone(),
            state.root.clone(),
            EventSource::local_index("haps-private"),
        );
        let mut lookup =
            crate::lookup::Lookup::default().index("haps-private", std::sync::Arc::new(bus))?;
        for (location, author) in indexes {
            let reader = crate::index_reader::IndexReader::new(&self.home, location, author)
                .with_timeout(window);
            lookup = lookup.index(&format!("{author}:{location}"), std::sync::Arc::new(reader))?;
        }
        if let Some(relay) = relay {
            lookup = lookup.relays(relay, window)?;
        }
        Ok(lookup)
    }
    pub fn queue(&self, events: &[Event]) -> Result<()> {
        let dir = self.home.join("discovery/outbox");
        fs::create_dir_all(&dir)?;
        ensure!(
            fs::read_dir(&dir)?.count().saturating_add(events.len()) <= 10_000,
            "publication outbox is full; run haps sync"
        );
        for event in events {
            ensure!(
                retained(event) || crate::feedback::valid(event),
                "unsupported publication event"
            );
            atomic_write(
                &dir.join(format!("{}.json", event.id)),
                &serde_json::to_vec(event)?,
            )?;
        }
        Ok(())
    }
    pub async fn flush(&self, bus: &RelayEventBus) -> Result<usize> {
        self.flush_selected(bus, None).await
    }
    /// Require positive relay acknowledgements only for this publication.
    /// Unrelated historical entries remain durable for an explicit `sync`.
    pub async fn flush_events(&self, bus: &RelayEventBus, events: &[Event]) -> Result<usize> {
        ensure!(!events.is_empty(), "publication has no required events");
        let ids = events.iter().map(|event| event.id).collect();
        self.flush_selected(bus, Some(&ids)).await
    }
    pub fn pending(&self) -> Result<usize> {
        let dir = self.home.join("discovery/outbox");
        if !dir.exists() {
            return Ok(0);
        }
        Ok(fs::read_dir(dir)?.count())
    }
    async fn flush_selected(
        &self,
        bus: &RelayEventBus,
        ids: Option<&std::collections::BTreeSet<nostr::EventId>>,
    ) -> Result<usize> {
        bus.client()
            .wait_for_connection(Duration::from_secs(3))
            .await;
        let dir = self.home.join("discovery/outbox");
        if !dir.exists() {
            ensure!(
                ids.is_none(),
                "required publication events are missing from the outbox"
            );
            return Ok(0);
        }
        let mut pending = 0;
        let mut found = std::collections::BTreeSet::new();
        for entry in fs::read_dir(&dir)? {
            let path = entry?.path();
            if let Some(ids) = ids
                && !path
                    .file_stem()
                    .and_then(|name| name.to_str())
                    .and_then(|id| nostr::EventId::from_hex(id).ok())
                    .is_some_and(|id| ids.contains(&id))
            {
                continue;
            }
            let event: Event = read_json(&path)?;
            ensure!(
                path.file_stem().and_then(|name| name.to_str()) == Some(&event.id.to_hex()),
                "queued event ID does not match its filename"
            );
            found.insert(event.id);
            ensure!(
                retained(&event) || crate::feedback::valid(&event),
                "invalid queued event"
            );
            // EventBus::publish only acknowledges an in-memory send queue.
            // Keep the durable copy until an actual relay sends a positive OK.
            let result = tokio::time::timeout(Duration::from_secs(10), async {
                // The SDK's multi-relay send waits for *all* acknowledgements
                // before returning any successes. A silent relay must not hide
                // a positive OK already received for this exact event.
                let mut sends: FuturesUnordered<_> = bus
                    .relays()
                    .iter()
                    .map(|relay| bus.client().send_event_to([relay.as_str()], &event))
                    .collect();
                let mut failures = Vec::new();
                while let Some(result) = sends.next().await {
                    if matches!(&result, Ok(output) if !output.success.is_empty()) {
                        return Ok(());
                    }
                    failures.push(format!("{result:?}"));
                }
                Err(failures)
            })
            .await;
            if matches!(result, Ok(Ok(()))) {
                fs::remove_file(path)?;
            } else {
                eprintln!("Announcement {} remains queued: {:?}", event.id, result);
                pending += 1;
            }
        }
        if let Some(ids) = ids {
            ensure!(
                ids.is_subset(&found),
                "required publication events are missing from the outbox"
            );
        }
        Ok(pending)
    }
    pub async fn import_index(&self, location: &str, author: &str) -> Result<usize> {
        self.lookup_index(location, author, None, None).await
    }
    pub async fn lookup_index(
        &self,
        location: &str,
        author: &str,
        query: Option<&str>,
        publisher: Option<PublicKey>,
    ) -> Result<usize> {
        let mut filter =
            Filter::new().kinds([SOFTWARE_KIND, APP_KIND, crate::event_catalog::INDEX_KIND]);
        if let Some(publisher) = publisher {
            filter = filter.author(publisher);
        }
        if let Some(query) = query {
            filter = filter.kind(SOFTWARE_KIND).search(query);
        }
        let report = crate::index_reader::IndexReader::new(&self.home, location, author)
            .query(vec![filter], QueryOptions { limit: Some(LIMIT) })
            .await?;
        self.ingest(
            report
                .events
                .into_iter()
                .map(|event| event.event.into_event()),
        )
        .await
    }
    pub async fn export_index(&self, out: &Path, keys: &Keys) -> Result<()> {
        let _guard = lock(&out.join("._index.lock"))?;
        crate::model::cleanup_legacy_lock(&out.join("index.lock"));
        let previous = out.join("index.json");
        let root = self.cache.lock().await.root.clone();
        let sequence = if previous.exists() {
            let event: Event = read_json(&previous)?;
            verify_event(&event)?;
            ensure!(
                event.pubkey == keys.public_key(),
                "index belongs to another publisher"
            );
            let head: IndexHead = serde_json::from_str(&event.content)?;
            ensure!(
                tag_value(&event, "d")? == INDEX_ID && head.schema == "haps.discovery.v1",
                "invalid previous index head"
            );
            if head.root == root.as_ref().map(ToString::to_string) {
                return Ok(());
            }
            head.sequence
                .checked_add(1)
                .context("index sequence overflow")?
        } else {
            1
        };
        let state = self.cache.lock().await;
        let root = state.root.clone();
        // Build an immutable export generation, then swap only its signed head.
        copy_blocks(&generation(&self.home, root.as_ref()), &out.join("blobs"))?;
        drop(state);
        let repo = Repository::local(out.to_path_buf())?;
        let index = SearchIndex::new(repo.store.clone(), SearchIndexOptions::default());
        let mut search = None;
        for announcement in self.announcements(None).await? {
            let cid = repo.put_json(&announcement.event).await?;
            let terms = index.parse_keywords(&format!(
                "{} {}",
                announcement.name, announcement.event.content
            ));
            search = Some(
                index
                    .index(
                        search.as_ref(),
                        "",
                        &terms,
                        &announcement.event.id.to_hex(),
                        &cid,
                    )
                    .await?,
            );
        }
        let event = sign(
            keys,
            INDEX_ID,
            &IndexHead {
                schema: "haps.discovery.v1".into(),
                sequence,
                root: root.map(|c| c.to_string()),
                search: search.map(|c| c.to_string()),
            },
        )?;
        atomic_write(&previous, &serde_json::to_vec(&event)?)
    }
}
#[derive(Serialize, Deserialize)]
pub(crate) struct IndexHead {
    pub schema: String,
    pub sequence: u64,
    pub root: Option<String>,
    #[serde(default)]
    pub search: Option<String>,
}
fn newer(a: &Event, b: &Event) -> bool {
    a.created_at > b.created_at || (a.created_at == b.created_at && a.id < b.id)
}
fn copy_blocks(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    if !from.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            copy_blocks(&entry.path(), &to.join(entry.file_name()))?;
        } else if entry.file_type()?.is_file() {
            fs::copy(entry.path(), to.join(entry.file_name()))?;
        }
    }
    Ok(())
}

/// Public relays that commonly carry package heads and releases. Hashtree's
/// shared defaults do not, so a fresh install could not resolve a
/// publisher-qualified package. Records stay verified against their signers.
pub const PACKAGE_RELAYS: &[&str] = &[
    "wss://vault.iris.to",
    "wss://relay.primal.net",
    "wss://relay.damus.io",
];

/// Extend Hashtree's unchanged default relay set with package relays. An
/// explicit `NOSTR_RELAYS` or a customized relay list is used as given.
pub fn package_relays(configured: Vec<String>, explicit: bool) -> Vec<String> {
    if explicit
        || configured
            .iter()
            .map(String::as_str)
            .ne(hashtree_config::DEFAULT_RELAYS.iter().copied())
    {
        return configured;
    }
    let mut relays = configured;
    for relay in PACKAGE_RELAYS {
        if !relays.iter().any(|known| known == relay) {
            relays.push((*relay).to_owned());
        }
    }
    relays
}

/// Resolve effective relay URLs, preferring a reachable local daemon and
/// returning an empty list when relays are explicitly disabled.
fn resolve_relays(
    daemon_url: Option<&str>,
    local_only: bool,
    configured: Vec<String>,
    explicit_env: bool,
) -> Result<Vec<String>> {
    if let Some(daemon) = daemon_url {
        return Ok(vec![format!(
            "{}/ws",
            daemon.replacen("http://", "ws://", 1)
        )]);
    }
    ensure!(!local_only, "local Hashtree daemon is unavailable");
    Ok(package_relays(configured, explicit_env))
}

/// Reuse the shared daemon when available, respecting its local-only setting.
/// Returns `Ok(None)` when relays are explicitly empty and no local daemon is
/// available so callers can continue cleanly with local cache and indexes.
pub async fn relay_bus(home: &Path) -> Result<Option<RelayEventBus>> {
    let config = hashtree_client::ClientConfig::from_env()?;
    relay_bus_from_config(home, config, std::env::var_os("NOSTR_RELAYS").is_some()).await
}

async fn relay_bus_from_config(
    home: &Path,
    config: hashtree_client::ClientConfig,
    explicit_relays: bool,
) -> Result<Option<RelayEventBus>> {
    let client = hashtree_client::Client::new(config.clone(), &home.join("cache/transport"))?;
    let relays = resolve_relays(
        client.daemon_url().await,
        config.local_only,
        config.relays,
        explicit_relays,
    )?;
    if relays.is_empty() {
        return Ok(None);
    }
    // Discovery, social trust, feedback and comments in one command share the
    // same connections. A silent relay must not add another connection wait to
    // every phase of the operation.
    static BUSES: std::sync::OnceLock<
        tokio::sync::Mutex<std::collections::BTreeMap<Vec<String>, RelayEventBus>>,
    > = std::sync::OnceLock::new();
    let buses = BUSES.get_or_init(Default::default);
    if let Some(bus) = buses.lock().await.get(&relays).cloned() {
        return Ok(Some(bus));
    }
    let bus = RelayEventBus::new(relays.clone(), Duration::from_secs(3)).await?;
    // Wait only for the first usable connection, never for every configured
    // relay. Query streams will deliver other relays' events when they arrive.
    // Pool notifications contain events/messages, not connection status. Waiting
    // on that channel before sending a query needlessly consumes the deadline.
    // Subscribe to each relay's status channel before checking its state, so a
    // connection racing with setup cannot be missed.
    let mut connections = FuturesUnordered::new();
    for relay in bus.client().relays().await.into_values() {
        connections.push(async move {
            let mut notifications = relay.notifications();
            loop {
                if relay.is_connected() {
                    return true;
                }
                if notifications.recv().await.is_err() {
                    return false;
                }
            }
        });
    }
    let _ = tokio::time::timeout(Duration::from_secs(3), async {
        while let Some(connected) = connections.next().await {
            if connected {
                break;
            }
        }
    })
    .await;
    buses.lock().await.insert(relays, bus.clone());
    Ok(Some(bus))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn iris_game_links_follow_the_publisher_and_preserve_the_listing() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let payload = tmp.path().join("payload");
        fs::create_dir(&payload)?;
        fs::write(payload.join("game.json"), "{}")?;
        let repo = Repository::local(tmp.path().join("catalog"))?;
        let keys = Keys::generate();
        let publisher = keys.public_key();
        let mut package: PackageSpec = toml::from_str(
            r#"name = "pond-hop"
            version = "10.0.0"
            target = "native-test"
            description = "Hop across the pond""#,
        )?;
        let location = "https://example.test/catalog";
        let native = repo.publish(&keys, package.clone(), &payload).await?;
        assert!(tag_value(&native.event, "r").is_err());
        let snapshot = repo.catalog(&publisher.to_hex()).await?;
        let head = Announcement::sign_direct(&keys, &repo, &snapshot, "pond-hop", location).await?;
        assert!(tag_value(&head, "r").is_err());
        assert_eq!(tag_value(&head, "t")?, "haps");

        package.target = "iris-game-v1".into();
        package.version = "1.10.0".parse()?;
        fs::write(payload.join("game.json"), r#"{"title":"Pond Hop"}"#)?;
        let game = repo.publish(&keys, package.clone(), &payload).await?;
        let mut invalid = game.data.clone();
        invalid.package.name = "pond&nhash=other".into();
        assert!(sign_release(&keys, &invalid).is_err());
        let mut invalid = game.data.clone();
        invalid.manifest = "invalid-manifest".into();
        assert!(sign_release(&keys, &invalid).is_err());
        let manifest = Cid::parse(&game.data.manifest)?;
        assert!(manifest.key.is_none());
        let nhash = crate::event_catalog::root_hash(&manifest)?;
        let game_page = format!("https://games.iris.to/{}/pond-hop", publisher.to_bech32()?);
        let legacy_hash_play = format!(
            "https://games.iris.to/#/{}/pond-hop/play",
            publisher.to_bech32()?
        );
        let legacy_path_play = format!(
            "https://games.iris.to/{}/pond-hop/play",
            publisher.to_bech32()?
        );
        assert_eq!(tag_value(&game.event, "r")?, game_page);
        package.version = "1.10.1".parse()?;
        let same_files = repo.publish(&keys, package.clone(), &payload).await?;
        assert_eq!(tag_value(&same_files.event, "r")?, game_page);
        // The last packed game is older and the highest release is native.
        package.version = "1.9.0".parse()?;
        fs::write(payload.join("game.json"), r#"{"title":"Pond"}"#)?;
        let older = repo.publish(&keys, package, &payload).await?;
        assert_eq!(tag_value(&older.event, "r")?, game_page);
        let snapshot = repo.catalog(&publisher.to_hex()).await?;
        let mixed =
            Announcement::sign_direct(&keys, &repo, &snapshot, "pond-hop", location).await?;
        assert_eq!(tag_value(&mixed, "r")?, game_page);
        assert!(mixed.tags.as_slice().contains(&Tag::hashtag("iris-game")));

        // Replace all legacy game link forms even if the package head itself has not changed.
        let prior = Announcement::verify(
            EventBuilder::new(SOFTWARE_KIND, mixed.content)
                .tags([
                    Tag::identifier("pond-hop"),
                    Tag::parse(["name", "Pond Hop"])?,
                    Tag::hashtag("haps"),
                    Tag::parse(["haps_head", "1"])?,
                    Tag::parse(["summary", "Make a splash"])?,
                    Tag::parse(["description", "A longer description"])?,
                    Tag::parse(["icon", "icon.png"])?,
                    Tag::parse(["image", "first.png"])?,
                    Tag::parse(["image", "second.png"])?,
                    Tag::hashtag("action"),
                    Tag::hashtag("multiplayer"),
                    Tag::parse(["website", "https://example.test/pond"])?,
                    Tag::reference("https://example.test/source"),
                    Tag::hashtag("iris-game"),
                    Tag::reference(format!(
                        "https://games.iris.to/?game={}/pond-hop",
                        publisher.to_bech32()?
                    )),
                    Tag::reference(format!("{legacy_hash_play}?nhash={nhash}")),
                    Tag::reference(legacy_hash_play),
                    Tag::reference(legacy_path_play),
                ])
                .sign_with_keys(&keys)?,
        )?;
        let sign = |previous| {
            Announcement::sign_direct_with_listing(
                &keys,
                &repo,
                &snapshot,
                "pond-hop",
                location,
                Some(previous),
            )
        };
        let updated = Announcement::verify(sign(&prior).await?)?;
        assert_eq!(updated.event.content, prior.event.content);
        let game_link = |tag: &Tag| {
            let v = tag.as_slice();
            v[0] == "r" && v[1].starts_with("https://games.iris.to/")
        };
        let metadata = |event: &Event| {
            event
                .tags
                .iter()
                .filter(|t| !game_link(t))
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(metadata(&updated.event), metadata(&prior.event));
        let game_links = updated.event.tags.iter().filter(|t| game_link(t));
        assert!(game_links.eq([&Tag::reference(game_page)]));
        assert_eq!(tag_value(&updated.event, "name")?, "Pond Hop");
        assert_eq!(tag_value(&updated.event, "summary")?, "Make a splash");
        assert_eq!(sign(&updated).await?, updated.event);
        Ok(())
    }

    #[test]
    fn package_relays_extend_only_unchanged_hashtree_defaults() {
        let defaults: Vec<String> = hashtree_config::DEFAULT_RELAYS
            .iter()
            .map(|relay| relay.to_string())
            .collect();
        let relays = package_relays(defaults.clone(), false);
        assert_eq!(&relays[..defaults.len()], &defaults[..]);
        for relay in PACKAGE_RELAYS {
            assert_eq!(relays.iter().filter(|known| known == relay).count(), 1);
        }
        // NOSTR_RELAYS and a customized relay list are explicit choices.
        assert_eq!(package_relays(defaults.clone(), true), defaults);
        assert!(package_relays(Vec::new(), true).is_empty());
        assert!(package_relays(Vec::new(), false).is_empty());
        let custom = vec!["wss://relay.example".to_string()];
        assert_eq!(package_relays(custom.clone(), false), custom);
    }

    #[tokio::test]
    async fn relay_bus_returns_none_for_explicit_empty_relays_without_daemon() -> Result<()> {
        assert!(resolve_relays(None, false, Vec::new(), true)?.is_empty());
        assert_eq!(
            resolve_relays(Some("http://127.0.0.1:8080"), false, Vec::new(), true)?,
            vec!["ws://127.0.0.1:8080/ws".to_string()]
        );
        assert!(resolve_relays(None, true, Vec::new(), true).is_err());

        let tmp = tempfile::tempdir()?;
        let config = hashtree_client::ClientConfig {
            daemon_url: None,
            local_only: false,
            relays: Vec::new(),
            read_servers: Vec::new(),
            resolve_window: Duration::from_secs(1),
            request_timeout: Duration::from_secs(1),
        };
        let bus = relay_bus_from_config(tmp.path(), config, true).await?;
        assert!(bus.is_none());

        // Discovery lookup and local cache still work cleanly with zero relays.
        let discovery = Discovery::open(tmp.path())?;
        let keys = Keys::generate();
        let pkg: PackageSpec = toml::from_str(
            r#"name = "offline-app"
            version = "1.0.0"
            target = "native-test"
            description = "Works without relays""#,
        )?;
        let event = Announcement::sign(&keys, &pkg, "https://example.test/catalog")?;
        discovery.ingest([event.clone()]).await?;
        let count = discovery
            .lookup_sources(
                bus.map(std::sync::Arc::new),
                &[],
                Some(keys.public_key()),
                Some("offline-app"),
                None,
                Duration::from_millis(50),
            )
            .await?;
        assert_eq!(count, 0);
        let announcements = discovery.announcements(Some(keys.public_key())).await?;
        assert_eq!(announcements.len(), 1);
        assert_eq!(announcements[0].event.id, event.id);
        Ok(())
    }

    #[tokio::test]
    async fn newer_null_software_replacement_removes_cached_announcement() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let discovery = Discovery::open(tmp.path())?;
        let keys = Keys::generate();
        let pkg: PackageSpec = toml::from_str(
            r#"name = "wolfenberg"
            version = "0.2.0"
            target = "iris-game-v1"
            description = "Stealth fortress""#,
        )?;
        let live = EventBuilder::new(SOFTWARE_KIND, &pkg.description)
            .tags([
                Tag::identifier(&pkg.name),
                Tag::parse(["name", &pkg.name])?,
                Tag::hashtag("haps"),
                Tag::parse(["haps_catalog", "https://example.test/catalog"])?,
            ])
            .custom_created_at(nostr::Timestamp::from(100))
            .sign_with_keys(&keys)?;
        let tombstone = EventBuilder::new(SOFTWARE_KIND, "")
            .tags([Tag::identifier(&pkg.name)])
            .custom_created_at(nostr::Timestamp::from(200))
            .sign_with_keys(&keys)?;
        assert!(is_deleted_software_event(&tombstone));

        discovery.ingest([live.clone()]).await?;
        assert_eq!(
            discovery
                .announcements(Some(keys.public_key()))
                .await?
                .len(),
            1
        );

        discovery.ingest([tombstone]).await?;
        assert!(
            discovery
                .announcements(Some(keys.public_key()))
                .await?
                .is_empty()
        );

        // Re-ingesting the stale older live event does not resurrect the deleted package.
        discovery.ingest([live]).await?;
        assert!(
            discovery
                .announcements(Some(keys.public_key()))
                .await?
                .is_empty()
        );
        Ok(())
    }
}
