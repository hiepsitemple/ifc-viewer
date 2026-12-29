//! Lượt parse ngữ nghĩa: phần tử, cây không gian, Property/Quantity Set.
//!
//! Chỉ quét file một lần (`EntityScanner`) để lấy vị trí bản ghi cần thiết,
//! rồi decode đúng những bản ghi đó. Geometry làm ở [`crate::geometry`].

use std::sync::Arc;

use ifc_lite_core::{
    build_entity_index, has_geometry_by_name, is_geometry_job, is_representationless_spatial_container_by_name,
    keyword_eq, nth_attribute_is_present, DecodedEntity, EntityDecoder, EntityIndex, EntityScanner,
};
use rustc_hash::FxHashMap;

use crate::model::*;
use crate::values::{real, refs, text, to_property_value};
use crate::Error;

/// Một phần tử cần dựng hình.
#[derive(Debug, Clone, Copy)]
pub struct GeometryJob {
    pub element: ElementIndex,
    pub express_id: u32,
}

/// Kết quả lượt parse ngữ nghĩa.
pub struct ParsedModel {
    pub model: IfcModel,
    pub jobs: Vec<GeometryJob>,
    /// Chỉ mục `#id → vị trí bản ghi`, dùng lại cho lượt geometry.
    pub index: Arc<EntityIndex>,
}

/// Các lớp không đưa vào mô hình (bị trừ khối vào phần tử chủ).
fn is_excluded(type_upper: &str) -> bool {
    matches!(type_upper, "IFCOPENINGELEMENT" | "IFCOPENINGSTANDARDCASE" | "IFCVOIDINGFEATURE")
}

