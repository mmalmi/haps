#!/usr/bin/env python3
"""Create a local desktop launcher for a Haps executable and a Tk-enabled Python."""
import argparse
import os
from pathlib import Path
import plistlib
import shlex
import shutil
import struct
import subprocess
import sys
import tempfile


# Rasterized from catalog-web/public/mark.svg with rsvg-convert at 256 × 256.
ICON = Path(__file__).resolve().with_name('hapstore.png')


def executable(value):
    # A stable command symlink should keep following package upgrades.
    value = os.path.expanduser(value)
    found = shutil.which(value)
    if not found and Path(value).is_file() and os.access(value, os.X_OK):
        found = value
    if not found:
        raise ValueError(f'Executable unavailable: {value}')
    path = os.path.abspath(found)
    if any(ord(ch) < 32 for ch in path):
        raise ValueError('Executable paths must use printable characters.')
    return path


def macos_bundle(output, script_text):
    app = output / 'Hapstore.app'
    with tempfile.TemporaryDirectory(dir=output) as temp:
        contents = Path(temp) / 'Contents'
        binary, resources = contents / 'MacOS', contents / 'Resources'
        binary.mkdir(parents=True)
        resources.mkdir()
        script = binary / 'Hapstore'
        script.write_bytes(script_text.encode('utf-8'))
        script.chmod(0o755)
        # ic08 is the standard 256px PNG entry in an Apple icon.
        png = ICON.read_bytes()
        (resources / 'Hapstore.icns').write_bytes(
            struct.pack('>4sI4sI', b'icns', len(png)+16, b'ic08', len(png)+8) + png)
        (contents / 'Info.plist').write_bytes(plistlib.dumps({
            'CFBundleName': 'Hapstore', 'CFBundleDisplayName': 'Hapstore',
            'CFBundleIdentifier': 'to.iris.haps.hapstore', 'CFBundleExecutable': 'Hapstore',
            'CFBundleIconFile': 'Hapstore.icns', 'CFBundlePackageType': 'APPL',
            'CFBundleInfoDictionaryVersion': '6.0', 'CFBundleVersion': '1',
        }))
        app.mkdir()  # A separate installation owns any existing bundle.
        try:
            contents.rename(app / 'Contents')
        except OSError:
            app.rmdir()
            raise
    return app


def macos(output, haps, python):
    return macos_bundle(output, '#!/bin/sh\nexport HAPS_PYTHON=' + shlex.quote(python) +
                        '\nexec ' + shlex.quote(haps) + ' gui\n')


def desktop_arg(text):
    # Desktop Entry string unescaping precedes Exec quoting and field expansion.
    argument = ''.join(('\\' if c in '\\"$\x60' else '') + ('%%' if c == '%' else c) for c in text)
    return '"' + argument.replace('\\', '\\\\') + '"'


def linux_entry(output, command, icon):
    target = output / 'Hapstore.desktop'
    with target.open('x', encoding='utf-8', newline='\n') as file:
        file.write('[Desktop Entry]\nType=Application\nName=Hapstore\nExec=' + command +
                   '\nIcon=' + icon + '\nTerminal=false\nCategories=System;PackageManager;\n')
    target.chmod(0o755)
    return target


def linux(output, haps, python):
    command = 'env ' + desktop_arg('HAPS_PYTHON=' + python) + ' ' + desktop_arg(haps) + ' gui'
    return linux_entry(output, command, str(ICON).replace('\\', '\\\\'))


