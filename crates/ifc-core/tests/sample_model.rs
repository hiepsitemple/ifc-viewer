//! Test trên file mẫu `tests/fixtures/nha-mau-2-tang.ifc` (sinh bởi `gen_sample_ifc.py`).

use ifc_core::{load, IfcModel, ModelGeometry, PropertyValue};

fn sample() -> (IfcModel, ModelGeometry) {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/nha-mau-2-tang.ifc");
    let bytes = std::fs::read(path).expect("thiếu file mẫu, chạy tests/fixtures/gen_sample_ifc.py");
    let l = load(&bytes, &|_| {}).expect("load");
    (l.model, l.geometry)
}

fn find<'a>(m: &'a IfcModel, name: &str) -> u32 {
    (0..m.elements.len() as u32)
        .find(|&i| m.element(i).name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("không thấy {name}"))
}

/// Số tam giác của một phần tử.
fn triangles(g: &ModelGeometry, element: u32) -> usize {
    g.opaque_indices
        .chunks(3)
        .chain(g.transparent_indices.chunks(3))
        .filter(|t| g.vertices[t[0] as usize].element == element)
        .count()
}

#[test]
fn spatial_tree_and_vietnamese_names() {
    let (m, _) = sample();
    assert_eq!(m.schema, "IFC4");
    assert_eq!(m.project_name(), Some("Dự án mẫu"));
    assert_eq!(m.storeys.len(), 2);
    assert_eq!(m.element(m.storeys[0]).name.as_deref(), Some("Tầng 1"));
    assert_eq!(m.element(m.storeys[1]).elevation, Some(3.0));

    // Project → Site → Building → 2 Storey.
    let project = m.roots[0];
    assert_eq!(m.element(project).ifc_type, "IfcProject");
    let site = m.element(project).children[0];
    let building = m.element(site).children[0];
    assert_eq!(m.element(building).children.len(), 2);

    let door = find(&m, "Cửa đi chính");
    assert_eq!(m.element(door).storey, Some(m.storeys[0]));
    let window = find(&m, "Cửa sổ phòng ngủ");
    assert_eq!(m.element(window).storey, Some(m.storeys[1]));
    // Lỗ mở không phải phần tử hiển thị.
    assert!(m.elements.iter().all(|e| e.ifc_type != "IfcOpeningElement"));
}

#[test]
fn property_sets_and_types() {
    let (m, _) = sample();
    let door = find(&m, "Cửa đi chính");
    let pset = m.property_sets_of(door).find(|p| p.name == "Pset_DoorCommon").expect("Pset_DoorCommon");
    let fire = pset.properties.iter().find(|p| p.name == "FireRating").unwrap();
    assert_eq!(fire.value, PropertyValue::Text("EI30".into()));
    let ext = pset.properties.iter().find(|p| p.name == "IsExternal").unwrap();
    assert_eq!(ext.value, PropertyValue::Bool(true));

    let wall = find(&m, "Tường trục A");
    assert_eq!(m.element(wall).type_object.as_ref().and_then(|t| t.name.as_deref()), Some("Tường gạch 200"));
    let names: Vec<&str> = m.property_sets_of(wall).map(|p| p.name.as_str()).collect();
    assert!(names.contains(&"Pset_WallCommon"), "{names:?}");
    assert!(names.contains(&"Qto_WallBaseQuantities"), "{names:?}");

    let window = find(&m, "Cửa sổ phòng ngủ");
    let glazing = m
        .property_sets_of(window)
        .flat_map(|p| &p.properties)
        .find(|p| p.name == "Glazing")
        .unwrap();
    assert_eq!(glazing.value.to_string(), "Kính hộp");
}

#[test]
fn geometry_openings_colors_and_bounds() {
    let (m, g) = sample();
    assert!(g.failures.is_empty(), "{:?}", g.failures);

    // Tường có cửa đi bị khoét → nhiều hơn 12 tam giác của một hộp.
    let wall_a1 = find(&m, "Tường trục A");
    assert!(triangles(&g, wall_a1) > 12, "tường A chưa bị khoét lỗ: {}", triangles(&g, wall_a1));
    // Tường không có lỗ: đúng một hộp.
    let wall_1 = find(&m, "Tường trục 1");
    assert_eq!(triangles(&g, wall_1), 12);

    // Kính trong suốt → nằm trong danh sách trong suốt.
    let window = find(&m, "Cửa sổ phòng ngủ");
    assert!(g.transparent_indices.chunks(3).any(|t| g.vertices[t[0] as usize].element == window));

    // Màu từ IfcStyledItem (tường gạch ~ (0.93, 0.90, 0.84)).
    let v = g.vertices.iter().find(|v| v.element == wall_1).unwrap();
    assert_eq!(v.color, [237, 230, 214, 255]);

    // Kích thước nhà 8.6 x 6.6 (gồm mái đua), cao 6.25.
    let s = g.bounds.size();
    assert!((s[0] - 8.6).abs() < 1e-3 && (s[1] - 6.6).abs() < 1e-3 && (s[2] - 6.25).abs() < 1e-3, "{s:?}");
    assert!(g.element_bounds[wall_1 as usize].is_valid());
}

