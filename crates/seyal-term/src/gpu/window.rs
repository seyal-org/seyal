use super::*;
use crate::perf::FrameProfiler;

pub(crate) struct WindowGpu {
    pub painter: GpuPainter,
    pub(super) surface: wgpu::Surface<'static>,
    pub(super) instance: wgpu::Instance,
    pub(super) config: wgpu::SurfaceConfiguration,
    pub adapter_info: wgpu::AdapterInfo,
    pub hardware_adapter: bool,
    pub(super) presented_shell_content: bool,
    pub(super) blitter: wgpu::util::TextureBlitter,
    pub(super) last_frame: Option<FrameTexture>,
}

impl WindowGpu {
    pub(crate) async fn new(window: Arc<Window>) -> Result<Self, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let surface = instance
            .create_surface(window.clone())
            .map_err(|e| e.to_string())?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
                apply_limit_buckets: false,
            })
            .await
            .map_err(|e| e.to_string())?;
        let adapter_info = adapter.get_info();
        let hardware_adapter = !matches!(
            adapter_info.device_type,
            wgpu::DeviceType::Cpu | wgpu::DeviceType::Other
        );
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("seyal terminal GPU"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
                experimental_features: wgpu::ExperimentalFeatures::disabled(),
                memory_hints: wgpu::MemoryHints::Performance,
                trace: wgpu::Trace::Off,
            })
            .await
            .map_err(|e| e.to_string())?;
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .ok_or("surface has no supported format")?;
        let formats = surface.get_capabilities(&adapter).formats;
        config.format = [
            wgpu::TextureFormat::Bgra8UnormSrgb,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            wgpu::TextureFormat::Bgra8Unorm,
            wgpu::TextureFormat::Rgba8Unorm,
        ]
        .into_iter()
        .find(|format| formats.contains(format))
        .ok_or("surface has no 8-bit RGBA or BGRA format")?;
        surface.configure(&device, &config);
        let blitter = wgpu::util::TextureBlitter::new(&device, config.format);
        let painter = GpuPainter::new(device, queue, config.format.add_srgb_suffix());
        Ok(Self {
            painter,
            instance,
            surface,
            config,
            adapter_info,
            hardware_adapter,
            presented_shell_content: false,
            blitter,
            last_frame: None,
        })
    }

    pub(crate) fn resize(&mut self, width: u32, height: u32, scale: f32) -> (f32, f32) {
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(self.painter.device(), &self.config);
        self.painter.resize_viewport(width, height, scale)
    }

    pub(crate) fn readback_last_frame(&self) -> Result<FrameReadback, String> {
        self.last_frame
            .as_ref()
            .ok_or("window has not presented a frame")?
            .readback(&self.painter.device, &self.painter.queue)
    }

    pub(crate) fn draw_animated(
        &mut self,
        window: &Arc<Window>,
        screen: &Screen,
        blink_visible: bool,
        animation: FrameAnimation,
        profiler: &mut FrameProfiler,
    ) -> Result<bool, String> {
        let drawn = crate::trace::enabled().then(std::time::Instant::now);
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            wgpu::CurrentSurfaceTexture::Lost => {
                self.surface = self
                    .instance
                    .create_surface(window.clone())
                    .map_err(|e| e.to_string())?;
                self.surface.configure(self.painter.device(), &self.config);
                window.request_redraw();
                return Ok(false);
            }
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(self.painter.device(), &self.config);
                window.request_redraw();
                return Ok(false);
            }
            wgpu::CurrentSurfaceTexture::Timeout => {
                window.request_redraw();
                return Ok(false);
            }
            wgpu::CurrentSurfaceTexture::Occluded => {
                crate::trace::mark("surface_occluded");
                if std::env::var_os("SEYAL_DEBUG_FRAMES").is_some() {
                    eprintln!("frame skipped: surface occluded");
                }
                // Uploads queued for this frame and buffers the scene replaced are only released
                // when the queue is submitted or polled, and an occluded window draws nothing:
                // without this a covered window grew by tens of MiB for every pane opened.
                self.painter.queue.submit(std::iter::empty());
                let _ = self.painter.device().poll(wgpu::PollType::Poll);
                return Ok(false);
            }
            status => return Err(format!("surface unavailable: {status:?}")),
        };
        let view = frame.texture.create_view(&Default::default());
        let size = (self.config.width, self.config.height);
        let replacement = if self
            .last_frame
            .as_ref()
            .is_none_or(|texture| texture.size != size)
        {
            Some(FrameTexture::new(
                &self.painter,
                size,
                !self.config.format.is_srgb(),
            ))
        } else {
            None
        };
        // A replacement exists whenever there is no usable last frame, so one of the two is set.
        let Some(target) = replacement.as_ref().or(self.last_frame.as_ref()) else {
            return Err("no presentation target".into());
        };
        profiler.encode_begin();
        self.painter.render_animated(
            &target.view,
            Some((
                &self.blitter,
                target.encoded_view.as_ref().unwrap_or(&target.view),
                &view,
            )),
            screen,
            blink_visible,
            animation,
        )?;
        profiler.encode_end();
        profiler.present_begin();
        self.painter.queue().present(frame);
        profiler.present_end();
        if let Some(drawn) = drawn {
            crate::trace::frame_presented(drawn);
        }
        if replacement.is_some() {
            self.last_frame = replacement;
        }
        if !self.presented_shell_content
            && screen
                .rows
                .iter()
                .flatten()
                .any(|cell| !cell.text.trim().is_empty())
        {
            eprintln!("terminal surface presented shell content");
            crate::trace::mark("first_shell_content");
            self.presented_shell_content = true;
        }
        window.set_title(if screen.title.is_empty() {
            seyal_client::channel::WINDOW_TITLE
        } else {
            &screen.title
        });
        Ok(true)
    }
}
