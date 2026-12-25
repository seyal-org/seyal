# Agent profiles (AGT-052/053/054/066, ADR-0005, ADR-0006)

**Goal.** Supporting a new agent CLI is a data file plus recorded fixtures. No kind name in Rust.

## Status (slice A2-1, branch core/packs-profiles)
- Done: profile schema v1 parser with typed errors and unknown-key errors (`agents/profile.rs`); the nine built-in kinds as bundled TOML (`agents/profiles/*.toml`) that are now the only source of `Manifest::builtin()` (the Rust tables are deleted; `tests/agent_profiles.rs` compares the registry with a golden recorded from them); `agent.manifest_load` takes a TOML profile (path or inline text in the `json` field) next to JSON manifest v1; persistence of action-loaded profiles in `agent-profiles.json` and startup overrides from `<config>/agents/*.toml`; one identification service (`agents/identify.rs`) with interpreter/launcher unwrapping; made-up kind `zeta` end to end; growth guard for kind names in Rust.
- Parsed and stored, not acted on yet: `aliases`, `[drivers.acp]`, `[instructions]`, the ADR keys of `[integration]` (`config`, `shape`, `authority`, `min_version`, `[[integration.events]]`, `[integration.fields]`), `[capabilities]` other than `queue`.
- Engine 1 differences from the sketch below: `[[detect.rules]]` take the keys the screen engine has today (`contains`, `last_line`, `tail`, `confidence`, `approve_keys`, `deny_keys`, `wait`: `approval` (the default) or `input`, the kind a blocked screen match waits for); `region`, `any`, `not`, `line_regex` and `priority` are errors until the engine implements them. `launch.resume`, `mcp.register` and `mcp.remove` must have the forms the engine can express (`{session}` last; `{launch...}` last; `{name}` as exactly one argument of `mcp.remove`). `mcp.remove` is optional; a profile without it keeps a built-in kind's form. `{value}` is the preset placeholder. Added keys carry today's behaviour until the single `agent hook` slice: `order`, `launch.hide_presets`, `detect.drop_rules`, `detect.wrappers`, `detect.interpreters`, `detect.launchers`, `[integration.hooks]`, `[integration.legacy]`, `[transcript]`.
- Merge rules: a file or load for an existing kind replaces the sections it names and keeps the capability sections it omits (resume, MCP, hooks, legacy hooks, transcript); `generic` rules merge with the shared ones as before. Order: bundled, saved loads, then `<config>/agents/*.toml`.
- Not done: single `agent hook` entry point, mechanism installers rewrite, ACP driver, fixtures/qualification, environment-hint wiring (`identify::kind_of` takes the hint; no caller passes one yet).

### Audit: kind names left in Rust (non-test, baseline `tests/fixtures/agents/kind-name-baseline.txt`)
| Place | What | Later slice |
|---|---|---|
| `mcp_tools.rs:206,211` | tool description examples naming two kinds | generate from the active profiles (A5 catalog) |
| `settings/defs.rs:460,597,603` | setting descriptions naming two kinds | reword neutrally with the next settings pass |
| `agents/integ.rs:39,580` | installer description and a refusal message | mechanism installers (A2 hook slice) |
No quoted kind-name literal remains in shipped Rust; the test fails when any file gains a line.

## Design constraints
- Detection: one versioned TOML per agent, rules with priority, screen region, `contains`/`any`/
  `not`/`line_regex`, aliases; one engine. Detection stays data-driven.
- Integration: a closed enum of targets with per-agent install/uninstall code and hook scripts grows without bound. Every script ends in the same socket report, so one mechanism-based installer suffices.
- Hooks are trusted for state per agent/version only: for some agents hooks report the session id only, because hooks do not cover every permission cancellation and user interrupt, so state stays screen-detected. Claude/Codex hooks also report `transcript_path`.
- No file-change or worktree reporting from hooks.

## Today in Seyal (to be replaced)
| File | Knowledge | Kinds |
|---|---|---|
| `agents/manifest.rs` | detection rules, command, model/effort/permission flags, wrappers | generic, claude, codex |
| `agent.rs` | `command_for`, `resume_command`, `observe()` pattern lists | 8 / 2 / all |
| `hooks.rs` | hook events → `$SEYAL_CLI agent report`, settings path | claude, codex |
| `agents/integ.rs` | second installer: snippets, JSON + TOML `notify` block → `SEYAL_AGENT_REPORT` | 8 names, 2 snippets |
| `integrations.rs` | `mcp add` argv | claude, codex |

