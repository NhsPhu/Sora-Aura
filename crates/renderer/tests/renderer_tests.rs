use std::fs;
use std::mem::offset_of;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rwe_core::{
    Alignment, BUNDLED_SHADERS, CompatStatus, GpuPreference, ImportSource, PlaybackOverride,
    Wallpaper, WallpaperKind, utc_now_rfc3339,
};
use rwe_renderer::{
    AnimFormat, BackendRequest, D3D11Surface, FrameContext, MAX_INFLIGHT_FRAMES, MockBackend,
    MonitorBackend, RenderOutcome, RendererError, ShaderUniformState, ShaderUniforms,
    StreamingAnimationDecoder, WgslShaderBackend, compose_rgba_to_bgra,
    compute_auto_downscale_size, compute_crossfade_audio_volumes, compute_draw_rect,
    compute_loop_crossfade_duration, compute_video_transfer_rects, create_backend,
    decode_and_compose_static_file, diagnose_mf_error, grade_rgb, normalize_mf_source_path,
    parse_color_rgba, select_present_mode, smoke_test_crossfade_pipeline_offscreen, smoothstep01,
    validate_wgsl_source,
};
use serde_json::json;

fn make_test_wallpaper(kind: WallpaperKind, entry_file: impl Into<String>) -> Wallpaper {
    let now = utc_now_rfc3339();
    let entry = entry_file.into();
    Wallpaper {
        id: "test-wp-1".to_string(),
        title: "Test Wallpaper".to_string(),
        kind,
        source_path: entry.clone(),
        entry_file: entry,
        preview_path: None,
        thumbnail_cache_key: None,
        width: 1920,
        height: 1080,
        fps: Some(30.0),
        duration_ms: None,
        file_size_bytes: 0,
        has_audio: false,
        supports_audio_fft: false,
        is_favorite: false,
        import_source: ImportSource::LocalFile,
        compat_status: CompatStatus::Supported,
        compat_note: None,
        we_workshop_id: None,
        is_missing: false,
        tags: Vec::new(),
        created_at: now.clone(),
        updated_at: now,
        last_used_at: None,
    }
}

/// Encodes an in-memory multi-frame animated GIF with `frame_count` distinct solid-color frames.
fn build_synthetic_gif(width: u16, height: u16, frame_count: usize, delay_cs: u16) -> Vec<u8> {
    let mut palette = Vec::with_capacity(256 * 3);
    for i in 0..256usize {
        palette.push(((i * 37) % 256) as u8);
        palette.push(((i * 73) % 256) as u8);
        palette.push(((i * 113) % 256) as u8);
    }

    let mut out = Vec::new();
    {
        let mut encoder = gif::Encoder::new(&mut out, width, height, &palette).unwrap();
        encoder.set_repeat(gif::Repeat::Infinite).unwrap();

        let pixels_len = (width as usize) * (height as usize);
        for idx in 0..frame_count {
            let color_idx = ((idx + 1) % 200) as u8;
            let frame = gif::Frame {
                width,
                height,
                delay: delay_cs,
                dispose: gif::DisposalMethod::Keep,
                buffer: std::borrow::Cow::Owned(vec![color_idx; pixels_len]),
                ..Default::default()
            };
            encoder.write_frame(&frame).unwrap();
        }
    }
    out
}

// ============================================================================
// 1. WGSL Validation & 160-byte ShaderUniforms Layout Tests
// ============================================================================

#[test]
fn bundled_wgsl_shaders_pass_naga_validation() {
    assert_eq!(BUNDLED_SHADERS.len(), 3);
    for shader in BUNDLED_SHADERS {
        validate_wgsl_source(shader.wgsl_source).unwrap_or_else(|err| {
            panic!("bundled shader `{}` failed naga validation:\n{err}", shader.slug)
        });
    }
}

