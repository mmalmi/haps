//! Verified Nostr kind-0 profile metadata shared across desktop and Android.
use nostr::{Event, Kind, Timestamp};
use serde::Serialize;
use std::collections::BTreeMap;
use std::net::{Ipv4Addr, Ipv6Addr};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublisherProfile {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
}

pub fn is_hex_digest(hex: &str) -> bool {
    hex.len() == 64
        && hex
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

pub fn clean_text(raw: &str, max_chars: usize, multiline: bool) -> Option<String> {
    let mut out = String::new();
    let mut prev_cr = false;
    for ch in raw.chars() {
        if is_bidi_control(ch) {
            return None;
        }
        if ch == '\r' {
            if multiline {
                out.push('\n');
            } else {
                out.push(' ');
            }
            prev_cr = true;
            continue;
        }
        if ch == '\n' {
            if prev_cr {
                prev_cr = false;
                continue;
            }
            if multiline {
                out.push('\n');
            } else {
                out.push(' ');
            }
            continue;
        }
        prev_cr = false;
        if ch == '\t' {
            out.push(' ');
            continue;
        }
        if ch.is_control() {
            return None;
        }
        out.push(ch);
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        return None;
    }
    let bounded: String = trimmed.chars().take(max_chars).collect();
    let bounded = bounded.trim_end();
    (!bounded.is_empty()).then(|| bounded.to_owned())
}

fn valid_host(host: &str) -> bool {
    let trimmed = host.strip_suffix('.').unwrap_or(host);
    if trimmed.is_empty() || trimmed.len() > 253 {
        return false;
    }
    let mut last_label = "";
    for label in trimmed.split('.') {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return false;
        }
        last_label = label;
    }
    if last_label.bytes().all(|b| b.is_ascii_digit()) {
        return host.parse::<Ipv4Addr>().is_ok();
    }
    true
}

fn valid_port(port: &str) -> bool {
    !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok()
}

pub fn https_url(raw: &str) -> bool {
    if raw.len() > 2048
        || raw
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\' || c == '#')
    {
        return false;
    }
    let Some(scheme) = raw.get(..8) else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("https://") {
        return false;
    }
    let after_scheme = &raw[8..];
    let authority_end = after_scheme.find(['/', '?']).unwrap_or(after_scheme.len());
    let authority = &after_scheme[..authority_end];
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    if let Some(rest) = authority.strip_prefix('[') {
        let Some((addr, trailing)) = rest.split_once(']') else {
            return false;
        };
        if addr.parse::<Ipv6Addr>().is_err() {
            return false;
        }
        trailing.is_empty() || trailing.strip_prefix(':').is_some_and(valid_port)
    } else if let Some((host, port)) = authority.split_once(':') {
        !port.contains(':') && valid_host(host) && valid_port(port)
    } else {
        valid_host(authority)
    }
}

pub fn valid_profile_event(event: &Event, now: Timestamp) -> bool {
    event.kind == Kind::Metadata
        && event.created_at.as_secs() <= now.as_secs().saturating_add(300)
        && event.tags.len() <= 512
        && event.content.len() <= 128 * 1024
        && event.verify().is_ok()
}

/// Parse display metadata from an already-verified kind-0 event.
/// Public keys remain the caller's source of authorization.
pub fn parse_profile_event(event: &Event) -> Option<PublisherProfile> {
    if event.kind != Kind::Metadata {
        return None;
    }
    let profile: serde_json::Value = serde_json::from_str(&event.content).ok()?;
    let name = ["display_name", "name"]
        .iter()
        .filter_map(|f| profile.get(f)?.as_str().map(str::trim))
        .find(|name| {
            !name.is_empty()
                && name.chars().count() <= 80
                && !name.chars().any(|c| c.is_control() || is_bidi_control(c))
                && !is_hex_digest(name)
                && !name.starts_with("npub1")
                && !name.starts_with("nprofile1")
        })
        .map(str::to_owned);
    let picture = profile
        .get("picture")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|url| https_url(url))
        .map(str::to_owned);
    let about = profile
        .get("about")
        .and_then(|v| v.as_str())
        .and_then(|text| clean_text(text, 500, true));
    (name.is_some() || picture.is_some() || about.is_some()).then_some(PublisherProfile {
        name,
        picture,
        about,
    })
}

pub fn profiles_from_events(events: &[Event]) -> BTreeMap<String, PublisherProfile> {
    let now = Timestamp::now();
    let mut newest = BTreeMap::new();
    for event in events.iter().filter(|e| valid_profile_event(e, now)) {
        let rank = (event.created_at, std::cmp::Reverse(event.id));
        let current = newest.entry(event.pubkey).or_insert((rank, event));
        if rank > current.0 {
            *current = (rank, event);
        }
    }
    newest
        .into_iter()
        .filter_map(|(key, (_, event))| Some((key.to_hex(), parse_profile_event(event)?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use nostr::{EventBuilder, Keys};

    #[test]
    fn signed_profiles_extract_name_picture_and_about_and_reject_tampering() {
        let keys = Keys::generate();
        let older = EventBuilder::new(
            Kind::Metadata,
            r#"{"display_name":"Old Name","picture":"http://insecure.example/a.png","about":"Old bio"}"#,
        )
        .custom_created_at(Timestamp::from(1000))
        .sign_with_keys(&keys)
        .unwrap();
        let newer = EventBuilder::new(
            Kind::Metadata,
            r#"{"display_name":"Sirius Business Ltd","picture":"https://blossom.primal.net/avatar.jpg","about":"Building open-source apps.\r\nLine two."}"#,
        )
        .custom_created_at(Timestamp::from(2000))
        .sign_with_keys(&keys)
        .unwrap();
        let mut tampered = newer.clone();
        tampered.content = r#"{"display_name":"Imposter"}"#.into();

        let profiles = profiles_from_events(&[older, newer, tampered]);
        let profile = profiles.get(&keys.public_key().to_hex()).unwrap();
        assert_eq!(profile.name.as_deref(), Some("Sirius Business Ltd"));
        assert_eq!(
            profile.picture.as_deref(),
            Some("https://blossom.primal.net/avatar.jpg")
        );
        assert_eq!(
            profile.about.as_deref(),
            Some("Building open-source apps.\nLine two.")
        );
    }

    #[test]
    fn unsafe_profile_fields_are_dropped() {
        let keys = Keys::generate();
        let event = EventBuilder::new(
            Kind::Metadata,
            r#"{"name":"npub1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq","picture":"javascript:alert(1)","about":"ok\u202ebidi"}"#,
        )
        .sign_with_keys(&keys)
        .unwrap();
        assert!(profiles_from_events(&[event]).is_empty());
    }
}
