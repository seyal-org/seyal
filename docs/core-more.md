# core-more: remaining breadth (M05-M10)

The families live in their owning domains (`agents/`, `events/`, `persistence/`, `workspace/`, `security/`, `plugins/`, `work/`, `remote/`); `runtime/families.rs` holds core's part of their state and the router, one file per family; the rest is held by the pack that owns it. Every action composes existing actions;
state is one file per owner under `more/` in the state directory (atomic, owner-only; see "Per-owner files" below). Evidence: `tests/more.rs`.

| Family (file) | Actions | IDs |
|---|---|---|
| restore | history.*, resume.* | STATE-003/005/006/007/024 |
| sched, script | job.match, background.summary, schedule.*, script.* | STATE-013/016/017, SCRIPT-009/010/011 |
| handoff | handoff.plan/snapshot/verify/live | STATE-009/025 ([ADR-0004](adr/0004-live-handoff.md)) |
| integ | integration.*, adapter.*, agents.mode, thread.*, context.* | AGT-018/019/020/036/037/038 |
| attrib | attribution.changes, gate.* | AGT-031/032 |
| flow, dispatch | context.pack, flow.run, files.*, repo.identity, federation.arbitrate, dispatch.*, publish.* | WORK-014/015/019/023/025/026/027/030 |
| compat | plugin.pane, skill.*, compat.* (+ `seyalctl compat-pane|compat-mux`), bridge.* | SCRIPT-016/026/027/028/029 |
| secure | secret.*, isolation.*, resource.sessions, power.report, diagnostics.bundle, update.* | SEC-007/008/010/013/015/017 |
| remote | server.modes, service.ssh_config, remote.fetch_open, clipboard.policy/request/consent, compose.* | REMOTE-010/015/017/021/024 |

## Limits (not hidden)
- History is the scrollback plus screen (newest max_lines, 400 bytes per line); off by default; redacted best effort.
- Resume: only allowlisted executables, flags and unexpired records; no OSC 7577 parser (reports
  arrive as the `resume.report` action); live agent resume was not run against real providers.
- Schedules run at ~0.5 s granularity; a non-read action runs only while its approval matches. A one-time schedule that comes due unapproved still runs if it is approved within an hour; after that it is over, and approving it is refused.
- `handoff.plan.live_handoff.supported` describes service capability. `handoff.snapshot` records
  inspection evidence, and `handoff.verify` compares it with the running service. Neither action
  transfers terminal ownership. On eligible Unix services, `handoff.live` transfers local terminals
  between compatible version 4 builds. Stable macOS releases require a cold restart.
