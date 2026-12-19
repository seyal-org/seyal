/// Perceptual glyph coverage, shared by the terminal and the interface text shaders so the two
/// cannot drift: `raw` is the rasteriser's coverage and `f` the foreground's luminance.
pub(crate) const TEXT_COVERAGE_WGSL: &str = r#"
fn text_coverage(raw: f32, f: f32) -> f32 {
  // Smootherstep steepens edge coverage so stems keep solid cores and thinner fringes, like a
  // platform rasteriser's edge contrast. It fixes 0, 0.5 and 1, so total ink barely changes.
  let coverage = raw * raw * raw * (raw * (raw * 6.0 - 15.0) + 10.0);
  // Blending happens in linear light, which thins dark-on-light text. Lift dark foregrounds by
  // 0.4 * c * (1 - c) (tuned against a platform rasteriser, see docs/design/font-rendering.md),
  // fading to plain coverage as the foreground gets brighter.
  return mix(coverage * (1.0 + 0.4 * (1.0 - coverage)), coverage, smoothstep(0.1, 0.4, f));
}
"#;

pub(super) const CELL_SHADER_BODY: &str = r#"
struct View { size: vec4<f32>, timeline: vec4<f32> };
@group(0) @binding(0) var<uniform> view: View;
@group(1) @binding(0) var coverage_atlas: texture_2d<f32>;
@group(1) @binding(1) var color_atlas: texture_2d<f32>;
@group(1) @binding(2) var atlas_sampler: sampler;
struct In { @location(0) rect: vec4<f32>, @location(1) bg: vec4<f32>, @location(2) fg: vec4<f32>, @location(3) uv: vec4<f32>, @location(4) flags: u32, @location(5) transform: vec4<f32> };
struct Out { @builtin(position) position: vec4<f32>, @location(0) local: vec2<f32>, @location(1) bg: vec4<f32>, @location(2) fg: vec4<f32>, @location(3) uv: vec2<f32>, @interpolate(flat) @location(4) flags: u32, @interpolate(flat) @location(5) fade: f32, };
// Opacity of a pane entering with the tab swap: content whose transform is off the identity fades
// in with the swap progress; everything else (and every frame without a swap) stays opaque.
fn swap_fade(transform: vec4<f32>, enabled: f32, progress: f32) -> f32 {
  let moving = any(transform != vec4(0.0, 0.0, 1.0, 1.0));
  return select(1.0, clamp(progress, 0.0, 1.0), enabled > 0.5 && moving);
}
@vertex fn vs_main(i: In, @builtin(vertex_index) vi: u32) -> Out {
  let points = array<vec2<f32>, 6>(vec2(0.0,0.0),vec2(1.0,0.0),vec2(1.0,1.0),vec2(0.0,0.0),vec2(1.0,1.0),vec2(0.0,1.0));
  let p = points[vi];
  let transform = mix(i.transform, vec4(0.0,0.0,1.0,1.0), view.timeline.x);
  let pixel = i.rect.xy * transform.zw + transform.xy + p * i.rect.zw * transform.zw;
  var o: Out; o.position = vec4(pixel.x / view.size.x * 2.0 - 1.0, 1.0 - pixel.y / view.size.y * 2.0, 0.0, 1.0); o.local=p; o.bg=i.bg; o.fg=i.fg; o.uv=mix(i.uv.xy,i.uv.zw,p); o.flags=i.flags; o.fade=swap_fade(i.transform, view.size.z, view.timeline.x); return o;
}
@fragment fn fs_main(i: Out) -> @location(0) vec4<f32> {
  if ((i.flags & 2147483648u) != 0u) {
    if ((i.flags & 1073741824u) != 0u) { let color = textureSample(color_atlas, atlas_sampler, i.uv); let linear = select(pow((color.rgb + vec3(0.055)) / 1.055, vec3(2.4)), color.rgb / 12.92, color.rgb <= vec3(0.04045)); return vec4(linear, color.a * i.fg.a * i.fade); }
    let raw = textureSample(coverage_atlas, atlas_sampler, i.uv).r;
    let f = dot(i.fg.rgb, vec3(0.2126, 0.7152, 0.0722));
    var alpha: f32;
    if ((i.flags & 268435456u) != 0u) {
      // Our own cell-exact drawings (shades, boxes, blocks): a level of 0.25 must look like a 25%
      // mix on either polarity, so match a gamma-2 blend against the likely opposite background.
      // Closed form with no singularity (the divisor is always positive); maps 0 to 0 and 1 to 1.
      let b = 1.0 - smoothstep(0.1, 0.4, f);
      let sb = sqrt(b);
      let sf = sqrt(f);
      alpha = clamp(raw * (2.0 * sb + (sf - sb) * raw) / (sf + sb), 0.0, 1.0);
    } else {
      alpha = text_coverage(raw, f);
    }
    return vec4(i.fg.rgb, i.fg.a * alpha * i.fade);
  }
  if ((i.flags & 536870912u) != 0u && i.local.x > 0.14 && i.local.x < 0.86 && i.local.y > 0.14 && i.local.y < 0.86) { discard; }
  if ((i.flags & 4u) != 0u && i.local.y > 0.90) { return vec4(i.fg.rgb, i.fg.a * i.fade); }
  if ((i.flags & 8u) != 0u && i.local.y > 0.48 && i.local.y < 0.53) { return vec4(i.fg.rgb, i.fg.a * i.fade); }
  if (i.fade < 1.0) {
    // The pane card behind already paints the terminal background; fading a second copy of it
    // lightens the card for the length of the swap, so cells of that colour are left out.
    let packed = bitcast<u32>(view.size.w);
    let srgb = vec3<f32>(f32((packed >> 16u) & 255u), f32((packed >> 8u) & 255u), f32(packed & 255u)) / 255.0;
    let lin = select(pow((srgb + vec3(0.055)) / 1.055, vec3(2.4)), srgb / 12.92, srgb <= vec3(0.04045));
    if (all(abs(i.bg.rgb - lin) < vec3(0.003)) && packed != 0u) { discard; }
  }
  return vec4(i.bg.rgb, i.bg.a * i.fade);
}
"#;

pub(super) fn cell_shader() -> String {
    format!("{TEXT_COVERAGE_WGSL}{CELL_SHADER_BODY}")
}
