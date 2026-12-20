//! Signed Zapstore app, release, profile, and social graph projections for an Android device.
//! The Nostr signer identifies the listing. Android independently authenticates the APK signer.
use crate::listing_artwork;
use crate::profile::{self, PublisherProfile, https_url as https, is_hex_digest as digest};
use nostr::{Event, Timestamp};
use nostr_social_graph::{NostrEvent as GraphEvent, SocialGraph};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub const INDEXER: &str = "44dc0ab0606436c14454d7ecf3581b7b4f1b48857fd9851896a07dcf2b72b2bb";
pub const PUBLIC_GRAPH_ROOT: &str =
    "4523be58d395b1b196a9b8c82b038b6895cb02b683d0c253a955068dba1facd0";
const OVERMUTE_THRESHOLD: f64 = 3.0;
const UNKNOWN_FOLLOW_DISTANCE: u32 = 1000;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct App {
    pub package_id: String,
    pub publisher: String,
    pub name: String,
    pub summary: String,
    pub description: String,
    pub icon: Option<String>,
    pub images: Vec<String>,
    pub created_at: u64,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SocialStatus {
    pub distance: Option<u32>,
    pub followed_by_friends: usize,
    pub followers_count: usize,
    pub muted: bool,
    pub overmuted: bool,
    pub is_root: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Apk {
    pub release_id: String,
    pub release_signer: String,
    pub version: String,
    pub version_code: i64,
    pub sha256: String,
    pub certificates: BTreeSet<String>,
    pub url: String,
    pub size: Option<i64>,
}

fn tags<'a>(event: &'a Event, name: &'a str) -> impl Iterator<Item = &'a [String]> {
    event
        .tags
        .iter()
        .map(|t| t.as_slice())
        .filter(move |t| t[0] == name)
}

fn field<'a>(event: &'a Event, name: &'a str) -> Option<&'a str> {
    let mut found = tags(event, name);
    let value = found.next()?.get(1)?;
    found.next().is_none().then_some(value)
}

fn values<'a>(event: &'a Event, name: &'a str) -> impl Iterator<Item = &'a str> {
    tags(event, name).filter_map(|t| t.get(1).map(String::as_str))
}

fn valid(event: &Event, kind: u16, now: Timestamp) -> bool {
    event.kind.as_u16() == kind
        && event.created_at.as_secs() <= now.as_secs().saturating_add(300)
        && event.tags.len() <= 512
        && event.content.len() <= 128 * 1024
        && event.verify().is_ok()
}

fn valid_graph_event(event: &Event, now: Timestamp) -> bool {
    matches!(event.kind.as_u16(), 3 | 10_000)
        && event.created_at.as_secs() <= now.as_secs().saturating_add(300)
        && event.tags.len() <= 20_000
        && event.content.len() <= 128 * 1024
        && event.verify().is_ok()
}

fn package_id(id: &str) -> bool {
    id.len() <= 255
        && id.contains('.')
        && id.split('.').all(|segment| {
            segment
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphabetic)
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
}

fn supports(event: &Event, abis: &[String]) -> bool {
    values(event, "f")
        .filter_map(|tag| tag.strip_prefix("android-"))
        .any(|abi| abi == "universal" || abis.iter().any(|supported| abi == supported))
}

/// NIP-01 replaceable winners by pubkey and identifier. At equal dates the lowest ID wins.
fn heads(events: &[Event], kind: u16) -> Vec<&Event> {
    let mut sorted: Vec<_> = events
        .iter()
        .filter(|e| valid(e, kind, Timestamp::now()))
        .collect();
    sorted.sort_unstable_by_key(|e| (std::cmp::Reverse(e.created_at), e.id));
    let mut seen = BTreeSet::new();
    sorted.retain(|e| field(e, "d").is_some_and(|id| seen.insert((e.pubkey, id))));
    sorted
}

pub fn browse(events: &[Event], query: &str, abis: &[String]) -> Vec<App> {
    let query = query.to_lowercase();
    heads(events, 32267)
        .into_iter()
        .filter_map(|e| {
            let id = field(e, "d")?;
            let name = field(e, "name")?.trim();
            if !package_id(id)
                || tags(e, "haps_head").next().is_some()
                || !supports(e, abis)
                || name.is_empty()
                || name.len() > 200
                || name.chars().any(char::is_control)
            {
                return None;
            }
            let summary: String = field(e, "summary")
                .unwrap_or(&e.content)
                .chars()
                .take(360)
                .collect();
            let description = profile::clean_text(&e.content, 4000, true).unwrap_or_default();
            let searchable = format!(
                "{name} {id} {summary} {} {}",
                e.content,
                values(e, "t").collect::<Vec<_>>().join(" ")
            )
            .to_lowercase();
            query
                .split_whitespace()
                .all(|w| searchable.contains(w))
                .then(|| App {
                    package_id: id.into(),
                    name: name.into(),
                    publisher: e.pubkey.to_hex(),
                    icon: field(e, "icon")
                        .filter(|url| listing_artwork::android_icon(url))
                        .map(str::to_owned),
                    images: listing_artwork::screenshots(e, listing_artwork::android_screenshot),
                    created_at: e.created_at.as_secs(),
                    summary,
                    description,
                })
        })
        .collect()
}

/// Signed kind-0 profiles supply display metadata only. Public keys remain authoritative.
pub fn publisher_profiles(events: &[Event]) -> BTreeMap<String, PublisherProfile> {
    profile::profiles_from_events(events)
}

/// A signed profile supplies a display name only. The caller retains the public key for authorization.
pub fn publisher_names(events: &[Event]) -> BTreeMap<String, String> {
    publisher_profiles(events)
        .into_iter()
        .filter_map(|(key, profile)| Some((key, profile.name?)))
        .collect()
}

/// Ingest verified kind-3 follow lists and kind-10000 mute lists into the social graph.
pub fn apply_social_events(graph: &mut SocialGraph, events: &[Event]) -> bool {
    let now = Timestamp::now();
    let mut newest = BTreeMap::new();
    for event in events.iter().filter(|e| valid_graph_event(e, now)) {
        let key = (event.pubkey, event.kind.as_u16());
        let rank = (event.created_at, std::cmp::Reverse(event.id));
        let current = newest.entry(key).or_insert((rank, event));
        if rank > current.0 {
            *current = (rank, event);
        }
    }
    let mut changed = false;
    for ((pubkey, kind), (_, event)) in newest {
        let author = pubkey.to_hex();
        let existing = if kind == 3 {
            graph.get_follow_list_created_at(&author)
        } else {
            graph.get_mute_list_created_at(&author)
        };
        if existing.is_some_and(|prev| prev >= event.created_at.as_secs()) {
            continue;
        }
        let converted = GraphEvent {
            created_at: event.created_at.as_secs(),
            content: String::new(),
            tags: event
                .tags
                .iter()
                .map(|tag| tag.as_slice().to_vec())
                .collect(),
            kind: u32::from(kind),
            pubkey: author,
            id: event.id.to_hex(),
            sig: event.sig.to_string(),
        };
        graph.handle_event(&converted, true, OVERMUTE_THRESHOLD);
        changed = true;
    }
    if changed {
        graph.recalculate_follow_distances();
    }
    changed
}

/// Compute social-graph distance, friend endorsements, and mute flags for publishers.
pub fn social_statuses(
    graph: &SocialGraph,
    publishers: &[String],
) -> BTreeMap<String, SocialStatus> {
    let root = graph.get_root();
    let root_follows: BTreeSet<String> = graph.get_followed_by_user(root).into_iter().collect();
    let root_mutes: BTreeSet<String> = graph.get_muted_by_user(root).into_iter().collect();
    let mut out = BTreeMap::new();
    for publisher in publishers {
        if !digest(publisher) || out.contains_key(publisher) {
            continue;
        }
        let is_root = publisher == root;
        let muted = root_mutes.contains(publisher);
        let overmuted = !is_root && graph.is_overmuted(publisher, OVERMUTE_THRESHOLD);
        let raw_distance = if is_root {
            0
        } else {
            graph.get_follow_distance(publisher)
        };
        let distance = (raw_distance < UNKNOWN_FOLLOW_DISTANCE).then_some(raw_distance);
        let mut followers_count = 0usize;
        let mut followed_by_friends = 0usize;
        for follower in graph.get_followers_by_user(publisher) {
            if follower == *publisher
                || !digest(&follower)
                || root_mutes.contains(&follower)
                || (follower != root && graph.is_overmuted(&follower, OVERMUTE_THRESHOLD))
            {
                continue;
            }
            followers_count += 1;
            if follower != root && root_follows.contains(&follower) {
                followed_by_friends += 1;
            }
        }
        out.insert(
            publisher.clone(),
            SocialStatus {
                distance,
                followed_by_friends,
                followers_count,
                muted,
                overmuted,
                is_root,
            },
        );
    }
    out
}

struct Release<'a> {
    event: &'a Event,
    version: &'a str,
    assets: BTreeSet<&'a str>,
}

fn releases<'a>(events: &'a [Event], id: &str, publisher: &str) -> Vec<Release<'a>> {
    releases_from(events, id, publisher, INDEXER)
}

