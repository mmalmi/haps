import contextlib
import hashlib
import io
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'scripts'))
from release import TARGETS


class ReleaseHistoryGuard(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.home = Path(temporary.name)
        self.profile = self.home / 'publisher'
        self.profile.mkdir()
        env = patch.dict(os.environ, {'HOME': str(self.home), 'USERPROFILE': str(self.home),
                                      'HTREE_CONFIG_DIR': str(self.profile)})
        env.start()
        self.addCleanup(env.stop)

    def test_pinned_writer_refuses_implicit_empty_or_public_routes_before_network(self):
        policy = self.home / '.config/haps/release-write-servers.json'
        policy.parent.mkdir(parents=True)
        policy.write_text('["http://127.0.0.1:8080"]')
        for config in (None, '', '[blossom]\nwrite_servers = []',
                       '[blossom]\nwrite_servers = ["https://public.example"]',
                       '[blossom]\nservers = ["https://public.example"]\n'
                       'write_servers = ["http://127.0.0.1:8080"]'):
            with self.subTest(config=config), patch('subprocess.check_output') as read, \
                    patch('subprocess.run') as mutate:
                if config is not None:
                    (self.profile / 'config.toml').write_text(config)
                with self.assertRaisesRegex(SystemExit, 'write route'):
                    self.run_mirror()
                read.assert_not_called()
                mutate.assert_not_called()

    def run_mirror(self, *extra):
        with patch.object(sys, 'argv', ['publish-hashtree-release.py', '--tag', 'v0.1.11',
                                       '--expected-root', 'a' * 64 + ':' + 'b' * 64, *extra]), \
                contextlib.redirect_stdout(io.StringIO()):
            runpy.run_path(str(ROOT / 'scripts/publish-hashtree-release.py'))

    def test_old_helper_is_rejected_before_any_upload(self):
        with patch('subprocess.check_output', return_value='Usage: htree release publish') as read, \
                patch('subprocess.run') as mutate:
            with self.assertRaisesRegex(SystemExit, 'protect existing releases'):
                self.run_mirror()
        read.assert_called_once_with(['htree', 'release', 'publish', '--help'], text=True)
        mutate.assert_not_called()

    def test_verified_archive_publication_carries_the_expected_root(self):
        if sys.version_info >= (3, 11):
            policy = self.home / '.config/haps/release-write-servers.json'
            policy.parent.mkdir(parents=True)
            policy.write_text('["http://127.0.0.1:8080"]')
            (self.profile / 'config.toml').write_text(
                '[blossom]\nservers = []\nread_servers = ["https://reader.example"]\n'
                'write_servers = ["http://127.0.0.1:8080"]\n')
        commit = 'c' * 40
        installer = b'#!/bin/sh\n'
        published = []
        haps = []

        def read(args, **kwargs):
            if args == ['htree', 'release', 'publish', '--help']:
                return 'Options: --expected-root <CID>'
            if args == ['haps', 'import-release', '--help']:
                return 'Options: --publish-source --expect-listing-head'
            if args[:2] == ['git', 'rev-parse']:
                return commit + '\n'
            if args[:2] == ['git', 'show']:
                return installer
            if args[:2] == ['htree', 'add']:
                stage = Path(args[2])
                self.assertEqual((stage / 'version.txt').read_text(), 'v0.1.11\n')
                return '  url:   nhash1verified\n'
            self.fail(f'Unexpected read: {args}')

        def run(args, **kwargs):
            if args[:3] == ['gh', 'release', 'download']:
                directory = Path(args[args.index('--dir') + 1])
                assets = []
                for target in TARGETS:
                    suffix = '.zip' if 'windows' in target else '.tar.gz'
                    name = f'haps-v0.1.11-{target}{suffix}'
                    data = target.encode()
                    (directory / name).write_bytes(data)
                    assets.append({'name': name, 'size': len(data),
                                   'sha256': hashlib.sha256(data).hexdigest()})
                manifest = {'tag': 'v0.1.11', 'version': '0.1.11',
                            'commit': commit, 'assets': assets}
                (directory / 'release.json').write_text(json.dumps(manifest))
                (directory / 'SHA256SUMS').write_text(''.join(
                    f'{asset["sha256"]}  {asset["name"]}\n' for asset in assets))
                (directory / 'install.sh').write_bytes(installer)
            elif args == ['haps', 'import-release', '--help']:
                pass
            elif args[:2] == ['haps', 'import-release']:
                haps.append(args[-1])
                if args[-1] in ('--check', '--publish-source'):
                    self.assertFalse(published)
                else:
                    self.assertTrue(published)
                    self.assertEqual(args[-3:-1], ['--expect-listing-head', 'd' * 64])
                    self.assertEqual(kwargs['env']['HTREE_PREFER_LOCAL_DAEMON'], 'false')
                    self.assertEqual(kwargs['env']['HTREE_LOCAL_DAEMON_ONLY'], 'false')
                    self.assertNotIn('NOSTR_RELAYS', kwargs['env'])
            elif args[:3] == ['htree', 'release', 'publish']:
                published.append(args)
            else:
                self.fail(f'Unexpected mutation: {args}')
            return subprocess.CompletedProcess(args, 0)

        with patch('subprocess.check_output', side_effect=read), \
                patch('subprocess.run', side_effect=run), \
                patch.dict(os.environ, HTREE_LOCAL_DAEMON_ONLY='true',
                           HTREE_PREFER_LOCAL_DAEMON='true', NOSTR_RELAYS='ws://127.0.0.1:9999'):
            self.run_mirror('--expect-listing-head', 'd' * 64)
        self.assertEqual(haps, ['--check', '--publish-source', '--publish'])
        self.assertEqual(published, [['htree', 'release', 'publish', 'releases/haps',
                                     'v0.1.11', 'nhash1verified', '--expected-root',
                                     'a' * 64 + ':' + 'b' * 64]])

    def test_old_haps_is_rejected_before_any_upload(self):
        with patch('subprocess.check_output', side_effect=[
                'Options: --expected-root <CID>', 'Options: --check --publish']), \
                patch('subprocess.run') as mutate:
            with self.assertRaisesRegex(SystemExit, '--publish-source'):
                self.run_mirror()
        mutate.assert_not_called()

    def test_local_asset_dir_publishes_without_github_cli(self):
        commit = 'c' * 40
        installer = b'#!/bin/sh\n'
        published = []
        haps = []
        asset_dir = self.home / 'local-release'
        asset_dir.mkdir()
        assets = []
        for target in TARGETS:
            suffix = '.zip' if 'windows' in target else '.tar.gz'
            name = f'haps-v0.1.11-{target}{suffix}'
            data = target.encode()
            (asset_dir / name).write_bytes(data)
            assets.append({'name': name, 'size': len(data),
                           'sha256': hashlib.sha256(data).hexdigest()})
        (asset_dir / 'release.json').write_text(json.dumps({
            'tag': 'v0.1.11', 'version': '0.1.11', 'commit': commit, 'assets': assets}))
        (asset_dir / 'SHA256SUMS').write_text(''.join(
            f'{asset["sha256"]}  {asset["name"]}\n' for asset in assets))
        (asset_dir / 'install.sh').write_bytes(installer)

        def read(args, **kwargs):
            if args == ['htree', 'release', 'publish', '--help']:
                return 'Options: --expected-root <CID>'
            if args == ['haps', 'import-release', '--help']:
                return 'Options: --publish-source --expect-listing-head'
            if args[:2] == ['git', 'rev-parse']:
                return commit + '\n'
            if args[:2] == ['git', 'show']:
                return installer
            if args[:2] == ['htree', 'add']:
                return '  url:   nhash1localonly\n'
            self.fail(f'Unexpected read: {args}')

        def run(args, **kwargs):
            self.assertNotEqual(args[0], 'gh', 'local --asset-dir publication must not invoke gh')
            if args[:2] == ['haps', 'import-release']:
                haps.append(args[-1])
            elif args[:3] == ['htree', 'release', 'publish']:
                published.append(args)
            else:
                self.fail(f'Unexpected mutation: {args}')
            return subprocess.CompletedProcess(args, 0)

        with patch('subprocess.check_output', side_effect=read), \
                patch('subprocess.run', side_effect=run):
            self.run_mirror('--asset-dir', str(asset_dir))
        self.assertEqual(haps, ['--check', '--publish-source', '--publish'])
        self.assertEqual(published, [['htree', 'release', 'publish', 'releases/haps',
                                     'v0.1.11', 'nhash1localonly', '--expected-root',
                                     'a' * 64 + ':' + 'b' * 64]])

    def test_publisher_that_drops_listing_metadata_is_rejected_before_download(self):
        with patch('subprocess.check_output', side_effect=[
                'Options: --expected-root <CID>', 'Options: --publish-source']), \
                patch('subprocess.run') as mutate:
            with self.assertRaisesRegex(SystemExit, 'preserve the current signed package listing'):
                self.run_mirror()
        mutate.assert_not_called()


if __name__ == '__main__':
    unittest.main()
