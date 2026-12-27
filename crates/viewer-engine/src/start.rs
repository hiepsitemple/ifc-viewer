//! Các trang trước khi vào khung xem 3D (khi server bật tài khoản):
//! màn hình chờ → đăng nhập (có logo) → danh sách dự án → viewer.

use crate::i18n::tr;
use api_types::{ProjectInfo, ProjectKind, Role};
use egui::{Color32, Pos2, Rect, Stroke, Vec2};

use crate::app::{LeftTab, ViewerApp};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// Đang hỏi server (chưa biết có bật tài khoản không).
    Splash,
    Login,
    Projects,
    Viewer,
}

pub fn page(app: &ViewerApp) -> Page {
    let s = &app.server;
    // Chưa kết nối được server: trang đăng nhập (có ô địa chỉ server và nút mở file trên máy),
    // trừ khi người dùng đã chọn mở file không đăng nhập.
    let reachable = s.info.is_some() || s.offline;
    if !reachable {
        if s.busy || (!s.info_checked && cfg!(target_arch = "wasm32")) {
            return Page::Splash;
        }
        return if s.login_dismissed { Page::Viewer } else { Page::Login };
    }
    if !s.settings.accounts {
        return Page::Viewer;
    }
    if !s.me_checked {
        return Page::Splash;
    }
    match (&s.me, s.in_project) {
        (None, _) if s.login_dismissed => Page::Viewer,
        (None, _) => Page::Login,
        (Some(_), false) => Page::Projects,
        (Some(_), true) => Page::Viewer,
    }
}

/// Vẽ trang khởi động nếu cần. Trả về true khi đã vẽ (không vẽ viewer).
pub fn show(app: &mut ViewerApp, ui: &mut egui::Ui) -> bool {
    let page = page(app);
    if page == Page::Viewer {
        return false;
    }
    let ctx = ui.ctx().clone();
    let bg = if ui.visuals().dark_mode { Color32::from_rgb(28, 32, 40) } else { Color32::from_rgb(240, 243, 248) };
    egui::CentralPanel::default().frame(egui::Frame::NONE.fill(bg)).show(ui, |ui| match page {
        Page::Splash => splash(app, ui),
        Page::Login => login(app, ui),
        Page::Projects => projects(app, ui),
        Page::Viewer => {}
    });
    crate::admin::admin_window(app, &ctx);
    crate::account::account_window(app, &ctx);
    crate::members::teams_window(app, &ctx);
    crate::ui::confirm_delete_window(app, &ctx);
    if app.server.busy {
        ctx.request_repaint();
    }
    true
}

/// Logo: khối lập phương ba mặt (gợi mô hình BIM) cùng các đường tầng.
pub fn logo(painter: &egui::Painter, center: Pos2, size: f32) {
    let s = size * 0.5;
    let c = center;
    let top = Pos2::new(c.x, c.y - s);
    let left_top = Pos2::new(c.x - s * 0.87, c.y - s * 0.5);
    let right_top = Pos2::new(c.x + s * 0.87, c.y - s * 0.5);
    let mid = c;
    let left_bot = Pos2::new(c.x - s * 0.87, c.y + s * 0.5);
    let right_bot = Pos2::new(c.x + s * 0.87, c.y + s * 0.5);
    let bot = Pos2::new(c.x, c.y + s);
    let stroke = Stroke::new((size * 0.025).max(1.0), Color32::from_rgb(20, 60, 120));
    painter.add(egui::Shape::convex_polygon(vec![top, right_top, mid, left_top], Color32::from_rgb(110, 175, 245), stroke));
    painter.add(egui::Shape::convex_polygon(vec![left_top, mid, bot, left_bot], Color32::from_rgb(40, 110, 205), stroke));
    painter.add(egui::Shape::convex_polygon(vec![mid, right_top, right_bot, bot], Color32::from_rgb(25, 80, 165), stroke));
    // Đường tầng trên hai mặt bên
    let floor = Stroke::new((size * 0.02).max(1.0), Color32::from_rgba_unmultiplied(255, 255, 255, 150));
    for k in [0.33f32, 0.66] {
        let l0 = left_top.lerp(left_bot, k);
        let m0 = mid.lerp(bot, k);
        let r0 = right_top.lerp(right_bot, k);
        painter.line_segment([l0, m0], floor);
        painter.line_segment([m0, r0], floor);
    }
    // Mặt cắt chéo nhỏ (gợi công cụ cắt)
    painter.circle_filled(Pos2::new(c.x + s * 0.55, c.y - s * 0.62), size * 0.09, Color32::from_rgb(245, 150, 40));
}

