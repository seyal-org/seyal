#!/usr/bin/env python3
"""Offline regression fixtures for release eligibility and ZIP receipts."""
import copy
import importlib.util
import json
import os
from pathlib import Path
import plistlib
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
    "cargo_lock_sha256": "a" * 64,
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
        evidence.json_write(self.root / evidence.SBOM, {
            "bomFormat": "CycloneDX", "specVersion": "1.5",
            "metadata": {"component": {"name": "Seyal", "version": CONTEXT["tag"][1:]},
                         "properties": [{"name": "target", "value": "aarch64-apple-darwin"},
                                        {"name": "source-commit", "value": CONTEXT["commit"]},
                                        {"name": "cargo-lock-sha256", "value": "a" * 64}]},
            "components": [{"name": name} for name in
                           ("seyal-core", "seyal-client", "wgpu", "winit", "ghostty")],
        })
        (self.root / evidence.NOTICES).write_text("fixture notices")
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

    def test_sbom_and_notices_tampering(self):
        notices = self.root / evidence.NOTICES
        notices.write_text("tampered")
        with self.assertRaisesRegex(ValueError, "SBOM/notices digest mismatch"):
            evidence.verify(self.root, CONTEXT)
        notices.write_text("fixture notices")
        sbom = self.root / evidence.SBOM
        data = json.loads(sbom.read_text())
        data["metadata"]["properties"][1]["value"] = "b" * 40
        evidence.json_write(sbom, data)
        with self.assertRaisesRegex(ValueError, "SBOM target/source mismatch"):
            evidence.verify(self.root, CONTEXT)

    def test_wrong_workspace_lock_digest(self):
        sbom = self.root / evidence.SBOM
        data = json.loads(sbom.read_text())
        data["metadata"]["properties"][2]["value"] = "b" * 64
        evidence.json_write(sbom, data)
        with self.assertRaisesRegex(ValueError, "SBOM lock digest"):
            evidence.verify(self.root, CONTEXT)

    def test_alpha_preserves_receipt_without_public_sbom(self):
        alpha = dict(CONTEXT, tag="v2026.12.28", channel="alpha")
        (self.root / evidence.SBOM).unlink()
        (self.root / evidence.NOTICES).unlink()
        evidence.archive_path(self.root, alpha).write_bytes(b"alpha fixture")
        evidence.json_write(self.root / evidence.BUILD, {"release": alpha, "tools": TOOLS})
        evidence.record(self.root, self.notary, alpha, TEAM)
        receipt = evidence.verify(self.root, alpha)
        self.assertNotIn("dependency_inventory", receipt)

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


class DesktopInventory(unittest.TestCase):
    def test_desktop_and_core_closure(self):
        generator_path = ROOT / "crates/seyal-core/scripts/supply-chain.py"
        generator_spec = importlib.util.spec_from_file_location("desktop_supply_chain", generator_path)
        generator = importlib.util.module_from_spec(generator_spec)
        generator_spec.loader.exec_module(generator)
        with tempfile.TemporaryDirectory() as tmp:
            workspace = Path(tmp)
            packages = []
            for name in ("seyal-term", "seyal-core", "gpu", "build-only", "dev-only", "other"):
                packages.append({"id": name, "name": name,
                                 "manifest_path": str(workspace / "crates" / name / "Cargo.toml")})
            def dep(name, kind):
                return {"pkg": name, "dep_kinds": [{"kind": kind}]}
            metadata = {"packages": packages, "resolve": {"nodes": [
                {"id": "seyal-term", "deps": [dep("gpu", None), dep("dev-only", "dev")]},
                {"id": "seyal-core", "deps": [dep("build-only", "build")]},
                *({"id": name, "deps": []} for name in ("gpu", "build-only", "dev-only", "other")),
            ]}}
            root, seen, kinds = generator.resolved_closure(
                metadata, workspace, ("seyal-term", "seyal-core"))
            self.assertEqual(root, "seyal-term")
            self.assertEqual(set(seen), {"seyal-term", "seyal-core", "gpu", "build-only"})
            self.assertEqual(kinds["build-only"], {"build"})
            _, core, _ = generator.resolved_closure(metadata, workspace, ("seyal-core",))
            self.assertEqual(set(core), {"seyal-core", "build-only"})


