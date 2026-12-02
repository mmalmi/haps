#!/usr/bin/env python3
"""Package, smoke-test, and index tagged Haps binaries without rebuilding them."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile
from bundle import portable, stage_bundle

TARGETS = [
    'x86_64-unknown-linux-gnu', 'aarch64-unknown-linux-gnu',
    'x86_64-apple-darwin', 'aarch64-apple-darwin', 'x86_64-pc-windows-msvc',
]

def digest(path):
    hasher = hashlib.sha256()
    with Path(path).open('rb') as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b''):
            hasher.update(chunk)
    return hasher.hexdigest()

def bump(version, root=Path('.')):
    if not re.fullmatch(r'\d+\.\d+\.\d+', version):
        raise ValueError('expected a stable X.Y.Z version')
    tag = f'v{version}'
    existing = subprocess.run(['git', '-C', str(root), 'rev-parse', '-q', '--verify', f'refs/tags/{tag}'],
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if existing.returncode == 0:
        raise ValueError(f'release tag {tag} already exists')
    updates = [
        (root / 'Cargo.toml', r'(?m)(^\[package\]\nname = "haps"\nversion = ")[^"]+(")'),
        (root / 'haps.toml', r'(?m)(^\[package\]\nname = "haps"\nversion = ")[^"]+(")'),
        (root / 'Cargo.lock', r'(?m)(^name = "haps"\nversion = ")[^"]+(")'),
    ]
    for path, pattern in updates:
        text = path.read_text()
        updated, count = re.subn(pattern, rf'\g<1>{version}\2', text, count=1)
        if count != 1:
            raise ValueError(f'could not locate haps version in {path.name}')
        path.write_text(updated)
    subprocess.run([sys.executable,
                    str(Path(__file__).resolve().with_name('sync-legacy-recipe.py')),
                    '--root', str(root)],
                   cwd=root, check=True)
    print(f'Updated release version to {version} and synchronized haps-build.toml')

def run(binary, home, *args):
    env = dict(os.environ, HAPS_NON_INTERACTIVE='true', HTREE_CONFIG_DIR=str(home / 'htree'))
    env.pop('NOSTR_RELAYS', None)
    return subprocess.check_output([str(binary), '--home', str(home), '--no-defaults', *args], env=env, text=True).strip()

def package(tag, target, output):
    assert target in TARGETS
    version = tag.removeprefix('v')
    name = 'haps.exe' if 'windows' in target else 'haps'
    binary = (Path('target') / target / 'release' / name).resolve()
    assert subprocess.check_output([str(binary), '--version'], text=True).strip() == f'haps {version}'
    assert subprocess.check_output([str(binary), 'target'], text=True).strip() == target
    output.mkdir(parents=True, exist_ok=True)
    archive = output / f'haps-{tag}-{target}{".zip" if "windows" in target else ".tar.gz"}'
    with tempfile.TemporaryDirectory() as temp:
        stage = Path(temp)
        shutil.copyfile(binary, stage / name)
        (stage / name).chmod(0o755)
        stage_bundle(target, stage, Path('work/hashtree-bundle'))
        portable(stage, target)
        files = sorted(p for p in stage.rglob('*') if p.is_file())
        if 'windows' in target:
            with zipfile.ZipFile(archive, 'w', zipfile.ZIP_DEFLATED) as bundle:
                for path in files:
                    bundle.write(path, path.relative_to(stage).as_posix())
        else:
            with tarfile.open(archive, 'w:gz', compresslevel=6) as bundle:
                for path in files:
                    bundle.add(path, arcname=path.relative_to(stage).as_posix())
    # Exercise the archive's bytes through the production signed package flow.
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp)
        payload = root / 'payload'
        payload.mkdir()
        if 'windows' in target:
            with zipfile.ZipFile(archive) as bundle:
                bundle.extractall(payload)
        else:
            with tarfile.open(archive) as bundle:
                bundle.extractall(payload, filter='data')
        extracted = payload / name
        suffix = '.exe' if 'windows' in target else ''
        subprocess.run([str(payload / 'libexec' / ('htree' + suffix)), '--version'], check=True)
        home = root / 'home'
        author = run(extracted, home, 'identity', 'init')
        spec = root / 'haps.toml'
        spec.write_text(f'name="haps-smoke"\nversion="{version}"\ntarget="{target}"\ndescription="Release smoke test"\n[commands]\nhaps="{name}"\n')
        repository = root / 'repository'
        run(extracted, home, 'pack', str(spec), '--payload', str(payload), '--out', str(repository))
        run(extracted, home, 'source', 'add', 'smoke', str(repository), '--author', author)
        # Explicit local test-fixture approval; never published from this offline
        # temporary identity and never presented as a review of the public release.
        run(extracted, home, 'attest', f'{author}/haps-smoke', '--version', version,
            '--audited', '--provenance', 'Local archive smoke fixture; reproducibility unverified',
            '--note', 'Checked the extracted executable version, target, and bundled helper')
        run(extracted, home, 'install', f'{author}/haps-smoke')
        assert run(extracted, home, 'run', 'haps-smoke', '--', '--version') == f'haps {version}'
        installed = Path(run(extracted, home, 'path', f'{author}/haps-smoke'))
        launcher = ('Hapstore.cmd' if 'windows' in target else
                    'Hapstore.app/Contents/MacOS/Hapstore' if 'apple' in target else 'Hapstore.desktop')
        assert (installed / launcher).read_bytes() == (payload / launcher).read_bytes()
        assert 'gui' in subprocess.check_output([str(installed / name), '--help'], text=True).split()
    print(f'Packaged and installed {archive.name}')

def index(tag, commit, output):
    assert re.fullmatch('[0-9a-f]{40}', commit)
    assets = []
    for target in TARGETS:
        name = f'haps-{tag}-{target}{".zip" if "windows" in target else ".tar.gz"}'
        file = output / name
        assets.append({'name': name, 'path': f'assets/{name}', 'target': target, 'size': file.stat().st_size,
                       'sha256': digest(file)})
    (output / 'SHA256SUMS').write_text(''.join(f'{a["sha256"]}  {a["name"]}\n' for a in assets))
    (output / 'release.json').write_text(json.dumps({'schema': 'haps.binary-release.v1', 'tag': tag, 'version': tag[1:], 'commit': commit, 'companions': json.loads(Path('scripts/hashtree-bundle.json').read_text()), 'assets': assets}, indent=2) + '\n')
    shutil.copyfile('website/public/install.sh', output / 'install.sh')

if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('action', choices=['package', 'index', 'bump'])
    parser.add_argument('--tag')
    parser.add_argument('--version')
    parser.add_argument('--target', choices=TARGETS)
    parser.add_argument('--commit')
    parser.add_argument('--output', type=Path, default=Path('dist'))
    args = parser.parse_args()
    if args.action == 'bump':
        if not args.version:
            parser.error('bump requires --version X.Y.Z')
        bump(args.version)
    else:
        assert args.tag and re.fullmatch(r'v\d+\.\d+\.\d+', args.tag), 'invalid release tag'
        if args.action == 'package':
            package(args.tag, args.target, args.output)
        else:
            index(args.tag, args.commit, args.output)
