//! Biểu tượng phẳng (Phosphor Fill) thay cho emoji, mỗi biểu tượng một màu.
//!
//! Chuỗi giao diện vẫn viết emoji cho dễ đọc trong code (vd. `tr("🔍 Phóng tới")`).
//! - `subst`: đổi emoji thành ký tự Phosphor (đơn sắc, theo màu chữ). `i18n::tr` gọi sẵn.
//! - `rich`: như `subst` nhưng tô màu riêng cho biểu tượng, phần chữ giữ màu của widget.

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId, WidgetText};
use egui_phosphor::fill as ph;

const BLUE: Color32 = Color32::from_rgb(0x2F, 0x7D, 0xF6);
const GREEN: Color32 = Color32::from_rgb(0x1F, 0xA3, 0x5C);
const RED: Color32 = Color32::from_rgb(0xE5, 0x48, 0x4D);
const AMBER: Color32 = Color32::from_rgb(0xF0, 0xA0, 0x20);
const ORANGE: Color32 = Color32::from_rgb(0xF2, 0x71, 0x1C);
const PURPLE: Color32 = Color32::from_rgb(0x8B, 0x5C, 0xF6);
const PINK: Color32 = Color32::from_rgb(0xE0, 0x4F, 0x9A);
const TEAL: Color32 = Color32::from_rgb(0x0E, 0x9F, 0xA0);
const INDIGO: Color32 = Color32::from_rgb(0x5B, 0x5F, 0xE0);
const SLATE: Color32 = Color32::from_rgb(0x64, 0x74, 0x8B);
const EXCEL: Color32 = Color32::from_rgb(0x1D, 0x7A, 0x46);
/// Không tô màu riêng: theo màu chữ của widget.
const NONE: Color32 = Color32::PLACEHOLDER;

/// (emoji, biểu tượng Phosphor, màu).
const MAP: &[(&str, &str, Color32)] = &[
    ("➕", ph::PLUS, GREEN),
    ("🗑", ph::TRASH, RED),
    ("🔗", ph::LINK, BLUE),
    ("💾", ph::FLOPPY_DISK, INDIGO),
    ("➜", ph::ARROW_RIGHT, NONE),
    ("⟳", ph::ARROWS_CLOCKWISE, BLUE),
    ("✂", ph::SCISSORS, ORANGE),
    ("📝", ph::NOTE_PENCIL, AMBER),
    ("👥", ph::USERS, INDIGO),
    ("🔍", ph::MAGNIFYING_GLASS, BLUE),
    ("🔎", ph::MAGNIFYING_GLASS_PLUS, BLUE),
    ("🎨", ph::PALETTE, PINK),
    ("📐", ph::ANGLE, TEAL),
    ("📏", ph::RULER, TEAL),
    ("📁", ph::FOLDER, AMBER),
    ("📂", ph::FOLDER_OPEN, AMBER),
    ("👻", ph::GHOST, PURPLE),
    ("👁", ph::EYE, BLUE),
    ("🙈", ph::EYE_SLASH, SLATE),
    ("🎯", ph::CROSSHAIR, RED),
    ("📋", ph::CLIPBOARD_TEXT, SLATE),
    ("✏", ph::PENCIL_SIMPLE, ORANGE),
    ("↺", ph::ARROW_COUNTER_CLOCKWISE, SLATE),
    ("↻", ph::ARROW_CLOCKWISE, SLATE),
    ("📊", ph::MICROSOFT_EXCEL_LOGO, EXCEL),
    ("📷", ph::CAMERA, BLUE),
    ("📥", ph::DOWNLOAD_SIMPLE, GREEN),
    ("📤", ph::UPLOAD_SIMPLE, BLUE),
    ("📺", ph::TELEVISION_SIMPLE, BLUE),
    ("✖", ph::X_CIRCLE, RED),
    ("✕", ph::X, NONE),
    ("👤", ph::USER, INDIGO),
    ("✔", ph::CHECK, GREEN),
    ("☑", ph::CHECK_SQUARE, GREEN),
    ("🔄", ph::ARROWS_CLOCKWISE, BLUE),
    ("▾", ph::CARET_DOWN, NONE),
    ("⏷", ph::FUNNEL, BLUE),
    ("🔑", ph::KEY, AMBER),
    ("🔒", ph::LOCK, SLATE),
    ("🔓", ph::LOCK_OPEN, SLATE),
    ("⚙", ph::GEAR, SLATE),
    ("⚖", ph::SCALES, PURPLE),
    ("⚠", ph::WARNING, AMBER),
    ("🗄", ph::DATABASE, INDIGO),
    ("💥", ph::LIGHTNING, RED),
    ("👆", ph::HAND_POINTING, BLUE),
    ("🏗", ph::CRANE, ORANGE),
    ("🎛", ph::SLIDERS, SLATE),
    ("📄", ph::FILE_TEXT, SLATE),
    ("⏏", ph::EJECT, SLATE),
    ("🧽", ph::ERASER, SLATE),
    ("🌳", ph::TREE_STRUCTURE, GREEN),
    ("🔌", ph::PLUG, GREEN),
    ("🏠", ph::HOUSE, NONE),
    ("◀", ph::CARET_LEFT, NONE),
    ("▶", ph::PLAY, GREEN),
    ("🖼", ph::IMAGE, TEAL),
    ("🧊", ph::CUBE, BLUE),
    ("🧩", ph::PACKAGE, PURPLE),
    ("▦", ph::GRID_FOUR, SLATE),
    ("🕘", ph::CLOCK_COUNTER_CLOCKWISE, INDIGO),
];

