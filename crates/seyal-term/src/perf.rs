//! Opt-in frame timer (`SEYAL_PERF`), with per-frame output under `SEYAL_DEBUG_FRAMES`.

use std::time::Instant;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FrameTimings {
    pub sync_ms: f32,
    pub encode_ms: f32,
    pub present_ms: f32,
}

impl FrameTimings {
    pub(crate) fn total_ms(&self) -> f32 {
        self.sync_ms + self.encode_ms + self.present_ms
    }
}

pub(crate) struct FrameProfiler {
    enabled: bool,
    current_frame: FrameTimings,
    sync_start: Option<Instant>,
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
            current_frame: FrameTimings::default(),
            sync_start: None,
            encode_start: None,
            present_start: None,
        }
    }

    pub(crate) fn frame_begin(&mut self) {
        self.current_frame = FrameTimings::default();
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

    pub(crate) fn frame_end(&mut self) {
        if self.enabled {
            self.debug_frame();
        }
    }

    pub(crate) fn debug_frame(&self) {
        if std::env::var_os("SEYAL_DEBUG_FRAMES").is_some() {
            eprintln!(
                "[frame] {:.1}ms (sync:{:.1}ms encode:{:.1}ms present:{:.1}ms)",
                self.current_frame.total_ms(),
                self.current_frame.sync_ms,
                self.current_frame.encode_ms,
                self.current_frame.present_ms,
            );
        }
    }
}
