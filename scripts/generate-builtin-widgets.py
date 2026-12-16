#!/usr/bin/env python3
"""Deterministic generator for all 31 built-in Sora Aura `.soraw` widget packages.

Generates clean-room original declarative widget packages under `assets/widgets/<id>/`:
  - manifest.toml
  - style.toml
  - layout.json
  - properties.json
  - bindings.json
  - animations.json
  - preview.png (240x140 stylized PNG rendered with pure Python stdlib zlib/struct)

Zero external dependencies required.
"""

from __future__ import annotations

import json
import math
import os
import struct
import zlib
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parent.parent
WIDGETS_DIR = REPO_ROOT / "assets" / "widgets"


# ---------------------------------------------------------------------------
# Pure-Python deterministic PNG generator (240x140 RGBA stylized previews)
# ---------------------------------------------------------------------------

def _hex_to_rgba(hex_color: str) -> tuple[int, int, int, int]:
    h = hex_color.lstrip("#")
    if len(h) == 6:
        return (int(h[0:2], 16), int(h[2:4], 16), int(h[4:6], 16), 255)
    if len(h) == 8:
        return (int(h[0:2], 16), int(h[2:4], 16), int(h[4:6], 16), int(h[6:8], 16))
    return (22, 27, 38, 255)


def _blend(dst: tuple[int, int, int], src: tuple[int, int, int, int], alpha_mul: float = 1.0) -> tuple[int, int, int]:
    a = max(0.0, min(1.0, (src[3] / 255.0) * alpha_mul))
    inv = 1.0 - a
    return (
        int(dst[0] * inv + src[0] * a),
        int(dst[1] * inv + src[1] * a),
        int(dst[2] * inv + src[2] * a),
    )


def _png_chunk(tag: bytes, data: bytes) -> bytes:
    crc = zlib.crc32(tag + data) & 0xFFFFFFFF
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)


def _encode_png_rgb(width: int, height: int, pixels: bytearray) -> bytes:
    raw = bytearray()
    stride = width * 3
    for y in range(height):
        raw.append(0)  # filter type 0 (None)
        start = y * stride
        raw.extend(pixels[start : start + stride])
    compressed = zlib.compress(bytes(raw), level=6)
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + _png_chunk(b"IHDR", ihdr)
        + _png_chunk(b"IDAT", compressed)
        + _png_chunk(b"IEND", b"")
    )


