# Agent session recording

Dec 23, 2026

A recorder that runs your own signed-in coding agents through short scenarios and writes down, in order, what the agent's hooks, its screen and its process did. The recordings are the evidence the agent architecture ([agent-architecture.md](agent-architecture.md)) needs and that [agent-conformance.md](../agent-conformance.md) lists as blocked. The first live run (Dec 24, 2026, one Mac, `claude` 2.1.352 and `codex-cli` 0.179.0) recorded all seven scenarios for both agents. The recordings are local, unreviewed and not in the repository; see [What the first live run showed](#what-the-first-live-run-showed). A recording is evidence only for the agent version and settings it was made with.

## What you run on your Mac

Build once, through `crates/seyal-core/scripts/with-zig.sh`, which provides the pinned Zig and builds the terminal engine:

```sh
# 1. build the service and client
sh crates/seyal-core/scripts/with-zig.sh sh -c 'cargo build --release --locked -p seyal-core --bins'

# 2. read exactly what will run; nothing runs yet
python3 -I scripts/agent-recorder.py plan --agent claude --agent codex

# 3. run it (prints the plan again and asks you to type `yes`)
python3 -I scripts/agent-recorder.py run --agent claude --agent codex

# 4. make a masked copy and read REVIEW.md before sharing anything
python3 -I scripts/agent-recorder.py mask "$HOME/Library/Application Support/seyal-recordings/<run-id>"
```

Add `--install-hooks` to `run` to let the recorder add Seyal's report hooks to the agent's **real** settings file in your home directory (`hooks.install`, backed up first as `*.before-seyal`). `run` prints the dry-run diff of exactly what would be written in the plan, before you type `yes`. If the Seyal hooks are already there (your own install) they are used as they are and never changed or removed. Otherwise the recorder removes what it installed again at the end of the run, through the same isolated daemon that holds the ownership record, before that daemon's state is deleted, and checks with a dry run that nothing of ours remains. If it cannot (or it was killed hard), it prints a warning with the exact manual cleanup: delete the hook commands ending in `# seyal-hook` from that file. A failed install stops the run before any scenario starts. Without `--install-hooks` nothing is installed and no hook events are recorded; the footer says so. `plan` shows whether the hooks are present and the dry-run diff.

**Ctrl-C or SIGTERM stops the whole run**: the current recording ends as `aborted`, no further scenario or agent starts, hooks are removed, the daemon is stopped, temporary folders are removed, the summary is printed and the exit code is 130. A required wait that expires blocks the scenario before any further input. The summary lists missed optional observations separately in the notes. The exit code is 1 for incomplete runs and 3 for cleanup warnings.

The agents also write their usual history, session and trust state in your real home directory; the recorder neither isolates nor removes that. `<agent> --version` is run before you confirm, to print the version.

`--answer-first-run` lets the recorder answer an agent's known first-run dialogs itself, from the agent's `first_run_answers` data (a screen regex and the keys to press): trusting the throwaway repository, and reviewing the hooks the recorder installed. It answers at most six times per scenario, records each answer as an `input` event marked `by: recorder`, and does nothing for a dialog without a rule. The agent saves those trust decisions in its own state in your home directory (the recorder cannot undo that). Use it only where you accept that; without it, a first-run dialog pauses the scenario as below.

If an agent shows a first-run dialog (folder trust, theme, login method) the scenario **pauses** and prints the screen. Type the key names you would press (`Enter`, `1 Enter`); they go to the agent's pane as typed. Type `done` to resume or `abort`. The recorder answers nothing for you, except the approval scenario's own raw Escape and `deny`. Without a terminal the scenario is recorded as blocked.

## Privacy

