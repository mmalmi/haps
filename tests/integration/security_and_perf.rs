use haps::{
    audit::{BuildIdentity, Evidence, Reviewer},
    comments::{Comments, Scope, create as create_comment, verify as verify_comment},
    discovery::{Announcement, Discovery, SOFTWARE_KIND},
    index_reader::IndexReader,
    install::Installation,
    model::{
        APP_KIND, Manifest, PackageSpec, Release, ReleaseData, SourceInfo, read_regular_text,
        safe_path, sign_release, target,
    },
    repository::Repository,
    trust::{Trust, attest_at, attest_audit_at, warn_at},
};
use nostr::{EventBuilder, Filter, Keys, Kind, Tag, Timestamp};
use nostr_pubsub::{EventBus, QueryOptions};
use std::{collections::BTreeMap, fs, time::Instant};

fn sample_release(keys: &Keys, name: &str, version: &str, hash_byte: u8) -> Release {
    let data = ReleaseData {
        schema: "haps.release.v1".into(),
        package: PackageSpec {
            name: name.into(),
            version: version.parse().unwrap(),
            target: target().into(),
            description: format!("Package {name}"),
            commands: BTreeMap::new(),
            dependencies: vec![],
            source: Some(SourceInfo {
                git: "https://example.org/repo".into(),
                rev: "a".repeat(40),
            }),
            app: None,
            desktop: None,
        },
        manifest: hashtree_core::Cid {
            hash: [hash_byte; 32],
            key: None,
        }
        .to_string(),
    };
    Release::verify(sign_release(keys, &data).unwrap()).unwrap()
}

fn relations(keys: &Keys, kind: Kind, people: &[&Keys], at: u64) -> nostr::Event {
    EventBuilder::new(kind, "")
        .tags(people.iter().map(|key| Tag::public_key(key.public_key())))
        .custom_created_at(Timestamp::from(at))
        .sign_with_keys(keys)
        .unwrap()
}

fn evidence(method: &str, release: &Release) -> Evidence {
    Evidence {
        schema: "haps.audit.v1".into(),
        method: method.into(),
        provenance: "Reviewed fixture".into(),
        binary_match: method != "source-review",
        reviewer: Some(Reviewer {
            agent: "codex".into(),
            requested_model: Some("gpt-5".into()),
            reported_model: Some("gpt-5".into()),
        }),
        build: Some(BuildIdentity {
            recipe_sha256: "b".repeat(64),
            manifest: release.data.manifest.clone(),
        }),
    }
}

