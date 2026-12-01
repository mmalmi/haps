import hashlib
import importlib.util
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location('build_inputs', ROOT / 'scripts/build-inputs.py')
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


class BuildInputs(unittest.TestCase):
    def setUp(self):
        # These input/provenance cases do not depend on the test host's free disk.
        capacity = patch.object(module, 'require_capacity')
        self.capacity = capacity.start()
        self.addCleanup(capacity.stop)

    def test_macos_helper_loads_only_the_compilers_bundled_llvm(self):
        target = 'aarch64-apple-darwin'
        with tempfile.TemporaryDirectory() as temporary, \
                patch.object(module.subprocess, 'run') as execute:
            prefix = Path(temporary)
            library = prefix / 'lib/libLLVM.dylib'
            destination = prefix / 'lib/rustlib' / target / 'lib/libLLVM.dylib'
            destination.parent.mkdir(parents=True)
            library.write_bytes(b'archive-verified LLVM')
            module.prepare_rust_helpers(prefix, target)
            self.assertEqual(destination.resolve(), library.resolve())
            execute.assert_called_once()
            self.assertEqual(execute.call_args.args[0],
                             [str(prefix / 'lib/rustlib' / target / 'bin/rust-objcopy'), '--version'])
            self.assertTrue(execute.call_args.kwargs['check'])
            self.assertTrue('DYLD_LIBRARY_PATH' not in execute.call_args.kwargs['env'])
            self.assertTrue('DYLD_FALLBACK_LIBRARY_PATH' not in execute.call_args.kwargs['env'])
            destination.unlink()
            destination.write_bytes(b'unrelated LLVM')
            execute.reset_mock()
            with self.assertRaisesRegex(ValueError, 'another input'):
                module.prepare_rust_helpers(prefix, target)
            execute.assert_not_called()
            self.assertEqual(destination.read_bytes(), b'unrelated LLVM')

    def test_corrupt_download_never_reaches_extraction(self):
        lock = {'rust': {'version': '1.99.1', 'archives': {'fixture': {
            'url': 'https://example.invalid/rust.tar.xz',
            'sha256': hashlib.sha256(b'expected compiler').hexdigest(),
        }}}}
        with tempfile.TemporaryDirectory() as temporary, \
                patch.object(module, 'host_target', return_value='fixture'), \
                patch.object(module.urllib.request, 'urlopen', return_value=io.BytesIO(b'corrupt')), \
                patch.object(module.subprocess, 'run') as execute:
            with self.assertRaisesRegex(ValueError, 'checksum mismatch'):
                module.install_rust(lock, Path(temporary), bash='unused-bash')
            execute.assert_not_called()
            self.assertEqual(list(Path(temporary).iterdir()), [])

    def test_windows_requires_git_bash_before_downloading(self):
        with patch.object(module, 'platform') as platform, \
                patch.object(module, 'host_target', return_value='x86_64-pc-windows-msvc'), \
                patch.object(module, 'download') as fetch:
            platform.system.return_value = 'Windows'
            with self.assertRaisesRegex(ValueError, 'Git Bash'):
                module.install_rust({}, Path('unused'))
            fetch.assert_not_called()

    def test_cached_inputs_are_verified_before_reuse(self):
        data = b'reviewed input'
        spec = {'url': 'https://example.invalid/input', 'sha256': hashlib.sha256(data).hexdigest()}
        with tempfile.TemporaryDirectory() as temporary, \
                patch.object(module.urllib.request, 'urlopen', return_value=io.BytesIO(data)) as fetch:
            destination = Path(temporary) / 'input'
            self.assertEqual(module.download(spec, destination).read_bytes(), data)
            module.download(spec, destination)
            self.assertEqual(fetch.call_count, 1)
            destination.write_bytes(b'tampered cache')
            with self.assertRaisesRegex(ValueError, 'checksum mismatch'):
                module.download(spec, destination)

    def test_corrupt_os_package_cannot_be_installed(self):
        lock = {'ubuntu_test_packages': [{'url': 'https://example.invalid/tool.deb', 'sha256': '0' * 64}]}
        with tempfile.TemporaryDirectory() as temporary, \
                patch.object(module, 'host_target', return_value='x86_64-unknown-linux-gnu'), \
                patch.object(module.urllib.request, 'urlopen', return_value=io.BytesIO(b'corrupt')), \
                patch.object(module.subprocess, 'run') as execute:
            with self.assertRaisesRegex(ValueError, 'checksum mismatch'):
                module.install_ubuntu_test_tools(lock, Path(temporary))
            execute.assert_not_called()

    def test_unavailable_snapshot_uses_mirror_with_the_same_checksum(self):
        data = b'reviewed package'
        spec = {'url': 'https://snapshot.invalid/tool.deb', 'mirror': 'https://archive.invalid/tool.deb',
                'sha256': hashlib.sha256(data).hexdigest()}
        unavailable = module.urllib.error.HTTPError(spec['url'], 503, 'Unavailable', {}, None)
        for payload in (data, b'tampered mirror'):
            with self.subTest(payload=payload), tempfile.TemporaryDirectory() as temporary, \
                    patch.object(module.urllib.request, 'urlopen', side_effect=[unavailable, io.BytesIO(payload)]) as fetch:
                path = Path(temporary) / 'tool.deb'
                if payload == data:
                    self.assertEqual(module.download(spec, path).read_bytes(), data)
                else:
                    with self.assertRaisesRegex(ValueError, 'checksum mismatch'):
                        module.download(spec, path)
                    self.assertFalse(path.exists())
                self.assertEqual([call.args[0] for call in fetch.call_args_list], [spec['url'], spec['mirror']])

    def test_arch_package_databases_cannot_refresh_after_verification(self):
        script = (ROOT / 'scripts/test-makepkg.sh').read_text()
        lock = json.loads(module.LOCK.read_text())
        self.assertRegex(lock['arch']['image'], r'^archlinux@sha256:[0-9a-f]{64}$')
        self.assertLess(script.index('sha256sum --check --strict'), script.index('pacman -Su'))
        self.assertNotIn('pacman -Syu', script)
        for checksum in lock['arch']['databases'].values():
            self.assertRegex(checksum, r'^[0-9a-f]{64}$')

    def test_release_only_install_omits_lint_components_and_skips_docs_extraction(self):
        lock = {'rust': {'version': '1.99.1', 'archives': {'fixture': {
            'url': 'https://example.invalid/rust.tar.xz', 'sha256': 'a' * 64,
        }}}}
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            archive = root / 'rust-fixture.tar.xz'
            archive.write_bytes(b'archive')
            commands = []
            def fake_run(cmd, **kwargs):
                commands.append(cmd)
            with patch.object(module, 'host_target', return_value='fixture'), \
                    patch.object(module, 'rustup_home', return_value=root / 'rustup'), \
                    patch.object(module, 'download', return_value=archive), \
                    patch.object(module, 'rust_expansion', return_value=(1024, 512)) as expand, \
                    patch.object(module.subprocess, 'run', side_effect=fake_run), \
                    patch.object(module.subprocess, 'check_output', side_effect=['rustc 1.99.1 (x)', 'cargo 1.99.1 (x)']), \
                    patch.object(module, 'prepare_rust_helpers'), \
                    patch.dict(module.os.environ, {}, clear=False):
                module.os.environ.pop('GITHUB_PATH', None)
                module.os.environ.pop('GITHUB_ENV', None)
                module.install_rust(lock, root, bash='bash', release_only=True)
            self.assertEqual(expand.call_args.args[2], ['rustc', 'cargo', 'rust-std-fixture'])
            self.assertEqual(commands[0][:5], ['tar', '--exclude', 'rust-1.99.1-fixture/rust-docs',
                                               '--exclude', 'rust-1.99.1-fixture/rust-docs-json'])
            self.assertIn('--components=rustc,cargo,rust-std-fixture', commands[1])


if __name__ == '__main__':
    unittest.main()
