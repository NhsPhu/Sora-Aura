#!/usr/bin/env python3
"""Generate Sora Aura's multi-resolution Windows .ico icon using Python stdlib only.

Renders a 4x supersampled anti-aliased obsidian-and-cyan crystal diamond emblem
at 16x16, 32x32, 48x48, and 256x256 RGBA PNG frames and packs them into a
Windows Vista+ PNG-in-ICO file at ``assets/icons/SoraAura.ico``.

Usage:
    python -B scripts/generate-icon.py
"""

from __future__ import annotations

import math
import struct
import zlib
from pathlib import Path

SIZES = (16, 32, 48, 256)
SUPERSAMPLE = 4


def clamp(v: float, lo: float = 0.0, hi: float = 1.0) -> float:
    if v < lo:
        return lo
    if v > hi:
        return hi
    return v


def smoothstep(edge0: float, edge1: float, x: float) -> float:
    if edge0 == edge1:
        return 0.0 if x < edge0 else 1.0
    t = clamp((x - edge0) / (edge1 - edge0))
    return t * t * (3.0 - 2.0 * t)


def lerp(a: float, b: float, t: float) -> float:
    return a + (b - a) * t


def blend_over(
    dst_r: float,
    dst_g: float,
    dst_b: float,
    dst_a: float,
    src_r: float,
    src_g: float,
    src_b: float,
    src_a: float,
) -> tuple[float, float, float, float]:
    """Porter-Duff source-over compositing in straight RGBA [0..1]."""
    out_a = src_a + dst_a * (1.0 - src_a)
    if out_a <= 1e-6:
        return (0.0, 0.0, 0.0, 0.0)
    inv_a = 1.0 - src_a
    out_r = (src_r * src_a + dst_r * dst_a * inv_a) / out_a
    out_g = (src_g * src_a + dst_g * dst_a * inv_a) / out_a
    out_b = (src_b * src_a + dst_b * dst_a * inv_a) / out_a
    return (out_r, out_g, out_b, out_a)


def blend_add(
    dst_r: float,
    dst_g: float,
    dst_b: float,
    dst_a: float,
    add_r: float,
    add_g: float,
    add_b: float,
    strength: float,
) -> tuple[float, float, float, float]:
    """Additive luminous highlight clipped safely within existing badge alpha."""
    s = strength * dst_a
    return (
        clamp(dst_r + add_r * s),
        clamp(dst_g + add_g * s),
        clamp(dst_b + add_b * s),
        dst_a,
    )


def sd_rounded_box(x: float, y: float, bx: float, by: float, r: float) -> float:
    """Signed distance to an axis-aligned rounded rectangle centered at origin."""
    qx = abs(x) - bx + r
    qy = abs(y) - by + r
    ox = qx if qx > 0.0 else 0.0
    oy = qy if qy > 0.0 else 0.0
    outside = math.hypot(ox, oy)
    inside = min(max(qx, qy), 0.0)
    return outside + inside - r


def sd_diamond(x: float, y: float, rx: float, ry: float) -> float:
    """Signed distance approximation to a diamond with half-axes (rx, ry)."""
    ax = abs(x)
    ay = abs(y)
    # Normal vector of first-quadrant edge: (ry, rx) / hypot(rx, ry)
    inv_len = 1.0 / math.hypot(rx, ry)
    return (ax * ry + ay * rx - rx * ry) * inv_len


