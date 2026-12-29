//! Cửa sổ 👤 Tài khoản: thông tin, tên hiển thị, đổi mật khẩu, tuỳ chỉnh và phiên đăng nhập.

use crate::i18n::tr;
use serde::{Deserialize, Serialize};

use crate::app::ViewerApp;

/// Màu nền khung 3D.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Background {
    #[default]
    Light,
    White,
    Grey,
    Dark,
}

impl Background {
    pub const ALL: [Background; 4] = [Background::Light, Background::White, Background::Grey, Background::Dark];

    pub fn label(self) -> &'static str {
        match self {
            Background::Light => tr("Xanh nhạt (mặc định)"),
            Background::White => tr("Trắng"),
            Background::Grey => tr("Xám"),
            Background::Dark => tr("Tối"),
        }
    }

    pub fn is_dark(self) -> bool {
        matches!(self, Background::Dark)
    }

    pub fn rgba(self) -> [f64; 4] {
        match self {
            Background::Light => [0.93, 0.94, 0.96, 1.0],
            Background::White => [1.0, 1.0, 1.0, 1.0],
            Background::Grey => [0.62, 0.64, 0.67, 1.0],
            Background::Dark => [0.13, 0.14, 0.16, 1.0],
        }
    }
}

/// Tuỳ chỉnh lưu trên máy (trình duyệt / bản desktop), không gửi lên NAS.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Cỡ giao diện (1.0 = 100 %).
    pub ui_scale: f32,
    pub background: Background,
    /// Hệ số tốc độ xoay (chuột phải).
    pub orbit_speed: f32,
    /// Hệ số tốc độ zoom (lăn chuột).
    pub zoom_speed: f32,
    /// Đảo chiều lăn chuột khi zoom.
    pub invert_zoom: bool,
    /// Đăng nhập xong mở thẳng dự án đang mở lần trước.
    pub reopen_last_project: bool,
    /// Ngôn ngữ giao diện (mặc định tiếng Anh).
    pub lang: crate::i18n::Lang,
    /// Bấm / quét chọn theo cụm lắp ghép (assembly) thay vì từng cấu kiện.
    pub select_assemblies: bool,
    /// Hiện lưới trục (`IfcGrid`).
    pub show_grid: bool,
    /// Chiếu song song (orthographic).
    pub ortho: bool,
    /// Màu của đã chế tạo / đã giao / đã lắp (tab Công trường).
    pub stage_colors: [[u8; 3]; 3],
}

impl Default for Prefs {
    fn default() -> Self {
        Self { ui_scale: 1.0, background: Background::Light, orbit_speed: 1.0, zoom_speed: 1.0, invert_zoom: false, reopen_last_project: false, lang: crate::i18n::Lang::En, select_assemblies: false, show_grid: true, ortho: false, stage_colors: crate::site::DEFAULT_STAGE_COLORS }
    }
}

/// Trạng thái cửa sổ Tài khoản.
#[derive(Default)]
pub struct AccountState {
    pub open: bool,
    pub name: String,
    pub pw_old: String,
    pub pw_new: String,
    pub pw_confirm: String,
}

impl AccountState {
    pub fn clear_passwords(&mut self) {
        self.pw_old.clear();
        self.pw_new.clear();
        self.pw_confirm.clear();
    }
}

impl ViewerApp {
    pub(crate) fn open_account(&mut self) {
        self.account.open = true;
        self.account.name = self.server.me.as_ref().map(|m| m.user.display_name.clone()).unwrap_or_default();
        self.account.clear_passwords();
    }

    /// Áp cỡ giao diện (gọi mỗi khung hình; chỉ đổi khi khác).
    pub(crate) fn apply_prefs(&self, ctx: &egui::Context) {
        let z = self.prefs.ui_scale.clamp(0.7, 1.6);
        if (ctx.zoom_factor() - z).abs() > 1e-3 {
            ctx.set_zoom_factor(z);
        }
    }
}

/// Ô chọn ngôn ngữ (trang đăng nhập, danh sách dự án, thanh trạng thái, cửa sổ Tài khoản).
pub(crate) fn language_combo(app: &mut ViewerApp, ui: &mut egui::Ui) {
    let before = app.prefs.lang;
    let r = egui::ComboBox::from_id_salt("ui-lang")
        .selected_text(before.native_name())
        .show_ui(ui, |ui| {
            for l in crate::i18n::Lang::MENU {
                ui.selectable_value(&mut app.prefs.lang, l, l.native_name());
            }
        });
    // Danh sách đang mở: tải sẵn font tiếng Nhật để chữ 日本語 hiện đúng.
    if r.inner.is_some() {
        app.ensure_japanese_font(ui.ctx());
    }
    r.response.on_hover_text("Language · Ngôn ngữ · Langue · Idioma · 言語 · Язык");
    if app.prefs.lang != before {
        crate::i18n::set_lang(app.prefs.lang);
        ui.ctx().request_repaint();
    }
}

fn section(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(4.0);
    ui.label(egui::RichText::new(title).strong());
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}

