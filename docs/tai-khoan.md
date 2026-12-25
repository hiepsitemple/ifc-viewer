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

- Lần chạy đầu, server tạo tài khoản admin này. Từ đó trở đi biến `IFC_ADMIN_PASSWORD` không dùng nữa: có thể xoá khỏi file compose và đổi mật khẩu ngay trong viewer (**👤 Tài khoản → Đổi mật khẩu**).
- Dữ liệu tài khoản nằm ở `<thư mục data>/.ifc-viewer/app.db` (SQLite). Thư mục data **phải ghi được** (không mount `:ro`). Sao lưu file này cùng với thư mục data.
- Đã bật thì không tắt được bằng cách xoá biến môi trường: server thấy `app.db` là vẫn yêu cầu đăng nhập. Muốn quay về không tài khoản thì xoá (hoặc đổi tên) thư mục `.ifc-viewer`.
- Mật khẩu băm bằng Argon2id. Phiên đăng nhập 30 ngày (cookie `HttpOnly`; qua HTTPS có thêm `Secure`). Sai mật khẩu 5 lần thì tài khoản bị chặn đăng nhập 15 phút (20 lần theo địa chỉ IP).

## Dùng

1. Mở viewer → màn hình **đăng nhập** có logo. Đăng nhập xong hiện **danh sách dự án** dạng thẻ (tìm kiếm, **➕ Dự án mới**). Bấm một thẻ để vào khung xem 3D của dự án; nút **◀ <tên dự án>** trên thanh công cụ để quay lại danh sách. Trong khung xem, tab **NAS** đổi tên thành **🗄 Dự án**.
2. **Quản trị hệ thống** (chỉ admin): nút **⚙ Quản trị hệ thống** trên trang danh sách dự án hoặc trong tab Dự án.
   - **Tài khoản**: tạo tài khoản (không có tự đăng ký), khoá / mở khoá, đặt lại mật khẩu, cấp quyền admin.
   - **Nhóm (équipe)**: tạo nhóm, thêm thành viên. Nhóm chỉ là danh sách người; thuộc nhóm **chưa** cho thấy dự án nào cả.
   - Admin thấy và quản lý mọi **dự án nhóm**, nhưng **không thấy dự án cá nhân** của người khác (trừ khi chủ dự án thêm admin vào).
3. Danh sách dự án gồm:
   - **Của tôi**: dự án cá nhân của bạn.
   - **Nhóm X**: dự án của nhóm X mà **bạn là thành viên dự án** (người khác trong nhóm X không là thành viên thì không thấy).
   - **Của <người khác>**: dự án cá nhân của người khác mà họ đã thêm bạn vào.
4. **➕ Dự án mới** (trên trang danh sách): dự án cá nhân, hoặc dự án nhóm (cần quyền **Sửa** hoặc Quản lý trong nhóm; admin tạo được cho mọi nhóm). Người tạo là Quản lý của dự án. Tạo xong viewer mở thẳng dự án đó.
   **👥 Nhóm của tôi** (trên trang danh sách dự án): xem thành viên các nhóm mình thuộc về. Người **Sửa** thêm được người mới vào nhóm (quyền Xem hoặc Sửa); **Quản lý** nhóm đổi quyền và bỏ người; người **Xem** chỉ xem danh sách.
5. **Thành viên dự án**: tab **🗄 Dự án** luôn hiện danh sách người và nhóm của dự án đang mở, kèm quyền. Người **Sửa** bấm **➕ Thêm người…** để thêm người hoặc nhóm mới (quyền Xem hoặc Sửa); **Quản lý** dự án bấm **✏ Sửa…** để thêm với mọi quyền, đổi quyền hoặc bấm ✖ để bỏ; người **Xem** chỉ xem danh sách. Ví dụ nhóm Steeleom có nguoidung1, 2, 3: dự án "Leroy Merlin" của nhóm chỉ thêm nguoidung1 và nguoidung3 → chỉ hai người này thấy dự án trong mục "Nhóm Steeleom".
6. Trong dự án: **📥 Import file IFC vào dự án** (chọn một hoặc nhiều file: tải lên NAS và mở luôn). Mọi file của dự án hiện trong tab **📁 Directory**: bấm 👁 để nạp vào mô hình, xếp vào thư mục bằng kéo thả; chuột phải lên file → **🗑 Xoá file khỏi dự án (trên NAS)** (quyền Sửa).
7. **👤 Tài khoản**: nút mang tên bạn ở góc trên trang danh sách dự án (bấm **◀ tên dự án** trên thanh công cụ để về trang này). Đăng xuất, Nhóm của tôi và Quản trị hệ thống cũng nằm ở đó. Gồm:
   - **Thông tin**: tên đăng nhập, quyền, các nhóm bạn thuộc; sửa **tên hiển thị** (tên mọi người thấy trên ghi chú, view, danh sách thành viên).
   - **Đổi mật khẩu**: nhập mật khẩu hiện tại và mật khẩu mới hai lần (tối thiểu 8 ký tự); các phiên khác bị đăng xuất.
   - **Tuỳ chỉnh** (chỉ lưu trên máy / trình duyệt đang dùng): cỡ giao diện 70–160 %, màu nền khung 3D, tốc độ xoay và zoom, đảo chiều lăn chuột, đăng nhập xong mở lại dự án lần trước.
   - **Phiên đăng nhập**: đăng xuất các thiết bị khác (ví dụ quên đăng xuất ở máy công ty), đăng xuất.
