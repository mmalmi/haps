#!/usr/bin/env python3
"""Serve signed, task-owned APK releases from two Nostr publishers to an isolated local emulator."""
import argparse
import asyncio
import hashlib
import json
from pathlib import Path
import re
import ssl
import subprocess

from websockets.asyncio.server import serve
from websockets.http11 import Response
from websockets.datastructures import Headers

PACKAGE = "to.iris.hapstore.fixture"
NAME = "Hapstore Fixture"


def make_catalog(options, versions, publisher_name):
    apps = [{"kind": 32267, "tags": [["d", PACKAGE], ["name", NAME], ["f", "android-arm64-v8a"]],
             "content": "Local package management acceptance fixture."}]
    for version in versions:
        apk = options.directory / f"{version}.apk"
        certs = subprocess.check_output(
            [options.apksigner, "verify", "--print-certs", str(apk)], text=True)
        signers = re.findall(r"^Signer #[0-9]+ certificate SHA-256 digest: ([0-9a-f]{64})$", certs, re.M)
        if not signers:
            raise ValueError(f"No APK signing certificate for version {version}")
        digest = hashlib.sha256(apk.read_bytes()).hexdigest()
        label = f"1.{version}"
        apps.append({"kind": 3063, "content": "", "tags": [
            ["i", PACKAGE], ["f", "android-arm64-v8a"], ["version", label],
            ["version_code", str(version)], ["x", digest],
            *[["apk_certificate_hash", signer] for signer in signers],
            ["m", "application/vnd.android.package-archive"], ["size", str(apk.stat().st_size)],
            ["url", f"https://localhost:{options.port}/{version}.apk"],
        ]})
        apps.append({"kind": 30063, "content": "", "tags": [
            ["i", PACKAGE], ["d", f"{PACKAGE}@{label}"], ["version", label], ["e", "previous"]
        ]})
    apps.append({"kind": 0, "tags": [], "content": json.dumps({"display_name": publisher_name})})
    manifest = Path(__file__).resolve().parents[1] / "native/Cargo.toml"
    signed = subprocess.check_output(
        ["cargo", "run", "--quiet", "--locked", "--manifest-path", str(manifest),
         "--example", "sign_fixture"], input=json.dumps(apps), text=True)
    return json.loads(signed)


async def run(options):
    original = make_catalog(options, (1, 2, 3), "Field Notes Software")
    # A second listing signer offers a higher version with the genuine APK key.
    # This isolates Nostr publisher continuity from Android APK signer continuity.
    alternate = make_catalog(options, (4,), "Northbank Editions")
    releases = {n: [original[0], original[-1], *original[2*n-1:2*n+1]] for n in (1, 2, 3)}
    releases[4] = alternate
    releases[5] = [*releases[2], *alternate]  # Competing, APK-signer-compatible listings.
    if original[0]["pubkey"] == alternate[0]["pubkey"]:
        raise ValueError("The fixture must exercise two independent listing publishers")
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(options.cert, options.key)

    def serve_apk(connection, request):
        if request.path not in ("/1.apk", "/2.apk", "/3.apk", "/4.apk"):
            return None
        payload = (options.directory / request.path[1:]).read_bytes()
        if (options.directory / "corrupt").exists():
            payload = bytes([payload[0] ^ 1]) + payload[1:]
        return Response(200, "OK", Headers({
            "Content-Type": "application/vnd.android.package-archive",
            "Content-Length": str(len(payload)), "Connection": "close"
        }), payload)

    async def relay(connection):
        async for message in connection:
            command = json.loads(message)
            if command[0] != "REQ":
                continue
            active = int((options.directory / "active").read_text().strip())
            if active not in releases:
                raise ValueError("active must be 1 through 5")
            _, subscription, query = command
            for event in releases[active]:
                if event["kind"] not in query.get("kinds", [event["kind"]]):
                    continue
                if event["id"] not in query.get("ids", [event["id"]]):
                    continue
                if event["pubkey"] not in query.get("authors", [event["pubkey"]]):
                    continue
                if any(not any(t[0] == k[1:] and t[1] in values for t in event["tags"])
                       for k, values in query.items() if k.startswith("#")):
                    continue
                await connection.send(json.dumps(["EVENT", subscription, event]))
            await connection.send(json.dumps(["EOSE", subscription]))

    async with serve(relay, "127.0.0.1", options.port, ssl=context, process_request=serve_apk):
        print(f"Fixture relay listening on localhost:{options.port}", flush=True)
        await asyncio.Future()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--directory", type=Path, required=True)
    parser.add_argument("--cert", required=True)
    parser.add_argument("--key", required=True)
    parser.add_argument("--port", type=int, default=18448)
    parser.add_argument("--apksigner", default="apksigner")
    asyncio.run(run(parser.parse_args()))
