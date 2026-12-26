//! Thống kê khối lượng: chiều dài, thể tích, khối lượng (kg) theo vật liệu và nhóm tuỳ chọn.
//!
//! Nguồn số liệu, theo thứ tự ưu tiên:
//! - Quantity trong file (Qto_*, BaseQuantities, Tekla Quantity…): NetVolume / Volume, NetWeight / Weight, Length.
//!   Đơn vị được đối chiếu với hình học để tự nhận ra file ghi mm / mm³.
//! - Không có thì tính từ hình học: thể tích khối kín (mesh), chiều dài = cạnh dài nhất của hộp bao
//!   (chỉ với cấu kiện dạng thanh).
//! - Khối lượng còn thiếu = thể tích × tỷ trọng theo vật liệu (thép 7850, bê tông 2500, gỗ 500 kg/m³).

use crate::i18n::tr;
use std::collections::BTreeMap;

use egui::RichText;
use ifc_core::table::{Cell, Sheet};
use ifc_core::{Aabb, ElementIndex, IfcModel, ModelGeometry, PropertyValue};
use rustc_hash::FxHashMap;

use crate::app::ViewerApp;
use crate::export::Scope;
use crate::filter::{value_of, Key};
use crate::scene::Scene;

pub const MATERIAL_PSET: &str = "Material (IFC)";

/// Nhóm vật liệu.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum MatClass {
    Steel,
    Concrete,
    Timber,
    Other,
}

impl MatClass {
    pub fn label(self) -> &'static str {
        match self {
            MatClass::Steel => tr("Thép"),
            MatClass::Concrete => tr("Bê tông"),
            MatClass::Timber => tr("Gỗ"),
            MatClass::Other => tr("Khác"),
        }
    }

    /// Tỷ trọng (kg/m³) dùng khi file không ghi khối lượng.
    pub fn density(self) -> Option<f64> {
        match self {
            MatClass::Steel => Some(7850.0),
            MatClass::Concrete => Some(2500.0),
            MatClass::Timber => Some(500.0),
            MatClass::Other => None,
        }
    }
}

const STEEL: &[&str] = &[
    "steel", "acier", "thép", "thep", "stahl", "s235", "s275", "s355", "s420", "s460", "q235", "q345", "q355", "ss400", "a36", "a572",
    "a992", "fe360", "fe430", "fe510", "galva", "inox", "stainless", "rebar", "b500", "hpa", "hea", "heb", "ipe", "upn", "chs", "rhs", "shs",
];
const CONCRETE: &[&str] = &["concrete", "béton", "beton", "bê tông", "be tong", "c12/", "c16/", "c20/", "c25/", "c30/", "c35/", "c40/", "c45/", "c50/", "grout", "mortar", "mortier"];
const TIMBER: &[&str] = &["timber", "wood", "bois", "gỗ", "gl24", "gl28", "gl32", "kvh", "lvl", "clt"];

/// Nhận nhóm vật liệu từ chữ (tên vật liệu, profile, tên cấu kiện…).
pub fn classify_text(text: &str) -> Option<MatClass> {
    let t = text.to_lowercase();
    if CONCRETE.iter().any(|k| t.contains(k)) {
        Some(MatClass::Concrete)
    } else if TIMBER.iter().any(|k| t.contains(k)) {
        Some(MatClass::Timber)
    } else if STEEL.iter().any(|k| t.contains(k)) {
        Some(MatClass::Steel)
    } else {
        None
    }
}

fn classify(m: &IfcModel, e: ElementIndex) -> MatClass {
    let mat = value_of(m, e, &Key::Prop(MATERIAL_PSET.into(), "Vật liệu".into())).unwrap_or_default();
    if let Some(c) = classify_text(&mat) {
        return c;
    }
    let el = m.element(e);
    if el.ifc_type.eq_ignore_ascii_case("IfcReinforcingBar") || el.ifc_type.eq_ignore_ascii_case("IfcReinforcingMesh") {
        return MatClass::Steel;
    }
    let others = [
        value_of(m, e, &Key::Prop(MATERIAL_PSET.into(), "Profile".into())),
        value_of(m, e, &Key::TypeName),
        value_of(m, e, &Key::Name),
        value_of(m, e, &Key::ObjectType),
    ];
    others.iter().flatten().find_map(|t| classify_text(t)).unwrap_or(MatClass::Other)
}

