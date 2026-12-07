#!/usr/bin/env python3
"""Publish verified Haps release assets to Hashtree and Haps while preserving history.

Requires htree release publish with --expected-root support. A failed network
lookup must never turn an existing release directory into a new empty tree.
Supports local --asset-dir (zero GitHub dependency) and optional --mirror-github.
"""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

from release import TARGETS, digest


def verify_release_write_route():
    policy = Path.home() / '.config/haps/release-write-servers.json'
    try:
        expected = json.loads(policy.read_text())
    except FileNotFoundError:
        if policy.is_symlink():
            raise SystemExit('Release write route policy points to a missing file')
        return
    except (OSError, ValueError) as error:
        raise SystemExit(f'Cannot read release write route policy: {error}') from error
    try:
        import tomllib
    except ImportError:
        raise SystemExit('The release write route check requires Python 3.11 or newer')

    profile = Path(os.environ.get('HTREE_CONFIG_DIR', Path.home() / '.hashtree'))
    try:
        with (profile / 'config.toml').open('rb') as stream:
            blossom = tomllib.load(stream).get('blossom', {})
    except (OSError, ValueError) as error:
        raise SystemExit(f'Cannot verify release write route: {error}') from error
    if not isinstance(expected, list) or not expected or not all(isinstance(s, str) and s for s in expected):
        raise SystemExit('Release write route policy must list the approved write servers')
    # htree adds legacy servers to the writer set and falls back to public defaults
    # when write_servers is omitted or the effective writer set is empty.
    if (not isinstance(blossom, dict) or blossom.get('enabled', True) is not True
            or blossom.get('servers', []) != [] or blossom.get('write_servers') != expected):
        raise SystemExit('Release write route differs from the approved write servers')


parser = argparse.ArgumentParser()
parser.add_argument('--tag', required=True)
parser.add_argument('--expected-root', required=True,
                    help='Previously verified immutable releases/haps directory CID; preserves release history')
parser.add_argument('--asset-dir', type=Path,
                    help='Local staged directory containing all five platform archives, release.json, SHA256SUMS, and install.sh (no GitHub required)')
parser.add_argument('--mirror-github', action='store_true',
                    help='Optionally mirror the exact verified assets to GitHub Releases after Hashtree/Haps publication')
parser.add_argument('--github-repo', default='mmalmi/haps',
                    help='GitHub repository for optional --mirror-github or legacy download fallback (default: mmalmi/haps)')
parser.add_argument('--expect-listing-head', help='Current signed Haps package head (64 hex digits)')
args = parser.parse_args()
tag = args.tag
if not re.fullmatch(r'v\d+\.\d+\.\d+', tag):
    parser.error('expected a stable vX.Y.Z tag')
if args.expect_listing_head and not re.fullmatch('[0-9a-f]{64}', args.expect_listing_head):
    parser.error('expected a 64-digit lowercase hex listing event ID')
if args.asset_dir is not None and not args.asset_dir.is_dir():
    parser.error(f'asset directory does not exist: {args.asset_dir}')
verify_release_write_route()
help_text = subprocess.check_output(['htree', 'release', 'publish', '--help'], text=True)
if '--expected-root' not in help_text:
    raise SystemExit('Update htree to a build supporting release publish --expected-root. '
                     'Publication stopped before upload to protect existing releases.')
haps_help = subprocess.check_output(['haps', 'import-release', '--help'], text=True)
if '--publish-source' not in haps_help:
    raise SystemExit('Update haps to support import-release --publish-source before publishing release assets.')
if '--expect-listing-head' not in haps_help:
    raise SystemExit('Update the Haps publisher to preserve the current signed package listing.')
