//! S09 Import Media & Wallpaper Engine `project.json` Modal:
//! native `rfd 0.18` multi-file & folder pickers, window drag-and-drop support, Link vs Copy
//! toggle, and clean pre-import compatibility report (highlighting rejected `.pkg`/`.exe`/`web`).

use std::path::PathBuf;

use egui::{Frame, Id, Margin, Modal, RichText, Stroke};
use rwe_core::ipc::ImportMode;
use rwe_core::{CompatStatus, UiLanguage, scan_import_path};

use crate::i18n::UiText;
use crate::icons::Icon;
use crate::logic::format_count;
use crate::theme::{StudioTheme, ThemePalette};
use crate::views::ViewAction;
use crate::widgets::{
    icon_button, modal_frame, primary_button, secondary_button, segmented_control, status_pill,
};

#[derive(Debug, Clone)]
pub struct ScannedEntry {
    pub path: PathBuf,
    pub title: String,
    pub kind_label: String,
    pub supported: bool,
    pub note: Option<String>,
    pub property_count: usize,
}

#[derive(Debug, Default)]
pub struct ImportModalState {
    pub open: bool,
    pub mode: ImportMode,
    pub pending_paths: Vec<PathBuf>,
    pub scanned: Vec<ScannedEntry>,
    pub scan_errors: Vec<String>,
}

impl ImportModalState {
    /// Adds paths from `rfd` or drag-and-drop and updates the clean-room compatibility preview.
    pub fn add_paths(&mut self, paths: Vec<PathBuf>) {
        for p in paths {
            if !self.pending_paths.contains(&p) {
                self.pending_paths.push(p);
            }
        }
        self.rescan();
    }

    pub fn clear(&mut self) {
        self.pending_paths.clear();
        self.scanned.clear();
        self.scan_errors.clear();
    }

    fn rescan(&mut self) {
        self.scanned.clear();
        self.scan_errors.clear();

        for path in &self.pending_paths {
            match scan_import_path(path) {
                Ok(items) => {
                    if items.is_empty() {
                        self.scan_errors.push(format!(
                            "No supported media or project.json found in '{}'",
                            path.display()
                        ));
                    }
                    for item in items {
                        self.scanned.push(ScannedEntry {
                            path: PathBuf::from(&item.wallpaper.source_path),
                            title: item.wallpaper.title,
                            kind_label: item.wallpaper.kind.badge_label().to_string(),
                            supported: item.wallpaper.compat_status != CompatStatus::Unsupported,
                            note: item.wallpaper.compat_note,
                            property_count: item.properties.len(),
                        });
                    }
                }
                Err(err) => {
                    self.scanned.push(ScannedEntry {
                        path: path.clone(),
                        title: path
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("Blocked / Unsupported")
                            .to_string(),
                        kind_label: "Rejected".to_string(),
                        supported: false,
                        note: Some(err.to_string()),
                        property_count: 0,
                    });
                }
            }
        }
    }
}

