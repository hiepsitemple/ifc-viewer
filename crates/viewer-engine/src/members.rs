//! Cửa sổ "Thành viên dự án" (Quản lý dự án): ai, nhóm nào được vào dự án và với quyền gì.
//!
//! Tách khỏi trang quản trị hệ thống (chỉ admin): ở đây chỉ sửa được thành viên của dự án
//! đang mở.

use crate::i18n::tr;
use api_types::{People, ProjectMember, Role, SetProjectMember};
use std::collections::HashMap;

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
    /// Ô "Mời theo tên đăng nhập" (người công ty khác / người dùng cá nhân).
    pub invite: String,
    /// Dự án đã tải danh sách thành viên để hiện trong tab Dự án.
    pub loaded_for: i64,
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
    let my = app.server.projects.iter().find(|p| p.id == project).map(|p| p.role).unwrap_or(Role::Viewer);
    let manager = my == Role::Manager;
    // Sửa: chỉ thêm người mới với quyền Xem / Sửa.
    let add_roles: &[Role] = if manager { &[Role::Viewer, Role::Editor, Role::Manager] } else { &[Role::Viewer, Role::Editor] };
    let mut open = true;
    let mut set: Option<SetProjectMember> = None;
    let mut remove: Option<(Option<i64>, Option<i64>)> = None;
    let mut lookup: Option<String> = None;
    egui::Window::new(trf!("👥 Thành viên dự án: {title}"; title = title))
        .open(&mut open)
        .default_width(430.0)
        .collapsible(false)
        .show(ctx, |ui| {
            let st = &mut app.server.members;
            ui.weak(tr("Chỉ những người và nhóm dưới đây thấy dự án này. Thêm cả một nhóm thì mọi thành viên của nhóm có quyền đó."));
            if !manager {
                ui.weak(tr("Quyền Sửa: thêm được người / nhóm mới (Xem hoặc Sửa). Đổi quyền, bỏ người: Quản lý dự án."));
            }
            ui.add_space(4.0);
            egui::Grid::new("project-members").num_columns(4).striped(true).show(ui, |ui| {
                for m in &st.members {
                    let icon = if m.team_id.is_some() { "\u{E4D6}" } else { "\u{E4C2}" };
                    ui.label(format!("{icon} {}", m.name));
                    let is_me = me.is_some_and(|(id, admin)| !admin && m.user_id == Some(id));
                    if m.fixed {
                        ui.weak(tr("Quản lý (chủ dự án)"));
                        ui.label("");
                        ui.label("");
                    } else if !manager {
                        ui.weak(crate::i18n::role(m.role));
                        if m.download {
                            ui.label("");
                        } else {
                            ui.weak(tr("không tải xuống")).on_hover_text(tr("Không được tải file IFC xuống máy"));
                        }
                        ui.label("");
                    } else {
                        let mut role = m.role;
                        ui.add_enabled_ui(!is_me, |ui| {
                            egui::ComboBox::from_id_salt(("pm-role", m.user_id, m.team_id)).selected_text(crate::i18n::role(role)).show_ui(ui, |ui| {
                                for r in [Role::Viewer, Role::Editor, Role::Manager] {
                                    ui.selectable_value(&mut role, r, crate::i18n::role(r));
                                }
                            });
                        });
                        if role != m.role {
                            set = Some(SetProjectMember { user_id: m.user_id, team_id: m.team_id, role, download: None });
                        }
                        let mut dl = m.download;
                        if ui
                            .checkbox(&mut dl, egui_phosphor::fill::DOWNLOAD_SIMPLE)
                            .on_hover_text(tr("Được tải file IFC xuống máy (bỏ tick: chỉ xem trên app)"))
                            .changed()
                        {
                            set = Some(SetProjectMember { user_id: m.user_id, team_id: m.team_id, role: m.role, download: Some(dl) });
                        }
                        if ui.add_enabled(!is_me, egui::Button::new("\u{E4F8}").small()).on_hover_text(tr("Bỏ khỏi dự án")).clicked() {
                            remove = Some((m.user_id, m.team_id));
                        }
                    }
                    ui.end_row();
                }
            });
            if st.members.is_empty() {
                ui.weak(tr("Đang tải…"));
            }
            ui.separator();
            ui.strong(tr("➕ Thêm người hoặc nhóm"));
            ui.horizontal(|ui| {
                ui.label("\u{E30C}");
                ui.add(egui::TextEdit::singleline(&mut st.filter).hint_text(tr("tìm tên")).desired_width(150.0));
            });
            let f = st.filter.to_lowercase();
            let label = |p: Pick, people: &People| match p {
                Pick::User(id) => people.users.iter().find(|u| u.id == id).map(|u| format!("\u{E4C2} {} ({})", u.display_name, u.username)),
                Pick::Team(id) => people.teams.iter().find(|t| t.id == id).map(|t| trf!("👥 Nhóm {}", t.name)),
            };
            let already = |p: Pick, members: &[ProjectMember]| match p {
                Pick::User(id) => members.iter().any(|m| m.user_id == Some(id)),
                Pick::Team(id) => members.iter().any(|m| m.team_id == Some(id)),
            };
            ui.horizontal(|ui| {
                let shown = st.pick.and_then(|p| label(p, &st.people)).unwrap_or_else(|| tr("(chọn)").into());
                egui::ComboBox::from_id_salt("pm-add").width(230.0).selected_text(shown).show_ui(ui, |ui| {
                    for t in st.people.teams.iter().filter(|t| f.is_empty() || t.name.to_lowercase().contains(&f)) {
                        let p = Pick::Team(t.id);
                        if !already(p, &st.members) {
                            ui.selectable_value(&mut st.pick, Some(p), trf!("👥 Nhóm {}", t.name));
                        }
                    }
                    for u in st.people.users.iter().filter(|u| {
                        f.is_empty() || u.display_name.to_lowercase().contains(&f) || u.username.to_lowercase().contains(&f)
                    }) {
                        let p = Pick::User(u.id);
                        if !already(p, &st.members) {
                            ui.selectable_value(&mut st.pick, Some(p), format!("\u{E4C2} {} ({})", u.display_name, u.username));
                        }
                    }
                });
                let mut role = st.role.filter(|r| add_roles.contains(r)).unwrap_or(Role::Viewer);
                egui::ComboBox::from_id_salt("pm-add-role").selected_text(crate::i18n::role(role)).show_ui(ui, |ui| {
                    for &r in add_roles {
                        ui.selectable_value(&mut role, r, crate::i18n::role(r));
                    }
                });
                st.role = Some(role);
                if ui.add_enabled(st.pick.is_some(), egui::Button::new(tr("Thêm"))).clicked() {
                    if let Some(p) = st.pick.take() {
                        let (user_id, team_id) = match p {
                            Pick::User(id) => (Some(id), None),
                            Pick::Team(id) => (None, Some(id)),
                        };
                        set = Some(SetProjectMember { user_id, team_id, role, download: None });
                    }
                }
            });
            ui.add_space(4.0);
            ui.label(tr("Mời người ngoài công ty (theo tên đăng nhập của họ):"));
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut st.invite).hint_text(tr("tên đăng nhập")).desired_width(180.0));
                let go = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (ui.add_enabled(st.invite.trim().len() >= 2, egui::Button::new(tr("Tìm"))).clicked() || go) && st.invite.trim().len() >= 2 {
                    lookup = Some(st.invite.trim().to_owned());
                }
            });
            ui.weak(tr("Tìm thấy thì người đó được chọn ở ô trên: chọn quyền rồi bấm Thêm. Người không có licence Pro chỉ đủ tính năng trong 5 dự án tham gia sớm nhất."));
            ui.weak(tr("Xem: mở, tải file · Sửa: thêm import / xoá file · Quản lý: thêm sửa thành viên, xoá dự án."));
        });
    app.server.members.open = open;
    if let Some(u) = lookup {
        app.io.lookup_person(&app.server.settings, project, &u);
    }
    if let Some(m) = set {
        app.io.set_project_member(&app.server.settings, project, &m);
    }
    if let Some((u, t)) = remove {
        app.io.remove_project_member(&app.server.settings, project, u, t);
    }
}

