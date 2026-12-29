//! Tab "Directory": các file của dự án và các file đang xem cùng lúc, xếp theo cây thư mục
//! (kiến trúc, kết cấu, điện nước…), bật/tắt từng file hoặc cả thư mục, kéo thả file và thư
//! mục, tô màu, chỉnh độ trong suốt.

use crate::i18n::tr;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use egui::{Color32, Pos2, Rect, RichText, Sense};
use ifc_core::merge::Part;
use ifc_core::ElementIndex;
use serde::{Deserialize, Serialize};

/// Một file trong tab Directory (đang nạp vào cảnh, hoặc chưa nạp / đã unload).
pub struct ModelFile {
    pub id: u64,
    /// Tên file gốc (dùng để nhận diện, lưu view).
    pub name: String,
    /// Tên hiển thị do người dùng đặt lại.
    pub label: Option<String>,
    pub size: usize,
    /// Khoá file trên NAS (dự án + đường dẫn) nếu file nằm trên NAS.
    pub remote: Option<String>,
    /// Nội dung file (chỉ giữ với file mở từ máy: để tải lại sau khi unload).
    pub bytes: Option<Arc<Vec<u8>>>,
    /// Mã bản chép trong kho dữ liệu của máy (bản desktop): file mở từ ổ đĩa được chép vào kho
    /// nên vẫn mở lại được khi file gốc bị xoá / dời đi.
    pub stored: Option<String>,
    /// Vị trí của file trong mô hình chung; `None` khi chưa nạp / đã unload.
    pub part: Option<Part>,
    pub visible: bool,
    pub folder: Option<u64>,
    pub triangles: usize,
    pub color: Option<[u8; 3]>,
    /// Độ trong suốt riêng của file (0–100 %).
    pub transparency: Option<u8>,
}

impl ModelFile {
    pub fn display(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.name)
    }

    pub fn contains(&self, e: ElementIndex) -> bool {
        self.part.as_ref().is_some_and(|p| p.contains(e))
    }

    /// Mục mới cho một file trên NAS chưa nạp.
    pub fn remote_unloaded(id: u64, key: String, name: String, size: usize) -> Self {
        Self {
            id,
            name,
            label: None,
            size,
            remote: Some(key),
            bytes: None,
            stored: None,
            part: None,
            visible: true,
            folder: None,
            triangles: 0,
            color: None,
            transparency: None,
        }
    }
}

/// Thư mục để xếp file.
#[derive(Clone, Serialize, Deserialize)]
pub struct Folder {
    pub id: u64,
    pub name: String,
    #[serde(default = "yes")]
    pub visible: bool,
    /// Thư mục cha (thư mục con lồng nhau).
    #[serde(default)]
    pub parent: Option<u64>,
    #[serde(default)]
    pub color: Option<[u8; 3]>,
    #[serde(default)]
    pub transparency: Option<u8>,
}

fn yes() -> bool {
    true
}

/// Cách xếp một file trên NAS (nhớ giữa các lần mở).
#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq, Debug)]
pub struct FileMeta {
    #[serde(default)]
    pub folder: Option<u64>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub color: Option<[u8; 3]>,
    #[serde(default)]
    pub transparency: Option<u8>,
}

/// Cây thư mục và cách xếp file của một dự án (lưu trong trình duyệt).
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Layout {
    #[serde(default)]
    pub folders: Vec<Folder>,
    #[serde(default)]
    pub files: BTreeMap<String, FileMeta>,
}

/// Một mục kéo thả được.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Item {
    File(u64),
    Folder(u64),
}

#[derive(Default)]
pub struct Directory {
    pub files: Vec<ModelFile>,
    pub folders: Vec<Folder>,
    /// Cách xếp các file trên NAS (theo khoá file).
    pub meta: BTreeMap<String, FileMeta>,
    next_id: u64,
    /// Mục đang đổi tên và chữ đang gõ.
    renaming: Option<(Item, String)>,
    /// Thư mục đang chọn: file thêm mới / thả vào cửa sổ sẽ vào đây.
    pub active_folder: Option<u64>,
    /// Các file đang chọn (bấm tên file; giữ Ctrl để chọn nhiều).
    pub selected_files: Vec<u64>,
    /// Vùng màn hình của từng thư mục ở khung hình trước (để biết file được thả vào đâu).
    folder_rects: Vec<(u64, Rect)>,
    /// Dự án đang mở không cho tải file xuống (ẩn lệnh "Tải file IFC xuống").
    pub no_download: bool,
    /// Quyền theo thư mục trong dự án trên server (`None`: không giới hạn).
    pub access: Option<DirAccess>,
    /// Quản lý dự án: được đặt quyền thư mục.
    pub can_manage_access: bool,
    /// Thư mục có quyền đặt riêng (`0` = thư mục gốc), hiện biểu tượng khoá cho Quản lý dự án.
    pub locked: std::collections::HashSet<u64>,
    /// File đang mở nhưng có cấu kiện bị ẩn (lọc, ẩn phần tử, cô lập): app cập nhật mỗi khung hình.
    pub partial_files: std::collections::HashSet<u64>,
}

/// Trạng thái con mắt: hiện hết / hiện một phần / tắt hết.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Eye {
    Full,
    Partial,
    Off,
}

/// Quyền của người đang xem trong dự án trên server.
#[derive(Clone, Default, Debug)]
pub struct DirAccess {
    /// Quyền trên từng thư mục thấy được (`0` = gốc), do server tính.
    pub roles: BTreeMap<u64, api_types::Role>,
    /// Quyền trong dự án (dùng khi server chưa gửi quyền theo thư mục).
    pub base: Option<api_types::Role>,
}

impl Directory {
    /// Quyền trên thư mục `f` (`None` = gốc). `None`: không được thấy.
    pub fn folder_role(&self, f: Option<u64>) -> Option<api_types::Role> {
        let Some(a) = &self.access else { return Some(api_types::Role::Manager) };
        if a.roles.is_empty() {
            return a.base;
        }
        let mut cur = f;
        for _ in 0..64 {
            match cur {
                None => return a.roles.get(&api_types::ROOT_FOLDER).copied(),
                Some(id) => {
                    if let Some(r) = a.roles.get(&id) {
                        return Some(*r);
                    }
                    // Thư mục vừa tạo trong máy (server chưa biết): theo thư mục cha.
                    cur = self.folder(id).and_then(|x| x.parent).filter(|p| *p != id);
                }
            }
        }
        None
    }

    /// Được thêm / xoá / chuyển file và thư mục trong thư mục `f`.
    pub fn can_edit_in(&self, f: Option<u64>) -> bool {
        self.folder_role(f).is_some_and(|r| r >= api_types::Role::Editor)
    }
}

/// Thao tác app thực hiện sau khi vẽ tab (cần GPU / cảnh).
pub enum DirAction {
    /// Bật/tắt hoặc xếp lại: áp lại phần bị ẩn vào cảnh.
    VisibilityChanged,
    /// Hiện lại mọi cấu kiện bị ẩn của các file này (con mắt "một phần" được bấm).
    ShowElements(Vec<u64>),
    /// Lưu file IFC ra máy (tải xuống).
    SaveAs(u64),
    /// Mở cửa sổ quyền truy cập của thư mục (`None` = gốc) và tên của nó.
    Access(Option<u64>, String),
    /// Thao tác bị chặn vì không có quyền Sửa trong thư mục.
    NoRight,
    /// Đổi màu / độ trong suốt file, thư mục.
    ColorsChanged,
    /// Chọn file trên máy để thêm vào thư mục (None = ngoài cùng).
    AddFiles(Option<u64>),
    /// Bỏ file khỏi cảnh nhưng giữ trong danh sách.
    Unload(u64),
    /// Nạp file chưa nạp / đã unload.
    Reload(u64),
    /// Xoá file khỏi danh sách (và khỏi cảnh).
    Delete(Vec<u64>),
    /// Người dùng xoá file khỏi danh sách: như `Delete` và bỏ luôn bản chép trong máy.
    Discard(Vec<u64>),
    /// Xoá file khỏi dự án trên NAS (hỏi lại trước).
    DeleteRemote(u64),
    /// Phóng camera tới file.
    Fit(u64),
    /// Chọn toàn bộ cấu kiện của các file (rỗng: bỏ chọn).
    Select(Vec<u64>),
    /// So sánh hai phiên bản: (bản cũ, bản mới).
    Compare(u64, u64),
    /// Mở lịch sử phiên bản của file NAS.
    History(u64),
    /// Đổi tên dự án (từ thư mục gốc): (id, tên hiện tại, dự án trong máy).
    RenameProject(i64, String, bool),
}

