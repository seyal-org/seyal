# Performance Instrumentation Design

## Budget
- Target: 60 Hz (16.6 ms per frame)
- ProMotion devices: 120 Hz (8.3 ms per frame)

## Measurements

**Per-frame breakdown** (CPU time only, milliseconds):
- `sync()`: RPC calls to fetch screen state from seyal-core
- `compose()`: Layout calculations, dirty-row tracking, cluster hashing
- `shape()`: Glyph shaping (cosmic-text), atlas uploads, procedural glyphs
- `encode()`: Command buffer creation, draw calls
- `present()`: wgpu submit + queue.present() wait

**Aggregate metrics**:
- `frames/sec`: presentation rate (inverse of frame time)
- `input_latency_ms`: time from key press to present (or wheel event to scroll visible)
- `rpc_per_frame`: count of calls to `rt.call()` or similar per frame
- `wake_reason`: what triggered the frame (input, blink, panel, animation, etc.)

## Implementation
- Off-by-default: environment variable `SEYAL_PERF=1` or settings.json `ui.perf_enabled`
- Action `ui.perf` returns rolling 60-frame stats (min/max/avg for each phase, frames/sec, wake reason histogram)
- Lightweight: minimal allocations, `Instant::now()` + rolling buffers
- Respect `SEYAL_DEBUG_FRAMES` for verbose per-frame output
