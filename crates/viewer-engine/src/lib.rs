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
//! - [`gizmo`]: tay nắm kéo mặt cắt trong khung 3D.
//! - [`views`]: view đã lưu (dải ảnh thu nhỏ ở đáy khung 3D).
//! - [`export`]: hộp thoại xuất Excel.

#[macro_use]
pub mod i18n;
pub mod icons;
pub mod bcf;
pub mod camera;
pub mod directory;
pub mod elemlist;
pub mod export;
pub mod filter;
pub mod store;
pub mod colorby;
pub mod measure;
pub mod notes;
pub mod gizmo;
pub mod grid;
pub mod gpu;
pub mod io;
pub mod loader;
pub mod picking;
pub mod plugin;
pub mod scene;
pub mod section;
pub mod viewcube;
pub mod views;

mod admin;
mod company;
mod folder_access;
mod members;
mod shared;
mod compare;
mod history;
mod account;
mod quantity;
mod site;
mod photos;
mod clash;
mod theme;
mod app;
mod start;
mod ui;

pub use app::ViewerApp;
pub use plugin::{PluginCtx, ViewerPlugin};

/// Tiêu đề cửa sổ / tab.
pub const APP_TITLE: &str = "IFC Viewer";
