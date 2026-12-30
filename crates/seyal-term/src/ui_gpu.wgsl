
struct View { size: vec4<f32>, timeline: vec4<f32>, popover: vec4<f32>, backdrop: vec4<f32> };
@group(0) @binding(0) var<uniform> view: View;
@group(1) @binding(0) var coverage_atlas: texture_2d<f32>;
@group(1) @binding(1) var color_atlas: texture_2d<f32>;
@group(1) @binding(2) var atlas_sampler: sampler;

struct In {
    @location(0) rect: vec4<f32>,
    @location(1) fill: vec4<f32>,
    @location(2) border: vec4<f32>,
    @location(3) radii_or_uv: vec4<f32>,
    @location(4) pane_transform: vec4<f32>,
    @location(5) fill_end: vec4<f32>,
    @location(6) highlight: vec4<f32>,
    @location(7) style: vec4<f32>,
    @location(8) kind: u32,
    @location(9) layer: u32,
    @location(10) clip: vec4<f32>,
};

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) @interpolate(flat) half_size: vec2<f32>,
    @location(2) @interpolate(flat) fill: vec4<f32>,
    @location(3) @interpolate(flat) border: vec4<f32>,
    @location(4) @interpolate(flat) radii: vec4<f32>,
    @location(5) @interpolate(flat) style: vec2<f32>,
    @location(6) @interpolate(flat) kind: u32,
    @location(7) @interpolate(flat) opacity: f32,
    @location(8) @interpolate(flat) clock: f32,
    @location(9) @interpolate(flat) fill_end: vec4<f32>,
    @location(10) @interpolate(flat) highlight: vec4<f32>,
    @location(11) @interpolate(flat) highlight_width: f32,
    @location(12) @interpolate(flat) layer: u32,
    @location(13) @interpolate(flat) clip: vec4<f32>,
};

@vertex fn vs_main(i: In, @builtin(vertex_index) index: u32) -> Out {
    let quad = array<vec2<f32>, 6>(
        vec2<f32>(0, 0), vec2<f32>(1, 0), vec2<f32>(1, 1),
        vec2<f32>(0, 0), vec2<f32>(1, 1), vec2<f32>(0, 1)
    );
    let half_size = i.rect.zw * 0.5;
    let rounded = i.kind == 0u || i.kind >= 4u;
    let pad = select(0.0, max(1.0, 3.0 * i.style.y), rounded);
    let local = (quad[index] * 2.0 - 1.0) * (half_size + pad);
    let transform = mix(i.pane_transform, vec4<f32>(0, 0, 1, 1), view.timeline.x);
    var pixel = (i.rect.xy + half_size + local) * transform.zw + transform.xy;
    let overlay_opacity = select(1.0 - view.timeline.y, view.timeline.y, view.timeline.z > 0.5);
    if i.layer == 2u {
        // popover.z is the unclamped spring progress of an opening surface (it may overshoot
        // 1), popover.w is 1 for a dialog or the palette (`drop`) and 0 for a popover (`popin`).
        let drop_mode = view.popover.w > 0.5;
        var grow = mix(0.97, 1.0, overlay_opacity);
        if view.timeline.z > 0.5 {
            // popin: translateY -4 and scale .95 from the top-left; drop: translateY -10 and
            // scale .97 from the centre. Both ride the spring, which may overshoot.
            let travel = select(i.style.z, i.style.z * 2.5, drop_mode);
            pixel.y -= travel * (1.0 - view.popover.z);
            grow = mix(select(0.95, 0.97, drop_mode), 1.0, view.popover.z);
        }
        // Leaving is a plain fade to .97, with no slide. A settled surface is not transformed at
        // all (multiplying by 1.0 around an origin still rounds), so its text stays on whole
        // pixels exactly as the window's own does.
        if grow != 1.0 {
            pixel = view.popover.xy + (pixel - view.popover.xy) * grow;
        }
    }
    var o: Out;
    o.position = vec4<f32>(pixel / view.size.xy * vec2<f32>(2, -2) + vec2<f32>(-1, 1), 0, 1);
    o.local = select(mix(i.radii_or_uv.xy, i.radii_or_uv.zw, quad[index]), local, rounded);
    o.half_size = half_size;
    o.fill = i.fill;
    o.border = i.border;
    o.radii = i.radii_or_uv;
    o.style = i.style.xy;
    o.fill_end = i.fill_end;
    o.highlight = i.highlight;
    o.highlight_width = i.style.w;
    o.kind = i.kind;
    o.layer = i.layer;
    o.clip = i.clip;
    o.clock = view.timeline.w;
    // Static content entering with the tab swap fades in with the swap progress (see the cell
    // shader's `swap_fade`); every other frame it is opaque.
    let moving = any(i.pane_transform != vec4<f32>(0, 0, 1, 1));
    let swap_fade = select(1.0, clamp(view.timeline.x, 0.0, 1.0), view.size.z > 0.5 && moving);
    o.opacity = select(swap_fade, overlay_opacity, i.layer != 0u);
    return o;
}

