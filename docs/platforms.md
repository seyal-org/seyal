# Platform matrix (SEC-019)

A row says only what was actually run (summary: [status](status.md)). `core.info.platform` reports the same tier and the capabilities of the running build; a capability the OS cannot provide is `enabled:false` with a reason, never simulated.

| Platform | Core (headless daemon, CLI, MCP) | Terminal client | Evidence / limits |
|---|---|---|---|
| macOS arm64 (Apple M5 Pro) | **verified**: full `cargo test --release` of `seyal-core` (includes `tests/bench_core.rs`, `tests/sec_core.rs`, `tests/packaging.rs`, `tests/gitsafe.rs`); real keychain, real `sandbox-exec`, real docker container, real `dpkg` (in a container) | **verified**: tests, Metal `--bench` (hardware GPU), ~76 MiB/s PTY, 2.7 ms frame CPU | [baseline-perf](baseline-perf.md). Screen-reader/visual qualification not done. |
| Linux aarch64 (Debian container, rust:latest) | **verified**: `cargo test --release` of `seyal-core`, same test binaries as macOS (macOS-only checks `skip`: keychain, `pkgbuild`, docker-in-docker); budgets in `docs/perf-core.md` | builds; 46/47 tests (one needs a colour-emoji font); no GPU/window run | Linux fixes: SO_PEERCRED peer check, shared-/tmp socket refusal. |
| Linux x86_64 | unverified | unverified | no run |
| macOS x86_64 | unverified | unverified | no run |
| Windows | unsupported (Unix sockets and PTY backend are not qualified; CORE-002 deferred) | unverified | no run |

## Automated coverage

Pull requests and pushes to `main` run workspace unit tests on macOS Arm64. Scheduled and manual
workflow runs cover the full suite on Linux and macOS, each on x86-64 and Arm64. Windows
x86-64 and Arm64 run the transport-independent protocol tests only. Native Windows Core and
Terminal depend on porting the Unix socket and PTY paths. See the workflow results for the
latest evidence. [GitHub Actions](https://github.com/seyal-org/seyal/actions)

## Capabilities by OS (`core.info.platform.capabilities`)
| Capability | macOS | Linux | Other |
|---|---|---|---|
| PTY sessions | enabled | enabled | disabled |
| Owner-only local socket | enabled | enabled | disabled |
| Peer credential check | `getpeereid` | `SO_PEERCRED` | disabled (daemon refuses to serve) |
| Execution isolation | `sandbox-exec` (writes + network); containers via docker when reachable | `unshare` (network only; needs user namespaces); containers via docker when reachable | disabled |
| Secret store | macOS keychain (`security`; a keychain file may be named) | `secret-tool` (not run) | disabled |
| Remote network transport | disabled (none exists) | disabled | disabled |
`isolation.capabilities` probes whether the mechanism actually works on this host.

## Platform-specific operations (F07 audit)
Every OS-specific branch matches on `platform::Os` (`Macos`, `Linux`, `Other`), so a platform with no implementation is an explicit arm. "Other" means any build target that is not macOS or Linux; the crate also uses `std::os::unix` throughout, so non-Unix targets do not build and `platform::report()` says so. Tests: the `platform_tests` modules of `security/secure.rs` and `remote/modes.rs`, `platform::tests` (each asserts the macOS arm, the Linux arm as data and the typed result for `Other`; the current-OS expectation is `cfg`-gated). The Linux arms are **unverified in this run**: no Linux target is installed, so they were neither compiled with `cargo check --target` nor executed here (the earlier aarch64 Linux container run in the table above predates this change).

| Operation (action) | macOS | Linux | Other |
|---|---|---|---|
| Keychain secret source (`secret.set` kind `keychain`, read by `secret.job`) | `security find-generic-password` | `secret-tool lookup` | typed `unsupported` (`keychain_argv`) |
| `isolation.run` | `sandbox-exec` (writes + network) | `unshare -r [-n]` (network only; a write restriction is typed `unsupported`) | typed `unsupported` (`isolation_prefix`) |
| `isolation.capabilities`, `core.info` sandbox | probed | probed | `supported:false` with a reason (`probe`); class `unverified` |
| `resource.host` memory | `sysctl` + `vm_stat` | `/proc/meminfo` | `supported:false` with a reason (`memory`) |
| `remote.open_url`, `remote.fetch_open` (default-application opener) | `open` | `xdg-open` | typed `unsupported` (`opener`) |
| Peer credential check (`server`, `peer.rs`) | `getpeereid` | `SO_PEERCRED` | no check: the peer is unknown and `peer_allowed` refuses every connection (fail closed), as `platform::report` says (test `peer::tests`) |
| Shell working directory of a session (`process_cwd`) | `proc_pidinfo` | `/proc/<pid>/cwd` | unknown (`None`): a lookup, not an action; the layout keeps the last reported directory |
| System appearance probe (`system_theme`) | `defaults read` | `gsettings` (dark when it is missing) | same as Linux: a setting probe with a documented default, not an action |
| Job process-tree stop (`jobs`) | `ps` (`sess=`, `ps -E` for the marker) | `/proc/<pid>/environ` | the `ps` path: portable to Unix systems with `ps` |
| Live descriptor handoff (`persistence/live.rs`) | Unix `SCM_RIGHTS` | same | not built (the crate is Unix-only) |

On BSD (the only "Other" target that builds), `remote.open_url` and `remote.fetch_open` used to call `xdg-open` and the keychain source used to call `secret-tool`; they now return typed `unsupported`, and the peer check now refuses instead of calling `getpeereid`. `secret.set` rejects a keychain service or account that starts with `-` (`secret-tool` would read it as an option).

### Probes and UI defaults (not actions; behaviour per platform)
| Site | macOS | Linux | Other |
|---|---|---|---|
| Terminal UI link opening (`crates/seyal-term/src/app/overlays.rs` `open_link`: http(s) and file URLs the user clicked) | `open` | `xdg-open` | `xdg-open` on any Unix, `rundll32` on Windows; spawned and not waited on, best effort. Differs on purpose from the core opener, which is an action with a typed `unsupported` result |
| Desktop notifications (`crates/seyal-term/src/notify.rs`) | `notify_rust`, `osascript` fallback | `notify_rust` | `notify_rust` only |
| Reduce-motion / increase-contrast (`crates/seyal-term/src/app/settings.rs`) | `defaults read` | `gsettings` | `false` |
| Default `LANG` for a PTY with none set (`pty.rs`) | `en_US.UTF-8` | `C.UTF-8` | `C.UTF-8` |
| Agent working directory (`agents/attrib.rs`) | `lsof` | `lsof` | `lsof`; none when it is missing |
| Window drag position (`crates/seyal-term/src/dragpos.rs`) | native | none | none |
| Default socket path (`crates/seyal-client/src/socket.rs`) | per-user macOS directory | `/run/user/<uid>` | same candidates as Linux |
| `seyald --print-unit systemd\|launchd` | the caller chooses the unit kind explicitly; it prints a unit and installs nothing (not OS-gated) | | |

## Not covered
Live ssh beyond a loopback sshd (`crates/seyal-core/tests/live_ssh.rs` runs a real one in docker; remote hosts and any network transport are not run), authenticated agent CLIs, x86_64, Windows, native Linux hardware, GPU other than Apple Metal, screen-reader runs. Terminal programs: [compat](compat.md).
