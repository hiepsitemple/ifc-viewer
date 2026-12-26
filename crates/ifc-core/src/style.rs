//! Màu sắc: `IfcStyledItem` → màu của geometry item, màu vật liệu, và màu mặc định theo loại.
//!
//! Thứ tự ưu tiên khi tô một sub-mesh:
//! 1. Style gắn trực tiếp vào geometry item (hoặc vào vật liệu nếu sub-mesh theo lớp vật liệu).
//! 2. Màu vật liệu gán cho phần tử (`IfcRelAssociatesMaterial`).
//! 3. Màu mặc định theo lớp IFC ([`default_color`]).
//!
//! Kết quả phép cắt (`IfcBooleanResult` / `IfcBooleanClippingResult`, Tekla dùng cho dầm cột cắt vát)
//! thường không có style riêng: style nằm ở toán hạng đầu (khối gốc). Khi đó lấy màu của khối gốc.

use ifc_lite_core::{keyword_eq, EntityDecoder, EntityScanner};
use rustc_hash::FxHashMap;

use crate::values::{real, refs};

pub type Rgba = [f32; 4];

#[derive(Debug, Default)]
pub struct StyleIndex {
    item_colors: FxHashMap<u32, Rgba>,
    material_colors: FxHashMap<u32, Rgba>,
    element_colors: FxHashMap<u32, Rgba>,
}

impl StyleIndex {
    pub fn item(&self, id: u32) -> Option<Rgba> {
        self.item_colors.get(&id).copied()
    }
    pub fn material(&self, id: u32) -> Option<Rgba> {
        self.material_colors.get(&id).copied()
    }
    pub fn element(&self, id: u32) -> Option<Rgba> {
        self.element_colors.get(&id).copied()
    }

    pub fn build(content: &[u8], decoder: &mut EntityDecoder) -> Self {
        let mut styled = Vec::new();
        let mut booleans = Vec::new();
        let mut mat_defs = Vec::new();
        let mut assoc = Vec::new();
        let mut scanner = EntityScanner::new(content);
        while let Some((_, t, s, e)) = scanner.next_entity() {
            if keyword_eq(t, "IFCSTYLEDITEM") {
                styled.push((s, e));
            } else if keyword_eq(t, "IFCBOOLEANCLIPPINGRESULT") || keyword_eq(t, "IFCBOOLEANRESULT") {
                booleans.push((s, e));
            } else if keyword_eq(t, "IFCMATERIALDEFINITIONREPRESENTATION") {
                mat_defs.push((s, e));
            } else if keyword_eq(t, "IFCRELASSOCIATESMATERIAL") {
                assoc.push((s, e));
            }
        }

        let mut idx = StyleIndex::default();
        let mut memo: FxHashMap<u32, Option<Rgba>> = FxHashMap::default();

        for (s, e) in styled {
            let Ok(item) = decoder.decode_at(s, e) else { continue };
            let Some(target) = item.get_ref(0) else { continue };
            if let Some(c) = first_color(decoder, &refs(&item, 1), &mut memo) {
                idx.item_colors.insert(target, c);
            }
        }

        // Phép cắt không có style riêng: lấy màu của toán hạng đầu (đệ quy qua các phép cắt lồng nhau).
        let mut first_operand: FxHashMap<u32, u32> = FxHashMap::default();
        let mut boolean_ids = Vec::new();
        for (s, e) in booleans {
            let Ok(b) = decoder.decode_at(s, e) else { continue };
            if let Some(first) = b.get_ref(1) {
                first_operand.insert(b.id, first);
                boolean_ids.push(b.id);
            }
        }
        for id in boolean_ids {
            if idx.item_colors.contains_key(&id) {
                continue;
            }
            let mut cur = id;
            for _ in 0..32 {
                match first_operand.get(&cur) {
                    Some(&next) => {
                        if let Some(c) = idx.item_colors.get(&next).copied() {
                            idx.item_colors.insert(id, c);
                            break;
                        }
                        cur = next;
                    }
                    None => break,
                }
            }
        }

        // Vật liệu → IfcStyledRepresentation → IfcStyledItem → màu.
        for (s, e) in mat_defs {
            let Ok(def) = decoder.decode_at(s, e) else { continue };
            let Some(material) = def.get_ref(3) else { continue };
            'reps: for rep in refs(&def, 2) {
                let Ok(rep) = decoder.decode_by_id(rep) else { continue };
                for item_id in refs(&rep, 3) {
                    let Ok(item) = decoder.decode_by_id(item_id) else { continue };
                    if let Some(c) = first_color(decoder, &refs(&item, 1), &mut memo) {
                        idx.material_colors.insert(material, c);
                        break 'reps;
                    }
                }
            }
        }

        for (s, e) in assoc {
            let Ok(rel) = decoder.decode_at(s, e) else { continue };
            let Some(relating) = rel.get_ref(5) else { continue };
            if let Some(c) = material_color(decoder, &idx.material_colors, relating, 0) {
                for target in refs(&rel, 4) {
                    idx.element_colors.entry(target).or_insert(c);
                }
            }
        }
        idx
    }
}

fn first_color(decoder: &mut EntityDecoder, styles: &[u32], memo: &mut FxHashMap<u32, Option<Rgba>>) -> Option<Rgba> {
    styles.iter().find_map(|&s| style_color(decoder, s, memo, 0))
}

