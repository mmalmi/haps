"""Focused checks for runtime archive containment and authenticated CLI inputs."""
import hashlib
import io
import json
from pathlib import Path
import sys
import tempfile
import tarfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'hapstore' / 'desktop' / 'distribution'))
from portable import cli_members, cli_release
from runtime import keep_runtime_path, unpack_runtime, verified_input


class DistributionInputs(unittest.TestCase):
    def setUp(self):
        manager = tempfile.TemporaryDirectory()
        self.addCleanup(manager.cleanup)
        self.temp = Path(manager.name)
        self.root = self.temp / 'runtime'
        self.root.mkdir()
        self.archive = self.temp / 'input.tgz'

    def runtime_members(self, members):
        with tarfile.open(self.archive, 'w:gz') as archive:
            for name, target in members:
                info = tarfile.TarInfo(name)
                if target is None:
                    info.size = 3
                    archive.addfile(info, io.BytesIO(b'app'))
                else:
                    info.type = tarfile.SYMTYPE
                    info.linkname = target
                    archive.addfile(info)

    def test_internal_symlink_preserved(self):
        self.runtime_members([('python/bin/python3', 'python3.13'), ('python/bin/python3.13', None)])
        unpack_runtime(self.archive, self.root)
        link = self.root / 'bin/python3'
        self.assertTrue(link.is_symlink())
        self.assertEqual(link.read_bytes(), b'app')

    def test_link_parent_cannot_redirect_a_later_link_or_file(self):
        outside = self.temp / 'unrelated'
        outside.mkdir()
        for child in (None, 'other'):
            with self.subTest(child=child), tempfile.TemporaryDirectory(dir=self.root) as destination:
                self.runtime_members([('python/bin', '../../unrelated'), ('python/bin/escape', child)])
                with self.assertRaises((ValueError, FileExistsError)):
                    unpack_runtime(self.archive, Path(destination))
                self.assertEqual(list(outside.iterdir()), [])

    def test_indirect_link_escape_fails(self):
        self.runtime_members([('python/first', 'second'), ('python/second', '../outside')])
        with self.assertRaisesRegex(ValueError, 'escapes'):
            unpack_runtime(self.archive, self.root)

    @unittest.skipUnless(sys.version_info >= (3, 11), 'Release packaging uses Python 3.11 or newer')
    def test_corrupt_cached_download_rejected(self):
        sha = hashlib.sha256(b'new').hexdigest()
        (self.temp / sha).write_bytes(b'old')
        with self.assertRaisesRegex(ValueError, 'Corrupt cached input'):
            verified_input({'size': 3, 'sha256': sha, 'name': 'archive'}, self.temp)

    @unittest.skipUnless(sys.version_info >= (3, 11), 'Release packaging uses Python 3.11 or newer')
    def test_cli_target_commit_and_digest_checked(self):
        target, commit, version = 'aarch64-unknown-linux-gnu', '1' * 40, '0.1.30'
        self.archive.write_bytes(b'one')
        manifest = self.temp / 'release.json'
        sha = hashlib.sha256(self.archive.read_bytes()).hexdigest()
        entry = {'target': target, 'name': f'haps-v{version}-{target}.tar.gz', 'size': 3, 'sha256': sha}
        manifest.write_text(json.dumps({'schema': 'haps.binary-release.v1', 'tag': 'v' + version,
                                        'version': version, 'commit': commit, 'assets': [entry]}))
        self.assertEqual(cli_release(self.archive, manifest, target, version, commit)['asset'], entry)
        for platform, source in [('x86_64-unknown-linux-gnu', commit), (target, '2' * 40)]:
            with self.assertRaises(ValueError):
                cli_release(self.archive, manifest, platform, version, source)
        self.archive.write_bytes(b'two')
        with self.assertRaisesRegex(ValueError, 'does not match'):
            cli_release(self.archive, manifest, target, version, commit)

    def test_runtime_pruning_drops_unused_components_and_keeps_tk_and_encodings(self):
        for target, kept, dropped in [
            (
                'aarch64-apple-darwin',
                ['bin/python3.13', 'lib/libtcl9.0.dylib', 'lib/python3.13/tkinter/__init__.py',
                 'lib/python3.13/lib-dynload/_tkinter.cpython-313-darwin.so',
                 'lib/python3.13/encodings/cp932.py', 'lib/tcl9.0/encoding/cp932.enc'],
                ['lib/libpython3.13.dylib', 'include/python3.13/Python.h', 'bin/pip3',
                 'lib/python3.13/site-packages/pip/__init__.py', 'lib/python3.13/ensurepip/__init__.py',
                 'lib/python3.13/idlelib/idle.py', 'lib/python3.13/lib-dynload/_dbm.cpython-313-darwin.so',
                 'lib/tk9.0/demos/widget', 'lib/itcl4.3.8/libitcl4.3.8.dylib'],
            ),
            (
                'x86_64-unknown-linux-gnu',
                ['bin/python3.13', 'lib/libtcl9tk9.0.so', 'lib/python3.13/lib-dynload/_tkinter.cpython-313-x86_64-linux-gnu.so'],
                ['lib/libpython3.13.so.1.0', 'lib/libpython3.13.so', 'share/terminfo/x/xterm',
                 'lib/python3.13/lib-dynload/_dbm.cpython-313-x86_64-linux-gnu.so'],
            ),
            (
                'x86_64-pc-windows-msvc',
                ['pythonw.exe', 'python.exe', 'python313.dll', 'DLLs/_tkinter.pyd', 'DLLs/tcl86t.dll',
                 'DLLs/tk86t.dll', 'DLLs/zlib1.dll', 'DLLs/_ctypes.pyd', 'DLLs/libffi-8.dll',
                 'Lib/encodings/utf_16_le.py', 'tcl/tcl8.6/encoding/cp1252.enc'],
                ['DLLs/libcrypto-3-x64.dll', 'DLLs/libssl-3-x64.dll', 'DLLs/sqlite3.dll',
                 'DLLs/_testcapi.pyd', 'Lib/__pycache__/os.cpython-313.pyc',
                 'Lib/site-packages/pip/__init__.py', 'libs/python313.lib', 'tcl/tix8.4.3/tix84.dll'],
            ),
        ]:
            for path in kept:
                self.assertTrue(keep_runtime_path(Path(path), target), (target, path))
            for path in dropped:
                self.assertFalse(keep_runtime_path(Path(path), target), (target, path))

    def test_portable_cli_members_omit_publishing_helpers(self):
        self.assertEqual(set(cli_members('x86_64-unknown-linux-gnu')), {'haps'})
        self.assertEqual(set(cli_members('x86_64-pc-windows-msvc')), {'haps.exe'})

    def test_linux_standalone_self_install_registers_launcher_and_icon(self):
        sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'hapstore' / 'desktop'))
        import hapstore

        bundle = self.temp / 'Iris App Store'
        (bundle / 'runtime').mkdir(parents=True)
        (bundle / 'iris-app-store').write_text('#!/bin/sh\necho ok\n', encoding='utf-8')
        (bundle / 'iris-app-store').chmod(0o755)
        (bundle / 'iris-app-store.png').write_bytes(b'\x89PNG\r\n\x1a\nicon')
        data = self.temp / 'xdg-data'

        entry = hapstore.install_linux_standalone(bundle=bundle, data_dir=data)
        self.assertEqual(entry, data / 'applications/haps-iris-app-store.desktop')
        text = entry.read_text(encoding='utf-8')
        self.assertIn('# Managed by Haps installer', text)
        self.assertIn(f'Exec="{data / "iris-app-store" / "iris-app-store"}"', text)
        icon_dest = data / 'icons/hicolor/256x256/apps/iris-app-store.png'
        self.assertEqual(icon_dest.read_bytes(), b'\x89PNG\r\n\x1a\nicon')
        self.assertIn(f'Icon={icon_dest}', text)
        self.assertTrue((data / 'iris-app-store/iris-app-store').is_file())


if __name__ == '__main__':
    unittest.main()