fn releases_from<'a>(
    events: &'a [Event],
    id: &str,
    publisher: &str,
    indexer: &str,
) -> Vec<Release<'a>> {
    let address = format!("32267:{publisher}:{id}");
    heads(events, 30063)
        .into_iter()
        .filter_map(|event| {
            let signer = event.pubkey.to_hex();
            // The pinned Zapstore catalog can distribute a release for an exact listing. Its
            // signature remains attributed to the catalog, and the APK must match Android's signer.
            let issued_by_catalog = signer == indexer && values(event, "a").any(|a| a == address);
            if (signer != publisher && !issued_by_catalog)
                || field(event, "i")? != id
                || tags(event, "c").next().is_some()
                    && !matches!(field(event, "c"), Some("main" | "stable" | ""))
                || values(event, "a").any(|a| a.starts_with("32267:") && a != address)
            {
                return None;
            }
            let version = field(event, "version")?;
            if version.is_empty()
                || version.len() > 160
                || version.chars().any(char::is_control)
                || field(event, "d")? != format!("{id}@{version}")
            {
                return None;
            }
            let assets: BTreeSet<_> = values(event, "e").filter(|v| digest(v)).collect();
            if assets.is_empty() || assets.len() > 64 {
                return None;
            }
            Some(Release {
                event,
                version,
                assets,
            })
        })
        .collect()
}