pub fn parse_model(content: &[u8]) -> Result<ParsedModel, Error> {
    let schema = read_file_schema(content).unwrap_or_else(|| "UNKNOWN".into());
    if !content.starts_with(b"ISO-10303-21") && !content.windows(12).take(4096).any(|w| w == b"ISO-10303-21") {
        return Err(Error::NotIfc);
    }

    // ---- 1. Quét một lượt, gom vị trí các bản ghi quan tâm ----
    let mut objects: Vec<(u32, usize, usize, bool)> = Vec::new(); // (id, start, end, geometry_job)
    let mut aggregates = Vec::new();
    let mut contained = Vec::new();
    let mut by_props = Vec::new();
    let mut by_type = Vec::new();
    let mut by_material = Vec::new();

    let mut scanner = EntityScanner::new(content);
    while let Some((id, type_name, start, end)) = scanner.next_entity() {
        if keyword_eq(type_name, "IFCRELAGGREGATES") || keyword_eq(type_name, "IFCRELNESTS") {
            aggregates.push((start, end));
        } else if keyword_eq(type_name, "IFCRELCONTAINEDINSPATIALSTRUCTURE") {
            contained.push((start, end));
        } else if keyword_eq(type_name, "IFCRELDEFINESBYPROPERTIES") {
            by_props.push((start, end));
        } else if keyword_eq(type_name, "IFCRELDEFINESBYTYPE") {
            by_type.push((start, end));
        } else if keyword_eq(type_name, "IFCRELASSOCIATESMATERIAL") {
            by_material.push((start, end));
        } else if keyword_eq(type_name, "IFCPROJECT") {
            objects.push((id, start, end, false));
        } else if has_geometry_by_name(type_name) || is_representationless_spatial_container_by_name(type_name) {
            if is_excluded(&type_name.to_ascii_uppercase()) {
                continue;
            }
            // Chỉ dựng hình khi thuộc tính Representation (thứ 7) có giá trị.
            let bytes = &content[start..end];
            let job = is_geometry_job(type_name, bytes) && nth_attribute_is_present(bytes, 6);
            objects.push((id, start, end, job));
        }
    }
    if objects.is_empty() {
        return Err(Error::Empty);
    }

    let index = Arc::new(build_entity_index(content));
    let mut decoder = EntityDecoder::with_arc_index(content, index.clone());

    // ---- 2. Phần tử ----
    let mut model = IfcModel { schema, ..Default::default() };
    let mut jobs = Vec::new();
    for &(id, start, end, job) in &objects {
        let Ok(e) = decoder.decode_at(start, end) else { continue };
        let element = decode_element(&e);
        let index = model.elements.len() as ElementIndex;
        model.id_to_index.insert(id, index);
        if job {
            jobs.push(GeometryJob { element: index, express_id: id });
        }
        model.elements.push(Element { has_geometry: job, ..element });
    }

    // ---- 3. Cây không gian ----
    let link = |parent: u32, child: u32, model: &mut IfcModel| {
        let (Some(p), Some(c)) = (model.by_express_id(parent), model.by_express_id(child)) else { return };
        if p == c || model.elements[c as usize].parent.is_some() {
            return; // mỗi phần tử chỉ có một cha
        }
        model.elements[c as usize].parent = Some(p);
        model.elements[p as usize].children.push(c);
    };
    for &(start, end) in &aggregates {
        let Ok(rel) = decoder.decode_at(start, end) else { continue };
        let Some(parent) = rel.get_ref(4) else { continue };
        for child in refs(&rel, 5) {
            link(parent, child, &mut model);
        }
    }
    for &(start, end) in &contained {
        let Ok(rel) = decoder.decode_at(start, end) else { continue };
        let Some(parent) = rel.get_ref(5) else { continue };
        for child in refs(&rel, 4) {
            link(parent, child, &mut model);
        }
    }

    // ---- 4. Property Set & Type ----
    // Đọc các quan hệ trước, rồi decode mọi Pset (phần tốn thời gian) song song, cuối cùng gán
    // theo đúng thứ tự gặp đầu tiên: kết quả giống hệt khi chạy một luồng.
    let mut prop_rels: Vec<(Vec<ElementIndex>, Vec<u32>)> = Vec::new();
    for &(start, end) in &by_props {
        let Ok(rel) = decoder.decode_at(start, end) else { continue };
        let targets: Vec<ElementIndex> = refs(&rel, 4).into_iter().filter_map(|id| model.by_express_id(id)).collect();
        if !targets.is_empty() {
            prop_rels.push((targets, refs(&rel, 5)));
        }
    }
    let mut type_rels: Vec<(TypeObject, Vec<u32>, Vec<u32>)> = Vec::new();
    for &(start, end) in &by_type {
        let Ok(rel) = decoder.decode_at(start, end) else { continue };
        let Some(type_id) = rel.get_ref(5) else { continue };
        let Ok(ty) = decoder.decode_by_id(type_id) else { continue };
        let type_object = TypeObject { express_id: type_id, ifc_type: ty.ifc_type.name().to_owned(), name: text(&ty, 2) };
        type_rels.push((type_object, refs(&ty, 5), refs(&rel, 4)));
    }
    let mut order: Vec<(u32, bool)> = Vec::new();
    let mut seen: rustc_hash::FxHashSet<(u32, bool)> = Default::default();
    let keys = prop_rels.iter().flat_map(|(_, ids)| ids.iter().map(|&id| (id, false)));
    for key in keys.chain(type_rels.iter().flat_map(|(_, ids, _)| ids.iter().map(|&id| (id, true)))) {
        if seen.insert(key) {
            order.push(key);
        }
    }
    let decoded = par_decode(content, &index, &order, |d, &(id, from_type)| decode_pset(d, id, from_type));
    let mut pset_memo: FxHashMap<(u32, bool), Option<u32>> = FxHashMap::default();
    for (key, pset) in order.into_iter().zip(decoded) {
        let idx = pset.map(|p| {
            model.property_sets.push(p);
            (model.property_sets.len() - 1) as u32
        });
        pset_memo.insert(key, idx);
    }
    for (targets, ids) in prop_rels {
        for id in ids {
            if let Some(p) = pset_memo[&(id, false)] {
                for &t in &targets {
                    model.elements[t as usize].property_sets.push(p);
                }
            }
        }
    }
    for (type_object, ids, targets) in type_rels {
        let type_psets: Vec<u32> = ids.iter().filter_map(|&id| pset_memo[&(id, true)]).collect();
        for id in targets {
            if let Some(t) = model.by_express_id(id) {
                let el = &mut model.elements[t as usize];
                el.type_object = Some(type_object.clone());
                el.property_sets.extend(type_psets.iter().copied());
            }
        }
    }

    // ---- 5. Vật liệu (IfcRelAssociatesMaterial) → nhóm thuộc tính "Material (IFC)" ----
    let mut material_memo: FxHashMap<u32, Option<u32>> = FxHashMap::default();
    for &(start, end) in &by_material {
        let Ok(rel) = decoder.decode_at(start, end) else { continue };
        let Some(mat_id) = rel.get_ref(5) else { continue };
        let pset = *material_memo.entry(mat_id).or_insert_with(|| {
            let mut info = MaterialInfo::default();
            collect_material(&mut decoder, mat_id, &mut info, 0);
            info.into_pset(mat_id).map(|p| {
                model.property_sets.push(p);
                (model.property_sets.len() - 1) as u32
            })
        });
        let Some(pset) = pset else { continue };
        for id in refs(&rel, 4) {
            if let Some(t) = model.by_express_id(id) {
                model.elements[t as usize].property_sets.push(pset);
            } else {
                // Vật liệu gán cho Type: áp cho mọi phần tử thuộc type đó.
                for el in model.elements.iter_mut().filter(|e| e.type_object.as_ref().is_some_and(|t| t.express_id == id)) {
                    if !el.property_sets.contains(&pset) {
                        el.property_sets.push(pset);
                    }
                }
            }
        }
    }

    // ---- 6. Profile theo hình học (Tekla, …: tên tiết diện nằm trong IfcProfileDef của
    // hình khối, không trong vật liệu) → thêm "Profile" vào nhóm "Material (IFC)". ----
    add_geometry_profiles(content, &index, &mut model);

    finish_tree(&mut model);
    Ok(ParsedModel { model, jobs, index })
}

