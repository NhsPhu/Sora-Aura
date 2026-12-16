//! Crisp 1.75px vector icon painter (Lucide-inspired clean-room geometry, zero emoji characters).

use egui::{Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, pos2, vec2};

/// Canonical icon identifiers used across Obsidian Studio chrome, badges, and actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    LibraryGrid,
    Monitor,
    Gauge,
    Playlist,
    Settings,
    VideoFilm,
    ShaderSpark,
    AnimatedLayers,
    StaticImage,
    Play,
    Pause,
    SkipBack,
    SkipForward,
    VolumeOn,
    VolumeMuted,
    Star,
    StarFilled,
    Trash,
    Search,
    Plus,
    ChevronDown,
    ChevronUp,
    ChevronLeft,
    ChevronRight,
    ArrowUp,
    ArrowDown,
    Refresh,
    CheckCircle,
    AlertTriangle,
    ErrorCircle,
    Close,
    Sliders,
    Folder,
    Reset,
    Shuffle,
    MonitorPerDisplay,
    MonitorClone,
    MonitorSpan,
    Taskbar,
    Widgets,
    Music,
    Clock,
    Weather,
    Cpu,
    AudioWave,
    Network,
    Timer,
    Lock,
    Unlock,
    Globe,
    Download,
    Sparkles,
    ExternalLink,
}

/// Allocates a square icon widget of `size` and paints it in `color`.
pub fn paint_icon_widget(ui: &mut egui::Ui, icon: Icon, size: f32, color: Color32) -> Rect {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), egui::Sense::hover());
    paint_icon(ui.painter(), rect, icon, color);
    rect
}