pub fn asset_ids(events: &[Event], package: &str, publisher: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    releases(events, package, publisher)
        .into_iter()
        .flat_map(|r| r.assets)
        .filter(|id| seen.insert(*id))
        .take(256)
        .map(str::to_owned)
        .collect()
}

fn apk(release: &Release, event: &Event, abis: &[String], sdk: i32) -> Option<Apk> {
    if !supports(event, abis) || field(event, "m")? != "application/vnd.android.package-archive" {
        return None;
    }
    if tags(event, "min_platform_version").next().is_some() {
        let min: i32 = field(event, "min_platform_version")?.parse().ok()?;
        if min <= 0 || min > sdk {
            return None;
        }
    }
    let code: i64 = field(event, "version_code")?.parse().ok()?;
    let hash = field(event, "x")?;
    let certificates: BTreeSet<_> = values(event, "apk_certificate_hash")
        .map(str::to_owned)
        .collect();
    if code <= 0
        || !digest(hash)
        || certificates.is_empty()
        || !certificates.iter().all(|c| digest(c))
    {
        return None;
    }
    let url = values(event, "url").find(|s| https(s))?;
    let size = if tags(event, "size").next().is_some() {
        let parsed: i64 = field(event, "size")?.parse().ok()?;
        if parsed <= 0 {
            return None;
        }
        Some(parsed)
    } else {
        None
    };
    Some(Apk {
        release_id: release.event.id.to_hex(),
        release_signer: release.event.pubkey.to_hex(),
        version: release.version.into(),
        version_code: code,
        sha256: hash.into(),
        certificates,
        url: url.into(),
        size,
    })
}

