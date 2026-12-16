//! Lazy multi-backend GPU & media renderers (Static D3D11, Animated D3D11,
//! Media Foundation HW Video, and lazy `wgpu` DX12 WGSL shaders).

pub mod animated_image;
pub mod backend;
pub mod d3d11_surface;
pub mod hw_video;
pub mod static_image;
pub mod wgsl_shader;

pub use animated_image::{
    AnimFormat, AnimatedImageBackend, DecodedFrame, MAX_INFLIGHT_FRAMES, StreamingAnimationDecoder,
};
pub use backend::{
    BackendRequest, FrameContext, MockBackend, MonitorBackend, RenderOutcome, RendererError,
    ShaderUniforms, create_backend, validate_wgsl_source,
};
pub use d3d11_surface::{
    D3D11Surface, is_device_lost_hresult, query_process_adapter_vram_bytes,
};
pub use hw_video::{
    HwVideoBackend, compute_crossfade_audio_volumes, compute_loop_crossfade_duration,
    compute_video_transfer_rects, diagnose_mf_error, normalize_mf_source_path,
    smoke_test_crossfade_pipeline_offscreen, smoothstep01,
};
pub use static_image::{
    DrawRect, StaticImageBackend, compose_rgba_to_bgra, compose_rgba_to_bgra_into,
    compute_auto_downscale_size, compute_draw_rect, decode_and_compose_static_file, grade_rgb,
};
pub use wgsl_shader::{
    ShaderUniformState, WgslShaderBackend, parse_color_rgba, select_present_mode,
};
