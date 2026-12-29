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

### Qua Cloudflare Tunnel (cloudflared)

Nếu đã có tunnel: thêm một *Public Hostname* (vd. `ifc.ten-mien.com`) trỏ tới `http://<ip-nas>:8080`. Không cần Reverse Proxy của DSM.

Qua tunnel, mọi kết nối tới server đều đến từ `cloudflared`, nên server thấy mọi người dùng chung một IP. Để chống dò mật khẩu theo đúng người dùng, bật đọc IP thật trong compose:

```yaml
      IFC_TRUST_PROXY: "true"
      IFC_TRUSTED_PROXIES: "172.16.0.0/12"   # dải mạng Docker; hoặc đúng IP của cloudflared
```

- Tìm IP của `cloudflared`: đăng nhập một lần qua tên miền, rồi xem **Log** của container `ifc-viewer`. Dòng `đăng nhập` có `peer=…` là địa chỉ của `cloudflared`, còn `ip=…` là IP thật của người dùng.
- Khi đặt `IFC_TRUSTED_PROXIES`, chỉ kết nối từ các địa chỉ đó mới được tin header `CF-Connecting-IP`. Người trong mạng LAN vào thẳng `http://<ip-nas>:8080` vẫn bị tính theo IP thật của máy họ, không giả được IP.
- Cloudflare giới hạn mỗi request 100 MB: file IFC lớn hơn nên tải lên trong mạng LAN.

## 4. Cập nhật phiên bản mới

**Tự động (mặc định):** `docker-compose.yml` có sẵn container **Watchtower** (`ifc-viewer-watchtower`). Mỗi đêm lúc 3:00 nó kiểm tra `ghcr.io/hiepsitemple/ifc-viewer:stable`; có bản mới thì tải về, khởi động lại `ifc-viewer` với cấu hình cũ và xoá image cũ. Dữ liệu trong thư mục `data` (file IFC, tài khoản) không bị ảnh hưởng.

- Đổi giờ: sửa `WATCHTOWER_SCHEDULE` (6 trường: giây phút giờ ngày tháng thứ), ví dụ `"0 30 2 * * 0"` = 2:30 sáng Chủ nhật.
- Xem nó đã làm gì: **Container Manager → Container → ifc-viewer-watchtower → Log**.
- Watchtower chỉ cập nhật container có nhãn `com.centurylinklabs.watchtower.enable`, không động vào container khác trên NAS.
- Watchtower cần mount `/var/run/docker.sock`, tức là có quyền điều khiển Docker trên NAS. Đây là cách làm chuẩn của Watchtower; nếu không muốn cấp quyền này, xoá khối `watchtower:` trong compose và cập nhật tay như dưới.
- Sau khi Watchtower tạo lại container, Container Manager có thể báo project "khác với cấu hình"; vẫn chạy bình thường.

**Chỉ nhận bản bạn đã duyệt:** NAS dùng tag `:stable`, không phải `:latest`. Mỗi lần đẩy code lên, CI chỉ build `:latest` (bản thử), nên NAS không đổi gì. Khi đã thử bản mới và thấy ổn:

1. GitHub → repo → **Actions** → **Phát hành bản ổn định** → **Run workflow**.
2. Để trống ô *Commit* để phát hành bản mới nhất, hoặc nhập mã commit (ví dụ `c537fd5`) để phát hành đúng bản đó. Muốn quay lại bản cũ cũng làm như vậy với mã commit cũ.
3. Workflow chỉ gắn lại tag, không build lại, xong trong vài giây. Watchtower cài bản đó ở lần kiểm tra kế tiếp; muốn cài ngay thì cập nhật tay như dưới.

Cùng lúc đó, bản exe Windows của commit này được đăng lên release `desktop-stable` (lấy đúng file CI đã build, không build lại).

Làm được từ điện thoại qua app GitHub hoặc trình duyệt.

**Cập nhật tay:** **Container Manager → Project → ifc-viewer → Action → Build** (tải lại image `stable`), hoặc qua SSH:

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
