//! Cửa sổ lịch sử phiên bản của một file trên NAS: các bản cũ được server giữ lại khi file bị
//! import đè. Mỗi bản: so sánh với bản hiện tại (tải bản cũ vào cảnh rồi mở So sánh) hoặc khôi phục.

use api_types::FileVersion;
use egui::RichText;

use crate::app::ViewerApp;
use crate::i18n::tr;

pub struct History {
    /// Khoá file trên NAS (dự án + đường dẫn).
    pub key: String,
    /// File trong tab Directory.
    pub file_id: u64,
    pub name: String,
    pub list: Option<Result<Vec<FileVersion>, String>>,
    /// Bản đang chờ xác nhận khôi phục.
    pub confirm: Option<String>,
    /// Đang khôi phục (chờ server).
    pub busy: bool,
}

/// Tên hiển thị của bản cũ khi nạp vào cảnh.
pub fn version_name(file: &str, v: &FileVersion) -> String {
    let (stem, ext) = match file.rsplit_once('.') {
        Some((s, e)) => (s, format!(".{e}")),
        None => (file, String::new()),
    };
    format!("{stem} ({}){ext}", crate::shared::format_time(v.saved as i64).replace('/', "-").replace(':', "h"))
}

fn size(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1e6)
}

enum Act {
    Compare(FileVersion),
    Restore(String),
    Close,
}

pub fn history_window(app: &mut ViewerApp, ctx: &egui::Context) {
    let can_restore = app.can_write_remote();
    // Góc trên bên trái khung 3D (cửa sổ So sánh nằm ở góc dưới).
    let pos = egui::pos2(app.last_viewport.left() + 10.0, app.last_viewport.top() + 10.0);
    let Some(h) = &mut app.history else { return };
    let mut act = None;
    let mut open = true;
    egui::Window::new(crate::icons::rich(&format!("{} — {}", tr("🕘 Lịch sử phiên bản"), h.name)))
        .id(egui::Id::unique("history-window"))
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(460.0)
        .default_pos(pos)
        .show(ctx, |ui| {
            ui.weak(tr("Khi import đè file cùng tên, server giữ lại bản cũ (tối đa 10 bản mỗi file)."));
            ui.add_space(4.0);
            match &h.list {
                None => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(tr("Đang tải…"));
                    });
                }
                Some(Err(e)) => {
                    ui.colored_label(egui::Color32::from_rgb(200, 50, 50), e);
                }
                Some(Ok(list)) if list.is_empty() => {
                    ui.label(tr("Chưa có bản cũ nào."));
                }
                Some(Ok(list)) => {
                    egui::Grid::new("history-grid").striped(true).num_columns(3).spacing([12.0, 6.0]).show(ui, |ui| {
                        ui.label(RichText::new(tr("Bị thay lúc")).strong());
                        ui.label(RichText::new(tr("Dung lượng")).strong());
                        ui.label("");
                        ui.end_row();
                        for v in list {
                            ui.label(crate::shared::format_time(v.saved as i64));
                            ui.label(size(v.size));
                            ui.horizontal(|ui| {
                                if ui
                                    .button(crate::icons::rich(tr("⚖ So sánh")))
                                    .on_hover_text(tr("Nạp bản cũ vào mô hình và so sánh với bản hiện tại"))
                                    .clicked()
                                {
                                    act = Some(Act::Compare(v.clone()));
                                }
                                if can_restore {
                                    if h.confirm.as_deref() == Some(v.id.as_str()) {
                                        let red = RichText::new(tr("Khôi phục bản này?")).color(egui::Color32::from_rgb(190, 40, 40));
                                        if ui.add_enabled(!h.busy, egui::Button::new(red)).clicked() {
                                            act = Some(Act::Restore(v.id.clone()));
                                        }
                                        if ui.small_button(tr("Huỷ")).clicked() {
                                            h.confirm = None;
                                        }
                                    } else if ui
                                        .add_enabled(!h.busy, egui::Button::new(crate::icons::rich(tr("↺ Khôi phục"))))
                                        .on_hover_text(tr("Đặt bản này làm bản hiện tại; bản hiện tại được giữ lại trong lịch sử"))
                                        .clicked()
                                    {
                                        h.confirm = Some(v.id.clone());
                                    }
                                }
                            });
                            ui.end_row();
                        }
                    });
                }
            }
        });
    if !open {
        act = Some(Act::Close);
    }
    match act {
        Some(Act::Close) => app.history = None,
        Some(Act::Compare(v)) => app.compare_version(v),
        Some(Act::Restore(id)) => {
            let Some(h) = &mut app.history else { return };
            h.busy = true;
            h.confirm = None;
            let (settings, path) = app.server.settings.for_remote(&h.key);
            app.io.restore_version(&settings, path, &id);
        }
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_name_keeps_extension() {
        let v = FileVersion { id: "1".into(), size: 1, saved: 1_767_000_000 };
        let n = version_name("Lot1.ifc", &v);
        assert!(n.starts_with("Lot1 ("), "{n}");
        assert!(n.ends_with(").ifc"), "{n}");
        assert!(!n.contains('/') && !n.contains(':'), "{n}");
    }
}
