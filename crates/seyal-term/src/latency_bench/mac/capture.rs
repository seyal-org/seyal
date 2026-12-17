//! ScreenCaptureKit capture of exactly one window, reduced to numbers inside the frame callback.
//!
//! Scope: the content filter is `desktopIndependentWindow` for a single window id found from
//! its owner's pid; no display, other window, audio, microphone or camera is requested. A frame
//! is read in memory, reduced to a changed-pixel count for a small rectangle plus its capture
//! timestamp, and dropped. Nothing is written to disk here.

use std::{
    io,
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchQueueAttr};
use objc2::{
    AnyThread, DefinedClass, define_class, msg_send,
    rc::Retained,
    runtime::{NSObject, ProtocolObject},
};
use objc2_core_media::{CMSampleBuffer, CMTime, CMTimeFlags};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
    CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth,
    CVPixelBufferIsPlanar, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferUnlockBaseAddress, kCVReturnSuccess,
};
use objc2_foundation::{NSError, NSObjectProtocol};
use objc2_screen_capture_kit::{
    SCContentFilter, SCShareableContent, SCStream, SCStreamConfiguration, SCStreamOutput,
    SCStreamOutputType, SCWindow,
};

use super::cm_time_ns;
use crate::diff::{self, Frame, Rect, Sample};

/// `BGRA` as a FourCC: the pixel format requested from the stream.
const PIXEL_FORMAT_BGRA: u32 = 0x4247_5241;
/// Frames kept per capture; a trial lasts well under a second, so this is a safety bound.
const MAX_SAMPLES: usize = 4096;
const CALL_TIMEOUT: Duration = Duration::from_secs(10);

/// A window found by its owner's pid, with its size in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct WindowInfo {
    pub(crate) id: u32,
    pub(crate) width_pt: usize,
    pub(crate) height_pt: usize,
}

/// An in-memory copy of one full frame (probe only; never written to disk by this module).
#[derive(Debug, Clone)]
pub(crate) struct OwnedFrame {
    pub(crate) data: Vec<u8>,
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) stride: usize,
}

impl OwnedFrame {
    pub(crate) fn view(&self) -> Frame<'_> {
        Frame {
            data: &self.data,
            width: self.width,
            height: self.height,
            stride: self.stride,
        }
    }
}

/// What each frame is reduced to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Watch {
    /// Counted only (frames seen); no pixels read beyond the optional full copy.
    #[default]
    Off,
    /// The whole frame (the calibration window, which shows nothing but a flat colour).
    Whole,
    /// A rectangle in frame pixels (the cursor cell neighbourhood in the Seyal window).
    Region(Rect),
}

#[derive(Default)]
struct Inner {
    watch: Watch,
    threshold: u16,
    reference: Option<Vec<u8>>,
    latest_region: Option<Vec<u8>>,
    keep_full: bool,
    latest_full: Option<OwnedFrame>,
    samples: Vec<Sample>,
    frames: u64,
}

