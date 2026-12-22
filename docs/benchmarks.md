# Sora Aura — Complete Performance Benchmarks & Build Verification (`v1.1.0`)

Reproducible end-to-end performance baseline measured on **Windows 11 26H2 (`Build 26300.10251`, x64, 16 logical cores, `1920x1080 @ 144 Hz`, `125% DPI`, NVIDIA GeForce RTX 3050 Laptop GPU + AMD Radeon Graphics)** against the hardened `v1.1.0` release deployed to `D:\Save\SoraAura`.

---

## 1. Reproducible Benchmark Commands

```powershell
# Quick headless daemon + CLI IPC latency & clean-exit benchmark
.\scripts\benchmark-headless.ps1 -BinDir "D:\Save\SoraAura\bin"

# Full isolated headless + live Win32 Progman attach + WGSL DX12 + ephemeral UI (0.00 MB close) suite
.\scripts\bench_ram.ps1 -InstallDir "D:\Save\SoraAura"

# Hardened PE binary audit (+crt-static, CFG/ASLR/NX, 0 personal paths, 0 .pdb, VERSIONINFO)
.\scripts\verify-binary.ps1 -Path "D:\Save\SoraAura\bin\SoraAura.exe","D:\Save\SoraAura\bin\SoraAuraDaemon.exe","D:\Save\SoraAura\bin\SoraAuraCli.exe","D:\Save\SoraAura\ext\sora_taskbar_tap.dll"
```

---

## 2. Background Daemon (`SoraAuraDaemon.exe`) — Memory, VRAM & CPU

| Workload Scenario | Working Set (`WS`) | Private Memory | GPU VRAM | Steady CPU (`16c`) | Notes / Budget Status |
| --- | --- | --- | --- | --- | --- |
| **Headless Idle (`--headless`, 2s post-start)** | **0.33 MB** (`2.64 MB` after CLI workload) | **2.90–3.07 MB** | **0.00 MB** | **0.000%** | **PASS (`≤ 20 MB`)** — `K32EmptyWorkingSet` trims cold pages |
| **Live Win32 Desktop Idle (0 wallpapers, 3.4s post-start)** | **2.20 MB** | **3.97 MB** | **0.00 MB** | **0.000%** | **PASS (`≤ 20 MB`)** — `win11_raised_desktop_progman_child` |
| **1080p Hardware Video (D3D11 MF) + Win11 XAML Clear Taskbar (Occluded / Auto-Paused)** | **7.85–7.93 MB** (`~38 MB` pre-trim after long soak) | **136.96–137.62 MB** | **9.40–18.29 MB** | **0.000–0.039%** (`0.0 FPS`) | **PASS (`0 FPS` occluded)** — `tap_active = true`, zero `QUNS_BUSY` / SWCA 1 Hz oscillation |
| **Live WGSL Shader (`obsidian_waves`, `wgpu 30` DX12, primary display adapter)** | **91.58 MB** (drops to `40.36 MB` on `clear`) | **163.40 MB** | **66.65 MB** | **0.000%** when occluded | `PowerPreference::None` binds directly to DXGI `EnumAdapters1(0)` without waking secondary iGPUs |
| **Daemon + Taskbar Telemetry Pill (`1 Hz` Direct2D `GlassPill`)** | **27.46 MB** | **141.90 MB** | **18.29 MB** | **0.170%** | Hardware Direct2D/DirectWrite layered pill on `Shell_TrayWnd` |
| **Daemon + 3 Desktop Widgets (`sora_classic` `.soraw` Direct2D suite)** | **37.02 MB** | **144.17 MB** | **18.29 MB** | **0.049%** | Event-driven dirty-rect Direct2D rendering (`0 FPS` between data ticks) |
| **Daemon answering open Studio UI (`1 Hz` `GetTelemetry` IPC)** | **7.85–70.23 MB** | **137.62 MB** | **18.29 MB** | **0.033–0.136%** | Skips DXGI VRAM queries when desktop & taskbar widgets are hidden |

---

## 3. Foreground Studio UI (`SoraAura.exe`) — Open vs. Closed to Tray

| UI State | Working Set (`WS`) | Private Memory | Steady CPU (`16c`) | Notes |
| --- | --- | --- | --- | --- |
| **Closed to System Tray (`WM_CLOSE` / `exit(0)`)** | **0.00 MB** | **0.00 MB** | **0.000%** | **PASS (`0 MB` target)** — Ephemeral process terminates completely |
| **Open & Idle — Library View (`S01`, virtualized 16:9 grid)** | **158.03 MB** | **186.12 MB** | **0.000%** (`0.0 ms / 5s`) | **0 FPS idle** — `telemetry_visibly_changed` suppresses no-op 1 Hz repaints; single active DX12 display adapter |
| **Open — Taskbar View (`1 Hz` live `system_metrics` preview)** | **156.26 MB** | **190.79 MB** | **0.000%** (`0.0 ms / 2s`) | `PresentMode::Fifo` + primary DXGI display adapter (`0` cross-adapter copies) |

