//! Cửa sổ quản trị (chỉ admin): tài khoản và nhóm.

use crate::i18n::tr;
use api_types::{CompanyInfo, NewCompany, NewUser, Role, TeamInfo, UpdateCompany, UpdateUser, UserInfo};

use crate::app::ViewerApp;

#[derive(Default)]
pub struct NewUserForm {
    pub username: String,
    pub display_name: String,
    pub password: String,
    pub is_admin: bool,
}

#[derive(Default)]
pub struct AdminState {
    pub open: bool,
    pub users: Vec<UserInfo>,
    pub teams: Vec<TeamInfo>,
    pub new_user: NewUserForm,
    pub new_team: String,
    /// Tài khoản đang đặt lại mật khẩu: (id, mật khẩu mới).
    pub reset: Option<(i64, String)>,
    /// Người được chọn để thêm vào từng nhóm: team id -> (user id, quyền).
    pub add_member: std::collections::HashMap<i64, (Option<i64>, Role)>,
    pub companies: Vec<CompanyInfo>,
    /// Ô "Công ty mới": tên, số licence.
    pub new_company: (String, u32),
    /// Số licence đang sửa của từng công ty.
    pub licenses: std::collections::HashMap<i64, u32>,
}

impl ViewerApp {
    pub(crate) fn open_admin(&mut self) {
        self.server.admin.open = true;
        self.io.admin_users(&self.server.settings);
        self.io.admin_teams(&self.server.settings);
        self.io.admin_companies(&self.server.settings);
    }
}

pub fn admin_window(app: &mut ViewerApp, ctx: &egui::Context) {
    if !app.server.admin.open || !app.server.is_admin() {
        return;
    }
    let mut open = true;
    egui::Window::new(tr("⚙ Quản trị tài khoản")).open(&mut open).default_width(520.0).default_height(520.0).show(ctx, |ui| {
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            companies_ui(app, ui);
            ui.separator();
            users_ui(app, ui);
            ui.separator();
            teams_ui(app, ui);
        });
    });
    if !open {
        app.server.admin.open = false;
    }
}

fn companies_ui(app: &mut ViewerApp, ui: &mut egui::Ui) {
    ui.heading(tr("Công ty"));
    ui.weak(tr("Mỗi công ty mua một số licence Pro; quản trị công ty tự thêm người và gán licence. Admin hệ thống không thấy dự án của công ty."));
    let s = app.server.settings.clone();
    let mut open = None;
    let mut delete = None;
    let mut save: Option<(i64, u32)> = None;
    egui::Grid::new("admin-companies").striped(true).num_columns(4).spacing([14.0, 6.0]).show(ui, |ui| {
        for c in &app.server.admin.companies {
            ui.label(egui::RichText::new(format!("{} {}", egui_phosphor::fill::BUILDINGS, c.name)).strong());
            ui.label(trf!("{n} người · licence {used}/{total}"; n = c.members, used = c.used, total = c.licenses));
            let n = app.server.admin.licenses.entry(c.id).or_insert(c.licenses);
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(n).range(0..=100_000).suffix(tr(" licence")));
                if *n != c.licenses && ui.small_button(tr("Lưu")).clicked() {
                    save = Some((c.id, *n));
                }
            });
            ui.horizontal(|ui| {
                if ui.small_button(tr("Quản lý người…")).clicked() {
                    open = Some(c.id);
                }
                if ui.small_button("\u{E4F8}").on_hover_text(tr("Xoá công ty (chỉ khi không còn người và nhóm)")).clicked() {
                    delete = Some(c.id);
                }
            });
            ui.end_row();
        }
    });
    if app.server.admin.companies.is_empty() {
        ui.weak(tr("Chưa có công ty."));
    }
    ui.horizontal(|ui| {
        let (name, n) = &mut app.server.admin.new_company;
        ui.label(tr("Công ty mới"));
        ui.add(egui::TextEdit::singleline(name).desired_width(160.0));
        ui.add(egui::DragValue::new(n).range(0..=100_000).suffix(tr(" licence")));
        if ui.add_enabled(!name.trim().is_empty(), egui::Button::new(crate::icons::rich(tr("➕ Tạo")))).clicked() {
            let c = NewCompany { name: name.trim().to_owned(), licenses: *n };
            app.io.admin_create_company(&s, &c);
            *name = String::new();
        }
    });
    if let Some((id, n)) = save {
        app.server.admin.licenses.remove(&id);
        app.io.admin_update_company(&s, id, &UpdateCompany { name: None, licenses: Some(n) });
    }
    if let Some(id) = delete {
        app.io.admin_delete_company(&s, id);
    }
    if let Some(id) = open {
        app.open_company(id);
    }
}