fn encode_srgb(c: f32) -> f32 {
    return select(1.055 * pow(c, 1.0 / 2.4) - 0.055, c * 12.92, c <= 0.0031308);
}

fn decode_srgb(c: f32) -> f32 {
    return select(pow((c + 0.055) / 1.055, 2.4), c / 12.92, c <= 0.04045);
}

// The alpha that makes a linear-light blend of `rgb` over a surface of luminance `back` land
// where a blend of the encoded values would (what the design mockup, composited in sRGB, shows).
// Opaque and clear fills are unchanged.
fn srgb_alpha(rgb: vec3<f32>, a: f32, back: f32) -> f32 {
    let src = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    let gap = src - back;
    if a >= 0.999 || a <= 0.0 || abs(gap) < 0.002 {
        return a;
    }
    let want = decode_srgb(mix(encode_srgb(back), encode_srgb(src), a));
    return clamp((want - back) / gap, 0.0, 1.0);
}

fn rounded_distance(p: vec2<f32>, half_size: vec2<f32>, radii: vec4<f32>) -> f32 {
    let left = select(radii.x, radii.w, p.y > 0.0);
    let right = select(radii.y, radii.z, p.y > 0.0);
    let radius = select(left, right, p.x > 0.0);
    let q = abs(p) - half_size + vec2<f32>(radius);
    return length(max(q, vec2<f32>(0))) + min(max(q.x, q.y), 0.0) - radius;
}