class AttestationInvocation(unittest.TestCase):
    def test_exact_signer_and_source_and_rejection(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name in (evidence.RECEIPT, evidence.SBOM, evidence.NOTICES,
                         "PROVENANCE.sigstore.json", evidence.archive_path(root, CONTEXT).name):
                (root / name).write_text("fixture")
            mock = root / "gh"
            mock.write_text('''#!/bin/bash
set -eu
[[ "$*" == *'--repo fixture/seyal'* ]]
[[ "$*" == *'--signer-workflow fixture/seyal/.github/workflows/release.yml'* ]]
[[ "$*" == *"--source-digest $GITHUB_SHA"* ]]
[[ "$*" == *'--source-ref refs/heads/main'* ]]
[[ "$*" == *'--deny-self-hosted-runners'* ]]
[[ "$*" == *'--bundle '* ]]
printf '%s\n' "$3" >> "$FIXTURE_LOG"
exit "$FIXTURE_RETURN"
'''.replace("\\n", "\n"))
            mock.chmod(0o700)
            log = root / "calls"
            env = dict(os.environ, PATH=f"{root}:{os.environ['PATH']}",
                       GITHUB_REPOSITORY=CONTEXT["repository"], GITHUB_SHA=CONTEXT["commit"],
                       GITHUB_REF="refs/heads/main", RELEASE_VERSION=CONTEXT["tag"][1:],
                       FIXTURE_LOG=str(log), FIXTURE_RETURN="0")
            args = ["bash", str(ROOT / "scripts/verify-release-attestation.sh"), str(root)]
            subprocess.run(args, env=env, check=True, capture_output=True)
            self.assertEqual(len(log.read_text().splitlines()), 4)
            failed = subprocess.run(args, env=dict(env, FIXTURE_RETURN="1"), capture_output=True)
            self.assertNotEqual(failed.returncode, 0)
            (root / "PROVENANCE.sigstore.json").unlink()
            missing = subprocess.run(args, env=env, capture_output=True)
            self.assertNotEqual(missing.returncode, 0)


class ChannelArtifacts(unittest.TestCase):
    def test_casks_have_distinct_install_paths(self):
        for channel, version, name, identifier, cli in (
            ("stable", "1.0.0", "Seyal", "dev.seyal.term", "seyal"),
            ("beta", "1.0.0-beta.1", "Seyal Beta", "dev.seyal.term.beta", "seyal-beta"),
        ):
            with self.subTest(channel=channel), tempfile.TemporaryDirectory() as tmp:
                archive = Path(tmp) / f"Seyal-{version}-darwin-arm64.app.zip"
                args = [sys.executable, "-I", str(ROOT / "scripts/homebrew-cask.py"),
                        str(archive), "--channel", channel]
                for bundle_id in (identifier, "dev.seyal.invalid"):
                    with zipfile.ZipFile(archive, "w") as out:
                        out.writestr(f"{name}.app/Contents/Info.plist", plistlib.dumps({
                            "CFBundleIdentifier": bundle_id,
                            "CFBundleExecutable": "seyal-term",
                            "CFBundleShortVersionString": "1.0.0",
                            "CFBundleVersion": "1.0.0",
                        }))
                        out.writestr(f"{name}.app/Contents/MacOS/seyal-term", "fixture")
                    result = subprocess.run(args, capture_output=True, text=True)
                    if bundle_id == identifier:
                        self.assertEqual(result.returncode, 0, result.stderr)
                        self.assertIn(f'app "{name}.app"', result.stdout)
                        self.assertIn(f'{name}.app/Contents/MacOS/seyal-term", target: "{cli}"', result.stdout)
                    else:
                        self.assertNotEqual(result.returncode, 0)


class FinalZipGate(unittest.TestCase):
    def test_corrupt_and_outside_bundle_rejected_before_extraction(self):
        for channel, tag, app, other in (
            ("stable", "v1.0.0", "Seyal.app", "Seyal Beta.app"),
            ("beta", "v1.0.0-beta.1", "Seyal Beta.app", "Seyal.app"),
        ):
            executable = f"{app}/Contents/MacOS/seyal-term"
            for name in (None, "outside.txt", f"{app}/../outside", f"{app}//outside",
                         f"{app}/./outside", app + r"\outside", f"{other}/Contents/Info.plist", executable):
                with self.subTest(channel=channel, name=name), tempfile.TemporaryDirectory() as tmp:
                    root = Path(tmp)
                    dist = root / "dist"
                    dist.mkdir()
                    archive = evidence.archive_path(dist, dict(CONTEXT, channel=channel, tag=tag))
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
                               RELEASE_CHANNEL=channel, RELEASE_VERSION=tag[1:], APPLE_TEAM_ID=TEAM,
                               FIXTURE_MARKER=str(marker))
                    result = subprocess.run(
                        ["bash", str(ROOT / "scripts/verify-macos-release.sh")],
                        cwd=root, env=env, capture_output=True,
                    )
                    self.assertNotEqual(result.returncode, 0)
                    self.assertEqual(marker.exists(), name == executable, result.stderr)


