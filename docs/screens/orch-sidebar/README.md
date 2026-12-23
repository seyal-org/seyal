# Agents & processes sidebar: before and after

Synthetic fixtures only (names like `agent-03`, `claude-7214`; stand-in panes run `sh`/`sleep`). Scene runner, private `HOME`, no live agent, no user config.
Windows are 1280×1100 at scale 2 (the narrow one 640×900). **Before** is the same scenes on `origin/feat/agent-orchestration` (the PR base, built from its source); **after** is this branch, with agent rows in the owner's three-line layout (name and state word; workspace, kind, branch; folder). The `before-*` files were captured before that layout existed and are unchanged: they show the base. All `after-*` images were rendered from code commit `1ac187817` (only images and this README change after it). Which images changed since the earlier set: `after-states-sidebar.png` and `after-states-sidebar-hover.png` (the first tab now reads its agent row's word, Needs you, where it read Failed). The other twelve are byte-identical to the previous capture: the rail and title-bar placements draw no tab word, and the tabs in `big`, `small`, `scroll-big` and `narrow` already read the same word as their rows. If the base moves, the `before-*` files still show the base they were captured from.

| Fixture | Contents |
|---|---|
| `small` | 6 agents (claude, codex, gemini, copilot, an unknown kind), two lineage links, one agent whose pane ran three `/bin/sh -c` tool shells and a `sleep` |
| `states` | 11 agents in 3 workspaces (one in a git repo on branch `feature/sidebar-rows`, folder 8 levels deep): a 4-deep lineage chain, and all eight words: Needs you, Needs input, Working, Background, Done, Failed, Idle, Unknown; sidebar at its minimum width (210 pt) |
| `big` | 60 agents of 8 kinds, 12 lineage links, one process each (120 rows) |

Files: `after-states-{sidebar,titlebar}.png` (every word, minimum width) and `after-states-{sidebar,titlebar}-hover.png` (pointer over a row; the word stays). `{before,after}-{small,big}-{sidebar,rail,titlebar}.png` (the three tab placements). After only: `after-scroll-big-*.png` (wheel over the tab list in each placement) and `after-narrow-small-sidebar.png` (the `small` sidebar scene in a 640×900 window). Regenerate with `BIN=<seyal-term> OUT=<dir> fixtures/capture.sh before|after` (`before` needs a binary built from the base).

Not captured: before for the scroll and narrow scenes; reduced motion (a still frame of this sidebar is identical with it on, since the sidebar draws no animation of its own); an agent-started job row (Core refuses `job.start` from a pane program, and the scene runner has no grant that may start one; covered by unit and Core tests); light theme; high contrast; a live agent; hardware-GPU qualification beyond the snapshot adapter (Apple M5 Pro). Per-agent process captions and sub-agent tree rows are not implemented. No reference images were refreshed.


Placements: sidebar tab rows show the word on every tab (two lines, no workspace); an agent's tab shows the word of its agent row (its most urgent agent), and a live agent pane that the activity list does not hold reads Unknown. Rail items and title-bar tabs are compact by design and show the state as a dot on the tile; their accessible name carries the word. Whether that meets "a tag on every agent's tab" is an open owner question. `after-big-sidebar.png` and `after-narrow-small-sidebar.png` show Unknown tab rows; the tests `an_agents_tab_reads_the_same_word_as_its_agent_row` and `a_live_agent_pane_missing_from_the_activity_list_reads_unknown` cover every word.

Cause of the earlier missing words: `activity.state` built each agent row by hand and left out the `wait` that `agent.list` carries, so the sidebar could not tell Needs you (approval) from Needs input, or Background from Idle. This was also so on the base branch. Fixed in Core (`an_agents_reported_wait_is_in_the_activity_read` failed first). Done needs an unread finished turn; the fixture marks one with `agent.mark_unread` right before the capture, because the mark did not survive until the snapshot without it. Why (an observed working sample clears it in `note_state`) is not proven for a real agent and is an open question.

## Open questions
- Rail dots, title-bar dots, workspace headers and the waiting count rank by `Status::priority` (Failed above Approval), while the sidebar tab word ranks needs-you first, so one tab can read Needs you in the sidebar and show a Failed dot in the rail. Which order should win?
- Toasts keep their own wording (`Agent needs input … Approve?`) while the row says Needs you.
- Rail and title-bar tabs are dot-only by design; the word is in their accessible names.
- Ties between Background, Idle and Unknown agents in one tab go to the first listed.
