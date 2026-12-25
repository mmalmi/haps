use haps::{
    model::{PackageSpec, target},
    repository::Repository,
};
use nostr::nips::nip19::ToBech32;
use std::{collections::BTreeMap, fs, process::Command};

use crate::support::network;

#[tokio::test]
async fn game_update_requires_a_verified_listing_before_upload() -> anyhow::Result<()> {
    use haps::{discovery::Discovery, event_catalog::package_events};
    let temp = tempfile::tempdir()?;
    let keys = nostr::Keys::generate();
    let catalog = temp.path().join("catalog");
    let payload = temp.path().join("payload");
    let home = temp.path().join("home");
    fs::create_dir(&payload)?;
    fs::write(payload.join("game.json"), "{}")?;
    let repo = Repository::local(catalog.clone())?;
    for version in ["1.0.0", "1.1.0"] {
        let spec: PackageSpec = toml::from_str(&format!(
            "name='pond-hop'\nversion='{version}'\ntarget='iris-game-v1'\ndescription='Hop'"
        ))?;
        repo.publish(&keys, spec, &payload).await?;
    }
    // An invalid upload name ensures a failed guard cannot actually publish.
    let err = package_events(&home, &catalog, &keys, Some("-invalid"))
        .await
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("missing previous listing for pond-hop"),
        "{err}"
    );
    assert_eq!(Discovery::open(&home)?.pending()?, 0);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn publish_checks_catalog_before_using_existing_or_bundled_htree() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let accept = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let events = std::sync::Arc::new(tokio::sync::Mutex::new(Vec::new()));
    let app = axum::Router::new()
        .route("/", axum::routing::get(network::relay))
        .route("/catalog/*path", axum::routing::get(network::catalog_file))
        .with_state(network::RelayState {
            events: events.clone(),
            catalog: temp.path().into(),
            accept: accept.clone(),
        });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let relay = format!("ws://{}/", listener.local_addr()?);
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let catalog = temp.path().join("catalog with spaces");
    let payload = temp.path().join("payload");
    fs::create_dir(&payload)?;
    fs::write(payload.join("hello"), "hello")?;
    let keys = nostr::Keys::generate();
    let key_file = temp.path().join("publisher.key");
    fs::write(&key_file, keys.secret_key().to_secret_hex())?;
    Repository::local(catalog.clone())?
        .publish(
            &keys,
            PackageSpec {
                name: "hello".into(),
                version: "1.0.0".parse()?,
                target: target().into(),
                description: "Publication fixture".into(),
                commands: BTreeMap::from([("hello".into(), "hello".into())]),
                dependencies: Vec::new(),
                source: None,
                app: None,
                desktop: None,
            },
            &payload,
        )
        .await?;
    let bundle = temp.path().join("bundle");
    fs::create_dir_all(bundle.join("libexec"))?;
    let source = temp.path().join("htree.rs");
    fs::write(
        &source,
        r#"
fn main() {
    let mut args: Vec<_> = std::env::args().skip(1).collect();
    if args == ["--version"] { println!("htree 0.2.151"); return; }
    if args == ["add", "--help"] { println!("--unencrypted --compress"); return; }
    if args[0] == "--data-dir" { args.drain(..2); }
    if args[0] == "nostr-index" {
        assert_eq!(&args[..3], ["nostr-index", "import", "--events"]);
        let events = std::fs::read_to_string(&args[3]).unwrap();
        assert!(events.contains("haps_head") && events.contains("haps/release/"));
        println!("{{\"root\":\"{}\",\"imported\":2}}", std::env::var("TEST_ROOT").unwrap());
        return;
    }
    if args[0] == "push" {
        assert_eq!(args[1], std::env::var("TEST_ROOT").unwrap());
        if std::env::var_os("PUSH_FAIL").is_some() { std::process::exit(1); }
        return;
    }
    assert_eq!(args[0], "add");
    let directory = std::path::Path::new(&args[1]);
    assert!(directory.join("catalog.json").exists() || directory.join("index.json").exists());
    if std::env::var_os("EXPECT_UNENCRYPTED").is_some() {
        let flag = args.iter().position(|arg| arg == "--unencrypted").unwrap();
        args.remove(flag);
        assert!(!args.iter().any(|arg| arg == "--compress"));
    } else {
        assert!(!args.iter().any(|arg| arg == "--unencrypted"));
        if std::env::var_os("EXPECT_NO_COMPRESS").is_some() {
            assert!(!args.iter().any(|arg| arg == "--compress"));
        } else {
            let flag = args.iter().position(|arg| arg == "--compress").unwrap();
            args.remove(flag);
        }
    }
    assert!(args[2..] == ["--local"] || args[2..] == ["--publish", "my-packages"]);
    std::fs::write(std::env::var_os("PUBLISH_MARKER").unwrap(), std::env::current_exe().unwrap().to_string_lossy().as_bytes()).unwrap();
    if std::env::var_os("PUBLISH_FAIL").is_some() { std::process::exit(1); }
    println!("  published: {}/my-packages", std::env::var("TEST_HOST").unwrap());
    if args[2] == "--publish" {
        println!("  url:   {}/my-packages", std::env::var("TEST_HOST").unwrap());
        println!("  permalink: https://drive.iris.to/#/{}", std::env::var("TEST_ROOT").unwrap());
    } else {
        println!("  url:   {}", std::env::var("TEST_ROOT").unwrap());
    }
}
"#,
    )?;
    let suffix = std::env::consts::EXE_SUFFIX;
    let helper = bundle.join("libexec").join(format!("htree{suffix}"));
    assert!(
        Command::new("rustc")
            .arg(&source)
            .arg("-o")
            .arg(&helper)
            .status()?
            .success()
    );
    let haps = bundle.join(format!("haps{suffix}"));
    fs::copy(env!("CARGO_BIN_EXE_haps"), &haps)?;
    let marker = temp.path().join("marker");
    let encrypted_root = hashtree_core::nhash_encode_full(&hashtree_core::NHashData {
        hash: [1; 32],
        decrypt_key: Some([2; 32].into()),
    })
    .unwrap();
    let plain_root = hashtree_core::nhash_encode(&[1; 32]).unwrap();
    let publish = |binary: &std::path::Path,
                   path: &std::path::Path,
                   fail: bool,
                   expected: Option<nostr::EventId>,
                   options: &[&str]| {
        let mut command = Command::new(binary);
        command
            .env("PATH", path)
            .env("PUBLISH_MARKER", &marker)
            .env("TEST_HOST", keys.public_key().to_bech32().unwrap())
            .env("TEST_ROOT", &encrypted_root)
            .env("NOSTR_RELAYS", &relay)
            .env("HTREE_PREFER_LOCAL_DAEMON", "false")
            .env("HTREE_CONFIG_DIR", temp.path().join("hashtree"))
            .args(["--no-defaults", "--home"])
            .arg(temp.path().join("home"))
            .arg("publish")
            .arg(&catalog)
            .args(["--name", "my-packages", "--key-file"])
            .arg(&key_file);
        command.args(options);
        if options.contains(&"--unencrypted") {
            command
                .env("EXPECT_UNENCRYPTED", "1")
                .env("TEST_ROOT", &plain_root);
        }
        if options.contains(&"--no-compress") {
            command.env("EXPECT_NO_COMPRESS", "1");
        }
        if let Some(head) = expected {
            command.arg("--expect-listing-head").arg(head.to_hex());
        }
        if fail {
            command.env("PUBLISH_FAIL", "1");
        }
        command.output().unwrap()
    };
    let run = |binary: &std::path::Path, path: &std::path::Path, fail| {
        publish(binary, path, fail, None, &[])
    };
    let empty = temp.path().join("empty");
    fs::create_dir(&empty)?;
    let invalid = publish(
        &haps,
        &empty,
        false,
        None,
        &["--verify-cdn", "http://example.org"],
    );
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("HTTPS origin"));
    assert!(!marker.exists());
    let bundled = run(&haps, &empty, false);
    assert!(
        bundled.status.success(),
        "{}",
        String::from_utf8_lossy(&bundled.stderr)
    );
    assert!(fs::read_to_string(&marker)?.contains("libexec"));
    assert_eq!(
        fs::read_dir(temp.path().join("home/discovery/outbox"))?.count(),
        0
    );
    let announcements = haps::discovery::Discovery::open(&temp.path().join("home"))?
        .announcements(Some(keys.public_key()))
        .await?;
    assert_eq!(announcements[0].name, "hello");
    assert!(announcements[0].head.is_some());
    let original = announcements[0].event.clone();
    fs::remove_file(&marker)?;
    let wrong = nostr::EventId::from_byte_array([0; 32]);
    let mismatch = publish(&haps, &empty, false, Some(wrong), &[]);
    assert!(!mismatch.status.success());
    assert!(String::from_utf8_lossy(&mismatch.stderr).contains("expected listing head"));
    assert!(
        !marker.exists(),
        "unexpected listing must fail before upload"
    );
    let pinned = publish(&haps, &empty, false, Some(announcements[0].event.id), &[]);
    assert!(
        pinned.status.success(),
        "{}",
        String::from_utf8_lossy(&pinned.stderr)
    );
    assert!(marker.exists());
    let existing = temp.path().join("existing");
    fs::create_dir(&existing)?;
    fs::copy(&helper, existing.join(format!("htree{suffix}")))?;
    assert!(run(&haps, &existing, false).status.success());
    accept.store(false, std::sync::atomic::Ordering::Relaxed);
    assert!(
        !run(&haps, &existing, false).status.success(),
        "an explicit relay rejection must fail the current publication"
    );
    accept.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(fs::read_to_string(&marker)?.contains("existing"));
    assert!(!run(&haps, &existing, true).status.success());
    let bare = temp.path().join(format!("haps{suffix}"));
    fs::copy(&haps, &bare)?;
    let missing = run(&bare, &empty, false);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("cargo install hashtree-cli"));
    // Exercise the public catalog workflow too: Haps manages its own event index
    // and advertises an immutable root, with no external htree command required.
    let managed = temp.path().join("managed");
    let manifest = temp.path().join("haps.toml");
    fs::write(
        &manifest,
        format!(
            "name='hello'\nversion='1.0.0'\ntarget='{}'\ndescription='Hello'\n[commands]\nhello='hello'\n",
            target()
        ),
    )?;
    let managed_run = |args: &[&str], fail: bool| {
        let mut command = Command::new(&haps);
        if fail {
            command.env("PUSH_FAIL", "1");
        }
        command
            .env("PATH", &empty)
            .env("PUBLISH_MARKER", &marker)
            .env("TEST_HOST", keys.public_key().to_bech32().unwrap())
            .env("TEST_ROOT", &encrypted_root)
            .env("NOSTR_RELAYS", &relay)
            .env("HTREE_PREFER_LOCAL_DAEMON", "false")
            .env("HTREE_CONFIG_DIR", temp.path().join("hashtree"))
            .env("HAPS_HOME", &managed)
            .env("HAPS_NO_DEFAULTS", "true")
            .args(args)
            .output()
            .unwrap()
    };
    assert!(
        managed_run(
            &[
                "add",
                manifest.to_str().unwrap(),
                "--payload",
                payload.to_str().unwrap()
            ],
            false
        )
        .status
        .success()
    );
    let failed = managed_run(&["catalog", "publish"], true);
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("content upload failed"));
    assert!(!managed.join("discovery/outbox").exists());
    accept.store(false, std::sync::atomic::Ordering::Relaxed);
    assert!(
        !managed_run(&["catalog", "publish"], false).status.success(),
        "an explicit relay rejection must fail the current catalog publication"
    );
    accept.store(true, std::sync::atomic::Ordering::Relaxed);
    let published = managed_run(&["catalog", "publish"], false);
    assert!(
        published.status.success(),
        "{} {}",
        String::from_utf8_lossy(&published.stderr),
        String::from_utf8_lossy(&published.stdout)
    );
    let own_key: nostr::PublicKey = nostr::PublicKey::parse(
        String::from_utf8(managed_run(&["identity", "show"], false).stdout)?.trim(),
    )?;
    let selected = haps::discovery::Discovery::open(&managed.join("catalogs/default"))?;
    let heads = selected.announcements(Some(own_key)).await?;
    assert_eq!(heads.len(), 1);
    assert!(
        heads[0]
            .head
            .as_ref()
            .unwrap()
            .payload
            .starts_with("htree://nhash")
    );
    assert!(!managed.join("catalogs/default/public/index.json").exists());
    let discoveries = haps::discovery::Discovery::open(&managed)?;
    let announcements = discoveries
        .events(vec![
            nostr::Filter::new().kind(haps::event_catalog::INDEX_KIND),
        ])
        .await?;
    assert_eq!(announcements.len(), 1);
    assert_eq!(announcements[0].pubkey, own_key);
    assert!(hashtree_nostr::parse_verified_hashtree_root_event(&announcements[0])?.is_some());
    assert_eq!(
        haps::event_catalog::IndexAnnouncement::verify(announcements[0].clone())?.name,
        "default"
    );
    drop(discoveries);
    drop(selected);
    // A second publisher configured locally in `.git/config` can add and publish from shared
    // `~/.hashtree/keys` without passing --catalog/--key-file or altering identity.key.
    let games_keys = nostr::Keys::generate();
    let games_npub = games_keys.public_key().to_bech32()?;
    fs::create_dir_all(temp.path().join("hashtree"))?;
    fs::write(
        temp.path().join("hashtree/keys"),
        format!(
            "{} self\n{} games\n{} legacy\n",
            nostr::Keys::generate().secret_key().to_bech32()?,
            games_keys.secret_key().to_bech32()?,
            keys.secret_key().to_bech32()?,
        ),
    )?;
    let games_repo = temp.path().join("games-repo");
    fs::create_dir(&games_repo)?;
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(&games_repo)
            .status()?
            .success()
    );
    assert!(
        Command::new("git")
            .arg("-C")
            .arg(&games_repo)
            .args(["config", "--local", "haps.publisher", &games_npub])
            .status()?
            .success()
    );
    assert!(
        Command::new("git")
            .arg("-C")
            .arg(&games_repo)
            .args(["config", "--local", "haps.catalog", "games"])
            .status()?
            .success()
    );
    let games_manifest = games_repo.join("haps.toml");
    fs::write(
        &games_manifest,
        format!(
            "name='voxel'\nversion='1.0.0'\ntarget='{}'\ndescription='Voxel'\n[commands]\nvoxel='hello'\n",
            target()
        ),
    )?;
    let games_added = managed_run(
        &[
            "add",
            games_manifest.to_str().unwrap(),
            "--payload",
            payload.to_str().unwrap(),
        ],
        false,
    );
    assert!(
        games_added.status.success(),
        "{}",
        String::from_utf8_lossy(&games_added.stderr)
    );
    // Running `haps catalog publish` without a name inside `games_repo` picks `haps.catalog` from `.git/config`.
    let games_published = Command::new(&haps)
        .current_dir(&games_repo)
        .env("PATH", &empty)
        .env("PUBLISH_MARKER", &marker)
        .env("TEST_HOST", keys.public_key().to_bech32()?)
        .env("TEST_ROOT", &encrypted_root)
        .env("NOSTR_RELAYS", &relay)
        .env("HTREE_PREFER_LOCAL_DAEMON", "false")
        .env("HTREE_CONFIG_DIR", temp.path().join("hashtree"))
        .env("HAPS_HOME", &managed)
        .env("HAPS_NO_DEFAULTS", "true")
        .args(["catalog", "publish"])
        .output()?;
    assert!(
        games_published.status.success(),
        "{}",
        String::from_utf8_lossy(&games_published.stderr)
    );
    let games_heads = haps::discovery::Discovery::open(&managed.join("catalogs/games"))?
        .announcements(Some(games_keys.public_key()))
        .await?;
    assert_eq!(games_heads.len(), 1);
    assert_eq!(games_heads[0].name, "voxel");
    assert_eq!(
        nostr::PublicKey::parse(
            String::from_utf8(managed_run(&["identity", "show"], false).stdout)?.trim()
        )?,
        own_key,
        "publishing via ~/.hashtree/keys must preserve the home's existing identity.key"
    );
    // `haps publish` also resolves the catalog's existing signer from ~/.hashtree/keys without --key-file.
    // A cold publisher with no discovery presets must still read the same
    // configured relay it will write to, including edits from another tool.
    let old = &original;
    let edit = nostr::EventBuilder::new(old.kind, old.content.clone())
        .tags(
            old.tags
                .iter()
                .cloned()
                .chain([nostr::Tag::hashtag("multiplayer")]),
        )
        .custom_created_at(nostr::Timestamp::from(old.created_at.as_secs() + 1))
        .sign_with_keys(&keys)?;
    let edited_id = edit.id;
    events.lock().await.push(edit);
    fs::write(
        temp.path().join("hashtree/config.toml"),
        format!("[nostr]\nrelays = ['{relay}']\n"),
    )?;
    let auto_dir_publish = Command::new(&haps)
        .env("PATH", &empty)
        .env("PUBLISH_MARKER", &marker)
        .env("TEST_HOST", keys.public_key().to_bech32()?)
        .env("TEST_ROOT", &encrypted_root)
        .env_remove("NOSTR_RELAYS")
        .env("HTREE_PREFER_LOCAL_DAEMON", "false")
        .env("HTREE_CONFIG_DIR", temp.path().join("hashtree"))
        .args(["--no-defaults", "--home"])
        .arg(temp.path().join("home-auto"))
        .arg("publish")
        .arg(&catalog)
        .args(["--name", "my-packages", "--expect-listing-head"])
        .arg(edited_id.to_hex())
        .output()?;
    assert!(
        auto_dir_publish.status.success(),
        "{}",
        String::from_utf8_lossy(&auto_dir_publish.stderr)
    );
    let fresh = haps::discovery::Discovery::open(&temp.path().join("home-auto"))?
        .announcements(Some(keys.public_key()))
        .await?;
    assert_eq!(fresh[0].event.id, edited_id);
    // Explicit --encrypted/--compress (now default), --no-compress, and --unencrypted opt-outs all work.
    let chk = publish(&haps, &empty, false, Some(edited_id), &["--encrypted"]);
    assert!(
        chk.status.success(),
        "{}",
        String::from_utf8_lossy(&chk.stderr)
    );
    let compressed = publish(&haps, &empty, false, Some(edited_id), &["--compress"]);
    assert!(
        compressed.status.success(),
        "{}",
        String::from_utf8_lossy(&compressed.stderr)
    );
    let uncompressed = publish(&haps, &empty, false, Some(edited_id), &["--no-compress"]);
    assert!(
        uncompressed.status.success(),
        "{}",
        String::from_utf8_lossy(&uncompressed.stderr)
    );
    let unencrypted = publish(&haps, &empty, false, Some(edited_id), &["--unencrypted"]);
    assert!(
        unencrypted.status.success(),
        "{}",
        String::from_utf8_lossy(&unencrypted.stderr)
    );
    fs::remove_file(&marker)?;
    let file = catalog.join("catalog.json");
    let mut event: serde_json::Value = serde_json::from_slice(&fs::read(&file)?)?;
    event["sig"] = "0".repeat(128).into();
    fs::write(file, serde_json::to_vec(&event)?)?;
    assert!(!run(&haps, &existing, false).status.success());
    assert!(!marker.exists(), "invalid catalogs must not be published");
    task.abort();
    Ok(())
}