def render_preview_png(
    category: str,
    template_slug: str,
    style: dict[str, Any],
    width: int = 240,
    height: int = 140,
) -> bytes:
    """Renders a crisp, deterministic 240x140 stylized preview PNG for a widget package."""
    bg_top = _hex_to_rgba(style["bg_top"])
    bg_bot = _hex_to_rgba(style["bg_bottom"])
    accent = _hex_to_rgba(style["accent"])
    accent2 = _hex_to_rgba(style["accent_secondary"])
    text_pri = _hex_to_rgba(style["text_primary"])
    text_mut = _hex_to_rgba(style["text_muted"])

    # Base obsidian backdrop + subtle card frame
    buf = bytearray(width * height * 3)
    card_x0, card_y0, card_x1, card_y1 = 16, 14, width - 16, height - 14
    card_r = min(18.0, float(style.get("radius", 16.0)))

    def inside_rounded(x: int, y: int, x0: int, y0: int, x1: int, y1: int, r: float) -> float:
        dx = max(x0 + r - x, 0.0, x - (x1 - r))
        dy = max(y0 + r - y, 0.0, y - (y1 - r))
        dist = math.hypot(dx, dy) - r
        return dist

    for y in range(height):
        ty = y / max(1, height - 1)
        # Wallpaper-like deep slate ambient background
        base_r = int(9 + 10 * ty)
        base_g = int(12 + 12 * ty)
        base_b = int(20 + 18 * ty)
        for x in range(width):
            tx = x / max(1, width - 1)
            # Subtle ambient glow orb from accent
            glow = math.exp(-(((tx - 0.25) ** 2 + (ty - 0.25) ** 2) * 5.0))
            r = min(255, int(base_r + accent[0] * 0.14 * glow))
            g = min(255, int(base_g + accent[1] * 0.14 * glow))
            b = min(255, int(base_b + accent[2] * 0.14 * glow))

            dist = inside_rounded(x, y, card_x0, card_y0, card_x1, card_y1, card_r)
            if dist <= 0.0:
                ct = (y - card_y0) / max(1, card_y1 - card_y0)
                cr = int(bg_top[0] * (1 - ct) + bg_bot[0] * ct)
                cg = int(bg_top[1] * (1 - ct) + bg_bot[1] * ct)
                cb = int(bg_top[2] * (1 - ct) + bg_bot[2] * ct)
                r, g, b = _blend((r, g, b), (cr, cg, cb, 225))
                if dist >= -1.6:
                    r, g, b = _blend((r, g, b), (accent[0], accent[1], accent[2], 140))

            idx = (y * width + x) * 3
            buf[idx] = r
            buf[idx + 1] = g
            buf[idx + 2] = b

    def put_rect(x0: int, y0: int, x1: int, y1: int, col: tuple[int, int, int, int], alpha: float = 1.0) -> None:
        for yy in range(max(0, y0), min(height, y1)):
            for xx in range(max(0, x0), min(width, x1)):
                idx = (yy * width + xx) * 3
                r, g, b = _blend((buf[idx], buf[idx + 1], buf[idx + 2]), col, alpha)
                buf[idx], buf[idx + 1], buf[idx + 2] = r, g, b

    def put_ring(cx: float, cy: float, r_out: float, r_in: float, col: tuple[int, int, int, int], max_angle: float = 2 * math.pi) -> None:
        x0 = max(0, int(cx - r_out - 2))
        x1 = min(width, int(cx + r_out + 2))
        y0 = max(0, int(cy - r_out - 2))
        y1 = min(height, int(cy + r_out + 2))
        for yy in range(y0, y1):
            for xx in range(x0, x1):
                d = math.hypot(xx - cx, yy - cy)
                if r_in <= d <= r_out:
                    ang = (math.atan2(yy - cy, xx - cx) + math.pi / 2) % (2 * math.pi)
                    if ang <= max_angle:
                        idx = (yy * width + xx) * 3
                        r, g, b = _blend((buf[idx], buf[idx + 1], buf[idx + 2]), col, 0.95)
                        buf[idx], buf[idx + 1], buf[idx + 2] = r, g, b

    # Category-specific clean geometric preview glyphs
    if category == "clock":
        if "analog" in template_slug:
            put_ring(120, 70, 42, 39, accent, 2 * math.pi)
            put_ring(120, 70, 34, 32, text_mut, 2 * math.pi)
            put_rect(119, 42, 121, 71, text_pri)
            put_rect(120, 69, 144, 71, accent)
        elif "flip" in template_slug:
            put_rect(42, 34, 114, 102, (28, 36, 52, 240))
            put_rect(126, 34, 198, 102, (28, 36, 52, 240))
            put_rect(42, 67, 198, 69, (8, 12, 18, 255))
            put_rect(54, 48, 102, 88, text_pri, 0.85)
            put_rect(138, 48, 186, 88, accent, 0.9)
        elif "vertical" in template_slug:
            put_rect(94, 24, 146, 62, text_pri, 0.9)
            put_rect(94, 70, 146, 108, accent, 0.9)
            put_rect(86, 114, 154, 118, text_mut, 0.6)
        else:
            put_rect(36, 34, 152, 74, text_pri, 0.92)
            put_rect(160, 48, 200, 74, accent, 0.88)
            put_rect(36, 86, 168, 94, text_mut, 0.65)
            put_rect(36, 104, 112, 110, accent2, 0.75)
    elif category == "music":
        if "vinyl" in template_slug:
            put_ring(66, 70, 38, 12, (24, 30, 42, 255), 2 * math.pi)
            put_ring(66, 70, 38, 35, accent, 2 * math.pi)
            put_ring(66, 70, 12, 0, accent2, 2 * math.pi)
        else:
            put_rect(32, 34, 96, 98, accent2, 0.85)
            put_rect(40, 42, 88, 90, accent, 0.45)
        put_rect(112, 40, 204, 52, text_pri, 0.92)
        put_rect(112, 58, 178, 66, text_mut, 0.7)
        put_rect(112, 82, 206, 87, text_mut, 0.35)
        put_rect(112, 82, 172, 87, accent, 0.95)
        for bx in (122, 152, 182):
            put_rect(bx, 96, bx + 14, 106, text_pri, 0.75)
    elif category == "system":
        if "radial" in template_slug:
            put_ring(64, 70, 28, 22, accent, 4.5)
            put_ring(120, 70, 28, 22, accent2, 3.6)
            put_ring(176, 70, 28, 22, text_pri, 5.1)
        else:
            # Sparkline / dual bars
            for i in range(18):
                bx = 34 + i * 9
                h = int(14 + 34 * (0.5 + 0.45 * math.sin(i * 0.55 + len(template_slug))))
                put_rect(bx, 98 - h, bx + 6, 98, accent if i % 2 == 0 else accent2, 0.85)
            put_rect(34, 30, 120, 38, text_pri, 0.88)
            put_rect(34, 108, 206, 114, text_mut, 0.4)
            put_rect(34, 108, 146, 114, accent, 0.92)
    elif category == "weather":
        put_ring(64, 62, 22, 0, accent, 2 * math.pi)
        put_rect(104, 36, 188, 66, text_pri, 0.92)
        put_rect(104, 74, 198, 82, text_mut, 0.7)
        put_rect(36, 100, 204, 112, accent2, 0.4)
    elif category == "productivity":
        put_ring(70, 70, 36, 30, text_mut, 2 * math.pi)
        put_ring(70, 70, 36, 30, accent, 4.4)
        put_rect(120, 44, 204, 68, text_pri, 0.92)
        put_rect(120, 78, 180, 86, text_mut, 0.7)
        put_rect(120, 96, 160, 110, accent, 0.9)
        put_rect(168, 96, 204, 110, accent2, 0.7)
    else:  # audio_visualizer
        if "arc" in template_slug or "orbit" in template_slug:
            put_ring(120, 72, 42, 36, accent, 4.8)
            put_ring(120, 72, 30, 26, accent2, 5.4)
            put_ring(120, 72, 16, 12, text_pri, 6.28)
        else:
            bars = 24
            for i in range(bars):
                bx = 28 + i * 8
                wave = abs(math.sin((i + 1) * 0.42 + len(template_slug) * 0.3))
                h = int(12 + 66 * wave)
                if "mirrored" in template_slug:
                    cy = 70
                    put_rect(bx, cy - h // 2, bx + 5, cy + h // 2, accent if i % 2 == 0 else accent2, 0.9)
                else:
                    put_rect(bx, 112 - h, bx + 5, 112, accent if i < bars // 2 else accent2, 0.9)

    return _encode_png_rgb(width, height, buf)


# ---------------------------------------------------------------------------
# TOML serialization matching rwe_core::widget_pkg::toml_mini
# ---------------------------------------------------------------------------

def _toml_escape(s: str) -> str:
    return (
        s.replace("\\", "\\\\")
        .replace('"', '\\"')
        .replace("\n", "\\n")
        .replace("\t", "\\t")
    )


def format_manifest_toml(m: dict[str, Any]) -> str:
    perms = ", ".join(f'"{_toml_escape(p)}"' for p in m["permissions"])
    lines = [
        "[package]",
        f'id = "{_toml_escape(m["id"])}"',
        f'name_vi = "{_toml_escape(m["name_vi"])}"',
        f'name_en = "{_toml_escape(m["name_en"])}"',
        f'description_vi = "{_toml_escape(m["description_vi"])}"',
        f'description_en = "{_toml_escape(m["description_en"])}"',
        f'category = "{_toml_escape(m["category"])}"',
        'author = "Sora Aura"',
        'version = "1.0.0"',
        'license = "MIT OR Apache-2.0"',
        f'default_width = {m["default_width"]}',
        f'default_height = {m["default_height"]}',
        f'min_width = {m["min_width"]}',
        f'min_height = {m["min_height"]}',
        f'legacy_kind = "{_toml_escape(m["legacy_kind"])}"',
        f'legacy_template = "{_toml_escape(m["legacy_template"])}"',
        f"permissions = [{perms}]",
        "",
    ]
    return "\n".join(lines)


def format_style_toml(s: dict[str, Any]) -> str:
    lines = [
        "[style]",
        f'card_style = "{_toml_escape(s["card_style"])}"',
        f'palette = "{_toml_escape(s["palette"])}"',
        f'font_family = "{_toml_escape(s["font_family"])}"',
        f'mono_font = "{_toml_escape(s["mono_font"])}"',
        f'radius = {float(s["radius"]):.1f}',
        f'border_width = {float(s["border_width"]):.1f}',
        f'shadow_alpha = {float(s["shadow_alpha"]):.2f}',
        f'blur_strength = {float(s["blur_strength"]):.1f}',
        f'density = "{_toml_escape(s["density"])}"',
        f'bg_top = "{_toml_escape(s["bg_top"])}"',
        f'bg_bottom = "{_toml_escape(s["bg_bottom"])}"',
        f'accent = "{_toml_escape(s["accent"])}"',
        f'accent_secondary = "{_toml_escape(s["accent_secondary"])}"',
        f'text_primary = "{_toml_escape(s["text_primary"])}"',
        f'text_muted = "{_toml_escape(s["text_muted"])}"',
        "",
    ]
    return "\n".join(lines)


# ---------------------------------------------------------------------------
# Design token presets (Sora Aura Obsidian Glass + Electric Blue / Ice Cyan)
# ---------------------------------------------------------------------------

def style_obsidian(
    *,
    card_style: str = "frosted_glass",
    palette: str = "sora_ice",
    font_family: str = "Segoe UI",
    mono_font: str = "Cascadia Mono",
    radius: float = 16.0,
    border_width: float = 1.0,
    shadow_alpha: float = 0.28,
    blur_strength: float = 14.0,
    density: str = "balanced",
    bg_top: str = "#141A26D9",
    bg_bottom: str = "#0B101AE6",
    accent: str = "#4CC3FF",
    accent_secondary: str = "#7C9CFF",
    text_primary: str = "#F4F8FF",
    text_muted: str = "#9BA8BF",
) -> dict[str, Any]:
    return {
        "card_style": card_style,
        "palette": palette,
        "font_family": font_family,
        "mono_font": mono_font,
        "radius": radius,
        "border_width": border_width,
        "shadow_alpha": shadow_alpha,
        "blur_strength": blur_strength,
        "density": density,
        "bg_top": bg_top,
        "bg_bottom": bg_bottom,
        "accent": accent,
        "accent_secondary": accent_secondary,
        "text_primary": text_primary,
        "text_muted": text_muted,
    }


def node(
    id_: str,
    kind: str,
    x: float = 0.0,
    y: float = 0.0,
    width: float = 0.0,
    height: float = 0.0,
    **extra: Any,
) -> dict[str, Any]:
    d: dict[str, Any] = {
        "id": id_,
        "kind": kind,
        "x": x,
        "y": y,
        "width": width,
        "height": height,
    }
    d.update(extra)
    return d


def card_backdrop(w: int, h: int, radius: float = 16.0) -> list[dict[str, Any]]:
    return [
        node(
            "bg_gradient",
            "gradient",
            0,
            0,
            w,
            h,
            radius=radius,
            gradient_start="$bg_top",
            gradient_end="$bg_bottom",
            gradient_angle=135.0,
        ),
        node(
            "bg_border",
            "shape",
            0,
            0,
            w,
            h,
            shape="rounded_rect",
            radius=radius,
            stroke="#FFFFFF22",
            stroke_width=1.0,
        ),
    ]


# ---------------------------------------------------------------------------
# Package builders for all 31 built-in widget templates
# ---------------------------------------------------------------------------

def build_clock_packages() -> list[dict[str, Any]]:
    common_clock_props = [
        {
            "key": "use_24h",
            "label_vi": "Định dạng 24 giờ",
            "label_en": "24-Hour Format",
            "kind": "checkbox",
            "default": True,
        },
        {
            "key": "show_seconds",
            "label_vi": "Hiển thị giây",
            "label_en": "Show Seconds",
            "kind": "checkbox",
            "default": True,
        },
        {
            "key": "accent_color",
            "label_vi": "Màu nhấn",
            "label_en": "Accent Color",
            "kind": "color",
            "default": "#4CC3FF",
        },
    ]

    time_hm_expr = "pad2(prop.use_24h ? time.hour : ((time.hour % 12) == 0 ? 12 : (time.hour % 12))) + ':' + pad2(time.minute)"
    sec_expr = "prop.show_seconds ? (':' + pad2(time.second)) : ''"
    date_expr = "coalesce(date.weekday, 'WED') + ' · ' + pad2(date.day) + ' ' + coalesce(date.month_name, 'DEC')"

    pkgs: list[dict[str, Any]] = []

    # 1. clock-modern-card
    w, h = 290, 128
    pkgs.append({
        "manifest": {
            "id": "clock-modern-card",
            "name_vi": "Đồng hồ Thẻ Hiện Đại",
            "name_en": "Modern Card Clock",
            "description_vi": "Thẻ đồng hồ kính mờ hiện đại với ngày tháng và thanh nhấn Sora Aura.",
            "description_en": "Frosted glass digital clock card with date readout and subtle accent bar.",
            "category": "clock",
            "default_width": w, "default_height": h, "min_width": 200, "min_height": 96,
            "legacy_kind": "clock_calendar", "legacy_template": "modern_card",
            "permissions": [],
        },
        "style": style_obsidian(card_style="frosted_glass", palette="sora_ice", radius=18.0),
        "layout": node("root", "group", 0, 0, w, h, children=[
            *card_backdrop(w, h, 18.0),
            node("accent_bar", "shape", 18, 24, 4, 80, shape="rounded_rect", radius=2.0, fill="$accent"),
            node("time_hm", "text", 34, 18, 170, 56, text="09:42", font_size=46.0, font_weight=700, align="left", tabular=True, fill="$text_primary"),
            node("time_sec", "text", 204, 34, 64, 34, text=":18", font_size=22.0, font_weight=500, align="left", tabular=True, fill="$accent"),
            node("date_label", "text", 34, 82, 234, 24, text="WED · 16/12", font_size=14.0, font_weight=500, align="left", fill="$text_muted"),
        ]),
        "properties": common_clock_props,
        "bindings": [
            {"target_layer": "time_hm", "property": "text", "expr": time_hm_expr},
            {"target_layer": "time_sec", "property": "text", "expr": sec_expr},
            {"target_layer": "date_label", "property": "text", "expr": date_expr},
        ],
        "animations": [
            {"target_layer": "accent_bar", "property": "opacity", "trigger": "time", "duration_ms": 2000, "easing": "pulse", "from": 0.65, "to": 1.0, "repeat": True},
        ],
    })

    # 2. clock-analog-minimal
    w, h = 220, 220
    pkgs.append({
        "manifest": {
            "id": "clock-analog-minimal",
            "name_vi": "Đồng hồ Kim Tối Giản",
            "name_en": "Analog Minimal Clock",
            "description_vi": "Đồng hồ kim mặt tròn tối giản với vòng vạch giờ và kim giây mượt.",
            "description_en": "Minimalist circular analog clock with tick ring and crisp hour, minute, and second needles.",
            "category": "clock",
            "default_width": w, "default_height": h, "min_width": 140, "min_height": 140,
            "legacy_kind": "clock_calendar", "legacy_template": "analog_minimal",
            "permissions": [],
        },
        "style": style_obsidian(card_style="frosted_glass", palette="sora_ice", radius=110.0),
        "layout": node("root", "group", 0, 0, w, h, children=[
            node("dial_bg", "shape", 8, 8, 204, 204, shape="ellipse", fill="$bg_top", stroke="#FFFFFF26", stroke_width=1.5),
            node("tick_ring", "shape", 16, 16, 188, 188, shape="tick_ring", stroke="$text_muted", stroke_width=1.5),
            node("date_badge", "text", 70, 146, 80, 20, text="16 DEC", font_size=11.0, font_weight=600, align="center", fill="$text_muted"),
            node("hour_needle", "shape", 108, 56, 4, 58, shape="needle", fill="$text_primary", rotation_deg=300.0),
            node("minute_needle", "shape", 109, 34, 2.5, 78, shape="needle", fill="$text_primary", rotation_deg=60.0),
            node("second_needle", "shape", 109.5, 28, 1.5, 86, shape="needle", fill="$accent", rotation_deg=180.0),
            node("center_cap", "shape", 105, 105, 10, 10, shape="ellipse", fill="$accent"),
        ]),
        "properties": [
            {"key": "show_seconds", "label_vi": "Hiện kim giây", "label_en": "Show Second Hand", "kind": "checkbox", "default": True},
            {"key": "accent_color", "label_vi": "Màu kim giây", "label_en": "Second Hand Color", "kind": "color", "default": "#4CC3FF"},
        ],
        "bindings": [
            {"target_layer": "hour_needle", "property": "rotation_deg", "expr": "((time.hour % 12) + time.minute / 60) * 30"},
            {"target_layer": "minute_needle", "property": "rotation_deg", "expr": "(time.minute + time.second / 60) * 6"},
            {"target_layer": "second_needle", "property": "rotation_deg", "expr": "time.second * 6"},
            {"target_layer": "second_needle", "property": "visible", "expr": "prop.show_seconds"},
            {"target_layer": "date_badge", "property": "text", "expr": "pad2(date.day) + ' ' + upper(substr(coalesce(date.month_name, 'DEC'), 0, 3))"},
        ],
        "animations": [
            {"target_layer": "center_cap", "property": "opacity", "trigger": "time", "duration_ms": 1500, "easing": "pulse", "from": 0.8, "to": 1.0, "repeat": True},
        ],
    })

    # 3. clock-flip-retro
    w, h = 320, 146
    pkgs.append({
        "manifest": {
            "id": "clock-flip-retro",
            "name_vi": "Đồng hồ Lật Cổ Điển",
            "name_en": "Flip Retro Clock",
            "description_vi": "Hai tấm thẻ lật số cổ điển tách đôi tinh tế mang cảm hứng bàn làm việc.",
            "description_en": "Split-flap inspired twin tile retro clock with crisp split hinge and tabular digits.",
            "category": "clock",
            "default_width": w, "default_height": h, "min_width": 220, "min_height": 104,
            "legacy_kind": "clock_calendar", "legacy_template": "flip_retro",
            "permissions": [],
        },
        "style": style_obsidian(card_style="obsidian_glass", palette="amber_retro", radius=14.0, accent="#F5B841", accent_secondary="#4CC3FF"),
        "layout": node("root", "group", 0, 0, w, h, children=[
            *card_backdrop(w, h, 14.0),
            node("hour_tile", "shape", 18, 18, 134, 96, shape="rounded_rect", radius=10.0, fill="#1B2230F0", stroke="#FFFFFF1E", stroke_width=1.0),
            node("min_tile", "shape", 168, 18, 134, 96, shape="rounded_rect", radius=10.0, fill="#1B2230F0", stroke="#FFFFFF1E", stroke_width=1.0),
            node("hour_text", "text", 18, 28, 134, 78, text="09", font_size=62.0, font_weight=700, align="center", tabular=True, fill="$text_primary"),
            node("min_text", "text", 168, 28, 134, 78, text="42", font_size=62.0, font_weight=700, align="center", tabular=True, fill="$accent"),
            node("hinge_line", "shape", 18, 66, 284, 2, shape="line", stroke="#090D14FF", stroke_width=2.0),
            node("date_strip", "text", 18, 120, 284, 18, text="WEDNESDAY · 16/12", font_size=11.0, font_weight=600, align="center", fill="$text_muted"),
        ]),
        "properties": common_clock_props,
        "bindings": [
            {"target_layer": "hour_text", "property": "text", "expr": "pad2(prop.use_24h ? time.hour : ((time.hour % 12) == 0 ? 12 : (time.hour % 12)))"},
            {"target_layer": "min_text", "property": "text", "expr": "pad2(time.minute)"},
            {"target_layer": "date_strip", "property": "text", "expr": "upper(coalesce(date.weekday, 'WEDNESDAY')) + ' · ' + pad2(date.day) + ' ' + upper(coalesce(date.month_name, 'DEC'))"},
        ],
        "animations": [
            {"target_layer": "min_tile", "property": "opacity", "trigger": "event", "duration_ms": 320, "easing": "ease_out", "from": 0.72, "to": 1.0, "repeat": False},
        ],
    })

    # 4. clock-typographic-hero
    w, h = 380, 140
    pkgs.append({
        "manifest": {
            "id": "clock-typographic-hero",
            "name_vi": "Đồng hồ Chữ Khổ Lớn",
            "name_en": "Typographic Hero Clock",
            "description_vi": "Đồng hồ chữ siêu lớn không khung, tối ưu cho hình nền phong cảnh rộng.",
            "description_en": "Frameless oversized typographic hero clock designed for clean desktop compositions.",
            "category": "clock",
            "default_width": w, "default_height": h, "min_width": 240, "min_height": 96,
            "legacy_kind": "clock_calendar", "legacy_template": "typographic_hero",
            "permissions": [],
        },
        "style": style_obsidian(card_style="minimal_floating", palette="ice_mono", radius=0.0, border_width=0.0, blur_strength=0.0, bg_top="#00000000", bg_bottom="#00000000"),
        "layout": node("root", "group", 0, 0, w, h, children=[
            node("hero_time", "text", 0, 6, w, 92, text="09:42", font_size=82.0, font_weight=800, align="center", tabular=True, fill="$text_primary"),
            node("hero_date", "text", 0, 102, w, 26, text="WEDNESDAY, 16 DECEMBER", font_size=14.0, font_weight=500, align="center", fill="$accent"),
        ]),
        "properties": common_clock_props,
        "bindings": [
            {"target_layer": "hero_time", "property": "text", "expr": time_hm_expr},
            {"target_layer": "hero_date", "property": "text", "expr": "upper(coalesce(date.weekday, 'WEDNESDAY')) + ', ' + pad2(date.day) + ' ' + upper(coalesce(date.month_name, 'DECEMBER'))"},
        ],
        "animations": [
            {"target_layer": "hero_date", "property": "opacity", "trigger": "hover", "duration_ms": 220, "easing": "ease_in_out", "from": 0.8, "to": 1.0, "repeat": False},
        ],
    })

    # 5. clock-editorial-poster
    w, h = 340, 168
    pkgs.append({
        "manifest": {
            "id": "clock-editorial-poster",
            "name_vi": "Đồng hồ Poster Tạp Chí",
            "name_en": "Editorial Poster Clock",
            "description_vi": "Bố cục tạp chí tương phản cao với đường kẻ mảnh và tỷ lệ chữ tinh tế.",
            "description_en": "High-contrast magazine poster layout with hairline divider and editorial hierarchy.",
            "category": "clock",
            "default_width": w, "default_height": h, "min_width": 240, "min_height": 120,
            "legacy_kind": "clock_calendar", "legacy_template": "editorial_poster",
            "permissions": [],
        },
        "style": style_obsidian(card_style="minimal_floating", palette="editorial_ivory", font_family="Georgia", radius=4.0, border_width=0.0, blur_strength=0.0, bg_top="#0C111A44", bg_bottom="#0C111A22", accent="#E8D8B9"),
        "layout": node("root", "group", 0, 0, w, h, children=[
            node("kicker", "text", 12, 10, 316, 20, text="ISSUE · DECEMBER 2026", font_size=11.0, font_weight=600, align="left", fill="$accent"),
            node("hairline_top", "shape", 12, 34, 316, 1, shape="line", stroke="#FFFFFF44", stroke_width=1.0),
            node("poster_time", "text", 12, 42, 316, 84, text="09:42", font_size=72.0, font_weight=700, align="left", tabular=True, fill="$text_primary"),
            node("poster_sub", "text", 12, 132, 316, 22, text="Wednesday · Day 16", font_size=14.0, font_weight=400, italic=True, align="left", fill="$text_muted"),
        ]),
        "properties": common_clock_props,
        "bindings": [
            {"target_layer": "kicker", "property": "text", "expr": "'EDITION · ' + upper(coalesce(date.month_name, 'DECEMBER')) + ' ' + fmt0(date.year)"},
            {"target_layer": "poster_time", "property": "text", "expr": time_hm_expr},
            {"target_layer": "poster_sub", "property": "text", "expr": "coalesce(date.weekday, 'Wednesday') + ' · ' + pad2(date.day) + ' ' + coalesce(date.month_name, 'Dec')"},
        ],
        "animations": [
            {"target_layer": "hairline_top", "property": "opacity", "trigger": "time", "duration_ms": 2600, "easing": "ease_in_out", "from": 0.4, "to": 0.85, "repeat": True},
        ],
    })

    # 6. clock-script-overlap
    w, h = 360, 152
    pkgs.append({
        "manifest": {
            "id": "clock-script-overlap",
            "name_vi": "Đồng hồ Chữ Nghiêng Chồng Lớp",
            "name_en": "Script Overlap Clock",
            "description_vi": "Thứ chữ nghiêng nghệ thuật chồng nhẹ lên nền số giờ lớn thanh lịch.",
            "description_en": "Expressive italic weekday script layered gracefully across bold translucent numerals.",
            "category": "clock",
            "default_width": w, "default_height": h, "min_width": 240, "min_height": 110,
            "legacy_kind": "clock_calendar", "legacy_template": "script_overlap",
            "permissions": [],
        },
        "style": style_obsidian(card_style="minimal_floating", palette="aurora_script", font_family="Georgia", radius=0.0, border_width=0.0, blur_strength=0.0, bg_top="#00000000", bg_bottom="#00000000", accent="#7AD7FF", accent_secondary="#C4A1FF"),
        "layout": node("root", "group", 0, 0, w, h, children=[
            node("backdrop_time", "text", 0, 8, w, 96, text="09:42", font_size=84.0, font_weight=800, align="center", tabular=True, opacity=0.88, fill="$text_primary"),
            node("script_day", "text", 0, 56, w, 46, text="Wednesday", font_size=34.0, font_weight=500, italic=True, align="center", fill="$accent"),
            node("date_caption", "text", 0, 114, w, 24, text="16 DECEMBER 2026", font_size=12.0, font_weight=600, align="center", fill="$text_muted"),
        ]),
        "properties": common_clock_props,
        "bindings": [
            {"target_layer": "backdrop_time", "property": "text", "expr": time_hm_expr},
            {"target_layer": "script_day", "property": "text", "expr": "coalesce(date.weekday, 'Wednesday')"},
            {"target_layer": "date_caption", "property": "text", "expr": "pad2(date.day) + ' ' + upper(coalesce(date.month_name, 'DECEMBER')) + ' ' + fmt0(date.year)"},
        ],
        "animations": [
            {"target_layer": "script_day", "property": "opacity", "trigger": "time", "duration_ms": 3000, "easing": "ease_in_out", "from": 0.82, "to": 1.0, "repeat": True},
        ],
    })

    # 7. clock-wide-day-quote
    w, h = 440, 136
    pkgs.append({
        "manifest": {
            "id": "clock-wide-day-quote",
            "name_vi": "Đồng hồ Thứ Rộng & Câu Châm Ngôn",
            "name_en": "Wide Day + Quote Clock",
            "description_vi": "Dải chữ thứ trải rộng kèm giờ gọn và dòng châm ngôn tùy biến.",
            "description_en": "Wide-tracked weekday banner paired with compact time readout and custom desktop motto.",
            "category": "clock",
            "default_width": w, "default_height": h, "min_width": 300, "min_height": 100,
            "legacy_kind": "clock_calendar", "legacy_template": "wide_day_quote",
            "permissions": [],
        },
        "style": style_obsidian(card_style="minimal_floating", palette="sora_ice", radius=0.0, border_width=0.0, blur_strength=0.0, bg_top="#00000000", bg_bottom="#00000000"),
        "layout": node("root", "group", 0, 0, w, h, children=[
            node("wide_weekday", "text", 0, 6, w, 46, text="WEDNESDAY", font_size=36.0, font_weight=700, align="center", fill="$text_primary"),
            node("wide_meta", "text", 0, 58, w, 28, text="09:42 · 16 DEC 2026", font_size=16.0, font_weight=600, align="center", tabular=True, fill="$accent"),
            node("quote_line", "text", 20, 96, w - 40, 26, text="Calm focus shapes remarkable craft.", font_size=13.0, font_weight=400, italic=True, align="center", fill="$text_muted"),
        ]),
        "properties": [
            *common_clock_props,
            {"key": "quote", "label_vi": "Câu châm ngôn", "label_en": "Desktop Quote", "kind": "dropdown", "default": "Calm focus shapes remarkable craft.", "options": ["Calm focus shapes remarkable craft.", "Stay curious, build deliberately.", "Quiet mind, sharp execution."]},
        ],
        "bindings": [
            {"target_layer": "wide_weekday", "property": "text", "expr": "upper(coalesce(date.weekday, 'WEDNESDAY'))"},
            {"target_layer": "wide_meta", "property": "text", "expr": time_hm_expr + " + ' · ' + pad2(date.day) + ' ' + upper(coalesce(date.month_name, 'DEC'))"},
            {"target_layer": "quote_line", "property": "text", "expr": "coalesce(prop.quote, 'Calm focus shapes remarkable craft.')"},
        ],
        "animations": [
            {"target_layer": "quote_line", "property": "opacity", "trigger": "hover", "duration_ms": 250, "easing": "ease_out", "from": 0.72, "to": 1.0, "repeat": False},
        ],
    })

    # 8. clock-vertical-editorial
    w, h = 156, 252
    pkgs.append({
        "manifest": {
            "id": "clock-vertical-editorial",
            "name_vi": "Đồng hồ Dọc Tạp Chí",
            "name_en": "Vertical Editorial Clock",
            "description_vi": "Đồng hồ xếp dọc giờ trên phút dưới dành cho cạnh bên màn hình.",
            "description_en": "Stacked vertical hour-over-minute editorial timepiece tailored for screen edges.",
            "category": "clock",
            "default_width": w, "default_height": h, "min_width": 116, "min_height": 180,
            "legacy_kind": "clock_calendar", "legacy_template": "vertical_editorial",
            "permissions": [],
        },
        "style": style_obsidian(card_style="frosted_glass", palette="sora_ice", radius=20.0),
        "layout": node("root", "group", 0, 0, w, h, children=[
            *card_backdrop(w, h, 20.0),
            node("v_hour", "text", 12, 18, w - 24, 82, text="09", font_size=72.0, font_weight=800, align="center", tabular=True, fill="$text_primary"),
            node("v_divider", "shape", 44, 106, w - 88, 2, shape="line", stroke="$accent", stroke_width=2.0),
            node("v_minute", "text", 12, 114, w - 24, 82, text="42", font_size=72.0, font_weight=800, align="center", tabular=True, fill="$accent"),
            node("v_date", "text", 12, 208, w - 24, 24, text="WED · 16/12", font_size=12.0, font_weight=600, align="center", fill="$text_muted"),
        ]),
        "properties": common_clock_props,
        "bindings": [
            {"target_layer": "v_hour", "property": "text", "expr": "pad2(prop.use_24h ? time.hour : ((time.hour % 12) == 0 ? 12 : (time.hour % 12)))"},
            {"target_layer": "v_minute", "property": "text", "expr": "pad2(time.minute)"},
            {"target_layer": "v_date", "property": "text", "expr": date_expr},
        ],
        "animations": [
            {"target_layer": "v_divider", "property": "opacity", "trigger": "time", "duration_ms": 1800, "easing": "pulse", "from": 0.45, "to": 1.0, "repeat": True},
        ],
    })

    return pkgs


def build_music_packages() -> list[dict[str, Any]]:
    common_music_props = [
        {"key": "show_controls", "label_vi": "Hiện nút điều khiển", "label_en": "Show Transport Controls", "kind": "checkbox", "default": True},
        {"key": "accent_color", "label_vi": "Màu nhấn", "label_en": "Accent Color", "kind": "color", "default": "#4CC3FF"},
    ]

    title_expr = "coalesce(media.title, 'No Track Playing')"
    artist_expr = "coalesce(media.artist, 'Sora Aura Media')"
    progress_expr = "clamp(media.progress, 0, 1)"
    play_glyph_expr = "media.is_playing ? '❚❚' : '▶'"

    pkgs: list[dict[str, Any]] = []

    # 9. music-glass-card
    w, h = 340, 124
    pkgs.append({
        "manifest": {
            "id": "music-glass-card",
            "name_vi": "Trình phát Thẻ Kính Mờ",
            "name_en": "Glass Card Music",
            "description_vi": "Thẻ trình phát nhạc kính mờ với ảnh bìa, thanh tiến trình và điều khiển nhanh.",
            "description_en": "Obsidian glass now-playing card with album artwork, progress bar, and transport hit zones.",
            "category": "music",
            "default_width": w, "default_height": h, "min_width": 260, "min_height": 100,
            "legacy_kind": "music", "legacy_template": "glass_card",
            "permissions": ["media"],
        },
        "style": style_obsidian(card_style="frosted_glass", palette="sora_ice", radius=18.0),
        "layout": node("root", "group", 0, 0, w, h, children=[
            *card_backdrop(w, h, 18.0),
            node("cover_art", "image", 16, 16, 92, 92, radius=12.0, image_source="media.thumbnail"),
            node("track_title", "text", 122, 18, 202, 26, text="Midnight Horizon", font_size=16.0, font_weight=700, align="left", fill="$text_primary"),
            node("track_artist", "text", 122, 44, 202, 20, text="Sora Aura", font_size=12.5, font_weight=500, align="left", fill="$text_muted"),
            node("track_progress", "progress", 122, 72, 202, 6, progress_style="bar", progress_value=0.45, fill="$accent", stroke="#FFFFFF24"),
            node("btn_prev", "hit_zone", 122, 86, 36, 26, action="media.prev", text="⏮", font_size=14.0, align="center", fill="$text_muted"),
            node("btn_toggle", "hit_zone", 166, 86, 40, 26, action="media.toggle", text="▶", font_size=15.0, align="center", fill="$accent"),
            node("btn_next", "hit_zone", 214, 86, 36, 26, action="media.next", text="⏭", font_size=14.0, align="center", fill="$text_muted"),
        ]),
        "properties": common_music_props,
        "bindings": [
            {"target_layer": "track_title", "property": "text", "expr": title_expr},
            {"target_layer": "track_artist", "property": "text", "expr": artist_expr},
            {"target_layer": "track_progress", "property": "progress_value", "expr": progress_expr},
            {"target_layer": "btn_toggle", "property": "text", "expr": play_glyph_expr},
            {"target_layer": "btn_prev", "property": "visible", "expr": "prop.show_controls"},
            {"target_layer": "btn_toggle", "property": "visible", "expr": "prop.show_controls"},
            {"target_layer": "btn_next", "property": "visible", "expr": "prop.show_controls"},
        ],
        "animations": [
            {"target_layer": "btn_toggle", "property": "opacity", "trigger": "hover", "duration_ms": 180, "easing": "ease_out", "from": 0.85, "to": 1.0, "repeat": False},
        ],
    })

    # 10. music-vinyl-spin
    w, h = 336, 132
    pkgs.append({
        "manifest": {
            "id": "music-vinyl-spin",
            "name_vi": "Trình phát Đĩa Than Xoay",
            "name_en": "Vinyl Spin Music",
            "description_vi": "Đĩa than xoay theo nhịp phát nhạc kèm ảnh bìa tròn và nút điều khiển.",
            "description_en": "Rotating vinyl disc presentation with circular cover artwork and transport controls.",
            "category": "music",
            "default_width": w, "default_height": h, "min_width": 250, "min_height": 110,
            "legacy_kind": "music", "legacy_template": "vinyl_spin",
            "permissions": ["media"],
        },
        "style": style_obsidian(card_style="frosted_glass", palette="vinyl_aurora", radius=20.0, accent="#5BC0FF", accent_secondary="#A78BFA"),
        "layout": node("root", "group", 0, 0, w, h, children=[
            *card_backdrop(w, h, 20.0),
            node("vinyl_disc", "shape", 14, 16, 100, 100, shape="ellipse", fill="#10141DFF", stroke="$accent", stroke_width=2.0),
            node("cover_art", "image", 34, 36, 60, 60, radius=30.0, image_source="media.thumbnail"),
            node("spindle", "shape", 60, 62, 8, 8, shape="ellipse", fill="#0B101AFF"),
            node("track_title", "text", 128, 22, 192, 26, text="Midnight Horizon", font_size=16.0, font_weight=700, align="left", fill="$text_primary"),
            node("track_artist", "text", 128, 48, 192, 20, text="Sora Aura", font_size=12.5, font_weight=500, align="left", fill="$text_muted"),
            node("track_progress", "progress", 128, 76, 192, 5, progress_style="bar", progress_value=0.35, fill="$accent"),
            node("btn_prev", "hit_zone", 128, 90, 34, 24, action="media.prev", text="⏮", font_size=14.0, align="center", fill="$text_muted"),
            node("btn_toggle", "hit_zone", 170, 90, 38, 24, action="media.toggle", text="▶", font_size=15.0, align="center", fill="$accent"),
            node("btn_next", "hit_zone", 216, 90, 34, 24, action="media.next", text="⏭", font_size=14.0, align="center", fill="$text_muted"),
        ]),
        "properties": common_music_props,
        "bindings": [
            {"target_layer": "track_title", "property": "text", "expr": title_expr},
            {"target_layer": "track_artist", "property": "text", "expr": artist_expr},
            {"target_layer": "track_progress", "property": "progress_value", "expr": progress_expr},
            {"target_layer": "btn_toggle", "property": "text", "expr": play_glyph_expr},
            {"target_layer": "vinyl_disc", "property": "rotation_deg", "expr": "media.is_playing ? ((time.second * 36) % 360) : 0"},
        ],
        "animations": [
            {"target_layer": "vinyl_disc", "property": "rotation_deg", "trigger": "time", "duration_ms": 8000, "easing": "linear", "from": 0, "to": 360, "repeat": True},
        ],
    })

    # 11. music-compact-pill
    w, h = 300, 62
    pkgs.append({
        "manifest": {
            "id": "music-compact-pill",
            "name_vi": "Trình phát Viên Thuốc Gọn",
            "name_en": "Compact Pill Music",
            "description_vi": "Thanh viên thuốc siêu gọn hiển thị bài hát đang phát và nút phát/tạm dừng.",
            "description_en": "Ultra-compact floating pill displaying active track metadata and quick playback toggle.",
            "category": "music",
            "default_width": w, "default_height": h, "min_width": 220, "min_height": 52,
            "legacy_kind": "music", "legacy_template": "compact_pill",
            "permissions": ["media"],
        },
        "style": style_obsidian(card_style="frosted_glass", palette="sora_ice", radius=31.0, density="compact"),
        "layout": node("root", "group", 0, 0, w, h, children=[
            *card_backdrop(w, h, 31.0),
            node("cover_art", "image", 10, 9, 44, 44, radius=22.0, image_source="media.thumbnail"),
            node("track_title", "text", 64, 11, 152, 20, text="Midnight Horizon", font_size=13.5, font_weight=700, align="left", fill="$text_primary"),
            node("track_artist", "text", 64, 31, 152, 18, text="Sora Aura", font_size=11.0, font_weight=500, align="left", fill="$text_muted"),
            node("btn_prev", "hit_zone", 220, 17, 22, 28, action="media.prev", text="⏮", font_size=12.0, align="center", fill="$text_muted"),
            node("btn_toggle", "hit_zone", 244, 17, 26, 28, action="media.toggle", text="▶", font_size=14.0, align="center", fill="$accent"),
            node("btn_next", "hit_zone", 272, 17, 22, 28, action="media.next", text="⏭", font_size=12.0, align="center", fill="$text_muted"),
        ]),
        "properties": common_music_props,
        "bindings": [
            {"target_layer": "track_title", "property": "text", "expr": title_expr},
            {"target_layer": "track_artist", "property": "text", "expr": artist_expr},
            {"target_layer": "btn_toggle", "property": "text", "expr": play_glyph_expr},
        ],
        "animations": [
            {"target_layer": "btn_toggle", "property": "opacity", "trigger": "hover", "duration_ms": 160, "easing": "ease_out", "from": 0.85, "to": 1.0, "repeat": False},
        ],
    })

    # 12. music-spectrum-deck
    w, h = 360, 148
    pkgs.append({
        "manifest": {
            "id": "music-spectrum-deck",
            "name_vi": "Trình phát Kèm Phổ Âm",
            "name_en": "Spectrum Deck Music",
            "description_vi": "Trình phát nhạc kết hợp biểu đồ phổ tần âm thanh trực tiếp thời gian thực.",
            "description_en": "Now-playing deck integrated with a live audio spectrum bar chart and transport controls.",
            "category": "music",
            "default_width": w, "default_height": h, "min_width": 270, "min_height": 120,
            "legacy_kind": "music", "legacy_template": "spectrum_deck",
            "permissions": ["media", "audio"],
        },
        "style": style_obsidian(card_style="frosted_glass", palette="electric_cyan", radius=18.0, accent="#38E8FF", accent_secondary="#6C8BFF"),
        "layout": node("root", "group", 0, 0, w, h, children=[
            *card_backdrop(w, h, 18.0),
            node("cover_art", "image", 16, 16, 68, 68, radius=10.0, image_source="media.thumbnail"),
            node("track_title", "text", 96, 18, 248, 24, text="Midnight Horizon", font_size=15.5, font_weight=700, align="left", fill="$text_primary"),
            node("track_artist", "text", 96, 42, 160, 18, text="Sora Aura", font_size=12.0, font_weight=500, align="left", fill="$text_muted"),
            node("btn_prev", "hit_zone", 262, 42, 26, 22, action="media.prev", text="⏮", font_size=12.0, align="center", fill="$text_muted"),
            node("btn_toggle", "hit_zone", 290, 42, 28, 22, action="media.toggle", text="▶", font_size=14.0, align="center", fill="$accent"),
            node("btn_next", "hit_zone", 320, 42, 26, 22, action="media.next", text="⏭", font_size=12.0, align="center", fill="$text_muted"),
            node("track_progress", "progress", 96, 72, 248, 5, progress_style="bar", progress_value=0.5, fill="$accent"),
            node("mini_spectrum", "chart", 16, 94, 328, 40, chart_style="bars", chart_source="audio.bands", fill="$accent", stroke="$accent_secondary"),
        ]),
        "properties": [
            *common_music_props,
            {"key": "sensitivity", "label_vi": "Độ nhạy phổ âm", "label_en": "Spectrum Sensitivity", "kind": "slider", "default": 1.2, "min": 0.5, "max": 2.5, "step": 0.1},
        ],
        "bindings": [
            {"target_layer": "track_title", "property": "text", "expr": title_expr},
            {"target_layer": "track_artist", "property": "text", "expr": artist_expr},
            {"target_layer": "track_progress", "property": "progress_value", "expr": progress_expr},
            {"target_layer": "btn_toggle", "property": "text", "expr": play_glyph_expr},
            {"target_layer": "mini_spectrum", "property": "opacity", "expr": "clamp(0.45 + audio.energy * prop.sensitivity * 0.55, 0.35, 1.0)"},
        ],
        "animations": [
            {"target_layer": "mini_spectrum", "property": "opacity", "trigger": "audio", "duration_ms": 220, "easing": "ease_out", "from": 0.6, "to": 1.0, "repeat": False},
        ],
    })

    # 13. music-editorial-line
    w, h = 380, 92
    pkgs.append({
        "manifest": {
            "id": "music-editorial-line",
            "name_vi": "Trình phát Dòng Tạp Chí",
            "name_en": "Editorial Line Music",
            "description_vi": "Dòng thông tin bài hát tinh giản không nền, kết hợp thanh mảnh hiện đại.",
            "description_en": "Frameless single-line editorial now-playing strip with hairline progress indicator.",
            "category": "music",
            "default_width": w, "default_height": h, "min_width": 260, "min_height": 74,
            "legacy_kind": "music", "legacy_template": "editorial_line",
            "permissions": ["media"],
        },
        "style": style_obsidian(card_style="minimal_floating", palette="editorial_ivory", font_family="Georgia", radius=0.0, border_width=0.0, blur_strength=0.0, bg_top="#00000000", bg_bottom="#00000000"),
        "layout": node("root", "group", 0, 0, w, h, children=[
            node("cover_art", "image", 8, 14, 52, 52, radius=6.0, image_source="media.thumbnail"),
            node("track_title", "text", 72, 14, 214, 26, text="Midnight Horizon", font_size=17.0, font_weight=700, align="left", fill="$text_primary"),
            node("track_artist", "text", 72, 42, 214, 20, text="Sora Aura", font_size=12.5, font_weight=400, italic=True, align="left", fill="$text_muted"),
            node("btn_prev", "hit_zone", 292, 24, 24, 24, action="media.prev", text="⏮", font_size=13.0, align="center", fill="$text_muted"),
            node("btn_toggle", "hit_zone", 320, 24, 26, 24, action="media.toggle", text="▶", font_size=14.0, align="center", fill="$accent"),
            node("btn_next", "hit_zone", 348, 24, 24, 24, action="media.next", text="⏭", font_size=13.0, align="center", fill="$text_muted"),
            node("track_progress", "progress", 8, 76, 364, 3, progress_style="bar", progress_value=0.4, fill="$accent"),
        ]),
        "properties": common_music_props,
        "bindings": [
            {"target_layer": "track_title", "property": "text", "expr": title_expr},
            {"target_layer": "track_artist", "property": "text", "expr": artist_expr},
            {"target_layer": "track_progress", "property": "progress_value", "expr": progress_expr},
            {"target_layer": "btn_toggle", "property": "text", "expr": play_glyph_expr},
        ],
        "animations": [
            {"target_layer": "track_progress", "property": "opacity", "trigger": "hover", "duration_ms": 200, "easing": "ease_in_out", "from": 0.75, "to": 1.0, "repeat": False},
        ],
    })

    return pkgs


def build_system_monitor_packages() -> list[dict[str, Any]]:
    common_sys_props = [
        {"key": "show_gpu", "label_vi": "Hiển thị GPU", "label_en": "Show GPU Telemetry", "kind": "checkbox", "default": True},
        {"key": "alert_threshold", "label_vi": "Ngưỡng cảnh báo (%)", "label_en": "Alert Threshold (%)", "kind": "slider", "default": 85, "min": 50, "max": 95, "step": 5},
    ]

    pkgs: list[dict[str, Any]] = []

    # 14. sys-sparkline-deck
    w, h = 330, 152
    pkgs.append({
        "manifest": {
            "id": "sys-sparkline-deck",
            "name_vi": "Giám sát Biểu đồ Sparkline",
            "name_en": "Sparkline Deck Monitor",
            "description_vi": "Bảng theo dõi CPU, RAM và GPU với biểu đồ đường sparkline trực quan.",
            "description_en": "CPU, RAM, and GPU telemetry card featuring a live sparkline chart and progress bars.",
            "category": "system",
            "default_width": w, "default_height": h, "min_width": 250, "min_height": 120,
            "legacy_kind": "system_monitor", "legacy_template": "sparkline_deck",
            "permissions": ["system-stats"],
        },
        "style": style_obsidian(card_style="frosted_glass", palette="sora_ice", radius=18.0),
        "layout": node("root", "group", 0, 0, w, h, children=[
            *card_backdrop(w, h, 18.0),
            node("header_label", "text", 16, 12, 160, 20, text="SYSTEM TELEMETRY", font_size=11.0, font_weight=700, align="left", fill="$text_muted"),
            node("cpu_value", "text", 190, 10, 124, 24, text="CPU 32%", font_size=14.0, font_weight=700, align="right", tabular=True, fill="$accent"),
            node("cpu_sparkline", "chart", 16, 38, 298, 48, chart_style="sparkline", chart_source="system.cpu_history", fill="$accent", stroke="$accent"),
            node("ram_label", "text", 16, 94, 140, 18, text="RAM 58%", font_size=12.0, font_weight=600, align="left", tabular=True, fill="$text_primary"),
            node("gpu_label", "text", 170, 94, 144, 18, text="GPU 41%", font_size=12.0, font_weight=600, align="right", tabular=True, fill="$accent_secondary"),
            node("ram_bar", "progress", 16, 118, 140, 8, progress_style="bar", progress_value=0.58, fill="$accent"),
            node("gpu_bar", "progress", 174, 118, 140, 8, progress_style="bar", progress_value=0.41, fill="$accent_secondary"),
        ]),
        "properties": common_sys_props,
        "bindings": [
            {"target_layer": "cpu_value", "property": "text", "expr": "'CPU ' + fmt0(system.cpu_pct) + '%'"},
            {"target_layer": "ram_label", "property": "text", "expr": "'RAM ' + fmt0(system.ram_pct) + '%'"},
            {"target_layer": "gpu_label", "property": "text", "expr": "'GPU ' + fmt0(system.gpu_pct) + '%'"},
            {"target_layer": "ram_bar", "property": "progress_value", "expr": "clamp(system.ram_pct / 100, 0, 1)"},
            {"target_layer": "gpu_bar", "property": "progress_value", "expr": "clamp(system.gpu_pct / 100, 0, 1)"},
            {"target_layer": "gpu_label", "property": "visible", "expr": "prop.show_gpu"},
            {"target_layer": "gpu_bar", "property": "visible", "expr": "prop.show_gpu"},
        ],
        "animations": [
            {"target_layer": "cpu_sparkline", "property": "opacity", "trigger": "time", "duration_ms": 2400, "easing": "ease_in_out", "from": 0.85, "to": 1.0, "repeat": True},
        ],
    })

    # 15. sys-radial-gauges
    w, h = 330, 136
    pkgs.append({
        "manifest": {
            "id": "sys-radial-gauges",
            "name_vi": "Giám sát Vòng Tròn Đồng Hồ",
            "name_en": "Radial Gauges Monitor",
            "description_vi": "Ba vòng đo tiến trình tròn cho CPU, RAM và GPU với số phần trăm rõ nét.",
            "description_en": "Three crisp radial progress rings monitoring CPU, RAM, and GPU utilization.",
            "category": "system",
            "default_width": w, "default_height": h, "min_width": 240, "min_height": 108,
            "legacy_kind": "system_monitor", "legacy_template": "radial_gauges",
            "permissions": ["system-stats"],
        },
        "style": style_obsidian(card_style="frosted_glass", palette="sora_ice", radius=18.0),
        "layout": node("root", "group", 0, 0, w, h, children=[
            *card_backdrop(w, h, 18.0),
            node("cpu_ring", "progress", 22, 22, 82, 82, progress_style="ring", progress_value=0.32, fill="$accent"),
            node("cpu_pct_text", "text", 22, 50, 82, 24, text="32%", font_size=16.0, font_weight=700, align="center", tabular=True, fill="$text_primary"),
            node("cpu_caption", "text", 22, 108, 82, 18, text="CPU", font_size=11.0, font_weight=600, align="center", fill="$text_muted"),
            node("ram_ring", "progress", 124, 22, 82, 82, progress_style="ring", progress_value=0.58, fill="$accent_secondary"),
            node("ram_pct_text", "text", 124, 50, 82, 24, text="58%", font_size=16.0, font_weight=700, align="center", tabular=True, fill="$text_primary"),
            node("ram_caption", "text", 124, 108, 82, 18, text="RAM", font_size=11.0, font_weight=600, align="center", fill="$text_muted"),
            node("gpu_ring", "progress", 226, 22, 82, 82, progress_style="ring", progress_value=0.41, fill="#38E8FF"),
            node("gpu_pct_text", "text", 226, 50, 82, 24, text="41%", font_size=16.0, font_weight=700, align="center", tabular=True, fill="$text_primary"),
            node("gpu_caption", "text", 226, 108, 82, 18, text="GPU", font_size=11.0, font_weight=600, align="center", fill="$text_muted"),
        ]),
        "properties": common_sys_props,
        "bindings": [
            {"target_layer": "cpu_ring", "property": "progress_value", "expr": "clamp(system.cpu_pct / 100, 0, 1)"},
            {"target_layer": "cpu_pct_text", "property": "text", "expr": "fmt0(system.cpu_pct) + '%'"},
            {"target_layer": "ram_ring", "property": "progress_value", "expr": "clamp(system.ram_pct / 100, 0, 1)"},
            {"target_layer": "ram_pct_text", "property": "text", "expr": "fmt0(system.ram_pct) + '%'"},
            {"target_layer": "gpu_ring", "property": "progress_value", "expr": "clamp(system.gpu_pct / 100, 0, 1)"},
            {"target_layer": "gpu_pct_text", "property": "text", "expr": "fmt0(system.gpu_pct) + '%'"},
            {"target_layer": "gpu_ring", "property": "visible", "expr": "prop.show_gpu"},
            {"target_layer": "gpu_pct_text", "property": "visible", "expr": "prop.show_gpu"},
            {"target_layer": "gpu_caption", "property": "visible", "expr": "prop.show_gpu"},
        ],
        "animations": [
            {"target_layer": "cpu_ring", "property": "opacity", "trigger": "time", "duration_ms": 2000, "easing": "pulse", "from": 0.85, "to": 1.0, "repeat": True},
        ],
    })

    # 16. sys-compact-telemetry
    w, h = 280, 96
    pkgs.append({
        "manifest": {
            "id": "sys-compact-telemetry",
            "name_vi": "Giám sát Thông Số Gọn",
            "name_en": "Compact Telemetry Monitor",
            "description_vi": "Thẻ thông số nhỏ gọn với 3 thanh tiến trình phân đoạn cho CPU, RAM, GPU.",
            "description_en": "Compact telemetry strip with segmented horizontal bars for CPU, RAM, and GPU.",
            "category": "system",
            "default_width": w, "default_height": h, "min_width": 200, "min_height": 80,
            "legacy_kind": "system_monitor", "legacy_template": "compact_telemetry",
            "permissions": ["system-stats"],
        },
        "style": style_obsidian(card_style="frosted_glass", palette="sora_ice", radius=14.0, density="compact"),
        "layout": node("root", "group", 0, 0, w, h, children=[
            *card_backdrop(w, h, 14.0),
            node("cpu_txt", "text", 14, 14, 84, 18, text="CPU 32%", font_size=12.0, font_weight=600, align="left", tabular=True, fill="$text_primary"),
            node("cpu_bar", "progress", 104, 18, 162, 8, progress_style="segmented", progress_value=0.32, fill="$accent"),
            node("ram_txt", "text", 14, 40, 84, 18, text="RAM 58%", font_size=12.0, font_weight=600, align="left", tabular=True, fill="$text_primary"),
            node("ram_bar", "progress", 104, 44, 162, 8, progress_style="segmented", progress_value=0.58, fill="$accent_secondary"),
            node("gpu_txt", "text", 14, 66, 84, 18, text="GPU 41%", font_size=12.0, font_weight=600, align="left", tabular=True, fill="$text_primary"),
            node("gpu_bar", "progress", 104, 70, 162, 8, progress_style="segmented", progress_value=0.41, fill="#38E8FF"),
        ]),
        "properties": common_sys_props,
        "bindings": [
            {"target_layer": "cpu_txt", "property": "text", "expr": "'CPU ' + fmt0(system.cpu_pct) + '%'"},
            {"target_layer": "cpu_bar", "property": "progress_value", "expr": "clamp(system.cpu_pct / 100, 0, 1)"},
            {"target_layer": "ram_txt", "property": "text", "expr": "'RAM ' + fmt0(system.ram_pct) + '%'"},
            {"target_layer": "ram_bar", "property": "progress_value", "expr": "clamp(system.ram_pct / 100, 0, 1)"},
            {"target_layer": "gpu_txt", "property": "text", "expr": "'GPU ' + fmt0(system.gpu_pct) + '%'"},
            {"target_layer": "gpu_bar", "property": "progress_value", "expr": "clamp(system.gpu_pct / 100, 0, 1)"},
        ],
        "animations": [
            {"target_layer": "cpu_bar", "property": "opacity", "trigger": "hover", "duration_ms": 180, "easing": "ease_out", "from": 0.9, "to": 1.0, "repeat": False},
        ],
    })

    # 17. sys-editorial-hud
    w, h = 340, 108
    pkgs.append({
        "manifest": {
            "id": "sys-editorial-hud",
            "name_vi": "Giám sát HUD Tạp Chí",
            "name_en": "Editorial HUD Monitor",
            "description_vi": "Chỉ số phần cứng tối giản không nền theo phong cách HUD kỹ thuật.",
            "description_en": "Frameless technical HUD readout displaying CPU, RAM, and GPU metrics cleanly.",
            "category": "system",
            "default_width": w, "default_height": h, "min_width": 240, "min_height": 84,
            "legacy_kind": "system_monitor", "legacy_template": "editorial_hud",
            "permissions": ["system-stats"],
        },
        "style": style_obsidian(card_style="minimal_floating", palette="cyber_ice", radius=0.0, border_width=0.0, blur_strength=0.0, bg_top="#00000000", bg_bottom="#00000000"),
        "layout": node("root", "group", 0, 0, w, h, children=[
            node("hud_rule", "shape", 8, 28, 324, 1, shape="line", stroke="#FFFFFF33", stroke_width=1.0),
            node("hud_title", "text", 8, 6, 324, 18, text="SORA AURA // SYSTEM HUD", font_size=10.5, font_weight=700, align="left", fill="$accent"),
            node("cpu_col", "text", 8, 38, 102, 42, text="32%", font_size=32.0, font_weight=800, align="left", tabular=True, fill="$text_primary"),
            node("ram_col", "text", 118, 38, 102, 42, text="58%", font_size=32.0, font_weight=800, align="left", tabular=True, fill="$text_primary"),
            node("gpu_col", "text", 228, 38, 102, 42, text="41%", font_size=32.0, font_weight=800, align="left", tabular=True, fill="$accent"),
            node("hud_labels", "text", 8, 84, 324, 18, text="CPU                  RAM                  GPU", font_size=10.5, font_weight=600, align="left", fill="$text_muted"),
        ]),
        "properties": common_sys_props,
        "bindings": [
            {"target_layer": "cpu_col", "property": "text", "expr": "fmt0(system.cpu_pct) + '%'"},
            {"target_layer": "ram_col", "property": "text", "expr": "fmt0(system.ram_pct) + '%'"},
            {"target_layer": "gpu_col", "property": "text", "expr": "fmt0(system.gpu_pct) + '%'"},
            {"target_layer": "gpu_col", "property": "visible", "expr": "prop.show_gpu"},
        ],
        "animations": [
            {"target_layer": "hud_rule", "property": "opacity", "trigger": "time", "duration_ms": 3000, "easing": "ease_in_out", "from": 0.35, "to": 0.85, "repeat": True},
        ],
    })

    return pkgs


def build_weather_packages() -> list[dict[str, Any]]:
    common_weather_props = [
        {"key": "unit", "label_vi": "Đơn vị nhiệt độ", "label_en": "Temperature Unit", "kind": "dropdown", "default": "celsius", "options": ["celsius", "fahrenheit"]},
        {"key": "show_humidity", "label_vi": "Hiện độ ẩm", "label_en": "Show Humidity", "kind": "checkbox", "default": True},
    ]

    temp_expr = "(prop.unit == 'fahrenheit') ? (fmt0(weather.temp_c * 9 / 5 + 32) + '°F') : (fmt0(weather.temp_c) + '°C')"
    cond_expr = "coalesce(weather.condition, 'Clear Sky')"
    loc_expr = "coalesce(weather.city, 'Hanoi')"
    meta_expr = "'Humidity ' + fmt0(weather.humidity_pct) + '% · Wind ' + fmt1(weather.wind_kph) + ' km/h'"

    pkgs: list[dict[str, Any]] = []

    # 18. weather-forecast-card
    w, h = 300, 144
    pkgs.append({
        "manifest": {
            "id": "weather-forecast-card",
            "name_vi": "Thời tiết Thẻ Dự Báo",
            "name_en": "Forecast Card Weather",
            "description_vi": "Thẻ thời tiết kính mờ hiển thị nhiệt độ, trạng thái bầu trời, độ ẩm và gió.",
            "description_en": "Frosted glass weather forecast card with temperature, condition, humidity, and wind.",
            "category": "weather",
            "default_width": w, "default_height": h, "min_width": 220, "min_height": 110,
            "legacy_kind": "weather", "legacy_template": "forecast_card",
            "permissions": ["network"],
        },
        "style": style_obsidian(card_style="frosted_glass", palette="sky_glass", radius=18.0, accent="#5CC8FF", accent_secondary="#FFD166"),
        "layout": node("root", "group", 0, 0, w, h, children=[
            *card_backdrop(w, h, 18.0),
            node("weather_orb", "shape", 20, 24, 48, 48, shape="ellipse", fill="$accent_secondary", opacity=0.9),
            node("temp_main", "text", 82, 16, 198, 52, text="26°C", font_size=44.0, font_weight=800, align="left", tabular=True, fill="$text_primary"),
            node("condition_text", "text", 82, 68, 198, 22, text="Partly Cloudy", font_size=14.0, font_weight=600, align="left", fill="$accent"),
            node("city_label", "text", 20, 96, 260, 18, text="HANOI", font_size=11.5, font_weight=700, align="left", fill="$text_primary"),
            node("meta_line", "text", 20, 116, 260, 18, text="Humidity 64% · Wind 12.4 km/h", font_size=11.5, font_weight=500, align="left", fill="$text_muted"),
        ]),
        "properties": common_weather_props,
        "bindings": [
            {"target_layer": "temp_main", "property": "text", "expr": temp_expr},
            {"target_layer": "condition_text", "property": "text", "expr": cond_expr},
            {"target_layer": "city_label", "property": "text", "expr": "upper(" + loc_expr + ")"},
            {"target_layer": "meta_line", "property": "text", "expr": meta_expr},
            {"target_layer": "meta_line", "property": "visible", "expr": "prop.show_humidity"},
        ],
        "animations": [
            {"target_layer": "weather_orb", "property": "opacity", "trigger": "time", "duration_ms": 3200, "easing": "pulse", "from": 0.78, "to": 1.0, "repeat": True},
        ],
    })

    # 19. weather-minimal-badge
    w, h = 216, 74
    pkgs.append({
        "manifest": {
            "id": "weather-minimal-badge",
            "name_vi": "Thời tiết Huy Hiệu Gọn",
            "name_en": "Minimal Badge Weather",
            "description_vi": "Huy hiệu thời tiết nhỏ gọn hiển thị nhiệt độ và địa điểm trong một dòng.",
            "description_en": "Compact minimal weather pill displaying current temperature, condition, and city.",
            "category": "weather",
            "default_width": w, "default_height": h, "min_width": 160, "min_height": 58,
            "legacy_kind": "weather", "legacy_template": "minimal_badge",
            "permissions": ["network"],
        },
        "style": style_obsidian(card_style="frosted_glass", palette="sky_glass", radius=24.0, density="compact", accent="#5CC8FF", accent_secondary="#FFD166"),
        "layout": node("root", "group", 0, 0, w, h, children=[
            *card_backdrop(w, h, 24.0),
            node("weather_dot", "shape", 16, 21, 32, 32, shape="ellipse", fill="$accent_secondary"),
            node("temp_badge", "text", 58, 12, 144, 28, text="26°C", font_size=22.0, font_weight=800, align="left", tabular=True, fill="$text_primary"),
            node("city_cond", "text", 58, 42, 144, 18, text="Hanoi · Clear", font_size=11.5, font_weight=500, align="left", fill="$text_muted"),
        ]),
        "properties": common_weather_props,
        "bindings": [
            {"target_layer": "temp_badge", "property": "text", "expr": temp_expr},
            {"target_layer": "city_cond", "property": "text", "expr": loc_expr + " + ' · ' + " + cond_expr},
        ],
        "animations": [
            {"target_layer": "weather_dot", "property": "opacity", "trigger": "hover", "duration_ms": 200, "easing": "ease_out", "from": 0.85, "to": 1.0, "repeat": False},
        ],
    })

    # 20. weather-editorial-weather
    w, h = 300, 124
    pkgs.append({
        "manifest": {
            "id": "weather-editorial-weather",
            "name_vi": "Thời tiết Poster Tạp Chí",
            "name_en": "Editorial Weather Poster",
            "description_vi": "Kiểu chữ thời tiết không nền phong cách tạp chí, nổi bật trên hình nền tối.",
            "description_en": "Frameless editorial weather composition pairing bold temperature typography with airy captions.",
            "category": "weather",
            "default_width": w, "default_height": h, "min_width": 220, "min_height": 96,
            "legacy_kind": "weather", "legacy_template": "editorial_weather",
            "permissions": ["network"],
        },
        "style": style_obsidian(card_style="minimal_floating", palette="editorial_ivory", font_family="Georgia", radius=0.0, border_width=0.0, blur_strength=0.0, bg_top="#00000000", bg_bottom="#00000000"),
        "layout": node("root", "group", 0, 0, w, h, children=[
            node("ed_temp", "text", 8, 4, 170, 74, text="26°C", font_size=62.0, font_weight=700, align="left", tabular=True, fill="$text_primary"),
            node("ed_cond", "text", 180, 20, 112, 24, text="Clear Sky", font_size=14.0, font_weight=600, italic=True, align="right", fill="$accent"),
            node("ed_city", "text", 180, 48, 112, 20, text="HANOI", font_size=11.5, font_weight=700, align="right", fill="$text_muted"),
            node("ed_rule", "shape", 8, 84, 284, 1, shape="line", stroke="#FFFFFF3A", stroke_width=1.0),
            node("ed_meta", "text", 8, 92, 284, 20, text="Humidity 64% · Wind 12.4 km/h", font_size=12.0, font_weight=400, align="left", fill="$text_muted"),
        ]),
        "properties": common_weather_props,
        "bindings": [
            {"target_layer": "ed_temp", "property": "text", "expr": temp_expr},
            {"target_layer": "ed_cond", "property": "text", "expr": cond_expr},
            {"target_layer": "ed_city", "property": "text", "expr": "upper(" + loc_expr + ")"},
            {"target_layer": "ed_meta", "property": "text", "expr": meta_expr},
        ],
        "animations": [
            {"target_layer": "ed_rule", "property": "opacity", "trigger": "time", "duration_ms": 2800, "easing": "ease_in_out", "from": 0.4, "to": 0.9, "repeat": True},
        ],
    })

    return pkgs


def build_network_battery_packages() -> list[dict[str, Any]]:
    common_net_props = [
        {"key": "show_battery", "label_vi": "Hiển thị pin", "label_en": "Show Battery Panel", "kind": "checkbox", "default": True},
        {"key": "accent_color", "label_vi": "Màu nhấn", "label_en": "Accent Color", "kind": "color", "default": "#4CC3FF"},
    ]

    dl_expr = "'↓ ' + fmt1(network.down_mbps) + ' MB/s'"
    ul_expr = "'↑ ' + fmt1(network.up_mbps) + ' MB/s'"
    bat_expr = "fmt0(battery.percent) + '%'"
    bat_state_expr = "battery.charging ? 'Charging' : 'On Battery'"

    pkgs: list[dict[str, Any]] = []

    # 21. net-dual-deck
    w, h = 320, 128
    pkgs.append({
        "manifest": {
            "id": "net-dual-deck",
            "name_vi": "Mạng & Pin Bảng Đôi",
            "name_en": "Dual Deck Network & Battery",
            "description_vi": "Bảng đôi theo dõi tốc độ tải xuống/tải lên cùng mức pin và trạng thái sạc.",
            "description_en": "Two-column obsidian glass card for live network throughput and battery charge status.",
            "category": "system",
            "default_width": w, "default_height": h, "min_width": 240, "min_height": 100,
            "legacy_kind": "network_battery", "legacy_template": "dual_deck",
            "permissions": ["system-stats"],
        },
        "style": style_obsidian(card_style="frosted_glass", palette="sora_ice", radius=18.0, accent="#38E8FF", accent_secondary="#4ADE80"),
        "layout": node("root", "group", 0, 0, w, h, children=[
            *card_backdrop(w, h, 18.0),
            node("net_title", "text", 16, 14, 136, 18, text="NETWORK", font_size=11.0, font_weight=700, align="left", fill="$text_muted"),
            node("net_down", "text", 16, 38, 136, 26, text="↓ 14.2 MB/s", font_size=16.0, font_weight=700, align="left", tabular=True, fill="$accent"),
            node("net_up", "text", 16, 68, 136, 22, text="↑ 3.8 MB/s", font_size=14.0, font_weight=600, align="left", tabular=True, fill="$text_primary"),
            node("divider", "shape", 160, 18, 1, 92, shape="line", stroke="#FFFFFF24", stroke_width=1.0),
            node("bat_title", "text", 176, 14, 128, 18, text="BATTERY", font_size=11.0, font_weight=700, align="left", fill="$text_muted"),
            node("bat_pct", "text", 176, 36, 128, 28, text="84%", font_size=22.0, font_weight=800, align="left", tabular=True, fill="$text_primary"),
            node("bat_bar", "progress", 176, 72, 128, 8, progress_style="bar", progress_value=0.84, fill="$accent_secondary"),
            node("bat_state", "text", 176, 88, 128, 18, text="Charging", font_size=11.5, font_weight=500, align="left", fill="$text_muted"),
        ]),
        "properties": common_net_props,
        "bindings": [
            {"target_layer": "net_down", "property": "text", "expr": dl_expr},
            {"target_layer": "net_up", "property": "text", "expr": ul_expr},
            {"target_layer": "bat_pct", "property": "text", "expr": bat_expr},
            {"target_layer": "bat_bar", "property": "progress_value", "expr": "clamp(battery.percent / 100, 0, 1)"},
            {"target_layer": "bat_state", "property": "text", "expr": bat_state_expr},
            {"target_layer": "bat_bar", "property": "visible", "expr": "prop.show_battery"},
        ],
        "animations": [
            {"target_layer": "bat_bar", "property": "opacity", "trigger": "time", "duration_ms": 2200, "easing": "pulse", "from": 0.8, "to": 1.0, "repeat": True},
        ],
    })

    # 22. net-slim-capsule
    w, h = 300, 56
    pkgs.append({
        "manifest": {
            "id": "net-slim-capsule",
            "name_vi": "Mạng & Pin Viên Thuốc Mảnh",
            "name_en": "Slim Capsule Network & Battery",
            "description_vi": "Thanh viên thuốc siêu mảnh gộp tốc độ mạng và phần trăm pin trên một hàng.",
            "description_en": "Single-row slim capsule combining live network speeds and battery level.",
            "category": "system",
            "default_width": w, "default_height": h, "min_width": 220, "min_height": 46,
            "legacy_kind": "network_battery", "legacy_template": "slim_capsule",
            "permissions": ["system-stats"],
        },
        "style": style_obsidian(card_style="frosted_glass", palette="sora_ice", radius=28.0, density="compact", accent="#38E8FF", accent_secondary="#4ADE80"),
        "layout": node("root", "group", 0, 0, w, h, children=[
            *card_backdrop(w, h, 28.0),
            node("net_down", "text", 18, 17, 94, 22, text="↓ 14.2 MB/s", font_size=12.5, font_weight=700, align="left", tabular=True, fill="$accent"),
            node("net_up", "text", 114, 17, 86, 22, text="↑ 3.8 MB/s", font_size=12.5, font_weight=600, align="left", tabular=True, fill="$text_primary"),
            node("bat_pct", "text", 206, 17, 46, 22, text="84%", font_size=12.5, font_weight=700, align="right", tabular=True, fill="$accent_secondary"),
            node("bat_ring", "progress", 258, 14, 28, 28, progress_style="ring", progress_value=0.84, fill="$accent_secondary"),
        ]),
        "properties": common_net_props,
        "bindings": [
            {"target_layer": "net_down", "property": "text", "expr": dl_expr},
            {"target_layer": "net_up", "property": "text", "expr": ul_expr},
            {"target_layer": "bat_pct", "property": "text", "expr": bat_expr},
            {"target_layer": "bat_ring", "property": "progress_value", "expr": "clamp(battery.percent / 100, 0, 1)"},
        ],
        "animations": [
            {"target_layer": "bat_ring", "property": "opacity", "trigger": "hover", "duration_ms": 180, "easing": "ease_out", "from": 0.85, "to": 1.0, "repeat": False},
        ],
    })

    return pkgs


def build_timer_packages() -> list[dict[str, Any]]:
    common_timer_props = [
        {"key": "mode", "label_vi": "Chế độ bộ đếm", "label_en": "Timer Mode", "kind": "dropdown", "default": "pomodoro", "options": ["pomodoro", "countdown", "stopwatch"]},
        {"key": "accent_color", "label_vi": "Màu nhấn", "label_en": "Accent Color", "kind": "color", "default": "#4CC3FF"},
    ]

    rem_expr = "pad2(floor(timer.remaining_sec / 60)) + ':' + pad2(floor(timer.remaining_sec % 60))"
    prog_expr = "clamp(timer.progress, 0, 1)"
    toggle_expr = "timer.running ? 'Pause' : 'Start'"
    label_expr = "coalesce(timer.label, 'Focus Session')"

    pkgs: list[dict[str, Any]] = []

    # 23. timer-radial-ring
    w, h = 290, 146
    pkgs.append({
        "manifest": {
            "id": "timer-radial-ring",
            "name_vi": "Hẹn Giờ Vòng Tròn Tập Trung",
            "name_en": "Radial Ring Timer",
            "description_vi": "Bộ đếm Pomodoro vòng tròn trực quan kèm nút bắt đầu/tạm dừng và đặt lại.",
            "description_en": "Circular Pomodoro & countdown ring with tabular remaining time and interactive toggle/reset.",
            "category": "productivity",
            "default_width": w, "default_height": h, "min_width": 220, "min_height": 116,
            "legacy_kind": "countdown_timer", "legacy_template": "radial_ring",
            "permissions": [],
        },
        "style": style_obsidian(card_style="frosted_glass", palette="focus_cyan", radius=18.0, accent="#4CC3FF", accent_secondary="#F59E0B"),
        "layout": node("root", "group", 0, 0, w, h, children=[
            *card_backdrop(w, h, 18.0),
            node("timer_ring", "progress", 18, 22, 102, 102, progress_style="ring", progress_value=0.72, fill="$accent"),
            node("timer_readout", "text", 18, 58, 102, 28, text="25:00", font_size=20.0, font_weight=800, align="center", tabular=True, fill="$text_primary"),
            node("timer_label", "text", 136, 26, 138, 22, text="Focus Session", font_size=14.0, font_weight=700, align="left", fill="$text_primary"),
            node("timer_mode", "text", 136, 50, 138, 18, text="POMODORO", font_size=11.0, font_weight=600, align="left", fill="$accent"),
            node("btn_toggle", "hit_zone", 136, 86, 66, 30, action="timer.toggle", text="Start", font_size=12.5, font_weight=700, align="center", fill="$accent"),
            node("btn_reset", "hit_zone", 210, 86, 64, 30, action="timer.reset", text="Reset", font_size=12.5, font_weight=600, align="center", fill="$text_muted"),
        ]),
        "properties": common_timer_props,
        "bindings": [
            {"target_layer": "timer_ring", "property": "progress_value", "expr": prog_expr},
            {"target_layer": "timer_readout", "property": "text", "expr": rem_expr},
            {"target_layer": "timer_label", "property": "text", "expr": label_expr},
            {"target_layer": "timer_mode", "property": "text", "expr": "upper(coalesce(prop.mode, 'pomodoro'))"},
            {"target_layer": "btn_toggle", "property": "text", "expr": toggle_expr},
        ],
        "animations": [
            {"target_layer": "timer_ring", "property": "opacity", "trigger": "time", "duration_ms": 2000, "easing": "pulse", "from": 0.85, "to": 1.0, "repeat": True},
        ],
    })

    # 24. timer-focus-banner
    w, h = 340, 108
    pkgs.append({
        "manifest": {
            "id": "timer-focus-banner",
            "name_vi": "Hẹn Giờ Dải Tập Trung",
            "name_en": "Focus Banner Timer",
            "description_vi": "Thanh dải ngang tập trung với thanh tiến trình và nút điều khiển nhanh.",
            "description_en": "Horizontal focus banner with progress bar, session title, and toggle/reset controls.",
            "category": "productivity",
            "default_width": w, "default_height": h, "min_width": 250, "min_height": 88,
            "legacy_kind": "countdown_timer", "legacy_template": "focus_banner",
            "permissions": [],
        },
        "style": style_obsidian(card_style="frosted_glass", palette="focus_amber", radius=16.0, accent="#F59E0B", accent_secondary="#4CC3FF"),
        "layout": node("root", "group", 0, 0, w, h, children=[
            *card_backdrop(w, h, 16.0),
            node("timer_label", "text", 18, 14, 170, 20, text="Focus Session", font_size=13.0, font_weight=700, align="left", fill="$text_primary"),
            node("timer_readout", "text", 196, 12, 126, 36, text="25:00", font_size=30.0, font_weight=800, align="right", tabular=True, fill="$accent"),
            node("timer_bar", "progress", 18, 56, 304, 8, progress_style="bar", progress_value=0.65, fill="$accent"),
            node("btn_toggle", "hit_zone", 18, 72, 72, 24, action="timer.toggle", text="Start", font_size=12.0, font_weight=700, align="left", fill="$accent"),
            node("btn_reset", "hit_zone", 102, 72, 72, 24, action="timer.reset", text="Reset", font_size=12.0, font_weight=600, align="left", fill="$text_muted"),
        ]),
        "properties": common_timer_props,
        "bindings": [
            {"target_layer": "timer_label", "property": "text", "expr": label_expr},
            {"target_layer": "timer_readout", "property": "text", "expr": rem_expr},
            {"target_layer": "timer_bar", "property": "progress_value", "expr": prog_expr},
            {"target_layer": "btn_toggle", "property": "text", "expr": toggle_expr},
        ],
        "animations": [
            {"target_layer": "timer_bar", "property": "opacity", "trigger": "hover", "duration_ms": 180, "easing": "ease_out", "from": 0.85, "to": 1.0, "repeat": False},
        ],
    })

    # 25. timer-editorial-clock
    w, h = 300, 126
    pkgs.append({
        "manifest": {
            "id": "timer-editorial-clock",
            "name_vi": "Hẹn Giờ Tạp Chí Tối Giản",
            "name_en": "Editorial Focus Timer",
            "description_vi": "Bộ đếm chữ lớn không nền mang phong cách tạp chí tối giản.",
            "description_en": "Frameless editorial countdown typography with hairline progress bar and quiet controls.",
            "category": "productivity",
            "default_width": w, "default_height": h, "min_width": 220, "min_height": 96,
            "legacy_kind": "countdown_timer", "legacy_template": "editorial_clock",
            "permissions": [],
        },
        "style": style_obsidian(card_style="minimal_floating", palette="editorial_ivory", font_family="Georgia", radius=0.0, border_width=0.0, blur_strength=0.0, bg_top="#00000000", bg_bottom="#00000000"),
        "layout": node("root", "group", 0, 0, w, h, children=[
            node("timer_label", "text", 8, 6, 284, 18, text="DEEP WORK", font_size=11.0, font_weight=700, align="center", fill="$accent"),
            node("timer_readout", "text", 8, 26, 284, 62, text="25:00", font_size=54.0, font_weight=700, align="center", tabular=True, fill="$text_primary"),
            node("timer_bar", "progress", 24, 92, 252, 3, progress_style="bar", progress_value=0.7, fill="$accent"),
            node("btn_toggle", "hit_zone", 76, 100, 68, 22, action="timer.toggle", text="Start", font_size=12.0, font_weight=600, align="center", fill="$text_primary"),
            node("btn_reset", "hit_zone", 156, 100, 68, 22, action="timer.reset", text="Reset", font_size=12.0, font_weight=500, align="center", fill="$text_muted"),
        ]),
        "properties": common_timer_props,
        "bindings": [
            {"target_layer": "timer_label", "property": "text", "expr": "upper(" + label_expr + ")"},
            {"target_layer": "timer_readout", "property": "text", "expr": rem_expr},
            {"target_layer": "timer_bar", "property": "progress_value", "expr": prog_expr},
            {"target_layer": "btn_toggle", "property": "text", "expr": toggle_expr},
        ],
        "animations": [
            {"target_layer": "timer_bar", "property": "opacity", "trigger": "time", "duration_ms": 2400, "easing": "ease_in_out", "from": 0.65, "to": 1.0, "repeat": True},
        ],
    })

    return pkgs


def build_audio_visualizer_packages() -> list[dict[str, Any]]:
    common_audio_props = [
        {"key": "sensitivity", "label_vi": "Độ nhạy âm thanh", "label_en": "Audio Sensitivity", "kind": "slider", "default": 1.25, "min": 0.4, "max": 3.0, "step": 0.05},
        {"key": "smoothing", "label_vi": "Độ mượt chuyển động", "label_en": "Motion Smoothing", "kind": "slider", "default": 0.72, "min": 0.1, "max": 0.95, "step": 0.05},
        {"key": "accent_color", "label_vi": "Màu chủ đạo", "label_en": "Primary Color", "kind": "color", "default": "#38E8FF"},
    ]

    specs = [
        (
            "audio-spectrum-bars",
            "spectrum_bars",
            "bars",
            "Sóng Âm Thanh Cột Phổ",
            "Spectrum Bars Visualizer",
            "Các cột phổ tần sắc nét phản ứng tức thì theo âm lượng hệ thống.",
            "Crisp vertical frequency spectrum bars reacting smoothly to system audio.",
            360, 128, 220, 84, "#38E8FF", "#6C8BFF",
        ),
        (
            "audio-mirrored-wave",
            "mirrored_wave",
            "mirrored_wave",
            "Sóng Âm Đối Xứng",
            "Mirrored Wave Visualizer",
            "Dải sóng đối xứng hai chiều cân bằng theo trục giữa.",
            "Symmetrical mirrored waveform expanding from a central horizon axis.",
            380, 128, 240, 84, "#5BC0FF", "#A78BFA",
        ),
        (
            "audio-neon-arc",
            "neon_arc",
            "radial",
            "Sóng Âm Vòng Cung Neon",
            "Neon Arc Visualizer",
            "Vòng cung quang phổ neon rực rỡ phản ứng mạnh theo dải bass.",
            "Radiant radial spectrum arc pulsing dynamically with low-frequency bass energy.",
            240, 240, 160, 160, "#38E8FF", "#F472B6",
        ),
        (
            "audio-liquid-orbit",
            "liquid_orbit",
            "orbit",
            "Sóng Âm Quỹ Đạo Lỏng",
            "Liquid Orbit Visualizer",
            "Quỹ đạo vòng ánh sáng uốn lượn mượt mà theo nhịp điệu âm nhạc.",
            "Fluid orbital audio halo undulating organically with live music energy.",
            240, 240, 160, 160, "#60A5FA", "#C084FC",
        ),
        (
            "audio-ribbon-equalizer",
            "ribbon_equalizer",
            "ribbon",
            "Sóng Âm Dải Lụa EQ",
            "Ribbon Equalizer Visualizer",
            "Dải lụa cân bằng đa tầng mềm mại cho màn hình rộng.",
            "Layered flowing ribbon equalizer engineered for wide desktop horizons.",
            400, 132, 240, 84, "#2DD4BF", "#38BDF8",
        ),
        (
            "audio-horizon-skyline",
            "horizon_skyline",
            "skyline",
            "Sóng Âm Đường Chân Trời",
            "Horizon Skyline Visualizer",
            "Đường chân trời ánh sáng thành phố dâng trào theo từng nhịp trống.",
            "Panoramic skyline silhouette rising along the desktop horizon with audio peaks.",
            420, 124, 260, 80, "#4CC3FF", "#818CF8",
        ),
    ]

    pkgs: list[dict[str, Any]] = []
    for pkg_id, tpl, chart_style, name_vi, name_en, desc_vi, desc_en, w, h, mw, mh, c1, c2 in specs:
        pkgs.append({
            "manifest": {
                "id": pkg_id,
                "name_vi": name_vi,
                "name_en": name_en,
                "description_vi": desc_vi,
                "description_en": desc_en,
                "category": "audio_visualizer",
                "default_width": w, "default_height": h, "min_width": mw, "min_height": mh,
                "legacy_kind": "audio_visualizer", "legacy_template": tpl,
                "permissions": ["audio"],
            },
            "style": style_obsidian(card_style="frosted_glass", palette="audio_neon", radius=18.0, accent=c1, accent_secondary=c2),
            "layout": node("root", "group", 0, 0, w, h, children=[
                *card_backdrop(w, h, 18.0),
                node("viz_chart", "chart", 14, 14, w - 28, h - 36, chart_style=chart_style, chart_source="audio.bands", fill="$accent", stroke="$accent_secondary"),
                node("peak_bar", "progress", 14, h - 14, w - 28, 4, progress_style="bar", progress_value=0.35, fill="$accent"),
            ]),
            "properties": common_audio_props,
            "bindings": [
                {"target_layer": "viz_chart", "property": "opacity", "expr": "clamp(0.45 + audio.energy * prop.sensitivity * 0.55, 0.35, 1.0)"},
                {"target_layer": "peak_bar", "property": "progress_value", "expr": "clamp(audio.band_0 * prop.sensitivity, 0, 1)"},
            ],
            "animations": [
                {"target_layer": "viz_chart", "property": "opacity", "trigger": "audio", "duration_ms": 180, "easing": "ease_out", "from": 0.65, "to": 1.0, "repeat": False},
            ],
        })

    return pkgs


def build_all_packages() -> list[dict[str, Any]]:
    all_pkgs = (
        build_clock_packages()
        + build_music_packages()
        + build_system_monitor_packages()
        + build_weather_packages()
        + build_network_battery_packages()
        + build_timer_packages()
        + build_audio_visualizer_packages()
    )
    assert len(all_pkgs) == 31, f"Expected 31 packages, got {len(all_pkgs)}"
    return all_pkgs


def write_package(pkg: dict[str, Any]) -> None:
    manifest = pkg["manifest"]
    style = pkg["style"]
    pkg_dir = WIDGETS_DIR / manifest["id"]
    pkg_dir.mkdir(parents=True, exist_ok=True)

    (pkg_dir / "manifest.toml").write_text(format_manifest_toml(manifest), encoding="utf-8", newline="\n")
    (pkg_dir / "style.toml").write_text(format_style_toml(style), encoding="utf-8", newline="\n")
    (pkg_dir / "layout.json").write_text(json.dumps(pkg["layout"], indent=2, ensure_ascii=False) + "\n", encoding="utf-8", newline="\n")
    (pkg_dir / "properties.json").write_text(json.dumps(pkg["properties"], indent=2, ensure_ascii=False) + "\n", encoding="utf-8", newline="\n")
    (pkg_dir / "bindings.json").write_text(json.dumps(pkg["bindings"], indent=2, ensure_ascii=False) + "\n", encoding="utf-8", newline="\n")
    (pkg_dir / "animations.json").write_text(json.dumps(pkg["animations"], indent=2, ensure_ascii=False) + "\n", encoding="utf-8", newline="\n")

    png_bytes = render_preview_png(manifest["category"], manifest["legacy_template"], style)
    (pkg_dir / "preview.png").write_bytes(png_bytes)


def main() -> None:
    WIDGETS_DIR.mkdir(parents=True, exist_ok=True)
    packages = build_all_packages()
    for pkg in packages:
        write_package(pkg)
    print(f"Generated {len(packages)} built-in Sora Aura widget packages in {WIDGETS_DIR}")


if __name__ == "__main__":
    main()
