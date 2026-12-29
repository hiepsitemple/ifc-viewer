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
    match (&s.me, s.in_project || s.local_project.is_some()) {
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
    rename_project_window(app, &ctx);
    crate::admin::admin_window(app, &ctx);
    crate::company::company_window(app, &ctx);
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
    ui.weak(tr("Trình xem mô hình BIM trên server"));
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
    let connected = app.server.info.is_some() || app.server.offline;
    let signup = connected && app.server.info.as_ref().is_some_and(|i| i.signup);
    if !signup {
        app.server.signup_mode = false;
    }
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.12).max(16.0));
        title_block(ui, 120.0);
        ui.add_space(20.0);
        card_frame(ui).show(ui, |ui| {
            ui.set_width(340.0);
            input_visuals(ui);
            ui.vertical(|ui| {
                let title = if app.server.signup_mode { tr("Tạo tài khoản miễn phí") } else { tr("Đăng nhập") };
                ui.label(egui::RichText::new(title).size(18.0).strong());
                ui.add_space(8.0);
                if !connected {
                    // Không tới được server của dịch vụ.
                    ui.colored_label(ui.visuals().error_fg_color, tr("Không kết nối được tới server. Kiểm tra mạng rồi thử lại."));
                    ui.horizontal(|ui| {
                        if ui.add_enabled(!app.server.busy, egui::Button::new(crate::icons::rich(tr("🔄 Thử lại")))).clicked() {
                            app.connect_server();
                        }
                        if app.server.busy {
                            ui.spinner();
                        }
                    });
                } else if app.server.signup_mode {
                    signup_form(app, ui);
                } else {
                    crate::ui::login_form(app, ui);
                }
            });
        });
        ui.add_space(12.0);
        if signup {
            if app.server.signup_mode {
                if ui.link(tr("Đã có tài khoản? Đăng nhập")).clicked() {
                    app.server.signup_mode = false;
                    app.server.login_error.clear();
                }
            } else if ui.link(tr("Chưa có tài khoản? Tạo tài khoản miễn phí")).clicked() {
                app.server.signup_mode = true;
                app.server.login_error.clear();
            }
            ui.add_space(4.0);
        }
        open_local_link(app, ui);
        ui.add_space(4.0);
        ui.weak(tr("Không đăng nhập: chỉ xem file trên máy, không lưu dự án."));
        if !signup && connected {
            ui.weak(tr("Chưa có tài khoản? Liên hệ quản trị viên."));
        }
        ui.add_space(12.0);
        crate::account::language_combo(app, ui);
    });
}

/// Khung tạo tài khoản miễn phí.
fn signup_form(app: &mut ViewerApp, ui: &mut egui::Ui) {
    let s = &mut app.server;
    let mut submit = false;
    egui::Grid::new("signup").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
        ui.label(tr("Tên đăng nhập"));
        ui.add(egui::TextEdit::singleline(&mut s.login_user).desired_width(190.0));
        ui.end_row();
        ui.label(tr("Tên hiển thị"));
        ui.add(egui::TextEdit::singleline(&mut s.signup_name).hint_text(tr("(không bắt buộc)")).desired_width(190.0));
        ui.end_row();
        ui.label("Email");
        ui.add(egui::TextEdit::singleline(&mut s.signup_email).hint_text(tr("(không bắt buộc)")).desired_width(190.0));
        ui.end_row();
        ui.label(tr("Mật khẩu"));
        ui.add(egui::TextEdit::singleline(&mut s.login_password).password(true).desired_width(190.0));
        ui.end_row();
        ui.label(tr("Nhập lại"));
        let r = ui.add(egui::TextEdit::singleline(&mut s.signup_password2).password(true).desired_width(190.0));
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            submit = true;
        }
        ui.end_row();
    });
    let mismatch = !s.signup_password2.is_empty() && s.signup_password2 != s.login_password;
    if mismatch {
        ui.colored_label(ui.visuals().error_fg_color, tr("Hai mật khẩu không khớp"));
    } else if !s.login_error.is_empty() {
        ui.colored_label(ui.visuals().error_fg_color, &s.login_error);
    }
    let ok = s.login_user.trim().chars().count() >= 2 && s.login_password.chars().count() >= 8 && s.signup_password2 == s.login_password;
    ui.horizontal(|ui| {
        if ui.add_enabled(ok && !s.busy, egui::Button::new(tr("Tạo tài khoản"))).on_disabled_hover_text(tr("Tên đăng nhập ≥ 2 ký tự, mật khẩu ≥ 8 ký tự")).clicked() {
            submit = true;
        }
        if s.busy {
            ui.spinner();
        }
    });
    ui.weak(trf!("Gói miễn phí: tối đa {n} dự án (trên server và trong máy)."; n = 5));
    if submit && ok {
        s.busy = true;
        s.login_error.clear();
        let body = api_types::SignupRequest {
            username: s.login_user.trim().to_owned(),
            display_name: s.signup_name.trim().to_owned(),
            email: s.signup_email.trim().to_owned(),
            password: s.login_password.clone(),
        };
        s.signup_password2.clear();
        app.io.signup(&app.server.settings, &body);
    }
}