fn decode_element(e: &DecodedEntity) -> Element {
    let ifc_type = e.ifc_type.name().to_owned();
    let upper = e.ifc_type.as_str();
    let is_spatial = upper == "IFCPROJECT" || is_representationless_spatial_container_by_name(upper) || matches!(
        upper,
        "IFCSITE" | "IFCBUILDING" | "IFCBUILDINGSTOREY" | "IFCSPACE" | "IFCFACILITY" | "IFCFACILITYPART"
            | "IFCBRIDGE" | "IFCROAD" | "IFCRAILWAY" | "IFCMARINEFACILITY" | "IFCSPATIALZONE"
    );
    Element {
        express_id: e.id,
        global_id: text(e, 0).unwrap_or_default(),
        name: text(e, 2),
        description: text(e, 3),
        object_type: text(e, 4),
        // Tag là thuộc tính thứ 8 của IfcElement; với lớp khác vị trí này là thứ khác.
        tag: if is_spatial { None } else { text(e, 7) },
        elevation: if upper == "IFCBUILDINGSTOREY" { real(e, 9) } else { None },
        ifc_type,
        parent: None,
        children: Vec::new(),
        storey: None,
        property_sets: Vec::new(),
        type_object: None,
        is_spatial,
        has_geometry: false,
    }
}

/// Áp `f` cho từng mục, mỗi luồng một bộ decode riêng (song song khi bật tính năng `parallel`,
/// tức bản desktop / server). Kết quả theo đúng thứ tự `items`.
#[cfg(feature = "parallel")]
fn par_decode<T: Sync, R: Send>(
    content: &[u8],
    index: &Arc<EntityIndex>,
    items: &[T],
    f: impl Fn(&mut EntityDecoder, &T) -> R + Sync + Send,
) -> Vec<R> {
    use rayon::prelude::*;
    items.par_iter().map_init(|| EntityDecoder::with_arc_index(content, index.clone()), |d, t| f(d, t)).collect()
}

