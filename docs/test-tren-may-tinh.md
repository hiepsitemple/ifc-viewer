# Chạy thử IFC Viewer bằng Docker trên máy tính (Windows)

Dùng cùng image và cùng cấu hình với bản cài trên NAS, nên nếu chạy được ở đây thì lên NAS chỉ cần đổi đường dẫn thư mục.

## 1. Bật Docker Desktop

Mở **Docker Desktop** từ Start menu và đợi biểu tượng cá voi ở khay hệ thống báo *Engine running*. Kiểm tra trong PowerShell:

```powershell
docker version
```

Lệnh in ra cả phần `Client` lẫn `Server` là được.

## 2. Tạo thư mục và file cấu hình

```powershell
mkdir C:\ifc-viewer\data
cd C:\ifc-viewer
```

Tải file compose dành cho máy tính về thư mục này:

```powershell
curl.exe -L -o docker-compose.yml https://raw.githubusercontent.com/hiepsitemple/ifc-viewer/main/docker-compose.local.yml
```

Chép vài file `.ifc` vào `C:\ifc-viewer\data`. Có thể tạo thư mục con, viewer sẽ hiện đủ. Có thể lấy file mẫu:

```powershell
curl.exe -L -o data\nha-mau-2-tang.ifc https://raw.githubusercontent.com/hiepsitemple/ifc-viewer/main/tests/fixtures/nha-mau-2-tang.ifc
```

## 3. Chạy

```powershell
docker compose up -d
```

Lần đầu Docker tải image (~22 MB). Kiểm tra trạng thái:

```powershell
docker compose ps
```

Cột `STATUS` hiện `Up … (healthy)` là server đã sẵn sàng.

Mở trình duyệt (Chrome hoặc Edge): **http://localhost:8080**

## 4. Những gì nên thử

| Thử | Kết quả mong đợi |
|---|---|
| Tab **📁 Directory** bên trái | Thấy danh sách file trong `C:\ifc-viewer\data` (hoặc của dự án) |
| Bấm 👁 cạnh một file | Mô hình hiện ra, cây cấu trúc bên trái có tên tầng |
| Click vào một cấu kiện | Bảng **Thuộc tính** bên phải hiện Pset, Qto |
| **📥 Import file IFC** (trong tab NAS / Dự án) | File xuất hiện trong `C:\ifc-viewer\data` (hoặc thư mục dự án) và mở luôn |
| **Mặt cắt** → Mặt phẳng → bấm tên tầng | Thấy mặt bằng của tầng đó |
| Mở thẳng `http://localhost:8080/?file=nha-mau-2-tang.ifc` | Tự mở file đó |
| Thử bằng file IFC thật của bạn | Ghi lại file nào lỗi, hiển thị sai, hoặc mở chậm |

**Thử từ máy khác trong mạng LAN** (điện thoại, laptop): mở `http://<IP-máy-bàn>:8080`. Xem IP bằng lệnh `ipconfig`. Nếu không vào được, Windows Firewall đang chặn cổng 8080; cho phép Docker Desktop trong hộp thoại tường lửa hoặc bỏ qua bước này.

## 5. Thử chế độ có mật khẩu (token)

Sửa `docker-compose.yml`, đặt ví dụ `IFC_AUTH_TOKEN: "abc123"`, rồi chạy lại:

```powershell
docker compose up -d
```

Mở lại viewer: tab NAS báo lỗi 401 cho tới khi nhập `abc123` vào ô **Token** và bấm **Kết nối / làm mới**. Link chia sẻ kèm token: `http://localhost:8080/?file=nha-mau-2-tang.ifc&token=abc123`.

## 6. Thử tài khoản và dự án

Sửa `docker-compose.yml`, đặt `IFC_ADMIN_USER: "admin"` và `IFC_ADMIN_PASSWORD:` một mật khẩu ≥ 8 ký tự do bạn tự chọn, rồi chạy lại `docker compose up -d`. Mở viewer, đăng nhập bằng tài khoản đó, bấm **⚙ Quản trị** trong tab **Dự án** để tạo thêm tài khoản và nhóm. Chi tiết: [tai-khoan.md](tai-khoan.md).

## 7. Xem log, dừng, gỡ

```powershell
docker compose logs -f      # xem log (Ctrl+C để thoát)
docker compose down         # dừng và xoá container (file IFC vẫn còn)
docker compose pull         # tải bản image mới nhất, sau đó up -d lại
```

## Xử lý sự cố

| Triệu chứng | Cách xử lý |
|---|---|
| `port is already allocated` | Cổng 8080 đã bị dùng: đổi `"8080:8080"` thành `"8081:8080"` rồi mở `http://localhost:8081` |
| `failed to connect to the docker API` | Docker Desktop chưa chạy xong, đợi thêm rồi thử lại |
| Tab NAS trống | Kiểm tra file nằm đúng trong `C:\ifc-viewer\data` và đuôi là `.ifc` |
| Trang trắng hoặc báo lỗi GPU | Dùng Chrome hoặc Edge bản mới; trình duyệt cần WebGPU hoặc WebGL2 |

## Lên NAS

Khi đã ổn, làm theo [synology.md](synology.md). Khác biệt duy nhất: thư mục dữ liệu là `/volume1/docker/ifc-viewer/data` thay vì `./data`, và dùng file [`docker-compose.yml`](../docker-compose.yml).