- It uses **your own** installed, signed-in agents and your subscription. It makes real model calls that count against your usage limits. `plan` and `run` say so first.
- Recordings go to `~/Library/Application Support/seyal-recordings` (macOS) or `${XDG_DATA_HOME:-~/.local/share}/seyal-recordings`; a folder the run creates is mode 0700 (a pre-existing `--out` folder keeps its mode) and every per-run folder is 0700. The recorder refuses an output folder inside any git work tree.
- Nothing is uploaded and there is no telemetry. The recorder opens no network connection of its own (the agents do, as always).
- Environment values and tokens are never recorded: the hook shim records only argv and stdin, and fields named like a token or secret are replaced at record time.
- `mask` writes `recording.masked.jsonl` beside each recording and a `REVIEW.md` with counts per redaction category and the first lines of every changed screen. It masks home directory, user name, other users' `/Users/<name>` and `/home/<name>` paths, the git display name (`git config user.name`, read at mask time) and any `--mask-string`, the temp repository path, emails, API keys and tokens (`sk-`, `sk_live_`, `ghp_`, `github_pat_`, `glpat-`, `xox*-`, `AKIA`/`ASIA`, Bearer, JWT, long hex/base64), `name=value` / `name: value` for names containing password, passwd, secret, token, api_key, auth, a 20+ character secret split across a wrapped screen line, `SEYAL_*` secrets, host names, IPv4 addresses and UUIDs, with stable placeholders within a run, plus any `--mask-regex`. `REVIEW.md` lists the first lines of every changed screen and the first 5 lines of every hook payload and input text. Masking is pattern based and cannot catch everything: read the review file. The original is never changed. `mask --out` refuses a folder inside a git work tree.

## How it works