fn users_ui(app: &mut ViewerApp, ui: &mut egui::Ui) {
    ui.heading(tr("Tài khoản"));
    let me = app.server.me.as_ref().map(|m| m.user.id);
    let mut update: Option<(i64, UpdateUser)> = None;
    egui::Grid::new("admin-users").striped(true).num_columns(4).show(ui, |ui| {
        for u in &app.server.admin.users {
            let mut name = egui::RichText::new(format!("{} ({})", u.display_name, u.username));
            if u.disabled {
                name = name.strikethrough().weak();
            }
            ui.label(name);
            ui.horizontal(|ui| {
                ui.label(if u.is_admin { "Admin" } else { tr("Thành viên") });
                if let Some(c) = &u.company {
                    // Licence của công ty: quản trị công ty gán, không sửa ở đây.
                    ui.weak(format!("{} {c}", egui_phosphor::fill::BUILDINGS));
                    crate::company::plan_badge(ui, u.premium);
                } else {
                    let mut premium = u.premium;
                    if ui.checkbox(&mut premium, "Pro").on_hover_text(tr("Licence Pro cá nhân: không giới hạn dự án")).changed() {
                        update = Some((u.id, UpdateUser { premium: Some(premium), ..Default::default() }));
                    }
                }
            });
            if Some(u.id) != me {
                let (label, hint) = if u.disabled { (tr("🔓 Mở khoá"), tr("Cho đăng nhập lại")) } else { (tr("🔒 Khoá"), tr("Chặn đăng nhập và huỷ mọi phiên")) };
                if ui.small_button(label).on_hover_text(hint).clicked() {
                    update = Some((u.id, UpdateUser { disabled: Some(!u.disabled), ..Default::default() }));
                }
            } else {
                ui.weak(tr("(bạn)"));
            }
            ui.horizontal(|ui| {
                if ui.small_button(crate::icons::rich(tr("🔑 Đặt lại mật khẩu"))).clicked() {
                    app.server.admin.reset = Some((u.id, String::new()));
                }
                if Some(u.id) != me {
                    let (label, admin) = if u.is_admin { (tr("Bỏ quyền admin"), false) } else { (tr("Cho làm admin"), true) };
                    if ui.small_button(label).clicked() {
                        update = Some((u.id, UpdateUser { is_admin: Some(admin), ..Default::default() }));
                    }
                }
            });
            ui.end_row();
        }
    });

    let mut cancel = false;
    if let Some((id, pw)) = &mut app.server.admin.reset {
        let who = app.server.admin.users.iter().find(|u| u.id == *id).map(|u| u.username.clone()).unwrap_or_default();
        ui.horizontal(|ui| {
            ui.label(trf!("Mật khẩu mới cho {who}:"; who = who));
            ui.add(egui::TextEdit::singleline(pw).password(true).desired_width(140.0));
            let ok = pw.chars().count() >= 8;
            if ui.add_enabled(ok, egui::Button::new(tr("Lưu"))).on_disabled_hover_text(tr("Tối thiểu 8 ký tự")).clicked() {
                update = Some((*id, UpdateUser { password: Some(pw.clone()), ..Default::default() }));
                cancel = true;
            }
            if ui.button(tr("Huỷ")).clicked() {
                cancel = true;
            }
        });
    }
    if cancel {
        app.server.admin.reset = None;
    }
    if let Some((id, u)) = update {
        app.io.admin_update_user(&app.server.settings, id, &u);
    }

    ui.add_space(6.0);
    egui::CollapsingHeader::new(tr("➕ Tạo tài khoản")).default_open(app.server.admin.users.len() <= 1).show(ui, |ui| {
        let f = &mut app.server.admin.new_user;
        egui::Grid::new("admin-new-user").num_columns(2).show(ui, |ui| {
            ui.label(tr("Tên đăng nhập"));
            ui.text_edit_singleline(&mut f.username);
            ui.end_row();
            ui.label(tr("Tên hiển thị"));
            ui.text_edit_singleline(&mut f.display_name);
            ui.end_row();
            ui.label(tr("Mật khẩu"));
            ui.add(egui::TextEdit::singleline(&mut f.password).password(true));
            ui.end_row();
            ui.label("");
            ui.checkbox(&mut f.is_admin, tr("Quyền admin"));
            ui.end_row();
        });
        let ok = f.username.trim().chars().count() >= 2 && f.password.chars().count() >= 8;
        let create = ui
            .add_enabled(ok, egui::Button::new(tr("Tạo tài khoản")))
            .on_disabled_hover_text(tr("Tên đăng nhập ≥ 2 ký tự, mật khẩu ≥ 8 ký tự"))
            .clicked();
        ui.weak(tr("Gửi tên đăng nhập và mật khẩu cho người dùng; họ tự đổi mật khẩu sau khi đăng nhập."));
        if create {
            let u = NewUser {
                username: f.username.trim().to_owned(),
                display_name: f.display_name.trim().to_owned(),
                password: f.password.clone(),
                is_admin: f.is_admin,
            };
            app.io.admin_create_user(&app.server.settings, &u);
        }
    });
}

