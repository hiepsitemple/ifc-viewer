//! Giao diện: font Inter (có đủ dấu tiếng Việt), cỡ chữ, màu, bo góc, khoảng cách.

use std::sync::Arc;

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow, Stroke, TextStyle, Vec2};

/// Font Inter (SIL Open Font License 1.1, xem `assets/fonts/OFL-Inter.txt`).
const INTER: &[u8] = include_bytes!("../assets/fonts/Inter.ttf");

/// Màu nhấn (xanh dương).
pub const ACCENT: Color32 = Color32::from_rgb(37, 99, 235);
const TEXT: Color32 = Color32::from_rgb(30, 41, 59);
const PANEL: Color32 = Color32::from_rgb(248, 250, 252);
const FAINT: Color32 = Color32::from_rgb(241, 245, 249);
const BORDER: Color32 = Color32::from_rgb(218, 224, 233);
const WIDGET: Color32 = Color32::from_rgb(238, 242, 247);
const HOVER: Color32 = Color32::from_rgb(226, 233, 243);
const ACTIVE: Color32 = Color32::from_rgb(214, 225, 242);

/// Font tiếng Nhật M PLUS 1p (SIL Open Font License 1.1, xem `assets/fonts/OFL-MPLUS1p.txt`).
/// Bản desktop đóng gói sẵn; bản web tải về từ [`JP_FONT_URL`] khi người dùng chọn tiếng Nhật.
#[cfg(not(target_arch = "wasm32"))]
pub const JP_FONT: Option<&[u8]> = Some(include_bytes!("../assets/fonts/MPLUS1p-Regular.ttf"));
#[cfg(target_arch = "wasm32")]
pub const JP_FONT: Option<&[u8]> = None;
/// Đường dẫn font tiếng Nhật trên web (trunk chép file vào thư mục `fonts/`).
pub const JP_FONT_URL: &str = "fonts/MPLUS1p-Regular.ttf";

/// Phosphor Fill (MIT), đã bỏ ánh xạ chữ ASCII, xem `assets/fonts/LICENSE-Phosphor.txt`.
const ICONS: &[u8] = include_bytes!("../assets/fonts/Phosphor-Fill-icons.ttf");

fn fonts(japanese: Option<Arc<FontData>>) -> FontDefinitions {
    let mut f = FontDefinitions::default();
    f.font_data.insert("Inter".into(), Arc::new(FontData::from_static(INTER)));
    // Inter trước, các font mặc định (biểu tượng, emoji) làm dự phòng.
    f.families.entry(FontFamily::Proportional).or_default().insert(0, "Inter".into());
    // Biểu tượng phẳng Phosphor (Fill), bản chỉ còn dải U+E000–U+F8FF: đứng trước Inter
    // (Inter cũng có ký tự riêng ở dải này) mà không che chữ thường.
    let icons = FontData::from_static(ICONS).tweak(egui::FontTweak { scale: 1.2, y_offset_factor: 0.05, ..Default::default() });
    f.font_data.insert("phosphor".into(), Arc::new(icons));
    f.families.entry(FontFamily::Proportional).or_default().insert(0, "phosphor".into());
    f.families.entry(FontFamily::Monospace).or_default().insert(0, "phosphor".into());
    if let Some(jp) = japanese {
        // Chữ Nhật: ngay sau Inter (Inter vẫn vẽ chữ Latinh / Kirin).
        f.font_data.insert("MPLUS1p".into(), jp);
        f.families.entry(FontFamily::Proportional).or_default().insert(2, "MPLUS1p".into());
        f.families.entry(FontFamily::Monospace).or_default().push("MPLUS1p".into());
    }
    // Biểu tượng / emoji to hơn một chút cho dễ nhìn.
    for (name, data) in f.font_data.iter_mut() {
        if name.contains("moji") || name.contains("icon") {
            let d = Arc::make_mut(data);
            d.tweak.scale *= 1.15;
        }
    }
    f
}

/// Thêm font tiếng Nhật vào bộ font đang dùng.
pub fn add_japanese(ctx: &egui::Context, data: FontData) {
    ctx.set_fonts(fonts(Some(Arc::new(data))));
}

