# Agent recordings for replay tests

`tests/agent_replay.rs` replays every `*.jsonl` file in `claude/` and `codex/` (one folder per agent
kind) against the current runtime with a stand-in process. Each file is one recording in
format 1 (JSON Lines: a header, numbered events, a footer), written by `scripts/agent-recorder.py`.

`acp-initialize.jsonl` and `acp-no-account.jsonl` are raw ACP wire exchanges. The
turn replay test omits those files because they have no recorder envelope.

## Scenario replay envelopes

The current scenario envelopes are **synthetic** recordings, named `synthetic-<scenario>.jsonl`. A person wrote them by hand from
the hook-to-state mapping in `src/agents/manifest.rs`; no agent ran. They prove the replay driver and
the mapping agree, **not** how a real agent behaves. They are never live evidence, and the test
reports `live recordings replayed: 0` while only synthetic files exist. In particular the approval
files contain a raw Escape key followed by invented events: nothing is known from them about
whether Escape declines an approval in a real agent.

The scenarios are `short`, `pasted_multiline`, `long_running`, `queued`, `interrupted`, `approval`
and `self_continuing`. Every kind folder must hold all seven.

## Adding a real recording

1. Run the recorder on your own machine with your own signed-in agent (see its `--help`).
2. Make the masked copy and review it by eye. A real recording must have `"masked": true` in its
   header before it may be committed; the test fails otherwise.
3. Save it as `<kind>/<scenario>.jsonl` (no `synthetic-` prefix; the header has `"synthetic": false`).
4. Run the replay test. A real file is counted as a live recording replayed.

Synthetic files must have `"synthetic": true`, a label starting with `SYNTHETIC`, and a file name
starting with `synthetic-`. Never commit tokens, real paths or personal text.

## Hook commands

A `hook` event's `data.argv` is the command the installed hook ran: `seyalctl agent hook <kind>
<event>` (the daemon maps the payload) or `seyalctl agent report <state>` (an event the kind's
profile lists as a plain state, such as `UserPromptSubmit` -> `working`). The replay runs the
part after `seyalctl` and refuses anything else.

## `cases.toml`: the support matrix

`tests/agent_matrix.rs` replays every `<kind>/cases.toml` and generates `docs/agent-matrix.md` from them.

```toml
recorded_with = "example 1.2.3"

[[case]]                         # one file recorded from the real program
state = "approval"               # working approval input failed done background idle unknown
file = "1.2.3-approval.txt"      # screen text, or a hook payload when `event` is set
origin = "account"               # account | stub-model | no-account
# event = "Stop"                 # the hook event that delivered this JSON payload
# transcript = "outcomes/turn.jsonl" # masked transcript for an outcome-backed hook
# cursor = [18, 4]               # 1-based row, column: replay plain text in a live pane
# styled = true                  # alternatively replay recorded session.screen cells and cursor

[limits.background]              # a state with no supporting case
status = "none"                  # partial | blocked (could not be recorded) | none (no such signal)
reason = "The program reports no background tasks"

[actions.resume]                 # every orchestration action needs one
status = "tested"                # tested | recorded | stand-in | partial | blocked | none
evidence = "resume-screen.txt"   # exact fixture consumed by the named, non-ignored test
replay = "recorded_native_resume_reopens_history_in_a_new_pane"
origin = "stub-model"            # account | stub-model | no-account
```

Use `recorded` when no named replay test exercises the action from that fixture. Use `stand-in`
for actions exercised only by the named cross-kind shell test, and give a reason for partial or
unavailable actions. Native ACP permission-turn fixtures project masked actual wire messages.
The replay feeds those messages through Seyal's ACP driver without calling a provider or running
the captured tool command. Resume replays use a local stand-in to present the recorded history;
transcript replays pass the provider's recorded output to the bundled reader.

A recording comes from the real program. `stub-model` means the program was real and its model was a local
stand-in; hand-written screens or payloads are never a case. Mask names, paths, account details and tokens.


Approval recordings can set `answer = { approve = ["Enter"], deny = ["Escape"] }`.
Use empty lists for a selection with no safe keys. A `.cells.json` recording stores
`cols` and the compact `rows` cells returned by `session.screen`. The approval replay
paints those cells in a private PTY and checks both actions against `agent.get`.
A failed pane case with `cursor` sends one fixture turn before painting the screen.
For ANSI recordings with a hidden cursor, use `cursor = [0, 0]`.

Raw ACP exchanges and provider transcripts use the reserved `acp-` and `transcript-` prefixes when kept next to recorder envelopes.

A styled case uses the `session.screen` JSON fields `cols`, `rows`, `cursor` and `scroll`, preserving
the viewport geometry and all cell colors and flags. Keep `cursor: null` in the recording when the
program hides the hardware cursor. Omit the case-level `cursor` and `event` keys for styled replay.

## Live action evidence

A kind can add `live.toml` for actions run by the real CLI through Seyal. For each run, retain a
masked evidence file alongside the kind's other fixtures and record the exact CLI version and
Seyal revision. Record loopback model runs with `origin = "stub-model"`. The test and shell
stand-in fixtures above are separate from these reports.

Store raw live event and answer streams as `.json` arrays. The replay suite treats other
top-level `.jsonl` files as scenario recordings and expects a recording header.

```toml
[[record]]
action = "answer"
cli_version = "1.2.3"             # must contain a digit when supplied
origin = "stub-model"              # account | stub-model | no-account
seyal_commit = "abcdef123456"
outcome = "passed"                 # passed | partial | blocked | failed
evidence = "live/answer.json"      # nonempty file within this kind's fixture directory
# limitation = "One sentence explaining the limits of this evidence."
```

Only a passed run earns the L mark. A passed run needs a CLI version. When the version was not
recorded, omit it in a non-passed record and explain the gap in `limitation`. The matrix lists
all recorded outcomes with their provenance, evidence path, and any limitation.


`hook-process-chains.jsonl` records ordered executable basenames and the classifier’s
evidence from isolated real CLI launches. Each row starts at the hook caller, or at
the observed program when no hook fired. Process IDs, paths, arguments, session
identifiers, and payloads are omitted. The Core ancestry test replays the same
launcher, relaunch, and nested-process decisions on these rows.
