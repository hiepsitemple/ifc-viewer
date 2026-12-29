//! Dựng mesh cho toàn mô hình bằng `ifc-lite-geometry`, gộp thành buffer lớn sẵn sàng đưa lên GPU.
//!
//! - Toạ độ tính bằng f64, rồi trừ đi một gốc chung ([`ModelGeometry::origin`]) trước khi hạ xuống f32
//!   → không rung hình với mô hình có toạ độ địa lý lớn.
//! - Mỗi đỉnh mang `element` (chỉ số phần tử) để chọn đối tượng / ẩn hiện / tô màu trên GPU.
//! - Phần tử trong suốt (kính, không gian) tách riêng một danh sách index để vẽ sau.

use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use ifc_lite_core::{EntityDecoder, EntityIndex};
use ifc_lite_geometry::{GeometryRouter, Mesh};
use rustc_hash::FxHashMap;
use serde::Serialize;

use crate::model::{ElementIndex, IfcModel};
use crate::parse::GeometryJob;
use crate::style::{default_color, Rgba, StyleIndex};

/// Một đỉnh: 32 byte.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    /// RGBA 8-bit.
    pub color: [u8; 4],
    /// Chỉ số phần tử trong [`IfcModel::elements`].
    pub element: u32,
}

/// Hộp bao trục (toạ độ đã trừ gốc).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Aabb {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl Default for Aabb {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl Aabb {
    pub const EMPTY: Aabb = Aabb { min: [f32::INFINITY; 3], max: [f32::NEG_INFINITY; 3] };

    pub fn is_valid(&self) -> bool {
        self.min[0] <= self.max[0]
    }
    pub fn extend(&mut self, p: [f32; 3]) {
        for i in 0..3 {
            self.min[i] = self.min[i].min(p[i]);
            self.max[i] = self.max[i].max(p[i]);
        }
    }
    pub fn union(&mut self, o: &Aabb) {
        if o.is_valid() {
            self.extend(o.min);
            self.extend(o.max);
        }
    }
    pub fn center(&self) -> [f32; 3] {
        std::array::from_fn(|i| (self.min[i] + self.max[i]) * 0.5)
    }
    pub fn size(&self) -> [f32; 3] {
        std::array::from_fn(|i| self.max[i] - self.min[i])
    }
}

/// Một đoạn tam giác liên tiếp của một phần tử trong danh sách index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeshRange {
    pub element: ElementIndex,
    /// `true`: nằm trong `transparent_indices`, ngược lại `opaque_indices`.
    pub transparent: bool,
    /// Vị trí bắt đầu (tính theo index, không phải tam giác).
    pub start: u32,
    pub count: u32,
}

/// Geometry của cả mô hình.
#[derive(Debug, Default, Clone)]
pub struct ModelGeometry {
    /// Gốc toạ độ (đơn vị mét, hệ của file) đã trừ khỏi mọi đỉnh.
    pub origin: [f64; 3],
    pub vertices: Vec<Vertex>,
    pub opaque_indices: Vec<u32>,
    pub transparent_indices: Vec<u32>,
    /// Hộp bao từng phần tử (cùng độ dài với `IfcModel::elements`).
    pub element_bounds: Vec<Aabb>,
    pub bounds: Aabb,
    /// Các đoạn tam giác theo phần tử (dùng cho raycast chọn đối tượng).
    pub ranges: Vec<MeshRange>,
    /// Phần tử dựng hình lỗi: (chỉ số, thông báo).
    pub failures: Vec<(ElementIndex, String)>,
    /// Trục lưới (`IfcGrid`), cùng hệ toạ độ với đỉnh.
    pub grid_lines: Vec<crate::grid::GridLine>,
}

impl ModelGeometry {
    pub fn triangle_count(&self) -> usize {
        (self.opaque_indices.len() + self.transparent_indices.len()) / 3
    }
}

/// Dữ liệu dùng chung cho mọi luồng dựng hình (chuẩn bị một lần).
pub struct GeometryShared {
    pub index: Arc<EntityIndex>,
    pub voids: Arc<FxHashMap<u32, Vec<u32>>>,
    pub styles: Arc<StyleIndex>,
}

impl GeometryShared {
    /// Chuẩn bị từ nội dung file khi chưa có chỉ mục (worker dựng hình: không cần phân tích
    /// thuộc tính, chỉ cần chỉ mục bản ghi + lỗ mở + màu).
    pub fn from_content(content: &[u8]) -> Self {
        Self::prepare(content, Arc::new(ifc_lite_core::build_entity_index(content)))
    }

