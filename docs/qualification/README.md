# Release qualification case catalog

[release-cases.csv](release-cases.csv) is the single case-level source for the test automation plan,
imported from the owner's 24 December 2026 release checklist. GitHub issues remain the requirements,
ownership, and acceptance source; [#140](https://github.com/seyal-org/seyal/issues/140) governs
this overall plan. Existing test code is the executable source, not a competing catalog. The input
matrix in [#148](../qualification-input-matrix.md) remains supporting evidence, not a second backlog.
Do not copy test bodies into the CSV or spawn 529 tickets. Keep existing IDs stable. Extend a row
for a platform difference; add an ID only for a verified uncovered behavior.

## Runner decision before implementation

Audit of the 15 latest main-push CI runs on 24 December (base
`54918359a600e89997c330db530469f158d97a86`): 5 successes, 9 failures, 1 cancellation.
The macos-15 job passed 7 times and was cancelled 8 times; in 7 failed workflows it was the only
non-green job. The cancelled jobs had no recorded failing step; runner/quota/scheduling or
cancellation cause is unconfirmed without organization telemetry. The latest
[run](https://github.com/seyal-org/seyal/actions/runs/51382542851) passed macOS and failed the
supply-chain check; resolve that independently without changing its gate.

The required checks are `hygiene` and `ci-gate`. #619 moved the quick macOS job back to macos-15, while the release
build needs Xcode 16.4, and put it behind `ci-gate`, so the next runner move needs no ruleset change. The quick macOS
job runs in the merge queue and on main (on a PR with the `macos` label);
the extended native workflow already
covers Linux x86_64, ARM64 and Mac. Use existing Linux-hosted runners for platform-neutral work and
real remote fixtures, and existing Macs for OS-dependent smoke. Do not add another mandatory matrix.
Inspect organization runner usage/queue/cancellation history; rerun only the transient failed job, not
every workflow. A cancelled or skipped test is not a pass. In a separate focused PR after measuring
equivalence, consider moving platform-neutral lint and tests to Linux, retaining a short native Mac
check and honoring the exact-candidate release check. Do not remove required coverage or change
branch protections. Keep heavy native/visual/remote qualification on demand, not on every PR.
Use trusted local Mac qualification on an isolated account/workspace (OrbStack); never attach
a personal machine as a public PR runner. Linux GUI requires a graphical VM/desktop, not only a
headless runner. Use existing caches; investigate repeated toolchain setup before adding infrastructure.

## Read the CSV

- The 529 original IDs, original issue/action references, test steps and cadence are retained except
  for explicit safety/accuracy corrections; priority is a planning label, not a new release gate.
  SSH-03 and A11-02 are P0 candidates because trust and keyboard operation are critical.
  INS-01 and INS-03 are CLI, not UI. Native UI is a requirement, not a commitment to Appium.
- Scope review requests release-scope confirmation; applicability is preliminary, not feature status. "Shared candidate" means assess the existing
  behavior on that platform; "Conditional" requires checking release scope;
  "Mac-only" excludes the OS-specific assertion on Linux. Mac ARM64, Linux x86_64 and Linux ARM64
  each require separate disposition and evidence. No new feature is implied.
- Linux shared procedure: use supported configured key bindings (do not blindly translate Cmd to
  Ctrl), actual X11/Wayland as advertised, native clipboard/IME, Linux package paths and private
  XDG state. A software renderer or Xvfb smoke is not physical GPU/display qualification.
- Existing planning owner/lane is routing guidance, not a new requirement or assignment. Keep the
  original issue/action column. If missing or ambiguous, reconcile with #140 and the current issue
  before writing tests. Owner rows are not proof a particular feature is implemented.
- Rows marked "Partial; not run" link existing assertions partially; Core paths are
  `crates/seyal-core/tests/`, Term app paths are `crates/seyal-term/src/app/`. Others marked "Inventory" need exact
  test-function inventory. An existing runner or test name is not a pass. Read the assertion,
  distinguish stand-in, actual PTY, OS integration, actual desktop, live remote fixture, and
  matched hardware; record the remaining coverage only. Update the mapping on the same PR as
  new/changed assertions. Do not create a parallel framework or duplicate successful assertions.
- Runner codes: CORE = Linux hosted where platform-neutral, native OS for OS-dependent checks;
  UI = actual native desktop plus existing structural/golden tests; REMOTE = isolated SSH/K8s
  fixture plus actual native interaction when called for; PKG = exact release artifact on that OS;
  PERF = matched native hardware (hosted smoke separate); MAC = Mac native or release job;
  HUMAN = human in isolated target OS/account. A CLI action alone does not test native GUI behavior.

## Execution: reuse rather than replace

1. Inventory current coverage at the candidate SHA: `scripts/test.sh fast`, `scripts/test.sh hosted`,
   `make test-full`, existing scene runner/goldens, native accessibility and input matrix, exact
   release quickstart and performance qualification. Map assertion and residual to case ID.
2. UI (#148/#142): share scenarios and assertions; choose the smallest feasible native driver
   after a real-window spike (Mac accessibility API or equivalent, Linux session-appropriate driver).
   Use actual mouse/keyboard and OS accessibility tree with independent Core/PTY evidence;
   retain per-backend golden references; no blind screenshot refresh. Preserve human checks
   for real IME, screen reader, usability and physical GPU. Avoid new runtime dependencies.
3. SSH (#562/#445/#146): existing `scripts/test.sh --release --locked -p seyal-core --test live_ssh`.
   Use OrbStack Docker/VM on Mac, Docker OpenSSH on Linux. Reuse the existing harness; only
   add residual real-user journeys. Private HOME, state/socket, synthetic keys, private SSH
   config/known_hosts and owned link; loopback only; no disabling host verification. Test
   trust mismatch, unknown key, auth refusal, reconnect, forwarding and cleanup. No real hosts.
4. K8s (#597/#445/#146): existing `scripts/test.sh --release --locked -p seyal-core --test kube_pods`.
   Mac: OrbStack Kubernetes with test-owned namespace and exported private kubeconfig; Linux:
   disposable kind (confirm runner support). Set SEYAL_TEST_KUBE_CONTEXT and SEYAL_TEST_KUBECONFIG
   explicitly to owned fixture; for the existing real pane test provision a synthetic listening pod
   in the disposable cluster's kube-system and set SEYAL_TEST_KUBE_POD/SEYAL_TEST_KUBE_PORT.
   Never run the test on a personal, shared or production cluster. Verify explicit context,
   pods/exec/logs/forward, protected grants/revocation, isolation, close and cleanup. Distinguish
   existing stand-in assertions from live results.
5. Report each run separately, keyed by ID, candidate SHA/artifact digest, OS and arch. Include
   status PASS/FAIL/BLOCKED/NOT RUN/NOT APPLICABLE (reason and approval for scope disposition),
   expected/actual, test identifier, OS/display/GPU, fixture/tool versions, time and redacted
   evidence link. Check SEYAL-TEST-SKIPPED-TOTAL; missing fixture is BLOCKED, never PASS.
   Do not write run-specific status back into the case definitions. A local release orchestration
   entry point can invoke current commands and emit reports; it must not implement tests twice.
6. Never manipulate personal sessions, global power/network settings, credentials, repositories,
   or kubecontexts. Use fixture-owned process IDs/containers/namespaces, test-owned repos, bounded
   waits and cleanup. Any destructive, update, merge, agent, remote or clipboard scenario must
   use the disposable environment; no real deploy or push. Confirm actual actions/claims first.

## Release isolation

Existing [#2](https://github.com/seyal-org/seyal/issues/2), [#3](https://github.com/seyal-org/seyal/issues/3)
and [#26](https://github.com/seyal-org/seyal/issues/26) remain authoritative for January 1 Mac public
beta, Foundation and artifact-trust gates. This catalog neither waives nor enlarges them.
Dec 24–27: map existing checks, parallel UI/SSH/K8s residuals in existing tickets with small PRs;
Dec 28–31: protect Mac exact-candidate qualification time; Linux best effort only. P0 and
every-release rows applicable to the shipped scope must be reconciled against existing gates,
not silently skipped; area-change rows run when affected. Stable-only cadence stays stable-only.
Record unsupported/out-of-scope cases explicitly; absence of feature is not approval to omit an
existing release requirement. Shared security/data-loss regressions block every affected platform.
Linux-only failures block Linux only. Qualify x86_64 first, ARM64 independently; do not claim broad
distribution/display/GPU support without evidence. Dec 31 separate GO/NO-GO decisions; Jan 1
publish Mac only if its existing gates pass, and Linux only if its own gates pass. No Linux
dependency on the Mac plan. No Foundation or workflow/runtime edits are included here.
