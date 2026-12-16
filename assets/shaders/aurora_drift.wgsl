// Clean-room WGSL Starter Shader: Aurora Drift
// Palette: AuraEngine Blue & Black (#0A0E17 obsidian sky, #296CFF electric blue, #90ABFF periwinkle, #8CE7FF ice cyan crest)
// Smooth multi-curtain northern aurora with subtle starlight and audio-reactive shimmer.

struct ShaderUniforms {
    resolution: vec2<f32>,
    time: f32,
    night_light: f32,
    mouse: vec2<f32>,
    speed: f32,
    intensity: f32,
    uv_rect: vec4<f32>,
    color_primary: vec4<f32>,
    color_secondary: vec4<f32>,
    accent: vec4<f32>,
    audio_bands: array<vec4<f32>, 4>,
};

@group(0) @binding(0)
var<uniform> u: ShaderUniforms;

struct VertexOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VertexOut {
    var out: VertexOut;
    let x = f32((vi & 1u) << 2u) - 1.0;
    let y = f32((vi & 2u) << 1u) - 1.0;
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>((x + 1.0) * 0.5, (1.0 - y) * 0.5);
    return out;
}

fn apply_night_light(rgb: vec3<f32>, factor: f32) -> vec3<f32> {
    let f = clamp(factor, 0.0, 1.0);
    let warm = vec3<f32>(rgb.r * 1.04, rgb.g * 0.90, rgb.b * 0.72);
    return mix(rgb, warm, f);
}

fn hash12(p: vec2<f32>) -> f32 {
    let h = dot(p, vec2<f32>(127.1, 311.7));
    return fract(sin(h) * 43758.5453);
}

fn smooth_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let s = f * f * (vec2<f32>(3.0) - 2.0 * f);

    let a = hash12(i);
    let b = hash12(i + vec2<f32>(1.0, 0.0));
    let c = hash12(i + vec2<f32>(0.0, 1.0));
    let d = hash12(i + vec2<f32>(1.0, 1.0));

    return mix(mix(a, b, s.x), mix(c, d, s.x), s.y);
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let uv = mix(u.uv_rect.xy, u.uv_rect.zw, in.uv);
    let aspect = max(u.resolution.x, 1.0) / max(u.resolution.y, 1.0);
    let t = u.time * max(u.speed, 0.05) * 0.35;

    let bass = clamp((u.audio_bands[0].x + u.audio_bands[0].y) * 0.5, 0.0, 1.0);
    let high = clamp((u.audio_bands[2].x + u.audio_bands[2].y) * 0.5, 0.0, 1.0);
    let power = clamp(u.intensity, 0.1, 2.5) * (1.0 + bass * 0.35);

    // Deep OLED obsidian zenith -> #0A0E17 horizon
    let sky_top = vec3<f32>(0.020, 0.027, 0.047);
    let sky_bot = vec3<f32>(0.039, 0.055, 0.090);
    var col = mix(sky_top, sky_bot, smoothstep(0.0, 1.0, uv.y));

    let primary = u.color_primary.rgb;
    let secondary = u.color_secondary.rgb;
    let crest_cyan = mix(vec3<f32>(0.549, 0.906, 1.000), u.accent.rgb, 0.20); // #8CE7FF Ice Cyan crest

    let mouse_offset = (u.mouse.x - 0.5) * 0.35;

    // Three layered vertical aurora curtains
    for (var i: i32 = 0; i < 3; i = i + 1) {
        let fi = f32(i);
        let x_coord = (uv.x - 0.5) * aspect + mouse_offset * (0.4 + fi * 0.2);

        let ridge = 0.28 + fi * 0.13
            + sin(x_coord * (1.6 + fi * 0.5) + t * (0.9 + fi * 0.22) + fi * 2.1) * 0.09
            + cos(x_coord * 3.1 - t * 0.65 + fi) * 0.04;

        let dy = uv.y - ridge;
        // Curtain glows softly upward from the ridge and fades sharply below
        let vertical_mask = exp(-max(-dy, 0.0) * 6.0) * exp(-max(dy, 0.0) * 18.0);
        let crest_mask = exp(-abs(dy) * 34.0);

        let shimmer_n = smooth_noise(vec2<f32>(x_coord * 4.5 + fi * 3.7, t * 0.8 + uv.y * 1.4));
        let rays = 0.45 + 0.55 * sin(x_coord * (11.0 + fi * 4.0) + shimmer_n * 5.0 + t * 1.1);
        let curtain = vertical_mask * (0.35 + 0.65 * shimmer_n) * (0.65 + 0.35 * rays);

        // Shift from electric blue near base to periwinkle higher up, with an #8CE7FF ice-cyan crest
        let height_t = clamp(-dy * 3.5 + fi * 0.25, 0.0, 1.0);
        let band_col = mix(mix(primary, crest_cyan, fi * 0.22), secondary, height_t);

        col = col + band_col * curtain * (0.58 + high * 0.25) * power;
        col = col + crest_cyan * crest_mask * (0.20 + shimmer_n * 0.22) * power;
    }

    // Sparse gentle starfield in upper sky
    let star_cell = floor(vec2<f32>(uv.x * 90.0 * aspect, uv.y * 90.0));
    let star_rnd = hash12(star_cell);
    if (star_rnd > 0.992) {
        let local = fract(vec2<f32>(uv.x * 90.0 * aspect, uv.y * 90.0)) - vec2<f32>(0.5);
        let twinkle = 0.55 + 0.45 * sin(t * 4.0 + star_rnd * 120.0);
        let star_mask = (1.0 - smoothstep(0.03, 0.28, length(local))) * (1.0 - smoothstep(0.08, 0.75, uv.y));
        col = col + vec3<f32>(0.82, 0.91, 0.98) * star_mask * twinkle * 0.55;
    }

    // Soft tone map and Night Light warmth
    col = col / (vec3<f32>(1.0) + col * 0.28);
    col = apply_night_light(col, u.night_light);

    return vec4<f32>(clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