/// Thư mục gốc của tab Directory: luôn có, mang tên dự án (hoặc tên file IFC khi không ở
/// dự án nào). Không xoá được; đổi tên = đổi tên dự án.
pub struct Root {
    pub name: String,
    /// Có quyền đổi tên dự án: (id, tên, dự án trong máy).
    pub rename: Option<(i64, String, bool)>,
}

impl Root {
    /// Tên thư mục gốc: tên dự án nếu có, không thì tên file đầu tiên (bỏ đuôi .ifc).
    pub fn name_for(project: Option<String>, dir: &Directory) -> String {
        if let Some(p) = project.filter(|p| !p.trim().is_empty()) {
            return p;
        }
        match dir.files.first() {
            Some(f) => {
                let n = f.display();
                n.rsplit_once('.').filter(|(_, ext)| ext.eq_ignore_ascii_case("ifc")).map_or(n, |(stem, _)| stem).to_owned()
            }
            None => tr("Mô hình").to_owned(),
        }
    }
}

impl Directory {
    pub fn with_folders(folders: Vec<Folder>) -> Self {
        let mut d = Self::default();
        d.set_layout(Layout { folders, files: BTreeMap::new() });
        d
    }

    pub fn new_id(&mut self) -> u64 {
        self.next_id = self.next_id.max(1);
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Ghi lại cách xếp hiện tại của các file trên NAS vào `meta`.
    pub fn remember(&mut self) {
        for f in &self.files {
            if let Some(key) = &f.remote {
                let m = FileMeta { folder: f.folder, label: f.label.clone(), color: f.color, transparency: f.transparency };
                if m == FileMeta::default() {
                    self.meta.remove(key);
                } else {
                    self.meta.insert(key.clone(), m);
                }
            }
        }
    }

    /// Cây thư mục + cách xếp hiện tại (để lưu).
    pub fn layout(&mut self) -> Layout {
        self.remember();
        Layout { folders: self.folders.clone(), files: self.meta.clone() }
    }

    /// Thay cây thư mục (khi đổi dự án). Không đụng tới danh sách file.
    pub fn set_layout(&mut self, l: Layout) {
        self.folders = l.folders;
        self.meta = l.files;
        let max_folder = self.folders.iter().map(|f| f.id + 1).max().unwrap_or(1);
        let max_file = self.files.iter().map(|f| f.id + 1).max().unwrap_or(1);
        self.next_id = self.next_id.max(max_folder).max(max_file);
        self.active_folder = None;
        self.renaming = None;
    }

    /// Áp cách xếp đã nhớ cho file `id` (thư mục chỉ dùng nếu còn tồn tại).
    pub fn apply_meta(&mut self, id: u64) {
        let Some(key) = self.file(id).and_then(|f| f.remote.clone()) else { return };
        let Some(m) = self.meta.get(&key).cloned() else { return };
        let folder = m.folder.filter(|fo| self.folders.iter().any(|x| x.id == *fo));
        if let Some(f) = self.file_mut(id) {
            f.folder = folder.or(f.folder);
            f.label = m.label;
            f.color = m.color;
            f.transparency = m.transparency;
        }
    }

    /// Đồng bộ với danh sách file của dự án trên NAS: thêm mục (chưa nạp) cho file mới,
    /// bỏ mục chưa nạp của file không còn trên NAS. `listed`: (khoá, tên, dung lượng);
    /// `in_project`: khoá có thuộc dự án đang xem không.
    pub fn sync_remote(&mut self, listed: &[(String, String, usize)], in_project: impl Fn(&str) -> bool) {
        self.files.retain(|f| {
            f.part.is_some() || f.remote.as_deref().is_none_or(|k| !in_project(k) || listed.iter().any(|(l, _, _)| l == k))
        });
        for (key, name, size) in listed {
            if self.files.iter().any(|f| f.remote.as_deref() == Some(key)) {
                continue;
            }
            let id = self.new_id();
            self.files.push(ModelFile::remote_unloaded(id, key.clone(), name.clone(), *size));
            self.apply_meta(id);
        }
    }

    fn folder(&self, id: u64) -> Option<&Folder> {
        self.folders.iter().find(|f| f.id == id)
    }

    /// Thư mục (và mọi thư mục cha) đang bật.
    fn folder_shown(&self, id: Option<u64>) -> bool {
        let mut cur = id;
        let mut guard = 0;
        while let (Some(i), true) = (cur, guard < 64) {
            match self.folder(i) {
                Some(f) if !f.visible => return false,
                Some(f) => cur = f.parent,
                None => return true,
            }
            guard += 1;
        }
        true
    }

    /// Giá trị đặt riêng cho file, hoặc của thư mục gần nhất có đặt.
    fn inherited<T: Copy>(&self, own: Option<T>, folder: Option<u64>, get: impl Fn(&Folder) -> Option<T>) -> Option<T> {
        if own.is_some() {
            return own;
        }
        let mut cur = folder;
        let mut guard = 0;
        while let (Some(i), true) = (cur, guard < 64) {
            let fo = self.folder(i)?;
            if let Some(v) = get(fo) {
                return Some(v);
            }
            cur = fo.parent;
            guard += 1;
        }
        None
    }

    /// Màu áp cho file: màu riêng, hoặc màu của thư mục gần nhất có đặt màu.
    fn file_color(&self, f: &ModelFile) -> Option<[u8; 3]> {
        self.inherited(f.color, f.folder, |fo| fo.color)
    }

    /// Độ trong suốt áp cho file (riêng, hoặc theo thư mục).
    fn file_transparency(&self, f: &ModelFile) -> Option<u8> {
        self.inherited(f.transparency, f.folder, |fo| fo.transparency).filter(|t| *t > 0)
    }

    /// File có đang hiện không (tính cả con mắt của các thư mục chứa nó).
    pub fn is_shown(&self, f: &ModelFile) -> bool {
        f.part.is_some() && f.visible && self.folder_shown(f.folder)
    }

    /// Con mắt của một file: tắt (chưa nạp / đang ẩn), một phần (có cấu kiện bị ẩn), hiện hết.
    pub fn file_eye(&self, f: &ModelFile) -> Eye {
        if !self.is_shown(f) {
            Eye::Off
        } else if self.partial_files.contains(&f.id) {
            Eye::Partial
        } else {
            Eye::Full
        }
    }

    /// Mọi file trong thư mục `folder` và các thư mục con (`None` = cả dự án).
    pub fn files_under(&self, folder: Option<u64>) -> Vec<u64> {
        let mut out = Vec::new();
        let mut stack = vec![folder];
        while let Some(p) = stack.pop() {
            out.extend(self.files.iter().filter(|f| f.folder == p).map(|f| f.id));
            stack.extend(self.folders.iter().filter(|f| f.parent == p).map(|f| Some(f.id)));
        }
        out
    }

    /// Con mắt của thư mục (`None` = gốc): hiện hết khi mọi file bên trong đã mở và hiện đủ,
    /// tắt khi không file nào hiện, còn lại là một phần. Thư mục rỗng theo cờ của chính nó.
    pub fn folder_eye(&self, folder: Option<u64>) -> Eye {
        let ids = self.files_under(folder);
        if ids.is_empty() {
            return if self.folder_shown(folder) { Eye::Full } else { Eye::Off };
        }
        let eyes: Vec<Eye> = ids.iter().filter_map(|id| self.file(*id)).map(|f| self.file_eye(f)).collect();
        if eyes.iter().all(|e| *e == Eye::Full) {
            Eye::Full
        } else if eyes.iter().all(|e| *e == Eye::Off) {
            Eye::Off
        } else {
            Eye::Partial
        }
    }

    pub fn loaded(&self) -> impl Iterator<Item = &ModelFile> {
        self.files.iter().filter(|f| f.part.is_some())
    }

    /// Đoạn phần tử của các file đã nạp, theo thứ tự của khoá ([`Self::key`]).
    pub fn key_ranges(&self) -> Vec<Range<u32>> {
        self.loaded().filter_map(|f| f.part.as_ref().map(|p| p.elements.clone())).collect()
    }

    /// Đoạn phần tử của các file đang tắt.
    pub fn hidden_ranges(&self) -> Vec<Range<u32>> {
        self.loaded().filter(|f| !self.is_shown(f)).filter_map(|f| f.part.as_ref().map(|p| p.elements.clone())).collect()
    }

    /// Màu theo file (đoạn phần tử, màu).
    pub fn color_ranges(&self) -> Vec<(Range<u32>, [u8; 3])> {
        self.loaded().filter_map(|f| Some((f.part.as_ref()?.elements.clone(), self.file_color(f)?))).collect()
    }

    /// Độ trong suốt theo file (đoạn phần tử, %).
    pub fn transparency_ranges(&self) -> Vec<(Range<u32>, u8)> {
        self.loaded().filter_map(|f| Some((f.part.as_ref()?.elements.clone(), self.file_transparency(f)?))).collect()
    }

    /// File chứa phần tử `e`.
    pub fn file_of(&self, e: ElementIndex) -> Option<&ModelFile> {
        self.files.iter().find(|f| f.contains(e))
    }

    pub fn file(&self, id: u64) -> Option<&ModelFile> {
        self.files.iter().find(|f| f.id == id)
    }

    pub fn file_mut(&mut self, id: u64) -> Option<&mut ModelFile> {
        self.files.iter_mut().find(|f| f.id == id)
    }

    /// Tên hiển thị của cả cảnh.
    pub fn title(&self) -> String {
        let loaded: Vec<&ModelFile> = self.loaded().collect();
        match loaded.as_slice() {
            [] => String::new(),
            [f] => f.display().to_owned(),
            [f, rest @ ..] => trf!("{} + {} file", f.display(), rest.len()),
        }
    }

    /// Khoá của tập file đang nạp (để lưu view theo tập file).
    /// Các file đã nạp nhưng đang tắt (con mắt của file hoặc của thư mục chứa nó), theo khoá
    /// `tên#cỡ` như khoá view.
    pub fn off_files(&self) -> Vec<String> {
        self.loaded().filter(|f| !self.is_shown(f)).map(|f| crate::views::file_key(&f.name, f.size)).collect()
    }

    /// Bật / tắt con mắt các file đã nạp theo view: file trong `off` tắt, các file khác hiện (bật
    /// cả các thư mục chứa chúng). File chưa nạp không đổi.
    pub fn apply_off_files(&mut self, off: &[String]) {
        let mut show_folders = Vec::new();
        for f in self.files.iter_mut().filter(|f| f.part.is_some()) {
            let k = crate::views::file_key(&f.name, f.size);
            f.visible = !off.contains(&k);
            if f.visible {
                show_folders.push(f.folder);
            }
        }
        for start in show_folders {
            let mut cur = start;
            let mut guard = 0;
            while let (Some(id), true) = (cur, guard < 64) {
                let Some(fo) = self.folders.iter_mut().find(|fo| fo.id == id) else { break };
                fo.visible = true;
                cur = fo.parent;
                guard += 1;
            }
        }
    }

    pub fn key(&self) -> Option<String> {
        let keys: Vec<String> = self.loaded().map(|f| crate::views::file_key(&f.name, f.size)).collect();
        (!keys.is_empty()).then(|| keys.join("|"))
    }

    /// Bỏ file `id` khỏi cảnh (giữ trong danh sách), dời vị trí các file nạp sau nó.
    /// Trả về vị trí cũ để gỡ geometry.
    pub fn unload(&mut self, id: u64) -> Option<Part> {
        let removed = self.file_mut(id)?.part.take()?;
        self.shift_after(&removed);
        Some(removed)
    }

    /// Xoá file `id` khỏi danh sách. Trả về vị trí cũ nếu file đang nạp.
    pub fn take(&mut self, id: u64) -> Option<Part> {
        let i = self.files.iter().position(|f| f.id == id)?;
        let removed = self.files.remove(i).part?;
        self.shift_after(&removed);
        Some(removed)
    }

    /// Mở mới (thay cảnh): bỏ file mở từ máy, file trên NAS trở về trạng thái chưa nạp.
    pub fn reset_for_new_scene(&mut self) {
        self.files.retain(|f| f.remote.is_some());
        for f in &mut self.files {
            f.part = None;
        }
        self.selected_files.clear();
    }

    fn shift_after(&mut self, removed: &Part) {
        for f in &mut self.files {
            if let Some(p) = &mut f.part {
                if p.elements.start >= removed.elements.end {
                    *p = p.after_removal(removed);
                }
            }
        }
        let files = &self.files;
        self.selected_files.retain(|s| files.iter().any(|f| f.id == *s && f.part.is_some()));
    }

    /// File chưa nạp ứng với file vừa nạp xong: cùng khoá NAS, hoặc (file từ máy) cùng tên và
    /// kích thước.
    pub fn unloaded_match(&self, remote: Option<&str>, name: &str, size: usize) -> Option<u64> {
        let f = match remote {
            Some(k) => self.files.iter().find(|f| f.part.is_none() && f.remote.as_deref() == Some(k)),
            None => self.files.iter().find(|f| f.part.is_none() && f.remote.is_none() && f.name == name && f.size == size),
        };
        f.map(|f| f.id)
    }

    /// `ancestor` có phải là `id` hoặc thư mục cha (các cấp) của `id` không.
    fn is_within(&self, id: u64, ancestor: u64) -> bool {
        let mut cur = Some(id);
        let mut guard = 0;
        while let (Some(i), true) = (cur, guard < 64) {
            if i == ancestor {
                return true;
            }
            cur = self.folder(i).and_then(|f| f.parent);
            guard += 1;
        }
        false
    }

    /// Thư mục và mọi thư mục con của nó.
    fn subtree(&self, id: u64) -> Vec<u64> {
        self.folders.iter().filter(|f| self.is_within(f.id, id)).map(|f| f.id).collect()
    }

    /// Thư mục dưới điểm `p` (toạ độ màn hình), sâu nhất nếu lồng nhau.
    pub fn folder_at(&self, p: Pos2) -> Option<u64> {
        deepest_at(&self.folder_rects, p).map(|(id, _)| id)
    }

    pub fn folder_name(&self, id: Option<u64>) -> String {
        id.and_then(|i| self.folder(i)).map(|f| f.name.clone()).unwrap_or_else(|| tr("(ngoài cùng)").into())
    }
}

/// Lệnh thu thập khi vẽ, áp dụng sau (tránh mượn `Directory` hai lần).
enum Cmd {
    ToggleFile(u64),
    StartRename(Item),
    CommitRename,
    CancelRename,
    Move(Item, Option<u64>),
    SetActive(Option<u64>),
    NewFolder(Option<u64>),
    DeleteFolder(u64),
    SetColor(Item, Option<[u8; 3]>),
    SetTransparency(Item, Option<u8>),
    /// Bấm tên file; `add`: giữ Ctrl (thêm / bỏ khỏi lựa chọn).
    ClickFile(u64, bool),
    Solo(u64),
    /// Bấm con mắt thư mục (`None` = gốc).
    EyeFolder(Option<u64>),
    Action(DirAction),
}

/// Vẽ tab Directory. `loading`: mô tả việc đang nạp (nếu có); `can_delete_remote`: được xoá
/// file của dự án trên NAS.
pub fn directory_ui(ui: &mut egui::Ui, dir: &mut Directory, root: &Root, loading: Option<String>, can_delete_remote: bool) -> Vec<DirAction> {
    let mut cmds: Vec<Cmd> = Vec::new();
    let mut renaming = dir.renaming.take();
    let mut rects: Vec<(u64, Rect)> = Vec::new();

    ui.horizontal_wrapped(|ui| {
        let into = dir.active_folder;
        if ui
            .button(crate::icons::rich(tr("➕ Thêm file")))
            .on_hover_text(trf!("Chọn một hoặc nhiều file .ifc trên máy để xem cùng, thêm vào: {}", dir.folder_name(into)))
            .clicked()
        {
            cmds.push(Cmd::Action(DirAction::AddFiles(into)));
        }
        if ui.button(crate::icons::rich(tr("📁 Thư mục mới"))).clicked() {
            cmds.push(Cmd::NewFolder(None));
        }
    });
    if let Some(a) = dir.active_folder {
        ui.horizontal(|ui| {
            ui.label(RichText::new(trf!("➜ File mới sẽ vào: 📁 {}", dir.folder_name(Some(a)))).color(Color32::from_rgb(30, 100, 200)));
            if ui.small_button("\u{E4F8}").on_hover_text(tr("Bỏ chọn thư mục")).clicked() {
                cmds.push(Cmd::SetActive(None));
            }
        });
    }
    if let Some(text) = loading {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(text);
        });
    }
    ui.separator();

    let ctx = ui.ctx().clone();
    let area = egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
        root_block(ui, dir, root, can_delete_remote, &mut renaming, &mut cmds, &mut rects);
        // Bấm vào chỗ trống: bỏ chọn file.
        let rest = ui.allocate_response(ui.available_size().max(egui::vec2(0.0, 40.0)), Sense::click());
        if rest.clicked() {
            cmds.push(Cmd::Action(DirAction::Select(Vec::new())));
        }
    });

    // Kéo thả trong danh sách: thả vào bất kỳ đâu trong vùng của một thư mục (dòng tên hoặc
    // nội dung) là vào thư mục đó; thả vào chỗ trống ngoài mọi thư mục là ra ngoài cùng.
    let area_rect = area.inner_rect;
    if let (Some(item), Some(p)) = (egui::DragAndDrop::payload::<Item>(&ctx), ctx.pointer_latest_pos()) {
        if area_rect.contains(p) {
            let target = deepest_at(&rects, p);
            let stroke = egui::Stroke::new(2.0, Color32::from_rgb(40, 120, 220));
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("dir-drop")));
            match target {
                Some((_, r)) => painter.rect_stroke(r.expand(1.0), 4.0, stroke, egui::StrokeKind::Outside),
                None => painter.rect_stroke(area_rect.shrink(1.0), 4.0, stroke, egui::StrokeKind::Inside),
            };
            if ctx.input(|i| i.pointer.any_released()) {
                egui::DragAndDrop::clear_payload(&ctx);
                cmds.push(Cmd::Move(*item, target.map(|(id, _)| id)));
            }
        }
    }

    // Đang kéo file từ ngoài (Explorer) vào: tô viền thư mục sẽ nhận file.
    if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
        if let Some(p) = crate::app::file_drag_pos(&ctx).filter(|p| area_rect.contains(*p)) {
            let stroke = egui::Stroke::new(2.0, Color32::from_rgb(40, 120, 220));
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("dir-file-drop")));
            match deepest_at(&rects, p) {
                Some((_, r)) => painter.rect_stroke(r.expand(1.0), 4.0, stroke, egui::StrokeKind::Outside),
                None => painter.rect_stroke(area_rect.shrink(1.0), 4.0, stroke, egui::StrokeKind::Inside),
            };
        }
        // Desktop: hệ điều hành không báo di chuột lúc kéo file, nên tự vẽ lại để viền đi theo.
        ctx.request_repaint();
    }

    dir.folder_rects = rects;
    dir.renaming = renaming;
    apply(dir, cmds)
}

