#!/usr/bin/env python3
"""Exercise the actual store and Android installer on the dedicated Hapstore AVD."""
import argparse
import json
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
fixture_store = "to.iris.hapstore.fixturestore"
name = "Hapstore Fixture"

def adb(*cmd, raw=False, timeout=15):
    result = subprocess.run(["adb", "-s", args.serial, *cmd], check=True,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout)
    return result.stdout if raw else result.stdout.decode().strip()

if not args.serial.startswith("emulator-") or adb("emu", "avd", "name").splitlines()[0] != "HapstoreApi36":
    raise SystemExit("Use the dedicated HapstoreApi36 emulator")
installed_packages = set(adb("shell", "pm", "list", "packages").splitlines())
if any("package:" + app in installed_packages for app in (package, fixture_store)):
    raise SystemExit("A test fixture is already installed. Use a fresh test profile.")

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

def normal_screen():
    visible = " ".join(
        node.get(key, "") for node in ui() if node.get("package") == manager
        for key in ("text", "content-desc")
    )
    assert visible.strip(), "No Hapstore content was visible"
    for forbidden in (package, manager, "android-arm64", "apk_certificate_hash", "npub1"):
        assert forbidden not in visible, f"Technical identifier shown in normal UI: {forbidden}"
    assert not re.search(r"(?i)\b[0-9a-f]{24,}\b|\b[0-9a-f]{6,}…[0-9a-f]{4,}\b", visible), visible


def installer_of_record():
    records = adb("shell", "pm", "list", "packages", "-i", package)
    found = re.search(r"^package:" + re.escape(package) + r"\s+installer=(\S+)$", records, re.M)
    return found[1] if found else None


def saved_binding():
    # Read only our debug store's preference for the disposable test app.
    raw = adb("shell", "run-as", manager, "cat", "shared_prefs/hapstore.install.xml")
    item = ET.fromstring(raw).find("string[@name='publisher/" + package + "']")
    return json.loads(item.text) if item is not None else None


def wait_absent(label):
    stop = time.monotonic() + 15
    while time.monotonic() < stop:
        nodes = ui()
        if lookup("Installed", nodes, pkg=manager) is not None and lookup(label, nodes, pkg=manager) is None:
            return
    raise AssertionError(f"{label} remained in the visible inventory")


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
wait(name, pkg=manager)
normal_screen()
shot("android-browse")
tap("Search apps")
adb("shell", "input", "text", "fixture")
adb("shell", "input", "keyevent", "KEYCODE_BACK")
tap(name, pkg=manager)
wait("Install", pkg=manager)
normal_screen()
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
expected_publisher = saved_binding()["publisher"]
passed("user confirmed installation and publisher binding")

active(2)
tap("Refresh")
wait("Update", pkg=manager)
(args.fixture / "corrupt").touch()
tap("Update", pkg=manager)
# A preflight digest failure leaves the signed previous release installed.
wait("The download did not match this release.", pkg=manager)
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
wait("This update has a different app signer.", pkg=manager)
assert_version(2)
shot("android-update-mismatch")
passed("different APK signer rejected")
tap("Back", pkg=manager)
tap("Installed", pkg=manager)
wait(name, pkg=manager)
normal_screen()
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
# An actual independent installer creates the test app's OS installation. The
# fixture follows the Zapstore catalog protocol without using its official app.
active(1)
adb("install", str(args.fixture / "fixture-store.apk"))
try:
    adb("shell", "appops", "set", fixture_store, "REQUEST_INSTALL_PACKAGES", "allow")
    adb("shell", "am", "start", "-n", fixture_store + "/.FixtureStore")
    tap("Install test package", pkg=fixture_store)
    system_button("Install")
    assert_version(1)
    assert installer_of_record() == fixture_store, "External installer attribution was lost"
    adb("shell", "am", "force-stop", manager)
    adb("shell", "am", "start", "-n", manager + "/to.iris.hapstore.MainActivity")
    tap("Installed", pkg=manager)
    tap(name, pkg=manager)
    wait("Installed outside Hapstore", pkg=manager)
    normal_screen()
    prior = saved_binding()  # May contain an inert receipt for the previously removed installation.

    def still_external():
        assert_version(1)
        assert installer_of_record() == fixture_store
        wait("Installed outside Hapstore", pkg=manager)
        binding = saved_binding()
        assert binding is None or binding == prior, "Unconfirmed update wrote a publisher binding"

    def review():
        tap("Review update", pkg=manager)
        wait("Manage updates with Hapstore?", pkg=manager)
        normal_screen()

    def find_version(number):
        active(number)
        tap("Back", pkg=manager)
        tap(name, pkg=manager)
        tap("Find updates", pkg=manager)

    tap("Find updates", pkg=manager)
    wait("Up to date", pkg=manager)
    still_external()
    passed("independent store attribution, Installed lookup and current version without adoption")

    find_version(3)
    wait("No matching update was found for the installed version.", pkg=manager)
    assert lookup("Review update", ui(), pkg=manager) is None
    still_external()
    passed("external update with a different APK signer rejected; original installer and binding preserved")

    find_version(5)
    wait("Choose a publisher", pkg=manager)
    wait("Northbank Editions", contains=True, pkg=manager)
    normal_screen()
    tap("Field Notes Software", contains=True, pkg=manager)
    review()
    shot("android-external-review")
    tap("Cancel", pkg=manager)
    still_external()
    (args.fixture / "corrupt").touch()
    try:
        review()
        tap("Update and manage", pkg=manager)
        wait("The download did not match this release.", pkg=manager)
        still_external()
    finally:
        (args.fixture / "corrupt").unlink(missing_ok=True)
    passed("app-level cancellation and damaged external update leave the original installation outside Hapstore")

    review()
    tap("Update and manage", pkg=manager)
    system_button("Cancel")
    wait("Review update", pkg=manager)
    still_external()
    passed("canceling Android's external update dialog preserves original version and installer")

    review()
    tap("Update and manage", pkg=manager)
    system_button("Update")
    assert_version(2)
    wait("Managed by Hapstore", pkg=manager)
    binding = saved_binding()
    assert binding and binding != prior and binding["publisher"] == expected_publisher
    assert installer_of_record() == manager
    passed("consented external update becomes Hapstore-managed only after Android installs it")

    # Alternate listing uses the original APK signing key and a higher version,
    # leaving only the change in Nostr listing publisher to explain rejection.
    active(4)
    tap("Back", pkg=manager)
    tap("Browse", pkg=manager)
    tap(name, pkg=manager)
    wait("This update belongs to a different publisher.", pkg=manager)
    normal_screen()
    assert_version(2)
    assert saved_binding() == binding
    passed("bound publisher retained when another signed listing offers a newer APK from the same APK signer")

    tap("Back", pkg=manager)
    tap("Installed", pkg=manager)
    wait(name, pkg=manager)
    adb("uninstall", package)
    assert_version(None)
    wait_absent(name)
    passed("external removal refreshed the foreground Installed list")
finally:
    adb("uninstall", fixture_store)
    active(1)

if args.process_death:
    active(1)
    tap("Browse", pkg=manager)
    tap(name, pkg=manager)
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
    wait("Installed · 1.1", pkg=manager)
    wait("Managed by Hapstore", pkg=manager)
    assert adb("shell", "pidof", manager) != old_pid
    passed("Android confirmation and publisher binding survive installer process death")
    adb("uninstall", package)
    assert_version(None)
