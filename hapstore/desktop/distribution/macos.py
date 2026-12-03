#!/usr/bin/env python3
"""Build a relocatable Iris App Store.app and its Developer ID signed, notarized disk image."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile

from runtime import install_runtime
from macos_smoke import smoke

HERE = Path(__file__).resolve().parent
TARGET = 'aarch64-apple-darwin'
HELPERS = {'haps', 'libexec/htree', 'libexec/git-remote-htree'}
AUXILIARY = {'bundle.json', 'libexec/hashtree-LICENSE'}
MACHO = {bytes.fromhex(m) for m in ('cffaedfe', 'cefaedfe', 'feedfacf', 'feedface',
                                    'cafebabe', 'bebafeca', 'cafebabf', 'bfbafeca')}


def digest(path):
    with path.open('rb') as file:
        return hashlib.file_digest(file, 'sha256').hexdigest()


def build_input_hashes():
    files = [HERE / name for name in ('macos.py', 'macos_launcher.m', 'macos_smoke.py', 'runtime.py', 'runtime-lock.json',
                                       'LICENSE.zlib-ng.txt')]
    files.extend([HERE.parent / 'iris-app-store.png', HERE.parent / 'hapstore.py', HERE.parents[2] / 'LICENSE',
                  HERE.parents[2] / 'scripts/hashtree-bundle.json'])
    return {path.name: digest(path) for path in files}


def verified_cli(archive, manifest, target, version, commit, dest):
    name = f'haps-v{version}-{target}.tar.gz'
    head = json.loads(manifest.read_bytes())
    if (head.get('schema'), head.get('tag'), head.get('commit'), head.get('version')) != (
            'haps.binary-release.v1', f'v{version}', commit, version):
        raise ValueError('CLI manifest does not match the selected release and source')
    matches = [a for a in head['assets'] if a['name'] == name and a['target'] == target]
    if len(matches) != 1 or archive.stat().st_size != matches[0]['size'] or digest(archive) != matches[0]['sha256']:
        raise ValueError('CLI archive does not match the selected platform in the manifest')
    required = HELPERS | AUXILIARY
    with tarfile.open(archive, 'r:gz') as tar:
        members = tar.getmembers()
        names = {m.name for m in members}
        if (len(names) != len(members) or names != required | {'Hapstore.command'}
                or any(not m.isfile() for m in members)):
            raise ValueError('Unexpected CLI archive layout')
        for item in members:
            if item.name not in required:
                continue
            if item.size <= 0 or item.size > 200 * 1024**2:
                raise ValueError('Unexpected CLI member size')
            path = dest / item.name
            path.parent.mkdir(parents=True, exist_ok=True)
            with tar.extractfile(item) as source, path.open('xb') as out:
                shutil.copyfileobj(source, out)
            path.chmod(0o755 if item.name in HELPERS else 0o644)
    return matches[0]['sha256']


def capture(args):
    return subprocess.check_output(args, text=True, stderr=subprocess.STDOUT).strip()


def check_arch(binary, arch):
    if arch not in capture(['lipo', '-archs', binary]).split():
        raise ValueError(f'Wrong architecture for {binary.name}')


def build_app(app, args):
    contents = app / 'Contents'
    binary = contents / 'MacOS/Hapstore'
    resources = contents / 'Resources'
    helpers = contents / 'Helpers'
    binary.parent.mkdir(parents=True)
    resources.mkdir()
    shutil.copyfile(HERE.parent / 'hapstore.py', resources / 'hapstore.py')
    arch = 'arm64'
    input_hash = verified_cli(args.archive, args.manifest, args.target, args.haps_version,
                              args.source_commit, helpers)
    for path in HELPERS:
        check_arch(helpers / path, arch)
    if capture([helpers / 'haps', '--version']) != f'haps {args.haps_version}' or capture([helpers / 'haps', 'target']) != args.target:
        raise ValueError('CLI version or platform differs from its manifest')
    lock = json.loads((HERE.parents[2] / 'scripts/hashtree-bundle.json').read_bytes())
    asset = lock['assets'][args.target]
    if (json.loads((helpers / 'bundle.json').read_bytes()) != {'hashtree': lock['tag'], 'archive_sha256': asset['sha256']}
            or digest(helpers / 'libexec/git-remote-htree') != asset['git_remote_htree_sha256']):
        raise ValueError('CLI helpers differ from the tagged companion pins')
    # Apple treats entries inside Contents/Helpers as nested code. Keep only
    # signed executables there and put their accompanying data in Resources.
    for tool in ('htree', 'git-remote-htree'):
        (helpers / 'libexec' / tool).rename(helpers / tool)
    (helpers / 'libexec/hashtree-LICENSE').rename(resources / 'hashtree-LICENSE')
    (helpers / 'bundle.json').rename(resources / 'bundle.json')
    (helpers / 'libexec').rmdir()
    runtime = install_runtime(args.target, resources / 'python', args.cache)
    python = runtime / 'bin/python3.13'
    check_arch(python, arch)
    # -I ignores PYTHONDONTWRITEBYTECODE. The signed bundle must stay sealed
    # even when the user can write to their copy in Applications.
    runner = resources / 'hapstore-python'
    runner.write_bytes(b'#!/bin/sh\nexec "$(dirname "$0")/python/bin/python3.13" -B "$@"\n')
    runner.chmod(0o755)
    shutil.copyfile(HERE.parents[2] / 'LICENSE', resources / 'Haps-LICENSE')
    subprocess.run(['xcrun', '--sdk', 'macosx', 'clang', '-arch', arch, '-mmacosx-version-min=11.0',
                    '-Os', '-Wall', '-Werror', '-fobjc-arc', '-framework', 'AppKit',
                    HERE / 'macos_launcher.m', '-o', binary], check=True)
    check_arch(binary, arch)
    png = (HERE.parent / 'iris-app-store.png').read_bytes()
    (resources / 'Hapstore.icns').write_bytes(
        struct.pack('>4sI4sI', b'icns', len(png) + 16, b'ic08', len(png) + 8) + png)
    (contents / 'Info.plist').write_bytes(plistlib.dumps({
        'CFBundleName': 'Iris App Store', 'CFBundleDisplayName': 'Iris App Store',
        'CFBundleIdentifier': 'to.iris.haps.hapstore', 'CFBundleExecutable': 'Hapstore',
        'CFBundleIconFile': 'Hapstore.icns', 'CFBundlePackageType': 'APPL',
        'CFBundleInfoDictionaryVersion': '6.0', 'CFBundleVersion': args.app_version,
        'CFBundleShortVersionString': args.app_version, 'LSMinimumSystemVersion': '11.0',
        'NSHighResolutionCapable': True,
    }))
    with tempfile.TemporaryDirectory() as isolated:
        env = dict(os.environ, HOME=isolated, HAPS_HOME=isolated, HAPS_NO_DEFAULTS='true')
        env.pop('TCL_LIBRARY', None)
        env.pop('TK_LIBRARY', None)
        probe = ('import pathlib,platform,sys,tkinter as t; r=t.Tk(); r.withdraw(); '
                 'assert platform.machine()==sys.argv[1]; assert t.TkVersion>=8.6; '
                 'assert pathlib.Path(sys.prefix).resolve()==pathlib.Path(sys.argv[2]).resolve(); '
                 'print(platform.machine(),r.tk.call("info","patchlevel")); r.destroy()')
        subprocess.run([runner, '-I', '-c', probe, arch, runtime], env=env, check=True)
    return input_hash


def signing_config():
    identity = os.environ.get('HAPSTORE_MAC_IDENTITY', '')
    team = os.environ.get('HAPSTORE_MAC_TEAM', '')
    if not re.fullmatch(r'[A-Fa-f0-9]{40}', identity) or not re.fullmatch(r'[A-Z0-9]{10}', team):
        raise ValueError('Select the established Developer ID certificate fingerprint and team')
    identities = capture(['security', 'find-identity', '-v', '-p', 'codesigning'])
    if not any(identity.lower() in line.lower() and '"Developer ID Application:' in line
               and f'({team})"' in line for line in identities.splitlines()):
        raise ValueError('Selected Developer ID Application certificate is unavailable for the selected team')
    profile = os.environ.get('HAPSTORE_NOTARY_PROFILE')
    if profile:
        return identity, team, ['--keychain-profile', profile]
    key, issuer, key_id = (os.environ.get(name) for name in
                           ('HAPSTORE_NOTARY_KEY', 'HAPSTORE_NOTARY_ISSUER', 'HAPSTORE_NOTARY_KEY_ID'))
    if not key or not Path(key).is_file() or not issuer or not key_id:
        raise ValueError('Select the existing notarization profile or API credential')
    return identity, team, ['--key', key, '--issuer', issuer, '--key-id', key_id]


def sign_app(app, identity, team):
    sign = ['codesign', '--force', '--timestamp', '--options', 'runtime', '--sign', identity]
    for path in sorted(app.rglob('*')):
        # Signing the principal executable's path invokes outer-bundle signing.
        # Leave it until the private runtime and every helper have been signed.
        if path == app / 'Contents/MacOS/Hapstore' or path.is_symlink() or not path.is_file():
            continue
        with path.open('rb') as f:
            magic = f.read(4)
        if magic in MACHO:
            subprocess.run([*sign, path], check=True)
    for path in sorted(app.rglob('*'), key=lambda p: len(p.parts), reverse=True):
        if path.suffix in ('.framework', '.app', '.xpc') and path.is_dir() and not path.is_symlink():
            subprocess.run([*sign, path], check=True)
    subprocess.run([*sign, app], check=True)
    subprocess.run(['codesign', '--verify', '--deep', '--strict', app], check=True)
    if f'TeamIdentifier={team}' not in capture(['codesign', '-dv', '--verbose=4', app]).splitlines():
        raise ValueError('Signed application team differs from the selected team')


def verify_image(image, team, screenshot):
    with tempfile.TemporaryDirectory() as mount:
        subprocess.run(['hdiutil', 'attach', '-readonly', '-nobrowse', '-mountpoint', mount, image],
                       check=True, stdout=subprocess.DEVNULL)
        try:
            app = Path(mount) / 'Iris App Store.app'
            subprocess.run(['codesign', '--verify', '--deep', '--strict', app], check=True)
            if f'TeamIdentifier={team}' not in capture(['codesign', '-dv', '--verbose=4', app]).splitlines():
                raise ValueError('Mounted app has the wrong signing team')
            subprocess.run(['spctl', '--assess', '--type', 'execute', app], check=True)
            smoke(app, screenshot)
        finally:
            subprocess.run(['hdiutil', 'detach', mount], check=True)


def notary(action, credential):
    # Keep credential paths and ids out of diagnostics.
    result = subprocess.run(['xcrun', 'notarytool', *action, '--output-format', 'json', *credential],
                            capture_output=True, text=True)
    if result.returncode:
        raise RuntimeError(f'Apple notarization {action[0]} failed (exit {result.returncode})')
    return json.loads(result.stdout)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--target', choices=[TARGET], required=True)
    for name in ('archive', 'manifest', 'cache', 'output'):
        parser.add_argument('--' + name, type=Path, required=True)
    parser.add_argument('--source-commit', required=True)
    parser.add_argument('--haps-version', required=True)
    parser.add_argument('--app-version', required=True)
    parser.add_argument('--release', action='store_true', help='Sign, notarize and verify the distribution')
    args = parser.parse_args()
    if sys.platform != 'darwin' or not re.fullmatch(r'[0-9a-f]{40}', args.source_commit):
        parser.error('Build on macOS and specify the full CLI source commit')
    if not all(re.fullmatch(r'\d+\.\d+\.\d+', s) for s in (args.haps_version, args.app_version)):
        parser.error('Specify stable versions')
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    app, dmg = output / 'Iris App Store.app', output / 'Iris-App-Store.dmg'
    if (app if not args.release else dmg).exists():
        parser.error('The output already exists')
    if not args.release:
        with tempfile.TemporaryDirectory(dir=output) as temp:
            staged = Path(temp) / app.name
            build_app(staged, args)
            staged.rename(app)
        return
    identity, team, auth = signing_config()
    pending = output / 'notarization'
    pending.mkdir(exist_ok=True)
    record = pending / 'submission.json'
    image = pending / 'Iris-App-Store.dmg'
    inputs = {'cli_sha256': digest(args.archive), 'manifest_sha256': digest(args.manifest),
              'target': args.target, 'app_version': args.app_version, 'source_commit': args.source_commit,
              'packaging_inputs': build_input_hashes()}
    if record.exists():
        state = json.loads(record.read_text())
        if state['inputs'] != inputs or state['submission_sha256'] != digest(image):
            raise ValueError('Pending submission does not match these inputs')
    else:
        if image.exists():
            raise ValueError('A previous submission is incomplete; inspect the retained disk image before retrying')
        with tempfile.TemporaryDirectory(dir=output) as temp:
            folder = Path(temp)
            staged = folder / app.name
            build_app(staged, args)
            smoke(staged)
            sign_app(staged, identity, team)
            (folder / 'Applications').symlink_to('/Applications', target_is_directory=True)
            subprocess.run(['hdiutil', 'create', '-volname', 'Iris App Store', '-fs', 'HFS+', '-format', 'UDZO',
                            '-srcfolder', folder, image], check=True)
        subprocess.run(['codesign', '--force', '--timestamp', '--sign', identity, image], check=True)
        state = {'inputs': inputs, 'submission_sha256': digest(image),
                 'submission_id': notary(['submit', image], auth)['id']}
        record.write_text(json.dumps(state, indent=2) + '\n')
    result = notary(['wait', state['submission_id'], '--timeout', '45m'], auth)
    if result.get('status') != 'Accepted':
        raise RuntimeError(f'Notarization status: {result.get("status", "unknown")}')
    with tempfile.TemporaryDirectory(dir=output) as temp:
        final = Path(temp) / dmg.name
        shutil.copyfile(image, final)
        for action in ('staple', 'validate'):
            subprocess.run(['xcrun', 'stapler', action, final], check=True)
        subprocess.run(['spctl', '--assess', '--type', 'open', '--context', 'context:primary-signature',
                        final], check=True)
        verify_image(final, team, pending / 'first-launch.png')
        final.rename(dmg)
    print(f'{digest(dmg)}  {args.target}/{dmg.name}')


if __name__ == '__main__':
    main()
