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


def macos(output, haps, python):
    app = output / 'Hapstore.app'
    with tempfile.TemporaryDirectory(dir=output) as temp:
        contents = Path(temp) / 'Contents'
        binary, resources = contents / 'MacOS', contents / 'Resources'
        binary.mkdir(parents=True)
        resources.mkdir()
        script = binary / 'Hapstore'
        script.write_text('#!/bin/sh\nexport HAPS_PYTHON=' + shlex.quote(python) +
                          '\nexec ' + shlex.quote(haps) + ' gui\n')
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


def desktop_arg(text):
    # Desktop Entry string unescaping precedes Exec quoting and field expansion.
    argument = ''.join(('\\' if c in '\\"$\x60' else '') + ('%%' if c == '%' else c) for c in text)
    return '"' + argument.replace('\\', '\\\\') + '"'


def linux(output, haps, python):
    target = output / 'Hapstore.desktop'
    command = 'env ' + desktop_arg('HAPS_PYTHON=' + python) + ' ' + desktop_arg(haps) + ' gui'
    icon = str(ICON).replace('\\', '\\\\')
    with target.open('x', encoding='utf-8', newline='\n') as file:
        file.write('[Desktop Entry]\nType=Application\nName=Hapstore\nExec=' + command +
                   '\nIcon=' + icon + '\nTerminal=false\nCategories=System;PackageManager;\n')
    target.chmod(0o755)
    return target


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