#[test]
fn json_export() {
    let (m, _) = sample();
    let json = ifc_core::export::to_json(&m, None, false).unwrap();
    assert!(json.contains("\"Cửa đi chính\""));
    assert!(json.contains("Pset_DoorCommon"));
}

#[test]
fn table_and_xlsx_export() {
    use ifc_core::table::{build_rows, property_catalog, to_xlsx, Attribute, Cell, Column};
    let (m, _) = sample();
    let door = find(&m, "Cửa đi chính");
    let walls: Vec<u32> = (0..m.elements.len() as u32).filter(|&i| m.element(i).ifc_type == "IfcWall").collect();

    // Danh mục có Pset của tường, kể cả Pset kế thừa từ Type.
    let cat = property_catalog(&m, &walls);
    assert!(cat.keys().any(|k| k.starts_with("Pset_WallCommon")), "{:?}", cat.keys().collect::<Vec<_>>());

    let cols = vec![
        Column::Attr(Attribute::Name),
        Column::Attr(Attribute::Storey),
        Column::Prop { pset: "Pset_DoorCommon".into(), name: "FireRating".into() },
        Column::Prop { pset: "Pset_DoorCommon".into(), name: "IsExternal".into() },
    ];
    let rows = build_rows(&m, &[door], &cols);
    assert_eq!(rows[0][0], Cell::Text("Cửa đi chính".into()));
    assert_eq!(rows[0][1], Cell::Text("Tầng 1".into()));
    assert_eq!(rows[0][2], Cell::Text("EI30".into()));
    assert_eq!(rows[0][3], Cell::Bool(true));

    let bytes = to_xlsx(&m, &walls, &cols, "Tường").unwrap();
    assert!(bytes.starts_with(b"PK"), "xlsx là file zip");
    assert!(bytes.len() > 1000);
}

#[test]
fn merge_three_then_remove_middle() {
    use ifc_core::merge;
    let (m1, g1) = sample();
    let (ne, nv, no, nt, nr) =
        (m1.elements.len(), g1.vertices.len(), g1.opaque_indices.len(), g1.transparent_indices.len(), g1.ranges.len());
    let door = find(&m1, "Cửa đi chính");

    let (mut m, mut g) = (IfcModel::default(), ModelGeometry::default());
    let mut parts = Vec::new();
    for _ in 0..3 {
        let (mi, mut gi) = sample();
        // File thứ hai/ba đặt gốc toạ độ lệch 10 m theo X: đỉnh phải được dời đúng 10 m.
        if !parts.is_empty() {
            gi.origin[0] += 10.0 * parts.len() as f64;
        }
        parts.push(merge::append(&mut m, &mut g, mi, gi));
    }
    assert_eq!(m.elements.len(), ne * 3);
    assert_eq!(g.vertices.len(), nv * 3);
    assert_eq!(m.roots.len(), 3);
    assert_eq!(m.storeys.len(), 6);
    let door3 = door + parts[2].elements.start;
    assert_eq!(m.element(door3).name.as_deref(), Some("Cửa đi chính"));
    assert_eq!(triangles(&g, door3), triangles(&g1, door));
    let dx = g.element_bounds[door3 as usize].min[0] - g1.element_bounds[door as usize].min[0];
    assert!((dx - 20.0).abs() < 1e-3, "lệch {dx}");
    // Mỗi đoạn tam giác trỏ đúng phần tử của nó.
    for r in &g.ranges {
        let idx = if r.transparent { &g.transparent_indices } else { &g.opaque_indices };
        assert_eq!(g.vertices[idx[r.start as usize] as usize].element, r.element);
    }

    // Gỡ file giữa: còn lại như hai file.
    merge::remove(&mut m, &mut g, &parts[1]);
    let last = parts[2].after_removal(&parts[1]);
    assert_eq!(last.elements.start as usize, ne);
    assert_eq!((m.elements.len(), g.vertices.len()), (ne * 2, nv * 2));
    assert_eq!((g.opaque_indices.len(), g.transparent_indices.len(), g.ranges.len()), (no * 2, nt * 2, nr * 2));
    let door3 = door + last.elements.start;
    assert_eq!(m.element(door3).name.as_deref(), Some("Cửa đi chính"));
    assert_eq!(triangles(&g, door3), triangles(&g1, door));
    let parent = m.element(door3).parent.unwrap();
    assert!(last.contains(parent) && m.element(parent).children.contains(&door3));
    for r in &g.ranges {
        let idx = if r.transparent { &g.transparent_indices } else { &g.opaque_indices };
        assert_eq!(g.vertices[idx[r.start as usize] as usize].element, r.element);
    }
    assert!(g.opaque_indices.iter().all(|&i| (i as usize) < g.vertices.len()));
}

