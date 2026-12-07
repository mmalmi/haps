"""Include unchanged, checksum-pinned Hashtree release executables."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import urllib.error
import urllib.request
import zipfile

ROOT = Path(__file__).resolve().parent
sys.path.insert(0, str(ROOT.parent / 'hapstore' / 'desktop'))
from create_launcher import portable

MAX_ARCHIVE_BYTES = 256 * 1024 * 1024
DEFAULT_HASHTREE_RELEASE_BASE = (
    'https://upload.iris.to/npub1xdhnr9mrv47kkrn95k6cwecearydeh8e895990n3acntwvmgk2dsdeeycm'
    '/releases%2Fhashtree'
)


def hashtree_release_base():
    return os.environ.get('HAPS_HASHTREE_RELEASE_BASE', DEFAULT_HASHTREE_RELEASE_BASE).rstrip('/')


def check_release():
    """Fail before building if companions are not publicly downloadable."""
    lock = json.loads((ROOT / 'hashtree-bundle.json').read_text())
    tag = lock['tag']
    htree_url = f'{hashtree_release_base()}/{tag}/release.json'
    try:
        request = urllib.request.Request(htree_url, headers={'User-Agent': 'haps-release'})
        with urllib.request.urlopen(request, timeout=30) as response:
            release = json.load(response)
        assert release['tag'] == tag
        assert not release.get('draft') and not release.get('prerelease')
        assets = {asset['name']: asset for asset in release['assets']}
        for asset in lock['assets'].values():
            assert assets[asset['name']]['sha256'] == asset['sha256']
        print(f'All five pinned Hashtree {tag} assets are published on Hashtree')
        return
    except (urllib.error.URLError, OSError):
        pass
    url = f'https://api.github.com/repos/mmalmi/hashtree/releases/tags/{tag}'
    request = urllib.request.Request(url, headers={'User-Agent': 'haps-release'})
    with urllib.request.urlopen(request, timeout=30) as response:
        release = json.load(response)
    assert release['tag_name'] == tag
    assert not release['draft'] and not release['prerelease']
    assets = {asset['name']: asset for asset in release['assets']}
    for asset in lock['assets'].values():
        assert assets[asset['name']]['digest'] == 'sha256:' + asset['sha256']
    print(f'All five pinned Hashtree {tag} assets are published')


def download_verified_archive(urls, archive, expected_sha256, cache):
    last_network_error = None
    for url in urls:
        temporary = None
        try:
            with tempfile.NamedTemporaryFile(dir=cache, delete=False) as output:
                temporary = Path(output.name)
                digest = hashlib.sha256()
                total = 0
                request = urllib.request.Request(url, headers={'User-Agent': 'haps-release'})
                with urllib.request.urlopen(request, timeout=120) as response:
                    while chunk := response.read(1024 * 1024):
                        total += len(chunk)
                        if total > MAX_ARCHIVE_BYTES:
                            raise ValueError('Hashtree archive exceeds download size limit')
                        digest.update(chunk)
                        output.write(chunk)
            if digest.hexdigest() != expected_sha256:
                raise ValueError('Hashtree archive checksum mismatch')
            temporary.replace(archive)
            return
        except urllib.error.URLError as error:
            last_network_error = error
        finally:
            if temporary is not None:
                temporary.unlink(missing_ok=True)
    if last_network_error is not None:
        raise last_network_error


def verify_macho_x86_64(path):
    """Verify a cross-packaged macOS x86_64 binary header when host cannot execute it."""
    header = Path(path).read_bytes()[:16]
    if len(header) < 16:
        raise ValueError(f'Binary too small to be a Mach-O executable: {path}')
    magic, cputype, _cpusubtype, filetype = struct.unpack('<IIII', header)
    if magic != 0xFEEDFACF or cputype != 0x01000007 or filetype != 2:
        raise ValueError(f'Expected 64-bit x86_64 Mach-O executable: {path}')


def is_macos_x64_cross_host(target):
    return (
        target == 'x86_64-apple-darwin'
        and sys.platform == 'darwin'
        and platform.machine() == 'arm64'
    )


def stage_helpers(target, destination, cache, allow_cross=False):
    lock = json.loads((ROOT / 'hashtree-bundle.json').read_text())
    asset = lock['assets'][target]
    cache = cache / lock['tag']
    cache.mkdir(parents=True, exist_ok=True)
    archive = cache / asset['name']
    if not archive.exists():
        urls = [
            f'{hashtree_release_base()}/{lock["tag"]}/assets/{asset["name"]}',
            f'https://github.com/mmalmi/hashtree/releases/download/{lock["tag"]}/{asset["name"]}',
        ]
        download_verified_archive(urls, archive, asset['sha256'], cache)
    if archive.stat().st_size > MAX_ARCHIVE_BYTES or hashlib.sha256(archive.read_bytes()).hexdigest() != asset['sha256']:
        raise ValueError('Hashtree archive checksum mismatch')
    suffix = '.exe' if 'windows' in target else ''
    destination.mkdir(parents=True, exist_ok=True)
    for tool in ['htree', 'git-remote-htree']:
        name = tool + suffix
        member = 'hashtree/' + name
        if archive.suffix == '.zip':
            with zipfile.ZipFile(archive) as bundle:
                info = bundle.getinfo(member)
                if info.is_dir() or (info.external_attr >> 16) & 0o170000 == 0o120000:
                    raise ValueError('Helper must be a regular file')
                data = bundle.read(member)
        else:
            with tarfile.open(archive) as bundle:
                info = bundle.getmember(member)
                if not info.isfile():
                    raise ValueError('Helper must be a regular file')
                data = bundle.extractfile(info).read()
        if tool == 'git-remote-htree' and hashlib.sha256(data).hexdigest() != asset['git_remote_htree_sha256']:
            raise ValueError('Git publisher helper checksum mismatch')
        (destination / name).write_bytes(data)
        (destination / name).chmod(0o755)
    htree = destination / ('htree' + suffix)
    git_helper = destination / ('git-remote-htree' + suffix)
    try:
        version = subprocess.check_output([str(htree), '--version'], text=True).strip()
    except OSError as error:
        if not (allow_cross and error.errno == 86 and is_macos_x64_cross_host(target)):
            raise
        verify_macho_x86_64(htree)
        verify_macho_x86_64(git_helper)
    else:
        assert version == 'htree ' + lock['tag'][1:], version
        helper = subprocess.run([str(git_helper)], capture_output=True, text=True)
        assert helper.returncode != 0 and 'Usage: git-remote-htree' in helper.stderr
    shutil.copyfile(ROOT / 'hashtree-LICENSE', destination / 'hashtree-LICENSE')
    return {'hashtree': lock['tag'], 'archive_sha256': asset['sha256']}

def stage_bundle(target, destination, cache, allow_cross=False):
    if allow_cross:
        metadata = stage_helpers(target, destination / 'libexec', cache, allow_cross=True)
    else:
        metadata = stage_helpers(target, destination / 'libexec', cache)
    (destination / 'bundle.json').write_text(json.dumps(metadata, indent=2) + '\n')

def stage_desktop(target, destination):
    # A repeated audit may reuse target/. Only unpack the generated launcher files.
    destination.mkdir(parents=True, exist_ok=True)
    if destination.is_symlink():
        raise ValueError('Desktop staging directory cannot be a symlink')
    with tempfile.TemporaryDirectory() as temp:
        stage = Path(temp)
        portable(stage, target)
        for existing in destination.rglob('*'):
            if existing.is_symlink() or not (stage / existing.relative_to(destination)).exists():
                raise ValueError(f'Unexpected file in desktop staging directory: {existing.name}')
        shutil.copytree(stage, destination, dirs_exist_ok=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--target')
    parser.add_argument('--destination', type=Path)
    parser.add_argument('--desktop', type=Path, help='Stage the matching portable desktop launcher here')
    parser.add_argument('--cache', type=Path, default=Path('work/hashtree-bundle'))
    args = parser.parse_args()
    if args.target or args.destination:
        if not args.target or not args.destination:
            parser.error('--target and --destination must be supplied together')
        stage_bundle(args.target, args.destination, args.cache)
        if args.desktop:
            stage_desktop(args.target, args.desktop)
    else:
        check_release()