6. Link mở thẳng một file của dự án: `http://<nas>:8080/?project=<id>&file=<đường dẫn>` (vẫn phải đăng nhập).

| Quyền trong dự án | Được làm |
|---|---|
| Xem | Liệt kê, mở, tải file |
| Sửa | + import, xoá file |
| Quản lý | + thêm / sửa / bỏ thành viên dự án, xoá dự án |

| Quyền trong nhóm | Được làm |
|---|---|
| Xem | Xem danh sách thành viên nhóm |
| Sửa | + tạo dự án nhóm, thêm người mới vào nhóm (Xem / Sửa) |
| Quản lý | + đổi quyền, bỏ người khỏi nhóm |

Chủ dự án cá nhân luôn có quyền Quản lý; admin là Quản lý mọi dự án nhóm. Một người vừa được thêm riêng vừa thuộc một nhóm được thêm thì lấy quyền cao hơn.

**Nâng cấp từ bản trước:** trước đây mọi thành viên nhóm đều thấy dự án của nhóm. Lần chạy đầu bản mới, server ghi họ thành thành viên dự án với đúng quyền cũ, nên không ai mất quyền; Quản lý dự án bỏ bớt người không cần trong **👥 Thành viên dự án**.

## File nằm ở đâu trên NAS

```
data/
├── *.ifc (cũ)                     ← không còn hiện khi đã bật tài khoản
├── _projects/
│   ├── 1 - Cầu Sông Hàn/          ← mỗi dự án một thư mục "<id> - <tên>"
│   └── _deleted/                  ← dự án đã xoá (admin lấy lại bằng File Station)
└── .ifc-viewer/app.db             ← tài khoản, nhóm, dự án
```

Khi đã bật tài khoản, file chỉ nằm trong dự án: các file `.ifc` ở thẳng thư mục `data` (dự án "Chung" của bản trước) không còn hiện. Muốn dùng tiếp, chuyển chúng vào thư mục của một dự án trong `_projects` bằng File Station. Chép file vào thư mục dự án bằng File Station cũng được: viewer liệt kê lại khi bấm **🔄 Kết nối / làm mới**.

## Bản desktop

Bản desktop đăng nhập cùng tài khoản: nhập địa chỉ server trong **🔌 Kết nối**, bấm **Kết nối / làm mới**, rồi đăng nhập. Mã phiên được nhớ trên máy cho tới khi bấm **Đăng xuất**.

## Dữ liệu dùng chung trong dự án

Ghi chú, view đã lưu và cây thư mục Directory của mỗi dự án nằm trong `app.db` trên NAS. Mọi thành viên dự án thấy chung; viewer tự tải lại mỗi 30 giây.

| Thao tác | Xem | Sửa / Quản lý |
|---|---|---|
| Xem ghi chú, view, cây thư mục | ✔ | ✔ |
| Thêm ghi chú, thêm view, trả lời ghi chú | ✔ | ✔ |
| Đánh dấu ghi chú Đã xử lý / Mở lại | ✔ | ✔ |
| Sửa / xoá ghi chú hoặc view của người khác | ✖ (chỉ của mình) | ✔ |
| Xếp lại cây thư mục (lưu lên NAS) | ✖ (chỉ thay đổi trên máy mình) | ✔ |

Con mắt bật/tắt thư mục là của riêng từng người, không lưu lên NAS. Ghi chú và view được gắn theo tập file đang mở (giống bản không tài khoản). Xoá dự án thì dữ liệu dùng chung của dự án cũng bị xoá.

Khi đăng xuất, mô hình đang mở được đóng lại để người đăng nhập sau không thấy.

## Chưa có

- Link mời qua email, nhật ký thao tác.