/// State shared between the capture callback (a dispatch queue) and the measuring thread.
#[derive(Clone, Default)]
pub(crate) struct Shared(Arc<Mutex<Inner>>);

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Sets what each frame is reduced to, and the per-pixel difference threshold.
    pub(crate) fn watch(&self, watch: Watch, threshold: u16) {
        let mut inner = self.lock();
        inner.watch = watch;
        inner.threshold = threshold;
        inner.reference = None;
        inner.latest_region = None;
        inner.samples.clear();
    }

    /// Keeps a full copy of the latest frame in memory (the probe needs two).
    pub(crate) fn keep_full_frames(&self, keep: bool) {
        let mut inner = self.lock();
        inner.keep_full = keep;
        if !keep {
            inner.latest_full = None;
        }
    }

    /// Makes the latest frame's region the quiet reference and forgets earlier samples.
    /// False when no frame has arrived yet.
    pub(crate) fn rebase(&self) -> bool {
        let mut inner = self.lock();
        let Some(region) = inner.latest_region.clone() else {
            return false;
        };
        inner.reference = Some(region);
        inner.samples.clear();
        true
    }

    pub(crate) fn samples(&self) -> Vec<Sample> {
        self.lock().samples.clone()
    }

    pub(crate) fn latest_full(&self) -> Option<OwnedFrame> {
        self.lock().latest_full.clone()
    }

    pub(crate) fn frames_seen(&self) -> u64 {
        self.lock().frames
    }

    fn accept(&self, pts_ns: u64, frame: &Frame) {
        let mut inner = self.lock();
        inner.frames += 1;
        if inner.keep_full {
            inner.latest_full = Some(OwnedFrame {
                data: frame.data.to_vec(),
                width: frame.width,
                height: frame.height,
                stride: frame.stride,
            });
        }
        let rect = match inner.watch {
            Watch::Off => return,
            Watch::Whole => Rect {
                x: 0,
                y: 0,
                w: frame.width,
                h: frame.height,
            },
            Watch::Region(rect) => rect,
        };
        let Some(region) = diff::extract_region(frame, &rect) else {
            return;
        };
        if let Some(reference) = &inner.reference {
            let changed =
                diff::changed_pixels(reference, frame, &rect, inner.threshold).unwrap_or(0);
            if inner.samples.len() < MAX_SAMPLES {
                inner.samples.push(Sample { pts_ns, changed });
            }
        }
        inner.latest_region = Some(region);
    }
}

/// Pixel memory of a locked buffer, unlocked on drop.
struct Locked<'a> {
    buffer: &'a CVPixelBuffer,
}

impl<'a> Locked<'a> {
    fn new(buffer: &'a CVPixelBuffer) -> Option<Self> {
        // SAFETY: `buffer` is a live pixel buffer for the whole lifetime `'a`; locking it is
        // required before reading its base address, and it is unlocked in `Drop`.
        let status =
            unsafe { CVPixelBufferLockBaseAddress(buffer, CVPixelBufferLockFlags::ReadOnly) };
        (status == kCVReturnSuccess).then_some(Locked { buffer })
    }

    /// The locked pixels as a frame view.
    fn frame(&self) -> Option<Frame<'_>> {
        let width = CVPixelBufferGetWidth(self.buffer);
        let height = CVPixelBufferGetHeight(self.buffer);
        let stride = CVPixelBufferGetBytesPerRow(self.buffer);
        // Only packed 32-bit BGRA is read: anything else would be misinterpreted as colour data.
        if CVPixelBufferGetPixelFormatType(self.buffer) != PIXEL_FORMAT_BGRA
            || CVPixelBufferIsPlanar(self.buffer)
            || stride < width.saturating_mul(4)
        {
            return None;
        }
        let base = CVPixelBufferGetBaseAddress(self.buffer);
        if base.is_null() || height == 0 {
            return None;
        }
        let len = stride.checked_mul(height)?;
        // SAFETY: the buffer is locked, so `base` addresses `stride * height` readable bytes
        // that stay valid and unchanged until the lock is released in `Drop`; the slice cannot
        // outlive `self`, which owns the lock.
        let data = unsafe { std::slice::from_raw_parts(base.cast::<u8>(), len) };
        let frame = Frame {
            data,
            width,
            height,
            stride,
        };
        frame.is_consistent().then_some(frame)
    }
}

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        // SAFETY: paired with the successful lock in `new`, with the same flags.
        unsafe { CVPixelBufferUnlockBaseAddress(self.buffer, CVPixelBufferLockFlags::ReadOnly) };
    }
}

fn presentation_ns(time: CMTime) -> Option<u64> {
    time.flags
        .contains(CMTimeFlags::Valid)
        .then(|| cm_time_ns(time.value, time.timescale))
}

