# Hướng dẫn Thiết kế & Đóng gói Tiện ích `.soraw` (`Widget Authoring Guide`)

**Sora Aura** sử dụng định dạng gói tiện ích khai báo **`.soraw`** (tương thích phần mở rộng `.auraw`) chạy trực tiếp trên engine **Direct2D / DirectWrite** của `SoraAuraDaemon.exe` với cơ chế **sandboxed expression** (không thực thi mã máy/script tuỳ ý), **hot-reload tức thì**, và **0 FPS** giữa các nhịp dữ liệu.

---

## 1. Cấu trúc một gói `.soraw`

Một gói `.soraw` là kho lưu trữ ZIP tiêu chuẩn (nén `Deflate` hoặc `Store`) gồm các tệp khai báo ở thư mục gốc:

```text
my-clock/
  manifest.toml      # Định danh, tên VI/EN, kích thước, danh sách quyền cần dùng
  layout.json        # Cây layer Direct2D: group, gradient, shape, text, progress, image...
  style.toml         # Token màu sắc, phông chữ, độ bo góc, viền, đổ bóng
  properties.json    # Thuộc tính tuỳ biến tự động sinh giao diện trong Studio UI
  bindings.json      # Biểu thức gắn nguồn dữ liệu thời gian thực -> thuộc tính layer
  animations.json    # (Tuỳ chọn) Hiệu ứng chuyển động / easing
  preview.png        # Ảnh xem trước PNG
```

> Bạn có thể tham khảo trực tiếp **31 gói tiện ích mẫu** đi kèm trong thư mục `assets/widgets/` (đồng hồ, lịch, nhạc SMTC, theo dõi hệ thống, sóng âm thanh 16 băng WASAPI, thời tiết, bộ đếm Pomodoro).

---

## 2. Ví dụ tối thiểu

### `manifest.toml`
```toml
[package]
id = "my-minimal-clock"
name_vi = "Đồng hồ Tối Giản"
name_en = "Minimal Clock"
description_vi = "Thẻ đồng hồ số gọn nhẹ trên màn hình nền."
description_en = "Clean digital desktop clock card."
category = "clock"
author = "Your Name"
version = "1.0.0"
license = "MIT"
default_width = 290
default_height = 128
min_width = 200
min_height = 96
permissions = [] # Khai báo: "audio", "media", "system-stats", "network", "location" khi dùng nguồn tương ứng
```

### `style.toml`
```toml
[style]
card_style = "frosted_glass"
palette = "sora_ice"
font_family = "Segoe UI"
mono_font = "Cascadia Mono"
radius = 18.0
border_width = 1.0
shadow_alpha = 0.25
bg_top = "#16181CD9"
bg_bottom = "#0E1014E6"
accent = "#5E8BFF"
text_primary = "#F3F4F6"
text_muted = "#9CA3AF"
```

### `properties.json`
```json
[
  {
    "key": "use_24h",
    "label_vi": "Định dạng 24 giờ",
    "label_en": "24-Hour Format",
    "kind": "checkbox",
    "default": true
  }
]
```

### `layout.json` & `bindings.json`
Tham chiếu token màu trong `style.toml` bằng tiền tố `$` (ví dụ `"$accent"`, `"$text_primary"`), và gắn biểu thức dữ liệu trong `bindings.json`:

```json
[
  {
    "target_layer": "time_hm",
    "property": "text",
    "expr": "pad2(prop.use_24h ? time.hour : ((time.hour % 12) == 0 ? 12 : (time.hour % 12))) + ':' + pad2(time.minute)"
  }
]
```

---

## 3. Quyền khai báo & Ràng buộc An toàn (Sandbox)

Trình kiểm tra gói (`validator`) từ chối ngay mọi gói vi phạm các giới hạn an toàn:
- **Quyền bắt buộc theo nguồn dữ liệu (`permissions`):**
  - `time.*`, `date.*`, `prop.*`: không cần quyền đặc biệt (`permissions = []`).
  - `sys.*` (CPU, RAM, GPU, mạng, pin): yêu cầu `"system-stats"`.
  - `audio.*` (16 băng FFT WASAPI): yêu cầu `"audio"`.
  - `media.*` (tên bài hát, ca sĩ, tiến độ SMTC): yêu cầu `"media"`.
  - `weather.*`: yêu cầu `"network"` và `"location"`.
- **Giới hạn AST & Lưu trữ:** chống `zip-slip` (`../`), chống `zip-bomb` (giới hạn kích thước giải nén thực tế & kiểm tra CRC32), giới hạn độ sâu cây `layout.json` và độ sâu biểu thức AST, chỉ cho phép hàm thuần tuý trong danh sách trắng (`pad2`, `round`, `clamp`, `min`, `max`, `coalesce`, ...).

---

## 4. Công cụ CLI Kiểm tra, Đóng gói & Cài đặt

Sử dụng `bin\SoraAuraCli.exe` để phát triển gói nhanh chóng:

```powershell
# 1. Kiểm tra tính hợp lệ của thư mục nguồn hoặc file .soraw
.\bin\SoraAuraCli.exe widget validate .\my-clock

# 2. Đóng gói thư mục thành file .soraw (tự động kiểm tra schema trước khi nén)
.\bin\SoraAuraCli.exe widget pack .\my-clock -o .\my-clock.soraw

# 3. Cài đặt vào thư mục tiện ích người dùng (%LOCALAPPDATA%\SoraAura\widgets\)
.\bin\SoraAuraCli.exe widget install .\my-clock.soraw --force

# 4. Liệt kê tất cả gói tiện ích hiện có
.\bin\SoraAuraCli.exe widget list
```

> **Hot Reload:** Khi chỉnh sửa trực tiếp các tệp trong `%LOCALAPPDATA%\SoraAura\widgets\<id>\`, `SoraAuraDaemon.exe` tự động nạp lại và vẽ lại tiện ích ngay lập tức mà không cần khởi động lại ứng dụng. Bạn cũng có thể kéo-thả trực tiếp file `.soraw` vào cửa sổ **Sora Aura** để mở hộp thoại xem quyền & mã băm BLAKE3 trước khi cài.
