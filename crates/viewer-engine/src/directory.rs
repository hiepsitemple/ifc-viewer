//! Tab "Directory": các file đang xem cùng lúc, xếp theo cây thư mục (kiến trúc, kết cấu,
//! điện nước…), bật/tắt từng file hoặc cả thư mục, kéo thả file và thư mục, tô màu.

use std::ops::Range;
use std::sync::Arc;

use egui::{Color32, Pos2, Rect, RichText, Sense};
use ifc_core::merge::Part;
use ifc_core::ElementIndex;
use serde::{Deserialize, Serialize};

/// Một file trong tab Directory (đang nạp vào cảnh, hoặc đã unload).
pub struct ModelFile {
    pub id: u64,
    /// Tên file gốc (dùng để nhận diện, lưu view).
    pub name: String,
    /// Tên hiển thị do người dùng đặt lại.
    pub label: Option<String>,
    pub size: usize,
    /// Đường dẫn trên NAS nếu mở từ NAS.
    pub remote: Option<String>,
    /// Nội dung file (chỉ giữ với file mở từ máy: để tải lại sau khi unload, hoặc tải lên NAS).
    pub bytes: Option<Arc<Vec<u8>>>,
    /// Vị trí của file trong mô hình chung; `None` khi đã unload.
    pub part: Option<Part>,
    pub visible: bool,
    pub folder: Option<u64>,
    pub triangles: usize,
    pub color: Option<[u8; 3]>,
    /// Làm trong suốt cả file (để so sánh hai mô hình chồng lên nhau).
    pub ghost: bool,
}

impl ModelFile {
    pub fn display(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.name)
    }

    pub fn contains(&self, e: ElementIndex) -> bool {
        self.part.as_ref().is_some_and(|p| p.contains(e))
    }
}

/// Thư mục để xếp file (lưu lại giữa các lần mở trình duyệt).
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
}

fn yes() -> bool {
    true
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
    next_id: u64,
    /// Mục đang đổi tên và chữ đang gõ.
    renaming: Option<(Item, String)>,
    /// Thư mục đang chọn: file thêm mới / thả vào cửa sổ sẽ vào đây.
    pub active_folder: Option<u64>,
    /// File đang chọn (bấm tên file).
    pub selected_file: Option<u64>,
    /// Vùng màn hình của từng thư mục ở khung hình trước (để biết file từ máy được thả vào đâu).
    folder_rects: Vec<(u64, Rect)>,
}

/// Thao tác app thực hiện sau khi vẽ tab (cần GPU / cảnh).
pub enum DirAction {
    /// Bật/tắt hoặc xếp lại: áp lại phần bị ẩn vào cảnh.
    VisibilityChanged,
    /// Đổi màu file/thư mục.
    ColorsChanged,
    /// Chọn file trên máy để thêm vào thư mục (None = ngoài cùng).
    AddFiles(Option<u64>),
    /// Bỏ file khỏi cảnh nhưng giữ trong danh sách.
    Unload(u64),
    /// Nạp lại file đã unload.
    Reload(u64),
    /// Xoá file khỏi danh sách (và khỏi cảnh).
    Delete(Vec<u64>),
    /// Phóng camera tới file.
    Fit(u64),
    /// Chọn toàn bộ cấu kiện của file (None: bỏ chọn).
    Select(Option<u64>),
}

impl Directory {
    pub fn with_folders(folders: Vec<Folder>) -> Self {
        let next_id = folders.iter().map(|f| f.id + 1).max().unwrap_or(1);
        Self { folders, next_id, ..Default::default() }
    }

