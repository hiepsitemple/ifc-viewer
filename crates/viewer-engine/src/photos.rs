//! Thư viện ảnh công trường của dự án (tab "Ảnh") và cài đặt dashboard công ty.
//!
//! Ảnh được thu nhỏ ngay trên máy trước khi gửi (ảnh lớn ≤ 2560 px, ảnh nhỏ ≤ 480 px, JPEG),
//! nên server trên NAS chỉ lưu file. Dashboard (trang `/dashboard` trên màn hình công ty) chạy
//! lần lượt ảnh của từng dự án.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use api_types::{DashboardLink, PhotoInfo, ProjectDashboard, Role};
use egui::{RichText, Vec2};

use crate::app::ViewerApp;
use crate::i18n::tr;

/// Cạnh dài tối đa của ảnh lưu trên server.
pub const FULL_PX: u32 = 2560;
/// Cạnh dài tối đa của ảnh nhỏ (lưới ảnh, dải ảnh dashboard).
pub const THUMB_PX: u32 = 480;

/// Ảnh đã thu nhỏ, chờ gửi.
pub struct Prepared {
    pub name: String,
    pub size: [u32; 2],
    pub full: Vec<u8>,
    pub thumb: Vec<u8>,
}

enum Thumb {
    Loading,
    Ready(egui::TextureHandle),
    Failed,
}

#[derive(Default)]
pub struct PhotoState {
    /// Dự án của danh sách đang giữ.
    project: i64,
    list: Option<Vec<PhotoInfo>>,
    asked: i64,
    thumbs: HashMap<i64, Thumb>,
    /// Ảnh đang xem lớn.
    viewing: Option<i64>,
    big: Option<(i64, egui::TextureHandle)>,
    big_asked: Option<i64>,
    /// Số ảnh đang thu nhỏ / đang gửi.
    pub(crate) pending: usize,
    incoming: Arc<Mutex<Vec<Result<Prepared, String>>>>,
    confirm_delete: Option<(i64, String)>,
    // Cài đặt dashboard của dự án đang mở.
    dash: Option<(i64, ProjectDashboard)>,
    dash_edit: Option<ProjectDashboard>,
    dash_asked: i64,
    // Link dashboard của công ty (cửa sổ Công ty).
    pub(crate) links: Option<(i64, Vec<DashboardLink>)>,
    links_asked: i64,
    link_label: String,
}

/// Thu nhỏ một ảnh (PNG / JPEG) thành ảnh lớn và ảnh nhỏ JPEG, xoay theo EXIF.
pub fn prepare(name: &str, bytes: &[u8]) -> Result<Prepared, String> {
    use image::ImageDecoder;
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?;
    let mut dec = reader.into_decoder().map_err(|e| e.to_string())?;
    let orientation = dec.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(dec).map_err(|e| e.to_string())?;
    img.apply_orientation(orientation);
    let full = if img.width().max(img.height()) > FULL_PX { img.resize(FULL_PX, FULL_PX, image::imageops::FilterType::Triangle) } else { img };
    let thumb = full.thumbnail(THUMB_PX, THUMB_PX);
    let enc = |i: &image::DynamicImage, q: u8| -> Result<Vec<u8>, String> {
        let rgb = i.to_rgb8();
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, q)
            .encode(&rgb, rgb.width(), rgb.height(), image::ExtendedColorType::Rgb8)
            .map_err(|e| e.to_string())?;
        Ok(out)
    };
    Ok(Prepared { name: name.to_owned(), size: [full.width(), full.height()], full: enc(&full, 85)?, thumb: enc(&thumb, 78)? })
}

fn texture(ctx: &egui::Context, name: String, bytes: &[u8]) -> Option<egui::TextureHandle> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let ci = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    Some(ctx.load_texture(name, ci, egui::TextureOptions::LINEAR))
}

impl ViewerApp {
    /// Được tải ảnh lên / xoá ảnh trong dự án đang mở.
    fn can_edit_photos(&self) -> bool {
        self.site_project().is_some() && !self.server.is_guest() && self.server.role().is_some_and(|r| r >= Role::Editor)
    }

