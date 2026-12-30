# Dashboard công ty trên màn hình (Raspberry Pi)

Trang `/dashboard` hiện các dự án của công ty lên một màn hình (TV phòng họp, sảnh, văn phòng công trường) và tự chạy lần lượt từng dự án:

| Khung | Nội dung |
|---|---|
| Tên dự án | Tên dự án, không đánh số |
| Ngày giờ | Đồng hồ và ngày, theo ngôn ngữ của trình duyệt |
| Ảnh lớn | Các view đã lưu của dự án, **2 phút đổi một view**. Hết view thì sang dự án tiếp theo |
| Thời tiết | Thời tiết hiện tại và 3 ngày tới tại vị trí công trường (Open-Meteo, không cần tài khoản) |
| Chi phí máy móc và nhân lực | Để trống, sẽ nối với web báo cáo sau |
| Ảnh công trường | 3 ảnh từ tab **Ảnh** của dự án, trượt ngang từng ảnh một, 8 giây một lần |
| Ghi chú | Ghi chú dashboard của dự án |

Dữ liệu được tải lại mỗi 5 phút: view, ảnh và ghi chú mới tự hiện, không cần khởi động lại.

## 1. Chuẩn bị trong IFC Viewer

1. **Bật dự án lên dashboard.** Quản lý dự án mở dự án → tab **Project** → mục **📺 Dashboard công ty**:
   - tick **Hiện dự án này trên dashboard**;
   - **Vị trí công trường (thời tiết)**: tên thành phố (`Reims`) hoặc toạ độ `vĩ độ, kinh độ` (`48.84, 2.58`). Toạ độ chính xác hơn khi tên thành phố bị trùng;
   - **Ghi chú trên dashboard**: vài dòng hiện ở khung Ghi chú;
   - bấm **Lưu**.

   Chỉ dự án của **nhóm thuộc công ty**, hoặc dự án cá nhân của thành viên công ty, mới hiện được.
2. **Ảnh lớn cho view.** Mỗi lần lưu view (hoặc *Cập nhật theo view hiện tại*), app chụp thêm một ảnh 1600×900 cho dashboard. View lưu **trước bản này** chỉ có ảnh nhỏ nên sẽ hiện mờ: mở view đó, chuột phải → **Cập nhật theo view hiện tại** để có ảnh nét.
3. **Ảnh công trường.** Tab **🖼 Ảnh** của dự án → **📤 Tải ảnh lên…**, chọn nhiều ảnh một lúc (máy tính hoặc điện thoại qua trình duyệt). Ảnh được xoay đúng chiều, thu về tối đa 2560 px trước khi gửi lên server. Người có quyền Sửa mới tải lên và xoá được.
4. **Tạo link dashboard.** Quản trị công ty mở cửa sổ **Công ty** → mục **📺 Dashboard công ty** → đặt tên (ví dụ `TV phòng họp`) → **➕ Tạo link** → **📋 Chép link**. Link có dạng:

   ```
   https://ifc.illumi9.org/dashboard#<mã 40 ký tự>
   ```

   Ai có link này đều xem được dashboard mà không cần đăng nhập, nên chỉ đặt trên màn hình của công ty. Bấm 🗑 (**Thu hồi link**) để vô hiệu link ngay lập tức. Mỗi màn hình nên có link riêng để thu hồi riêng.

Thêm `&lang=fr` (hoặc `vi`, `en`, `es`, `ja`, `ru`) sau mã để đặt ngôn ngữ, ví dụ `…/dashboard#<mã>&lang=fr`.

## 2. Cài Raspberry Pi

Nên dùng Raspberry Pi 4 hoặc 5, 2 GB RAM trở lên, nối màn hình qua HDMI.

