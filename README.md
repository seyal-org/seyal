# Seyal

**A fast, native, GPU-accelerated terminal with persistent sessions, flexible workspaces, and built-in automation.**

Seyal is an open-source terminal for everyday command-line work. Organize shells in tabs and panes, keep sessions running independently of the window, and use a programmable headless runtime when your workflow calls for automation. AI-agent integrations are optional capabilities—not a requirement to use the terminal.

Built in Rust, Seyal combines a native GPU-rendered interface with a separate service that owns execution. An early Apple Silicon macOS beta is available; a stable release is still being prepared. Consult [platform status](docs/platforms.md) and [release information](docs/homebrew.md) for verified availability and installation instructions.

**Get started:** [Installation and releases](docs/homebrew.md) · [Terminal usage](docs/term-product-README.md) · [Keyboard shortcuts](docs/term-keys.md) · [Configuration](docs/config.md) · [Current status](docs/status.md)

**Try the Apple Silicon beta:** [Download beta.2](https://github.com/seyal-org/seyal/releases/tag/v0.0.1-beta.2). It is not notarized, so macOS may block its first launch. Read the [installation and verification notes](website/src/content/docs/start/install.md) first. If you trust the download and accept the risk, try opening Seyal once, then use **System Settings > Privacy & Security > Open Anyway** for Seyal ([Apple's guidance](https://support.apple.com/en-us/102445)).

**Explore:** [Architecture](docs/architecture.md) · [Performance evidence](docs/performance.md) · [Security and limitations](docs/security.md) · [Contributing](CONTRIBUTING.md)

## What Seyal offers

- **Native terminal workspace:** GPU-rendered terminal interface with tabs and panes.
- **Persistent sessions:** Shell execution is owned by a service rather than the window. Closing the window does not stop running shells; service restart has different recovery behavior, documented below.
- **Automation when needed:** A headless runtime, command-line control, and MCP integration for supported workflows.
- **Open architecture:** Rust components with documented boundaries, security limitations, and test coverage.

For an accurate picture of what is released, tested, or still in development, see [project status](docs/status.md). Features planned for future releases should not be interpreted as available today.

---

The [customer docs site](website/README.md) covers installation, daily use, agents, and troubleshooting.

Headless-first, agent-native execution workspace with a native GPU terminal. Rust monorepo
(wgpu, winit, libghostty-vt; no GPUI). Project rules: `AGENTS.md`; decisions: `docs/adr/`; what is
verified and what is open: [`docs/status.md`](docs/status.md); structure and dependency rules:
[`docs/architecture.md`](docs/architecture.md). Upgrading: [`docs/upgrade.md`](docs/upgrade.md).

| Package | What | Binaries |
|---|---|---|
| `seyal-core` | Headless runtime: sessions, layout, agents, jobs, requests, plugins, worktrees, ssh. No GUI/GPU deps. | `seyald`, `seyalctl`, `seyal-mcp` |
| `seyal-term` | Native wgpu terminal and agent endpoint; a client of the service | `seyal-term` (`--service`, `--ctl`, `--mcp`) |
| `seyal-protocol`, `seyal-client` | Wire contract and typed client shared by both | libraries |
| `seyal-browser` | Agent browser engine (drives a Chromium-family browser over the DevTools pipe); used by `seyal-core` | library |

## Build, test, check

Needs Rust (pinned by `rust-toolchain.toml`), Python 3.11 or later and Zig 0.17.1 for libghostty-vt
(`make setup` installs it into `.tools/` when the one on PATH is not exact, and builds the terminal
engine; run it once before calling `cargo` directly). `make help` lists
every target.

    make run          # release build, then start seyal-term
    make check        # fmt, clippy -D warnings, file size, licences, script syntax, boundaries, supply-chain static checks (no tests)
    make test         # fast tier: unit + light integration tests (hermetic)
    make test-full    # every test binary (hermetic)
    make audit        # advisories, licences, sources, secrets, workflows, unsafe (needs cargo-deny, cargo-audit, gitleaks, actionlint)
    make soak         # sustained-load scenarios + 10-minute leak soak (make soak-smoke: ~60 s)
    make fuzz         # longer deterministic fuzz campaign (docs/fuzzing.md)
    make bundle       # macOS: target/Seyal-Dev.app ("Seyal Dev"), ad-hoc signed, not notarized
    make package      # dist/: per-product archives and Seyal-<ver>-<os>-<arch>.app.zip, each with .sha256

A build from source is a **development build** unless you ask otherwise (not in release
2026.12.16). It runs beside an installed Seyal and shares none of its shells or settings: the app is
"Seyal Dev" (`dev.seyal.term.dev`, amber icon), and it uses `seyal-dev` for its socket and config
directories, `~/.local/state/seyal-dev-next` for state and `seyal-dev` for the command-line link.
It does not register itself with agents. If you want that, run `make build`, start Seyal Dev, then
`SEYAL_MCP_ALLOW_BUILD_PATH=1 ./target/release/seyalctl setup` adds it as `seyal-dev`.
To start from your own settings, copy `~/.config/seyal/config.toml` to
`~/.config/seyal-dev/config.toml`. To build Seyal itself from source, add `CHANNEL=release`
(`make bundle CHANNEL=release`), or set `SEYAL_CHANNEL=release` when calling `cargo` directly.

Tests run with a private HOME, state directory and socket, so they never touch a running app or
`~/.local/state/seyal-next`. Which checks a change needs, and a Linux/Docker recipe:
[`docs/engineering.md`](docs/engineering.md). GitHub Actions runs workspace unit tests and shipped-code lints on macOS Arm64 for pull requests
and pushes to `main`, alongside repository hygiene and supply-chain checks. Nightly and manual runs test Linux and macOS on x86-64 and Arm64, test the wire
protocol on Windows, and upload checksum-verified Linux and macOS packages. Maintainers handle
release signing and publication. Benchmarks:
[`docs/performance.md`](docs/performance.md), [`docs/perf-harness.md`](docs/perf-harness.md).
Platforms actually run: [`docs/platforms.md`](docs/platforms.md).

One product alone: `cd crates/seyal-core && sh scripts/with-zig.sh cargo build --release --locked`.
`LOCKED=1 sh scripts/check-independence.sh` proves core builds without graphics dependencies.
`sh scripts/check-file-size.sh` fails a Rust file over 1,500 lines unless
`scripts/file-size-allowlist.txt` caps it higher with a reason.

## Homebrew

[Apple Silicon release and Homebrew tap instructions](docs/homebrew.md).

## Use Seyal Terminal

Unpack the `seyal-term` archive (or `Seyal.app`; see [`docs/term-product-README.md`](docs/term-product-README.md))
and run `./seyal-term`. One binary has two roles: a persistent service (`--service`) that owns the
shells and the per-user socket, and the window, which finds or starts that service and is only its
client. Closing or crashing the window leaves every shell running; if the service itself exits,
the saved layout returns with fresh shells. Named sessions: `--session NAME`, `session start NAME`,
`session list`; `--stop-all` stops every service. Details: [`docs/service.md`](docs/service.md);
keys: [`docs/term-keys.md`](docs/term-keys.md); configuration: [`docs/config.md`](docs/config.md), and for agents [`docs/configuration-for-agents.md`](docs/configuration-for-agents.md).

`seyal-term --ctl <action> [json]` is the bundled CLI and `seyal-term --mcp` an MCP stdio server;
`make install-cli` links `seyal` to the bundle's `seyal-term`. By default, MCP lists curated tools
filtered to the connected grant, plus `seyal_call`; calls through `seyal_call` are still checked
against policy:

    seyal --ctl actions.list                      # all actions, with scope and params
    seyal --ctl session.create '{"argv":[]}'      # empty argv = your login shell
    seyal --ctl session.send_text '{"session":"s1","text":"ls\n"}'
    seyal --ctl session.read '{"session":"s1"}'
    seyal --ctl settings.list                     # settings in effect; settings.set to change one
    seyal --ctl ui.screenshot '{"path":"/abs/out.png"}'   # needs a running window

## Use the separate headless product

    seyald &                                   # per-user daemon, owner-only socket (seyald --help)
    seyalctl actions.list                      # every capability, with scope and params
    seyalctl session.create '{"argv":["/bin/sh"]}'
    seyalctl session.send_text '{"session":"s1","text":"echo hi\n"}'
    seyalctl session.wait '{"session":"s1","contains":"hi"}'

MCP: point an MCP client at `seyal-mcp` (stdio); `seyalctl setup [claude|codex] [--dry-run]`
registers it with installed clients (`seyal-term` also does at start). Registration grants
nothing: fresh installs enable the scoped shared MCP profile; existing installations keep their
previous choice. It is shown in Settings > Agents as "Integrate with installed agents"; turn it
off there or with `seyalctl settings.set '{"key":"mcp.grant","value":false}'`, or provide an
explicit scoped token (`SEYAL_TOKEN`). Narrow it further with `SEYAL_SCOPES=read,input`.
See [`docs/mcp-permissions.md`](docs/mcp-permissions.md). (Not in release 2026.12.16)

## Data, security, limits

There is no telemetry or analytics. Explicit actions and configured automation can make outbound
requests: `agent.manifest_load`, SSH-based host and remote actions, Git push and remote verification,
`gh pr create`, programs run in terminals, jobs or agents, plugins, hooks and approved actions.
The agent browser makes network requests when it loads pages and their resources.
`isolation.run` uses a local Docker image, with networking only when requested. Build tools fetch
dependencies separately. See [SEC-006](docs/security.md) for the complete runtime list. State is
stored owner-only under `~/.local/state/seyal-next`; the
config file is `~/.config/seyal/config.toml`, pasted clipboard images go to `$TMPDIR/seyal-paste/`,
and registration runs `claude mcp add` / `codex mcp add`, which write those tools' own config.
Same-user processes are not isolated from each other: [`docs/security.md`](docs/security.md).
Size and rate limits: [`docs/limits.md`](docs/limits.md). Crash and disk-failure behaviour:
[`docs/recovery.md`](docs/recovery.md). Report vulnerabilities privately: [`SECURITY.md`](SECURITY.md).

## License

Seyal is licensed under the [Apache License, Version 2.0](LICENSE).