    pub fn prepare(content: &[u8], index: Arc<EntityIndex>) -> Self {
        let mut decoder = EntityDecoder::with_arc_index(content, index.clone());
        let voids = ifc_lite_geometry::void_index_from_content(content, &mut decoder);
        let styles = StyleIndex::build(content, &mut decoder);
        Self { index, voids: Arc::new(voids), styles: Arc::new(styles) }
    }
}

/// Bộ đệm gom mesh.
pub struct Accumulator {
    origin: Option<[f64; 3]>,
    geom: ModelGeometry,
}

impl Accumulator {
    pub fn new(element_count: usize, origin: Option<[f64; 3]>) -> Self {
        Self {
            origin,
            geom: ModelGeometry {
                element_bounds: vec![Aabb::EMPTY; element_count],
                ..Default::default()
            },
        }
    }

    pub fn origin(&self) -> Option<[f64; 3]> {
        self.origin
    }

    fn push(&mut self, element: ElementIndex, color: Rgba, mesh: &Mesh) {
        let n = mesh.positions.len() / 3;
        if n == 0 || mesh.indices.len() < 3 {
            return;
        }
        // Gốc chung = toạ độ thế giới của mesh đầu tiên, làm tròn mét.
        let origin = *self.origin.get_or_insert_with(|| {
            std::array::from_fn(|i| (mesh.origin[i] + mesh.positions[i] as f64).round())
        });
        let off: [f64; 3] = std::array::from_fn(|i| mesh.origin[i] - origin[i]);
        let has_normals = mesh.normals.len() == mesh.positions.len();
        let rgba = color.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);

        let base = self.geom.vertices.len() as u32;
        let bounds = &mut self.geom.element_bounds[element as usize];
        self.geom.vertices.reserve(n);
        for i in 0..n {
            let p: [f32; 3] = std::array::from_fn(|k| (mesh.positions[3 * i + k] as f64 + off[k]) as f32);
            let normal = if has_normals {
                [mesh.normals[3 * i], mesh.normals[3 * i + 1], mesh.normals[3 * i + 2]]
            } else {
                [0.0, 0.0, 1.0]
            };
            bounds.extend(p);
            self.geom.vertices.push(Vertex { position: p, normal, color: rgba, element });
        }
        let b = *bounds;
        self.geom.bounds.union(&b);

        let transparent = rgba[3] < 250;
        let target = if transparent { &mut self.geom.transparent_indices } else { &mut self.geom.opaque_indices };
        let start = target.len();
        // Bỏ nguyên tam giác nếu có index vượt số đỉnh (dữ liệu lỗi).
        for tri in mesh.indices.chunks_exact(3) {
            if tri.iter().all(|&i| (i as usize) < n) {
                target.extend(tri.iter().map(|&i| base + i));
            }
        }
        let count = (target.len() - start) as u32;
        if count > 0 {
            self.geom.ranges.push(MeshRange { element, transparent, start: start as u32, count });
        }
    }

    /// Gộp một bộ đệm khác (cùng gốc) vào bộ này.
    pub fn merge(&mut self, other: Accumulator) {
        self.merge_geometry(other.geom);
    }

    /// Gộp hình đã dựng ở nơi khác (luồng / worker khác, cùng gốc toạ độ) vào bộ này.
    pub fn merge_geometry(&mut self, o: ModelGeometry) {
        let base = self.geom.vertices.len() as u32;
        let (ob, tb) = (self.geom.opaque_indices.len() as u32, self.geom.transparent_indices.len() as u32);
        self.geom.ranges.extend(o.ranges.iter().map(|r| MeshRange {
            start: r.start + if r.transparent { tb } else { ob },
            ..*r
        }));
        self.geom.vertices.extend_from_slice(&o.vertices);
        self.geom.opaque_indices.extend(o.opaque_indices.iter().map(|i| i + base));
        self.geom.transparent_indices.extend(o.transparent_indices.iter().map(|i| i + base));
        for (a, b) in self.geom.element_bounds.iter_mut().zip(&o.element_bounds) {
            a.union(b);
        }
        self.geom.bounds.union(&o.bounds);
        self.geom.failures.extend(o.failures);
    }

    pub fn finish(mut self) -> ModelGeometry {
        self.geom.origin = self.origin.unwrap_or_default();
        self.geom
    }
}

/// Ngữ cảnh dựng hình của một luồng (decoder + router không chia sẻ được giữa luồng).
pub struct GeometryContext<'a> {
    decoder: EntityDecoder<'a>,
    router: GeometryRouter,
    voids: Arc<FxHashMap<u32, Vec<u32>>>,
    styles: Arc<StyleIndex>,
}

