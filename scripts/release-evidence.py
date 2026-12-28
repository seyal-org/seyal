#!/usr/bin/env python3
"""Release ZIP evidence (not a cryptographic attestation).

Record only after the final ZIP's macOS signature, stapling and Gatekeeper
checks have passed. Verify the receipt again before publication. A receipt
does not replace independent verification or a signed build attestation.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import uuid


RECEIPT = "RELEASE-VERIFICATION.json"
BUILD = "release-build-info.json"
SBOM = "SBOM.cdx.json"
NOTICES = "THIRD_PARTY_NOTICES.txt"
SCHEMA = "seyal.release-verification/2"


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def require(condition, message):
    if not condition:
        raise ValueError(message)


def command(*args):
    return subprocess.check_output(args, text=True).strip()


def context():
    return {
        "commit": os.environ["GITHUB_SHA"],
        "tag": os.environ["RELEASE_TAG"],
        "channel": os.environ["RELEASE_CHANNEL"],
        "run_id": os.environ["GITHUB_RUN_ID"],
        "repository": os.environ["GITHUB_REPOSITORY"],
        "workflow_ref": os.environ["GITHUB_WORKFLOW_REF"],
        "cargo_lock_sha256": sha256(Path(__file__).resolve().parent.parent / "Cargo.lock"),
    }


def json_write(path, data):
    path.write_text(json.dumps(data, indent=2, sort_keys=True) + "\n")


def read_build(directory, expected):
    build = json.loads((directory / BUILD).read_text())
    require(build["release"] == expected, "build identity does not match release")
    require(all(isinstance(build["tools"].get(k), str) and build["tools"][k]
                for k in ("rustc", "cargo", "xcode", "sdk")),
            "missing build tool versions")
    return build


def record_build(directory, expected):
    require(command("git", "rev-parse", "HEAD") == expected["commit"],
            "build checkout does not match release commit")
    directory.mkdir(parents=True, exist_ok=True)
    json_write(directory / BUILD, {
        "release": expected,
        "tools": {
            "rustc": command("rustc", "-V"),
            "cargo": command("cargo", "-V"),
            "xcode": command("xcodebuild", "-version"),
            "sdk": command("xcrun", "--show-sdk-version"),
        },
    })


def archive_path(directory, release):
    # The release eligibility step has already validated the tag; fail closed
    # on any unexpected path even if this utility is invoked independently.
    tag = release["tag"]
    require(re.fullmatch(r"v[0-9][0-9A-Za-z.-]*", tag) is not None,
            "invalid release tag")
    return directory / f"Seyal-{tag[1:]}-darwin-arm64.app.zip"


def sbom_files(directory, expected):
    sbom = json.loads((directory / SBOM).read_text())
    require(sbom["bomFormat"] == "CycloneDX" and sbom["specVersion"] == "1.5",
            "expected CycloneDX 1.5 SBOM")
    metadata = sbom["metadata"]
    require(metadata["component"]["name"] == "Seyal" and
            metadata["component"]["version"] == expected["tag"][1:],
            "SBOM product/version mismatch")
    properties = {p["name"]: p["value"] for p in metadata["properties"]}
    require(properties["target"] == "aarch64-apple-darwin" and
            properties["source-commit"] == expected["commit"],
            "SBOM target/source mismatch")
    require(properties["cargo-lock-sha256"] == expected["cargo_lock_sha256"],
            "SBOM lock digest does not match release checkout")
    names = {item["name"] for item in sbom["components"]}
    require({"seyal-core", "seyal-client", "wgpu", "winit", "ghostty"} <= names,
            "desktop dependency inventory incomplete")
    require((directory / NOTICES).stat().st_size > 0, "missing third-party notices")
    return {name: sha256(directory / name) for name in (SBOM, NOTICES)}


def record(directory, notary_result, expected, team):
    build = read_build(directory, expected)
    result = json.loads(notary_result.read_text())
    require(result["status"] == "Accepted", "notarization was not accepted")
    submission = str(uuid.UUID(result["id"]))
    require(re.fullmatch(r"[A-Z0-9]{10}", team) is not None,
            "invalid expected Apple team")
    archive = archive_path(directory, expected)
    receipt = {
        "schema": SCHEMA,
        "release": expected,
        "artifact": {"name": archive.name, "sha256": sha256(archive)},
        "platform": "darwin-arm64",
        "tools": build["tools"],
        "apple": {"team_id": team, "submission_id": submission, "status": "Accepted"},
        "checks": {"deep_strict_signature": True, "stapled_ticket": True,
                   "gatekeeper_notarized_developer_id": True},
    }
    if expected["channel"] != "alpha":
        receipt["dependency_inventory"] = sbom_files(directory, expected)
    json_write(directory / RECEIPT, receipt)


def verify(directory, expected, *, existing=False):
    receipt = json.loads((directory / RECEIPT).read_text())
    require(receipt["schema"] == SCHEMA, "unsupported receipt schema")
    release = receipt["release"]
    # A previously published same-tag artifact keeps its original run identity;
    # all other identity fields must still match. Never overwrite its bytes.
    for key, value in expected.items():
        if key == "run_id" and existing:
            require(re.fullmatch(r"[0-9]+", release[key]) is not None,
                    "invalid original workflow run ID")
        else:
            require(release.get(key) == value, f"receipt release {key} mismatch")
    archive = archive_path(directory, expected)
    require(receipt["artifact"] == {"name": archive.name, "sha256": sha256(archive)},
            "receipt ZIP digest mismatch")
    require(receipt["platform"] == "darwin-arm64", "unexpected receipt platform")
    require(receipt["apple"]["status"] == "Accepted", "notarization not accepted")
    require(re.fullmatch(r"[A-Z0-9]{10}", receipt["apple"]["team_id"]) is not None,
            "invalid Apple team ID")
    uuid.UUID(receipt["apple"]["submission_id"])
    checks = receipt["checks"]
    require(set(checks) == {"deep_strict_signature", "stapled_ticket",
                            "gatekeeper_notarized_developer_id"}
            and all(value is True for value in checks.values()),
            "signature/notarization checks not complete")
    require(all(isinstance(receipt["tools"].get(k), str) and receipt["tools"][k]
                for k in ("rustc", "cargo", "xcode", "sdk")),
            "missing build tool versions")
    if expected["channel"] != "alpha":
        require(receipt.get("dependency_inventory") == sbom_files(directory, expected),
                "SBOM/notices digest mismatch")
    return receipt


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("operation", choices=("build", "record", "verify", "inventory"))
    parser.add_argument("directory", type=Path)
    parser.add_argument("--notary-result", type=Path)
    parser.add_argument("--existing", action="store_true")
    args = parser.parse_args()
    try:
        expected = context()
        if args.operation == "build":
            record_build(args.directory, expected)
        elif args.operation == "inventory":
            sbom_files(args.directory, expected)
        elif args.operation == "record":
            record(args.directory, args.notary_result, expected, os.environ["APPLE_TEAM_ID"])
            verify(args.directory, expected)
        else:
            verify(args.directory, expected, existing=args.existing)
    except (KeyError, ValueError, OSError, TypeError, subprocess.CalledProcessError) as exc:
        sys.exit(f"Release evidence rejected: {exc}")
    print(f"Release evidence: {args.operation} OK")


if __name__ == "__main__":
    main()
