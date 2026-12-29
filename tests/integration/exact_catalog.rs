use haps::{
    model::{PackageSpec, Release, ReleaseData, sign, sign_release, target},
    repository::{Catalog, CatalogRoot, Repository},
    store::block_path,
};
use hashtree_core::Cid;
use hashtree_index::{BTree, BTreeOptions};
use nostr::Keys;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use crate::support::audit;

struct Fixture {
    temp: tempfile::TempDir,
    repo: Repository,
    keys: Keys,
    release: Release,
    cid: String,
    catalog: Catalog,
}

impl Fixture {
    async fn new(name: &str) -> anyhow::Result<Self> {
        let temp = tempfile::tempdir()?;
        let repo = Repository::local(temp.path().join("repo"))?;
        let keys = Keys::generate();
        let data = ReleaseData {
            schema: "haps.release.v1".into(),
            package: PackageSpec {
                name: name.into(),
                version: "2026.10.2401".parse()?,
                target: target().into(),
                description: "Exact catalog fixture".into(),
                commands: BTreeMap::new(),
                dependencies: vec![],
                source: None,
                app: None,
                desktop: None,
            },
            manifest: unavailable_cid(999),
        };
        let release = Release::verify(sign_release(&keys, &data)?)?;
        let cid = repo.put_json(&release.event).await?;
        // More than the ordinary search limit, with unavailable records before
        // the requested version. Their index metadata is still authenticated.
        let mut catalog = Catalog::default();
        let mut entries = Vec::new();
        for i in 0..150 {
            let missing = unavailable_cid(i);
            entries.push((
                format!("{name}:{}/{}@1.0.{i}#{}", release.author(), name, target()),
                missing.clone(),
            ));
            catalog.releases.push(missing);
        }
        catalog.releases.push(cid.clone());
        for keyword in name.split('-') {
            entries.push((format!("{keyword}:{}", release.coordinate()), cid.clone()));
        }
        catalog.search = BTree::new(repo.store.clone(), BTreeOptions::default())
            .build(entries)
            .await?
            .map(|root| root.to_string());
        let fixture = Self {
            temp,
            repo,
            keys,
            release,
            cid,
            catalog,
        };
        fixture.write_catalog(&fixture.catalog).await?;
        Ok(fixture)
    }

    async fn write_catalog(&self, catalog: &Catalog) -> anyhow::Result<()> {
        self.write_catalog_at(catalog, 1).await
    }

    async fn write_catalog_at(&self, catalog: &Catalog, sequence: u64) -> anyhow::Result<()> {
        let head = CatalogRoot {
            schema: "haps.catalog.v1".into(),
            sequence,
            root: self.repo.put_json(catalog).await?,
        };
        fs::write(
            self.repo.path().unwrap().join("catalog.json"),
            serde_json::to_vec(&sign(&self.keys, "haps/catalog/v1", &head)?)?,
        )?;
        Ok(())
    }

    async fn exact(&self) -> anyhow::Result<Option<Release>> {
        let snapshot = self.repo.catalog(&self.release.author()).await?;
        self.repo
            .exact_release(
                &snapshot,
                &self.release.identity(),
                &self.release.data.package.version,
                target(),
            )
            .await
    }

    async fn point_to(&mut self, event: &nostr::Event) -> anyhow::Result<()> {
        let cid = self.repo.put_json(event).await?;
        self.catalog.releases.push(cid.clone());
        self.catalog.search = BTree::new(self.repo.store.clone(), BTreeOptions::default())
            .build([(format!("iris:{}", self.release.coordinate()), cid)])
            .await?
            .map(|root| root.to_string());
        self.write_catalog(&self.catalog).await
    }
}

fn unavailable_cid(i: usize) -> String {
    let hash = hex::encode(Sha256::digest(format!("unavailable fixture {i}")));
    format!("{hash}:{hash}")
}

#[tokio::test]
async fn selected_record_must_be_present_authentic_and_match_the_index() -> anyhow::Result<()> {
    let mut fixture = Fixture::new("iris").await?;
    assert_eq!(
        fixture.exact().await?.unwrap().event.id,
        fixture.release.event.id
    );

    let path = fixture
        .repo
        .path()
        .unwrap()
        .join("blobs")
        .join(block_path(&Cid::parse(&fixture.cid)?.hash));
    let original = fs::read(&path)?;
    fs::remove_file(&path)?;
    assert!(
        format!("{:#}", fixture.exact().await.unwrap_err())
            .contains("selected release metadata unavailable")
    );
    fs::write(&path, b"corrupt")?;
    assert!(format!("{:#}", fixture.exact().await.unwrap_err()).contains("content hash mismatch"));
    fs::write(path, original)?;

    let mut forged = serde_json::to_value(&fixture.release.event)?;
    forged["content"] = "{}".into();
    fixture.point_to(&serde_json::from_value(forged)?).await?;
    assert!(
        format!("{:#}", fixture.exact().await.unwrap_err())
            .contains("invalid Nostr event signature or ID")
    );

    let wrong_author = sign_release(&Keys::generate(), &fixture.release.data)?;
    fixture.point_to(&wrong_author).await?;
    assert!(
        fixture
            .exact()
            .await
            .unwrap_err()
            .to_string()
            .contains("search identity mismatch")
    );
    for mismatch in ["version", "target", "name"] {
        let mut data = fixture.release.data.clone();
        match mismatch {
            "version" => data.package.version = "2026.10.2402".parse()?,
            "target" => data.package.target = "other-platform".into(),
            _ => data.package.name = "other".into(),
        }
        fixture
            .point_to(&sign_release(&fixture.keys, &data)?)
            .await?;
        assert!(
            fixture
                .exact()
                .await
                .unwrap_err()
                .to_string()
                .contains("search identity mismatch")
        );
    }
    Ok(())
}