#[test]
fn materials_become_property_set() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/nha-mau-2-tang.ifc");
    let text = std::fs::read_to_string(path).unwrap();
    // Thêm vật liệu cho tường #82 (IfcMaterial) và #100 (bộ profile có tên profile).
    let extra = "#99001=IFCMATERIAL('Beton C30/37',$,$);\n\
#99002=IFCRELASSOCIATESMATERIAL('0aaaaaaaaaaaaaaaaaaaaa',$,$,$,(#82),#99001);\n\
#99003=IFCMATERIAL('S355',$,$);\n\
#99004=IFCISHAPEPROFILEDEF(.AREA.,'HEA200',$,0.2,0.19,0.0065,0.01,$,$,$);\n\
#99005=IFCMATERIALPROFILE($,$,#99003,#99004,$,$);\n\
#99006=IFCMATERIALPROFILESET('Thep hinh',$,(#99005),$);\n\
#99007=IFCRELASSOCIATESMATERIAL('0bbbbbbbbbbbbbbbbbbbbb',$,$,$,(#100),#99006);\n";
    let at = text.rfind("ENDSEC;").unwrap();
    let patched = format!("{}{}{}", &text[..at], extra, &text[at..]);
    let l = load(patched.as_bytes(), &|_| {}).expect("load");
    let m = l.model;
    let value = |e: u32, name: &str| {
        m.element(e)
            .property_sets
            .iter()
            .map(|&p| &m.property_sets[p as usize])
            .filter(|p| p.name == "Material (IFC)")
            .flat_map(|p| p.properties.iter())
            .find(|p| p.name == name)
            .map(|p| p.value.to_string())
    };
    let a = m.by_express_id(82).unwrap();
    let b = m.by_express_id(100).unwrap();
    assert_eq!(value(a, "Vật liệu").as_deref(), Some("Beton C30/37"));
    assert_eq!(value(b, "Vật liệu").as_deref(), Some("S355"));
    assert_eq!(value(b, "Profile").as_deref(), Some("HEA200"));
    assert_eq!(value(b, "Bộ vật liệu").as_deref(), Some("Thep hinh"));
}

/// Tekla không ghi profile vào vật liệu: tên tiết diện lấy từ IfcProfileDef của khối quét,
/// gộp vào nhóm "Material (IFC)" đã có (vật liệu vẫn giữ nguyên).
#[test]
fn profile_name_comes_from_the_swept_solid() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/nha-mau-2-tang.ifc");
    let text = std::fs::read_to_string(path).unwrap();
    let text = text.replace("#75=IFCRECTANGLEPROFILEDEF(.AREA.,$,#74,8.0,0.2);", "#75=IFCRECTANGLEPROFILEDEF(.AREA.,'PL200*8000',#74,8.0,0.2);");
    let extra = "#99001=IFCMATERIAL('S355',$,$);\n#99002=IFCRELASSOCIATESMATERIAL('0aaaaaaaaaaaaaaaaaaaaa',$,$,$,(#82),#99001);\n";
    let at = text.rfind("ENDSEC;").unwrap();
    let patched = format!("{}{}{}", &text[..at], extra, &text[at..]);
    let m = load(patched.as_bytes(), &|_| {}).expect("load").model;
    let wall = m.by_express_id(82).unwrap();
    let mats: Vec<_> = m.element(wall).property_sets.iter().map(|&p| &m.property_sets[p as usize]).filter(|p| p.name == "Material (IFC)").collect();
    assert_eq!(mats.len(), 1, "chỉ một nhóm Material (IFC)");
    let get = |n: &str| mats[0].properties.iter().find(|p| p.name == n).map(|p| p.value.to_string());
    assert_eq!(get("Vật liệu").as_deref(), Some("S355"));
    assert_eq!(get("Profile").as_deref(), Some("PL200*8000"));
}

