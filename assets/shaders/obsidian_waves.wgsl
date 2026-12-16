// Clean-room WGSL Starter Shader: Obsidian Waves
// Palette: AuraEngine Blue & Black (#0A0E17 / #00174B obsidian navy, #2DB7F2 sky pulse, #296CFF electric blue, #8CE7FF ice cyan)
// Low-ALU layered silk wave field with gentle mouse ripple, audio bass glow, and Night Light tint.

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

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let uv = mix(u.uv_rect.xy, u.uv_rect.zw, in.uv);
    let aspect = max(u.resolution.x, 1.0) / max(u.resolution.y, 1.0);
    let p = vec2<f32>((uv.x - 0.5) * aspect, uv.y - 0.5);

    let t = u.time * max(u.speed, 0.05) * 0.45;
    let bass = clamp((u.audio_bands[0].x + u.audio_bands[0].y) * 0.5, 0.0, 1.0);
    let mid = clamp((u.audio_bands[1].x + u.audio_bands[1].y) * 0.5, 0.0, 1.0);
    let glow_scale = clamp(u.intensity, 0.1, 2.5) * (1.0 + bass * 0.45);

    // Subtle pointer influence without harsh hotspots
    let mouse_p = vec2<f32>((u.mouse.x - 0.5) * aspect, u.mouse.y - 0.5);
    let mouse_dist = length(p - mouse_p);
    let mouse_warp = exp(-mouse_dist * 3.2) * 0.08;

    // AuraEngine Blue & Black base gradient (#0A0E17 -> #061128 -> #00174B)
    let base_top = vec3<f32>(0.039, 0.055, 0.090);
    let base_mid = vec3<f32>(0.024, 0.067, 0.157);
    let base_bot = vec3<f32>(0.000, 0.090, 0.294);
    var col = mix(base_top, base_mid, smoothstep(0.0, 0.55, uv.y));
    col = mix(col, base_bot, smoothstep(0.55, 1.0, uv.y));

    let primary = u.color_primary.rgb;
    let secondary = u.color_secondary.rgb;
    let highlight = vec3<f32>(0.549, 0.906, 1.000); // #8CE7FF Ice Cyan
    let accent = mix(highlight, u.accent.rgb, 0.25);

    // Five smooth silk ribbons with gentle harmonic phase shifts
    for (var i: i32 = 0; i < 5; i = i + 1) {
        let fi = f32(i);
        let freq = 2.2 + fi * 0.55;
        let phase = t * (0.85 + fi * 0.17) + fi * 1.15;
        let y_off = -0.18 + fi * 0.095;

        let wave = sin(p.x * freq + phase) * 0.11
            + cos(p.x * (freq * 0.62) - phase * 0.72) * 0.055
            + mouse_warp * sin(mouse_dist * 10.0 - t * 2.0);

        let dist = abs(p.y - y_off - wave);
        let core = exp(-dist * (26.0 - fi * 2.0));
        let halo = exp(-dist * 6.5) * 0.24;

        let blend = fi / 4.0;
        let ribbon_col = mix(primary, secondary, blend);
        col = col + ribbon_col * (core * 0.42 + halo * (0.65 + mid * 0.35)) * glow_scale;
        col = col + highlight * (core * core * 0.22) * glow_scale;
    }

    // Soft ambient cursor glow tinted by Windows accent
    let cursor_halo = exp(-mouse_dist * 4.5) * 0.09 * glow_scale;
    col = col + accent * cursor_halo;

    // Gentle vignette to anchor dark OLED edges
    let vig = 1.0 - smoothstep(0.45, 1.35, length(p * vec2<f32>(0.85, 1.15)));
    col = col * (0.72 + 0.28 * vig);

    // Filmic soft clamp and Night Light warmth
    col = col / (vec3<f32>(1.0) + col * 0.35);
    col = apply_night_light(col, u.night_light);

    return vec4<f32>(clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