> **Engineering Note (Hybrid / MUX GPU Adapter Affinity):** Both `SoraAura.exe` (`eframe` + `wgpu 30` DX12) and `WgslShaderBackend` use `wgpu::PowerPreference::None` (`IDXGIFactory1::EnumAdapters1(0)` = primary desktop-compositing adapter) rather than `PowerPreference::LowPower`. On Hybrid/Optimus laptops where the internal panel is driven by the iGPU, Adapter 0 *is* the iGPU (keeping the dGPU asleep in D3cold). On MUX-switched laptops and desktop PCs with unconnected CPU iGPUs, Adapter 0 uses the active display GPU directly—eliminating dual-driver loading (`-77 MB` Working Set, `-128 MB` Private RAM) and preventing secondary `amdxc64.dll` DX12 driver spin (`6.24%` → `0.000%` CPU).

---

## 4. Named Pipe CLI (`SoraAuraCli.exe`) Round-Trip Latencies

Includes cold Win32 process creation + current-user SDDL Named Pipe handshake (`protocol_version = 1`):

| Command | Measured Latency | Target |
| --- | --- | --- |
| `SoraAuraCli status` (10-run cold-spawn average) | **27.75 ms** avg (min `23.27 ms`, max `40.09 ms`) | `< 50 ms` (**PASS**) |
| `SoraAuraCli status --json` | **25.09 ms** | `< 50 ms` (**PASS**) |
| `SoraAuraCli pause` | **21.09 ms** | `< 50 ms` (**PASS**) |
| `SoraAuraCli resume` | **20.75 ms** | `< 50 ms` (**PASS**) |
| `SoraAuraCli reload` | **21.22 ms** | `< 50 ms` (**PASS**) |
| `SoraAuraCli apply obsidian_waves` | **24.34 ms** | `< 50 ms` (**PASS**) |
| `SoraAuraCli quit` | **20.02 ms** | `< 50 ms` (**PASS**) |

---

## 5. Hardened Release Binary Sizes & PE Security Audit

Built with Rust `1.100.1`, `lto = "fat"`, `codegen-units = 1`, `strip = true`, `panic = "abort"` (EXEs) / `panic = "unwind"` (`sora_taskbar_tap.dll`), `+crt-static`, `-C control-flow-guard`, `/DYNAMICBASE`, `/HIGHENTROPYVA`, `/NXCOMPAT`, `/DEBUG:NONE`, and `--remap-path-prefix`.

| Artifact | Size | Static CRT (0 `VCRUNTIME140`) | `CFG` / `ASLR` / `NX` | 0 `C:\Users\` & 0 `.pdb` | `VERSIONINFO` |
| --- | --- | --- | --- | --- | --- |
| `bin\SoraAura.exe` | **14.96 MB** | PASS | PASS | PASS | `Sora Aura` `1.0.0.0` |
| `bin\SoraAuraDaemon.exe` | **10.95 MB** | PASS | PASS | PASS | `Sora Aura` `1.0.0.0` |
| `bin\SoraAuraCli.exe` | **3.23 MB** | PASS | PASS | PASS | `Sora Aura` `1.0.0.0` |
| `ext\sora_taskbar_tap.dll` | **0.38 MB** | PASS | PASS | PASS | `Sora Aura` `1.0.0.0` |
| `SoraAura-v1.0.0-win64-portable.zip` | **14.17 MB** | — | — | — | SHA-256 verified |

---

## 6. Test, Lint & Reliability Verification Summary

- `cargo clippy --workspace --all-targets -- -D warnings`: **0 warnings**.
- `cargo test --workspace`: **100% green** across `rwe-core`, `rwe-win-desktop`, `rwe-renderer`, `rwe-taskbar-tap`, `wallpaper-daemon`, `wallpaper-ui`, and `wallpaper-cli` (including Win11 26H2 `HoverFlyoutBackgroundControl` exclusion, `TaskbarSettings::heal_enabled_normal_trap`, IPC parser fuzzing, `.soraw` zip-bomb/zip-slip/permission adversarial tests, and `telemetry_visibly_changed` 0-FPS idle gating).
- Live Windows 11 26H2 (`Build 26300.10251`) verification:
  - Per-build hot-retire/hot-upgrade of `sora_taskbar_tap.dll` inside `explorer.exe` (`0` Explorer restarts, `0` crashes).
  - Clean `WM_ENDSESSION` sentinel removal verified across real OS shutdown & cold reboot (`0` false dirty-exit crash entries).
  - All 31 declarative `.soraw` widget packages validated (`SoraAuraCli widget list` / `validate`).