fn title_block(ui: &mut egui::Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    logo(ui.painter(), rect.center(), size * 0.9);
    ui.label(egui::RichText::new("IFC Viewer").size(26.0).strong());
    ui.weak(tr("Trình xem mô hình BIM trên NAS"));
}

fn splash(app: &mut ViewerApp, ui: &mut egui::Ui) {
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.3).max(20.0));
        title_block(ui, 110.0);
        ui.add_space(16.0);
        if app.server.info_checked || app.server.busy {
            ui.spinner();
        }
        if !app.server.status.is_empty() {
            ui.weak(&app.server.status);
        }
        if cfg!(not(target_arch = "wasm32")) {
            ui.add_space(16.0);
            open_local_link(app, ui);
        }
    });
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
}

fn card_frame(ui: &egui::Ui) -> egui::Frame {
    let fill = if ui.visuals().dark_mode { Color32::from_rgb(42, 47, 58) } else { Color32::WHITE };
    egui::Frame::new()
        .fill(fill)
        .corner_radius(10.0)
        .inner_margin(egui::Margin::same(20))
        .stroke(Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color))
        .shadow(egui::Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(30) })
}

/// Ô nhập có viền rõ trên nền thẻ trắng.
fn input_visuals(ui: &mut egui::Ui) {
    let v = ui.visuals_mut();
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, v.widgets.noninteractive.fg_stroke.color.gamma_multiply(0.5));
    v.extreme_bg_color = if v.dark_mode { Color32::from_rgb(30, 34, 42) } else { Color32::from_rgb(247, 249, 252) };
}

fn login(app: &mut ViewerApp, ui: &mut egui::Ui) {
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.12).max(16.0));
        title_block(ui, 120.0);
        ui.add_space(20.0);
        card_frame(ui).show(ui, |ui| {
            ui.set_width(320.0);
            input_visuals(ui);
            ui.vertical(|ui| {
                ui.label(egui::RichText::new(tr("Đăng nhập")).size(18.0).strong());
                ui.add_space(8.0);
                let connected = app.server.info.is_some() || app.server.offline;
                // Bản desktop: chọn server (NAS) để đăng nhập.
                if cfg!(not(target_arch = "wasm32")) && !app.server.offline {
                    ui.horizontal(|ui| {
                        ui.label(tr("Server"));
                        let r = ui.add(
                            egui::TextEdit::singleline(&mut app.server.settings.base_url)
                                .hint_text("http://192.168.1.10:8080")
                                .desired_width(220.0),
                        );
                        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            app.connect_server();
                        }
                        if connected && ui.small_button("\u{E094}").on_hover_text(tr("Kết nối lại")).clicked() {
                            app.connect_server();
                        }
                    });
                    ui.add_space(6.0);
                }
                if connected {
                    crate::ui::login_form(app, ui);
                } else {
                    if !app.server.status.is_empty() {
                        ui.colored_label(ui.visuals().error_fg_color, &app.server.status);
                    }
                    let ok = !app.server.settings.base_url.trim().is_empty();
                    if ui.add_enabled(ok, egui::Button::new(tr("Kết nối"))).clicked() {
                        app.connect_server();
                    }
                }
            });
        });
        ui.add_space(12.0);
        open_local_link(app, ui);
        ui.add_space(4.0);
        ui.weak(tr("Chưa có tài khoản? Liên hệ quản trị viên NAS."));
        ui.add_space(12.0);
        crate::account::language_combo(app, ui);
    });
}

