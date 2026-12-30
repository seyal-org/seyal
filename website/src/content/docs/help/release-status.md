---
title: Release status
description: What Seyal 0.0.1-beta.6 supports, what is experimental, what is not built, and the evidence behind each claim.
---

This page covers release **0.0.1-beta.6** (tag `v0.0.1-beta.6`, commit `d6d7ae573`, macOS on Apple Silicon), published on December 30, 2026. The first stable release is cut from the same features; the [releases page](https://github.com/seyal-org/seyal/releases) shows what is published. A feature that exists is not the same as a feature that has been verified, so the tables separate them.

Current releases are signed with an Apple Developer ID and notarized by Apple. Each is published with a checksum, a dependency inventory (SBOM), third-party notices, a verification receipt and signed build provenance. See [how to verify a release](https://github.com/seyal-org/seyal/blob/main/docs/homebrew.md#verify-public-release-evidence).

## Supported

| Capability | What we verified, and the evidence |
| --- | --- |
| Signed and notarized download | The release workflow extracted the final ZIP again and checked its signature, its stapled notarization ticket and the macOS Gatekeeper assessment. The results are in [`RELEASE-VERIFICATION.json`](https://github.com/seyal-org/seyal/releases/tag/v0.0.1-beta.6). |
| Automated tests on this commit | The Linux and Apple Silicon macOS test workflows passed on the released commit. See [GitHub Actions](https://github.com/seyal-org/seyal/actions). |
| Shells that survive the window | Tests, and a recorded check with a real window: ending the window left its shells running, and reopening it showed the same panes. After the service was stopped, the layout returned with fresh shells. See the [quick start](/start/quick-start/) and [service reference](https://github.com/seyal-org/seyal/blob/v0.0.1-beta.6/docs/service.md). |
| Workspaces, tabs, splits, Changes panel, settings | Tests of the actions, keys and panels, and rendered scenes. A person has not typed every shortcut on this release. See the [keys](https://github.com/seyal-org/seyal/blob/v0.0.1-beta.6/docs/term-keys.md) and [panels](https://github.com/seyal-org/seyal/blob/v0.0.1-beta.6/docs/panels.md) references. |
| CLI, socket API and MCP | Integration tests against the real service, command-line client and MCP adapter. See the [CLI](/reference/cli/) and [MCP](/reference/mcp/) references. |
| Terminal compatibility | Byte-exact input and replies, hostile streams, and real programs. See [compatibility](https://github.com/seyal-org/seyal/blob/v0.0.1-beta.6/docs/compat.md) and the [macOS results](https://github.com/seyal-org/seyal/blob/v0.0.1-beta.6/docs/compat-results-macos.md). |
| GPU renderer | Apple M5 Pro on Metal. No other adapter has been measured. See the [baseline](https://github.com/seyal-org/seyal/blob/v0.0.1-beta.6/docs/baseline-perf.md). |
| Local security boundary | Owner-only local socket, scoped tokens that expire and can be revoked, and approvals bound to one exact call. See [security](https://github.com/seyal-org/seyal/blob/v0.0.1-beta.6/docs/security.md) and [MCP permissions](https://github.com/seyal-org/seyal/blob/v0.0.1-beta.6/docs/mcp-permissions.md). |

## Experimental

Present in the release, with limited verification. Check the result yourself before you depend on them.

| Capability | Limit |
| --- | --- |
| Coding-agent integrations | Live runs with Claude Code, Codex and OpenCode on one Mac, on builds from December 28, before this release was cut. They covered prompts, delegation to two workers, follow-ups and refused permissions. Other agents, including IBM Bob Shell, have not been run live. A status can be wrong: check the pane. See the [recorded runs](https://github.com/seyal-org/seyal/blob/v0.0.1-beta.6/docs/design/agent-recording.md). |
| Agent orchestration | Tasks, isolated workers, dependencies, verification and run history are tested with stand-in agents and in the live runs above. In a series of ten scheduled live runs, nine passed at the first attempt and one passed when repeated. Interrupting a worker is not always confirmed. |
| Structured agents (ACP) | Checked with a Codex adapter and OpenCode. The built-in profiles declare an ACP command only for IBM Bob Shell, which has not been run live. Other agents need an ACP command in a profile of your own. |
| SSH hosts | Saved hosts, forwards, keys, file copy and recovery are tested with a local SSH server or a stand-in `ssh`. Real remote machines have not been qualified. Quick Connect and the Connections view have been rendered on Linux only. |
| Kubernetes | Contexts, pods, logs and port forwards are tested with a stand-in `kubectl`. No real cluster has been qualified. |
| Agent browser | Verified headless on Linux. Headed mode and macOS have not been verified. |
| Plugins and marketplace | Automated tests only. Not exercised by hand on this release. |
| Accessibility | An accessibility tree exists and has unit tests. No screen reader, zoom, or contrast run has happened. |
| Performance | One recorded baseline on one machine. No comparison with other terminals exists. |

## Not in this release

| Item | Status |
| --- | --- |
| Intel Mac, Linux desktop, Windows | No supported desktop build. Linux core and compatibility tests ran in a container only. |
| Remote network transport | None. The service listens on a local socket only. |
| In-app installer | None. Seyal can check for a newer release, and you install it with Homebrew or a new archive. |
| Cloud accounts, or one command on many hosts | Not built. |

## Planned

Designed but not built: shareable agent teams and workflows. The repository’s [status page](https://github.com/seyal-org/seyal/blob/main/docs/status.md) tracks open work.
