# Changelog

All notable changes to **Sora Aura** are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [1.1.0] - 2026-12-22

Major UI refinement, permanent Windows 11 26H2 taskbar reliability overhaul, and multi-GPU display-adapter performance upgrade reducing open Studio UI idle CPU to **0.000%** (`-77 MB` Working Set RAM).

### Added

- **Calm Graphite & Soft Sapphire Design System**
  - Refined neutral graphite surfaces (`#0B0C0E` / `#111317` / `#171A20`) paired with Soft Sapphire (`#5E8BFF` / `#7DA4FF`) accents across all 7 Studio views, modals, telemetry strip, and onboarding wizard.
  - Upgraded Direct2D desktop widget cards, editorial typography hierarchy, weather badges, and `GlassPill` taskbar telemetry overlay for clean contrast and readability on any wallpaper.
- **Hot-Retire / Hot-Upgrade for Win11 XAML Taskbar TAP (`sora_taskbar_tap.dll`)**
  - Added per-build kernel event handshake (`Local\SoraAura.TaskbarTap.Build.v1.<hash12>.<pid>` + `Retire.v1`) allowing live `explorer.exe` TAP sessions to detach (`UnadviseVisualTreeChange`) and hot-load upgraded builds in ~1s with **zero Explorer restarts**.
  - Expanded tested Windows 11 XAML TAP build range through **Windows 11 26H2 (`22621..=27999`)**.
- **Repository Documentation, Demo Gallery & Authoring Guides**
  - Comprehensive bilingual-ready architecture & user guide in `README.md` with full UI demo screenshots (`docs/screenshots/`), `.soraw` widget authoring guide (`docs/widget-authoring.md`), `CONTRIBUTING.md`, `SECURITY.md`, and GitHub Issue/PR templates.

### Changed

- **Primary DXGI Display-Adapter Affinity (`PowerPreference::None`) & 0-FPS Open-Idle UI**
  - Bound both `SoraAura.exe` (`eframe` + `wgpu 30` DX12) and `WgslShaderBackend` to `IDXGIFactory1::EnumAdapters1(0)` (the active desktop-compositing GPU), keeping dGPUs asleep on Hybrid/Optimus laptops while preventing unconnected secondary CPU iGPUs from waking on MUX laptops and desktop PCs (`SoraAura.exe` open-idle CPU dropped from `6.24%` to **`0.000%`**, Working Set reduced from `235 MB` to **`158 MB`**, WGSL shader Working Set reduced from `136 MB` to **`91.6 MB`**).
  - Added `telemetry_visibly_changed` gating in `IpcClient` so `SoraAura.exe` sleeps at **0 FPS** when displayed metrics are unchanged while retaining up-to-the-second silent state updates.
- **Taskbar State Model & Dynamic Rules**
  - Changed `TaskbarDynamicRules::default().on_maximized` from `Some(Acrylic)` to `None` (`Off`) so `Crystal Clear` remains consistent when windows are maximized unless explicitly configured.
  - Preserved `desktop.style` when clicking *"Restore stock taskbar"* (`enabled = false`) and added `TaskbarSettings::heal_enabled_normal_trap()` + `activate()` across UI, Tray, and CLI.

### Fixed

- **Win11 26H2 Taskbar Hover Thumbnail Flyout Exclusion**: `VisualTreeTracker::has_taskbar_ancestor` now requires a `Taskbar.TaskbarFrame` ancestor and rejects `Flyout`/`Popup` subtrees, preventing `HoverFlyoutBackgroundControl` from turning taskbar preview flyouts transparent.
- **Background Daemon CPU & SWCA Oscillation**: Cached per-thread `IAppVisibility` COM proxy, ignored `QUNS_BUSY` false-fullscreen states, filtered sub-64px / child `EVENT_OBJECT_LOCATIONCHANGE` WinEvents and Win11 tray/flyout shell classes, skipped DXGI VRAM queries when widgets are hidden, and filtered Windows Defender `Access` file-watcher events (`0.000%` background CPU when occluded).
- **Clean Shutdown & `WndProc` Re-Entrancy Safety**: Removed crash sentinel cleanly on `WM_ENDSESSION` during Windows shutdown/reboot and converted all Win32 `WndProc` `RefCell` borrows to non-panicking `try_borrow_mut` / `try_borrow`.

## [1.0.0] - 2026-12-16

First public production release of **Sora Aura** — a Rust-native, ultra-low-RAM (`0.32 MB` idle Working Set), zero-telemetry live wallpaper, transparent taskbar, and declarative Direct2D desktop widget engine for Windows 10 & Windows 11 (21H2–26H2), built directly on native Windows APIs (zero Electron/WebView).

### Added

- **Multi-Monitor Wallpaper Engine**
  - Dual-strategy Win32 desktop attachment supporting both Windows 11 24H2–26H2 raised-desktop `Progman` child layering and Windows 10 / 11 `<= 23H2` `WorkerW` layering.
  - Per-Display, Span, and Clone layouts with saved Multi-Monitor Display Profiles, panic-safe `WallpaperGuard` native wallpaper restoration, and `TaskbarCreated` / `WM_DISPLAYCHANGE` / `WM_DPICHANGED` self-healing.
  - Event-driven full-Z-order `OcclusionEngine` (`SetWinEventHook` + `DWMWA_EXTENDED_FRAME_BOUNDS` + `SHQueryUserNotificationState`), `PowerWatcher` (battery, Battery Saver, sleep/lock, RDP), and per-app `.exe` performance rules.