- A preflight refusal leaves the incumbent serving. If takeover fails before PTY ownership is
  released, the incumbent attempts to retake the state claim and restore the original socket
  without replacing an unrelated listener. Failure to retake the state claim leaves requests
  and terminal I/O paused. Once ownership transfers, the incumbent cannot resume those terminals.
  See [live handoff](adr/0004-live-handoff.md#failure-and-evidence).
- No Lua (ADR-0003). Block plugins are deferred.
- Attribution lists candidates, never writers. Gates are not merge authority.
- Dispatch launches through `agent.start`; real providers and hosts other than local are untested.
- Isolation: macOS `sandbox-exec` (writes + network) verified here; Linux `unshare` path not run.
- Resource figures are `ps` samples; power report is one host, one moment.
- Remote: sshd config is generated, never applied; fetch/open uses the copy action, live ssh
  unverified (fake ssh in tests); no network transport, so no multi-user modes.
- Updates: design and offline checksum only; no network call exists.

## Per-owner files

`more/` holds one versioned file per owner instead of one shared file: `core.json` (restore, notifications, secrets and update channel, agent integration, file roots, clipboard policy), `review.json` (gates, trusted repositories, worktree repositories, review comments), `automation.json` (schedules, subscriptions, tools), `teamwork.json` (dispatch), `remote.json` (compose items) and `plugins.json` (market pin). Each file has its own schema envelope, data lock, save ticket, write lock, freeze flag and status; the rules of the single file (tickets, freeze on a poisoned lock or rollback, set-aside of a corrupt file, read-only on a newer file) apply per file, so a damaged file freezes that file only. `core.health` lists a frozen file as `{store:"more", file:"<owner>"}`; `state.info` shows each under `stores.more.files`. The files are inside `more/`, which the state-directory guard already protects.

Review comments (`review_comments` and `review_next_id` in `review.json`, with `sent_roots` below, all machine-local) keep hashes of the commented lines, a quote of at most three lines, the text and the resolved and sent marks. They are kept under the checkout root. A build that does not know them writes them back unchanged, and an entry a build cannot read is kept as it is, so it never sets the file aside. `privacy.delete {what:["review_comments"], confirm:"delete"}` removes all of them and the older copies of the file, and leaves gates and trusted repositories. `privacy.export` does not include them. `state.rollback {store:"more"}` puts the pre-split file back, which has no comments.

A comment's `resolved.by` is `person`, `grant` or `agent`. `agent` comes only from `review.fixed {session, ids}`, which the agent in that session's pane calls with its own pane credential for comments `review.send` gave to its run; it takes no path, cannot reopen, never replaces a mark already there, and reports the other ids in `refused` (unknown, another run's, or edited after the send). A comment a person reopened is refused until it is sent again. A person who types the command in that pane is recorded as `agent` too. The prompt asks for it only when a command-line client is there to run it, and not for a structured (ACP) agent or a pane on another machine or in a cluster.

**Not twice.** A caller that may not have heard how a send ended passes `unsent_only:true` to `review.send`: comments already sent and neither edited nor reopened since, and comments another send is typing now, are left out and listed in `skipped_sent` (`nothing_to_send` when that leaves none). The check and the claim are one step, so two such sends cannot both type a comment; a send that fails releases its comments. Without it, a comment can be sent again on purpose. (**Not in release 0.0.1-beta.6**)

**Since the last send.** A person's `review.send` without a checkpoint snapshots the checkout before it types, and keeps that commit under the private ref `begin/sent-<hash of the checkout root>` only when the send went through: one ref per checkout, replaced by the next send. A person's later send that cannot keep its snapshot removes the older one, so `since` is null rather than an earlier send. The commit holds the working tree as it was (ignored files left out) and the names of the files that were dirty (at most 200, and 96 KiB of them). `review.list` reports it as `since {begin, at_ms}` for `changes.get {begin}`. `sent_roots` records, for each checkout that may have one (at most 256), its root, the repository that holds the ref and the commit; an entry is written before the ref. The ref is removed with the checkout's last comment, by `worktree.remove` and by `privacy.delete` of `review_comments`, through that repository, so also after the worktree was removed with git itself. A ref that cannot be removed (for example while another process holds its lock) keeps its entry and is listed in `privacy.delete`'s problems until a later call removes it; a repository that is wholly gone drops its entry. git deletes the objects at its next garbage collection.

**Undo of one hunk.** `changes.revert_hunk {path, file, tree, base, hunk}` rewrites only that file in the working copy: the index, `HEAD` and branches are untouched. The file must hold exactly the bytes of `tree` (`stale` otherwise), the diff must have it as changed content only, and the result is spliced from the raw blobs, so line endings and a missing final newline stay. A `pre-undo` checkpoint is taken and compared with the file first, and the new content is written beside the file and renamed over it. The reply's `undo` puts the file back (`from` that checkpoint, `tree` after the undo) and is refused once the file changed again. Refused with `unsupported`, because it cannot be done exactly: added, deleted, renamed or retyped files, mode changes, binary files, files over 8 MiB, symbolic links, extra hard links, another owner or set-id bits, `filter`, `ident` or `working-tree-encoding` attributes, and line endings git converts. The rename does not carry extended attributes or ACLs over, and a program that writes the file between the last check and the rename loses that write. It needs the `approve` scope, which no token or agent holds, and `allow_active` while an agent is working in the checkout.

**Who holds a file.** `packs/store_files.rs` opens all six together (the split below is atomic over all of them) and gives each pack its own file with its type. Core keeps `core.json`, and reaches the other five only as files to save, retry, freeze, report and roll back; that work and its order do not depend on whether a pack is on.

A file body is `{"version", "store_id", "shared", "local", ...}`. `shared` is what a person could carry to another machine; `local` is what only means something here (absolute paths, local ids, records, run times); `store_id` is a stable random id that stays with the file. Nothing syncs. Keys this build does not know are kept and written back (inside `shared`, or at the top of the file), so a build that lacks a field does not drop it. Nested structs still ignore unknown keys inside a field.

**Split on upgrade.** The first start that finds the single file (schema 0 or 1) keeps its exact bytes as `more/more.json.pre-split`, writes and syncs all six files, and only then rewrites `more/more.json` as a marker with schema 2. An older build reads schema 2 as a newer store and leaves everything alone: it opens read-only and cannot change these settings until you upgrade again or roll back. A crash before the marker leaves the old file authoritative and the next start splits again. Unknown top-level keys of the old file go to `core.json`.

**Rollback.** `state.rollback {store:"more"}` freezes every owner file, puts `more.json.pre-split` back as `more.json` and sets the owner files aside as `<file>.rolled-back-*`. Restart with the older build, or with this one (it splits again). Changes made after the split are lost by a rollback; the set-aside files keep them for reading by hand. A store created by a build with the split has no pre-split copy, and rollback reports `not_found`. The pre-split copy, like the other set-aside and backup copies, is kept for `state.backup_days` days (default 90) and then removed by the hourly sweep; set `state.backup_days` to 0 to keep it until you remove it yourself, and `privacy.delete` removes a store's other copies at once (this pre-split copy goes only by age).

**Failed writes.** Every file is written atomically (temp file, sync, rename, directory sync). If the disk refuses a write (full disk, read-only directory), memory keeps the change, the reply of the action carries `persisted:false` and `persist_error` (an error kind), `core.health` lists `{store:"more"}` under `write_failures`, and the save-retry timer and shutdown write the file again.

Tests: `tests/more_split.rs`, `runtime/f19_state_tests.rs`.
