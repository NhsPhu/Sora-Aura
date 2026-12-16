# Sora Aura — Benchmarks & Build Verification (`v1.0.0`)

Reproducible baseline measured on Windows 11 x64 using `scripts/benchmark-headless.ps1` and `scripts/verify-binary.ps1` against the hardened `v1.0.0` release deployed to `D:\Save\SoraAura`.

## 1. Reproducible Command

```powershell
.\scripts\benchmark-headless.ps1 -BinDir "D:\Save\SoraAura\bin"
```

## 2. Headless Daemon & CLI Metrics (`2026-12-16T03:56:43Z`)

| Metric | Measured Value | Target / Notes |
| --- | --- | --- |
| Daemon Idle Working Set (2s post-start) | **0.32 MB** | **PASS (`≤ 20 MB`)** — `K32EmptyWorkingSet` trims cold startup pages |
| Daemon Private Memory (`PrivateMemorySize64`) | **2.88 MB** | Actual private heap/stack footprint |
| UI (`SoraAura.exe`) when closed to tray | **0.00 MB** | Separate process exits cleanly (`exit(0)`) |
| CLI `status` round-trip (10 runs, cold spawn + Named Pipe) | **39.32 ms** avg (min `31.79 ms`, max `54.63 ms`) | Includes process creation + SDDL Named Pipe IPC |
| Win11 XAML TAP default state | **`inactive` (OFF)** | Opt-in Experimental, kill-switch & Safe Start armed |
| Graceful `quit` + stray processes | **Clean exit (`0` stray processes)** | Restores stock wallpaper & taskbar |

> Note on Working Set vs Private Bytes: After initial startup settles, `SoraAuraDaemon.exe` calls `K32EmptyWorkingSet` (and re-trims at most once every 30s when paused/idle) so cold startup pages return to the OS standby list, bringing idle Working Set down to **0.32 MB** while committed Private Memory remains **2.88 MB**.

## 3. Hardened Release Binary Sizes & PE Verification

Built with Rust `1.100.1`, `lto = "fat"`, `codegen-units = 1`, `strip = true`, `panic = "abort"` (EXEs) / `panic = "unwind"` (`sora_taskbar_tap.dll`), `+crt-static`, `-C control-flow-guard`, `/DYNAMICBASE`, `/HIGHENTROPYVA`, `/NXCOMPAT`, `/DEBUG:NONE`, and `--remap-path-prefix`.

| Artifact | Size | Static CRT (0 `VCRUNTIME140`) | `CFG` / `ASLR` / `NX` | 0 `C:\Users\` & 0 `.pdb` | `VERSIONINFO` |
| --- | --- | --- | --- | --- | --- |
| `bin\SoraAura.exe` | **14.94 MB** | PASS | PASS | PASS | `Sora Aura` `1.0.0.0` |
| `bin\SoraAuraDaemon.exe` | **10.94 MB** | PASS | PASS | PASS | `Sora Aura` `1.0.0.0` |
| `bin\SoraAuraCli.exe` | **3.23 MB** | PASS | PASS | PASS | `Sora Aura` `1.0.0.0` |
| `ext\sora_taskbar_tap.dll` | **0.38 MB** | PASS | PASS | PASS | `Sora Aura` `1.0.0.0` |
| `SoraAura-v1.0.0-win64-portable.zip` | **14.15 MB** | — | — | — | SHA-256 verified |

## 4. Test & Lint Summary

- `cargo test --workspace --locked`: **203 passed, 0 failed, 3 ignored** (GPU/interactive desktop smoke tests).
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: **0 warnings**.
- Built-in declarative `.soraw` widget packages deployed to `assets\widgets\`: **31 packages** validated.