fn lookup(ch: char) -> Option<(&'static str, Color32)> {
    let mut buf = [0u8; 4];
    let s = ch.encode_utf8(&mut buf);
    MAP.iter().find(|(e, _, _)| *e == s).map(|(_, p, c)| (*p, *c))
}

fn icon_color(ch: char) -> Option<Color32> {
    MAP.iter().find(|(_, p, _)| p.starts_with(ch)).map(|(_, _, c)| *c)
}

/// Đổi emoji thành biểu tượng Phosphor (bỏ cả ký tự chọn kiểu U+FE0F đi kèm).
pub fn subst(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if ch == '\u{FE0F}' {
            continue;
        }
        match lookup(ch) {
            Some((p, _)) => out.push_str(p),
            None => out.push(ch),
        }
    }
    out
}

/// Cỡ chữ của nút / nhãn (khớp `theme::apply`).
const SIZE: f32 = 15.0;

/// Chữ có biểu tượng màu: biểu tượng tô màu riêng, phần chữ theo màu của widget.
pub fn rich(s: &str) -> WidgetText {
    let s = subst(s);
    if !s.chars().any(|c| icon_color(c).is_some()) {
        return s.into();
    }
    let font = FontId::proportional(SIZE);
    let mut job = LayoutJob::default();
    let mut run = String::new();
    let flush = |job: &mut LayoutJob, run: &mut String| {
        if !run.is_empty() {
            job.append(run, 0.0, TextFormat::simple(font.clone(), Color32::PLACEHOLDER));
            run.clear();
        }
    };
    for ch in s.chars() {
        match icon_color(ch) {
            Some(c) => {
                flush(&mut job, &mut run);
                let mut b = [0u8; 4];
                job.append(ch.encode_utf8(&mut b), 0.0, TextFormat::simple(font.clone(), c));
            }
            None => run.push(ch),
        }
    }
    flush(&mut job, &mut run);
    job.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_known_emoji() {
        let s = subst("🔍 Phóng tới ▾");
        assert!(!s.contains('🔍') && !s.contains('▾'));
        assert!(s.contains(" Phóng tới "));
        assert_eq!(subst("không có biểu tượng"), "không có biểu tượng");
        assert_eq!(subst("⚠\u{FE0F} x"), format!("{} x", ph::WARNING));
    }
}

#[cfg(test)]
mod glyph_tests {
    /// Mọi chuỗi giao diện (mọi ngôn ngữ trừ tiếng Nhật, có font riêng nạp khi chọn) phải vẽ
    /// được bằng font của app sau khi đổi emoji sang biểu tượng: ký tự thiếu sẽ hiện thành ô
    /// vuông (lỗi cũ: 🔗 trong "Chia sẻ view…").
    #[test]
    fn every_ui_string_has_glyphs() {
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        for _ in 0..2 {
            ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        }
        let tsv = include_str!("../i18n.tsv");
        let font = egui::FontId::proportional(14.0);
        let mut missing = std::collections::BTreeSet::new();
        for line in tsv.lines() {
            for (col, cell) in line.split('\t').enumerate() {
                if col == 4 {
                    continue; // tiếng Nhật
                }
                let s = super::subst(cell);
                for c in s.chars() {
                    if !c.is_control() && !ctx.fonts_mut(|f| f.has_glyph(&font, c)) {
                        missing.insert(format!("{c} (U+{:04X}) trong \"{}\"", c as u32, cell.chars().take(30).collect::<String>()));
                    }
                }
            }
        }
        assert!(missing.is_empty(), "ký tự không có trong font:\n{}", missing.into_iter().collect::<Vec<_>>().join("\n"));
    }
}
