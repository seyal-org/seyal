#!/usr/bin/env python3
"""Offline regression fixtures for release eligibility and ZIP receipts."""
import copy
import importlib.util
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest
import sys
import zipfile

sys.dont_write_bytecode = True

ROOT = Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location("release_evidence", ROOT / "scripts/release-evidence.py")
evidence = importlib.util.module_from_spec(spec)
spec.loader.exec_module(evidence)

CONTEXT = {
    "commit": "a" * 40, "tag": "v0.1.0-beta.1", "channel": "beta",
    "run_id": "123", "repository": "fixture/seyal",
    "workflow_ref": "fixture/seyal/.github/workflows/release.yml@refs/heads/main",
}
TOOLS = {"rustc": "rustc test", "cargo": "cargo test", "xcode": "Xcode test", "sdk": "test"}
TEAM = "AAAAAAAAAA"
SUBMISSION = "00000000-0000-4000-8000-000000000001"


class ReleaseEvidence(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.zip = evidence.archive_path(self.root, CONTEXT)
        self.zip.write_bytes(b"fixture archive")
        self.notary = self.root / "notary.json"
        evidence.json_write(self.notary, {"status": "Accepted", "id": SUBMISSION})
        evidence.json_write(self.root / evidence.BUILD, {"release": CONTEXT, "tools": TOOLS})
        evidence.record(self.root, self.notary, CONTEXT, TEAM)
        self.receipt = self.root / evidence.RECEIPT

    def test_valid_and_same_run_retry(self):
        evidence.verify(self.root, CONTEXT)
        different_run = dict(CONTEXT, run_id="124")
        with self.assertRaises(ValueError):
            evidence.verify(self.root, different_run)
        evidence.verify(self.root, different_run, existing=True)

    def test_tampered_archive(self):
        self.zip.write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "digest mismatch"):
            evidence.verify(self.root, CONTEXT)

    def test_receipt_fields_rejected(self):
        original = json.loads(self.receipt.read_text())
        changes = [
            ("schema", None, "wrong"),
            ("release", "commit", "b" * 40),
            ("release", "workflow_ref", "wrong"),
            ("release", "repository", "wrong"),
            ("release", "tag", "v0.1.0-beta.2"),
            ("release", "channel", "stable"),
            ("artifact", "sha256", "0" * 64),
            ("apple", "status", "Invalid"),
            ("apple", "submission_id", "missing"),
            ("checks", "deep_strict_signature", False),
            ("checks", "stapled_ticket", False),
            ("checks", "gatekeeper_notarized_developer_id", False),
            ("tools", "xcode", ""),
        ]
        for top, inner, value in changes:
            with self.subTest(field=(top, inner)):
                record = copy.deepcopy(original)
                if inner is None:
                    record[top] = value
                else:
                    record[top][inner] = value
                evidence.json_write(self.receipt, record)
                with self.assertRaises(ValueError):
                    evidence.verify(self.root, CONTEXT)

    def test_missing_receipt(self):
        self.receipt.unlink()
        with self.assertRaises(FileNotFoundError):
            evidence.verify(self.root, CONTEXT)

    def test_failed_signing_and_wrong_build_cannot_record(self):
        self.receipt.unlink()
        evidence.json_write(self.notary, {"status": "Invalid", "id": SUBMISSION})
        with self.assertRaises(ValueError):
            evidence.record(self.root, self.notary, CONTEXT, TEAM)
        self.assertFalse(self.receipt.exists())
        evidence.json_write(self.notary, {"status": "Accepted", "id": SUBMISSION})
        evidence.json_write(self.root / evidence.BUILD, {
            "release": dict(CONTEXT, run_id="wrong"), "tools": TOOLS,
        })
        with self.assertRaises(ValueError):
            evidence.record(self.root, self.notary, CONTEXT, TEAM)
        self.assertFalse(self.receipt.exists())


