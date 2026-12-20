#[path = "../../../../src/android_catalog.rs"]
mod catalog;
#[path = "../../../../src/listing_artwork.rs"]
mod listing_artwork;
#[path = "../../../../src/profile.rs"]
mod profile;
mod pubsub;
#[path = "../../../../src/update_policy.rs"]
mod update_policy;

use jni::{
    JNIEnv,
    objects::{JByteArray, JClass, JString},
    sys::{jboolean, jbyteArray, jlong, jstring},
};
use nostr::Event;
use nostr_social_graph::SocialGraph;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{Mutex, OnceLock},
};

const MAX_SOCIAL_GRAPH_BYTES: usize = 8 * 1024 * 1024;
static SOCIAL_GRAPH: OnceLock<Mutex<Option<SocialGraph>>> = OnceLock::new();

fn social_graph() -> &'static Mutex<Option<SocialGraph>> {
    SOCIAL_GRAPH.get_or_init(|| Mutex::new(None))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Request {
    op: String,
    #[serde(default)]
    events: Vec<Value>,
    #[serde(default)]
    assets: Vec<Value>,
    #[serde(default)]
    query: String,
    #[serde(default)]
    abis: Vec<String>,
    #[serde(default)]
    package_id: String,
    #[serde(default)]
    publisher: String,
    #[serde(default)]
    publishers: Vec<String>,
    #[serde(default)]
    root: String,
    #[serde(default)]
    sdk: i32,
}

fn signed_events(values: Vec<Value>) -> Vec<Event> {
    values
        .into_iter()
        .filter_map(|v| serde_json::from_value(v).ok())
        .collect()
}

fn project(input: &str) -> Result<Value, &'static str> {
    if input.len() > 10 * 1024 * 1024 {
        return Err("Catalog metadata exceeds the size limit");
    }
    let request: Request = serde_json::from_str(input).map_err(|_| "Malformed catalog request")?;
    let records = signed_events(request.events);
    Ok(match request.op.as_str() {
        "browse" => json!(catalog::browse(&records, &request.query, &request.abis)),
        "names" => json!(catalog::publisher_names(&records)),
        "profiles" => json!(catalog::publisher_profiles(&records)),
        "assets" => json!(catalog::asset_ids(
            &records,
            &request.package_id,
            &request.publisher
        )),
        "latest" => json!(catalog::latest(
            &records,
            &signed_events(request.assets),
            &request.package_id,
            &request.publisher,
            &request.abis,
            request.sdk
        )),
        "indexer" => json!(catalog::INDEXER),
        "socialEvents" => {
            let root = if profile::is_hex_digest(&request.root) {
                request.root.as_str()
            } else {
                catalog::PUBLIC_GRAPH_ROOT
            };
            let mut guard = social_graph()
                .lock()
                .map_err(|_| "Social graph state unavailable")?;
            let graph = guard.get_or_insert_with(|| SocialGraph::new(root));
            if graph.get_root() != root {
                let _ = graph.set_root(root);
            }
            json!(catalog::apply_social_events(graph, &records))
        }
        "social" => {
            let guard = social_graph()
                .lock()
                .map_err(|_| "Social graph state unavailable")?;
            match guard.as_ref() {
                Some(graph) => json!(catalog::social_statuses(graph, &request.publishers)),
                None => json!({}),
            }
        }
        _ => return Err("Unknown catalog operation"),
    })
}

fn string(env: &mut JNIEnv, text: &JString) -> Option<String> {
    env.get_string(text).ok().map(Into::into)
}

// Keep the signed address (and its key) local. Only the ciphertext digest goes to the CDN.
#[unsafe(no_mangle)]
pub extern "system" fn Java_to_iris_hapstore_CatalogNative_artworkHash(
    mut env: JNIEnv,
    _: JClass,
    url: JString,
) -> jbyteArray {
    string(&mut env, &url)
        .and_then(|url| listing_artwork::encrypted_cid(&url))
        .and_then(|cid| env.byte_array_from_slice(&cid.hash).ok())
        .map(|bytes| bytes.into_raw())
        .unwrap_or_default()
}

const MAX_ENCRYPTED_ARTWORK: usize = 2 * 1024 * 1024 + 16;

