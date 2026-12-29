#!/usr/bin/env python3
"""Build, package, smoke-test, index, and optionally publish Haps locally without GitHub Actions."""
import argparse
import base64
import concurrent.futures
import json
import os
from pathlib import Path
import platform
import re
import shlex
import subprocess
import sys
import uuid

try:
    import tomllib
except ModuleNotFoundError:
    tomllib = None

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'scripts'))
from release import TARGETS, index as write_release_index  # noqa: E402

MACOS_TARGETS = ('aarch64-apple-darwin', 'x86_64-apple-darwin')
LINUX_TARGETS = ('x86_64-unknown-linux-gnu', 'aarch64-unknown-linux-gnu')
WINDOWS_TARGETS = ('x86_64-pc-windows-msvc',)
RUST_VERSION = json.loads((ROOT / 'scripts/build-inputs.json').read_text())['rust']['version']
UBUNTU = {
    'linux/amd64': 'ubuntu@sha256:9040fa528ca1bf83869d9572c53fa2047335e980ac5606774b369d3363d97591',
    'linux/arm64': 'ubuntu@sha256:477286735e8d748f06cd3ed2891148bf5cdd1cd1651f1ec6931b79b5d308c056',
}


def git_output(*args, cwd=ROOT):
    return subprocess.check_output(['git', '-C', str(cwd), *args], text=True).strip()


def validate_tag_and_source(tag, allow_dirty=False, root=ROOT):
    if not re.fullmatch(r'v\d+\.\d+\.\d+', tag):
        raise SystemExit(f'Expected stable vX.Y.Z tag, got: {tag}')
    if not allow_dirty:
        dirty = git_output('status', '--porcelain', cwd=root)
        if dirty:
            raise SystemExit('Working tree is dirty; commit changes before running local-release.')
    commit = git_output('rev-parse', f'{tag}^{{commit}}', cwd=root)
    head = git_output('rev-parse', 'HEAD', cwd=root)
    if commit != head:
        raise SystemExit(f'HEAD ({head}) does not match tag {tag} ({commit}).')
    subprocess.run([sys.executable, str(root / 'scripts/sync-legacy-recipe.py'), '--check', '--root', str(root)],
                   cwd=root, check=True)
    if tomllib is not None:
        cargo_ver = tomllib.loads((root / 'Cargo.toml').read_text())['package']['version']
        recipe = tomllib.loads((root / 'haps.toml').read_text())['package']
        if f'v{cargo_ver}' != tag:
            raise SystemExit(f'Cargo.toml version ({cargo_ver}) does not match {tag}')
        if recipe.get('version') != cargo_ver:
            raise SystemExit(f'haps.toml version ({recipe.get("version")}) does not match {cargo_ver}')
    return commit


def parse_targets(raw):
    if not raw:
        return list(TARGETS)
    selected = [item.strip() for item in raw.split(',') if item.strip()]
    unknown = [item for item in selected if item not in TARGETS]
    if unknown:
        raise SystemExit(f'Unknown target(s): {", ".join(unknown)}. Valid: {", ".join(TARGETS)}')
    return selected


def run_checked(cmd, *, cwd=ROOT, env=None, dry_run=False):
    rendered = ' '.join(shlex.quote(str(part)) for part in cmd)
    print(f'$ {rendered}', flush=True)
    if dry_run:
        return
    subprocess.run(cmd, cwd=cwd, env=env, check=True)


def build_macos_target(target, tag, output, dry_run=False):
    env = dict(os.environ, RUSTUP_TOOLCHAIN=RUST_VERSION, MACOSX_DEPLOYMENT_TARGET='11.0', CARGO_INCREMENTAL='0')
    run_checked(['cargo', 'build', '--release', '--locked', '--target', target], env=env, dry_run=dry_run)
    pkg_cmd = [sys.executable, str(ROOT / 'scripts/release.py'), 'package',
               '--tag', tag, '--target', target, '--output', str(output)]
    if target == 'x86_64-apple-darwin' and sys.platform == 'darwin' and platform.machine() == 'arm64':
        pkg_cmd.append('--allow-cross')
    run_checked(pkg_cmd, env=env, dry_run=dry_run)


