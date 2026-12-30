# Seyal

**A fast, native, GPU-accelerated terminal with persistent sessions, flexible workspaces, and built-in automation.**

Seyal is an open-source terminal for everyday command-line work. Organize shells in tabs and panes, keep sessions running independently of the window when you choose, and use a programmable headless runtime when your workflow calls for automation. AI-agent integrations are optional capabilities—not a requirement to use the terminal.

Built in Rust, Seyal combines a native GPU-rendered interface with a separate service that owns execution. It runs on Apple Silicon Macs, in a stable and a beta channel. See [platform status](docs/platforms.md) and [release channels](docs/homebrew.md).

**Website and guides:** [seyal.sh](https://seyal.sh)

**Get started:** [Installation and releases](docs/homebrew.md) · [Terminal usage](docs/term-product-README.md) · [Keyboard shortcuts](docs/term-keys.md) · [Configuration](docs/config.md) · [Current status](docs/status.md)

**Explore:** [Architecture](docs/architecture.md) · [Performance evidence](docs/performance.md) · [Security and limitations](docs/security.md) · [Contributing](CONTRIBUTING.md)

## See Seyal

![Seyal workspace with two terminal panes and a sidebar, showing scripted demo shell output](docs/screens/03-split-right.png)

*Split terminal workspace. Offscreen capture from Seyal's native renderer with scripted demo content.*

![Seyal workspace showing the Changes panel and a synthetic code diff](docs/screens/panels/changes-diff.png)

*Changes panel beside a terminal pane. Offscreen capture from a synthetic repository.*

See [release status](docs/status.md) for what has been verified in a published build.

## What Seyal offers

- **Native terminal workspace:** GPU-rendered terminal interface with tabs and panes.
- **Persistent sessions:** Shell execution is owned by a service rather than the window. Choose to keep shells running when closing the window. Stopping the service ends them; when Seyal restarts, the saved layout returns with fresh shells.
- **Agents that work together:** Start the agent tools you already use, see which one needs you, and let one hand a task to another in its own Git worktree. Experimental: see [what has been tried live](website/src/content/docs/agents/coordination.md#what-has-been-checked).
- **SSH and Kubernetes beside local shells:** Quick Connect, saved hosts, forwards, keys and contexts in one view. Experimental.
- **Automation when needed:** A headless runtime, command-line control, and MCP integration for supported workflows.
- **Open architecture:** Rust components with documented boundaries, security limitations, and test coverage.

For an accurate picture of what is released, tested, or still in development, see [project status](docs/status.md). Features planned for future releases should not be interpreted as available today.

## Install

Seyal needs an Apple Silicon Mac. Current releases are signed with an Apple Developer ID and notarized by Apple.

```sh
brew install --cask seyal-org/tap/seyal        # stable
brew install --cask seyal-org/tap/seyal@beta   # beta, installs beside stable as Seyal Beta
```

If Homebrew cannot find the stable cask, no stable release has been published yet; use the beta. You can also download the app ZIP and checksum from [GitHub Releases](https://github.com/seyal-org/seyal/releases). See the [installation guide](website/src/content/docs/start/install.md) and [how to verify a release](docs/homebrew.md#verify-public-release-evidence).

## Feedback

[Report a problem or suggest an improvement](https://github.com/seyal-org/seyal/issues/new/choose), or [ask a question](https://github.com/seyal-org/seyal/discussions).

Seyal is licensed under the [Apache License, Version 2.0](LICENSE). Report vulnerabilities through [the security policy](SECURITY.md).
