# Core notes: SCRIPT-008..029 completion (branch finish-fr-b)

- **Manifest (013):** `platforms`, `min_core`, `permissions` (declared set must cover what the manifest uses), `state_version`/`migrate`; `events`/`entrypoints` accepted as aliases of `hooks`/`panes`. A platform or core mismatch is `incompatible`.
- **Hooks (017):** per plugin: 2 in flight, 30 starts per 10 s, pause 30 s after 5 consecutive failures; 8 in flight overall. Excess is dropped (never queued) and logged once per window. A plugin never receives `plugin.*` events about itself.
- **State (018):** `.seyal-state-version` in the 0700 state dir; activation runs `migrate` (approved code only) when stored < declared, refuses a downgrade, stays inactive on failure. `plugin.cleanup {name, confirm}` deletes state of an unlinked plugin.
- **MCP (015):** `tools/list` appends active plugin actions (from `actions.list`); a plugin never shadows a built-in tool.
- **Tape (022):** `set`, `${VAR}` (caller values win, literal text, `\$` escape), `include` only from the call's `includes` map (3 deep, cycles refused).
- **Export (024):** `pane.capture` `svg` (real escaped text) and `png` (base64; built-in 5x7 ASCII font, other characters drawn as boxes; 8 Mpx cap).
- **Capture logs (025):** `redact:true` masks per line (best effort); `capture.prune` and `retention` act only on files `capture.start` recorded in the directory's `.seyal-captures` index.
- **SCRIPT-020 signatures, evaluated:** no asymmetric-signature crate is in Cargo.lock (only `sha2`); adding one for a local, offline index is not justified. Trust stays hash pinning with the out-of-band index hash as root. A network marketplace needs transport and a key policy first.