    pub fn new_id(&mut self) -> u64 {
        self.next_id = self.next_id.max(1);
        let id = self.next_id;
        self.next_id += 1;
        id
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

    /// Màu áp cho file: màu riêng, hoặc màu của thư mục gần nhất có đặt màu.
    fn file_color(&self, f: &ModelFile) -> Option<[u8; 3]> {
        if f.color.is_some() {
            return f.color;
        }
        let mut cur = f.folder;
        let mut guard = 0;
        while let (Some(i), true) = (cur, guard < 64) {
            let fo = self.folder(i)?;
            if fo.color.is_some() {
                return fo.color;
            }
            cur = fo.parent;
            guard += 1;
        }
        None
    }

    /// File có đang hiện không (tính cả con mắt của các thư mục chứa nó).
    pub fn is_shown(&self, f: &ModelFile) -> bool {
        f.part.is_some() && f.visible && self.folder_shown(f.folder)
    }

    pub fn loaded(&self) -> impl Iterator<Item = &ModelFile> {
        self.files.iter().filter(|f| f.part.is_some())
    }

    /// Đoạn phần tử của các file đang tắt.
    pub fn hidden_ranges(&self) -> Vec<Range<u32>> {
        self.loaded().filter(|f| !self.is_shown(f)).filter_map(|f| f.part.as_ref().map(|p| p.elements.clone())).collect()
    }

    /// Màu theo file (đoạn phần tử, màu).
    pub fn color_ranges(&self) -> Vec<(Range<u32>, [u8; 3])> {
        self.loaded().filter_map(|f| Some((f.part.as_ref()?.elements.clone(), self.file_color(f)?))).collect()
    }

    /// Đoạn phần tử của các file đang làm trong suốt.
    pub fn ghost_ranges(&self) -> Vec<Range<u32>> {
        self.loaded().filter(|f| f.ghost).filter_map(|f| f.part.as_ref().map(|p| p.elements.clone())).collect()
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
            [f, rest @ ..] => format!("{} + {} file", f.display(), rest.len()),
        }
    }

    /// Khoá của tập file đang nạp (để lưu view theo tập file).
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

    fn shift_after(&mut self, removed: &Part) {
        for f in &mut self.files {
            if let Some(p) = &mut f.part {
                if p.elements.start >= removed.elements.end {
                    *p = p.after_removal(removed);
                }
            }
        }
        if self.selected_file.is_some_and(|s| self.file(s).is_none_or(|f| f.part.is_none())) {
            self.selected_file = None;
        }
    }

    /// File đã unload có cùng tên và kích thước (để gắn lại khi nạp lại).
    pub fn unloaded_match(&self, name: &str, size: usize) -> Option<u64> {
        self.files.iter().find(|f| f.part.is_none() && f.name == name && f.size == size).map(|f| f.id)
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
        // Thư mục con được vẽ sau thư mục cha → lấy cái cuối cùng chứa điểm.
        self.folder_rects.iter().rev().find(|(_, r)| r.contains(p)).map(|(id, _)| *id)
    }

    pub fn folder_name(&self, id: Option<u64>) -> String {
        id.and_then(|i| self.folder(i)).map(|f| f.name.clone()).unwrap_or_else(|| "(ngoài cùng)".into())
    }
}

/// Lệnh thu thập khi vẽ, áp dụng sau (tránh mượn `Directory` hai lần).
enum Cmd {
    ToggleFile(u64),
    ToggleFolder(u64),
    StartRename(Item),
    CommitRename,
    CancelRename,
    Move(Item, Option<u64>),
    SetActive(Option<u64>),
    NewFolder(Option<u64>),
    DeleteFolder(u64),
    SetColor(Item, Option<[u8; 3]>),
    ToggleGhost(u64),
    Solo(u64),
    Action(DirAction),
}

/// Vẽ tab Directory. `loading`: mô tả việc đang nạp (nếu có).
pub fn directory_ui(ui: &mut egui::Ui, dir: &mut Directory, loading: Option<String>) -> Vec<DirAction> {
    let mut cmds: Vec<Cmd> = Vec::new();
    let mut renaming = dir.renaming.take();
    let mut rects: Vec<(u64, Rect)> = Vec::new();

    ui.horizontal_wrapped(|ui| {
        let into = dir.active_folder;
        if ui
            .button("➕ Thêm file")
            .on_hover_text(format!("Chọn một hoặc nhiều file .ifc, thêm vào: {}", dir.folder_name(into)))
            .clicked()
        {
            cmds.push(Cmd::Action(DirAction::AddFiles(into)));
        }
        if ui.button("📁 Thư mục mới").clicked() {
            cmds.push(Cmd::NewFolder(None));
        }
    });
    ui.weak("Kéo thả file .ifc vào cửa sổ để thêm; thả lên một thư mục để vào thẳng thư mục đó. Kéo tên file / thư mục để xếp lại.");
    if let Some(a) = dir.active_folder {
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("➜ File mới sẽ vào: 📁 {}", dir.folder_name(Some(a)))).color(Color32::from_rgb(30, 100, 200)));
            if ui.small_button("✖").on_hover_text("Bỏ chọn thư mục").clicked() {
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

    egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
        folder_children(ui, dir, None, &mut renaming, &mut cmds, &mut rects);
        if dir.files.is_empty() {
            ui.add_space(8.0);
            ui.weak("Chưa có file nào.");
        }
        // Vùng thả để đưa file / thư mục ra ngoài cùng.
        if !dir.folders.is_empty() {
            ui.add_space(6.0);
            let (_, payload) = ui.dnd_drop_zone::<Item, ()>(egui::Frame::group(ui.style()), |ui| {
                ui.set_min_width(ui.available_width());
                ui.weak("Thả vào đây để đưa ra ngoài cùng");
            });
            if let Some(item) = payload {
                cmds.push(Cmd::Move(*item, None));
            }
        }
        // Bấm vào chỗ trống: bỏ chọn file.
        let rest = ui.allocate_response(ui.available_size().max(egui::vec2(0.0, 40.0)), Sense::click());
        if rest.clicked() {
            cmds.push(Cmd::Action(DirAction::Select(None)));
        }
    });

    dir.folder_rects = rects;
    dir.renaming = renaming;
    apply(dir, cmds)
}

