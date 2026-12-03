# Desktop downloads

Iris App Store ships its interface and a trimmed private Python/Tk runtime
alongside the verified Haps executable. The interface comes from the packaging
source revision; the Haps engine keeps its original source and checksum
evidence. CLI publishing helpers (`htree`, `git-remote-htree`) remain in the
separate Haps CLI archives. The running store uses the user's regular Haps
profile. Moving the app does not move the user's packages, receipts or trust
settings.

Start with Haps archives qualified on their native targets. Local builds use the
same pinned Rust, locked Cargo build, bundled-helper checks and signed
install-and-run smoke as the Haps binary release. Check the
accepted source commit, archive size and SHA-256 against its `release.json`
and `SHA256SUMS`. Keep that manifest with the build evidence. Runtime archives
and their license sources are pinned in `runtime-lock.json`. Share a verified
download cache between target builds.

For Windows and GNU/Linux, run the portable packager for the matching native
Haps archive. On macOS, use the macOS packager with the same tagged manifest.
Use each packager's `--help` for its inputs. Code signing and notarization happen
on the existing Mac release facility. Check the signed, stapled disk image and
launch the installed app before approving its digest.

Place the native acceptance outputs under the four Rust target names:

```text
aarch64-apple-darwin/Iris-App-Store.dmg
aarch64-unknown-linux-gnu/Iris-App-Store.tar.gz
x86_64-unknown-linux-gnu/Iris-App-Store.tar.gz
x86_64-pc-windows-msvc/Iris-App-Store.zip
```

Use the SHA-256 of each tested download to write a standard `SHA256SUMS`
with those relative paths. Stage and publish through the established Haps
publisher. `SOURCE_COMMIT` identifies the public revision containing the GUI
packaging code used for this release. The staged transport preserves the entire
native installer, including platform signatures, internal links and permissions.

```sh
dist=hapstore/desktop/distribution
python3 "$dist/stage.py" "$ACCEPTED_DOWNLOADS" "$CHECKSUMS" "$STAGE" \
  --tag "$TAG" --commit "$SOURCE_COMMIT"
haps import-release "$STAGE" --config "$dist/haps-release.json" --tag "$TAG" --check
haps import-release "$STAGE" --config "$dist/haps-release.json" --tag "$TAG" --publish-source
haps import-release "$STAGE" --config "$dist/haps-release.json" --tag "$TAG" --publish
```

The desktop and Android release mappings use the same persistent `hapstore`
catalog so the signed head retains every platform. Check that the public hero
can discover each edition, download the accepted bytes and open the app on
the corresponding system. Haps verifies publisher and payload for the website's
first download. The OS handles opening the downloaded app.