    fn pick_photos(&mut self, project: i64) {
        let slot = self.photos.incoming.clone();
        let ctx = self.egui_ctx.clone();
        // Đếm trước khi chọn xong thì không biết số file: tăng khi từng ảnh được chọn.
        self.io.pick_files(tr("Ảnh"), &["jpg", "jpeg", "png", "JPG", "JPEG", "PNG"], move |name, bytes| {
            let r = prepare(&name, &bytes).map_err(|e| format!("{name}: {e}"));
            if let Ok(mut g) = slot.lock() {
                g.push(r);
            }
            ctx.request_repaint();
        });
        let _ = project;
    }

    /// Gửi các ảnh đã thu nhỏ (gọi mỗi khung hình).
    pub(crate) fn poll_photos(&mut self) {
        let ready: Vec<_> = self.photos.incoming.lock().map(|mut g| std::mem::take(&mut *g)).unwrap_or_default();
        if ready.is_empty() {
            return;
        }
        let Some(project) = self.site_project() else { return };
        for r in ready {
            match r {
                Ok(p) => {
                    self.photos.pending += 1;
                    self.io.upload_photo(&self.server.settings, project, &p.name, p.size, p.full, p.thumb);
                }
                Err(e) => self.notify(trf!("Không đọc được ảnh {e}"; e = e), true),
            }
        }
    }

    pub(crate) fn on_photos(&mut self, project: i64, r: Result<api_types::PhotoList, String>) {
        match r {
            Ok(l) => {
                if self.photos.project != project {
                    self.photos.thumbs.clear();
                    self.photos.big = None;
                    self.photos.viewing = None;
                }
                self.photos.project = project;
                let ids: std::collections::HashSet<i64> = l.photos.iter().map(|p| p.id).collect();
                self.photos.thumbs.retain(|id, _| ids.contains(id));
                self.photos.list = Some(l.photos);
            }
            Err(e) => self.notify(trf!("Lỗi tải ảnh công trường: {e}"; e = e), true),
        }
    }

    pub(crate) fn on_photo(&mut self, ctx: &egui::Context, project: i64, id: i64, thumb: bool, r: Result<Vec<u8>, String>) {
        if project != self.photos.project {
            return;
        }
        let tex = r.ok().and_then(|b| texture(ctx, format!("photo-{id}-{thumb}"), &b));
        if thumb {
            self.photos.thumbs.insert(id, tex.map_or(Thumb::Failed, Thumb::Ready));
        } else if let Some(t) = tex {
            self.photos.big = Some((id, t));
        } else {
            self.notify(tr("Không mở được ảnh").to_owned(), true);
            self.photos.viewing = None;
        }
    }

    pub(crate) fn on_photo_uploaded(&mut self, project: i64, r: Result<(), String>) {
        self.photos.pending = self.photos.pending.saturating_sub(1);
        if let Err(e) = r {
            self.notify(trf!("Không gửi được ảnh: {e}"; e = e), true);
        }
        if self.photos.pending == 0 {
            self.io.list_photos(&self.server.settings, project);
            self.notify(tr("Đã tải ảnh công trường lên").to_owned(), false);
        }
    }

    pub(crate) fn on_project_dash(&mut self, project: i64, r: Result<ProjectDashboard, String>) {
        match r {
            Ok(d) => {
                let saved = self.photos.dash_edit.is_some() && self.photos.dash.as_ref().is_some_and(|(p, _)| *p == project);
                self.photos.dash = Some((project, d));
                if saved {
                    self.photos.dash_edit = None;
                    self.notify(tr("Đã lưu cài đặt dashboard").to_owned(), false);
                }
            }
            Err(e) => self.notify(trf!("Lỗi cài đặt dashboard: {e}"; e = e), true),
        }
    }
}

