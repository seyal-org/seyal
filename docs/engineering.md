# Engineering checks for every pull request

Use the PR itself as the record. A reviewer should be able to answer four questions in a few lines.

1. What problem does this solve, and what behavior must stay the same?
2. Which state, resource, data or permission changes hands? Explain the simplest viable design, any new dependency and the failure or rollback path.
3. Which tests cover each changed behavior, including failure cases? Give the command, result, tested commit and any missing coverage.
4. What did the independent reviewer check, and how were findings resolved?

Rust conventions (lints, unsafe, panics, visibility, secrets, queues, file size) are in [Rust standards](rust-standards.md).

## Local verification

- Inspect the whole diff against the intended base, including generated files, configuration and dependencies. Run `git diff --check <base>...HEAD`. Keep unrelated edits out.
- For code changes run `make check` and `make test`. Add targeted tests through `scripts/test.sh`. Run `make test-full` for shared contracts, runtime lifecycle, authorization, storage, cross-product changes or uncertain impact. Run all relevant platform and package checks locally. For Core boundaries include `LOCKED=1 sh scripts/check-independence.sh`.
- Map each changed path to an assertion. Exercise success, rejection, limits and cleanup where applicable. A bug fix should reproduce the old failure and pass after the fix. For refactoring preserve test discovery and behavioral assertions. Check per-product line coverage with `make coverage` when useful and inspect changed lines with `cargo llvm-cov --html`. Explain untested branches and residual risk. A percentage alone cannot establish correctness.
- For scripts and workflows run syntax checks and exercise changed commands, including a failing case. For prose-only edits check links, examples, referenced targets and consistency. Explain why runtime tests do not apply.
- Use `mod common;` for integration tests, isolated HOME/state/socket, unique IDs and readiness polling with deadlines. Avoid fixed sleeps. Never use personal sessions, credentials or production data.
- Test scratch space: `scripts/test-runner.sh` and `tests/common` give every test binary its own unique root (HOME, state, sockets, and `TMPDIR`, so `std::env::temp_dir()` is inside it) and remove exactly that path when the binary ends. Never delete by pattern, pid or name in the shared temporary directory; inside a test use `common::remove_own(path)`, which panics instead of deleting outside the root. `scripts/check-test-hygiene.py` (in `make check`, with a self-test of each rule) fails on any other recursive deletion in a test. A run killed with SIGKILL can still leave its one root; remove those by hand, by exact path.
- Tests that need an installed tool or the network are hermetic stand-ins by default; the real-tool variant is opt-in by environment variable (`SEYAL_TEST_REAL_HARNESSES=1`; `SEYAL_TEST_OLDER_SEYAL=<directory with seyald and seyalctl of an older version>`) and says so when skipped. Timeouts are failure deadlines on observed readiness, never the assertion.
- A test that returns early because a tool or service is missing (docker, vim, nvim, htop, fish, python3, perl, ssh) calls `common::skipped(reason)` (`crate::test_support::skipped` in unit tests). cargo hides the output of a passing test, so the runner prints `SEYAL-TEST-SKIPPED-SUMMARY` per binary and `scripts/test.sh` ends with `SEYAL-TEST-SKIPPED-TOTAL: N` and the list. A skip is never a pass: read that count. `scripts/check-test-hygiene.py` rejects an `eprintln!` that says "skipped" in test code, and any use of the system clipboard (`arboard`) in a test file: tests use `FakeClipboard`.
- Time in tests: never assert that something finished within a short wall-clock budget. Assert the state (for example a run is not yet recorded) or poll for readiness with a generous deadline that only bounds the failure. Lower bounds ("at least waited") are fine.
- Flake finder: `make load-runs` (`scripts/load-runs.sh [runs] [hogs]`, defaults 5 and 4) runs the whole suite repeatedly under niced CPU hogs and prints the failing tests of each run. Use it before reporting a test as stable.
- Keep test failures visible. Identify pre-existing failures on the same base and link their fix. A known baseline failure may accompany an unrelated inventory or documentation PR. Fix new regressions before merge. Record unavailable hardware or OS coverage as unverified and continue independent work. Never report skipped checks as passes.

## Reproducible checks (macOS and Linux)

