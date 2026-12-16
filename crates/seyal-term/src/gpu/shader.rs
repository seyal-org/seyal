pub(super) const CELL_SHADER: &str = r#"
struct View { size: vec4<f32>, timeline: vec4<f32> };
@group(0) @binding(0) var<uniform> view: View;
@group(1) @binding(0) var coverage_atlas: texture_2d<f32>;
@group(1) @binding(1) var color_atlas: texture_2d<f32>;
@group(1) @binding(2) var atlas_sampler: sampler;
struct In { @location(0) rect: vec4<f32>, @location(1) bg: vec4<f32>, @location(2) fg: vec4<f32>, @location(3) uv: vec4<f32>, @location(4) flags: u32, @location(5) transform: vec4<f32> };
struct Out { @builtin(position) position: vec4<f32>, @location(0) local: vec2<f32>, @location(1) bg: vec4<f32>, @location(2) fg: vec4<f32>, @location(3) uv: vec2<f32>, @interpolate(flat) @location(4) flags: u32, };
@vertex fn vs_main(i: In, @builtin(vertex_index) vi: u32) -> Out {
  let points = array<vec2<f32>, 6>(vec2(0.0,0.0),vec2(1.0,0.0),vec2(1.0,1.0),vec2(0.0,0.0),vec2(1.0,1.0),vec2(0.0,1.0));
  let p = points[vi];
  let transform = mix(i.transform, vec4(0.0,0.0,1.0,1.0), view.timeline.x);
  let pixel = i.rect.xy * transform.zw + transform.xy + p * i.rect.zw * transform.zw;
  var o: Out; o.position = vec4(pixel.x / view.size.x * 2.0 - 1.0, 1.0 - pixel.y / view.size.y * 2.0, 0.0, 1.0); o.local=p; o.bg=i.bg; o.fg=i.fg; o.uv=mix(i.uv.xy,i.uv.zw,p); o.flags=i.flags; return o;
}
@fragment fn fs_main(i: Out) -> @location(0) vec4<f32> {
  if ((i.flags & 2147483648u) != 0u) {
    if ((i.flags & 1073741824u) != 0u) { let color = textureSample(color_atlas, atlas_sampler, i.uv); let linear = select(pow((color.rgb + vec3(0.055)) / 1.055, vec3(2.4)), color.rgb / 12.92, color.rgb <= vec3(0.04045)); return vec4(linear, color.a * i.fg.a); }
    let coverage = textureSample(coverage_atlas, atlas_sampler, i.uv).r;
    // Blending happens in linear light, which thins dark-on-light text and fattens the reverse.
    // Remap coverage so the result matches a gamma-2 blend against the likely opposite background.
    let f = dot(i.fg.rgb, vec3(0.2126, 0.7152, 0.0722));
    let b = 1.0 - smoothstep(0.1, 0.4, f);
    // Closed form of ((mix(sb, sf, c))^2 - b) / (f - b) with the (sf - sb) factor cancelled, so it
    // has no singularity where f meets b. Maps 0 to 0 and 1 to 1.
    let sb = sqrt(b);
    let sf = sqrt(f);
    let alpha = clamp(coverage * (2.0 * sb + (sf - sb) * coverage) / (sf + sb), 0.0, 1.0);
    return vec4(i.fg.rgb, i.fg.a * alpha);
  }
  if ((i.flags & 536870912u) != 0u && i.local.x > 0.14 && i.local.x < 0.86 && i.local.y > 0.14 && i.local.y < 0.86) { discard; }
  if ((i.flags & 4u) != 0u && i.local.y > 0.90) { return i.fg; }
  if ((i.flags & 8u) != 0u && i.local.y > 0.48 && i.local.y < 0.53) { return i.fg; }
  return i.bg;
}
"#;
