use haps::{
    discovery::{Announcement, Discovery},
    event_catalog::IndexAnnouncement,
    model::{PackageSpec, target},
    repository::Repository,
};
use nostr::{Event, EventBuilder, Keys, Tag};
use std::{collections::BTreeMap, fs, path::Path, process::Command};

fn cli(home: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_haps"))
        .env("HAPS_HOME", home)
        .env("HAPS_NO_DEFAULTS", "true")
        .env_remove("NOSTR_RELAYS")
        .env("HTREE_CONFIG_DIR", home.join("htree"))
        .args(args)
        .output()
        .unwrap()
}
fn ok(home: &Path, args: &[&str]) -> String {
    let result = cli(home, args);
    assert!(
        result.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn add_defaults_to_own_catalog_and_remove_does_not_install_or_publish() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let home = temp.path().join("home");
    let payload = temp.path().join("payload");
    fs::create_dir(&payload)?;
    fs::write(payload.join("hello"), b"hello")?;
    let manifest = temp.path().join("haps.toml");
    fs::write(
        &manifest,
        format!(
            "name='hello'\nversion='1.0.0'\ntarget='{}'\ndescription='Hello'\n[commands]\nhello='hello'\n",
            target()
        ),
    )?;
    ok(
        &home,
        &[
            "add",
            manifest.to_str().unwrap(),
            "--payload",
            payload.to_str().unwrap(),
        ],
    );
    let events: Vec<Event> = serde_json::from_str(&ok(&home, &["catalog", "show"]))?;
    assert_eq!(events.len(), 1);
    let release = haps::model::Release::verify(events[0].clone())?;
    assert_eq!(release.author(), ok(&home, &["identity", "show"]).trim());
    assert!(!home.join("installed.json").exists());
    assert!(!home.join("discovery/outbox").exists());
    assert!(ok(&home, &["catalog", "list"]).contains("default"));
    ok(&home, &["catalog", "remove", "hello"]);
    let events: Vec<Event> = serde_json::from_str(&ok(&home, &["catalog", "show"]))?;
    assert!(events.is_empty());
    assert!(
        !cli(&home, &["catalog", "show", "../escape"])
            .status
            .success()
    );
    Ok(())
}

#[tokio::test]
async fn curator_preserves_original_events_and_lookup_merges_independent_indexes()
-> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let alice = Keys::generate();
    let bob = Keys::generate();
    let curator = Keys::generate();
    let mut heads = Vec::new();
    for (author, name) in [(&alice, "alpha"), (&bob, "beta")] {
        let spec = PackageSpec {
            name: name.into(),
            version: "1.0.0".parse()?,
            target: target().into(),
            description: "Friendly package".into(),
            commands: BTreeMap::from([(name.into(), "app".into())]),
            dependencies: Vec::new(),
            source: None,
            app: None,
            desktop: None,
        };
        // Legacy metadata remains useful in a selected event index too.
        heads.push(Announcement::sign(
            author,
            &spec,
            "https://packages.example.test",
        )?);
    }
    let reader = temp.path().join("reader");
    let global = Discovery::open(&reader)?;
    global.ingest(heads.clone()).await?;
    drop(global);
    ok(
        &reader,
        &["add", &format!("{}/alpha", alice.public_key().to_hex())],
    );
    let selected: Vec<Event> = serde_json::from_str(&ok(&reader, &["catalog", "show"]))?;
    assert_eq!(
        selected,
        vec![heads[0].clone()],
        "browsing another package must not publish it"
    );
    let selected = Discovery::open(&reader.join("catalogs/default"))?;
    let first = temp.path().join("first");
    selected.export_index(&first, &curator).await?;
    let second = temp.path().join("second");
    let other = Discovery::open(&temp.path().join("other"))?;
    other.ingest(heads.clone()).await?;
    other.export_index(&second, &bob).await?;
    let lookup = haps::lookup::Lookup::default()
        .index(
            "first",
            std::sync::Arc::new(haps::index_reader::IndexReader::new(
                &reader,
                first.to_str().unwrap(),
                &curator.public_key().to_hex(),
            )),
        )?
        .index(
            "second",
            std::sync::Arc::new(haps::index_reader::IndexReader::new(
                &reader,
                second.to_str().unwrap(),
                &bob.public_key().to_hex(),
            )),
        )?;
    let events = lookup
        .query(vec![
            nostr::Filter::new()
                .kind(haps::discovery::SOFTWARE_KIND)
                .search("friendly"),
        ])
        .await?;
    assert_eq!(
        events.len(),
        2,
        "indexes are additive and duplicate events appear once"
    );
    assert!(events.contains(&heads[0]) && events.contains(&heads[1]));
    Ok(())
}

