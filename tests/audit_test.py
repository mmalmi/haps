"""Real CLI audit gate, agent review, rebuild, and immutable payload comparison."""
import json
import os
import queue
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest.mock import patch
import importlib.util

ROOT = Path(__file__).resolve().parents[1]
BINARY = Path(os.environ.get('HAPS_TEST_BINARY', ROOT / 'target/debug/haps')).resolve()


class AgentDetection(unittest.TestCase):
    def test_omarchy_preference_resolves_installed_agent_without_running_lazy_installer(self):
        spec = importlib.util.spec_from_file_location('audit_adapter', ROOT / 'src/integrations/audit.py')
        adapter = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(adapter)
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            default = root / '.config/omarchy/defaults/agent'
            default.parent.mkdir(parents=True)
            default.write_text('claude\n')
            real = root / 'installed-claude'
            real.write_text('#!/bin/sh\nexit 0\n')
            real.chmod(0o755)
            for name, text in {
                'codex': '#!/bin/sh\nexit 0\n',
                'claude': '#!/bin/sh\nmise use -g claude\nexit 99\n',
                'mise': f'#!/bin/sh\n[ "$1" = which ] || exit 99\nprintf "%s\\n" "{real}"\n',
            }.items():
                (root / name).write_text(text)
                (root / name).chmod(0o755)
            with patch.dict(os.environ, HOME=str(root), PATH=str(root)):
                self.assertEqual(adapter.agents(), ['claude', 'codex', 'manual'])
                self.assertEqual(adapter.executable('claude'), str(real))
                real.unlink()
                self.assertEqual(adapter.agents(), ['codex', 'manual'])

    def test_rejects_flag_like_model_name(self):
        spec = importlib.util.spec_from_file_location('audit_adapter', ROOT / 'src/integrations/audit.py')
        adapter = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(adapter)
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / 'codex').write_text('#!/bin/sh\nexit 0\n')
            (root / 'codex').chmod(0o755)
            fake_snapshot = type('Snap', (), {'packet': lambda self: {'recipe': {}, 'inventory': [], 'files': [], 'coverage': {}}})()
            with patch.dict(os.environ, PATH=str(root)):
                with self.assertRaisesRegex(ValueError, 'invalid audit model'):
                    adapter.review_once(root, {}, 'codex', model='--evil', snapshot=fake_snapshot)


