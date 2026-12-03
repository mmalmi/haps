"""Install the private Python/Tk runtime and its original redistribution notices."""
import contextlib
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import shutil
import subprocess
import sys
import tarfile
import tempfile
import urllib.parse
import urllib.request


HERE = Path(__file__).resolve().parent
LOCK = json.loads((HERE / 'runtime-lock.json').read_text(encoding='utf-8'))
RELEASE = 'https://github.com/astral-sh/python-build-standalone/releases/download/'

# Unused standard-library packages and tools omitted from Hapstore's private runtime.
# Encodings, core I/O, Tkinter, ctypes, hashlib, platform and concurrency stay intact.
PRUNE_STDLIB = frozenset({
    'site-packages', 'ensurepip', 'idlelib', 'pydoc_data', 'pydoc.py',
    'turtledemo', 'turtle.py', 'unittest', 'venv', 'test', 'curses',
    'sqlite3', 'xml', 'xmlrpc', 'http', 'urllib', 'email', 'html',
    'asyncio', 'multiprocessing', 'wsgiref', 'zoneinfo', '_pyrepl',
    'doctest.py', 'pdb.py', 'dbm', '_pydecimal.py', 'decimal.py',
    'ftplib.py', 'imaplib.py', 'poplib.py', 'smtplib.py', 'mailbox.py',
    'pickletools.py', 'cProfile.py', 'profile.py', 'pstats.py', 'trace.py',
    'tracemalloc.py', 'tabnanny.py', 'modulefinder.py', 'zipapp.py',
    'compileall.py', 'code.py', 'codeop.py', 'cmd.py', 'difflib.py',
    'webbrowser.py', 'statistics.py', 'fractions.py', 'colorsys.py',
    'wave.py', 'plistlib.py', 'tomllib', 'csv.py', 'configparser.py',
    'mimetypes.py', 'socketserver.py', 'ssl.py',
})

# Windows runtime extensions required by Hapstore (Tk, built-in _sha2, threading) and acceptance tests (ctypes).
WINDOWS_KEEP_DLLS = frozenset({
    '_tkinter.pyd', 'tcl86t.dll', 'tk86t.dll', 'zlib1.dll',
    '_ctypes.pyd', 'libffi-8.dll', '_queue.pyd', '_socket.pyd', 'select.pyd',
})


def keep_runtime_path(relative, target):
    """Retain only files needed by Hapstore's private Tk interpreter."""
    parts = relative.parts
    if not parts:
        return True
    if '__pycache__' in parts or parts[-1].endswith(('.pyc', '.pyo')):
        return False
    top = parts[0]
    if top in ('include', 'share', 'libs', 'Scripts'):
        return False
    if 'windows' in target:
        if top == 'DLLs' and len(parts) > 1:
            return parts[1] in WINDOWS_KEEP_DLLS
        if top == 'Lib' and len(parts) > 1:
            if parts[1] in PRUNE_STDLIB:
                return False
            if parts[1] == 'tkinter' and len(parts) > 2 and parts[2] in ('tix.py', 'test'):
                return False
        if top == 'tcl' and len(parts) > 1:
            sub = parts[1]
            if sub.startswith(('tix', 'dde', 'reg')) or sub == 'nmake' or sub.endswith('.lib'):
                return False
            if sub == 'tcl8.6' and len(parts) > 2 and parts[2] in ('tzdata', 'msgs', 'opt0.4'):
                return False
            if sub == 'tk8.6' and len(parts) > 2 and parts[2] in ('demos', 'msgs', 'images'):
                return False
            if sub == 'tcl8' and len(parts) > 3 and parts[3].startswith(('http-', 'tcltest-')):
                return False
        return True
    if top == 'bin' and len(parts) > 1:
        return parts[1] in ('python', 'python3', 'python3.13')
    if top == 'lib' and len(parts) > 1:
        sub = parts[1]
        # python-build-standalone links bin/python3.13 statically; libpython is unused.
        if sub.startswith(('libpython', 'itcl', 'thread')) or sub == 'pkgconfig':
            return False
        if sub == 'python3.13' and len(parts) > 2:
            item = parts[2]
            if item in PRUNE_STDLIB or item.startswith('config-3.13-'):
                return False
            if item == 'lib-dynload' and len(parts) > 3 and parts[3].startswith('_dbm'):
                return False
            if item == 'tkinter' and len(parts) > 3 and parts[3] in ('tix.py', 'test'):
                return False
        if sub.startswith('tcl9') and len(parts) > 2:
            if parts[2] in ('tzdata', 'msgs', 'demos', 'opt0.4') or parts[2].startswith('cookiejar'):
                return False
            if sub == 'tcl9' and len(parts) > 3 and parts[3].startswith(('http-', 'tcltest-')):
                return False
        if sub.startswith('tk9') and len(parts) > 2 and parts[2] in ('demos', 'msgs', 'images'):
            return False
    return True


