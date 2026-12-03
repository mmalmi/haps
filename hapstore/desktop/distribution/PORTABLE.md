# GNU/Linux and Windows Iris App Store downloads

Extract the complete download, then open Iris App Store inside the extracted folder.
Windows uses a native GUI executable. GNU/Linux provides an executable shell
launcher and a desktop entry for file managers. Both launch the private
interpreter relative to their own location and use Haps' normal per-user
profile. The GNU/Linux targets require a glibc graphical desktop with X11 or
XWayland available.

## Release inputs

Use Python 3.11 or newer on the packager host. Python 3.11–3.13 also require
the zstd command. The source of trust for the CLI archive is the accepted Haps
release manifest, commit and version. Pass the original archive. The alternative
directory input is for development smoke tests and is marked in the provenance.
The output, temporary staging directory and shared cache may live on separate
filesystems.

```sh
python3 hapstore/desktop/distribution/portable.py \
  --target "$TARGET" --version "$VERSION" --commit "$CLI_COMMIT" \
  --input "$CLI_ARCHIVE" --manifest "$VERIFIED_CLI_RELEASE_JSON" \
  --cache "$DOWNLOAD_CACHE" --work "$STAGING_DIRECTORY" --output "$OUTPUT"
```

The Python/Tk inputs are Astral python-build-standalone CPython 3.13.16,
release 20261013, pinned in `runtime-lock.json`. Both downloads are hashed
before extraction. The packager prunes unused runtime libraries, developer
headers, pip, demos and extensions not used by Iris App Store while keeping runtime
encodings, original modes and in-tree symlinks. Standalone desktop archives
package the Haps executable without the CLI publishing helpers (`htree`,
`git-remote-htree`) and use level-9 archive compression. Each package includes
upstream runtime notices, all the matching full archive's component license
texts, its PYTHON.json, the original zlib-ng notice referenced in that metadata,
and the Haps license. Use an approved runtime release when updating these
inputs, review component notices, and repeat the native GUI checks.

The Windows launcher is a freestanding Win32 GUI program calling KERNEL32 and
USER32. It embeds the project icon and needs no redistributable compiler
runtime. This release's controller toolchain is Homebrew mingw-w64 14.0.0_3,
GCC 16.2.0 and GNU binutils 2.47.20260726. The Apple Silicon macOS 27 bottle's
SHA-256 is `de39e7069ae35357ab142a1b004c2e4060100ab50d25d9ed500f0ab24b87ee8f`.
The packager verifies the tool versions, disables the generated PE timestamp
and checks the resulting executable against its reviewed SHA-256. A changed
compiler or launcher requires a new reviewed executable pin and native test.
Haps verifies the finished download. A fresh Windows machine may display its
normal reputation prompt for an unsigned executable.

The archives have a single Iris App Store folder and normalized member timestamps.
Each includes the original CLI manifest entry, source commit, runtime input
hashes and notices. Acceptance opens the extracted download with no Python on
PATH on each platform, checks the window process' private interpreter, and
drives the desktop lifecycle fixture against the matching packaged Haps binary
in an isolated profile.