@fragment fn fs_main(i: Out) -> @location(0) vec4<f32> {
    let pixel_step = fwidth(i.local);
    if i.clip.z > 0.0 && (any(i.position.xy < i.clip.xy) || any(i.position.xy >= i.clip.xy + i.clip.zw)) {
        return vec4<f32>(0.0);
    }
    if i.kind == 6u {
        // Gaussian-blurred rounded rect: the normal CDF of the signed distance (erf ~ tanh).
        let d = rounded_distance(i.local, i.half_size, i.radii);
        let fringe = max(0.001, max(pixel_step.x, pixel_step.y));
        let sigma = max(i.style.y, fringe * 0.5);
        let alpha = i.fill.a * 0.5 * (1.0 - tanh(0.85 * d / sigma));
        return vec4<f32>(i.fill.rgb * alpha, alpha) * i.opacity;
    }
    if i.kind == 8u {
        // A round-capped stroke: coverage from the distance to the segment. A thin dark stroke
        // blended in linear light looks too light, so it gets the text coverage lift.
        let a = i.radii.xy;
        let b = i.radii.zw;
        let ba = b - a;
        let h = clamp(dot(i.local - a, ba) / max(dot(ba, ba), 0.0001), 0.0, 1.0);
        let d = length(i.local - a - ba * h) - i.style.x * 0.5;
        let fringe = max(0.001, max(pixel_step.x, pixel_step.y));
        let raw = clamp(0.5 - d / fringe, 0.0, 1.0);
        let lum = dot(i.fill.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        let alpha = i.fill.a * text_coverage(raw, lum) * i.opacity;
        return vec4<f32>(i.fill.rgb * alpha, alpha);
    }
    if i.kind == 7u {
        // A lit sphere: a CSS-style radial gradient reaching the farthest corner, then an inset
        // shade hugging the bottom edge. Stops: fill, fill_end, highlight, border.
        let d = rounded_distance(i.local, i.half_size, i.radii);
        let fringe = max(0.001, max(pixel_step.x, pixel_step.y));
        let coverage = clamp(0.5 - d / fringe, 0.0, 1.0);
        let c = i.style * 2.0 * i.half_size;
        let reach = length(abs(c) + i.half_size);
        let t = clamp(length(i.local - c) / reach, 0.0, 1.0);
        var col = i.fill.rgb;
        if t > 0.62 {
            col = mix(i.highlight.rgb, i.border.rgb, (t - 0.62) / 0.38);
        } else if t > 0.26 {
            col = mix(i.fill_end.rgb, i.highlight.rgb, (t - 0.26) / 0.36);
        } else if t > 0.08 {
            col = mix(i.fill.rgb, i.fill_end.rgb, (t - 0.08) / 0.18);
        }
        let inside = max(-d, 0.0);
        let band = 2.0 * i.highlight_width;
        let bottom = smoothstep(0.0, 1.0, i.local.y / i.half_size.y);
        let shade = 0.2 * (1.0 - smoothstep(0.0, band, inside)) * bottom;
        let alpha = coverage * i.opacity;
        return vec4<f32>(col * (1.0 - shade) * alpha, alpha);
    }
    if i.kind == 0u || i.kind >= 4u {
        var motion = 1.0;
        if i.kind == 4u {
            let x = i.local.x / (i.half_size.x * 2.0) + 0.5;
            let d = abs(x - fract(i.clock * 0.5));
            let wrapped = min(d, 1.0 - d);
            motion = 0.35 + 0.65 * exp(-wrapped * wrapped * 60.0);
        } else if i.kind == 5u {
            motion = 0.55 + 0.45 * (0.5 + 0.5 * sin(i.clock * 5.0265));
        }
        let d = rounded_distance(i.local, i.half_size, i.radii);
        let fringe = max(0.001, max(pixel_step.x, pixel_step.y));
        let coverage = clamp(0.5 - d / fringe, 0.0, 1.0);
        let border_weight = coverage - clamp(0.5 - (d + i.style.x) / fringe, 0.0, 1.0);
        let back = select(view.backdrop.x, view.backdrop.y, i.layer != 0u);
        let border_alpha = srgb_alpha(i.border.rgb, i.border.a, back) * border_weight;
        let t = clamp(i.local.y / (i.half_size.y * 2.0) + 0.5, 0.0, 1.0);
        let fill = mix(i.fill, i.fill_end, t);
        let fill_alpha = srgb_alpha(fill.rgb, fill.a, back) * (coverage - border_alpha);
        // The inner top light: a band one highlight-width inside the edge, fading down the sides.
        let band = clamp(0.5 - (d + i.highlight_width) / fringe, 0.0, 1.0);
        let top = smoothstep(0.0, i.half_size.y, -i.local.y);
        let light = srgb_alpha(i.highlight.rgb, i.highlight.a, back) * (coverage - band) * top;
        var shadow_alpha = 0.0;
        if i.style.y > 0.0 && d > 0.0 {
            let distance = d / i.style.y;
            shadow_alpha = 0.32 * smoothstep(0.0, fringe, d)
                * exp(-0.5 * distance * distance) * (1.0 - smoothstep(2.5, 3.0, distance));
        }
        let body = vec4<f32>(fill.rgb * fill_alpha, fill_alpha);
        let lit = vec4<f32>(i.highlight.rgb * max(light, 0.0), max(light, 0.0)) + body * (1.0 - max(light, 0.0));
        return vec4<f32>(
            lit.rgb + i.border.rgb * border_alpha,
            lit.a + border_alpha + shadow_alpha * (1.0 - lit.a - border_alpha)
        ) * i.opacity * motion;
    }
    if i.kind == 2u {
        let c = textureSampleLevel(color_atlas, atlas_sampler, i.local, 0.0);
        let rgb = select(pow((c.rgb + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4)), c.rgb / 12.92, c.rgb <= vec3<f32>(0.04045));
        let alpha = c.a * i.fill.a * i.opacity;
        return vec4<f32>(rgb * alpha, alpha);
    }
    var alpha = i.fill.a * i.opacity;
    if i.kind == 1u {
        let raw = textureSampleLevel(coverage_atlas, atlas_sampler, i.local, 0.0).r;
        alpha *= text_coverage(raw, dot(i.fill.rgb, vec3<f32>(0.2126, 0.7152, 0.0722)));
    }
    return vec4<f32>(i.fill.rgb * alpha, alpha);
}
