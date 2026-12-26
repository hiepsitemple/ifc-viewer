//! Gộp nhiều file IFC vào một mô hình chung (xem nhiều file cùng lúc).
//!
//! Mỗi file được nối vào cuối mô hình chung: phần tử, Property Set, đỉnh, chỉ số tam
//! giác của nó nằm trong các đoạn liên tiếp, ghi lại trong [`Part`]. Gỡ một file là
//! cắt các đoạn đó ra và dời chỉ số các file phía sau.
//!
//! Toạ độ: mô hình chung lấy gốc toạ độ (`origin`) của file đầu tiên; đỉnh của các file
//! sau được dời theo chênh lệch gốc (tính bằng f64), nên các file cùng hệ toạ độ dự án
//! sẽ khớp vị trí với nhau.

use std::ops::Range;

use rustc_hash::FxHashMap;

use crate::geometry::{Aabb, ModelGeometry};
use crate::model::{ElementIndex, IfcModel};

/// Vị trí của một file trong mô hình chung.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Part {
    pub elements: Range<u32>,
    pub property_sets: Range<u32>,
    pub vertices: Range<u32>,
    pub opaque: Range<u32>,
    pub transparent: Range<u32>,
}

impl Part {
    /// Phần tử `e` có thuộc file này không.
    pub fn contains(&self, e: ElementIndex) -> bool {
        self.elements.contains(&e)
    }

    /// Vị trí của file này sau khi gỡ file `removed` (nằm trước nó) khỏi mô hình chung.
    pub fn after_removal(&self, removed: &Part) -> Part {
        let shift = |r: &Range<u32>, gone: &Range<u32>| {
            if r.start >= gone.end {
                let d = gone.end - gone.start;
                r.start - d..r.end - d
            } else {
                r.clone()
            }
        };
        Part {
            elements: shift(&self.elements, &removed.elements),
            property_sets: shift(&self.property_sets, &removed.property_sets),
            vertices: shift(&self.vertices, &removed.vertices),
            opaque: shift(&self.opaque, &removed.opaque),
            transparent: shift(&self.transparent, &removed.transparent),
        }
    }
}

fn len(r: &Range<u32>) -> u32 {
    r.end - r.start
}

/// Nối `model`/`geom` của một file vào cuối mô hình chung `dst_m`/`dst_g`.
pub fn append(dst_m: &mut IfcModel, dst_g: &mut ModelGeometry, model: IfcModel, geom: ModelGeometry) -> Part {
    let e0 = dst_m.elements.len() as u32;
    let p0 = dst_m.property_sets.len() as u32;
    let v0 = dst_g.vertices.len() as u32;
    let o0 = dst_g.opaque_indices.len() as u32;
    let t0 = dst_g.transparent_indices.len() as u32;
    let part = Part {
        elements: e0..e0 + model.elements.len() as u32,
        property_sets: p0..p0 + model.property_sets.len() as u32,
        vertices: v0..v0 + geom.vertices.len() as u32,
        opaque: o0..o0 + geom.opaque_indices.len() as u32,
        transparent: t0..t0 + geom.transparent_indices.len() as u32,
    };

    if e0 == 0 && dst_g.vertices.is_empty() {
        dst_g.origin = geom.origin;
        if dst_m.schema.is_empty() {
            dst_m.schema = model.schema.clone();
        }
    } else if dst_m.schema != model.schema && !dst_m.schema.split(" + ").any(|s| s == model.schema) {
        dst_m.schema = format!("{} + {}", dst_m.schema, model.schema);
    }
    // Dời đỉnh theo chênh lệch gốc toạ độ.
    let shift: [f32; 3] = std::array::from_fn(|i| (geom.origin[i] - dst_g.origin[i]) as f32);
    let moved = shift != [0.0; 3];
    let add = |p: [f32; 3]| -> [f32; 3] { std::array::from_fn(|i| p[i] + shift[i]) };

    // ---- Mô hình ----
    for mut el in model.elements {
        el.parent = el.parent.map(|p| p + e0);
        el.storey = el.storey.map(|s| s + e0);
        for c in &mut el.children {
            *c += e0;
        }
        for p in &mut el.property_sets {
            *p += p0;
        }
        dst_m.elements.push(el);
    }
    dst_m.property_sets.extend(model.property_sets);
    dst_m.roots.extend(model.roots.iter().map(|r| r + e0));
    dst_m.storeys.extend(model.storeys.iter().map(|s| s + e0));
    for (id, idx) in model.id_to_index {
        // Express ID trùng giữa các file: giữ của file đầu.
        dst_m.id_to_index.entry(id).or_insert(idx + e0);
    }
    finish_model(dst_m);

    // ---- Hình học ----
    dst_g.grid_lines.extend(geom.grid_lines.into_iter().map(|mut l| {
        l.element += e0;
        if moved {
            l.start = add(l.start);
            l.end = add(l.end);
        }
        l
    }));
    dst_g.vertices.extend(geom.vertices.into_iter().map(|mut v| {
        if moved {
            v.position = add(v.position);
        }
        v.element += e0;
        v
    }));
    dst_g.opaque_indices.extend(geom.opaque_indices.iter().map(|i| i + v0));
    dst_g.transparent_indices.extend(geom.transparent_indices.iter().map(|i| i + v0));
    dst_g.element_bounds.extend(geom.element_bounds.into_iter().map(|b| {
        if moved && b.is_valid() { Aabb { min: add(b.min), max: add(b.max) } } else { b }
    }));
    dst_g.ranges.extend(geom.ranges.into_iter().map(|mut r| {
        r.element += e0;
        r.start += if r.transparent { t0 } else { o0 };
        r
    }));
    dst_g.failures.extend(geom.failures.into_iter().map(|(e, m)| (e + e0, m)));
    if geom.bounds.is_valid() {
        let b = if moved { Aabb { min: add(geom.bounds.min), max: add(geom.bounds.max) } } else { geom.bounds };
        dst_g.bounds.union(&b);
    }
    part
}

