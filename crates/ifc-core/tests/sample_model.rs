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