def sample_icon(nx: float, ny: float, aa: float, small_boost: float) -> tuple[float, float, float, float]:
    """Evaluate icon color at normalized coordinates nx, ny in [-1, 1].

    Args:
        nx: Horizontal coordinate (-1 left .. +1 right).
        ny: Vertical coordinate (-1 top .. +1 bottom).
        aa: Anti-aliasing transition width in normalized units.
        small_boost: [0..1] emphasis factor for crisp 16px/32px legibility.
    """
    # 1. Deep obsidian rounded-squircle badge (#070B14 -> #111827)
    badge_half = 0.89
    badge_radius = 0.42
    d_badge = sd_rounded_box(nx, ny, badge_half, badge_half, badge_radius)

    # Outer soft drop shadow outside badge (subtle for clean Explorer presentation)
    if d_badge > aa * 2.5:
        return (0.0, 0.0, 0.0, 0.0)

    badge_alpha = 1.0 - smoothstep(-aa, aa, d_badge)
    if badge_alpha <= 1e-4:
        return (0.0, 0.0, 0.0, 0.0)

    # Obsidian diagonal gradient (#070B14 bottom-right -> #111827 top-left)
    grad_t = clamp(0.5 - 0.38 * ny - 0.20 * nx)
    r = lerp(0x07 / 255.0, 0x11 / 255.0, grad_t)
    g = lerp(0x0B / 255.0, 0x18 / 255.0, grad_t)
    b = lerp(0x14 / 255.0, 0x27 / 255.0, grad_t)
    a = badge_alpha

    # Subtle ambient obsidian sheen near top-left
    sheen_dist = math.hypot(nx + 0.25, ny + 0.55)
    sheen = math.exp(-sheen_dist * sheen_dist * 2.4) * 0.14
    r, g, b, a = blend_add(r, g, b, a, 0.45, 0.72, 1.0, sheen)

    # Subtle dark bevel along bottom-right inner edge
    rim_width = 0.055 + 0.025 * small_boost
    inner_rim = smoothstep(-rim_width - aa, -aa, d_badge) * (1.0 - smoothstep(-aa, aa, d_badge))

    # Ice Cyan (#8CE7FF) top-edge specular rim + faint cool wrap around sides
    top_weight = clamp((-ny - 0.12) / 0.85)
    side_weight = 0.14 + 0.86 * (top_weight ** 1.35)
    rim_strength = inner_rim * (0.20 + 0.58 * side_weight) * (1.0 + 0.25 * small_boost)
    r, g, b, a = blend_add(
        r, g, b, a,
        0x8C / 255.0, 0xE7 / 255.0, 0xFF / 255.0,
        rim_strength,
    )

    # 2. Soft radial Electric Blue (#296CFF) + Ice Cyan (#8CE7FF) halo behind crystal
    rad = math.hypot(nx * 1.05, ny * 0.92)
    halo_blue = math.exp(-rad * rad * 3.1) * 0.46
    halo_cyan = math.exp(-rad * rad * 8.5) * 0.34
    r, g, b, a = blend_add(r, g, b, a, 0x29 / 255.0, 0x6C / 255.0, 0xFF / 255.0, halo_blue)
    r, g, b, a = blend_add(r, g, b, a, 0x8C / 255.0, 0xE7 / 255.0, 0xFF / 255.0, halo_cyan)

    # Subtle concentric aura ring around crystal for studio depth
    ring_d = abs(math.hypot(nx, ny) - 0.58)
    ring_glow = math.exp(-(ring_d / 0.045) ** 2) * 0.14 * (1.0 - 0.4 * small_boost)
    r, g, b, a = blend_add(r, g, b, a, 0x5A / 255.0, 0xC8 / 255.0, 0xFF / 255.0, ring_glow)

    # 3. Faceted Crystal Diamond Centerpiece
    # Outer diamond: taller elegant vertical proportion
    dx_outer = 0.48 + 0.04 * small_boost
    dy_outer = 0.64 + 0.03 * small_boost
    d_outer = sd_diamond(nx, ny, dx_outer, dy_outer)
    outer_mask = 1.0 - smoothstep(-aa, aa, d_outer)

    if outer_mask > 1e-4:
        # Four primary facets split by x=0 and y=0 with crisp studio lighting
        # Palette anchors:
        #   Ice Cyan:      #8CE7FF (0.549, 0.906, 1.000)
        #   Electric Blue: #296CFF (0.161, 0.424, 1.000)
        #   Deep Cobalt:   #10349A (0.063, 0.204, 0.604)
        center_pull = clamp(1.0 - math.hypot(nx / dx_outer, ny / dy_outer))

        if nx <= 0.0 and ny <= 0.0:
            # Top-left facet: brightest Ice Cyan specular catch
            fr = lerp(0x52 / 255.0, 0xA8 / 255.0, 0.45 + 0.55 * center_pull)
            fg = lerp(0xC8 / 255.0, 0xF4 / 255.0, 0.45 + 0.55 * center_pull)
            fb = 1.0
        elif nx > 0.0 and ny <= 0.0:
            # Top-right facet: vibrant Electric Blue -> Ice Cyan
            fr = lerp(0x29 / 255.0, 0x6E / 255.0, 0.35 + 0.65 * center_pull)
            fg = lerp(0x7A / 255.0, 0xD8 / 255.0, 0.35 + 0.65 * center_pull)
            fb = 1.0
        elif nx <= 0.0 and ny > 0.0:
            # Bottom-left facet: luminous Electric Blue
            fr = lerp(0x1E / 255.0, 0x45 / 255.0, 0.30 + 0.70 * center_pull)
            fg = lerp(0x5B / 255.0, 0xA8 / 255.0, 0.30 + 0.70 * center_pull)
            fb = lerp(0xEE / 255.0, 1.0, center_pull)
        else:
            # Bottom-right facet: deep faceted sapphire shadow for 3D contrast
            fr = lerp(0x10 / 255.0, 0x29 / 255.0, 0.25 + 0.75 * center_pull)
            fg = lerp(0x32 / 255.0, 0x6C / 255.0, 0.25 + 0.75 * center_pull)
            fb = lerp(0x9C / 255.0, 0xF5 / 255.0, 0.30 + 0.70 * center_pull)

        # Secondary inner crown facet (smaller rotated-proportion crystal table)
        d_inner = sd_diamond(nx, ny, dx_outer * 0.50, dy_outer * 0.50)
        inner_mask = 1.0 - smoothstep(-aa, aa, d_inner)
        if inner_mask > 1e-4:
            # Inner crown lifts brilliance toward starlight cyan
            crown_r = lerp(0x6C / 255.0, 0xDC / 255.0, center_pull)
            crown_g = lerp(0xD8 / 255.0, 0xF8 / 255.0, center_pull)
            crown_b = 1.0
            crown_mix = inner_mask * (0.42 if (nx > 0.0 and ny > 0.0) else 0.58)
            fr = lerp(fr, crown_r, crown_mix)
            fg = lerp(fg, crown_g, crown_mix)
            fb = lerp(fb, crown_b, crown_mix)

        # Crisp specular bevel along diamond edges
        edge_hl = math.exp(-((d_outer + 0.015) / (0.022 + 0.012 * small_boost)) ** 2)
        edge_dir = 0.45 + 0.55 * clamp(-0.6 * ny - 0.4 * nx + 0.3)
        fr = clamp(fr + (0x8C / 255.0) * edge_hl * edge_dir * 0.55)
        fg = clamp(fg + (0xE7 / 255.0) * edge_hl * edge_dir * 0.55)
        fb = clamp(fb + 1.0 * edge_hl * edge_dir * 0.55)

        # Crisp center vertical & horizontal crystal ridge lines
        ridge_w = 0.018 + 0.014 * small_boost
        ridge_v = math.exp(-(abs(nx) / ridge_w) ** 2) * (1.0 - smoothstep(0.0, dy_outer, abs(ny)))
        ridge_h = math.exp(-(abs(ny) / ridge_w) ** 2) * (1.0 - smoothstep(0.0, dx_outer, abs(nx)))
        ridge = clamp(ridge_v * 0.42 + ridge_h * 0.28)
        fr = clamp(fr + (0xE6 / 255.0) * ridge)
        fg = clamp(fg + (0xF6 / 255.0) * ridge)
        fb = clamp(fb + 1.0 * ridge)

        r, g, b, a = blend_over(r, g, b, a, fr, fg, fb, outer_mask)

    # 4. Bright starlight core (#F1F5FF) + crisp 4-point star flare
    core_dist = math.hypot(nx, ny)
    core_glow = math.exp(-(core_dist / (0.145 + 0.03 * small_boost)) ** 2) * 0.95
    flare_v = math.exp(-(abs(nx) / (0.024 + 0.012 * small_boost)) ** 2) * math.exp(-(abs(ny) / 0.30) ** 2)
    flare_h = math.exp(-(abs(ny) / (0.024 + 0.012 * small_boost)) ** 2) * math.exp(-(abs(nx) / 0.24) ** 2)
    star = clamp(core_glow + 0.55 * max(flare_v, flare_h))
    if star > 1e-4:
        r, g, b, a = blend_add(
            r, g, b, a,
            0xF1 / 255.0, 0xF5 / 255.0, 0xFF / 255.0,
            star,
        )

    return (clamp(r), clamp(g), clamp(b), clamp(a))