pub fn account_window(app: &mut ViewerApp, ctx: &egui::Context) {
    if !app.account.open {
        return;
    }
    let Some(me) = app.server.me.clone() else {
        app.account.open = false;
        return;
    };
    let mut open = true;
    egui::Window::new(tr("👤 Tài khoản"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(400.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            let h = (ctx.content_rect().height() - 120.0).clamp(200.0, 720.0);
            egui::ScrollArea::vertical().max_height(h).min_scrolled_height(h).show(ui, |ui| {
                section(ui, tr("Thông tin"), |ui| {
                    egui::Grid::new("acc-info").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                        ui.label(tr("Tên đăng nhập"));
                        ui.label(egui::RichText::new(&me.user.username).monospace());
                        ui.end_row();
                        ui.label(tr("Tên hiển thị"));
                        ui.horizontal(|ui| {
                            let r = ui.add(egui::TextEdit::singleline(&mut app.account.name).desired_width(180.0).char_limit(64));
                            let name = app.account.name.trim();
                            let ok = !name.is_empty() && name != me.user.display_name;
                            let save = ui.add_enabled(ok, egui::Button::new(tr("Lưu"))).clicked()
                                || (ok && r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                            if save {
                                app.io.update_me(&app.server.settings, name);
                            }
                        });
                        ui.end_row();
                        ui.label(tr("Quyền"));
                        ui.label(if me.user.is_admin { tr("Quản trị hệ thống") } else { tr("Người dùng") });
                        ui.end_row();
                        ui.label(tr("Nhóm"));
                        if me.teams.is_empty() {
                            ui.weak(tr("Chưa thuộc nhóm nào"));
                        } else {
                            ui.vertical(|ui| {
                                for t in &me.teams {
                                    let role = t.my_role.map(|r| format!(" · {}", crate::i18n::role(r))).unwrap_or_default();
                                    ui.label(format!("{}{role}", t.name));
                                }
                            });
                        }
                        ui.end_row();
                    });
                    ui.weak(tr("Tên hiển thị là tên mọi người thấy trên ghi chú, view và danh sách thành viên."));
                });

                section(ui, tr("🔑 Đổi mật khẩu"), |ui| {
                    egui::Grid::new("acc-pw").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                        ui.label(tr("Mật khẩu hiện tại"));
                        ui.add(egui::TextEdit::singleline(&mut app.account.pw_old).password(true).desired_width(200.0));
                        ui.end_row();
                        ui.label(tr("Mật khẩu mới"));
                        ui.add(egui::TextEdit::singleline(&mut app.account.pw_new).password(true).desired_width(200.0));
                        ui.end_row();
                        ui.label(tr("Nhập lại mật khẩu mới"));
                        ui.add(egui::TextEdit::singleline(&mut app.account.pw_confirm).password(true).desired_width(200.0));
                        ui.end_row();
                    });
                    let a = &app.account;
                    let long = a.pw_new.chars().count() >= 8;
                    let same = a.pw_new == a.pw_confirm;
                    if !a.pw_confirm.is_empty() && !same {
                        ui.colored_label(egui::Color32::from_rgb(200, 50, 40), tr("Hai mật khẩu mới không giống nhau"));
                    } else {
                        ui.weak(tr("Tối thiểu 8 ký tự. Các phiên đăng nhập khác của bạn sẽ bị đăng xuất."));
                    }
                    let ok = !a.pw_old.is_empty() && long && same;
                    if ui.add_enabled(ok, egui::Button::new(tr("Đổi mật khẩu"))).clicked() {
                        app.io.change_password(&app.server.settings, &app.account.pw_old, &app.account.pw_new);
                    }
                });

                section(ui, tr("🎛 Tuỳ chỉnh (lưu trên máy này)"), |ui| {
                    ui.horizontal(|ui| {
                        ui.label(tr("Ngôn ngữ"));
                        language_combo(app, ui);
                    });
                    let p = &mut app.prefs;
                    egui::Grid::new("acc-prefs").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                        ui.label(tr("Cỡ giao diện"));
                        let mut pct = (p.ui_scale * 100.0).round();
                        if ui.add(egui::Slider::new(&mut pct, 70.0..=160.0).step_by(10.0).suffix(" %")).changed() {
                            p.ui_scale = pct / 100.0;
                        }
                        ui.end_row();
                        ui.label(tr("Nền khung 3D"));
                        egui::ComboBox::from_id_salt("acc-bg").selected_text(p.background.label()).show_ui(ui, |ui| {
                            for b in Background::ALL {
                                ui.selectable_value(&mut p.background, b, b.label());
                            }
                        });
                        ui.end_row();
                        ui.label(tr("Tốc độ xoay"));
                        ui.add(egui::Slider::new(&mut p.orbit_speed, 0.3..=3.0).fixed_decimals(1).suffix("×"));
                        ui.end_row();
                        ui.label(tr("Tốc độ zoom"));
                        ui.add(egui::Slider::new(&mut p.zoom_speed, 0.3..=3.0).fixed_decimals(1).suffix("×"));
                        ui.end_row();
                        ui.label("");
                        ui.checkbox(&mut p.invert_zoom, tr("Đảo chiều lăn chuột khi zoom"));
                        ui.end_row();
                        ui.label("");
                        ui.checkbox(&mut p.reopen_last_project, tr("Đăng nhập xong mở lại dự án lần trước"));
                        ui.end_row();
                    });
                    if *p != crate::account::Prefs::default() && ui.small_button(crate::icons::rich(tr("↺ Về mặc định"))).clicked() {
                        *p = Prefs::default();
                    }
                });

                crate::site::tokens_ui(app, ui);

                section(ui, tr("🔒 Phiên đăng nhập"), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .button(tr("Đăng xuất các thiết bị khác"))
                            .on_hover_text(tr("Máy tính, trình duyệt khác đang đăng nhập tài khoản này phải đăng nhập lại"))
                            .clicked()
                        {
                            app.io.logout_others(&app.server.settings);
                        }
                        if ui.button(tr("Đăng xuất")).clicked() {
                            app.io.logout(&app.server.settings);
                        }
                    });
                });
            });
        });
    if !open {
        app.account.open = false;
        app.account.clear_passwords();
    }
}