class FinalZipGate(unittest.TestCase):
    def test_corrupt_and_outside_bundle_rejected_before_extraction(self):
        for name in (None, "outside.txt", "Seyal.app/../outside", "Seyal.app//outside",
                     "Seyal.app/./outside", "Seyal.app\\outside", "Seyal.app/Contents/MacOS/seyal-term"):
            with self.subTest(name=name), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                dist = root / "dist"
                dist.mkdir()
                archive = evidence.archive_path(dist, CONTEXT)
                if name is None:
                    archive.write_bytes(b"invalid zip")
                else:
                    with zipfile.ZipFile(archive, "w") as out:
                        out.writestr(name, "fixture")
                (dist / "SHA256SUMS").write_text(f"{evidence.sha256(archive)}  {archive.name}\n")
                ditto = root / "ditto"
                marker = root / "extraction-attempted"
                ditto.write_text('#!/bin/bash\n: > "$FIXTURE_MARKER"\nexit 88\n')
                ditto.chmod(0o700)
                env = dict(os.environ, PATH=f"{root}:{os.environ['PATH']}",
                           RELEASE_VERSION=CONTEXT["tag"][1:], APPLE_TEAM_ID=TEAM,
                           FIXTURE_MARKER=str(marker))
                result = subprocess.run(
                    ["bash", str(ROOT / "scripts/verify-macos-release.sh")],
                    cwd=root, env=env, capture_output=True,
                )
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(marker.exists(), name == "Seyal.app/Contents/MacOS/seyal-term")


class Preflight(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        # Execute the actual composite's shell blocks. No network or production tokens.
        source = (ROOT / ".github/actions/release-preflight/action.yml").read_text()
        cls.blocks = [re.sub(r"^ {8}", "", m, flags=re.M)
                      for m in re.findall(r"^      run: \|\n((?: {8}[^\n]*\n|\n)+)", source, re.M)]
        assert len(cls.blocks) == 3

    def test_tags(self):
        valid = [("alpha", "v2026.12.28"), ("beta", "v0.1.0-beta.4"), ("stable", "v1.0.0")]
        invalid = [("alpha", "v2026.02.30"), ("beta", "v0.1.0"), ("stable", "v1.0.0-beta.1"),
                   ("beta", "v01.1.0-beta.1"), ("stable", "v1.0.0\nother=bad")]
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "output"
            for cases, good in [(valid, True), (invalid, False)]:
                for channel, tag in cases:
                    with self.subTest(channel=channel, tag=tag):
                        out.write_text("")
                        env = dict(os.environ, RELEASE_CHANNEL=channel, RELEASE_TAG=tag,
                                   GITHUB_OUTPUT=str(out))
                        proc = subprocess.run(["bash", "-eo", "pipefail", "-c", self.blocks[0]],
                                              env=env, capture_output=True)
                        self.assertEqual(proc.returncode == 0, good)
                        self.assertEqual(out.read_text(), f"version={tag[1:]}\n" if good else "")

    def test_ci_and_stable_gate(self):
        with tempfile.TemporaryDirectory() as tmp:
            gh = Path(tmp) / "gh"
            gh.write_text('''#!/bin/bash
set -eu
if [[ "$*" == *'/issues/26'* ]]; then
  printf '%s\\n' "$FIXTURE_GATE"
  exit 0
fi
[[ "$*" == *"/commits/$RELEASE_COMMIT/check-runs"* && "$*" == *"app_id=15368"* ]] || exit 41
if [[ "$*" == *"check_name=ci-gate"* ]]; then
  printf '%s\\n' "$FIXTURE_CONCLUSION"
else
  echo success
fi
''')
            gh.chmod(0o700)
            env = dict(os.environ, PATH=f"{tmp}:{os.environ['PATH']}",
                       GH_REPO="fixture/seyal", RELEASE_COMMIT=CONTEXT["commit"],
                       CHECKS_APP_ID="15368", REQUIRED_CHECKS="hygiene\nci-gate\ntest (macos-26)")
            for conclusion in ["success", "missing", "failure", "pending", "skipped"]:
                with self.subTest(conclusion=conclusion):
                    p = subprocess.run(["bash", "-eo", "pipefail", "-c", self.blocks[1]],
                                       env=dict(env, FIXTURE_CONCLUSION=conclusion), capture_output=True)
                    self.assertEqual(p.returncode == 0, conclusion == "success")
            for gate in ["open", "closed"]:
                p = subprocess.run(["bash", "-eo", "pipefail", "-c", self.blocks[2]],
                                   env=dict(env, FIXTURE_GATE=gate), capture_output=True)
                self.assertEqual(p.returncode == 0, gate == "closed")


if __name__ == "__main__":
    unittest.main()
