//! Cửa sổ "Thành viên dự án" (Quản lý dự án): ai, nhóm nào được vào dự án và với quyền gì.
//!
//! Tách khỏi trang quản trị hệ thống (chỉ admin): ở đây chỉ sửa được thành viên của dự án
//! đang mở.

use api_types::{People, ProjectMember, Role, SetProjectMember};

use crate::app::ViewerApp;

#[derive(Default)]
pub struct MembersState {
    pub open: bool,
    /// Dự án đang sửa.
    pub project: i64,
    pub members: Vec<ProjectMember>,
    pub people: People,
    /// Lựa chọn trong ô "Thêm": người hoặc nhóm.
    pub pick: Option<Pick>,
    pub role: Option<Role>,
    pub filter: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    User(i64),
    Team(i64),
}

impl ViewerApp {
    pub(crate) fn open_members(&mut self) {
        let project = self.server.settings.project;
        let m = &mut self.server.members;
        m.open = true;
        if m.project != project {
            m.members.clear();
            m.pick = None;
        }
        m.project = project;
        self.io.project_members(&self.server.settings, project);
        self.io.people(&self.server.settings);
    }
}

pub fn members_window(app: &mut ViewerApp, ctx: &egui::Context) {
    if !app.server.members.open {
        return;
    }
    let project = app.server.members.project;
    let title = app.server.projects.iter().find(|p| p.id == project).map(|p| p.name.clone()).unwrap_or_default();
    let me = app.server.me.as_ref().map(|m| (m.user.id, m.user.is_admin));
    let mut open = true;
    let mut set: Option<SetProjectMember> = None;
    let mut remove: Option<(Option<i64>, Option<i64>)> = None;
    egui::Window::new(format!("👥 Thành viên dự án: {title}"))
        .open(&mut open)
        .default_width(430.0)
        .collapsible(false)
        .show(ctx, |ui| {
            let st = &mut app.server.members;
            ui.weak("Chỉ những người và nhóm dưới đây thấy dự án này. Thêm cả một nhóm thì mọi thành viên của nhóm có quyền đó.");
            ui.add_space(4.0);
            egui::Grid::new("project-members").num_columns(3).striped(true).show(ui, |ui| {
                for m in &st.members {
                    let icon = if m.team_id.is_some() { "👥" } else { "👤" };
                    ui.label(format!("{icon} {}", m.name));
                    let is_me = me.is_some_and(|(id, admin)| !admin && m.user_id == Some(id));
                    if m.fixed {
                        ui.weak("Quản lý (chủ dự án)");
                        ui.label("");
                    } else {
                        let mut role = m.role;
                        ui.add_enabled_ui(!is_me, |ui| {
                            egui::ComboBox::from_id_salt(("pm-role", m.user_id, m.team_id)).selected_text(role.label()).show_ui(ui, |ui| {
                                for r in [Role::Viewer, Role::Editor, Role::Manager] {
                                    ui.selectable_value(&mut role, r, r.label());
                                }
                            });
                        });
                        if role != m.role {
                            set = Some(SetProjectMember { user_id: m.user_id, team_id: m.team_id, role });
                        }
                        if ui.add_enabled(!is_me, egui::Button::new("✖").small()).on_hover_text("Bỏ khỏi dự án").clicked() {
                            remove = Some((m.user_id, m.team_id));
                        }
                    }
                    ui.end_row();
                }
            });
            if st.members.is_empty() {
                ui.weak("Đang tải…");
            }
            ui.separator();
            ui.strong("➕ Thêm người hoặc nhóm");
            ui.horizontal(|ui| {
                ui.label("🔍");
                ui.add(egui::TextEdit::singleline(&mut st.filter).hint_text("tìm tên").desired_width(150.0));
            });
            let f = st.filter.to_lowercase();
            let label = |p: Pick, people: &People| match p {
                Pick::User(id) => people.users.iter().find(|u| u.id == id).map(|u| format!("👤 {} ({})", u.display_name, u.username)),
                Pick::Team(id) => people.teams.iter().find(|t| t.id == id).map(|t| format!("👥 Nhóm {}", t.name)),
            };
            let already = |p: Pick, members: &[ProjectMember]| match p {
                Pick::User(id) => members.iter().any(|m| m.user_id == Some(id)),
                Pick::Team(id) => members.iter().any(|m| m.team_id == Some(id)),
            };
            ui.horizontal(|ui| {
                let shown = st.pick.and_then(|p| label(p, &st.people)).unwrap_or_else(|| "(chọn)".into());
                egui::ComboBox::from_id_salt("pm-add").width(230.0).selected_text(shown).show_ui(ui, |ui| {
                    for t in st.people.teams.iter().filter(|t| f.is_empty() || t.name.to_lowercase().contains(&f)) {
                        let p = Pick::Team(t.id);
                        if !already(p, &st.members) {
                            ui.selectable_value(&mut st.pick, Some(p), format!("👥 Nhóm {}", t.name));
                        }
                    }
                    for u in st.people.users.iter().filter(|u| {
                        f.is_empty() || u.display_name.to_lowercase().contains(&f) || u.username.to_lowercase().contains(&f)
                    }) {
                        let p = Pick::User(u.id);
                        if !already(p, &st.members) {
                            ui.selectable_value(&mut st.pick, Some(p), format!("👤 {} ({})", u.display_name, u.username));
                        }
                    }
                });
                let mut role = st.role.unwrap_or(Role::Viewer);
                egui::ComboBox::from_id_salt("pm-add-role").selected_text(role.label()).show_ui(ui, |ui| {
                    for r in [Role::Viewer, Role::Editor, Role::Manager] {
                        ui.selectable_value(&mut role, r, r.label());
                    }
                });
                st.role = Some(role);
                if ui.add_enabled(st.pick.is_some(), egui::Button::new("Thêm")).clicked() {
                    if let Some(p) = st.pick.take() {
                        let (user_id, team_id) = match p {
                            Pick::User(id) => (Some(id), None),
                            Pick::Team(id) => (None, Some(id)),
                        };
                        set = Some(SetProjectMember { user_id, team_id, role });
                    }
                }
            });
            ui.weak("Xem: mở, tải file · Sửa: thêm import / xoá file · Quản lý: thêm sửa thành viên, xoá dự án.");
        });
    app.server.members.open = open;
    if let Some(m) = set {
        app.io.set_project_member(&app.server.settings, project, &m);
    }
    if let Some((u, t)) = remove {
        app.io.remove_project_member(&app.server.settings, project, u, t);
    }
}
