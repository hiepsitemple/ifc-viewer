//! Bộ lọc theo thuộc tính: chọn một thuộc tính (Tên, Loại, Tag, Tầng, hoặc bất kỳ thuộc tính nào
//! trong Property Set / Quantity / Vật liệu…), tick các giá trị cần lấy hoặc gõ chữ cần chứa.
//! Nhiều điều kiện được ghép theo kiểu VÀ.

use crate::i18n::tr;
use std::collections::{BTreeMap, BTreeSet};

use egui::{Color32, RichText};
use ifc_core::{ElementIndex, IfcModel};
use rustc_hash::FxHashSet;

/// Thuộc tính dùng để lọc.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Key {
    Name,
    IfcType,
    ObjectType,
    Tag,
    GlobalId,
    Description,
    TypeName,
    Storey,
    /// (tên Property Set, tên thuộc tính)
    Prop(String, String),
}

impl Key {
    pub fn label(&self) -> String {
        match self {
            Key::Name => tr("Tên").into(),
            Key::IfcType => tr("Loại IFC").into(),
            Key::ObjectType => "ObjectType".into(),
            Key::Tag => "Tag".into(),
            Key::GlobalId => "GlobalId".into(),
            Key::Description => tr("Mô tả").into(),
            Key::TypeName => "Type".into(),
            Key::Storey => tr("Tầng").into(),
            Key::Prop(p, n) => format!("{p} › {}", crate::i18n::tr_dyn(n)),
        }
    }
}

/// Giá trị của thuộc tính `key` trên phần tử `e` (dạng chữ).
pub fn value_of(m: &IfcModel, e: ElementIndex, key: &Key) -> Option<String> {
    let el = m.element(e);
    let non_empty = |s: &Option<String>| s.clone().filter(|v| !v.trim().is_empty());
    match key {
        Key::Name => non_empty(&el.name),
        Key::IfcType => Some(el.ifc_type.clone()),
        Key::ObjectType => non_empty(&el.object_type),
        Key::Tag => non_empty(&el.tag),
        Key::GlobalId => Some(el.global_id.clone()).filter(|v| !v.is_empty()),
        Key::Description => non_empty(&el.description),
        Key::TypeName => el.type_object.as_ref().and_then(|t| non_empty(&t.name)),
        Key::Storey => el.storey.map(|s| m.element(s).label()),
        Key::Prop(pset, name) => el
            .property_sets
            .iter()
            .map(|&p| &m.property_sets[p as usize])
            .filter(|p| &p.name == pset)
            .flat_map(|p| p.properties.iter())
            .find(|p| &p.name == name)
            .map(|p| p.value.to_string())
            .filter(|v| v != "—"),
    }
}

/// Một điều kiện lọc.
#[derive(Clone, PartialEq)]
pub struct Rule {
    pub key: Key,
    /// Các giá trị được tick (trống = mọi giá trị).
    pub values: BTreeSet<String>,
    /// Chữ cần chứa (không phân biệt hoa thường).
    pub contains: String,
}

impl Rule {
    fn matches(&self, v: Option<&str>) -> bool {
        let Some(v) = v else { return false };
        if !self.values.is_empty() && !self.values.contains(v) {
            return false;
        }
        self.contains.trim().is_empty() || v.to_lowercase().contains(&self.contains.trim().to_lowercase())
    }
}

/// Thao tác áp kết quả lọc lên cảnh.
pub enum FilterAction {
    Isolate(Vec<ElementIndex>),
    Hide(Vec<ElementIndex>),
    GhostOthers(Vec<ElementIndex>),
    Color(Vec<ElementIndex>, [u8; 3]),
    /// Tô mỗi nhóm một màu.
    ColorGroups(Vec<(Vec<ElementIndex>, [u8; 3])>),
    /// Bỏ mọi màu đã tô rồi tô mỗi nhóm một màu (tô theo thuộc tính).
    Recolor(Vec<(Vec<ElementIndex>, [u8; 3])>),
    /// Chọn các phần tử (như Ctrl + bấm).
    Select(Vec<ElementIndex>),
    /// Bỏ mọi màu đã tô cho từng cấu kiện.
    ClearColors,
    Reset,
}

pub struct PropFilter {
    pub rules: Vec<Rule>,
    pub color: [u8; 3],
    key_search: String,
    /// (dấu hiệu mô hình, danh sách thuộc tính kèm số phần tử có thuộc tính đó)
    keys: Option<(usize, Vec<(Key, u32)>)>,
    /// Giá trị (kèm số lượng) của từng thuộc tính đã xem.
    values: BTreeMap<Key, Vec<(String, u32)>>,
    /// Kết quả lọc cho tập điều kiện hiện tại.
    matched: Option<(Vec<Rule>, usize, Vec<ElementIndex>)>,
}

impl Default for PropFilter {
    fn default() -> Self {
        Self {
            rules: vec![Rule { key: Key::Name, values: BTreeSet::new(), contains: String::new() }],
            color: [230, 80, 60],
            key_search: String::new(),
            keys: None,
            values: BTreeMap::new(),
            matched: None,
        }
    }
}