/// Paints a crisp 1.75px stroke outline vector icon inside `rect`.
pub fn paint_icon(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let s = rect.width().min(rect.height());
    let c = rect.center();
    let sw = (s * 0.11).clamp(1.25, 2.0);
    let stroke = Stroke::new(sw, color);
    let p = |nx: f32, ny: f32| -> Pos2 {
        pos2(c.x + (nx - 0.5) * s, c.y + (ny - 0.5) * s)
    };
    let r = |x0: f32, y0: f32, x1: f32, y1: f32| -> Rect {
        Rect::from_min_max(p(x0, y0), p(x1, y1))
    };

    match icon {
        Icon::LibraryGrid => {
            let rad = CornerRadius::same(1);
            painter.rect_stroke(r(0.14, 0.14, 0.44, 0.44), rad, stroke, StrokeKind::Inside);
            painter.rect_stroke(r(0.56, 0.14, 0.86, 0.44), rad, stroke, StrokeKind::Inside);
            painter.rect_stroke(r(0.14, 0.56, 0.44, 0.86), rad, stroke, StrokeKind::Inside);
            painter.rect_stroke(r(0.56, 0.56, 0.86, 0.86), rad, stroke, StrokeKind::Inside);
        }
        Icon::Monitor => {
            painter.rect_stroke(
                r(0.10, 0.16, 0.90, 0.68),
                CornerRadius::same(2),
                stroke,
                StrokeKind::Inside,
            );
            painter.line_segment([p(0.50, 0.68), p(0.50, 0.84)], stroke);
            painter.line_segment([p(0.32, 0.84), p(0.68, 0.84)], stroke);
        }
        Icon::Gauge => {
            painter.circle_stroke(p(0.50, 0.58), s * 0.36, stroke);
            painter.line_segment([p(0.50, 0.58), p(0.70, 0.36)], stroke);
            painter.circle_filled(p(0.50, 0.58), sw * 1.1, color);
        }
        Icon::Playlist => {
            painter.line_segment([p(0.14, 0.25), p(0.66, 0.25)], stroke);
            painter.line_segment([p(0.14, 0.50), p(0.60, 0.50)], stroke);
            painter.line_segment([p(0.14, 0.75), p(0.50, 0.75)], stroke);
            painter.add(Shape::convex_polygon(
                vec![p(0.66, 0.56), p(0.88, 0.69), p(0.66, 0.82)],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Settings => {
            painter.circle_stroke(c, s * 0.18, stroke);
            painter.circle_stroke(c, s * 0.35, stroke);
            for i in 0..4 {
                let a = (i as f32) * std::f32::consts::FRAC_PI_2;
                let dir = Vec2::angled(a);
                painter.line_segment([c + dir * (s * 0.33), c + dir * (s * 0.45)], stroke);
            }
        }
        Icon::VideoFilm => {
            painter.rect_stroke(
                r(0.12, 0.16, 0.88, 0.84),
                CornerRadius::same(2),
                stroke,
                StrokeKind::Inside,
            );
            painter.line_segment([p(0.30, 0.16), p(0.30, 0.84)], stroke);
            painter.line_segment([p(0.70, 0.16), p(0.70, 0.84)], stroke);
            painter.line_segment([p(0.12, 0.50), p(0.88, 0.50)], stroke);
        }
        Icon::ShaderSpark => {
            let pts = vec![
                p(0.50, 0.10),
                p(0.60, 0.40),
                p(0.90, 0.50),
                p(0.60, 0.60),
                p(0.50, 0.90),
                p(0.40, 0.60),
                p(0.10, 0.50),
                p(0.40, 0.40),
            ];
            painter.add(Shape::closed_line(pts, stroke));
        }
        Icon::AnimatedLayers => {
            painter.add(Shape::closed_line(
                vec![p(0.50, 0.16), p(0.86, 0.36), p(0.50, 0.56), p(0.14, 0.36)],
                stroke,
            ));
            painter.line_segment([p(0.14, 0.58), p(0.50, 0.78)], stroke);
            painter.line_segment([p(0.50, 0.78), p(0.86, 0.58)], stroke);
        }
        Icon::StaticImage => {
            painter.rect_stroke(
                r(0.14, 0.18, 0.86, 0.82),
                CornerRadius::same(2),
                stroke,
                StrokeKind::Inside,
            );
            painter.circle_filled(p(0.34, 0.38), s * 0.07, color);
            painter.line_segment([p(0.18, 0.76), p(0.45, 0.52)], stroke);
            painter.line_segment([p(0.45, 0.52), p(0.62, 0.66)], stroke);
            painter.line_segment([p(0.62, 0.66), p(0.82, 0.46)], stroke);
        }
        Icon::Play => {
            painter.add(Shape::convex_polygon(
                vec![p(0.28, 0.18), p(0.82, 0.50), p(0.28, 0.82)],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Pause => {
            painter.rect_filled(r(0.24, 0.20, 0.42, 0.80), CornerRadius::same(1), color);
            painter.rect_filled(r(0.58, 0.20, 0.76, 0.80), CornerRadius::same(1), color);
        }
        Icon::SkipBack => {
            painter.line_segment([p(0.24, 0.22), p(0.24, 0.78)], stroke);
            painter.add(Shape::convex_polygon(
                vec![p(0.76, 0.22), p(0.36, 0.50), p(0.76, 0.78)],
                color,
                Stroke::NONE,
            ));
        }
        Icon::SkipForward => {
            painter.line_segment([p(0.76, 0.22), p(0.76, 0.78)], stroke);
            painter.add(Shape::convex_polygon(
                vec![p(0.24, 0.22), p(0.64, 0.50), p(0.24, 0.78)],
                color,
                Stroke::NONE,
            ));
        }
        Icon::VolumeOn => {
            painter.add(Shape::closed_line(
                vec![
                    p(0.14, 0.38),
                    p(0.34, 0.38),
                    p(0.56, 0.20),
                    p(0.56, 0.80),
                    p(0.34, 0.62),
                    p(0.14, 0.62),
                ],
                stroke,
            ));
            painter.line_segment([p(0.72, 0.34), p(0.78, 0.50)], stroke);
            painter.line_segment([p(0.78, 0.50), p(0.72, 0.66)], stroke);
            painter.line_segment([p(0.84, 0.24), p(0.90, 0.50)], stroke);
            painter.line_segment([p(0.90, 0.50), p(0.84, 0.76)], stroke);
        }
        Icon::VolumeMuted => {
            painter.add(Shape::closed_line(
                vec![
                    p(0.12, 0.38),
                    p(0.30, 0.38),
                    p(0.50, 0.20),
                    p(0.50, 0.80),
                    p(0.30, 0.62),
                    p(0.12, 0.62),
                ],
                stroke,
            ));
            painter.line_segment([p(0.64, 0.34), p(0.88, 0.66)], stroke);
            painter.line_segment([p(0.88, 0.34), p(0.64, 0.66)], stroke);
        }
        Icon::Star | Icon::StarFilled => {
            let mut pts = Vec::with_capacity(10);
            for i in 0..10 {
                let angle = -std::f32::consts::FRAC_PI_2 + (i as f32) * std::f32::consts::PI / 5.0;
                let rad = if i % 2 == 0 { s * 0.40 } else { s * 0.18 };
                pts.push(c + Vec2::angled(angle) * rad);
            }
            if icon == Icon::StarFilled {
                // Draw 5 star triangles from center for clean convex fill
                for i in 0..5 {
                    let prev = pts[(i * 2 + 9) % 10];
                    let tip = pts[i * 2];
                    let next = pts[i * 2 + 1];
                    painter.add(Shape::convex_polygon(
                        vec![c, prev, tip, next],
                        color,
                        Stroke::NONE,
                    ));
                }
            } else {
                painter.add(Shape::closed_line(pts, stroke));
            }
        }
        Icon::Trash => {
            painter.line_segment([p(0.18, 0.26), p(0.82, 0.26)], stroke);
            painter.line_segment([p(0.38, 0.16), p(0.62, 0.16)], stroke);
            painter.rect_stroke(
                r(0.24, 0.26, 0.76, 0.84),
                CornerRadius::same(1),
                stroke,
                StrokeKind::Inside,
            );
            painter.line_segment([p(0.42, 0.42), p(0.42, 0.70)], stroke);
            painter.line_segment([p(0.58, 0.42), p(0.58, 0.70)], stroke);
        }
        Icon::Search => {
            painter.circle_stroke(p(0.44, 0.44), s * 0.26, stroke);
            painter.line_segment([p(0.64, 0.64), p(0.86, 0.86)], stroke);
        }
        Icon::Plus => {
            painter.line_segment([p(0.50, 0.18), p(0.50, 0.82)], stroke);
            painter.line_segment([p(0.18, 0.50), p(0.82, 0.50)], stroke);
        }
        Icon::ChevronDown => {
            painter.line_segment([p(0.24, 0.36), p(0.50, 0.64)], stroke);
            painter.line_segment([p(0.50, 0.64), p(0.76, 0.36)], stroke);
        }
        Icon::ChevronUp => {
            painter.line_segment([p(0.24, 0.64), p(0.50, 0.36)], stroke);
            painter.line_segment([p(0.50, 0.36), p(0.76, 0.64)], stroke);
        }
        Icon::ChevronLeft => {
            painter.line_segment([p(0.62, 0.24), p(0.36, 0.50)], stroke);
            painter.line_segment([p(0.36, 0.50), p(0.62, 0.76)], stroke);
        }
        Icon::ChevronRight => {
            painter.line_segment([p(0.38, 0.24), p(0.64, 0.50)], stroke);
            painter.line_segment([p(0.64, 0.50), p(0.38, 0.76)], stroke);
        }
        Icon::ArrowUp => {
            painter.line_segment([p(0.50, 0.80), p(0.50, 0.20)], stroke);
            painter.line_segment([p(0.26, 0.44), p(0.50, 0.20)], stroke);
            painter.line_segment([p(0.74, 0.44), p(0.50, 0.20)], stroke);
        }
        Icon::ArrowDown => {
            painter.line_segment([p(0.50, 0.20), p(0.50, 0.80)], stroke);
            painter.line_segment([p(0.26, 0.56), p(0.50, 0.80)], stroke);
            painter.line_segment([p(0.74, 0.56), p(0.50, 0.80)], stroke);
        }
        Icon::Refresh | Icon::Reset => {
            painter.circle_stroke(c, s * 0.32, stroke);
            painter.line_segment([p(0.70, 0.16), p(0.84, 0.32)], stroke);
            painter.line_segment([p(0.84, 0.32), p(0.64, 0.36)], stroke);
        }
        Icon::CheckCircle => {
            painter.circle_stroke(c, s * 0.38, stroke);
            painter.line_segment([p(0.30, 0.52), p(0.44, 0.66)], stroke);
            painter.line_segment([p(0.44, 0.66), p(0.70, 0.36)], stroke);
        }
        Icon::AlertTriangle => {
            painter.add(Shape::closed_line(
                vec![p(0.50, 0.14), p(0.88, 0.82), p(0.12, 0.82)],
                stroke,
            ));
            painter.line_segment([p(0.50, 0.38), p(0.50, 0.58)], stroke);
            painter.circle_filled(p(0.50, 0.70), sw * 0.9, color);
        }
        Icon::ErrorCircle => {
            painter.circle_stroke(c, s * 0.38, stroke);
            painter.line_segment([p(0.34, 0.34), p(0.66, 0.66)], stroke);
            painter.line_segment([p(0.66, 0.34), p(0.34, 0.66)], stroke);
        }
        Icon::Close => {
            painter.line_segment([p(0.24, 0.24), p(0.76, 0.76)], stroke);
            painter.line_segment([p(0.76, 0.24), p(0.24, 0.76)], stroke);
        }
        Icon::Sliders => {
            painter.line_segment([p(0.14, 0.30), p(0.86, 0.30)], stroke);
            painter.line_segment([p(0.14, 0.70), p(0.86, 0.70)], stroke);
            painter.circle_filled(p(0.36, 0.30), sw * 1.4, color);
            painter.circle_filled(p(0.66, 0.70), sw * 1.4, color);
        }
        Icon::Folder => {
            painter.add(Shape::closed_line(
                vec![
                    p(0.12, 0.24),
                    p(0.42, 0.24),
                    p(0.50, 0.34),
                    p(0.88, 0.34),
                    p(0.88, 0.80),
                    p(0.12, 0.80),
                ],
                stroke,
            ));
        }
        Icon::Shuffle => {
            painter.line_segment([p(0.16, 0.30), p(0.42, 0.30)], stroke);
            painter.line_segment([p(0.42, 0.30), p(0.60, 0.70)], stroke);
            painter.line_segment([p(0.60, 0.70), p(0.84, 0.70)], stroke);
            painter.line_segment([p(0.16, 0.70), p(0.42, 0.70)], stroke);
            painter.line_segment([p(0.42, 0.70), p(0.60, 0.30)], stroke);
            painter.line_segment([p(0.60, 0.30), p(0.84, 0.30)], stroke);
        }
        Icon::MonitorPerDisplay => {
            painter.rect_stroke(r(0.10, 0.22, 0.45, 0.74), CornerRadius::same(1), stroke, StrokeKind::Inside);
            painter.rect_stroke(r(0.55, 0.22, 0.90, 0.74), CornerRadius::same(1), stroke, StrokeKind::Inside);
        }
        Icon::MonitorClone => {
            painter.rect_stroke(r(0.14, 0.16, 0.64, 0.62), CornerRadius::same(1), stroke, StrokeKind::Inside);
            painter.rect_stroke(r(0.36, 0.38, 0.86, 0.84), CornerRadius::same(1), stroke, StrokeKind::Inside);
        }
        Icon::MonitorSpan => {
            painter.rect_stroke(r(0.08, 0.24, 0.92, 0.76), CornerRadius::same(2), stroke, StrokeKind::Inside);
            painter.line_segment([p(0.24, 0.50), p(0.76, 0.50)], stroke);
            painter.line_segment([p(0.34, 0.38), p(0.22, 0.50)], stroke);
            painter.line_segment([p(0.34, 0.62), p(0.22, 0.50)], stroke);
            painter.line_segment([p(0.66, 0.38), p(0.78, 0.50)], stroke);
            painter.line_segment([p(0.66, 0.62), p(0.78, 0.50)], stroke);
        }
        Icon::Taskbar => {
            // Desktop screen outline with crisp translucent-style bottom taskbar & telemetry pill
            painter.rect_stroke(
                r(0.10, 0.16, 0.90, 0.84),
                CornerRadius::same(2),
                stroke,
                StrokeKind::Inside,
            );
            painter.line_segment([p(0.10, 0.62), p(0.90, 0.62)], stroke);
            painter.rect_filled(r(0.18, 0.69, 0.30, 0.77), CornerRadius::same(1), color);
            painter.rect_filled(r(0.38, 0.69, 0.50, 0.77), CornerRadius::same(1), color);
            painter.line_segment([p(0.60, 0.73), p(0.82, 0.73)], stroke);
        }
        Icon::Widgets => {
            // 4-tile asymmetric bento desktop widget grid
            let rad = CornerRadius::same(2);
            painter.rect_stroke(r(0.12, 0.12, 0.52, 0.52), rad, stroke, StrokeKind::Inside);
            painter.rect_stroke(r(0.62, 0.12, 0.88, 0.38), rad, stroke, StrokeKind::Inside);
            painter.rect_stroke(r(0.12, 0.62, 0.38, 0.88), rad, stroke, StrokeKind::Inside);
            painter.rect_stroke(r(0.48, 0.48, 0.88, 0.88), rad, stroke, StrokeKind::Inside);
            painter.circle_filled(p(0.32, 0.32), sw * 0.9, color);
        }
        Icon::Music => {
            // Crisp beamed eighth-note pair
            painter.line_segment([p(0.36, 0.72), p(0.36, 0.24)], stroke);
            painter.line_segment([p(0.78, 0.64), p(0.78, 0.18)], stroke);
            painter.line_segment([p(0.36, 0.24), p(0.78, 0.18)], stroke);
            painter.circle_filled(p(0.28, 0.74), s * 0.10, color);
            painter.circle_filled(p(0.70, 0.66), s * 0.10, color);
        }
        Icon::Clock => {
            painter.circle_stroke(c, s * 0.38, stroke);
            painter.line_segment([c, p(0.50, 0.28)], stroke);
            painter.line_segment([c, p(0.68, 0.56)], stroke);
            painter.circle_filled(c, sw * 0.8, color);
        }
        Icon::Weather => {
            // Crisp sun behind cloud
            painter.circle_stroke(p(0.64, 0.34), s * 0.14, stroke);
            painter.line_segment([p(0.64, 0.12), p(0.64, 0.16)], stroke);
            painter.line_segment([p(0.84, 0.34), p(0.88, 0.34)], stroke);
            painter.line_segment([p(0.78, 0.20), p(0.82, 0.16)], stroke);
            painter.add(Shape::closed_line(
                vec![
                    p(0.20, 0.78),
                    p(0.74, 0.78),
                    p(0.82, 0.68),
                    p(0.74, 0.54),
                    p(0.58, 0.50),
                    p(0.46, 0.38),
                    p(0.28, 0.44),
                    p(0.20, 0.58),
                ],
                stroke,
            ));
        }
        Icon::Cpu => {
            // Processor die + perimeter pins
            painter.rect_stroke(r(0.24, 0.24, 0.76, 0.76), CornerRadius::same(2), stroke, StrokeKind::Inside);
            painter.rect_filled(r(0.40, 0.40, 0.60, 0.60), CornerRadius::same(1), color);
            for t in [0.36, 0.64] {
                painter.line_segment([p(t, 0.10), p(t, 0.24)], stroke);
                painter.line_segment([p(t, 0.76), p(t, 0.90)], stroke);
                painter.line_segment([p(0.10, t), p(0.24, t)], stroke);
                painter.line_segment([p(0.76, t), p(0.90, t)], stroke);
            }
        }
        Icon::AudioWave => {
            // 5-bar symmetric spectrum equalizer
            let bars = [
                (0.18, 0.38, 0.62),
                (0.34, 0.24, 0.76),
                (0.50, 0.14, 0.86),
                (0.66, 0.28, 0.72),
                (0.82, 0.40, 0.60),
            ];
            for (x, y0, y1) in bars {
                painter.line_segment([p(x, y0), p(x, y1)], stroke);
            }
        }
        Icon::Network => {
            // Dual throughput arrows (download left, upload right)
            painter.line_segment([p(0.34, 0.20), p(0.34, 0.78)], stroke);
            painter.line_segment([p(0.18, 0.60), p(0.34, 0.78)], stroke);
            painter.line_segment([p(0.50, 0.60), p(0.34, 0.78)], stroke);
            painter.line_segment([p(0.68, 0.80), p(0.68, 0.22)], stroke);
            painter.line_segment([p(0.52, 0.40), p(0.68, 0.22)], stroke);
            painter.line_segment([p(0.84, 0.40), p(0.68, 0.22)], stroke);
        }
        Icon::Timer => {
            // Stopwatch dial with top crown & hand
            painter.line_segment([p(0.40, 0.14), p(0.60, 0.14)], stroke);
            painter.line_segment([p(0.50, 0.14), p(0.50, 0.22)], stroke);
            painter.line_segment([p(0.76, 0.26), p(0.84, 0.18)], stroke);
            painter.circle_stroke(p(0.50, 0.56), s * 0.34, stroke);
            painter.line_segment([p(0.50, 0.56), p(0.66, 0.40)], stroke);
            painter.circle_filled(p(0.50, 0.56), sw * 0.85, color);
        }
        Icon::Lock => {
            // Crisp padlock body + closed U-shackle + keyhole dot
            painter.rect_stroke(
                r(0.20, 0.46, 0.80, 0.88),
                CornerRadius::same(2),
                stroke,
                StrokeKind::Inside,
            );
            let shackle = vec![
                p(0.32, 0.46),
                p(0.32, 0.28),
                p(0.38, 0.18),
                p(0.50, 0.14),
                p(0.62, 0.18),
                p(0.68, 0.28),
                p(0.68, 0.46),
            ];
            painter.add(Shape::line(shackle, stroke));
            painter.circle_filled(p(0.50, 0.67), sw * 0.95, color);
        }
        Icon::Unlock => {
            // Padlock body + open right-lifted U-shackle
            painter.rect_stroke(
                r(0.20, 0.46, 0.80, 0.88),
                CornerRadius::same(2),
                stroke,
                StrokeKind::Inside,
            );
            let shackle = vec![
                p(0.32, 0.46),
                p(0.32, 0.28),
                p(0.38, 0.18),
                p(0.50, 0.14),
                p(0.62, 0.18),
                p(0.68, 0.28),
            ];
            painter.add(Shape::line(shackle, stroke));
            painter.circle_filled(p(0.50, 0.67), sw * 0.95, color);
        }
        Icon::Globe => {
            // Crisp globe outline with equator + central meridian arcs
            painter.circle_stroke(c, s * 0.38, stroke);
            painter.line_segment([p(0.14, 0.50), p(0.86, 0.50)], stroke);
            painter.line_segment([p(0.50, 0.12), p(0.50, 0.88)], stroke);
            painter.add(Shape::line(
                vec![
                    p(0.50, 0.12),
                    p(0.32, 0.32),
                    p(0.30, 0.50),
                    p(0.32, 0.68),
                    p(0.50, 0.88),
                ],
                Stroke::new(sw * 0.85, color),
            ));
            painter.add(Shape::line(
                vec![
                    p(0.50, 0.12),
                    p(0.68, 0.32),
                    p(0.70, 0.50),
                    p(0.68, 0.68),
                    p(0.50, 0.88),
                ],
                Stroke::new(sw * 0.85, color),
            ));
        }
        Icon::Download => {
            // Downward arrow into crisp tray
            painter.line_segment([p(0.50, 0.16), p(0.50, 0.64)], stroke);
            painter.line_segment([p(0.32, 0.48), p(0.50, 0.66)], stroke);
            painter.line_segment([p(0.68, 0.48), p(0.50, 0.66)], stroke);
            painter.add(Shape::line(
                vec![p(0.16, 0.68), p(0.16, 0.84), p(0.84, 0.84), p(0.84, 0.68)],
                stroke,
            ));
        }
        Icon::Sparkles => {
            // Primary 4-point star + secondary micro-sparkle top-right
            let big = vec![
                p(0.42, 0.14),
                p(0.50, 0.42),
                p(0.76, 0.50),
                p(0.50, 0.58),
                p(0.42, 0.86),
                p(0.34, 0.58),
                p(0.08, 0.50),
                p(0.34, 0.42),
            ];
            painter.add(Shape::closed_line(big, stroke));
            painter.line_segment([p(0.78, 0.14), p(0.78, 0.32)], stroke);
            painter.line_segment([p(0.69, 0.23), p(0.87, 0.23)], stroke);
        }
        Icon::ExternalLink => {
            // Open box with diagonal launch arrow
            painter.add(Shape::line(
                vec![
                    p(0.52, 0.20),
                    p(0.18, 0.20),
                    p(0.18, 0.82),
                    p(0.80, 0.82),
                    p(0.80, 0.48),
                ],
                stroke,
            ));
            painter.line_segment([p(0.48, 0.52), p(0.84, 0.16)], stroke);
            painter.line_segment([p(0.62, 0.16), p(0.84, 0.16)], stroke);
            painter.line_segment([p(0.84, 0.16), p(0.84, 0.38)], stroke);
        }
    }
}

/// Maps a [`rwe_core::DesktopWidgetKind`] to its canonical vector icon.
pub const fn icon_for_desktop_widget(kind: rwe_core::DesktopWidgetKind) -> Icon {
    match kind {
        rwe_core::DesktopWidgetKind::Music => Icon::Music,
        rwe_core::DesktopWidgetKind::ClockCalendar => Icon::Clock,
        rwe_core::DesktopWidgetKind::Weather => Icon::Weather,
        rwe_core::DesktopWidgetKind::SystemMonitor => Icon::Cpu,
        rwe_core::DesktopWidgetKind::AudioVisualizer => Icon::AudioWave,
        rwe_core::DesktopWidgetKind::NetworkBattery => Icon::Network,
        rwe_core::DesktopWidgetKind::CountdownTimer => Icon::Timer,
    }
}

/// Maps a [`rwe_core::WallpaperKind`] to its canonical vector icon.
pub const fn icon_for_kind(kind: rwe_core::WallpaperKind) -> Icon {
    match kind {
        rwe_core::WallpaperKind::Video => Icon::VideoFilm,
        rwe_core::WallpaperKind::WgslShader => Icon::ShaderSpark,
        rwe_core::WallpaperKind::AnimatedImage => Icon::AnimatedLayers,
        rwe_core::WallpaperKind::StaticImage => Icon::StaticImage,
    }
}
