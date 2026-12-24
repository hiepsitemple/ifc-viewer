//! Tab "Directory": các file đang xem cùng lúc, xếp theo thư mục (kiến trúc, kết cấu,
//! điện nước…), bật/tắt từng file hoặc cả thư mục.

use std::ops::Range;
use std::sync::Arc;

use egui::{Color32, RichText, Sense};
use ifc_core::merge::Part;
use ifc_core::ElementIndex;
use serde::{Deserialize, Serialize};

/// Một file đã nạp vào cảnh.
pub struct ModelFile {
    pub id: u64,
    pub name: String,
    pub size: usize,
    /// Đường dẫn trên NAS nếu mở từ NAS.
    pub remote: Option<String>,
    /// Nội dung file (chỉ giữ với file mở từ máy, để có thể tải lên NAS).
    pub bytes: Option<Arc<Vec<u8>>>,
    /// Vị trí của file trong mô hình chung.
    pub part: Part,
    pub visible: bool,
    pub folder: Option<u64>,
    pub triangles: usize,
}

/// Thư mục để xếp file. Chỉ lưu tên (giữ lại giữa các lần mở trình duyệt).
#[derive(Clone, Serialize, Deserialize)]
pub struct Folder {
    pub id: u64,
    pub name: String,
    #[serde(default = "yes")]
    pub visible: bool,
}

fn yes() -> bool {
    true
}

#[derive(Default)]
pub struct Directory {
    pub files: Vec<ModelFile>,
    pub folders: Vec<Folder>,
    next_id: u64,
    /// Thư mục đang đổi tên: (id, tên đang gõ).
    renaming: Option<(u64, String)>,
}

/// Thao tác chọn trong tab Directory, app thực hiện sau khi vẽ xong.
pub enum DirAction {
    /// Bật/tắt hiển thị (đã đổi trong `Directory`, app chỉ cần áp lại vào cảnh).
    VisibilityChanged,
    /// Chọn file trên máy để thêm vào cảnh.
    AddFiles,
    /// Gỡ file khỏi cảnh.
    Remove(u64),
    /// Chỉ hiện file này (tắt các file khác).
    Solo(u64),
    /// Phóng camera tới file.
    Fit(u64),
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

    fn folder_visible(&self, id: Option<u64>) -> bool {
        id.is_none_or(|id| self.folders.iter().find(|f| f.id == id).is_none_or(|f| f.visible))
    }

    /// File có đang hiện không (tính cả con mắt của thư mục chứa nó).
    pub fn is_shown(&self, f: &ModelFile) -> bool {
        f.visible && self.folder_visible(f.folder)
    }

    /// Đoạn phần tử của các file đang tắt.
    pub fn hidden_ranges(&self) -> Vec<Range<u32>> {
        self.files.iter().filter(|f| !self.is_shown(f)).map(|f| f.part.elements.clone()).collect()
    }

    /// File chứa phần tử `e`.
    pub fn file_of(&self, e: ElementIndex) -> Option<&ModelFile> {
        self.files.iter().find(|f| f.part.contains(e))
    }

    pub fn file(&self, id: u64) -> Option<&ModelFile> {
        self.files.iter().find(|f| f.id == id)
    }

    /// Tên hiển thị của cả cảnh.
    pub fn title(&self) -> String {
        match self.files.as_slice() {
            [] => String::new(),
            [f] => f.name.clone(),
            [f, rest @ ..] => format!("{} + {} file", f.name, rest.len()),
        }
    }

    /// Khoá của tập file đang mở (để lưu view theo tập file).
    pub fn key(&self) -> Option<String> {
        if self.files.is_empty() {
            return None;
        }
        Some(self.files.iter().map(|f| crate::views::file_key(&f.name, f.size)).collect::<Vec<_>>().join("|"))
    }

    /// Gỡ file `id` khỏi danh sách và dời vị trí các file phía sau. Trả về vị trí cũ của nó.
    pub fn take(&mut self, id: u64) -> Option<Part> {
        let i = self.files.iter().position(|f| f.id == id)?;
        let removed = self.files.remove(i).part;
        for f in &mut self.files[i..] {
            f.part = f.part.after_removal(&removed);
        }
        Some(removed)
    }
}