/// Tekla: dầm/cột cắt vát là `IfcBooleanClippingResult`, style gắn vào khối gốc bên trong.
/// Màu phải lấy từ khối gốc, không rơi về màu mặc định theo loại.
#[test]
fn clipped_solid_keeps_inner_style_color() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/nha-mau-2-tang.ifc");
    let text = std::fs::read_to_string(path).unwrap();
    // Tường trục 1: thay khối #114 (có style) bằng phép cắt lồng hai lần quanh nó; mặt cắt nằm xa, không cắt gì.
    let text = text.replace(
        "#116=IFCSHAPEREPRESENTATION(#6,'Body','SweptSolid',(#114));",
        "#99101=IFCCARTESIANPOINT((0.,0.,50.));\n\
#99102=IFCAXIS2PLACEMENT3D(#99101,#1,#2);\n\
#99103=IFCPLANE(#99102);\n\
#99104=IFCHALFSPACESOLID(#99103,.F.);\n\
#99105=IFCBOOLEANCLIPPINGRESULT(.DIFFERENCE.,#114,#99104);\n\
#99106=IFCBOOLEANCLIPPINGRESULT(.DIFFERENCE.,#99105,#99104);\n\
#116=IFCSHAPEREPRESENTATION(#6,'Body','Clipping',(#99106));",
    );
    assert!(text.contains("#99106"));
    let l = load(text.as_bytes(), &|_| {}).expect("load");
    let wall_1 = find(&l.model, "Tường trục 1");
    let v = l.geometry.vertices.iter().find(|v| v.element == wall_1).expect("tường có hình");
    assert_eq!(v.color, [237, 230, 214, 255]);
}

/// Lưới trục: `IfcGrid` đặt lệch (2, 3, 0) m, hai trục từ `IfcPolyline` 2D và một trục `IfcTrimmedCurve`.
#[test]
fn grid_axes_in_model_coordinates() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/nha-mau-2-tang.ifc");
    let text = std::fs::read_to_string(path).unwrap();
    let extra = "#99201=IFCCARTESIANPOINT((2.,3.,0.));\n\
#99202=IFCAXIS2PLACEMENT3D(#99201,$,$);\n\
#99203=IFCLOCALPLACEMENT(#40,#99202);\n\
#99211=IFCCARTESIANPOINT((0.,-1.));\n\
#99212=IFCCARTESIANPOINT((0.,10.));\n\
#99213=IFCPOLYLINE((#99211,#99212));\n\
#99214=IFCGRIDAXIS('A',#99213,.T.);\n\
#99221=IFCCARTESIANPOINT((-1.,0.));\n\
#99222=IFCCARTESIANPOINT((8.,0.));\n\
#99223=IFCPOLYLINE((#99221,#99222));\n\
#99224=IFCGRIDAXIS('1',#99223,.T.);\n\
#99231=IFCCARTESIANPOINT((-1.,5.));\n\
#99232=IFCDIRECTION((1.,0.));\n\
#99233=IFCVECTOR(#99232,1.);\n\
#99234=IFCLINE(#99231,#99233);\n\
#99235=IFCTRIMMEDCURVE(#99234,(IFCPARAMETERVALUE(0.)),(IFCPARAMETERVALUE(9.)),.T.,.PARAMETER.);\n\
#99236=IFCGRIDAXIS('2',#99235,.T.);\n\
#99240=IFCGRID('0ggggggggggggggggggggg',$,'Grid',$,$,#99203,$,(#99214),(#99224,#99236),$);\n\
#99241=IFCRELCONTAINEDINSPATIALSTRUCTURE('0hhhhhhhhhhhhhhhhhhhhh',$,$,$,(#99240),#41);\n";
    let text = text.replacen("ENDSEC;\nEND-ISO", &format!("{extra}ENDSEC;\nEND-ISO"), 1);
    assert!(text.contains("#99240"));
    let l = load(text.as_bytes(), &|_| {}).expect("load");
    let lines = &l.geometry.grid_lines;
    assert_eq!(lines.len(), 3, "{lines:?}");
    let o = l.geometry.origin;
    let at = |tag: &str| lines.iter().find(|x| x.tag == tag).unwrap();
    let w = |p: [f32; 3]| [p[0] as f64 + o[0], p[1] as f64 + o[1], p[2] as f64 + o[2]];
    let close = |a: [f64; 3], b: [f64; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-3);
    // Tầng 1 đặt tại cao độ của #40.
    let z = w(at("A").start)[2];
    assert!(close(w(at("A").start), [2.0, 2.0, z]) && close(w(at("A").end), [2.0, 13.0, z]), "{:?}", at("A"));
    assert!(close(w(at("1").start), [1.0, 3.0, z]) && close(w(at("1").end), [10.0, 3.0, z]));
    assert!(close(w(at("2").start), [1.0, 8.0, z]) && close(w(at("2").end), [10.0, 8.0, z]), "{:?}", at("2"));
    assert_eq!(l.model.element(at("A").element).ifc_type, "IfcGrid");
}