#[tokio::test]
async fn direct_head_cannot_change_publisher_release_or_platform() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let author = Keys::generate();
    let impostor = Keys::generate();
    let payload = temp.path().join("payload");
    fs::create_dir(&payload)?;
    fs::write(payload.join("app"), b"payload")?;
    let repo = Repository::local(temp.path().join("repo"))?;
    let spec = PackageSpec {
        name: "hello".into(),
        version: "1.0.0".parse()?,
        target: target().into(),
        description: "Hello".into(),
        commands: BTreeMap::from([("hello".into(), "app".into())]),
        dependencies: Vec::new(),
        source: None,
        app: None,
        desktop: None,
    };
    let release = repo.publish(&author, spec, &payload).await?;
    let snapshot = repo.catalog(&author.public_key().to_hex()).await?;
    let event = Announcement::sign_direct(
        &author,
        &repo,
        &snapshot,
        "hello",
        "https://packages.example.test",
    )
    .await?;
    let announcement = Announcement::verify(event.clone())?;
    let head = announcement.head.unwrap();
    // Curation can use the original signed release already supplied by an index;
    // it must not require the publisher's content server to be online.
    let reader = temp.path().join("reader");
    let cached = Discovery::open(&reader)?;
    cached
        .ingest([event.clone(), release.event.clone()])
        .await?;
    drop(cached);
    haps::event_catalog::add_package(&reader, "favorites", "hello").await?;
    let selected = Discovery::open(&reader.join("catalogs/favorites"))?
        .events(vec![nostr::Filter::new()])
        .await?;
    assert_eq!(selected.len(), 2);
    assert!(selected.contains(&release.event) && selected.contains(&event));
    let pointer = &head.releases[0];
    assert!(
        head.verify_release(
            pointer,
            release.event.clone(),
            &impostor.public_key().to_hex(),
            "hello"
        )
        .is_err()
    );
    let mut wrong = pointer.clone();
    wrong.target = "other-platform".into();
    assert!(
        head.verify_release(
            &wrong,
            release.event.clone(),
            &author.public_key().to_hex(),
            "hello"
        )
        .is_err()
    );
    assert!(
        head.verify_release(
            pointer,
            release.event,
            &author.public_key().to_hex(),
            "other-name"
        )
        .is_err()
    );
    let mut data: serde_json::Value = serde_json::from_str(&event.content)?;
    data["payload"] = "htree://npub1invalid/mutable".into();
    let forged = EventBuilder::new(event.kind, data.to_string())
        .tags(event.tags.clone())
        .sign_with_keys(&author)?;
    assert!(Announcement::verify(forged).is_err());
    let advanced =
        haps::event_catalog::advance(&author, event.clone(), std::slice::from_ref(&event))?;
    assert_eq!(
        advanced, event,
        "an unchanged retry must preserve the exact signed head"
    );
    // Invalid catalog advertisements are rejected before being retained.
    let bad = EventBuilder::new(haps::model::APP_KIND, "{}")
        .tags([Tag::identifier("haps/index/../bad")])
        .sign_with_keys(&author)?;
    assert!(IndexAnnouncement::verify(bad).is_err());
    let good = IndexAnnouncement::sign(
        &author,
        "apps",
        &format!("htree://{}", hashtree_core::nhash_encode(&[1; 32])?),
    )?;
    assert_eq!(IndexAnnouncement::verify(good)?.name, "apps");
    Ok(())
}

