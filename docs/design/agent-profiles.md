# Agent profiles (AGT-052/053/054/066, ADR-0005, ADR-0006)

**Goal.** Supporting a new agent CLI is a data file plus recorded fixtures. No kind name in Rust.

## Status (slice A2-1, branch core/packs-profiles)
- Done: profile schema v1 parser with typed errors and unknown-key errors (`agents/profile.rs`); built-in kinds as bundled TOML (`agents/profiles/*.toml`) that are the source of `Manifest::builtin()`; `agent.manifest_load` takes a TOML profile (path or inline text in the `json` field) next to JSON manifest v1; persistence of action-loaded profiles in `agent-profiles.json` and startup overrides from `<config>/agents/*.toml`; one identification service (`agents/identify.rs`) with interpreter/launcher unwrapping; generic hook installation and reporting from profile data; the typed ACP driver; made-up kind `zeta` end to end; growth guard for kind names in Rust.
- Parsed and stored, not acted on yet: `aliases`, `[instructions]`, the ADR keys of `[integration]` (`config`, `shape`, `authority`, `min_version`, `[[integration.events]]`, `[integration.fields]`), `[capabilities]` other than `queue`. `[drivers.acp]` supplies the structured driver command.
- Engine 1 differences from the sketch below: `[[detect.rules]]` take the keys the screen engine has today (`contains`, `last_line`, `tail`, `confidence`, `approve_keys`, `deny_keys`, `wait`: `approval` (the default) or `input`, the kind a blocked screen match waits for); `region`, `any`, `not`, `line_regex` and `priority` are errors until the engine implements them. `launch.resume`, `mcp.register` and `mcp.remove` must have the forms the engine can express (`{session}` last; `{launch...}` last; `{name}` as exactly one argument of `mcp.remove`). `mcp.remove` is optional; a profile without it keeps a built-in kind's form. `{value}` is the preset placeholder. Added keys carry today's behaviour until the single `agent hook` slice: `order`, `launch.hide_presets`, `detect.drop_rules`, `detect.wrappers`, `detect.interpreters`, `detect.launchers`, `[integration.hooks]`, `[integration.legacy]`, `[transcript]`.
- Merge rules: a file or load for an existing kind replaces the sections it names and keeps the capability sections it omits (resume, MCP, hooks, legacy hooks, transcript); `generic` rules merge with the shared ones as before. Order: bundled, saved loads, then `<config>/agents/*.toml`.
- Live coverage is recorded per kind, version and mode. Environment-hint wiring is still pending (`identify::kind_of` takes the hint; no caller passes one yet).

### Styled input hints

A profile can set `[input.styled]` for a single-line hint whose text changes. The bundled `opencode.toml` is a complete example. `mark` and `gap` locate the text. `prefix`, `suffix` and `quote` constrain its variable part. `mode_label`, `rule`, `rule_fill` and `rule_fill_cells` describe the surrounding rows. `footer_key`, `footer_caption` and `footer_right` identify the footer at an offset from the viewport’s right edge. Set `footer_from_rule = true` to measure that offset from the verified composer rail instead. The hint must share the caption’s foreground and differ from the key. A wrap or mismatch leaves the normal draft checks in effect. Verify the empty field, copied hint with the cursor at the start, and a wrapped draft against the provider before distributing a rule.

### Agent kinds and evidence

The build bundles each TOML in the profile directory. Shipped Core and Term Rust use the manifest for kind names, including desktop MCP registration, which takes the running service's active recipes. The kind-name guard covers both source trees. The [support matrix](../agent-matrix.md) is generated from the per-kind cases and records where coverage is partial or blocked.

### Screen state and authority

A kind's rules are evaluated before shared rules for the same state. Blocked outranks working and idle, since a composer or spinner can remain beneath a real prompt. An explicit `drop_rules` entry can remove a shared match. Changes that weaken blocking or change available answer keys require approval.

Use `wait = "approval"` for an approval prompt and `wait = "input"` for other input. Naming approval preserves the digest of a rule that used the default. A change to input or to a styled selection changes the digest and ends grants bound to the old rule. An idle rule can set `wait = "background"` when its composer and footer show continuing work. A screen observation has no task count.