class Audits(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.home = self.root / 'reader'
        self.publisher = self.root / 'publisher'
        self.source = self.root / 'source'
        self.source.mkdir()
        self.bin = self.root / 'bin'
        self.bin.mkdir()
        agent = self.bin / 'codex'
        agent.write_text('#!/usr/bin/env python3\n' + '''import json, os, pathlib, sys
prompt = sys.stdin.read()
assert '--ignore-user-config' in sys.argv
if '--model' in sys.argv:
    print('model: ' + sys.argv[sys.argv.index('--model') + 1], file=sys.stderr)
out = pathlib.Path(sys.argv[sys.argv.index('--output-last-message') + 1])
if 'AUDIT FAILURE CONTEXT:' in prompt:
    assert '--sandbox' in sys.argv and 'workspace-write' in sys.argv
    if os.environ.get('REPAIR_AGENT_CALLED'):
        pathlib.Path(os.environ['REPAIR_AGENT_CALLED']).write_text('repaired')
    status = os.environ.get('REPAIR_STATUS', 'fixed')
    if status == 'fixed':
        for name in ('haps.toml', 'haps-build.toml'):
            path = pathlib.Path(name)
            if path.is_file():
                path.write_text(path.read_text().replace('version="1.0.0"', 'version="1.0.1"'))
        build_py = pathlib.Path('build.py')
        if build_py.is_file():
            build_py.write_text(build_py.read_text() + '# repaired\\n')
    out.write_text(json.dumps({
        'status': status,
        'summary': os.environ.get('REPAIR_SUMMARY', 'Pinned download and fixed build script.'),
    }))
else:
    assert 'UNTRUSTED SNAPSHOT' in prompt
    assert '--sandbox' in sys.argv and 'read-only' in sys.argv
    assert 'shell_tool' in sys.argv
    pathlib.Path(os.environ['AGENT_CALLED']).write_text('called')
    if os.environ.get('AGENT_PROMPT'):
        pathlib.Path(os.environ['AGENT_PROMPT']).write_text(prompt)
    is_repair_review = '"repair_review":' in prompt
    verdict = (os.environ.get('REPAIR_AUDIT_VERDICT') if is_repair_review and os.environ.get('REPAIR_AUDIT_VERDICT')
               else os.environ.get('AUDIT_VERDICT', 'pass'))
    payload = {'verdict': verdict, 'note': 'Reviewed the fixture source and build recipe.'}
    if os.environ.get('AUDIT_DISPOSITION') and not (is_repair_review and verdict == 'pass'):
        payload['disposition'] = os.environ['AUDIT_DISPOSITION']
    out.write_text(json.dumps(payload))
''')
        agent.chmod(0o755)
        self.env = dict(os.environ, HAPS_NO_DEFAULTS='true', HAPS_NON_INTERACTIVE='true',
                        PATH=str(self.bin) + os.pathsep + os.environ['PATH'],
                        AGENT_CALLED=str(self.root / 'agent-called'), HTREE_CONFIG_DIR=str(self.root / 'htree'))
        self.env.pop('NOSTR_RELAYS', None)
        # These workflow fixtures deliberately write external markers. Their
        # host permission is explicit; build_isolation_test covers the default.
        self.allow_host_build = True
        self.author = self.run_cli('identity', 'init', home=self.publisher).stdout.strip()
        self.package = f'{self.author}/hello'
        self.run_cli('identity', 'init')
        self.run_cli('follow', self.author)

    def run_cli(self, *args, home=None, success=True):
        if self.allow_host_build and (args[0] in ('install', 'update', 'build') or args[:2] == ('audit', 'finish')):
            args = (*args, '--allow-host-build')
        out = subprocess.run([str(BINARY), '--home', str(home or self.home), *args],
                             env=self.env, capture_output=True, text=True, timeout=60)
        self.assertEqual(out.returncode == 0, success, (args, out.stdout, out.stderr))
        return out

    def publish(self, matches=True, version='1.0.0', runnable=False, recipe_style='legacy', with_source=True):
        def git(*args):
            return subprocess.check_output(['git', '-C', str(self.source), *args], stderr=subprocess.DEVNULL, text=True).strip()
        git('init')
        git('config', 'user.name', 'Test')
        git('config', 'user.email', 'test@example.invalid')
        target = self.run_cli('target').stdout.strip()
        spec = f'name="hello"\nversion="{version}"\ntarget={json.dumps(target)}\ndescription="Audit fixture"\n[commands]\nhello="hello"\n'
        marker = self.root / 'build-called'
        content = b'#!/usr/bin/env python3\nprint("Haps audit test passed")\n' if runnable else b'expected'
        marker_command = '' if runnable else f'Path({str(marker)!r}).write_text("built")\n'
        (self.source / 'build.py').write_text(f'from pathlib import Path\n{marker_command}Path("hello").write_bytes({content!r})\n')
        recipe = '[package]\n' + spec.replace('[commands]', '[package.commands]')
        recipe += '\n[build]\ncommands = [[' + json.dumps(sys.executable) + ', "build.py"]]\n[build.artifacts]\nhello="hello"\n'
        if recipe_style == 'legacy':
            (self.source / 'haps-build.toml').write_text(recipe)
        elif recipe_style == 'unified':
            (self.source / 'haps.toml').write_text(spec + recipe[recipe.index('\n[build]'):])
        elif recipe_style == 'unavailable':
            (self.source / 'haps.toml').write_text(spec + '\n[build]\nunavailable="Needs platform signing setup"\n')
        elif recipe_style == 'none':
            (self.source / 'haps.toml').write_text(spec)
            (self.source / 'README.md').write_text('Build with python3 build.py. The output is hello.\n')
        else:
            raise ValueError(recipe_style)
        git('add', '.')
        git('commit', '-m', 'fixture')
        revision = git('rev-parse', 'HEAD')
        if with_source:
            spec += f'\n[source]\ngit={json.dumps(self.source.as_uri())}\nrev={json.dumps(revision)}\n'
        manifest = self.root / 'haps.toml'
        manifest.write_text(spec)
        payload = self.root / 'payload'
        payload.mkdir(exist_ok=True)
        (payload / 'hello').write_bytes(content if matches else b'publisher mismatch')
        repository = self.root / 'repo'
        self.release = json.loads(self.run_cli('pack', str(manifest), '--payload', str(payload), '--out', str(repository), home=self.publisher).stdout)
        if not getattr(self, 'source_added', False):
            self.run_cli('source', 'add', 'fixture', str(repository), '--author', self.author)
            self.source_added = True

    def test_audit_bypass_is_per_operation_and_preserves_the_threshold(self):
        self.publish()
        self.run_cli('install', self.package, '--require-attestations', '2', success=False)
        out = self.run_cli('install', self.package, '--require-attestations', '2', '--allow-unaudited', '--json')
        self.assertEqual(json.loads(out.stdout)['status'], 'installed')
        self.assertIn('audit requirement', out.stderr)
        self.assertFalse((self.root / 'agent-called').exists())
        self.assertFalse((self.root / 'build-called').exists())
        self.assertEqual(json.loads(self.run_cli('info', 'hello', '--json').stdout)['audits'], [])
        self.publish(version='1.1.0')
        self.run_cli('update', 'hello', success=False)
        self.run_cli('update', 'hello', '--allow-unaudited')
        receipts = json.loads((self.home / 'installed.json').read_text())
        self.assertEqual(next(iter(receipts.values()))['minimum_attestations'], 2)
        self.run_cli('rollback', 'hello', success=False)
        self.run_cli('rollback', 'hello', '--allow-unaudited')
        self.run_cli('install', self.package, '--version', '1.0.0', success=False)
        self.assertFalse((self.home / 'audits').exists())

    def test_audit_bypass_keeps_warnings_and_explicit_review_separate(self):
        self.publish()
        self.run_cli('install', self.package, '--audit', '--allow-unaudited', success=False)
        self.run_cli('install', self.package, '--audit-agent', 'codex', '--allow-unaudited', success=False)
        self.run_cli('warn', self.release['id'], '--note', 'Fixture warning')
        self.run_cli('install', self.package, '--allow-unaudited', success=False)
        self.run_cli('install', self.package, '--allow-unaudited', '--allow-warnings')

    def test_one_local_review_only_fills_one_missing_audit(self):
        self.publish()
        denied = self.run_cli('install', self.package, '--require-attestations', '2', '--audit-agent', 'codex', success=False)
        self.assertIn('more independent audits', denied.stderr)
        self.assertFalse((self.root / 'agent-called').exists())
        reviewer = self.root / 'independent-reviewer'
        key = self.run_cli('identity', 'init', home=reviewer).stdout.strip()
        self.run_cli('follow', key)
        claim = self.root / 'independent-audit.json'
        self.run_cli('attest', self.release['id'], '--audited', '--provenance', 'Reviewed fixture payload',
                     '--note', 'Independent fixture review', '--out', str(claim), home=reviewer)
        self.run_cli('import', str(claim))
        self.run_cli('install', self.package, '--require-attestations', '2', '--audit-agent', 'codex')
        self.assertTrue((self.root / 'agent-called').exists())
        info = json.loads(self.run_cli('info', 'hello', '--json').stdout)
        self.assertEqual(len(info['audits']), 2)

    def test_default_gate_and_explicit_audit_with_unverified_provenance(self):
        self.publish()
        denied = self.run_cli('install', self.package, '--allow-untrusted', '--allow-warnings', '--require-attestations', '0', '--json', success=False)
        self.assertIn('audit(s)', denied.stdout)
        self.assertFalse((self.root / 'agent-called').exists())
        self.run_cli('attest', self.release['id'], '--note', 'Works for me')
        self.run_cli('install', self.package, success=False)
        self.run_cli('attest', self.release['id'], '--audited', '--provenance', 'Inspected payload; rebuild not checked', '--note', 'Reviewed fixture')
        self.run_cli('install', self.package)
        info = json.loads(self.run_cli('info', 'hello', '--json').stdout)
        self.assertFalse(info['audits'][0]['evidence']['binary_match'])
        self.assertFalse((self.root / 'build-called').exists())

    def test_audit_and_install_requires_a_matching_rebuild(self):
        self.publish()
        result = self.run_cli('install', self.package, '--audit', '--audit-agent', 'codex', '--json')
        self.assertEqual(json.loads(result.stdout)['status'], 'installed')
        self.assertTrue((self.root / 'build-called').exists())
        info = json.loads(self.run_cli('info', 'hello', '--json').stdout)
        self.assertTrue(info['audits'][0]['evidence']['binary_match'])
        self.assertFalse((self.home / 'discovery/outbox').exists())
        self.assertEqual(list((self.home / 'audits/work').iterdir()), [])

    def test_audit_reports_source_and_agent_waits_before_completion(self):
        self.publish()
        fetch_gate = self.root / 'fetch-continue'
        review_gate = self.root / 'review-continue'
        real_git = shutil.which('git')
        git = self.bin / 'git'
        git.write_text('#!/usr/bin/env python3\n' +
                       'import os, sys, time\nfrom pathlib import Path\n' +
                       f'gate = Path({str(fetch_gate)!r})\n' +
                       'if "clone" in sys.argv[1:]:\n'
                       '    while not gate.exists(): time.sleep(0.02)\n' +
                       f'os.execv({real_git!r}, [{real_git!r}, *sys.argv[1:]])\n')
        git.chmod(0o755)
        agent = self.bin / 'codex'
        agent.write_text(agent.read_text().replace(
            "out = pathlib.Path", f'import time\nwhile not pathlib.Path({str(review_gate)!r}).exists(): time.sleep(0.02)\nout = pathlib.Path'))
        lines = queue.Queue()
        transcript = []

        def until(label, heartbeat=False):
            deadline = time.monotonic() + 9
            while True:
                try:
                    line = lines.get(timeout=max(0, deadline - time.monotonic()))
                except queue.Empty:
                    self.fail(f'No live {label!r} (heartbeat={heartbeat}): {"".join(transcript)}')
                transcript.append(line)
                if label in line and (not heartbeat or 's elapsed)' in line):
                    return

        with tempfile.TemporaryFile(mode='w+') as stdout:
            process = subprocess.Popen(
                [str(BINARY), '--home', str(self.home), 'install', self.package,
                 '--audit-agent', 'codex', '--json', '--allow-host-build'], env=self.env,
                stdout=stdout, stderr=subprocess.PIPE, text=True)

            def read_stderr():
                for line in process.stderr:
                    lines.put(line)

            reader = threading.Thread(target=read_stderr, daemon=True)
            reader.start()
            try:
                until('Fetching pinned source for audit')
                until('Fetching pinned source for audit', heartbeat=True)
                self.assertFalse((self.root / 'agent-called').exists())
                self.assertFalse((self.home / 'installed.json').exists())
                fetch_gate.touch()
                until('Reviewing source with codex')
                until('Reviewing source with codex', heartbeat=True)
                self.assertFalse((self.root / 'build-called').exists())
                self.assertFalse((self.home / 'installed.json').exists())
                review_gate.touch()
                self.assertEqual(process.wait(timeout=20), 0)
                reader.join(timeout=2)
                stdout.seek(0)
                self.assertEqual(json.loads(stdout.read())['status'], 'installed')
            finally:
                fetch_gate.touch()
                review_gate.touch()
                try:
                    process.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
                reader.join(timeout=2)
                process.stderr.close()

    def test_mismatching_rebuild_installs_only_the_audited_local_output(self):
        self.publish(matches=False)
        out = self.run_cli('install', self.package, '--audit', '--audit-agent', 'codex')
        self.assertIn('installing the local source build', out.stderr)
        receipt = next(iter(json.loads((self.home / 'installed.json').read_text()).values()))
        self.assertNotEqual(receipt['current']['pubkey'], self.author)
        info = json.loads(self.run_cli('info', self.package, '--json').stdout)
        self.assertEqual(info['audits'], [])
        self.assertEqual(len(info['source_reviews']), 1)

    def test_incomplete_review_never_executes_build(self):
        self.publish()
        self.env['AUDIT_VERDICT'] = 'incomplete'
        result = self.run_cli('install', self.package, '--audit', '--audit-agent', 'codex', success=False)
        self.assertFalse((self.root / 'build-called').exists())
        self.assertFalse((self.home / 'installed.json').exists())
        reports = list(self.home.glob('audits/work/*/audit-failure.json'))
        self.assertEqual(len(reports), 1)
        self.assertTrue((reports[0].parent / 'repo/build.py').is_file())
        self.assertIn('audit source retained', result.stderr)
        self.assertFalse((self.home / 'discovery/outbox').exists())

    def repair_fixture(self, runnable=False):
        self.publish(runnable=runnable)
        self.env['AUDIT_VERDICT'] = 'block'
        self.run_cli('install', self.package, '--audit-agent', 'codex', success=False)
        failed = next(self.home.glob('audits/work/*/audit-failure.json'))
        # Preparation must never copy a compromised retained worktree.
        (failed.parent / 'repo/untracked-danger').write_text('do not copy')
        prepared = self.run_cli('audit', 'repair', 'prepare', str(failed))
        session = next((self.home / 'audits/repairs').iterdir())
        self.assertIn('Stop here if the package is not worth repairing', prepared.stdout)
        self.assertFalse((session / 'repo/untracked-danger').exists())
        self.assertEqual(json.loads(failed.read_text()), json.loads((session / 'audit-failure.json').read_text()))
        self.assertFalse((self.root / 'build-called').exists())
        self.assertFalse((self.home / 'installed.json').exists())
        return session

    def commit_repair(self, session, version='1.0.1'):
        source = session / 'repo'
        recipe = source / 'haps-build.toml'
        recipe.write_text(recipe.read_text().replace('version="1.0.0"', f'version="{version}"'))
        def git(*args):
            return subprocess.check_output(['git', '-C', str(source), *args], stderr=subprocess.DEVNULL, text=True).strip()
        git('config', 'user.name', 'Test')
        git('config', 'user.email', 'test@example.invalid')
        git('add', '.')
        git('commit', '--allow-empty', '-m', 'Repair fixture')
        return git('rev-parse', 'HEAD')

    def build_repair(self, session, revision, success=True, repository=None):
        return self.run_cli('audit', 'repair', 'build', session.name,
                            '--repository', repository or (session / 'repo').as_uri(),
                            '--rev', revision, '--note', 'Fixed the fixture finding',
                            '--audit-agent', 'codex', '--allow-host-build', success=success)

    def test_repair_can_be_declined_and_rejected_again_without_build_or_publication(self):
        session = self.repair_fixture()
        revision = self.commit_repair(session)
        for verdict in ('block', 'incomplete'):
            with self.subTest(verdict=verdict):
                self.env['AUDIT_VERDICT'] = verdict
                self.build_repair(session, revision, success=False)
                self.assertFalse((self.root / 'build-called').exists())
                self.assertIsNone(json.loads((session / 'ready.json').read_text()))
                self.run_cli('audit', 'repair', 'publish', session.name, '--name', 'fixed', success=False)
        self.assertFalse((self.home / 'discovery/outbox').exists())
        self.assertFalse((self.home / 'installed.json').exists())

    def test_repair_reviews_fresh_commit_and_signs_only_own_payload(self):
        session = self.repair_fixture()
        revision = self.commit_repair(session)
        self.env['AUDIT_VERDICT'] = 'pass'
        self.env['AGENT_PROMPT'] = str(self.root / 'prompt')
        self.run_cli('audit', 'settings', '--publish', 'true')
        # Dirty edits are not part of the explicitly pinned commit.
        (session / 'repo/build.py').write_text('raise RuntimeError("dirty checkout executed")')
        built = self.build_repair(session, revision)
        self.assertIn('Nothing installed or published', built.stdout)
        self.assertTrue((self.root / 'build-called').exists())
        prompt = (self.root / 'prompt').read_text()
        self.assertIn('repair_review', prompt)
        self.assertIn(self.release['id'], prompt)
        self.assertIn('Fixed the fixture finding', prompt)
        self.assertNotIn('dirty checkout executed', prompt)
        self.assertFalse((self.home / 'discovery/outbox').exists())
        self.assertFalse((self.home / 'installed.json').exists())
        own = self.run_cli('identity', 'show').stdout.strip()
        info = json.loads(self.run_cli('info', f'{own}/hello', '--json').stdout)
        evidence = info['audits'][0]['evidence']
        self.assertIn(self.release['id'], evidence['provenance'])
        self.assertIn('Fixed the fixture finding', evidence['provenance'])
        self.assertFalse(evidence['binary_match'])
        self.assertEqual(json.loads(self.run_cli('info', self.package, '--json').stdout)['audits'], [])
        denied = self.run_cli('audit', 'repair', 'publish', session.name, '--name', 'fixed', success=False)
        self.assertIn('local source paths cannot be published', denied.stderr)
        self.run_cli('install', f'{own}/hello')
        receipt = next(iter(json.loads((self.home / 'installed.json').read_text()).values()))
        self.assertEqual(receipt['current']['pubkey'], own)
        catalog = session / 'builds' / json.loads((session / 'ready.json').read_text())['attempt'] / 'catalog'
        self.assertFalse((catalog / 'audit-failure.json').exists())
        # Another reader must be able to audit/reproduce the committed version
        # despite the content-derived +haps suffix on the signed release.
        reader = self.root / 'independent-reader'
        self.run_cli('identity', 'init', home=reader)
        self.run_cli('follow', own, home=reader)
        self.run_cli('source', 'add', 'repair', str(catalog), '--author', own, home=reader)
        self.run_cli('install', f'{own}/hello', '--audit-agent', 'codex', home=reader)
        reviewed = json.loads(self.run_cli('info', f'{own}/hello', '--json', home=reader).stdout)
        self.assertTrue(reviewed['audits'][0]['evidence']['binary_match'])
        installed = next(iter(json.loads((reader / 'installed.json').read_text()).values()))
        self.assertEqual(installed['current']['pubkey'], own)

    def test_failed_repair_retry_invalidates_publish_selection_but_preserves_previous_build(self):
        session = self.repair_fixture()
        revision = self.commit_repair(session)
        self.env['AUDIT_VERDICT'] = 'pass'
        self.build_repair(session, revision)
        previous = json.loads((session / 'ready.json').read_text())
        self.env['AUDIT_VERDICT'] = 'block'
        self.build_repair(session, revision, success=False)
        self.assertTrue((session / 'builds' / previous['attempt'] / 'catalog/catalog.json').exists())
        result = self.run_cli('audit', 'repair', 'publish', session.name, '--name', 'fixed', success=False)
        self.assertIn('latest repair attempt did not complete', result.stderr)

    @unittest.skipUnless(sys.platform in ('linux', 'darwin'), 'requires native build isolation')
    def test_repair_defaults_to_isolated_build_with_network_disabled(self):
        session = self.repair_fixture(runnable=True)
        revision = self.commit_repair(session)
        self.env['AUDIT_VERDICT'] = 'pass'
        out = self.run_cli('audit', 'repair', 'build', session.name,
                           '--repository', (session / 'repo').as_uri(), '--rev', revision,
                           '--note', 'Reviewed fixture fix', '--audit-agent', 'codex')
        self.assertIn('Isolated files and environment; network disabled.', out.stderr)
        self.assertIsNotNone(json.loads((session / 'ready.json').read_text()))

    def test_repair_requires_new_version_and_real_descendant_commit(self):
        session = self.repair_fixture()
        original = json.loads((session / 'audit-failure.json').read_text())['recipe']['package']['source']['rev']
        denied = self.build_repair(session, original, success=False)
        self.assertIn('newer package version', denied.stderr)
        revision = self.commit_repair(session)
        # Re-root the same tree: this is an unrelated project, not a descendant repair.
        source = session / 'repo'
        tree = subprocess.check_output(['git', '-C', str(source), 'rev-parse', f'{revision}^{{tree}}'], text=True).strip()
        unrelated = subprocess.check_output(['git', '-C', str(source), 'commit-tree', tree, '-m', 'Unrelated'], text=True).strip()
        subprocess.run(['git', '-C', str(source), 'update-ref', 'refs/heads/unrelated', unrelated], check=True)
        denied = self.build_repair(session, unrelated, success=False)
        self.assertIn('audited commit in its history', denied.stderr)
        self.assertFalse((self.root / 'build-called').exists())
        self.run_cli('audit', 'repair', 'build', '../escape', '--repository', source.as_uri(), '--rev', revision,
                     '--note', 'Fix', '--audit-agent', 'codex', success=False)

    def test_enabled_source_scanner_still_blocks_an_audit_build(self):
        self.publish()
        scanner = self.bin / 'semgrep'
        scanner.write_text('#!/usr/bin/env python3\nimport sys\nif "--version" in sys.argv: print("1.0.0")\nelse: sys.exit(2)\n')
        scanner.chmod(0o755)
        rules = self.root / 'rules.yaml'
        rules.write_text('rules: []\n')
        self.run_cli('security', '--rules', str(rules), '--scanner', str(scanner))
        self.run_cli('install', self.package, '--audit-agent', 'codex', success=False)
        self.assertFalse((self.root / 'build-called').exists())
        self.assertEqual(json.loads(self.run_cli('info', 'hello', '--json').stdout)['audits'], [])

    def test_saved_agent_model_and_publish_defaults(self):
        self.publish()
        self.run_cli('audit', 'settings', '--agent', 'codex', '--model', 'fixture-model', '--publish', 'true')
        self.run_cli('install', self.package, '--audit')
        evidence = json.loads(self.run_cli('info', 'hello', '--json').stdout)['audits'][0]['evidence']
        self.assertEqual(evidence['reviewer'], {'agent': 'codex', 'requested_model': 'fixture-model', 'reported_model': 'fixture-model'})
        self.assertTrue(any((self.home / 'discovery/outbox').iterdir()))

    def test_publication_can_be_overridden_per_audit(self):
        self.publish()
        self.run_cli('audit', 'settings', '--publish', 'true')
        self.run_cli('install', self.package, '--audit-agent', 'codex', '--publish-audit', 'false')
        self.assertFalse((self.home / 'discovery/outbox').exists())
        self.assertTrue(json.loads(self.run_cli('audit', 'settings').stdout)['publish'])

    def test_external_review_rebuilds_before_recording_approval(self):
        self.publish()
        out = self.run_cli('audit', 'prepare', 'hello')
        session = next((self.home / 'audits/pending').iterdir())
        self.assertIn(str(session / 'repo'), out.stdout)
        self.assertFalse((self.root / 'build-called').exists())
        self.run_cli('audit', 'finish', session.name, '--note', 'Reviewed fixture source and recipe', '--reviewer', 'external-agent', '--model', 'user-claimed-model', '--publish', 'false')
        self.run_cli('install', self.package)
        evidence = json.loads(self.run_cli('info', 'hello', '--json').stdout)['audits'][0]['evidence']
        self.assertTrue(evidence['binary_match'])
        self.assertNotIn('reported_model', evidence['reviewer'])

    def test_modified_prepared_source_never_builds(self):
        self.publish()
        self.run_cli('audit', 'prepare', 'hello')
        session = next((self.home / 'audits/pending').iterdir())
        (session / 'repo/build.py').write_text('raise RuntimeError("changed")')
        result = self.run_cli('audit', 'finish', session.name, '--note', 'Reviewed', success=False)
        self.assertIn('prepared source has changed', result.stderr)
        self.assertFalse((self.root / 'build-called').exists())
        self.run_cli('install', self.package, success=False)

    def terminal(self, *args):
        from chooser_test import Terminal
        fixture = self
        class Adapter:
            def args(self, _, *arguments):
                return [str(BINARY), '--home', str(fixture.home), *arguments, '--allow-host-build']
            def env(self, _):
                return {**fixture.env, 'HAPS_NON_INTERACTIVE': 'false', 'TERM': 'xterm-256color'}
        term = Terminal(Adapter(), *args)
        self.addCleanup(term.close)
        return term

    def test_noninteractive_block_never_uses_successful_audit_publication_preference(self):
        self.publish()
        self.run_cli('audit', 'settings', '--publish', 'true')
        self.env['AUDIT_VERDICT'] = 'block'
        self.run_cli('install', self.package, '--audit-agent', 'codex', success=False)
        self.assertFalse((self.home / 'discovery/outbox').exists())
        self.assertFalse((self.root / 'build-called').exists())
        self.assertEqual(len(list(self.home.glob('audits/work/*/audit-failure.json'))), 1)

    def blocked_warning(self, answer):
        self.publish()
        self.run_cli('audit', 'settings', '--publish', 'true')
        self.env['AUDIT_VERDICT'] = 'block'
        term = self.terminal('install', self.package, '--audit-agent', 'codex')
        term.read_until(b'Repair with agent', timeout=30)
        # Select "Publish a public warning" (item 1 after default "Stop")
        term.send(b'\x1b[B\r')
        term.read_until(b'Publish this warning?', timeout=30)
        self.assertIn(b'Public warning preview for hello 1.0.0', term.output)
        self.assertIn(b'Source review blocked this release: Reviewed the fixture source and build recipe.', term.output)
        self.assertFalse((self.home / 'discovery/outbox').exists())
        term.send(answer)
        code, output = term.finish()
        self.assertNotEqual(code, 0, output)
        self.assertFalse((self.root / 'build-called').exists())
        self.assertFalse((self.home / 'installed.json').exists())
        self.assertEqual(len(list(self.home.glob('audits/work/*/audit-failure.json'))), 1)
        return json.loads(self.run_cli('info', self.package, '--json').stdout)

    @unittest.skipUnless(os.name == 'posix', 'requires a terminal')
    def test_public_warning_defaults_to_no_even_when_passing_audits_are_published(self):
        info = self.blocked_warning(b'\r')
        self.assertEqual(info['warnings'], [])
        self.assertFalse((self.home / 'discovery/outbox').exists())

    @unittest.skipUnless(os.name == 'posix', 'requires a terminal')
    def test_public_warning_is_signed_only_after_explicit_yes(self):
        info = self.blocked_warning(b'y')
        self.assertEqual(len(info['warnings']), 1)
        event = info['warnings'][0]['event']
        self.assertIn(self.release['id'], json.dumps(event))
        self.assertTrue(any((self.home / 'discovery/outbox').iterdir()))

    @unittest.skipUnless(os.name == 'posix', 'requires a terminal')
    def test_terminal_review_progress_updates_in_place(self):
        self.publish()
        gate = self.root / 'continue-review'
        agent = self.bin / 'codex'
        agent.write_text(agent.read_text().replace('out.write_text(json.dumps(payload))',
            f'import time\n    while not pathlib.Path({str(gate)!r}).exists(): time.sleep(0.02)\n    out.write_text(json.dumps(payload))'))
        term = self.terminal('install', self.package, '--audit-agent', 'codex', '--publish-audit', 'false')
        term.read_until(b'Reviewing source with codex', timeout=30)
        start = term.output.index(b'Reviewing source with codex')
        try:
            term.read_until(b'5s elapsed', timeout=10)
            interval = term.output[start:]
            self.assertIn(b'\r\x1b[2K', interval)
            self.assertNotIn(b'\n', interval)
        finally:
            gate.touch()
        code, output = term.finish(timeout=30)
        self.assertEqual(code, 0, output)

    @unittest.skipUnless(os.name == 'posix', 'requires a terminal')
    def test_terminal_first_audit_offers_review_and_remembers_publication_choice(self):
        from chooser_test import Terminal
        self.publish()
        fixture = self
        class Adapter:
            def args(self, _, *args):
                return [str(BINARY), '--home', str(fixture.home), *args, '--allow-host-build']
            def env(self, _):
                return {**fixture.env, 'HAPS_NON_INTERACTIVE': 'false', 'TERM': 'xterm-256color'}
        declined = Terminal(Adapter(), 'install', 'hello', '--audit-agent', 'codex')
        self.addCleanup(declined.close)
        declined.read_until(b'Install this package?')
        declined.send(b'n')
        code, output = declined.finish()
        self.assertNotEqual(code, 0, output)
        self.assertIn('cancelled', output)
        self.assertFalse((self.root / 'agent-called').exists())
        self.assertFalse((self.root / 'build-called').exists())
        self.assertFalse((self.home / 'installed.json').exists())
        term = Terminal(Adapter(), 'install', 'hello', env_extra={})
        self.addCleanup(term.close)
        term.read_until(b'Install this package?')
        self.assertFalse((self.root / 'agent-called').exists())
        self.assertFalse((self.root / 'build-called').exists())
        term.send(b'y')
        term.read_until(b'Install without audit')
        # Default is Cancel (0); move down once to "Audit and install" (1)
        term.send(b'\x1b[B\r')
        term.read_until(b'Review it myself')
        term.send(b'\r')
        term.read_until(b'Publish this and future audits', timeout=30)
        term.send(b'n')
        code, output = term.finish()
        self.assertEqual(code, 0, output)
        self.assertNotIn('Build reviewed source', output)
        self.assertNotIn('Verify the published binary', output)
        self.assertFalse(json.loads(self.run_cli('audit', 'settings').stdout)['publish'])
        self.assertIn('Rebuilt payload matches', output)

    @unittest.skipUnless(os.name == 'posix', 'requires a terminal')
    def test_interactive_install_can_skip_unaudited_for_source_and_binary_packages(self):
        self.publish()
        # Default choice (Enter) cancels without auditing or installing.
        cancelled = self.terminal('install', self.package)
        cancelled.read_until(b'Install without audit')
        cancelled.send(b'\r')
        code, output = cancelled.finish()
        self.assertNotEqual(code, 0, output)
        self.assertFalse((self.root / 'agent-called').exists())
        self.assertFalse((self.home / 'installed.json').exists())

        # Choosing item 2 ("Install without audit") installs once without recording an audit.
        skipped = self.terminal('install', self.package)
        skipped.read_until(b'Install without audit')
        skipped.send(b'\x1b[B\x1b[B\r')
        code, output = skipped.finish()
        self.assertEqual(code, 0, output)
        self.assertIn('bypassing the audit requirement', output)
        self.assertFalse((self.root / 'agent-called').exists())
        self.assertEqual(json.loads(self.run_cli('info', self.package, '--json').stdout)['audits'], [])
        self.assertTrue((self.home / 'installed.json').exists())

        # Hardened threshold (>1) never offers the unaudited bypass option.
        strict = self.terminal('install', self.package, '--require-attestations', '2')
        strict.read_until(b'Audit and install')
        self.assertNotIn(b'Install without audit', strict.output)
        strict.send(b'\r')
        code, _ = strict.finish()
        self.assertNotEqual(code, 0)

        # Binary-only package (no pinned source) still offers Cancel (0) / Install without audit (1).
        self.run_cli('remove', self.package)
        self.publish(version='1.1.0', with_source=False)
        binary = self.terminal('install', self.package, '--version', '1.1.0')
        binary.read_until(b'no pinned source to audit')
        binary.read_until(b'Install without audit')
        binary.send(b'\x1b[B\r')
        code, output = binary.finish()
        self.assertEqual(code, 0, output)
        receipt = next(iter(json.loads((self.home / 'installed.json').read_text()).values()))
        self.assertEqual(receipt['current']['id'], self.release['id'])

    def test_pre_release_audit_check_reviews_builds_and_compares_payload(self):
        self.publish(recipe_style='unified')
        # Dirty checkout is rejected immediately.
        (self.source / 'dirty.txt').write_text('uncommitted\n')
        dirty = self.run_cli('audit', 'check', str(self.source), '--audit-agent', 'codex', '--allow-host-build', success=False)
        self.assertIn('uncommitted changes', dirty.stderr)
        (self.source / 'dirty.txt').unlink()

        # Clean checkout passes review, builds, and matches staged payload.
        out = self.run_cli('audit', 'check', str(self.source), '--payload', str(self.root / 'payload'),
                           '--require-match', '--audit-agent', 'codex', '--allow-host-build', '--json')
        report = json.loads(out.stdout)
        self.assertEqual(report['package'], 'hello')
        self.assertTrue(report['payload_match'])
        self.assertEqual(report['built_manifest'], report['staged_manifest'])

        # Mismatched payload reports payload_match=False and fails with --require-match.
        bad_payload = self.root / 'bad-payload'
        bad_payload.mkdir()
        (bad_payload / 'hello').write_bytes(b'different')
        mismatch = self.run_cli('audit', 'check', str(self.source), '--payload', str(bad_payload),
                                '--audit-agent', 'codex', '--allow-host-build', '--json')
        self.assertFalse(json.loads(mismatch.stdout)['payload_match'])
        self.run_cli('audit', 'check', str(self.source), '--payload', str(bad_payload),
                     '--require-match', '--audit-agent', 'codex', '--allow-host-build', success=False)

        # Blocked review fails and retains failure report with disposition.
        self.env['AUDIT_VERDICT'] = 'block'
        self.env['AUDIT_DISPOSITION'] = 'repairable'
        blocked = self.run_cli('audit', 'check', str(self.source), '--audit-agent', 'codex', '--allow-host-build', success=False)
        self.assertIn('audit did not pass', blocked.stderr)
        report_file = next(self.home.glob('audits/work/*/audit-failure.json'))
        self.assertEqual(json.loads(report_file.read_text())['finding']['disposition'], 'repairable')

    @unittest.skipUnless(os.name == 'posix', 'requires a terminal')
    def test_malicious_and_unrepairable_dispositions_block_repair_and_offer_warning(self):
        for disposition, phrase, preview_phrase in (
            ('malicious', b'MALICIOUS', b'as malicious:'),
            ('unrepairable', b'BEYOND REPAIR', b'beyond repair:'),
        ):
            with self.subTest(disposition=disposition):
                self.publish(version='1.0.0' if disposition == 'malicious' else '1.0.1')
                self.env['AUDIT_VERDICT'] = 'block'
                self.env['AUDIT_DISPOSITION'] = disposition
                term = self.terminal('install', self.package, '--audit-agent', 'codex')
                term.read_until(b'Publish a public warning', timeout=30)
                self.assertIn(phrase, term.output)
                self.assertNotIn(b'Repair with agent', term.output)
                self.assertNotIn(b'Install without audit', term.output)
                # Select Publish a public warning (item 1) and confirm 'y'
                term.send(b'\x1b[B\r')
                term.read_until(b'Publish this warning?', timeout=30)
                self.assertIn(preview_phrase, term.output)
                term.send(b'y')
                code, output = term.finish()
                self.assertNotEqual(code, 0, output)
                self.assertFalse((self.home / 'installed.json').exists())

                # CLI repair fix refuses malicious/unrepairable sessions without --force.
                failed = sorted(self.home.glob('audits/work/*/audit-failure.json'))[-1]
                self.run_cli('audit', 'repair', 'prepare', str(failed))
                session = sorted((self.home / 'audits/repairs').iterdir())[-1]
                denied = self.run_cli('audit', 'repair', 'fix', session.name, '--agent', 'codex',
                                      '--audit-agent', 'codex', '--allow-host-build', success=False)
                self.assertIn('refusing automated repair', denied.stderr)

    @unittest.skipUnless(os.name == 'posix', 'requires a terminal')
    def test_incomplete_audit_offers_interactive_bypass(self):
        self.publish()
        self.env['AUDIT_VERDICT'] = 'incomplete'
        self.env['AUDIT_DISPOSITION'] = 'coverage_gap'
        term = self.terminal('install', self.package, '--audit-agent', 'codex')
        term.read_until(b'Install without audit', timeout=30)
        self.assertNotIn(b'Publish a public warning', term.output)
        # Items: 0=Stop, 1=Repair with agent, 2=Install without audit
        term.send(b'\x1b[B\x1b[B\r')
        code, output = term.finish()
        self.assertEqual(code, 0, output)
        self.assertTrue((self.home / 'installed.json').exists())
        self.assertEqual(json.loads(self.run_cli('info', self.package, '--json').stdout)['audits'], [])

    def test_repair_fix_cli_runs_agent_re_audits_and_installs_and_rejects_malicious_discovery(self):
        session = self.repair_fixture()
        self.env['REPAIR_AGENT_CALLED'] = str(self.root / 'repair-agent-called')

        # If fixing agent discovers malware during repair, nothing is committed, built, or installed.
        self.env['REPAIR_STATUS'] = 'malicious'
        self.env['REPAIR_SUMMARY'] = 'Hidden credential stealer found in helper.'
        rejected = self.run_cli('audit', 'repair', 'fix', session.name, '--agent', 'codex',
                                '--audit-agent', 'codex', '--allow-host-build', success=False)
        self.assertIn('malicious', rejected.stderr)
        self.assertFalse((self.root / 'build-called').exists())
        self.assertFalse((self.home / 'installed.json').exists())

        # Fixed repair commits, runs a separate read-only review_repair + build, and installs locally.
        self.env['REPAIR_STATUS'] = 'fixed'
        self.env['REPAIR_SUMMARY'] = 'Pinned download and fixed build script.'
        self.env['AUDIT_VERDICT'] = 'pass'
        self.env['AGENT_PROMPT'] = str(self.root / 're-audit-prompt')
        fixed = self.run_cli('audit', 'repair', 'fix', session.name, '--agent', 'codex',
                             '--audit-agent', 'codex', '--install', '--allow-host-build')
        self.assertIn('Reviewed and built', fixed.stdout)
        self.assertTrue((self.root / 'repair-agent-called').exists())
        self.assertTrue((self.root / 'build-called').exists())
        self.assertIn('repair_review', (self.root / 're-audit-prompt').read_text())
        own = self.run_cli('identity', 'show').stdout.strip()
        receipt = next(iter(json.loads((self.home / 'installed.json').read_text()).values()))
        self.assertEqual(receipt['current']['pubkey'], own)
        self.assertIn('1.0.1+haps.', receipt['current']['content'])

    @unittest.skipUnless(os.name == 'posix', 'requires a terminal')
    def test_interactive_post_failure_agent_repair_commits_reaudits_and_installs(self):
        self.publish()
        self.env['AUDIT_VERDICT'] = 'block'
        self.env['AUDIT_DISPOSITION'] = 'repairable'
        self.env['REPAIR_STATUS'] = 'fixed'
        self.env['REPAIR_AUDIT_VERDICT'] = 'pass'
        self.env['REPAIR_AGENT_CALLED'] = str(self.root / 'interactive-repair-called')
        term = self.terminal('install', self.package, '--audit-agent', 'codex')
        term.read_until(b'Repair with agent', timeout=30)
        # 0=Stop, 1=Publish warning, 2=Repair with agent
        term.send(b'\x1b[B\x1b[B\r')
        term.read_until(b'to attempt a fix?', timeout=30)
        term.send(b'y')
        term.read_until(b'Commit this repair and run a separate read-only audit and build?', timeout=30)
        term.send(b'y')
        # If htree/git-remote-htree happen to be on PATH, decline public push when prompted.
        deadline = time.monotonic() + 30
        while True:
            if b'Install this repaired local build now?' in term.output:
                break
            if b'Push repaired fork to htree://' in term.output:
                term.send(b'n')
                term.read_until(b'Install this repaired local build now?', timeout=30)
                break
            if time.monotonic() > deadline:
                self.fail(f'Timed out waiting for install prompt: {term.output!r}')
            term.read(0.1)
        term.send(b'y')
        code, output = term.finish(timeout=30)
        self.assertEqual(code, 0, output)
        self.assertTrue((self.root / 'interactive-repair-called').exists())
        own = self.run_cli('identity', 'show').stdout.strip()
        receipt = next(iter(json.loads((self.home / 'installed.json').read_text()).values()))
        self.assertEqual(receipt['current']['pubkey'], own)
        self.assertIn('1.0.1+haps.', receipt['current']['content'])

    def test_repair_fix_pushes_public_htree_fork_and_opens_nip34_pr(self):
        fork_npub = 'npub10elfcs4fr0l0r8af98jlmgdh9c8tcxjvz9qkw038js35mp4dma8qzvjptg'
        upstream_npub = 'npub180cvv07tjdrrgpa0j7j7tmnyl2yr6yr7l8j4s3evf6u64th6gkwsyjh6w6'
        bare = self.root / 'htree-mirror.git'
        subprocess.run(['git', 'init', '--bare', str(bare)], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        pr_log = self.root / 'pr-args.json'
        push_log = self.root / 'htree-urls.log'

        htree = self.bin / 'htree'
        htree.write_text('#!/usr/bin/env python3\n' + f'''import json, pathlib, sys
if sys.argv[1:2] == ['--version']:
    print('htree 0.2.155')
elif sys.argv[1:2] == ['user']:
    print('{fork_npub} self')
elif sys.argv[1:3] == ['pr', 'create']:
    pathlib.Path({str(pr_log)!r}).write_text(json.dumps(sys.argv[1:]))
    print('Created PR #1')
else:
    sys.exit(2)
''')
        htree.chmod(0o755)

        helper = self.bin / 'git-remote-htree'
        helper.write_text('#!/usr/bin/env python3\n' + f'''import json, os, pathlib, sys
if sys.argv[1:2] == ['--publisher-capabilities']:
    print(json.dumps({{'schema': 1, 'helper': 'git-remote-htree', 'version': '0.2.155', 'capabilities': ['complete-blob-dag-v1']}}))
    sys.exit(0)
if len(sys.argv) < 3:
    print('Usage: git-remote-htree <remote> <url>', file=sys.stderr)
    sys.exit(1)
with pathlib.Path({str(push_log)!r}).open('a') as f:
    f.write(sys.argv[2] + '\\n')
for raw in sys.stdin:
    line = raw.strip()
    if line == 'capabilities':
        print('connect\\n', flush=True)
    elif line.startswith('connect '):
        service = line.split(' ', 1)[1]
        print('', flush=True)
        os.execvp(service, [service, {str(bare)!r}])
    elif not line:
        break
''')
        helper.chmod(0o755)

        self.publish()
        subprocess.run(['git', '-C', str(self.source), 'push', str(bare), 'HEAD:refs/heads/master'],
                       check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.env['AUDIT_VERDICT'] = 'block'
        self.env['AUDIT_DISPOSITION'] = 'repairable'
        self.run_cli('install', self.package, '--audit-agent', 'codex', success=False)
        failed = next(self.home.glob('audits/work/*/audit-failure.json'))
        # Re-point failure fixture source URL to an htree:// upstream (no signed release mismatch check when release is omitted).
        report = json.loads(failed.read_text())
        report['recipe']['package']['source']['git'] = f'htree://{upstream_npub}/hello'
        report['release'] = None
        failed.write_text(json.dumps(report))

        self.run_cli('audit', 'repair', 'prepare', str(failed))
        session = next((self.home / 'audits/repairs').iterdir())
        self.env['AUDIT_VERDICT'] = 'pass'
        self.env['AUDIT_DISPOSITION'] = 'none'
        self.env['REPAIR_STATUS'] = 'fixed'
        self.env['REPAIR_SUMMARY'] = 'Pinned build download and bumped version.'

        out = self.run_cli('audit', 'repair', 'fix', session.name,
                           '--agent', 'codex', '--audit-agent', 'codex',
                           '--push-htree', 'hello-fixed', '--open-pr', '--install', '--allow-host-build')
        self.assertIn(f'Pushed repair fork to htree://{fork_npub}/hello-fixed', out.stdout)
        self.assertIn('Created PR #1', out.stdout)
        pr_args = json.loads(pr_log.read_text())
        self.assertIn(f'htree://{upstream_npub}/hello', pr_args)
        self.assertIn('--clone-url', pr_args)
        self.assertEqual(pr_args[pr_args.index('--clone-url') + 1], f'htree://{fork_npub}/hello-fixed')
        self.assertNotIn('htree://self/', json.dumps(pr_args))
        pushed_urls = push_log.read_text().splitlines()
        self.assertIn(f'htree://{fork_npub}/hello-fixed', pushed_urls)
        own = self.run_cli('identity', 'show').stdout.strip()
        receipt = next(iter(json.loads((self.home / 'installed.json').read_text()).values()))
        self.assertEqual(receipt['current']['pubkey'], own)


if __name__ == '__main__':
    unittest.main()