fn number(v: &PropertyValue) -> Option<f64> {
    match v {
        PropertyValue::Real(x) => Some(*x),
        PropertyValue::Integer(i) => Some(*i as f64),
        PropertyValue::Text(s) => s.trim().replace(',', ".").parse().ok(),
        _ => None,
    }
    .filter(|x: &f64| x.is_finite() && *x > 0.0)
}

/// Giá trị số đầu tiên tìm được theo thứ tự tên ưu tiên (không phân biệt hoa thường).
fn quantity(m: &IfcModel, e: ElementIndex, names: &[&str]) -> Option<f64> {
    let el = m.element(e);
    for want in names {
        for &p in &el.property_sets {
            for prop in &m.property_sets[p as usize].properties {
                let n = prop.name.rsplit('.').next().unwrap_or(&prop.name);
                if n.eq_ignore_ascii_case(want) {
                    if let Some(x) = number(&prop.value) {
                        return Some(x);
                    }
                }
            }
        }
    }
    None
}

/// Chọn hệ số đơn vị làm `value * f` gần `reference` nhất.
fn best_factor(value: f64, reference: f64, factors: &[f64]) -> f64 {
    factors
        .iter()
        .copied()
        .min_by(|a, b| {
            let da = ((value * a) / reference).ln().abs();
            let db = ((value * b) / reference).ln().abs();
            da.total_cmp(&db)
        })
        .unwrap_or(1.0)
}

/// Thể tích các khối tam giác của từng phần tử (m³). Chỉ đúng với khối kín.
pub fn mesh_volumes(geo: &ModelGeometry, wanted: &[ElementIndex]) -> FxHashMap<ElementIndex, f64> {
    let want: rustc_hash::FxHashSet<ElementIndex> = wanted.iter().copied().collect();
    let mut out: FxHashMap<ElementIndex, f64> = FxHashMap::default();
    for r in geo.ranges.iter().filter(|r| want.contains(&r.element)) {
        let idx = if r.transparent { &geo.transparent_indices } else { &geo.opaque_indices };
        let b = geo.element_bounds[r.element as usize];
        // Lấy tâm hộp bao làm gốc: giảm sai số f32 và sai lệch khi khối hở.
        let c = [(b.min[0] + b.max[0]) as f64 / 2.0, (b.min[1] + b.max[1]) as f64 / 2.0, (b.min[2] + b.max[2]) as f64 / 2.0];
        let p = |i: u32| {
            let v = geo.vertices[i as usize].position;
            [v[0] as f64 - c[0], v[1] as f64 - c[1], v[2] as f64 - c[2]]
        };
        let mut sum = 0.0;
        let end = (r.start + r.count) as usize;
        for t in idx[r.start as usize..end.min(idx.len())].chunks_exact(3) {
            let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
            sum += a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0]);
        }
        *out.entry(r.element).or_default() += sum / 6.0;
    }
    out.values_mut().for_each(|v| *v = v.abs());
    out
}

/// Nguồn của một số liệu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    /// Ghi trong file IFC.
    File,
    /// Tính từ hình học hoặc tỷ trọng.
    Estimated,
}

#[derive(Clone, Debug)]
pub struct ElemQty {
    pub element: ElementIndex,
    pub class: MatClass,
    pub length: Option<(f64, Source)>,
    pub volume: Option<(f64, Source)>,
    pub weight: Option<(f64, Source)>,
}