/// IfcPresentationStyleAssignment / IfcSurfaceStyle / IfcSurfaceStyleShading|Rendering → màu.
fn style_color(decoder: &mut EntityDecoder, id: u32, memo: &mut FxHashMap<u32, Option<Rgba>>, depth: u8) -> Option<Rgba> {
    if depth > 4 {
        return None;
    }
    if let Some(c) = memo.get(&id) {
        return *c;
    }
    let e = decoder.decode_by_id(id).ok()?;
    let color = match e.ifc_type.as_str() {
        "IFCPRESENTATIONSTYLEASSIGNMENT" => {
            refs(&e, 0).into_iter().find_map(|s| style_color(decoder, s, memo, depth + 1))
        }
        "IFCSURFACESTYLE" => refs(&e, 2).into_iter().find_map(|s| style_color(decoder, s, memo, depth + 1)),
        "IFCSURFACESTYLESHADING" | "IFCSURFACESTYLERENDERING" => {
            let transparency = real(&e, 1).unwrap_or(0.0).clamp(0.0, 1.0);
            e.get_ref(0).and_then(|c| decoder.decode_by_id(c).ok()).and_then(|rgb| {
                Some([
                    real(&rgb, 1)? as f32,
                    real(&rgb, 2)? as f32,
                    real(&rgb, 3)? as f32,
                    (1.0 - transparency) as f32,
                ])
            })
        }
        _ => None,
    };
    memo.insert(id, color);
    color
}

/// Màu của một định nghĩa vật liệu bất kỳ (Material, LayerSet(Usage), List, ConstituentSet, ProfileSet(Usage)).
fn material_color(decoder: &mut EntityDecoder, mats: &FxHashMap<u32, Rgba>, id: u32, depth: u8) -> Option<Rgba> {
    if depth > 4 {
        return None;
    }
    if let Some(c) = mats.get(&id) {
        return Some(*c);
    }
    let e = decoder.decode_by_id(id).ok()?;
    let next: Vec<u32> = match e.ifc_type.as_str() {
        "IFCMATERIALLAYERSETUSAGE" | "IFCMATERIALPROFILESETUSAGE" | "IFCMATERIALPROFILESETUSAGETAPERING" => {
            e.get_ref(0).into_iter().collect()
        }
        "IFCMATERIALLAYERSET" | "IFCMATERIALLIST" => refs(&e, 0),
        "IFCMATERIALLAYER" | "IFCMATERIALLAYERWITHOFFSETS" => e.get_ref(0).into_iter().collect(),
        "IFCMATERIALCONSTITUENTSET" | "IFCMATERIALPROFILESET" => refs(&e, 2),
        "IFCMATERIALCONSTITUENT" | "IFCMATERIALPROFILE" | "IFCMATERIALPROFILEWITHOFFSETS" => {
            e.get_ref(2).into_iter().collect()
        }
        _ => Vec::new(),
    };
    next.into_iter().find_map(|n| material_color(decoder, mats, n, depth + 1))
}

/// Màu mặc định theo lớp IFC (khi file không khai báo style).
pub fn default_color(ifc_type: &str) -> Rgba {
    let t = ifc_type.to_ascii_uppercase();
    let t = t.trim_end_matches("STANDARDCASE").trim_end_matches("ELEMENTEDCASE");
    match t {
        "IFCWALL" | "IFCCURTAINWALL" => [0.86, 0.85, 0.82, 1.0],
        "IFCSLAB" | "IFCFOOTING" | "IFCPILE" => [0.70, 0.70, 0.70, 1.0],
        "IFCROOF" => [0.70, 0.33, 0.25, 1.0],
        "IFCCOLUMN" | "IFCBEAM" | "IFCMEMBER" => [0.62, 0.64, 0.68, 1.0],
        "IFCPLATE" => [0.55, 0.65, 0.75, 1.0],
        "IFCWINDOW" => [0.55, 0.75, 0.90, 0.45],
        "IFCDOOR" => [0.62, 0.45, 0.30, 1.0],
        "IFCSTAIR" | "IFCSTAIRFLIGHT" | "IFCRAMP" | "IFCRAMPFLIGHT" => [0.78, 0.74, 0.66, 1.0],
        "IFCRAILING" => [0.40, 0.40, 0.42, 1.0],
        "IFCCOVERING" => [0.90, 0.88, 0.80, 1.0],
        "IFCFURNISHINGELEMENT" | "IFCFURNITURE" => [0.75, 0.60, 0.42, 1.0],
        "IFCSPACE" | "IFCSPATIALZONE" => [0.55, 0.80, 0.95, 0.25],
        "IFCSITE" | "IFCGEOGRAPHICELEMENT" => [0.55, 0.68, 0.45, 1.0],
        "IFCREINFORCINGBAR" | "IFCREINFORCINGMESH" | "IFCTENDON" => [0.50, 0.30, 0.25, 1.0],
        t if t.contains("PIPE") || t.contains("DUCT") || t.contains("FLOW") || t.contains("CABLE") => {
            [0.30, 0.55, 0.75, 1.0]
        }
        _ => [0.80, 0.80, 0.80, 1.0],
    }
}
