<div align="center">

# Sora Aura

**Engine Hình Nền Động, Thanh Tác Vụ Trong Suốt & Tiện Ích Desktop (`.soraw` Direct2D) Siêu Nhẹ cho Windows 10 / 11**

Viết bằng **Rust** kết hợp trực tiếp các API gốc của Windows (`Win32`, `Direct3D 11`, `Direct2D / DirectWrite`, `DirectX 12 wgpu`, `Media Foundation DXVA`, `WASAPI`, `SMTC`) — **0% Electron · 0% WebView · 0% Telemetry**.

[![CI (Windows x64)](https://github.com/NhsPhu/Sora-Aura/actions/workflows/ci.yml/badge.svg)](https://github.com/NhsPhu/Sora-Aura/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/NhsPhu/Sora-Aura?label=Release&color=5E8BFF)](https://github.com/NhsPhu/Sora-Aura/releases/latest)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011%20(x64)-1F6FEB)](https://github.com/NhsPhu/Sora-Aura/releases)
[![Rust](https://img.shields.io/badge/Rust-1.100.1%20(Edition%202024)-DEA584)](rust-toolchain.toml)
[![License](https://img.shields.io/badge/License-MIT%20OR%20Apache--2.0-2EA043)](LICENSE-MIT)

[**Tải Bản Phát Hành Mới Nhất (`v1.1.0`)**](https://github.com/NhsPhu/Sora-Aura/releases/latest) · [**Số Liệu Hiệu Năng**](docs/benchmarks.md) · [**Hướng Dẫn Tạo Widget `.soraw`**](docs/widget-authoring.md) · [**Lịch Sử Thay Đổi**](CHANGELOG.md)

![Sora Aura Studio — Thư viện hình nền & Thanh trạng thái thời gian thực](docs/screenshots/01-library.png)

</div>

---

## Mục lục

1. [Tổng quan & Triết lý Thiết kế](#1-tổng-quan--triết-lý-thiết-kế)
2. [Trình diễn Giao diện (`v1.1.0` Calm Graphite & Soft Sapphire)](#2-trình-diễn-giao-diện-v110-calm-graphite--soft-sapphire)
3. [Kiến trúc Hệ thống & Công nghệ Cốt lõi](#3-kiến-trúc-hệ-thống--công-nghệ-cốt-lõi)
4. [Số liệu Đo Hiệu năng Thực tế](#4-số-liệu-đo-hiệu-năng-thực-tế)
5. [Hướng dẫn Cài đặt](#5-hướng-dẫn-cài-đặt)
6. [Hướng dẫn Sử dụng Toàn diện](#6-hướng-dẫn-sử-dụng-toàn-diện)
7. [Tự động hoá bằng Dòng lệnh (`SoraAuraCli.exe`)](#7-tự-động-hoá-bằng-dòng-lệnh-soraauracliexe)
8. [Tự biên dịch từ Mã nguồn & Cấu trúc Workspace](#8-tự-biên-dịch-từ-mã-nguồn--cấu-trúc-workspace)
9. [Bảo mật, Quyền riêng tư & Giấy phép](#9-bảo-mật-quyền-riêng-tư--giấy-phép)

---

## 1. Tổng quan & Triết lý Thiết kế

**Sora Aura** được xây dựng từ đầu (clean-room) dành cho người dùng Windows 10 và Windows 11 (21H2–26H2) muốn có không gian desktop sống động, thanh tác vụ trong suốt sắc nét và hệ thống widget giàu thẩm mỹ nhưng **không đánh đổi pin, FPS khi chơi game hay bộ nhớ RAM**:

- **Kiến trúc tách tiến trình — UI đóng = `0.00 MB` RAM:** Tiến trình nền `SoraAuraDaemon.exe` chỉ chiếm **0.33 – 2.20 MB** Working Set khi nhàn rỗi và tự động giảm xuống **`0 FPS` (`0.000%` CPU)** ngay khi bạn mở trình duyệt hoặc chơi game phóng to/toàn màn hình. Giao diện `SoraAura.exe` là tiến trình độc lập, thoát hoàn toàn khỏi bộ nhớ khi đóng về khay hệ thống.
- **Đồ hoạ phần cứng thuần Windows:** Giải mã video `MP4/WebM/MKV/MOV` bằng phần cứng `Media Foundation DXVA + Direct3D 11` (chuyển cảnh crossfade 2 kênh không chớp đen), chạy shader `WGSL` trên `DirectX 12 (wgpu)` phản ứng theo **16 dải tần âm thanh WASAPI**, và vẽ tiện ích desktop bằng `Direct2D / DirectWrite` theo cơ chế dirty-rect (`0 FPS` khi nội dung không đổi).
- **Thanh tác vụ trong suốt bền vững cho Win10 & Win11 (kể cả 24H2–26H2):** Mặc định dùng `Win32 SWCA` an toàn ngoài tiến trình; tuỳ chọn bật **Win11 XAML TAP (`Crystal Clear`)** hỗ trợ đa màn hình, lọc chính xác cây XAML (không làm trong suốt nhầm popup thumbnail preview), hỗ trợ nâng cấp nóng DLL không cần khởi động lại `explorer.exe`, kèm công tắc tự ngắt an toàn (kill-switch).
- **31 Gói Tiện ích Khai báo `.soraw` & Song ngữ Việt / Anh:** Đồng hồ, Lịch, Nhạc SMTC, Hệ thống, Sóng âm thanh, Thời tiết (opt-in), Mạng & Pin, Đồng hồ tập trung Pomodoro — kéo-thả cài đặt có kiểm tra quyền & mã băm BLAKE3, đồng bộ tức thì tiếng Việt và tiếng Anh trên cả Studio UI lẫn menu khay hệ thống.
- **Độc lập hoàn toàn (`+crt-static`):** Không cần cài đặt Visual C++ Redistributable (`0` phụ thuộc `VCRUNTIME140.dll`), không cần quyền Admin (UAC), mặc định **100% offline**.

---

## 2. Trình diễn Giao diện (`v1.1.0` Calm Graphite & Soft Sapphire)

Giao diện **Sora Aura Studio** sử dụng hệ màu **Calm Graphite & Soft Sapphire** (`#0B0C0E` / `#111317` / `#5E8BFF`) tối ưu độ tương phản chuẩn WCAG AA, hỗ trợ điều hướng bàn phím (`Ctrl+1..7`, `Ctrl+F`, `Esc`) và chuẩn trợ năng Windows UI Automation (`AccessKit`).

| **Đa Màn Hình & Display Profiles (`Ctrl+2`)** | **Hiệu Năng & Quy Tắc Tự Tạm Dừng (`Ctrl+3`)** |
| :---: | :---: |
| ![Quản lý đa màn hình](docs/screenshots/02-monitors.png) | ![Hiệu năng và tự động tạm dừng](docs/screenshots/03-performance.png) |
| Bố cục *Từng màn hình / Trải rộng / Nhân bản*, nhận diện DPI & tần số quét từng màn hình, lưu/chuyển nhanh hồ sơ hiển thị. | 3 preset nhanh (*Chơi game / Cân bằng / Siêu tiết kiệm RAM*) cùng bảng quy tắc riêng cho từng tiến trình `.exe`. |

| **Thanh Tác Vụ Trong Suốt & GlassPill (`Ctrl+4`)** | **Widget Studio & Gói `.soraw` (`Ctrl+5`)** |
| :---: | :---: |
| ![Thanh tác vụ trong suốt Win11 XAML](docs/screenshots/04-taskbar.png) | ![Tiện ích màn hình nền Direct2D](docs/screenshots/05-widgets.png) |
| Xem trước trực tiếp *Trong suốt / Kính mờ / Làm mờ / Màu đặc*, Win11 XAML Crystal Clear và viên thuốc chỉ số `GlassPill`. | 31 mẫu tiện ích `.soraw`, 7 bộ mẫu thiết kế (Desk Presets), phối tự do Card Style + Bảng màu + Hiệu ứng bề mặt, kéo-thả cài gói mới. |

| **Danh Sách Phát & Crossfade (`Ctrl+6`)** | **Cài Đặt, Phím Tắt & Cập Nhật (`Ctrl+7`)** |
| :---: | :---: |
| ![Danh sách phát hình nền](docs/screenshots/06-playlists.png) | ![Cài đặt hệ thống](docs/screenshots/07-settings.png) |
| Tự động xoay vòng hình nền theo chu kỳ, phát tuần tự hoặc ngẫu nhiên với hiệu ứng chuyển cảnh mượt. | Khởi động cùng Windows, ngôn ngữ Việt/Anh, phím tắt toàn cục, dọn bộ nhớ đệm thumbnail và kiểm tra bản mới qua GitHub Releases. |

---

## 3. Kiến trúc Hệ thống & Công nghệ Cốt lõi

### 3.1. Sơ đồ Kiến trúc Đa Tiến trình

```mermaid
flowchart LR
    subgraph UserSpace["Không gian người dùng (Đóng = 0 MB RAM)"]
        UI["SoraAura.exe<br/>Studio UI (eframe 0.38 + wgpu DX12)"]
        CLI["SoraAuraCli.exe<br/>Automation CLI (< 28 ms)"]
    end

    subgraph Background["Tiến trình nền siêu nhẹ (Idle 0.33 - 2.20 MB WS)"]
        Daemon["SoraAuraDaemon.exe<br/>Win32 Event-Driven Engine"]
        D3D11["D3D11 + Media Foundation<br/>Dual-Deck Video / Image / GIF-WebP"]
        WGSL["wgpu 30 (DirectX 12)<br/>WGSL Shaders + 16-Band WASAPI FFT"]
        D2D["Direct2D + DirectWrite<br/>31 Gói Widget .soraw & GlassPill"]
        Guard["OcclusionEngine + PowerWatcher<br/>+ WallpaperGuard Crash Recovery"]
    end

    subgraph ExplorerShell["Windows Desktop & Shell"]
        Progman["Progman / WorkerW<br/>Win10 & Win11 21H2-26H2"]
        SWCA["Shell_TrayWnd (SWCA)<br/>Out-of-process Taskbar Styling"]
        TAP["sora_taskbar_tap.dll (Opt-in)<br/>Win11 XAML IObjectWithSite TAP"]
    end

    UI <-->|"SDDL Named Pipe (Current-User SID)"| Daemon
    CLI <-->|"SDDL Named Pipe (JSON Frame <= 1 MiB)"| Daemon
    Daemon --> D3D11 & WGSL --> Progman
    Daemon --> D2D
    Daemon --> Guard
    Daemon -->|"Mặc định (0 injection)"| SWCA
    Daemon <-->|"Kernel Shared Memory + Hot-Retire Event"| TAP
```

### 3.2. Bảng Công nghệ Thành phần

| Tầng Kỹ thuật | Crate trong Workspace | Công nghệ sử dụng | Lợi thế Thiết kế |
| --- | --- | --- | --- |
| **Gắn lớp Desktop & Tự phục hồi** | `rwe-win-desktop` | Win32 `Progman` Raised-Desktop Child (Win11 24H2–26H2) & `WorkerW` (Win10/11 ≤ 23H2), `Per-Monitor DPI v2` | Tự động gắn lại khi `explorer.exe` khởi động lại (`TaskbarCreated`), rút/cắm màn hình (`WM_DISPLAYCHANGE`); `WallpaperGuard` + `WM_ENDSESSION` khôi phục hình nền gốc kể cả khi tắt máy hoặc sự cố. |
| **Giải mã Video & Ảnh động** | `rwe-renderer` | `IMFMediaEngine` (DXVA Hardware Decode) + `Direct3D 11` Flip-Model SDR (`B8G8R8A8_UNORM`), bộ giải mã luồng `gif` / `image-webp` | Phát video 1080p/4K bằng phần cứng với crossfade 2 kênh mượt mà; ảnh tĩnh chỉ tải lên GPU 1 lần duy nhất (**0 FPS** khi đứng yên). |
| **Shader GPU & Phản ứng Âm thanh** | `rwe-renderer`, `wallpaper-daemon` | `wgpu 30.0` (`DirectX 12`, trình biên dịch `FXC` sẵn có trong Windows, tiền kiểm tra `naga`) + `WASAPI` Loopback + `rustfft` | Gắn trực tiếp vào `IDXGIFactory1::EnumAdapters1(0)` (GPU đang xuất hình desktop chính): giữ dGPU ngủ sâu trên laptop Hybrid/Optimus và không đánh thức nhầm iGPU phụ trên laptop MUX/PC để bàn. |
| **Phát hiện Che khuất & Nguồn điện** | `rwe-win-desktop` | `SetWinEventHook` + `DWMWA_EXTENDED_FRAME_BOUNDS` + `IAppVisibility` (STA cache) + `SHQueryUserNotificationState` + `PowerWatcher` | Không quét vòng lặp (zero busy-polling): tự động dừng render xuống **0.000% CPU** khi cửa sổ khác che kín, chơi game D3D fullscreen, bật Battery Saver, khoá máy hoặc kết nối RDP. |
| **Thanh tác vụ & Win11 XAML TAP** | `rwe-win-desktop`, `rwe-taskbar-tap` | `SetWindowCompositionAttribute` + COM `InitializeXamlDiagnosticsEx` (`IObjectWithSite`, `IVisualTreeService3`) + Shared Memory `Local\SoraAura.TaskbarClear.v1` | Lọc chính xác tổ tiên `Taskbar.TaskbarFrame` (loại trừ `HoverFlyoutBackgroundControl` trên Win11 26H2), hỗ trợ `Retire.v1` nâng cấp nóng DLL trong ~1 giây không cần restart Explorer, tự ngắt nếu Explorer crash ≥ 2 lần/10 phút. |
| **Engine Tiện ích `.soraw`** | `rwe-core`, `wallpaper-daemon` | `Direct2D / DirectWrite` Layered Windows + AST Expression Sandbox + `SMTC` (`GlobalSystemMediaTransportControls`) + `notify` | Gói `.soraw` thuần khai báo (`TOML`/`JSON`/`PNG`), chống zip-slip/zip-bomb/CRC32/BLAKE3, khai báo quyền minh bạch, hot-reload trực tiếp và chỉ vẽ lại đúng vùng bẩn (dirty-rect). |
| **Giao diện Studio & Lưu trữ** | `wallpaper-ui`, `rwe-core` | `eframe 0.38` + `egui 0.38` + `AccessKit` + `rusqlite` (SQLite nhúng) + bộ nhớ đệm thumbnail LRU trên đĩa/GPU | Lưới thư viện ảo hoá `O(visible)` cuộn mượt hàng nghìn mục, `telemetry_visibly_changed` giữ **0 FPS** khi mở đứng yên, tự migrate dữ liệu kèm bản sao lưu `.bak`. |
| **An ninh Binary & Đóng gói** | Toàn bộ workspace | `+crt-static`, Control Flow Guard (`GUARD_CF`), High-Entropy ASLR, `NXCOMPAT`, `--remap-path-prefix`, Inno Setup 6, CycloneDX SBOM | Không chứa đường dẫn cá nhân hay `.pdb`, chạy ngay trên máy Windows sạch không có VC++ Runtime, kèm chứng thực nguồn gốc GitHub Build Provenance. |

---

## 4. Số liệu Đo Hiệu năng Thực tế

Đo kiểm thực tế trên **Windows 11 26H2 (`Build 26300.10251`, 16 luồng xử lý, `1920x1080 @ 144 Hz`, `125% DPI`)** với bản build phát hành `v1.1.0` (chi tiết cách tái lập trong [`docs/benchmarks.md`](docs/benchmarks.md)):

| Kịch bản vận hành | Working Set (`RAM`) | Private Memory | GPU VRAM | CPU ổn định | Ghi chú |
| --- | --- | --- | --- | --- | --- |
| **`SoraAuraDaemon.exe` — Chạy nền nhàn rỗi (0 hình nền)** | **0.33 – 2.20 MB** | **2.90 – 3.97 MB** | **0.00 MB** | **0.000%** | Vượt xa mục tiêu `≤ 20 MB` (`K32EmptyWorkingSet`) |
| **`SoraAuraDaemon.exe` — Video 1080p D3D11 + Taskbar Clear (khi đang mở app phóng to)** | **7.85 MB** | **137.62 MB** | **9.40 – 18.29 MB** | **0.000 – 0.039%** | Tự động tạm dừng xuống **0 FPS** khi bị che |
| **`SoraAuraDaemon.exe` — WGSL Shader (`obsidian_waves`, DX12)** | **91.58 MB** | **163.40 MB** | **66.65 MB** | **0.000%** (khi bị che) | Hạ về `40.36 MB` WS ngay khi `clear` |
| **`SoraAuraDaemon.exe` + 3 Desktop Widgets (`.soraw` Direct2D)** | **37.02 MB** | **144.17 MB** | **18.29 MB** | **0.049%** | Dirty-rect `0 FPS` giữa các nhịp cập nhật |
| **`SoraAura.exe` (Studio UI) — Khi đóng về khay hệ thống** | **0.00 MB** | **0.00 MB** | **0.00 MB** | **0.000%** | Thoát hoàn toàn tiến trình UI (`exit(0)`) |
| **`SoraAura.exe` (Studio UI) — Đang mở & đứng yên** | **156.3 – 158.0 MB** | **186.1 – 190.8 MB** | — | **0.000%** | `0 FPS` idle gating trên GPU hiển thị chính |
| **`SoraAuraCli.exe` — Độ trễ lệnh IPC (`status`, `pause`, `apply`)** | — | — | — | — | **20.0 – 27.8 ms** (gồm cả khởi tạo tiến trình) |

---

## 5. Hướng dẫn Cài đặt

### Cách 1: Trình cài đặt Windows (Khuyên dùng — Không cần quyền Admin / UAC)
1. Mở trang [**GitHub Releases**](https://github.com/NhsPhu/Sora-Aura/releases/latest).
2. Tải tệp **`SoraAura-v1.1.0-win64-setup.exe`**.
3. Chạy trình cài đặt (cài gọn trong tài khoản người dùng hiện tại, tự đóng tiến trình cũ khi nâng cấp và tự khôi phục hình nền/thanh tác vụ gốc nếu gỡ cài đặt).

### Cách 2: Bản Portable (`.zip` — Giải nén chạy ngay)
1. Tải **`SoraAura-v1.1.0-win64-portable.zip`** từ [GitHub Releases](https://github.com/NhsPhu/Sora-Aura/releases/latest).
2. Giải nén vào thư mục tuỳ ý (ví dụ `D:\Apps\SoraAura\`) và chạy **`bin\SoraAura.exe`**.

### Cách 3: Kiểm tra mã băm SHA-256 (Tuỳ chọn xác minh toàn vẹn)
```powershell
Get-FileHash .\SoraAura-v1.1.0-win64-portable.zip -Algorithm SHA256
# Đối chiếu với mã băm trong tệp SHA256SUMS.txt đính kèm trên trang Release
```

---

## 6. Hướng dẫn Sử dụng Toàn diện

### 6.1. Thư viện Hình nền & Nhập Phương tiện (`Ctrl+1`)
- **Hỗ trợ định dạng:** Video (`MP4`, `WebM`, `MKV`, `MOV`), Shader (`WGSL` hoặc thư mục chứa `project.json`), Ảnh động (`GIF`, `WebP`), Ảnh tĩnh (`PNG`, `JPG`, `JPEG`, `BMP`).
- **Cách thêm hình nền:** Nhấn nút **`+ Nhập` (`Import`)** ở góc phải thanh công cụ hoặc **kéo-thả trực tiếp tệp/thư mục** từ File Explorer vào cửa sổ Sora Aura. Chọn *Tham chiếu tại chỗ* (tiết kiệm ổ cứng) hoặc *Sao chép vào thư viện*.
- **Áp dụng & Tuỳ chỉnh:** Nhấn đơn vào thẻ để mở bảng **Inspector** bên phải (chỉnh tốc độ phát `0.25x–2.0x`, âm lượng, độ nhạy âm thanh, bảng màu shader); **nhấn đúp** vào thẻ để áp dụng ngay lên màn hình đang chọn.
- **Tìm kiếm nhanh:** Nhấn `Ctrl+F` để tìm theo tên, lọc theo loại phương tiện, thẻ tag hoặc mục Yêu thích (`★`).

### 6.2. Thiết lập Đa Màn hình & Hồ sơ Hiển thị (`Ctrl+2`)
- Chọn chế độ bố cục trên thanh không gian đa màn hình:
  - **Từng màn hình (`Per-Display`):** Mỗi màn hình chạy một hình nền độc lập.
  - **Trải rộng (`Span`):** Một hình nền hoặc shader kéo dài liền mạch qua tất cả màn hình.
  - **Nhân bản (`Clone`):** Đồng bộ cùng một hình nền trên mọi màn hình.
- Đặt tên và nhấn **Lưu hồ sơ (`Save Profile`)** để chuyển đổi tức thì giữa bố cục làm việc nhiều màn hình và bố cục laptop đơn lẻ.

### 6.3. Tối ưu Hiệu năng khi Chơi game & Dùng Pin (`Ctrl+3`)
- Chọn nhanh một trong 3 cấu hình: **Chơi game (Không ảnh hưởng)**, **Cân bằng**, hoặc **Siêu tiết kiệm RAM**.
- Tuỳ chỉnh hành vi riêng khi có **ứng dụng toàn màn hình**, **cửa sổ phóng to**, **đang dùng pin / Battery Saver**, hoặc **Remote Desktop**: *Tiếp tục phát*, *Tạm dừng (0% CPU/GPU)*, hoặc *Dừng & giải phóng bộ nhớ*.
- **Quy tắc theo từng ứng dụng (`.exe`):** Nhấn **Chọn ứng dụng đang chạy (`Pick Running App`)** để gán quy tắc riêng cho game hoặc phần mềm đồ hoạ cụ thể.

### 6.4. Thanh Tác vụ Trong suốt & Thanh Chỉ số `GlassPill` (`Ctrl+4`)
- Bật **Làm trong suốt thanh tác vụ** và chọn kiểu: **Trong suốt (`Clear`)**, **Kính mờ (`Acrylic`)**, **Làm mờ (`Blur`)**, hoặc **Màu đặc (`Opaque`)**.
- **Chế độ mặc định (`Win32 SWCA`):** Hoạt động hoàn toàn ngoài tiến trình, tương thích ngay trên Windows 10 và Windows 11.
- **Chế độ `Win11 XAML TAP trong suốt sâu [Thử nghiệm]`:** Mặc định **TẮT**. Khi bật trên Windows 11 (22H2–26H2), hệ thống xoá hoàn toàn lớp nền Acrylic XAML của Windows 11 để đạt độ trong suốt pha lê (`Crystal Clear`) trên mọi màn hình mà không ảnh hưởng đến popup xem trước cửa sổ. Nếu muốn về giao diện gốc của Windows bất kỳ lúc nào, nhấn **Khôi phục thanh mặc định**.
- **Tiện ích thanh tác vụ (`GlassPill`):** Hiển thị gọn chỉ số CPU, RAM, tốc độ mạng ngay trên thanh tác vụ mà không che biểu tượng hệ thống.

### 6.5. Tiện ích Màn hình nền `.soraw` (`Ctrl+5`)
- **Bật nhanh theo bộ mẫu thiết kế (`Desk Presets`):** Chọn *Aura Classic*, *Liquid Glass*, *Cyber Studio*, *Zen Minimal*, *Anime Editorial*, *Crimson Wuxia*, hoặc *Neon Blade* để bày trí sẵn bộ tiện ích hài hoà (hoặc *Tắt tất cả* bằng một cú nhấp).
- **7 Nhóm Tiện ích (31 gói `.soraw` tích hợp sẵn):** *Đồng hồ & Lịch*, * Đang phát nhạc (SMTC)*, *Theo dõi hệ thống*, *Sóng âm thanh 16 băng*, *Thời tiết (Open-Meteo, opt-in)*, *Mạng & Pin*, *Đếm ngược / Pomodoro*.
- **Di chuyển & Khoá vị trí:** Khi chưa khoá, kéo trực tiếp tiện ích trên desktop đến vị trí mong muốn (hoặc dùng nút căn góc nhanh trong Studio), sau đó bật **Khoá bố cục (`Lock Layout`)** để tiện ích cho phép click xuyên qua (`click-through`) hoàn toàn.
- **Cài đặt gói `.soraw` mới:** Kéo-thả tệp `.soraw` (hoặc `.auraw`) vào cửa sổ Sora Aura — ứng dụng sẽ hiển thị rõ danh sách quyền yêu cầu và mã kiểm tra BLAKE3 trước khi bạn xác nhận cài đặt.

### 6.6. Danh sách phát (`Ctrl+6`), Khay hệ thống & Khởi động An toàn (`Safe Start`)
- **Danh sách phát:** Gom các hình nền yêu thích, đặt thời gian chuyển bài tự động và thứ tự phát (tuần tự / ngẫu nhiên).
- **Khay hệ thống (System Tray):** Khi đóng cửa sổ `SoraAura.exe`, biểu tượng **Sora Aura** dưới khay hệ thống cho phép Tạm dừng/Tiếp tục, Tắt/Bật tiếng, Đổi nhanh kiểu Thanh tác vụ, Khoá/Mở khoá Widget, Đổi ngôn ngữ **Tiếng Việt / English**, hoặc Thoát hẳn ứng dụng.
- **Khởi động An toàn (`Safe Start`):** Giữ phím **`Shift`** trong lúc mở `SoraAuraDaemon.exe` (hoặc chạy với cờ `--safe`) để khởi động ở chế độ phục hồi sạch (tạm thời không nạp hình nền nặng hay TAP DLL).

---

## 7. Tự động hoá bằng Dòng lệnh (`SoraAuraCli.exe`)

`bin\SoraAuraCli.exe` giao tiếp trực tiếp với daemon qua Named Pipe bảo mật (phản hồi `~20–28 ms`), rất phù hợp để gắn vào phím tắt, AutoHotkey, PowerShell script hoặc Elgato Stream Deck:

```powershell
# Kiểm tra trạng thái tổng thể (thêm --json để lấy dữ liệu JSON cho script)
.\bin\SoraAuraCli.exe status
.\bin\SoraAuraCli.exe status --json

# Áp dụng hoặc gỡ hình nền (theo ID hoặc tên shader tích hợp: obsidian_waves, signal_grid, aurora_drift)
.\bin\SoraAuraCli.exe apply obsidian_waves
.\bin\SoraAuraCli.exe clear

# Điều khiển phát & âm thanh toàn cục
.\bin\SoraAuraCli.exe pause
.\bin\SoraAuraCli.exe resume
.\bin\SoraAuraCli.exe mute
.\bin\SoraAuraCli.exe unmute
.\bin\SoraAuraCli.exe reload

# Điều khiển Thanh tác vụ trong suốt
.\bin\SoraAuraCli.exe taskbar status
.\bin\SoraAuraCli.exe taskbar style clear     # clear | acrylic | blur | opaque | normal
.\bin\SoraAuraCli.exe taskbar disable
.\bin\SoraAuraCli.exe taskbar enable

# Điều khiển Tiện ích màn hình nền & Quản lý gói .soraw
.\bin\SoraAuraCli.exe widgets preset sora_classic
.\bin\SoraAuraCli.exe widgets lock
.\bin\SoraAuraCli.exe widgets unlock
.\bin\SoraAuraCli.exe widget list
.\bin\SoraAuraCli.exe widget validate .\my-widget
.\bin\SoraAuraCli.exe widget pack .\my-widget -o .\my-widget.soraw
.\bin\SoraAuraCli.exe widget install .\my-widget.soraw --force

# Dừng tiến trình nền sạch sẽ (tự động khôi phục hình nền & thanh tác vụ gốc của Windows)
.\bin\SoraAuraCli.exe quit
```

---

## 8. Tự biên dịch từ Mã nguồn & Cấu trúc Workspace

### Yêu cầu môi trường
- **Hệ điều hành:** Windows 10 (2004+) hoặc Windows 11 x64.
- **Công cụ biên dịch:** Visual Studio 2022 Build Tools (*Desktop development with C++* + Windows 10/11 SDK) và Rust theo [`rust-toolchain.toml`](rust-toolchain.toml) (`1.100.1`).

### Lệnh kiểm thử & đóng gói chuẩn
```powershell
# 1. Chạy toàn bộ unit test & integration test
cargo test --workspace --locked

# 2. Kiểm tra chuẩn mã nguồn Clippy (cấm mọi cảnh báo)
cargo clippy --workspace --all-targets --locked -- -D warnings

# 3. Đóng gói bản phát hành hoàn chỉnh (tự động kiểm tra PE hardening, +crt-static, 0 PDB)
.\scripts\package-release.ps1 -Version "1.1.0" -TargetDir "target" -OutDir "dist"
```

### Cấu trúc thư mục dự án
```text
Sora-Aura/
├── crates/
│   ├── core/          # Mô hình dữ liệu, SQLite library.db, IPC framing, trình kiểm tra & AST gói .soraw
│   ├── win-desktop/   # Win32 Progman/WorkerW, OcclusionEngine, PowerWatcher, SWCA/TAP client, Updater
│   ├── renderer/      # D3D11 Flip-Model, Media Foundation Dual-Deck Video, wgpu DX12 WGSL, GIF/WebP
│   ├── daemon/        # SoraAuraDaemon.exe: vòng lặp sự kiện nền, Direct2D Widgets, GlassPill, Tray Menu
│   ├── ui/            # SoraAura.exe: giao diện Studio 7 phân khu (eframe/egui + AccessKit, đóng = 0 MB)
│   ├── cli/           # SoraAuraCli.exe: điều khiển IPC & công cụ đóng gói widget
│   └── taskbar-tap/   # sora_taskbar_tap.dll: tiện ích mở rộng Win11 XAML VisualTreeWatcher (Opt-in)
├── assets/
│   ├── icons/         # Biểu tượng đa độ phân giải SoraAura.ico & tài nguyên Win32 VERSIONINFO (.rc)
│   ├── shaders/       # Bộ WGSL shader tích hợp sẵn
│   ├── themes/        # Hệ thống Design Tokens (tokens.json)
│   └── widgets/       # 31 gói tiện ích khai báo (.soraw) tích hợp sẵn
├── docs/              # Ảnh giao diện demo, số liệu benchmarks.md, RELEASING.md, widget-authoring.md
├── packaging/         # Kịch bản cài đặt Inno Setup (SoraAura.iss), manifest Winget & Scoop
└── scripts/           # Script đóng gói release, kiểm tra bảo mật PE binary và đo benchmark tái lập
```

---

## 9. Bảo mật, Quyền riêng tư & Giấy phép

- **Lưu trữ dữ liệu cục bộ:** Toàn bộ cấu hình (`settings.json`), cơ sở dữ liệu (`library.db`), bộ đệm ảnh thu nhỏ (`thumbs\`), gói tiện ích cài thêm (`widgets\`) và nhật ký sự cố cục bộ (`logs\`) nằm gọn tại `%LOCALAPPDATA%\SoraAura\` (tự động migrate an toàn nếu phát hiện dữ liệu phiên bản cũ).
- **Chính sách bảo mật:** Xem chi tiết trong [`SECURITY.md`](SECURITY.md) và hướng dẫn đóng góp tại [`CONTRIBUTING.md`](CONTRIBUTING.md).
- **Giấy phép:** Phát hành theo giấy phép nguồn mở kép **[MIT](LICENSE-MIT) OR [Apache-2.0](LICENSE-APACHE)**. Danh sách đầy đủ bản quyền các thư viện bên thứ ba được tổng hợp tự động trong [`THIRD-PARTY-NOTICES.txt`](THIRD-PARTY-NOTICES.txt).
