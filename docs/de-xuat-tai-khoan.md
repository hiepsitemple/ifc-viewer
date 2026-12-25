# Đề xuất: tài khoản, dự án và nhóm (équipe)

Trạng thái: **đợt 1 đã triển khai** (đăng nhập, dự án, nhóm, phân quyền file, cửa sổ quản trị tài khoản / nhóm). Hướng dẫn dùng: [tai-khoan.md](tai-khoan.md). Đợt 2 (ghi chú / view / thư mục lưu trên NAS) chưa làm.

## Mục tiêu

- Mỗi người có tài khoản riêng, đăng nhập vào viewer trên NAS.
- File IFC được quản lý theo **dự án**. Dự án thuộc một người (cá nhân) hoặc một **nhóm**.
- Chia sẻ dự án trong nhóm, với quyền khác nhau cho từng thành viên.
- Ghi chú, view đã lưu và cây thư mục Directory của dự án được lưu **trên NAS**, nên cả nhóm thấy giống nhau. Hiện nay chúng chỉ nằm trong trình duyệt của từng người.

## Thiết kế

| Phần | Lựa chọn | Lý do |
|---|---|---|
| Lưu dữ liệu | SQLite (`rusqlite`, đóng gói sẵn) tại `/data/.ifc-viewer/app.db` | Một file, không cần dịch vụ database riêng; RAM tăng khoảng 2–3 MB |
| Mật khẩu | Argon2id | Chuẩn hiện nay; không lưu mật khẩu dạng đọc được |
| Phiên đăng nhập | Cookie `HttpOnly`, `SameSite=Lax`, hạn 30 ngày; đăng xuất thì huỷ ngay | Chạy được cả qua Reverse Proxy HTTPS của DSM |
| Tạo tài khoản | Admin tạo hoặc gửi link mời; **không cho tự đăng ký** | NAS có thể mở ra internet |
| Tài khoản đầu tiên | Admin lấy từ biến môi trường `IFC_ADMIN_USER` / `IFC_ADMIN_PASSWORD` lúc chạy lần đầu | Không có cửa sổ "ai vào trước là admin" |
| Chống dò mật khẩu | Giới hạn số lần đăng nhập sai theo IP và theo tài khoản | |

### Dữ liệu

- **User**: tên đăng nhập, tên hiển thị, vai trò hệ thống (admin / thành viên).
- **Team** (nhóm / équipe): tên, danh sách thành viên.
- **Project**: tên, chủ sở hữu (một user hoặc một team), thư mục riêng `/data/projects/<id>/`.
- **Quyền trong dự án**:
  - *Xem*: mở và tải file, xem ghi chú.
  - *Sửa*: thêm bớt file, sửa ghi chú, view, thư mục.
  - *Quản lý*: mời hoặc bỏ thành viên, đổi quyền, xoá dự án.
- **Dữ liệu chung của dự án**: ghi chú, view đã lưu, cây thư mục Directory, màu theo loại. Lưu trên server dạng JSON, có ghi người sửa cuối.

### Giao diện

- Màn hình đăng nhập.
- Tab NAS đổi thành **Dự án**, gồm 2 nhóm: *Của tôi* và *Nhóm X*.
- Hộp thoại **Thành viên** để mời người và đổi quyền.
- Trang **Quản trị** (chỉ admin): tạo hoặc khoá tài khoản, tạo nhóm.
- Bản desktop đăng nhập vào NAS bằng cùng tài khoản.

### Tương thích

- Chế độ `IFC_AUTH_TOKEN` hiện nay vẫn giữ.
- ~~Thư mục `/data` đang có trở thành dự án "Chung", mọi tài khoản đều xem được.~~ Đã bỏ: khi bật tài khoản, file chỉ nằm trong dự án.
- Nếu không đặt `IFC_ADMIN_USER` thì server chạy như bây giờ, không có tài khoản.

## Chia làm 2 đợt

1. **Server**: bảng dữ liệu, đăng nhập, dự án, phân quyền cho API file (liệt kê, tải, upload, xoá). Kèm màn hình đăng nhập và danh sách dự án.
2. **Chia sẻ trong nhóm**: quản lý thành viên, đưa ghi chú / view / thư mục lên server, trang quản trị.

## Chưa làm ở bản này (có thể thêm sau)

- Đăng nhập bằng tài khoản Synology (LDAP / SSO của DSM).
- Lịch sử phiên bản file IFC.
- Gửi email mời (cần cấu hình SMTP); thay bằng link mời để chép và gửi tay.