/// Gỡ file ở vị trí `part` khỏi mô hình chung. Vị trí các file phía sau đổi theo
/// [`Part::after_removal`].
pub fn remove(m: &mut IfcModel, g: &mut ModelGeometry, part: &Part) {
    let er = part.elements.clone();
    let ne = len(&er);
    let pr = part.property_sets.clone();
    let np = len(&pr);
    let vr = part.vertices.clone();
    let nv = len(&vr);
    // Chỉ số phần tử sau khi gỡ (None nếu thuộc file bị gỡ).
    let map_e = |e: u32| -> Option<u32> {
        if e < er.start {
            Some(e)
        } else if e >= er.end {
            Some(e - ne)
        } else {
            None
        }
    };
    let map_p = |p: u32| if p >= pr.end { p - np } else { p };

    // ---- Mô hình ----
    m.elements.drain(er.start as usize..er.end as usize);
    for el in &mut m.elements {
        el.parent = el.parent.and_then(map_e);
        el.storey = el.storey.and_then(map_e);
        el.children = el.children.iter().filter_map(|&c| map_e(c)).collect();
        for p in &mut el.property_sets {
            *p = map_p(*p);
        }
    }
    m.property_sets.drain(pr.start as usize..pr.end as usize);
    m.roots = m.roots.iter().filter_map(|&r| map_e(r)).collect();
    m.storeys = m.storeys.iter().filter_map(|&s| map_e(s)).collect();
    m.id_to_index.clear();
    // Không còn biết express ID của từng file → dựng lại theo thứ tự (file đầu được ưu tiên).
    let mut ids = FxHashMap::default();
    for (i, el) in m.elements.iter().enumerate() {
        ids.entry(el.express_id).or_insert(i as ElementIndex);
    }
    m.id_to_index = ids;
    finish_model(m);
    if m.elements.is_empty() {
        m.schema.clear();
    }

    // ---- Hình học ----
    g.vertices.drain(vr.start as usize..vr.end as usize);
    for v in &mut g.vertices[vr.start as usize..] {
        v.element -= ne;
    }
    let fix_indices = |idx: &mut Vec<u32>, cut: &Range<u32>| {
        idx.drain(cut.start as usize..cut.end as usize);
        for i in &mut idx[cut.start as usize..] {
            *i -= nv;
        }
    };
    fix_indices(&mut g.opaque_indices, &part.opaque);
    fix_indices(&mut g.transparent_indices, &part.transparent);
    g.element_bounds.drain(er.start as usize..er.end as usize);
    let (no, nt) = (len(&part.opaque), len(&part.transparent));
    g.ranges.retain(|r| !er.contains(&r.element));
    for r in &mut g.ranges {
        r.element = map_e(r.element).unwrap_or(r.element);
        if r.transparent {
            if r.start >= part.transparent.end {
                r.start -= nt;
            }
        } else if r.start >= part.opaque.end {
            r.start -= no;
        }
    }
    g.failures = std::mem::take(&mut g.failures).into_iter().filter_map(|(e, msg)| map_e(e).map(|e| (e, msg))).collect();
    g.grid_lines = std::mem::take(&mut g.grid_lines)
        .into_iter()
        .filter_map(|mut l| {
            l.element = map_e(l.element)?;
            Some(l)
        })
        .collect();
    g.bounds = Aabb::EMPTY;
    for b in &g.element_bounds {
        if b.is_valid() {
            g.bounds.union(b);
        }
    }
    if g.vertices.is_empty() {
        g.origin = [0.0; 3];
    }
}

/// Tính lại các danh sách tổng hợp: tầng theo cao độ, số lượng theo loại.
fn finish_model(m: &mut IfcModel) {
    let elev = |i: &ElementIndex| m.elements[*i as usize].elevation.unwrap_or(0.0);
    let mut storeys = std::mem::take(&mut m.storeys);
    storeys.sort_by(|a, b| elev(a).total_cmp(&elev(b)).then(a.cmp(b)));
    m.storeys = storeys;
    let mut counts: FxHashMap<&str, u32> = FxHashMap::default();
    for e in &m.elements {
        if e.has_geometry {
            *counts.entry(e.ifc_type.as_str()).or_insert(0) += 1;
        }
    }
    let mut counts: Vec<(String, u32)> = counts.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
    counts.sort();
    m.type_counts = counts;
}
