# Agents & processes sidebar: before and after

Synthetic fixtures only (names like `agent-03`, `claude-7214`; stand-in panes run `sh`/`sleep`). Scene runner, private `HOME`, no live agent, no user config.
Window 1280×1100 at scale 2 (the narrow one 640×900). Candidate: code at `03f056875` (branch `feat/orch-sidebar`). **Before** is the same scenes on `70ca674eb` (main when the branch was cut).

| Fixture | Contents |
|---|---|
| `small` | 6 agents (claude, codex, gemini, copilot, an unknown kind), two lineage links, one agent whose pane ran three `zsh -c` tool shells and a `sleep` |
| `big` | 60 agents of 8 kinds, 12 lineage links, one process each (120 rows) |

Files: `{before,after}-{small,big}-{sidebar,rail,titlebar}.png` (the three tab placements). After only: `after-scroll-big-*.png` (wheel scroll over the tab list in each placement), `after-reduced-small-sidebar.png` (`term.reduced_motion`), `after-narrow-small-sidebar.png` (640 wide). Fixtures and the capture script are in `fixtures/` (`OUT` is the output path placeholder; `capture.sh` needs `S` set).

Not captured: before for the scroll, reduced-motion and narrow scenes; hardware-GPU qualification beyond the snapshot adapter (Apple M5 Pro); a live agent (the kind's tile in a pane header comes from Core's reported kind, so a stand-in shows it too); light theme; high contrast. Per-agent process captions and sub-agent tree rows are not implemented. No reference images were refreshed.
