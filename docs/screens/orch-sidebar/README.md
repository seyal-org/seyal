# Agents & processes sidebar: before and after

Synthetic fixtures only (names like `agent-03`, `claude-7214`; stand-in panes run `sh`/`sleep`). Scene runner, private `HOME`, no live agent, no user config.
Windows are 1280×1100 at scale 2 (the narrow one 640×900). **Before** is the same scenes on `origin/feat/agent-orchestration` (the PR base, built from its source); **after** is this branch, with agent rows in the owner's three-line layout (name and state word; workspace, kind, branch; folder). The `before-*` files were captured before that layout existed and are unchanged: they show the base. The candidate is the commit before the one that added these files (`git log -1 -- docs/screens/orch-sidebar`).

| Fixture | Contents |
|---|---|
| `small` | 6 agents (claude, codex, gemini, copilot, an unknown kind), two lineage links, one agent whose pane ran three `/bin/sh -c` tool shells and a `sleep` |
| `big` | 60 agents of 8 kinds, 12 lineage links, one process each (120 rows) |

Files: `{before,after}-{small,big}-{sidebar,rail,titlebar}.png` (the three tab placements). After only: `after-scroll-big-*.png` (wheel over the tab list in each placement) and `after-narrow-small-sidebar.png` (the `small` sidebar scene in a 640×900 window). Regenerate with `BIN=<seyal-term> OUT=<dir> fixtures/capture.sh before|after` (`before` needs a binary built from the base).

Not captured: before for the scroll and narrow scenes; reduced motion (a still frame of this sidebar is identical with it on, since the sidebar draws no animation of its own); an agent-started job row (Core refuses `job.start` from a pane program, and the scene runner has no grant that may start one; covered by unit and Core tests); light theme; high contrast; a live agent; hardware-GPU qualification beyond the snapshot adapter (Apple M5 Pro). Per-agent process captions and sub-agent tree rows are not implemented. No reference images were refreshed.