pub fn show_import_modal(
    ctx: &egui::Context,
    p: &ThemePalette,
    studio: &StudioTheme,
    lang: UiLanguage,
    state: &mut ImportModalState,
    actions: &mut Vec<ViewAction>,
) {
    if !state.open {
        return;
    }
    let t = UiText::for_lang(lang);

    let modal_resp = Modal::new(Id::unique("import_media_modal"))
        .backdrop_color(p.modal_scrim())
        .frame(modal_frame(p, studio))
        .show(ctx, |ui| {
            ui.set_width(520.0);
            ui.spacing_mut().item_spacing.y = 10.0;

            // Header
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t.imp_title)
                        .size(16.0)
                        .strong()
                        .color(p.text),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_button(
                        ui,
                        p,
                        studio,
                        Icon::Close,
                        false,
                        28.0,
                        "Close import modal",
                    )
                    .clicked()
                    {
                        state.open = false;
                    }
                });
            });

            ui.label(
                RichText::new(t.imp_desc)
                    .size(12.5)
                    .color(p.text_secondary),
            );

            // Native rfd 0.18 pickers
            Frame::new()
                .fill(p.surface_sunken)
                .stroke(Stroke::new(studio.hairline(), p.border_strong))
                .corner_radius(studio.radius_md())
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if primary_button(
                            ui,
                            p,
                            studio,
                            t.imp_add_files,
                            Some(Icon::Plus),
                        )
                        .clicked()
                            && let Some(files) = rfd::FileDialog::new()
                                .add_filter(
                                    "Wallpapers",
                                    &[
                                        "mp4", "webm", "mkv", "mov", "gif", "webp", "png", "jpg",
                                        "jpeg", "bmp", "wgsl",
                                    ],
                                )
                                .pick_files()
                            {
                                state.add_paths(files);
                            }

                        if secondary_button(
                            ui,
                            p,
                            studio,
                            t.imp_add_folder,
                            Some(Icon::Folder),
                        )
                        .clicked()
                            && let Some(folder) = rfd::FileDialog::new().pick_folder() {
                                state.add_paths(vec![folder]);
                            }

                        if !state.pending_paths.is_empty()
                            && secondary_button(ui, p, studio, t.imp_clear_list, Some(Icon::Trash))
                                .clicked()
                        {
                            state.clear();
                        }
                    });
                });

            // Link vs Copy toggle
            ui.horizontal(|ui| {
                ui.label(RichText::new(t.imp_mode).size(13.0).color(p.text_secondary));
                segmented_control(
                    ui,
                    p,
                    studio,
                    &mut state.mode,
                    &[
                        (ImportMode::Link, t.imp_mode_link, None),
                        (ImportMode::Copy, t.imp_mode_copy, None),
                    ],
                );
            });

            // Compatibility Report
            let supported_count = state.scanned.iter().filter(|e| e.supported).count();
            let rejected_count = state.scanned.len().saturating_sub(supported_count);

            if !state.scanned.is_empty() || !state.scan_errors.is_empty() {
                ui.horizontal(|ui| {
                    let sup_label = match lang {
                        UiLanguage::Vietnamese => format!("{supported_count} mục hợp lệ"),
                        UiLanguage::English => format!("{supported_count} Supported"),
                    };
                    status_pill(
                        ui,
                        studio,
                        Icon::CheckCircle,
                        &sup_label,
                        p.success_subtle,
                        p.on_success_subtle,
                    );
                    if rejected_count > 0 {
                        let rej_label = match lang {
                            UiLanguage::Vietnamese => format!("{rejected_count} không hỗ trợ"),
                            UiLanguage::English => format!("{rejected_count} Rejected / Unsupported"),
                        };
                        status_pill(
                            ui,
                            studio,
                            Icon::AlertTriangle,
                            &rej_label,
                            p.danger_subtle,
                            p.on_danger_subtle,
                        );
                    }
                });

                egui::ScrollArea::vertical()
                    .id_salt("import_compat_report")
                    .max_height(210.0)
                    .show(ui, |ui| {
                        for err in &state.scan_errors {
                            ui.label(RichText::new(err).size(12.0).color(p.warning));
                        }
                        for entry in &state.scanned {
                            let row_resp = Frame::new()
                                .fill(if entry.supported {
                                    p.surface
                                } else {
                                    p.danger_subtle
                                })
                                .stroke(Stroke::new(
                                    studio.hairline(),
                                    if entry.supported {
                                        p.border
                                    } else {
                                        p.danger
                                    },
                                ))
                                .corner_radius(studio.radius_sm())
                                .inner_margin(Margin::symmetric(10, 6))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.vertical(|ui| {
                                            ui.label(
                                                RichText::new(&entry.title)
                                                    .size(13.0)
                                                    .strong()
                                                    .color(if entry.supported {
                                                        p.text
                                                    } else {
                                                        p.on_danger_subtle
                                                    }),
                                            );
                                            if let Some(note) = entry.note.as_deref() {
                                                ui.label(
                                                    RichText::new(note)
                                                        .size(11.5)
                                                        .color(p.on_danger_subtle),
                                                );
                                            } else {
                                                let props_txt = if entry.property_count > 0 {
                                                    format!(
                                                        " · {}",
                                                        format_count(
                                                            entry.property_count,
                                                            "property",
                                                            "properties"
                                                        )
                                                    )
                                                } else {
                                                    String::new()
                                                };
                                                ui.label(
                                                    RichText::new(format!(
                                                        "{}{}",
                                                        entry.kind_label, props_txt
                                                    ))
                                                    .size(11.5)
                                                    .color(p.text_muted),
                                                );
                                            }
                                        });
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if entry.supported {
                                                    status_pill(
                                                        ui,
                                                        studio,
                                                        Icon::CheckCircle,
                                                        t.imp_ready,
                                                        p.success_subtle,
                                                        p.on_success_subtle,
                                                    );
                                                } else {
                                                    status_pill(
                                                        ui,
                                                        studio,
                                                        Icon::ErrorCircle,
                                                        t.imp_skipped,
                                                        p.danger_subtle,
                                                        p.on_danger_subtle,
                                                    );
                                                }
                                            },
                                        );
                                    });
                                })
                                .response;
                            row_resp.on_hover_text(entry.path.display().to_string());
                            ui.add_space(4.0);
                        }
                    });
            }

            // Footer actions
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let can_import = supported_count > 0;
                    let import_btn_label = match lang {
                        UiLanguage::Vietnamese => format!("Nhập {supported_count} mục hợp lệ"),
                        UiLanguage::English => format!("Import {supported_count} Supported"),
                    };
                    ui.add_enabled_ui(can_import, |ui| {
                        if primary_button(
                            ui,
                            p,
                            studio,
                            &import_btn_label,
                            Some(Icon::CheckCircle),
                        )
                        .clicked()
                        {
                            let paths = state.pending_paths.clone();
                            let mode = state.mode;
                            state.clear();
                            state.open = false;
                            actions.push(ViewAction::ExecuteImport { paths, mode });
                        }
                    });
                    if secondary_button(ui, p, studio, t.imp_cancel, None).clicked() {
                        state.open = false;
                    }
                });
            });
        });

    if modal_resp.should_close() {
        state.open = false;
    }
}