/// Nhóm dự án theo chủ sở hữu, giữ thứ tự: Của tôi, các nhóm, của người khác.
/// Trong mỗi nhóm: dự án mở gần nhất lên đầu (`last`: lần mở gần nhất theo id), chưa mở thì
/// giữ thứ tự server gửi.
fn grouped<'a>(projects: &'a [ProjectInfo], me_name: &str, filter: &str, last: &dyn Fn(i64) -> i64) -> Vec<(String, Vec<&'a ProjectInfo>)> {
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
    for g in &mut groups {
        g.2.sort_by_key(|p| std::cmp::Reverse(last(p.id)));
    }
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
                if let Some(sc) = &me.share {
                    // Khách xem qua link chia sẻ: không có tài khoản, chỉ chọn ngôn ngữ.
                    crate::account::language_combo(app, ui);
                    ui.weak(trf!("Xem qua link chia sẻ · hết hạn {}", crate::shared::format_time(sc.expires)));
                    return;
                }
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
                if let Some(c) = &me.company {
                    let text = format!("{} {}", egui_phosphor::fill::BUILDINGS, c.name);
                    if c.admin {
                        if ui.button(text).on_hover_text(tr("Công ty: thêm người, gán licence Pro, tạo nhóm")).clicked() {
                            app.open_company(c.id);
                        }
                    } else {
                        ui.weak(text);
                    }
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
            let guest = me.share.is_some();
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(tr("Dự án")).size(24.0).strong());
                ui.add_space(16.0);
                ui.add(egui::TextEdit::singleline(&mut app.server.project_filter).hint_text(tr("🔍 Tìm dự án…")).desired_width(220.0));
                if !guest { ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let b = egui::Button::new(egui::RichText::new(tr("➕ Dự án mới")).size(15.0).color(Color32::WHITE)).fill(Color32::from_rgb(40, 110, 205));
                    if ui.add(b).clicked() {
                        app.server.show_new_project = !app.server.show_new_project;
                    }
                    if ui.button("\u{E094}").on_hover_text(tr("Làm mới")).clicked() {
                        // Lấy lại cả gói (vừa thanh toán Pro xong).
                        app.io.fetch_me(&app.server.settings);
                    }
                }); }
            });
            if !guest {
                plan_bar(app, ui, &me);
            }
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
            let groups = grouped(&projects, &me.user.display_name, &filter, &|id| app.last_opened(id));
            if projects.is_empty() {
                ui.spinner();
            }
            let mut open = None;
            let mut open_views = None;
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
                        // Gói Free: ngoài 5 dự án tham gia sớm nhất thì chỉ xem và tải xuống.
                        let r = if p.limited {
                            let pos = r.rect.left_top() + Vec2::new(10.0, 10.0);
                            let galley = ui.painter().layout_no_wrap(tr("Chỉ xem · Free").to_owned(), egui::FontId::proportional(12.0), Color32::WHITE);
                            let bg = egui::Rect::from_min_size(pos, galley.size() + Vec2::new(12.0, 6.0));
                            ui.painter().rect_filled(bg, 6.0, Color32::from_rgb(200, 120, 0));
                            ui.painter().galley(pos + Vec2::new(6.0, 3.0), galley, Color32::WHITE);
                            r.on_hover_text(tr("Bạn chưa có licence Pro và đã tham gia hơn 5 dự án: dự án này chỉ xem và tải xuống. Licence do quản trị công ty gán, hoặc tự mua Pro."))
                        } else {
                            r
                        };
                        if r.clicked() {
                            open = Some(p.id);
                        }
                        card_menu(app, &r, p, &mut open_views);
                    }
                });
            }
            if let Some(id) = open {
                app.open_project(id);
            }
            if let Some(id) = open_views {
                // Chọn ảnh từ view đã lưu: mở dự án ở tab View đã lưu.
                app.open_project(id);
                app.left_tab = LeftTab::Views;
                app.notify(tr("Chuột phải vào một view → Dùng ảnh này làm ảnh dự án"), false);
            }
            local_projects_ui(app, ui, &me);
        });
    });
}