/// Tab "Ảnh": lưới ảnh công trường của dự án.
pub fn photos_tab(app: &mut ViewerApp, ui: &mut egui::Ui) {
    let Some(project) = app.site_project() else {
        ui.weak(tr("Mở một dự án trên server để xem và tải ảnh công trường lên."));
        return;
    };
    if app.photos.asked != project {
        app.photos.asked = project;
        app.photos.list = None;
        app.io.list_photos(&app.server.settings, project);
    }
    let edit = app.can_edit_photos();
    ui.horizontal(|ui| {
        if ui
            .add_enabled(edit, egui::Button::new(crate::icons::rich(tr("📤 Tải ảnh lên…"))))
            .on_disabled_hover_text(tr("Cần quyền Sửa trong dự án"))
            .clicked()
        {
            app.pick_photos(project);
        }
        if app.photos.pending > 0 {
            ui.spinner();
            ui.weak(trf!("đang gửi {} ảnh", app.photos.pending));
        }
    });
    ui.weak(tr("Ảnh hiện ở dải ảnh công trường trên dashboard của công ty. Ảnh được thu nhỏ còn 2560 px trước khi gửi."));
    ui.separator();
    let Some(list) = app.photos.list.clone() else {
        ui.spinner();
        return;
    };
    if list.is_empty() {
        ui.weak(tr("Chưa có ảnh nào."));
        return;
    }
    let w = ui.available_width();
    let cols = ((w / 150.0).floor() as usize).max(2);
    let cell = (w - (cols as f32 - 1.0) * 6.0) / cols as f32;
    let size = Vec2::new(cell, cell * 0.75);
    let mut request = Vec::new();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        for row in list.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for p in row {
                    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
                    let visible = ui.is_rect_visible(rect);
                    match app.photos.thumbs.get(&p.id) {
                        Some(Thumb::Ready(t)) => {
                            let ts = t.resolution_vec2();
                            let scale = (size.x / ts.x).max(size.y / ts.y);
                            // Lấp đầy ô, cắt phần thừa (như ảnh trong thư viện điện thoại).
                            let uv_w = (size.x / (ts.x * scale)).min(1.0);
                            let uv_h = (size.y / (ts.y * scale)).min(1.0);
                            let uv = egui::Rect::from_center_size(egui::pos2(0.5, 0.5), Vec2::new(uv_w, uv_h));
                            ui.painter().image(t.id(), rect, uv, egui::Color32::WHITE);
                        }
                        Some(Thumb::Failed) => {
                            ui.painter().rect_filled(rect, 4.0, ui.visuals().faint_bg_color);
                            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "?", egui::FontId::proportional(18.0), ui.visuals().weak_text_color());
                        }
                        _ => {
                            ui.painter().rect_filled(rect, 4.0, ui.visuals().faint_bg_color);
                            if visible && !app.photos.thumbs.contains_key(&p.id) {
                                request.push(p.id);
                            }
                        }
                    }
                    let resp = resp.on_hover_text(format!("{}\n{}", p.name, crate::shared::format_time(p.added)));
                    if resp.clicked() {
                        app.photos.viewing = Some(p.id);
                    }
                    resp.context_menu(|ui| {
                        ui.weak(&p.name);
                        if ui.button(crate::icons::rich(tr("🔍 Xem lớn"))).clicked() {
                            app.photos.viewing = Some(p.id);
                            ui.close();
                        }
                        if ui.add_enabled(edit, egui::Button::new(crate::icons::rich(tr("🗑 Xoá ảnh…")))).clicked() {
                            app.photos.confirm_delete = Some((p.id, p.name.clone()));
                            ui.close();
                        }
                    });
                }
            });
            ui.add_space(6.0);
        }
    });
    for id in request {
        app.photos.thumbs.insert(id, Thumb::Loading);
        app.io.photo(&app.server.settings, project, id, true);
    }
}