#[test]
fn trust_batch_ingest_matches_serial_and_blocks_directly_muted_index_authors() {
    let me = Keys::generate();
    let seed = Keys::generate();
    let friend = Keys::generate();
    let hop2 = Keys::generate();
    let muted_friend = Keys::generate();
    let stranger = Keys::generate();
    let now = Timestamp::now().as_secs() - 20;

    let rel_friend = sample_release(&friend, "alpha", "1.0.0", 1);
    let rel_hop2 = sample_release(&hop2, "beta", "1.0.0", 2);
    let rel_stranger = sample_release(&stranger, "gamma", "1.0.0", 3);

    let initial_events = vec![
        relations(&me, Kind::ContactList, &[&friend, &muted_friend], now),
        relations(&me, Kind::MuteList, &[&muted_friend], now),
        relations(&friend, Kind::ContactList, &[&hop2], now),
        relations(&seed, Kind::ContactList, &[&stranger], now),
        attest_audit_at(
            &friend,
            rel_hop2.event.id,
            "Audited beta".into(),
            &evidence("agent-rebuild", &rel_hop2),
            now * 1000,
        )
        .unwrap(),
        attest_audit_at(
            &hop2,
            rel_stranger.event.id,
            "Source reviewed gamma".into(),
            &evidence("source-review", &rel_stranger),
            now * 1000,
        )
        .unwrap(),
        attest_at(
            &friend,
            rel_stranger.event.id,
            true,
            "Vouch gamma".into(),
            now * 1000,
        )
        .unwrap(),
        warn_at(
            &hop2,
            rel_friend.event.id,
            true,
            "Check alpha".into(),
            now * 1000,
        )
        .unwrap(),
    ];

    let replacement_events = vec![
        relations(&me, Kind::ContactList, &[&friend], now + 2),
        warn_at(
            &hop2,
            rel_friend.event.id,
            false,
            "Cleared alpha".into(),
            (now + 2) * 1000,
        )
        .unwrap(),
    ];

    let mut serial = Trust::new(me.public_key().to_hex());
    serial
        .set_starting_point(Some(seed.public_key().to_hex()))
        .unwrap();
    for event in initial_events.iter().chain(&replacement_events) {
        serial.ingest(event.clone()).unwrap();
    }

    let mut batched = Trust::new(me.public_key().to_hex());
    batched
        .set_starting_point(Some(seed.public_key().to_hex()))
        .unwrap();
    assert!(batched.ingest_many(initial_events).unwrap());
    assert!(batched.ingest_many(replacement_events).unwrap());

    for person in [&me, &seed, &friend, &hop2, &muted_friend, &stranger] {
        let hex = person.public_key().to_hex();
        assert_eq!(serial.distance(&hex), batched.distance(&hex));
        assert_eq!(serial.muted(&hex), batched.muted(&hex));
        assert_eq!(serial.overmuted(&hex), batched.overmuted(&hex));
        assert_eq!(
            serial.eligible_index_author(&hex),
            batched.eligible_index_author(&hex)
        );
        assert_eq!(
            serial.followed_by_friends(&hex),
            batched.followed_by_friends(&hex)
        );
    }
    assert!(batched.muted(&muted_friend.public_key().to_hex()));
    assert!(!batched.eligible_index_author(&muted_friend.public_key().to_hex()));
    assert!(batched.eligible_index_author(&friend.public_key().to_hex()));
    assert!(batched.eligible_index_author(&hop2.public_key().to_hex()));

    for release in [&rel_friend, &rel_hop2, &rel_stranger] {
        assert_eq!(
            serial.socially_trusted(release),
            batched.socially_trusted(release)
        );
        assert_eq!(serial.attesters(release), batched.attesters(release));
        assert_eq!(serial.audits(release).len(), batched.audits(release).len());
        assert_eq!(
            serial.source_reviews(release).len(),
            batched.source_reviews(release).len()
        );
        assert_eq!(
            serial.source_build_reviews(release).len(),
            batched.source_build_reviews(release).len()
        );
        assert_eq!(
            serial.warnings(release).len(),
            batched.warnings(release).len()
        );
        assert_eq!(
            serial.authorize_install(release, false, 1, false).is_ok(),
            batched.authorize_install(release, false, 1, false).is_ok()
        );
    }
    assert!(batched.warnings(&rel_friend).is_empty());
    assert!(
        batched
            .authorize_install(&rel_hop2, false, 1, false)
            .is_ok()
    );

    serial.set_starting_point(None).unwrap();
    batched.set_starting_point(None).unwrap();
    assert_eq!(
        serial.distance(&stranger.public_key().to_hex()),
        batched.distance(&stranger.public_key().to_hex())
    );
    assert!(batched.distance(&stranger.public_key().to_hex()).is_none());
}

#[test]
fn trust_indexed_queries_avoid_rescanning_claims() {
    let me = Keys::generate();
    let now = Timestamp::now().as_secs() - 10;
    let peers: Vec<_> = (0..30).map(|_| Keys::generate()).collect();
    let releases: Vec<_> = (0..100)
        .map(|i| {
            sample_release(
                &peers[i % peers.len()],
                &format!("pkg-{i}"),
                "1.0.0",
                i as u8,
            )
        })
        .collect();

    let mut events = Vec::new();
    let refs: Vec<_> = peers.iter().collect();
    events.push(relations(&me, Kind::ContactList, &refs, now));
    for (i, release) in releases.iter().enumerate() {
        let reviewer = &peers[(i + 1) % peers.len()];
        events.push(
            attest_audit_at(
                reviewer,
                release.event.id,
                "Audited".into(),
                &evidence("agent-rebuild", release),
                now * 1000,
            )
            .unwrap(),
        );
        let voucher = &peers[(i + 2) % peers.len()];
        events.push(
            attest_at(
                voucher,
                release.event.id,
                true,
                "Vouched".into(),
                now * 1000,
            )
            .unwrap(),
        );
    }

    let mut trust = Trust::new(me.public_key().to_hex());
    trust.ingest_many(events).unwrap();

    let start = Instant::now();
    let mut approved = 0usize;
    let mut audited = 0usize;
    for release in &releases {
        assert!(trust.socially_trusted(release));
        approved += trust.attestation_records(release).len();
        audited += trust.audit_records(release).len();
        trust.authorize_install(release, false, 1, false).unwrap();
    }
    let elapsed = start.elapsed();
    assert_eq!(approved, 200);
    assert_eq!(audited, 100);
    // Indexed queries take ~1ms in release and <20ms in debug; guard against O(R*E) regressions.
    assert!(
        elapsed.as_secs() < 2,
        "indexed trust queries regressed to {elapsed:?}"
    );
}