/// Loại cấu kiện dạng thanh: chiều dài lấy theo hộp bao khi file không ghi.
fn is_linear(ifc_type: &str) -> bool {
    const T: &[&str] = &["ifcbeam", "ifccolumn", "ifcmember", "ifcpile", "ifcreinforcingbar", "ifcpipesegment", "ifcductsegment", "ifccablecarriersegment", "ifcrailing"];
    T.contains(&ifc_type.to_ascii_lowercase().as_str())
}

fn longest(b: &Aabb) -> f64 {
    (0..3).map(|k| (b.max[k] - b.min[k]) as f64).fold(0.0, f64::max)
}

pub fn element_quantity(m: &IfcModel, bounds: &[Aabb], mesh_vol: Option<f64>, e: ElementIndex) -> ElemQty {
    let class = classify(m, e);
    let b = bounds.get(e as usize).copied().filter(|b| b.is_valid());
    let mesh_vol = mesh_vol.filter(|v| *v > 1e-9);

    let volume = match (quantity(m, e, &["NetVolume", "Volume", "GrossVolume"]), mesh_vol) {
        (Some(q), Some(mv)) => Some((q * best_factor(q, mv, &[1.0, 1e-9, 1e-6, 1e-3]), Source::File)),
        (Some(q), None) => Some((if q > 1000.0 { q * 1e-9 } else { q }, Source::File)),
        (None, Some(mv)) => Some((mv, Source::Estimated)),
        (None, None) => None,
    };
    let length = match (quantity(m, e, &["Length", "NetLength"]), b) {
        (Some(q), Some(b)) => Some((q * best_factor(q, longest(&b).max(1e-6), &[1.0, 1e-3, 1e-2]), Source::File)),
        (Some(q), None) => Some((if q > 100.0 { q * 1e-3 } else { q }, Source::File)),
        (None, Some(b)) if is_linear(&m.element(e).ifc_type) => Some((longest(&b), Source::Estimated)),
        _ => None,
    };
    let weight = match quantity(m, e, &["NetWeight", "Weight", "GrossWeight", "NetMass", "Mass"]) {
        Some(w) => Some((w, Source::File)),
        None => match (volume, class.density()) {
            (Some((v, _)), Some(d)) => Some((v * d, Source::Estimated)),
            _ => None,
        },
    };
    ElemQty { element: e, class, length, volume, weight }
}

/// Cách nhóm dòng trong bảng.
#[derive(Clone, PartialEq, Debug)]
pub enum GroupBy {
    Profile,
    Material,
    IfcType,
    Storey,
    TypeName,
    Name,
    Tag,
}

impl GroupBy {
    pub const ALL: [GroupBy; 7] = [GroupBy::Profile, GroupBy::Material, GroupBy::IfcType, GroupBy::Storey, GroupBy::TypeName, GroupBy::Name, GroupBy::Tag];

