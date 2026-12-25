# Cài IFC Viewer trên Synology (DS218+, DSM 7.2)

Image Docker được GitHub Actions build sẵn và đăng ở `ghcr.io/hiepsitemple/ifc-viewer`, nên NAS chỉ cần tải về và chạy, không phải tự build.

## 1. Chuẩn bị

1. **Package Center** → cài **Container Manager**.
2. **File Station** → tạo thư mục `docker/ifc-viewer/data` trên `volume1`. Chép file `.ifc` vào đây (có thể chia thư mục con).
3. Tìm UID của tài khoản sở hữu thư mục, để container có quyền ghi khi tải file lên:
   - SSH vào NAS rồi chạy `id <tên-tài-khoản>`, ví dụ ra `uid=1026(admin) gid=100(users)`.
   - Hoặc cấp quyền **Read/Write** cho nhóm `users` trên thư mục `data` trong **File Station → Properties → Permission**, rồi giữ `user: "1026:100"`.

## 2. Tạo Project

1. **Container Manager → Project → Create**.
2. Tên: `ifc-viewer`. Đường dẫn: `/volume1/docker/ifc-viewer`.
3. Nguồn: **Create docker-compose.yml**, dán nội dung file [`docker-compose.yml`](../docker-compose.yml).
4. Sửa nếu cần:
   - `user:` theo UID:GID ở bước 1.3
   - `IFC_AUTH_TOKEN:` đặt một chuỗi dài, ngẫu nhiên nếu mở ra internet
   - hoặc dùng tài khoản: đặt `IFC_ADMIN_USER` và `IFC_ADMIN_PASSWORD` (xem [tai-khoan.md](tai-khoan.md))
   - cổng `8080` nếu đã có dịch vụ khác dùng
5. **Next → Done**. Container chạy, trạng thái chuyển sang *healthy* sau vài giây.

Mở `http://<ip-nas>:8080`. Viewer tự kết nối với NAS; danh sách file nằm ở tab **NAS** bên trái.

## 3. Truy cập từ ngoài (HTTPS)

Không nên mở thẳng cổng 8080 ra internet. Dùng Reverse Proxy của DSM:

1. **Control Panel → Login Portal → Advanced → Reverse Proxy → Create**
2. Nguồn: `HTTPS`, hostname `ifc.ten-mien-cua-ban.com`, cổng `443`
3. Đích: `HTTP`, `localhost`, cổng `8080`
4. **Control Panel → Security → Certificate**: gán chứng chỉ Let's Encrypt cho hostname trên
5. Bật tài khoản (`IFC_ADMIN_USER` / `IFC_ADMIN_PASSWORD`) hoặc đặt `IFC_AUTH_TOKEN` trong compose. Qua HTTPS, cookie đăng nhập tự được đánh dấu `Secure`

> Tải file IFC lớn lên qua Reverse Proxy: DSM mặc định không giới hạn kích thước body, nhưng nếu gặp lỗi 413 thì kiểm tra lại cấu hình proxy.

## 4. Cập nhật phiên bản mới

**Container Manager → Project → ifc-viewer → Action → Build** (tải lại image `latest`), hoặc qua SSH:

```bash
cd /volume1/docker/ifc-viewer
sudo docker compose pull && sudo docker compose up -d
```

## 5. Tài nguyên sử dụng

| | |
|---|---|
| Image | ~22 MB (phần lớn là web app WASM; server chỉ vài MB) |
| RAM khi chạy | ~1,5 MB lúc rảnh (giới hạn 128 MB trong compose) |
| CPU | gần như 0 khi rảnh; việc parse IFC chạy trên máy người xem |

## Xử lý sự cố

| Triệu chứng | Cách xử lý |
|---|---|
| Upload báo lỗi quyền (500) | Sai `user:`, hoặc thư mục `data` không cho UID đó ghi |
| Tab NAS báo 401 | Chưa nhập token, hoặc token sai |
| Container không lên, log báo `IFC_DATA_DIR không tồn tại` | Đường dẫn volume sai |
| Kéo image báo `denied` | Gói trên GHCR đang ở chế độ private: vào GitHub → Packages → ifc-viewer → Package settings → đổi sang Public |
