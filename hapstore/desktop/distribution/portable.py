#!/usr/bin/env python3
"""Build a relocatable Windows or GNU/Linux Hapstore download with a private runtime."""
import argparse
import contextlib
import gzip
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import struct
import subprocess
import sys
import tarfile
import tempfile
import zipfile

from runtime import HERE, LOCK, install_runtime

sys.path.insert(0, str(HERE.parent))
from create_launcher import desktop_arg, linux_entry

ROOT = HERE.parents[2]
TARGETS = [target for target in LOCK['assets'] if 'linux' in target or 'windows' in target]
MINGW = {'gcc': '16.2.0', 'ld': '2.47.20260726', 'windres': '2.47.20260726'}
LINUX_LAUNCHER = '''#!/bin/sh
root=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd -P) || exit 1
exec "$root/runtime/bin/python3.13" -B -I "$root/hapstore.py" --haps "$root/haps"
'''


def digest(path):
    with path.open('rb') as file:
        return hashlib.file_digest(file, 'sha256').hexdigest()


def cli_members(target):
    ext = '.exe' if 'windows' in target else ''
    return {'haps' + ext: 0o755, 'libexec/htree' + ext: 0o755,
            'libexec/git-remote-htree' + ext: 0o755,
            'bundle.json': 0o644, 'libexec/hashtree-LICENSE': 0o644}


def cli_release(archive, manifest, target, version, commit):
    if not manifest or not version or not re.fullmatch('[a-f0-9]{40}', commit or ''):
        raise ValueError('Archives require a tagged release manifest, version and full CLI commit')
    release = json.loads(manifest.read_bytes())
    extension = '.zip' if 'windows' in target else '.tar.gz'
    name = f'haps-v{version}-{target}{extension}'
    if (release.get('schema'), release.get('tag'), release.get('version'), release.get('commit')) != (
            'haps.binary-release.v1', f'v{version}', version, commit):
        raise ValueError('CLI manifest does not match the selected release and source')
    matches = [a for a in release['assets'] if a['name'] == name and a['target'] == target]
    if len(matches) != 1 or archive.stat().st_size != matches[0]['size'] or digest(archive) != matches[0]['sha256']:
        raise ValueError('CLI archive does not match the selected target in the tagged manifest')
    return {'tag': release['tag'], 'commit': commit, 'asset': matches[0]}


def copy_cli(source, target, destination):
    files = cli_members(target)
    with contextlib.ExitStack() as stack:
        if source.is_dir():
            def read(name):
                path = source / name
                if path.is_symlink() or not path.is_file() or not path.resolve().is_relative_to(source.resolve()):
                    raise ValueError(f'Unexpected file in CLI input: {name}')
                return path.open('rb')
        elif 'windows' in target:
            archive = stack.enter_context(zipfile.ZipFile(source))
            if len(archive.namelist()) != len(set(archive.namelist())):
                raise ValueError('Duplicate files in the CLI archive')

            def read(name):
                member = archive.getinfo(name)
                if member.is_dir() or stat.S_ISLNK(member.external_attr >> 16):
                    raise ValueError(f'Unexpected CLI member: {name}')
                return archive.open(member)
        else:
            archive = stack.enter_context(tarfile.open(source, 'r:gz'))
            if len(archive.getnames()) != len(set(archive.getnames())):
                raise ValueError('Duplicate files in the CLI archive')

            def read(name):
                member = archive.getmember(name)
                if not member.isfile():
                    raise ValueError(f'Unexpected CLI member: {name}')
                return archive.extractfile(member)
        for name, mode in files.items():
            dest = destination / name
            dest.parent.mkdir(parents=True, exist_ok=True)
            with read(name) as original, dest.open('xb') as copy:
                shutil.copyfileobj(original, copy)
            dest.chmod(mode)


def windows_launcher(destination, tools):
    prefix = 'x86_64-w64-mingw32-'
    for tool, version in MINGW.items():
        cmd = [prefix + tool, '-dumpfullversion' if tool == 'gcc' else '--version']
        found = subprocess.check_output(cmd, text=True).splitlines()[0].split()[-1]
        if found != version:
            raise ValueError(f'Expected {tool} {version}, found {found}')
    icon = (HERE.parent / 'iris-app-store.png').read_bytes()
    (tools / 'Hapstore.ico').write_bytes(
        struct.pack('<HHHBBBBHHII', 0, 1, 1, 0, 0, 0, 0, 1, 32, len(icon), 22) + icon)
    (tools / 'Hapstore.rc').write_text('1 ICON "Hapstore.ico"\n', encoding='ascii')
    subprocess.run([prefix + 'windres', '-i', 'Hapstore.rc', '-o', 'icon.o'], cwd=tools, check=True)
    subprocess.run([prefix + 'gcc', '-std=c11', '-Os', '-s', '-nostdlib', '-ffreestanding', '-mwindows',
                    '-Wl,--entry=HapstoreMain',
                    '-Wl,--no-insert-timestamp', '-o', str(destination), str(HERE / 'windows.c'),
                    'icon.o', '-lkernel32', '-luser32'], cwd=tools, check=True)
    if digest(destination) != '5472f1271935b8de2416d8dde4e3a4115a048b578f420c9a90977b12c3352806':
        raise ValueError('Windows launcher differs from the reviewed build')


