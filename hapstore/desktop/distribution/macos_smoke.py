#!/usr/bin/env python3
"""Open the app through Launch Services with an empty profile and inspect its window."""
import argparse
import hashlib
import os
from pathlib import Path
import signal
import subprocess
import tempfile
import time


def smoke(app, screenshot=None):
    app = app.resolve()
    suffix = '/Contents/Resources/python/bin/python3.13'
    with tempfile.TemporaryDirectory(prefix='hapstore-finder-') as scratch:
        subprocess.run(['open', '-n', '--env', 'HAPS_HOME=' + scratch, '--env', 'HAPS_NO_DEFAULTS=true',
                        '--env', 'HTREE_CONFIG_DIR=' + scratch + '/hashtree', '--env', 'PATH=/usr/bin:/bin',
                        '--env', 'HAPS_PYTHON=/nonexistent-hapstore-test-python', app], check=True)
        pid = None
        deadline = time.monotonic() + 15
        try:
            while time.monotonic() < deadline and pid is None:
                listing = subprocess.check_output(['ps', '-ax', '-o', 'pid=,command='], text=True, errors='replace')
                for line in listing.splitlines():
                    if ' -B -I ' not in line or ' --haps ' not in line or not line.endswith(' --home ' + scratch):
                        continue
                    candidate, command = line.strip().split(None, 1)
                    interpreter = command.split(' -B -I ', 1)[0]
                    cli = command.split(' --haps ', 1)[1].rsplit(' --home ', 1)[0]
                    if not interpreter.endswith(suffix) or cli != interpreter[:-len(suffix)] + '/Contents/Helpers/haps':
                        continue
                    # Gatekeeper may translocate the bundle. Check its executable
                    # bytes while accepting the system-chosen enclosing path.
                    with open(cli, 'rb') as live, (app / 'Contents/Helpers/haps').open('rb') as expected:
                        if hashlib.file_digest(live, 'sha256').digest() != hashlib.file_digest(expected, 'sha256').digest():
                            continue
                    pid = int(candidate)
                    break
                if pid is None:
                    time.sleep(.15)
            if pid is None:
                raise RuntimeError('Launch Services did not start the bundled interpreter and CLI')
            probe = '''
import AppKit
import CoreGraphics
let pid = Int(CommandLine.arguments[1])!
let deadline = Date().addingTimeInterval(10)
while Date() < deadline {
    let rows = CGWindowListCopyWindowInfo(.optionOnScreenOnly, kCGNullWindowID) as! [[String:Any]]
    for row in rows where row[kCGWindowOwnerPID as String] as? Int == pid &&
            row[kCGWindowLayer as String] as? Int == 0 &&
            row[kCGWindowName as String] as? String == "Iris App Store" {
        print(row[kCGWindowNumber as String] as! Int)
        exit(0)
    }
    Thread.sleep(forTimeInterval: 0.1)
}
exit(1)
'''
            window = subprocess.check_output(['swift', '-e', probe, str(pid)], text=True, timeout=30).strip()
            if screenshot:
                subprocess.run(['screencapture', '-x', '-o', '-l', window, screenshot], check=True)
            print('PASS Launch Services opened the relocated Iris App Store window using its private Python and Haps.')
        finally:
            if pid:
                try:
                    os.kill(pid, signal.SIGTERM)
                    for _ in range(50):
                        time.sleep(.1)
                        os.kill(pid, 0)
                except ProcessLookupError:
                    pass


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('app', type=Path)
    parser.add_argument('--screenshot', type=Path)
    args = parser.parse_args()
    smoke(args.app, args.screenshot)
