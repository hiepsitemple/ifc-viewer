# Tài khoản, dự án và nhóm

Mặc định server chạy **không có tài khoản**: ai vào được trang thì thấy mọi file (có thể khoá bằng `IFC_AUTH_TOKEN`).
Bật tài khoản khi nhiều người dùng chung NAS và cần chia file theo dự án.

## Bật

Trong `docker-compose.yml`:

```yaml
    environment:
      IFC_ADMIN_USER: "admin"
      IFC_ADMIN_PASSWORD: "<mật khẩu ≥ 8 ký tự do bạn chọn>"
```

Rồi chạy lại container (`docker compose up -d`, hoặc **Build** lại project trong Container Manager).

- Lần chạy đầu, server tạo tài khoản admin này. Từ đó trở đi biến `IFC_ADMIN_PASSWORD` không dùng nữa: có thể xoá khỏi file compose và đổi mật khẩu ngay trong viewer (**Dự án → 🔑 Đổi mật khẩu**).
- Dữ liệu tài khoản nằm ở `<thư mục data>/.ifc-viewer/app.db` (SQLite). Thư mục data **phải ghi được** (không mount `:ro`). Sao lưu file này cùng với thư mục data.
- Đã bật thì không tắt được bằng cách xoá biến môi trường: server thấy `app.db` là vẫn yêu cầu đăng nhập. Muốn quay về không tài khoản thì xoá (hoặc đổi tên) thư mục `.ifc-viewer`.
- Mật khẩu băm bằng Argon2id. Phiên đăng nhập 30 ngày (cookie `HttpOnly`; qua HTTPS có thêm `Secure`). Sai mật khẩu 5 lần thì tài khoản bị chặn đăng nhập 15 phút (20 lần theo địa chỉ IP).

## Dùng

1. Mở viewer → màn hình **đăng nhập** có logo. Đăng nhập xong hiện **danh sách dự án** dạng thẻ (tìm kiếm, **➕ Dự án mới**). Bấm một thẻ để vào khung xem 3D của dự án; nút **◀ <tên dự án>** trên thanh công cụ để quay lại danh sách. Trong khung xem, tab **NAS** đổi tên thành **🗄 Dự án**.
2. Admin bấm **⚙ Quản trị** trong tab Dự án:
   - **Tài khoản**: tạo tài khoản (không có tự đăng ký), khoá / mở khoá, đặt lại mật khẩu, cấp quyền admin.
   - **Nhóm (équipe)**: tạo nhóm, thêm thành viên với quyền **Xem**, **Sửa** hoặc **Quản lý**.
3. Chọn dự án trong ô **📁 Dự án**. Danh sách gồm:
   - **Chung**: các file đang có sẵn trong thư mục data (như trước khi bật tài khoản). Mọi người được Xem và Sửa.
   - **Của tôi**: dự án cá nhân, chỉ mình bạn (và admin) thấy.
   - **Nhóm X**: dự án của nhóm X, mọi thành viên nhóm thấy.
4. **➕ Dự án mới** (trên trang danh sách): dự án cá nhân, hoặc dự án nhóm (cần quyền Quản lý trong nhóm; admin tạo được cho mọi nhóm). Tạo xong viewer mở thẳng dự án đó.
5. Trong dự án: **📥 Import file IFC vào dự án** (chọn một hoặc nhiều file: tải lên NAS và mở luôn), bấm file để mở, ➕ thêm vào mô hình đang xem, chuột phải lên file để **🗑 Xoá file trên NAS**.
6. Link mở thẳng một file của dự án: `http://<nas>:8080/?project=<id>&file=<đường dẫn>` (vẫn phải đăng nhập).

| Quyền | Được làm |
|---|---|
| Xem | Liệt kê, mở, tải file |
| Sửa | + tải lên, xoá file |
| Quản lý | + xoá dự án (nhóm: tạo dự án nhóm) |

Chủ dự án cá nhân và admin luôn có quyền Quản lý.

## File nằm ở đâu trên NAS

```
data/
├── *.ifc, các thư mục của bạn     ← dự án "Chung"
├── _projects/
│   ├── 1 - Cầu Sông Hàn/          ← mỗi dự án một thư mục "<id> - <tên>"
│   └── _deleted/                  ← dự án đã xoá (admin lấy lại bằng File Station)
└── .ifc-viewer/app.db             ← tài khoản, nhóm, dự án
```

Dự án "Chung" không thấy và không ghi được vào `_projects`. Chép file vào thư mục dự án bằng File Station cũng được: viewer liệt kê lại khi bấm **🔄 Kết nối / làm mới**.

## Bản desktop

Bản desktop đăng nhập cùng tài khoản: nhập địa chỉ server trong **🔌 Kết nối**, bấm **Kết nối / làm mới**, rồi đăng nhập. Mã phiên được nhớ trên máy cho tới khi bấm **Đăng xuất**.

## Chưa có (đợt 2)

- Ghi chú, view đã lưu và cây thư mục Directory vẫn lưu trong trình duyệt của từng người, chưa dùng chung trong nhóm.
- Link mời qua email, nhật ký thao tác.