def verified_input(asset, cache):
    cache.mkdir(parents=True, exist_ok=True)
    path = cache / asset['sha256']
    if path.exists():
        with path.open('rb') as file:
            if path.stat().st_size != asset['size'] or hashlib.file_digest(file, 'sha256').hexdigest() != asset['sha256']:
                raise ValueError(f'Corrupt cached input: {asset["name"]}')
        return path
    url = RELEASE + LOCK['release'] + '/' + urllib.parse.quote(asset['name'])
    with tempfile.NamedTemporaryFile(dir=cache, delete=False) as output:
        temporary = Path(output.name)
    try:
        digest, size = hashlib.sha256(), 0
        with urllib.request.urlopen(url, timeout=90) as server, temporary.open('wb') as output:
            while chunk := server.read(1024 * 1024):
                size += len(chunk)
                if size > asset['size']:
                    raise ValueError(f'Input exceeds pinned size: {asset["name"]}')
                digest.update(chunk)
                output.write(chunk)
        if size != asset['size'] or digest.hexdigest() != asset['sha256']:
            raise ValueError(f'Input checksum mismatch: {asset["name"]}')
        os.replace(temporary, path)
        return path
    finally:
        temporary.unlink(missing_ok=True)


def relative_name(name):
    parts = PurePosixPath(name).parts
    if not parts or PurePosixPath(name).is_absolute() or '..' in parts or '\\' in name or ':' in name:
        raise ValueError(f'Invalid archive member: {name}')
    return Path(*parts)


def unpack_runtime(archive, root, should_keep=None):
    """Write regular files before symlinks so a link cannot redirect extraction."""
    links, seen = [], set()
    with tarfile.open(archive, 'r:gz') as bundle:
        for member in bundle:
            relative = relative_name(member.name)
            if relative.parts[0] != 'python':
                raise ValueError(f'Unexpected runtime root: {relative}')
            inner = Path(*relative.parts[1:]) if len(relative.parts) > 1 else Path()
            path = root.joinpath(*relative.parts[1:])
            if path in seen:
                raise ValueError(f'Duplicate runtime path: {relative}')
            seen.add(path)
            if member.isdir():
                if should_keep is None or should_keep(inner):
                    path.mkdir(parents=True, exist_ok=True)
            elif member.issym():
                if PurePosixPath(member.linkname).is_absolute() or '\\' in member.linkname or ':' in member.linkname:
                    raise ValueError(f'Invalid runtime link: {relative}')
                if should_keep is None or should_keep(inner):
                    links.append((path, member.linkname))
            elif member.isfile():
                if should_keep is not None and not should_keep(inner):
                    continue
                path.parent.mkdir(parents=True, exist_ok=True)
                with bundle.extractfile(member) as source, path.open('xb') as dest:
                    shutil.copyfileobj(source, dest)
                path.chmod(0o755 if member.mode & 0o111 else 0o644)
            else:
                raise ValueError(f'Unexpected file type: {relative}')
    # Create all parents before adding the first link. A member such as "a/b"
    # must never follow an earlier archive symlink "a" when creating its path.
    for path, _ in links:
        path.parent.mkdir(parents=True, exist_ok=True)
    for path, target in links:
        if not path.parent.resolve().is_relative_to(root.resolve()):
            raise ValueError(f'Runtime link parent escapes destination: {path.name}')
        path.symlink_to(target)
    for path, _ in links:
        # Resolve the full chain, including links created later in the archive.
        if not path.resolve().is_relative_to(root.resolve()):
            raise ValueError(f'Runtime link escapes destination: {path.name}')


