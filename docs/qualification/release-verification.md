# Public release artifact qualification (#26)

Signing/notarization alone is not release acceptance. Record one receipt per published
platform/architecture, release tag and immutable source SHA. The owner approves each target
only after its evidence passes. Do not use a skipped check or a fixture as platform evidence.
Do not republish an existing tag with a different commit or different signed bytes.

## Before using a production release

1. Merge the reviewed exact candidate only after CI. Run the manual `Release attestation test`
   on the default branch: real target-filtered desktop SBOM generation, synthetic provenance
   signature, wrong signer/source, altered bytes and missing bundle rejection. No Mac runner
   or real release is needed. Synthetic attestations are not release evidence.
2. Run `macOS signing test` using its checksum-pinned historical fixture. Verify the job
   passes the re-extracted ZIP checks and uploads/downloads only an internal draft. No public
   cask change. Do not publish the fixture.
3. Release an owner-approved **new beta tag** through the normal release workflow. Verify
   exact-SHA CI, protected signing, receipt, authenticated provenance and publication jobs
   all succeed. Retain the workflow URL, tag/commit, submission ID, tool versions and ZIP
   SHA-256. If a signing or attestation step fails, publish must be skipped. Rerun failed
   jobs rather than rebuilding when the same-run artifacts are retained. Never bypass the
   stable or website clearance checks.

## Independent macOS Apple Silicon verification

Use a different supported Mac or a fresh supported macOS user profile, without locally
imported developer certificates, trust overrides, quarantine exceptions or previous manual
launch allowance. The test must use the public ZIP for the exact release, not a checkout build
or signing fixture. Preserve existing user data: use disposable test state and never delete
the owner's app state. Install normally from a browser download; do not remove quarantine
or disable Gatekeeper.

- Download the ZIP, checksum, SBOM, notices, provenance bundle and receipt from the official
  release page. Use the [release verification commands](../homebrew.md#verify-public-release-evidence).
  Record verification of the exact tag, source SHA and full ZIP digest.
- Extract in Finder, move Seyal.app into Applications, and launch normally. Record whether
  there is an unexpected Gatekeeper/security prompt or any override required. Fail if identity
  verification, ordinary launch, or the user flow requires a trust bypass.
- In Terminal record:

  ```sh
  codesign -dv --verbose=4 /Applications/Seyal.app 2>&1
  codesign --verify --deep --strict --verbose=2 /Applications/Seyal.app
  spctl --assess --type execute --verbose=4 /Applications/Seyal.app
  ```

  Expected: the release Developer ID team, hardened runtime, timestamp and stapled ticket;
  app, CLI, helper valid; Gatekeeper accepted with source `Notarized Developer ID`.
- Confirm first shell, creating/splitting a pane, quitting and relaunching, and the service/CLI
  work normally. Follow the version-specific getting-started qualification (#154).
- On a disposable test profile, install the preceding approved beta and exercise the
  supported upgrade to the candidate (including Homebrew beta upgrade if using Homebrew).
  Verify the published cask points to the exact tagged ZIP and checksum; relaunch, check
  preserved workspace and state, and verify the upgraded app again. Record uninstall/reinstall
  if within the release qualification scope.
- Record tester (second person if available; otherwise explicitly note same owner with
  independent machine/profile), OS version/architecture, exact artifact, steps, expected
  results, actual results and sanitized output. Attach evidence to #26 and #154.

## Negative checks and platform scope

For an isolated disposable copy, alter the ZIP, remove provenance, substitute a wrong
workflow or source digest, and verify rejection without executing the invalid software.
The attestation diagnostic job tests these cases using synthetic files; the release
workflow must also fail closed for the actual published artifact. Exercise retained
same-run unsigned and signed retry paths and failed/partial publication without overwriting
existing released assets. Do not deliberately interrupt or invalidate a customer release.

The current public desktop release workflow supports macOS ARM64 only. Linux desktop
packaging and clean-machine release verification remain independently qualified work;
a successful macOS run is not Linux qualification, and no Linux desktop artifact is
published by this workflow. Any Linux artifact intended for public distribution requires
its own exact-architecture package, signed provenance, documented install and verification
path, clean-host receipts and negative tests. Mac readiness must be based on its own evidence,
not a Linux failure or a ticket-close exception. Replace the existing global stable gate
only after the owner approves a reviewed mechanism enforcing those exact per-platform receipts.

## Receipt to attach

| Field | Value |
| --- | --- |
| Release/tag | |
| Source commit | |
| Platform/architecture and OS | |
| ZIP/package SHA-256 | |
| CI, signing, attestation, publish URLs | |
| Artifact provenance and SBOM verification | |
| Apple notarization submission and team (Mac only) | |
| Independent install/first launch/upgrade evidence | |
| Failure/negative and retry evidence | |
| Tester and date | |
| Owner decision (go/no-go) | |

Keep #26 open until its applicable original acceptance criteria are fully evidenced.