struct Ivars {
    shared: Shared,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; the class has no Drop and only
    // reads/writes `Shared`, which is internally synchronised.
    #[unsafe(super(NSObject))]
    #[thread_kind = AnyThread]
    #[name = "SeyalLatencyBenchFrameSink"]
    #[ivars = Ivars]
    struct FrameSink;

    unsafe impl NSObjectProtocol for FrameSink {}

    // SAFETY: the method signature matches `-stream:didOutputSampleBuffer:ofType:`.
    unsafe impl SCStreamOutput for FrameSink {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn stream_did_output(
            &self,
            _stream: &SCStream,
            sample_buffer: &CMSampleBuffer,
            kind: SCStreamOutputType,
        ) {
            if kind != SCStreamOutputType::Screen {
                return;
            }
            // SAFETY: `sample_buffer` is valid for the duration of this callback; both getters
            // only read it. A status-only (idle) buffer has no image, which is `None` here.
            let (image, time) = unsafe {
                (
                    sample_buffer.image_buffer(),
                    sample_buffer.presentation_time_stamp(),
                )
            };
            let (Some(image), Some(pts_ns)) = (image, presentation_ns(time)) else {
                return;
            };
            if let Some(locked) = Locked::new(&image)
                && let Some(frame) = locked.frame()
            {
                self.ivars().shared.accept(pts_ns, &frame);
            }
        }
    }
);

impl FrameSink {
    fn new(shared: Shared) -> Retained<Self> {
        let this = Self::alloc().set_ivars(Ivars { shared });
        // SAFETY: `init` on an NSObject subclass allocated and initialised above.
        unsafe { msg_send![super(this), init] }
    }
}

fn describe(error: *mut NSError) -> String {
    if error.is_null() {
        return "unknown error".to_string();
    }
    // SAFETY: the system passes a valid NSError for the duration of the completion handler.
    unsafe { (*error).localizedDescription().to_string() }
}

/// Finds the largest on-screen window owned by `pid`. Needs the Screen Recording grant.
pub(crate) fn find_window(pid: i32) -> io::Result<Option<(WindowInfo, Retained<SCWindow>)>> {
    let (tx, rx) = mpsc::channel::<Result<usize, String>>();
    let block = RcBlock::new(
        move |content: *mut SCShareableContent, error: *mut NSError| {
            let result = if content.is_null() {
                Err(describe(error))
            } else {
                // SAFETY: a non-null `content` is a valid object for this callback. Retaining it and
                // turning it into a raw address transfers one reference to the receiver below,
                // which reconstructs it with `Retained::from_raw` exactly once.
                unsafe { Retained::retain(content) }
                    .map(|object| Retained::into_raw(object) as usize)
                    .ok_or_else(|| "could not retain the shareable content".to_string())
            };
            let _ = tx.send(result);
        },
    );
    // SAFETY: the block matches the handler signature and is kept alive by the system until it
    // runs; the call has no other preconditions.
    unsafe { SCShareableContent::getShareableContentWithCompletionHandler(&block) };
    let address = rx
        .recv_timeout(CALL_TIMEOUT)
        .map_err(|_| io::Error::other("timed out listing shareable windows"))?
        .map_err(io::Error::other)?;
    // SAFETY: `address` came from `Retained::into_raw` in the handler above and is turned back
    // into its single owner here. The window and application objects read below are retained
    // by `windows`, which stays alive for the whole block.
    unsafe {
        let content = Retained::from_raw(address as *mut SCShareableContent)
            .ok_or_else(|| io::Error::other("no shareable content"))?;
        let windows = content.windows();
        let mut best: Option<(WindowInfo, Retained<SCWindow>)> = None;
        for index in 0..windows.count() {
            let window = windows.objectAtIndex(index);
            let owner = window.owningApplication().map(|app| app.processID());
            if owner != Some(pid) || !window.isOnScreen() {
                continue;
            }
            let frame = window.frame();
            let info = WindowInfo {
                id: window.windowID(),
                width_pt: frame.size.width.max(0.0) as usize,
                height_pt: frame.size.height.max(0.0) as usize,
            };
            if best
                .as_ref()
                .is_none_or(|(b, _)| info.width_pt * info.height_pt > b.width_pt * b.height_pt)
            {
                best = Some((info, window));
            }
        }
        Ok(best)
    }
}