#[test]
fn invalid_wgsl_shader_fails_naga_validation() {
    let bad_syntax = "@fragment fn fs_main() -> @location(0) vec4<f32> { return broken; }";
    assert!(matches!(
        validate_wgsl_source(bad_syntax),
        Err(RendererError::ShaderValidation(_))
    ));

    // Type mismatch error (semantic validation)
    let bad_types = r#"
        @vertex fn vs_main(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
            return vec4<f32>(0.0, 0.0, 0.0, 1.0);
        }
        @fragment fn fs_main() -> @location(0) vec4<f32> {
            let x: vec2<f32> = vec3<f32>(1.0, 2.0, 3.0);
            return vec4<f32>(x, 0.0, 1.0);
        }
    "#;
    assert!(matches!(
        validate_wgsl_source(bad_types),
        Err(RendererError::ShaderValidation(_))
    ));
}

#[test]
fn shader_uniforms_layout_matches_160_byte_wgsl_abi() {
    assert_eq!(std::mem::size_of::<ShaderUniforms>(), 160);
    assert_eq!(offset_of!(ShaderUniforms, resolution), 0);
    assert_eq!(offset_of!(ShaderUniforms, time), 8);
    assert_eq!(offset_of!(ShaderUniforms, night_light), 12);
    assert_eq!(offset_of!(ShaderUniforms, mouse), 16);
    assert_eq!(offset_of!(ShaderUniforms, speed), 24);
    assert_eq!(offset_of!(ShaderUniforms, intensity), 28);
    assert_eq!(offset_of!(ShaderUniforms, uv_rect), 32);
    assert_eq!(offset_of!(ShaderUniforms, color_primary), 48);
    assert_eq!(offset_of!(ShaderUniforms, color_secondary), 64);
    assert_eq!(offset_of!(ShaderUniforms, accent), 80);
    assert_eq!(offset_of!(ShaderUniforms, audio_bands), 96);

    let defaults = ShaderUniforms::default();
    let bytes = bytemuck::bytes_of(&defaults);
    assert_eq!(bytes.len(), 160);
}

#[test]
fn shader_uniform_state_applies_properties_overrides_and_frame_context() {
    let ov = PlaybackOverride {
        playback_rate: 1.5,
        audio_reactivity_gain: 2.0,
        scheme_color_rgb: [0.2, 0.4, 0.6],
        ..Default::default()
    };

    let mut state = ShaderUniformState::from_config(&ov, &[]);
    assert!((state.color_primary[0] - 0.2).abs() < 1e-5);

    state.apply_property("speed", &json!(1.2));
    state.apply_property("intensity", &json!(1.8));
    state.apply_property("color_primary", &json!("#2DD4BF"));
    state.apply_property("color_secondary", &json!("0.5 0.25 1.0"));

    assert_eq!(parse_color_rgba(&json!([0.1, 0.2, 0.3])), Some([0.1, 0.2, 0.3, 1.0]));

    let mut ctx = FrameContext {
        delta_sec: 0.05,
        uv_rect: [0.5, 0.0, 1.0, 1.0],
        mouse_norm: [0.25, 0.75],
        night_light_factor: 0.4,
        ..Default::default()
    };
    ctx.audio_bands[0] = 0.6;
    ctx.audio_bands[5] = 0.3;

    let u = state.build_uniforms(&ctx, 2560, 1440);
    assert_eq!(u.resolution, [2560.0, 1440.0]);
    assert!((u.time - 0.05).abs() < 1e-5);
    assert!((u.night_light - 0.4).abs() < 1e-5);
    assert!((u.speed - 1.8).abs() < 1e-4); // 1.2 * 1.5 playback_rate
    assert!((u.intensity - 1.8).abs() < 1e-4);
    assert_eq!(u.uv_rect, [0.5, 0.0, 1.0, 1.0]);
    assert!((u.color_primary[0] - (0x2D as f32 / 255.0)).abs() < 1e-3);
    assert!((u.color_secondary[2] - 1.0).abs() < 1e-4);
    assert!((u.audio_bands[0][0] - 1.2).abs() < 1e-4); // 0.6 * 2.0 gain
    assert!((u.audio_bands[1][1] - 0.6).abs() < 1e-4); // band[5] * 2.0 gain
}

// ============================================================================
// 2. Static Image Auto-Downscale, Alignment, Span UV & Color Grading Tests
// ============================================================================