#[cfg(not(feature = "parallel"))]
fn par_decode<T, R>(content: &[u8], index: &Arc<EntityIndex>, items: &[T], f: impl Fn(&mut EntityDecoder, &T) -> R) -> Vec<R> {
    let mut d = EntityDecoder::with_arc_index(content, index.clone());
    items.iter().map(|t| f(&mut d, t)).collect()
}

fn decode_pset(decoder: &mut EntityDecoder, id: u32, from_type: bool) -> Option<PropertySet> {
    let e = decoder.decode_by_id(id).ok()?;
    let name = text(&e, 2).unwrap_or_else(|| e.ifc_type.name().to_owned());
    let (kind, items) = match e.ifc_type.as_str() {
        "IFCPROPERTYSET" => (PropertySetKind::Properties, refs(&e, 4)),
        "IFCELEMENTQUANTITY" => (PropertySetKind::Quantities, refs(&e, 5)),
        _ => return None, // IfcDoorLiningProperties... chưa hỗ trợ ở MVP
    };
    let mut properties = Vec::with_capacity(items.len());
    for pid in items {
        decode_property(decoder, pid, "", &mut properties);
    }
    Some(PropertySet { express_id: id, name, kind, from_type, properties })
}

fn decode_property(decoder: &mut EntityDecoder, id: u32, prefix: &str, out: &mut Vec<Property>) {
    let Ok(p) = decoder.decode_by_id(id) else { return };
    let name = format!("{prefix}{}", text(&p, 0).unwrap_or_else(|| format!("#{id}")));
    let get = |i: usize| p.get(i).map(to_property_value).unwrap_or(PropertyValue::Null);
    let (value, unit) = match p.ifc_type.as_str() {
        "IFCPROPERTYSINGLEVALUE" | "IFCPROPERTYENUMERATEDVALUE" | "IFCPROPERTYLISTVALUE" => (get(2), None),
        "IFCPROPERTYBOUNDEDVALUE" => {
            (PropertyValue::Text(format!("{} … {}", get(3), get(2))), None)
        }
        "IFCCOMPLEXPROPERTY" => {
            for sub in refs(&p, 3) {
                decode_property(decoder, sub, &format!("{name}."), out);
            }
            return;
        }
        q @ ("IFCQUANTITYLENGTH" | "IFCQUANTITYAREA" | "IFCQUANTITYVOLUME" | "IFCQUANTITYCOUNT"
        | "IFCQUANTITYWEIGHT" | "IFCQUANTITYTIME" | "IFCQUANTITYNUMBER") => {
            let unit = match q {
                "IFCQUANTITYAREA" => Some("m²"),
                "IFCQUANTITYVOLUME" => Some("m³"),
                "IFCQUANTITYWEIGHT" => Some("kg"),
                "IFCQUANTITYTIME" => Some("s"),
                _ => None, // chiều dài theo đơn vị của file (thường là mm hoặc m)
            };
            (get(3), unit.map(str::to_owned))
        }
        _ => return,
    };
    out.push(Property { name, value, unit });
}

