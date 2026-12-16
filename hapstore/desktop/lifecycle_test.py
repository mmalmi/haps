"""Drive the Tk controls and real CLI against a disposable, offline signed catalog."""
import argparse
import json
import os
import re
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import tkinter as tk

from hapstore import Haps, Hapstore, social_badge


class Fixture:
    def __init__(self, path, binary):
        self.root, self.binary = path, binary
        self.reader = path / 'reader'
        self.payload = path / 'files'
        self.repo = path / 'catalog'
        self.payload.mkdir()
        self.target = self.cli('reader', 'target')
        self.reader_key = self.cli('reader', 'identity', 'init')
        self.publisher = self.cli('publisher', 'identity', 'init')
        self.auditor = self.cli('auditor', 'identity', 'init')
        for key in (self.publisher, self.auditor):
            self.cli('reader', 'follow', key)

    def cli(self, owner, *args):
        return Haps(self.binary, self.root / owner).run(*map(str, args), as_json=False)

    def pack(self, name, version, target=None, dependency=None, audit=True):
        spec = self.root / 'haps.toml'
        lines = [f'name="{name}"', f'version="{version}"', f'target="{target or self.target}"',
                 'description="Offline field reference for site surveys."']
        if dependency:
            lines += ['[[dependencies]]', f'package="{self.publisher}/{dependency[0]}"',
                      f'release="{dependency[1]}"']
        spec.write_text('\n'.join(lines) + '\n')
        (self.payload / 'reference.txt').write_text(f'{name} {version}\n')
        event = json.loads(self.cli('publisher', 'pack', spec, '--payload', self.payload, '--out', self.repo))
        if audit:
            self.audit(event['id'])
        return event['id']

    def audit(self, release):
        out = self.root / 'signed-audit.json'
        self.cli('auditor', 'attest', release, '--audited', '--note', 'Compared the fixture text.',
                 '--provenance', 'Local lifecycle fixture', '--out', out, '--json')
        self.cli('reader', 'import', out)


def wait(root, until, label, timeout=30):
    deadline = time.monotonic() + timeout
    while not until():
        if time.monotonic() >= deadline:
            raise AssertionError(f'Timed out waiting for {label}')
        root.after(30, root.quit)
        root.mainloop()


def capture(root, destination):
    """Use a window-specific capture; other desktop windows are never captured."""
    if sys.platform == 'darwin':
        swift = ('import CoreGraphics\n'
                 'let wins = CGWindowListCopyWindowInfo(.optionOnScreenOnly, kCGNullWindowID) as! [[String:Any]]\n'
                 'for w in wins where w[kCGWindowOwnerPID as String] as? Int == '+str(os.getpid())+
                 ' && w[kCGWindowLayer as String] as? Int == 0 { print(w[kCGWindowNumber as String]!); break }')
        win = subprocess.check_output(['swift', '-e', swift], text=True).strip()
        assert win.isdecimal(), 'WindowServer could not find Hapstore'
        subprocess.run(['screencapture', '-x', '-o', '-l', win, str(destination)], check=True)
    elif sys.platform.startswith('linux'):
        subprocess.run(['import', '-window', str(root.winfo_id()), str(destination)], check=True)
    elif sys.platform == 'win32':
        import base64
        import ctypes
        from ctypes import wintypes
        user = ctypes.windll.user32
        user.GetAncestor.argtypes = [wintypes.HWND, wintypes.UINT]
        user.GetAncestor.restype = wintypes.HWND
        hwnd = user.GetAncestor(root.winfo_id(), 2)  # GA_ROOT
        script = r"""
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public class WindowCapture {
  [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out Rect r);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
}
'@
$window = [IntPtr][long]$env:HAPSTORE_TEST_WINDOW
[uint32]$owner = 0
$null = [WindowCapture]::GetWindowThreadProcessId($window, [ref]$owner)
if ($owner -ne [uint32]$env:HAPSTORE_TEST_OWNER) { throw "Window owner changed" }
$rect = New-Object WindowCapture+Rect
if (-not [WindowCapture]::GetWindowRect($window, [ref]$rect)) { throw "Window bounds unavailable" }
$bitmap = [Drawing.Bitmap]::new($rect.Right - $rect.Left, $rect.Bottom - $rect.Top)
$graphics = [Drawing.Graphics]::FromImage($bitmap)
$dc = $graphics.GetHdc()
try {
    if (-not [WindowCapture]::PrintWindow($window, $dc, 2)) { throw "Window capture failed" }
} finally { $graphics.ReleaseHdc($dc); $graphics.Dispose() }
try {
    $colors = New-Object 'System.Collections.Generic.HashSet[int]'
    for ($y=4; $y -lt $bitmap.Height -and $colors.Count -lt 8; $y+=7) {
        for ($x=4; $x -lt $bitmap.Width; $x+=7) {
            $null = $colors.Add($bitmap.GetPixel($x, $y).ToArgb())
        }
    }
    if ($colors.Count -lt 8) { throw "Window capture was blank; use a visible interactive desktop" }
    $bitmap.Save($env:HAPSTORE_TEST_SCREENSHOT, [Drawing.Imaging.ImageFormat]::Png)
}
finally { $bitmap.Dispose() }
"""
        encoded = base64.b64encode(script.encode('utf-16le')).decode('ascii')
        with subprocess.Popen(['powershell.exe', '-NoProfile', '-NonInteractive', '-EncodedCommand', encoded],
                              env=dict(os.environ, HAPSTORE_TEST_WINDOW=str(hwnd),
                                       HAPSTORE_TEST_OWNER=str(os.getpid()),
                                       HAPSTORE_TEST_SCREENSHOT=str(destination.resolve()))) as capture:
            try:
                # PrintWindow sends WM_PRINT to the Tk thread. Keep dispatching it.
                wait(root, lambda: capture.poll() is not None, 'window capture', timeout=20)
                if capture.returncode:
                    raise RuntimeError(f'Window capture exited with status {capture.returncode}')
            finally:
                if capture.poll() is None:
                    capture.kill()

    else:
        raise ValueError('No window capture available on this platform.')