#[test]
fn static_image_auto_downscale_shrinks_oversized_4k_input_to_viewport() {
    // 4K 16:9 image targeting 1080p viewport -> downscales directly to 1920x1080
    assert_eq!(
        compute_auto_downscale_size(3840, 2160, 1920, 1080, Alignment::Cover, [0.0, 0.0, 1.0, 1.0]),
        (1920, 1080)
    );

    // 4K 16:9 image targeting small 320x180 viewport -> downscales to 320x180
    assert_eq!(
        compute_auto_downscale_size(3840, 2160, 320, 180, Alignment::Contain, [0.0, 0.0, 1.0, 1.0]),
        (320, 180)
    );

    // Small 640x360 image targeting 1920x1080 viewport -> NEVER wastes CPU memory upscaling
    assert_eq!(
        compute_auto_downscale_size(640, 360, 1920, 1080, Alignment::Cover, [0.0, 0.0, 1.0, 1.0]),
        (640, 360)
    );

    // Real 4K PNG file decoded & composed to 160x90 target viewport
    let tmp_dir = std::env::temp_dir().join(format!("rwe-renderer-test-{}", std::process::id()));
    let _ = fs::create_dir_all(&tmp_dir);
    let png_path = tmp_dir.join("oversized_4k.png");

    // Create a genuine 3840x2160 single-color PNG (compresses to ~15 KB on disk!)
    let img = image::RgbaImage::from_pixel(3840, 2160, image::Rgba([0x2D, 0xD4, 0xBF, 0xFF]));
    img.save(&png_path).unwrap();

    let bgra = decode_and_compose_static_file(
        &png_path,
        160,
        90,
        &PlaybackOverride::default(),
        [0.0, 0.0, 1.0, 1.0],
    )
    .unwrap();
    let _ = fs::remove_file(&png_path);
    let _ = fs::remove_dir(&tmp_dir);

    assert_eq!(bgra.len(), 160 * 90 * 4);
    // BGRA channel order for #2DD4BF: B=0xBF, G=0xD4, R=0x2D, A=0xFF
    assert_eq!(&bgra[0..4], &[0xBF, 0xD4, 0x2D, 0xFF]);
}