/// Menu chuột phải của thẻ dự án: đổi tên, đổi ảnh.
fn card_menu(app: &mut ViewerApp, r: &egui::Response, p: &ProjectInfo, open_views: &mut Option<i64>) {
    let manager = p.role == Role::Manager;
    let editor = p.role >= Role::Editor;
    r.context_menu(|ui| {
        ui.weak(&p.name);
        if ui.add_enabled(manager, egui::Button::new(crate::icons::rich(tr("✏ Đổi tên…")))).on_disabled_hover_text(tr("Cần quyền Quản lý dự án")).clicked() {
            app.server.rename_project = Some((p.id, p.name.clone(), false));
            ui.close();
        }
        if ui
            .add_enabled(manager && !app.server.offline, egui::Button::new(crate::icons::rich(tr("🗑 Xoá dự án…"))))
            .on_disabled_hover_text(tr("Cần quyền Quản lý dự án"))
            .clicked()
        {
            app.server.confirm_delete = Some(crate::app::ConfirmDelete::Project(p.id, p.name.clone()));
            ui.close();
        }
        ui.separator();
        ui.add_enabled_ui(editor && !app.server.offline, |ui| {
            if ui.button(crate::icons::rich(tr("📷 Chọn ảnh từ view đã lưu…"))).on_hover_text(tr("Mở dự án ở tab View đã lưu")).clicked() {
                *open_views = Some(p.id);
                ui.close();
            }
            if ui.button(crate::icons::rich(tr("📤 Tải ảnh lên (PNG / JPEG)…"))).clicked() {
                app.pick_project_image(p.id);
                ui.close();
            }
            if p.image_updated.is_some() && ui.button(crate::icons::rich(tr("🗑 Bỏ ảnh dự án"))).clicked() {
                app.io.delete_project_image(&app.server.settings, p.id);
                ui.close();
            }
        })
        .response
        .on_disabled_hover_text(tr("Cần quyền Sửa trong dự án"));
    });
}

/// Cửa sổ đổi tên dự án (trên server hoặc chỉ trong máy).
pub(crate) fn rename_project_window(app: &mut ViewerApp, ctx: &egui::Context) {
    let Some((id, mut text, local)) = app.server.rename_project.take() else { return };
    let mut open = true;
    let mut done = false;
    let mut cancel = false;
    egui::Window::new(tr("Đổi tên dự án"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .open(&mut open)
        .show(ctx, |ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(300.0));
            if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                done = true;
            } else if !r.has_focus() && !ui.memory(|m| m.focused().is_some()) {
                r.request_focus();
            }
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                cancel = true;
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let ok = !text.trim().is_empty() && text.trim().chars().count() <= 80;
                if ui.add_enabled(ok, egui::Button::new(tr("Đổi tên"))).clicked() {
                    done = true;
                }
                if ui.button(tr("Huỷ")).clicked() {
                    cancel = true;
                }
            });
        });
    let name = text.trim().to_owned();
    if done && !name.is_empty() {
        if local {
            if let Some(uid) = app.server.me.as_ref().map(|m| m.user.id) {
                app.store.rename_local_project(&app.server.settings.base_url, uid, id, &name);
                if let Some(p) = app.server.local_project.as_mut().filter(|p| p.id == id) {
                    p.name = name.clone();
                }
                app.notify(trf!("Đã đổi tên dự án thành {}", name), false);
            }
        } else {
            app.io.rename_project(&app.server.settings, id, &name);
        }
    } else if open && !cancel {
        app.server.rename_project = Some((id, text, local));
    }
}

/// Số dự án trong máy của người đang đăng nhập (bản desktop).
pub(crate) fn local_count(app: &ViewerApp) -> u32 {
    let Some(me) = &app.server.me else { return 0 };
    app.store.local_projects(&app.server.settings.base_url, me.user.id).len() as u32
}

/// (đã dùng, tối đa) của gói; tối đa None = không giới hạn.
fn usage(app: &ViewerApp, me: &api_types::Me) -> (u32, Option<u32>) {
    (me.plan.used_projects + local_count(app), me.plan.max_projects)
}