def journey(binary, directory, screenshot):
    os.environ.update(HAPS_NO_DEFAULTS='true', HTREE_CONFIG_DIR=str(directory / 'hashtree'),
                      XDG_DATA_HOME=str(directory / 'data'), XDG_CONFIG_HOME=str(directory / 'config'))
    os.environ.pop('NOSTR_RELAYS', None)
    f = Fixture(directory, binary)
    first = f.pack('field-notes', '1.0.0')
    other = f.pack('off-platform', '1.0.0', 'wasm32-wasip2')
    older_atlas = f.pack('atlas', '0.9.0', dependency=('field-notes', first))
    atlas = f.pack('atlas', '1.0.0', dependency=('field-notes', first))
    f.cli('reader', 'source', 'add', 'field', f.repo, '--author', f.publisher)
    haps = Haps(binary, f.reader)
    start = time.monotonic()
    root = tk.Tk()
    app = Hapstore(root, haps, f.reader)
    callback_errors = []

    def report(exception, value, trace):
        callback_errors.append(value)
        sys.excepthook(exception, value, trace)
    root.report_callback_exception = report

    def idle():
        wait(root, lambda: not app.busy, 'CLI operation')
        assert not callback_errors, callback_errors

    def select(release):
        assert release in app.rows, (release, app.rows.keys(), app.status.get())
        app.tree.selection_set(release)
        app.selection_changed()

    def tab(name):
        next(button for button in app.tabs if button.cget('text') == name).invoke()
        idle()

    def check_visible(widget):
        text = []
        if 'text' in widget.configure():
            text.append(str(widget.cget('text')))
        if isinstance(widget, tk.Canvas):
            text.extend(widget.itemcget(item, 'text') for item in widget.find_all()
                        if widget.type(item) == 'text')
        for value in text:
            assert not re.search(r'[a-f0-9]{24,}|npub1[a-z0-9]{16,}|Apple silicon|apple-darwin', value, re.I), value
        for child in widget.winfo_children():
            check_visible(child)

    def act(button, accept):
        assert not button.instate(['disabled']), (button.cget('text'), app.status.get())
        button.invoke()
        assert app.dialog is not None
        check_visible(root)
        (app.apply_button if accept else app.cancel_button).invoke()
        idle()

    identity = f.publisher + '/field-notes'
    try:
        idle()
        assert first in app.rows and atlas in app.rows and other not in app.rows
        check_visible(root)
        assert app.identity_label.cget('text') == 'Publisher name unavailable'
        select(atlas)
        variants = app.versions[f.publisher + '/atlas']
        assert len(variants) == 2 and older_atlas not in app.rows
        app.version_picker.current(next(i for i, row in enumerate(variants) if row['release_id'] == older_atlas))
        app.version_picker.event_generate('<<ComboboxSelected>>')
        assert app.selected()['release_id'] == older_atlas
        print(f'PASS signed native Browse, exact version picker and foreign-target exclusion ({time.monotonic()-start:.3f}s)', flush=True)
        app.term.set('notes')
        app.search_button.invoke()
        idle()
        assert list(app.rows) == [first], (app.rows, app.status.get())
        f.cli('reader', 'alias', 'add', 'fieldwork', f.publisher)
        app.search_button.invoke()
        idle()
        assert app.identity_label.cget('text') == 'By fieldwork', app.identity_label.cget('text')
        badge = social_badge(app.selected())
        assert badge and badge[0] == '#0a84ff' and badge[1] == 'check', badge
        assert app.publisher_avatar.find_all(), 'Publisher avatar and badge were not drawn'
        app.open_selected_publisher()
        root.update()
        assert app.page_stack[-1] == ('publisher', f.publisher)
        check_visible(root)
        app.open_listing(app.selected())
        root.update()
        assert app.page_stack[-1][0] == 'listing'
        check_visible(root)
        app.go_back()
        app.go_back()
        assert not app.page_stack
        print('PASS signed catalog search, publisher avatar/badge, profile and listing pages', flush=True)
        select(first)
        act(app.main_button, False)
        assert not haps.installed()
        act(app.main_button, True)
        assert haps.installed()[identity]['release_id'] == first, app.status.get()
        print('PASS cancel install, GUI install and CLI readback', flush=True)
        f.cli('reader', 'install', f.publisher + '/atlas', '--release', atlas, '--json')
        tab('Installed')
        assert set(app.rows) == {atlas, first}
        select(first)
        act(app.remove_button, False)
        assert identity in haps.installed()
        act(app.remove_button, True)
        assert 'Another installed app needs this one' in app.status.get(), app.status.get()
        assert haps.installed()[identity]['release_id'] == first
        print('PASS CLI install, GUI inventory, cancel removal and dependency protection', flush=True)

        select(atlas)
        act(app.remove_button, True)
        assert set(haps.installed()) == {identity}
        second = f.pack('field-notes', '1.1.0', audit=False)
        app.check_button.invoke()
        idle()
        select(first)
        assert app.checks[identity]['release']['release_id'] == second
        # Unaudited update requires explicit opt-in via checkbox; default state keeps apply disabled.
        app.main_button.invoke()
        assert app.dialog is not None
        check_visible(root)
        assert app.unaudited_check is not None and not app.unaudited_var.get()
        assert app.apply_button.instate(['disabled'])
        app.cancel_button.invoke()
        assert haps.installed()[identity]['release_id'] == first
        # Opting in passes --allow-unaudited for this operation only.
        app.main_button.invoke()
        assert app.unaudited_check is not None
        app.unaudited_check.invoke()
        assert app.unaudited_var.get() and not app.apply_button.instate(['disabled'])
        app.apply_button.invoke()
        idle()
        assert '(unaudited)' in app.status.get() and haps.installed()[identity]['release_id'] == second, app.status.get()
        print('PASS unaudited update requires explicit opt-in and succeeds when confirmed', flush=True)

        # Active warning from a trusted reviewer stays blocked with no skip checkbox.
        warned = f.pack('field-notes', '1.1.5', audit=False)
        warn_file = directory / 'signed-warning.json'
        f.cli('auditor', 'warn', warned, '--note', 'Suspicious fixture build', '--out', warn_file, '--json')
        f.cli('reader', 'import', warn_file)
        app.check_button.invoke()
        idle()
        select(second)
        assert app.checks[identity]['release']['release_id'] == warned
        app.main_button.invoke()
        assert app.dialog is not None
        check_visible(root)
        assert app.unaudited_check is None and app.apply_button.instate(['disabled'])
        app.cancel_button.invoke()
        assert haps.installed()[identity]['release_id'] == second
        print('PASS active trusted warning blocks GUI update with no unaudited bypass', flush=True)

        third_audited = f.pack('field-notes', '1.2.0')
        app.check_button.invoke()
        idle()
        select(second)
        if screenshot:
            root.after(250, root.quit)
            root.mainloop()
            capture(root, screenshot)
        act(app.main_button, False)
        assert haps.installed()[identity]['release_id'] == second
        third = f.pack('field-notes', '1.3.0')
        act(app.main_button, True)
        assert 'changed since you opened it' in app.status.get() and haps.installed()[identity]['release_id'] == second, app.status.get()
        print('PASS update cancellation and changed-candidate rejection', flush=True)
        app.check_button.invoke()
        idle()
        select(second)
        act(app.main_button, True)
        assert haps.installed()[identity]['release_id'] == third
        print('PASS confirmed publisher-preserving update and CLI readback', flush=True)
        app.check_button.invoke()
        idle()
        assert app.checks[identity]['status'] == 'current'
        f.cli('reader', 'remove', identity)
        wait(root, lambda: third not in app.rows and not app.busy, 'external removal')
        f.cli('reader', 'install', identity, '--release', third, '--json')
        wait(root, lambda: third in app.rows and not app.busy, 'external installation')
        select(third)
        act(app.remove_button, True)
        assert not haps.installed() and not app.rows
        print('PASS current status, external removal/reinstall refresh, GUI removal and CLI readback', flush=True)

        # Unaudited fresh install from Browse requires explicit warning checkbox opt-in.
        unofficial = f.pack('trail-log', '0.1.0', audit=False)
        tab('Browse')
        app.term.set('trail')
        app.search_button.invoke()
        idle()
        select(unofficial)
        app.main_button.invoke()
        assert app.dialog is not None
        check_visible(root)
        assert app.unaudited_check is not None and app.apply_button.instate(['disabled'])
        app.unaudited_check.invoke()
        assert not app.apply_button.instate(['disabled'])
        app.apply_button.invoke()
        idle()
        assert '(unaudited)' in app.status.get() and (f.publisher + '/trail-log') in haps.installed(), app.status.get()
        print('PASS unaudited fresh GUI install requires warning opt-in and succeeds when confirmed', flush=True)
    finally:
        if app.dialog:
            app.dialog.destroy()
        app.executor.shutdown(wait=True)
        root.destroy()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--haps', required=True)
    parser.add_argument('--screenshot', type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix='hapstore-desktop-') as scratch:
        journey(str(Path(args.haps).resolve()), Path(scratch), args.screenshot)
