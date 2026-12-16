use super::backend::CallResult;
use super::gpu::FrameReadback;
use serde_json::{Value, json};
#[cfg(feature = "embedded")]
use seyal_core::runtime::{ActionSpec, Runtime};
use seyal_protocol::ErrorBody;
#[cfg(feature = "embedded")]
use std::time::Duration;
use std::{
    fs::{File, OpenOptions},
    io::BufWriter,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};
use winit::window::Window;

/// Remove only the socket this harness bound, including on a failed script.
#[cfg(feature = "embedded")]
pub(super) struct SnapshotSocket {
    pub path: PathBuf,
    metadata: std::fs::Metadata,
    private_dir: Option<PathBuf>,
}

#[cfg(feature = "embedded")]
impl SnapshotSocket {
    pub(crate) fn start(runtime: Arc<Runtime>) -> Result<Self, String> {
        Self::bind(runtime, std::env::var_os("SEYAL_SOCKET").map(PathBuf::from))
    }

    /// A socket in a private directory, whatever `SEYAL_SOCKET` says (that names the service's).
    pub(crate) fn start_private(runtime: Arc<Runtime>) -> Result<Self, String> {
        Self::bind(runtime, None)
    }

    fn bind(runtime: Arc<Runtime>, requested: Option<PathBuf>) -> Result<Self, String> {
        let private_dir = if requested.is_none() {
            let path = std::env::temp_dir().join(format!("seyal-frame-{}", std::process::id()));
            create_private_dir(&path)?;
            Some(path)
        } else {
            None
        };
        let path = match (requested, &private_dir) {
            (Some(path), _) => path,
            (None, Some(dir)) => dir.join("runtime.sock"),
            // A private directory is made exactly when no socket path was requested.
            (None, None) => return Err("no snapshot socket path".into()),
        };
        let server_path = path.clone();
        let (sender, ready) = mpsc::channel();
        std::thread::spawn(move || {
            if let Err(error) = seyal_core::server::serve_new(runtime, &server_path, || {
                let _ = sender.send(
                    std::fs::symlink_metadata(&server_path).map_err(|error| error.to_string()),
                );
            }) {
                let _ = sender.send(Err(error.to_string()));
            }
        });
        match ready
            .recv_timeout(Duration::from_secs(3))
            .map_err(|error| error.to_string())
            .and_then(|metadata| metadata)
        {
            Ok(metadata) => Ok(Self {
                path,
                metadata,
                private_dir,
            }),
            Err(message) => {
                if let Some(dir) = private_dir {
                    let _ = std::fs::remove_dir(dir);
                }
                Err(format!("snapshot client socket failed: {message}"))
            }
        }
    }
}

/// Make the 0700 directory named for this process. Drop removes it, but a killed or crashed
/// window cannot, and process ids are reused: the leftover then made a later window with the
/// same id exit at start ("File exists"). Ids are unique among live processes, so a directory
/// with this one's id is stale; reclaim it only if it is a real private directory.
#[cfg(feature = "embedded")]
fn create_private_dir(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    let make = || std::fs::DirBuilder::new().mode(0o700).create(path);
    match make() {
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let stale = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
            // The temp directory is sticky or per-user, so a directory other users planted cannot
            // be emptied by us; a private mode and a real directory is what Drop would have left.
            if !stale.is_dir() || stale.mode() & 0o077 != 0 {
                return Err(error.to_string());
            }
            for entry in std::fs::read_dir(path)
                .map_err(|e| e.to_string())?
                .flatten()
            {
                let kind = entry.file_type().map_err(|e| e.to_string())?;
                if kind.is_dir() {
                    return Err(format!("unexpected directory in {}", path.display()));
                }
                std::fs::remove_file(entry.path()).map_err(|e| e.to_string())?;
            }
            std::fs::remove_dir(path).map_err(|e| e.to_string())?;
            make().map_err(|e| e.to_string())
        }
        other => other.map_err(|error| error.to_string()),
    }
}

#[cfg(feature = "embedded")]
impl Drop for SnapshotSocket {
    fn drop(&mut self) {
        use std::os::unix::fs::MetadataExt;
        if std::fs::symlink_metadata(&self.path).is_ok_and(|metadata| {
            metadata.dev() == self.metadata.dev() && metadata.ino() == self.metadata.ino()
        }) {
            let _ = std::fs::remove_file(&self.path);
        }
        if let Some(dir) = &self.private_dir {
            let _ = std::fs::remove_dir(dir);
        }
    }
}

pub(super) struct ScreenshotRequest {
    path: PathBuf,
    reply: mpsc::SyncSender<CallResult>,
    busy: Busy,
}

struct Busy(Arc<AtomicBool>);

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn error(code: &str, message: impl Into<String>) -> ErrorBody {
    ErrorBody {
        code: code.into(),
        message: message.into(),
    }
}

