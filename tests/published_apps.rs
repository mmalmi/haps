//! Real public-catalog acceptance test. CI explicitly opts into network access.
use haps::{install::Installation, model::Release};
use std::{fs, process::Command, time::Duration};

#[path = "support/search.rs"]
mod search;

async fn verify_published_app(publisher: String, app: String) -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let home = temp.path().join("haps");
    let data = temp.path().join("data");
    anyhow::ensure!(
        matches!(app.as_str(), "iris-chat" | "iris-drive" | "nostr-vpn"),
        "unknown example app"
    );
    eprintln!("Installing {app} from the public catalog...");
    let make_command = |home: &std::path::Path, data: &std::path::Path, root: &std::path::Path| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_haps"));
        command
            .env("HAPS_HOME", home)
            .env("XDG_DATA_HOME", data)
            .env("HTREE_CONFIG_DIR", root.join("hashtree"))
            .env("HTREE_PREFER_LOCAL_DAEMON", "false")
            .env_remove("HTREE_LOCAL_DAEMON_ONLY")
            .env_remove("HAPS_NO_DEFAULTS")
            .env_remove("NOSTR_RELAYS");
        command
    };
    // The website's names must be searchable without an earlier exact
    // package lookup having imported their metadata into the local cache.
    // Snapshot search deliberately returns partial results after three
    // seconds. Live acceptance waits for the final streamed view instead.
    let mut discover = make_command(&home, &data, temp.path());
    discover.args(["search", &app, "--json", "--stream"]);
    search::complete(discover, &publisher, &app, Duration::from_secs(60)).await?;
    let root = temp.path().to_path_buf();
    let app_name = app.clone();
    tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
        let mut install = make_command(&home, &data, &root);
        install.args([
            "--non-interactive",
            "install",
            &format!("{publisher}/{app_name}"),
            "--json",
        ]);
        let mut output = install.output()?;
        if !output.status.success() {
            let response: serde_json::Value = serde_json::from_slice(&output.stdout)?;
            let message = response["error"]["message"].as_str().unwrap_or("");
            if message.contains("requires 1 audit(s) from your social graph; found 0") {
                assert!(!home.join("installed.json").exists());
                eprintln!(
                    "{app_name}: audit gate passed; checking payload transport with a one-operation bypass in the disposable test home"
                );
                output = install.arg("--allow-unaudited").output()?;
            }
        }
        anyhow::ensure!(
            output.status.success(),
            "{app_name} install failed ({}): {}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr),
            String::from_utf8_lossy(&output.stdout)
        );
        serde_json::from_slice::<serde_json::Value>(&output.stdout)?;
        let installed = Installation::new(home.clone())?.with_desktop_dir(None);
        let release = Release::verify(installed.receipt(&app_name)?.current)?;
        assert_eq!(release.data.package.name, app_name);
        assert_eq!(release.data.package.target, haps::model::target());
        let executable = installed.command(&app_name, Some(&app_name))?;
        assert!(
            fs::metadata(&executable)?.len() > 1024,
            "missing real executable"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_ne!(fs::metadata(&executable)?.permissions().mode() & 0o111, 0);
        }
        #[cfg(target_os = "macos")]
        {
            let bundle = installed
                .path(&app_name)?
                .join(release.data.package.app.as_ref().expect("macOS app bundle"));
            assert!(bundle.join("Contents/Info.plist").is_file());
            let check = Command::new("codesign")
                .args(["--verify", "--deep", "--strict"])
                .arg(bundle)
                .output()?;
            anyhow::ensure!(
                check.status.success(),
                "{app_name} signature failed: {}",
                String::from_utf8_lossy(&check.stderr)
            );
        }
        #[cfg(target_os = "linux")]
        {
            let launcher = data
                .join("applications")
                .join(haps::desktop::filename(&home.canonicalize()?, &release));
            let text = fs::read_to_string(launcher)?;
            assert!(
                text.contains(&executable.to_string_lossy().replace(' ', "\\ "))
                    || text.contains(executable.to_str().unwrap())
            );
        }
        eprintln!(
            "Installed and verified {app_name} {} ({})",
            release.data.package.version, release.event.id
        );
        Ok(())
    })
    .await??;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "downloads signed application payloads from the public Hashtree catalog"]
async fn published_example_apps_respect_audit_gate_and_download_payloads() -> anyhow::Result<()> {
    anyhow::ensure!(
        matches!(
            haps::model::target(),
            "aarch64-apple-darwin" | "x86_64-unknown-linux-gnu"
        ),
        "the example catalog does not yet cover this target"
    );
    anyhow::ensure!(
        std::env::var_os("CI").is_some()
            || std::env::var("HAPS_TEST_ISOLATED").as_deref() == Ok("1"),
        "run this test inside a VM/container with HAPS_TEST_ISOLATED=1"
    );
    let catalog: nostr::Event =
        serde_json::from_str(include_str!("../packages/catalog-root.json"))?;
    let publisher = catalog.pubkey.to_hex();
    let apps = std::env::var("HAPS_TEST_APPS").unwrap_or_else(|_| "iris-chat".into());
    futures::future::try_join_all(
        apps.split(',')
            .map(|app| verify_published_app(publisher.clone(), app.to_owned())),
    )
    .await?;
    Ok(())
}
