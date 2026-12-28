# Seyal

**A fast, native, GPU-accelerated terminal with persistent sessions, flexible workspaces, and built-in automation.**

Seyal is an open-source terminal for everyday command-line work. Organize shells in tabs and panes, keep sessions running independently of the window when you choose, and use a programmable headless runtime when your workflow calls for automation. AI-agent integrations are optional capabilities—not a requirement to use the terminal.

Built in Rust, Seyal combines a native GPU-rendered interface with a separate service that owns execution. A public beta is available for macOS Apple Silicon; consult [platform status](docs/platforms.md) and [release information](docs/homebrew.md) for verified availability and installation instructions.

**Get started:** [Installation and releases](docs/homebrew.md) · [Terminal usage](docs/term-product-README.md) · [Keyboard shortcuts](docs/term-keys.md) · [Configuration](docs/config.md) · [Current status](docs/status.md)

**Explore:** [Architecture](docs/architecture.md) · [Performance evidence](docs/performance.md) · [Security and limitations](docs/security.md) · [Contributing](CONTRIBUTING.md)

## See Seyal

![Seyal workspace with two terminal panes and a sidebar, showing scripted demo shell output](docs/screens/03-split-right.png)

*Split terminal workspace. Offscreen capture from Seyal's native renderer with scripted demo content.*

![Seyal workspace showing the Changes panel and a synthetic code diff](docs/screens/panels/changes-diff.png)

*Changes panel beside a terminal pane. Offscreen capture from a synthetic repository.*

These captures illustrate the development build; see [release status](docs/status.md) for what has been verified in a published build.

## What Seyal offers

- **Native terminal workspace:** GPU-rendered terminal interface with tabs and panes.
- **Persistent sessions:** Shell execution is owned by a service rather than the window. Choose to keep shells running when closing the window. Stopping the service ends them; when Seyal restarts, the saved layout returns with fresh shells.
- **Automation when needed:** A headless runtime, command-line control, and MCP integration for supported workflows.
- **Open architecture:** Rust components with documented boundaries, security limitations, and test coverage.

For an accurate picture of what is released, tested, or still in development, see [project status](docs/status.md). Features planned for future releases should not be interpreted as available today.

## Try the beta

The current public beta is for **Apple Silicon macOS**. Install it with Homebrew:

```sh
brew install --cask seyal-org/tap/seyal@beta
```

You can also download the app ZIP and checksum from [GitHub Releases](https://github.com/seyal-org/seyal/releases). Earlier betas were ad-hoc signed and not notarized. Check the [release notes](https://github.com/seyal-org/seyal/releases) and [installation instructions](docs/homebrew.md) for each download. There is no stable release yet.

Seyal is licensed under the [Apache License, Version 2.0](LICENSE). Report vulnerabilities through [the security policy](SECURITY.md).
