//! # ifc-core
//!
//! Đọc file IFC (IFC2x3 / IFC4 / IFC4x3) thành:
//! - [`IfcModel`]: phần tử, cây không gian Project → Site → Building → Storey → Element,
//!   Property Set / Quantity Set.
//! - [`ModelGeometry`]: buffer đỉnh/index đã gộp, sẵn sàng đưa lên GPU.
//!
//! Crate này không biết gì về GPU hay UI, nên dùng lại được cho CLI, server hay plugin.
//! Parser STEP và nhân hình học dùng `ifc-lite` (MPL-2.0) bên dưới; API công khai của
//! crate này không lộ kiểu của `ifc-lite`, để có thể thay backend về sau.
//!
//! ```no_run
//! let bytes = std::fs::read("model.ifc").unwrap();
//! let loaded = ifc_core::load(&bytes, &|stage| println!("{stage:?}")).unwrap();
//! println!("{} phần tử, {} tam giác", loaded.model.elements.len(), loaded.geometry.triangle_count());
//! ```

pub mod cache;
pub mod geometry;
pub mod grid;
pub mod merge;
pub mod model;
pub mod parse;
pub mod style;
mod values;

#[cfg(feature = "json")]
pub mod export;
pub mod table;

pub use geometry::{build_geometry, Aabb, Accumulator, GeometryContext, GeometryShared, MeshRange, ModelGeometry, Vertex};
pub use model::*;
pub use parse::{parse_model, GeometryJob, ParsedModel};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("không phải file IFC (thiếu header ISO-10303-21)")]
    NotIfc,
    #[error("file IFC không có phần tử nào")]
    Empty,
}

/// Giai đoạn tải, để hiển thị tiến độ.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LoadStage {
    Parsing,
    Preparing,
    /// (đã xong, tổng số) phần tử dựng hình.
    Meshing(usize, usize),
    Done,
}

/// Mô hình đã tải đầy đủ.
pub struct LoadedModel {
    pub model: IfcModel,
    pub geometry: ModelGeometry,
}

/// Tải đồng bộ toàn bộ (parse + geometry). Trên native dựng hình song song.
pub fn load(content: &[u8], progress: &(dyn Fn(LoadStage) + Sync)) -> Result<LoadedModel, Error> {
    progress(LoadStage::Parsing);
    let parsed = parse_model(content)?;
    progress(LoadStage::Preparing);
    let shared = GeometryShared::prepare(content, parsed.index.clone());
    let mut geometry = build_geometry(content, &parsed.model, &parsed.jobs, &shared, &|d, t| {
        progress(LoadStage::Meshing(d, t))
    });
    geometry.grid_lines = grid::extract(content, parsed.index.clone(), &parsed.model, geometry.origin);
    progress(LoadStage::Done);
    Ok(LoadedModel { model: parsed.model, geometry })
}