#[test]
fn comments_reject_duplicate_lowercase_a_tag_and_serve_verified_thread() {
    let publisher = Keys::generate();
    let commenter = Keys::generate();
    let release = sample_release(&publisher, "hello", "1.0.0", 7);
    let valid =
        create_comment(&commenter, &release.event, true, None, "Looks solid".into()).unwrap();
    let mut comments = Comments::default();
    comments.ingest(valid).unwrap();
    assert_eq!(
        comments
            .thread(&Scope::Release {
                publisher: publisher.public_key().to_hex(),
                release_id: release.event.id.to_hex(),
            })
            .len(),
        1
    );

    let coord = format!(
        "{}:{}:{}",
        APP_KIND.as_u16(),
        publisher.public_key().to_hex(),
        release.coordinate()
    );
    let forged = EventBuilder::new(Kind::Comment, "Ambiguous parent")
        .tags([
            Tag::parse(["A", &coord]).unwrap(),
            Tag::parse(["K", &APP_KIND.as_u16().to_string()]).unwrap(),
            Tag::parse(["P", &publisher.public_key().to_hex()]).unwrap(),
            Tag::parse(["a", &coord]).unwrap(),
            Tag::parse(["a", &coord]).unwrap(),
            Tag::parse(["k", &APP_KIND.as_u16().to_string()]).unwrap(),
            Tag::parse(["p", &publisher.public_key().to_hex()]).unwrap(),
        ])
        .sign_with_keys(&commenter)
        .unwrap();
    assert!(verify_comment(&forged).is_err());
    assert!(comments.ingest(forged).is_err());
}

#[tokio::test]
async fn discovery_invalid_events_do_not_starve_valid_announcements() {
    let temp = tempfile::tempdir().unwrap();
    let discovery = Discovery::open(temp.path()).unwrap();
    let author = Keys::generate();
    let now = Timestamp::now().as_secs() - 5;

    let mut batch = Vec::new();
    for i in 0..2_500 {
        batch.push(
            EventBuilder::new(Kind::TextNote, format!("noise {i}"))
                .custom_created_at(Timestamp::from(now))
                .sign_with_keys(&author)
                .unwrap(),
        );
    }
    let mut expected_ids = Vec::new();
    for name in ["alpha", "beta", "gamma"] {
        let event = EventBuilder::new(SOFTWARE_KIND, "Signed package")
            .tags([
                Tag::identifier(name),
                Tag::parse(["name", name]).unwrap(),
                Tag::parse(["haps_catalog", "https://packages.example.org/catalog"]).unwrap(),
                Tag::hashtag("haps"),
            ])
            .custom_created_at(Timestamp::from(now))
            .sign_with_keys(&author)
            .unwrap();
        Announcement::verify(event.clone()).unwrap();
        expected_ids.push(event.id);
        batch.push(event);
    }

    assert_eq!(discovery.ingest(batch).await.unwrap(), 3);
    let stored = discovery.events(vec![Filter::new()]).await.unwrap();
    assert_eq!(stored.len(), 3);
    for id in expected_ids {
        assert!(stored.iter().any(|event| event.id == id));
    }
}

#[tokio::test]
async fn index_reader_rejects_malformed_htree_reference_without_panicking() {
    let temp = tempfile::tempdir().unwrap();
    let author = Keys::generate().public_key().to_hex();
    for bad in ["htree://missing-slash", "htree://self"] {
        let reader = IndexReader::new(temp.path(), bad, &author);
        assert!(
            reader
                .query(vec![Filter::new()], QueryOptions::default())
                .await
                .is_err(),
            "expected {bad:?} to return an error without panicking"
        );
    }
}