A blocked approval rule can declare `selected = "allow once"` (an option label in a `contains` marker that lists the options separated by at least two spaces). The live screen must show that label with a uniform background different from all other options on the same unwrapped row. The rule declares at most one key per choice. Without a current styled selection the rule still reports approval and provides no keys. Key admission checks the screen generation and active profile again, and defers to current human input.

For a vertical menu, `selected_rows = { options = [...], style = "bold" }` lists the labels in row order. They must agree on a column. Only the selected label may use bold. Profiles can instead compare `foreground` or `background` against the common colour of the other labels.

### Painted cursors and failure banners

`[input.rendered_cursor]` can set `blank = true` for a markless editor. `column` is the
zero-based column of its only inverted blank. The editor sits between matching full-width
`separators`. The footer row counted by `footer_rows` contains `footer`. `footer_gap`
counts rows between that row and the lower separator. Text there is a draft, including
when it spans several rows.

Mark-based editors can set `inverted_hint = true` when the cursor covers an empty cell or
the first glyph of a declared placeholder. This form requires full-width rules. The
placeholder tail uses the recorded faint style or the distinct
`input.painted_suggestion.plain_foreground`. An ordinary draft with the cursor on its first
glyph remains a draft. With `footer_rows_max` set, the profile declares an inclusive range
from `footer_rows` to that maximum. This counts rows after the newest complete editor frame.
`footer` can be omitted in this mode. When set, it matches the final footer row.
`footer_indent` constrains every trailing row to the observed minimum indentation. The two full-width separators must match in glyph and
style, the first editor row must start with the declared mark, and empty or placeholder text
still requires a painted cursor. The viewport must be live and unscrolled. These checks reject
ordinary output that only draws the text box and frames too far above the live bottom. Any
text across several editor rows is treated as a draft.

`[input.rendered_cursor.boxed]` uses that same footer range. It declares four `corners`
in reading order, a `side` glyph and a fixed number of interior `rows`. The rail and side
cells meet at the viewport edges and use the same style. `rail_labels = true` allows inline
labels between the horizontal edge glyphs. `markless = true` allows an empty prefix before the
painted cursor. Only the configured cursor cell may invert the ordinary blank colours in an
empty interior. A box with an ambiguous boundary or an unverified empty cursor stays unknown.

`[input.failure]` applies to both painted and visible cursors. `chrome` lists rows
immediately above the input, in screen order, including its upper rule when present.
A single glyph denotes its full-width rule. `optional_chrome` lists the exact allowed spellings
for one row directly above that chrome. Core skips that row only on a match. An optional `notice` matches the whole notice
across wraps, with whitespace collapsed. Alternatively, `notice_id_prefix` matches one
uniformly coloured notice beginning with the declared prefix, followed by a hexadecimal UUID
and a hyphen-separated decimal suffix. The red banner and notice have distinct foregrounds.
A banner can settle only a recognized, empty live composer.

### Session-bound transcript headers

`[integration.hooks].session_field` names the claimed provider ID in a declared,
mapped hook. A pane may update its own observation for the same occupant and kind.
Switching observations clears the previous transcript before binding an eligible new path.
An explicit control binding retains control authority. An authenticated hook reporting a
different session clears its transcript. Only control bindings participate in durable run
records and live handoff. The live hook observation is exposed separately.

For a file profile with `[transcript].session_path`, the same hook supplies the file and ID.
Core checks the first complete JSONL record against the ID when accepting the path and
again on the confined descriptor used to read messages. Without `session_path` the
filename must match. The same roots, ownership checks and symlink restrictions apply.

An export profile declares `[transcript].command` with the kind's launch executable
and a final whole `{session}` argument. A transcript request runs the export in the
verified pane directory with a deadline and output limit. The authenticated pane hook
supplies the session ID. With `messages_path`, the response is a JSON document and the
path selects its message array. An empty path selects a top-level array. Omitting the path
selects JSONL. File roots and per-turn reply inference apply only to file profiles.

## Design constraints
- Detection: one versioned TOML per agent, rules with priority, screen region, `contains`/`any`/
  `not`/`line_regex`, aliases; one engine. Detection stays data-driven.