/// Cửa sổ xem ảnh lớn và hộp xác nhận xoá.
pub fn photo_windows(app: &mut ViewerApp, ctx: &egui::Context) {
    let project = app.photos.project;
    if let Some((id, name)) = app.photos.confirm_delete.clone() {
        let mut keep = true;
        egui::Window::new(tr("Xoá ảnh")).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO).show(ctx, |ui| {
            ui.label(trf!("Xoá ảnh \"{}\" khỏi dự án? Không khôi phục được.", name));
            ui.horizontal(|ui| {
                if ui.button(tr("Xoá")).clicked() {
                    app.io.delete_photo(&app.server.settings, project, id);
                    if app.photos.viewing == Some(id) {
                        app.photos.viewing = None;
                    }
                    keep = false;
                }
                if ui.button(tr("Huỷ")).clicked() {
                    keep = false;
                }
            });
        });
        if !keep {
            app.photos.confirm_delete = None;
        }
    }
    let Some(id) = app.photos.viewing else { return };
    let list = app.photos.list.clone().unwrap_or_default();
    let Some(pos) = list.iter().position(|p| p.id == id) else {
        app.photos.viewing = None;
        return;
    };
    if app.photos.big.as_ref().map(|(b, _)| *b) != Some(id) && app.photos.big_asked != Some(id) {
        app.photos.big_asked = Some(id);
        app.io.photo(&app.server.settings, project, id, false);
    }
    let p = &list[pos];
    let mut open = true;
    let mut go: Option<usize> = None;
    let screen = ctx.content_rect();
    egui::Window::new(crate::icons::rich(&format!("🖼 {}", p.name)))
        .id(egui::Id::unique("photo-viewer"))
        .open(&mut open)
        .default_size(Vec2::new(screen.width() * 0.7, screen.height() * 0.75))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.add_enabled(pos > 0, egui::Button::new("◀")).clicked() || ui.input(|i| i.key_pressed(egui::Key::ArrowLeft)) && pos > 0 {
                    go = Some(pos - 1);
                }
                ui.weak(format!("{} / {}", pos + 1, list.len()));
                if ui.add_enabled(pos + 1 < list.len(), egui::Button::new("▶")).clicked() || ui.input(|i| i.key_pressed(egui::Key::ArrowRight)) && pos + 1 < list.len() {
                    go = Some(pos + 1);
                }
                ui.separator();
                let by = if p.by.is_empty() { String::new() } else { format!(" · {}", p.by) };
                ui.weak(format!("{}{by}", crate::shared::format_time(p.added)));
            });
            let avail = ui.available_size();
            match app.photos.big.as_ref().filter(|(b, _)| *b == id) {
                Some((_, t)) => {
                    let ts = t.resolution_vec2();
                    let scale = (avail.x / ts.x).min(avail.y / ts.y).min(1.5);
                    ui.centered_and_justified(|ui| ui.add(egui::Image::new((t.id(), ts * scale))));
                }
                None => {
                    ui.centered_and_justified(|ui| ui.spinner());
                }
            }
        });
    if let Some(i) = go {
        app.photos.viewing = Some(list[i].id);
    }
    if !open {
        app.photos.viewing = None;
        app.photos.big = None;
        app.photos.big_asked = None;
    }
}

/// Cài đặt dashboard của dự án (tab Dự án): người Quản lý sửa, người khác chỉ xem.
pub fn dashboard_settings_ui(app: &mut ViewerApp, ui: &mut egui::Ui) {
    let Some(project) = app.site_project() else { return };
    if app.server.is_guest() {
        return;
    }
    let manager = app.server.role() == Some(Role::Manager);
    egui::CollapsingHeader::new(crate::icons::rich(tr("📺 Dashboard công ty"))).id_salt("dash-settings").show(ui, |ui| {
        if app.photos.dash_asked != project {
            app.photos.dash_asked = project;
            app.photos.dash_edit = None;
            app.io.project_dash(&app.server.settings, project);
        }
        ui.weak(tr("Màn hình công ty chạy lần lượt các dự án được bật: ảnh các view đã lưu (2 phút đổi một view), ảnh công trường, thời tiết và ghi chú."));
        let Some(saved) = app.photos.dash.as_ref().filter(|(p, _)| *p == project).map(|(_, d)| d.clone()) else {
            ui.spinner();
            return;
        };
        let mut d = app.photos.dash_edit.clone().unwrap_or_else(|| saved.clone());
        ui.add_enabled_ui(manager, |ui| {
            ui.checkbox(&mut d.show, tr("Hiện dự án này trên dashboard"));
            ui.label(tr("Vị trí công trường (thời tiết)"));
            ui.add(egui::TextEdit::singleline(&mut d.location).hint_text(tr("tên thành phố, ví dụ Reims, hoặc toạ độ 49.25, 4.03")).desired_width(f32::INFINITY));
            ui.label(tr("Ghi chú trên dashboard"));
            ui.add(egui::TextEdit::multiline(&mut d.note).desired_rows(3).desired_width(f32::INFINITY));
        })
        .response
        .on_disabled_hover_text(tr("Cần quyền Quản lý dự án"));
        let changed = d != saved;
        if manager {
            ui.horizontal(|ui| {
                if ui.add_enabled(changed, egui::Button::new(tr("Lưu"))).clicked() {
                    app.io.set_project_dash(&app.server.settings, project, &d);
                }
                if changed && ui.button(tr("Huỷ")).clicked() {
                    app.photos.dash_edit = None;
                }
            });
        }
        if changed && app.photos.dash_edit.as_ref() != Some(&d) {
            app.photos.dash_edit = Some(d);
        } else if !changed {
            app.photos.dash_edit = None;
        }
    });
}

