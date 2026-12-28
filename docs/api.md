# API cho script (Python, Excel)

Server cho phép script bên ngoài **đọc** danh sách dự án, file, bảng thuộc tính / khối lượng và
trạng thái lắp dựng. Mọi thứ qua token API chỉ đọc: script không sửa, không xoá được gì.

## 1. Tạo token

Trong app: nút tài khoản (👤 tên của bạn) → mục **🔑 Token API (script)** → gõ tên (ví dụ
`Excel`) → **➕ Tạo token**. Token chỉ hiện **một lần**: chép lại ngay. Mỗi tài khoản tối đa 20
token, xoá bằng 🗑 khi không dùng nữa (script dùng token đó sẽ bị từ chối ngay).

Token có quyền **xem** đúng những dự án tài khoản của bạn xem được. Gửi kèm mọi yêu cầu:

```
Authorization: Bearer <token>
```

## 2. Bảng thuộc tính / khối lượng đến từ đâu

NAS không đọc file IFC (để CPU / RAM nhẹ). Khi một người có quyền **Sửa** mở file trong viewer,
trình duyệt tính bảng thuộc tính và khối lượng rồi gửi lên NAS. File mới import hoặc vừa bị thay
mà chưa ai mở thì API báo chưa có bảng (404), hoặc bảng có `"stale": true` (bảng của bản cũ).

## 3. Các đường dẫn

| Yêu cầu | Trả về |
|---|---|
| `GET /api/projects` | Danh sách dự án: `id`, `name`, `role`… |
| `GET /api/projects/{id}/files` | File IFC của dự án: `path`, `size`, `modified` |
| `GET /api/projects/{id}/data` | Các bảng đã có: `file`, `rows`, `uploaded`, `stale` |
| `GET /api/projects/{id}/data/{path}` | Bảng của file `path` dạng JSON: `columns`, `rows` |
| `GET /api/projects/{id}/data/{path}?format=csv` | Cùng bảng dạng CSV UTF-8 (có BOM, mở thẳng bằng Excel) |
| `GET /api/projects/{id}/erection` | Trạng thái lắp dựng: `gid`, `fab`, `del`, `ere` (ngày `YYYY-MM-DD`) |
| `GET /api/projects/{id}/files/{path}` | Tải file IFC gốc |

`{path}` là đường dẫn file trong dự án, mã hoá URL (dấu cách → `%20`; thư mục con giữ `/`).

**Cột của bảng:** `GlobalId`, `ExpressId`, `IfcType`, `Name`, `Description`, `ObjectType`, `Tag`,
`Type`, `Storey`, `Parent` (GlobalId của cụm chứa nó), `Profile`, `Material` (mác vật liệu, ví dụ
S275JR), `Length_m`, `Volume_m3`, `Weight_kg`, `Erection` (`fabricated` / `delivered` / `erected`
lúc bảng được gửi lên; trạng thái mới nhất xem ở `/erection`), rồi mỗi thuộc tính Pset / Quantity
một cột dạng `TênPset.TênThuộcTính`.

## 4. Python

```python
import requests, pandas as pd
from urllib.parse import quote

BASE = "http://192.168.1.10:8080"           # địa chỉ NAS
H = {"Authorization": "Bearer <token>"}

projects = requests.get(f"{BASE}/api/projects", headers=H).json()["projects"]
pid = next(p["id"] for p in projects if p["name"] == "Leroy Merlin")

for t in requests.get(f"{BASE}/api/projects/{pid}/data", headers=H).json()["tables"]:
    print(t["file"], t["rows"], "cũ" if t["stale"] else "mới")

path = "Lot 1 Showroom.ifc"
data = requests.get(f"{BASE}/api/projects/{pid}/data/{quote(path)}", headers=H).json()
df = pd.DataFrame(data["rows"], columns=data["columns"])

# Tổng khối lượng thép theo profile
steel = df[df["Material"].fillna("").str.startswith("S")]
print(steel.groupby("Profile")["Weight_kg"].sum().sort_values(ascending=False))

# Tiến độ lắp dựng
marks = requests.get(f"{BASE}/api/projects/{pid}/erection", headers=H).json()["items"]
erected = {m["gid"] for m in marks if m.get("ere")}
print(f"Đã lắp {df['GlobalId'].isin(erected).sum()} / {len(df)} dòng")
```

## 5. Excel (Power Query)

1. **Dữ liệu → Lấy dữ liệu → Từ nguồn khác → Từ web → Nâng cao**.
2. Phần URL: `http://192.168.1.10:8080/api/projects/1/data/Lot%201%20Showroom.ifc?format=csv`
3. Tiêu đề yêu cầu HTTP: tên `Authorization`, giá trị `Bearer <token>`.
4. Khi Excel hỏi cách xác thực, chọn **Ẩn danh** (token đã nằm trong tiêu đề).
5. **Tải**. Lần sau bấm **Làm mới** để lấy bảng mới nhất.

Số dự án (`1` ở trên) xem trong `GET /api/projects` hoặc trên địa chỉ trang khi mở dự án.

## 6. Bảo mật

- Qua internet hãy dùng HTTPS (Reverse Proxy của DSM), vì token đi trong tiêu đề.
- Token chỉ đọc nhưng xem được mọi dự án của bạn: không đưa vào file Excel gửi cho người ngoài.
  Muốn cho người ngoài xem mô hình, dùng **link xem chỉ đọc** (tab Dự án → 🔗 Link xem chỉ đọc).
