//! Inline images (kitty graphics) as textured quads: lazily uploaded textures kept in a
//! byte-bounded LRU, drawn in two layers (under and over the text), each clipped to its pane.

use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use seyal_client::lru::SizedLru;
use seyal_protocol::screen::Image;

/// GPU memory the uploaded images may hold (RGBA bytes); a larger image is not shown.
pub(crate) const TEXTURE_CACHE_BYTES: usize = 128 << 20;

/// Which pixels of which image: the terminal, the program's id, and the generation of the pixels.
pub(crate) type ImageKey = (String, u32, u64);

/// One image to draw this frame, in physical pixels of the window.
#[derive(Clone)]
pub(crate) struct ImageDraw {
    pub key: ImageKey,
    /// Needed only while the image has no texture yet.
    pub pixels: Option<Arc<Image>>,
    /// Where the whole source rectangle lands: x, y, width, height.
    pub dst: [f32; 4],
    /// The part of the image shown, in image pixels: x, y, width, height.
    pub source: [u32; 4],
    /// Nothing is drawn outside this rectangle (the pane's text area): x, y, width, height.
    pub clip: [u32; 4],
    /// Over the text, not under it.
    pub above: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Instance {
    rect: [f32; 4],
    uv: [f32; 4],
}

struct Texture {
    bind_group: Arc<wgpu::BindGroup>,
    size: (u32, u32),
    // Kept so the GPU memory lives as long as the bind group; dropped on eviction.
    _texture: wgpu::Texture,
}

struct Queued {
    bind_group: Arc<wgpu::BindGroup>,
    clip: [u32; 4],
    above: bool,
}

pub(crate) struct ImagePainter {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    textures: SizedLru<ImageKey, Texture>,
    instances: wgpu::Buffer,
    capacity: usize,
    queued: Vec<Queued>,
    max_dimension: u32,
}

impl ImagePainter {
    pub(crate) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        view_layout: &wgpu::BindGroupLayout,
        cache_bytes: usize,
    ) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("inline image layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("inline image sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("inline image shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("inline image pipeline layout"),
            bind_group_layouts: &[Some(view_layout), Some(&layout)],
            immediate_size: 0,
        });
        let attributes = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("inline images"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Instance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &attributes,
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let instances = Self::buffer(device, 1);
        Self {
            pipeline,
            layout,
            sampler,
            textures: SizedLru::new(cache_bytes),
            instances,
            capacity: 1,
            queued: Vec::new(),
            max_dimension: device.limits().max_texture_dimension_2d,
        }
    }

    fn buffer(device: &wgpu::Device, count: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("inline image instances"),
            size: (count * std::mem::size_of::<Instance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    #[cfg(test)]
    fn limit_cache(&mut self, bytes: usize) {
        self.textures = SizedLru::new(bytes);
    }

    /// Whether the image is on the GPU already (so its pixels need not be fetched).
    pub(crate) fn has_texture(&mut self, key: &ImageKey) -> bool {
        self.textures.get(key).is_some()
    }

    /// Whether an image of this size can be shown at all.
    pub(crate) fn fits(&self, width: u32, height: u32) -> bool {
        width > 0
            && height > 0
            && width <= self.max_dimension
            && height <= self.max_dimension
            && width as usize * height as usize * 4 <= TEXTURE_CACHE_BYTES
    }

    #[cfg(test)]
    pub fn textures(&self) -> usize {
        self.textures.len()
    }

    #[cfg(test)]
    pub fn texture_bytes(&self) -> usize {
        self.textures.used()
    }

    /// Replaces the frame's images. Textures upload here when missing, older generations of the
    /// same image are freed, and the least recently drawn go when the cache is over its cap.
    pub(crate) fn set(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, draws: &[ImageDraw]) {
        self.queued.clear();
        let mut instances = Vec::with_capacity(draws.len());
        // Draw order: every `below` image, then every `above` one; z order inside is the order given.
        let mut ordered: Vec<(ImageDraw, Arc<wgpu::BindGroup>, (u32, u32))> = Vec::new();
        for draw in draws.iter().cloned() {
            if !self.textures.contains(&draw.key) {
                let Some(pixels) = draw.pixels.as_ref() else {
                    continue;
                };
                let Some(texture) = self.upload(device, queue, pixels) else {
                    continue;
                };
                let (session, id) = (&draw.key.0, draw.key.1);
                self.textures
                    .retain(|k| !(k.0 == *session && k.1 == id && k.2 != draw.key.2));
                let cost = texture.size.0 as usize * texture.size.1 as usize * 4;
                if !self.textures.insert(draw.key.clone(), texture, cost) {
                    continue;
                }
            }
            if let Some(t) = self.textures.get(&draw.key) {
                ordered.push((draw, Arc::clone(&t.bind_group), t.size));
            }
        }
        ordered.sort_by_key(|(d, ..)| d.above);
        for (draw, bind_group, (w, h)) in ordered {
            let [sx, sy, sw, sh] = draw.source;
            if sw == 0 || sh == 0 || draw.clip[2] == 0 || draw.clip[3] == 0 {
                continue;
            }
            let (w, h) = (w as f32, h as f32);
            instances.push(Instance {
                rect: draw.dst,
                uv: [
                    sx as f32 / w,
                    sy as f32 / h,
                    (sx + sw) as f32 / w,
                    (sy + sh) as f32 / h,
                ],
            });
            self.queued.push(Queued {
                bind_group,
                clip: draw.clip,
                above: draw.above,
            });
        }
        if instances.len() > self.capacity {
            self.capacity = instances.len().next_power_of_two();
            self.instances = Self::buffer(device, self.capacity);
        }
        if !instances.is_empty() {
            queue.write_buffer(&self.instances, 0, bytemuck::cast_slice(&instances));
        }
    }

    fn upload(&self, device: &wgpu::Device, queue: &wgpu::Queue, image: &Image) -> Option<Texture> {
        if !self.fits(image.width, image.height)
            || image.rgba.len() != image.width as usize * image.height as usize * 4
        {
            return None;
        }
        let size = wgpu::Extent3d {
            width: image.width,
            height: image.height,
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("inline image"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            texture.as_image_copy(),
            &image.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(image.width * 4),
                rows_per_image: Some(image.height),
            },
            size,
        );
        let view = texture.create_view(&Default::default());
        let bind_group = Arc::new(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("inline image"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        }));
        Some(Texture {
            bind_group,
            size: (image.width, image.height),
            _texture: texture,
        })
    }

    /// Draws the images of one layer. `target` bounds the scissor rectangles.
    pub(crate) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        view: &wgpu::BindGroup,
        above: bool,
        target: (u32, u32),
    ) {
        if !self.queued.iter().any(|q| q.above == above) {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, view, &[]);
        pass.set_vertex_buffer(0, self.instances.slice(..));
        for (i, q) in self
            .queued
            .iter()
            .enumerate()
            .filter(|(_, q)| q.above == above)
        {
            let [x, y, w, h] = q.clip;
            let (x, y) = (x.min(target.0), y.min(target.1));
            let (w, h) = (w.min(target.0 - x), h.min(target.1 - y));
            if w == 0 || h == 0 {
                continue;
            }
            pass.set_scissor_rect(x, y, w, h);
            pass.set_bind_group(1, &*q.bind_group, &[]);
            pass.draw(0..6, i as u32..i as u32 + 1);
        }
        pass.set_scissor_rect(0, 0, target.0, target.1);
    }
}

