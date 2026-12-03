#!/usr/bin/env python3
"""Wrap the accepted desktop downloads for haps import-release without altering them."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import tarfile
import tempfile


def checksum(stream):
    digest = hashlib.sha256()
    for chunk in iter(lambda: stream.read(1024 * 1024), b''):
        digest.update(chunk)
    return digest.hexdigest()


def filename(target):
    if target.endswith('-apple-darwin'):
        return 'Iris-App-Store.dmg'
    if target.endswith('-windows-msvc'):
        return 'Iris-App-Store.zip'
    if target.endswith('-linux-gnu'):
        return 'Iris-App-Store.tar.gz'
    raise ValueError(f'Unsupported platform {target}')


def stage(inputs, checksums, destination, tag, commit):
    if not re.fullmatch(r'v\d+\.\d+\.\d+', tag) or not re.fullmatch(r'[0-9a-f]{40}', commit):
        raise ValueError('Expected a stable tag and the full source commit used to package the apps')
    mapping = json.loads(Path(__file__).with_name('haps-release.json').read_bytes())
    paths = {p['target'] + '/' + filename(p['target']): p for p in mapping['packages']}
    verified = {}
    for line in checksums.read_text().splitlines():
        match = re.fullmatch(r'([0-9a-f]{64})  (\S+)', line)
        if not match or match[2] not in paths or match[2] in verified:
            raise ValueError('Expected one SHA-256 entry per accepted target and installer')
        verified[match[2]] = match[1]
    if verified.keys() != paths.keys():
        raise ValueError('The checksums must cover all selected desktop targets')
    if destination.exists():
        raise ValueError('The staging directory already exists')
    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=destination.parent) as temp:
        work = Path(temp) / 'release'
        work.mkdir()
        assets = []
        for path, spec in paths.items():
            native = inputs / path
            asset = work / spec['asset'].replace('{tag}', tag)
            with native.open('rb') as stream, tarfile.open(asset, 'x:') as bundle:
                member = tarfile.TarInfo(native.name)
                member.size = native.stat().st_size
                if not 0 < member.size <= 512 * 1024**2:
                    raise ValueError(f'{path} exceeds the browser download limit or is empty')
                bundle.addfile(member, stream)
            # Hash the actual member destined for the Haps manifest, after copying.
            with tarfile.open(asset) as bundle, bundle.extractfile(native.name) as member:
                if checksum(member) != verified[path]:
                    raise ValueError(f'Accepted checksum mismatch for {path}')
            with asset.open('rb') as file:
                sha256 = checksum(file)
            assets.append({'name': asset.name, 'size': asset.stat().st_size, 'sha256': sha256})
        record = {'tag': tag, 'version': tag[1:], 'commit': commit, 'assets': assets}
        (work / 'release.json').write_text(json.dumps(record, indent=2) + '\n')
        work.rename(destination)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('inputs', type=Path, help='accepted downloads under their Rust target names')
    parser.add_argument('checksums', type=Path, help='SHA256SUMS from native acceptance')
    parser.add_argument('destination', type=Path, help='new import-release staging directory')
    parser.add_argument('--tag', required=True)
    parser.add_argument('--commit', required=True)
    args = parser.parse_args()
    try:
        stage(args.inputs, args.checksums, args.destination, args.tag, args.commit)
    except (OSError, ValueError, tarfile.TarError) as error:
        parser.exit(1, f'{error}\n')