/// Vẽ các thư mục con và file của thư mục `parent`.
fn folder_children(
    ui: &mut egui::Ui,
    dir: &Directory,
    parent: Option<u64>,
    renaming: &mut Option<(Item, String)>,
    cmds: &mut Vec<Cmd>,
    rects: &mut Vec<(u64, Rect)>,
) {
    for folder in dir.folders.iter().filter(|f| f.parent == parent) {
        folder_block(ui, dir, folder, renaming, cmds, rects);
    }
    for f in dir.files.iter().filter(|f| f.folder == parent) {
        file_row(ui, dir, f, renaming, cmds);
    }
}

fn folder_block(
    ui: &mut egui::Ui,
    dir: &Directory,
    folder: &Folder,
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
        if eye(ui, folder.visible).clicked() {
            cmds.push(Cmd::ToggleFolder(folder.id));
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
        let mut text = RichText::new(format!("📁 {}  ({n_files})", folder.name)).strong();
        if active {
            text = text.color(Color32::from_rgb(30, 100, 200));
        } else if !shown {
            text = text.color(Color32::from_gray(150));
        }
        let r = ui
            .add(egui::Label::new(text).selectable(false).sense(Sense::click_and_drag()))
            .on_hover_text("Bấm: chọn làm nơi thêm file · bấm đúp: đổi tên · kéo: chuyển vào thư mục khác");
        r.dnd_set_drag_payload(Item::Folder(folder.id));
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
        folder_children(ui, dir, Some(folder.id), renaming, cmds, rects);
        let empty = !dir.folders.iter().any(|f| f.parent == Some(folder.id)) && n_files == 0;
        if empty && cmds.len() == before {
            ui.weak("(trống – kéo file vào đây)");
        }
    });

    // Cả khối thư mục (dòng tên + nội dung) là đích thả.
    let mut block = header.response.rect;
    if let Some(b) = &body {
        block = block.union(b.response.rect);
    }
    rects.push((folder.id, block));
    let zone = ui.interact(header.response.rect, id.with("drop"), Sense::hover());
    if let Some(item) = zone.dnd_release_payload::<Item>() {
        cmds.push(Cmd::Move(*item, Some(folder.id)));
    }
    if zone.dnd_hover_payload::<Item>().is_some() {
        ui.painter().rect_stroke(
            header.response.rect,
            4.0,
            egui::Stroke::new(2.0, Color32::from_rgb(40, 120, 220)),
            egui::StrokeKind::Inside,
        );
    }
}

fn folder_menu(ui: &mut egui::Ui, dir: &Directory, folder: &Folder, cmds: &mut Vec<Cmd>) {
    if ui.button("➕ Thêm file vào thư mục này…").clicked() {
        cmds.push(Cmd::Action(DirAction::AddFiles(Some(folder.id))));
        ui.close();
    }
    if ui.button("📁 Thư mục con mới").clicked() {
        cmds.push(Cmd::NewFolder(Some(folder.id)));
        ui.close();
    }
    if ui.button("✏ Đổi tên").clicked() {
        cmds.push(Cmd::StartRename(Item::Folder(folder.id)));
        ui.close();
    }
    color_menu(ui, Item::Folder(folder.id), folder.color, cmds);
    ui.separator();
    let files = dir.subtree(folder.id);
    let n = dir.files.iter().filter(|f| f.folder.is_some_and(|fo| files.contains(&fo))).count();
    ui.menu_button("🗑 Xoá thư mục…", |ui| {
        ui.label(format!("Xoá \"{}\", các thư mục con và {n} file bên trong?", folder.name));
        if ui.button(RichText::new("Xoá").color(Color32::from_rgb(190, 40, 40))).clicked() {
            cmds.push(Cmd::DeleteFolder(folder.id));
            ui.close();
        }
    });
}

