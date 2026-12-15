# Agent Auto-Detection Design

**Problem:** Panes running known agent processes should automatically become agent records without explicit `agent.start` calls.

**Solution:** Supervisor tick in service thread reads process tree per session, matches foreground process against manifest (process_names + identify strings). On match: create observed agent record (source=observed, name=kind+short_id, session/pane linked), emit `agent.detected` event. On process death: remove record, emit `agent.removed`. Agents started via `agent.start` never duplicated (match by session). Hook reports upgrade record state; `parent` from process tree or reports. Setting: `agents.autodetect` (default true), `agents.detect_interval_ms` (default 1000, 0=off). One ps snapshot per tick (all sessions), not per-session. Manifest-driven: no hardcoded names.