/// Link dashboard trong cửa sổ Công ty (quản trị công ty).
pub fn company_dashboard_ui(app: &mut ViewerApp, ui: &mut egui::Ui, company: i64) {
    ui.label(crate::icons::rich(tr("📺 Dashboard công ty")));
    ui.weak(tr("Mở link trên màn hình của công ty (Raspberry Pi, TV…): không cần đăng nhập, chỉ xem. Dự án nào hiện trên dashboard do Quản lý dự án bật trong tab Dự án."));
    if app.photos.links_asked != company {
        app.photos.links_asked = company;
        app.io.dash_links(&app.server.settings, company);
    }
    let links = app.photos.links.as_ref().filter(|(c, _)| *c == company).map(|(_, l)| l.clone()).unwrap_or_default();
    let base = app.server.settings.base_url.trim_end_matches('/').to_owned();
    for l in &links {
        ui.horizontal(|ui| {
            let label = if l.label.is_empty() { tr("(không tên)").to_owned() } else { l.label.clone() };
            ui.label(RichText::new(label));
            ui.weak(crate::shared::format_time(l.created));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button(crate::icons::rich("🗑")).on_hover_text(tr("Thu hồi link")).clicked() {
                    app.io.delete_dash_link(&app.server.settings, company, &l.token);
                }
                if ui.small_button(crate::icons::rich(tr("📋 Chép link"))).clicked() {
                    ui.ctx().copy_text(format!("{base}{}#{}", api_types::DASHBOARD_PAGE, l.token));
                    app.notify(tr("Đã chép link vào bộ nhớ tạm").to_owned(), false);
                }
            });
        });
    }
    if links.is_empty() {
        ui.weak(tr("Chưa có link nào."));
    }
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut app.photos.link_label).hint_text(tr("tên màn hình, ví dụ TV phòng họp")).desired_width(200.0));
        if ui.button(crate::icons::rich(tr("➕ Tạo link"))).clicked() {
            let label = std::mem::take(&mut app.photos.link_label);
            app.io.create_dash_link(&app.server.settings, company, &label);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepare_shrinks_large_photo_and_makes_thumb() {
        let img = image::RgbImage::from_fn(3000, 1500, |x, _| image::Rgb([(x % 256) as u8, 80, 160]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgb8(img).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let p = prepare("cong-truong.png", &png).unwrap();
        assert_eq!(p.size, [FULL_PX, FULL_PX / 2]);
        assert!(p.full.starts_with(&[0xFF, 0xD8, 0xFF]) && p.thumb.starts_with(&[0xFF, 0xD8, 0xFF]));
        let t = image::load_from_memory(&p.thumb).unwrap();
        assert_eq!((t.width(), t.height()), (THUMB_PX, THUMB_PX / 2));
        assert!(prepare("x.jpg", b"not an image").is_err());
    }
}