/// Gói đang dùng, số dự án đã tạo, nút nâng cấp.
fn plan_bar(app: &mut ViewerApp, ui: &mut egui::Ui, me: &api_types::Me) {
    let (used, max) = usage(app, me);
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        match max {
            Some(max) => {
                let full = used >= max;
                let c = if full { Color32::from_rgb(200, 120, 0) } else { ui.visuals().weak_text_color() };
                ui.colored_label(c, trf!("Gói miễn phí: {used} / {max} dự án (trên server và trong máy)"; used = used, max = max));
                if me.plan.upgrade_available {
                    let b = egui::Button::new(egui::RichText::new(format!("\u{E46A} {}", tr("Nâng cấp Pro"))).color(Color32::WHITE))
                        .fill(Color32::from_rgb(214, 150, 20));
                    if ui.add(b).on_hover_text(tr("Không giới hạn số dự án")).clicked() {
                        app.io.upgrade(&app.server.settings);
                    }
                } else if me.company.is_some() {
                    ui.weak(tr("Muốn thêm dự án: nhờ quản trị công ty gán licence Pro."));
                } else {
                    ui.weak(tr("Muốn thêm dự án: liên hệ quản trị viên để nâng cấp Pro."));
                }
            }
            None if me.plan.premium => {
                ui.colored_label(Color32::from_rgb(214, 150, 20), format!("\u{E614} {}", tr("Pro: không giới hạn dự án")));
            }
            None => {}
        }
    });
}

/// Dự án chỉ lưu trong máy này (bản desktop).
fn local_projects_ui(app: &mut ViewerApp, ui: &mut egui::Ui, me: &api_types::Me) {
    if !app.store.enabled() {
        return;
    }
    let base = app.server.settings.base_url.clone();
    let mut list = app.store.local_projects(&base, me.user.id);
    list.sort_by_key(|p| std::cmp::Reverse(app.last_opened(-p.id)));
    if list.is_empty() {
        return;
    }
    let filter = app.server.project_filter.to_lowercase();
    ui.add_space(14.0);
    ui.label(egui::RichText::new(format!("\u{E560} {}", tr("Trong máy này (offline)"))).size(15.0).strong());
    ui.add_space(4.0);
    let mut open = None;
    let mut delete = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);
        for p in list.iter().filter(|p| filter.is_empty() || p.name.to_lowercase().contains(&filter)) {
            let info = ProjectInfo {
                id: -p.id,
                name: p.name.clone(),
                kind: ProjectKind::Personal,
                owner: me.user.display_name.clone(),
                team_id: None,
                role: Role::Manager,
                image_updated: None,
                limited: false,
                download: true,
            };
            let r = project_card(ui, &info, None);
            let pos = r.rect.right_top() + Vec2::new(-14.0, 14.0);
            ui.painter().circle_filled(pos, 11.0, Color32::from_rgb(90, 100, 120));
            ui.painter().text(pos, egui::Align2::CENTER_CENTER, "\u{E560}", egui::FontId::proportional(13.0), Color32::WHITE);
            if r.clicked() {
                open = Some(p.clone());
            }
            r.context_menu(|ui| {
                ui.weak(tr("Chỉ có trong máy này, không lên server."));
                if ui.button(crate::icons::rich(tr("✏ Đổi tên…"))).clicked() {
                    app.server.rename_project = Some((p.id, p.name.clone(), true));
                    ui.close();
                }
                if ui.button(crate::icons::rich(tr("🗑 Xoá dự án và file trong máy"))).clicked() {
                    delete = Some(p.id);
                    ui.close();
                }
            });
        }
    });
    ui.weak(tr("Chuột phải vào thẻ để xoá."));
    if let Some(id) = delete {
        app.store.delete_local_project(&base, me.user.id, id);
        app.notify(tr("Đã xoá dự án trong máy"), false);
    }
    if let Some(p) = open {
        app.open_local_project(p);
    }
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
                ui.colored_label(Color32::from_rgb(120, 80, 0), tr("⚠ Offline: không kết nối được server. Chỉ mở được file đã có bản trong máy."));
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
    let (used, max) = usage(app, me);
    let full = max.is_some_and(|m| used >= m);
    let can_local = app.store.enabled();
    if app.server.offline {
        app.server.new_project_local = true;
    }
    if !can_local {
        app.server.new_project_local = false;
    }
    egui::Grid::new("start-new-project").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
        ui.label(tr("Tên dự án"));
        let r = ui.add(egui::TextEdit::singleline(&mut app.server.new_project).hint_text(tr("Ví dụ: Nhà phố Q7")).desired_width(300.0));
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            submit = true;
        }
        ui.end_row();
        if can_local {
            ui.label(tr("Lưu ở"));
            ui.horizontal(|ui| {
                ui.add_enabled_ui(!app.server.offline, |ui| {
                    ui.radio_value(&mut app.server.new_project_local, false, format!("\u{E1AA} {}", tr("Server (dùng chung, mọi máy)")));
                });
                ui.radio_value(&mut app.server.new_project_local, true, format!("\u{E560} {}", tr("Chỉ máy này (offline)")));
            });
            ui.end_row();
        }
        if app.server.new_project_local {
            return;
        }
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
    if teams.is_empty() && !app.server.new_project_local {
        ui.weak(tr("Dự án của nhóm cần quyền Quản lý trong nhóm (quản trị viên cấp)."));
    }
    if full {
        ui.colored_label(Color32::from_rgb(200, 120, 0), trf!("Đã dùng hết {max} dự án của gói miễn phí: nâng cấp Pro hoặc xoá bớt dự án."; max = max.unwrap_or(0)));
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let ok = !app.server.new_project.trim().is_empty() && !full;
        if ui.add_enabled(ok, egui::Button::new(tr("Tạo và mở dự án"))).clicked() {
            submit = true;
        }
        if ui.button(tr("Huỷ")).clicked() {
            app.server.show_new_project = false;
        }
    });
    if app.server.new_project_local {
        ui.weak(tr("Dự án chỉ nằm trong máy này: mở file IFC (hoặc kéo thả) để thêm vào dự án."));
    } else {
        ui.weak(tr("Sau khi tạo, bấm 📥 Import file IFC trong tab Dự án để đưa mô hình lên server."));
    }
    if submit && !full && !app.server.new_project.trim().is_empty() {
        let name = app.server.new_project.trim().to_owned();
        if app.server.new_project_local {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
            if let Some(p) = app.store.create_local_project(&app.server.settings.base_url, me.user.id, &name, now) {
                app.server.new_project.clear();
                app.notify(trf!("Đã tạo dự án {}", p.name), false);
                app.open_local_project(p);
            }
        } else {
            app.io.create_project(&app.server.settings, &name, app.server.new_project_team, local_count(app));
        }
        app.server.show_new_project = false;
    }
}