/// Dấu hiệu thay đổi mô hình (thêm / gỡ file).
fn stamp(m: &IfcModel) -> usize {
    m.elements.len() * 31 + m.property_sets.len()
}

fn geometry_elements(m: &IfcModel) -> impl Iterator<Item = ElementIndex> + '_ {
    (0..m.elements.len() as ElementIndex).filter(|&i| m.element(i).has_geometry)
}

impl PropFilter {
    /// Mọi thuộc tính có trong mô hình, kèm số phần tử có thuộc tính đó.
    pub(crate) fn keys(&mut self, m: &IfcModel) -> &[(Key, u32)] {
        let s = stamp(m);
        if self.keys.as_ref().is_none_or(|(k, _)| *k != s) {
            self.values.clear();
            self.matched = None;
            let mut counts: BTreeMap<Key, u32> = BTreeMap::new();
            for e in geometry_elements(m) {
                let el = m.element(e);
                for (k, has) in [
                    (Key::Name, el.name.is_some()),
                    (Key::IfcType, true),
                    (Key::ObjectType, el.object_type.is_some()),
                    (Key::Tag, el.tag.is_some()),
                    (Key::GlobalId, !el.global_id.is_empty()),
                    (Key::Description, el.description.is_some()),
                    (Key::TypeName, el.type_object.as_ref().is_some_and(|t| t.name.is_some())),
                    (Key::Storey, el.storey.is_some()),
                ] {
                    if has {
                        *counts.entry(k).or_insert(0) += 1;
                    }
                }
                let mut seen: FxHashSet<(&str, &str)> = FxHashSet::default();
                for &p in &el.property_sets {
                    let ps = &m.property_sets[p as usize];
                    for prop in &ps.properties {
                        if seen.insert((ps.name.as_str(), prop.name.as_str())) {
                            *counts.entry(Key::Prop(ps.name.clone(), prop.name.clone())).or_insert(0) += 1;
                        }
                    }
                }
            }
            // Thuộc tính cơ bản lên trước (thứ tự của enum), rồi đến Property Set theo tên.
            self.keys = Some((s, counts.into_iter().collect()));
        }
        &self.keys.as_ref().unwrap().1
    }

    fn values_of(&mut self, m: &IfcModel, key: &Key) -> &[(String, u32)] {
        if !self.values.contains_key(key) {
            let mut counts: BTreeMap<String, u32> = BTreeMap::new();
            for e in geometry_elements(m) {
                if let Some(v) = value_of(m, e, key) {
                    *counts.entry(v).or_insert(0) += 1;
                }
            }
            let mut list: Vec<(String, u32)> = counts.into_iter().collect();
            // Số: sắp theo giá trị số; chữ: theo bảng chữ cái.
            list.sort_by(|a, b| match (a.0.parse::<f64>(), b.0.parse::<f64>()) {
                (Ok(x), Ok(y)) => x.total_cmp(&y),
                _ => a.0.cmp(&b.0),
            });
            self.values.insert(key.clone(), list);
        }
        &self.values[key]
    }

    /// Các phần tử (có hình) khớp mọi điều kiện.
    pub fn matched(&mut self, m: &IfcModel) -> &[ElementIndex] {
        let s = stamp(m);
        let fresh = self.matched.as_ref().is_some_and(|(r, k, _)| *r == self.rules && *k == s);
        if !fresh {
            let list = geometry_elements(m)
                .filter(|&e| self.rules.iter().all(|r| r.matches(value_of(m, e, &r.key).as_deref())))
                .collect();
            self.matched = Some((self.rules.clone(), s, list));
        }
        &self.matched.as_ref().unwrap().2
    }

