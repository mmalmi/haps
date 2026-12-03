# Iris App Store development

Haps owns the signed native package lifecycle. The desktop interface calls the
running Haps executable with argument arrays and parses its JSON. Package and
trust state live in the regular Haps home. The Kotlin/Compose Android app uses
JNI to call the Android catalog verifier and publisher/version policy from
`src/`. Kotlin reads the installed packages from PackageManager, verifies the
archive against the signed APK record, and requests PackageInstaller's system
dialog. It can adopt an externally installed app during a confirmed update.
An explicit lookup searches the exact app ID, checks the installed certificate,
and presents the publisher for approval. The update is bound to the reviewed
installation. Android signing-key rotation for subsequent managed updates
requires a valid OS-recognized lineage.

## Desktop

The [desktop download packagers](desktop/distribution/README.md) assemble
standalone Iris App Store editions with their own runtime and the released native
Haps binary. The catalog website verifies those downloads using Haps.

Haps 0.1.30 CLI archives include a portable Iris App Store launcher.
Extract the entire archive into one folder, then open `Hapstore.command` on macOS,
`Hapstore.desktop` on Linux, or `Hapstore.cmd` on Windows. Move the entire
folder when relocating it. Some Linux file managers require enabling
“Allow Launching” for a downloaded desktop entry.

Build the CLI with `cargo build --locked` and start `target/debug/haps gui`
(`target\debug\haps.exe gui` on Windows). Python 3 with Tcl/Tk 8.6 or later
and a graphical session are required. On Linux, distributions commonly package
the Tk binding separately as `python3-tk`. On macOS select a Python with a
current Aqua Tk. Use `HAPS_PYTHON` for an explicit interpreter.

For a click-to-open launcher, run the generator with the Python interpreter you
want to use for Iris App Store. Select a stable CLI executable or command on PATH:

```sh
python3 hapstore/desktop/create_launcher.py --haps haps --output ./launchers
```

Open `Iris App Store.app` in Finder, `Hapstore.desktop` in a Linux application launcher,
or `Hapstore.lnk` in Explorer. On Windows, keep the generated `Hapstore.ico` beside
the shortcut. The Linux entry uses the icon in this checkout. Launchers record
the local Haps and Python executable paths and use your regular Haps profile.
Use `--python PATH` to choose another interpreter. The generator writes to the
chosen directory and refuses to replace an existing launcher.

To exercise the window and its actions on the current system, run
`python3 hapstore/desktop/lifecycle_test.py --haps target/debug/haps`.
Use the corresponding Python and executable paths on Windows. The test creates
a temporary profile with local publishers, trusted audits, a dependency, and a
foreign-target package. Linux can use an isolated X display with `xvfb-run -a`.
The same test drives the visible controls on all three platforms.

## Android

Develop on macOS or Linux with JDK 17, Android SDK 36, Build Tools 36.0.0, NDK
28.2.13676358, Cargo, cargo-ndk, and the `aarch64-linux-android` Rust target.
Set `ANDROID_HOME` to that SDK. Gradle builds the ARM64 verifier with its own
Cargo lock, uses a checksum-pinned Gradle distribution, and verifies Android
dependencies against the repository's SHA-256 metadata.

From `hapstore/android` run:

```sh
./gradlew assembleDebug testDebugUnitTest
cargo test --locked --manifest-path native/Cargo.toml
```

The development APK is `build/outputs/apk/debug/Hapstore-debug.apk`. Its default
relay is the public Zapstore catalog. The system install and removal prompts apply
to the current Android profile. Managed updates require the same listing publisher,
an increasing Android version code and compatible APK signing identity.

### Publish the Android download

Build and sign the release through the existing Android release process. Test
those exact bytes through the system installer. With Python 3.11+ and the SDK
above, stage the accepted APK for the official Haps catalog:

```sh
python3 hapstore/android/stage-release.py "$SIGNED_APK" "$STAGE" \
  --tag "$TAG" --commit "$SOURCE_COMMIT" --apk-sha256 "$TESTED_SHA256" \
  --certificate-sha256 "$EXPECTED_APK_CERT"
haps import-release "$STAGE" --config hapstore/android/haps-release.json --tag "$TAG" --check
haps import-release "$STAGE" --config hapstore/android/haps-release.json --tag "$TAG" --publish-source
haps import-release "$STAGE" --config hapstore/android/haps-release.json --tag "$TAG" --publish
```

Use the established publisher profile. The website looks up the signed
`hapstore` head for Android and verifies the single `Iris-App-Store.apk` before
saving it. Android then checks the APK signature and asks the user to install.

### Local Android lifecycle check

Use a fresh, task-owned API 36 ARM64 AVD named `HapstoreApi36`. The test driver
checks that name and refuses physical devices. Install Python 3 with the
`websockets` 15 API and put Android platform-tools on PATH. From
`hapstore/android`, with the AVD running:

```sh
python3 tests/prepare-fixture.py build/test-catalog
echo 1 > build/test-catalog/active
python3 tests/fixture_relay.py --directory build/test-catalog \
    --cert build/test-catalog/localhost.crt --key build/test-catalog/localhost.key \
    --apksigner "$ANDROID_HOME/build-tools/36.0.0/apksigner"
```

Leave that relay running. In another terminal:

```sh
./gradlew -Pfixture=true assembleDebug
adb -s "$HAPSTORE_EMULATOR" install -r build/outputs/apk/debug/Hapstore-debug.apk
python3 tests/device-flow.py "$HAPSTORE_EMULATOR" build/test-catalog build/device-evidence --process-death
```

Set `HAPSTORE_EMULATOR` to the emulator's adb serial. The fixture build uses a
loopback TLS relay, a per-test certificate, and generated signing keys. The driver
uses a separate fixture store to install the starting app through Android. It
exercises adoption, publisher selection, cancellation, changed downloads,
signer and publisher mismatches, and external package changes. Build again
without `-Pfixture=true` to switch the debug APK back to public discovery. Package
signing and distribution of release builds follow the project's normal release
process.
