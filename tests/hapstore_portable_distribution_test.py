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
from portable import cli_release
from runtime import unpack_runtime, verified_input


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


if __name__ == '__main__':
    unittest.main()