/// Thư mục gốc (tên dự án): chứa mọi thư mục và file. Thả vào đây = ra ngoài cùng.
fn root_block(
    ui: &mut egui::Ui,
    dir: &Directory,
    root: &Root,
    can_delete_remote: bool,
    renaming: &mut Option<(Item, String)>,
    cmds: &mut Vec<Cmd>,
    rects: &mut Vec<(u64, Rect)>,
) {
    let id = ui.make_persistent_id("dir-root");
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true);
    let active = dir.active_folder.is_none();
    let header = ui.horizontal(|ui| {
        state.show_toggle_button(ui, egui::collapsing_header::paint_default_icon);
        if eye(ui, dir.folder_eye(None)).clicked() {
            cmds.push(Cmd::EyeFolder(None));
        }
        let mut text = RichText::new(format!("{}  ({})", root.name, dir.files.len())).strong();
        if active && !dir.folders.is_empty() {
            text = text.color(Color32::from_rgb(30, 100, 200));
        }
        ui.label(crate::icons::rich("📂"));
        let r = ui.add(egui::Label::new(text).selectable(false).sense(Sense::click())).on_hover_text(tr("Thư mục của dự án: bấm để thêm file vào ngoài cùng"));
        if r.clicked() {
            cmds.push(Cmd::SetActive(None));
        }
        if r.double_clicked() {
            if let Some((pid, name, local)) = root.rename.clone() {
                cmds.push(Cmd::Action(DirAction::RenameProject(pid, name, local)));
            }
        }
        if dir.can_manage_access && dir.locked.contains(&api_types::ROOT_FOLDER) {
            ui.label(egui_phosphor::fill::LOCK_SIMPLE).on_hover_text(tr("Có quyền truy cập đặt riêng"));
        }
        r.context_menu(|ui| {
            if dir.can_manage_access && ui.button(format!("{} {}", egui_phosphor::fill::LOCK_SIMPLE, tr("Quyền truy cập…"))).clicked() {
                cmds.push(Cmd::Action(DirAction::Access(None, root.name.clone())));
                ui.close();
            }
            if dir.can_edit_in(None) && ui.button(crate::icons::rich(tr("➕ Thêm file…"))).clicked() {
                cmds.push(Cmd::Action(DirAction::AddFiles(None)));
                ui.close();
            }
            if dir.can_edit_in(None) && ui.button(crate::icons::rich(tr("📁 Thư mục mới"))).clicked() {
                cmds.push(Cmd::NewFolder(None));
                ui.close();
            }
            if let Some((pid, name, local)) = root.rename.clone() {
                if ui.button(crate::icons::rich(tr("✏ Đổi tên dự án…"))).clicked() {
                    cmds.push(Cmd::Action(DirAction::RenameProject(pid, name, local)));
                    ui.close();
                }
            }
        });
    });
    state.show_body_indented(&header.response, ui, |ui| {
        folder_children(ui, dir, None, can_delete_remote, renaming, cmds, rects);
        if dir.files.is_empty() && dir.folders.is_empty() {
            ui.weak(tr("Chưa có file nào."));
        }
    });
}

