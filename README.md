**Tiếng Việt** · [English](README_EN.md)

# Clear App Data

[![Windows x64](https://img.shields.io/badge/Windows-x64-0078d4)](https://github.com/quymixu/clear-app-data/releases/latest) ![Rust](https://img.shields.io/badge/Rust-Win32-92400e) [![CI](https://github.com/quymixu/clear-app-data/actions/workflows/ci.yml/badge.svg)](https://github.com/quymixu/clear-app-data/actions/workflows/ci.yml) [![MIT](https://img.shields.io/badge/License-MIT-238636)](LICENSE)

Xoá dữ liệu hoặc bộ nhớ đệm của từng ứng dụng trên Windows mà không cần gỡ cài đặt.

**[Tải cho Windows x64](https://github.com/quymixu/clear-app-data/releases/latest)** · [Báo lỗi](https://github.com/quymixu/clear-app-data/issues) · [Mã nguồn](https://github.com/quymixu/clear-app-data/tree/main/src)

Mở `Clear.App.Data.exe` để dùng ngay, không cần cài đặt.

![Giao diện Clear App Data với các thư mục, khoá Registry và tuỳ chọn sao lưu](docs/clear-app-data-vi.png)

*Ảnh minh hoạ dùng dữ liệu mẫu.*

## Vì sao mình làm ứng dụng này?

Mình muốn có nút **Xoá dữ liệu** và **Xoá bộ nhớ đệm** giống trên Android. Trên Windows, chỉ một số ứng dụng có nút [Reset trong Advanced options](https://support.microsoft.com/en-us/windows/apps/repair-apps-and-programs-in-windows).

## Cách dùng

1. Chọn ứng dụng trong danh sách hoặc kéo tệp `.exe` vào cửa sổ.
2. Chọn chế độ quét. Bấm **Mở** bên cạnh một thư mục để xem bên trong.
3. Lưu công việc, đóng ứng dụng cần dọn và kiểm tra các mục đã chọn. Giữ **Sao lưu trước khi xoá** nếu bạn muốn khôi phục sau này.
4. Bấm **Xoá dữ liệu** hoặc **Xoá bộ nhớ đệm** rồi xác nhận.

**Đã gỡ ứng dụng?** Nhấn `Ctrl+F` để chuyển đến ô tìm kiếm, nhập tên rồi nhấn `Enter` để tìm dữ liệu còn sót. Nhấn `F5` để làm mới danh sách và quét lại ứng dụng đang chọn.

| Chế độ | Tìm những gì? |
| --- | --- |
| **Dữ liệu ứng dụng** | Thư mục dữ liệu và khoá Registry riêng của ứng dụng. |
| **Bộ nhớ đệm** | Các thư mục cache nhận diện được, kể cả trong từng hồ sơ. Bỏ qua Registry. |
| **Quét sâu** | Tìm thêm thiết lập trong Registry của người dùng dựa vào tệp chạy hoặc thư mục cài đặt. Không chọn sẵn mục nào. |

> **Trước khi xoá**<br>
> Các ứng dụng có thể dùng chung thư mục. Hãy kiểm tra đường dẫn, nhất là khi tìm theo tên. Xoá dữ liệu có thể làm mất thiết lập hoặc đăng xuất tài khoản. Một số vị trí lưu dữ liệu có thể không xuất hiện trong kết quả.

Chỉ dùng **Quyền Admin** khi cần xử lý mục bị giới hạn quyền.

## Sao lưu và khôi phục

Mở **Bản sao lưu** để xem nơi lưu và chọn bản cần khôi phục. Dữ liệu khôi phục sẽ thay thế dữ liệu hiện tại ở các vị trí đã lưu.

Thư mục mặc định là `%LOCALAPPDATA%\Clear App Data\Backups`. Bản sao có thể chứa dữ liệu cá nhân chưa mã hoá. Hãy giữ kín và chỉ khôi phục bản sao bạn tin tưởng.

Để lưu cấu hình và bản sao cạnh tệp EXE, hãy tạo thư mục `ClearAppData` bên cạnh tệp trước khi mở.

<details>
<summary>Tự build trên Windows x64</summary>

Cần Rust stable (MSVC), Visual Studio C++ Build Tools và Windows SDK. Mở Developer PowerShell x64 tại thư mục chứa `Cargo.toml` để dùng được `rc.exe`.

```powershell
cargo test --locked --release
.\release.ps1
```

Tệp đầu ra là `target\release\Clear App Data.exe`.

</details>

[Đóng góp](CONTRIBUTING.md) · [Báo lỗi bảo mật](SECURITY.md) · [Giấy phép MIT](LICENSE)
