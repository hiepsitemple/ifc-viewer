//! Lưới trục: `IfcGrid` → các đoạn thẳng `IfcGridAxis` (tên trục + hai đầu mút), cùng hệ toạ độ với
//! [`ModelGeometry`](crate::ModelGeometry) (mét, đã trừ gốc chung).

use ifc_lite_core::{keyword_eq, EntityDecoder, EntityIndex, EntityScanner};
use ifc_lite_geometry::GeometryRouter;
use std::sync::Arc;

use crate::model::{ElementIndex, IfcModel};
use crate::values::{refs, text};

/// Một trục lưới.
#[derive(Debug, Clone, PartialEq)]
pub struct GridLine {
    /// Phần tử `IfcGrid` chứa trục.
    pub element: ElementIndex,
    /// Tên trục (`A`, `1`, `10c`…).
    pub tag: String,
    pub start: [f32; 3],
    pub end: [f32; 3],
}

/// Đọc mọi trục lưới trong file. `origin`: gốc chung đã trừ khỏi hình học.
pub fn extract(content: &[u8], index: Arc<EntityIndex>, model: &IfcModel, origin: [f64; 3]) -> Vec<GridLine> {
    let mut grids = Vec::new();
    let mut scanner = EntityScanner::new(content);
    while let Some((id, t, _, _)) = scanner.next_entity() {
        if keyword_eq(t, "IFCGRID") {
            grids.push(id);
        }
    }
    if grids.is_empty() {
        return Vec::new();
    }
    let mut decoder = EntityDecoder::with_arc_index(content, index);
    let router = GeometryRouter::with_units(content, &mut decoder);
    let scale = router.unit_scale();
    let mut out = Vec::new();
    for gid in grids {
        let Some(&element) = model.id_to_index.get(&gid) else { continue };
        let Ok(grid) = decoder.decode_by_id(gid) else { continue };
        // Ma trận đặt (cột chính, phần dời đã đổi ra mét).
        let m = router.resolve_scaled_placement(&grid, &mut decoder).unwrap_or_else(|_| identity());
        let world = |p: [f64; 3]| -> [f32; 3] {
            let p = [p[0] * scale, p[1] * scale, p[2] * scale];
            std::array::from_fn(|r| (m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r] - origin[r]) as f32)
        };
        // UAxes, VAxes, WAxes (thuộc tính 7, 8, 9).
        for attr in 7..=9 {
            for axis_id in refs(&grid, attr) {
                let Ok(axis) = decoder.decode_by_id(axis_id) else { continue };
                let tag = text(&axis, 0).unwrap_or_default();
                let Some(curve) = axis.get_ref(1) else { continue };
                if let Some((a, b)) = curve_ends(&mut decoder, curve) {
                    out.push(GridLine { element, tag, start: world(a), end: world(b) });
                }
            }
        }
    }
    out
}

fn identity() -> [f64; 16] {
    let mut m = [0.0; 16];
    m[0] = 1.0;
    m[5] = 1.0;
    m[10] = 1.0;
    m[15] = 1.0;
    m
}

/// Toạ độ một `IfcCartesianPoint` (2D thì z = 0).
fn point(decoder: &mut EntityDecoder, id: u32) -> Option<[f64; 3]> {
    let p = decoder.decode_by_id(id).ok()?;
    let list = p.get(0)?.as_list()?;
    let c: Vec<f64> = list.iter().filter_map(|v| v.as_float()).collect();
    match c.len() {
        2 => Some([c[0], c[1], 0.0]),
        n if n >= 3 => Some([c[0], c[1], c[2]]),
        _ => None,
    }
}

/// Hai đầu mút của trục: `IfcPolyline` (điểm đầu và cuối) hoặc `IfcTrimmedCurve` trên `IfcLine`.
fn curve_ends(decoder: &mut EntityDecoder, id: u32) -> Option<([f64; 3], [f64; 3])> {
    let c = decoder.decode_by_id(id).ok()?;
    match c.ifc_type.as_str() {
        "IFCPOLYLINE" => {
            let pts = refs(&c, 0);
            Some((point(decoder, *pts.first()?)?, point(decoder, *pts.last()?)?))
        }
        "IFCTRIMMEDCURVE" => {
            let line = decoder.decode_by_id(c.get_ref(0)?).ok()?;
            if line.ifc_type.as_str() != "IFCLINE" {
                return None;
            }
            let origin = point(decoder, line.get_ref(0)?)?;
            let vector = decoder.decode_by_id(line.get_ref(1)?).ok()?;
            let dir = decoder.decode_by_id(vector.get_ref(0)?).ok()?;
            let d: Vec<f64> = dir.get(0)?.as_list()?.iter().filter_map(|v| v.as_float()).collect();
            let mag = vector.get(1).and_then(|v| v.as_float()).unwrap_or(1.0);
            let len = (d.iter().map(|x| x * x).sum::<f64>()).sqrt().max(1e-12);
            let d = [d.first().copied().unwrap_or(0.0) / len, d.get(1).copied().unwrap_or(0.0) / len, d.get(2).copied().unwrap_or(0.0) / len];
            let at = |t: f64| std::array::from_fn(|i| origin[i] + d[i] * mag * t);
            // Mốc cắt: điểm (IfcCartesianPoint) hoặc tham số (IFCPARAMETERVALUE).
            let mut trim = |attr: usize| -> Option<[f64; 3]> {
                let list = c.get(attr)?.as_list()?;
                for v in list {
                    if let Some(r) = v.as_entity_ref() {
                        if let Some(p) = point(decoder, r) {
                            return Some(p);
                        }
                    }
                }
                list.iter().find_map(|v| v.as_float()).map(at)
            };
            Some((trim(1)?, trim(2)?))
        }
        _ => None,
    }
}
