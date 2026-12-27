//! Tô màu theo thuộc tính: chọn một thuộc tính (Phase, Profile, Vật liệu, Tầng…), mỗi giá trị
//! một màu, kèm bảng chú thích hiện ở góc khung nhìn. Thuộc tính toàn số (cao độ, khối lượng…)
//! có thể tô theo dải màu xanh → đỏ.

use crate::filter::{FilterAction, Key, value_of};
use crate::i18n::tr;
use std::collections::BTreeMap;

use egui::{Color32, RichText};
use ifc_core::{ElementIndex, IfcModel};

/// Bảng màu dễ phân biệt cho giá trị dạng chữ.
const PALETTE: [[u8; 3]; 20] = [
    [230, 80, 60],
    [40, 120, 220],
    [60, 170, 90],
    [240, 170, 30],
    [150, 80, 200],
    [20, 170, 180],
    [220, 90, 160],
    [140, 105, 60],
    [120, 190, 40],
    [90, 90, 200],
    [240, 120, 40],
    [0, 130, 120],
    [200, 50, 110],
    [100, 150, 230],
    [180, 160, 40],
    [110, 60, 150],
    [230, 140, 120],
    [50, 100, 60],
    [160, 200, 220],
    [120, 120, 120],
];

/// Màu cho phần tử không có giá trị.
pub const NONE_COLOR: [u8; 3] = [200, 200, 200];

/// Màu thứ `i` cho giá trị dạng chữ: hết bảng thì sinh thêm theo góc vàng.
pub fn category_color(i: usize) -> [u8; 3] {
    if i < PALETTE.len() {
        return PALETTE[i];
    }
    let h = (i as f32 * 0.618_034).fract();
    hsv(h, 0.65, 0.85)
}

/// Dải màu xanh lam → lục → vàng → đỏ, `t` trong [0, 1].
pub fn ramp(t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    hsv((1.0 - t) * 0.66, 0.75, 0.9)
}

fn hsv(h: f32, s: f32, v: f32) -> [u8; 3] {
    let i = (h * 6.0).floor();
    let f = h * 6.0 - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - f * s), v * (1.0 - (1.0 - f) * s));
    let (r, g, b) = match (i as i32).rem_euclid(6) {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    [(r * 255.0).round() as u8, (g * 255.0).round() as u8, (b * 255.0).round() as u8]
}

/// Một nhóm: giá trị (None = không có giá trị) và các phần tử.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub value: Option<String>,
    pub elements: Vec<ElementIndex>,
}

/// Gom các phần tử có hình theo giá trị của `key`. Giá trị toàn số được sắp theo số.
/// Trả về (nhóm, mọi giá trị đều là số).
pub fn group_by(m: &IfcModel, key: &Key) -> (Vec<Group>, bool) {
    let mut map: BTreeMap<String, Vec<ElementIndex>> = BTreeMap::new();
    let mut none = Vec::new();
    for e in (0..m.elements.len() as ElementIndex).filter(|&i| m.element(i).has_geometry) {
        match value_of(m, e, key) {
            Some(v) => map.entry(v).or_default().push(e),
            None => none.push(e),
        }
    }
    let numeric = !map.is_empty() && map.keys().all(|v| parse_num(v).is_some());
    let mut groups: Vec<Group> = map.into_iter().map(|(v, elements)| Group { value: Some(v), elements }).collect();
    if numeric {
        groups.sort_by(|a, b| parse_num(a.value.as_deref().unwrap()).unwrap().total_cmp(&parse_num(b.value.as_deref().unwrap()).unwrap()));
    }
    if !none.is_empty() {
        groups.push(Group { value: None, elements: none });
    }
    (groups, numeric)
}

/// Đọc số, chấp nhận dấu phẩy thập phân và đơn vị phía sau ("12,5 kg").
fn parse_num(s: &str) -> Option<f64> {
    let t = s.trim();
    if let Ok(v) = t.parse::<f64>() {
        return Some(v);
    }
    let head: String = t.chars().take_while(|c| c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | ',' | 'e' | 'E')).collect();
    if head.is_empty() || head.len() == t.len() && t.contains(',') && t.contains('.') {
        return None;
    }
    let rest = t[head.len()..].trim();
    if !rest.is_empty() && rest.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    head.replace(',', ".").parse::<f64>().ok()
}

