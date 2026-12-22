**Tiếng Việt** · [English](README_EN.md)

# Clear App Data

[![Windows x64](https://img.shields.io/badge/Windows-x64-0078d4)](https://github.com/quymixu/clear-app-data/releases/latest) ![Rust](https://img.shields.io/badge/Rust-Win32-92400e) [![CI](https://github.com/quymixu/clear-app-data/actions/workflows/ci.yml/badge.svg)](https://github.com/quymixu/clear-app-data/actions/workflows/ci.yml) [![MIT](https://img.shields.io/badge/License-MIT-238636)](LICENSE)

Xoá dữ liệu hoặc bộ nhớ đệm của từng ứng dụng trên Windows mà không cần gỡ cài đặt.

**[Tải cho Windows x64](https://github.com/quymixu/clear-app-data/releases/latest)** · [Thay đổi](CHANGELOG.md) · [Báo lỗi](https://github.com/quymixu/clear-app-data/issues) · [Mã nguồn](https://github.com/quymixu/clear-app-data/tree/main/src)

Mở `Clear.App.Data.exe` và xác nhận quyền Admin khi Windows hỏi. Không cần cài đặt.

![Giao diện Clear App Data với các thư mục, khoá Registry và tuỳ chọn sao lưu](docs/clear-app-data-vi.png)

*Ảnh minh hoạ dùng dữ liệu mẫu.*

## Vì sao mình làm ứng dụng này?

Mình muốn có nút **Xoá dữ liệu** và **Xoá bộ nhớ đệm** giống trên Android. Trên Windows, chỉ một số ứng dụng có nút [Reset trong Advanced options](https://support.microsoft.com/en-us/windows/apps/repair-apps-and-programs-in-windows).

## Cách dùng

Với ứng dụng **MSIX/AppX** của tài khoản hiện tại, bạn có thể tìm theo tên hiển thị hoặc tên gói Windows. Clear bỏ qua gói hệ thống, thư viện và gói không có mục ứng dụng. Khi xoá dữ liệu, Clear giữ lại thư mục gốc của gói và các thư mục Windows quản lý. **Bộ nhớ đệm** chỉ liệt kê vùng tạm và cache nhận diện được. Một số ứng dụng lưu cả thiết lập trong `LocalCache`.

1. Tìm và chọn ứng dụng trong danh sách.
2. Chọn chế độ quét. Bấm **Mở** bên cạnh một thư mục để xem bên trong.
3. Lưu công việc, đóng ứng dụng cần dọn và kiểm tra các mục đã chọn. Giữ **Sao lưu trước khi xoá** nếu bạn muốn khôi phục sau này.
4. Bấm **Xoá dữ liệu** hoặc **Xoá bộ nhớ đệm** rồi xác nhận.

**Đã gỡ ứng dụng?** Nhấn `Ctrl+F` để chuyển đến ô tìm kiếm, nhập tên rồi nhấn `Enter` để tìm dữ liệu còn sót. Nhấn `F5` để làm mới danh sách và quét lại ứng dụng đang chọn.

| Chế độ | Tìm những gì? |
| --- | --- |
| **Dữ liệu ứng dụng** | Thư mục dữ liệu và khoá Registry riêng của ứng dụng. |
| **Bộ nhớ đệm** | Các thư mục cache nhận diện được, kể cả trong từng hồ sơ. Bỏ qua Registry. |
| **Quét sâu** | Tìm thêm trên ổ cố định và ổ tháo rời có ký tự ổ đĩa. Clear đối chiếu tên ứng dụng, đường dẫn EXE và tên sản phẩm với thông tin trong Registry và tệp cấu hình. Nhấn `Esc` để dừng. |

Quét sâu chia kết quả thành ba nhóm, rồi sắp theo ổ đĩa và Registry.

- **Xanh · Đã xác nhận** gồm dữ liệu và thiết lập Clear nhận diện được của ứng dụng.
- **Vàng · Làm việc và chia sẻ** gồm những vị trí ứng dụng sử dụng nhưng có thể chứa dự án hoặc tệp cá nhân.
- **Đỏ · Chỉ trùng tên** gồm những vị trí chưa đủ căn cứ để xác nhận thuộc ứng dụng.

Clear đối chiếu thông tin gói, cấu hình thư mục làm việc và một phần nhật ký ngay trên máy. Một thư mục trong Documents chỉ trùng tên vẫn nằm ở nhóm đỏ.

Quét sâu không chọn sẵn mục nào. **Chọn tất cả** chọn hoặc bỏ chọn cả nhóm xanh và vàng. Các mục đỏ giữ nguyên lựa chọn thủ công. Dùng **Mở** để kiểm tra đường dẫn trước khi xoá, nhất là thư mục làm việc và chia sẻ.

> **Trước khi xoá**<br>
> Các ứng dụng có thể dùng chung thư mục. Hãy kiểm tra đường dẫn, nhất là khi tìm theo tên. Xoá dữ liệu có thể làm mất thiết lập hoặc đăng xuất tài khoản. Một số vị trí lưu dữ liệu có thể không xuất hiện trong kết quả.

Clear luôn chạy với quyền Admin. Khi **Quét sâu**, Clear thử đọc lại các thư mục bị từ chối truy cập mà không đổi quyền thư mục. Bấm vào số mục không đọc được để xem đường dẫn và lý do.

## Sao lưu và khôi phục

Mở **Bản sao lưu** để xem nơi lưu và chọn bản cần khôi phục. Dữ liệu khôi phục sẽ thay thế dữ liệu hiện tại ở các vị trí đã lưu.

Thư mục mặc định là `%LOCALAPPDATA%\Clear App Data\Backups`. Bản sao có thể chứa dữ liệu cá nhân chưa mã hoá. Hãy giữ kín và chỉ khôi phục bản sao bạn tin tưởng.

Để lưu cấu hình và bản sao cạnh tệp EXE, hãy tạo thư mục `ClearAppData` bên cạnh tệp trước khi mở.

<details>
<summary>Tự build trên Windows x64</summary>

Cần Rust stable (MSVC), Visual Studio C++ Build Tools và Windows SDK. Mở Developer PowerShell x64 với quyền Admin tại thư mục chứa `Cargo.toml` để dùng được `rc.exe`.

```powershell
cargo test --locked --release
.\release.ps1
```

Tệp đầu ra là `target\release\Clear App Data.exe`.

</details>

[Đóng góp](CONTRIBUTING.md) · [Báo lỗi bảo mật](SECURITY.md) · [Giấy phép MIT](LICENSE)