#[tokio::test]
async fn exact_index_preserves_catalog_membership_and_conflict_checks() -> anyhow::Result<()> {
    let mut fixture = Fixture::new("iris-chat").await?;
    let original = fixture.catalog.clone();
    fixture.catalog.releases.retain(|cid| cid != &fixture.cid);
    fixture.write_catalog(&fixture.catalog).await?;
    assert!(
        fixture
            .exact()
            .await
            .unwrap_err()
            .to_string()
            .contains("outside its catalog")
    );
    fixture.catalog = original.clone();
    fixture.catalog.releases.push(fixture.cid.clone());
    fixture.write_catalog(&fixture.catalog).await?;
    assert!(
        fixture
            .exact()
            .await
            .unwrap_err()
            .to_string()
            .contains("duplicate release")
    );
    fixture.catalog = original;
    let tree = BTree::new(fixture.repo.store.clone(), BTreeOptions::default());
    fixture.catalog.search = Some(
        tree.insert(
            Some(&Cid::parse(fixture.catalog.search.as_ref().unwrap())?),
            &format!("chat:{}", fixture.release.coordinate()),
            &fixture.catalog.releases[0],
        )
        .await?
        .to_string(),
    );
    fixture.write_catalog(&fixture.catalog).await?;
    assert!(
        fixture
            .exact()
            .await
            .unwrap_err()
            .to_string()
            .contains("conflicting release coordinates")
    );
    Ok(())
}

#[tokio::test]
async fn legacy_catalog_without_index_keeps_bounded_scan_compatibility() -> anyhow::Result<()> {
    let mut fixture = Fixture::new("iris").await?;
    fixture.catalog.search = None;
    fixture.catalog.releases = vec![fixture.cid.clone()];
    fixture.write_catalog(&fixture.catalog).await?;
    assert_eq!(
        fixture.exact().await?.unwrap().event.id,
        fixture.release.event.id
    );
    Ok(())
}

struct Server {
    url: String,
    stop: Arc<AtomicBool>,
    requests: Arc<Mutex<Vec<String>>>,
    worker: Option<std::thread::JoinHandle<()>>,
}
impl Server {
    fn new(root: PathBuf, stall_missing: bool) -> Self {
        Self::with_delay(root, stall_missing, Duration::ZERO)
    }

    fn with_delay(root: PathBuf, stall_missing: bool, delay: Duration) -> Self {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://{}", server.server_addr());
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let received = requests.clone();
        let worker = std::thread::spawn(move || {
            let mut stalled = Vec::new();
            while !stopped.load(Ordering::Relaxed) {
                if let Some(request) = server.recv_timeout(Duration::from_millis(10)).unwrap() {
                    let path = request.url().trim_start_matches('/');
                    received.lock().unwrap().push(path.to_string());
                    std::thread::sleep(delay);
                    if let Ok(path) = haps::model::safe_path(path)
                        && let Ok(file) = fs::File::open(root.join(path))
                    {
                        let _ = request.respond(tiny_http::Response::from_file(file));
                    } else if stall_missing {
                        stalled.push(request);
                    } else {
                        let _ = request.respond(tiny_http::Response::empty(404));
                    }
                }
            }
        });
        Self {
            url,
            stop,
            requests,
            worker: Some(worker),
        }
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.worker.take().unwrap().join().unwrap();
    }
}

