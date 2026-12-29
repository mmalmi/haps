"""The source recipe must describe the same package as each published bundle."""
import json
import hashlib
import io
import os
import shutil
import subprocess
from pathlib import Path
import sys
import tempfile
import tarfile
import time
import unittest
from unittest.mock import patch
from types import SimpleNamespace
try:
    import tomllib
except ModuleNotFoundError:
    tomllib = None

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'scripts'))
import bundle


class ReleaseRecipeTest(unittest.TestCase):
    def test_legacy_self_upgrade_recipe_is_an_exact_generated_copy(self):
        subprocess.run([sys.executable, str(ROOT / 'scripts/sync-legacy-recipe.py'), '--check'], check=True)

    @unittest.skipUnless(tomllib, 'Recipe metadata validation needs Python 3.11+')
    def test_recipe_matches_every_published_platform(self):
        recipe = tomllib.loads((ROOT / 'haps.toml').read_text())
        config = json.loads((ROOT / 'haps-release.json').read_text())
        version = tomllib.loads((ROOT / 'Cargo.toml').read_text())['package']['version']
        for platform in config['packages']:
            target = platform['target']
            suffix = '.exe' if 'windows' in target else ''
            expand = lambda text: text.replace('{target}', target).replace('{exe}', suffix)
            package = dict(recipe['package'], target=target)
            package['commands'] = {k: expand(v) for k, v in package['commands'].items()}
            expected = {k: v for k, v in platform.items() if k != 'asset'}
            self.assertEqual(package, dict(expected, version=version), target)
            artifacts = {expand(k): expand(v) for k, v in recipe['build']['artifacts'].items()}
            staging = artifacts.pop('.')
            self.assertIn(['python3', 'scripts/bundle.py', '--target', '{target}', '--destination',
                           'target/audit-bundle', '--desktop', recipe['build']['artifacts']['.']],
                          recipe['build']['commands'])
            self.assertIn(target, staging)
            self.assertEqual(set(artifacts), set(package['commands'].values()) |
                             {'bundle.json', 'libexec/hashtree-LICENSE'}, target)
            with tempfile.TemporaryDirectory() as temp:
                root = Path(temp)
                archive = root / 'archive'
                archive.mkdir()
                bundle.portable(archive, target)
                audit = root / 'audit'
                bundle.stage_desktop(target, audit)
                bundle.stage_desktop(target, audit)
                expected = ({'Hapstore.cmd'} if 'windows' in target else
                            {'Hapstore.desktop', 'iris-app-store.png'} if 'linux' in target else
                            {'Hapstore.command'})
                self.assertEqual({p.relative_to(archive).as_posix() for p in archive.rglob('*') if p.is_file()}, expected)
                for name in expected:
                    self.assertEqual((audit / name).read_bytes(), (archive / name).read_bytes())
                    self.assertEqual((audit / name).stat().st_mode, (archive / name).stat().st_mode)

    def test_native_portable_launcher_finds_cli_after_relocation(self):
        target = ('aarch64-apple-darwin' if sys.platform == 'darwin' else
                  'x86_64-pc-windows-msvc' if os.name == 'nt' else 'x86_64-unknown-linux-gnu')
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            original = root / 'archive'
            original.mkdir()
            bundle.portable(original, target)
            extracted = root / 'Hapstore & apps'
            original.rename(extracted)
            if os.name == 'nt':
                # The native where.exe prints its matching argument without opening a GUI.
                shutil.copyfile(Path(os.environ['SystemRoot']) / 'System32/where.exe', extracted / 'haps.exe')
                (root / 'gui.exe').touch()
                launched = subprocess.run(['cmd.exe', '/d', '/c', 'call', str(extracted / 'Hapstore.cmd')],
                                          cwd=root, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=10)
                self.assertEqual(launched.returncode, 0, launched.stderr)
                self.assertIn('gui.exe', launched.stdout.lower())
                return
            result = root / 'result'
            stub = extracted / 'haps'
            stub.write_text('#!/bin/sh\nprintf "%s\\n" "$@" > "$HAPSTORE_TEST_RESULT"\n')
            stub.chmod(0o755)
            env = dict(os.environ, HAPS_PYTHON=sys.executable, HAPSTORE_TEST_RESULT=str(result))
            if sys.platform == 'darwin':
                command = [str(extracted / 'Hapstore.command')]
            else:
                if not shutil.which('gio'):
                    self.skipTest('GLib desktop-entry launcher unavailable')
                # Exercise a filename-backed desktop entry, as a file manager does.
                # Older 'gio launch' creates an anonymous GDesktopAppInfo and drops %k.
                data = root / 'Launcher profile & data'
                data.mkdir()
                (data / 'applications').symlink_to(extracted, target_is_directory=True)
                env.update(XDG_DATA_HOME=str(data), XDG_CONFIG_HOME=str(root / 'config'))
                subprocess.run(['gio', 'mime', 'text/plain', 'Hapstore.desktop'],
                               env=env, check=True, stdout=subprocess.DEVNULL, timeout=10)
                document = root / 'fixture.txt'
                document.write_text('fixture\n')
                command = ['gio', 'open', str(document)]
            subprocess.run(command, cwd=root, env=env, check=True, timeout=10)
            deadline = time.monotonic() + 5
            while not result.exists() and time.monotonic() < deadline:
                time.sleep(0.05)
            self.assertEqual(result.read_text(), 'gui\n')

    def test_release_and_audit_use_identical_bundle_metadata(self):
        metadata = {'hashtree': 'v0.2.150', 'archive_sha256': 'a' * 64}
        with tempfile.TemporaryDirectory() as temp, patch.object(bundle, 'stage_helpers', return_value=metadata) as stage:
            root = Path(temp)
            bundle.stage_bundle('aarch64-apple-darwin', root, root / 'cache')
            stage.assert_called_once_with('aarch64-apple-darwin', root / 'libexec', root / 'cache')
            self.assertEqual((root / 'bundle.json').read_text(), json.dumps(metadata, indent=2) + '\n')

    def test_git_publisher_pin_is_checked_before_installing_or_running_helper(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            cache = root / 'cache'
            (cache / 'v0.2.150').mkdir(parents=True)
            archive = cache / 'v0.2.150' / 'helpers.tar.gz'
            helper = b'qualified publisher'
            with tarfile.open(archive, 'w:gz') as stream:
                for name, data in [('htree', b'htree'), ('git-remote-htree', helper)]:
                    item = tarfile.TarInfo('hashtree/' + name)
                    item.size = len(data)
                    stream.addfile(item, io.BytesIO(data))
            (root / 'hashtree-LICENSE').write_text('license')
            for accepted in (False, True):
                with self.subTest(accepted=accepted):
                    destination = root / str(accepted)
                    lock = {'tag': 'v0.2.150', 'assets': {'target': {
                        'name': archive.name,
                        'sha256': hashlib.sha256(archive.read_bytes()).hexdigest(),
                        'git_remote_htree_sha256': hashlib.sha256(helper).hexdigest() if accepted else '0' * 64,
                    }}}
                    (root / 'hashtree-bundle.json').write_text(json.dumps(lock))
                    with patch.object(bundle, 'ROOT', root), \
                         patch.object(bundle.subprocess, 'check_output', return_value='htree 0.2.150') as version, \
                         patch.object(bundle.subprocess, 'run', return_value=SimpleNamespace(returncode=1, stderr='Usage: git-remote-htree')) as probe:
                        if accepted:
                            bundle.stage_helpers('target', destination, cache)
                            self.assertEqual((destination / 'git-remote-htree').read_bytes(), helper)
                            probe.assert_called_once()
                        else:
                            with self.assertRaisesRegex(ValueError, 'publisher helper checksum'):
                                bundle.stage_helpers('target', destination, cache)
                            self.assertFalse((destination / 'git-remote-htree').exists())
                            version.assert_not_called()
                            probe.assert_not_called()

    def test_corrupt_or_oversized_download_does_not_poison_cache(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            cache = root / 'cache'
            lock = {'tag': 'v0.2.150', 'assets': {'target': {
                'name': 'helpers.tar.gz',
                'sha256': 'a' * 64,
                'git_remote_htree_sha256': 'b' * 64,
            }}}
            (root / 'hashtree-bundle.json').write_text(json.dumps(lock))
            (root / 'hashtree-LICENSE').write_text('license')

            class FakeResponse(io.BytesIO):
                def __enter__(self): return self
                def __exit__(self, *args): self.close()

            with patch.object(bundle, 'ROOT', root), \
                 patch.object(bundle.urllib.request, 'urlopen', return_value=FakeResponse(b'corrupt data')):
                with self.assertRaisesRegex(ValueError, 'checksum mismatch'):
                    bundle.stage_helpers('target', root / 'dest', cache)
            self.assertEqual(list((cache / 'v0.2.150').iterdir()), [])

            with patch.object(bundle, 'ROOT', root), \
                 patch.object(bundle, 'MAX_ARCHIVE_BYTES', 8), \
                 patch.object(bundle.urllib.request, 'urlopen', return_value=FakeResponse(b'0123456789')):
                with self.assertRaisesRegex(ValueError, 'size limit'):
                    bundle.stage_helpers('target', root / 'dest2', cache)
            self.assertEqual(list((cache / 'v0.2.150').iterdir()), [])

    def test_release_bump_updates_all_manifests_and_rejects_existing_tag(self):
        import release
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / 'Cargo.toml').write_text('[package]\nname = "haps"\nversion = "0.1.28"\n')
            (root / 'haps.toml').write_text('[package]\nname = "haps"\nversion = "0.1.28"\n')
            (root / 'Cargo.lock').write_text('[[package]]\nname = "haps"\nversion = "0.1.28"\n')
            subprocess.run(['git', '-C', str(root), 'init', '-q'], check=True)
            release.bump('0.1.99', root=root)
            for name in ('Cargo.toml', 'haps.toml', 'Cargo.lock', 'haps-build.toml'):
                self.assertIn('version = "0.1.99"', (root / name).read_text())
            subprocess.run(['git', '-C', str(root), 'config', 'user.name', 'Test'], check=True)
            subprocess.run(['git', '-C', str(root), 'config', 'user.email', 'test@example.invalid'], check=True)
            subprocess.run(['git', '-C', str(root), 'add', '.'], check=True)
            subprocess.run(['git', '-C', str(root), 'commit', '-qm', 'init'], check=True)
            subprocess.run(['git', '-C', str(root), 'tag', 'v0.2.0'], check=True)
            with self.assertRaisesRegex(ValueError, 'already exists'):
                release.bump('0.2.0', root=root)

    def test_bundle_prefers_hashtree_release_url_before_github_fallback(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            cache = root / 'cache'
            helper = b'qualified publisher'
            payload = io.BytesIO()
            with tarfile.open(fileobj=payload, mode='w:gz') as stream:
                for name, data in [('htree', b'htree'), ('git-remote-htree', helper)]:
                    item = tarfile.TarInfo('hashtree/' + name)
                    item.size = len(data)
                    stream.addfile(item, io.BytesIO(data))
            archive_bytes = payload.getvalue()
            lock = {'tag': 'v0.5.5', 'assets': {'target': {
                'name': 'helpers.tar.gz',
                'sha256': hashlib.sha256(archive_bytes).hexdigest(),
                'git_remote_htree_sha256': hashlib.sha256(helper).hexdigest(),
            }}}
            (root / 'hashtree-bundle.json').write_text(json.dumps(lock))
            (root / 'hashtree-LICENSE').write_text('license')
            requested_urls = []

            class FakeResponse(io.BytesIO):
                def __enter__(self): return self
                def __exit__(self, *args): self.close()

            def fake_urlopen(req, timeout=0):
                requested_urls.append(req.full_url if hasattr(req, 'full_url') else str(req))
                return FakeResponse(archive_bytes)

            with patch.object(bundle, 'ROOT', root), \
                 patch.object(bundle.urllib.request, 'urlopen', side_effect=fake_urlopen), \
                 patch.object(bundle.subprocess, 'check_output', return_value='htree 0.5.5'), \
                 patch.object(bundle.subprocess, 'run', return_value=SimpleNamespace(returncode=1, stderr='Usage: git-remote-htree')):
                bundle.stage_helpers('target', root / 'dest', cache)
            self.assertEqual(len(requested_urls), 1)
            self.assertIn('upload.iris.to', requested_urls[0])
            self.assertNotIn('github.com', requested_urls[0])

    def test_verify_macho_x86_64_accepts_x64_and_rejects_arm64(self):
        import struct
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            x64 = root / 'x64'
            x64.write_bytes(struct.pack('<IIII', 0xFEEDFACF, 0x01000007, 3, 2))
            bundle.verify_macho_x86_64(x64)
            arm64 = root / 'arm64'
            arm64.write_bytes(struct.pack('<IIII', 0xFEEDFACF, 0x0100000C, 0, 2))
            with self.assertRaisesRegex(ValueError, 'x86_64 Mach-O'):
                bundle.verify_macho_x86_64(arm64)

    def test_local_release_docker_cmd_installs_git_before_clone_and_sets_pinned_rust_path(self):
        import importlib.util
        spec = importlib.util.spec_from_file_location('local_release', ROOT / 'scripts/local-release.py')
        local_release = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(local_release)
        captured = []
        with patch.object(local_release, 'run_checked', side_effect=lambda cmd, **kw: captured.append(cmd)):
            local_release.build_linux_target_docker(
                'x86_64-unknown-linux-gnu', 'v0.1.33', 'a' * 40, Path('/tmp/out'),
            )
        self.assertEqual(len(captured), 1)
        script = captured[0][-1]
        self.assertLess(script.index('apt-get install'), script.index('git clone --shared /src /work'))
        self.assertIn('safe.directory /src', script)
        rust_ver = json.loads((ROOT / 'scripts/build-inputs.json').read_text())['rust']['version']
        self.assertIn(f'haps-pinned-{rust_ver}-x86_64-unknown-linux-gnu/bin', script)

    def test_local_release_ssh_cleans_remote_staging_dir_even_on_scp_failure(self):
        import importlib.util
        spec = importlib.util.spec_from_file_location('local_release', ROOT / 'scripts/local-release.py')
        local_release = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(local_release)
        captured = []

        def fake_run(cmd, **kw):
            captured.append(cmd)
            if cmd[0] == 'scp':
                raise RuntimeError('scp failed')

        with patch.object(local_release, 'run_checked', side_effect=fake_run):
            with self.assertRaises(RuntimeError):
                local_release.build_linux_target_ssh(
                    'ubuntu-dev', 'x86_64-unknown-linux-gnu', 'v0.1.33', 'a' * 40, Path('/tmp/out'),
                )
        self.assertRegex(captured[-1][-1], r'^rm -rf /tmp/haps-release-[0-9a-f]{32}$')

        captured.clear()
        with patch.object(local_release, 'run_checked', side_effect=fake_run):
            with self.assertRaises(RuntimeError):
                local_release.build_windows_target_ssh(
                    'win11-dev', 'x86_64-pc-windows-msvc', 'v0.1.33', 'a' * 40, Path('/tmp/out'),
                )
        import base64
        cleanup = base64.b64decode(captured[-1][-1].split()[-1]).decode('utf-16le')
        self.assertRegex(cleanup, r'haps-release-[0-9a-f]{32}')
        self.assertIn('Remove-Item -Recurse -Force $work', cleanup)


if __name__ == '__main__':
    unittest.main()