/// Nhóm dự án theo chủ sở hữu, giữ thứ tự: Của tôi, các nhóm, của người khác.
fn grouped<'a>(projects: &'a [ProjectInfo], me_name: &str, filter: &str) -> Vec<(String, Vec<&'a ProjectInfo>)> {
    let mut groups: Vec<(u8, String, Vec<&ProjectInfo>)> = Vec::new();
    for p in projects.iter().filter(|p| filter.is_empty() || p.name.to_lowercase().contains(filter) || p.owner.to_lowercase().contains(filter)) {
        let (rank, name) = match p.kind {
            ProjectKind::Personal if p.owner == me_name && p.role == Role::Manager => (1, tr("Của tôi").to_owned()),
            ProjectKind::Team => (2, trf!("Nhóm {}", p.owner)),
            ProjectKind::Personal | ProjectKind::Common => (3, trf!("Của {}", p.owner)),
        };
        match groups.iter_mut().find(|g| g.1 == name) {
            Some(g) => g.2.push(p),
            None => groups.push((rank, name, vec![p])),
        }
    }
    groups.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    groups.into_iter().map(|(_, n, l)| (n, l)).collect()
}

fn projects(app: &mut ViewerApp, ui: &mut egui::Ui) {
    let Some(me) = app.server.me.clone() else { return };
    // Thanh trên
    egui::Frame::new().inner_margin(egui::Margin::symmetric(16, 10)).show(ui, |ui| {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(34.0), egui::Sense::hover());
            logo(ui.painter(), r.center(), 30.0);
            ui.label(egui::RichText::new("IFC Viewer").size(20.0).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(tr("Đăng xuất")).clicked() {
                    app.io.logout(&app.server.settings);
                }
                crate::account::language_combo(app, ui);

                if !me.teams.is_empty() && ui.button(crate::icons::rich(tr("👥 Nhóm của tôi"))).on_hover_text(tr("Xem thành viên nhóm; người Sửa thêm được người mới")).clicked() {
                    app.open_teams();
                }
                if me.user.is_admin && ui.button(crate::icons::rich(tr("⚙ Quản trị hệ thống"))).on_hover_text(tr("Tài khoản và nhóm (chỉ admin)")).clicked() {
                    app.open_admin();
                }
                if ui.button(format!("\u{E4C2} {}", me.user.display_name)).on_hover_text(tr("Tài khoản: tên hiển thị, mật khẩu, tuỳ chỉnh")).clicked() {
                    app.open_account();
                }
            });
        });
    });
    ui.separator();

    egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
        let margin = ((ui.available_width() - 1000.0) / 2.0).max(16.0);
        egui::Frame::new().inner_margin(egui::Margin { left: margin as i8, right: margin as i8, top: 12, bottom: 24 }).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(tr("Dự án")).size(24.0).strong());
                ui.add_space(16.0);
                ui.add(egui::TextEdit::singleline(&mut app.server.project_filter).hint_text(tr("🔍 Tìm dự án…")).desired_width(220.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let b = egui::Button::new(egui::RichText::new(tr("➕ Dự án mới")).size(15.0).color(Color32::WHITE)).fill(Color32::from_rgb(40, 110, 205));
                    if ui.add(b).clicked() {
                        app.server.show_new_project = !app.server.show_new_project;
                    }
                    if ui.button("\u{E094}").on_hover_text(tr("Làm mới")).clicked() {
                        app.io.fetch_projects(&app.server.settings);
                    }
                });
            });
            if app.server.show_new_project {
                ui.add_space(8.0);
                card_frame(ui).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    input_visuals(ui);
                    new_project_form(app, ui, &me);
                });
            }
            if app.server.offline {
                ui.add_space(8.0);
                offline_banner(app, ui);
            }
            ui.add_space(10.0);
            if let Some((msg, err)) = app.messages.last() {
                let c = if *err { ui.visuals().error_fg_color } else { ui.visuals().weak_text_color() };
                ui.colored_label(c, msg);
            }

            let filter = app.server.project_filter.to_lowercase();
            let projects = app.server.projects.clone();
            let groups = grouped(&projects, &me.user.display_name, &filter);
            if projects.is_empty() {
                ui.spinner();
            }
            let mut open = None;
            for (group, list) in groups {
                ui.add_space(14.0);
                ui.label(egui::RichText::new(group).size(15.0).strong());
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);
                    for p in list {
                        // Tải ảnh đại diện khi chưa có hoặc đã đổi.
                        let image = match p.image_updated {
                            Some(u) => match app.server.project_images.get(&p.id) {
                                Some((v, t)) if *v == u => t.clone(),
                                _ if app.server.offline => None,
                                _ => {
                                    app.server.project_images.insert(p.id, (u, None));
                                    app.io.get_project_image(&app.server.settings, p.id, u);
                                    None
                                }
                            },
                            None => None,
                        };
                        let stored = app.store.project_usage(&app.server.settings.base_url, Some(p.id)).0;
                        let r = project_card(ui, p, image.as_ref());
                        if stored > 0 {
                            // Dấu "có bản trong máy" ở góc thẻ (mở được khi offline).
                            let pos = r.rect.right_top() + Vec2::new(-14.0, 14.0);
                            ui.painter().circle_filled(pos, 11.0, Color32::from_rgb(40, 150, 90));
                            ui.painter().text(pos, egui::Align2::CENTER_CENTER, "\u{E29E}", egui::FontId::proportional(13.0), Color32::WHITE);
                        }
                        let r = if stored > 0 { r.on_hover_text(trf!("{n} file có bản trong máy (mở được khi offline)"; n = stored)) } else { r };
                        if r.clicked() {
                            open = Some(p.id);
                        }
                    }
                });
            }
            if let Some(id) = open {
                app.open_project(id);
            }
        });
    });
}

