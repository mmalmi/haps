# macOS distribution

Build the Apple silicon edition on an Apple silicon Mac with a graphical login,
Xcode command line tools, Python 3.11 or later and sufficient disk space for
the pinned runtime, native CLI archive and disk image. Its release target is
`aarch64-apple-darwin`.

Use the native archive and its matching `release.json` from the official Haps
release or an accepted local native build of the exact source. Record its full
source commit and keep the build and verification evidence. The builder checks
the manifest, archive hash, platform, executable version and archive layout.
It packages its interface, a trimmed private Python/Tk runtime and the Haps
executable inside Iris App Store.app (omitting unused CLI publishing helpers)
and compresses the release disk image with LZMA (`ULMO`, macOS 11+). The CLI
archive, Python dependencies and their licenses are verified before signing.

```sh
python3 macos.py --target "$TARGET" --archive "$CLI_ARCHIVE" --manifest "$RELEASE_JSON" \
  --source-commit "$CLI_COMMIT" --haps-version 0.1.30 --app-version 0.1.30 \
  --cache "$RUNTIME_CACHE" --output "$TARGET_OUTPUT"
python3 macos_smoke.py "$TARGET_OUTPUT/Iris App Store.app"
```

For production, select the existing Developer ID Application certificate using
`HAPSTORE_MAC_IDENTITY` (its fingerprint) and `HAPSTORE_MAC_TEAM`. Select the
established notary keychain profile with `HAPSTORE_NOTARY_PROFILE`, or supply
the authorized `HAPSTORE_NOTARY_KEY` path, `HAPSTORE_NOTARY_KEY_ID` and
`HAPSTORE_NOTARY_ISSUER`. Add `--release` using an empty target output folder.
The builder exercises the private runtime and Finder launch, signs native code,
submits the signed DMG for notarization and staples the accepted ticket. It
then checks Gatekeeper on the disk image and its mounted application, and
opens the application from that read-only volume using a temporary profile.

Keep the target's `notarization/` directory while a submission is pending.
Re-run the same command after an interrupted wait. The recorded submission
ID and image hash allow checking the existing submission without resubmitting
its bytes. A successful build writes `Iris-App-Store.dmg` and its SHA-256 for the
desktop release staging step.
