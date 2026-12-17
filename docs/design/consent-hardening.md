# Consent hardening: config file and pane programs

Status: implemented in one change. Authority change: who may set the consent settings, and what a program inside a pane may hold on the socket.

## Threat model

An agent runs inside a Seyal pane (or through `seyal_run_command`) as the same OS user. Two ways it could change a setting that only a person may change (`CONSENT_KEYS`: `mcp.grant`, `update.*`, `timeline.*`):

1. Write the TOML config file. The watcher reloaded it with no caller attached, so every scope was held and no approval was asked.
2. Run `seyalctl` with `SEYAL_PANE_TOKEN` removed. An untokened same-user connection started with every scope.

## Decisions

**Config file.** Core keeps the last approved value of each consent key in its own state (a reserved record in `settings.json`, never in the config file). A file value that differs is held: the approved value stays, a pending change and one ordinary approval request per key are created (title `The config file changes "<label>" from X to Y. Apply this change?`), and `config.issues` / `config check` report it as held. Only `request.answer` by a caller with `approve` applies it; tokens and profiles can never hold `approve`. A no, a cancel or a lapsed request is remembered (also across restarts), so the same file content does not ask again; a different value asks again. A key the file used to set and no longer does is held as a change back to the default. A person's own `settings.set` / `settings.reset` becomes the approved value and withdraws a held ask for that key. Headless works: `seyalctl request.list`, `request.answer`. Non-consent keys apply as before.

**Migration.** A state with no record adopts the values in force at the first reload, the file's included, once; nobody is asked about a choice already made. Only the service itself or a caller with `approve` adopts; a caller without it holds like any other change. Older builds ignore the record.

**Pane tree.** At connect, Core reads the peer's pid from the operating system (`LOCAL_PEERPID` / `SO_PEERCRED` through `nix`, no new `unsafe`, no new dependency), reads a fresh process table with `ps`, and walks the parents. The peer is inside a pane when an ancestor is that pane's shell, or its controlling terminal is the pane's terminal, or it leads a process group the shell started. It is inside a job the same way. Such a connection starts capped: a pane holds `read` and `input` on its own session and pane; a job holds `read`. A valid Core-issued token replaces the cap: the connection holds exactly that token's scopes and targets (the pane's own token, an agent or MCP-profile token, a hook's token), as it does from outside a pane; tokens never carry `approve`, and `approve` is dropped here as well. So the cap is what a connection holds with no token, an invalid or expired one, or a stripped environment. Other connections keep today's behaviour. A call that needs more fails with `denied` and a message naming the way forward: run it from a terminal outside Seyal, or change it in the Seyal window.

**Elevation by approval** is not built: the existing `approval.request` flow needs a nonce and a second call, which is not a cheap way to complete one blocked call. Follow-up.

## What is and is not protected

Protected: consent settings against file edits and against stripped-environment `seyalctl` from panes and jobs; agents answering requests.

Not protected (the OS user is the boundary):
- A program that leaves the tree on purpose (new session, no controlling terminal, double fork, or started by launchd, cron, another login or another user session) is not recognised and keeps full scopes.
- Malware running as the user; a program that edits Seyal's own state files directly (`settings.json` holds the record) while the service is stopped.
- If `ps` is missing or fails, or the peer cannot be named, the client is served as before.
- The window app (`seyal-term`) started from inside a Seyal pane, in service mode, is a pane descendant and is capped like any other (no identity a same-user program in the same pane could not copy exists). Start Seyal from Finder, the Dock or a terminal outside Seyal. The embedded app has no socket and is unaffected. Follow-up: a friendly window message when the service denies it for this reason.
- A plugin hook or action process, or any program Core starts that is neither a pane nor a job, is not in either tree and keeps today's behaviour (hooks and plugin actions get no socket path or token from Core, but can find the default socket).
- `seyal_run_command` runs a command in a pane: it can read and type there, and any `seyalctl` it starts is capped. It cannot change consent settings, approve, or reach other panes.

## Other file-based paths found (not changed here)

- `[keys]` in the config file binds a chord to any action (no parameters), run with the pressing person's authority; `keys.bind` with a `command` argv (control scope, no consent) makes a chord start a program. An agent with `control` can plant either.
- Agent manifests in the config directory define launch commands that `agent.start` runs.
- Plugins need `plugin.activate` approval; unchanged.

## Cost

One `ps` read per connection from a program while panes or jobs exist (tens of milliseconds), none otherwise.