/// "Mở file IFC trên máy, không đăng nhập": vào khung xem và mở hộp chọn file.
fn open_local_link(app: &mut ViewerApp, ui: &mut egui::Ui) {
    if ui.link(tr("Mở file IFC trên máy, không đăng nhập")).clicked() {
        app.server.login_dismissed = true;
        app.server.busy = false;
        app.io.pick_ifc(crate::io::Pick::Open);
    }
}

/// Dải báo đang offline, có nút thử kết nối lại.
pub(crate) fn offline_banner(app: &mut ViewerApp, ui: &mut egui::Ui) {
    egui::Frame::new()
        .fill(Color32::from_rgb(255, 243, 205))
        .stroke(Stroke::new(1.0, Color32::from_rgb(230, 190, 90)))
        .corner_radius(6.0)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(Color32::from_rgb(120, 80, 0), tr("⚠ Offline: không kết nối được NAS. Chỉ mở được file đã có bản trong máy."));
                if ui.button(tr("Thử kết nối lại")).clicked() {
                    app.connect_server();
                }
                if app.server.busy {
                    ui.spinner();
                }
            });
        });
}

fn project_card(ui: &mut egui::Ui, p: &ProjectInfo, image: Option<&egui::TextureHandle>) -> egui::Response {
    let size = Vec2::new(240.0, 196.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let hovered = resp.hovered();
    let dark = ui.visuals().dark_mode;
    let fill = match (dark, hovered) {
        (true, false) => Color32::from_rgb(42, 47, 58),
        (true, true) => Color32::from_rgb(52, 60, 76),
        (false, false) => Color32::WHITE,
        (false, true) => Color32::from_rgb(232, 241, 253),
    };
    let border = if hovered { Color32::from_rgb(40, 110, 205) } else { ui.visuals().widgets.noninteractive.bg_stroke.color };
    let painter = ui.painter();
    painter.rect(rect, 10.0, fill, Stroke::NONE, egui::StrokeKind::Inside);
    // Ảnh (16:9) ở trên, tên dự án ở dưới.
    let img = Rect::from_min_size(rect.min, Vec2::new(rect.width(), rect.width() * 9.0 / 16.0));
    let radius = egui::CornerRadius { nw: 10, ne: 10, sw: 0, se: 0 };
    match image {
        Some(t) => {
            egui::Image::new((t.id(), img.size())).corner_radius(radius).paint_at(ui, img);
        }
        None => {
            let bg = if dark { Color32::from_rgb(55, 62, 76) } else { Color32::from_rgb(226, 234, 245) };
            painter.rect_filled(img, radius, bg);
            let c = if dark { Color32::from_rgb(120, 135, 160) } else { Color32::from_rgb(150, 170, 200) };
            painter.text(img.center(), egui::Align2::CENTER_CENTER, egui_phosphor::fill::BUILDINGS, egui::FontId::proportional(44.0), c);
        }
    }
    let text = ui.visuals().text_color();
    let name = painter.layout(p.name.clone(), egui::FontId::proportional(16.0), text, rect.width() - 24.0);
    let name_top = img.bottom() + (rect.bottom() - img.bottom() - name.size().y) / 2.0;
    painter.galley(Pos2::new(rect.left() + 12.0, name_top), name, text);
    painter.rect_stroke(rect, 10.0, Stroke::new(if hovered { 2.0 } else { 1.0 }, border), egui::StrokeKind::Inside);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tr("Bấm để mở dự án"))
}

