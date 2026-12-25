use haps::{
    discovery::{Announcement, Discovery},
    model::{PackageSpec, target},
};
use nostr::Keys;
use std::{collections::BTreeMap, sync::Arc, time::Duration};

#[derive(Clone, Default)]
struct Relay {
    silent: bool,
    acknowledgement_delay: Duration,
    rejected: Arc<tokio::sync::Mutex<std::collections::BTreeSet<nostr::EventId>>>,
    rejected_names: Arc<tokio::sync::Mutex<std::collections::BTreeSet<String>>>,
    received: Arc<tokio::sync::Mutex<Vec<nostr::Event>>>,
}

async fn relay(
    axum::extract::State(state): axum::extract::State<Relay>,
    socket: axum::extract::WebSocketUpgrade,
) -> impl axum::response::IntoResponse {
    socket.on_upgrade(move |mut socket| async move {
        while let Some(Ok(message)) = socket.recv().await {
            let axum::extract::ws::Message::Text(text) = message else {
                continue;
            };
            let value: serde_json::Value = serde_json::from_str(&text).unwrap();
            if value[0] != "EVENT" {
                continue;
            }
            let event: nostr::Event = serde_json::from_value(value[1].clone()).unwrap();
            event.verify().unwrap();
            let rejected_name = match haps::model::tag_value(&event, "d") {
                Ok(name) => state.rejected_names.lock().await.contains(name),
                Err(_) => false,
            };
            let accepted = !state.rejected.lock().await.contains(&event.id) && !rejected_name;
            state.received.lock().await.push(event.clone());
            if state.silent {
                continue;
            }
            tokio::time::sleep(state.acknowledgement_delay).await;
            eprintln!("Fixture relay acknowledgement: {} {accepted}", event.id);
            if socket
                .send(axum::extract::ws::Message::Text(
                    serde_json::json!(["OK", event.id, accepted, "fixture acknowledgement"])
                        .to_string(),
                ))
                .await
                .is_err()
            {
                break;
            }
        }
    })
}