/// Thư mục sâu nhất chứa điểm `p`. Vùng của thư mục con nằm trong vùng thư mục cha
/// (và được ghi trước nó), nên chọn vùng nhỏ nhất chứa điểm.
fn deepest_at(rects: &[(u64, Rect)], p: Pos2) -> Option<(u64, Rect)> {
    rects.iter().filter(|(_, r)| r.contains(p)).min_by(|a, b| a.1.area().total_cmp(&b.1.area())).map(|(id, r)| (*id, *r))
}

/// Vẽ các thư mục con và file của thư mục `parent`.
fn folder_children(
    ui: &mut egui::Ui,
    dir: &Directory,
    parent: Option<u64>,
    can_delete_remote: bool,
    renaming: &mut Option<(Item, String)>,
    cmds: &mut Vec<Cmd>,
    rects: &mut Vec<(u64, Rect)>,
) {
    for folder in dir.folders.iter().filter(|f| f.parent == parent) {
        folder_block(ui, dir, folder, can_delete_remote, renaming, cmds, rects);
    }
    for f in dir.files.iter().filter(|f| f.folder == parent) {
        file_row(ui, dir, f, can_delete_remote, renaming, cmds);
    }
}

fn folder_block(
    ui: &mut egui::Ui,
    dir: &Directory,
    folder: &Folder,
    can_delete_remote: bool,
    renaming: &mut Option<(Item, String)>,
    cmds: &mut Vec<Cmd>,
    rects: &mut Vec<(u64, Rect)>,
) {
    let id = ui.make_persistent_id(("dir-folder", folder.id));
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true);
    let n_files = dir.files.iter().filter(|f| f.folder == Some(folder.id)).count();
    let active = dir.active_folder == Some(folder.id);
    let shown = dir.folder_shown(Some(folder.id));
    let header = ui.horizontal(|ui| {
        state.show_toggle_button(ui, egui::collapsing_header::paint_default_icon);
        if eye(ui, dir.folder_eye(Some(folder.id))).clicked() {
            cmds.push(Cmd::EyeFolder(Some(folder.id)));
        }
        if let Some(c) = folder.color {
            color_dot(ui, c);
        }
        if let Some((Item::Folder(fid), text)) = renaming {
            if *fid == folder.id {
                rename_box(ui, text, cmds);
                return;
            }
        }
        let mut text = RichText::new(format!(
            "\u{E24A} {}  ({n_files}){}",
            folder.name,
            folder.transparency.filter(|t| *t > 0).map(|t| format!("  ◌{t}%")).unwrap_or_default()
        ))
        .strong();
        if active {
            text = text.color(Color32::from_rgb(30, 100, 200));
        } else if !shown {
            text = text.color(Color32::from_gray(150));
        }
        let r = ui
            .add(egui::Label::new(text).selectable(false).sense(Sense::click_and_drag()))
            .on_hover_text(tr("Bấm: chọn làm nơi thêm file · bấm đúp: đổi tên · kéo: chuyển vào thư mục khác"));
        r.dnd_set_drag_payload(Item::Folder(folder.id));
        if dir.can_manage_access && dir.locked.contains(&folder.id) {
            ui.label(egui_phosphor::fill::LOCK_SIMPLE).on_hover_text(tr("Có quyền truy cập đặt riêng"));
        }
        if r.clicked() {
            cmds.push(Cmd::SetActive(if active { None } else { Some(folder.id) }));
        }
        if r.double_clicked() {
            cmds.push(Cmd::StartRename(Item::Folder(folder.id)));
        }
        r.context_menu(|ui| folder_menu(ui, dir, folder, cmds));
    });

    let body = state.show_body_indented(&header.response, ui, |ui| {
        let before = cmds.len();
        folder_children(ui, dir, Some(folder.id), can_delete_remote, renaming, cmds, rects);
        let empty = !dir.folders.iter().any(|f| f.parent == Some(folder.id)) && n_files == 0;
        if empty && cmds.len() == before {
            ui.weak(tr("(trống – kéo file vào đây)"));
        }
    });

    // Cả khối thư mục (dòng tên + nội dung, hết chiều ngang) là đích thả.
    let mut block = header.response.rect;
    if let Some(b) = &body {
        block = block.union(b.response.rect);
    }
    block.max.x = block.max.x.max(ui.max_rect().right());
    rects.push((folder.id, block));
}