@contextlib.contextmanager
def open_full_archive(path):
    if sys.version_info >= (3, 14):
        with tarfile.open(path, 'r|zst') as bundle:
            yield bundle
    else:
        with subprocess.Popen(['zstd', '-qdc', str(path)], stdout=subprocess.PIPE) as process:
            try:
                with tarfile.open(fileobj=process.stdout, mode='r|') as bundle:
                    yield bundle
                while process.stdout.read(1024 * 1024):
                    pass
                if process.wait():
                    raise ValueError('Could not decompress pinned runtime metadata archive')
            finally:
                process.stdout.close()


def referenced_licenses(value):
    """Upstream records licenses on the interpreter, its build and each extension."""
    if isinstance(value, dict):
        for key, child in value.items():
            if key == 'license_path':
                yield child
            elif key == 'license_paths':
                yield from child
            else:
                yield from referenced_licenses(child)
    elif isinstance(value, list):
        for child in value:
            yield from referenced_licenses(child)


def install_notices(archive, root, target):
    destination = root / 'notices'
    destination.mkdir()
    with open_full_archive(archive) as bundle:
        for member in bundle:
            metadata_file = member.name == 'python/PYTHON.json'
            if not (metadata_file or member.name.startswith('python/licenses/')) or member.isdir():
                continue
            if not member.isfile() or member.size > 4 * 1024 * 1024:
                raise ValueError('Invalid runtime license metadata')
            path = destination / relative_name(member.name).relative_to('python')
            path.parent.mkdir(parents=True, exist_ok=True)
            with bundle.extractfile(member) as source, path.open('xb') as output:
                shutil.copyfileobj(source, output)
    metadata = json.loads((destination / 'PYTHON.json').read_text(encoding='utf-8'))
    if metadata['target_triple'] != target or metadata['python_version'] != LOCK['python']:
        raise ValueError('License metadata is for a different platform or Python version')
    # The upstream full tarball omits its own metadata's zlib-ng notice. The
    # matching CPython dependency and the original text are pinned alongside it.
    extra = LOCK['zlib_ng_notice']
    original = (HERE / 'LICENSE.zlib-ng.txt').read_bytes()
    if hashlib.sha256(original).hexdigest() != extra['sha256']:
        raise ValueError('Supplementary license checksum mismatch')
    (destination / 'licenses' / 'LICENSE.zlib-ng.txt').write_bytes(original)
    for name in set(referenced_licenses(metadata)):
        if not (destination / relative_name(name)).is_file():
            raise ValueError(f'Missing original distribution notice: {name}')
    provenance = {key: LOCK[key] for key in ('python', 'release', 'source_commit', 'zlib_ng_notice')}
    provenance.update(target=target, assets=LOCK['assets'][target], upstream=RELEASE + LOCK['release'])
    (destination / 'provenance.json').write_text(json.dumps(provenance, indent=2) + '\n', encoding='utf-8')


def install_runtime(target, destination, cache):
    """Atomically provision a new runtime directory from the two verified archives."""
    asset = LOCK['assets'][target]
    destination, cache = Path(destination).absolute(), Path(cache)
    if os.path.lexists(destination):
        raise FileExistsError(destination)
    destination.parent.mkdir(parents=True, exist_ok=True)
    runtime = verified_input(asset['runtime'], cache)
    full = verified_input(asset['licenses'], cache)
    with tempfile.TemporaryDirectory(dir=destination.parent) as temp:
        stage = Path(temp) / 'runtime'
        stage.mkdir()
        unpack_runtime(runtime, stage, should_keep=lambda rel: keep_runtime_path(rel, target))
        install_notices(full, stage, target)
        stage.rename(destination)
    return destination