#[test]
fn local_git_publish_config_matches_hashtree_keys_defaults_catalog_and_rejects_mismatches()
-> anyhow::Result<()> {
    use nostr::nips::nip19::ToBech32;

    let temp = tempfile::tempdir()?;
    let home = temp.path().join("home");
    let htree_dir = home.join("htree");
    fs::create_dir_all(&htree_dir)?;
    let repo_dir = temp.path().join("repo");
    fs::create_dir(&repo_dir)?;
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo_dir)
            .status()?
            .success()
    );
    let payload = temp.path().join("payload");
    fs::create_dir(&payload)?;
    fs::write(payload.join("game.json"), b"{}")?;

    let personal = Keys::generate();
    let games = Keys::generate();
    let other = Keys::generate();
    let games_npub = games.public_key().to_bech32()?;
    let games_nsec = games.secret_key().to_bech32()?;
    let other_npub = other.public_key().to_bech32()?;

    // Tracked haps.toml stays publisher-neutral (no publisher key committed in repo files).
    let manifest = repo_dir.join("haps.toml");
    fs::write(
        &manifest,
        "name='voxel-demo'\nversion='1.0.0'\ntarget='iris-game-v1'\ndescription='Voxel demo'\n",
    )?;
    let git_cfg = |dir: &Path, key: &str, value: &str| {
        assert!(
            Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(["config", "--local", key, value])
                .status()
                .unwrap()
                .success()
        );
    };
    git_cfg(&repo_dir, "haps.publisher", &games_npub);
    git_cfg(&repo_dir, "haps.catalog", "iris-games");

    // 1. Fails fast when no matching key exists and does NOT auto-create a random identity.key.
    let missing = cli(
        &home,
        &[
            "add",
            manifest.to_str().unwrap(),
            "--payload",
            payload.to_str().unwrap(),
        ],
    );
    assert!(
        !missing.status.success(),
        "expected add to fail when local haps.publisher key is unavailable"
    );
    assert!(
        !home.join("identity.key").exists(),
        "local haps.publisher failure must not auto-generate a throwaway identity.key"
    );

    // 2. Multi-key ~/.hashtree/keys (personal first, games second, plus a public npub alias).
    let keys_content = format!(
        "# Shared keyring\n{} self\n{} iris-games\n{} bob\n",
        personal.secret_key().to_bech32()?,
        games_nsec,
        other_npub,
    );
    fs::write(htree_dir.join("keys"), &keys_content)?;

    // `haps add` reads repo_dir/.git/config even when invoked from outside repo_dir.
    let added = ok(
        &home,
        &[
            "add",
            manifest.to_str().unwrap(),
            "--payload",
            payload.to_str().unwrap(),
        ],
    );
    assert!(added.contains("iris-games"), "unexpected output: {added}");
    assert!(
        !home.join("identity.key").exists(),
        "matching ~/.hashtree/keys should not create or overwrite identity.key"
    );
    let events: Vec<Event> = serde_json::from_str(&ok(&home, &["catalog", "show", "iris-games"]))?;
    assert_eq!(events.len(), 1);
    let release = haps::model::Release::verify(events[0].clone())?;
    assert_eq!(release.event.pubkey, games.public_key());

    // Explicit --catalog overrides git config haps.catalog while still enforcing publisher key.
    ok(
        &home,
        &[
            "add",
            manifest.to_str().unwrap(),
            "--payload",
            payload.to_str().unwrap(),
            "--catalog",
            "custom-games",
        ],
    );
    let custom_events: Vec<Event> =
        serde_json::from_str(&ok(&home, &["catalog", "show", "custom-games"]))?;
    assert_eq!(custom_events.len(), 1);
    assert_eq!(custom_events[0].pubkey, games.public_key());

    // 3. `haps pack` rejects wrong explicit --key-file and accepts matching ~/.hashtree/keys.
    let wrong_key = temp.path().join("wrong.key");
    fs::write(&wrong_key, personal.secret_key().to_bech32()?)?;
    let out = temp.path().join("packed");
    let bad_pack = cli(
        &home,
        &[
            "pack",
            manifest.to_str().unwrap(),
            "--target",
            "iris-game-v1",
            "--payload",
            payload.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
            "--key-file",
            wrong_key.to_str().unwrap(),
        ],
    );
    assert!(
        !bad_pack.status.success(),
        "expected pack to reject mismatched explicit --key-file"
    );
    assert!(
        String::from_utf8_lossy(&bad_pack.stderr).contains("does not match configured publisher"),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&bad_pack.stderr)
    );

    let packed_stdout = ok(
        &home,
        &[
            "pack",
            manifest.to_str().unwrap(),
            "--target",
            "iris-game-v1",
            "--payload",
            payload.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ],
    );
    let packed_event: Event = serde_json::from_str(&packed_stdout)?;
    assert_eq!(packed_event.pubkey, games.public_key());

    // 4. Packing a different configured publisher into the same catalog directory is rejected.
    let other_repo = temp.path().join("other-repo");
    fs::create_dir(&other_repo)?;
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(&other_repo)
            .status()?
            .success()
    );
    let other_manifest = other_repo.join("haps.toml");
    fs::write(
        &other_manifest,
        "name='voxel-other'\nversion='1.0.0'\ntarget='iris-game-v1'\ndescription='Other'\n",
    )?;
    git_cfg(&other_repo, "haps.publisher", &other_npub);
    let mismatch = cli(
        &home,
        &[
            "pack",
            other_manifest.to_str().unwrap(),
            "--target",
            "iris-game-v1",
            "--payload",
            payload.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ],
    );
    assert!(!mismatch.status.success());
    assert!(
        String::from_utf8_lossy(&mismatch.stderr)
            .contains("configured publisher does not match existing catalog signer"),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&mismatch.stderr)
    );

    // 5. Reject secret keys in git config haps.publisher and unsafe catalog names in haps.catalog.
    git_cfg(&other_repo, "haps.publisher", &games_nsec);
    let bad_secret = cli(
        &home,
        &[
            "pack",
            other_manifest.to_str().unwrap(),
            "--target",
            "iris-game-v1",
            "--payload",
            payload.to_str().unwrap(),
            "--out",
            temp.path().join("unused").to_str().unwrap(),
        ],
    );
    assert!(!bad_secret.status.success());
    assert!(
        String::from_utf8_lossy(&bad_secret.stderr).contains("never a secret key"),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&bad_secret.stderr)
    );
    git_cfg(&other_repo, "haps.publisher", &games_npub);
    git_cfg(&other_repo, "haps.catalog", "../escape");
    let bad_catalog = cli(
        &home,
        &[
            "add",
            other_manifest.to_str().unwrap(),
            "--payload",
            payload.to_str().unwrap(),
        ],
    );
    assert!(!bad_catalog.status.success());

    // 6. Without git config haps.publisher, multiple keys in ~/.hashtree/keys fail fast
    // non-interactively (listing available npubs without secrets) instead of guessing,
    // while an explicit initialized HAPS_HOME uses its own identity.key unambiguously.
    let unpinned_repo = temp.path().join("unpinned-repo");
    fs::create_dir(&unpinned_repo)?;
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(&unpinned_repo)
            .status()?
            .success()
    );
    let unpinned_manifest = unpinned_repo.join("haps.toml");
    fs::write(
        &unpinned_manifest,
        "name='unpinned'\nversion='1.0.0'\ntarget='iris-game-v1'\ndescription='Unpinned'\n",
    )?;
    let ambiguous = cli(
        &home,
        &[
            "add",
            unpinned_manifest.to_str().unwrap(),
            "--payload",
            payload.to_str().unwrap(),
        ],
    );
    assert!(
        !ambiguous.status.success(),
        "expected unpinned multi-key add without identity.key to fail fast non-interactively"
    );
    let ambiguous_stderr = String::from_utf8_lossy(&ambiguous.stderr);
    assert!(
        ambiguous_stderr.contains("multiple local signing keys")
            && ambiguous_stderr.contains(&personal.public_key().to_bech32()?)
            && ambiguous_stderr.contains(&games_npub)
            && ambiguous_stderr.contains("iris-games")
            && !ambiguous_stderr.contains("nsec1"),
        "unexpected ambiguous stderr: {ambiguous_stderr}"
    );
    assert!(
        !home.join("identity.key").exists(),
        "ambiguous key error must not auto-generate identity.key"
    );

    // Once HAPS_HOME has its own identity.key, explicit HAPS_HOME selects it unambiguously.
    let initialized_author = ok(&home, &["identity", "init"]).trim().to_string();
    ok(
        &home,
        &[
            "add",
            unpinned_manifest.to_str().unwrap(),
            "--payload",
            payload.to_str().unwrap(),
            "--catalog",
            "explicit-home-test",
        ],
    );
    let explicit_events: Vec<Event> =
        serde_json::from_str(&ok(&home, &["catalog", "show", "explicit-home-test"]))?;
    assert_eq!(explicit_events.len(), 1);
    assert_eq!(explicit_events[0].pubkey.to_hex(), initialized_author);

    Ok(())
}