const SHADER: &str = r#"
struct View { size: vec4<f32>, timeline: vec4<f32> };
@group(0) @binding(0) var<uniform> view: View;
@group(1) @binding(0) var image: texture_2d<f32>;
@group(1) @binding(1) var image_sampler: sampler;
struct In { @location(0) rect: vec4<f32>, @location(1) uv: vec4<f32> };
struct Out { @builtin(position) position: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs_main(i: In, @builtin(vertex_index) vi: u32) -> Out {
  let points = array<vec2<f32>, 6>(vec2(0.0,0.0),vec2(1.0,0.0),vec2(1.0,1.0),vec2(0.0,0.0),vec2(1.0,1.0),vec2(0.0,1.0));
  let p = points[vi];
  let pixel = i.rect.xy + p * i.rect.zw;
  var o: Out;
  o.position = vec4(pixel.x / view.size.x * 2.0 - 1.0, 1.0 - pixel.y / view.size.y * 2.0, 0.0, 1.0);
  o.uv = mix(i.uv.xy, i.uv.zw, p);
  return o;
}
@fragment fn fs_main(i: Out) -> @location(0) vec4<f32> {
  return textureSample(image, image_sampler, i.uv);
}
"#;

#[cfg(test)]
mod tests {
    use super::super::create_headless;
    use super::*;

    fn draw(session: &str, id: u32, generation: u64, side: u32) -> ImageDraw {
        ImageDraw {
            key: (session.into(), id, generation),
            pixels: Some(Arc::new(Image {
                generation,
                width: side,
                height: side,
                rgba: vec![255; (side * side * 4) as usize],
            })),
            dst: [0.0, 0.0, 8.0, 8.0],
            source: [0, 0, side, side],
            clip: [0, 0, 64, 64],
            above: false,
        }
    }

    #[test]
    fn textures_upload_lazily_and_the_least_recently_drawn_are_freed() {
        let Ok((mut painter, ..)) = pollster::block_on(create_headless(|| {})) else {
            crate::test_support::skipped("image texture test: no GPU adapter");
            return;
        };
        // Room for two 8x8 images (256 bytes each).
        painter.images.limit_cache(2 * 256);
        let set = |p: &mut super::super::GpuPainter, d: Vec<ImageDraw>| {
            p.images.set(&p.device, &p.queue, &d);
        };
        set(&mut painter, vec![draw("s", 1, 1, 8), draw("s", 2, 1, 8)]);
        assert_eq!(painter.images.textures(), 2);
        // A texture that exists needs no pixels again.
        let mut again = draw("s", 1, 1, 8);
        again.pixels = None;
        set(&mut painter, vec![again, draw("s", 3, 1, 8)]);
        let live =
            |p: &mut super::super::GpuPainter, id| p.images.has_texture(&("s".into(), id, 1));
        assert!(
            live(&mut painter, 1) && live(&mut painter, 3),
            "recent ones stay"
        );
        assert!(!live(&mut painter, 2), "the least recently drawn was freed");
        assert_eq!(painter.images.texture_bytes(), 512);
        // A new generation of an image replaces the old one at once.
        set(&mut painter, vec![draw("s", 1, 2, 8)]);
        assert!(!live(&mut painter, 1));
        assert!(painter.images.has_texture(&("s".into(), 1, 2)));
        // Without pixels or texture nothing is drawn; an image over the cap is refused.
        let mut missing = draw("s", 9, 1, 8);
        missing.pixels = None;
        set(&mut painter, vec![missing, draw("s", 10, 1, 20)]);
        assert!(!painter.images.has_texture(&("s".into(), 9, 1)));
        assert!(!painter.images.has_texture(&("s".into(), 10, 1)));
        assert!(!painter.images.fits(0, 4) && painter.images.fits(4, 4));
        assert!(!painter.images.fits(1 << 20, 1));
    }
}
