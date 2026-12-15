# Task: seyal-term uses the new core actions; boundary cleanup (M03/M04/M11) — owner: codex, worktree worktrees/term-wire, branch term-wire
You own crates/seyal-term/. Read AGENTS.md and ADR-0002. Core now has many actions (run `seyalctl skill` or read ACTIONS in crates/seyal-core/src/runtime.rs).
1. Replace terminal-only logic with core actions: directional focus -> pane.focus_directional, tab/workspace switching -> tab.navigate/workspace.activate(_slot),
   resize -> pane.resize_cells/percent, balance, swap/move/reorder, rotate split, master-stack/columns/free_float/snap layouts, close variants with
   the required confirm flag (prompt), undo close (pane.reopen), titles, templates, multifocus + broadcast, quick slots 1-9. Provide default keybindings for
   each (document in docs/term-keys.md, <= 60 lines) and make sure every one is also reachable from the palette.
2. Boundary: Term must not read Core's internal `layout::Model` type or choose Core's state-file path. Use layout.get/layout.rects JSON and let Runtime::new pick
   its default state location (add a tiny `Runtime::with_default_state()` in core if missing). Keep Runtime::session() for in-process rendering only
   (documented interim until the client protocol streams screens).
3. Copy mode: drive the core copy-mode actions (cursor move/select/yank) from the keyboard with a visible mode indicator; paste warning prompt when
   session.paste returns needs_confirm; show bell as a brief window-title/dock indicator; hyperlinks open on Cmd/Ctrl-click (open via system opener, only http/https/file).
4. Keep PTY throughput >= 70 MiB/s, frame CPU < 4 ms, idle CPU ~0 (--bench). Pure tests for key->action mapping. No other products' names in code.
Commit small; final note <= 10 lines.