/// Gốc cây, gán tầng, sắp xếp con, thống kê loại.
fn finish_tree(model: &mut IfcModel) {
    let n = model.elements.len();

    // Sắp con: phần tử không gian trước (theo cao độ), rồi theo loại và tên.
    for i in 0..n {
        let mut children = std::mem::take(&mut model.elements[i].children);
        children.sort_by(|&a, &b| {
            let (ea, eb) = (&model.elements[a as usize], &model.elements[b as usize]);
            eb.is_spatial
                .cmp(&ea.is_spatial)
                .then(ea.elevation.unwrap_or(0.0).total_cmp(&eb.elevation.unwrap_or(0.0)))
                .then_with(|| ea.ifc_type.cmp(&eb.ifc_type))
                .then_with(|| ea.label().cmp(&eb.label()))
        });
        model.elements[i].children = children;
    }

    let mut roots: Vec<ElementIndex> = (0..n as u32).filter(|&i| model.elements[i as usize].parent.is_none()).collect();
    roots.sort_by_key(|&i| (model.elements[i as usize].ifc_type != "IfcProject", i));
    model.roots = roots.clone();

    // Gán tầng bằng DFS từ gốc, mang theo tầng hiện tại.
    let mut stack: Vec<(ElementIndex, Option<ElementIndex>)> = roots.into_iter().map(|r| (r, None)).collect();
    while let Some((i, storey)) = stack.pop() {
        let el = &mut model.elements[i as usize];
        let current = if el.ifc_type == "IfcBuildingStorey" { Some(i) } else { storey };
        el.storey = if el.ifc_type == "IfcBuildingStorey" { None } else { current };
        for &c in &el.children {
            stack.push((c, current));
        }
    }

    let mut storeys: Vec<ElementIndex> =
        (0..n as u32).filter(|&i| model.elements[i as usize].ifc_type == "IfcBuildingStorey").collect();
    storeys.sort_by(|&a, &b| {
        let (ea, eb) = (&model.elements[a as usize], &model.elements[b as usize]);
        ea.elevation.unwrap_or(0.0).total_cmp(&eb.elevation.unwrap_or(0.0))
    });
    model.storeys = storeys;

    let mut counts: FxHashMap<&str, u32> = FxHashMap::default();
    for e in model.elements.iter().filter(|e| e.has_geometry) {
        *counts.entry(e.ifc_type.as_str()).or_default() += 1;
    }
    let mut counts: Vec<(String, u32)> = counts.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
    counts.sort();
    model.type_counts = counts;
}

/// Đọc `FILE_SCHEMA(('IFC4'))` trong phần HEADER.
fn read_file_schema(content: &[u8]) -> Option<String> {
    let head = &content[..content.len().min(64 * 1024)];
    let pos = head.windows(11).position(|w| w.eq_ignore_ascii_case(b"FILE_SCHEMA"))?;
    let rest = &head[pos..];
    let q1 = rest.iter().position(|&b| b == b'\'')? + 1;
    let q2 = rest[q1..].iter().position(|&b| b == b'\'')? + q1;
    Some(String::from_utf8_lossy(&rest[q1..q2]).to_uppercase())
}


/// Tên vật liệu, profile, lớp… gom từ các kiểu gán vật liệu của IFC.
#[derive(Default)]
struct MaterialInfo {
    materials: Vec<String>,
    profiles: Vec<String>,
    set_name: Option<String>,
    layers: Vec<String>,
}

impl MaterialInfo {
    fn push(list: &mut Vec<String>, v: Option<String>) {
        if let Some(v) = v.filter(|v| !v.trim().is_empty()) {
            if !list.contains(&v) {
                list.push(v);
            }
        }
    }

    fn into_pset(self, id: u32) -> Option<PropertySet> {
        let mut properties = Vec::new();
        let mut add = |name: &str, v: String| properties.push(Property { name: name.into(), value: PropertyValue::Text(v), unit: None });
        if !self.materials.is_empty() {
            add("Vật liệu", self.materials.join(", "));
        }
        if !self.profiles.is_empty() {
            add("Profile", self.profiles.join(", "));
        }
        if let Some(n) = self.set_name {
            add("Bộ vật liệu", n);
        }
        if !self.layers.is_empty() {
            add("Các lớp", self.layers.join(" | "));
        }
        (!properties.is_empty()).then(|| PropertySet {
            express_id: id,
            name: MATERIAL_PSET.into(),
            kind: PropertySetKind::Properties,
            from_type: false,
            properties,
        })
    }
}

