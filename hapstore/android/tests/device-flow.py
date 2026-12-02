#!/usr/bin/env python3
"""Exercise the actual store and Android installer on the dedicated Hapstore AVD."""
import argparse
from pathlib import Path
import re
import subprocess
import time
import xml.etree.ElementTree as ET

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("serial")
parser.add_argument("fixture", type=Path)
parser.add_argument("evidence", type=Path)
parser.add_argument("--process-death", action="store_true", help="Kill only the debug store during system confirmation")
args = parser.parse_args()
args.evidence.mkdir(exist_ok=True, parents=True)
manager = "to.iris.hapstore.debug"
package = "to.iris.hapstore.fixture"

def adb(*cmd, raw=False, timeout=15):
    result = subprocess.run(["adb", "-s", args.serial, *cmd], check=True,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout)
    return result.stdout if raw else result.stdout.decode().strip()

if not args.serial.startswith("emulator-") or adb("emu", "avd", "name").splitlines()[0] != "HapstoreApi36":
    raise SystemExit("Use the dedicated HapstoreApi36 emulator")
if package in adb("shell", "pm", "list", "packages", package).split(":")[1:]:
    raise SystemExit("Fixture already installed. Use a fresh test profile.")

def shot(name):
    (args.evidence / (name + ".png")).write_bytes(adb("exec-out", "screencap", "-p", raw=True))

def ui():
    xml = adb("exec-out", "uiautomator", "dump", "/dev/tty", timeout=12)
    start, end = xml.find("<hierarchy"), xml.rfind("</hierarchy>")
    if start < 0 or end < 0:
        return []
    return list(ET.fromstring(xml[start:end+len("</hierarchy>")]).iter("node"))

def lookup(label, nodes, contains=False, pkg=None):
    for node in nodes:
        if pkg and node.get("package") != pkg:
            continue
        for key in ["text", "content-desc"]:
            value = (node.get(key) or "").casefold()
            if (label.casefold() in value if contains else label.casefold() == value):
                return node
    return None

def wait(label, contains=False, pkg=None, timeout=30):
    end = time.monotonic() + timeout
    nodes = []
    while time.monotonic() < end:
        nodes = ui()
        match = lookup(label, nodes, contains, pkg)
        if match is not None:
            return match
        time.sleep(0.15)
    shot("unexpected-ui")
    raise AssertionError(f"Missing {label!r}. Visible: " + str([node.get("text") for node in nodes if node.get("text")]))

def tap(label, contains=False, pkg=None):
    node = wait(label, contains, pkg)
    x1, y1, x2, y2 = [int(x) for x in re.findall(r"\d+", node.get("bounds"))]
    adb("shell", "input", "tap", str((x1+x2)//2), str((y1+y2)//2))

def version():
    value = adb("shell", "dumpsys", "package", package)
    found = re.search(r"\bversionCode=(\d+)", value)
    return int(found[1]) if found else None

def assert_version(expected):
    end = time.monotonic() + 8
    while time.monotonic() < end:
        if version() == expected:
            return
        time.sleep(0.2)
    raise AssertionError(f"Installed version {version()}, expected {expected}")

def active(value):
    (args.fixture / "active").write_text(str(value) + "\n")

def system_button(label):
    node = wait(label, pkg="com.google.android.packageinstaller", timeout=12)
    assert node.get("enabled") == "true"
    tap(label, pkg="com.google.android.packageinstaller")

def passed(message):
    print("PASS", message, flush=True)

active(1)
adb("reverse", "tcp:18448", "tcp:18448")
adb("shell", "appops", "set", manager, "REQUEST_INSTALL_PACKAGES", "allow")
adb("shell", "am", "force-stop", manager)
adb("shell", "am", "start", "-n", manager + "/to.iris.hapstore.MainActivity")
wait(package)
shot("android-browse")
tap("Search packages")
adb("shell", "input", "text", "fixture")
adb("shell", "input", "keyevent", "KEYCODE_BACK")
tap(package)
wait("Install", pkg=manager)
shot("android-release")
passed("browse, search, publisher and compatible release details")
tap("Install", pkg=manager)
wait("Cancel", pkg="com.google.android.packageinstaller")
shot("android-system-install")
system_button("Cancel")
assert_version(None)
wait("Install", pkg=manager)
passed("user canceled OS installation")
tap("Install", pkg=manager)
system_button("Install")
assert_version(1)
wait("Managed by Hapstore")
passed("user confirmed installation and publisher binding")

active(2)
tap("Refresh")
wait("Update", pkg=manager)
(args.fixture / "corrupt").touch()
tap("Update", pkg=manager)
# A preflight digest failure leaves the signed previous release installed.
wait("hash", contains=True, pkg=manager)
assert_version(1)
(args.fixture / "corrupt").unlink()
passed("corrupt update rejected and previous APK kept")
tap("Update", pkg=manager)
system_button("Cancel")
assert_version(1)
wait("Update", pkg=manager)
passed("user canceled OS update")
tap("Update", pkg=manager)
system_button("Update")
assert_version(2)
wait("Installed · 1.2", contains=True)
passed("user confirmed update and Android reports version 2")

active(3)
tap("Refresh")
tap("Update", pkg=manager)
wait("do not match the installed", contains=True, pkg=manager)
assert_version(2)
shot("android-update-mismatch")
passed("different APK signer rejected")
tap("Back", pkg=manager)
tap("Installed", pkg=manager)
wait("Hapstore Fixture", pkg=manager)
shot("android-installed")
tap("Hapstore Fixture", pkg=manager)
tap("Remove from this profile")
system_button("Cancel")
assert_version(2)
wait("Remove from this profile")
passed("user canceled removal")
tap("Remove from this profile")
system_button("OK")
assert_version(None)
passed("confirmed removal through Android")
tap("Back", pkg=manager)
adb("install", str(args.fixture / "1.apk"))
tap("Hapstore Fixture", pkg=manager)
wait("Installed · 1.1 (1)", pkg=manager)
wait("Installed outside Hapstore", pkg=manager)
passed("external installation refreshed without adopting publisher")
adb("uninstall", package)
wait("This app is no longer installed.")
passed("external removal refreshed while Hapstore was foreground")

if args.process_death:
    active(1)
    tap("Back", pkg=manager)
    tap("Browse", pkg=manager)
    tap(package, pkg=manager)
    tap("Install", pkg=manager)
    wait("Install", pkg="com.google.android.packageinstaller")
    # Keep Android's package installer and its activity alive. Kill the debuggable
    # store under its own UID to exercise its manifest receiver in a fresh process.
    old_pid = adb("shell", "pidof", manager)
    assert old_pid.isdecimal()
    adb("shell", "run-as", manager, "kill", "-9", old_pid)
    system_button("Install")
    assert_version(1)
    adb("shell", "am", "start", "-n", manager + "/to.iris.hapstore.MainActivity")
    nodes = ui()
    if lookup("Back", nodes, pkg=manager) is not None:
        tap("Back", pkg=manager)
    tap("Installed", pkg=manager)
    tap("Hapstore Fixture", pkg=manager)
    wait("Installed · 1.1 (1)", pkg=manager)
    wait("Managed by Hapstore", pkg=manager)
    assert adb("shell", "pidof", manager) != old_pid
    passed("Android confirmation and publisher binding survive installer process death")
    adb("uninstall", package)
    assert_version(None)