fn folder_menu(ui: &mut egui::Ui, dir: &Directory, folder: &Folder, cmds: &mut Vec<Cmd>) {
    if dir.can_manage_access && ui.button(format!("{} {}", egui_phosphor::fill::LOCK_SIMPLE, tr("Quyền truy cập…"))).clicked() {
        cmds.push(Cmd::Action(DirAction::Access(Some(folder.id), folder.name.clone())));
        ui.close();
    }
    if !dir.can_edit_in(Some(folder.id)) {
        ui.weak(tr("Chỉ xem: không có quyền Sửa trong thư mục này"));
        return;
    }
    if ui.button(crate::icons::rich(tr("➕ Thêm file vào thư mục này…"))).clicked() {
        cmds.push(Cmd::Action(DirAction::AddFiles(Some(folder.id))));
        ui.close();
    }
    if ui.button(crate::icons::rich(tr("📁 Thư mục con mới"))).clicked() {
        cmds.push(Cmd::NewFolder(Some(folder.id)));
        ui.close();
    }
    if ui.button(crate::icons::rich(tr("✏ Đổi tên"))).clicked() {
        cmds.push(Cmd::StartRename(Item::Folder(folder.id)));
        ui.close();
    }
    color_menu(ui, Item::Folder(folder.id), folder.color, folder.transparency, cmds);
    ui.separator();
    let sub = dir.subtree(folder.id);
    let inside = |f: &&ModelFile| f.folder.is_some_and(|fo| sub.contains(&fo));
    let n_local = dir.files.iter().filter(inside).filter(|f| f.remote.is_none()).count();
    let n_remote = dir.files.iter().filter(inside).filter(|f| f.remote.is_some()).count();
    ui.menu_button(crate::icons::rich(tr("🗑 Xoá thư mục…")), |ui| {
        ui.label(trf!("Xoá \"{}\" và các thư mục con?", folder.name));
        if n_local > 0 {
            ui.label(trf!("{n_local} file mở từ máy bên trong bị bỏ khỏi danh sách."; n_local = n_local));
        }
        if n_remote > 0 {
            ui.label(trf!("{n_remote} file của dự án được đưa ra ngoài cùng (vẫn còn trên server)."; n_remote = n_remote));
        }
        if ui.button(RichText::new(tr("Xoá")).color(Color32::from_rgb(190, 40, 40))).clicked() {
            cmds.push(Cmd::DeleteFolder(folder.id));
            ui.close();
        }
    });
}

fn file_row(
    ui: &mut egui::Ui,
    dir: &Directory,
    f: &ModelFile,
    can_delete_remote: bool,
    renaming: &mut Option<(Item, String)>,
    cmds: &mut Vec<Cmd>,
) {
    ui.horizontal(|ui| {
        let loaded = f.part.is_some();
        if loaded {
            if eye(ui, dir.file_eye(f)).clicked() {
                cmds.push(Cmd::ToggleFile(f.id));
            }
        } else {
            let text = RichText::new("\u{E220}").color(Color32::from_gray(200));
            if ui.add(egui::Button::new(text).frame(false)).on_hover_text(tr("Chưa nạp – bấm để nạp vào mô hình")).clicked() {
                cmds.push(Cmd::Action(DirAction::Reload(f.id)));
            }
        }
        if let Some(c) = dir.file_color(f) {
            color_dot(ui, c);
        }
        if let Some((Item::File(fid), text)) = renaming {
            if *fid == f.id {
                rename_box(ui, text, cmds);
                return;
            }
        }
        let selected = dir.selected_files.contains(&f.id);
        let ghost = dir.file_transparency(f).map(|t| format!("  ◌{t}%")).unwrap_or_default();
        let mut text = RichText::new(format!("\u{E23A} {}{ghost}", f.display()));
        if !loaded {
            text = RichText::new(format!("\u{E23A} {}", f.display())).color(Color32::from_gray(150));
        } else if !dir.is_shown(f) {
            text = text.color(Color32::from_gray(150));
        }
        let r = ui
            .add(egui::Button::selectable(selected, text).sense(Sense::click_and_drag()))
            .on_hover_text(format!(
                "{}\n{:.1} MB{}{}{}\n{}",
                f.name,
                f.size as f64 / 1e6,
                if loaded { trf!(" · {} tam giác", f.triangles) } else { tr(" · chưa nạp").to_owned() },
                f.part.as_ref().map(|p| trf!(" · {} phần tử", p.elements.end - p.elements.start)).unwrap_or_default(),
                f.remote.as_ref().map(|r| trf!("\nTrên server: {}", crate::io::split_remote(r).1)).unwrap_or_default(),
                if loaded {
                    tr("Bấm: chọn toàn bộ cấu kiện (Ctrl: chọn nhiều file) · bấm đúp: phóng tới · kéo vào thư mục để xếp")
                } else {
                    tr("Bấm 👁 hoặc bấm đúp để nạp · kéo vào thư mục để xếp")
                },
            ));
        r.dnd_set_drag_payload(Item::File(f.id));
        if r.clicked() && loaded {
            let add = ui.input(|i| i.modifiers.command || i.modifiers.ctrl);
            cmds.push(Cmd::ClickFile(f.id, add));
        }
        if r.double_clicked() {
            cmds.push(Cmd::Action(if loaded { DirAction::Fit(f.id) } else { DirAction::Reload(f.id) }));
        }
        r.context_menu(|ui| file_menu(ui, dir, f, can_delete_remote, cmds));
    });
}

