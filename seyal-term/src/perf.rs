// Partly wired profiler: only the frame timer is called today; the remaining hooks are staged for
// the next perf pass (see docs/design/perf.md).
#![allow(dead_code, reason = "profiler hooks staged for the next perf pass")]

use std::collections::VecDeque;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum WakeReason {
    Input,
    Blink,
    Animation,
    Panel,
    Drop,
    Other,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FrameTimings {
    pub sync_ms: f32,
    pub compose_ms: f32,
    pub shape_ms: f32,
    pub encode_ms: f32,
    pub present_ms: f32,
    pub rpc_count: u32,
}

impl FrameTimings {
    pub(crate) fn total_ms(&self) -> f32 {
        self.sync_ms + self.compose_ms + self.shape_ms + self.encode_ms + self.present_ms
    }
}

pub(crate) struct FrameProfiler {
    enabled: bool,
    frames: VecDeque<(FrameTimings, WakeReason)>,
    current_frame: FrameTimings,
    current_reason: WakeReason,
    frame_start: Instant,
    sync_start: Option<Instant>,
    compose_start: Option<Instant>,
    shape_start: Option<Instant>,
    encode_start: Option<Instant>,
    present_start: Option<Instant>,
}

impl FrameProfiler {
    pub(crate) fn new(enabled: bool) -> Self {
        if enabled {
            eprintln!("[perf] frame profiler enabled via SEYAL_PERF");
        }
        Self {
            enabled,
            frames: VecDeque::with_capacity(60),
            current_frame: FrameTimings::default(),
            current_reason: WakeReason::Other,
            frame_start: Instant::now(),
            sync_start: None,
            compose_start: None,
            shape_start: None,
            encode_start: None,
            present_start: None,
        }
    }

    pub(crate) fn frame_begin(&mut self, reason: WakeReason) {
        self.current_frame = FrameTimings::default();
        self.current_reason = reason;
        self.frame_start = Instant::now();
    }

    pub(crate) fn sync_begin(&mut self) {
        if self.enabled {
            self.sync_start = Some(Instant::now());
        }
    }

    pub(crate) fn sync_end(&mut self) {
        if self.enabled
            && let Some(start) = self.sync_start.take()
        {
            self.current_frame.sync_ms = start.elapsed().as_secs_f32() * 1000.0;
        }
    }

    pub(crate) fn compose_begin(&mut self) {
        if self.enabled {
            self.compose_start = Some(Instant::now());
        }
    }

    pub(crate) fn compose_end(&mut self) {
        if self.enabled
            && let Some(start) = self.compose_start.take()
        {
            self.current_frame.compose_ms = start.elapsed().as_secs_f32() * 1000.0;
        }
    }

    pub(crate) fn shape_begin(&mut self) {
        if self.enabled {
            self.shape_start = Some(Instant::now());
        }
    }

    pub(crate) fn shape_end(&mut self) {
        if self.enabled
            && let Some(start) = self.shape_start.take()
        {
            self.current_frame.shape_ms = start.elapsed().as_secs_f32() * 1000.0;
        }
    }

    pub(crate) fn encode_begin(&mut self) {
        if self.enabled {
            self.encode_start = Some(Instant::now());
        }
    }

    pub(crate) fn encode_end(&mut self) {
        if self.enabled
            && let Some(start) = self.encode_start.take()
        {
            self.current_frame.encode_ms = start.elapsed().as_secs_f32() * 1000.0;
        }
    }

    pub(crate) fn present_begin(&mut self) {
        if self.enabled {
            self.present_start = Some(Instant::now());
        }
    }

    pub(crate) fn present_end(&mut self) {
        if self.enabled
            && let Some(start) = self.present_start.take()
        {
            self.current_frame.present_ms = start.elapsed().as_secs_f32() * 1000.0;
        }
    }

    pub(crate) fn inc_rpc(&mut self) {
        self.current_frame.rpc_count += 1;
    }

    pub(crate) fn frame_end(&mut self) {
        if self.enabled {
            self.debug_frame();
            if self.frames.len() >= 60 {
                self.frames.pop_front();
            }
            self.frames
                .push_back((self.current_frame, self.current_reason));
        }
    }

    pub(crate) fn debug_frame(&self) {
        if std::env::var_os("SEYAL_DEBUG_FRAMES").is_some() {
            eprintln!(
                "[frame] {:?}: {:.1}ms (sync:{:.1}ms compose:{:.1}ms shape:{:.1}ms encode:{:.1}ms present:{:.1}ms) rpc:{}",
                self.current_reason,
                self.current_frame.total_ms(),
                self.current_frame.sync_ms,
                self.current_frame.compose_ms,
                self.current_frame.shape_ms,
                self.current_frame.encode_ms,
                self.current_frame.present_ms,
                self.current_frame.rpc_count
            );
        }
    }

    pub(crate) fn stats(&self) -> Option<PerfStats> {
        if self.frames.is_empty() {
            return None;
        }

        let mut sync_times = Vec::new();
        let mut compose_times = Vec::new();
        let mut shape_times = Vec::new();
        let mut encode_times = Vec::new();
        let mut present_times = Vec::new();
        let mut rpc_counts = Vec::new();
        let mut wake_reasons = std::collections::HashMap::new();

        for &(timing, reason) in &self.frames {
            if timing.sync_ms > 0.0 {
                sync_times.push(timing.sync_ms);
            }
            if timing.compose_ms > 0.0 {
                compose_times.push(timing.compose_ms);
            }
            if timing.shape_ms > 0.0 {
                shape_times.push(timing.shape_ms);
            }
            if timing.encode_ms > 0.0 {
                encode_times.push(timing.encode_ms);
            }
            if timing.present_ms > 0.0 {
                present_times.push(timing.present_ms);
            }
            rpc_counts.push(timing.rpc_count);
            *wake_reasons.entry(reason).or_insert(0) += 1;
        }

        Some(PerfStats {
            frame_count: self.frames.len(),
            fps: 60.0 / (self.frames.len() as f32 * 0.016667).max(0.001),
            sync: TimingStats::from_vec(&sync_times),
            compose: TimingStats::from_vec(&compose_times),
            shape: TimingStats::from_vec(&shape_times),
            encode: TimingStats::from_vec(&encode_times),
            present: TimingStats::from_vec(&present_times),
            rpc_avg: if rpc_counts.is_empty() {
                0.0
            } else {
                rpc_counts.iter().sum::<u32>() as f32 / rpc_counts.len() as f32
            },
            wake_reasons,
        })
    }
}

#[derive(Debug)]
pub(crate) struct TimingStats {
    pub min_ms: f32,
    pub max_ms: f32,
    pub avg_ms: f32,
}

impl TimingStats {
    fn from_vec(times: &[f32]) -> Self {
        if times.is_empty() {
            return Self {
                min_ms: 0.0,
                max_ms: 0.0,
                avg_ms: 0.0,
            };
        }
        let min = times.iter().copied().fold(f32::MAX, f32::min);
        let max = times.iter().copied().fold(f32::MIN, f32::max);
        let avg = times.iter().sum::<f32>() / times.len() as f32;
        Self {
            min_ms: min,
            max_ms: max,
            avg_ms: avg,
        }
    }
}

#[derive(Debug)]
pub(crate) struct PerfStats {
    pub frame_count: usize,
    pub fps: f32,
    pub sync: TimingStats,
    pub compose: TimingStats,
    pub shape: TimingStats,
    pub encode: TimingStats,
    pub present: TimingStats,
    pub rpc_avg: f32,
    pub wake_reasons: std::collections::HashMap<WakeReason, usize>,
}