#[test]
fn static_image_alignment_and_span_uv_math() {
    // Contain: 16:9 image (1600x900) inside 1000x1000 square -> 1000x562.5 centered at y=218.75
    let contain = compute_draw_rect(
        1600,
        900,
        1000,
        1000,
        Alignment::Contain,
        0.0,
        0.0,
        [0.0, 0.0, 1.0, 1.0],
    );
    assert!((contain.draw_w - 1000.0).abs() < 0.01);
    assert!((contain.draw_h - 562.5).abs() < 0.01);
    assert!((contain.draw_y - 218.75).abs() < 0.01);

    // Cover with position_x = -1.0 aligns left edge flush at x=0; +1.0 aligns right edge
    let cover_left = compute_draw_rect(
        1600,
        900,
        1000,
        1000,
        Alignment::Cover,
        -1.0,
        0.0,
        [0.0, 0.0, 1.0, 1.0],
    );
    assert!((cover_left.draw_x - 0.0).abs() < 0.01);
    let cover_right = compute_draw_rect(
        1600,
        900,
        1000,
        1000,
        Alignment::Cover,
        1.0,
        0.0,
        [0.0, 0.0, 1.0, 1.0],
    );
    assert!((cover_right.draw_x + cover_right.draw_w - 1000.0).abs() < 0.01);

    // Stretch fills exact canvas
    let stretch = compute_draw_rect(
        100,
        50,
        800,
        600,
        Alignment::Stretch,
        0.0,
        0.0,
        [0.0, 0.0, 1.0, 1.0],
    );
    assert_eq!((stretch.draw_w, stretch.draw_h), (800.0, 600.0));

    // Center preserves native 1:1 size
    let center = compute_draw_rect(
        200,
        100,
        800,
        600,
        Alignment::Center,
        0.0,
        0.0,
        [0.0, 0.0, 1.0, 1.0],
    );
    assert_eq!((center.draw_w, center.draw_h, center.draw_x, center.draw_y), (200.0, 100.0, 300.0, 250.0));

    // Span mode: 4x2 source image with LEFT half pure red and RIGHT half pure blue
    let mut src = vec![0u8; 4 * 2 * 4];
    for y in 0..2 {
        for x in 0..4 {
            let i = (y * 4 + x) * 4;
            if x < 2 {
                src[i..i + 4].copy_from_slice(&[255, 0, 0, 255]); // red
            } else {
                src[i..i + 4].copy_from_slice(&[0, 0, 255, 255]); // blue
            }
        }
    }
    let ov = PlaybackOverride {
        alignment: Alignment::Stretch,
        ..Default::default()
    };

    // Left monitor span [0.0, 0.0, 0.5, 1.0]: interior pixels are pure red (BGRA = [0, 0, 255, 255])
    let left_bgra = compose_rgba_to_bgra(&src, 4, 2, 4, 4, &ov, [0.0, 0.0, 0.5, 1.0]);
    assert!(left_bgra[2] > 240 && left_bgra[0] < 15);
    assert!(left_bgra[4 + 2] > 240 && left_bgra[4] < 15);

    // Right monitor span [0.5, 0.0, 1.0, 1.0]: seam column x=0 blends smoothly (>180 blue),
    // while interior pixels x=2, x=3 are pure blue (BGRA = [255, 0, 0, 255])
    let right_bgra = compose_rgba_to_bgra(&src, 4, 2, 4, 4, &ov, [0.5, 0.0, 1.0, 1.0]);
    assert!(right_bgra[0] > 180);
    let rx2 = 2 * 4;
    let rx3 = 3 * 4;
    assert!(right_bgra[rx2] > 240 && right_bgra[rx2 + 2] < 15);
    assert!(right_bgra[rx3] > 240 && right_bgra[rx3 + 2] < 15);

    // Contain letterbox padding produces black bars at top/bottom
    let ov_contain = PlaybackOverride {
        alignment: Alignment::Contain,
        ..Default::default()
    };
    let letterboxed = compose_rgba_to_bgra(&src, 4, 2, 8, 16, &ov_contain, [0.0, 0.0, 1.0, 1.0]);
    // Top-left pixel (0, 0) must be black letterbox [0, 0, 0, 255]
    assert_eq!(&letterboxed[0..4], &[0, 0, 0, 255]);
}

#[test]
fn color_grading_math_brightness_desaturation_and_hue_shift() {
    // Identity preserves color
    let id = grade_rgb(0.4, 0.6, 0.8, 1.0, 1.0, 1.0, 0.0);
    assert!((id[0] - 0.4).abs() < 1e-5 && (id[1] - 0.6).abs() < 1e-5 && (id[2] - 0.8).abs() < 1e-5);

    // Brightness 0.5 halves luminance
    let dim = grade_rgb(0.8, 0.4, 0.2, 0.5, 1.0, 1.0, 0.0);
    assert!((dim[0] - 0.4).abs() < 1e-5 && (dim[1] - 0.2).abs() < 1e-5 && (dim[2] - 0.1).abs() < 1e-5);

    // Saturation 0.0 produces exact neutral grey (r == g == b)
    let gray = grade_rgb(1.0, 0.2, 0.0, 1.0, 1.0, 0.0, 0.0);
    assert!((gray[0] - gray[1]).abs() < 1e-5 && (gray[1] - gray[2]).abs() < 1e-5);

    // +120 degree hue rotation turns pure red (1, 0, 0) into pure green (0, 1, 0)
    let rotated = grade_rgb(1.0, 0.0, 0.0, 1.0, 1.0, 1.0, 120.0);
    assert!(rotated[0] < 0.02 && rotated[1] > 0.98 && rotated[2] < 0.02);
}

// ============================================================================
// 3. Streaming Animated GIF Bounded Ring-Buffer (<= 3 frames), Pause & Stop Tests
// ============================================================================

