//! Cửa sổ "Công ty": quản trị công ty (hoặc admin hệ thống) thêm / bỏ người, gán licence Pro,
//! cho làm quản trị công ty và tạo nhóm của công ty. Số licence do admin hệ thống đặt.

use crate::i18n::tr;
use api_types::{AddCompanyMember, CompanyDetail, SetCompanyMember};
use egui::{Color32, RichText};

use crate::app::ViewerApp;

#[derive(Default)]
pub struct CompanyState {
    /// Công ty đang mở (None: cửa sổ đóng).
    pub open: Option<i64>,
    pub detail: Option<CompanyDetail>,
    pub filter: String,
    /// Ô "Thêm người".
    pub username: String,
    pub display_name: String,
    pub password: String,
    /// Tạo tài khoản mới (có mật khẩu) thay vì đưa tài khoản đã có vào công ty.
    pub create: bool,
    pub pro: bool,
    pub new_team: String,
}

impl ViewerApp {
    pub(crate) fn open_company(&mut self, id: i64) {
        let st = &mut self.server.company;
        if st.open != Some(id) {
            st.detail = None;
        }
        st.open = Some(id);
        self.io.company(&self.server.settings, id);
    }
}

const PRO: Color32 = Color32::from_rgb(214, 150, 20);

pub fn company_window(app: &mut ViewerApp, ctx: &egui::Context) {
    let Some(id) = app.server.company.open else { return };
    let me = app.server.me.as_ref().map(|m| m.user.id);
    let system_admin = app.server.is_admin();
    let mut open = true;
    let mut set: Option<(i64, SetCompanyMember)> = None;
    let mut remove: Option<i64> = None;
    let mut add: Option<AddCompanyMember> = None;
    let mut team: Option<String> = None;
    let title = app.server.company.detail.as_ref().map(|d| d.company.name.clone()).unwrap_or_default();
    egui::Window::new(format!("{} {title}", egui_phosphor::fill::BUILDINGS)).id(egui::Id::unique("company-window")).open(&mut open).default_width(520.0).show(ctx, |ui| {
        let st = &mut app.server.company;
        let Some(d) = &st.detail else {
            ui.weak(tr("Đang tải…"));
            return;
        };
        let c = &d.company;
        let full = c.used >= c.licenses;
        ui.horizontal(|ui| {
            ui.label(RichText::new(trf!("Licence Pro: {used} / {total} đã gán"; used = c.used, total = c.licenses)).strong());
            if full {
                ui.colored_label(Color32::from_rgb(200, 120, 0), tr("hết licence"));
            }
        });
        ui.weak(if system_admin {
            tr("Đổi số licence trong Quản trị hệ thống → Công ty.")
        } else {
            tr("Muốn thêm licence: liên hệ nhà cung cấp phần mềm.")
        });
        ui.weak(tr("Người không có licence: đủ tính năng trong 5 dự án tham gia sớm nhất, các dự án khác chỉ xem và tải xuống."));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("\u{E30C}");
            ui.add(egui::TextEdit::singleline(&mut st.filter).hint_text(tr("tìm tên")).desired_width(180.0));
        });
        let f = st.filter.to_lowercase();
        egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
            egui::Grid::new("company-members").num_columns(4).striped(true).spacing([14.0, 6.0]).show(ui, |ui| {
                ui.strong(tr("Người dùng"));
                ui.strong("Pro");
                ui.strong(tr("Quản trị"));
                ui.label("");
                ui.end_row();
                for m in d.members.iter().filter(|m| f.is_empty() || m.display_name.to_lowercase().contains(&f) || m.username.to_lowercase().contains(&f)) {
                    let mine = Some(m.user_id) == me;
                    ui.label(format!("\u{E4C2} {} ({})", m.display_name, m.username));
                    let mut pro = m.pro;
                    let can_give = m.pro || !full;
                    let r = ui
                        .add_enabled(can_give, egui::Checkbox::new(&mut pro, ""))
                        .on_hover_text(tr("Licence Pro: không giới hạn dự án"))
                        .on_disabled_hover_text(tr("Hết licence: gỡ licence của người khác hoặc mua thêm"));
                    if r.changed() {
                        set = Some((m.user_id, SetCompanyMember { pro: Some(pro), admin: None }));
                    }
                    let mut admin = m.admin;
                    let r = ui
                        .add_enabled(!mine || system_admin, egui::Checkbox::new(&mut admin, ""))
                        .on_hover_text(tr("Quản trị công ty: thêm / bỏ người, gán licence, tạo nhóm"));
                    if r.changed() {
                        set = Some((m.user_id, SetCompanyMember { pro: None, admin: Some(admin) }));
                    }
                    if ui
                        .add_enabled(!mine || system_admin, egui::Button::new("\u{E4F8}").small())
                        .on_hover_text(tr("Bỏ khỏi công ty (trả lại licence; tài khoản vẫn còn, thành người dùng cá nhân)"))
                        .clicked()
                    {
                        remove = Some(m.user_id);
                    }
                    ui.end_row();
                }
            });
        });
        if d.members.is_empty() {
            ui.weak(tr("Chưa có ai trong công ty."));
        }

        ui.separator();
        ui.strong(tr("➕ Thêm người vào công ty"));
        ui.horizontal(|ui| {
            ui.radio_value(&mut st.create, false, tr("Tài khoản đã có"));
            ui.radio_value(&mut st.create, true, tr("Tạo tài khoản mới"));
        });
        egui::Grid::new("company-add").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label(tr("Tên đăng nhập"));
            ui.add(egui::TextEdit::singleline(&mut st.username).hint_text(tr("tên đăng nhập")).desired_width(200.0));
            ui.end_row();
            if st.create {
                ui.label(tr("Tên hiển thị"));
                ui.add(egui::TextEdit::singleline(&mut st.display_name).desired_width(200.0));
                ui.end_row();
                ui.label(tr("Mật khẩu"));
                ui.add(egui::TextEdit::singleline(&mut st.password).password(true).desired_width(200.0));
                ui.end_row();
            }
            ui.label("");
            ui.add_enabled_ui(!full, |ui| {
                ui.checkbox(&mut st.pro, tr("Gán licence Pro"));
            });
            ui.end_row();
        });
        if !st.create {
            ui.weak(tr("Chỉ đưa được tài khoản chưa thuộc công ty nào. Người công ty khác thì mời thẳng vào dự án."));
        }
        let ok = st.username.trim().chars().count() >= 2 && (!st.create || st.password.chars().count() >= 8);
        if ui
            .add_enabled(ok, egui::Button::new(tr("Thêm")))
            .on_disabled_hover_text(tr("Tên đăng nhập ≥ 2 ký tự, mật khẩu ≥ 8 ký tự"))
            .clicked()
        {
            add = Some(AddCompanyMember {
                username: st.username.trim().to_owned(),
                display_name: st.display_name.trim().to_owned(),
                password: st.create.then(|| st.password.clone()),
                pro: st.pro && !full,
            });
            st.username.clear();
            st.display_name.clear();
            st.password.clear();
        }

        ui.separator();
        ui.strong(tr("👥 Nhóm của công ty"));
        ui.weak(tr("Nhóm (Kết cấu, Kiến trúc…) để thêm nhiều người vào dự án một lần. Thành viên nhóm quản lý trong \"Nhóm của tôi\"."));
        ui.horizontal_wrapped(|ui| {
            for t in &d.teams {
                ui.label(RichText::new(format!("\u{E4D6} {}", t.name)).color(ui.visuals().strong_text_color()));
            }
            if d.teams.is_empty() {
                ui.weak(tr("Chưa có nhóm."));
            }
        });
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut st.new_team).hint_text(tr("tên nhóm mới")).desired_width(180.0));
            if ui.add_enabled(!st.new_team.trim().is_empty(), egui::Button::new(crate::icons::rich(tr("➕ Tạo")))).clicked() {
                team = Some(std::mem::take(&mut st.new_team));
            }
        });
        ui.separator();
        crate::photos::company_dashboard_ui(app, ui, id);
    });
    if !open {
        app.server.company.open = None;
        app.server.company.detail = None;
    }
    let s = app.server.settings.clone();
    if let Some((user, m)) = set {
        app.io.company_set(&s, id, user, &m);
    }
    if let Some(user) = remove {
        app.io.company_remove(&s, id, user);
    }
    if let Some(m) = add {
        app.io.company_add(&s, id, &m);
    }
    if let Some(name) = team {
        app.io.company_team(&s, id, &name);
    }
}

/// Nhãn gói của người dùng (Pro / Free) để hiện cạnh tên.
pub fn plan_badge(ui: &mut egui::Ui, pro: bool) {
    if pro {
        ui.colored_label(PRO, "\u{E614} Pro");
    } else {
        ui.weak("Free");
    }
}
