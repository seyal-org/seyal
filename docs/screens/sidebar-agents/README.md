# Agents & processes sidebar: before and after

The original before/after scenes use synthetic fixtures (names like `agent-03`, `claude-7214` and stand-in shell panes). The scene runner uses a private home and starts no provider CLI. Windows are 1280×1100 at scale 2 (the narrow one 640×900).

**Before** is `origin/main` at `5796b40b2` (debug build). **After** is the branch `feat/sidebar-port` (debug build; the commit that adds these images follows the code commit `1fb036d28`). Regenerate with `BIN=<seyal-term> OUT=<dir> fixtures/capture.sh before|after`; `before` needs a binary built from the base, and `SCENES="name:WxH ..."` limits the scenes.

| Fixture | Contents |
|---|---|
| `small` | 6 agents (claude, codex, gemini, copilot, an unknown kind), two lineage links, one agent whose pane ran three `/bin/sh -c` tool shells and a `sleep` |
| `states` | 11 agents in 3 workspaces (one in a git repo on branch `feature/sidebar-rows`, folder 8 levels deep): a 4-deep lineage chain, and all eight words: Needs you, Needs input, Working, Background, Done, Failed, Idle, Unknown; sidebar at its minimum width |
| `big` | 60 agents of 8 kinds, 12 lineage links, one process each |

Files: `{before,after}-{small,big}-{sidebar,rail,titlebar}.png`, `{before,after}-states-{sidebar,titlebar}.png`, `{before,after}-narrow-small-sidebar.png`. After only: `after-states-{sidebar,titlebar}-hover.png` (pointer over a row; the word stays) and `after-scroll-big-*.png` (wheel over the tab list).

## Recorded agent states

`fixtures/generate-scenes.py` reads the bundled profiles and their `cases.toml` files. It writes the per-kind scenes and a `kind-marks` scene with one recorded input row per bundled kind. Bob appears in `kind-marks`, where its pre-login input screen supplies the mark. The generator prints omitted states and their reasons. Use Python 3.11 or newer.

```sh
python3 docs/screens/sidebar-agents/fixtures/generate-scenes.py
BIN="$PWD/target/release/seyal-term" OUT=/tmp/seyal-sidebar SCENES=kinds \
  docs/screens/sidebar-agents/fixtures/capture.sh after
```

Each row name gives the expected state. Expanded agent rows show the agent identity. Hover over an agent row to see the state that Core observed or received from a recorded hook. Idle rows replay styled captures of empty composers and wait for them to settle. Done rows show work first, send the recorded end event with another tab active, then replay the empty composer. For a transcript-backed event, the embedded runner reports the outcome in the paired transcript. Capture logs are saved alongside the PNGs.

Not captured: an agent-started job row (Core refuses `job.start` from a pane program; covered by unit and Core tests), light theme, high contrast, a live agent, hardware-GPU qualification, reduced motion. Rail and title-bar tabs are compact by design: the state shows as a dot on the tile and the word is in the accessible name, in full wording ("Approval", and a background wait with its count). No reference images were refreshed.

## Focused-agent mark

`focus-mark-{before,after}-{sidebar,rail}.png` are the `small` fixture (1280×1100, scale 2). The agent `other` runs in the focused pane, so after the change its row (and its tile on the rail) sits in the raised card. Before is the commit before `cc50291e` (no mark), after is this branch's candidate; both debug builds, rendered with `fixtures/capture.sh` (`SCENES="small-sidebar:1280x1100 small-rail:1280x1100"`). The fixture is synthetic. Not captured: light theme, title-bar tab layout, hardware-GPU qualification.