fn new_project_form(app: &mut ViewerApp, ui: &mut egui::Ui, me: &api_types::Me) {
    ui.label(egui::RichText::new(tr("Dự án mới")).size(16.0).strong());
    ui.add_space(6.0);
    let teams: Vec<(i64, String)> = if me.user.is_admin {
        app.server.admin.teams.iter().map(|t| (t.id, t.name.clone())).collect()
    } else {
        me.teams.iter().filter(|t| t.my_role.is_some_and(|r| r >= Role::Editor)).map(|t| (t.id, t.name.clone())).collect()
    };
    let mut submit = false;
    egui::Grid::new("start-new-project").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
        ui.label(tr("Tên dự án"));
        let r = ui.add(egui::TextEdit::singleline(&mut app.server.new_project).hint_text(tr("Ví dụ: Nhà phố Q7")).desired_width(300.0));
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            submit = true;
        }
        ui.end_row();
        ui.label(tr("Thuộc"));
        let owner = app.server.new_project_team.and_then(|id| teams.iter().find(|t| t.0 == id)).map(|t| trf!("Nhóm {}", t.1));
        egui::ComboBox::from_id_salt("start-owner").width(300.0).selected_text(owner.unwrap_or(tr("Cá nhân (chỉ mình tôi)").into())).show_ui(ui, |ui| {
            ui.selectable_value(&mut app.server.new_project_team, None, tr("Cá nhân (chỉ mình tôi)"));
            for (id, name) in &teams {
                ui.selectable_value(&mut app.server.new_project_team, Some(*id), trf!("Nhóm {name} (chỉ thành viên dự án thấy)"; name = name));
            }
        });
        ui.end_row();
    });
    if teams.is_empty() {
        ui.weak(tr("Dự án của nhóm cần quyền Quản lý trong nhóm (quản trị viên cấp)."));
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let ok = !app.server.new_project.trim().is_empty();
        if ui.add_enabled(ok, egui::Button::new(tr("Tạo và mở dự án"))).clicked() {
            submit = true;
        }
        if ui.button(tr("Huỷ")).clicked() {
            app.server.show_new_project = false;
        }
    });
    ui.weak(tr("Sau khi tạo, bấm 📥 Import file IFC trong tab Dự án để đưa mô hình lên NAS."));
    if submit && !app.server.new_project.trim().is_empty() {
        app.io.create_project(&app.server.settings, &app.server.new_project, app.server.new_project_team);
        app.server.show_new_project = false;
    }
}

impl ViewerApp {
    /// Mở dự án từ trang danh sách: vào viewer, tab Dự án hiện file của dự án.
    pub(crate) fn open_project(&mut self, id: i64) {
        let switching = id != self.server.settings.project;
        if switching {
            // Dự án khác: bỏ mô hình NAS của dự án cũ (file trong máy của người dùng thì giữ).
            let old: Vec<u64> = self.dir.files.iter().filter(|f| f.remote.is_some()).map(|f| f.id).collect();
            if !old.is_empty() {
                self.dir_actions.push(crate::directory::DirAction::Delete(old));
            }
        }
        self.select_project(id);
        self.server.in_project = true;
        self.prepare_restore(switching);
        self.show_left = true;
        self.left_tab = LeftTab::Server;
    }

    /// Về trang danh sách dự án.
    pub(crate) fn back_to_projects(&mut self) {
        self.remember_session();
        self.server.in_project = false;
        self.io.fetch_projects(&self.server.settings);
    }
}