## Profile schema (v1)
```toml
id = "example"                 # [a-z][a-z0-9-]{0,31}; file name must match
version = "2026.12.15.1"       # profile version, monotonic
engine = 1                     # minimum profile engine version
aliases = ["example-cli"]      # other names for the same kind (process or user input)
display = "Example Agent"

[detect]
process_names = ["example"]    # executable basenames, or the script basename when the executable
                               # is an interpreter from the engine's data list (node, bun, deno, python3)
identify = ["example agent"]   # screen text supporting a match (screen_only when no process)
[[detect.rules]]
id = "approval"; state = "blocked"; priority = 300
region = "bottom_lines(8)"     # bottom_lines(n) | whole_recent | osc_title
contains = ["allow"]; any = [{ contains = ["(y)"] }]; not = []; line_regex = []
approve_keys = []; deny_keys = ["Escape"]   # only for explicit agent.answer

[launch]                       # the pty driver (default)
command = ["example"]
resume = ["example", "--resume", "{session}"]   # absent = not resumable (never guess)
model_args = ["--model", "{value}"]; models = []
effort_args = []; efforts = []
default_permission = "default"
[[launch.permissions]]
name = "default"; args = []; weakens = false
about = "Asks before editing files or running commands"   # optional; shown under the choice

[drivers.acp]                  # optional; ADR-0008
command = ["example", "acp"]
takeover = ["example", "--resume", "{session}"]   # only when a fixture proves it
meta = {}                      # extra `_meta` on session/new, e.g. {"bob/mode" = "{mode}"}
[[drivers.acp.permissions]]
name = "trust-workspaces"; args = ["--trust"]; weakens = true

[integration]                  # optional; absent = detection + launch only
mechanism = "json-hooks"       # json-hooks | toml-block | command | plugin-file
config = "{home}/.example/hooks.json"   # {home} {config} {env:VAR|default}; must stay under home
shape = "nested"               # json-hooks entry shape: nested | flat | simple
authority = "session"          # session (default) | lifecycle
min_version = ""               # tool version the event map was recorded against
[[integration.events]]
event = "Stop"; report = "turn_end"
[integration.fields]           # first present wins; dotted paths into the stdin JSON
session = ["session_id", "sessionId"]
transcript = ["transcript_path"]
reply = []                     # e.g. a last-message field if the tool sends one
cwd = ["cwd"]
file = ["tool_input.file_path"]
subagent = ["agent_id"]
worktree = ["worktree_path"]
tool = ["tool_name"]; tool_id = ["tool_use_id"]
prompt = ["prompt"]            # stored only per `runs.prompt_text`

[instructions]                 # optional; where the version-matched Seyal skill goes (AGT-073)
mechanism = "skill-dir"        # skill-dir ({path}/seyal/SKILL.md) | md-block (managed block in a file)
path = "{home}/.example/skills"

[mcp]                          # optional
register = ["example", "mcp", "add", "{name}", "--", "{launch...}"]
list = ["example", "mcp", "list"]
remove = ["example", "mcp", "remove", "{name}"]

[capabilities]                 # declared; each is reported `qualified` only by a fixture test
queue = false; cancel = false; turn_ids = false; subagents = false
reply = "screen"               # protocol | result | hook | transcript | screen
```
Reports (`report` values): `session`, `session_end`, `working`, `blocked`, `idle`, `turn_end`,
`tool_start`, `tool_end`, `compaction`, `subagent_start`, `subagent_stop`, `file_edit`,
`worktree_create`, `worktree_remove`. Each becomes one `AgentEvent` (design/agent-platform.md). With `authority = "session"`,
state reports go to the run timeline as hints and never drive state.

Bounds: 64 kinds, 64 rules/kind, 256-byte strings, 16 KiB/file, regex size limit, placeholders are
whole argv elements (no string interpolation into a shell), unknown keys are errors.

## Mechanisms (code, in `seyal-agents::integrate`)
Each returns a plan `{path, before_sha, after, diff, backup_path}`; Core applies it with approve
scope + `confirm`, keeps a `.before-seyal` backup on first change, refuses damaged/non-UTF-8 files,
removes only entries carrying the marker.
- `json-hooks`: merge entries under `hooks.<event>` in the declared `shape` (ports `hooks.rs`).
- `toml-block`: one managed block between marker lines; never replaces a user's own key (ports
  `agents/integ.rs` TOML path).
- `command`: run the profile's `register`/`list` argv with a dry run first (ports `integrations.rs`).
- `plugin-file`: deferred until a qualified agent needs it; one template per plugin runtime.