One `seyald` is started per run in a private short directory under the system temp folder (its state lives in the socket's directory; your Seyal config is not read; `seyald` is stopped and the directory removed afterwards, nothing else is killed). Agents run in a throwaway git repository that is created and removed.

Children never inherit the isolated socket, so hooks would reach your normal daemon. The recorder therefore starts `seyald` with `SEYAL_CLI` pointing at a small shim. The shim timestamps and appends the hook's argv and stdin as one line to a spool file, then runs the real `seyalctl` against the isolated socket with the same stdin and returns its exit code. A single writer merges the spool with screen snapshots (`session.wait` and `session.read`), process state (`session.foreground`, `agent.get`) and the daemon event stream, and assigns `seq`.

## Format (version 1)

JSON Lines, UTF-8. First line the header, last line the footer.

```json
{"type":"header","format":1,"synthetic":false,"label":"","masked":false,"agent":{"kind":"…","version":"…"},"scenario":"short","host":{"os":"…","arch":"…"},"seyal":{"commit":"…"},"started_wall":"…Z"}
{"type":"event","seq":1,"mono_ms":12,"wall":"…Z","source":"hook","name":"Stop","data":{"argv":["agent","hook","K","Stop"],"stdin":{}}}
{"type":"footer","events":1,"ended_wall":"…Z","result":"completed","notes":[]}
```

| source | name | data |
| --- | --- | --- |
| hook | event name | `shim_ms`, `shim_wall` (true shim time), `argv` exactly as the installed hook ran it after `$SEYAL_CLI` (`agent hook <kind> <event>` or `agent report <state>`), `stdin` parsed JSON or text. For `report` the name comes from the payload's `hook_event_name`, else the state word |
| screen | `snapshot` | `session`, `generation`, `text`, `cursor`; written only when the screen changes |
| process | `foreground`, `tree` | `running`, `name`, `pids` |
| input | `prompt`, `paste`, `keys`, `answer`, `queue_reply` | what was sent |
| daemon | event kind, or `<action>.result` | event data plus `daemon_seq` |
| marker | `step` | `step`, `scenario_step` |

`seq` starts at 1 and rises by one and is arrival order; `mono_ms` never decreases (it is clamped to the previous event). A hook event also carries `data.shim_ms` and `data.shim_wall`: the shim's true timestamp (milliseconds since the recording started, and wall time), which can be earlier than the previous event's `mono_ms` when the spool is read late. Footer `result` is `completed`, `aborted` or `blocked`. A missing binary is `blocked: not installed`; a login screen is `blocked: not signed in`. A prompt or queue submission that the service refuses ends the scenario as blocked. A blocked scenario is never a pass. `python3 -I scripts/agent-recorder.py validate FILE...` checks a file. A synthetic recording has `"synthetic": true` and a label starting `SYNTHETIC`.

## Adding an agent or a scenario

An agent is one file in `scripts/agent-recorder/agents/`: binary and version command, the `agent.start` arguments, regex lists for ready, idle, working, approval, login and first-run-dialog screens, escape and interrupt keys, settle seconds, timeouts, and a prompt per prompt id. A scenario is one file in `scripts/agent-recorder/scenarios/` made of generic steps: `start`, `wait_ready`, `marker`, `prompt`, `paste`, `keys`, `queue_reply`, `wait_state`, `wait_text`, `wait_quiet`, `answer`, `pause_for_person`, `probe`, `close`; a step may carry `when: {text|not_text: <field>}`. The recorder code contains no agent names; `python3 -I scripts/agent-recorder.py selftest` checks that and runs in `make check` and CI. The shipped screen patterns are first guesses and need correcting after the first live recording. `standin` is a shell script used only to test the recorder end to end.

Scenarios: short, pasted_multiline, long_running, queued, interrupted, approval, self_continuing. All prompts are harmless and run in the temporary repository; the approval prompt asks the agent to `touch approval-probe.txt`.

The approval scenario sends a **raw Escape** on the waiting request, records what the screen, hooks and `agent.blocked` show, and only if the request is still showing answers `deny` through Seyal. Whether Escape declines is a question the recording answers, not a claim. Nothing is ever approved.

## Replay

`crates/seyal-core/tests/agent_replay.rs` replays recordings from `crates/seyal-core/tests/fixtures/agents/<kind>/*.jsonl` by running the real `seyalctl` with each recorded hook's argv and stdin. Until real recordings exist the fixtures are synthetic, labelled so, and never count as live evidence. A masked real recording can be added to that folder after review.

To check an untracked, masked two-turn capture locally on Apple Silicon, set the path below. For a different host, use the corresponding Cargo target runner variable.

```sh
CARGO_TARGET_AARCH64_APPLE_DARWIN_RUNNER="$PWD/scripts/test-runner.sh" \
SEYAL_TEST_AGENT_RECORDING=/absolute/path/to/recording.masked.jsonl \
cargo test --locked -p seyal-core --test agent_replay -- \
  --ignored --exact replay_a_masked_provider_session --nocapture
```

The local check needs a completed capture with a successful prompt receipt, hooks and an exact finished-turn event for each of at least two distinct submissions. A stand-in PTY supplies work and readiness independently. The test replays only the validated hook verbs and payloads, never recorded screen content or prompt commands. It checks hook delivery and lifecycle correlation. Screen recognition and the actual reply still require live evidence.

## What the first live run showed

- **Core ignores `cwd` on a fresh service.** `agent.start {cwd}` started the agent in the home directory. The recorder now starts every agent through a wrapper that enters the throwaway repository and exits if it cannot.
- **Codex runs hooks from a shared server.** Hooks are run by the long-lived `codex app-server`, not by the pane's process. That server keeps the environment of whichever pane started it: it had `SEYAL_PANE`, `SEYAL_PANE_TOKEN` and `SEYAL_SESSION` of another pane and no `SEYAL_CLI`. Seyal's hook command starts with `[ -z "$SEYAL_CLI" ] || ...`, so it silently did nothing, and a report that did arrive would carry the wrong pane's credentials. To record Codex hooks the shared server must be restarted from the recorder's pane (`codex app-server daemon stop`, then let the recorded run start it) and stopped again afterwards. The recorder does not do this itself.
- **Hooks are skipped until trusted.** Codex runs a hook only after it is trusted, and asks on first use.
- **Claude hooks arrive** (`UserPromptSubmit`, `Stop`, `Notification`, `SessionEnd`). With Claude in auto mode and Codex at its defaults, neither asked for permission in the approval scenario, so the raw Escape step did not run and **whether Escape declines an approval is still unanswered**.
- **Hook payloads carry** a session ID; Codex's also carry a `turn_id`.

## Two-turn PTY check on 2026-12-28

On macOS, Claude Code 2.1.352 and Codex CLI 0.180.0 each received two prompts through Seyal at candidate `e0b7ebba`. The first asked for `pong`. The second asked the agent to append `-two` to its preceding answer. Both returned the expected text on screen under distinct submission generations. The isolated recorder captured two `UserPromptSubmit` and two `Stop` hooks per provider, and Core emitted two finished turns for each. The recorder validated both files.

The run used a temporary repository and service socket. Codex used `--no-daemon` with project-local hooks. Claude used a per-session settings file with the same two hook commands and its tools disabled. The test exercised PTY prompt delivery, screen output and hooks. It did not exercise lead delegation, a permission decision, or ACP.

## Scoped mixed-provider PTY delegation on 2026-12-28

At `e73436ac`, Claude Code connected to the scoped MCP adapter and submitted two tasks. The Codex task settled. The Claude task stayed queued because the terminal grid represented the spaces in its composer suggestion as blank cells. The draft check discarded those cells and misread the suggestion as unsent text.

At `d0f7f9f8`, a Claude Code 2.1.352 lead used the tool list, created a Codex CLI 0.180.0 worker and a Claude Code 2.1.352 worker, and submitted and awaited a distinct task for each through its pane grant. The workers started in separate linked fixture worktrees. Core recorded each task as delivered and done, and each expected reply appeared on the worker's visible PTY. The fixture allowed only scoped task calls and short waits. This covers launch, delivery and correlated settlement for that journey.

At `09834a0a`, Codex led the same scoped journey with Claude and Codex workers. It submitted and awaited both tasks. Both replies appeared on the workers’ PTYs and both tasks settled as done. The first Codex attempt discovered the tools and refused to invoke them under its approval policy. The successful retry explicitly configured approval for the two fixture tools on its private MCP server. The adapter continued to limit calls to the exact synthetic task inputs and the fixture’s own task IDs. Provider approval decisions, repository verification and ACP qualification remain open. [Codex configuration reference](https://developers.openai.com/codex/config-reference)

At `1033e531`, each lead received both workers’ exact, untrusted hook replies and selected the first result for a follow-up to the second worker. The follow-up used a new submission in the same session and run. Both leads produced the expected three-part answer. Workers were preselected. A separate lookup exposed that scoped leads could not use the full preset inventory.

At `146a4c15`, a Codex CLI 0.180.0 lead and then a Claude Code 2.1.352 lead each used `seyal_agent_guide` with `workers: true`, submitted two tasks to separate Codex and Claude worktrees, and awaited both exact hook replies. Each lead attached one selected result to a new turn on the other worker. A fixture filter allowed only the discovery call, the specified task objects and bounded waits for that lead’s own IDs. Core used each lead’s ordinary pane identity. The filter never supplied results.

In a separate run on that revision, the Claude lead delegated an edit to the Codex worker and a count to the Claude worker. After checking the follow-up it read the edited file and returned a fresh random second line absent from the prompts. The host checked both file lines, the single changed path, untouched files in the other two checkouts and all task, session, generation and run bindings. The read-only Codex lead declined this edit before sending a task. No permission was enlarged for that run.


A second, alternating series at `cb8f4dee` completed five Codex-led read journeys and five Claude-led edit journeys in eleven attempts. Nine of the ten scheduled attempts passed. In trial five, the worker supplied the correct count with an additional explanation. The host saw the expected edit and both settled replies, rejected the non-exact text and stopped before the follow-up. A fresh isolated attempt of that scenario passed with the same checks. This was a new fixture run. Seyal never resubmitted the failed task. The series demonstrates repeatability with a recorded failure, without a claim of ten consecutive passes.

## Guarded PTY controls on 2026-12-28

At `ca452583`, the permission fixture asked Codex CLI 0.180.0 and Claude Code 2.1.352 for a single file creation in separate, disposable checkouts. For each, Core observed a live request, rejected a stale fingerprint, refused another ordinary prompt, accepted one denial and refused a repeated answer. Both turns settled idle. The target file was absent afterward. These were live control probes. Their one-turn recordings validate structurally but lack the normal recorded submit receipt and cannot serve as two-turn replay fixtures.

In a separate, mixed-provider run, interruption of a working Codex task was confirmed. Its Claude sibling reported a weekly usage limit and remained blocked. Further Claude probes stopped there. In an initial Codex pair, the sibling had visible text without a correlated reply. In a Codex pair with hooks, the other worker returned its exact result, but the interrupted worker had no proven terminal transition within the confirmation window. Core reported the cancellation as unconfirmed. A screen saying “interrupted” alone cannot release a writer or prove cancellation. These attempts do not qualify a paired, confirmed PTY interruption across all profiles.

## Opt-in ACP checks

Use a local profile with a declared ACP command and an already signed-in, compatible adapter. Keep credentials out of the manifest. Each command uses real provider quota and a private service with a fresh synthetic repository. Review the command, its file permissions and its approval policy first. The recorder never grants a provider permission request.

```sh
python3 -I scripts/agent-recorder.py acp --agent "$KIND" --manifest "$PROFILE" --scenario tasks --yes
python3 -I scripts/agent-recorder.py acp --agent "$KIND" --manifest "$READ_ONLY_PROFILE" --scenario decline --yes
python3 -I scripts/agent-recorder.py acp --agent "$KIND" --manifest "$RESUME_PROFILE" --scenario resume --yes
```

Use `--seyal-bin DIR` to select a matched pair of binaries. The report identifies the recorder checkout and hashes the service and CLI separately. It contains check names and outcomes. Keep profile, provider and adapter versions alongside that report.

- `tasks` needs permission to write inside the isolated checkout, plus local verification support. It reuses request IDs, checks the candidate tree and contents in three checkouts, follows one worker’s result through a dependent worker, then tests follow-up and cancellation. When an adapter joins progress and answer text, the writer must return a unique final marker and pass the independent file check. The reviewer and follow-up must reply exactly.
- `decline` needs a profile that requests permission for a file write. It checks that an invalid choice and forced prompt fail, rejects once, and checks for a replay or unexpected file.
- `resume` needs a qualified adapter that advertises `session/resume`. Recovery does not fall back to `session/load`. It checks a synthetic marker after a daemon restart, refuses overlapping claims and checks turn counts for replay. It also checks that timeline metadata omits the marker.

The three scenarios passed with the Codex ACP adapter 2.18.0 against `e4893fea` and the pinned binaries from `af0c665a`. This evidence covers those configurations only. No subscription or installation is part of these checks.

## OpenCode ACP and mixed drivers

At `23572517`, a separate OpenCode 2.5.1 terminal running with `--standalone` accepted two guarded prompts on the same run and returned both expected markers. Four trials combined dark and light appearances, two themes and typing or paste. An empty input became ready. Typing the displayed hint and moving the cursor to the start still protected the draft. Wrapped input also stayed protected. These results cover the tested Build composer and terminal geometry. Recheck after a provider layout or theme change.

At `8865bbb7`, OpenCode 2.5.1 with `opencode acp` returned two exact replies on one session. The task scenario passed 22 checks including isolated edits, review, dependency ordering, verification, cancellation and replay protection. The 16 restart checks covered a stopped writer, a cold service restart and a follow-up that recovered the original marker. The default permission scenario produced no request. With the disposable project configured to ask for shell and edit operations, all nine denial checks passed. No file was written and no answer could be replayed.

A Codex CLI 0.180.0 lead used its pane grant to start a Codex terminal worker and an OpenCode ACP worker in separate linked worktrees. It awaited both replies, transferred one finding to the other worker and returned the expected combined result. The follow-up kept the worker’s run ID. The project selected an available model on an existing OpenAI connection. This verifies a third client, with two underlying providers across the trials.

Without that model selection, two earlier attempts left the structured task unresolved after a provider error. A separate read-only lead started the reader and declined the edit. Neither counts as a completed journey. Bob Shell was unavailable for a live run.

## Limits

- The shim sees only commands run through `$SEYAL_CLI`. Hooks that an agent skips, runs after its own deadline, or does not trust are invisible; whether each agent trusts the installed hook files, or honours a settings override, is unverified.
- Screen patterns and interrupt keys are first guesses that worked for the versions above; the answer to "does Escape decline an approval" is still unverified for both agents.
- A missed optional observation is recorded and the scenario continues. Check that the action under test actually occurred before using a completed recording as evidence.
- Real agents may ask for something the scenario did not expect (such as an approval in a long-running prompt); the recording shows it.