Prerequisites: Rust 1.100.1 (rust-toolchain.toml; installs rustfmt and clippy), Python 3.11 or later, git, curl; Zig 0.17.1 is installed into `.tools/` on demand (`make setup`). Linux building `seyal-term` also needs `build-essential pkg-config fonts-noto-color-emoji mesa-vulkan-drivers libvulkan1` (same as CI). Run `make setup` once before calling `cargo` directly: it also builds the terminal engine (`crates/seyal-core/scripts/engine-source.sh`, several minutes the first time, again after a change to `engine-pin/`) into `crates/seyal-core/.tools/`, where the cargo config looks for it. Every build and test command uses `--locked`. The engine's optimize mode is that of the build cargo links: `ReleaseFast` by default (`GHOSTTY_DIR` in the cargo configs); `scripts/fuzz.sh` builds and links a `ReleaseSafe` one (Zig's safety checks). Any build can do the same: `GHOSTTY_DIR=$(sh crates/seyal-core/scripts/with-zig.sh sh scripts/engine-source.sh ReleaseSafe)`.

| CI step | Local command |
| --- | --- |
| hygiene: file size, licences, script syntax | `make check` (also runs fmt, clippy and independence below) |
| fmt (every file), all-target clippy `-D warnings`, `unreachable_pub`, service-only clippy, test hygiene, perf-harness selftest | `make check` (workspace; full CI runs the same checks; `scripts/check-ci-coverage.py` fails when `make check` runs a script or flag set CI does not) |
| tests, hermetic | `scripts/test.sh --release --locked --no-fail-fast --workspace --lib --bins` plus `scripts/test.sh --release --locked --no-fail-fast -p seyal-core --test workspace_names` (PR, merge queue and main on Linux; main on macOS every two hours), or `scripts/test.sh hosted` (nightly, weekly and manual), or `make test-full` locally; one binary: `scripts/test.sh --release --locked -p seyal-core --test <name>` |
| agent scale at 10 agents (PR, merge queue and main on Linux; 100 agents weekly) | `SEYAL_SCALE_AGENTS=10 scripts/test.sh --release --locked -p seyal-core --test agent_scale_smoke -- --include-ignored --skip at_scale --nocapture` ([performance](performance.md#agent-scale-gate-134)) |
| core with every pack off (weekly and manual, Linux) | `scripts/test-core-only.sh` (needs root or passwordless sudo; as root also `SEYAL_CORE_ONLY_USER=<ordinary user>`) |
| Core independence | `make check` (runs `LOCKED=1 sh scripts/check-independence.sh`) |

[CI](../.github/workflows/ci.yml) runs on pull requests, in the merge queue and on pushes to `main`, on Linux. The
required checks are `hygiene` and `ci-gate`. `ci-gate` fails unless hygiene, `test-linux`, docs and security passed, so
a change of runner image never changes a required check name. The website's browser jobs run only when website, docs,
script, workflow or root files changed. A newer commit cancels the previous run for that pull request; runs for pushes
to `main` and merge queue runs are never cancelled.

[macOS CI](../.github/workflows/ci-macos.yml) runs the macOS Arm64 job (workspace unit/binary tests, the workspace-name
action regression tests, live handoff, shipped-code lints, the latency-bench tests and the bundled app) on `main` every two hours, because macOS
runners are scarce. A commit that already passed is not tested again. A failure opens the issue "macOS tests are
failing on main" with the commits since the last pass, and the next pass closes it. A run that got no runner is
`cancelled`: the commit is untested, no issue is opened, and the next run tries again.

`scripts/test-macos-app.py` opens the bundled app on that runner and drives it with real key and pointer events: the Dock
and Cmd+Tab, the menus, selection, pane colours and live handoff. It takes over the keyboard, pointer and clipboard, so it
refuses to run anywhere else without `--disposable-mac`. Build the app for it with `make bundle CHANNEL=dev`.
It also refuses a pre-existing Seyal Dev window and launches a private copy of the bundle. Cleanup signals
only processes using that copy. Run `python3 -I scripts/test-macos-app.py --self-test` to check ownership without using the desktop.

So a change can reach `main` before any macOS test. Add the `macos` label to a pull request that touches windows,
rendering, PTYs, the terminal engine or other platform code: it then runs the macOS job on every push, and `ci-gate`
requires it. Adding any label restarts the pull request's CI.

The release workflow refuses to build unless `hygiene`, `ci-gate` and `test (macos-26)` succeeded on the released
commit (`REQUIRED_CHECKS` in `.github/actions/release-preflight/action.yml`). A stable release that promotes a published beta (`from_beta`) relies on the checks that beta passed. The read-only Ubuntu preflight rejects ineligible commits before the macOS build job is allocated; the build job repeats the same checks after any signing-environment wait. If the last scheduled run did not cover that commit, start `ci macos` by
hand on `main` first.

**Core-only run.** `scripts/test-core-only.sh` runs the `seyal-core` library and integration tests
with all six packs locked off by a device policy. The policy exists only in a private mount
namespace of the run; the machine's own `/etc/seyal` is never written, and the run refuses to start
when it cannot make the namespace or when `packs.list` does not show six packs off. A test may fail
only with a `locked` refusal that names the pack, and only when `scripts/test-packs.txt` lists it as
`<binary> <test> <pack> <subject|fixture>`: `subject` tests that pack, `fixture` tests something
else and uses the pack on the way. Never list any other failure: it is a core dependency on a pack,
so fix it. A listed test that passes also fails the run, so remove its line. An unexplained
failure is run again alone, and failures the same machine has without the policy are printed apart. `packs`, `packs_core_only` and `device_policy`
are left out, because they switch or lock packs themselves. In a test, take the code of an expected
refusal with `common::code`, so that a pack refusal shows its name.

[Extended CI](../.github/workflows/ci-extended.yml) runs Mondays at 03:23 UTC and on manual dispatch.
It calls the reusable native-test and security workflows. It runs the hosted hermetic suite on
Linux and macOS, protocol tests on Windows, the Linux soak smoke test and the core-only run. The hosted suite omits
the reference-machine timing benchmarks. Core's startup and flood budgets run in
`make test-full`. The Settings window budgets and the [palette timing test](perf-core.md#command-palette-at-scale-145)
run serially after the functional tests in `make test` and `make test-full`. Manual runs can also
build and verify packages for all four Linux and macOS targets. Package artifacts expire after
three days. Standard public runners are used throughout, with at most two native matrix jobs or
two packaging jobs from one extended run at a time. Native jobs share the Zig, Linux package,
and Rust cache setup in [setup-native](../.github/actions/setup-native/action.yml).

The terminal flood tests exercise real PTY draining and cleanup, scrollback eviction, memory
growth and history reflow. They can take substantially longer in debug builds. For an isolated
recheck, run `heavy_output_is_bounded_and_drop_cleans_up` and
`scrollback_is_bounded_and_stays_put_during_output` in the Core library,
`fed_forever_memory_stays_bounded` in `fuzz_terminal`, and
`history_is_bounded_reflows_on_resize_and_the_alternate_screen_has_none` in `terminal_fixtures`.
Run each filter through `scripts/test.sh --release --locked -p seyal-core` with `--lib` or
`--test <binary>` so each test starts with private state. PTY allocation failures from the host
are separate from assertions about scrollback or cleanup.

`make audit` runs the local supply-chain and advisory checks. `make soak` includes the flood
leak soak, and `make fuzz` runs the longer deterministic fuzz campaign. Linux (Docker, from the repository root; `rust:latest` already has python3, curl, xz and a C toolchain; fmt, file size, licences, clippy and two test binaries of seyal-core):

```sh
docker run --rm -v "$PWD":/w:ro rust:latest sh -ec '
rustup component add rustfmt clippy
mkdir /s && cd /w && tar --exclude=./target --exclude=./worktrees --exclude=./.tools --exclude=./.git -cf - . | tar -xf - -C /s
cd /s && export CARGO_TARGET_DIR=/tmp/t
cargo fmt --check -p seyal-core
sh scripts/check-file-size.sh
python3 -I scripts/licenses.py crates/seyal-protocol crates/seyal-client crates/seyal-browser crates/seyal-core crates/seyal-term
sh crates/seyal-core/scripts/with-zig.sh sh -c "cd /s && cargo clippy --release --locked -p seyal-core --all-targets -- -D warnings"
sh crates/seyal-core/scripts/with-zig.sh sh -c "cd /s && scripts/test.sh --release --locked -p seyal-core --test agents_ext --test agents_ext_ship"
'
```

 A native Linux host, real GPU and `seyal-term` snapshot tests on a real GPU are unverified.

### macOS SDK 26.4 and later

Current builds use Zig 0.17.1 and need none of this. It applies only to older revisions that pin Zig 0.15.2, such as those `scripts/perf-baseline.sh --tree` builds.

Zig 0.15.2 fails to link against the macOS SDK that ships with Xcode or the Command Line Tools 26.4 and later ([ziglang#31658](https://codeberg.org/ziglang/zig/issues/31658)). The `libghostty-vt` build stops with `undefined symbol: _abort`, `__availability_version_check` and many more libc symbols. The cause is in the SDK's `usr/lib/**/*.tbd` files: they list `arm64e-macos` but not `arm64-macos`, so Zig finds no symbols for its target. Zig 0.16 and later are fixed. A system-wide SDK is not changed; use one of these:

- **Older SDK.** Install Xcode or the Command Line Tools 26.3 or older beside the current ones and set `DEVELOPER_DIR` for the build, for example `DEVELOPER_DIR=/Applications/Xcode_26.3.app/Contents/Developer make bundle`.
- **Patched SDK copy (no download).** Clone an installed SDK into a directory you own, add `arm64-macos` to every `.tbd` target list, and put an `xcrun` shim that returns the copy's path in front of `PATH`:

  ```sh
  root="$HOME/.local/share/seyal-zig-sdk"; sdk="$root/MacOSX-tbdfix.sdk"; mkdir -p "$root/shim"
  cp -cR /Library/Developer/CommandLineTools/SDKs/MacOSX.sdk "$sdk"   # -c clones on APFS
  chmod -R u+w "$sdk"
  find "$sdk" -name '*.tbd' -type f -print0 | xargs -0 sed -i '' 's/arm64e-macos/arm64-macos, arm64e-macos/g'
  printf '#!/bin/sh\ncase "$*" in *--show-sdk-path*) echo "%s"; exit 0 ;; esac\nexec /usr/bin/xcrun "$@"\n' "$sdk" > "$root/shim/xcrun"
  chmod +x "$root/shim/xcrun"
  PATH="$root/shim:$PATH" make bundle
  ```

  Keep one Zig 0.15.2 on `PATH` (a `zig` next to the shim works) and `with-zig.sh` uses it instead of downloading a copy into each worktree's `.tools/`. Verified with `make bundle` on SDK 26.5 and an Apple silicon Mac. Clean up by deleting the directory.

### Linux in a Lima VM

`aarch64` Ubuntu 24.04 in a Lima VM has run `make check`, `make test`, `make test-full`, `make audit`, `make fuzz`, `make soak`, `make test-cross-uid` and `scripts/compat-matrix.sh` natively. Not available: x86_64, a display or GPU (the headless GPU tests and `xvfb-run seyal-term` run on Mesa lavapipe, `hardware=false`, which proves no GPU qualification), Docker and sshd (their tests skip and are counted).

1. Copy the exact commit into the VM's own disk (`git archive <sha> | limactl shell <vm> -- tar -x -C ~/seyal`); do not mount host source.
2. `sudo apt-get install build-essential pkg-config python3 git tmux htop vim neovim zsh fish curl lsof fonts-noto-color-emoji mesa-vulkan-drivers libvulkan1 xvfb`, then rustup (the pinned toolchain installs on first use; `check-independence.sh` exports it for its temporary copies). `make audit` also needs `cargo-deny`, `cargo-audit`, `gitleaks` and `actionlint`, and a git history to scan.
3. Run the make targets above. Ubuntu's default umask is 0002. `scripts/test-runner.sh` runs every test under umask 022, but the build is yours: build with umask 022, because the daemon refuses a live handoff to a successor binary that others or the group can write (`fr_c` fails with `handoff_failed` on a binary built under 002). Do not start a run under `nohup` unless a test is known to cope with an ignored SIGHUP.
4. `make test-cross-uid` needs passwordless `sudo` and the `nobody` user (both exist in the VM).
5. Soak budgets in `scripts/soak.sh` were measured on macOS; see [fuzzing and soak](fuzzing.md) for the Linux figures. See [GitHub Actions](https://github.com/seyal-org/seyal/actions) for hosted results.

## Faster test loop (optional)

`scripts/test-nextest.sh` runs the suite through `cargo-nextest` (one process per test, config in `.config/nextest.toml`). It points the cargo target runner at `scripts/test-runner.sh`, so every test process gets its own private HOME, state directory and socket. Install the tool once with `cargo install cargo-nextest --locked` (a development tool, not a dependency). Example: `scripts/test-nextest.sh -p seyal-core --test packs`. It is optional until measured: it has not been run on this repository yet, runs no doctests, and the per-test runner cost (`lsof` cleanup) is unmeasured. `scripts/test.sh` stays the reference and what CI uses.

## Development and release channels

`SEYAL_CHANNEL` is read at compile time in `crates/seyal-client/src/channel.rs`.
It accepts `release` (production identity), `beta` and `dev` (default). The release
workflow maps contributor-only alpha to the existing production identity. Bundling builds
both executables for the selected channel in their own target directory. A beta tag
requires a beta build. See [running the channels locally](term-product-README.md).
Tests use the compiled channel for path names and a private profile for all runtime checks.

## Supply chain

The build also fetches the terminal engine's source and packages (`scripts/engine-source.sh`, pinned by hash in `engine-pin/`, recorded in the SBOM); neither fetch is covered by `cargo deny` sources (see [security](security.md), SEC-F19-06). The CI advisories job pins `cargo-audit` (0.23.0) and `crates/seyal-core/scripts/with-zig.sh` uses an existing `.tools/zig` only if it recorded the pinned archive checksum when it installed it (the binary is never run to find out); this catches drift, not tampering: a forged sidecar with the pinned sum is trusted; otherwise it reinstalls. `make audit` runs `scripts/supply-chain.py all`; `make check` runs its offline `static` part. Needs `cargo-deny`, `cargo-audit`, `gitleaks`, `actionlint`; a missing tool fails with its install command (never skipped).

| Gate | Policy | Fixture that must fail |
| --- | --- | --- |
| Workflows (`static`) | Actions pinned to a full SHA with a `# vX.Y.Z` comment; every job declares `permissions`; release publishing has scoped write access; no `pull_request_target`; the tap token updates the release cask and the Cloudflare token is passed only to the production Pages upload action; `persist-credentials: false`; cargo needs `--locked`; `actionlint` | tag/branch pin, missing or write permission, custom secret, unlocked cargo |
| Unsafe (`static`) | Blocks only, in files listed in `scripts/unsafe-allowlist.txt`; no `unsafe fn/impl/trait/extern` in `src`; clippy still requires `// SAFETY:` | unlisted file, `unsafe fn`, stale entry |
| Advisories | `deny.toml`: vulnerabilities, unsound, yanked and unmaintained all fail (`unmaintained = "all"`); four transitive unmaintained crates (`ttf-parser`, `zbus_names`, `zvariant*`, no upstream fix) are ignored via dated ledger entries; `deny.toml` keys and values are fixed by `check_policy` (no `skip-tree`, `clarify`, `allow-org`, `graph.exclude`, weaker severities); `cargo audit` on both lockfiles | local advisory DB hit on `libc` |
| Licences, sources, bans | Permissive allowlist only; crates.io only (no git or other registry); wildcard versions denied; `scripts/licenses.py` stays | GPL crate, git dependency |
| Secrets | `gitleaks git` over full history (the same tool as the commit hook) | generated token in a temp tree |
| Exceptions | Every relaxation in `deny.toml` needs an entry in `scripts/supply-chain-exceptions.toml` with kind, id, rationale, owner and `expires` (at most 180 days out). Expired, unmatched or wildcard entries fail. None exist today. | expired, ownerless, unmatched, wildcard |

`python3 -I scripts/supply-chain.py self-test` runs all fixtures (51). CI mirrors this: the `supply-chain` job is blocking and includes `cargo deny check advisories` (so a new advisory fails CI by design); only the `advisories` job (`cargo audit`, a second feed reader) is `continue-on-error`. Lockfile drift fails because every cargo call is `--locked`; the toolchain is pinned in `rust-toolchain.toml`. Reporting: `SECURITY.md` (private reporting setup is pending).

## Customer documentation

**Documentation is part of acceptance.** A change is not done until the docs match it. In the same PR, either update the pages under `website/` or say why no user-visible behavior changed. User-visible means: an action, setting, key binding, CLI flag or exit code, a default, an install, upgrade or uninstall step, an error message people will search for, a limit, or a security, privacy or data-handling fact.

- Show the changed behavior with a command or screenshot taken from the candidate build (a built app, or the offscreen scene runner with synthetic content), not from memory or code reading. Copy only output you ran.
- Mark behavior that is not in the latest release as **Not in release X**, on the same line or table row as the action, setting or command it marks (the verification script exempts only that line). For copyable commands, put the marker in a separate cell of the same table row. Never describe unreleased behavior as available.
- Add or update the replay in `scripts/verify-release-quickstart.py` when a guide's commands change, and keep `make docs-check` passing.
- Published screenshots come from the release itself or the offscreen scene runner with synthetic content, and the caption says which.
- An issue's acceptance criteria name the docs it changes. Review checks them like any other criterion.

The site in `website/` is a Next.js static export (`website/README.md`); the docs sources stay in `website/src/content/docs/`. `make docs-check` runs the whole static gate, and `make site-e2e` and `make site-quality` run the browser and visual checks. The site in `website/` describes one released artifact, so verify it against that artifact. `make verify-release-docs RELEASE=0.0.1-beta.6 APP=/path/Seyal.app ZIP=/path/archive.zip SHA256=<hex>` runs `scripts/verify-release-quickstart.py`: it checks the archive digest and bundle version, replays the quick start against the app with a private `HOME` and synthetic fixtures (add `VERIFY_FLAGS=--window` for the real window, `--ui` for scripted key chords on a GPU), and checks that every action, setting and command the pages name exists in that release. It installs and removes nothing. `python3 -I scripts/verify-release-quickstart.py --release R --self-test --sha256 <hex>` proves the static checks fail on broken pages. `make docs-check` is the pull-request gate (CI job `docs`): it takes the release and digest the pages claim, runs the static checks and their self-test, builds the site from the committed lockfile, and checks every rendered link, anchor, image alt text, title, `lang` and single `h1` (`scripts/check-site-links.mjs`, which also has a self-test and rejects a lockfile entry without an integrity hash). `.github/workflows/release-docs-verify.yml` is run by a maintainer (workflow dispatch with the tag) after a release is published: it checks the default branch's pages against that release's archive (an archive digest cannot be written into the commit that produces it, and a release published with the workflow token cannot trigger another workflow). A red run means the pages do not yet describe that release. Rendered review (390, 768 and 1440 px, both themes) and independent review stay manual: [website/README.md](../website/README.md).

For an artifact that supports top-level argument handling, add `VERIFY_FLAGS=--expect-top-level-cli` to replay app help, release version, and a rejected flag before starting the sandbox service.

## Issue reconciliation

At pickup, check the issue's current owner and assign the agreed developer if permitted. AI-assisted work needs an accountable human owner. Contributors without assignment permissions can ask a maintainer for help and continue authorized work.

Before merge, the author maps acceptance criteria to the diff and tests. Use `Closes #NUMBER` for full completion and `Refs #NUMBER` for partial work, recording remaining criteria on the issue. For partial work, avoid closing keywords in commit messages and avoid manually linking the issue in GitHub's Development sidebar, since either can close it on merge. The reviewer checks ownership, links and evidence. Update `docs/status.md` when product status changes.

After merge, maintainers verify linked and related issues potentially satisfied by the change against the merged revision. At existing milestone close, check open issues against current main and tests for completion by other PRs. Close only fully satisfied issues and link evidence; update partially satisfied issues with remaining work. No new tracking system or CI gate is required.

## Delivery feedback at milestone close

PR authors may record an actionable lesson or follow-up in the [PR template](../.github/pull_request_template.md). At the existing milestone close, maintainers scan these notes for recurring lessons, link follow-up issues where action is needed, and record the links in the milestone discussion. Keep the notes brief and skip them when there is nothing actionable.

AI usage estimates are optional. When useful, attribute an estimate to the change, state the units and source or method, and describe uncertainty. Omit prompts, credentials and private data. No AI tools, telemetry or cost reporting are required. Estimates are not a basis for ranking contributors.

## Review the boundaries the change touches

| Boundary | Evidence to look for |
| --- | --- |
| Terminal and client | One VT authority per session. Display state can be discarded and rebuilt. Client lag cannot stall PTY progress. Test disconnect, resize ownership and resync. |
| Runtime | One owner for each child, descriptor and task. Bound queues and allocations. Explain lock ordering and cancellation. Test exit before EOF, EOF before exit and cleanup on error. |
| Security | Treat escapes, remote data and plugins as untrusted. Preserve caller and target checks through nested work. Same-user processes share OS authority. Test denial before effects. Keep secrets out of evidence and report sensitive findings privately. |
| Rust and storage | Keep APIs narrow, errors explicit and unsafe invariants local. Validate state before recovery. Test interrupted writes and compatibility when formats change. |
| Hot paths | Inspect blocking, allocation, redraw and queue behavior. Add deterministic regression assertions. Full performance measurement belongs at [milestone close](performance.md). |

Use one consolidated independent review on the proposed commit. Resolve findings, retest affected paths and have changed portions reviewed again. Recheck head and base before merging. Revalidate any changed integration behavior. Keep the review proportional to risk. Hosted checks are supplemental for Foundation. Preserve workflows and protections.