struct ChildGuard(Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn info(fixture: &Fixture, location: &str, label: &str) -> anyhow::Result<(bool, String)> {
    let home = fixture.temp.path().join(label);
    configure(fixture, &home, &fixture.keys, Some(location))?;
    command(
        fixture,
        &home,
        &[
            "info",
            &fixture.release.identity(),
            "--version",
            "2026.10.2401",
            "--json",
        ],
    )
}

fn configure(
    fixture: &Fixture,
    home: &Path,
    reader: &Keys,
    location: Option<&str>,
) -> anyhow::Result<()> {
    fs::create_dir_all(home)?;
    let sources = location.map(|location| serde_json::json!({
        "fixture": {"location": location, "author": fixture.release.author(), "sequence": 0, "event_id": ""}
    })).unwrap_or_else(|| serde_json::json!({}));
    fs::write(
        home.join("config.json"),
        serde_json::to_vec(&serde_json::json!({
            "identity": reader.public_key().to_hex(),
            "sources": sources,
            "indexes": {}, "starting_point": null, "discovery_defaults_version": 2
        }))?,
    )?;
    Ok(())
}

fn command(fixture: &Fixture, home: &Path, args: &[&str]) -> anyhow::Result<(bool, String)> {
    let mut child = ChildGuard(
        Command::new(env!("CARGO_BIN_EXE_haps"))
            .args(["--no-defaults", "--home"])
            .arg(home)
            .args(args)
            .env_remove("NOSTR_RELAYS")
            .env("HTREE_CONFIG_DIR", fixture.temp.path().join("htree"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.0.try_wait()? {
            break status;
        }
        anyhow::ensure!(
            started.elapsed() < Duration::from_secs(13),
            "exact lookup exceeded its deadline"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    let mut output = String::new();
    std::io::Read::read_to_string(&mut child.0.stdout.take().unwrap(), &mut output)?;
    Ok((status.success(), output))
}

#[tokio::test]
async fn exact_cli_ignores_unavailable_unrelated_releases_but_fails_on_selected_one()
-> anyhow::Result<()> {
    let fixture = Fixture::new("iris").await?;
    let requested = format!(
        "blobs/{}",
        block_path(&Cid::parse(&fixture.cid)?.hash)
            .to_string_lossy()
            .replace('\\', "/")
    );
    let unrelated = format!(
        "blobs/{}",
        block_path(&Cid::parse(&fixture.catalog.releases[0])?.hash)
            .to_string_lossy()
            .replace('\\', "/")
    );
    for stall in [false, true] {
        let server = Server::new(fixture.repo.path().unwrap().into(), stall);
        let (success, output) = info(&fixture, &server.url, &format!("reader-{stall}"))?;
        assert!(
            success,
            "exact CLI must ignore unrelated unavailable records: {output}"
        );
        assert!(output.contains(&fixture.release.event.id.to_hex()));
        let requests = server.requests.lock().unwrap();
        assert!(requests.contains(&requested));
        assert!(!requests.contains(&unrelated));
        assert!(
            requests.len() < 16,
            "lookup fetched unrelated index/release records"
        );
    }
    fs::remove_file(fixture.repo.path().unwrap().join(&requested))?;
    let server = Server::new(fixture.repo.path().unwrap().into(), true);
    let started = Instant::now();
    let (success, output) = info(&fixture, &server.url, "missing-selected")?;
    assert!(!success);
    assert!(output.contains("unavailable or incomplete"), "{output}");
    assert!(started.elapsed() < Duration::from_secs(12));
    assert!(server.requests.lock().unwrap().contains(&requested));
    Ok(())
}

#[tokio::test]
async fn selected_package_allows_cold_metadata_round_trips_without_extending_browse()
-> anyhow::Result<()> {
    let fixture = Fixture::new("iris-chat").await?;
    let server = Server::with_delay(
        fixture.repo.path().unwrap().into(),
        true,
        Duration::from_millis(650),
    );
    for exact in [true, false] {
        let home = fixture.temp.path().join(format!("cold-selected-{exact}"));
        configure(&fixture, &home, &fixture.keys, Some(&server.url))?;
        server.requests.lock().unwrap().clear();
        let identity = fixture.release.identity();
        let mut args = vec!["info", &identity, "--json"];
        if exact {
            args.extend(["--version", "2026.10.2401"]);
        }
        let started = Instant::now();
        let (success, output) = command(&fixture, &home, &args)?;
        let elapsed = started.elapsed();
        assert!(success, "cold selected lookup failed ({exact}): {output}");
        assert!(output.contains(&fixture.release.event.id.to_hex()));
        assert!(elapsed > Duration::from_secs(3));
        assert!(elapsed < Duration::from_secs(10), "must return when ready");
        let requests = server.requests.lock().unwrap();
        assert!((6..16).contains(&requests.len()), "{requests:?}");
    }

    for operation in ["search", "info"] {
        let home = fixture.temp.path().join(format!("cold-browse-{operation}"));
        configure(&fixture, &home, &fixture.keys, Some(&server.url))?;
        let before: serde_json::Value =
            serde_json::from_slice(&fs::read(home.join("config.json"))?)?;
        let started = Instant::now();
        let (success, output) = command(&fixture, &home, &[operation, "iris-chat", "--json"])?;
        if operation == "search" {
            assert!(success, "{output}");
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&output)?,
                serde_json::json!([])
            );
        } else {
            assert!(
                !success && output.contains("unavailable or incomplete"),
                "{output}"
            );
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "browsing must keep its short deadline"
        );
        let after: serde_json::Value =
            serde_json::from_slice(&fs::read(home.join("config.json"))?)?;
        assert_eq!(after["sources"], before["sources"]);
    }
    Ok(())
}

#[tokio::test]
async fn exact_direct_head_skips_other_versions_and_targets() -> anyhow::Result<()> {
    use haps::{
        discovery::Discovery,
        package_head::{PackageHead, ReleasePointer},
    };
    use nostr::{EventBuilder, Tag};
    let fixture = Fixture::new("iris").await?;
    let server = Server::new(fixture.repo.path().unwrap().into(), true);
    let pointer = ReleasePointer {
        id: fixture.release.event.id.to_hex(),
        cid: fixture.cid.clone(),
        version: fixture.release.data.package.version.clone(),
        target: target().into(),
    };
    let mut other_version = pointer.clone();
    other_version.version = "1.0.0".parse()?;
    other_version.cid = unavailable_cid(200);
    let mut other_target = pointer.clone();
    other_target.target = "other-platform".into();
    other_target.cid = unavailable_cid(201);
    let head = PackageHead {
        schema: "haps.package-head.v1".into(),
        description: "Exact pointer fixture".into(),
        payload: server.url.clone(),
        card: unavailable_cid(202),
        releases: vec![other_version, other_target, pointer],
    };
    let event = EventBuilder::new(
        haps::discovery::SOFTWARE_KIND,
        serde_json::to_string(&head)?,
    )
    .tags([
        Tag::identifier("iris"),
        Tag::parse(["name", "iris"])?,
        Tag::parse(["haps_head", "1"])?,
    ])
    .sign_with_keys(&fixture.keys)?;
    let discovery = Discovery::open(&fixture.temp.path().join("direct"))?;
    discovery.ingest([event]).await?;
    drop(discovery);
    let (success, output) = info(&fixture, &server.url, "direct")?;
    assert!(
        success,
        "exact direct head must skip unrelated pointers: {output}"
    );
    assert!(output.contains(&fixture.release.event.id.to_hex()));
    assert_eq!(server.requests.lock().unwrap().len(), 1);
    Ok(())
}

#[tokio::test]
async fn missing_local_index_value_is_unavailable_and_does_not_advance_checkpoint()
-> anyhow::Result<()> {
    let mut fixture = Fixture::new("iris").await?;
    let root = BTree::new(fixture.repo.store.clone(), BTreeOptions::default())
        .build([(
            format!("iris:{}", fixture.release.coordinate()),
            fixture.cid.clone(),
        )])
        .await?
        .unwrap();
    fixture.catalog.search = Some(root.to_string());
    fixture.write_catalog(&fixture.catalog).await?;
    let snapshot = fixture.repo.catalog(&fixture.release.author()).await?;
    // A truly absent key in an intact authenticated leaf remains distinguishable.
    assert!(
        fixture
            .repo
            .exact_release(
                &snapshot,
                &fixture.release.identity(),
                &"1.2.3".parse()?,
                target()
            )
            .await?
            .is_none()
    );
    let entries = fixture.repo.store.tree().list_directory(&root).await?;
    assert_eq!(entries.len(), 1);
    fs::remove_file(
        fixture
            .repo
            .path()
            .unwrap()
            .join("blobs")
            .join(block_path(&entries[0].hash)),
    )?;
    let result = fixture.exact().await;
    assert!(
        result.is_err(),
        "missing referenced index value must be unavailable, not an absent key"
    );
    assert!(
        format!("{:#}", result.unwrap_err()).contains("referenced catalog index block unavailable")
    );
    let (success, output) = info(
        &fixture,
        fixture.repo.path().unwrap().to_str().unwrap(),
        "missing-index-value",
    )?;
    assert!(!success);
    assert!(output.contains("unavailable or incomplete"), "{output}");
    let config: serde_json::Value = serde_json::from_slice(&fs::read(
        fixture.temp.path().join("missing-index-value/config.json"),
    )?)?;
    assert_eq!(config["sources"]["fixture"]["sequence"], 0);
    assert_eq!(config["sources"]["fixture"]["event_id"], "");
    Ok(())
}

async fn payload_release(fixture: &Fixture, version: &str) -> anyhow::Result<Release> {
    let payload = fixture.temp.path().join(format!("payload-{version}"));
    fs::create_dir(&payload)?;
    fs::write(payload.join("data"), version)?;
    let mut data = fixture.release.data.clone();
    data.package.version = version.parse()?;
    data.manifest = fixture.repo.pack_payload(&data.package, &payload).await?;
    Release::verify(sign_release(&fixture.keys, &data)?)
}

async fn latest_catalog(
    fixture: &Fixture,
    releases: &[Release],
    sequence: u64,
) -> anyhow::Result<Catalog> {
    let mut catalog = Catalog::default();
    let mut entries = Vec::new();
    // These historical release and index-value blobs need not be available.
    // Version selection needs their authenticated keys, not their contents.
    for i in 0..150 {
        let cid = unavailable_cid(i);
        entries.push((
            format!("iris:{}@1.0.{i}#{}", fixture.release.identity(), target()),
            cid.clone(),
        ));
        catalog.releases.push(cid);
    }
    for (version, platform, i) in [
        ("9999.0.0-rc.1", target(), 200),
        ("9999.0.0", "other-platform", 201),
    ] {
        let cid = unavailable_cid(i);
        entries.push((
            format!("iris:{}@{version}#{platform}", fixture.release.identity()),
            cid.clone(),
        ));
        catalog.releases.push(cid);
    }
    // A shared keyword must not broaden the requested package/publisher scope.
    for (identity, i) in [
        (format!("{}-extra", fixture.release.identity()), 202),
        (
            format!("{}/iris", Keys::generate().public_key().to_hex()),
            203,
        ),
    ] {
        let cid = unavailable_cid(i);
        entries.push((
            format!("iris:{identity}@9999.0.0#{}", target()),
            cid.clone(),
        ));
        catalog.releases.push(cid);
    }
    for release in releases {
        let cid = fixture.repo.put_json(&release.event).await?;
        entries.push((format!("iris:{}", release.coordinate()), cid.clone()));
        catalog.releases.push(cid);
    }
    let root = BTree::new(fixture.repo.store.clone(), BTreeOptions::default())
        .build(entries)
        .await?
        .unwrap();
    catalog.search = Some(root.to_string());
    fixture.write_catalog_at(&catalog, sequence).await?;
    // Remove one historical index value too, to catch broad value scans.
    let cid = fixture
        .repo
        .store
        .tree()
        .put(unavailable_cid(0).as_bytes())
        .await?
        .0;
    fs::remove_file(
        fixture
            .repo
            .path()
            .unwrap()
            .join("blobs")
            .join(block_path(&cid.hash)),
    )?;
    Ok(catalog)
}

async fn direct_head(
    fixture: &Fixture,
    home: &Path,
    location: &str,
    releases: &[Release],
    sequence: u64,
) -> anyhow::Result<()> {
    use haps::{
        discovery::Discovery,
        package_head::{PackageHead, ReleasePointer},
    };
    use nostr::{EventBuilder, Tag, Timestamp};
    let mut pointers = vec![];
    for (version, platform, i) in [
        ("1.0.0", target(), 300),
        ("9999.0.0-rc.1", target(), 301),
        ("9999.0.0", "other-platform", 302),
    ] {
        pointers.push(ReleasePointer {
            id: hex::encode(Sha256::digest(format!("pointer {i}"))),
            cid: unavailable_cid(i),
            version: version.parse()?,
            target: platform.into(),
        });
    }
    for release in releases {
        pointers.push(ReleasePointer {
            id: release.event.id.to_hex(),
            cid: fixture.repo.put_json(&release.event).await?,
            version: release.data.package.version.clone(),
            target: target().into(),
        });
    }
    let head = PackageHead {
        schema: "haps.package-head.v1".into(),
        description: "Latest fixture".into(),
        payload: location.into(),
        card: unavailable_cid(303),
        releases: pointers,
    };
    let event = EventBuilder::new(
        haps::discovery::SOFTWARE_KIND,
        serde_json::to_string(&head)?,
    )
    .tags([
        Tag::identifier("iris"),
        Tag::parse(["name", "iris"])?,
        Tag::parse(["haps_head", "1"])?,
    ])
    .custom_created_at(Timestamp::from(1_700_000_000 + sequence))
    .sign_with_keys(&fixture.keys)?;
    let discovery = Discovery::open(home)?;
    discovery.ingest([event]).await?;
    Ok(())
}

fn assert_current(home: &Path, identity: &str, release: &Release) -> anyhow::Result<()> {
    let install = haps::install::Installation::new(home.into())?;
    let receipt = install.receipt(identity)?;
    assert_eq!(receipt.current.id, release.event.id);
    assert_eq!(receipt.minimum_attestations, 1);
    assert_eq!(
        fs::read_to_string(install.path(identity)?.join("data"))?,
        release.data.package.version.to_string()
    );
    Ok(())
}

async fn unversioned_flow(direct: bool) -> anyhow::Result<()> {
    let fixture = Fixture::new("iris").await?;
    let reader = Keys::generate();
    let home = fixture.temp.path().join("retained-home");
    let server = Server::new(fixture.repo.path().unwrap().into(), true);
    let identity = fixture.release.identity();
    let old = payload_release(&fixture, "1.9.0").await?;
    let new = payload_release(&fixture, "1.10.0").await?;
    latest_catalog(&fixture, std::slice::from_ref(&old), 1).await?;
    configure(
        &fixture,
        &home,
        &reader,
        (!direct).then_some(server.url.as_str()),
    )?;
    if direct {
        direct_head(&fixture, &home, &server.url, std::slice::from_ref(&old), 1).await?;
    }
    let (ok, output) = command(&fixture, &home, &["info", &identity, "--json"])?;
    assert!(
        ok && output.contains(&old.event.id.to_hex()),
        "unversioned info must select only the requested package: {output}"
    );
    assert!(
        server.requests.lock().unwrap().len() < 20,
        "latest lookup read historical index values/releases"
    );
    audit::record(&home, &reader, old.event.id)?;
    let (ok, output) = command(
        &fixture,
        &home,
        &[
            "install",
            &identity,
            "--require-attestations",
            "1",
            "--json",
        ],
    )?;
    assert!(ok, "unversioned install failed: {output}");
    assert_current(&home, &identity, &old)?;

    latest_catalog(&fixture, &[old.clone(), new.clone()], 2).await?;
    if direct {
        direct_head(&fixture, &home, &server.url, &[old.clone(), new.clone()], 2).await?;
    }
    let (ok, output) = command(&fixture, &home, &["info", &identity, "--json"])?;
    assert!(
        ok && output.contains(&new.event.id.to_hex()),
        "latest stable SemVer/target selection failed: {output}"
    );
    let (ok, output) = command(&fixture, &home, &["update", &identity, "--json"])?;
    assert!(
        !ok && output.contains("requires 1 audit"),
        "update must require the new release's audit: {output}"
    );
    assert_current(&home, &identity, &old)?;
    // Losing the local feedback cache must not silently relax the saved policy.
    let social = home.join("social.json");
    let records = fs::read(&social)?;
    fs::write(&social, "[]")?;
    let (ok, output) = command(&fixture, &home, &["update", &identity, "--json"])?;
    assert!(!ok && output.contains("requires 1 audit"), "{output}");
    assert_current(&home, &identity, &old)?;
    fs::write(&social, records)?;
    audit::record(&home, &reader, new.event.id)?;
    let (ok, output) = command(&fixture, &home, &["update", &identity, "--json"])?;
    assert!(
        ok,
        "retained unversioned update must select the new audited release: {output}"
    );
    assert_current(&home, &identity, &new)?;
    let receipt = haps::install::Installation::new(home.clone())?.receipt(&identity)?;
    assert_eq!(receipt.previous.unwrap().id, old.event.id);
    if !direct {
        let config: serde_json::Value =
            serde_json::from_slice(&fs::read(home.join("config.json"))?)?;
        assert_eq!(config["sources"]["fixture"]["sequence"], 2);
    }

    // A new home must also install the latest release without first caching an
    // exact-version lookup, which is how the production defect escaped.
    let fresh = fixture.temp.path().join("fresh-home");
    configure(
        &fixture,
        &fresh,
        &reader,
        (!direct).then_some(server.url.as_str()),
    )?;
    if direct {
        direct_head(&fixture, &fresh, &server.url, &[old, new.clone()], 2).await?;
    }
    audit::record(&fresh, &reader, new.event.id)?;
    let (ok, output) = command(&fixture, &fresh, &["install", &identity, "--json"])?;
    assert!(ok, "fresh unversioned install failed: {output}");
    assert_current(&fresh, &identity, &new)?;
    Ok(())
}

#[tokio::test]
async fn unversioned_catalog_info_install_and_retained_update() -> anyhow::Result<()> {
    unversioned_flow(false).await
}

#[tokio::test]
async fn unversioned_direct_head_info_install_and_retained_update() -> anyhow::Result<()> {
    unversioned_flow(true).await
}

#[tokio::test]
async fn direct_head_finds_historical_versions_outside_its_window() -> anyhow::Result<()> {
    let fixture = Fixture::new("iris").await?;
    let home = fixture.temp.path().join("historical-reader");
    let server = Server::new(fixture.repo.path().unwrap().into(), true);
    configure(&fixture, &home, &fixture.keys, None)?;
    direct_head(&fixture, &home, &server.url, &[], 1).await?;
    for name in [fixture.release.identity(), "iris".into()] {
        let (ok, output) = command(
            &fixture,
            &home,
            &["info", &name, "--version", "2026.10.2401", "--json"],
        )?;
        assert!(
            ok && output.contains(&fixture.release.event.id.to_hex()),
            "{output}"
        );
    }
    assert!(
        server.requests.lock().unwrap().len() < 16,
        "historical lookup must use the authenticated exact index"
    );
    let snapshot = fixture.repo.catalog(&fixture.release.author()).await?;
    fs::write(
        fixture.repo.path().unwrap().join("catalog.json"),
        serde_json::to_vec(&sign(&Keys::generate(), "haps/catalog/v1", &snapshot.head)?)?,
    )?;
    let (ok, _) = command(
        &fixture,
        &home,
        &[
            "info",
            &fixture.release.identity(),
            "--version",
            "2026.10.2401",
            "--json",
        ],
    )?;
    assert!(
        !ok,
        "historical lookup must retain the package's publisher pin"
    );
    Ok(())
}

#[tokio::test]
async fn latest_missing_release_or_index_branch_cannot_downgrade_or_advance_checkpoint()
-> anyhow::Result<()> {
    let fixture = Fixture::new("iris").await?;
    let old = payload_release(&fixture, "1.9.0").await?;
    let new = payload_release(&fixture, "1.10.0").await?;
    let home = fixture.temp.path().join("latest-errors");
    let location = fixture.repo.path().unwrap().to_str().unwrap();
    configure(&fixture, &home, &fixture.keys, Some(location))?;
    latest_catalog(&fixture, std::slice::from_ref(&old), 1).await?;
    assert!(command(&fixture, &home, &["info", &old.identity(), "--json"])?.0);
    let before = fs::read(home.join("config.json"))?;
    let catalog = latest_catalog(&fixture, &[old, new.clone()], 2).await?;
    let cid = Cid::parse(&fixture.repo.put_json(&new.event).await?)?;
    fs::remove_file(
        fixture
            .repo
            .path()
            .unwrap()
            .join("blobs")
            .join(block_path(&cid.hash)),
    )?;
    let (ok, output) = command(&fixture, &home, &["info", &new.identity(), "--json"])?;
    assert!(
        !ok && output.contains("unavailable or incomplete"),
        "must not downgrade to available old release: {output}"
    );
    assert_eq!(fs::read(home.join("config.json"))?, before);
    fixture.repo.put_json(&new.event).await?;
    let root = Cid::parse(catalog.search.as_ref().unwrap())?;
    let entries = fixture
        .repo
        .store
        .tree()
        .list_directory_required(&root)
        .await?;
    assert!(
        entries
            .iter()
            .all(|entry| entry.link_type == hashtree_core::LinkType::Dir)
    );
    // The package's lower-version branch is part of the prefix traversal even
    // though only the latest release's value will ultimately be fetched.
    let child = entries
        .iter()
        .min_by_key(|entry| hashtree_index::unescape_key(&entry.name))
        .unwrap();
    fs::remove_file(
        fixture
            .repo
            .path()
            .unwrap()
            .join("blobs")
            .join(block_path(&child.hash)),
    )?;
    let (ok, output) = command(&fixture, &home, &["info", &new.identity(), "--json"])?;
    assert!(
        !ok && output.contains("unavailable or incomplete"),
        "partial index must not select a latest release: {output}"
    );
    assert_eq!(fs::read(home.join("config.json"))?, before);
    Ok(())
}

#[tokio::test]
async fn latest_index_key_contradiction_is_not_absence() -> anyhow::Result<()> {
    use hashtree_core::{DirEntry, LinkType};
    let mut fixture = Fixture::new("iris").await?;
    let root = BTree::new(fixture.repo.store.clone(), BTreeOptions::default())
        .build([(
            format!("iris:{}", fixture.release.coordinate()),
            fixture.cid.clone(),
        )])
        .await?
        .unwrap();
    let entries = fixture
        .repo
        .store
        .tree()
        .list_directory_required(&root)
        .await?;
    let entry = &entries[0];
    let renamed = entry.name.replace("%2F", "%2f");
    assert_ne!(renamed, entry.name);
    let root = fixture
        .repo
        .store
        .tree()
        .put_directory(vec![
            DirEntry::from_cid(
                renamed,
                &Cid {
                    hash: entry.hash,
                    key: entry.key,
                },
            )
            .with_size(entry.size)
            .with_link_type(LinkType::Blob),
        ])
        .await?;
    fixture.catalog.search = Some(root.to_string());
    fixture.write_catalog(&fixture.catalog).await?;
    let snapshot = fixture.repo.catalog(&fixture.release.author()).await?;
    let result = fixture
        .repo
        .latest_release(&snapshot, &fixture.release.identity(), target(), |_| {})
        .await;
    assert!(
        result.is_err(),
        "selected key contradiction must not become absence"
    );
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("selected release missing")
    );
    let home = fixture.temp.path().join("contradictory-index");
    configure(
        &fixture,
        &home,
        &fixture.keys,
        fixture.repo.path().unwrap().to_str(),
    )?;
    let before: serde_json::Value = serde_json::from_slice(&fs::read(home.join("config.json"))?)?;
    let (ok, output) = command(
        &fixture,
        &home,
        &["info", &fixture.release.identity(), "--json"],
    )?;
    assert!(
        !ok && output.contains("unavailable or incomplete"),
        "{output}"
    );
    let after: serde_json::Value = serde_json::from_slice(&fs::read(home.join("config.json"))?)?;
    assert_eq!(after["sources"], before["sources"]);
    Ok(())
}

#[tokio::test]
async fn latest_mixed_sources_cannot_hide_known_newest_fetch_failure() -> anyhow::Result<()> {
    let fixture = Fixture::new("iris").await?;
    let old = payload_release(&fixture, "1.9.0").await?;
    let new = payload_release(&fixture, "1.10.0").await?;
    latest_catalog(&fixture, &[old.clone(), new.clone()], 2).await?;
    let newest_cid = fixture.repo.put_json(&new.event).await?;
    let old_repo = Repository::local(fixture.temp.path().join("old-catalog"))?;
    let cid = old_repo.put_json(&old.event).await?;
    let index = BTree::new(old_repo.store.clone(), BTreeOptions::default())
        .build([(format!("iris:{}", old.coordinate()), cid.clone())])
        .await?
        .unwrap();
    let root = old_repo
        .put_json(&Catalog {
            releases: vec![cid],
            search: Some(index.to_string()),
            packages: BTreeMap::new(),
        })
        .await?;
    fs::write(
        old_repo.path().unwrap().join("catalog.json"),
        serde_json::to_vec(&sign(
            &fixture.keys,
            "haps/catalog/v1",
            &CatalogRoot {
                schema: "haps.catalog.v1".into(),
                sequence: 1,
                root,
            },
        )?)?,
    )?;

    for direct in [false, true] {
        for stalled in [false, true] {
            let server = Server::new(fixture.repo.path().unwrap().into(), stalled);
            let home = fixture
                .temp
                .path()
                .join(format!("mixed-{direct}-{stalled}"));
            configure(
                &fixture,
                &home,
                &fixture.keys,
                old_repo.path().unwrap().to_str(),
            )?;
            if direct {
                direct_head(&fixture, &home, &server.url, std::slice::from_ref(&new), 3).await?;
            } else {
                let path = home.join("config.json");
                let mut config: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
                config["sources"]["newest"] = serde_json::json!({
                    "location": server.url, "author": fixture.release.author(), "sequence": 0, "event_id": ""
                });
                fs::write(path, serde_json::to_vec(&config)?)?;
            }
            // direct_head creates its release record while signing the pointer.
            let path = fixture
                .repo
                .path()
                .unwrap()
                .join("blobs")
                .join(block_path(&Cid::parse(&newest_cid)?.hash));
            if path.exists() {
                fs::remove_file(path)?;
            }
            let before: serde_json::Value =
                serde_json::from_slice(&fs::read(home.join("config.json"))?)?;
            let (ok, output) = command(&fixture, &home, &["info", &new.identity(), "--json"])?;
            assert!(
                !ok,
                "known newer release must block older mixed-source result: {output}"
            );
            assert!(
                output.contains("newest observed release 1.10.0")
                    && output.contains("unavailable or incomplete"),
                "{output}"
            );
            let after: serde_json::Value =
                serde_json::from_slice(&fs::read(home.join("config.json"))?)?;
            assert_eq!(after["sources"], before["sources"]);
        }
    }
    Ok(())
}

#[tokio::test]
async fn bare_info_reads_only_the_latest_native_release_for_each_publisher() -> anyhow::Result<()> {
    let first = Fixture::new("iris").await?;
    let second = Fixture::new("iris").await?;
    let old = payload_release(&first, "1.1.0").await?;
    let latest = payload_release(&first, "1.2.0").await?;
    let other = payload_release(&second, "9.0.0").await?;
    let server = Server::new(first.repo.path().unwrap().into(), false);
    let home = first.temp.path().join("bare");
    configure(&first, &home, &first.keys, None)?;
    direct_head(
        &first,
        &home,
        &server.url,
        &[old.clone(), latest.clone()],
        1,
    )
    .await?;
    let (ok, output) = command(&first, &home, &["info", "iris", "--json"])?;
    assert!(ok && output.contains(&latest.event.id.to_hex()), "{output}");
    // All historical, prerelease and other-platform pointers precede this one.
    // The old whole-head scan failed as soon as the first missing record was read.
    let requests = server.requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 1, "{requests:?}");

    // Pinning an older release without a version must still reach the audit gate.
    let (ok, output) = command(
        &first,
        &home,
        &[
            "install",
            &old.identity(),
            "--release",
            &old.event.id.to_hex(),
            "--json",
        ],
    )?;
    assert!(!ok && output.contains("requires 1 audit"), "{output}");

    let other_server = Server::new(second.repo.path().unwrap().into(), false);
    direct_head(
        &second,
        &home,
        &other_server.url,
        std::slice::from_ref(&other),
        1,
    )
    .await?;
    let (ok, output) = command(&first, &home, &["info", "iris", "--json"])?;
    assert!(ok && output.contains(&latest.event.id.to_hex()), "{output}");
    let follows = nostr::EventBuilder::new(nostr::Kind::ContactList, "")
        .tag(nostr::Tag::public_key(second.keys.public_key()))
        .sign_with_keys(&first.keys)?;
    fs::write(home.join("social.json"), serde_json::to_vec(&[follows])?)?;
    let (ok, output) = command(&first, &home, &["info", "iris", "--json"])?;
    assert!(
        !ok && output.contains("ambiguous_package")
            && output.contains(&latest.event.id.to_hex())
            && output.contains(&other.event.id.to_hex()),
        "{output}"
    );

    // An older version of the first publisher, offered by another catalog,
    // must not become selectable when its newest direct record goes missing.
    let empty_cache_home = first.temp.path().join("missing-newest");
    let old_repo = Repository::local(first.temp.path().join("mirror"))?;
    let cid = old_repo.put_json(&old.event).await?;
    let root = old_repo
        .put_json(&Catalog {
            releases: vec![cid],
            search: None,
            packages: BTreeMap::new(),
        })
        .await?;
    fs::write(
        old_repo.path().unwrap().join("catalog.json"),
        serde_json::to_vec(&sign(
            &first.keys,
            "haps/catalog/v1",
            &CatalogRoot {
                schema: "haps.catalog.v1".into(),
                sequence: 1,
                root,
            },
        )?)?,
    )?;
    configure(
        &first,
        &empty_cache_home,
        &first.keys,
        old_repo.path().unwrap().to_str(),
    )?;
    direct_head(
        &first,
        &empty_cache_home,
        &server.url,
        std::slice::from_ref(&latest),
        2,
    )
    .await?;
    direct_head(
        &second,
        &empty_cache_home,
        &other_server.url,
        std::slice::from_ref(&other),
        2,
    )
    .await?;
    fs::copy(
        home.join("social.json"),
        empty_cache_home.join("social.json"),
    )?;
    let cid = first.repo.put_json(&latest.event).await?;
    fs::remove_file(
        first
            .repo
            .path()
            .unwrap()
            .join("blobs")
            .join(block_path(&Cid::parse(&cid)?.hash)),
    )?;
    let (ok, output) = command(&first, &empty_cache_home, &["info", "iris", "--json"])?;
    assert!(
        ok && output.contains(&other.event.id.to_hex()) && !output.contains(&old.event.id.to_hex()),
        "{output}"
    );
    Ok(())
}

#[tokio::test]
async fn bare_catalog_reads_latest_per_author_even_without_package_cards() -> anyhow::Result<()> {
    let a = Fixture::new("iris").await?;
    let b = Fixture::new("iris").await?;
    let one = payload_release(&a, "4.0.0").await?;
    let two = payload_release(&b, "2.0.0").await?;
    let missing = unavailable_cid(404);
    let mut entries = vec![(
        format!("iris:{}@1.0.0#{}", one.identity(), target()),
        missing.clone(),
    )];
    let mut catalog = Catalog {
        releases: vec![missing],
        ..Default::default()
    };
    for release in [&one, &two] {
        let cid = a.repo.put_json(&release.event).await?;
        entries.push((format!("iris:{}", release.coordinate()), cid.clone()));
        catalog.releases.push(cid);
    }
    catalog.search = BTree::new(a.repo.store.clone(), BTreeOptions::default())
        .build(entries)
        .await?
        .map(|root| root.to_string());
    a.write_catalog(&catalog).await?;
    let snapshot = a.repo.catalog(&one.author()).await?;
    // The original bare-name lookup read the entire snapshot.
    assert!(a.repo.releases(&snapshot).await.is_err());
    let latest = a
        .repo
        .latest_releases(&snapshot, "iris", target(), |_, _| {})
        .await?;
    assert_eq!(latest.len(), 2);
    assert!(latest.iter().any(|r| r.event.id == one.event.id));
    assert!(latest.iter().any(|r| r.event.id == two.event.id));
    Ok(())
}

#[tokio::test]
async fn unaudited_current_release_updates_without_requiring_audit_while_keeping_guards()
-> anyhow::Result<()> {
    let fixture = Fixture::new("iris").await?;
    let reader = Keys::generate();
    let home = fixture.temp.path().join("unaudited-home");
    let server = Server::new(fixture.repo.path().unwrap().into(), true);
    let identity = fixture.release.identity();
    let v1 = payload_release(&fixture, "1.9.0").await?;
    let v2 = payload_release(&fixture, "1.10.0").await?;
    let v3 = payload_release(&fixture, "1.11.0").await?;

    latest_catalog(&fixture, std::slice::from_ref(&v1), 1).await?;
    configure(&fixture, &home, &reader, Some(server.url.as_str()))?;

    // Fresh install of an unaudited release still requires explicit bypass.
    let (ok, output) = command(&fixture, &home, &["install", &identity, "--json"])?;
    assert!(
        !ok && output.contains("requires 1 audit"),
        "fresh unaudited install must still require audit: {output}"
    );
    let (ok, output) = command(
        &fixture,
        &home,
        &["install", &identity, "--allow-unaudited", "--json"],
    )?;
    assert!(ok, "unaudited install failed: {output}");
    assert_current(&home, &identity, &v1)?;

    // Because v1 is unaudited (default threshold 1), updating to v2 works non-interactively
    // without requiring --allow-unaudited, and rollback back to v1 works too.
    latest_catalog(&fixture, &[v1.clone(), v2.clone()], 2).await?;
    let (ok, output) = command(
        &fixture,
        &home,
        &[
            "update",
            &identity,
            "--if-current",
            &v1.event.id.to_hex(),
            "--release",
            &v2.event.id.to_hex(),
            "--json",
        ],
    )?;
    assert!(
        ok,
        "updating an unaudited release to next release must not fail on missing audit: {output}"
    );
    assert_current(&home, &identity, &v2)?;

    let (ok, output) = command(&fixture, &home, &["rollback", &identity])?;
    assert!(ok, "rolling back an unaudited release failed: {output}");
    assert_current(&home, &identity, &v1)?;

    // Warnings on the candidate release must still block updates even when current is unaudited.
    let warning = haps::trust::warn_at(
        &reader,
        v3.event.id,
        true,
        "Known bad release".into(),
        nostr::Timestamp::now().as_secs() * 1000,
    )?;
    let social_path = home.join("social.json");
    let mut social: Vec<nostr::Event> = if social_path.exists() {
        haps::model::read_json(&social_path)?
    } else {
        vec![]
    };
    social.push(warning);
    fs::write(&social_path, serde_json::to_vec(&social)?)?;
    latest_catalog(&fixture, &[v1.clone(), v2.clone(), v3.clone()], 3).await?;
    let (ok, output) = command(&fixture, &home, &["update", &identity, "--json"])?;
    assert!(
        !ok && output.contains("warning"),
        "warnings must still block updates from an unaudited release: {output}"
    );
    assert_current(&home, &identity, &v1)?;

    // Hardened threshold (> 1) must still require audits even when current is unaudited.
    let hardened_home = fixture.temp.path().join("hardened-home");
    configure(&fixture, &hardened_home, &reader, Some(server.url.as_str()))?;
    latest_catalog(&fixture, std::slice::from_ref(&v1), 4).await?;
    let (ok, output) = command(
        &fixture,
        &hardened_home,
        &[
            "install",
            &identity,
            "--require-attestations",
            "2",
            "--allow-unaudited",
            "--json",
        ],
    )?;
    assert!(ok, "hardened install failed: {output}");
    latest_catalog(&fixture, &[v1.clone(), v2.clone()], 5).await?;
    let (ok, output) = command(&fixture, &hardened_home, &["update", &identity, "--json"])?;
    assert!(
        !ok && output.contains("requires 2 audit"),
        "hardened threshold must still require audits on update: {output}"
    );
    Ok(())
}