/// A running capture of one window. Stop it with `stop`; dropping without stopping leaves the
/// stream to be torn down by the system when the process exits.
pub(crate) struct Capture {
    stream: Retained<SCStream>,
    _sink: Retained<FrameSink>,
}

impl Capture {
    /// Starts capturing `window` at its pixel size, feeding `shared`.
    pub(crate) fn start(window: &Retained<SCWindow>, shared: &Shared) -> io::Result<Capture> {
        let sink = FrameSink::new(shared.clone());
        let queue = DispatchQueue::new("seyal-latency-bench.frames", DispatchQueueAttr::SERIAL);
        // SAFETY: plain construction and configuration of ScreenCaptureKit objects on the
        // calling thread; `window` is a live SCWindow and the sink outlives the stream (it is
        // stored in the returned `Capture`). Audio, microphone and cursor capture stay off.
        let stream = unsafe {
            let filter =
                SCContentFilter::initWithDesktopIndependentWindow(SCContentFilter::alloc(), window);
            let scale = f64::from(filter.pointPixelScale());
            let rect = filter.contentRect();
            let config = SCStreamConfiguration::new();
            config.setWidth((rect.size.width * scale).ceil() as usize);
            config.setHeight((rect.size.height * scale).ceil() as usize);
            config.setPixelFormat(PIXEL_FORMAT_BGRA);
            config.setShowsCursor(false);
            config.setCapturesAudio(false);
            config.setCaptureMicrophone(false);
            config.setMinimumFrameInterval(CMTime {
                value: 1,
                timescale: 240,
                flags: CMTimeFlags::Valid,
                epoch: 0,
            });
            config.setQueueDepth(5);
            let stream = SCStream::initWithFilter_configuration_delegate(
                SCStream::alloc(),
                &filter,
                &config,
                None,
            );
            stream
                .addStreamOutput_type_sampleHandlerQueue_error(
                    ProtocolObject::from_ref(&*sink),
                    SCStreamOutputType::Screen,
                    Some(&queue),
                )
                .map_err(|e| io::Error::other(e.localizedDescription().to_string()))?;
            stream
        };
        let (tx, rx) = mpsc::channel();
        let done = RcBlock::new(move |error: *mut NSError| {
            let _ = tx.send(if error.is_null() {
                None
            } else {
                Some(describe(error))
            });
        });
        // SAFETY: the block matches the handler signature; the stream is fully configured.
        unsafe { stream.startCaptureWithCompletionHandler(Some(&done)) };
        match rx.recv_timeout(CALL_TIMEOUT) {
            Ok(None) => Ok(Capture {
                stream,
                _sink: sink,
            }),
            Ok(Some(why)) => Err(io::Error::other(format!("capture did not start: {why}"))),
            Err(_) => Err(io::Error::other("timed out starting the capture")),
        }
    }

    /// Stops the stream and waits for it to stop.
    pub(crate) fn stop(self) -> io::Result<()> {
        let (tx, rx) = mpsc::channel();
        let done = RcBlock::new(move |error: *mut NSError| {
            let _ = tx.send(if error.is_null() {
                None
            } else {
                Some(describe(error))
            });
        });
        // SAFETY: the block matches the handler signature; the stream was started by `start`.
        unsafe { self.stream.stopCaptureWithCompletionHandler(Some(&done)) };
        match rx.recv_timeout(CALL_TIMEOUT) {
            Ok(None) => Ok(()),
            Ok(Some(why)) => Err(io::Error::other(format!("capture did not stop: {why}"))),
            Err(_) => Err(io::Error::other("timed out stopping the capture")),
        }
    }
}