    pub fn label(&self) -> &'static str {
        match self {
            GroupBy::Profile => "Profile",
            GroupBy::Material => tr("Vật liệu"),
            GroupBy::IfcType => tr("Loại IFC"),
            GroupBy::Storey => tr("Tầng"),
            GroupBy::TypeName => "Type",
            GroupBy::Name => tr("Tên"),
            GroupBy::Tag => "Tag",
        }
    }

    fn key(&self) -> Key {
        match self {
            GroupBy::Profile => Key::Prop(MATERIAL_PSET.into(), "Profile".into()),
            GroupBy::Material => Key::Prop(MATERIAL_PSET.into(), "Vật liệu".into()),
            GroupBy::IfcType => Key::IfcType,
            GroupBy::Storey => Key::Storey,
            GroupBy::TypeName => Key::TypeName,
            GroupBy::Name => Key::Name,
            GroupBy::Tag => Key::Tag,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Sum {
    pub count: usize,
    pub length: f64,
    pub volume: f64,
    pub weight: f64,
    /// Thể tích / khối lượng có phần ước tính (không ghi trong file).
    pub est_volume: bool,
    pub estimated: bool,
}

impl Sum {
    fn add(&mut self, q: &ElemQty) {
        self.count += 1;
        if let Some((x, _)) = q.length {
            self.length += x;
        }
        if let Some((x, src)) = q.volume {
            self.volume += x;
            self.est_volume |= src == Source::Estimated;
        }
        if let Some((x, src)) = q.weight {
            self.weight += x;
            self.estimated |= src == Source::Estimated;
        }
    }
}

pub struct Row {
    pub class: MatClass,
    /// Mác vật liệu ghi trong file (S235JR, C25/30…); trống thì hiện tên nhóm vật liệu.
    pub material: String,
    pub group: String,
    pub sum: Sum,
    pub elements: Vec<ElementIndex>,
}

pub struct Report {
    pub items: Vec<ElemQty>,
    pub rows: Vec<Row>,
    pub by_class: BTreeMap<MatClass, Sum>,
    pub total: Sum,
}

pub fn compute(scene: &Scene, elements: &[ElementIndex], group: &GroupBy) -> Report {
    let m = &scene.model;
    let geo = &scene.geometry;
    let elements: Vec<ElementIndex> = elements.iter().copied().filter(|&e| !m.element(e).is_spatial && m.element(e).has_geometry).collect();
    let vols = mesh_volumes(geo, &elements);
    let items: Vec<ElemQty> = elements.iter().map(|&e| element_quantity(m, &geo.element_bounds, vols.get(&e).copied(), e)).collect();
    let key = group.key();
    let mut groups: BTreeMap<(MatClass, String, String), (Sum, Vec<ElementIndex>)> = BTreeMap::new();
    let mut by_class: BTreeMap<MatClass, Sum> = BTreeMap::new();
    let mut total = Sum::default();
    for q in &items {
        let g = value_of(m, q.element, &key).unwrap_or_else(|| tr("(không có)").into());
        let entry = groups.entry((q.class, material_grade(m, q.element), g)).or_default();
        entry.0.add(q);
        entry.1.push(q.element);
        by_class.entry(q.class).or_default().add(q);
        total.add(q);
    }
    let mut rows: Vec<Row> =
        groups.into_iter().map(|((class, material, group), (sum, elements))| Row { class, material, group, sum, elements }).collect();
    rows.sort_by(|a, b| {
        a.class.cmp(&b.class).then(a.material.cmp(&b.material)).then(b.sum.weight.total_cmp(&a.sum.weight)).then(b.sum.volume.total_cmp(&a.sum.volume))
    });
    Report { items, rows, by_class, total }
}

/// Mác vật liệu ghi trong file. Tekla ghi "STEEL/S355JR": bỏ phần nhóm trước "/" khi nó chỉ
/// là tên loại vật liệu (STEEL, ACIER, CONCRETE…).
pub fn material_grade(m: &IfcModel, e: ElementIndex) -> String {
    let raw = value_of(m, e, &Key::Prop(MATERIAL_PSET.into(), "Vật liệu".into())).unwrap_or_default();
    raw.split(", ")
        .map(|part| {
            let part = part.trim();
            match part.split_once('/') {
                Some((head, tail)) if !tail.trim().is_empty() && head.chars().all(|c| c.is_alphabetic() || c == ' ') && classify_text(head).is_some() => {
                    tail.trim().to_owned()
                }
                _ => part.to_owned(),
            }
        })
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

impl Row {
    /// Chữ hiện ở cột Vật liệu: mác trong file, không có thì tên nhóm (Thép, Bê tông…).
    pub fn material_label(&self) -> String {
        if self.material.is_empty() { self.class.label().to_owned() } else { self.material.clone() }
    }
}

fn est(src: Source) -> &'static str {
    if src == Source::Estimated { tr("ước tính") } else { tr("file IFC") }
}

/// Hai sheet: Tổng hợp (theo nhóm) và Chi tiết (từng cấu kiện).
pub fn report_sheets(scene: &Scene, r: &Report, group: &GroupBy) -> Vec<Sheet> {
    let m = &scene.model;
    let n = |x: f64| if x > 0.0 { Cell::Number(x) } else { Cell::Empty };
    let mut rows: Vec<Vec<Cell>> = r
        .rows
        .iter()
        .map(|row| {
            vec![
                Cell::Text(row.material_label()),
                Cell::Text(row.group.clone()),
                Cell::Number(row.sum.count as f64),
                n(row.sum.length),
                n(row.sum.volume),
                n(row.sum.weight),
                Cell::Text(if row.sum.estimated || row.sum.est_volume { tr("có ước tính").into() } else { String::new() }),
            ]
        })
        .collect();
    rows.push(vec![
        Cell::Text(tr("TỔNG").into()),
        Cell::Empty,
        Cell::Number(r.total.count as f64),
        n(r.total.length),
        n(r.total.volume),
        n(r.total.weight),
        Cell::Empty,
    ]);
    let summary = Sheet {
        name: tr("Tổng hợp").into(),
        headers: vec![tr("Vật liệu").into(), group.label().into(), tr("Số lượng").into(), tr("Chiều dài (m)").into(), tr("Thể tích (m³)").into(), tr("Khối lượng (kg)").into(), tr("Ghi chú").into()],
        rows,
        total_row: true,
    };
    let num = |v: Option<(f64, Source)>| v.map(|(x, _)| Cell::Number(x)).unwrap_or(Cell::Empty);
    let src = |v: Option<(f64, Source)>| v.map(|(_, s)| Cell::Text(est(s).into())).unwrap_or(Cell::Empty);
    let key = group.key();
    let detail_rows = r
        .items
        .iter()
        .map(|q| {
            let el = m.element(q.element);
            vec![
                Cell::Text(el.global_id.clone()),
                Cell::Text(el.ifc_type.clone()),
                Cell::Text(el.name.clone().unwrap_or_default()),
                Cell::Text({
                    let g = material_grade(m, q.element);
                    if g.is_empty() { q.class.label().into() } else { g }
                }),
                Cell::Text(value_of(m, q.element, &key).unwrap_or_default()),
                num(q.length),
                num(q.volume),
                num(q.weight),
                src(q.volume),
                src(q.weight),
            ]
        })
        .collect();
    let detail = Sheet {
        name: tr("Chi tiết").into(),
        headers: vec![
            "GlobalId".into(),
            tr("Loại IFC").into(),
            tr("Tên").into(),
            tr("Vật liệu").into(),
            group.label().into(),
            tr("Chiều dài (m)").into(),
            tr("Thể tích (m³)").into(),
            tr("Khối lượng (kg)").into(),
            tr("Nguồn thể tích").into(),
            tr("Nguồn khối lượng").into(),
        ],
        rows: detail_rows,
        total_row: false,
    };
    vec![summary, detail]
}

pub struct QuantityState {
    pub open: bool,
    pub scope: Scope,
    pub group: GroupBy,
    pub report: Option<Report>,
    /// Cần tính lại (mở cửa sổ, đổi phạm vi / cách nhóm, bấm ↻).
    pub dirty: bool,
}

impl Default for QuantityState {
    fn default() -> Self {
        Self { open: false, scope: Scope::Visible, group: GroupBy::Profile, report: None, dirty: true }
    }
}

fn fmt(x: f64, digits: usize) -> String {
    if x <= 0.0 {
        return "—".into();
    }
    // Phân cách hàng nghìn bằng dấu cách, thập phân bằng dấu phẩy (kiểu Việt).
    let s = format!("{x:.digits$}");
    let (int, frac) = s.split_once('.').unwrap_or((&s, ""));
    let mut out = String::new();
    for (i, ch) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push(' ');
        }
        out.push(ch);
    }
    if !frac.is_empty() {
        out.push(',');
        out.push_str(frac);
    }
    out
}