def portable(output, target):
    """Stage a file-manager launcher beside the CLI in a movable release directory."""
    if target.endswith('-apple-darwin'):
        macos_bundle(output, '''#!/bin/sh
root=$(CDPATH= cd -- "$(dirname "$0")/../../.." && pwd -P) || exit 1
if [ ! -x "$root/haps" ]; then
    /usr/bin/osascript -e 'display alert "Keep Hapstore with its files" message "Extract the whole download and open Hapstore from that folder."'
    exit 1
fi
# Finder omits common Python installation directories from its PATH.
if [ -z "${HAPS_PYTHON:-}" ]; then
    for python in /Library/Frameworks/Python.framework/Versions/Current/bin/python3 /opt/homebrew/bin/python3 /usr/local/bin/python3 python3; do
        if "$python" -I -c 'import tkinter,sys; sys.exit(tkinter.TkVersion < 8.6)' >/dev/null 2>&1; then
            export HAPS_PYTHON="$python"
            break
        fi
    done
fi
"$root/haps" gui && exit 0
/usr/bin/osascript -e 'display alert "Hapstore could not open" message "Hapstore requires Python 3 with Tk 8.6 or newer. The macOS installer from python.org includes Tk."'
exit 1
''')
    elif target.endswith('-unknown-linux-gnu'):
        # Anonymous desktop entries have no %k. Keep the sentinel so even a file
        # argument cannot become the launch directory when the host omits %k.
        script = 'case "$1" in /*) exec "$(dirname -- "$1")/haps" gui;; esac; exit 1'
        command = '/bin/sh -c ' + desktop_arg(script) + ' Hapstore %k --'
        linux_entry(output, command, 'system-software-install')
    elif target.endswith('-pc-windows-msvc'):
        script = """@echo off
setlocal DisableDelayedExpansion
"%~dp0haps.exe" gui
if not errorlevel 1 exit /b 0
echo Extract the entire Hapstore download and install Python 3 with Tcl/Tk to open the store.
pause
exit /b 1
"""
        (output / 'Hapstore.cmd').write_bytes(script.replace('\n', '\r\n').encode('ascii'))
    else:
        raise ValueError(f'Unsupported desktop release target: {target}')


def windows(output, haps, python):
    link = output / 'Hapstore.lnk'
    if os.path.lexists(link):
        raise FileExistsError(link)
    # Running the console CLI under pythonw keeps its lifetime and status without a console window.
    pythonw = Path(python).with_name('pythonw.exe')
    host = str(pythonw if pythonw.is_file() else Path(python))
    code = ("import os,subprocess,sys;os.environ['HAPS_PYTHON']=sys.executable;"
            "sys.exit(subprocess.call([sys.argv[1],'gui'],creationflags=subprocess.CREATE_NO_WINDOW))")
    args = subprocess.list2cmdline(['-I', '-c', code, haps])
    png = ICON.read_bytes()
    # Windows ICONDIR with one 256px PNG image. The shortcut references this local icon.
    ico = struct.pack('<HHHBBBBHHII', 0, 1, 1, 0, 0, 0, 0, 1, 32, len(png), 22) + png
    icon = output / 'Hapstore.ico'
    with tempfile.TemporaryDirectory(dir=output) as temp:
        staged = Path(temp) / link.name
        script = """
$ErrorActionPreference = 'Stop'
$link = (New-Object -ComObject WScript.Shell).CreateShortcut($env:HAPSTORE_SHORTCUT)
$link.TargetPath = $env:HAPSTORE_WINDOW_HOST
$link.Arguments = $env:HAPSTORE_WINDOW_ARGS
$link.IconLocation = $env:HAPSTORE_WINDOW_ICON + ',0'
$link.Description = 'Hapstore'
$link.Save()
"""
        subprocess.run(['powershell.exe', '-NoProfile', '-NonInteractive', '-Command', script],
                       env=dict(os.environ, HAPSTORE_SHORTCUT=str(staged), HAPSTORE_WINDOW_HOST=host,
                                HAPSTORE_WINDOW_ARGS=args, HAPSTORE_WINDOW_ICON=str(icon)), check=True)
        if icon.exists():
            if icon.read_bytes() != ico:
                raise FileExistsError(icon)
        else:
            with icon.open('xb') as file:
                file.write(ico)
        staged.rename(link)  # On Windows rename refuses an existing destination.
    return link


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--haps', required=True, help='Stable Haps executable or command name')
    parser.add_argument('--python', default=sys.executable, help='Tk-enabled Python executable')
    parser.add_argument('--output', type=Path, required=True, help='Directory for the new launcher')
    args = parser.parse_args()
    try:
        haps, python = executable(args.haps), executable(args.python)
        subprocess.run([python, '-I', '-c',
                        'import tkinter,sys;sys.exit(0 if tkinter.TkVersion >= 8.6 else "Tk 8.6+ required")'],
                       check=True)
        output = args.output.expanduser().absolute()
        output.mkdir(parents=True, exist_ok=True)
        if sys.platform == 'darwin':
            path = macos(output, haps, python)
        elif sys.platform == 'win32':
            path = windows(output, haps, python)
        elif sys.platform.startswith('linux'):
            path = linux(output, haps, python)
        else:
            raise ValueError('Supported desktop platforms are macOS, Windows and Linux.')
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.exit(1, f'Hapstore launcher: {error}\n')
    print(path)


if __name__ == '__main__':
    main()
