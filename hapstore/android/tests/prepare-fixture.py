#!/usr/bin/env python3
"""Create local-only APKs and a localhost TLS certificate for the acceptance relay."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("out", type=Path)
args = parser.parse_args()
out = args.out.resolve()
out.mkdir(parents=True, exist_ok=True)
sdk = Path(os.environ["ANDROID_HOME"])
tools = sdk / "build-tools/36.0.0"
res = Path(__file__).resolve().parents[1] / "build/fixture-res"

def run(*args):
    subprocess.run(args, check=True, cwd=out)

for signer in ("publisher", "other"):
    key = out / (signer + ".p12")
    if not key.exists():
        run("keytool", "-genkeypair", "-alias", "fixture", "-keyalg", "RSA", "-keysize", "2048",
            "-keystore", key, "-storepass", "fixture123", "-keypass", "fixture123",
            "-dname", "CN=Hapstore test fixture", "-validity", "100")
for version, signer in [(1, "publisher"), (2, "publisher"), (3, "other")]:
    (out / "AndroidManifest.xml").write_text(
        '<manifest xmlns:android="http://schemas.android.com/apk/res/android" '
        f'package="to.iris.hapstore.fixture" android:versionCode="{version}" android:versionName="1.{version}">'
        '<uses-sdk android:minSdkVersion="31" android:targetSdkVersion="36"/>'
        '<application android:hasCode="false" android:label="Hapstore Fixture"/></manifest>'
    )
    run(tools / "aapt2", "link", "-o", "unsigned.apk", "--manifest", "AndroidManifest.xml",
        "-I", sdk / "platforms/android-36/android.jar")
    run(tools / "zipalign", "-f", "4", "unsigned.apk", "aligned.apk")
    run(tools / "apksigner", "sign", "--ks", signer + ".p12", "--ks-pass", "pass:fixture123",
        "--out", f"{version}.apk", "aligned.apk")
    run(tools / "apksigner", "verify", "--verbose", "--print-certs", f"{version}.apk")

if not (out / "localhost.crt").exists():
    (out / "tls.cnf").write_text(
        "[req]\nprompt=no\ndistinguished_name=dn\nx509_extensions=ext\n[dn]\nCN=localhost\n"
        "[ext]\nsubjectAltName=DNS:localhost,IP:127.0.0.1\nbasicConstraints=critical,CA:TRUE\n"
    )
    run("openssl", "req", "-x509", "-nodes", "-newkey", "rsa:2048", "-days", "5",
        "-keyout", "localhost.key", "-out", "localhost.crt", "-config", "tls.cnf")
(res / "xml").mkdir(parents=True, exist_ok=True)
(res / "raw").mkdir(exist_ok=True)
shutil.copyfile(out / "localhost.crt", res / "raw/fixture_ca.crt")
(res / "xml/network_security.xml").write_text(
    '<network-security-config><domain-config cleartextTrafficPermitted="false"><domain>localhost</domain>'
    '<trust-anchors><certificates src="@raw/fixture_ca"/></trust-anchors></domain-config></network-security-config>'
)
