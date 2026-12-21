//! # viewer-engine
//!
//! Viewer IFC dựng trên `eframe` (egui + wgpu), chạy cả desktop lẫn web (WASM).
//!
//! - [`gpu`]: renderer wgpu (MSAA, depth, trạng thái phần tử trong texture).
//! - [`camera`]: orbit / pan / zoom / fit.
//! - [`picking`]: raycast chọn đối tượng.
//! - [`section`]: mặt cắt và hộp cắt.
//! - [`scene`]: ẩn/hiện theo tầng, loại, phần tử; cô lập.
//! - [`plugin`]: điểm mở rộng.
//! - [`io`]: mở file, lưu file, API server NAS.

pub mod camera;
pub mod gpu;
pub mod io;
pub mod loader;
pub mod picking;
pub mod plugin;
pub mod scene;
pub mod section;

mod app;
mod ui;

pub use app::ViewerApp;
pub use plugin::{PluginCtx, ViewerPlugin};

/// Tiêu đề cửa sổ / tab.
pub const APP_TITLE: &str = "IFC Viewer";