fn open_artwork(url: &str, data: &[u8]) -> Option<Vec<u8>> {
    let cid = listing_artwork::encrypted_cid(url)?;
    if data.len() > MAX_ENCRYPTED_ARTWORK || hashtree_core::sha256(data) != cid.hash {
        return None;
    }
    hashtree_core::decrypt_object(data, &cid.key?).ok()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_to_iris_hapstore_CatalogNative_openArtwork(
    mut env: JNIEnv,
    _: JClass,
    url: JString,
    data: JByteArray,
) -> jbyteArray {
    if !matches!(env.get_array_length(&data), Ok(len) if len as usize <= MAX_ENCRYPTED_ARTWORK) {
        return std::ptr::null_mut();
    }
    string(&mut env, &url)
        .and_then(|url| open_artwork(&url, &env.convert_byte_array(data).ok()?))
        .and_then(|bytes| env.byte_array_from_slice(&bytes).ok())
        .map(|bytes| bytes.into_raw())
        .unwrap_or_default()
}

#[test]
fn encrypted_android_artwork_is_verified_before_decode() {
    use hashtree_core::{EncryptionMode, NHashData, encrypt_object, nhash_encode_full, sha256};
    let (mut bytes, key) = encrypt_object(b"cover", EncryptionMode::ChkV1).unwrap();
    let hash = nhash_encode_full(&NHashData {
        hash: sha256(&bytes),
        decrypt_key: Some(key),
    })
    .unwrap();
    let url = format!("htree://{hash}");
    assert!(listing_artwork::android_screenshot(&url));
    assert_eq!(open_artwork(&url, &bytes).unwrap(), b"cover");
    assert!(open_artwork(&format!("{url}/file"), &bytes).is_none());
    bytes[0] ^= 1;
    assert!(open_artwork(&url, &bytes).is_none());
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_to_iris_hapstore_CatalogNative_project(
    mut env: JNIEnv,
    _: JClass,
    input: JString,
) -> jstring {
    let Some(input) = string(&mut env, &input) else {
        return std::ptr::null_mut();
    };
    match project(&input) {
        Ok(value) => env
            .new_string(value.to_string())
            .map(|s| s.into_raw())
            .unwrap_or_default(),
        Err(message) => {
            let _ = env.throw_new("java/lang/IllegalArgumentException", message);
            std::ptr::null_mut()
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_to_iris_hapstore_CatalogNative_loadSocialGraph(
    mut env: JNIEnv,
    _: JClass,
    root: JString,
    bytes: JByteArray,
) -> jboolean {
    let Some(root) = string(&mut env, &root) else {
        return 0;
    };
    if !profile::is_hex_digest(&root) {
        return 0;
    }
    let Ok(len) = env.get_array_length(&bytes) else {
        return 0;
    };
    if len <= 0 || (len as usize) > MAX_SOCIAL_GRAPH_BYTES {
        return 0;
    }
    let Ok(data) = env.convert_byte_array(&bytes) else {
        return 0;
    };
    let Ok(graph) = SocialGraph::from_binary(&root, &data) else {
        return 0;
    };
    let Ok(mut guard) = social_graph().lock() else {
        return 0;
    };
    *guard = Some(graph);
    1
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_to_iris_hapstore_CatalogNative_validateUpgrade(
    mut env: JNIEnv,
    _: JClass,
    installed: JString,
    old_version: jlong,
    new_key: JString,
    new_version: jlong,
) -> jstring {
    let message = match (string(&mut env, &installed), string(&mut env, &new_key)) {
        (Some(old), Some(new)) => {
            update_policy::validate_upgrade(&old, &old_version, &new, &new_version).err()
        }
        _ => Some("Invalid publisher identity"),
    };
    message
        .and_then(|m| env.new_string(m).ok())
        .map(|s| s.into_raw())
        .unwrap_or_default()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_to_iris_hapstore_CatalogNative_initTransport(
    mut env: JNIEnv,
    _: JClass,
    relays_json: JString,
    fips_seeds_json: JString,
    cache_dir: JString,
) -> jboolean {
    let relays: Vec<String> = string(&mut env, &relays_json)
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    let fips_seeds: Vec<String> = string(&mut env, &fips_seeds_json)
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    let dir = string(&mut env, &cache_dir)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    u8::from(pubsub::init_transport(relays, fips_seeds, dir).is_ok())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_to_iris_hapstore_CatalogNative_queryEvents(
    mut env: JNIEnv,
    _: JClass,
    filters_json: JString,
    timeout_ms: jlong,
) -> jstring {
    let Some(filters) = string(&mut env, &filters_json) else {
        let _ = env.throw_new("java/lang/IllegalArgumentException", "Invalid filter input");
        return std::ptr::null_mut();
    };
    let timeout = u64::try_from(timeout_ms).unwrap_or(5_000);
    match pubsub::query_json(&filters, timeout) {
        Ok(encoded) => env
            .new_string(encoded)
            .map(|s| s.into_raw())
            .unwrap_or_default(),
        Err(message) => {
            let _ = env.throw_new("java/io/IOException", message);
            std::ptr::null_mut()
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_to_iris_hapstore_CatalogNative_transportStatus(
    env: JNIEnv,
    _: JClass,
) -> jstring {
    env.new_string(pubsub::transport_status_json())
        .map(|s| s.into_raw())
        .unwrap_or_default()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_to_iris_hapstore_CatalogNative_pauseTransport(
    _env: JNIEnv,
    _: JClass,
) -> jboolean {
    u8::from(pubsub::pause_transport().is_ok())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_to_iris_hapstore_CatalogNative_resumeTransport(
    _env: JNIEnv,
    _: JClass,
) -> jboolean {
    u8::from(pubsub::resume_transport().is_ok())
}