/// Đọc đệ quy các kiểu vật liệu: IfcMaterial, …LayerSet(Usage), …ProfileSet(Usage),
/// …ConstituentSet, IfcMaterialList.
fn collect_material(decoder: &mut EntityDecoder, id: u32, info: &mut MaterialInfo, depth: u32) {
    if depth > 6 {
        return;
    }
    let Ok(e) = decoder.decode_by_id(id) else { return };
    match e.ifc_type.as_str() {
        "IFCMATERIAL" => MaterialInfo::push(&mut info.materials, text(&e, 0)),
        "IFCMATERIALLIST" => {
            for m in refs(&e, 0) {
                collect_material(decoder, m, info, depth + 1);
            }
        }
        "IFCMATERIALLAYERSETUSAGE" | "IFCMATERIALPROFILESETUSAGE" | "IFCMATERIALPROFILESETUSAGETAPERING" => {
            if let Some(set) = e.get_ref(0) {
                collect_material(decoder, set, info, depth + 1);
            }
        }
        "IFCMATERIALLAYERSET" => {
            if info.set_name.is_none() {
                info.set_name = text(&e, 1);
            }
            for layer in refs(&e, 0) {
                collect_material(decoder, layer, info, depth + 1);
            }
        }
        "IFCMATERIALLAYER" | "IFCMATERIALLAYERWITHOFFSETS" => {
            let thickness = e.get(1).map(to_property_value);
            if let Some(m) = e.get_ref(0) {
                let before = info.materials.len();
                collect_material(decoder, m, info, depth + 1);
                let name = info.materials.get(before).cloned().or_else(|| text(&e, 3)).unwrap_or_else(|| "?".into());
                info.layers.push(match thickness {
                    Some(t) if t != PropertyValue::Null => format!("{name} ({t})"),
                    _ => name,
                });
            }
        }
        "IFCMATERIALPROFILESET" => {
            if info.set_name.is_none() {
                info.set_name = text(&e, 0);
            }
            for p in refs(&e, 2) {
                collect_material(decoder, p, info, depth + 1);
            }
        }
        "IFCMATERIALPROFILE" | "IFCMATERIALPROFILEWITHOFFSETS" => {
            if let Some(m) = e.get_ref(2) {
                collect_material(decoder, m, info, depth + 1);
            }
            if let Some(profile) = e.get_ref(3) {
                if let Ok(p) = decoder.decode_by_id(profile) {
                    MaterialInfo::push(&mut info.profiles, text(&p, 1));
                }
            }
            if info.profiles.is_empty() {
                MaterialInfo::push(&mut info.profiles, text(&e, 0));
            }
        }
        "IFCMATERIALCONSTITUENTSET" => {
            if info.set_name.is_none() {
                info.set_name = text(&e, 0);
            }
            for c in refs(&e, 2) {
                collect_material(decoder, c, info, depth + 1);
            }
        }
        "IFCMATERIALCONSTITUENT" => {
            if let Some(m) = e.get_ref(2) {
                collect_material(decoder, m, info, depth + 1);
            }
        }
        _ => {}
    }
}


/// Tên nhóm thuộc tính vật liệu do chương trình tạo.
pub const MATERIAL_PSET: &str = "Material (IFC)";

