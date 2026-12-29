# ADR-0001: Terminal renderer — wgpu + winit, not GPUI

Status: accepted (revisit only on spike evidence below)

## Context
Goal: excellent native startup, latency, throughput and idle cost, measured against the qualified baseline (docs/performance.md).
Historical evaluation note: the former main-branch GPUI path (gpui =0.3.0, pre-1.0; not tested at terminal scale)
shapes text lines per style batch through a general UI text system and paints quads
(`app-gpui/src/element.rs`: `shape_line`, `paint_quad`). It is a retained UI toolkit, not a
cell-grid renderer; it ties Core-facing client code to the toolkit's release cadence and gives no control
over atlas, damage tracking, present mode or frame pacing. "Used on main" is not evidence it is good.

## Decision
`seyal-term` renders with **wgpu** (Metal on macOS, Vulkan on Linux) in a **winit** window:
- instanced cell pipeline: one instance per cell (bg, fg, glyph atlas UV, flags), single draw per layer;
- glyph atlas (grayscale + color emoji), fonts via fontdb, shaping/ligatures via cosmic-text (or swash+rustybuzz), raster cached;
- damage-tracked, change-driven frames; no repaint when idle; present-mode/frame pacing under our control;
- popovers, pickers and tiled panes drawn by the same renderer (no widget toolkit);
- accessibility via AccessKit; IME via winit.
Parser/screen: **libghostty-vt** (confirmed by owner).

## Gate (M01, first deliverable)
Spike measures on hardware GPU (M5 Pro, Metal; record adapter): 200x60 full redraw frame time,
`cat` of 100MB throughput, key-to-photon latency proxy, idle CPU/RAM, startup. Targets: no worse than
the qualified baseline on the same machine. Failing the gate is recorded, not hidden.

## Consequences
More renderer code to own, but predictable performance and no framework churn. The historical GPUI implementation informed input mapping and test expectations. It is not a dependency.