class Preflight(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        # Execute the actual composite's shell blocks. No network or production tokens.
        source = (ROOT / ".github/actions/release-preflight/action.yml").read_text()
        cls.blocks = [re.sub(r"^ {8}", "", m, flags=re.M)
                      for m in re.findall(r"^      run: \|\n((?: {8}[^\n]*\n|\n)+)", source, re.M)]
        assert len(cls.blocks) == 4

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

    def test_source_commit(self):
        beta = "b" * 40
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "output"
            gh = Path(tmp) / "gh"
            gh.write_text("""#!/bin/bash
set -eu
case "$2" in
  */releases/tags/v0.0.1-beta.6) echo "$FIXTURE_PUBLISHED" ;;
  */commits/refs/tags/v0.0.1-beta.6) echo "$FIXTURE_BETA" ;;
  */compare/$FIXTURE_BETA...$RELEASE_COMMIT) echo "$FIXTURE_RELATION" ;;
  *) exit 41 ;;
esac
""")
            gh.chmod(0o700)
            base = dict(os.environ, PATH=f"{tmp}:{os.environ['PATH']}", GH_REPO="fixture/seyal",
                        RELEASE_COMMIT=CONTEXT["commit"], RELEASE_CHANNEL="stable",
                        RELEASE_FROM_BETA="v0.0.1-beta.6", GITHUB_OUTPUT=str(out),
                        FIXTURE_PUBLISHED="true", FIXTURE_BETA=beta, FIXTURE_RELATION="ahead")
            for change, expected in [
                ({}, beta),
                ({"RELEASE_FROM_BETA": ""}, CONTEXT["commit"]),
                ({"RELEASE_FROM_BETA": "", "RELEASE_CHANNEL": "beta"}, CONTEXT["commit"]),
                ({"RELEASE_CHANNEL": "beta"}, None),
                ({"RELEASE_FROM_BETA": "main"}, None),
                ({"RELEASE_FROM_BETA": "v0.0.1-beta.7"}, None),
                ({"FIXTURE_PUBLISHED": "false"}, None),
                ({"FIXTURE_BETA": "bad"}, None),
                ({"FIXTURE_RELATION": "diverged"}, None),
            ]:
                with self.subTest(change=change):
                    out.write_text("")
                    p = subprocess.run(["bash", "-eo", "pipefail", "-c", self.blocks[1]],
                                       env=dict(base, **change), capture_output=True)
                    self.assertEqual(p.returncode == 0, expected is not None, p.stderr)
                    self.assertEqual(out.read_text(), f"commit={expected}\n" if expected else "")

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
                    p = subprocess.run(["bash", "-eo", "pipefail", "-c", self.blocks[2]],
                                       env=dict(env, FIXTURE_CONCLUSION=conclusion), capture_output=True)
                    self.assertEqual(p.returncode == 0, conclusion == "success")
            for gate in ["open", "closed"]:
                p = subprocess.run(["bash", "-eo", "pipefail", "-c", self.blocks[3]],
                                   env=dict(env, FIXTURE_GATE=gate), capture_output=True)
                self.assertEqual(p.returncode == 0, gate == "closed")


if __name__ == "__main__":
    unittest.main()