def linux_launcher(stage):
    launcher = stage / 'iris-app-store'
    launcher.write_text(LINUX_LAUNCHER, encoding='utf-8')
    launcher.chmod(0o755)
    script = 'case "$1" in /*) exec "$(dirname -- "$1")/iris-app-store";; esac; exit 1'
    linux_entry(stage, '/bin/sh -c ' + desktop_arg(script) + ' Hapstore %k --', 'system-software-install')


def archive_app(stage, destination, windows):
    paths = sorted(stage.rglob('*'), key=lambda p: p.relative_to(stage).as_posix())
    if windows:
        with zipfile.ZipFile(destination, 'w', compression=zipfile.ZIP_DEFLATED) as archive:
            for path in paths:
                if path.is_dir():
                    continue
                info = zipfile.ZipInfo('Iris App Store/' + path.relative_to(stage).as_posix())
                info.create_system = 3
                info.external_attr = (stat.S_IFREG | stat.S_IMODE(path.stat().st_mode)) << 16
                info.compress_type = zipfile.ZIP_DEFLATED
                with path.open('rb') as original, archive.open(info, 'w') as stored:
                    shutil.copyfileobj(original, stored)
    else:
        with destination.open('wb') as file, gzip.GzipFile(filename='', fileobj=file, mode='wb',
                                                           compresslevel=6, mtime=0) as compressed:
            with tarfile.open(fileobj=compressed, mode='w|', format=tarfile.PAX_FORMAT) as archive:
                for path in [stage, *paths]:
                    info = archive.gettarinfo(str(path), arcname=str(path.relative_to(stage.parent)))
                    info.uid = info.gid = info.mtime = 0
                    info.uname = info.gname = ''
                    if info.isdir():
                        info.mode = 0o755
                    with (path.open('rb') if info.isfile() else contextlib.nullcontext()) as stream:
                        archive.addfile(info, stream)


def build(args):
    windows = 'windows' in args.target
    if not args.input.is_dir():
        cli = cli_release(args.input, args.manifest, args.target, args.version, args.commit)
    else:
        if args.manifest or args.version or args.commit:
            raise ValueError('Provide the tagged archive to build a verified release')
        cli = {'development': 'Locally supplied CLI directory'}
    args.output.mkdir(parents=True, exist_ok=True)
    destination = args.output.resolve() / ('Iris-App-Store.zip' if windows else 'Iris-App-Store.tar.gz')
    if destination.exists():
        raise FileExistsError(destination)
    with tempfile.TemporaryDirectory(dir=args.work) as temp, tempfile.TemporaryDirectory(dir=args.output) as out:
        work = Path(temp).resolve()
        if not windows:
            probe = work / 'case-probe'
            probe.touch()
            if (work / 'CASE-PROBE').exists():
                raise ValueError('The GNU/Linux runtime requires case-sensitive staging. Use --work on a Linux filesystem.')
        stage = work / 'Iris App Store'
        stage.mkdir()
        copy_cli(args.input, args.target, stage)
        shutil.copyfile(HERE.parent / 'hapstore.py', stage / 'hapstore.py')
        shutil.copyfile(ROOT / 'LICENSE', stage / 'LICENSE')
        install_runtime(args.target, stage / 'runtime', args.cache)
        if windows:
            windows_launcher(stage / 'Iris App Store.exe', work)
        else:
            linux_launcher(stage)
        provenance = {'cli': cli, 'runtime': LOCK['assets'][args.target]}
        if windows:
            provenance['launcher_compiler'] = MINGW
        (stage / 'provenance.json').write_text(json.dumps(provenance, indent=2) + '\n', encoding='utf-8')
        artifact = Path(out) / destination.name
        archive_app(stage, artifact, windows)
        artifact.rename(destination)
    return destination


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--target', required=True, choices=TARGETS)
    parser.add_argument('--input', required=True, type=Path, help='Tagged Haps archive or development-only directory')
    parser.add_argument('--manifest', type=Path, help='Accepted release.json for the tagged CLI archive')
    parser.add_argument('--version', help='Accepted CLI version, e.g. 0.1.30')
    parser.add_argument('--commit', help='Accepted full CLI source commit')
    parser.add_argument('--cache', required=True, type=Path)
    parser.add_argument('--output', required=True, type=Path, help='Directory for the finished download')
    parser.add_argument('--work', type=Path, help='Temporary working directory on a case-sensitive filesystem for Linux')
    args = parser.parse_args()
    output = build(args)
    print(f'{digest(output)}  {output}')


if __name__ == '__main__':
    main()