impl<'a> GeometryContext<'a> {
    pub fn new(content: &'a [u8], shared: &GeometryShared) -> Self {
        let mut decoder = EntityDecoder::with_arc_index(content, shared.index.clone());
        let router = GeometryRouter::with_units(content, &mut decoder);
        Self { decoder, router, voids: shared.voids.clone(), styles: shared.styles.clone() }
    }

    /// Dựng hình các job, ghi vào `acc`. Lỗi từng phần tử được ghi nhận, không dừng cả mô hình.
    pub fn process(&mut self, model: &IfcModel, jobs: &[GeometryJob], acc: &mut Accumulator) {
        for job in jobs {
            #[cfg(not(target_arch = "wasm32"))]
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.process_one(model, *job, acc)))
                .unwrap_or_else(|_| Err("panic trong bộ dựng hình".into()));
            #[cfg(target_arch = "wasm32")]
            let r = self.process_one(model, *job, acc);
            if let Err(msg) = r {
                acc.geom.failures.push((job.element, msg));
            }
        }
    }

    fn process_one(&mut self, model: &IfcModel, job: GeometryJob, acc: &mut Accumulator) -> Result<(), String> {
        let entity = self.decoder.decode_by_id(job.express_id).map_err(|e| e.to_string())?;
        let ifc_type = &model.element(job.element).ifc_type;
        let fallback = self.styles.element(job.express_id).unwrap_or_else(|| default_color(ifc_type));
        let has_voids = self.voids.contains_key(&job.express_id);

        let subs = if has_voids {
            self.router.process_element_with_submeshes_and_voids(&entity, &mut self.decoder, &self.voids)
        } else {
            self.router.process_element_with_submeshes(&entity, &mut self.decoder)
        };
        if let Ok(subs) = subs {
            if !subs.sub_meshes.is_empty() {
                for sm in &subs.sub_meshes {
                    let color = if subs.ids_are_materials {
                        self.styles.material(sm.geometry_id)
                    } else {
                        self.styles.item(sm.geometry_id)
                    };
                    acc.push(job.element, color.unwrap_or(fallback), &sm.mesh);
                }
                return Ok(());
            }
        }

        // Dự phòng: một mesh (hoặc vài phần nếu toạ độ quá xa nhau), một màu.
        let parts = if has_voids {
            self.router.process_element_with_voids_parts(&entity, &mut self.decoder, &self.voids)
        } else {
            self.router.process_element_parts(&entity, &mut self.decoder)
        }
        .map_err(|e| e.to_string())?;
        for m in &parts {
            acc.push(job.element, fallback, m);
        }
        Ok(())
    }
}

/// Dựng toàn bộ geometry. Trên native (feature `parallel`) chạy song song bằng rayon.
pub fn build_geometry(
    content: &[u8],
    model: &IfcModel,
    jobs: &[GeometryJob],
    shared: &GeometryShared,
    progress: &(dyn Fn(usize, usize) + Sync),
) -> ModelGeometry {
    let total = jobs.len();
    let mut ctx = GeometryContext::new(content, shared);
    let mut acc = Accumulator::new(model.elements.len(), None);

    // Dựng tuần tự tới khi có gốc toạ độ (thường ngay phần tử đầu), để mọi luồng dùng chung gốc.
    let mut start = 0;
    while start < total && acc.origin().is_none() {
        ctx.process(model, &jobs[start..start + 1], &mut acc);
        start += 1;
    }
    progress(start, total);
    let rest = &jobs[start..];

    #[cfg(feature = "parallel")]
    {
        use rayon::prelude::*;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let origin = acc.origin();
        let done = AtomicUsize::new(start);
        let chunk = (rest.len() / (rayon::current_num_threads() * 8)).clamp(16, 512);
        let parts: Vec<Accumulator> = rest
            .par_chunks(chunk)
            .map_init(
                || GeometryContext::new(content, shared),
                |ctx, jobs| {
                    let mut a = Accumulator::new(model.elements.len(), origin);
                    ctx.process(model, jobs, &mut a);
                    progress(done.fetch_add(jobs.len(), Ordering::Relaxed) + jobs.len(), total);
                    a
                },
            )
            .collect();
        for p in parts {
            acc.merge(p);
        }
    }
    #[cfg(not(feature = "parallel"))]
    {
        let mut done = start;
        for chunk in rest.chunks(64) {
            ctx.process(model, chunk, &mut acc);
            done += chunk.len();
            progress(done, total);
        }
    }
    acc.finish()
}
