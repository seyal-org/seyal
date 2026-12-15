# core-more: remaining breadth (M05-M10)

The families live in their owning domains (`agents/`, `events/`, `persistence/`, `workspace/`, `security/`, `plugins/`, `work/`, `remote/`); `runtime/families.rs` holds their shared state and router, one file per family. Every action composes existing actions;
state is `more/more.json` (the state directory name is kept) under the state directory (atomic, owner-only). Evidence: `tests/more.rs`.

| Family (file) | Actions | IDs |
|---|---|---|
| restore | history.*, resume.* | STATE-003/005/006/007/024 |
| sched, script | job.match, background.summary, schedule.*, script.* | STATE-013/016/017, SCRIPT-009/010/011 |
| handoff | handoff.plan/snapshot/verify | STATE-009/025 (design only, ADR-0004) |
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
- Schedules run at ~0.5 s granularity; a non-read action runs only while its approval matches.
- Live handoff is not implemented (ADR-0004). No Lua (ADR-0003); block plugins deferred.
- Attribution lists candidates, never writers. Gates are not merge authority.
- Dispatch launches through `agent.start`; real providers and hosts other than local are untested.
- Isolation: macOS `sandbox-exec` (writes + network) verified here; Linux `unshare` path not run.
- Resource figures are `ps` samples; power report is one host, one moment.
- Remote: sshd config is generated, never applied; fetch/open uses the copy action, live ssh
  unverified (fake ssh in tests); no network transport, so no multi-user modes.
- Updates: design and offline checksum only; no network call exists.