#[test]
fn streaming_animated_gif_enforces_3_frame_bound_pause_and_clean_stop() {
    let gif_bytes = build_synthetic_gif(16, 16, 12, 3); // 12 frames, 30ms delay each
    let mut decoder = StreamingAnimationDecoder::from_bytes(
        gif_bytes,
        AnimFormat::Gif,
        8,
        8,
        PlaybackOverride::default(),
    )
    .unwrap();

    // Let producer fill its bounded buffer without consuming any frames yet
    std::thread::sleep(Duration::from_millis(80));
    assert!(
        decoder.in_flight_count() <= MAX_INFLIGHT_FRAMES,
        "in_flight {} exceeded bound {}",
        decoder.in_flight_count(),
        MAX_INFLIGHT_FRAMES
    );
    assert!(
        decoder.peak_in_flight() <= MAX_INFLIGHT_FRAMES,
        "peak_in_flight {} exceeded bound {}",
        decoder.peak_in_flight(),
        MAX_INFLIGHT_FRAMES
    );
    assert!(
        decoder.frames_decoded() <= MAX_INFLIGHT_FRAMES as u64,
        "decoder should block after filling {} slots, decoded {}",
        MAX_INFLIGHT_FRAMES,
        decoder.frames_decoded()
    );

    // Consume 5 frames across the bounded stream
    let mut received = Vec::new();
    for expected_idx in 0..5u64 {
        let frame = decoder
            .recv_frame_timeout(Duration::from_secs(2))
            .expect("expected streamed GIF frame");
        assert_eq!(frame.frame_index, expected_idx);
        assert_eq!((frame.width, frame.height), (8, 8));
        assert_eq!(frame.bgra.len(), 8 * 8 * 4);
        assert_eq!(frame.delay, Duration::from_millis(30));
        received.push(frame);
    }
    assert_ne!(received[0].bgra[0..3], received[1].bgra[0..3]);
    assert!(decoder.peak_in_flight() <= MAX_INFLIGHT_FRAMES);

    // Test pause: pause decoder, drain any already-queued frames, confirm decoding freezes
    decoder.set_paused(true);
    std::thread::sleep(Duration::from_millis(30));
    while decoder.try_recv_frame().is_ok() {}
    let decoded_while_paused = decoder.frames_decoded();
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(
        decoder.frames_decoded(),
        decoded_while_paused,
        "paused decoder must not spin or decode additional frames"
    );

    // Resume and let channel fill completely to 3/3, then test instant deadlock-free stop_and_join!
    decoder.set_paused(false);
    std::thread::sleep(Duration::from_millis(60));
    assert!(decoder.peak_in_flight() <= MAX_INFLIGHT_FRAMES);

    let stop_start = Instant::now();
    decoder.stop_and_join();
    assert!(
        stop_start.elapsed() < Duration::from_millis(500),
        "stop_and_join must unblock immediately even when bounded channel is full"
    );
}

// ============================================================================
// 4. Hardware Video Pure Alignment & Codec Diagnostic Tests
// ============================================================================

#[test]
fn hw_video_transfer_rects_cover_contain_and_span() {
    let ov_contain = PlaybackOverride {
        alignment: Alignment::Contain,
        ..Default::default()
    };
    let (src_c, dst_c) =
        compute_video_transfer_rects(1920, 1080, 1920, 1200, &ov_contain, [0.0, 0.0, 1.0, 1.0]);
    assert!((src_c.left - 0.0).abs() < 1e-4 && (src_c.right - 1.0).abs() < 1e-4);
    assert_eq!((dst_c.left, dst_c.top, dst_c.right, dst_c.bottom), (0, 60, 1920, 1140));

    let ov_cover = PlaybackOverride {
        alignment: Alignment::Cover,
        ..Default::default()
    };
    let (src_v, dst_v) =
        compute_video_transfer_rects(1920, 1080, 1920, 1200, &ov_cover, [0.0, 0.0, 1.0, 1.0]);
    assert!(src_v.left > 0.04 && src_v.right < 0.96);
    assert_eq!((dst_v.left, dst_v.top, dst_v.right, dst_v.bottom), (0, 0, 1920, 1200));

    // Span 2 monitors side by side
    let ov_stretch = PlaybackOverride {
        alignment: Alignment::Stretch,
        ..Default::default()
    };
    let (src_left, _) =
        compute_video_transfer_rects(3840, 1080, 1920, 1080, &ov_stretch, [0.0, 0.0, 0.5, 1.0]);
    let (src_right, _) =
        compute_video_transfer_rects(3840, 1080, 1920, 1080, &ov_stretch, [0.5, 0.0, 1.0, 1.0]);
    assert!((src_left.left - 0.0).abs() < 1e-4 && (src_left.right - 0.5).abs() < 1e-4);
    assert!((src_right.left - 0.5).abs() < 1e-4 && (src_right.right - 1.0).abs() < 1e-4);
}