fn file_row(ui: &mut egui::Ui, dir: &Directory, f: &ModelFile, renaming: &mut Option<(Item, String)>, cmds: &mut Vec<Cmd>) {
    ui.horizontal(|ui| {
        let loaded = f.part.is_some();
        if loaded {
            if eye(ui, f.visible).clicked() {
                cmds.push(Cmd::ToggleFile(f.id));
            }
        } else {
            ui.add_enabled(false, egui::Button::new("👁").frame(false)).on_disabled_hover_text("Đã unload");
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
        let selected = dir.selected_file == Some(f.id);
        let mut text = RichText::new(format!("📄 {}{}", f.display(), if f.ghost { "  👻" } else { "" }));
        if !loaded {
            text = RichText::new(format!("📄 {}  (đã unload)", f.display())).italics().color(Color32::from_gray(150));
        } else if !dir.is_shown(f) {
            text = text.color(Color32::from_gray(150));
        }
        let r = ui
            .add(egui::Button::selectable(selected, text).sense(Sense::click_and_drag()))
            .on_hover_text(format!(
                "{}\n{:.1} MB · {} tam giác{}{}\nBấm: chọn toàn bộ cấu kiện · bấm đúp: phóng tới · kéo vào thư mục để xếp",
                f.name,
                f.size as f64 / 1e6,
                f.triangles,
                f.part.as_ref().map(|p| format!(" · {} phần tử", p.elements.end - p.elements.start)).unwrap_or_default(),
                f.remote.as_ref().map(|r| format!("\nTrên NAS: {}", crate::io::split_remote(r).1)).unwrap_or_default(),
            ));
        r.dnd_set_drag_payload(Item::File(f.id));
        if r.clicked() && loaded {
            cmds.push(Cmd::Action(DirAction::Select(if selected { None } else { Some(f.id) })));
        }
        if r.double_clicked() && loaded {
            cmds.push(Cmd::Action(DirAction::Fit(f.id)));
        }
        r.context_menu(|ui| file_menu(ui, dir, f, cmds));
    });
}

fn file_menu(ui: &mut egui::Ui, dir: &Directory, f: &ModelFile, cmds: &mut Vec<Cmd>) {
    let loaded = f.part.is_some();
    if loaded {
        if ui.button("☑ Chọn toàn bộ cấu kiện").clicked() {
            cmds.push(Cmd::Action(DirAction::Select(Some(f.id))));
            ui.close();
        }
        if ui.button("🔍 Phóng tới file này").clicked() {
            cmds.push(Cmd::Action(DirAction::Fit(f.id)));
            ui.close();
        }
        if ui.button("🎯 Chỉ hiện file này").clicked() {
            cmds.push(Cmd::Solo(f.id));
            ui.close();
        }
    }
    if ui.button("✏ Đổi tên").clicked() {
        cmds.push(Cmd::StartRename(Item::File(f.id)));
        ui.close();
    }
    color_menu(ui, Item::File(f.id), f.color, cmds);
    if loaded {
        let text = if f.ghost { "👻 Bỏ trong suốt file này" } else { "👻 Làm trong suốt file này (để so sánh)" };
        if ui.button(text).clicked() {
            cmds.push(Cmd::ToggleGhost(f.id));
            ui.close();
        }
    }
    if !dir.folders.is_empty() {
        ui.menu_button("📁 Chuyển vào thư mục", |ui| {
            for fo in &dir.folders {
                if ui.add_enabled(f.folder != Some(fo.id), egui::Button::new(&fo.name)).clicked() {
                    cmds.push(Cmd::Move(Item::File(f.id), Some(fo.id)));
                    ui.close();
                }
            }
            if f.folder.is_some() && ui.button("(ngoài cùng)").clicked() {
                cmds.push(Cmd::Move(Item::File(f.id), None));
                ui.close();
            }
        });
    }
    ui.separator();
    if loaded {
        if ui.button("⏏ Unload (bỏ khỏi mô hình, giữ trong danh sách)").clicked() {
            cmds.push(Cmd::Action(DirAction::Unload(f.id)));
            ui.close();
        }
    } else {
        let can = f.bytes.is_some() || f.remote.is_some();
        if ui.add_enabled(can, egui::Button::new("⟳ Nạp lại")).clicked() {
            cmds.push(Cmd::Action(DirAction::Reload(f.id)));
            ui.close();
        }
    }
    if ui.button(RichText::new("🗑 Xoá file khỏi danh sách").color(Color32::from_rgb(190, 40, 40))).clicked() {
        cmds.push(Cmd::Action(DirAction::Delete(vec![f.id])));
        ui.close();
    }
}

/// Menu chọn màu (bảng chọn màu ngay trong menu).
fn color_menu(ui: &mut egui::Ui, item: Item, current: Option<[u8; 3]>, cmds: &mut Vec<Cmd>) {
    ui.menu_button("🎨 Màu hiển thị", |ui| {
        let mut c = current.map(|c| Color32::from_rgb(c[0], c[1], c[2])).unwrap_or(Color32::from_rgb(200, 120, 60));
        if egui::color_picker::color_picker_color32(ui, &mut c, egui::color_picker::Alpha::Opaque) {
            cmds.push(Cmd::SetColor(item, Some([c.r(), c.g(), c.b()])));
        }
        if current.is_some() && ui.button("Bỏ màu (dùng màu gốc)").clicked() {
            cmds.push(Cmd::SetColor(item, None));
            ui.close();
        }
    });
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

/// Nút con mắt bật/tắt.
fn eye(ui: &mut egui::Ui, on: bool) -> egui::Response {
    let text = if on { RichText::new("👁") } else { RichText::new("👁").color(Color32::from_gray(185)) };
    ui.add(egui::Button::new(text).frame(false)).on_hover_text(if on { "Đang hiện – bấm để ẩn" } else { "Đang ẩn – bấm để hiện" })
}

/// Áp các lệnh đã thu thập; trả về thao tác cho app.
fn apply(dir: &mut Directory, cmds: Vec<Cmd>) -> Vec<DirAction> {
    let mut out = Vec::new();
    for cmd in cmds {
        match cmd {
            Cmd::ToggleFile(id) => {
                if let Some(f) = dir.file_mut(id) {
                    f.visible = !f.visible;
                }
                out.push(DirAction::VisibilityChanged);
            }
            Cmd::ToggleFolder(id) => {
                if let Some(f) = dir.folders.iter_mut().find(|f| f.id == id) {
                    f.visible = !f.visible;
                }
                out.push(DirAction::VisibilityChanged);
            }
            Cmd::StartRename(item) => {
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
            Cmd::Move(Item::File(id), target) => {
                if let Some(f) = dir.file_mut(id) {
                    f.folder = target;
                }
                out.push(DirAction::VisibilityChanged);
                out.push(DirAction::ColorsChanged);
            }
            Cmd::Move(Item::Folder(id), target) => {
                // Không cho thả thư mục vào chính nó hoặc thư mục con của nó.
                if target.is_some_and(|t| dir.is_within(t, id)) {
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
                let id = dir.new_id();
                let name = (1..).map(|k| format!("Thư mục {k}")).find(|n| !dir.folders.iter().any(|f| &f.name == n)).unwrap();
                dir.folders.push(Folder { id, name: name.clone(), visible: true, parent, color: None });
                dir.renaming = Some((Item::Folder(id), name));
            }
            Cmd::DeleteFolder(id) => {
                let gone = dir.subtree(id);
                let files: Vec<u64> =
                    dir.files.iter().filter(|f| f.folder.is_some_and(|fo| gone.contains(&fo))).map(|f| f.id).collect();
                dir.folders.retain(|f| !gone.contains(&f.id));
                if dir.active_folder.is_some_and(|a| gone.contains(&a)) {
                    dir.active_folder = None;
                }
                if !files.is_empty() {
                    out.push(DirAction::Delete(files));
                }
                out.push(DirAction::VisibilityChanged);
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
            Cmd::ToggleGhost(id) => {
                if let Some(f) = dir.file_mut(id) {
                    f.ghost = !f.ghost;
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