- **Seamless Dual-Deck Video Crossfade**
  - Hardware-accelerated Windows Media Foundation (`IMFMediaEngine` DXVA / D3D11) playback for `MP4`, `WebM`, `MKV`, and `MOV` wallpapers.
  - Dual-deck compositor crossfade for smooth, zero-blink transitions between video wallpapers and playlists, alongside single-upload D3D11 static images (`0 FPS` idle redraw) and bounded streaming animated GIF/WebP playback.
- **WGSL GPU Shaders with 16-Band Audio Reactivity**
  - Native `wgpu 30.0` DX12 WGSL shader pipeline with `naga` pre-validation and bundled clean-room shaders (`obsidian_waves.wgsl`, `signal_grid.wgsl`, `aurora_drift.wgsl`).
  - Live WASAPI loopback FFT capture with automatic default output device hot-switching, feeding 16-band real-time audio spectrum uniforms (`audio_bands`) directly into WGSL shaders and desktop audio visualizers.
- **Safe Windows 10/11 Transparent Taskbar & Experimental Win11 XAML TAP**
  - Out-of-process Win32 SWCA (`SetWindowCompositionAttribute`) by default with targeted stock repaint (no `HWND_BROADCAST`), zero permanent Explorer changes, and automatic restoration on exit or uninstall.
  - Opt-in Experimental Win11 XAML TAP (`ext\sora_taskbar_tap.dll`, OFF by default) using `WH_CALLWNDPROC` hook + multi-instance `VisualDiagConnection` probing + kernel-managed shared memory (`Local\SoraAura.TaskbarClear.v1`), per-monitor primary & secondary taskbar transparency, lock-free content-hashed DLL staging, Explorer crash kill-switch (`≥ 2` crashes in 10 minutes), and non-blocking `TranslucentTB.exe` conflict detection.
- **Direct2D Taskbar Telemetry Pill & Fluent Acrylic Tray Menu**
  - Crisp, DPI-aware Direct2D taskbar telemetry pill displaying live CPU, RAM, network throughput, and compact status indicators.
  - Custom Win11 Fluent Acrylic dark-mode system tray menu with bilingual Vietnamese/English labels, live wallpaper status, Layout Lock toggle, and Safe Start (`--safe` / Shift-hold) recovery.
- **Declarative `.soraw` Desktop Widget Engine (31 Built-In Packages)**
  - Unified Direct2D/DirectWrite declarative renderer for `.soraw` widget packages (`manifest.toml`, `layout.json`, `style.toml`, `properties.json`, `bindings.json`, `animations.json`, `preview.png`) with sandboxed expression evaluation, permission disclosure, BLAKE3 checksums, and live `notify` hot-reload.
  - 31 migrated built-in packages across 7 widget categories (Clock & Calendar, SMTC Music Player with timeline interpolation & debounce, System Monitor, Audio Visualizer, opt-in Open-Meteo Weather, Network & Battery, Countdown/Focus Timer), 5 Card Styles, 6 Accent Palettes, 4 Surface Effects, 4 Designer Desk Presets, and drag-and-drop `.soraw`/`.auraw` import in the UI plus `SoraAuraCli widget validate|pack|install|uninstall|list`.
- **Bilingual Vietnamese / English Studio UI & Automation CLI**
  - Ephemeral `SoraAura.exe` studio (`eframe 0.38` + `wgpu 30.0` DX12 `LowPower`) that exits cleanly to **0.0 MB UI RAM** when closed while `SoraAuraDaemon.exe` remains in the system tray.
  - Full Vietnamese (`vi`) and English (`en`) localization across the Studio UI, fast keyboard navigation (`Ctrl+1..7`, `Ctrl+F`), and sub-20 ms Named Pipe CLI (`SoraAuraCli.exe`) for hotkeys and Stream Deck automation.
- **Hardened Release Build, Opt-In Update Checker & Dual Packaging**
  - Manual, opt-in GitHub Releases update check inside Settings (zero background phone-home; opens Releases page without auto-downloading unverified binaries).
  - Static CRT (`+crt-static`, zero `VCRUNTIME140.dll`), Control Flow Guard, ASLR/High-Entropy VA/NX, stripped personal paths & `.pdb`, custom multi-resolution `SoraAura.ico`, and embedded Win32 `VERSIONINFO` (`1.0.0.0`) across all binaries (`SoraAura.exe`, `SoraAuraDaemon.exe`, `SoraAuraCli.exe`, `sora_taskbar_tap.dll`).
  - Dual distribution: Portable `.zip` archive (`SoraAura-v1.0.0-win64-portable.zip`) and zero-UAC per-user Inno Setup 6 installer (`SoraAura-v1.0.0-win64-setup.exe`) with `SHA256SUMS.txt` and CycloneDX SBOM.