def build_linux_target_docker(target, tag, commit, output, dry_run=False):
    platform_arg = 'linux/amd64' if target.startswith('x86_64-') else 'linux/arm64'
    toolchain_bin = f'$HOME/.rustup/toolchains/haps-pinned-{RUST_VERSION}-{target}/bin'
    docker_cmd = (
        f'set -euo pipefail; '
        f'export DEBIAN_FRONTEND=noninteractive CARGO_INCREMENTAL=0; '
        f'apt-get update -qq && apt-get install -y -qq --no-install-recommends '
        f'build-essential pkg-config libssl-dev ca-certificates curl python3 xz-utils git >/dev/null; '
        f'git config --global --add safe.directory /src; '
        f'git clone --shared /src /work && git -C /work checkout --detach {shlex.quote(commit)} && cd /work; '
        f'python3 scripts/build-inputs.py rust --target {shlex.quote(target)} --release-only '
        f'--work /tmp/haps-build-inputs --bash /bin/bash; '
        f'export PATH="{toolchain_bin}:$PATH"; '
        f'cargo build --release --locked --target {shlex.quote(target)}; '
        f'python3 scripts/release.py package --tag {shlex.quote(tag)} '
        f'--target {shlex.quote(target)} --output /out'
    )
    cmd = ['docker', 'run', '--rm', '--platform', platform_arg]
    if os.environ.get('CARGO_BUILD_JOBS'):
        cmd.extend(['-e', f'CARGO_BUILD_JOBS={os.environ["CARGO_BUILD_JOBS"]}'])
    cmd.extend([
        '-v', f'{ROOT}:/src:ro',
        '-v', f'{output}:/out',
        UBUNTU[platform_arg], 'bash', '-lc', docker_cmd,
    ])
    run_checked(cmd, dry_run=dry_run)


def build_linux_target_ssh(host, target, tag, commit, output, dry_run=False):
    remote_repo = f'/tmp/haps-release-{uuid.uuid4().hex}'
    remote_bare = '~/src/haps.git'
    run_checked(['ssh', host, f'mkdir -p ~/src && (test -d {remote_bare} || git init --bare {remote_bare})'],
                dry_run=dry_run)
    run_checked(['git', '-C', str(ROOT), 'push', f'{host}:{remote_bare}',
                 f'{commit}:refs/heads/release-{tag}', f'refs/tags/{tag}:refs/tags/{tag}'],
                dry_run=dry_run)
    remote_script = (
        f'set -euo pipefail; '
        f'git clone {remote_bare} {shlex.quote(remote_repo)}; '
        f'cd {shlex.quote(remote_repo)}; '
        f'git checkout --detach {shlex.quote(commit)}; '
        f'RUSTUP_TOOLCHAIN={RUST_VERSION} CARGO_TARGET_DIR="$HOME/.cache/haps-release-target" cargo build --release --locked --target {shlex.quote(target)}; '
        f'mkdir -p target/{shlex.quote(target)}/release; '
        f'cp "$HOME/.cache/haps-release-target/{target}/release/haps" target/{shlex.quote(target)}/release/haps; '
        f'python3 scripts/release.py package --tag {shlex.quote(tag)} --target {shlex.quote(target)} --output dist'
    )
    try:
        run_checked(['ssh', host, remote_script], dry_run=dry_run)
        archive_name = f'haps-{tag}-{target}.tar.gz'
        run_checked(['scp', f'{host}:{remote_repo}/dist/{archive_name}', str(output / archive_name)],
                    dry_run=dry_run)
    finally:
        run_checked(['ssh', host, f'rm -rf {shlex.quote(remote_repo)}'], dry_run=dry_run)