1. Dùng **Raspberry Pi Imager** cài **Raspberry Pi OS (64-bit)** bản có giao diện (Desktop). Trong phần cài đặt của Imager, đặt sẵn Wi‑Fi, tên người dùng và bật SSH.
2. Khởi động Pi, mở Terminal và cập nhật:

   ```bash
   sudo apt update && sudo apt full-upgrade -y
   sudo apt install -y chromium unclutter
   ```

   Trên bản Raspberry Pi OS cũ, gói trình duyệt tên là `chromium-browser`.
3. **Không cho màn hình tắt:** `sudo raspi-config` → **Display Options** → **Screen Blanking** → **No**.
4. **Tự mở dashboard khi bật máy.** Tạo file `~/.config/autostart/dashboard.desktop`:

   ```ini
   [Desktop Entry]
   Type=Application
   Name=Dashboard
   Exec=sh -c 'sleep 10; chromium --kiosk --noerrdialogs --disable-infobars --incognito --check-for-update-interval=31536000 "https://ifc.illumi9.org/dashboard#<mã>"'
   ```

   Thay `<mã>` bằng mã của link. Nếu lệnh `chromium` không có, dùng `chromium-browser`. `--incognito` giúp Chromium không hiện thông báo khôi phục trang sau khi mất điện.
5. Khởi động lại: `sudo reboot`. Dashboard mở toàn màn hình, con trỏ chuột tự ẩn sau 3 giây không dùng.

Thoát chế độ kiosk: `Alt+F4`.

## 3. Điều khiển bằng remote TV

Dashboard điều khiển được bằng phím, nên dùng được với mọi remote gửi phím mũi tên:

| Phím | Tác dụng |
|---|---|
| ← → ↑ ↓ | Di chuyển khung được chọn (viền cam) |
| OK / Enter | Phóng to khung đang chọn. Bấm lại để thu nhỏ |
| ← → khi đang phóng to | View trước / sau (khung ảnh lớn), ảnh trước / sau (khung ảnh công trường) |
| Back / Esc | Thu nhỏ khung đang phóng to |
| Play/Pause hoặc phím cách | Tạm dừng / chạy tiếp việc tự đổi view |
| Channel +/− hoặc Page Up/Down | Dự án trước / sau |

Chuột hoặc màn hình cảm ứng cũng dùng được: bấm vào khung để phóng to, bấm ra ngoài để thu nhỏ.

**Cách nối remote với Pi:**

- **Remote của chính TV qua HDMI‑CEC (không cần mua thêm):** nhiều TV LG (SimpLink), Samsung (Anynet+), Sony (Bravia Sync) gửi phím remote sang thiết bị HDMI. Bật CEC trong cài đặt TV, rồi trên Pi:

  ```bash
  sudo apt install -y v4l-utils
  cec-ctl -d /dev/cec0 --playback -S
  ```

  Bấm phím mũi tên trên remote khi đang ở nguồn HDMI của Pi. Kernel của Raspberry Pi OS chuyển phím CEC thành phím bàn phím, nên dashboard nhận được ngay. Nếu không có phản hồi, kiểm tra TV đã bật CEC và thử cổng HDMI khác (Pi 4/5 dùng cổng HDMI0, gần nguồn điện).
- **Remote chuột bay (air mouse) USB:** loại có đầu thu USB và phím mũi tên / OK / Back (ví dụ remote G10, G20 bán kèm Android box). Cắm đầu thu vào Pi là dùng được, không cần cài gì.
- **Bàn phím không dây nhỏ** cũng dùng được.

Remote Google TV / Chromecast điều khiển thiết bị Google qua Bluetooth riêng, không ghép được với Pi.

## Giới hạn hiện tại

- Chưa thử trên Raspberry Pi thật và remote CEC thật. Trang đã thử trên Chromium máy tính ở 1600×900 với bàn phím.
- Khung chi phí máy móc và nhân lực chưa có dữ liệu.
- Thời tiết lấy từ `api.open-meteo.com`, nên Pi cần ra được internet. Nếu không, khung thời tiết chỉ hiện tên địa điểm.