/// Màu tự động cho các nhóm. Dải màu: theo vị trí giá trị trong khoảng [min, max].
pub fn auto_colors(groups: &[Group], use_ramp: bool) -> Vec<[u8; 3]> {
    let nums: Vec<Option<f64>> = groups.iter().map(|g| g.value.as_deref().and_then(parse_num)).collect();
    let (lo, hi) = nums.iter().flatten().fold((f64::MAX, f64::MIN), |(a, b), &v| (a.min(v), b.max(v)));
    let mut k = 0;
    groups
        .iter()
        .zip(&nums)
        .map(|(g, n)| {
            if g.value.is_none() {
                return NONE_COLOR;
            }
            if use_ramp {
                if let Some(v) = n {
                    let t = if hi > lo { ((v - lo) / (hi - lo)) as f32 } else { 0.5 };
                    return ramp(t);
                }
            }
            let c = category_color(k);
            k += 1;
            c
        })
        .collect()
}

/// Bảng chú thích đang áp trên mô hình.
#[derive(Clone)]
pub struct Legend {
    pub title: String,
    /// (nhãn, màu, số cấu kiện)
    pub rows: Vec<(String, [u8; 3], usize)>,
    /// Tô theo dải màu: (nhỏ nhất, lớn nhất); chú thích vẽ thành thanh màu.
    pub ramp: Option<(f64, f64)>,
}

/// Số gọn để hiện trên chú thích (189.999695 → 190).
fn short_num(v: f64) -> String {
    let a = v.abs();
    let s = if a >= 100.0 {
        format!("{v:.0}")
    } else if a >= 1.0 {
        format!("{v:.2}")
    } else {
        format!("{v:.3}")
    };
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_owned() } else { s }
}

pub struct ColorBy {
    pub key: Key,
    key_search: String,
    /// Dùng dải màu cho thuộc tính toàn số.
    pub use_ramp: bool,
    /// Tô cả phần tử không có giá trị (màu xám).
    pub include_none: bool,
    /// Màu do người dùng đổi tay, theo giá trị.
    custom: BTreeMap<Option<String>, [u8; 3]>,
    /// (dấu hiệu mô hình, thuộc tính, nhóm, toàn số)
    cache: Option<(usize, Key, Vec<Group>, bool)>,
    /// Chú thích hiện ở góc khung nhìn (Some khi đang áp).
    pub legend: Option<Legend>,
}

impl Default for ColorBy {
    fn default() -> Self {
        Self {
            key: Key::IfcType,
            key_search: String::new(),
            use_ramp: true,
            include_none: false,
            custom: BTreeMap::new(),
            cache: None,
            legend: None,
        }
    }
}

fn stamp(m: &IfcModel) -> usize {
    m.elements.len() * 31 + m.property_sets.len()
}

fn label(v: &Option<String>) -> String {
    match v {
        Some(v) => v.clone(),
        None => tr("(không có giá trị)").into(),
    }
}

impl ColorBy {
    fn groups(&mut self, m: &IfcModel) -> (Vec<Group>, bool) {
        let s = stamp(m);
        if self.cache.as_ref().is_none_or(|(k, key, _, _)| *k != s || *key != self.key) {
            let (g, numeric) = group_by(m, &self.key);
            self.cache = Some((s, self.key.clone(), g, numeric));
        }
        let (_, _, g, n) = self.cache.as_ref().unwrap();
        (g.clone(), *n)
    }

    fn colors(&self, groups: &[Group], numeric: bool) -> Vec<[u8; 3]> {
        auto_colors(groups, numeric && self.use_ramp)
            .into_iter()
            .zip(groups)
            .map(|(c, g)| self.custom.get(&g.value).copied().unwrap_or(c))
            .collect()
    }