#[test]
fn hw_video_codec_diagnostics_and_path_normalization() {
    let err = diagnose_mf_error(0xC00D5212_u32 as i32, 4, Path::new("C:\\Videos\\demo_hevc.mp4"));
    match err {
        RendererError::CodecUnavailable(msg) => {
            assert!(msg.contains("HEVC"), "expected HEVC hint, got: {msg}");
        }
        other => panic!("expected CodecUnavailable, got: {other:?}"),
    }

    let webm_err = diagnose_mf_error(0xC00D36C4_u32 as i32, 4, Path::new("C:\\Videos\\clip.webm"));
    assert!(matches!(webm_err, RendererError::CodecUnavailable(ref m) if m.contains("VP9")));

    assert_eq!(
        normalize_mf_source_path(Path::new(r"\\?\C:\Wallpapers\loop.mp4")),
        r"C:\Wallpapers\loop.mp4"
    );
    assert_eq!(
        normalize_mf_source_path(Path::new(r"\\?\UNC\server\share\loop.mp4")),
        r"\\server\share\loop.mp4"
    );
}

// ============================================================================
// 5. MockBackend Lifecycle & create_backend Error Path Tests
// ============================================================================

#[test]
fn mock_backend_full_lifecycle() {
    let stopped = Arc::new(AtomicBool::new(false));
    let mut mock = MockBackend::new("Mock Test")
        .with_stop_flag(Arc::clone(&stopped))
        .with_vram_bytes(16 * 1024 * 1024);

    assert_eq!(mock.backend_label(), "Mock Test");
    assert_eq!(mock.vram_usage_bytes(), 16 * 1024 * 1024);

    mock.resize(2560, 1440).unwrap();
    assert_eq!(mock.dimensions(), (2560, 1440));

    let ov = PlaybackOverride {
        volume: 80,
        ..Default::default()
    };
    mock.apply_playback_override(&ov).unwrap();
    assert_eq!(mock.current_override().volume, 80);

    mock.apply_property("speed", &json!(1.75)).unwrap();
    assert_eq!(mock.property("speed"), Some(&json!(1.75)));

    let ctx = FrameContext::default();
    assert_eq!(mock.tick_and_present(&ctx).unwrap(), RenderOutcome::Presented);
    assert_eq!(mock.present_count(), 1);

    mock.set_paused(true).unwrap();
    assert!(mock.is_paused());
    assert_eq!(mock.tick_and_present(&ctx).unwrap(), RenderOutcome::IdleNoRedraw);
    assert_eq!(mock.present_count(), 1);

    mock.trigger_device_lost();
    assert_eq!(mock.tick_and_present(&ctx).unwrap(), RenderOutcome::DeviceLost);

    mock.set_paused(false).unwrap();
    assert_eq!(mock.tick_and_present(&ctx).unwrap(), RenderOutcome::Presented);
    assert_eq!(mock.present_count(), 2);

    assert!(!stopped.load(Ordering::SeqCst));
    Box::new(mock).stop_and_free_memory();
    assert!(stopped.load(Ordering::SeqCst));
}