commit = subprocess.check_output(['git', 'rev-parse', f'{tag}^{{commit}}'], text=True).strip()
with tempfile.TemporaryDirectory(prefix='haps-release-') as temp:
    root = Path(temp)
    assets = root / 'assets'
    assets.mkdir()
    if args.asset_dir is not None:
        for entry in sorted(args.asset_dir.iterdir()):
            if entry.is_symlink() or not entry.is_file():
                raise SystemExit(f'Unexpected non-regular entry in asset directory: {entry.name}')
            shutil.copyfile(entry, assets / entry.name)
    else:
        subprocess.run(['gh', 'release', 'download', tag, '--repo', args.github_repo, '--dir', str(assets)], check=True)
    manifest = json.loads((assets / 'release.json').read_text())
    if manifest['tag'] != tag or manifest['commit'] != commit or manifest['version'] != tag[1:]:
        raise SystemExit('Release manifest does not match the local tag')
    expected_names = {f'haps-{tag}-{t}{".zip" if "windows" in t else ".tar.gz"}' for t in TARGETS}
    if {a['name'] for a in manifest['assets']} != expected_names or len(manifest['assets']) != len(TARGETS):
        raise SystemExit('Release is missing a platform or contains unexpected archives')
    checksums = ''
    for asset in manifest['assets']:
        archive = assets / asset['name']
        if archive.stat().st_size != asset['size'] or digest(archive) != asset['sha256']:
            raise SystemExit(f'Invalid release asset: {asset["name"]}')
        checksums += f'{asset["sha256"]}  {asset["name"]}\n'
    if (assets / 'SHA256SUMS').read_text() != checksums:
        raise SystemExit('Checksums disagree with release manifest')
    tagged_installer = subprocess.check_output(['git', 'show', f'{tag}:website/public/install.sh'])
    if (assets / 'install.sh').read_bytes() != tagged_installer:
        raise SystemExit('Installer differs from tagged source')
    if {p.name for p in assets.iterdir()} != expected_names | {'release.json', 'SHA256SUMS', 'install.sh'}:
        raise SystemExit('Unexpected release files')
    shutil.copyfile(assets / 'release.json', root / 'release.json')
    (root / 'version.txt').write_text(tag + '\n')
    haps_args = ['haps', 'import-release', str(root), '--config', str(Path(__file__).resolve().parents[1] / 'haps-release.json'), '--tag', tag]
    subprocess.run([*haps_args, '--check'], check=True)
    public_env = dict(os.environ, HTREE_PREFER_LOCAL_DAEMON='false', HTREE_LOCAL_DAEMON_ONLY='false')
    public_env.pop('NOSTR_RELAYS', None)
    verify_release_write_route()
    subprocess.run([*haps_args, '--publish-source'], check=True, env=public_env)
    output = subprocess.check_output(['htree', 'add', str(root), '--no-ignore'], text=True)
    match = re.search(r'^\s*url:\s*(nhash1\w+)\s*$', output, re.M)
    if not match:
        raise SystemExit('htree did not return a release directory hash')
    print('Verified all five platform archives; publishing the same bytes to Hashtree.', flush=True)
    verify_release_write_route()
    subprocess.run(['htree', 'release', 'publish', 'releases/haps', tag, match[1],
                    '--expected-root', args.expected_root], check=True)
    # Local storage acknowledgements do not establish public discovery.
    verify_release_write_route()
    pin = ['--expect-listing-head', args.expect_listing_head] if args.expect_listing_head else []
    subprocess.run([*haps_args, *pin, '--publish'], check=True, env=public_env)
    if args.mirror_github:
        notes = (
            f'Haps bundles for macOS, Linux, and Windows, including checksum-pinned htree and '
            f'git-remote-htree helpers.\n\nBuilt from commit {commit} and tested on each target '
            f'platform. SHA256SUMS covers all binary archives.\n\nInstallation: https://haps.iris.to/install/\n'
        )
        notes_file = root / 'release-notes.txt'
        notes_file.write_text(notes)
        upload_files = sorted(str(p) for p in assets.iterdir())
        existing = subprocess.run(['gh', 'release', 'view', tag, '--repo', args.github_repo],
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        if existing.returncode == 0:
            subprocess.run(['gh', 'release', 'upload', tag, *upload_files, '--repo', args.github_repo, '--clobber'],
                           check=True)
        else:
            subprocess.run(['gh', 'release', 'create', tag, *upload_files, '--repo', args.github_repo,
                            '--verify-tag', '--title', f'Haps {tag}', '--notes-file', str(notes_file)],
                           check=True)