def render_rgba(size: int) -> bytes:
    """Render an RGBA8 buffer of shape (size, size) with 4x4 supersampling."""
    ss = SUPERSAMPLE
    inv_ss2 = 1.0 / (ss * ss)
    # Anti-aliasing width scales with pixel size in normalized [-1, 1] space
    aa = 1.5 / size
    small_boost = clamp((48.0 - size) / 32.0)

    # Precompute subpixel offsets within [0, 1)
    offsets = [(k + 0.5) / ss for k in range(ss)]
    inv_half_size = 2.0 / size

    buf = bytearray(size * size * 4)
    idx = 0
    for py in range(size):
        ny_samples = [(py + oy) * inv_half_size - 1.0 for oy in offsets]
        for px in range(size):
            nx_samples = [(px + ox) * inv_half_size - 1.0 for ox in offsets]
            acc_r = 0.0
            acc_g = 0.0
            acc_b = 0.0
            acc_a = 0.0
            for ny in ny_samples:
                for nx in nx_samples:
                    sr, sg, sb, sa = sample_icon(nx, ny, aa, small_boost)
                    # Accumulate premultiplied alpha for accurate anti-aliasing
                    acc_r += sr * sa
                    acc_g += sg * sa
                    acc_b += sb * sa
                    acc_a += sa

            out_a = acc_a * inv_ss2
            if out_a > 1e-6:
                out_r = clamp((acc_r * inv_ss2) / out_a)
                out_g = clamp((acc_g * inv_ss2) / out_a)
                out_b = clamp((acc_b * inv_ss2) / out_a)
            else:
                out_r = out_g = out_b = 0.0

            buf[idx] = int(out_r * 255.0 + 0.5)
            buf[idx + 1] = int(out_g * 255.0 + 0.5)
            buf[idx + 2] = int(out_b * 255.0 + 0.5)
            buf[idx + 3] = int(clamp(out_a) * 255.0 + 0.5)
            idx += 4

    return bytes(buf)