#[test]
fn model_path_source_url_and_evidence_hardening() {
    for bad in [
        "CON .txt",
        "nul  .exe",
        "dir/COM1 .bin",
        "LPT9   .dat",
        "../escape",
        "a\\b",
    ] {
        assert!(safe_path(bad).is_err(), "expected {bad:?} to fail");
    }
    assert!(safe_path("console/config.txt").is_ok());

    let rev = "a".repeat(40);
    assert!(
        SourceInfo {
            git: "https:///empty-host".into(),
            rev: rev.clone()
        }
        .validate()
        .is_err()
    );
    assert!(
        SourceInfo {
            git: "htree:///empty-host".into(),
            rev: rev.clone()
        }
        .validate()
        .is_err()
    );
    assert!(
        SourceInfo {
            git: format!("https://example.org/{}", "a".repeat(2050)),
            rev: rev.clone()
        }
        .validate()
        .is_err()
    );
    assert!(
        SourceInfo {
            git: "https://example.org/org/repo".into(),
            rev: rev.clone()
        }
        .validate()
        .is_ok()
    );

    let keys = Keys::generate();
    let release = sample_release(&keys, "demo", "1.0.0", 9);
    let mut bad_agent = evidence("agent-rebuild", &release);
    bad_agent.reviewer.as_mut().unwrap().agent = "--evil".into();
    assert!(bad_agent.validate().is_err());

    let mut bad_model = evidence("agent-rebuild", &release);
    bad_model.reviewer.as_mut().unwrap().requested_model = Some("-o".into());
    assert!(bad_model.validate().is_err());

    let mut bad_reported = evidence("agent-rebuild", &release);
    bad_reported.reviewer.as_mut().unwrap().reported_model = Some("--flag".into());
    assert!(bad_reported.validate().is_err());

    let temp = tempfile::tempdir().unwrap();
    assert_eq!(
        read_regular_text(&temp.path().join("missing.txt")).unwrap(),
        None
    );
    let regular = temp.path().join("ok.txt");
    fs::write(&regular, "hello").unwrap();
    assert_eq!(
        read_regular_text(&regular).unwrap().as_deref(),
        Some("hello")
    );
    let oversized = temp.path().join("big.txt");
    fs::write(&oversized, vec![b'a'; haps::model::MAX_METADATA + 1]).unwrap();
    assert!(read_regular_text(&oversized).is_err());
}

#[cfg(unix)]
#[test]
fn desktop_and_read_regular_text_reject_symlinks_without_following() {
    use std::os::unix::fs::symlink;

    let temp = tempfile::tempdir().unwrap();
    let secret = temp.path().join("secret.txt");
    fs::write(&secret, "do not overwrite").unwrap();
    let link = temp.path().join("link.desktop");
    symlink(&secret, &link).unwrap();

    assert!(read_regular_text(&link).is_err());
    assert_eq!(fs::read_to_string(&secret).unwrap(), "do not overwrite");

    let err =
        haps::desktop::transaction(&link, None, Some("[Desktop Entry]\n"), || Ok(())).unwrap_err();
    assert!(err.to_string().contains("not an owned regular file"));
    assert_eq!(fs::read_to_string(&secret).unwrap(), "do not overwrite");
}

#[tokio::test]
async fn stage_payload_verifies_zero_byte_and_non_empty_files() {
    let temp = tempfile::tempdir().unwrap();
    let keys = Keys::generate();
    let payload = temp.path().join("payload");
    fs::create_dir_all(&payload).unwrap();
    fs::write(payload.join("empty.txt"), b"").unwrap();
    fs::write(payload.join("hello.bin"), b"payload-data").unwrap();

    let repo = Repository::local(temp.path().join("repo")).unwrap();
    let spec = PackageSpec {
        name: "emptytest".into(),
        version: "1.0.0".parse().unwrap(),
        target: target().into(),
        description: "Tests empty and regular payload files".into(),
        commands: BTreeMap::from([("hello".into(), "hello.bin".into())]),
        dependencies: vec![],
        source: None,
        app: None,
        desktop: None,
    };
    let release = repo.publish(&keys, spec, &payload).await.unwrap();
    let installation = Installation::new(temp.path().join("home")).unwrap();
    installation.install(&repo, &release).await.unwrap();
    let installed = installation.path("emptytest").unwrap();
    assert_eq!(fs::read(installed.join("empty.txt")).unwrap(), b"");
    assert_eq!(
        fs::read(installed.join("hello.bin")).unwrap(),
        b"payload-data"
    );

    // Deleting the empty file's content block from the repo must fail a fresh install.
    let manifest: Manifest = repo.json(&release.data.manifest).await.unwrap();
    let empty_cid = hashtree_core::Cid::parse(
        &manifest
            .files
            .iter()
            .find(|f| f.path == "empty.txt")
            .unwrap()
            .cid,
    )
    .unwrap();
    let blob_path = temp
        .path()
        .join("repo/blobs")
        .join(haps::store::block_path(&empty_cid.hash));
    fs::remove_file(&blob_path).unwrap();

    let fresh_repo = Repository::open(
        temp.path().join("repo").to_str().unwrap(),
        &temp.path().join("cache2"),
    )
    .unwrap();
    let fresh_install = Installation::new(temp.path().join("home2")).unwrap();
    assert!(fresh_install.install(&fresh_repo, &release).await.is_err());
}
