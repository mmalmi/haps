import hashlib
import importlib.util
import json
from pathlib import Path
import tarfile
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location('hapstore_stage', ROOT / 'hapstore/desktop/distribution/stage.py')
stage = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(stage)


class DesktopDownloads(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.inputs = self.root / 'downloads'
        self.sums = self.root / 'SHA256SUMS'
        self.stage = self.root / 'stage'
        self.files = {}
        self.tag = 'v0.1.30'
        self.commit = 'a' * 40
        mapping = json.loads((Path(stage.__file__).parent / 'haps-release.json').read_text())
        lines = []
        for item in mapping['packages']:
            target = item['target']
            file = self.inputs / target / stage.filename(target)
            file.parent.mkdir(parents=True)
            file.write_bytes(target.encode())
            self.files[item['asset'].replace('{tag}', self.tag)] = file
            lines.append(f'{hashlib.sha256(file.read_bytes()).hexdigest()}  {file.relative_to(self.inputs).as_posix()}\n')
        self.sums.write_text(''.join(lines))

    def prepare(self):
        stage.stage(self.inputs, self.sums, self.stage, self.tag, self.commit)

    def test_only_accepted_installer_goes_into_each_release(self):
        self.prepare()
        record = json.loads((self.stage / 'release.json').read_text())
        self.assertEqual(self.commit, record['commit'])
        self.assertEqual(set(self.files), {asset['name'] for asset in record['assets']})
        for asset in record['assets']:
            source = self.files[asset['name']]
            wrapper = self.stage / asset['name']
            self.assertEqual(asset['sha256'], hashlib.sha256(wrapper.read_bytes()).hexdigest())
            with tarfile.open(wrapper) as archive:
                self.assertEqual([source.name], archive.getnames())
                with archive.extractfile(source.name) as installer:
                    self.assertEqual(source.read_bytes(), installer.read())

    def test_changed_bytes_leave_no_partial_release(self):
        list(self.files.values())[-1].write_bytes(b'different build')
        with self.assertRaisesRegex(ValueError, 'checksum mismatch'):
            self.prepare()
        self.assertFalse(self.stage.exists())

    def test_missing_platform_holds_the_release(self):
        self.sums.write_text(self.sums.read_text().splitlines()[0] + '\n')
        with self.assertRaisesRegex(ValueError, 'all selected desktop targets'):
            self.prepare()
        self.assertFalse(self.stage.exists())
