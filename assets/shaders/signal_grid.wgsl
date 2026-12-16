// Clean-room WGSL Starter Shader: Signal Grid
// Palette: AuraEngine Blue & Black (#000000 / #0A0E17 obsidian plane, #8CE7FF ice cyan, #0053DB cobalt deep)
// Crisp perspective telemetry grid with travelling light packets and low ALU cost.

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

fn hash21(p: vec2<f32>) -> f32 {
    let q = fract(p * vec2<f32>(123.34, 456.21));
    let d = dot(q, q + vec2<f32>(45.32));
    return fract(d * (q.x + q.y));
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let uv = mix(u.uv_rect.xy, u.uv_rect.zw, in.uv);
    let aspect = max(u.resolution.x, 1.0) / max(u.resolution.y, 1.0);
    let t = u.time * max(u.speed, 0.05);
    let bass = clamp((u.audio_bands[0].x + u.audio_bands[0].z) * 0.5, 0.0, 1.0);
    let energy = clamp(u.intensity, 0.1, 2.5) * (1.0 + bass * 0.4);

    // Gentle camera sway from mouse cursor
    let cam_shift = (u.mouse - vec2<f32>(0.5, 0.5)) * vec2<f32>(0.18, 0.05);
    let horizon = 0.42 + cam_shift.y;

    // Pure OLED black (#000000) -> Obsidian (#0A0E17)
    let bg_deep = vec3<f32>(0.000, 0.000, 0.000);
    let bg_obsidian = vec3<f32>(0.039, 0.055, 0.090);
    let primary = u.color_primary.rgb;
    let secondary = u.color_secondary.rgb;
    let accent = mix(primary, u.accent.rgb, 0.3);

    var col = mix(bg_deep, bg_obsidian, smoothstep(0.0, 1.0, uv.y));

    // Horizon atmospheric bloom
    let horiz_dist = abs(uv.y - horizon);
    let horiz_glow = exp(-horiz_dist * 9.5);
    let horiz_col = mix(primary, secondary, clamp(uv.x, 0.0, 1.0));
    col = col + horiz_col * horiz_glow * 0.28 * energy;

    if (uv.y > horizon) {
        // Perspective ground grid below horizon
        let depth = max(uv.y - horizon, 0.004);
        let z = 0.55 / depth;
        let gx = ((uv.x - 0.5) * aspect + cam_shift.x) * z;
        let gz = z + t * 1.15;

        let grid_uv = vec2<f32>(gx * 1.5, gz * 1.2);
        let cell = fract(grid_uv) - vec2<f32>(0.5);
        let line_x = 1.0 - smoothstep(0.008, 0.045, abs(cell.x));
        let line_z = 1.0 - smoothstep(0.008, 0.045, abs(cell.y));
        let grid_line = max(line_x, line_z);

        let fade = smoothstep(0.0, 0.16, depth) * exp(-z * 0.14);

        // Travelling signal pulse along longitudinal channels
        let lane = floor(grid_uv.x);
        let pulse_phase = hash21(vec2<f32>(lane, 7.0)) * 6.28318;
        let pulse = pow(max(0.0, sin(gz * 0.65 - t * 2.4 + pulse_phase)), 8.0);

        let line_col = mix(primary, secondary, 0.35 + 0.35 * sin(lane * 0.7 + t * 0.3));
        col = col + line_col * grid_line * fade * (0.45 + pulse * 0.85) * energy;

        // Subtle intersection node glints
        let node = 1.0 - smoothstep(0.01, 0.09, length(cell));
        col = col + accent * node * fade * (0.25 + pulse * 0.9) * energy;
    } else {
        // Upper sky: crisp subtle coordinate ticks and calm telemetry scan
        let sky_uv = vec2<f32>((uv.x - 0.5) * aspect, horizon - uv.y);
        let scan_y = fract(t * 0.12) * 0.45;
        let scan_line = exp(-abs(sky_uv.y - scan_y) * 45.0) * 0.12;
        col = col + primary * scan_line * energy;

        // Faint precision dot lattice in upper dark space
        let dot_grid = fract(vec2<f32>(uv.x * 28.0 * aspect, uv.y * 28.0)) - vec2<f32>(0.5);
        let dot_mask = 1.0 - smoothstep(0.02, 0.08, length(dot_grid));
        let dot_fade = (1.0 - smoothstep(0.05, max(horizon, 0.06), uv.y)) * 0.14;
        col = col + mix(primary, secondary, 0.5) * dot_mask * dot_fade * energy;
    }

    // Filmic tone compression & Night Light adaptation
    col = col / (vec3<f32>(1.0) + col * 0.30);
    col = apply_night_light(col, u.night_light);

    return vec4<f32>(clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
