# Customer docs research

Reviewed 2026-12-15. The inventory follows English product documentation routes from the [another product docs index](https://example.invalid/) and [another product TUI sitemap](https://example.invalid/), including their same-site documentation cross-links, preview guides, and linked release notes. It covers 155 fetched another product routes and 45 fetched another product TUI routes, including the another product agent guide. The another product index’s “How another product Stays Responsive” entry returned 404. The [another product app guide](https://example.invalid/), [bundled agent guide](https://example.invalid/), [Core guide](https://example.invalid/), and [mobile guide](https://example.invalid/) cover the newer app separately. Marketing pages, translated duplicates, and gallery entries are outside the docs inventory.

| Workflow | Seyal coverage |
| --- | --- |
| Get around, organize projects, and return to a running session | Quick Start, Concepts, Layouts and Panes, Session State and Restore. Keep window closure, a dead service, and provider resume distinct. |
| Run agents in parallel and know when to intervene | Agents, Notifications and Activity, Agent Automation, and Coordinate Agents. Distinguish observed from reported state and surface human requests. |
| Isolate changes and review the result | Worktrees, Diffs, and Checkpoints, plus Track and Verify Work. Document the runtime’s review actions without implying that every operation has a desktop panel. |
| Operate a server or script without a window | Headless Runtime, Background Jobs, CLI, Socket API, MCP, Connecting Machines, and Agent Browser. State the tested platform and grant boundaries. |
| Personalize or extend the environment | Configuration, Config Reference, Plugins, Marketplace, and Agent Reporting. Keep the available actions and approval requirements visible. |

## Product follow-ups

- [#127](https://github.com/seyal-org/seyal/issues/127) for drafting a multiline prompt against a running agent. AGT-007 already covers submission, and WORK-020 covers task drafts.
- [#128](https://github.com/seyal-org/seyal/issues/128) for a desktop resource view over the measurements in SEC-010.
- [#129](https://github.com/seyal-org/seyal/issues/129) for named bookmarks in terminal scrollback. CORE-026 already covers shell prompt navigation.

Existing items already cover multi-window and global summon (MUX-022–024), provider resume (STATE-005–008 and [#81](https://github.com/seyal-org/seyal/issues/81)), network and mobile clients (REMOTE-018/019/025/026 and [#4](https://github.com/seyal-org/seyal/issues/4)), CLI/TUI attach ([#38](https://github.com/seyal-org/seyal/issues/38)), and shared templates ([#64](https://github.com/seyal-org/seyal/issues/64)). Windows and a full desktop task board have backlog entries CORE-002 and WORK-020.

Seyal uses its built-in multiplexer. Native remote attachment and reconnect belong to [#38](https://github.com/seyal-org/seyal/issues/38).
