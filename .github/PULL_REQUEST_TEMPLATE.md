## Tóm tắt thay đổi / Summary

- 

## Kiểm thử & Chất lượng / Verification Checklist

- [ ] `cargo test --workspace --locked` xanh 100%
- [ ] `cargo clippy --workspace --all-targets --locked -- -D warnings` không có cảnh báo
- [ ] Giữ nguyên ngân sách hiệu năng (`SoraAuraDaemon.exe` idle ≤ 20 MB WS, `SoraAura.exe` đóng = 0 MB, tĩnh = 0 FPS)
- [ ] Không phá tương thích ngược `settings.json` / `library.db` và không thêm kết nối mạng ngầm
