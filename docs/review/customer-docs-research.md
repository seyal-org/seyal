# Customer docs research

Reviewed 2026-12-15. The inventory follows English product documentation routes from the [cmux docs index](https://cmux.com/llms.txt) and [Herdr TUI sitemap](https://herdr.dev/sitemap-0.xml), including their same-site documentation cross-links, preview guides, and linked release notes. It covers 155 fetched cmux routes and 45 fetched Herdr TUI routes, including the Herdr agent guide. The cmux index’s “How cmux Stays Responsive” entry returned 404. The [Herdr app guide](https://herdr.dev/guide/), [bundled agent guide](https://github.com/herdrdev/herdr-app/blob/master/defaults/AGENTS.md), [Core guide](https://herdr.dev/core/), and [mobile guide](https://herdr.dev/mobile/) cover the newer app separately. Marketing pages, translated duplicates, and gallery entries are outside the docs inventory.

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