fn file_menu(ui: &mut egui::Ui, dir: &Directory, f: &ModelFile, can_delete_remote: bool, cmds: &mut Vec<Cmd>) {
    let loaded = f.part.is_some();
    if loaded {
        if ui.button(crate::icons::rich(tr("☑ Chọn toàn bộ cấu kiện"))).clicked() {
            cmds.push(Cmd::ClickFile(f.id, false));
            ui.close();
        }
        if ui.button(crate::icons::rich(tr("🔍 Phóng tới file này"))).clicked() {
            cmds.push(Cmd::Action(DirAction::Fit(f.id)));
            ui.close();
        }
        if ui.button(crate::icons::rich(tr("🎯 Chỉ hiện file này"))).clicked() {
            cmds.push(Cmd::Solo(f.id));
            ui.close();
        }
        let others: Vec<&ModelFile> = dir.files.iter().filter(|o| o.id != f.id && o.part.is_some()).collect();
        if !others.is_empty() {
            ui.menu_button(crate::icons::rich(tr("⚖ So sánh: file này là bản cũ, bản mới là…")), |ui| {
                for o in others {
                    if ui.button(o.display()).clicked() {
                        cmds.push(Cmd::Action(DirAction::Compare(f.id, o.id)));
                        ui.close();
                    }
                }
            });
        }
    } else {
        let can = f.bytes.is_some() || f.remote.is_some();
        if ui.add_enabled(can, egui::Button::new(tr("⟳ Nạp vào mô hình"))).clicked() {
            cmds.push(Cmd::Action(DirAction::Reload(f.id)));
            ui.close();
        }
    }
    if ui.button(crate::icons::rich(tr("✏ Đổi tên"))).clicked() {
        cmds.push(Cmd::StartRename(Item::File(f.id)));
        ui.close();
    }
    color_menu(ui, Item::File(f.id), f.color, f.transparency, cmds);
    if !dir.no_download
        && (f.bytes.is_some() || f.remote.is_some())
        && ui.button(format!("{} {}", egui_phosphor::fill::DOWNLOAD_SIMPLE, tr("Tải file IFC xuống…"))).clicked()
    {
        cmds.push(Cmd::Action(DirAction::SaveAs(f.id)));
        ui.close();
    }
    if f.remote.is_some() && ui.button(crate::icons::rich(tr("🕘 Lịch sử phiên bản…"))).clicked() {
        cmds.push(Cmd::Action(DirAction::History(f.id)));
        ui.close();
    }
    if !dir.folders.is_empty() {
        ui.menu_button(crate::icons::rich(tr("📁 Chuyển vào thư mục")), |ui| {
            for fo in &dir.folders {
                if ui.add_enabled(f.folder != Some(fo.id), egui::Button::new(&fo.name)).clicked() {
                    cmds.push(Cmd::Move(Item::File(f.id), Some(fo.id)));
                    ui.close();
                }
            }
            if f.folder.is_some() && ui.button(tr("(ngoài cùng)")).clicked() {
                cmds.push(Cmd::Move(Item::File(f.id), None));
                ui.close();
            }
        });
    }
    ui.separator();
    if loaded && ui.button(crate::icons::rich(tr("⏏ Unload (bỏ khỏi mô hình, giữ trong danh sách)"))).clicked() {
        cmds.push(Cmd::Action(DirAction::Unload(f.id)));
        ui.close();
    }
    let red = |t: &str| RichText::new(t).color(Color32::from_rgb(190, 40, 40));
    if f.remote.is_some() {
        if can_delete_remote && dir.can_edit_in(f.folder) && ui.button(red(tr("🗑 Xoá file khỏi dự án (trên server)…"))).clicked() {
            cmds.push(Cmd::Action(DirAction::DeleteRemote(f.id)));
            ui.close();
        }
    } else if ui.button(red(tr("🗑 Xoá file khỏi danh sách"))).clicked() {
        cmds.push(Cmd::Action(DirAction::Discard(vec![f.id])));
        ui.close();
    }
}

/// Menu màu: bảng chọn màu, bên cạnh là thanh kéo độ trong suốt 0–100 %.
fn color_menu(ui: &mut egui::Ui, item: Item, current: Option<[u8; 3]>, transparency: Option<u8>, cmds: &mut Vec<Cmd>) {
    ui.menu_button(crate::icons::rich(tr("🎨 Màu và trong suốt")), |ui| {
        let mut out = ColorEdit::default();
        color_transparency_editor(ui, current, transparency, &mut out);
        if let Some(c) = out.color {
            cmds.push(Cmd::SetColor(item, c));
        }
        if let Some(t) = out.transparency {
            cmds.push(Cmd::SetTransparency(item, t));
        }
        if out.close {
            ui.close();
        }
    });
}

/// Kết quả của [`color_transparency_editor`]: `Some(None)` = bỏ giá trị riêng.
#[derive(Default)]
pub struct ColorEdit {
    pub color: Option<Option<[u8; 3]>>,
    pub transparency: Option<Option<u8>>,
    pub close: bool,
}

/// Bảng màu dựng sẵn (6 cột × 5 hàng).
const PALETTE: [[u8; 3]; 30] = [
    [0xB5, 0x13, 0x5A], [0xF4, 0x51, 0x1E], [0xFF, 0xF1, 0x3B], [0x0B, 0x80, 0x43], [0x3F, 0x51, 0xB5], [0x1F, 0x1F, 0x2E],
    [0xE9, 0x1E, 0x9C], [0xEF, 0x6C, 0x00], [0xE4, 0xC4, 0x41], [0x00, 0x96, 0x88], [0x79, 0x86, 0xCB], [0x61, 0x61, 0x6B],
    [0xD5, 0x00, 0x00], [0xF6, 0x89, 0x1F], [0xC0, 0xCA, 0x33], [0x4E, 0xCD, 0xC4], [0xB3, 0x9D, 0xDB], [0xA8, 0xA8, 0xB0],
    [0xFF, 0x17, 0x44], [0xF0, 0x93, 0x00], [0x7C, 0xB3, 0x42], [0x03, 0x9B, 0xE5], [0xE1, 0xA0, 0xDC], [0xCF, 0xCF, 0xD4],
    [0xE6, 0x7C, 0x73], [0xFB, 0xC0, 0x2D], [0x33, 0xB6, 0x79], [0x3F, 0x6F, 0xDF], [0xAD, 0x5C, 0xCF], [0xF0, 0xF0, 0xF5],
];

/// Bảng chọn màu (lưới màu dựng sẵn + màu tuỳ chỉnh), thanh "Trong suốt" 0–100 % và nút
/// "Đặt lại" (dùng chung cho file, thư mục, loại IFC, phần tử, lựa chọn).
pub fn color_transparency_editor(ui: &mut egui::Ui, current: Option<[u8; 3]>, transparency: Option<u8>, out: &mut ColorEdit) {
    ui.set_width(250.0);
    ui.add_space(2.0);
    if let Some(c) = color_palette(ui, current) {
        out.color = Some(Some(c));
    }
    ui.add_space(8.0);
    ui.label(RichText::new(tr("Trong suốt")).weak());
    let mut t = transparency.unwrap_or(0) as f32;
    ui.spacing_mut().slider_width = 200.0;
    if ui.add(egui::Slider::new(&mut t, 0.0..=100.0).suffix(" %").integer()).changed() {
        let t = t.round() as u8;
        out.transparency = Some((t > 0).then_some(t));
    }
    ui.add_space(6.0);
    ui.separator();
    let reset = egui::Button::new(tr("Đặt lại")).min_size(egui::vec2(ui.available_width(), 30.0));
    if ui.add_enabled(current.is_some() || transparency.is_some_and(|t| t > 0), reset).on_hover_text(tr("Dùng lại màu gốc, bỏ trong suốt")).clicked() {
        out.color = Some(None);
        out.transparency = Some(None);
        out.close = true;
    }
}

/// Lưới màu dựng sẵn + màu tuỳ chỉnh (dùng chung cho màu cấu kiện và màu trạng thái lắp
/// dựng). Trả về màu vừa chọn.
pub fn color_palette(ui: &mut egui::Ui, current: Option<[u8; 3]>) -> Option<[u8; 3]> {
    let mut picked = None;
    ui.label(RichText::new(tr("Màu")).weak());
    let d = 28.0;
    egui::Grid::new("color-palette").spacing(egui::vec2(10.0, 10.0)).show(ui, |ui| {
        for (k, c) in PALETTE.iter().enumerate() {
            let (rect, r) = ui.allocate_exact_size(egui::vec2(d, d), Sense::click());
            let col = Color32::from_rgb(c[0], c[1], c[2]);
            let p = ui.painter();
            let on = current == Some(*c);
            if on || r.hovered() {
                p.circle_filled(rect.center(), d * 0.5 + 3.0, Color32::from_gray(if on { 215 } else { 232 }));
            }
            p.circle_filled(rect.center(), d * 0.5 - 2.0, col);
            if c.iter().all(|v| *v > 230) {
                p.circle_stroke(rect.center(), d * 0.5 - 2.0, egui::Stroke::new(1.0, Color32::from_gray(205)));
            }
            if r.clicked() {
                picked = Some(*c);
            }
            if k % 6 == 5 {
                ui.end_row();
            }
        }
    });
    ui.add_space(6.0);
    ui.label(RichText::new(tr("Tuỳ chỉnh")).weak());
    let id = ui.make_persistent_id("custom-color-open");
    let mut open = ui.data(|m| m.get_temp::<bool>(id)).unwrap_or(false);
    let custom = current.filter(|c| !PALETTE.contains(c));
    ui.horizontal(|ui| {
        let plus = RichText::new(egui_phosphor::fill::PLUS_CIRCLE).size(26.0);
        if ui.add(egui::Button::new(plus).frame(false)).on_hover_text(tr("Chọn màu khác")).clicked() {
            open = !open;
        }
        if let Some(c) = custom {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(d, d), Sense::hover());
            ui.painter().circle_filled(rect.center(), d * 0.5 + 3.0, Color32::from_gray(215));
            ui.painter().circle_filled(rect.center(), d * 0.5 - 2.0, Color32::from_rgb(c[0], c[1], c[2]));
        }
    });
    if open {
        let mut c = current.map(|c| Color32::from_rgb(c[0], c[1], c[2])).unwrap_or(Color32::from_rgb(200, 120, 60));
        if egui::color_picker::color_picker_color32(ui, &mut c, egui::color_picker::Alpha::Opaque) {
            picked = Some([c.r(), c.g(), c.b()]);
        }
    }
    ui.data_mut(|m| m.insert_temp(id, open));
    picked
}

