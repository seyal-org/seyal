use super::*;

/// The same render target supplies both presentation and screenshot pixels.
pub(crate) struct FrameTexture {
    pub(super) texture: wgpu::Texture,
    pub(super) view: wgpu::TextureView,
    pub(super) encoded_view: Option<wgpu::TextureView>,
    pub size: (u32, u32),
}

impl FrameTexture {
    pub(super) fn new(painter: &GpuPainter, size: (u32, u32), raw_surface: bool) -> Self {
        let raw_format = painter.format.remove_srgb_suffix();
        let texture = painter.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("retained terminal frame"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: painter.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: if raw_surface {
                std::slice::from_ref(&raw_format)
            } else {
                &[]
            },
        });
        let view = texture.create_view(&Default::default());
        // A raw surface copies the encoded bytes without another sRGB conversion.
        let encoded_view = raw_surface.then(|| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                format: Some(raw_format),
                ..Default::default()
            })
        });
        Self {
            texture,
            view,
            encoded_view,
            size,
        }
    }

    pub(crate) fn readback(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Result<FrameReadback, String> {
        let (width, height) = self.size;
        let row_bytes = width
            .checked_mul(4)
            .ok_or("screenshot dimensions overflow")?;
        let padded_row_bytes = row_bytes.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let byte_size = u64::from(padded_row_bytes) * u64::from(height);
        if byte_size > device.limits().max_buffer_size.min(128 * 1024 * 1024) {
            return Err("screenshot exceeds the 128 MiB readback limit".into());
        }
        let bgra = match self.texture.format() {
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb => true,
            wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb => false,
            _ => return Err("screenshot surface format is not 8-bit RGBA or BGRA".into()),
        };
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("terminal frame readback"),
            size: byte_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("terminal frame readback"),
        });
        encoder.copy_texture_to_buffer(
            self.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row_bytes),
                    rows_per_image: Some(height),
                },
            },
            self.texture.size(),
        );
        let submission = queue.submit([encoder.finish()]);
        Ok(FrameReadback {
            device: device.clone(),
            submission,
            buffer,
            size: self.size,
            row_bytes: row_bytes as usize,
            padded_row_bytes: padded_row_bytes as usize,
            bgra,
        })
    }
}

pub(crate) struct FrameReadback {
    pub(super) device: wgpu::Device,
    pub(super) submission: wgpu::SubmissionIndex,
    pub(super) buffer: wgpu::Buffer,
    pub size: (u32, u32),
    pub(super) row_bytes: usize,
    pub(super) padded_row_bytes: usize,
    pub(super) bgra: bool,
}

impl FrameReadback {
    pub(crate) fn pixels(self) -> Result<Vec<u8>, String> {
        let slice = self.buffer.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        let timeout = std::time::Duration::from_secs(5);
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(self.submission),
                timeout: Some(timeout),
            })
            .map_err(|e| e.to_string())?;
        rx.recv_timeout(timeout)
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        let mapped = slice.get_mapped_range().map_err(|e| e.to_string())?;
        let mut pixels = Vec::with_capacity(self.row_bytes * self.size.1 as usize);
        for row in mapped.chunks_exact(self.padded_row_bytes) {
            pixels.extend_from_slice(&row[..self.row_bytes]);
        }
        if self.bgra {
            for pixel in pixels.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
        }
        drop(mapped);
        self.buffer.unmap();
        Ok(pixels)
    }
}