def png_chunk(chunk_type: bytes, data: bytes) -> bytes:
    crc = zlib.crc32(chunk_type)
    crc = zlib.crc32(data, crc) & 0xFFFFFFFF
    return struct.pack(">I", len(data)) + chunk_type + data + struct.pack(">I", crc)


def encode_png_rgba(width: int, height: int, rgba: bytes) -> bytes:
    """Encode raw RGBA8 bytes into a standard RGBA PNG image."""
    stride = width * 4
    if len(rgba) != stride * height:
        raise ValueError(f"Expected {stride * height} bytes, got {len(rgba)}")

    raw = bytearray((stride + 1) * height)
    dst = 0
    for y in range(height):
        raw[dst] = 0  # Filter type 0 (None)
        dst += 1
        src = y * stride
        raw[dst : dst + stride] = rgba[src : src + stride]
        dst += stride

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    idat = zlib.compress(bytes(raw), level=9)

    return (
        b"\x89PNG\r\n\x1a\n"
        + png_chunk(b"IHDR", ihdr)
        + png_chunk(b"IDAT", idat)
        + png_chunk(b"IEND", b"")
    )


def build_ico(frames: list[tuple[int, bytes]]) -> bytes:
    """Pack PNG-compressed frames into a Windows Vista+ .ico container."""
    count = len(frames)
    header = struct.pack("<HHH", 0, 1, count)
    offset = 6 + 16 * count
    entries = bytearray()
    payload = bytearray()

    for size, png_bytes in frames:
        w_byte = 0 if size >= 256 else size
        h_byte = 0 if size >= 256 else size
        entries += struct.pack(
            "<BBBBHHII",
            w_byte,
            h_byte,
            0,  # color count (0 for 32-bit RGBA)
            0,  # reserved
            1,  # color planes
            32,  # bits per pixel
            len(png_bytes),
            offset,
        )
        payload += png_bytes
        offset += len(png_bytes)

    return header + bytes(entries) + bytes(payload)