The installed command is the same for every kind:
`[ -z "$SEYAL_CLI" ] || "$SEYAL_CLI" agent hook <kind> <event> >/dev/null 2>&1 || true # seyal-hook`.
`agent hook` reads at most 256 KiB of stdin, maps fields via the profile, sanitizes, and sends one
`agent.report` with the pane token and `SEYAL_RUN`. It never writes to stdout (agents inject hook
stdout into the model's context), never blocks (exit 0, at most 1 s, report sent fire-and-forget),
and does nothing outside Seyal (no `SEYAL_CLI`), so a global install is harmless elsewhere.
Only documented hook events are mapped; event names found only in a tool's bundle are ignored.

## Migration map
`command_for`, `resume_command`, `observe()` lists → `launch` and `generic` profile rules;
`hooks.rs` KINDS + `agents/integ.rs` KINDS/CLAUDE_EVENTS/snippet → claude/codex profiles + mechanisms;
`integrations.rs` → `command` mechanism; manifest JSON v1 → accepted as override input.
Built-ins: `generic`, `claude`, `codex` ported 1:1 (same events and flags, existing tests pass);
`gemini`, `opencode`, `amp`, `pi`, `droid`, `copilot` get detect+launch only (what exists today).
New kinds (e.g. Cursor's `cursor-agent`, IBM Bob) are added only with fixtures recorded from the
real tool and its `--help`; nothing is guessed.

## Tests
- Made-up kind `zeta` in a temp config dir: detected from a stand-in process, launched with a
  preset, hooks installed into a temp settings file (idempotent, uninstall clean), a recorded
  payload on stdin becomes the expected report, resume argv built, MCP register dry run.
- Recorded fixtures per built-in kind under `crates/seyal-core/tests/fixtures/agents/<kind>/` (screens,
  hook payloads, `--help`); qualification report lists exactly the passing capabilities.
- A grep test: no kind-name string literal in Core's agent modules (`agent.rs`, `agents/`,
  `hooks.rs`, `integrations.rs`) outside tests.

## IBM Bob (AGT-066): verified facts and draft profile
Scope: **Bob Shell** (`bob`, the terminal agent) is supported. Bob IDE is a desktop editor, not a
terminal program, so it cannot run in a pane; Seyal does not drive it. Shared task history between
Bob Shell and editors is Bob's own feature and is not claimed by Seyal.
Sources: `@ibm/bob` 2.1.0 package (README, ACP.md, read without running) and bob.ibm.com docs
(lifecycle hooks, ACP, non-interactive, subagents, changelog), Dec 2026.
- CLI: `bob` (chat), `bob run` (headless; **needs `BOB_API_KEY`**, SSO not reused; `--format
  json|stream-json`, `--max-cost`, `--max-turns`, `--mode`), `bob acp`, `bob mcp add|add-json|remove|list`,
  `-r/--resume [task-id|latest]`, `--list-tasks` (NDJSON `{id,title,status,workspace,updatedAt}` when
  not a TTY). Node program: detection needs the interpreter rule.
- Documented hooks (global `~/.bob/settings/settings.json`, workspace `.bob/settings.json`, the
  latter skipped in untrusted folders; Claude-like nested shape `{matcher, hooks:[{type:"command",
  command, timeout}]}`, run via `sh -c`, 10 s default timeout): `SessionStart {session_id, cwd,
  source}`, `UserPromptSubmit {prompt}`, `PreToolUse {tool_name, tool_input, tool_use_id}`,
  `PostToolUse`, `PreCompact`, `PostCompact`, `Stop {last_assistant_message}`, `SessionEnd {reason}`
  (changelog). Stdout of SessionStart/UserPromptSubmit/PostToolUse reaches the model. No documented
  permission/blocked event (the bundle contains undocumented `PermissionRequest`,
  `PermissionResolved`, `Notification`: not used).
- Subagents (`explore`, `general`) run inside the process and need approval to spawn; subtasks are
  separate threads. No subagent hook; ACP `subagent_update` is the only structured source.
- Enterprise: `EnforcedHooks` policy lets administrators inject hooks for all users.
- Skills: `~/.bob/skills/<name>/SKILL.md` (global) or `.bob/skills/` (project), YAML front matter;
  activating one asks for approval unless `skill` is in `approval.allowed_permissions`.

```toml
id = "bob"
display = "IBM Bob Shell"
[detect]
process_names = ["bob"]                       # script basename under node
identify = []                                 # A6 records TUI screens; rules come from fixtures
[launch]
command = ["bob"]
resume = ["bob", "--resume", "{session}"]
[drivers.acp]
command = ["bob", "acp"]
takeover = ["bob", "--resume", "{session}"]   # A6 must prove an ACP task resumes in the TUI
meta = { "bob/mode" = "{mode}" }
[[drivers.acp.permissions]]
name = "trust-workspaces"; args = ["--trust"]; weakens = true
[[drivers.acp.permissions]]
name = "auto-approve"; args = ["--auto-approve"]; weakens = true
[integration]
mechanism = "json-hooks"; shape = "nested"; authority = "session"
config = "{home}/.bob/settings/settings.json"; min_version = "2.1.0"
events = [
  { event = "SessionStart", report = "session" },     { event = "SessionEnd", report = "session_end" },
  { event = "UserPromptSubmit", report = "working" }, { event = "PreToolUse", report = "tool_start" },
  { event = "PostToolUse", report = "tool_end" },     { event = "PreCompact", report = "compaction" },
  { event = "Stop", report = "turn_end" },
]
[integration.fields]
session = ["session_id"]; cwd = ["cwd"]; reply = ["last_assistant_message"]
tool = ["tool_name"]; tool_id = ["tool_use_id"]; file = ["tool_input.path"]; prompt = ["prompt"]
[instructions]
mechanism = "skill-dir"; path = "{home}/.bob/skills"
[capabilities]
reply = "hook"                                # "protocol" under the acp driver
```
`--accept-license` is never in a profile: license acceptance stays with the person. `authority`
moves to `lifecycle` only if fixtures show `Stop` on completion, error and user interrupt; blocked
state in the TUI stays screen-detected until Bob documents a permission hook. MCP registration
(`bob mcp add …`) is filled in from the real `--help` in A6.
