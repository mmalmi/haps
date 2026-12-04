#[path = "../../../../src/android_catalog.rs"]
mod catalog;
#[path = "../../../../src/listing_artwork.rs"]
mod listing_artwork;
#[path = "../../../../src/update_policy.rs"]
mod update_policy;

use jni::{
    JNIEnv,
    objects::{JClass, JString},
    sys::{jlong, jstring},
};
use nostr::Event;
use serde::Deserialize;
use serde_json::{Value, json};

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
        _ => return Err("Unknown catalog operation"),
    })
}

fn string(env: &mut JNIEnv, text: &JString) -> Option<String> {
    env.get_string(text).ok().map(Into::into)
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
