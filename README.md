# Clear App Data

Ứng dụng Windows x64 viết bằng Rust và Win32. Chỉ cần gửi `Clear App Data.exe`. Mở bằng quyền thường. Khi một mục cần quyền quản trị, có thể mở lại ứng dụng qua UAC.

## Sử dụng

Chọn ứng dụng, thả một tệp `.exe` hoặc `.lnk`, hoặc nhấn **Ctrl+F** để tìm. Nếu ứng dụng đã gỡ, nhập tên rồi nhấn **Enter**. **F5** làm mới kết quả.

| Chế độ | Phạm vi |
| --- | --- |
| Dữ liệu ứng dụng | Thư mục dữ liệu và khoá Registry riêng của ứng dụng. |
| Bộ nhớ đệm | Các thư mục cache đã nhận diện, kể cả trong hồ sơ con. Bỏ qua Registry. |
| Quét sâu | Tìm thêm tuỳ chọn Registry cá nhân theo tệp chạy hoặc thư mục cài đặt. Mọi mục đều chờ bạn chọn. |

Kiểm tra đường dẫn trước khi xoá. Các ứng dụng cùng tên có thể dùng chung dữ liệu. **Chọn tất cả** chỉ đánh dấu những mục đang được phép xoá. Lưu công việc trước khi đóng ứng dụng hoặc buộc dừng tiến trình.

## Sao lưu

- Mặc định, ứng dụng dùng `%LOCALAPPDATA%\Clear App Data\settings.json` và thư mục `Backups` bên cạnh.
- Để lưu riêng, tạo thư mục `ClearAppData` cạnh EXE trước khi mở. Tab **Bản sao lưu** cho biết nơi lưu.
- Khôi phục sẽ thay thế dữ liệu hiện tại ở các vị trí đã lưu. Chỉ khôi phục bản sao tin cậy. Bản sao có thể chứa thông tin cá nhân chưa mã hoá.

## Build

Trên Windows x64, dùng Rust stable MSVC và Windows SDK. Mở Developer PowerShell với công cụ x64 của Visual Studio tại thư mục chứa `Cargo.toml`. Đã kiểm tra bằng Rust 1.100.1.

~~~powershell
cargo test --locked --release
.\release.ps1
~~~

Tệp xuất mặc định là `target\release\Clear App Data.exe`. Cargo dùng các phiên bản phụ thuộc trong `Cargo.lock`. Các bài thử ghi vào thư mục tạm và Registry hive riêng.

## License

Clear App Data is released under the [MIT License](LICENSE).

## English

Run the standalone Windows x64 EXE and choose **English**. Select an installed app, drop an EXE or shortcut, or type a name and press **Enter** to find leftovers. **Cache** skips the registry. **App data** includes dedicated registry keys. **Deep scan** also checks individual preferences and selects nothing by default.

Review the paths and save your work before closing processes. Keep backups private. Restore replaces the current data at the saved locations. To keep settings and backups separate, create a `ClearAppData` folder next to the EXE before launch.

Clear App Data is released under the [MIT License](LICENSE).
