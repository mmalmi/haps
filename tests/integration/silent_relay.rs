//! A relay that accepts a subscription but never answers must not hold package
//! discovery until its deadline, and must not hide a publisher-qualified
//! `--release` that another relay carries.
use crate::support::{audit, network, tree};
use futures::StreamExt;
use haps::{
    discovery::{Announcement, SOFTWARE_KIND},
    install::Installation,
    lookup::Lookup,
    model::{PackageSpec, target},
    repository::Repository,
};
use nostr::{Filter, Keys, nips::nip19::ToBech32};
use nostr_pubsub_relay::RelayEventBus;
use std::{
    collections::BTreeMap,
    fs,
    process::Command,
    sync::Arc,
    time::{Duration, Instant},
};

/// Accept the WebSocket and every REQ, then never send EVENT or EOSE.
async fn silent(upgrade: axum::extract::WebSocketUpgrade) -> impl axum::response::IntoResponse {
    upgrade.on_upgrade(|mut socket| async move { while let Some(Ok(_)) = socket.recv().await {} })
}

fn package(version: &str, target: &str) -> PackageSpec {
    PackageSpec {
        name: "hello".into(),
        version: version.parse().unwrap(),
        target: target.into(),
        description: "Silent relay fixture".into(),
        commands: BTreeMap::from([("hello".into(), "hello".into())]),
        dependencies: Vec::new(),
        source: None,
        app: None,
        desktop: None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn silent_relay_settles_publisher_qualified_release_lookup() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let publisher = Keys::generate();
    let payload = temp.path().join("payload");
    fs::create_dir(&payload)?;
    fs::write(payload.join("hello"), b"silent relay payload")?;
    let catalog = temp.path().join("packages");
    let repo = Repository::local(catalog.clone())?;
    let other = if target() == "x86_64-unknown-linux-gnu" {
        "aarch64-apple-darwin"
    } else {
        "x86_64-unknown-linux-gnu"
    };
    let foreign = repo
        .publish(&publisher, package("1.0.0", other), &payload)
        .await?;
    let release = repo
        .publish(&publisher, package("1.0.0", target()), &payload)
        .await?;
    let snapshot = repo.catalog(&publisher.public_key().to_hex()).await?;
    let blobs = Arc::new(hashtree_core::MemoryStore::new());
    let hashtree = hashtree_core::HashTree::new(hashtree_core::HashTreeConfig::new(blobs.clone()));
    let root = tree::add_directory(&hashtree, &catalog).await?;
    let immutable = format!(
        "htree://{}",
        hashtree_core::nhash_encode_full(&hashtree_core::NHashData {
            hash: root.hash,
            decrypt_key: root.key
        })?
    );
    let head = Announcement::sign_direct(&publisher, &repo, &snapshot, "hello", &immutable).await?;

    let carrier = network::RelayState {
        events: Arc::new(tokio::sync::Mutex::new(vec![
            head.clone(),
            release.event.clone(),
            foreign.event.clone(),
        ])),
        catalog: catalog.clone(),
        accept: Arc::new(std::sync::atomic::AtomicBool::new(false)),
    };
    let empty = network::RelayState {
        events: Arc::new(tokio::sync::Mutex::new(vec![])),
        catalog: catalog.clone(),
        accept: Arc::new(std::sync::atomic::AtomicBool::new(false)),
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    let served = blobs.clone();
    let app = axum::Router::new()
        .route(
            "/blocks/:hash",
            axum::routing::get(
                move |axum::extract::Path(hash): axum::extract::Path<String>| {
                    let blobs = served.clone();
                    async move {
                        use axum::response::IntoResponse;
                        use hashtree_core::Store;
                        let Ok(hash) = hashtree_core::from_hex(hash.trim_end_matches(".bin"))
                        else {
                            return axum::http::StatusCode::BAD_REQUEST.into_response();
                        };
                        match blobs.get(&hash).await.unwrap() {
                            Some(bytes) => bytes.into_response(),
                            None => axum::http::StatusCode::NOT_FOUND.into_response(),
                        }
                    }
                },
            ),
        )
        .route("/silent", axum::routing::get(silent))
        .route(
            "/empty",
            axum::routing::get(network::relay).with_state(empty),
        )
        .route("/ws", axum::routing::get(network::relay))
        .with_state(carrier);
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let ws = url.replace("http:", "ws:");
    let relays = [
        format!("{ws}/silent"),
        format!("{ws}/empty"),
        format!("{ws}/ws"),
    ];

    // Library level: the silent relay is connected, so only settling ends the
    // lookup before its deadline. The carrier's head still arrives.
    let window = Duration::from_secs(6);
    let bus = Arc::new(RelayEventBus::new(relays.iter(), Duration::from_secs(3)).await?);
    for relay in &relays {
        bus.client()
            .relay(relay)
            .await?
            .wait_for_connection(Duration::from_secs(2))
            .await;
    }
    let lookup = Lookup::default().relays(bus.clone(), window)?;
    let started = Instant::now();
    let mut updates = lookup.query_updates(vec![
        Filter::new()
            .kind(SOFTWARE_KIND)
            .author(publisher.public_key())
            .identifier("hello"),
    ]);
    let mut events = Vec::new();
    while let Some(batch) = updates.next().await {
        events.extend(batch?);
    }
    let settled = started.elapsed();
    assert_eq!(events, vec![head.clone()]);
    assert!(
        settled < window - Duration::from_secs(2),
        "silent relay held the lookup for {settled:?}"
    );
    drop(updates);
    bus.client().shutdown().await;

    // CLI level: a fresh home resolves `npub/name --version --release`.
    let config_dir = temp.path().join("htree");
    fs::create_dir(&config_dir)?;
    fs::write(
        config_dir.join("config.toml"),
        format!(
            "[blossom]\nread_servers=[{:?}]\nservers=[]\n",
            url + "/blocks"
        ),
    )?;
    let home = temp.path().join("home");
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_haps"))
            .env("HAPS_HOME", &home)
            .env("HAPS_NO_DEFAULTS", "true")
            .env("HTREE_CONFIG_DIR", &config_dir)
            .env("HTREE_PREFER_LOCAL_DAEMON", "false")
            .env("NOSTR_RELAYS", relays.join(","))
            .env("XDG_DATA_HOME", home.join("data"))
            .args(args)
            .output()
            .unwrap()
    };
    assert!(run(&["identity", "init"]).status.success());
    let package = format!("{}/hello", publisher.public_key().to_bech32()?);
    let install = |release: &nostr::Event| {
        run(&[
            "--non-interactive",
            "install",
            &package,
            "--version",
            "1.0.0",
            "--release",
            &release.id.to_hex(),
            "--json",
        ])
    };
    let message = |output: &std::process::Output| -> anyhow::Result<String> {
        let error: serde_json::Value = serde_json::from_slice(&output.stdout)?;
        Ok(error["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .into())
    };

    // Discovery succeeds and verification still fails closed at the audit gate.
    let started = Instant::now();
    let gated = install(&release.event);
    let elapsed = started.elapsed();
    assert!(!gated.status.success());
    let error = message(&gated)?;
    assert!(
        error.contains("requires 1 audit(s)"),
        "{error} {}",
        String::from_utf8_lossy(&gated.stderr)
    );
    // Each relay phase would otherwise wait out its 3 s deadline.
    assert!(
        elapsed < Duration::from_secs(7),
        "silent relay held discovery for {elapsed:?}"
    );

    // Another platform's release names both platforms.
    let mismatch = install(&foreign.event);
    assert!(!mismatch.status.success());
    let error = message(&mismatch)?;
    assert!(
        error.contains(&format!("for {other}")) && error.contains(target()),
        "{error}"
    );
    assert!(!error.contains("selected release changed"), "{error}");
    assert!(Installation::new(home.clone())?.receipt("hello").is_err());

    audit::local(&home, release.event.id)?;
    let installed = install(&release.event);
    anyhow::ensure!(
        installed.status.success(),
        "{} {}",
        String::from_utf8_lossy(&installed.stderr),
        String::from_utf8_lossy(&installed.stdout)
    );
    let installation = Installation::new(home)?.with_desktop_dir(None);
    assert_eq!(installation.receipt("hello")?.current, release.event);
    assert_eq!(
        fs::read(installation.command("hello", None)?)?,
        b"silent relay payload"
    );
    server.abort();
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unaudited_update_tolerates_slow_relays_and_fails_closed_when_all_relays_stall()
-> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let publisher = Keys::generate();
    let payload_v1 = temp.path().join("payload-v1");
    let payload_v2 = temp.path().join("payload-v2");
    fs::create_dir(&payload_v1)?;
    fs::create_dir(&payload_v2)?;
    fs::write(payload_v1.join("hello"), b"v1 payload")?;
    fs::write(payload_v2.join("hello"), b"v2 payload")?;

    let catalog = temp.path().join("packages");
    let repo = Repository::local(catalog.clone())?;
    let v1 = repo
        .publish(&publisher, package("1.0.0", target()), &payload_v1)
        .await?;
    let v2 = repo
        .publish(&publisher, package("1.1.0", target()), &payload_v2)
        .await?;
    let snapshot = repo.catalog(&publisher.public_key().to_hex()).await?;
    let blobs = Arc::new(hashtree_core::MemoryStore::new());
    let hashtree = hashtree_core::HashTree::new(hashtree_core::HashTreeConfig::new(blobs.clone()));
    let root = tree::add_directory(&hashtree, &catalog).await?;
    let immutable = format!(
        "htree://{}",
        hashtree_core::nhash_encode_full(&hashtree_core::NHashData {
            hash: root.hash,
            decrypt_key: root.key
        })?
    );
    let head = Announcement::sign_direct(&publisher, &repo, &snapshot, "hello", &immutable).await?;

    let carrier = network::RelayState {
        events: Arc::new(tokio::sync::Mutex::new(vec![
            head.clone(),
            v1.event.clone(),
            v2.event.clone(),
        ])),
        catalog: catalog.clone(),
        accept: Arc::new(std::sync::atomic::AtomicBool::new(false)),
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    let served = blobs.clone();
    let app = axum::Router::new()
        .route(
            "/blocks/:hash",
            axum::routing::get(
                move |axum::extract::Path(hash): axum::extract::Path<String>| {
                    let blobs = served.clone();
                    async move {
                        use axum::response::IntoResponse;
                        use hashtree_core::Store;
                        let Ok(hash) = hashtree_core::from_hex(hash.trim_end_matches(".bin"))
                        else {
                            return axum::http::StatusCode::BAD_REQUEST.into_response();
                        };
                        match blobs.get(&hash).await.unwrap() {
                            Some(bytes) => bytes.into_response(),
                            None => axum::http::StatusCode::NOT_FOUND.into_response(),
                        }
                    }
                },
            ),
        )
        .route("/silent1", axum::routing::get(silent))
        .route("/silent2", axum::routing::get(silent))
        .route("/ws", axum::routing::get(network::relay))
        .with_state(carrier);
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let ws = url.replace("http:", "ws:");
    let mixed_relays = format!("{ws}/silent1,{ws}/silent2,{ws}/ws");
    let all_silent_relays = format!("{ws}/silent1,{ws}/silent2");

    let config_dir = temp.path().join("htree");
    fs::create_dir(&config_dir)?;
    fs::write(
        config_dir.join("config.toml"),
        format!(
            "[blossom]\nread_servers=[{:?}]\nservers=[]\n",
            url.clone() + "/blocks"
        ),
    )?;
    let package_id = format!("{}/hello", publisher.public_key().to_bech32()?);

    // 1. Two silent relays (forcing deadline errors!) alongside one healthy relay:
    // unaudited v1 -> v2 update still inherits unaudited status cleanly.
    let home = temp.path().join("home-mixed");
    let run = |home: &std::path::Path, relays: &str, args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_haps"))
            .env("HAPS_HOME", home)
            .env("HAPS_NO_DEFAULTS", "true")
            .env("HTREE_CONFIG_DIR", &config_dir)
            .env("HTREE_PREFER_LOCAL_DAEMON", "false")
            .env("NOSTR_RELAYS", relays)
            .env("XDG_DATA_HOME", home.join("data"))
            .args(args)
            .output()
            .unwrap()
    };
    assert!(
        run(&home, &mixed_relays, &["identity", "init"])
            .status
            .success()
    );
    let installed = run(
        &home,
        &mixed_relays,
        &[
            "--non-interactive",
            "install",
            &package_id,
            "--version",
            "1.0.0",
            "--release",
            &v1.event.id.to_hex(),
            "--allow-unaudited",
            "--json",
        ],
    );
    anyhow::ensure!(
        installed.status.success(),
        "v1 install failed: {} {}",
        String::from_utf8_lossy(&installed.stderr),
        String::from_utf8_lossy(&installed.stdout)
    );
    let check = run(
        &home,
        &mixed_relays,
        &[
            "--non-interactive",
            "update",
            &package_id,
            "--check",
            "--if-current",
            &v1.event.id.to_hex(),
            "--release",
            &v2.event.id.to_hex(),
            "--json",
        ],
    );
    anyhow::ensure!(
        check.status.success(),
        "check failed: {} {}",
        String::from_utf8_lossy(&check.stderr),
        String::from_utf8_lossy(&check.stdout)
    );
    let check_json: serde_json::Value = serde_json::from_slice(&check.stdout)?;
    assert_eq!(check_json["inherit_unaudited"], serde_json::json!(true));
    let updated = run(
        &home,
        &mixed_relays,
        &[
            "--non-interactive",
            "update",
            &package_id,
            "--if-current",
            &v1.event.id.to_hex(),
            "--release",
            &v2.event.id.to_hex(),
            "--json",
        ],
    );
    anyhow::ensure!(
        updated.status.success(),
        "unaudited update with partial slow relays failed: {} {}",
        String::from_utf8_lossy(&updated.stderr),
        String::from_utf8_lossy(&updated.stdout)
    );
    let installation = Installation::new(home.clone())?.with_desktop_dir(None);
    assert_eq!(installation.receipt("hello")?.current, v2.event);

    // 2. When ALL configured relays stall (even though the cached discovery head
    // already knows about v2), feedback refresh fails closed and blocks inheritance.
    let home_down = temp.path().join("home-down");
    assert!(
        run(&home_down, &mixed_relays, &["identity", "init"])
            .status
            .success()
    );
    let installed_down = run(
        &home_down,
        &mixed_relays,
        &[
            "--non-interactive",
            "install",
            &package_id,
            "--version",
            "1.0.0",
            "--release",
            &v1.event.id.to_hex(),
            "--allow-unaudited",
            "--json",
        ],
    );
    anyhow::ensure!(
        installed_down.status.success(),
        "v1 install failed: {}",
        String::from_utf8_lossy(&installed_down.stdout)
    );
    let check_down = run(
        &home_down,
        &all_silent_relays,
        &[
            "--non-interactive",
            "update",
            &package_id,
            "--check",
            "--if-current",
            &v1.event.id.to_hex(),
            "--release",
            &v2.event.id.to_hex(),
            "--json",
        ],
    );
    anyhow::ensure!(
        check_down.status.success(),
        "cached check failed: {} {}",
        String::from_utf8_lossy(&check_down.stderr),
        String::from_utf8_lossy(&check_down.stdout)
    );
    let check_down_json: serde_json::Value = serde_json::from_slice(&check_down.stdout)?;
    assert_eq!(
        check_down_json["inherit_unaudited"],
        serde_json::json!(false)
    );
    let blocked = run(
        &home_down,
        &all_silent_relays,
        &[
            "--non-interactive",
            "update",
            &package_id,
            "--if-current",
            &v1.event.id.to_hex(),
            "--release",
            &v2.event.id.to_hex(),
            "--json",
        ],
    );
    assert!(
        !blocked.status.success(),
        "update with zero healthy relays must fail closed: {}",
        String::from_utf8_lossy(&blocked.stdout)
    );
    assert!(
        String::from_utf8_lossy(&blocked.stdout).contains("requires 1 audit(s)"),
        "{}",
        String::from_utf8_lossy(&blocked.stdout)
    );
    let installation_down = Installation::new(home_down)?.with_desktop_dir(None);
    assert_eq!(installation_down.receipt("hello")?.current, v1.event);

    server.abort();
    Ok(())
}
