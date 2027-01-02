---
title: Agent integrations
description: Install optional lifecycle hooks, register MCP, and check provider resume support.
---

Seyal can observe an agent's terminal, accept status reports from a hook, and provide tools to an agent over MCP. Enable the parts you need for your workflow.

The [agent support matrix](https://github.com/seyal-org/seyal/blob/main/docs/agent-matrix.md) records what each profile can do, the CLI version exercised, and where features need an account or further testing. (**Not in release 1.0.0**)

## Install lifecycle hooks

**Not in release 1.0.0.** The first time you start an agent that Seyal can connect to, in a profile with no agent hooks yet, one card asks **Show what agents report?** It lists what Seyal reads (state, approval requests, the tool and files when the agent reports them, the agent's last reply, and the path of its transcript file), what it never reads (what you type to an agent: only a fingerprint of the text, never the words) and what it never touches (an agent's talk with its AI service). **Yes, Turn On** installs the hook for that agent. **No** installs nothing and is remembered for every agent, so the question does not come back. **Esc** means later: Seyal asks once more after three days, in one window only, and then never again. This holds across restarts. If you already had a hook from release 1.0.0, Seyal never asks. Change it any time in Settings, Agents.

Built-in profiles can report status through their lifecycle hooks. With Seyal open, preview the changes for your installed agent. For example:

```sh
seyal --ctl hook install claude
seyal --ctl hook install codex
```

Review the diff and repeat the relevant command with `--yes` to apply it. The headless equivalent uses `seyalctl hook install`.

If the installer prints `written` followed by the warning below, it wrote the hook configuration file. Reporting requires a `seyalctl` that Seyal can find next to the program or through the absolute path in `SEYAL_CLI`.

```text
warning: no seyalctl was found next to this program or at the path in SEYAL_CLI, so the installed hooks cannot report anything yet; install seyalctl (it ships with the app) or set SEYAL_CLI to its path
```

**Not in release 1.0.0.** 1.0.0 installs hooks for `claude`, `codex` and `bob` only. Later builds install all the hooks below. Substitute the listed kind in `seyal --ctl hook install <kind>` or `seyalctl hook install <kind>`. Post-tool events marked opt-in require `agent.hook_post_tool` to be enabled.

**Not in release 1.0.0.** Of these, only Claude Code reports the files it edits, which Review uses to mark who changed a file. For every other agent the change shows as **You, or not known**, and with several agents you choose who gets a comment.

| Agent | Kind | File written | Events |
|---|---|---|---|
| Claude Code | `claude` | `~/.claude/settings.json` | `UserPromptSubmit`, `Notification`, `PermissionRequest`, `Stop`, `Interrupt`, `SessionEnd`, `PostToolUse` (opt-in), `StopFailure`, `PermissionDenied`, `SubagentStart`, `SubagentStop` |
| Codex | `codex` | `~/.codex/hooks.json` | `UserPromptSubmit`, `PermissionRequest`, `Stop`, `Interrupt`, `SessionEnd`, `PostToolUse` (opt-in) |
| Gemini | `gemini` | `~/.gemini/settings.json` | `AfterAgent` |
| OpenCode | `opencode` | `~/.config/opencode/plugins/seyal.js` | `session.execution.started`, `session.execution.succeeded`, `session.execution.failed`, `session.execution.interrupted` |
| Amp | `amp` | `~/.config/amp/plugins/seyal.ts` | `session.start`, `agent.start`, `agent.end` |
| Pi | `pi` | `~/.pi/agent/extensions/seyal.ts` | `agent_settled` |
| Droid | `droid` | `~/.factory/settings.json` | `SessionStart`, `SessionEnd`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse` (opt-in), `Notification`, `Stop` |
| Copilot | `copilot` | `~/.copilot/hooks/seyal.json` | `userPromptSubmitted`, `PermissionRequest`, `agentStop`, `ErrorOccurred` |
| IBM Bob Shell | `bob` | `~/.bob/settings/settings.json` | `SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse` (opt-in), `PreCompact`, `PostCompact`, `Stop`, `SessionEnd` |
| Antigravity | `antigravity` | `~/.gemini/config/hooks.json` | `SessionStart`, `PreInvocation`, `PostInvocation`, `PostToolUse` (opt-in), `Stop` |

**Not in release 1.0.0.** Restart Amp or run its **Reload Configuration** command to load its plugin. The plugin reports the focused thread's ID and turn status. Reading that thread with `thread.transcript` runs `amp threads export` on demand using your Amp sign-in.

**Not in release 1.0.0.** When Seyal can still see an Amp approval dialog or queued approval but cannot verify the full menu, it holds managed prompts and leaves the decision to you in the pane.

**Not in release 1.0.0.** A prompt-submit hook sends only session, turn and path metadata. If the profile uses turn correlation, the helper also sends a fingerprint of the prompt. Seyal discards prompt text even if an older installed helper still sends it.

A managed task can use a provider hook reply only when the active profile declares submit/stop correlation and the submitted bytes include that task's unique Core ID. The hook helper sends a digest of the provider's prompt text, never the raw prompt. Core matches the provider session and turn key to that exact task generation, then uses the reply only after independent settlement. Manual prompts and older unstructured hook profiles remain unbound; hook replies never settle a turn or clear approval and input guards. Without a qualified reply, task reply text is unavailable; unbound transcript or screen tails are not used as a task result. See [coordinate agents](/agents/coordination/).

The hooks of Claude Code and Codex also name the file where the agent keeps its conversation (the `transcript_path` field of the hook's JSON). Seyal keeps that name privately, never shows it, and uses it to answer `thread.transcript` ([read an agent's transcript](/agents/coordination/#read-an-agents-transcript)).

The first edit to an existing configuration keeps a `.before-seyal` backup. Installing again preserves existing Seyal entries. Apply hook changes using the agent's normal config-loading behavior. Codex 0.180.0 delivered reports from private processes in separate panes, including after resume. Hooks from its shared server are suppressed.

The older `integration.hook_install` action also picks its method from the kind's manifest, in an optional `legacy_hooks` entry (`mechanism` `json` or `toml_notify`, `events` as `[event, state]` rows, and for `json` a `remove` list of old events to clear). A kind without it gets the same "unsupported" answer as before.

Both JSON installers refuse invalid JSON, duplicate keys anywhere in the document, and malformed hook event lists, groups, or command objects. Every group needs a `hooks` array of objects. A handler that runs a command needs both `"type": "command"` and a string `command`; one that names a `command` without a `type` is refused. Handlers of other types, such as `http`, `prompt` or `agent`, and handlers with neither a type nor a command are not read and stay exactly as they are. They accept regular files up to 4 MiB, refuse symlinks, and validate the proposed JSON against the same structure and size limit before making a backup or writing. They preserve unrelated bytes, including formatting, other commands, and group metadata such as a matcher.

Uninstall and reinstall also remove a recorded hook for an event the kind's profile no longer lists (the profile changed after the install), as long as the entry is still exactly the one Seyal wrote for that kind. Entries of your own, and those of another kind whose profile uses the same settings file, are left alone.

The legacy TOML installer accepts regular files up to 1 MiB, refuses symlinks, and validates the original and proposed TOML against the same size limit before making a backup or writing. Reinstall and uninstall require an ownership record and an exact match for the root `notify` block. After an interrupted install, retry or uninstall can recover when the same settings file still matches the approved write. The installer preserves surrounding bytes and reports matching blocks it kept because they lack a record, including manually copied blocks and older installs. It refuses other root `notify` entries and edited blocks.

Profile and legacy installers refuse symlinks anywhere in the settings path. If settings change during a confirmed edit, Seyal reports a conflict. Retry to apply the edit to the latest settings.

**Not in release 1.0.0.** If a hook from a nested agent is ignored, `agent.get` shows a count by reason under `diagnostics.ignored_reports`. The count includes no hook payload or command text.

## Cooperative reply frames

A custom wrapper can supply a last-resort reply for a visible Teamwork task with `reply:"turn"`. Opt in with `screen_reply = { protocol = "seyal-frame-v1" }` under the profile’s `[integration]` table. No bundled profile enables this.

1. Launch the wrapper through the profile’s command. Read `SEYAL_AGENT_NAME` and `SEYAL_RUN` from the launch environment. Read the task ID from the delivered task header.
2. From the wrapper process itself, open a fresh verified connection to the default local service socket. Use `agent.screen_reply_challenge` with `agent`, `run_id` and `task`. A child process cannot request this on the wrapper’s behalf. Omit socket overrides and inherited connections.
3. Close the connection. Keep the one-use nonce out of the provider’s input, environment and logs. Within 120 seconds, write one frame using that nonce and the UTF-8 length of the reply in bytes, up to 8 KiB. Use LF line endings for the byte count.

```text
[[seyal-reply:v1:<nonce>:<byte_count>]]
<reply bytes>
[[/seyal-reply:v1:<nonce>]]
```

The frame is visible in the terminal. Keep it as the final output until the turn settles independently. If someone types or resizes the terminal after task submission, the frame can no longer supply the reply. A frame cannot settle the turn, grant permission or answer a prompt. A stronger source such as an explicit result, a correlated hook or a qualified transcript takes precedence. If Core cannot verify the process, profile, task or submission, the frame is unavailable.

## Add hooks for another agent kind

An agent kind with a manifest entry can carry a `hooks` profile, and then `hook install <kind>` works for it with no change to Seyal. Load the manifest with `agent.manifest_load` ([detection manifests](/agents/#detection-manifests-and-labels)). The profile has three parts:

- `settings` names the agent's settings file as one to four plain names under your home directory (for example `[".example-agent", "hooks.json"]`). A name may not be empty, `..`, or contain a path separator. The file must be JSON with a top-level `hooks` object of event lists, as the built-in kinds use.
- `events` lists up to 32 events to hook. Each has an `event` name (letters, digits, `_` and `-`) and a `report`: a state (`working`, `idle`, `blocked`, `done`, `failed`), `subagent start`, `subagent stop`, or `hook`, which sends the event's JSON to Seyal to be read by the rules.
- `rules` lists up to 64 rows for events whose report is `hook`. A row names the `event`, optionally a `when` (a payload `field` and the `values` that select the row), and an `out`: `{"state":"blocked","wait":"approval"|"input","detail":"<field>"}`, `{"state":"working"}`, `{"state":"failed","fields":["<field>"]}`, or `{"state":"idle","background":"<field>","reply":"<field>"}`. The first matching row wins. An event with no matching row changes nothing.
- Optional `correlation` names a `submit_event`, `stop_event`, `session_field`, `submit_key_field`, `prompt_field` and `reply_field`. Both events must be declared with `report = "hook"`. The hook helper hashes the named prompt field before forwarding it. Optional `prompt_envelope = "pasted_content_v1"` strips one exact matching four-hex wrapper before hashing; an unmatched or multiple wrapper has its prompt field removed while the safe working event is still reported. Core uses these fields only for a one-use managed-task reply join; this declaration does not grant hook events lifecycle or input authority. Old profiles without it continue to load and their hook replies are not correlated.

```json
{"version": 1, "kinds": {"example": {"command": ["example-agent"], "hooks": {
  "settings": [".example-agent", "hooks.json"],
  "events": [{"event": "Start", "report": "working"}, {"event": "Ask", "report": "hook"}, {"event": "End", "report": "hook"}],
  "rules": [
    {"event": "Ask", "out": {"state": "blocked", "wait": "approval", "detail": "tool"}},
    {"event": "End", "out": {"state": "idle", "reply": "final_text"}}
  ]
}}}}
```

**Not in release 1.0.0.** Use `UserPromptSubmit`, `UserPromptSubmitted`, `PromptSubmit`, `PromptSubmitted`, `BeforeSubmitPrompt` or `BeforePromptSubmit` for uncorrelated prompt-submit events. Case and separators can vary. To use a different event name without correlation, add it to the profile’s `hooks.prompt_submit_events` list. For a correlated hook the active profile’s `submit_event` identifies the event. Map the submission lifecycle using the event itself or its session, turn and path fields. The prompt fields are unavailable to mapping rules.

Hooks are mapped by the service with the manifest in effect. An override of a built-in kind’s events, fields or transcript path applies to installed hooks too.

**Not in release 1.0.0.** The hook helper asks the service which fields each event needs before forwarding it. The current helper sends those fields and the event’s structured receipts. The current service asks the 1.0.0 helper to omit Antigravity’s `lastUserInput` and Gemini’s `prompt` when unused, and discards any other unlisted fields before mapping or recording the event. A custom profile can set `legacy_omit_field` to one top-level field to omit when the event has no use for it and needs no correlation digest. A prompt submission carries its declared correlation fields. With a current helper and service, fields used only for matching travel as fingerprints. A profile that joins the submission to a reply sends a fingerprint in place of the prompt. For a 1.0.0 service, the current helper sends a submit matcher’s scalar value only when it matches a rule in a local profile with the same revision. Submit rules for profiles loaded only into the old service’s memory can therefore need a local profile copy. The 1.0.0 helper drops boolean fields, so a hook that relies on one needs the current helper to report that state.

Each report must fit one 64 KiB control frame. The helper bounds strings and keeps up to 32 unfinished background tasks with short types, statuses, descriptions and summaries. It drops finished tasks before applying that limit. The 1.0.0 service can read the unfinished task count. If a report still needs to shrink, the helper keeps compared values and paths whole or drops them when safe, and shortens display text first. The service asks the helper to retry if the profile changes between the field request and the report. When the helper can’t get the field list or fit a report without changing the mapped outcome, the screen remains the source of state until another report arrives.

The installer shows a diff, writes a `.before-seyal` backup and makes no changes when repeated. Adding or changing a profile with hooks needs the `approve` scope. Run `hook install` with `--yes` to approve the diff. Installed hooks use `$SEYAL_CLI`.

Two more manifest entries let a kind take part in `thread.transcript`. `hooks.transcript_field` names the payload field that holds the path of the agent's transcript file (built in: `transcript_path` for Claude Code and Codex). `transcript` says where that file may be and which lines are assistant text: `roots` (one to four absolute or `~/` directories; the file must lie under one of them after links are resolved, and a `~/` root is under your home directory), `select` (`{"path":["message","role"],"equals":"assistant"}`: a line counts when the value at the key path equals the string) and `text` (`{"path":["message","content"],"item_types":["text"],"field":"text"}`: the items of that type contribute their `field`; a plain string at the path is taken whole). Built in for Claude Code: root `~/.claude/projects`, role at `message.role`, text items of type `text`; for Codex: root `~/.codex/sessions`, role at `payload.role`, items of type `output_text`. Only a hook from the agent's own pane can name the file, only `.jsonl` regular files you own are read, and tool calls, tool results and thinking are never returned. Adding or changing `transcript` or `hooks.transcript_field` needs the `approve` scope, like the rest of the profile. Live loopback sessions verified Codex's transcript reader and Antigravity's conversation-directory transcript binding.

A profile can also opt in to task replies from that file. Set `transcript.reply` to an object such as `{"session_path":["sessionId"],"turn_path":["turnId"]}` only if the assistant records contain the same session and turn identifiers as the correlated submit and stop hooks. Seyal records the file position at submission and reads only newly appended text after the turn settles. It rejects replacement, truncation, a changed prefix and ambiguous matches. A matching hook reply takes precedence. Without a qualified match, Seyal leaves the reply unavailable.

**Not in release 1.0.0.** A profile with a transcript export sets `transcript.command` to an argv array that starts with the kind’s launch executable and ends with a whole `{session}` argument. The kind’s authenticated pane hook reports that ID through `hooks.session_field`. Set `transcript.messages_path` to the key path of the message array in a JSON document, or omit it for JSONL. `select` and `text` apply within each message. An optional `session_path` verifies the ID in the JSON document or first JSONL record. Calling `thread.transcript` runs the CLI in the verified pane directory with a deadline and output limit. File roots and per-turn reply inference apply to file sources. A file profile can use `transcript.session_file` to bind a specific JSONL path under a configured root to the conversation ID that the pane reported.

Profiles that declare `integration.plugin` install a whole file in the agent’s extension or plugin directory. Preview before confirming. Seyal keeps a backup when replacing its own earlier file and refuses to overwrite a file you changed. During uninstall, only the owned, unchanged file is removed. Event settings such as `agent.hook_post_tool` apply to generated JSON hooks. The plugin’s event selection comes from its own code. (**Not in release 1.0.0**)

**Not in release 1.0.0.** Some settlement hooks fire after both a completed turn and a provider error. After Droid's Stop hook, Seyal checks the local transcript for the matching completed or rejected turn. Pi's extension reports the final assistant message's stop reason after the run has settled. A Stop hook without confirming evidence leaves the outcome unconfirmed.

## Verify or remove a hook

Open an agent in a Seyal pane. From a second shell, use `seyal --ctl agent.list` to check the agent’s state and `source`. The macOS app includes `seyalctl` next to `seyal-term`. When Core finds the helper, it sets `SEYAL_CLI` in new panes. Without it, hooks that use `SEYAL_CLI` cannot report. Hook reporting with real Claude Code and Codex sessions has been tried only in local trials, not as part of release testing.

Agents launched through `agent.start` can report with `SEYAL_AGENT_REPORT`. See [agent reporting](/build/agent-reporting/). Seyal takes an agent's reported state only from that agent (its own pane or token) or from you; a hook that reports through another connection must send the agent's token. To re-register a hook, run `seyal --ctl hook install <agent> --yes` again.

To remove Seyal entries, preview `seyal --ctl hook uninstall <kind>`, then repeat with `--yes` after reviewing the changes.

JSON reinstall and uninstall remove groups only when Seyal's private ownership ledger records the event, exact command, unchanged group, and the agent kind that installed it. When two kinds' profiles use the same settings file, each removes only its own entries. If both install the same command for the same event, one entry serves both: the ledger records each kind, the install that adds the second kind lists the entry as `shared`, and uninstalling one kind while the other still uses it lists it as `released` and leaves it in place. The entry is removed when the last of them uninstalls. When only the ledger changes, a preview says so and `--yes` records it without rewriting the file. An older entry recorded without a kind is kept and reported as your own, unless its command names the kind or no other kind's profile uses that file.

Seyal reports matching commands it kept as your own entries, including manually copied snippets and commands from older installs without a record. To remove one, open the settings file and delete the reported command from its event by hand.

## Connect MCP

The production desktop attempts to register its MCP server with installed clients at startup when `integrations.auto_register` is on, which is the default. It uses the running service's active agent manifest, so saved/configured custom registration kinds and approved overrides use the same forms as `seyalctl setup`. If the active manifest cannot be read, desktop registration stops without falling back to bundled profiles. If the service is down, `seyalctl setup --dry-run` previews saved and configuration-directory profiles without changing them. Automatic registration also requires `mcp.grant` to be on. Beta and Dev use explicit setup with their own server names.

**Not in release 1.0.0.** Startup registration can run the installed agent CLI's MCP list command, which may contact its account service or configured servers. Set `integrations.auto_register` to `false` to stop startup registration. Automatic registration covers installed agent CLIs whose active profiles declare MCP registration.

MCP registration tells the client how to launch the server. A fresh installation enables `mcp.grant` by default, so a local client without a token can use the shared profile as soon as it connects. Actions that require approval still ask. Existing installations keep their earlier choice.

Seyal finds agent programs using `agents.command_path`, the app's PATH, and the login shell's PATH, in that order. Direct launch, presets, parallel attempts and native resume use that search order. Each parallel attempt starts in its own worktree. A malformed argument list stops the launch. Once a new agent session has loaded the Seyal MCP tools, you can ask it to open a new Seyal pane and run an installed coding agent there.

**Not in release 1.0.0.** For agent profiles with a private-server option, Seyal checks the installed executable's version and help. It adds the option to managed starts and resumes when that build advertises it. Older or unverifiable builds keep their ordinary launch arguments. Profile hooks can suppress reports from a shared server whose process inherited the pane credentials of its original launcher. This also applies when you start an agent by typing its command in a pane.

**Not in release 1.0.0.** Claude Code starts with the `manual` permission preset by default. Seyal uses the manual-mode spelling advertised by the installed CLI and refuses the preset if it cannot verify a compatible mode. To select the separate `default` preset, request `permission: "default"` and explicitly confirm the weaker preset with `confirm_weaken: true`.

**Not in release 1.0.0.** Seyal leaves Antigravity's mode to your CLI settings unless you choose a preset. Antigravity's own default is Auto, which runs edits and safe commands without asking. Seyal shows an approval when Antigravity asks. Explicitly selecting `auto` in Seyal requires `confirm_weaken: true`. Choose `plan` for read-only research and planning.

For access limited to a specific client, issue a scoped token. See [MCP setup and permissions](/reference/mcp/) for manual registration, scoped tokens, and revocation.

If the profile has no removal command, `seyalctl setup <kind> --remove` reports the manual instructions. OpenCode 2.5.1 uses a profile-declared file edit for global removal. Turn off automatic registration first if you want the entry to stay removed. (**Not in release 1.0.0**)

## Resume a provider conversation

Use the provider session ID as `resume` in `agent.start`. This is the ID assigned by the provider. Keep the provider's resume instructions available when recovering after a service restart.

**Not in release 1.0.0.** 1.0.0 declares resume commands for Claude Code, Codex and IBM Bob Shell only. Later builds declare all the commands below. Seyal substitutes the supplied ID for `{session}` and can select an advertised private-server option when the profile declares one. A declared command is a launch recipe. Check the [agent support matrix](https://github.com/seyal-org/seyal/blob/main/docs/agent-matrix.md) for replay coverage.

| Agent | Declared resume command |
|---|---|
| Claude Code | `claude --resume {session}` |
| Codex | `codex resume {session}` |
| Gemini | `gemini --resume {session}` |
| OpenCode | `opencode --session {session}` |
| Amp | `amp threads continue {session}` |
| Pi | `pi --session {session}` |
| Droid | `droid --resume {session}` |
| Copilot | `copilot --resume {session}` |
| IBM Bob Shell | `bob chat --resume {session}` |
| Antigravity | `agy --conversation {session}` |

Set `hooks.opt_in_events` to the hook events installed only when `agent.hook_post_tool` is on. The default is `["PostToolUse"]`. An empty list installs all profile events regardless of that setting.

## IBM Bob Shell

The built-in profile uses the installed `bob` command. Sign in with Bob first and review any license or workspace prompts yourself. To preview the global hook changes, run `seyal --ctl hooks.install '{"agent":"bob"}'`. The preview leaves `~/.bob/settings/settings.json` unchanged.

Session start and end events do not make a prompt ready. The profile can report prompt submission, tool completion and a turn-end reply. Bob Shell has not passed live qualification. In particular, check approval dialogs in the terminal. Automatic recognition of Bob's screen prompts and resuming a headless session in a pane remain unverified.

## Use an ACP adapter from a profile

Copy the full built-in profile for your agent to `<config>/agents/<kind>.toml`. Add the matching `[drivers.acp]` block below. If the block exists, update its command. A local profile replaces the complete built-in profile, so keep its launch and detection settings.

**Not in release 1.0.0.** The built-in profiles look for the community [Pi ACP adapter](https://github.com/svkozak/pi-acp) as `pi-acp` and the community [Amp ACP adapter](https://github.com/tao12345666333/amp-acp) as `amp-acp` on the service’s PATH. Install the adapter you want separately. Seyal never downloads either adapter. The tested versions were Pi ACP 0.0.36 and Amp ACP 0.15.0.

```sh
npm install -g pi-acp
npm install -g amp-acp
```

Select `driver: "acp"` and give the worker an absolute `cwd`. Pi uses the model provider configured in Pi. Our checks covered starting Pi, a prompt and permission denial, cancellation, and close against a loopback model. One signed-in local Amp turn streamed an opening message and a tool call into Seyal, then failed because the account’s credit balance was low. No turn has been verified to completion.

Amp’s adapter did not pass an approval request to Seyal in that turn. When an Amp permission rule said to ask, Amp rejected the command itself. Start Amp in a pane when you want to approve its commands from Seyal. Follow the adapter’s authentication instructions before sending Amp work.

For Codex, the [Codex ACP adapter](https://github.com/agentclientprotocol/codex-acp) documents this command:

```toml
[drivers.acp]
command = ["npx", "-y", "@agentclientprotocol/codex-acp"]
```

For Claude, the [Claude Agent ACP adapter](https://github.com/agentclientprotocol/claude-agent-acp) publishes a `claude-agent-acp` executable:

```toml
[drivers.acp]
command = ["claude-agent-acp"]
```

For OpenCode, local trials used OpenCode 2.5.1 and an existing sign-in. Choose a model you can use in the worker’s project before delegating. For guarded edits, configure the agent to ask permission for the relevant operation.

```toml
[drivers.acp]
command = ["opencode", "acp"]
```

Select `driver: "acp"` for a structured run. Terminal launch remains the default. Configure the provider or sign in as required by the adapter. You can use an absolute executable path or a wrapper in the command array. Seyal checks the adapter’s capabilities at connection time. It offers no client filesystem or terminal. The adapter and its tools retain their own local permissions.

### Continue a structured session

Use the local owner connection and a run ID from `run.list`. Check `run.get` for the state of the original writer before choosing how to continue.

- `seyal --ctl run.resume '{"run_id":"<run-id>"}'` resumes a stopped conversation through a compatible adapter. A successful resume creates a new run with `resumed_from` pointing to the earlier run. It sends no old prompt.
- `seyal --ctl run.takeover '{"run_id":"<run-id>"}'` opens a terminal for the same run between turns. It needs a tested `takeover` command in the profile’s `[drivers.acp]` section. Supply the provider session ID as a single `{session}` argument. Seyal checks that the previous adapter stopped before it starts the terminal.

For `run.resume`, the adapter must advertise ACP `session/resume`. Support for `session/load` alone is insufficient. Seyal records a one-use claim before starting the adapter to prevent a second writer. A launch or negotiation failure after that point can consume the continuation even if the provider received no prompt.

A changed profile or checkout, a consumed continuation or an uncertain stop can prevent recovery. Check the receipt and the new session before issuing more work. A successful terminal launch alone cannot prove that the provider restored its conversation.

A worker started with a pane’s grant cannot switch to a terminal while that grant owns the live adapter. Wait for the current turn to end and close the worker first. Once the stop is confirmed, the local owner can take over a compatible saved session. The terminal keeps the run ID and gets a new session under the owner’s control. Revoking the original pane’s grant leaves that terminal running.


### Report completed file edits

**Not in release 1.0.0.** A hook profile can declare an edit event and the field holding its path. The helper sends the path only for a matched edit, without the file content, tool input or typed text. For example, a profile with a declared `PostToolUse` hook can select its successful edit tools with a filter.

```toml
[integration.hooks.edit]
event = "PostToolUse"
path_field = "tool_input.file_path"
when = { field = "tool_name", values = ["Edit", "Write"] }
```

An ACP profile can declare `[drivers.acp.edit]` with `event = "tool_call"` and `path_field = "/content/*/path"`. Seyal records explicit diff paths from completed edit, delete or move calls. Tool locations can include files the agent only read. Until Seyal knows the tool kind, the update carries only routing information. A profile without an edit declaration contributes no per-file evidence.

Hooks installed by 1.0.0 continue reporting the events already installed. Seyal offers to update managed hooks through the existing install flow. If the profile puts the edit event behind `agent.hook_post_tool`, enable that setting to install the event.
