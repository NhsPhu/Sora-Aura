//! S10 Dismissible 3-Step First-Run Onboarding Wizard:
//! Step 1: Performance Preset -> Step 2: Pick Bundled WGSL Starter Shader -> Step 3: Autostart.

use egui::{Color32, Frame, Id, Margin, Modal, Rect, RichText, Sense, Stroke, StrokeKind, pos2, vec2};
use rwe_core::{BUNDLED_SHADERS, PerformanceRules, UiLanguage, Wallpaper};

use crate::i18n::{UiText, tr};
use crate::icons::Icon;
use crate::theme::{StudioTheme, ThemePalette};
use crate::thumb_loader::ThumbnailManager;
use crate::views::ViewAction;
use crate::widgets::{
    icon_button, modal_frame, primary_button, secondary_button, status_pill, toggle_switch,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnboardingPreset {
    UltraLowRam,
    Balanced,
    Gaming,
}

impl OnboardingPreset {
    pub fn to_rules(self) -> PerformanceRules {
        match self {
            Self::UltraLowRam => PerformanceRules::battery_saver(),
            Self::Balanced => PerformanceRules::balanced(),
            Self::Gaming => PerformanceRules::gaming_zero_impact(),
        }
    }
}

#[derive(Debug)]
pub struct OnboardingState {
    pub open: bool,
    pub step: u8, // 0, 1, 2
    pub preset: OnboardingPreset,
    pub selected_starter_id: Option<String>,
    pub autostart: bool,
}

impl Default for OnboardingState {
    fn default() -> Self {
        Self {
            open: false,
            step: 0,
            preset: OnboardingPreset::Balanced,
            selected_starter_id: BUNDLED_SHADERS.first().map(|s| s.id.to_string()),
            autostart: false,
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn show_onboarding_modal(
    ctx: &egui::Context,
    p: &ThemePalette,
    studio: &StudioTheme,
    lang: UiLanguage,
    state: &mut OnboardingState,
    wallpapers: &[Wallpaper],
    thumbs: &mut ThumbnailManager,
    actions: &mut Vec<ViewAction>,
) {
    if !state.open {
        return;
    }
    let t = UiText::for_lang(lang);

    let modal_resp = Modal::new(Id::unique("onboarding_wizard_modal"))
        .backdrop_color(p.modal_scrim())
        .frame(modal_frame(p, studio))
        .show(ctx, |ui| {
            ui.set_width(564.0);
            ui.spacing_mut().item_spacing.y = 12.0;

            // Header + step indicator + Skip
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(t.onb_welcome)
                            .size(17.0)
                            .strong()
                            .color(p.text),
                    );
                    ui.label(
                        RichText::new(match lang {
                            UiLanguage::Vietnamese => format!(
                                "Bước {} / 3 · Công cụ hình nền thuần Rust siêu tiết kiệm RAM",
                                state.step + 1
                            ),
                            UiLanguage::English => format!(
                                "Step {} of 3 · Pure-Rust Ultra-Low-RAM Wallpaper Engine",
                                state.step + 1
                            ),
                        })
                        .size(12.0)
                        .color(p.accent_text),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_button(
                        ui,
                        p,
                        studio,
                        Icon::Close,
                        false,
                        28.0,
                        "Onboarding: Close",
                    )
                    .clicked()
                    {
                        state.open = false;
                        actions.push(ViewAction::CompleteOnboarding {
                            rules: state.preset.to_rules(),
                            starter_wallpaper_id: None,
                            autostart: state.autostart,
                        });
                    }
                });
            });

            match state.step {
                0 => {
                    ui.label(
                        RichText::new(tr(
                            lang,
                            "1. Chọn cấu hình hiệu năng mặc định",
                            "1. Choose your default performance profile",
                        ))
                        .size(14.5)
                        .strong()
                        .color(p.text),
                    );
                    ui.label(
                        RichText::new(tr(
                            lang,
                            "Mọi cấu hình đều tự động tạm dừng khi mở ứng dụng toàn màn hình và giải phóng 0 MB RAM khi đóng UI xuống khay hệ thống.",
                            "Every preset enforces automatic fullscreen pause and zero-RAM UI exit when closed to tray.",
                        ))
                        .size(12.5)
                        .color(p.text_muted),
                    );

                    for (preset, title, desc) in [
                        (
                            OnboardingPreset::UltraLowRam,
                            tr(lang, "Siêu tiết kiệm RAM & Pin", "Ultra Low RAM & Battery Saver"),
                            tr(
                                lang,
                                "Giới hạn 20 FPS, tự giải phóng VRAM khi phóng to/toàn màn hình/dùng pin, tỷ lệ shader 75%.",
                                "20 FPS cap, Stop (Free VRAM) on maximized/fullscreen/battery, 75% shader scale.",
                            ),
                        ),
                        (
                            OnboardingPreset::Balanced,
                            tr(lang, "Cân bằng (Khuyên dùng)", "Balanced (Recommended)"),
                            tr(
                                lang,
                                "Giới hạn 30 FPS, tự tạm dừng từng màn hình khi có cửa sổ phóng to hoặc game toàn màn hình.",
                                "30 FPS cap, per-monitor auto-pause on maximized and fullscreen apps.",
                            ),
                        ),
                        (
                            OnboardingPreset::Gaming,
                            tr(lang, "Chơi game không ảnh hưởng hiệu năng", "Gaming Zero-Impact"),
                            tr(
                                lang,
                                "Tạm dừng từng màn hình khi phóng to, tự giải phóng VRAM khi chơi game toàn màn hình/dùng pin, tỷ lệ shader 75%.",
                                "Per-monitor pause on maximized apps, Stop (Free VRAM) on fullscreen games/battery, 75% shader scale.",
                            ),
                        ),
                    ] {
                        let sel = state.preset == preset;
                        let resp = Frame::new()
                            .fill(if sel { p.accent_subtle } else { p.surface })
                            .stroke(Stroke::new(
                                if sel { 2.0 } else { studio.hairline() },
                                if sel { p.accent } else { p.border },
                            ))
                            .corner_radius(studio.radius_md())
                            .inner_margin(Margin::same(12))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(title)
                                        .size(13.5)
                                        .strong()
                                        .color(if sel { p.on_accent_subtle } else { p.text }),
                                );
                                ui.label(RichText::new(desc).size(12.0).color(p.text_secondary));
                            })
                            .response
                            .interact(Sense::click());
                        resp.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::Role::Button,
                                ui.is_enabled(),
                                format!("Onboarding Preset: {title}"),
                            )
                        });
                        if resp.clicked() {
                            state.preset = preset;
                        }
                    }
                }
                1 => {
                    ui.label(
                        RichText::new(tr(
                            lang,
                            "2. Chọn WGSL Shader khởi đầu có sẵn (tùy chọn)",
                            "2. Pick a built-in WGSL starter shader (optional)",
                        ))
                        .size(14.5)
                        .strong()
                        .color(p.text),
                    );
                    ui.label(
                        RichText::new(tr(
                            lang,
                            "Shader an toàn đã kiểm định bằng naga, chạy trên LowPower DX12 với màu sắc và tốc độ tùy chỉnh.",
                            "Safe, naga-validated shaders running on LowPower DX12 with customizable colors and speed.",
                        ))
                        .size(12.5)
                        .color(p.text_muted),
                    );

                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        for spec in BUNDLED_SHADERS {
                            let sel = state.selected_starter_id.as_deref() == Some(spec.id);
                            let card_w = 160.0;
                            let resp = Frame::new()
                                .fill(if sel { p.accent_subtle } else { p.surface })
                                .stroke(Stroke::new(
                                    if sel { 2.0 } else { studio.hairline() },
                                    if sel { p.accent } else { p.border },
                                ))
                                .corner_radius(studio.radius_md())
                                .inner_margin(Margin::same(6))
                                .show(ui, |ui| {
                                    ui.set_width(card_w);
                                    let (tr, _) =
                                        ui.allocate_exact_size(vec2(card_w, 85.0), Sense::hover());
                                    ui.painter().rect_filled(
                                        tr,
                                        studio.radius_xs(),
                                        p.surface_sunken,
                                    );
                                    if let Some(wp) = wallpapers.iter().find(|w| w.id == spec.id)
                                        && let Some(tex) = thumbs.request_texture(wp) {
                                            ui.painter().image(
                                                tex,
                                                tr,
                                                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                                Color32::WHITE,
                                            );
                                        }
                                    ui.painter().rect_stroke(
                                        tr,
                                        studio.radius_xs(),
                                        Stroke::new(1.0, p.border),
                                        StrokeKind::Inside,
                                    );
                                    ui.add_space(4.0);
                                    ui.label(
                                        RichText::new(spec.title)
                                            .size(13.0)
                                            .strong()
                                            .color(p.text),
                                    );
                                })
                                .response
                                .interact(Sense::click());
                            resp.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::Role::Button,
                                    ui.is_enabled(),
                                    format!("Onboarding Shader: {}", spec.title),
                                )
                            });
                            if resp.clicked() {
                                state.selected_starter_id = Some(spec.id.to_string());
                            }
                        }
                    });
                }
                _ => {
                    ui.label(
                        RichText::new(tr(
                            lang,
                            "3. Khởi động cùng Windows & Kiến trúc khay 0 MB RAM",
                            "3. Windows Startup & 0 MB Tray Architecture",
                        ))
                        .size(14.5)
                        .strong()
                        .color(p.text),
                    );

                    Frame::new()
                        .fill(p.surface)
                        .stroke(Stroke::new(studio.hairline(), p.border))
                        .corner_radius(studio.radius_md())
                        .inner_margin(Margin::same(12))
                        .show(ui, |ui| {
                            let row_w = ui.available_width();
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.set_max_width((row_w - 64.0).max(200.0));
                                    ui.label(
                                        RichText::new(tr(
                                            lang,
                                            "Khởi động SoraAuraDaemon cùng Windows",
                                            "Start SoraAuraDaemon with Windows",
                                        ))
                                        .size(13.5)
                                        .strong()
                                        .color(p.text),
                                    );
                                    ui.label(
                                        RichText::new(tr(
                                            lang,
                                            "Đăng ký mục HKCU Run tiêu chuẩn. Khi đóng Sora Aura, UI thoát về 0.0 MB RAM trong khi hình nền vẫn chạy mượt qua Khay hệ thống.",
                                            "Registers a standard HKCU Run entry. Closing Sora Aura exits the UI to 0.0 MB RAM while your wallpapers stay live via the System Tray.",
                                        ))
                                        .size(12.0)
                                        .color(p.text_muted),
                                    );
                                });
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        toggle_switch(
                                            ui,
                                            p,
                                            &mut state.autostart,
                                            "Toggle: Start SoraAuraDaemon with Windows",
                                        );
                                    },
                                );
                            });
                        });

                    status_pill(
                        ui,
                        studio,
                        Icon::CheckCircle,
                        t.onb_offline_pill,
                        p.success_subtle,
                        p.on_success_subtle,
                    );
                }
            }

            // Footer navigation
            ui.horizontal(|ui| {
                if secondary_button(ui, p, studio, t.onb_skip, None)
                    .accessible_name("Onboarding: Skip")
                    .clicked()
                {
                    state.open = false;
                    actions.push(ViewAction::CompleteOnboarding {
                        rules: state.preset.to_rules(),
                        starter_wallpaper_id: None,
                        autostart: state.autostart,
                    });
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if state.step < 2 {
                        if primary_button(ui, p, studio, t.onb_next, Some(Icon::ChevronRight))
                            .accessible_name("Onboarding: Next")
                            .clicked()
                        {
                            state.step += 1;
                        }
                    } else if primary_button(
                        ui,
                        p,
                        studio,
                        t.onb_finish,
                        Some(Icon::CheckCircle),
                    )
                    .accessible_name("Onboarding: Finish Setup")
                    .clicked()
                    {
                        state.open = false;
                        actions.push(ViewAction::CompleteOnboarding {
                            rules: state.preset.to_rules(),
                            starter_wallpaper_id: state.selected_starter_id.clone(),
                            autostart: state.autostart,
                        });
                    }

                    if state.step > 0
                        && secondary_button(ui, p, studio, t.onb_back, Some(Icon::ChevronLeft))
                            .accessible_name("Onboarding: Back")
                            .clicked()
                    {
                        state.step -= 1;
                    }
                });
            });
        });

    if modal_resp.should_close() {
        state.open = false;
    }
}