pub fn quantity_window(app: &mut ViewerApp, ctx: &egui::Context) {
    if !app.quantity.open {
        return;
    }
    let Some(scene) = &app.scene else {
        app.quantity.open = false;
        return;
    };
    let q = &mut app.quantity;
    if q.dirty {
        let elements = crate::export::scope_elements(scene, q.scope);
        q.report = Some(compute(scene, &elements, &q.group));
        q.dirty = false;
    }
    let mut open = true;
    let mut focus: Option<Vec<ElementIndex>> = None;
    let mut export = false;
    egui::Window::new(tr("🏗 Thống kê khối lượng")).open(&mut open).default_width(640.0).default_height(460.0).show(ctx, |ui| {
        ui.horizontal(|ui| {
            ui.label(tr("Phạm vi"));
            for (s, label) in [(Scope::Visible, tr("Đang hiện")), (Scope::All, tr("Tất cả")), (Scope::Selection, tr("Đang chọn"))] {
                if ui.selectable_label(q.scope == s, label).clicked() && q.scope != s {
                    q.scope = s;
                    q.dirty = true;
                }
            }
            ui.separator();
            ui.label(tr("Nhóm theo"));
            egui::ComboBox::from_id_salt("qty-group").selected_text(q.group.label()).show_ui(ui, |ui| {
                for g in GroupBy::ALL {
                    let label = g.label();
                    if ui.selectable_value(&mut q.group, g, label).changed() {
                        q.dirty = true;
                    }
                }
            });
            if ui.button("\u{E036}").on_hover_text(tr("Tính lại (sau khi ẩn / hiện, chọn khác)")).clicked() {
                q.dirty = true;
            }
        });
        let Some(r) = &q.report else { return };
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            for (class, s) in &r.by_class {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(class.label()).strong());
                        match class {
                            MatClass::Steel => ui.label(RichText::new(format!("{} kg", fmt(s.weight, 0))).size(16.0)),
                            _ => ui.label(RichText::new(format!("{} m³", fmt(s.volume, 2))).size(16.0)),
                        };
                        ui.weak(trf!("{} cấu kiện", s.count));
                    });
                });
            }
        });
        if r.items.is_empty() {
            ui.weak(tr("Không có cấu kiện nào trong phạm vi này."));
            return;
        }
        ui.add_space(4.0);
        let table_h = (ui.available_height() - 40.0).max(120.0);
        egui::ScrollArea::vertical().max_height(table_h).auto_shrink([false, true]).show(ui, |ui| {
            egui::Grid::new("qty-table").striped(true).num_columns(6).min_col_width(60.0).show(ui, |ui| {
                for h in [tr("Vật liệu"), q.group.label(), tr("SL"), tr("Dài (m)"), tr("Thể tích (m³)"), tr("Khối lượng (kg)")] {
                    ui.label(RichText::new(h).strong());
                }
                ui.end_row();
                for row in &r.rows {
                    ui.label(row.material_label()).on_hover_text(row.class.label());
                    let g: String = if row.group.chars().count() > 40 { row.group.chars().take(40).collect::<String>() + "…" } else { row.group.clone() };
                    if ui.link(g).on_hover_text(tr("Bấm để chọn và phóng tới các cấu kiện này")).clicked() {
                        focus = Some(row.elements.clone());
                    }
                    ui.label(row.sum.count.to_string());
                    ui.label(fmt(row.sum.length, 2));
                    let v = fmt(row.sum.volume, 3);
                    ui.label(if row.sum.est_volume && row.sum.volume > 0.0 { format!("≈ {v}") } else { v });
                    let w = fmt(row.sum.weight, 1);
                    ui.label(if row.sum.estimated && row.sum.weight > 0.0 { format!("≈ {w}") } else { w });
                    ui.end_row();
                }
                ui.label(RichText::new(tr("TỔNG")).strong());
                ui.label("");
                ui.label(RichText::new(r.total.count.to_string()).strong());
                ui.label(RichText::new(fmt(r.total.length, 2)).strong());
                ui.label(RichText::new(fmt(r.total.volume, 3)).strong());
                ui.label(RichText::new(fmt(r.total.weight, 1)).strong());
                ui.end_row();
            });
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.weak(tr("≈: có số liệu ước tính (thể tích từ hình học, khối lượng = thể tích × tỷ trọng)."))
                .on_hover_text(tr("Tỷ trọng: thép 7850, bê tông 2500, gỗ 500 kg/m³. Vật liệu nhận theo tên trong file (Steel, S355, Acier, C25/30, Béton…)."));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(RichText::new(tr("📊 Xuất Excel")).strong()).clicked() {
                    export = true;
                }
            });
        });
    });
    if !open {
        q.open = false;
    }
    if export {
        if let Some(r) = &q.report {
            let sheets = report_sheets(scene, r, &q.group);
            match ifc_core::table::sheets_to_xlsx(&sheets) {
                Ok(bytes) => {
                    let stem = scene.name.rsplit_once('.').map(|(a, _)| a).unwrap_or(&scene.name).to_owned();
                    app.io.save_file(&format!("{stem}-khoi-luong.xlsx"), bytes, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet");
                }
                Err(e) => app.notify(trf!("Xuất Excel lỗi: {e}"; e = e), true),
            }
        }
    }
    if let Some(list) = focus {
        app.select_and_fit(list);
    }
}