/// Vẽ tab Directory. `loading`: mô tả việc đang nạp (nếu có).
pub fn directory_ui(ui: &mut egui::Ui, dir: &mut Directory, loading: Option<String>) -> Vec<DirAction> {
    let mut actions = Vec::new();
    ui.horizontal_wrapped(|ui| {
        if ui.button("➕ Thêm file").on_hover_text("Chọn một hoặc nhiều file .ifc để xem cùng lúc").clicked() {
            actions.push(DirAction::AddFiles);
        }
        if ui.button("📁 Thư mục mới").clicked() {
            let id = dir.new_id();
            let name = (1..).map(|k| format!("Thư mục {k}")).find(|n| !dir.folders.iter().any(|f| &f.name == n)).unwrap();
            dir.folders.push(Folder { id, name: name.clone(), visible: true });
            dir.renaming = Some((id, name));
        }
    });
    ui.weak("Kéo thả file .ifc vào cửa sổ để thêm. Kéo tên file vào thư mục để xếp.");
    if let Some(text) = loading {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(text);
        });
    }
    ui.separator();

    // Kéo thả file giữa các thư mục: payload = id file; đích = Some(thư mục) hoặc None (gốc).
    let mut moved: Option<(u64, Option<u64>)> = None;
    let mut folder_cmd: Option<FolderCmd> = None;

    egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
        let folders = dir.folders.clone();
        for folder in &folders {
            let id = ui.make_persistent_id(("dir-folder", folder.id));
            let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true);
            let count = dir.files.iter().filter(|f| f.folder == Some(folder.id)).count();
            let header = ui.horizontal(|ui| {
                state.show_toggle_button(ui, egui::collapsing_header::paint_default_icon);
                if eye(ui, folder.visible).clicked() {
                    folder_cmd = Some(FolderCmd::Toggle(folder.id));
                }
                let renaming = dir.renaming.as_ref().is_some_and(|(r, _)| *r == folder.id);
                if renaming {
                    let (_, text) = dir.renaming.as_mut().unwrap();
                    let r = ui.add(egui::TextEdit::singleline(text).desired_width(140.0));
                    r.request_focus();
                    if r.lost_focus() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        folder_cmd = Some(FolderCmd::Rename(folder.id));
                    }
                    None
                } else {
                    let text = RichText::new(format!("📁 {}  ({count})", folder.name)).strong();
                    let r = ui.add(egui::Label::new(text).sense(Sense::click())).on_hover_text("Bấm đúp để đổi tên");
                    if r.double_clicked() {
                        folder_cmd = Some(FolderCmd::StartRename(folder.id));
                    }
                    r.context_menu(|ui| {
                        if ui.button("✏ Đổi tên").clicked() {
                            folder_cmd = Some(FolderCmd::StartRename(folder.id));
                            ui.close();
                        }
                        if ui.button("🗑 Xoá thư mục (giữ file)").clicked() {
                            folder_cmd = Some(FolderCmd::Delete(folder.id));
                            ui.close();
                        }
                    });
                    Some(r)
                }
            });
            // Thả file lên dòng thư mục.
            let drop_rect = header.response.rect;
            let zone = ui.interact(drop_rect, id.with("drop"), Sense::hover());
            if let Some(file) = zone.dnd_release_payload::<u64>() {
                moved = Some((*file, Some(folder.id)));
            }
            if zone.dnd_hover_payload::<u64>().is_some() {
                ui.painter().rect_stroke(drop_rect, 4.0, egui::Stroke::new(2.0, Color32::from_rgb(40, 120, 220)), egui::StrokeKind::Inside);
            }
            let _ = header.inner;
            state.show_body_indented(&header.response, ui, |ui| {
                let shown = folder.visible;
                let mut any = false;
                for f in dir.files.iter_mut().filter(|f| f.folder == Some(folder.id)) {
                    any = true;
                    file_row(ui, f, shown, &folders, &mut actions);
                }
                if !any {
                    ui.weak("(trống – kéo file vào đây)");
                }
            });
        }

        // File không nằm trong thư mục nào.
        for f in dir.files.iter_mut().filter(|f| f.folder.is_none()) {
            file_row(ui, f, true, &folders, &mut actions);
        }
        if dir.files.is_empty() {
            ui.add_space(8.0);
            ui.weak("Chưa có file nào.");
        }

        // Vùng thả để đưa file ra khỏi thư mục.
        if !folders.is_empty() && dir.files.iter().any(|f| f.folder.is_some()) {
            ui.add_space(6.0);
            let (_, payload) = ui.dnd_drop_zone::<u64, ()>(egui::Frame::group(ui.style()), |ui| {
                ui.set_min_width(ui.available_width());
                ui.weak("Thả vào đây để đưa file ra ngoài thư mục");
            });
            if let Some(file) = payload {
                moved = Some((*file, None));
            }
        }
    });

    // Áp các thay đổi sau khi vẽ.
    if let Some((file, folder)) = moved {
        if let Some(f) = dir.files.iter_mut().find(|f| f.id == file) {
            f.folder = folder;
            actions.push(DirAction::VisibilityChanged);
        }
    }
    for a in &actions {
        if let DirAction::Solo(id) = a {
            for f in &mut dir.files {
                f.visible = f.id == *id;
            }
            // Thư mục chứa file đó phải đang bật.
            let folder = dir.file(*id).and_then(|f| f.folder);
            for fo in &mut dir.folders {
                if Some(fo.id) == folder {
                    fo.visible = true;
                }
            }
        }
    }
    if let Some(cmd) = folder_cmd {
        match cmd {
            FolderCmd::Toggle(id) => {
                if let Some(f) = dir.folders.iter_mut().find(|f| f.id == id) {
                    f.visible = !f.visible;
                }
                actions.push(DirAction::VisibilityChanged);
            }
            FolderCmd::StartRename(id) => {
                let name = dir.folders.iter().find(|f| f.id == id).map(|f| f.name.clone()).unwrap_or_default();
                dir.renaming = Some((id, name));
            }
            FolderCmd::Rename(id) => {
                if let Some((_, text)) = dir.renaming.take() {
                    let text = text.trim();
                    if let (false, Some(f)) = (text.is_empty(), dir.folders.iter_mut().find(|f| f.id == id)) {
                        f.name = text.to_owned();
                    }
                }
            }
            FolderCmd::Delete(id) => {
                dir.folders.retain(|f| f.id != id);
                for f in &mut dir.files {
                    if f.folder == Some(id) {
                        f.folder = None;
                    }
                }
                actions.push(DirAction::VisibilityChanged);
            }
        }
    }
    actions
}