    /// Bỏ chú thích khi màu đã bị xoá ở chỗ khác (Bỏ màu đã tô…) hoặc mô hình đổi.
    pub fn sync(&mut self, m: &IfcModel, any_colors: bool) {
        if !any_colors || self.cache.as_ref().is_some_and(|(k, ..)| *k != stamp(m)) {
            self.legend = None;
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, m: &IfcModel, keys: &[(Key, u32)]) -> Option<FilterAction> {
        let mut action = None;
        ui.horizontal(|ui| {
            ui.label(tr("Thuộc tính:"));
            let id = ui.make_persistent_id("colorby-key");
            if let Some(k) = crate::filter::key_combo(ui, id, keys, &self.key, &mut self.key_search) {
                if k != self.key {
                    self.key = k;
                    self.custom.clear();
                }
            }
        });
        let (groups, numeric) = self.groups(m);
        let with_value = groups.iter().filter(|g| g.value.is_some()).count();
        ui.horizontal_wrapped(|ui| {
            ui.weak(trf!("{} giá trị", with_value));
            if numeric {
                ui.checkbox(&mut self.use_ramp, tr("Dải màu (số)"));
            }
            if groups.iter().any(|g| g.value.is_none()) {
                ui.checkbox(&mut self.include_none, tr("Tô cả phần tử không có giá trị"));
            }
        });
        let colors = self.colors(&groups, numeric);
        let id = ui.make_persistent_id("colorby-values");
        egui::ScrollArea::vertical().id_salt(id).max_height(220.0).show(ui, |ui| {
            for (g, c) in groups.iter().zip(&colors).take(300) {
                ui.horizontal(|ui| {
                    let mut col = *c;
                    if ui.color_edit_button_srgb(&mut col).changed() {
                        self.custom.insert(g.value.clone(), col);
                    }
                    let text = label(&g.value);
                    let short = if text.chars().count() > 40 { format!("{}…", text.chars().take(40).collect::<String>()) } else { text.clone() };
                    let mut rt = RichText::new(format!("{short}  ({})", g.elements.len()));
                    if g.value.is_none() {
                        rt = rt.weak();
                    }
                    ui.label(rt).on_hover_text(text);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button(crate::icons::rich("👆")).on_hover_text(tr("Chọn nhóm này")).clicked() {
                            action = Some(FilterAction::Select(g.elements.clone()));
                        }
                        if ui.small_button(crate::icons::rich("🎯")).on_hover_text(tr("Chỉ hiện nhóm này")).clicked() {
                            action = Some(FilterAction::Isolate(g.elements.clone()));
                        }
                    });
                });
            }
            if groups.len() > 300 {
                ui.weak(trf!("… và {} giá trị khác", groups.len() - 300));
            }
        });
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(with_value > 0, egui::Button::new(crate::icons::rich(tr("🎨 Tô màu")))).clicked() {
                let mut out = Vec::new();
                let mut rows = Vec::new();
                for (g, c) in groups.iter().zip(&colors) {
                    if g.value.is_none() && !self.include_none {
                        continue;
                    }
                    out.push((g.elements.clone(), *c));
                    rows.push((label(&g.value), *c, g.elements.len()));
                }
                let ramp = (numeric && self.use_ramp)
                    .then(|| {
                        let nums = groups.iter().filter_map(|g| g.value.as_deref().and_then(parse_num));
                        nums.fold(None, |acc: Option<(f64, f64)>, v| Some(acc.map_or((v, v), |(a, b)| (a.min(v), b.max(v)))))
                    })
                    .flatten();
                self.legend = Some(Legend { title: self.key.label(), rows, ramp });
                // Tô lại từ đầu để màu cũ của lần trước không lẫn vào.
                action = Some(FilterAction::Recolor(out));
            }
            if ui.button(tr("Màu tự động")).on_hover_text(tr("Bỏ các màu đã đổi tay")).clicked() {
                self.custom.clear();
            }
            if ui.add_enabled(self.legend.is_some(), egui::Button::new(crate::icons::rich(tr("🗑 Bỏ tô màu")))).clicked() {
                self.legend = None;
                action = Some(FilterAction::ClearColors);
            }
        });
        action
    }
}

