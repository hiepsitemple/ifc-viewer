//! Cửa sổ "Quyền truy cập" của một thư mục trong Directory (Quản lý dự án).
//!
//! Mỗi thành viên (người hoặc nhóm) có thể được đặt riêng: Không thấy / Xem / Sửa. Không đặt
//! thì kế thừa thư mục cha, tới thư mục gốc thì theo quyền trong dự án. Server tự kiểm tra
//! quyền này ở mọi chỗ (danh sách file, tải xuống, tải lên, ghi chú…).

use api_types::{FolderGrant, FolderRole, Role, ROOT_FOLDER};
use eframe::egui;

use crate::app::ViewerApp;
use crate::i18n::tr;

#[derive(Default)]
pub struct FolderAccessState {
    /// Thư mục đang mở cửa sổ (`0` = gốc) và tên của nó.
    pub open: Option<(u64, String)>,
    /// Dự án của `grants`.
    pub project: i64,
    pub grants: Vec<FolderGrant>,
    pub loaded: bool,
}

impl ViewerApp {
    pub(crate) fn open_folder_access(&mut self, folder: Option<u64>, name: String) {
        let p = self.server.settings.project;
        self.folder_access.open = Some((folder.unwrap_or(ROOT_FOLDER), name));
        self.refresh_folder_grants(p);
        if self.server.members.loaded_for != p {
            self.server.members.loaded_for = p;
            self.server.members.project = p;
            self.server.members.members.clear();
            self.io.project_members(&self.server.settings, p);
        }
    }

    /// Tải lại quyền thư mục của dự án `p` (để hiện biểu tượng khoá).
    pub(crate) fn refresh_folder_grants(&mut self, p: i64) {
        if self.folder_access.project != p {
            self.folder_access.project = p;
            self.folder_access.grants.clear();
            self.folder_access.loaded = false;
        }
        self.io.folder_grants(&self.server.settings, p);
    }
}

fn label(r: Option<FolderRole>) -> &'static str {
    match r {
        None => tr("Kế thừa"),
        Some(FolderRole::None) => tr("Không thấy"),
        Some(FolderRole::Viewer) => tr("Xem"),
        Some(FolderRole::Editor) => tr("Sửa"),
    }
}

pub(crate) fn folder_access_window(app: &mut ViewerApp, ctx: &egui::Context) {
    let Some((folder, name)) = app.folder_access.open.clone() else { return };
    let project = app.server.settings.project;
    let mut open = true;
    let mut set: Option<FolderGrant> = None;
    egui::Window::new(format!("{} {}", egui_phosphor::fill::LOCK_SIMPLE, trf!("Quyền truy cập: {}", name)))
        .id(egui::Id::unique("folder-access-window"))
        .open(&mut open)
        .collapsible(false)
        .default_width(460.0)
        .show(ctx, |ui| {
            ui.weak(tr("Không đặt riêng thì kế thừa thư mục cha; ở thư mục gốc thì theo quyền trong dự án. Thư mục con kế thừa quyền đặt ở đây."));
            ui.weak(tr("Ví dụ thầu phụ kết cấu: đặt \"Không thấy\" ở thư mục gốc và \"Sửa\" ở thư mục STR."));
            ui.add_space(6.0);
            if app.folder_access.project != project || !app.folder_access.loaded {
                ui.spinner();
                return;
            }
            let members = app.server.members.members.clone();
            if members.is_empty() {
                ui.spinner();
                return;
            }
            egui::Grid::new("folder-access-grid").num_columns(3).striped(true).spacing([12.0, 6.0]).show(ui, |ui| {
                ui.strong(tr("Thành viên"));
                ui.strong(tr("Quyền trong dự án"));
                ui.strong(tr("Thư mục này"));
                ui.end_row();
                for m in &members {
                    let icon = if m.team_id.is_some() { egui_phosphor::fill::USERS } else { egui_phosphor::fill::USER };
                    ui.label(format!("{icon} {}", m.name));
                    ui.label(tr(m.role.label()));
                    if m.role == Role::Manager {
                        ui.weak(tr("luôn thấy và sửa hết"));
                        ui.end_row();
                        continue;
                    }
                    let current = app
                        .folder_access
                        .grants
                        .iter()
                        .find(|g| g.folder == folder && g.user_id == m.user_id && g.team_id == m.team_id)
                        .and_then(|g| g.role);
                    let mut pick = current;
                    egui::ComboBox::from_id_salt(("folder-access", folder, m.user_id, m.team_id))
                        .selected_text(label(pick))
                        .show_ui(ui, |ui| {
                            for r in [None, Some(FolderRole::None), Some(FolderRole::Viewer), Some(FolderRole::Editor)] {
                                ui.selectable_value(&mut pick, r, label(r));
                            }
                        });
                    if pick != current {
                        set = Some(FolderGrant { folder, user_id: m.user_id, team_id: m.team_id, role: pick });
                    }
                    ui.end_row();
                }
            });
            ui.add_space(4.0);
            ui.weak(tr("Người không có licence Pro chỉ được Xem ở dự án thứ 6 trở đi, dù được đặt Sửa."));
        });
    if let Some(g) = set {
        app.io.set_folder_grant(&app.server.settings, project, &g);
    }
    if !open {
        app.folder_access.open = None;
    }
}
