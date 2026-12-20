//! Content-addressed artwork from signed app listings.
use nostr::Event;
use std::collections::BTreeSet;

pub(crate) const ZAPSTORE_CDN: &str = "https://cdn.zapstore.dev/";
const IRIS_CDN: &str = "https://cdn.iris.to/";

pub(crate) fn encrypted_cid(url: &str) -> Option<hashtree_core::Cid> {
    use hashtree_core::{Cid, EncryptionMode, nhash_decode, nhash_encode_full};
    let value = url.strip_prefix("htree://")?;
    if !value.starts_with("nhash1") || value.len() > 132 {
        return None;
    }
    let decoded = nhash_decode(value).ok()?;
    let key = decoded.decrypt_key?;
    if key.mode() == EncryptionMode::RndV1 || nhash_encode_full(&decoded).ok()? != value {
        return None;
    }
    Some(Cid::encrypted(decoded.hash, key))
}

pub(crate) fn supports(url: &str, cdns: &[&str]) -> bool {
    let Some(path) = cdns.iter().find_map(|cdn| url.strip_prefix(*cdn)) else {
        return false;
    };
    let hash = match path.split_once('.') {
        Some((hash, "png" | "webp" | "jpg" | "jpeg")) => hash,
        Some(_) => return false,
        None => path,
    };
    hash.len() == 64
        && hash
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

pub(crate) fn screenshots(event: &Event, accepted: impl Fn(&str) -> bool) -> Vec<String> {
    let mut seen = BTreeSet::new();
    event
        .tags
        .iter()
        .map(|tag| tag.as_slice())
        .filter(|tag| tag.first().is_some_and(|key| key == "image"))
        .filter_map(|tag| tag.get(1))
        .filter(|url| accepted(url) && seen.insert(url.as_str()))
        .take(8)
        .cloned()
        .collect()
}

pub(crate) fn android_icon(url: &str) -> bool {
    encrypted_cid(url).is_some() || supports(url, &[ZAPSTORE_CDN, IRIS_CDN])
}

pub(crate) fn android_screenshot(url: &str) -> bool {
    encrypted_cid(url).is_some()
        || supports(url, &[ZAPSTORE_CDN])
        || (url.ends_with(".png") && supports(url, &[IRIS_CDN]))
}