/// Vẽ bảng chú thích ở góc dưới bên trái khung nhìn. Trả về true khi người dùng bấm ✕.
pub fn draw_legend(ui: &mut egui::Ui, rect: egui::Rect, legend: &Legend) -> bool {
    const MAX: usize = 14;
    let mut close = false;
    let area = egui::Area::new(egui::Id::unique("colorby-legend"))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.left_bottom() + egui::vec2(12.0, -12.0))
        .pivot(egui::Align2::LEFT_BOTTOM);
    area.show(ui.ctx(), |ui| {
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            ui.set_max_width(280.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(&legend.title).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("✕").on_hover_text(tr("Ẩn chú thích")).clicked() {
                        close = true;
                    }
                });
            });
            if let Some((lo, hi)) = legend.ramp {
                let (r, _) = ui.allocate_exact_size(egui::vec2(220.0, 14.0), egui::Sense::hover());
                let steps = 44;
                let w = r.width() / steps as f32;
                for i in 0..steps {
                    let c = ramp(i as f32 / (steps - 1) as f32);
                    let x = r.left() + i as f32 * w;
                    let cell = egui::Rect::from_min_max(egui::pos2(x, r.top()), egui::pos2(x + w + 0.5, r.bottom()));
                    ui.painter().rect_filled(cell, 0.0, Color32::from_rgb(c[0], c[1], c[2]));
                }
                ui.horizontal(|ui| {
                    ui.set_width(220.0);
                    ui.label(short_num(lo));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(short_num(hi));
                        ui.centered_and_justified(|ui| {
                            ui.weak(short_num((lo + hi) / 2.0));
                        });
                    });
                });
                let none = legend.rows.iter().find(|(_, c, _)| *c == NONE_COLOR);
                let total: usize = legend.rows.iter().filter(|(_, c, _)| *c != NONE_COLOR).map(|(_, _, n)| n).sum();
                ui.weak(trf!("{} giá trị · {} cấu kiện", legend.rows.len() - usize::from(none.is_some()), total));
                if let Some((text, c, n)) = none {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
                        ui.painter().rect_filled(r, 3.0, Color32::from_rgb(c[0], c[1], c[2]));
                        ui.label(format!("{text}  ({n})"));
                    });
                }
                return;
            }
            for (text, c, n) in legend.rows.iter().take(MAX) {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
                    ui.painter().rect_filled(r, 3.0, Color32::from_rgb(c[0], c[1], c[2]));
                    let short = if text.chars().count() > 32 { format!("{}…", text.chars().take(32).collect::<String>()) } else { text.clone() };
                    ui.label(format!("{short}  ({n})")).on_hover_text(text);
                });
            }
            if legend.rows.len() > MAX {
                ui.weak(trf!("… và {} giá trị khác", legend.rows.len() - MAX));
            }
        });
    });
    close
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_with_units_and_commas() {
        assert_eq!(parse_num("12"), Some(12.0));
        assert_eq!(parse_num("12,5 kg"), Some(12.5));
        assert_eq!(parse_num("-0.300"), Some(-0.3));
        assert_eq!(parse_num("IPE300"), None);
        assert_eq!(parse_num("S235JR"), None);
        assert_eq!(parse_num("100*100*5"), None);
    }

    #[test]
    fn short_numbers() {
        assert_eq!(short_num(189.999695), "190");
        assert_eq!(short_num(12.5), "12.5");
        assert_eq!(short_num(40.0), "40");
        assert_eq!(short_num(0.3), "0.3");
    }

    #[test]
    fn ramp_ends_are_blue_and_red() {
        let lo = ramp(0.0);
        let hi = ramp(1.0);
        assert!(lo[2] > lo[0], "đầu dải là xanh lam: {lo:?}");
        assert!(hi[0] > hi[2], "cuối dải là đỏ: {hi:?}");
    }

    #[test]
    fn auto_colors_are_distinct_and_none_is_grey() {
        let g = |v: Option<&str>| Group { value: v.map(str::to_owned), elements: vec![0] };
        let groups = vec![g(Some("A")), g(Some("B")), g(Some("C")), g(None)];
        let c = auto_colors(&groups, false);
        assert_ne!(c[0], c[1]);
        assert_ne!(c[1], c[2]);
        assert_eq!(c[3], NONE_COLOR);
        let many: std::collections::HashSet<[u8; 3]> = (0..40).map(category_color).collect();
        assert!(many.len() >= 38);
    }
}