#[cfg(feature = "embedded")]
pub(super) fn register_screenshot(
    runtime: &Runtime,
    dispatch: impl Fn(ScreenshotRequest) -> Result<(), ErrorBody> + Send + Sync + 'static,
) -> Result<(), ErrorBody> {
    let busy = Arc::new(AtomicBool::new(false));
    runtime.register_untargeted_action(
        ActionSpec {
            name: "ui.screenshot",
            description: "Save the terminal application's last presented frame to a new PNG and return window metadata.",
            scope: "read",
            params: "{path: string}",
        },
        move |params| {
            let path = params["path"].as_str()
                .filter(|text| text.len() <= 4096 && !text.contains('\0'))
                .map(PathBuf::from)
                .filter(|path| path.is_absolute() && path.file_name().is_some())
                .ok_or_else(|| error("invalid_params", "path must be an absolute file path"))?;
            if busy.swap(true, Ordering::AcqRel) {
                return Err(error("busy", "a screenshot is already in progress"));
            }
            let (reply, result) = mpsc::sync_channel(1);
            dispatch(ScreenshotRequest { path, reply, busy: Busy(busy.clone()) })?;
            result.recv_timeout(Duration::from_secs(12)).map_err(|failure| match failure {
                mpsc::RecvTimeoutError::Timeout => error("timeout", "screenshot timed out"),
                mpsc::RecvTimeoutError::Disconnected => error("unavailable", "screenshot worker stopped"),
            })?
        },
    )
}

impl ScreenshotRequest {
    /// The GPU copy is enqueued by the caller on the presentation thread. Mapping and
    /// encoding the independent staging buffer can run without blocking window input.
    pub(crate) fn complete(
        self,
        readback: Result<FrameReadback, String>,
        window: Value,
        source: &str,
    ) {
        let readback = match readback {
            Ok(frame) => frame,
            Err(message) => {
                let _ = self.reply.send(Err(error("unavailable", message)));
                return;
            }
        };
        let source = source.to_owned();
        let Self { path, reply, busy } = self;
        let _ = std::thread::Builder::new()
            .name("terminal-screenshot".into())
            .spawn(move || {
                let size = readback.size;
                let result = readback
                    .pixels()
                    .map_err(|message| error("gpu_readback", message))
                    .and_then(|pixels| write_new_png(&path, size, &pixels))
                    .map(|()| {
                        json!({
                            "path": path,
                            "size": {"width": size.0, "height": size.1},
                            "source": source,
                            "window": window,
                        })
                    });
                drop(busy);
                let _ = reply.send(result);
            });
    }
}

pub(super) fn window_metadata(window: &Window, occluded: bool) -> Value {
    let display = window.current_monitor().map(|monitor| {
        let primary = window
            .primary_monitor()
            .is_some_and(|primary| primary == monitor);
        let position = monitor.position();
        let size = monitor.size();
        json!({
            "name": monitor.name(),
            "primary": primary,
            "position": {"x": position.x, "y": position.y},
            "size": {"width": size.width, "height": size.height},
            "scale": monitor.scale_factor(),
        })
    });
    let position = window.outer_position().ok();
    let size = window.inner_size();
    json!({
        "display": display,
        "position": position.map(|p| json!({"x": p.x, "y": p.y})),
        "size": {"width": size.width, "height": size.height},
        "scale": window.scale_factor(),
        "focused": window.has_focus(),
        "occluded": occluded,
    })
}

fn write_new_png(path: &Path, size: (u32, u32), pixels: &[u8]) -> Result<(), ErrorBody> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path).map_err(|failure| {
        error(
            if failure.kind() == std::io::ErrorKind::AlreadyExists {
                "already_exists"
            } else {
                "io"
            },
            format!("could not create screenshot: {failure}"),
        )
    })?;
    encode_png(file, size, pixels, png::Compression::Fast).map_err(|message| error("io", message))
}

pub(super) fn write_snapshot(path: &str, readback: FrameReadback) -> Result<(), String> {
    let size = readback.size;
    let pixels = readback.pixels()?;
    let file = File::create(path).map_err(|e| e.to_string())?;
    encode_png(file, size, &pixels, png::Compression::High)
}

fn encode_png(
    file: File,
    size: (u32, u32),
    rgba: &[u8],
    compression: png::Compression,
) -> Result<(), String> {
    let mut encoder = png::Encoder::new(BufWriter::new(file), size.0, size.1);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(compression);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    let rgb: Vec<_> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|pixel| pixel[..3].iter().copied())
        .collect();
    writer.write_image_data(&rgb).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())
}

#[cfg(all(test, feature = "embedded"))]
mod stale_dir_tests {
    use super::create_private_dir;

    fn scratch(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("seyal-stale-test-{}-{name}", std::process::id()))
    }

    #[test]
    fn a_directory_left_by_a_killed_window_is_reclaimed() {
        let dir = scratch("reclaim");
        create_private_dir(&dir).expect("first");
        std::fs::write(dir.join("runtime.sock"), b"").expect("leftover");
        create_private_dir(&dir).expect("reclaimed");
        assert!(std::fs::read_dir(&dir).expect("dir").next().is_none());
        std::fs::remove_dir(&dir).expect("cleanup");
    }

    #[test]
    fn a_non_private_directory_is_left_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("shared");
        std::fs::create_dir(&dir).expect("make");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("mode");
        std::fs::write(dir.join("keep"), b"x").expect("file");
        assert!(create_private_dir(&dir).is_err());
        assert!(dir.join("keep").exists());
        std::fs::remove_file(dir.join("keep")).expect("rm");
        std::fs::remove_dir(&dir).expect("cleanup");
    }
}