/// Return the compatible APK with the highest Android version code across signed main releases.
pub fn latest(
    records: &[Event],
    assets: &[Event],
    package: &str,
    publisher: &str,
    abis: &[String],
    sdk: i32,
) -> Option<Apk> {
    let by_id: BTreeMap<_, _> = assets
        .iter()
        .filter(|a| valid(a, 3063, Timestamp::now()))
        .map(|a| (a.id.to_hex(), a))
        .collect();
    let mut best: Option<Apk> = None;
    for release in releases(records, package, publisher) {
        for id in &release.assets {
            if let Some(asset) = by_id.get(*id)
                && let Some(candidate) = apk(&release, asset, abis, sdk)
                && best
                    .as_ref()
                    .is_none_or(|b| b.version_code < candidate.version_code)
            {
                best = Some(candidate);
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use nostr::{EventBuilder, Keys, Kind, Tag};
    const ID: &str = "to.iris.notes";

    fn sign(keys: &Keys, kind: u16, tags: Vec<(&str, &str)>) -> Event {
        let tags = tags.into_iter().map(|(k, v)| Tag::parse([k, v]).unwrap());
        EventBuilder::new(Kind::from(kind), "")
            .tags(tags)
            .sign_with_keys(keys)
            .unwrap()
    }

    fn app(keys: &Keys, platform: &str) -> Event {
        sign(
            keys,
            32267,
            vec![("d", ID), ("name", "Notes"), ("f", platform)],
        )
    }

    fn asset(keys: &Keys, platform: &str, code: &str, url: &str, min_sdk: &str) -> Event {
        sign(
            keys,
            3063,
            vec![
                ("f", platform),
                ("version_code", code),
                ("min_platform_version", min_sdk),
                ("m", "application/vnd.android.package-archive"),
                ("x", &"ab".repeat(32)),
                ("apk_certificate_hash", &"cd".repeat(32)),
                ("url", url),
            ],
        )
    }

    fn release(keys: &Keys, file: &Event, version: &str, channel: &str) -> Event {
        sign(
            keys,
            30063,
            vec![
                ("i", ID),
                ("d", &format!("{ID}@{version}")),
                ("version", version),
                ("c", channel),
                ("e", &file.id.to_hex()),
            ],
        )
    }

    fn device() -> Vec<String> {
        vec!["arm64-v8a".into()]
    }

    #[test]
    fn search_authenticates_native_listings_and_keeps_distinct_publishers() {
        let publisher = Keys::generate();
        let other = Keys::generate();
        let listing = app(&publisher, "android-arm64-v8a");
        let mut tampered = listing.clone();
        tampered.content = "edited".into();
        let all = [listing, app(&other, "android-universal"), tampered];
        assert_eq!(browse(&all, "iris NOTES", &device()).len(), 2);
        assert!(browse(&all, "unrelated", &device()).is_empty());
        for platform in ["android-x86", "aarch64-apple-darwin", "aarch64-linux-gnu"] {
            assert!(browse(&[app(&publisher, platform)], "", &device()).is_empty());
        }
    }

    #[test]
    fn icons_require_signed_listing_and_catalog_cdn_content_address() {
        let keys = Keys::generate();
        let hash = "ab".repeat(32);
        for (url, allowed) in [
            ("htree://nhash1qqsyf9e9lzwa60evkuewc8rxygfcquv7uq2ye4ezdg8mpaq7wxff24q9yyq4u0fc9k6dmq74n2jhgfun444hjq6qn6r9eqauh32gx5zf7ppmc9gufux7q".to_owned(), true),
            ("htree://nhash1invalid".to_owned(), false),
            (format!("https://cdn.zapstore.dev/{hash}"), true),
            (format!("https://cdn.zapstore.dev/{hash}.webp"), true),
            (format!("https://cdn.zapstore.dev/{hash}.jpeg"), true),
            (format!("https://cdn.iris.to/{hash}.png"), true),
            (format!("https://cdn.iris.to/{hash}.webp"), true),
            (format!("https://cdn.iris.to/{hash}.svg"), false),
            (format!("https://cdn.zapstore.dev/{hash}.svg"), false),
            (format!("https://cdn.zapstore.dev/{hash}?track"), false),
            (
                format!("https://cdn.zapstore.dev.evil.invalid/{hash}.png"),
                false,
            ),
            (format!("https://cdn.zapstore.dev/{hash}/a.png"), false),
        ] {
            let listing = sign(
                &keys,
                32267,
                vec![
                    ("d", ID),
                    ("name", "Notes"),
                    ("f", "android-arm64-v8a"),
                    ("icon", &url),
                ],
            );
            let found = browse(std::slice::from_ref(&listing), "", &device());
            assert_eq!(found[0].icon.as_deref(), allowed.then_some(url.as_str()));
            let mut altered = listing;
            altered.content = "edited".into();
            assert!(browse(&[altered], "", &device()).is_empty());
        }
    }

    #[test]
    fn screenshots_preserve_signed_order_and_reject_unapproved_urls() {
        let keys = Keys::generate();
        let zapstore = format!("https://cdn.zapstore.dev/{}.webp", "ab".repeat(32));
        let iris = format!("https://cdn.iris.to/{}.png", "cd".repeat(32));
        let unapproved = format!("https://upload.iris.to/{}.png", "ef".repeat(32));
        let event = sign(
            &keys,
            32267,
            vec![
                ("d", ID),
                ("name", "Notes"),
                ("f", "android-arm64-v8a"),
                ("image", &zapstore),
                ("image", &iris),
                ("image", &zapstore),
                ("image", &unapproved),
            ],
        );
        let found = browse(&[event], "", &device());
        assert_eq!(found[0].images, vec![zapstore, iris]);
    }

    #[test]
    fn release_pins_asset_and_listing_signer() {
        let publisher = Keys::generate();
        let owner = publisher.public_key().to_hex();
        let other = Keys::generate();
        let apk = asset(
            &other,
            "android-arm64-v8a",
            "12",
            "https://cdn.example/notes.apk",
            "31",
        );
        let signed_release = release(&publisher, &apk, "1.2", "main");
        let malicious = release(&other, &apk, "2", "main");
        let records = [signed_release.clone(), malicious];
        assert_eq!(asset_ids(&records, ID, &owner), vec![apk.id.to_hex()]);
        assert!(asset_ids(&records, "other.app", &owner).is_empty());
        let chosen = latest(
            &records,
            std::slice::from_ref(&apk),
            ID,
            &owner,
            &device(),
            35,
        )
        .unwrap();
        assert_eq!(
            (chosen.version_code, chosen.release_id),
            (12, signed_release.id.to_hex())
        );
        let mut tampered = apk.clone();
        tampered.content.push('!');
        assert!(latest(&records, &[tampered], ID, &owner, &device(), 35).is_none());
        let unrelated = asset(
            &other,
            "android-arm64-v8a",
            "13",
            "https://cdn.example/wrong.apk",
            "31",
        );
        assert!(latest(&records, &[unrelated], ID, &owner, &device(), 35).is_none());
        assert!(latest(&records[1..], &[apk], ID, &owner, &device(), 35).is_none());
    }

    #[test]
    fn catalog_distribution_requires_pinned_signer_and_exact_listing_link() {
        let catalog = Keys::generate();
        let other = Keys::generate();
        let publisher = Keys::generate().public_key().to_hex();
        let address = format!("32267:{publisher}:{ID}");
        let wrong = format!("32267:{}:{ID}", other.public_key());
        for (signer, links, valid) in [
            (&catalog, vec![&address], true),
            (&other, vec![&address], false),
            (&catalog, vec![], false),
            (&catalog, vec![&wrong], false),
            (&catalog, vec![&address, &wrong], false),
        ] {
            let hash = "ab".repeat(32);
            let d = format!("{ID}@1");
            let mut fields = vec![("i", ID), ("d", d.as_str()), ("version", "1"), ("e", &hash)];
            fields.extend(links.into_iter().map(|link| ("a", link.as_str())));
            let record = sign(signer, 30063, fields);
            let records = [record];
            let matches = releases_from(&records, ID, &publisher, &catalog.public_key().to_hex());
            assert_eq!(matches.len(), usize::from(valid));
            if valid {
                assert_eq!(matches[0].event.pubkey, catalog.public_key());
            }
        }
    }

    #[test]
    fn publisher_names_require_signed_profiles() {
        let owner = Keys::generate();
        let profile = EventBuilder::new(Kind::Metadata, r#"{"display_name":"Note Garden"}"#)
            .sign_with_keys(&owner)
            .unwrap();
        let mut tampered = profile.clone();
        tampered.content = r#"{"display_name":"Imposter"}"#.into();
        assert_eq!(
            publisher_names(&[profile, tampered])
                .get(&owner.public_key().to_hex())
                .unwrap(),
            "Note Garden"
        );
    }

    #[test]
    fn selects_highest_compatible_stable_code_and_secure_asset() {
        let keys = Keys::generate();
        let mut files = Vec::new();
        let mut releases = Vec::new();
        for (f, code, min, url, channel) in [
            (
                "android-arm64-v8a",
                "1",
                "29",
                "https://cdn.example/older",
                "",
            ),
            (
                "android-x86_64",
                "9",
                "29",
                "https://cdn.example/x86",
                "main",
            ),
            (
                "android-arm64-v8a",
                "10",
                "37",
                "https://cdn.example/future",
                "main",
            ),
            (
                "android-arm64-v8a",
                "11",
                "29",
                "http://cdn.example/clear",
                "main",
            ),
            (
                "android-arm64-v8a",
                "12",
                "29",
                "https://u:p@cdn.example/private",
                "main",
            ),
            (
                "android-arm64-v8a",
                "13",
                "29",
                "https://cdn.example/beta",
                "beta",
            ),
            (
                "android-universal",
                "2",
                "29",
                "https://cdn.example/app",
                "main",
            ),
        ] {
            let file = asset(&keys, f, code, url, min);
            releases.push(release(&keys, &file, code, channel));
            files.push(file);
        }
        let result = latest(
            &releases,
            &files,
            ID,
            &keys.public_key().to_hex(),
            &device(),
            35,
        )
        .unwrap();
        assert_eq!(result.version_code, 2);
        assert_eq!(result.certificates, BTreeSet::from(["cd".repeat(32)]));
    }

    #[test]
    fn https_url_validation_rejects_insecure_or_malformed_links() {
        for valid in [
            "https://cdn.example/app.apk",
            "HTTPS://localhost:18448/1.apk",
            "https://127.0.0.1:8443/app.apk?v=1",
            "https://[::1]:8443/app.apk",
            "https://cdn.example./app.apk",
        ] {
            assert!(https(valid), "expected valid URL: {valid}");
        }
        for invalid in [
            "http://cdn.example/app.apk",
            "https://",
            "https:///app.apk",
            "https://:443/app.apk",
            "https://user@cdn.example/app.apk",
            "https://u:p@cdn.example/app.apk",
            "https://cdn.example/app.apk#frag",
            "https://cdn.example/app apk",
            "https://cdn.example\\app.apk",
            "https://cdn.example:99999/app.apk",
            "https://cdn.example:/app.apk",
            "https://-bad.example/app.apk",
            "https://bad..example/app.apk",
            "https://999.999.999.999/app.apk",
            "https://[not-ipv6]/app.apk",
        ] {
            assert!(!https(invalid), "expected invalid URL: {invalid}");
        }
    }

    #[test]
    fn social_graph_computes_distances_friends_and_mutes() {
        let root = Keys::generate();
        let friend = Keys::generate();
        let second_hop = Keys::generate();
        let muted = Keys::generate();
        let stranger = Keys::generate();
        let root_hex = root.public_key().to_hex();
        let friend_hex = friend.public_key().to_hex();
        let second_hex = second_hop.public_key().to_hex();
        let muted_hex = muted.public_key().to_hex();
        let stranger_hex = stranger.public_key().to_hex();

        let root_follows = sign(&root, 3, vec![("p", &friend_hex)]);
        let root_mutes = sign(&root, 10_000, vec![("p", &muted_hex)]);
        let friend_follows = sign(&friend, 3, vec![("p", &second_hex)]);
        let mut tampered = sign(&root, 3, vec![("p", &stranger_hex)]);
        tampered.content = "forged".into();

        let mut graph = SocialGraph::new(&root_hex);
        assert!(apply_social_events(
            &mut graph,
            &[root_follows, root_mutes, friend_follows, tampered]
        ));
        let binary = graph.to_binary().unwrap();
        let restored = SocialGraph::from_binary(&root_hex, &binary).unwrap();
        let statuses = social_statuses(
            &restored,
            &[
                root_hex.clone(),
                friend_hex.clone(),
                second_hex.clone(),
                muted_hex.clone(),
                stranger_hex.clone(),
            ],
        );
        assert!(statuses[&root_hex].is_root);
        assert_eq!(statuses[&root_hex].distance, Some(0));
        assert_eq!(statuses[&friend_hex].distance, Some(1));
        assert_eq!(statuses[&friend_hex].followed_by_friends, 0);
        assert_eq!(statuses[&second_hex].distance, Some(2));
        assert_eq!(statuses[&second_hex].followed_by_friends, 1);
        assert!(statuses[&muted_hex].muted);
        assert_eq!(statuses[&stranger_hex].distance, None);
    }
}