/// Với phần tử có hình mà nhóm "Material (IFC)" chưa có "Profile": lấy tên IfcProfileDef của
/// khối quét (IPE300, PL6*40, L50*5…). Nhóm vật liệu dùng chung giữa nhiều phần tử nên không
/// sửa tại chỗ: tạo bản sao có thêm Profile (mỗi cặp vật liệu + profile một bản).
fn add_geometry_profiles(content: &[u8], index: &Arc<EntityIndex>, model: &mut IfcModel) {
    // Phần tử cần tìm profile: (chỉ số, nhóm vật liệu, profile từ thuộc tính nếu có).
    let mut todo: Vec<(usize, Option<u32>, Option<String>)> = Vec::new();
    for i in 0..model.elements.len() {
        if !model.elements[i].has_geometry {
            continue;
        }
        let mat = model.elements[i].property_sets.iter().copied().find(|&p| model.property_sets[p as usize].name == MATERIAL_PSET);
        if mat.is_some_and(|p| model.property_sets[p as usize].properties.iter().any(|x| x.name == "Profile")) {
            continue;
        }
        // Thuộc tính "Profil" / "Profile" do phần mềm xuất (Tekla tiếng Pháp…), rồi đến hình học.
        let from_props = model.elements[i].property_sets.iter().find_map(|&p| {
            model.property_sets[p as usize].properties.iter().find_map(|x| {
                let n = x.name.to_lowercase();
                let named = matches!(n.as_str(), "profile" | "profil" | "profilé" | "profile name" | "profilename" | "section" | "nom du profil");
                let v = x.value.to_string();
                (named && !v.trim().is_empty() && v != "—").then_some(v)
            })
        });
        todo.push((i, mat, from_props));
    }
    // Đọc hình khối (phần tốn thời gian) song song cho phần tử chưa có profile từ thuộc tính.
    let from_geometry = par_decode(content, index, &todo, |d, (i, _, from_props)| {
        if from_props.is_some() {
            return None;
        }
        let e = d.decode_by_id(model.elements[*i].express_id).ok()?;
        representation_profile(d, e.get_ref(6)?)
    });
    let mut memo: FxHashMap<(Option<u32>, String), u32> = FxHashMap::default();
    for ((i, mat, from_props), geo) in todo.into_iter().zip(from_geometry) {
        let Some(profile) = from_props.or(geo) else { continue };
        let pset = *memo.entry((mat, profile.clone())).or_insert_with(|| {
            let mut ps = match mat {
                Some(p) => model.property_sets[p as usize].clone(),
                None => PropertySet { express_id: 0, name: MATERIAL_PSET.into(), kind: PropertySetKind::Properties, from_type: false, properties: Vec::new() },
            };
            ps.properties.push(Property { name: "Profile".into(), value: PropertyValue::Text(profile), unit: None });
            model.property_sets.push(ps);
            (model.property_sets.len() - 1) as u32
        });
        let el = &mut model.elements[i];
        match mat.and_then(|m| el.property_sets.iter().position(|&p| p == m)) {
            Some(k) => el.property_sets[k] = pset,
            None => el.property_sets.push(pset),
        }
    }
}

/// Tên profile của hình "Body" trong IfcProductDefinitionShape (nếu có).
fn representation_profile(decoder: &mut EntityDecoder, shape: u32) -> Option<String> {
    let s = decoder.decode_by_id(shape).ok()?;
    let reps = refs(&s, 2);
    // Ưu tiên hình "Body".
    let mut ordered = Vec::new();
    for r in reps {
        let Ok(rep) = decoder.decode_by_id(r) else { continue };
        let body = text(&rep, 1).is_some_and(|id| id.eq_ignore_ascii_case("Body"));
        let items = refs(&rep, 3);
        if body {
            ordered.insert(0, items);
        } else {
            ordered.push(items);
        }
    }
    ordered.into_iter().flatten().find_map(|item| item_profile(decoder, item, 0))
}

fn item_profile(decoder: &mut EntityDecoder, id: u32, depth: u32) -> Option<String> {
    if depth > 8 {
        return None;
    }
    let e = decoder.decode_by_id(id).ok()?;
    match e.ifc_type.as_str() {
        "IFCEXTRUDEDAREASOLID" | "IFCEXTRUDEDAREASOLIDTAPERED" | "IFCREVOLVEDAREASOLID" | "IFCREVOLVEDAREASOLIDTAPERED"
        | "IFCSURFACECURVESWEPTAREASOLID" | "IFCFIXEDREFERENCESWEPTAREASOLID" | "IFCDIRECTRIXCURVESWEPTAREASOLID" => {
            let p = decoder.decode_by_id(e.get_ref(0)?).ok()?;
            text(&p, 1).filter(|n| !n.trim().is_empty())
        }
        "IFCBOOLEANCLIPPINGRESULT" | "IFCBOOLEANRESULT" => item_profile(decoder, e.get_ref(1)?, depth + 1),
        "IFCMAPPEDITEM" => {
            let map = decoder.decode_by_id(e.get_ref(0)?).ok()?;
            let rep = decoder.decode_by_id(map.get_ref(1)?).ok()?;
            refs(&rep, 3).into_iter().find_map(|i| item_profile(decoder, i, depth + 1))
        }
        _ => None,
    }
}