/// Cửa sổ "Nhóm của tôi": mọi thành viên nhóm xem được danh sách; người Sửa thêm người mới
/// (quyền Xem / Sửa); Quản lý đổi quyền và bỏ người. Admin sửa mọi nhóm ở Quản trị hệ thống.
#[derive(Default)]
pub struct TeamsState {
    pub open: bool,
    /// Ô "Thêm" của từng nhóm: người được chọn và quyền.
    pub add: HashMap<i64, (Option<i64>, Role)>,
    pub filter: String,
}

impl ViewerApp {
    pub(crate) fn open_teams(&mut self) {
        self.server.teams.open = true;
        self.io.fetch_me(&self.server.settings);
        self.io.people(&self.server.settings);
    }
}

pub fn teams_window(app: &mut ViewerApp, ctx: &egui::Context) {
    if !app.server.teams.open {
        return;
    }
    let Some(me) = app.server.me.clone() else { return };
    let people = app.server.members.people.clone();
    let mut open = true;
    let mut set: Option<(i64, i64, Role)> = None;
    let mut remove: Option<(i64, i64)> = None;
    egui::Window::new(tr("👥 Nhóm của tôi")).open(&mut open).default_width(440.0).collapsible(false).show(ctx, |ui| {
        let st = &mut app.server.teams;
        ui.weak(tr("Xem: chỉ xem danh sách · Sửa: thêm người mới, tạo dự án nhóm · Quản lý: đổi quyền, bỏ người."));
        ui.horizontal(|ui| {
            ui.label("\u{E30C}");
            ui.add(egui::TextEdit::singleline(&mut st.filter).hint_text(tr("tìm người để thêm")).desired_width(160.0));
        });
        let f = st.filter.to_lowercase();
        egui::ScrollArea::vertical().max_height(480.0).show(ui, |ui| {
            for t in &me.teams {
                let my = if me.user.is_admin { Some(Role::Manager) } else { t.my_role };
                let manager = my == Some(Role::Manager);
                let can_add = my.is_some_and(|r| r >= Role::Editor);
                egui::CollapsingHeader::new(trf!("👥 {}  ·  quyền của bạn: {}", t.name, my.map(crate::i18n::role).unwrap_or("-")))
                    .id_salt(("my-team", t.id))
                    .default_open(true)
                    .show(ui, |ui| {
                        egui::Grid::new(("team-members", t.id)).num_columns(3).striped(true).show(ui, |ui| {
                            for m in &t.members {
                                ui.label(format!("\u{E4C2} {} ({})", m.display_name, m.username));
                                let is_me = m.user_id == me.user.id;
                                if manager && !is_me {
                                    let mut role = m.role;
                                    egui::ComboBox::from_id_salt(("tm-role", t.id, m.user_id)).selected_text(crate::i18n::role(role)).show_ui(ui, |ui| {
                                        for r in Role::ALL {
                                            ui.selectable_value(&mut role, r, crate::i18n::role(r));
                                        }
                                    });
                                    if role != m.role {
                                        set = Some((t.id, m.user_id, role));
                                    }
                                    if ui.small_button("\u{E4F8}").on_hover_text(tr("Bỏ khỏi nhóm")).clicked() {
                                        remove = Some((t.id, m.user_id));
                                    }
                                } else {
                                    ui.weak(crate::i18n::role(m.role));
                                    ui.label("");
                                }
                                ui.end_row();
                            }
                        });
                        if !can_add {
                            return;
                        }
                        let (pick, role) = st.add.entry(t.id).or_insert((None, Role::Viewer));
                        ui.horizontal(|ui| {
                            let name = |id: i64| people.users.iter().find(|u| u.id == id).map(|u| format!("{} ({})", u.display_name, u.username));
                            let shown = pick.and_then(name).unwrap_or_else(|| tr("(chọn người)").into());
                            egui::ComboBox::from_id_salt(("tm-add", t.id)).width(200.0).selected_text(shown).show_ui(ui, |ui| {
                                for u in people.users.iter().filter(|u| {
                                    !t.members.iter().any(|m| m.user_id == u.id)
                                        && (f.is_empty() || u.display_name.to_lowercase().contains(&f) || u.username.to_lowercase().contains(&f))
                                }) {
                                    ui.selectable_value(pick, Some(u.id), format!("{} ({})", u.display_name, u.username));
                                }
                            });
                            let roles: &[Role] = if manager { &Role::ALL } else { &[Role::Viewer, Role::Editor] };
                            egui::ComboBox::from_id_salt(("tm-add-role", t.id)).selected_text(crate::i18n::role(*role)).show_ui(ui, |ui| {
                                for r in roles {
                                    ui.selectable_value(role, *r, crate::i18n::role(*r));
                                }
                            });
                            if ui.add_enabled(pick.is_some(), egui::Button::new(crate::icons::rich(tr("➕ Thêm vào nhóm")))).clicked() {
                                if let Some(u) = pick.take() {
                                    set = Some((t.id, u, *role));
                                }
                            }
                        });
                    });
            }
        });
    });
    app.server.teams.open = open;
    if let Some((t, u, r)) = set {
        app.io.team_set_member(&app.server.settings, t, u, r);
    }
    if let Some((t, u)) = remove {
        app.io.team_remove_member(&app.server.settings, t, u);
    }
}