def build_windows_target_ssh(host, target, tag, commit, output, dry_run=False):
    def powershell(script):
        encoded = base64.b64encode(script.encode('utf-16le')).decode('ascii')
        return f'powershell.exe -NoProfile -EncodedCommand {encoded}'

    remote_bare = 'src/haps.git'
    prepare = (
        '$ErrorActionPreference = "Stop"; '
        'New-Item -ItemType Directory -Force -Path "$HOME\\src" | Out-Null; '
        'if (!(Test-Path "$HOME\\src\\haps.git")) { git init --bare "$HOME\\src\\haps.git"; exit $LASTEXITCODE }'
    )
    run_checked(['ssh', host, powershell(prepare)], dry_run=dry_run)
    run_checked(['git', '-C', str(ROOT), 'push', f'{host}:{remote_bare}',
                 f'{commit}:refs/heads/release-{tag}', f'refs/tags/{tag}:refs/tags/{tag}'],
                dry_run=dry_run)
    work = 'haps-release-' + uuid.uuid4().hex
    ps = (
        f'$ErrorActionPreference = "Stop"; '
        f'$work = Join-Path $HOME "{work}"; '
        f'git clone (Join-Path $HOME "src\\haps.git") $work; '
        f'Set-Location $work; '
        f'git checkout --detach {commit}; '
        f'if ($LASTEXITCODE) {{ throw "checkout failed" }}; '
        f'$env:RUSTUP_TOOLCHAIN = "{RUST_VERSION}"; '
        f'cargo build --release --locked --target {target}; '
        f'if ($LASTEXITCODE) {{ throw "build failed" }}; '
        f'python scripts/release.py package --tag {tag} --target {target} --output dist; exit $LASTEXITCODE'
    )
    cleanup_ps = (
        f'$work = Join-Path $HOME "{work}"; '
        f'if (Test-Path $work) {{ Remove-Item -Recurse -Force $work }}'
    )
    try:
        run_checked(['ssh', host, powershell(ps)],
                    dry_run=dry_run)
        archive_name = f'haps-{tag}-{target}.zip'
        run_checked(['scp', f'{host}:{work}/dist/{archive_name}', str(output / archive_name)],
                    dry_run=dry_run)
    finally:
        run_checked(['ssh', host, powershell(cleanup_ps)],
                    dry_run=dry_run)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--tag', required=True, help='Release tag to build (e.g. v0.1.31)')
    parser.add_argument('--output', type=Path, help='Output staging directory (default: dist/release-<tag>)')
    parser.add_argument('--targets', default='', help=f'Comma-separated subset of targets (default: all 5)')
    parser.add_argument('--linux-builder', choices=['docker', 'ssh'], default='docker',
                        help='Linux builder backend (default: docker; x64 can also use --linux-builder ssh)')
    parser.add_argument('--linux-host', default=os.environ.get('HAPS_LINUX_SSH_HOST', 'ubuntu-dev'),
                        help='SSH host for Linux x64 builds when --linux-builder ssh (default: ubuntu-dev)')
    parser.add_argument('--windows-host', default=os.environ.get('HAPS_WINDOWS_SSH_HOST', 'win11-dev'),
                        help='SSH host for Windows builds (default: win11-dev)')
    parser.add_argument('--allow-dirty', action='store_true', help='Skip clean-checkout check (testing only)')
    parser.add_argument('--skip-index', action='store_true', help='Skip writing release.json/SHA256SUMS/install.sh')
    parser.add_argument('--publish', action='store_true', help='Publish verified assets to Hashtree and Haps')
    parser.add_argument('--expected-root', help='Previously verified releases/haps root CID (required with --publish)')
    parser.add_argument('--expect-listing-head', help='Optional 64-hex Haps listing head to preserve')
    parser.add_argument('--mirror-github', action='store_true',
                        help='With --publish, also mirror the verified assets to GitHub Releases')
    parser.add_argument('--dry-run', action='store_true', help='Print commands without executing builds')
    args = parser.parse_args(argv)

    if args.publish and not args.expected_root:
        parser.error('--publish requires --expected-root <CID>')

    targets = parse_targets(args.targets)
    if args.publish and (args.allow_dirty or args.skip_index or set(targets) != set(TARGETS)):
        parser.error('publication requires clean sources, all five targets and a fresh index')
    commit = validate_tag_and_source(args.tag, allow_dirty=args.allow_dirty)
    output = (args.output or (ROOT / 'dist' / f'release-{args.tag}')).resolve()
    if not args.dry_run:
        output.mkdir(parents=True, exist_ok=True)

    print(f'Local Haps release build: tag={args.tag} commit={commit} targets={",".join(targets)}', flush=True)

    # Check the immutable helpers and public source before starting any builders.
    machine = {'arm64': 'aarch64', 'amd64': 'x86_64'}.get(platform.machine().lower(), platform.machine())
    suffix = {'darwin': 'apple-darwin', 'linux': 'unknown-linux-gnu', 'win32': 'pc-windows-msvc'}[sys.platform]
    helpers = ROOT / 'work' / 'release-helpers' / f'{machine}-{suffix}'
    run_checked([sys.executable, 'scripts/bundle.py'], dry_run=args.dry_run)
    run_checked([sys.executable, 'scripts/bundle.py', '--target', f'{machine}-{suffix}',
                 '--destination', str(helpers)], dry_run=args.dry_run)
    run_checked([sys.executable, 'scripts/verify-public-source.py', '--commit', commit,
                 '--helpers', str(helpers / 'libexec')], dry_run=args.dry_run)

    # Run independent host lanes concurrently: local macOS targets sequentially on Mac,
    # Linux targets via Docker/SSH, and Windows via SSH in parallel.
    lanes = []
    macos_selected = [t for t in targets if t in MACOS_TARGETS]
    linux_selected = [t for t in targets if t in LINUX_TARGETS]
    windows_selected = [t for t in targets if t in WINDOWS_TARGETS]

    def run_macos_lane():
        for target in macos_selected:
            build_macos_target(target, args.tag, output, dry_run=args.dry_run)

    def run_linux_lane():
        for target in linux_selected:
            if args.linux_builder == 'ssh' and target == 'x86_64-unknown-linux-gnu':
                build_linux_target_ssh(args.linux_host, target, args.tag, commit, output, dry_run=args.dry_run)
            else:
                build_linux_target_docker(target, args.tag, commit, output, dry_run=args.dry_run)

    def run_windows_lane():
        for target in windows_selected:
            build_windows_target_ssh(args.windows_host, target, args.tag, commit, output, dry_run=args.dry_run)

    if macos_selected:
        lanes.append(('macos', run_macos_lane))
    if linux_selected:
        lanes.append(('linux', run_linux_lane))
    if windows_selected:
        lanes.append(('windows', run_windows_lane))

    if args.dry_run or len(lanes) <= 1:
        for _, fn in lanes:
            fn()
    else:
        with concurrent.futures.ThreadPoolExecutor(max_workers=len(lanes)) as pool:
            futures = {pool.submit(fn): name for name, fn in lanes}
            for future in concurrent.futures.as_completed(futures):
                future.result()

    if not args.skip_index and set(targets) == set(TARGETS):
        if args.dry_run:
            print(f'$ python3 scripts/release.py index --tag {args.tag} --commit {commit} --output {output}')
        else:
            write_release_index(args.tag, commit, output)
            print(f'Indexed complete 5-platform release in {output}', flush=True)

    if args.publish:
        pub_cmd = [
            sys.executable, str(ROOT / 'scripts/publish-hashtree-release.py'),
            '--tag', args.tag,
            '--asset-dir', str(output),
            '--expected-root', args.expected_root,
        ]
        if args.expect_listing_head:
            pub_cmd.extend(['--expect-listing-head', args.expect_listing_head])
        if args.mirror_github:
            pub_cmd.append('--mirror-github')
        run_checked(pub_cmd, dry_run=args.dry_run)
    else:
        print(
            f'Next: python3 scripts/publish-hashtree-release.py --tag {args.tag} '
            f'--asset-dir {shlex.quote(str(output))} --expected-root <CID>',
            flush=True,
        )


if __name__ == '__main__':
    main()