enum FolderCmd {
    Toggle(u64),
    StartRename(u64),
    Rename(u64),
    Delete(u64),
}

/// Nút con mắt bật/tắt.
fn eye(ui: &mut egui::Ui, on: bool) -> egui::Response {
    let text = if on { RichText::new("👁") } else { RichText::new("👁").color(Color32::from_gray(185)) };
    ui.add(egui::Button::new(text).frame(false)).on_hover_text(if on { "Đang hiện – bấm để ẩn" } else { "Đang ẩn – bấm để hiện" })
}

fn file_row(ui: &mut egui::Ui, f: &mut ModelFile, folder_shown: bool, folders: &[Folder], actions: &mut Vec<DirAction>) {
    ui.horizontal(|ui| {
        if eye(ui, f.visible).clicked() {
            f.visible = !f.visible;
            actions.push(DirAction::VisibilityChanged);
        }
        let mut text = RichText::new(format!("📄 {}", f.name));
        if !(f.visible && folder_shown) {
            text = text.color(Color32::from_gray(150));
        }
        let r = ui.add(egui::Label::new(text).truncate().sense(Sense::click_and_drag())).on_hover_text(format!(
            "{}\n{:.1} MB · {} tam giác · {} phần tử{}\nKéo vào thư mục để xếp · bấm đúp để phóng tới",
            f.name,
            f.size as f64 / 1e6,
            f.triangles,
            f.part.elements.end - f.part.elements.start,
            f.remote.as_ref().map(|r| format!("\nTrên NAS: {r}")).unwrap_or_default(),
        ));
        r.dnd_set_drag_payload(f.id);
        if r.double_clicked() {
            actions.push(DirAction::Fit(f.id));
        }
        r.context_menu(|ui| {
            if ui.button("🔍 Phóng tới file này").clicked() {
                actions.push(DirAction::Fit(f.id));
                ui.close();
            }
            if ui.button("🎯 Chỉ hiện file này").clicked() {
                actions.push(DirAction::Solo(f.id));
                actions.push(DirAction::VisibilityChanged);
                ui.close();
            }
            if !folders.is_empty() {
                ui.menu_button("📁 Chuyển vào thư mục", |ui| {
                    for fo in folders {
                        if ui.add_enabled(f.folder != Some(fo.id), egui::Button::new(&fo.name)).clicked() {
                            f.folder = Some(fo.id);
                            actions.push(DirAction::VisibilityChanged);
                            ui.close();
                        }
                    }
                    if f.folder.is_some() && ui.button("(ngoài thư mục)").clicked() {
                        f.folder = None;
                        actions.push(DirAction::VisibilityChanged);
                        ui.close();
                    }
                });
            }
            ui.separator();
            if ui.button("✖ Gỡ khỏi mô hình").clicked() {
                actions.push(DirAction::Remove(f.id));
                ui.close();
            }
        });
    });
}
