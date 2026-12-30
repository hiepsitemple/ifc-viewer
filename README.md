# IFC Viewer

Trình xem file **IFC** (IFC2x3, IFC4) mã nguồn mở, viết bằng Rust. Một codebase chạy được:

- **Desktop**: Windows, macOS, Linux (wgpu: Vulkan / DX12 / Metal / OpenGL)
- **Trình duyệt**: WebAssembly (WebGPU, tự lùi về WebGL2)
- **NAS** (Synology DS218+ …): server Axum vài MB RAM phục vụ web app và kho file `.ifc`

Việc parse và dựng hình chạy ở **máy người xem**, nên NAS chỉ phục vụ file tĩnh và không tốn CPU.

## Tính năng (MVP)

| Tính năng | Ghi chú |
|---|---|
| Mở file `.ifc` | Nút "Mở file", kéo thả, tham số dòng lệnh, `?file=` trên web, hoặc từ NAS |
| Điều hướng 3D | Chuột phải kéo: xoay · Chuột giữa hoặc Shift + kéo: dời · Lăn: zoom về con trỏ · `F`: vừa khung |
| Cây cấu trúc | Project → Site → Building → Storey → phần tử (nhóm theo loại) |
| Chọn đối tượng | Click trong khung 3D (raycast) hoặc trên cây; xem thuộc tính, Pset, Qto, thuộc tính kế thừa từ Type. **Chọn nhiều**: giữ Ctrl + bấm, hoặc kéo chuột trái quét vùng (trái → phải: phần tử nằm trọn trong khung; phải → trái: chạm khung là chọn, giống AutoCAD) |
| Ẩn/hiện | Theo tầng, theo loại IFC, từng phần tử (`H`), cô lập (`I`), hiện lại tất cả (`Shift+H`) |
| Mặt cắt | Mặt phẳng X/Y/Z, hộp cắt, hoặc công cụ ✂ **Kéo cắt**: bấm lên một bề mặt để đặt mặt cắt tại đó; kéo tay nắm tròn trong khung 3D để dịch |
| Lỗ mở | Cửa đi, cửa sổ được khoét vào tường (CSG) |
| NAS | File của dự án hiện trong tab Directory (bấm 👁 để nạp), 📥 Import file lên NAS (có thể tắt); xác thực bằng token, hoặc bằng tài khoản |
| ViewCube | Khối lập phương góc trên phải khung 3D (kiểu AutoCAD): bấm mặt / cạnh / góc để nhìn theo hướng đó, kéo để xoay, 🏠 về góc nhìn mặc định; vòng la bàn B/N/Đ/T |
| Tài khoản, dự án, nhóm | Màn hình đăng nhập có logo → danh sách dự án (thẻ) → mở dự án; 📥 Import file IFC vào dự án (tải lên NAS và mở luôn); đăng nhập; file quản lý theo dự án cá nhân hoặc dự án của nhóm; chỉ thành viên dự án (từng người hoặc cả nhóm) mới thấy dự án, Quản lý dự án tự thêm / bỏ thành viên; quyền Xem / Sửa / Quản lý; admin tạo tài khoản và nhóm (quản trị hệ thống); mọi người tự đổi mật khẩu. Xem [docs/tai-khoan.md](docs/tai-khoan.md) |
| Xuất Excel | Chọn phạm vi (đang hiển thị / tất cả / đang chọn) và tự chọn cột: thuộc tính cơ bản và từng thuộc tính trong Property Set / Quantity. Vẫn xuất được JSON |
| Menu chuột phải | Chỉ hiện / ẩn / phóng tới phần tử, theo loại hoặc tầng, cắt tại mặt, hộp cắt quanh phần tử, sao chép GlobalId, xuất Excel |
| View đã lưu | Tab "📷 View đã lưu" ở bảng trái, ảnh thu nhỏ; lưu camera, mặt cắt và trạng thái ẩn/hiện; lưu theo tập file đang mở |
| Xem nhiều file (Directory) | File của dự án hiện sẵn (bấm 👁 để nạp); kéo thả thêm file .ifc từ máy vào cửa sổ để xem chung một khung. Thư mục lồng nhau (riêng cho từng dự án, được nhớ); kéo file / thư mục thả vào bất kỳ đâu trong vùng của thư mục khác để xếp lại; con mắt bật/tắt từng file hoặc cả thư mục; chuột phải: đổi tên, unload / nạp, xoá; bấm tên file để chọn toàn bộ cấu kiện của file, Ctrl + bấm để chọn nhiều file |
| Màu hiển thị, trong suốt | Bảng chọn màu kèm thanh kéo **Trong suốt 0–100 %**, theo file / thư mục (chuột phải trong Directory → 🎨 Màu hiển thị), theo loại IFC (🎨 trong tab Bộ lọc) hoặc theo phần tử (chuột phải trong khung 3D); ưu tiên phần tử > loại > file. Chuột phải còn có "Làm trong suốt phần tử này / mọi thứ trừ phần tử này"; bấm xuyên qua phần trong suốt từ 50 % |
| Đo | 📏 Đo: khoảng cách 2 điểm, điểm → mặt phẳng, điểm → đường thẳng (cạnh), cao độ điểm; bắt điểm vào đỉnh / trung điểm / cạnh / mặt; rê chuột lên nhãn để xoá |
| Lọc theo thuộc tính | Tab Bộ lọc: chọn thuộc tính bất kỳ (Tên, Tag, Type, Tầng, Pset, Quantity, Vật liệu / Profile từ IfcMaterial…), tick giá trị hoặc gõ chữ cần chứa, nhiều điều kiện VÀ; chỉ hiện / ẩn / tô màu / làm trong suốt phần còn lại |
| Ghi chú | Chuột phải lên cấu kiện → 📝 Thêm ghi chú: chọn thuộc tính để ghi hoặc tự gõ; nhãn có mũi tên chỉ vào cấu kiện, kéo để dời, bấm đúp để sửa; tab 📝 Ghi chú để xem danh sách; lưu theo tập file. Khi bật tài khoản: ghi chú dùng chung với cả dự án, có người viết, thời gian, trạng thái Đang mở / Đã xử lý và trả lời |
| Dùng chung trong dự án | Khi bật tài khoản, ghi chú, view đã lưu và cây thư mục Directory lưu trên NAS theo dự án; mọi thành viên thấy chung (tự tải lại mỗi 30 giây). Con mắt bật/tắt thư mục vẫn riêng từng người |
| Tô màu theo thuộc tính | Tab Bộ lọc → 🎨 Tô màu theo thuộc tính: chọn thuộc tính (Phase, Profile, Vật liệu, Tầng, Pset…), mỗi giá trị một màu (đổi tay được), kèm bảng chú thích ở góc khung nhìn. Thuộc tính dạng số (chiều dài, khối lượng…) tô theo dải màu xanh → đỏ |
| Thống kê khối lượng | 📋 Phân tích → 🏗 Thống kê khối lượng: chiều dài, thể tích, khối lượng (kg) theo nhóm vật liệu Thép / Bê tông / Gỗ / Khác, nhóm tiếp theo Profile, Vật liệu, Loại IFC, Tầng, Type, Tên hoặc Tag; phạm vi đang hiện / tất cả / đang chọn. Ưu tiên quantity trong file (NetVolume, NetWeight, Length; tự nhận file ghi mm), thiếu thì tính từ hình học và tỷ trọng (≈). Bấm một dòng để chọn và phóng tới; xuất Excel 2 sheet Tổng hợp + Chi tiết |
| Kiểm tra va chạm | 📋 Phân tích → 💥 Kiểm tra va chạm: chọn nhóm A, B (tất cả, một thư mục gồm thư mục con, hoặc một file), dung sai (mặc định 10 mm, chồng mỏng hơn thì bỏ qua). Phát hiện mặt cắt nhau và khối nằm trọn trong khối khác; mặc định bỏ qua bu lông, phụ kiện. Bấm một dòng để chọn cả hai cấu kiện và phóng tới, 📝 để tạo ghi chú tại chỗ va chạm |
| So sánh phiên bản | Nạp cả hai file, chuột phải lên bản cũ trong Directory → ⚖ So sánh → chọn bản mới. Ghép cấu kiện theo GlobalId: xanh lá = thêm, đỏ = bị xoá, vàng cam = đã sửa (loại, tên, Tag, Type, tầng, Pset/Quantity, vị trí / kích thước lệch > 2 mm), xám mờ = không đổi. Cửa sổ kết quả liệt kê từng cấu kiện kèm thay đổi, bấm để phóng tới |
| Công trường | Tab 🏗 Công trường: đánh dấu cấu kiện (hoặc cả cụm) **Đã chế tạo / Đã giao / Đã lắp** theo ngày (người Sửa trở lên, cũng có trong menu chuột phải), thanh tiến độ, tô màu theo trạng thái. **Mô phỏng 4D**: thanh trượt và nút chạy theo ngày đã đánh dấu; cấu kiện chưa tới giai đoạn nào được làm mờ hoặc ẩn |
| Link xem chỉ đọc | Tab Dự án → 🔗 Link xem chỉ đọc (người Quản lý): tạo link có hạn 1–365 ngày cho chủ đầu tư, kiến trúc sư… xem mô hình, view, ghi chú, tiến độ mà không cần tài khoản; thu hồi bất cứ lúc nào |
| API cho script | Token API chỉ đọc (cửa sổ Tài khoản) để Python, Excel đọc danh sách file, bảng thuộc tính / khối lượng (do viewer gửi lên khi mở file) và trạng thái lắp dựng. Xem [docs/api.md](docs/api.md) |
| Dashboard công ty | Trang `/dashboard` cho TV qua Raspberry Pi: chạy lần lượt các dự án, view đổi mỗi 2 phút, thời tiết công trường, dải ảnh công trường (tab 🖼 Ảnh của dự án), ghi chú; điều khiển bằng remote TV. Xem [docs/dashboard.md](docs/dashboard.md) |
| Máy tính bảng / điện thoại | Một ngón kéo: xoay · hai ngón: chụm để zoom, kéo để dời · chạm: chọn · chạm giữ: menu. Phát hiện màn hình cảm ứng thì nút to hơn; màn hình hẹp thì gập bảng bên |
| Lịch sử phiên bản | Import đè file cùng tên: server giữ bản cũ trong thư mục ẩn `.versions` của dự án (tối đa 10 bản mỗi file). Chuột phải lên file trong Directory → 🕘 Lịch sử phiên bản: ⚖ So sánh bản cũ với bản hiện tại, hoặc ↺ Khôi phục (người có quyền Sửa; bản đang dùng được giữ lại trong lịch sử) |

