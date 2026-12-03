#!/usr/bin/env python3
"""Verify the accepted Android release APK and stage its unchanged bytes for Haps."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tarfile


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('apk', type=Path)
    parser.add_argument('destination', type=Path, help='new staging directory')
    parser.add_argument('--tag', required=True)
    parser.add_argument('--commit', required=True, help='exact source used for the accepted build')
    parser.add_argument('--apk-sha256', required=True, help='digest of the tested APK')
    parser.add_argument('--certificate-sha256', required=True, help='previously established APK signer')
    args = parser.parse_args()
    if not re.fullmatch(r'v\d+\.\d+\.\d+', args.tag) or not re.fullmatch(r'[0-9a-f]{40}', args.commit):
        parser.error('expected a stable version tag and a full Git commit')
    if digest(args.apk) != args.apk_sha256 or not re.fullmatch(r'[0-9a-f]{64}', args.certificate_sha256):
        parser.error('APK digest mismatch or invalid expected signer')
    tools = Path(os.environ['ANDROID_HOME']) / 'build-tools' / '36.0.0'
    verification = subprocess.check_output([tools / 'apksigner', 'verify', '--print-certs', args.apk], text=True)
    signers = re.findall(r'^Signer #\d+ certificate SHA-256 digest: ([0-9a-f]+)$', verification, re.M)
    if signers != [args.certificate_sha256]:
        parser.error('APK signer does not match the established release identity')
    subprocess.run([tools / 'zipalign', '-c', '-P', '16', '4', args.apk], check=True)
    metadata = subprocess.check_output([tools / 'aapt', 'dump', 'badging', args.apk], text=True)
    identity = re.search(r"^package: name='([^']+)' versionCode='(\d+)' versionName='([^']+)'", metadata, re.M)
    if (not identity or identity[1] != 'to.iris.hapstore' or int(identity[2]) < 1 or identity[3] != args.tag[1:]
            or "native-code: 'arm64-v8a'" not in metadata.splitlines() or 'application-debuggable' in metadata):
        parser.error('unexpected Android application, version, architecture or build type')
    args.destination.mkdir(parents=True, exist_ok=False)
    archive = args.destination / f'Hapstore-{args.tag}-android.tar'
    with tarfile.open(archive, 'x:') as bundle, args.apk.open('rb') as stream:
        member = tarfile.TarInfo('Iris-App-Store.apk')
        member.size = args.apk.stat().st_size
        bundle.addfile(member, stream)
    record = {
        'tag': args.tag, 'commit': args.commit, 'version': args.tag[1:],
        'assets': [{'name': archive.name, 'size': archive.stat().st_size, 'sha256': digest(archive)}],
    }
    (args.destination / 'release.json').write_text(json.dumps(record, indent=2) + '\n')


if __name__ == '__main__':
    main()