fn announcement(keys: &Keys, name: &str) -> anyhow::Result<nostr::Event> {
    Announcement::sign(
        keys,
        &PackageSpec {
            name: name.into(),
            version: "1.0.0".parse()?,
            target: target().into(),
            description: "Publication fixture".into(),
            commands: BTreeMap::from([(name.into(), name.into())]),
            dependencies: Vec::new(),
            source: None,
            app: None,
            desktop: None,
        },
        "https://example.com/catalog",
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn publication_requires_only_current_events_and_preserves_unrelated_outbox()
-> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let keys = Keys::generate();
    let old = announcement(&keys, "old")?;
    let current = announcement(&keys, "current")?;
    let state = Relay {
        rejected: Arc::new(tokio::sync::Mutex::new([old.id].into())),
        rejected_names: Default::default(),
        received: Arc::new(tokio::sync::Mutex::new(Vec::new())),
        ..Default::default()
    };
    let app = axum::Router::new()
        .route("/", axum::routing::get(relay))
        .with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("ws://{}/", listener.local_addr()?);
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let bus = nostr_pubsub_relay::RelayEventBus::new([&url], Duration::from_secs(1)).await?;
    let discovery = Discovery::open(temp.path())?;
    discovery.queue(&[old.clone(), current.clone()])?;
    let old_path = temp
        .path()
        .join(format!("discovery/outbox/{}.json", old.id));
    let original = std::fs::read(&old_path)?;
    assert_eq!(
        discovery
            .flush_events(&bus, std::slice::from_ref(&current))
            .await?,
        0,
        "an unrelated historical failure cannot fail an acknowledged current release"
    );
    assert_eq!(std::fs::read(&old_path)?, original);
    assert_eq!(
        state.received.lock().await.as_slice(),
        std::slice::from_ref(&current)
    );
    assert!(discovery.flush_events(&bus, &[]).await.is_err());
    assert!(
        discovery
            .flush_events(&bus, std::slice::from_ref(&current))
            .await
            .is_err()
    );
    let current_path = temp
        .path()
        .join(format!("discovery/outbox/{}.json", current.id));
    std::fs::write(&current_path, serde_json::to_vec(&old)?)?;
    assert!(
        discovery
            .flush_events(&bus, std::slice::from_ref(&current))
            .await
            .is_err()
    );
    discovery.queue(std::slice::from_ref(&current))?;
    state.rejected.lock().await.insert(current.id);
    assert_eq!(
        discovery
            .flush_events(&bus, std::slice::from_ref(&current))
            .await?,
        1,
        "a rejected current event must remain pending"
    );
    assert_eq!(std::fs::read(&old_path)?, original);
    state.rejected.lock().await.clear();
    assert_eq!(discovery.flush(&bus).await?, 0);
    task.abort();
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sync_exits_unsuccessfully_while_announcements_are_rejected() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let event = announcement(&Keys::generate(), "rejected")?;
    let state = Relay {
        rejected: Arc::new(tokio::sync::Mutex::new([event.id].into())),
        rejected_names: Default::default(),
        received: Arc::new(tokio::sync::Mutex::new(Vec::new())),
        ..Default::default()
    };
    let app = axum::Router::new()
        .route("/", axum::routing::get(relay))
        .with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("ws://{}/", listener.local_addr()?);
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Discovery::open(temp.path())?.queue(std::slice::from_ref(&event))?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_haps"))
        .env("NOSTR_RELAYS", &url)
        .env("HTREE_CONFIG_DIR", temp.path().join("htree"))
        .env("HTREE_PREFER_LOCAL_DAEMON", "false")
        .args(["--no-defaults", "--non-interactive", "--home"])
        .arg(temp.path())
        .arg("sync")
        .output()?;
    assert_eq!(*state.received.lock().await, [event]);
    assert!(
        !output.status.success(),
        "sync must report incomplete delivery through its exit status"
    );
    assert_eq!(
        std::fs::read_dir(temp.path().join("discovery/outbox"))?.count(),
        1
    );
    task.abort();
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_import_release_scopes_acknowledgements_and_preserves_history_on_retry()
-> anyhow::Result<()> {
    use std::{fs, process::Command};
    let temp = tempfile::tempdir()?;
    let home = temp.path().join("author");
    fs::create_dir(&home)?;
    let keys = Keys::generate();
    fs::write(home.join("identity.key"), keys.secret_key().to_secret_hex())?;
    let payload = temp.path().join("old-payload");
    fs::create_dir(&payload)?;
    fs::write(payload.join("hello"), b"old original bytes")?;
    fs::write(payload.join("untouched"), b"unrelated original bytes")?;
    let catalog = home.join("catalogs/tools/packages");
    let repo = haps::repository::Repository::local(catalog.clone())?;
    let mut historical = Vec::new();
    for name in ["hello", "untouched"] {
        historical.push(
            repo.publish(
                &keys,
                PackageSpec {
                    name: name.into(),
                    version: "0.9.0".parse()?,
                    target: target().into(),
                    description: "Retained original release".into(),
                    commands: BTreeMap::from([(name.into(), name.into())]),
                    dependencies: Vec::new(),
                    source: None,
                    app: None,
                    desktop: None,
                },
                &payload,
            )
            .await?,
        );
    }
    let untouched = announcement(&keys, "untouched")?;
    let old_events = [historical[0].event.clone(), untouched];
    Discovery::open(&home)?.queue(&old_events)?;
    let old_rows: Vec<_> = old_events
        .iter()
        .map(|event| {
            let path = home.join(format!("discovery/outbox/{}.json", event.id));
            let bytes = fs::read(&path).unwrap();
            (path, bytes)
        })
        .collect();
    let state = Relay {
        rejected: Arc::new(tokio::sync::Mutex::new([historical[0].event.id].into())),
        rejected_names: Arc::new(tokio::sync::Mutex::new(["untouched".into()].into())),
        received: Default::default(),
        ..Default::default()
    };
    let app = axum::Router::new()
        .route("/", axum::routing::get(relay))
        .with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("ws://{}/", listener.local_addr()?);
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let tools = temp.path().join("helpers");
    fs::create_dir(&tools)?;
    let helper_source = tools.join("helper.rs");
    fs::write(
        &helper_source,
        r#"
fn main() {
    let mut args: Vec<_> = std::env::args().skip(1).collect();
    if args == ["--version"] { println!("htree 0.2.150"); return; }
    if args.last().is_some_and(|arg| arg == "--help") { println!("Established helper, no optional acceleration"); return; }
    if args[0] == "--data-dir" { args.drain(..2); }
    if args[0] == "nostr-index" {
        std::fs::copy(&args[3], std::env::var_os("INDEX_EVENTS").unwrap()).unwrap();
        println!("{{\"root\":\"{}\"}}", std::env::var("TEST_ROOT").unwrap());
    } else if args[0] == "add" { println!("url: {}", std::env::var("TEST_ROOT").unwrap()); }
    else { assert_eq!(args[0], "push"); }
}
"#,
    )?;
    assert!(
        Command::new("rustc")
            .arg(&helper_source)
            .arg("-o")
            .arg(tools.join(format!("htree{}", std::env::consts::EXE_SUFFIX)))
            .status()?
            .success()
    );
    let release = temp.path().join("release");
    fs::create_dir(&release)?;
    let python = std::env::var_os("HAPS_PYTHON").unwrap_or_else(|| "python3".into());
    assert!(Command::new(python).arg("-c").arg(r#"
import hashlib,io,json,pathlib,sys,tarfile
root=pathlib.Path(sys.argv[1]); payload=b'new immutable executable'
archive=root/'hello-v1.0.0.tar.gz'
with tarfile.open(archive,'w:gz') as output:
    member=tarfile.TarInfo('hello');member.size=len(payload);member.mode=0o755
    output.addfile(member,io.BytesIO(payload))
(root/'release.json').write_text(json.dumps({'tag':'v1.0.0','commit':'a'*40,'draft':False,'assets':[{'name':archive.name,'path':archive.name,'size':archive.stat().st_size,'sha256':hashlib.sha256(archive.read_bytes()).hexdigest()}]}))
"#).arg(&release).status()?.success());
    let mapping = temp.path().join("mapping.json");
    fs::write(
        &mapping,
        serde_json::to_vec(&serde_json::json!({
            "publisher": keys.public_key().to_hex(), "catalog":"tools", "source":"https://example.com/tools",
            "packages":[{"name":"hello","description":"Current release","target":target(),"asset":"hello-{tag}.tar.gz","commands":{"hello":"hello"}}]
        }))?,
    )?;
    let events_file = temp.path().join("public-index-events.json");
    let mut path = vec![tools];
    path.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    let path = std::env::join_paths(path)?;
    let run = |expected: Option<nostr::EventId>| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_haps"));
        command
            .env("PATH", &path)
            .env("NOSTR_RELAYS", &url)
            .env("HTREE_CONFIG_DIR", temp.path().join("htree"))
            .env("HTREE_PREFER_LOCAL_DAEMON", "false")
            .env("INDEX_EVENTS", &events_file)
            .env(
                "TEST_ROOT",
                hashtree_core::nhash_encode_full(&hashtree_core::NHashData {
                    hash: [7; 32],
                    decrypt_key: Some([2; 32].into()),
                })
                .unwrap(),
            )
            .args(["--no-defaults", "--non-interactive", "--home"])
            .arg(&home)
            .arg("import-release")
            .arg(&release)
            .arg("--config")
            .arg(&mapping)
            .args(["--tag", "v1.0.0", "--publish"]);
        if let Some(id) = expected {
            command.arg("--expect-listing-head").arg(id.to_hex());
        }
        command.output()
    };
    let mismatch = run(Some(historical[0].event.id))?;
    assert!(!mismatch.status.success());
    assert!(String::from_utf8_lossy(&mismatch.stderr).contains("expected listing head"));
    assert!(!events_file.exists());
    assert!(state.received.lock().await.is_empty());
    let first = run(None)?;
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let first_wire = state.received.lock().await.clone();
    assert_eq!(
        first_wire.len(),
        3,
        "only current release, imported package head, and index require ACKs"
    );
    let current = first_wire
        .iter()
        .find(|event| event.kind == haps::model::APP_KIND)
        .unwrap();
    assert_eq!(
        haps::model::Release::verify(current.clone())?
            .data
            .package
            .version
            .to_string(),
        "1.0.0"
    );
    let indexed: Vec<nostr::Event> = serde_json::from_slice(&fs::read(&events_file)?)?;
    let head = first_wire
        .iter()
        .find(|e| e.kind == haps::discovery::SOFTWARE_KIND)
        .unwrap();
    assert!(indexed.contains(head));
    for release in &historical {
        assert!(indexed.contains(&release.event));
    }
    let retained = repo
        .releases(&repo.catalog(&keys.public_key().to_hex()).await?)
        .await?;
    assert_eq!(retained.len(), 3);
    for release in &historical {
        assert!(retained.iter().any(|value| value.event == release.event));
    }
    state.rejected_names.lock().await.insert("hello".into());
    let failed = run(Some(head.id))?;
    assert!(
        !failed.status.success(),
        "a rejected current package head must fail the import"
    );
    state.rejected_names.lock().await.remove("hello");
    let retry = run(Some(head.id))?;
    assert!(
        retry.status.success(),
        "{}",
        String::from_utf8_lossy(&retry.stderr)
    );
    let received = state.received.lock().await;
    assert_eq!(received.len(), 9);
    assert!(
        received[3..].iter().all(|event| first_wire.contains(event)),
        "unchanged retry must preserve exact release/head/index signatures"
    );
    for (path, bytes) in old_rows {
        assert_eq!(fs::read(path)?, bytes);
    }
    assert_eq!(Discovery::open(&home)?.pending()?, 2);
    task.abort();
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn first_positive_ack_wins_over_rejection_and_silence_without_losing_pending_events()
-> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let event = announcement(&Keys::generate(), "first-ack")?;
    let rejected = Relay {
        rejected: Arc::new(tokio::sync::Mutex::new([event.id].into())),
        ..Default::default()
    };
    let silent = Relay {
        silent: true,
        ..Default::default()
    };
    let accepted = Relay {
        acknowledgement_delay: Duration::from_millis(200),
        ..Default::default()
    };
    let mut tasks = Vec::new();
    let mut urls = Vec::new();
    for state in [rejected, silent.clone(), accepted.clone()] {
        let app = axum::Router::new()
            .route("/", axum::routing::get(relay))
            .with_state(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        urls.push(format!("ws://{}/", listener.local_addr()?));
        tasks.push(tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap()
        }));
    }
    let bus = nostr_pubsub_relay::RelayEventBus::new(&urls, Duration::from_secs(1)).await?;
    let discovery = Discovery::open(temp.path())?;
    discovery.queue(std::slice::from_ref(&event))?;
    let result = tokio::time::timeout(
        Duration::from_secs(5),
        discovery.flush_events(&bus, std::slice::from_ref(&event)),
    )
    .await;
    assert!(
        result.is_ok(),
        "a silent relay must not hide an already received positive ACK"
    );
    assert_eq!(result??, 0);
    assert_eq!(
        accepted.received.lock().await.as_slice(),
        std::slice::from_ref(&event)
    );
    assert_eq!(
        silent.received.lock().await.as_slice(),
        std::slice::from_ref(&event)
    );
    assert_eq!(discovery.pending()?, 0);
    // No positive ACK: rejection alone or queueing to a silent relay is insufficient.
    discovery.queue(std::slice::from_ref(&event))?;
    let path = temp
        .path()
        .join(format!("discovery/outbox/{}.json", event.id));
    let original = std::fs::read(&path)?;
    let no_ack = nostr_pubsub_relay::RelayEventBus::new(&urls[..2], Duration::from_secs(1)).await?;
    assert_eq!(
        discovery
            .flush_events(&no_ack, std::slice::from_ref(&event))
            .await?,
        1
    );
    assert_eq!(std::fs::read(path)?, original);
    for task in tasks {
        task.abort();
    }
    Ok(())
}
