# Release & Publishing Checklist (`Sora Aura`)

## 1. Release Channels

- **Stable (`vX.Y.Z`)**: production releases on GitHub Releases, `winget`, and `Scoop`.
- **Preview (`vX.Y.Z-rc.N` / `vX.Y.Z-beta.N`)**: marked `prerelease: true` automatically by `.github/workflows/release.yml`.
- **Experimental notice**: Win11 XAML TAP (`ext\sora_taskbar_tap.dll`) is always marked **Experimental** and ships **OFF by default**.

## 2. Signing & Provenance Secrets (GitHub Actions)

CI/Release builds work out of the box without secrets (unsigned + SHA256SUMS + CycloneDX SBOM + GitHub Build Provenance Attestation). To enable Authenticode and minisign signing, configure these repository secrets in `NhsPhu/Sora-Aura`:

| Secret | Purpose |
| --- | --- |
| `AUTHENTICODE_PFX_BASE64` | Base64-encoded code-signing certificate (`.pfx`) or replace step with SignPath Foundation / Azure Trusted Signing action |
| `AUTHENTICODE_PFX_PASSWORD` | Password for the `.pfx` certificate |
| `AUTHENTICODE_TSA_URL` | RFC 3161 timestamp server (default: `http://timestamp.digicert.com`) |
| `MINISIGN_SECRET_KEY` | Optional path/key for signing `SHA256SUMS.txt` (`SHA256SUMS.txt.minisig`) |

> For open-source projects, [SignPath Foundation](https://signpath.org/) or **Azure Trusted Signing** is recommended over self-managed PFX files.

## 3. Pre-Release Verification Checklist

1. **Automated CI green** (`.github/workflows/ci.yml`):
   - [ ] `cargo test --workspace --locked` passes
   - [ ] `cargo clippy --workspace --all-targets --locked -- -D warnings` passes
   - [ ] `cargo deny check` & `cargo audit` pass
   - [ ] `scripts/verify-binary.ps1` passes on all `.exe` and `.dll` files:
     - 0 `VCRUNTIME140` / `MSVCP140` imports
     - 0 `C:\Users\`, `.pdb`, or `/rustc/` strings
     - `DYNAMICBASE`, `HIGHENTROPYVA`, `NXCOMPAT`, `GUARD_CF` enabled
     - `VERSIONINFO` `ProductName = "Sora Aura"`
2. **Manual / Clean-Machine Matrix**:
   - [ ] Windows 10 2004+ and Windows 11 22H2 / 23H2 / 24H2 / 26H2
   - [ ] Clean Windows VM without VC++ Redistributable installed
   - [ ] Multi-monitor (1–3 displays, mixed DPI 100%–200%), monitor hot-plug/unplug
   - [ ] Lock/unlock (`Win+L`), RDP connect/disconnect, `explorer.exe` restart
   - [ ] Fullscreen game occlusion + Battery Saver pause
   - [ ] Fresh install, in-place upgrade over previous version, and clean uninstall (verify stock wallpaper & taskbar restored)
3. **Malware & SmartScreen Checks**:
   - [ ] Scan portable `.zip` and setup `.exe` with Windows Defender & VirusTotal
   - [ ] Submit false-positive reports to Microsoft Security Intelligence if unsigned binaries trigger SmartScreen
4. **Publish**:
   - [ ] Update `CHANGELOG.md` (Keep a Changelog format)
   - [ ] Tag `vX.Y.Z` and push to trigger `.github/workflows/release.yml`
   - [ ] Update `packaging/winget/NhsPhu.SoraAura.yaml` and `packaging/scoop/sora-aura.json` with the published `SHA256SUMS.txt` hashes
