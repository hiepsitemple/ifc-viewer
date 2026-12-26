//! Hệ plugin: mở rộng viewer mà không sửa lõi.
//!
//! Plugin được biên dịch tĩnh (WASM không nạp thư viện động), đăng ký bằng
//! [`crate::ViewerApp::with_plugin`]. Mỗi plugin có một mục riêng ở bảng bên phải
//! và nhận các sự kiện tải mô hình / chọn đối tượng.
//!
//! Ví dụ tích hợp về sau: đo kích thước, highlight theo điều kiện, kết nối công cụ khác.

use crate::i18n::tr;
use ifc_core::ElementIndex;

use crate::io::Io;
use crate::scene::Scene;

/// Ngữ cảnh plugin được dùng trong `ui`.
pub struct PluginCtx<'a> {
    pub scene: Option<&'a mut Scene>,
    pub io: &'a Io,
}

pub trait ViewerPlugin {
    /// Tên hiển thị.
    fn name(&self) -> &str;
    /// Sau khi tải xong một mô hình.
    fn on_model_loaded(&mut self, _scene: &Scene) {}
    /// Khi đối tượng đang chọn thay đổi.
    fn on_selection_changed(&mut self, _scene: &Scene, _selected: Option<ElementIndex>) {}
    /// Vẽ giao diện của plugin.
    fn ui(&mut self, ui: &mut egui::Ui, ctx: PluginCtx<'_>);
}

/// Plugin có sẵn: xuất dữ liệu ra JSON.
#[derive(Default)]
pub struct JsonExportPlugin;

impl ViewerPlugin for JsonExportPlugin {
    fn name(&self) -> &str {
        tr("Xuất JSON")
    }

    fn ui(&mut self, ui: &mut egui::Ui, ctx: PluginCtx<'_>) {
        let Some(scene) = ctx.scene else {
            ui.weak(tr("Chưa mở mô hình."));
            return;
        };
        let stem = scene.name.trim_end_matches(".ifc").trim_end_matches(".IFC").to_owned();
        let export = |only: Option<Vec<ElementIndex>>, suffix: &str| {
            match ifc_core::export::to_json(&scene.model, only.as_deref(), true) {
                Ok(json) => ctx.io.save_file(&format!("{stem}{suffix}.json"), json.into_bytes(), "application/json"),
                Err(e) => log::error!("xuất JSON lỗi: {e}"),
            }
        };
        ui.horizontal_wrapped(|ui| {
            if ui.button(tr("Tất cả")).clicked() {
                export(None, "");
            }
            if ui.button(tr("Đang hiển thị")).clicked() {
                let only = (0..scene.model.elements.len() as u32)
                    .filter(|&i| scene.model.element(i).has_geometry && scene.is_visible(i))
                    .collect();
                export(Some(only), "-hien-thi");
            }
            let sel = scene.selection_elements();
            if ui.add_enabled(!sel.is_empty(), egui::Button::new(tr("Đang chọn"))).clicked() {
                export(Some(sel), "-chon");
            }
        });
    }
}