pub fn apply(ctx: &egui::Context) {
    ctx.set_fonts(fonts(None));
    ctx.set_visuals(visuals());
    ctx.all_styles_mut(|s| {
        s.text_styles = [
            (TextStyle::Small, FontId::proportional(12.5)),
            (TextStyle::Body, FontId::proportional(15.0)),
            (TextStyle::Button, FontId::proportional(15.0)),
            (TextStyle::Heading, FontId::proportional(21.0)),
            (TextStyle::Monospace, FontId::monospace(14.0)),
        ]
        .into();
        let sp = &mut s.spacing;
        sp.item_spacing = Vec2::new(8.0, 6.0);
        sp.button_padding = Vec2::new(10.0, 5.0);
        sp.interact_size = Vec2::new(40.0, 28.0);
        sp.window_margin = Margin::same(12);
        sp.menu_margin = Margin::same(8);
        sp.indent = 20.0;
        sp.icon_width = 18.0;
        sp.icon_width_inner = 10.0;
        sp.icon_spacing = 6.0;
        sp.combo_height = 320.0;
        sp.menu_width = 260.0;
        sp.tooltip_width = 420.0;
        sp.slider_width = 140.0;
    });
}

fn visuals() -> egui::Visuals {
    let mut v = egui::Visuals::light();
    let r6 = CornerRadius::same(6);
    v.panel_fill = PANEL;
    v.window_fill = Color32::WHITE;
    v.faint_bg_color = FAINT;
    v.extreme_bg_color = Color32::WHITE;
    v.window_stroke = Stroke::new(1.0, BORDER);
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(10);
    v.window_shadow = Shadow { offset: [0, 8], blur: 28, spread: 0, color: Color32::from_black_alpha(38) };
    v.popup_shadow = Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(30) };
    v.hyperlink_color = ACCENT;
    v.selection.bg_fill = Color32::from_rgb(191, 213, 252);
    v.selection.stroke = Stroke::new(1.0, ACCENT);

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = PANEL;
    w.noninteractive.weak_bg_fill = PANEL;
    w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    w.noninteractive.corner_radius = r6;

    w.inactive.bg_fill = WIDGET;
    w.inactive.weak_bg_fill = WIDGET;
    w.inactive.bg_stroke = Stroke::new(1.0, Color32::TRANSPARENT);
    w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    w.inactive.corner_radius = r6;

    w.hovered.bg_fill = HOVER;
    w.hovered.weak_bg_fill = HOVER;
    w.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(180, 196, 222));
    w.hovered.fg_stroke = Stroke::new(1.5, Color32::from_rgb(15, 23, 42));
    w.hovered.corner_radius = r6;
    w.hovered.expansion = 0.0;

    w.active.bg_fill = ACTIVE;
    w.active.weak_bg_fill = ACTIVE;
    w.active.bg_stroke = Stroke::new(1.0, ACCENT);
    w.active.fg_stroke = Stroke::new(1.5, Color32::from_rgb(15, 23, 42));
    w.active.corner_radius = r6;
    w.active.expansion = 0.0;

    w.open.bg_fill = HOVER;
    w.open.weak_bg_fill = HOVER;
    w.open.bg_stroke = Stroke::new(1.0, BORDER);
    w.open.fg_stroke = Stroke::new(1.0, TEXT);
    w.open.corner_radius = r6;
    v
}

/// Khung thanh trên / thanh trạng thái: nền trắng, viền mảnh.
pub fn bar_frame(top: bool) -> egui::Frame {
    egui::Frame::new()
        .fill(Color32::WHITE)
        .inner_margin(if top { Margin::symmetric(10, 7) } else { Margin::symmetric(10, 4) })
        .stroke(Stroke::new(1.0, BORDER))
}

/// Khung bảng trái / phải.
pub fn side_frame() -> egui::Frame {
    egui::Frame::new().fill(PANEL).inner_margin(Margin::symmetric(12, 10)).stroke(Stroke::new(1.0, BORDER))
}