#[test]
fn create_backend_rejects_missing_files_invalid_wgsl_and_unsupported_formats() {
    let ov = PlaybackOverride::default();

    // 1. Missing static image file -> Io(NotFound)
    let missing_img = make_test_wallpaper(
        WallpaperKind::StaticImage,
        r"C:\nonexistent_rwe_dir_12345\missing.png",
    );
    let err = create_backend(0, 1920, 1080, &missing_img, &ov, &[], GpuPreference::AutoLowPower)
        .err()
        .expect("missing image must error");
    assert!(matches!(err, RendererError::Io(_)));

    // 2. Unsupported .pkg scene archive -> UnsupportedFormat
    let pkg_wp = make_test_wallpaper(WallpaperKind::WgslShader, r"C:\scenes\scene.pkg");
    let err = create_backend(0, 1920, 1080, &pkg_wp, &ov, &[], GpuPreference::AutoLowPower)
        .err()
        .expect(".pkg must error");
    assert!(matches!(err, RendererError::UnsupportedFormat(_)));

    // 3. CompatStatus::Unsupported -> UnsupportedFormat
    let mut unsupported_wp = make_test_wallpaper(WallpaperKind::Video, r"C:\web\index.html");
    unsupported_wp.compat_status = CompatStatus::Unsupported;
    unsupported_wp.compat_note = Some("Web wallpapers are excluded".to_string());
    let req = BackendRequest {
        hwnd: 0,
        width: 1920,
        height: 1080,
        wallpaper: unsupported_wp,
        override_cfg: ov.clone(),
        properties: Vec::new(),
        gpu_pref: GpuPreference::AutoLowPower,
    };
    assert!(matches!(req.build(), Err(RendererError::UnsupportedFormat(_))));

    // 4. Invalid WGSL file -> ShaderValidation BEFORE touching GPU/HWND
    let tmp_wgsl = std::env::temp_dir().join(format!("rwe-invalid-{}.wgsl", std::process::id()));
    fs::write(&tmp_wgsl, "@fragment fn fs_main() -> @location(0) vec4<f32> { return nope; }")
        .unwrap();
    let bad_wgsl_wp = make_test_wallpaper(WallpaperKind::WgslShader, tmp_wgsl.to_string_lossy());
    let err = create_backend(0, 1920, 1080, &bad_wgsl_wp, &ov, &[], GpuPreference::AutoLowPower)
        .err()
        .expect("invalid wgsl must fail validation");
    let _ = fs::remove_file(&tmp_wgsl);
    assert!(matches!(err, RendererError::ShaderValidation(_)));

    // 5. Valid bundled WGSL on null HWND -> passes naga validation, cleanly rejects null HWND
    let (bundled_wp, bundled_props, bundled_ov) =
        BUNDLED_SHADERS[0].build_records(Path::new(r"C:\nonexistent_materialized_dir"));
    let err = create_backend(
        0,
        1920,
        1080,
        &bundled_wp,
        &bundled_ov,
        &bundled_props,
        GpuPreference::AutoLowPower,
    )
    .err()
    .expect("null HWND must fail SurfaceInit");
    assert!(matches!(err, RendererError::SurfaceInit(_)));
}

#[test]
fn wgsl_present_mode_prefers_non_blocking_mailbox_then_immediate_then_fifo() {
    assert_eq!(
        select_present_mode(&[
            wgpu::PresentMode::Fifo,
            wgpu::PresentMode::Immediate,
            wgpu::PresentMode::Mailbox,
        ]),
        wgpu::PresentMode::Mailbox
    );
    assert_eq!(
        select_present_mode(&[wgpu::PresentMode::Fifo, wgpu::PresentMode::Immediate]),
        wgpu::PresentMode::Immediate
    );
    assert_eq!(
        select_present_mode(&[wgpu::PresentMode::Fifo]),
        wgpu::PresentMode::Fifo
    );
    assert_eq!(select_present_mode(&[]), wgpu::PresentMode::Fifo);
}

