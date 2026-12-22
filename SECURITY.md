# Security Policy

## Supported Versions

| Version | Supported |
| --- | --- |
| `1.1.x` | Yes |
| `1.0.x` | Security fixes via upgrade to `1.1.x` |

## Built-In Security Architecture

- **Current-User Named Pipe ACL (`SDDL`)**: IPC between `SoraAura.exe` / `SoraAuraCli.exe` and `SoraAuraDaemon.exe` uses `FILE_FLAG_FIRST_PIPE_INSTANCE`, `PIPE_REJECT_REMOTE_CLIENTS`, strict current-user SID DACLs (denying `Everyone` and `Network`), `1 MiB` frame bounds, read/write timeouts, and fuzz-tested framing (`protocol_version = 1`).
- **Declarative `.soraw` Widget Sandbox**: Widget packages are pure declarative data (`TOML`/`JSON`/`PNG`) evaluated by a bounded expression AST (depth/node/string caps, strict function allowlist, zero arbitrary code execution). Archives are checked against zip-slip, zip-bomb forged headers, CRC32 tampering, BLAKE3 checksums, and explicit `permissions` manifests (`network`, `audio`, `media`, `system-stats`, `location`).
- **Win11 XAML Taskbar TAP Safety (`sora_taskbar_tap.dll`)**: Marked **Experimental** and **OFF by default**. Protected by `std::panic::catch_unwind`, exact version + per-build kernel event handshake, tested Windows build range validation, and an automatic Explorer crash kill-switch (`≥ 2` restarts within 10 minutes reverts to stock Win32 taskbar).
- **PE Binary Hardening**: All release `.exe` and `.dll` artifacts are compiled with `+crt-static` (zero `VCRUNTIME140.dll`), Control Flow Guard (`GUARD_CF`), High-Entropy 64-bit ASLR (`HIGHENTROPYVA` + `DYNAMICBASE`), `NXCOMPAT`, stripped symbols/PDB paths, and GitHub Actions Build Provenance Attestations + CycloneDX SBOM.
- **Zero Telemetry & Safe Updates**: Crash logs are written strictly to `%LOCALAPPDATA%\SoraAura\logs\`. Update checks query the public GitHub Releases API read-only and open the release page in the browser rather than executing unverified downloads.

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for sensitive security vulnerabilities (such as Named Pipe ACL bypasses, `.soraw` archive/parser escapes, or DLL injection/hijacking vectors).

Instead, please report vulnerabilities privately via **[GitHub Private Vulnerability Reporting](https://github.com/NhsPhu/Sora-Aura/security/advisories/new)** on the repository's **Security** tab, including:

1. Affected version and Windows build (`winver`).
2. Minimal reproduction steps or proof-of-concept `.soraw` / IPC payload.
3. Impact assessment.

We aim to acknowledge reports within **72 hours** and ship a verified fix as quickly as possible.
