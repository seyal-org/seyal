# Consent hardening: config file and pane programs

Status: implemented in one change. Authority change: who may set the consent settings, and what a program inside a pane may hold on the socket.

## Threat model

An agent runs inside a Seyal pane (or through `seyal_run_command`) as the same OS user. Two ways it could change a setting that only a person may change (`CONSENT_KEYS`: `mcp.grant`, `update.*`, `timeline.*`):

1. Write the TOML config file. The watcher reloaded it with no caller attached, so every scope was held and no approval was asked.
2. Run `seyalctl` with `SEYAL_PANE_TOKEN` removed. An untokened same-user connection started with every scope.

## Decisions

**Config file.** Core keeps the last approved value of each consent key in its own state (a reserved record in `settings.json`, never in the config file; see below). A file value that differs is held: the approved value stays, a pending change and one ordinary approval request per key are created (title `The config file changes "<label>" from X to Y. Apply this change?`), and `config.issues` (and the `held` field of the `config.check` action) report it as held; the `seyalctl config check` command line prints those rows after any problems with the file, and only the problems make it exit 1. A change back to the default is listed too while it is held. Only `request.answer` by a caller with `approve` applies it; tokens and profiles can never hold `approve`. A no, a cancel or a lapsed request is remembered (also across restarts), so the same file content does not ask again; a different value asks again. The memory of a no is cleared when the file value goes back to the approved one, so toggling the file back and forth asks again; the 10-minute pause below is kept in memory only, so after a restart one toggle asks right away. A key the file used to set and no longer does is held as a change back to the default. A person's own `settings.set` / `settings.reset` becomes the approved value and withdraws a held ask for that key. Headless works: `seyalctl request.list`, `request.answer`. Non-consent keys apply as before.

**The approved record.** It is built at start from the settings store alone, never from the config file, and written at once, whether or not a config file exists. A store with a record uses it. A store that holds values but no record (written before this change) adopts the consent values it already stores, once; those were applied by an older build. A first install, a missing, deleted, damaged or newer-than-this-build store starts from the defaults. In every case a differing file value is held. Someone who upgrades with a consent value only in the file (never stored) gets one approval card for it; `docs/upgrade.md` has the headless commands. Older builds ignore the record.

**Held asks.** One request per key, cancelled only by Core or by a caller with `approve` (any other cancel is refused, so a request cannot be dismissed from outside). After a no, a different file value for the same key is listed as held but asks again only after 10 minutes, so a file that changes every few seconds cannot flood the person.

**Pane tree.** At connect, Core reads the peer's pid from the operating system (`LOCAL_PEERPID` / `SO_PEERCRED` through `nix`, no new `unsafe`). While no pane or job exists nothing is checked. Otherwise the peer is inside a pane when its session or process group is the pane shell's (two safe system calls, no process started), when an ancestor is that shell, or when its controlling terminal is the pane's; a job the same way. The ancestor walk reads one process at a time with `ps -p` and remembers for 10 seconds the processes found to be outside (checked against their current session and group), so a connection from the window or a shell outside costs about 2 ms the first time and nothing after. **It fails closed:** when panes or jobs exist and the peer cannot be placed (it exited after connecting, its process cannot be read, `ps` fails or times out, or the platform cannot name it), it is capped at `read`. A capped connection starts with `read` and `input` on its own session and pane (a job, or an unplaced peer: `read`). A valid Core-issued token replaces the cap: the connection holds exactly that token's scopes and targets, as from outside; tokens never carry `approve`, which is dropped here as well. So the cap is what a connection holds with no token, an invalid or expired one, or a stripped environment. A call that needs more fails with `denied` and a message naming the way forward, including that a tool started inside a pane (an MCP server, for example) must inherit the pane's environment.

**Elevation by approval** is not built: the existing `approval.request` flow needs a nonce and a second call, which is not a cheap way to complete one blocked call. Follow-up.

## What is and is not protected

Protected: file edits to consent keys once the approved record exists (always, from the first start); programs inside a pane or job tree without a valid token (stripped environment, subshells, background jobs, programs whose parent exited); agents answering or dismissing held requests; key bindings: only a person (a caller with no token) can change them, and a binding or a `[keys]` entry for a settings, approval or access action is refused (the file entry is reported in `config.issues` as not allowed and ignored). The refused set is read from the policy table, not listed: every action with effect `Authority`, scope `approve` or `admin`, or no policy, and every `settings.*`, `config.*` and `keys.*` action that changes something, so a new action is covered when it is added (`request.cancel` is the one named exception). The same rule filters a saved `keybindings.json` when it is loaded: a refused entry is ignored, a default on that chord applies again, and `keys.doctor` reports it.

Not protected (the OS user is the boundary):
- A program that detaches itself on purpose (new session and a double fork, so no ancestor, terminal, session or group of the pane remains) is not recognised and keeps full scopes. Neither is a program started by launchd or another login (for example a submitted launchd job), cron, another user session, or malware running as the user.
- Edits to `settings.json` itself (it holds the record) by a program that can write the state directory.
- A key binding or a `[keys]` entry in the config file for an ordinary action (no `approve` or `admin` scope, not a settings, approval or access action) is allowed and runs with the pressing person's authority. A program that can write the config file can therefore plant `[keys]` chords for such actions, which only take effect when the person presses them. A `[keys]` entry cannot carry parameters. `keys.bind` with a `command` (a tab that runs a program) is now a person-only call, because `keys.*` writes refuse any token. The gate makes that check, so it also covers a binding sent to another host (`host.api`) or stored for later (`schedule.add`).
- The window app (`seyal-term`) started from inside a Seyal pane, in service mode, is a pane descendant and is capped like any other. Start Seyal from Finder, the Dock or a terminal outside Seyal. The embedded app has no socket and is unaffected.
- A plugin hook or action process, or any program Core starts that is neither a pane nor a job, is in neither tree and keeps today's behaviour.
- With panes or jobs present, a failing `ps` caps every socket client, including the window; it recovers when `ps` does. With none, nothing is capped.
- `seyal_run_command` runs a command in a pane: it can read and type there, and any `seyalctl` it starts is capped.
- Request ids are sequential (`r1`, `r2`, ...). They are listable by anyone who can read, so unguessable ids would not be a barrier; answering or dismissing a held change needs `approve` regardless. Follow-up.

## Other file-based paths found (not changed here)

- Agent manifests define the launch commands, permission modes and prompt-answer keys that `agent.start_preset` and `agent.answer` use. They are loaded only by `agent.manifest_load` (none is read from the config directory) and held in memory. Since policy revision 9, loading one or rolling back needs the `approve` scope, which tokens and pane programs never hold.
- Plugins need `plugin.activate` approval; unchanged.

## Cost

While panes or jobs exist, a connection from a process not seen in the last 10 seconds costs about 2 ms (one targeted `ps`); one seen recently costs about 0.1 ms. Reading the whole process table cost about 26 ms per connection (measured on macOS), so it is not used. None without panes or jobs.