    /// Vẽ phần lọc theo thuộc tính. Trả về thao tác cần áp lên cảnh.
    pub fn ui(&mut self, ui: &mut egui::Ui, m: &IfcModel) -> Option<FilterAction> {
        let mut action = None;
        let mut remove = None;
        for i in 0..self.rules.len() {
            let id = ui.make_persistent_id(("prop-rule", i));
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    if i > 0 {
                        ui.label(RichText::new(tr("VÀ")).strong());
                    }
                    self.key_combo(ui, m, i, id);
                    if self.rules.len() > 1 && ui.small_button("\u{E4F8}").on_hover_text(tr("Bỏ điều kiện này")).clicked() {
                        remove = Some(i);
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(tr("Chứa:"));
                    ui.add(egui::TextEdit::singleline(&mut self.rules[i].contains).hint_text(tr("gõ để lọc giá trị…")).desired_width(170.0));
                });
                let key = self.rules[i].key.clone();
                let contains = self.rules[i].contains.trim().to_lowercase();
                let values: Vec<(String, u32)> = self
                    .values_of(m, &key)
                    .iter()
                    .filter(|(v, _)| contains.is_empty() || v.to_lowercase().contains(&contains))
                    .take(500)
                    .cloned()
                    .collect();
                let rule = &mut self.rules[i];
                ui.horizontal(|ui| {
                    ui.weak(trf!("{} giá trị", values.len()));
                    if ui.small_button(tr("Chọn hết")).clicked() {
                        rule.values = values.iter().map(|(v, _)| v.clone()).collect();
                    }
                    if ui.small_button(tr("Bỏ chọn")).clicked() {
                        rule.values.clear();
                    }
                });
                egui::ScrollArea::vertical().id_salt(id.with("values")).max_height(150.0).show(ui, |ui| {
                    for (v, n) in &values {
                        let mut on = rule.values.contains(v);
                        let text = if v.chars().count() > 48 { format!("{}…", v.chars().take(48).collect::<String>()) } else { v.clone() };
                        if ui.checkbox(&mut on, format!("{text}  ({n})")).on_hover_text(v).changed() {
                            if on {
                                rule.values.insert(v.clone());
                            } else {
                                rule.values.remove(v);
                            }
                        }
                    }
                });
                if rule.values.is_empty() && rule.contains.trim().is_empty() {
                    ui.weak(tr("Chưa tick giá trị nào: lấy mọi phần tử có thuộc tính này."));
                }
            });
        }
        if let Some(i) = remove {
            self.rules.remove(i);
        }
        if ui.button(crate::icons::rich(tr("➕ Thêm điều kiện (VÀ)"))).clicked() {
            self.rules.push(Rule { key: Key::IfcType, values: BTreeSet::new(), contains: String::new() });
        }

        let matched = self.matched(m).to_vec();
        ui.add_space(4.0);
        ui.label(RichText::new(trf!("Khớp: {} cấu kiện", matched.len())).strong().color(Color32::from_rgb(30, 100, 200)));
        ui.add_enabled_ui(!matched.is_empty(), |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.button(crate::icons::rich(tr("🎯 Chỉ hiện"))).clicked() {
                    action = Some(FilterAction::Isolate(matched.clone()));
                }
                if ui.button(crate::icons::rich(tr("🙈 Ẩn"))).clicked() {
                    action = Some(FilterAction::Hide(matched.clone()));
                }
                if ui.button(crate::icons::rich(tr("👻 Trong suốt phần còn lại"))).clicked() {
                    action = Some(FilterAction::GhostOthers(matched.clone()));
                }
            });
            ui.horizontal(|ui| {
                ui.color_edit_button_srgb(&mut self.color);
                if ui.button(crate::icons::rich(tr("🎨 Tô màu"))).clicked() {
                    action = Some(FilterAction::Color(matched.clone(), self.color));
                }
            });
        });
        if ui.button(crate::icons::rich(tr("↺ Bỏ lọc (hiện lại, bỏ trong suốt)"))).clicked() {
            action = Some(FilterAction::Reset);
        }
        action
    }

    /// Ô chọn thuộc tính, có ô tìm kiếm (mô hình Tekla có thể có hàng trăm thuộc tính).
    fn key_combo(&mut self, ui: &mut egui::Ui, m: &IfcModel, i: usize, id: egui::Id) {
        let keys: Vec<(Key, u32)> = self.keys(m).to_vec();
        let chosen = key_combo(ui, id.with("key"), &keys, &self.rules[i].key, &mut self.key_search);
        if let Some(k) = chosen {
            let rule = &mut self.rules[i];
            if rule.key != k {
                rule.key = k;
                rule.values.clear();
                rule.contains.clear();
            }
        }
    }
}

/// Ô chọn thuộc tính có ô tìm kiếm (mô hình Tekla có thể có hàng trăm thuộc tính).
/// Trả về thuộc tính vừa chọn (nếu có).
pub(crate) fn key_combo(ui: &mut egui::Ui, id: egui::Id, keys: &[(Key, u32)], current: &Key, search_text: &mut String) -> Option<Key> {
    let mut chosen = None;
    let search = search_text.trim().to_lowercase();
    egui::ComboBox::from_id_salt(id)
        .selected_text(RichText::new(current.label()).strong())
        .width(220.0)
        .height(320.0)
        .show_ui(ui, |ui| {
            ui.add(egui::TextEdit::singleline(search_text).hint_text(tr("🔎 tìm thuộc tính (vd: profile, material)")));
            let mut last_group = String::new();
            for (k, n) in keys.iter().filter(|(k, _)| search.is_empty() || k.label().to_lowercase().contains(&search)) {
                let group = match k {
                    Key::Prop(p, _) => p.clone(),
                    _ => tr("Thuộc tính cơ bản").into(),
                };
                if group != last_group {
                    ui.label(RichText::new(&group).small().weak());
                    last_group = group;
                }
                let name = match k {
                    Key::Prop(_, n) => n.clone(),
                    other => other.label(),
                };
                if ui.selectable_label(current == k, format!("   {name}  ({n})")).clicked() {
                    chosen = Some(k.clone());
                }
            }
        });
    chosen
}