impl ViewerApp {
    /// Chọn các phần tử và phóng camera tới chúng.
    pub(crate) fn select_and_fit(&mut self, list: Vec<ElementIndex>) {
        let Some(scene) = &mut self.scene else { return };
        let mut b = Aabb::EMPTY;
        for &e in &list {
            let eb = &scene.geometry.element_bounds[e as usize];
            if eb.is_valid() {
                b.union(eb);
            }
        }
        scene.select_many(list, false);
        if b.is_valid() {
            let aspect = self.last_viewport.aspect_ratio();
            self.camera.fit(&b, if aspect.is_finite() { aspect } else { 1.5 });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_names() {
        assert_eq!(classify_text("S355JR"), Some(MatClass::Steel));
        assert_eq!(classify_text("STEEL"), Some(MatClass::Steel));
        assert_eq!(classify_text("Béton C25/30"), Some(MatClass::Concrete));
        assert_eq!(classify_text("GL24h"), Some(MatClass::Timber));
        assert_eq!(classify_text("Tường gạch"), None);
    }

    #[test]
    fn unit_factor_detects_mm() {
        // Thể tích ghi theo mm³ (1e9 lần m³)
        assert_eq!(best_factor(2.0e9, 2.0, &[1.0, 1e-9, 1e-6, 1e-3]), 1e-9);
        assert_eq!(best_factor(2.05, 2.0, &[1.0, 1e-9, 1e-6, 1e-3]), 1.0);
        // Chiều dài theo mm
        assert_eq!(best_factor(6000.0, 6.0, &[1.0, 1e-3, 1e-2]), 1e-3);
    }

    #[test]
    fn sample_model_report() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/nha-mau-2-tang.ifc");
        let l = ifc_core::load(&std::fs::read(path).unwrap(), &|_| {}).unwrap();
        let scene = Scene::new("mau".into(), l.model, l.geometry);
        let all = crate::export::scope_elements(&scene, Scope::All);
        let r = compute(&scene, &all, &GroupBy::IfcType);
        assert!(!r.items.is_empty());
        // Tường trục A: 8 × 0,2 × 2,8 = 4,48 m³ trừ lỗ cửa 1,0 × 2,1 × 0,2 = 0,42 m³ → 4,06 m³ (tính từ hình học)
        let wall = r.items.iter().find(|q| scene.model.element(q.element).name.as_deref() == Some("Tường trục A")).unwrap();
        let (v, src) = wall.volume.unwrap();
        assert!((v - 4.06).abs() < 0.01, "thể tích tường {v}");
        assert_eq!(src, Source::Estimated);
        // Chiều dài lấy từ Qto (Length = 8) — tường không phải cấu kiện dạng thanh nhưng file có ghi
        let (len, _) = wall.length.unwrap();
        assert!((len - 8.0).abs() < 1e-6, "chiều dài tường {len}");
        assert!(r.total.volume > 0.0);
    }
}
