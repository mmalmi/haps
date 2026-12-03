import hashlib
import io
import json
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'hapstore/desktop/distribution'))
import macos


@unittest.skipUnless(sys.version_info >= (3, 11), 'Release packaging uses Python 3.11 or newer')
class MacDistributionTest(unittest.TestCase):
    target = macos.TARGET
    commit = 'd' * 40

    def fixture(self, root, extra=None):
        archive = root / f'haps-v0.1.30-{self.target}.tar.gz'
        with tarfile.open(archive, 'w:gz') as stream:
            for name in sorted(macos.EXPECTED_CLI_ARCHIVE):
                data = name.encode()
                item = tarfile.TarInfo(name)
                item.size = len(data)
                stream.addfile(item, io.BytesIO(data))
            if extra:
                stream.addfile(extra)
        manifest = root / 'release.json'
        manifest.write_text(json.dumps({
            'schema': 'haps.binary-release.v1', 'tag': 'v0.1.30', 'version': '0.1.30',
            'commit': self.commit, 'assets': [{'name': archive.name, 'target': self.target,
            'size': archive.stat().st_size, 'sha256': hashlib.sha256(archive.read_bytes()).hexdigest()}],
        }))
        return archive, manifest

    def test_exact_native_payload_is_inside_app(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            archive, manifest = self.fixture(root)
            helpers = root / 'Iris App Store.app/Contents/Helpers'
            macos.verified_cli(archive, manifest, self.target, '0.1.30', self.commit, helpers)
            for path in macos.APP_CLI:
                self.assertEqual((helpers / path).read_bytes(), path.encode())
            for omitted in macos.EXPECTED_CLI_ARCHIVE - macos.APP_CLI:
                self.assertFalse((helpers / omitted).exists())

    def test_rejects_mismatched_metadata_or_undeclared_archive_members_before_extracting(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            for target, commit, version, extra in [
                ('x86_64-apple-darwin', self.commit, '0.1.30', None),
                (self.target, 'a' * 40, '0.1.30', None),
                (self.target, self.commit, '0.1.31', None),
                (self.target, self.commit, '0.1.30', tarfile.TarInfo('../other')),
            ]:
                with self.subTest(target=target, version=version, extra=bool(extra)):
                    archive, manifest = self.fixture(root, extra)
                    with self.assertRaises(ValueError):
                        macos.verified_cli(archive, manifest, target, version, commit, root / 'app')
                    self.assertFalse((root / 'app').exists())
            archive, manifest = self.fixture(root)
            archive.write_bytes(archive.read_bytes() + b'altered')
            with self.assertRaises(ValueError):
                macos.verified_cli(archive, manifest, self.target, '0.1.30', self.commit, root / 'app')

    def test_signing_covers_private_native_modules_before_the_outer_bundle(self):
        with tempfile.TemporaryDirectory() as temp:
            app = Path(temp) / 'Iris App Store.app'
            runtime = app / 'Contents/Resources/python'
            runtime.mkdir(parents=True)
            main = app / 'Contents/MacOS/Hapstore'
            main.parent.mkdir()
            main.write_bytes(bytes.fromhex('cffaedfe') + b'launcher')
            extension = runtime / '_tkinter.so'
            extension.write_bytes(bytes.fromhex('cffaedfe') + b'fixture')
            notice = runtime / 'LICENSE'
            notice.write_text('fixture')
            team = 'TEST000001'
            with patch.object(macos.subprocess, 'run') as command, \
                    patch.object(macos, 'capture', return_value='TeamIdentifier=' + team):
                macos.sign_app(app, 'fixture', team)
            calls = [call.args[0] for call in command.call_args_list]
            self.assertEqual([cmd[-1] for cmd in calls if '--sign' in cmd], [extension, app])
            self.assertTrue(all('--timestamp' in cmd and 'runtime' in cmd for cmd in calls if '--sign' in cmd))
            self.assertEqual(calls[-1], ['codesign', '--verify', '--deep', '--strict', app])
