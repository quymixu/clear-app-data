# Clear App Data [0.2.0](https://github.com/quymixu/clear-app-data/releases/tag/v0.2.0)

## Tiếng Việt

- Tìm ứng dụng MSIX/AppX theo tên hiển thị hoặc tên gói Windows.
- **Quét sâu** tìm thêm dữ liệu trên ổ cố định và ổ tháo rời có ký tự ổ đĩa. Nhấn `Esc` để dừng hoặc bấm vào số lỗi đọc để xem đường dẫn.
- Clear đối chiếu tệp EXE, thông tin sản phẩm, Registry và cấu hình để giảm nhầm lẫn giữa các ứng dụng trùng tên.
- Kết quả được nhóm theo ổ đĩa và Registry. Màu xanh chỉ dữ liệu đã nhận diện, vàng là thư mục làm việc hoặc chia sẻ, đỏ là mục chỉ trùng tên.
- Sửa lỗi giao diện có thể ngừng nhận thao tác sau khi đóng menu cửa sổ.

**Lưu ý khi nâng cấp**

Clear yêu cầu quyền Admin khi mở. Quét sâu không chọn sẵn mục nào. **Chọn tất cả** chọn cả nhóm xanh và vàng, giữ nguyên lựa chọn thủ công ở nhóm đỏ. Kiểm tra nhóm vàng trước khi xoá vì có thể chứa dự án và tệp cá nhân.

## English

- Find MSIX/AppX apps by their display name or Windows package name.
- **Deep scan** now searches fixed and removable drives with drive letters. Press `Esc` to stop, or click the read error count to see affected paths.
- Clear checks executable paths, product details, the Registry and app settings to reduce false matches.
- Results are grouped by drive and Registry. Blue marks identified app data, amber marks workspaces and shared folders, and red marks name-only matches.
- Fixed a bug that could leave the window unresponsive after closing a menu.

**Before you upgrade**

Clear now requires administrator privileges at startup. Deep scan starts with nothing selected. **Select all** includes blue and amber items and leaves manual selections in red unchanged. Review amber folders before deleting. They may contain projects or personal files.