fn teams_ui(app: &mut ViewerApp, ui: &mut egui::Ui) {
    ui.heading(tr("Nhóm (équipe)"));
    ui.weak(tr("Thành viên nhóm thấy các dự án của nhóm. Quyền: Xem = mở/tải file · Sửa = thêm/xoá file · Quản lý = tạo/xoá dự án của nhóm."));
    let users: Vec<(i64, String)> = app.server.admin.users.iter().map(|u| (u.id, format!("{} ({})", u.display_name, u.username))).collect();
    let s = app.server.settings.clone();
    let mut delete_team = None;
    for t in &app.server.admin.teams {
        egui::CollapsingHeader::new(trf!("👥 {} · {} người", t.name, t.members.len())).id_salt(("team", t.id)).show(ui, |ui| {
            for m in &t.members {
                ui.horizontal(|ui| {
                    ui.label(format!("{} ({})", m.display_name, m.username));
                    let mut role = m.role;
                    egui::ComboBox::from_id_salt(("role", t.id, m.user_id)).selected_text(crate::i18n::role(role)).show_ui(ui, |ui| {
                        for r in Role::ALL {
                            ui.selectable_value(&mut role, r, crate::i18n::role(r));
                        }
                    });
                    if role != m.role {
                        app.io.admin_set_member(&s, t.id, m.user_id, role);
                    }
                    if ui.small_button("\u{E4F8}").on_hover_text(tr("Bỏ khỏi nhóm")).clicked() {
                        app.io.admin_remove_member(&s, t.id, m.user_id);
                    }
                });
            }
            let entry = app.server.admin.add_member.entry(t.id).or_insert((None, Role::Editor));
            ui.horizontal(|ui| {
                let label = entry.0.and_then(|id| users.iter().find(|u| u.0 == id)).map(|u| u.1.clone()).unwrap_or(tr("Chọn người…").into());
                egui::ComboBox::from_id_salt(("add", t.id)).selected_text(label).show_ui(ui, |ui| {
                    for (id, name) in users.iter().filter(|u| !t.members.iter().any(|m| m.user_id == u.0)) {
                        ui.selectable_value(&mut entry.0, Some(*id), name);
                    }
                });
                egui::ComboBox::from_id_salt(("add-role", t.id)).selected_text(crate::i18n::role(entry.1)).show_ui(ui, |ui| {
                    for r in Role::ALL {
                        ui.selectable_value(&mut entry.1, r, crate::i18n::role(r));
                    }
                });
                if ui.add_enabled(entry.0.is_some(), egui::Button::new(crate::icons::rich(tr("➕ Thêm")))).clicked() {
                    if let Some(u) = entry.0.take() {
                        app.io.admin_set_member(&s, t.id, u, entry.1);
                    }
                }
            });
            if ui.small_button(crate::icons::rich(tr("🗑 Xoá nhóm"))).on_hover_text(tr("Chỉ xoá được khi nhóm không còn dự án")).clicked() {
                delete_team = Some(t.id);
            }
        });
    }
    if let Some(id) = delete_team {
        app.io.admin_delete_team(&s, id);
    }
    ui.horizontal(|ui| {
        ui.label(tr("Nhóm mới"));
        ui.text_edit_singleline(&mut app.server.admin.new_team);
        let ok = !app.server.admin.new_team.trim().is_empty();
        if ui.add_enabled(ok, egui::Button::new(crate::icons::rich(tr("➕ Tạo")))).clicked() {
            app.io.admin_create_team(&s, &app.server.admin.new_team);
            app.server.admin.new_team.clear();
        }
    });
}
