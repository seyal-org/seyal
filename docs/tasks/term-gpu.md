# Task: seyal-term GPU renderer (M01) — owner: codex, worktree worktrees/term-gpu, branch term-gpu

Read AGENTS.md and docs/adr/0001-renderer.md first. You own `crates/seyal-term/` only. Do not edit seyal-core
(report needed core changes in your final note). Do not name other terminals/products in code.

Build a native terminal window:
1. winit window + wgpu (Metal/Vulkan). Instanced cell pipeline (bg + glyph quads), glyph atlas
   (grayscale + color emoji), fonts via fontdb, shaping via cosmic-text (ligatures optional/configurable),
   HiDPI, cursor shapes/blink, underline/strike/bold/italic, wide cells, selection highlight.
2. Change-driven: redraw only when `Session::generation()` changes, cursor blinks, or an animation runs.
   Idle = zero frames. Upload only changed rows (damage by row compare is fine).
3. Wire to `seyal_core::session::Session` (spawn user's shell): winit keys -> `KeyPress` (see core
   engine::api; main's mapping reference: `git show main:crates/app-gpui/src/keys.rs`), IME/text, paste,
   mouse (to engine when program wants it, else selection), wheel scroll, clipboard (arboard or similar),
   resize -> `Session::resize` with cell size from font metrics, window close -> drop Session.
4. `seyal-term --bench` mode (headless-friendly counters ok): prints startup time, frame CPU/GPU time
   for a 200x60 full redraw, adapter name/backend/device_type (to prove hardware GPU), and throughput
   while running `yes | head -c 200000000`. No fabricated numbers.
5. Targeted tests for key mapping and atlas/damage logic. Keep deps minimal; list each new dependency
   and its license in your final note.
Commit on branch term-gpu in small commits. Run: `cd crates/seyal-term && cargo build --release` (core needs
`sh ../seyal-core/scripts/with-zig.sh`). Final note: <=20 lines: what works, what doesn't, bench output.