## Bản desktop Windows và chế độ offline

Tải `ifc-viewer-windows-x64.zip` ở release [desktop-stable](https://github.com/hiepsitemple/ifc-viewer/releases/tag/desktop-stable) (bản ổn định, chỉ đổi khi chạy workflow **Phát hành bản ổn định**), giải nén rồi chạy `ifc-viewer.exe`, không cần cài. Bản `desktop-latest` là bản thử, build lại ở mỗi lần đẩy code.

Bản desktop mở ra trang đăng nhập; người dùng chọn đăng nhập (hoặc tạo tài khoản) hay *mở file IFC trên máy, không đăng nhập*. Địa chỉ server của dịch vụ được gắn lúc build: `IFC_VIEWER_SERVER=https://ten-mien-cua-ban cargo build --release -p viewer-app` (mặc định `http://localhost:8080`; đặt biến này lúc chạy để đổi tạm). Tài khoản có thể tạo dự án **chỉ trong máy** (không lên server, dùng offline).

Bản desktop có kho dữ liệu riêng trong máy (`%LOCALAPPDATA%\IFC Viewer\data`, đổi được bằng biến `IFC_VIEWER_DATA`):

- **File mở từ ổ đĩa** được chép vào kho. Xoá hay dời file gốc thì mô hình vẫn còn trong tab Directory và tự mở lại ở lần chạy sau. Xoá file khỏi Directory thì bản chép trong kho cũng bị xoá.
- **File của dự án trên NAS** được giữ một bản trong máy mỗi khi mở. Lần sau, nếu file trên NAS chưa đổi (cùng kích thước và ngày sửa) thì mở thẳng bản trong máy, không tải lại.
- **Ghim offline**: tab Dự án → 💾 Bản trong máy → *Luôn giữ bản mới nhất của mọi file trong máy*: tải về mọi file của dự án và cập nhật khi NAS có bản mới.
- **Không có mạng**: app nhớ lần đăng nhập gần nhất, vẫn vào được danh sách dự án (dự án có bản trong máy có dấu ổ đĩa xanh) và mở các file đã có trong máy. Import lúc offline được giữ trong máy và tự tải lên NAS khi kết nối lại (nếu trên NAS chưa có file cùng tên).
- Đăng xuất thì app quên tài khoản nên không mở offline được nữa. Bị gỡ khỏi dự án, hoặc người khác đăng nhập trên cùng máy, thì bản trong máy của các dự án đó bị xoá ở lần kết nối tiếp theo. Nên bật BitLocker nếu laptop chứa mô hình nhạy cảm.
- **Ghi chú, view và cây thư mục dùng chung** của dự án cũng được giữ bản trong máy: offline vẫn xem được, thêm / sửa / xoá được. Các thay đổi lúc offline xếp hàng chờ và tự gửi lên NAS khi kết nối lại (tab Dự án hiện số thay đổi đang chờ). Chưa trả lời được ghi chú vừa tạo lúc offline cho tới khi nó được gửi lên NAS.

## Cấu trúc

```
crates/
├── api-types      # Kiểu dữ liệu chung giữa server và client (JSON)
├── ifc-core       # Parse IFC, cây không gian, thuộc tính, dựng mesh (dùng ifc-lite)
├── viewer-engine  # Renderer wgpu, camera, picking, mặt cắt, UI egui, plugin
├── viewer-app     # Điểm vào desktop + web (index.html cho trunk)
├── server         # Server Axum cho NAS: web tĩnh + API file
└── ifc-cli        # Công cụ dòng lệnh: info / tree / json / check
tests/fixtures/    # File IFC mẫu (nhà 2 tầng) + script Python sinh ra nó
```

## Build và chạy

Cần Rust ≥ 1.88 (`rust-toolchain.toml` tự chọn bản stable và thêm target wasm32).

```bash
# Desktop
cargo run -p viewer-app --release -- tests/fixtures/nha-mau-2-tang.ifc

# Công cụ dòng lệnh
cargo run -p ifc-cli -- info tests/fixtures/nha-mau-2-tang.ifc

# Web (cần trunk: cargo install trunk)
cd crates/viewer-app && trunk build --release   # kết quả ở crates/viewer-app/dist

# Server (phục vụ web đã build + thư mục chứa file IFC)
IFC_DATA_DIR=./data IFC_WEB_DIR=crates/viewer-app/dist cargo run -p server --release
# Mở http://localhost:8080
```

## Cấu hình server (biến môi trường)

| Biến | Mặc định | Ý nghĩa |
|---|---|---|
| `IFC_DATA_DIR` | `/data` | Thư mục chứa file `.ifc` |
| `IFC_WEB_DIR` | `/web` | Thư mục web app đã build |
| `IFC_BIND` / `IFC_PORT` | `0.0.0.0` / `8080` | Địa chỉ lắng nghe |
| `IFC_AUTH_TOKEN` | *(trống)* | Đặt giá trị thì API yêu cầu `Authorization: Bearer …` hoặc `?token=` |
| `IFC_ADMIN_USER` / `IFC_ADMIN_PASSWORD` | *(trống)* | Bật tài khoản; tạo admin này ở lần chạy đầu (mật khẩu ≥ 8 ký tự) |
| `IFC_ALLOW_SIGNUP` | `false` | Cho người dùng tự tạo tài khoản miễn phí trên trang đăng nhập |
| `IFC_SIGNUPS_PER_HOUR` | `10` | Số tài khoản một IP được tự tạo mỗi giờ (chống spam) |
| `IFC_TRUST_PROXY` | `false` | Server nằm sau Cloudflare Tunnel / reverse proxy: đọc IP thật của người dùng từ `CF-Connecting-IP` (rồi `X-Forwarded-For`). Chỉ bật khi có proxy, nếu không ai cũng giả được IP |
| `IFC_TRUSTED_PROXIES` | *(trống)* | Chỉ tin header IP khi kết nối đến từ các IP / dải CIDR này, cách nhau dấu phẩy (vd. IP của `cloudflared`). Trống = tin mọi kết nối khi đã bật `IFC_TRUST_PROXY` |
| `IFC_FREE_PROJECTS` | `5` | Số dự án tối đa của tài khoản miễn phí (tính cả dự án trên server lẫn dự án chỉ trong máy) |
| `IFC_STRIPE_PAYMENT_LINK` | *(trống)* | Link thanh toán Stripe (Payment Link) cho nút *Nâng cấp Pro* |
| `IFC_STRIPE_WEBHOOK_SECRET` | *(trống)* | Khoá ký webhook Stripe (`whsec_…`) để tự bật / tắt Pro |

Chống dò mật khẩu: đăng nhập sai 5 lần trong 15 phút thì cặp *IP + tên đăng nhập* đó bị chặn 15 phút (người khác cùng văn phòng vẫn vào được). Thêm hai ngưỡng rộng hơn: 100 lần sai / IP và 50 lần sai / tên đăng nhập trên mọi IP.
| `IFC_ENABLE_UPLOAD` | `true` | Cho phép tải file lên |
| `IFC_MAX_UPLOAD_MB` | `2048` | Giới hạn kích thước file tải lên |
| `IFC_WORKERS` | `2` | Số luồng tokio (DS218+ có 2 nhân) |

API: `GET /api/info`, `GET /api/files`, `GET /api/files/{path}` (hỗ trợ Range), `PUT /api/files/{path}[?overwrite=true]`.
Khi bật tài khoản thêm: `/api/auth/{login,logout,me,password}`, `/api/projects[/{id}[/files[/{path}]]]`, `/api/admin/{users,teams}` (xem `crates/api-types`).

Nếu mở ra internet, nên đặt `IFC_AUTH_TOKEN` và dùng Reverse Proxy của DSM để có HTTPS.

### Gói Free / Pro, công ty và licence

- **Không đăng nhập:** chỉ mở và xem file IFC trên máy; không lưu dự án, file hay ghi chú ở đâu cả.
- **Free** (tự tạo nếu bật `IFC_ALLOW_SIGNUP`, hoặc admin tạo):
  - tạo tối đa `IFC_FREE_PROJECTS` dự án (cộng cả dự án trên server và dự án *chỉ trong máy* của bản desktop);
  - đủ tính năng trong `IFC_FREE_PROJECTS` dự án **tham gia sớm nhất** (tự tạo hoặc được mời). Các dự án sau đó chỉ **xem và tải xuống**: không tải lên, xoá, sửa, ghi chú hay đánh dấu lắp dựng.
- **Pro:** không giới hạn. Có hai cách:
  - **Licence của công ty:** admin hệ thống tạo công ty và đặt số licence trong *Quản trị hệ thống → Công ty*. Quản trị công ty (nút 🏢 trên trang danh sách dự án) tự thêm người, gán / gỡ licence Pro và tạo nhóm. Licence chỉ do công ty của chính người đó gán.
  - **Pro cá nhân:** admin bật trong *Quản trị hệ thống → Người dùng*, hoặc người dùng tự trả qua Stripe.
- **Mời người công ty khác:** Quản lý dự án gõ tên đăng nhập của họ trong *Thành viên dự án*. Quyền thực tế = quyền được cấp, nhưng người không có Pro chỉ còn *Xem* ở dự án thứ 6 trở đi.
- **Tải file xuống:** mặc định ai xem được thì tải được; Quản lý dự án tắt được cho từng người / nhóm. Đây không phải khoá cứng: app vẫn phải nhận file để hiển thị, nên lựa chọn này chặn lệnh *Tải file IFC xuống* trong app và việc tải file bằng token API.
- **Admin hệ thống** (nhà cung cấp) không tự động thấy dự án của công ty.
- **Thanh toán online qua Stripe** (Pro cá nhân):
  1. Tạo một *Payment Link* (gói tháng hoặc năm) trong Stripe, đặt vào `IFC_STRIPE_PAYMENT_LINK`. App mở link này kèm `client_reference_id` = mã người dùng.
  2. Tạo webhook trỏ tới `https://<tên-miền>/api/billing/stripe-webhook` với hai sự kiện `checkout.session.completed` và `customer.subscription.deleted`, đặt khoá ký vào `IFC_STRIPE_WEBHOOK_SECRET`.
  3. Thanh toán xong thì tài khoản thành Pro; huỷ gói thì về Free. Server phải chạy HTTPS và Stripe phải gọi tới được.
- **Nâng cấp từ bản cũ:** mỗi nhóm cũ thành một công ty cùng tên; thành viên nhóm được licence Pro, người quản lý nhóm thành quản trị công ty.

### Quyền theo thư mục

- Quản lý dự án bấm phải vào một thư mục trong tab Directory (hoặc thư mục gốc mang tên dự án) → **Quyền truy cập…**, rồi đặt cho từng người / nhóm: *Kế thừa*, *Không thấy*, *Xem* hoặc *Sửa*.
- Không đặt riêng thì kế thừa thư mục cha; ở thư mục gốc thì theo quyền trong dự án. Thư mục có quyền đặt riêng có biểu tượng khoá. Quản lý dự án luôn thấy và sửa hết.
- Ví dụ thầu phụ kết cấu: *Không thấy* ở thư mục gốc, *Sửa* ở thư mục STR.
- Server tự kiểm tra ở mọi chỗ: danh sách file, tải xuống, tải lên (file mới vào thư mục đích), xoá, lịch sử phiên bản, cây thư mục, ghi chú và view gắn với file bị ẩn, bảng dữ liệu cho API. Người không có quyền không nhận được dữ liệu, không chỉ bị ẩn trên giao diện.
- Người không có Pro vẫn chỉ *Xem* ở dự án thứ 6 trở đi, dù được đặt *Sửa*.
- Chưa lọc theo thư mục: đánh dấu lắp dựng (tab Công trường) và link xem chỉ đọc (theo quyền của dự án).

## Docker / NAS

Image `ghcr.io/hiepsitemple/ifc-viewer:latest` (linux/amd64, khoảng 22 MB, trong đó phần lớn là web app WASM) được GitHub Actions tự build mỗi khi đẩy code lên `main`. NAS nên dùng `:stable`: tag này chỉ đổi khi bạn chạy workflow **Phát hành bản ổn định** (xem [docs/synology.md](docs/synology.md)).

```bash
docker run -d -p 8080:8080 -v /duong/dan/ifc:/data ghcr.io/hiepsitemple/ifc-viewer:latest
```

Chạy thử trên máy tính trước: [docs/test-tren-may-tinh.md](docs/test-tren-may-tinh.md) (dùng [`docker-compose.local.yml`](docker-compose.local.yml)).

Trên Synology: dùng [`docker-compose.yml`](docker-compose.yml) và làm theo [docs/synology.md](docs/synology.md).

Tự build image:

```bash
docker build -t ifc-viewer .
```

Dockerfile có 3 stage: build web WASM bằng trunk + wasm-opt rồi nén sẵn brotli/gzip; build server static musl (`x86-64-v2`, không dùng AVX); image cuối `FROM scratch` chỉ gồm 1 binary và thư mục web. Có sẵn `HEALTHCHECK` (`ifc-server healthcheck`).

## Giấy phép

Mã nguồn dự án: **MIT OR Apache-2.0**.

Dự án dùng thư viện [`ifc-lite`](https://github.com/LTplus-AG/ifc-lite) (`ifc-lite-core`, `ifc-lite-geometry`) theo giấy phép **MPL-2.0**. Các crate này được dùng nguyên bản qua crates.io, không sửa đổi.

Font giao diện [Inter](https://github.com/rsms/inter) (`crates/viewer-engine/assets/fonts/Inter.ttf`) theo giấy phép **SIL Open Font License 1.1**, xem `crates/viewer-engine/assets/fonts/OFL-Inter.txt`.
Font tiếng Nhật [M PLUS 1p](https://github.com/google/fonts/tree/main/ofl/mplus1p) (`crates/viewer-engine/assets/fonts/MPLUS1p-Regular.ttf`) theo giấy phép **SIL Open Font License 1.1**, xem `crates/viewer-engine/assets/fonts/OFL-MPLUS1p.txt`. Bản web chỉ tải font này khi người dùng chọn tiếng Nhật.
Biểu tượng giao diện [Phosphor Icons](https://phosphoricons.com) (bản Fill, qua crate `egui-phosphor`) theo giấy phép **MIT**, xem `crates/viewer-engine/assets/fonts/LICENSE-Phosphor.txt`. File `Phosphor-Fill-icons.ttf` là bản đã bỏ ánh xạ chữ cái ASCII để đặt trước font Inter.

### Ngôn ngữ giao diện

Mặc định tiếng Anh; chọn English, Tiếng Việt, Français, Español, 日本語, Русский ở trang đăng nhập, thanh trạng thái hoặc 👤 Tài khoản → Tuỳ chỉnh (lưu trên máy). Chuỗi trong code viết bằng tiếng Việt và bọc bằng `tr("…")` / `trf!("…", …)`; bản dịch nằm trong `crates/viewer-engine/i18n.tsv`. Test `i18n::tests::every_string_is_translated` báo lỗi khi thêm chuỗi mới mà chưa dịch đủ 5 ngôn ngữ.
