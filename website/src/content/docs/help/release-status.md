---
title: Release status
description: What release 2026.12.16 supports, what is experimental, what is planned, and the evidence behind each claim.
---

This page covers release **2026.12.16** (tag `v2026.12.16`, commit `795f3d59`, macOS Apple Silicon). Evidence links point at the repository as tagged for that release. A feature that exists is not the same as a feature that has been verified, so the tables separate them.

The v2026.12.16 GitHub download has been withdrawn. The evidence below records that historical candidate; it does not qualify the [public beta](https://github.com/seyal-org/seyal/releases/tag/v0.0.1-beta.2) published later. The beta is ad-hoc signed and not notarized. Developer signing, notarization and provenance remain open in [issue #26](https://github.com/seyal-org/seyal/issues/26). There is no stable release.

:::note[Newer than this release]
The development branch is ahead of this release. Guides on this site mark behavior that is only on the development branch as **Not in release 2026.12.16**. It will become available in a later release.
:::

## Supported

Verified on Apple Silicon macOS by running the released app.

| Capability | What we verified, and the evidence |
| --- | --- |
| Shells that survive the window | A shell variable set before ending the window process was still set after reopening. After the service was stopped, the layout returned with fresh shells. See the [quick start](/start/quick-start/) and [recovery](https://github.com/seyal-org/seyal/blob/v2026.12.16/docs/recovery.md). |
| Workspaces, tabs, splits, Changes panel, settings | Created and split through the same actions the window uses, and the Changes panel showed a Git diff. Appearance, sidebar, and pane-header settings changed and validated. The key table is covered by unit tests. A person has not re-typed every shortcut on the released build. See the [keys](https://github.com/seyal-org/seyal/blob/v2026.12.16/docs/term-keys.md) and [panels](https://github.com/seyal-org/seyal/blob/v2026.12.16/docs/panels.md) references. |
| CLI | `actions.list`, `session.list`, `config path`, `config check`, `core.health`, `settings.list`, and `keys.list` all ran against the released app. See the [CLI reference](/reference/cli/). |
| Terminal compatibility | Byte-exact input and replies, hostile streams, and real programs. See [compatibility](https://github.com/seyal-org/seyal/blob/v2026.12.16/docs/compat.md) and the [macOS results](https://github.com/seyal-org/seyal/blob/v2026.12.16/docs/compat-results-macos.md). |
| GPU renderer | Apple M5 Pro on Metal. No other adapter has been run. See the [baseline](https://github.com/seyal-org/seyal/blob/v2026.12.16/docs/baseline-perf.md). |
| Local security boundary | Owner-only local socket, scoped tokens, and MCP off until you grant it. See [security](https://github.com/seyal-org/seyal/blob/v2026.12.16/docs/security.md) and [MCP permissions](https://github.com/seyal-org/seyal/blob/v2026.12.16/docs/mcp-permissions.md). Not run for this page: MCP calls against the released app. |

## Experimental

Present in the release, but with limited or no verification. Don’t depend on them yet.

| Capability | Limit |
| --- | --- |
| Installing a downloaded copy | The extracted archive's checksum matches the release's (integrity only, not provenance), and the app ran from a fresh user profile. **Not verified:** a Homebrew install, or the normal macOS launch check on a downloaded, quarantined copy, which is expected to block this build because it is not notarized ([#26](https://github.com/seyal-org/seyal/issues/26)). A first-time install may not open without steps this site does not document. See [Install](/start/install/) and the [release page](https://github.com/seyal-org/seyal/releases/tag/v2026.12.16). |
| Coding-agent integrations | Status comes from recognition or reports your agent sends. Live sessions with Claude Code and Codex have not been run; tests use stand-in agents. |
| SSH hosts | Saving a host, the refusal of an unknown host key, `host.check`, `host.connect`, `host.status` and `host.disconnect` were run against a loopback SSH server. Real remote machines, port forwards, file copy and `remote.exec` were not tested. |
| Agent browser | Verified headless on Linux. Headed mode and macOS have not been verified. |
| Plugins and marketplace | Not exercised on the released app for this review. |
| Accessibility | An accessibility tree exists and has unit tests. No screen reader, zoom, or contrast run has happened. |
| Performance | One recorded baseline on one machine. No comparison with other terminals exists. |

## Not in this release

| Item | Status |
| --- | --- |
| Intel Mac, Linux desktop, Windows | No supported desktop build. Linux core and compatibility tests ran in a container only. |
| Remote network transport | None. The service listens on a local socket only. |
| Developer signing, notarization, and build provenance | The app is ad-hoc signed and not notarized, and the release has no SBOM, signature, or build attestation. This blocks public distribution ([#26](https://github.com/seyal-org/seyal/issues/26)). A checksum shows that a download matches the published file, not who built it. |
| Kubernetes context or cluster awareness | None. No actions, settings or labels. Run `kubectl` in a pane; Seyal does not read or warn about the context. |
| In-app installer | None. Seyal can check for a newer release when you ask, but you install it with Homebrew or a new archive. |
| Choose what to keep running when closing or quitting | Implemented on the development branch. See [Session state](/terminal/session-state/). (**Not in release 2026.12.16**) |
| Pane signals (`ui.pane_signals`), the waiting-reason display (approval, input, background work), the pane timeline, and later interface polish | On the development branch. (**Not in release 2026.12.16**) |
| Image and text on the clipboard | Release 2026.12.16 defaults to inserting the image path. Development `auto` pastes nonempty text first. See the [settings reference](/configure/config-reference/). (**Not in release 2026.12.16** applies to the text preference.) |

## Planned

Designed but not built: an agent platform with orchestration and monitored runs. The repository’s [status page](https://github.com/seyal-org/seyal/blob/v2026.12.16/docs/status.md) tracks planned work.