- Integration: a closed enum of targets with per-agent install/uninstall code and hook scripts grows without bound. Every script ends in the same socket report, so one mechanism-based installer suffices.
- Hooks are trusted for state per agent/version only: for some agents hooks report the session id only, because hooks do not cover every permission cancellation and user interrupt, so state stays screen-detected. Claude/Codex hooks also report `transcript_path`.
- No file-change or worktree reporting from hooks.

## Before the profile migration
| File | Knowledge | Kinds |
|---|---|---|
| `agents/manifest.rs` | detection rules, command, model/effort/permission flags, wrappers | generic, claude, codex |
| `agent.rs` | `command_for`, `resume_command`, `observe()` pattern lists | 8 / 2 / all |
| `hooks.rs` | hook events → `$SEYAL_CLI agent report`, settings path | claude, codex |
| `agents/integ.rs` | second installer: snippets, JSON + TOML `notify` block → `SEYAL_AGENT_REPORT` | 8 names, 2 snippets |
| `integrations.rs` | `mcp add` argv | claude, codex |

## Pane environment

`[launch].pane_env` can supply up to eight `NAME=value` entries of at most 256 bytes each. The entries apply to new panes because users may start the CLI from any shell, including a shell with no agent record. Names and values pass the same safety checks as `terminal.pane_env`. A pane's explicit environment wins, followed by the user's setting, then active profiles in kind-name order. Changing the recipe requires approval.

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
- `plugin-file`: `[integration.plugin]` declares the file path as components under HOME and its text (up to 12 KiB). Declare events and rules in `[integration.hooks]` and omit `settings`. Seyal owns the whole installed file, refuses to replace edited or other files, and keeps one backup when it updates its own text. Removing the owned file needs confirmation. `opt_in_events` and `agent.hook_post_tool` control generated JSON entries. Plugin event filters live in the plugin text.

In `[integration.hooks]`, default `shape = "nested"` adds a command at `hooks.<Event>[].hooks[]`. `shape = "flat"` adds `{type="command", bash="..."}` at `hooks.<Event>[]` in a document with `version = 1`. Missing parents are created for confirmed installation. Hook event names can include dots or hyphens. Rules can read object fields such as `error.message` to a depth of four. An idle report's `background` field can name a task array or a task map. A hook can compare booleans as well as strings in `when.values`. Use `out = { state = "background" }` when the event confirms background work without listing tasks.

`shape = "named"` installs a single channel- and kind-specific top-level entry. Lifecycle events have direct handler arrays. List events that expect a matcher group in `matcher_events`. A named command writes an empty JSON object to stdout after attempting the report. Seyal updates or removes a named entry only while its fingerprint matches its ownership record.

`[mcp].manual_remove` can describe the configuration entry or command a person uses when the profile has no `remove` recipe. Seyal substitutes the running channel's registration name for `{name}`.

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

## IBM Bob Shell profile (AGT-066)

The bundled `bob` profile declares `bob chat`, `bob chat --resume <task-id>` and `bob acp`. Detection uses the same basename and interpreter rules as other profiles. Seyal leaves trust, licensing and permissions to the user. The profile omits takeover because an ACP session ID has not been shown to identify a Bob task.

The POSIX hook installer targets `~/.bob/settings/settings.json`. Session start, session end and compaction are informational. They establish neither readiness nor a completed turn. Prompt submission and tool completion report work. A `Stop` event can include `last_assistant_message`. As with every profile, unstamped replies provide hints. The reporter neither answers a tool request nor changes approval settings.

A synthetic CLI and daemon test exercises the hook path and refuses to type into an unrecognized startup screen. No Bob executable, subscription, live screen recording or authenticated ACP session was available. Screen detection, hook delivery by Bob itself, provider task resume and the Windows hook command remain unqualified.

Sources reviewed 2026-12-28: [Bob Shell interactive sessions and resume](https://bob.ibm.com/docs/shell/getting-started/start-bobshell-interactive), [Bob ACP integration](https://bob.ibm.com/docs/shell/features/acp), [Bob lifecycle hooks](https://bob.ibm.com/docs/ide/configuration/lifecycle-hooks), and [Bob Shell changelog](https://bob.ibm.com/docs/shell/changelog).
