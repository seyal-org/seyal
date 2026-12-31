# Agent recordings for replay tests

`tests/agent_replay.rs` replays every `*.jsonl` file in `claude/` and `codex/` (one folder per agent
kind) against the current runtime with a stand-in process. Each file is one recording in
format 1 (JSON Lines: a header, numbered events, a footer), written by `scripts/agent-recorder.py`.

## What is here today

Only **synthetic** recordings, named `synthetic-<scenario>.jsonl`. A person wrote them by hand from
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