fn rename_box(ui: &mut egui::Ui, text: &mut String, cmds: &mut Vec<Cmd>) {
    let r = ui.add(egui::TextEdit::singleline(text).desired_width(170.0));
    r.request_focus();
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        cmds.push(Cmd::CancelRename);
    } else if r.lost_focus() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        cmds.push(Cmd::CommitRename);
    }
}

fn color_dot(ui: &mut egui::Ui, c: [u8; 3]) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), Sense::hover());
    ui.painter().circle(r.center(), 5.0, Color32::from_rgb(c[0], c[1], c[2]), egui::Stroke::new(1.0, Color32::from_gray(90)));
}

/// Nút con mắt: tô đậm (hiện hết), nửa đậm nửa xám (hiện một phần), xám (tắt).
fn eye(ui: &mut egui::Ui, state: Eye) -> egui::Response {
    let on = ui.visuals().text_color();
    let off = Color32::from_gray(185);
    let color = if state == Eye::Full { on } else { off };
    let r = ui.add(egui::Button::new(RichText::new("\u{E220}").color(color)).frame(false));
    if state == Eye::Partial && ui.is_rect_visible(r.rect) {
        // Vẽ lại nửa trái bằng màu đậm.
        let font = egui::TextStyle::Button.resolve(ui.style());
        let g = ui.painter().layout_no_wrap("\u{E220}".into(), font, on);
        let pos = r.rect.center() - g.size() / 2.0;
        let mut half = r.rect;
        half.max.x = r.rect.center().x;
        ui.painter().with_clip_rect(half.intersect(ui.clip_rect())).galley(pos, g, on);
    }
    r.on_hover_text(match state {
        Eye::Full => tr("Đang hiện – bấm để ẩn"),
        Eye::Partial => tr("Đang hiện một phần – bấm để hiện hết"),
        Eye::Off => tr("Đang ẩn – bấm để hiện"),
    })
}

/// Áp các lệnh đã thu thập; trả về thao tác cho app.
fn apply(dir: &mut Directory, cmds: Vec<Cmd>) -> Vec<DirAction> {
    let mut out = Vec::new();
    for cmd in cmds {
        match cmd {
            Cmd::ToggleFile(id) => {
                let eye = dir.file(id).map(|f| dir.file_eye(f));
                if eye == Some(Eye::Partial) {
                    out.push(DirAction::ShowElements(vec![id]));
                } else if let Some(f) = dir.file_mut(id) {
                    f.visible = !f.visible;
                    // Bật file nằm trong thư mục đang tắt: bật luôn các thư mục chứa nó.
                    if f.visible {
                        let mut p = f.folder;
                        while let Some(fid) = p {
                            let Some(fo) = dir.folders.iter_mut().find(|x| x.id == fid) else { break };
                            fo.visible = true;
                            p = fo.parent;
                        }
                    }
                }
                out.push(DirAction::VisibilityChanged);
            }
            Cmd::EyeFolder(folder) => {
                let ids = dir.files_under(folder);
                if dir.folder_eye(folder) == Eye::Full {
                    // Tắt hết: tắt từng file (giữ cờ thư mục bật để bật lại từng file được).
                    for id in &ids {
                        if let Some(f) = dir.file_mut(*id) {
                            f.visible = false;
                        }
                    }
                    if ids.is_empty() {
                        if let Some(fid) = folder {
                            if let Some(fo) = dir.folders.iter_mut().find(|x| x.id == fid) {
                                fo.visible = false;
                            }
                        }
                    }
                } else {
                    // Hiện hết: bật thư mục (và thư mục cha, con), bật file, nạp file chưa mở,
                    // hiện lại cấu kiện bị ẩn.
                    let mut p = folder;
                    while let Some(fid) = p {
                        let Some(fo) = dir.folders.iter_mut().find(|x| x.id == fid) else { break };
                        fo.visible = true;
                        p = fo.parent;
                    }
                    let mut stack = vec![folder];
                    while let Some(p) = stack.pop() {
                        for fo in dir.folders.iter_mut().filter(|f| f.parent == p) {
                            fo.visible = true;
                            stack.push(Some(fo.id));
                        }
                    }
                    let mut partial = Vec::new();
                    for id in &ids {
                        let Some(f) = dir.file_mut(*id) else { continue };
                        f.visible = true;
                        if f.part.is_none() {
                            out.push(DirAction::Reload(*id));
                        } else if dir.partial_files.contains(id) {
                            partial.push(*id);
                        }
                    }
                    if !partial.is_empty() {
                        out.push(DirAction::ShowElements(partial));
                    }
                }
                out.push(DirAction::VisibilityChanged);
            }
            Cmd::StartRename(item) => {
                let allowed = match item {
                    Item::File(id) => dir.file(id).is_some_and(|f| f.remote.is_none() || dir.can_edit_in(f.folder)),
                    Item::Folder(id) => dir.can_edit_in(Some(id)),
                };
                if !allowed {
                    out.push(DirAction::NoRight);
                    continue;
                }
                let name = match item {
                    Item::File(id) => dir.file(id).map(|f| f.display().to_owned()),
                    Item::Folder(id) => dir.folder(id).map(|f| f.name.clone()),
                };
                dir.renaming = name.map(|n| (item, n));
            }
            Cmd::CancelRename => dir.renaming = None,
            Cmd::CommitRename => {
                if let Some((item, text)) = dir.renaming.take() {
                    let text = text.trim().to_owned();
                    match item {
                        Item::File(id) => {
                            if let Some(f) = dir.file_mut(id) {
                                f.label = (!text.is_empty() && text != f.name).then_some(text);
                            }
                        }
                        Item::Folder(id) => {
                            if let (false, Some(f)) = (text.is_empty(), dir.folders.iter_mut().find(|f| f.id == id)) {
                                f.name = text;
                            }
                        }
                    }
                }
            }
            Cmd::ClickFile(id, add) => {
                let sel = &mut dir.selected_files;
                if add {
                    if let Some(i) = sel.iter().position(|s| *s == id) {
                        sel.remove(i);
                    } else {
                        sel.push(id);
                    }
                } else if sel.as_slice() == [id] {
                    sel.clear();
                } else {
                    *sel = vec![id];
                }
                out.push(DirAction::Select(sel.clone()));
            }
            Cmd::Move(Item::File(id), target) => {
                // Kéo một file đang nằm trong lựa chọn: chuyển cả các file đang chọn.
                let ids = if dir.selected_files.contains(&id) { dir.selected_files.clone() } else { vec![id] };
                let mut denied = false;
                for id in ids {
                    // File của dự án: chỉ chuyển giữa hai thư mục mình được sửa.
                    let ok = dir.file(id).is_some_and(|f| f.remote.is_none() || (dir.can_edit_in(f.folder) && dir.can_edit_in(target)));
                    if !ok {
                        denied = true;
                        continue;
                    }
                    if let Some(f) = dir.file_mut(id) {
                        f.folder = target;
                    }
                }
                if denied {
                    out.push(DirAction::NoRight);
                }
                out.push(DirAction::VisibilityChanged);
                out.push(DirAction::ColorsChanged);
            }
            Cmd::Move(Item::Folder(id), target) => {
                // Không cho thả thư mục vào chính nó hoặc thư mục con của nó.
                if target.is_some_and(|t| dir.is_within(t, id)) {
                    continue;
                }
                let old = dir.folder(id).and_then(|f| f.parent);
                if !(dir.can_edit_in(Some(id)) && dir.can_edit_in(old) && dir.can_edit_in(target)) {
                    out.push(DirAction::NoRight);
                    continue;
                }
                if let Some(f) = dir.folders.iter_mut().find(|f| f.id == id) {
                    f.parent = target;
                }
                out.push(DirAction::VisibilityChanged);
                out.push(DirAction::ColorsChanged);
            }
            Cmd::SetActive(a) => dir.active_folder = a,
            Cmd::NewFolder(parent) => {
                if !dir.can_edit_in(parent) {
                    out.push(DirAction::NoRight);
                    continue;
                }
                let id = dir.new_id();
                let name = (1..).map(|k| trf!("Thư mục {k}"; k = k)).find(|n| !dir.folders.iter().any(|f| &f.name == n)).unwrap();
                dir.folders.push(Folder { id, name: name.clone(), visible: true, parent, color: None, transparency: None });
                dir.renaming = Some((Item::Folder(id), name));
            }
            Cmd::DeleteFolder(id) if !(dir.can_edit_in(Some(id)) && dir.can_edit_in(dir.folder(id).and_then(|f| f.parent))) => {
                out.push(DirAction::NoRight);
            }
            Cmd::DeleteFolder(id) => {
                let gone = dir.subtree(id);
                let inside = |f: &ModelFile| f.folder.is_some_and(|fo| gone.contains(&fo));
                // File từ máy: bỏ khỏi danh sách. File của dự án: ra ngoài cùng (vẫn trên NAS).
                let local: Vec<u64> = dir.files.iter().filter(|f| inside(f) && f.remote.is_none()).map(|f| f.id).collect();
                for f in dir.files.iter_mut().filter(|f| f.remote.is_some() && f.folder.is_some_and(|fo| gone.contains(&fo))) {
                    f.folder = None;
                }
                dir.folders.retain(|f| !gone.contains(&f.id));
                if dir.active_folder.is_some_and(|a| gone.contains(&a)) {
                    dir.active_folder = None;
                }
                if !local.is_empty() {
                    out.push(DirAction::Discard(local));
                }
                out.push(DirAction::VisibilityChanged);
                out.push(DirAction::ColorsChanged);
            }
            Cmd::SetColor(Item::File(id), c) => {
                if let Some(f) = dir.file_mut(id) {
                    f.color = c;
                }
                out.push(DirAction::ColorsChanged);
            }
            Cmd::SetColor(Item::Folder(id), c) => {
                if let Some(f) = dir.folders.iter_mut().find(|f| f.id == id) {
                    f.color = c;
                }
                out.push(DirAction::ColorsChanged);
            }
            Cmd::SetTransparency(Item::File(id), t) => {
                if let Some(f) = dir.file_mut(id) {
                    f.transparency = t;
                }
                out.push(DirAction::ColorsChanged);
            }
            Cmd::SetTransparency(Item::Folder(id), t) => {
                if let Some(f) = dir.folders.iter_mut().find(|f| f.id == id) {
                    f.transparency = t;
                }
                out.push(DirAction::ColorsChanged);
            }
            Cmd::Solo(id) => {
                for f in &mut dir.files {
                    f.visible = f.id == id;
                }
                // Mọi thư mục chứa file đó phải đang bật.
                let mut cur = dir.file(id).and_then(|f| f.folder);
                let mut guard = 0;
                while let (Some(i), true) = (cur, guard < 64) {
                    cur = None;
                    if let Some(fo) = dir.folders.iter_mut().find(|f| f.id == i) {
                        fo.visible = true;
                        cur = fo.parent;
                    }
                    guard += 1;
                }
                out.push(DirAction::VisibilityChanged);
            }
            Cmd::Action(a) => out.push(a),
        }
    }
    out
}

