# Sora Aura

**Sora Aura** là engine hình nền động, thanh tác vụ trong suốt và tiện ích desktop (Direct2D) cho **Windows 10/11**, viết chủ yếu bằng **Rust** kết hợp trực tiếp các API gốc của Windows (Win32, Direct3D 11, Direct2D/DirectWrite, DX12 `wgpu`, Media Foundation, WASAPI, SMTC) — **không dùng Electron hay WebView**.

> Repo chính thức: [https://github.com/NhsPhu/Sora-Aura](https://github.com/NhsPhu/Sora-Aura)

## Điểm nổi bật

- **Tiết kiệm tài nguyên**:
  - Kiến trúc tách tiến trình: `SoraAuraDaemon.exe` chạy nền siêu nhẹ (đo thực tế **0.32 MB** Working Set khi nhàn rỗi, mục tiêu ≤ 20 MB); `SoraAura.exe` (UI Studio) đóng hoàn toàn xuống **0 MB RAM** khi tắt về khay hệ thống.
  - Tự tạm dừng hình nền khi chơi game toàn màn hình, mở cửa sổ phóng to, chạy pin yếu (Battery Saver), hoặc phiên Remote Desktop (RDP).
  - Tiện ích tĩnh trên màn hình nền = **0 FPS** khi không có thay đổi; hỗ trợ **Safe Start** (`--safe` hoặc giữ phím `Shift` khi khởi động) để phục hồi an toàn.
- **Mặc định offline & tôn trọng quyền riêng tư**:
  - Không có telemetry, không gửi crash log ra ngoài (crash log chỉ lưu cục bộ tại `%LOCALAPPDATA%\SoraAura\logs\`).
  - Kiểm tra cập nhật qua GitHub Releases API công khai (có công tắc bật/tắt tự động kiểm tra một lần khi mở ứng dụng trong Cài đặt, mặc định BẬT; không gửi dữ liệu cá nhân, chỉ mở trang phát hành — không tự tải/chạy file thực thi chưa xác minh). Thời tiết Open-Meteo mặc định tắt (opt-in).
- **Thanh tác vụ trong suốt an toàn**:
  - Mặc định dùng **Win32 SWCA** (`SetWindowCompositionAttribute`) không can thiệp tiến trình `explorer.exe`, tự động khôi phục thanh tác vụ gốc khi thoát.
  - Chế độ **Win11 XAML TAP** (`ext\sora_taskbar_tap.dll`) là tính năng **thử nghiệm (Experimental)**, mặc định **TẮT**, dùng bộ nhớ chia sẻ nhân hệ điều hành (`Local\SoraAura.TaskbarClear.v1`) kết hợp hook `WH_CALLWNDPROC` hỗ trợ đa màn hình, tự khôi phục thanh tác vụ gốc và công tắc an toàn (tự tắt nếu Explorer khởi động lại ≥ 2 lần trong 10 phút).
- **Hệ thống tiện ích khai báo `.soraw`**:
  - 31 gói tiện ích Direct2D tích hợp sẵn trong `assets\widgets\`, hỗ trợ hot-reload trực tiếp, kiểm tra quyền & mã băm BLAKE3 khi kéo-thả cài đặt, cùng CLI `SoraAuraCli widget validate|pack|install|uninstall|list`.
- **Song ngữ Việt / Anh**: đồng bộ tức thì cả giao diện chính và menu khay hệ thống (System Tray Dark Mode Win11).
- **Tương thích ngược**: tự động migrate `settings.json` và `library.db` (tạo bản sao lưu `.bak` trước khi nâng cấp schema) từ `%LOCALAPPDATA%\RustWallpaperEngine\` sang `%LOCALAPPDATA%\SoraAura\`.

## Cấu trúc thư mục phát hành

```text
SoraAura\
  bin\
    SoraAura.exe          # Giao diện cấu hình (đóng = 0 MB RAM)
    SoraAuraDaemon.exe    # Tiến trình nền render hình nền & widgets
    SoraAuraCli.exe       # Công cụ dòng lệnh điều khiển qua Named Pipe
  ext\
    sora_taskbar_tap.dll  # Tiện ích mở rộng TAP thử nghiệm cho Win11 (mặc định TẮT)
  assets\
    shaders\              # Bộ WGSL shader tích hợp
    themes\               # Design tokens (tokens.json)
    widgets\              # 31 gói tiện ích khai báo (.soraw) tích hợp sẵn
  licenses\
    LICENSE-MIT
    LICENSE-APACHE
    THIRD-PARTY-NOTICES.txt
  README.md
  CHANGELOG.md
```

## Cài đặt

- **Trình cài đặt Windows (khuyên dùng, không cần quyền Admin / UAC)**: tải `SoraAura-v<ver>-win64-setup.exe` từ [GitHub Releases](https://github.com/NhsPhu/Sora-Aura/releases).
- **Bản portable**: giải nén `SoraAura-v<ver>-win64-portable.zip` và chạy `bin\SoraAura.exe`.
- **Kiểm tra toàn vẹn**: đối chiếu mã SHA-256 trong `SHA256SUMS.txt` kèm theo mỗi bản phát hành.
- **Không cần cài VC++ Redistributable**: tất cả binary đều liên kết tĩnh CRT (`+crt-static`) và bật ASLR, High-Entropy VA, NX, Control Flow Guard.

## Tự biên dịch từ mã nguồn

Yêu cầu: Windows 10/11 x64, Visual Studio Build Tools (MSVC), Rust theo `rust-toolchain.toml` (`1.100.1`).

```powershell
# Chạy kiểm thử & lint
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings

# Đóng gói bản release hoàn chỉnh + kiểm tra PE hygiene
.\scripts\package-release.ps1 -Version "1.0.0" -TargetDir "D:\rwe-build-tmp"
```

## Tài liệu

- [Quy trình phát hành & ký số (`docs/RELEASING.md`)](docs/RELEASING.md)
- [Số liệu đo hiệu năng (`docs/benchmarks.md`)](docs/benchmarks.md)
- [Lịch sử thay đổi (`CHANGELOG.md`)](CHANGELOG.md)

## Giấy phép

Phát hành theo giấy phép kép **MIT OR Apache-2.0**. Xem `licenses/THIRD-PARTY-NOTICES.txt` cho danh sách thư viện nguồn mở đi kèm.