impl ViewerApp {
    /// Mở dự án từ trang danh sách: vào viewer, tab Dự án hiện file của dự án.
    pub(crate) fn open_project(&mut self, id: i64) {
        self.touch_recent(id);
        if self.server.local_project.is_some() {
            self.leave_scene();
        }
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
        // Điện thoại (màn hình hẹp): để khung 3D chiếm hết, bảng mở bằng nút trên thanh công cụ.
        self.show_left = !self.narrow_screen;
        self.left_tab = LeftTab::Directory;
        set_url_project(Some(id));
    }

    /// Về trang danh sách dự án.
    pub(crate) fn back_to_projects(&mut self) {
        if self.server.local_project.is_some() {
            self.leave_scene();
            self.io.fetch_projects(&self.server.settings);
            return;
        }
        self.remember_session();
        self.server.in_project = false;
        set_url_project(None);
        self.io.fetch_projects(&self.server.settings);
    }
}

/// Bản web: ghi dự án đang mở vào địa chỉ trang (`?project=5`), để F5 / chép link mở lại đúng
/// dự án. Bản desktop: không làm gì.
fn set_url_project(id: Option<i64>) {
    #[cfg(target_arch = "wasm32")]
    {
        let Some(w) = web_sys::window() else { return };
        let loc = w.location();
        let (Ok(path), Ok(search)) = (loc.pathname(), loc.search()) else { return };
        let Ok(params) = web_sys::UrlSearchParams::new_with_str(&search) else { return };
        match id {
            Some(id) => params.set("project", &id.to_string()),
            None => params.delete("project"),
        }
        // `?file=` chỉ dùng một lần lúc mở trang.
        params.delete("file");
        let q: String = params.to_string().into();
        let url = if q.is_empty() { path } else { format!("{path}?{q}") };
        if let Ok(h) = w.history() {
            let _ = h.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&url));
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    let _ = id;
}