def verify_ico(ico_bytes: bytes, expected_sizes: tuple[int, ...]) -> list[tuple[int, int, int]]:
    """Validate ICO header, directory entries, and embedded PNG IHDR dimensions."""
    if len(ico_bytes) < 6:
        raise ValueError("ICO file too short")
    reserved, img_type, count = struct.unpack_from("<HHH", ico_bytes, 0)
    if reserved != 0 or img_type != 1:
        raise ValueError(f"Invalid ICO header: reserved={reserved}, type={img_type}")
    if count != len(expected_sizes):
        raise ValueError(f"Expected {len(expected_sizes)} frames, found {count}")

    summary: list[tuple[int, int, int]] = []
    for i, exp_size in enumerate(expected_sizes):
        off = 6 + i * 16
        w_b, h_b, _cc, _res, planes, bpp, size_bytes, img_off = struct.unpack_from(
            "<BBBBHHII", ico_bytes, off
        )
        width = 256 if w_b == 0 else w_b
        height = 256 if h_b == 0 else h_b
        if width != exp_size or height != exp_size:
            raise ValueError(
                f"Entry {i}: expected {exp_size}x{exp_size}, got {width}x{height}"
            )
        if planes != 1 or bpp != 32:
            raise ValueError(f"Entry {i}: unexpected planes={planes}, bpp={bpp}")
        frame = ico_bytes[img_off : img_off + size_bytes]
        if len(frame) != size_bytes or not frame.startswith(b"\x89PNG\r\n\x1a\n"):
            raise ValueError(f"Entry {i}: payload is not a valid PNG signature")
        ihdr_len, ihdr_type, pw, ph, bit_depth, color_type = struct.unpack_from(
            ">I4sIIBB", frame, 8
        )
        if ihdr_type != b"IHDR" or ihdr_len != 13 or pw != exp_size or ph != exp_size:
            raise ValueError(
                f"Entry {i}: invalid PNG IHDR ({ihdr_type!r}, {pw}x{ph})"
            )
        if bit_depth != 8 or color_type != 6:
            raise ValueError(
                f"Entry {i}: expected 8-bit RGBA PNG, got depth={bit_depth}, color={color_type}"
            )
        summary.append((pw, ph, size_bytes))
    return summary


def main() -> None:
    repo_root = Path(__file__).resolve().parent.parent
    out_path = repo_root / "assets" / "icons" / "SoraAura.ico"
    out_path.parent.mkdir(parents=True, exist_ok=True)

    frames: list[tuple[int, bytes]] = []
    for size in SIZES:
        rgba = render_rgba(size)
        png = encode_png_rgba(size, size, rgba)
        frames.append((size, png))

    ico_bytes = build_ico(frames)
    verified = verify_ico(ico_bytes, SIZES)
    out_path.write_bytes(ico_bytes)

    print(f"Generated {out_path} ({len(ico_bytes)} bytes, {len(verified)} PNG frames):")
    for pw, ph, nbytes in verified:
        print(f"  - {pw}x{ph} RGBA PNG ({nbytes} bytes)")


if __name__ == "__main__":
    main()