#[test]
fn loop_crossfade_duration_bounds_and_short_clip_guard() {
    assert_eq!(compute_loop_crossfade_duration(f64::NAN), None);
    assert_eq!(compute_loop_crossfade_duration(f64::INFINITY), None);
    assert_eq!(compute_loop_crossfade_duration(f64::NEG_INFINITY), None);
    assert_eq!(compute_loop_crossfade_duration(-5.0), None);
    assert_eq!(compute_loop_crossfade_duration(0.0), None);
    assert_eq!(compute_loop_crossfade_duration(1.99), None);

    // 2.0s clip -> 20% = 0.40s (inside [0.35, 0.65])
    let d2 = compute_loop_crossfade_duration(2.0).unwrap();
    assert!((d2 - 0.40).abs() < 1e-6, "expected 0.40, got {d2}");

    // 3.0s clip -> 20% = 0.60s
    let d3 = compute_loop_crossfade_duration(3.0).unwrap();
    assert!((d3 - 0.60).abs() < 1e-6, "expected 0.60, got {d3}");

    // Typical 5s..60s video wallpapers -> clamped to 0.65s
    for dur in [5.0, 10.0, 30.0, 60.0] {
        let d = compute_loop_crossfade_duration(dur).unwrap();
        assert!((d - 0.65).abs() < 1e-6, "expected 0.65 for {dur}s, got {d}");
    }
}

#[test]
fn smoothstep01_monotonic_and_clamped() {
    assert_eq!(smoothstep01(-1.0), 0.0);
    assert_eq!(smoothstep01(0.0), 0.0);
    assert_eq!(smoothstep01(f32::NAN), 0.0);
    assert_eq!(smoothstep01(1.0), 1.0);
    assert_eq!(smoothstep01(2.5), 1.0);
    assert!((smoothstep01(0.5) - 0.5).abs() < 1e-6);
    assert!((smoothstep01(0.25) - 0.15625).abs() < 1e-6);
    assert!((smoothstep01(0.75) - 0.84375).abs() < 1e-6);
    assert!(smoothstep01(0.2) < smoothstep01(0.5));
    assert!(smoothstep01(0.5) < smoothstep01(0.8));
}

#[test]
fn crossfade_audio_volumes_smooth_and_clamped() {
    let (o0, i0) = compute_crossfade_audio_volumes(0.8, 0.0);
    assert!((o0 - 0.8).abs() < 1e-6);
    assert!((i0 - 0.0).abs() < 1e-6);

    let (om, im) = compute_crossfade_audio_volumes(0.8, 0.5);
    assert!((om - 0.4).abs() < 1e-6);
    assert!((im - 0.4).abs() < 1e-6);

    let (o1, i1) = compute_crossfade_audio_volumes(0.8, 1.0);
    assert!((o1 - 0.0).abs() < 1e-6);
    assert!((i1 - 0.8).abs() < 1e-6);

    // Clamping out-of-range inputs
    let (oc, ic) = compute_crossfade_audio_volumes(1.5, 2.0);
    assert_eq!(oc, 0.0);
    assert_eq!(ic, 1.0);

    let (on, in_) = compute_crossfade_audio_volumes(f64::NAN, 0.5);
    assert_eq!((on, in_), (0.0, 0.0));
}

#[test]
fn d3d11_crossfade_pipeline_compiles_and_blends_offscreen() {
    smoke_test_crossfade_pipeline_offscreen()
        .expect("D3DCompile + D3D11CrossfadePipeline offscreen smoke test failed");
}

// ============================================================================
// 6. Ignored Live GPU Smoke Tests (Offscreen D3D11 + wgpu DX12)
// ============================================================================

#[test]
#[ignore = "requires GPU/interactive desktop"]
fn d3d11_offscreen_upload_and_vram_smoke() {
    let mut surface = D3D11Surface::new_offscreen(256, 256, GpuPreference::AutoLowPower)
        .expect("offscreen D3D11 device creation failed");
    let frame = vec![0x80u8; 256 * 256 * 4];
    let outcome = surface
        .upload_and_present_bgra(&frame, 256, 256, 0)
        .expect("D3D11 offscreen BGRA upload failed");
    assert_eq!(outcome, RenderOutcome::Presented);
    assert!(surface.query_adapter_vram_mb() >= 0.0);
}

#[test]
#[ignore = "requires GPU/interactive desktop"]
fn wgpu_dx12_offscreen_bundled_shaders_smoke() {
    for shader in BUNDLED_SHADERS {
        WgslShaderBackend::smoke_render_offscreen(shader.wgsl_source, 256, 144).unwrap_or_else(
            |err| panic!("wgpu DX12 offscreen render failed for `{}`: {err}", shader.slug),
        );
    }
}
