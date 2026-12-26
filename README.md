# Seyal

**A native terminal for the work you want to keep running.**

Seyal gives your shells a workspace of tabs and split panes. Run tests in one pane, watch a log in another, and return to both later when you choose to keep the session running. Use it as an everyday terminal, or connect its command-line and agent interfaces when you want to automate a workflow.

Seyal is open source and built in Rust. The desktop app uses a GPU renderer; the headless runtime can run independently of the window.

## What you can do

- **Keep work organized.** Put related shells in workspaces, tabs, and panes instead of losing track of separate windows.
- **Leave a session running.** Choose to keep shells running when you close the window, then reopen it to pick up where you left off. If the service itself stops, Seyal restores the layout with fresh shells; it does not restore the processes that were running.
- **Use the same workspace from a script or agent.** The CLI and MCP interface expose supported actions through Seyal's service. Agent integration is optional and subject to permissions you control.

For the behavior and limits verified in a release, see the [project status](docs/status.md) and [platform matrix](docs/platforms.md).

## Try the beta

The current public beta is for **Apple Silicon macOS**. Install it with Homebrew:

```sh
brew install --cask seyal-org/tap/seyal@beta
```

You can also download the app ZIP and checksum from [GitHub Releases](https://github.com/seyal-org/seyal/releases). The beta is ad-hoc signed and **not notarized**, so macOS may block its first launch. Read the release notes and [installation instructions](docs/homebrew.md) before installing. There is no stable release yet.

## Learn more

| If you want to… | Start here |
| --- | --- |
| Learn the terminal workflow | [Terminal guide](docs/term-product-README.md) and [keyboard shortcuts](docs/term-keys.md) |
| Change how Seyal behaves | [Configuration](docs/config.md) |
| Automate sessions or connect an agent | [CLI reference](website/src/content/docs/reference/cli.md) and [MCP permissions](docs/mcp-permissions.md) |
| Build or contribute | [Build checks and contributor workflow](docs/engineering.md) |
| Understand the design and limits | [Architecture](docs/architecture.md), [security](docs/security.md), and [recovery](docs/recovery.md) |

Seyal is licensed under the [Apache License, Version 2.0](LICENSE). Report vulnerabilities through [the security policy](SECURITY.md).
