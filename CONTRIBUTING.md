# Contributing to Sora Aura

Thank you for your interest in contributing to **Sora Aura** — a native Rust live wallpaper, transparent taskbar, and Direct2D desktop widget engine for Windows 10 & Windows 11.

## Core Engineering Principles

1. **Zero Bloat & Resource Discipline**:
   - Background daemon (`SoraAuraDaemon.exe`) must remain `≤ 20 MB` idle Working Set (`~0.33–2.20 MB` measured) and `0.000%` CPU when occluded/idle.
   - Studio UI (`SoraAura.exe`) must remain a separate ephemeral process (`0.00 MB` RAM when closed to tray, `0 FPS` when open and idle).
   - Static desktop widgets and static wallpapers must run at `0 FPS` when unchanged.
2. **Privacy & Offline-First**:
   - Zero telemetry, zero crash-report uploads, zero hidden network traffic.
   - Any feature touching the network (such as Open-Meteo weather or GitHub Releases update checking) must have an explicit opt-in/toggle and clear disclosure.
3. **Clean-Room Implementation**:
   - Never copy code, proprietary assets, shaders, icons, or UI layouts from third-party commercial wallpaper tools.
4. **Backward Compatibility**:
   - Changes to `settings.json` or `library.db` must include automatic schema migration with `.bak` backup creation and unit tests.

## Development Setup

- **OS**: Windows 10 (2004+) or Windows 11 (21H2–26H2) x64
- **Toolchain**: Visual Studio 2022 Build Tools (Desktop development with C++ / Windows 10/11 SDK) + Rust pinned in `rust-toolchain.toml` (`1.100.1`)

## Required Checks Before Opening a Pull Request

Every PR must pass all workspace tests, strict Clippy lints, dependency audits, and PE binary hygiene verification:

```powershell
# 1. Unit & integration tests across all 7 workspace crates
cargo test --workspace --locked

# 2. Strict lint gate (zero warnings allowed)
cargo clippy --workspace --all-targets --locked -- -D warnings

# 3. License & security advisory checks (when cargo-deny / cargo-audit installed)
cargo deny check
cargo audit

# 4. Build hardened release package & run PE security/hygiene verification
.\scripts\package-release.ps1 -Version "1.1.0" -TargetDir "target" -OutDir "dist"
```

## Licensing

By contributing to Sora Aura, you agree that your contributions will be dual-licensed under **MIT OR Apache-2.0**, matching the repository license.