#[cfg(test)]
mod tests {

    #[test]
    fn drop_target_is_the_deepest_folder() {
        use egui::{pos2, Rect};
        // Thư mục con (2) ghi trước thư mục cha (1), như khi vẽ.
        let rects = vec![(2, Rect::from_min_max(pos2(20.0, 40.0), pos2(300.0, 80.0))), (1, Rect::from_min_max(pos2(0.0, 0.0), pos2(300.0, 200.0)))];
        assert_eq!(super::deepest_at(&rects, pos2(100.0, 60.0)).map(|r| r.0), Some(2));
        assert_eq!(super::deepest_at(&rects, pos2(100.0, 150.0)).map(|r| r.0), Some(1));
        assert_eq!(super::deepest_at(&rects, pos2(400.0, 60.0)), None);
    }
    use super::*;

    #[test]
    fn sync_keeps_layout_and_loaded_files() {
        let mut d = Directory::with_folders(vec![Folder {
            id: 5,
            name: "STR".into(),
            visible: true,
            parent: None,
            color: None,
            transparency: Some(40),
        }]);
        d.meta.insert("1:a.ifc".into(), FileMeta { folder: Some(5), label: Some("Móng".into()), ..Default::default() });
        let listed = vec![("1:a.ifc".to_owned(), "a.ifc".to_owned(), 10), ("1:b.ifc".to_owned(), "b.ifc".to_owned(), 20)];
        d.sync_remote(&listed, |k| k.starts_with("1:"));
        assert_eq!(d.files.len(), 2);
        let a = d.files.iter().find(|f| f.name == "a.ifc").unwrap();
        assert_eq!((a.folder, a.display()), (Some(5), "Móng"));
        // Thư mục trong suốt 40 % → file bên trong kế thừa.
        assert_eq!(d.file_transparency(a), Some(40));

        // b.ifc bị xoá trên NAS: mục chưa nạp biến mất; mục của dự án khác giữ nguyên.
        d.files.push(ModelFile::remote_unloaded(99, "2:x.ifc".into(), "x.ifc".into(), 1));
        d.sync_remote(&listed[..1], |k| k.starts_with("1:"));
        let names: Vec<_> = d.files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["a.ifc", "x.ifc"]);

        // Đổi thư mục rồi ghi nhớ.
        d.files[0].folder = None;
        let l = d.layout();
        assert_eq!(l.files["1:a.ifc"].folder, None);
        assert_eq!(l.files["1:a.ifc"].label.as_deref(), Some("Móng"));
    }

    /// View nhớ con mắt: tắt đúng file đã tắt lúc lưu; file cần hiện thì bật cả thư mục chứa nó.
    #[test]
    fn view_eyes_round_trip() {
        let folder = |id, parent| Folder { id, name: format!("F{id}"), visible: true, parent, color: None, transparency: None };
        let mut d = Directory::with_folders(vec![folder(1, None), folder(2, Some(1))]);
        let part = |a: u32, b: u32| ifc_core::merge::Part { elements: a..b, property_sets: 0..0, vertices: 0..0, opaque: 0..0, transparent: 0..0 };
        for (i, (name, folder, p)) in [("a.ifc", None, part(0, 3)), ("b.ifc", Some(2), part(3, 5)), ("c.ifc", Some(2), part(5, 9))].into_iter().enumerate() {
            let mut f = ModelFile::remote_unloaded(i as u64 + 1, format!("1:{name}"), name.into(), 10);
            f.folder = folder;
            f.part = Some(p);
            d.files.push(f);
        }
        // Lúc lưu: tắt thư mục 1 (chứa b, c).
        d.folders[0].visible = false;
        let off = d.off_files();
        assert_eq!(off, ["b.ifc#10", "c.ifc#10"]);
        assert_eq!(d.hidden_ranges(), [3..5, 5..9]);
        // Sau đó bật lại hết, rồi mở view: b, c tắt lại.
        d.folders[0].visible = true;
        d.apply_off_files(&off);
        assert_eq!(d.hidden_ranges(), [3..5, 5..9]);
        // View chỉ tắt a: thư mục 1 đang tắt phải bật lại để b, c hiện.
        d.folders[0].visible = false;
        d.apply_off_files(&["a.ifc#10".to_owned()]);
        assert_eq!(d.hidden_ranges(), [0..3]);
        assert!(d.folders.iter().all(|f| f.visible));
    }
}
