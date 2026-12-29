//! Trạng thái mô hình đang xem: dữ liệu, ẩn/hiện, chọn.

use std::collections::BTreeMap;
use std::ops::Range;

use ifc_core::merge::{self, Part};
use ifc_core::{ElementIndex, IfcModel, ModelGeometry};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::gpu::STATE_WIDTH;
use crate::picking::PickIndex;

/// Các lớp ẩn mặc định khi mở file.
pub const HIDDEN_BY_DEFAULT: &[&str] = &["IfcSpace", "IfcSpatialZone", "IfcAnnotation", "IfcGrid"];

/// Lớp tạm phủ lên màu / ẩn hiện của mô hình. Thứ tự khai báo = thứ tự ưu tiên (lớp sau đè lớp
/// trước): so sánh phiên bản đè tô màu theo trạng thái lắp dựng.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Layer {
    /// Tô màu theo trạng thái lắp dựng / mô phỏng 4D (tab Công trường).
    Site,
    /// So sánh hai phiên bản file.
    Compare,
}

/// Nội dung một lớp tạm: phần tử ẩn, màu, độ trong suốt.
#[derive(Default)]
pub struct Overlay {
    pub hidden: FxHashSet<ElementIndex>,
    pub colors: FxHashMap<ElementIndex, [u8; 3]>,
    /// Độ trong suốt (%) theo phần tử.
    pub ghost: FxHashMap<ElementIndex, u8>,
}

pub struct Scene {
    pub name: String,
    pub model: IfcModel,
    pub geometry: ModelGeometry,
    pub pick: PickIndex,
    /// Loại IFC có hình → số phần tử (để lọc).
    pub geometry_types: BTreeMap<String, u32>,
    pub hidden_types: FxHashSet<String>,
    pub hidden_storeys: FxHashSet<ElementIndex>,
    pub hidden_elements: FxHashSet<ElementIndex>,
    /// Khi có giá trị: chỉ hiện các phần tử này ("cô lập").
    pub isolated: Option<FxHashSet<ElementIndex>>,
    /// Phần tử chọn chính (hiện thuộc tính).
    pub selected: Option<ElementIndex>,
    /// Các phần tử chọn thêm (giữ Ctrl, quét vùng), không gồm `selected`.
    pub multi: FxHashSet<ElementIndex>,
    /// Chọn cả file (đoạn phần tử), khi bấm tên file trong tab Directory.
    pub selected_ranges: Vec<Range<u32>>,
    /// Màu tuỳ chỉnh theo phần tử (ưu tiên cao nhất), theo loại IFC, theo file (đoạn phần tử).
    pub element_colors: FxHashMap<ElementIndex, [u8; 3]>,
    pub type_colors: BTreeMap<String, [u8; 3]>,
    pub range_colors: Vec<(Range<u32>, [u8; 3])>,
    /// Độ trong suốt 1–100 % (0/không có = đục): theo phần tử (ưu tiên cao nhất), theo loại
    /// IFC, theo file (đoạn phần tử).
    pub element_transparency: FxHashMap<ElementIndex, u8>,
    pub type_transparency: BTreeMap<String, u8>,
    pub range_transparency: Vec<(Range<u32>, u8)>,
    /// Đoạn phần tử của các file đang tắt (con mắt trong tab Directory).
    pub hidden_ranges: Vec<Range<u32>>,
    /// Các lớp tạm (ẩn / tô màu / làm mờ), ưu tiên trên mọi thiết lập khác; lớp có ưu tiên cao
    /// nhất được dùng (xem [`Layer`]). Chỉ đổi qua [`Scene::set_layer`].
    layers: BTreeMap<Layer, Overlay>,
    visible: Vec<bool>,
    dirty: bool,
}

impl Scene {
    /// Cảnh trống, chưa có file nào; thêm file bằng [`Scene::append`].
    pub fn empty(name: String) -> Self {
        Self {
            name,
            model: IfcModel::default(),
            geometry: ModelGeometry::default(),
            pick: PickIndex::new(&ModelGeometry::default(), 0),
            geometry_types: BTreeMap::new(),
            hidden_types: Default::default(),
            hidden_storeys: Default::default(),
            hidden_elements: Default::default(),
            isolated: None,
            selected: None,
            multi: Default::default(),
            selected_ranges: Vec::new(),
            element_colors: Default::default(),
            type_colors: BTreeMap::new(),
            range_colors: Vec::new(),
            element_transparency: Default::default(),
            type_transparency: BTreeMap::new(),
            range_transparency: Vec::new(),
            hidden_ranges: Vec::new(),
            layers: BTreeMap::new(),
            visible: Vec::new(),
            dirty: true,
        }
    }

    /// Cảnh với một file.
    pub fn new(name: String, model: IfcModel, geometry: ModelGeometry) -> Self {
        let mut s = Self::empty(name);
        s.append(model, geometry);
        s
    }

    /// Thêm một file vào cảnh. Chỉ số phần tử đã có không đổi.
    pub fn append(&mut self, model: IfcModel, geometry: ModelGeometry) -> Part {
        let part = merge::append(&mut self.model, &mut self.geometry, model, geometry);
        self.refresh();
        part
    }

    /// Gỡ một file khỏi cảnh; trạng thái ẩn/chọn của các file còn lại được giữ.
    pub fn remove_part(&mut self, part: &Part) {
        merge::remove(&mut self.model, &mut self.geometry, part);
        let r = part.elements.clone();
        let n = r.end - r.start;
        let map = |e: ElementIndex| -> Option<ElementIndex> {
            if e < r.start {
                Some(e)
            } else if e >= r.end {
                Some(e - n)
            } else {
                None
            }
        };
        self.hidden_elements = self.hidden_elements.iter().filter_map(|&e| map(e)).collect();
        self.hidden_storeys = self.hidden_storeys.iter().filter_map(|&e| map(e)).collect();
        self.isolated = self.isolated.take().map(|iso| iso.into_iter().filter_map(map).collect());
        self.selected = self.selected.and_then(map);
        self.multi = self.multi.iter().filter_map(|&e| map(e)).collect();
        self.selected_ranges.clear();
        self.element_colors = self.element_colors.iter().filter_map(|(&e, &c)| map(e).map(|e| (e, c))).collect();
        self.element_transparency = self.element_transparency.iter().filter_map(|(&e, &t)| map(e).map(|e| (e, t))).collect();
        self.refresh();
    }

    /// Tính lại chỉ mục chọn, danh sách loại có hình... sau khi thêm/gỡ file.
    fn refresh(&mut self) {
        let model = &self.model;
        let geometry = &self.geometry;
        self.pick = PickIndex::new(geometry, model.elements.len());
        let mut with_mesh = vec![false; model.elements.len()];
        for r in &geometry.ranges {
            with_mesh[r.element as usize] = true;
        }
        let mut geometry_types = BTreeMap::new();
        for (i, e) in model.elements.iter().enumerate() {
            if with_mesh[i] {
                *geometry_types.entry(e.ifc_type.clone()).or_insert(0) += 1;
            }
        }
        // Loại ẩn mặc định chỉ áp cho loại mới xuất hiện (không đè lựa chọn của người dùng).
        for t in HIDDEN_BY_DEFAULT {
            if geometry_types.contains_key(*t) && !self.geometry_types.contains_key(*t) {
                self.hidden_types.insert(t.to_string());
            }
        }
        self.geometry_types = geometry_types;
        self.visible = vec![true; model.elements.len()];
        self.dirty = true;
    }

    /// Đánh dấu cần tính lại trạng thái hiển thị.
    pub fn touch(&mut self) {
        self.dirty = true;
    }

    pub fn is_visible(&self, e: ElementIndex) -> bool {
        self.visible.get(e as usize).copied().unwrap_or(false)
    }

    /// Đoạn phần tử `r` (một file) có cấu kiện có hình nào đang bị ẩn không (lọc theo loại /
    /// tầng, ẩn phần tử, cô lập, so sánh). Dựa trên trạng thái tính ở khung hình trước.
    pub fn range_partly_hidden(&self, r: &Range<u32>) -> bool {
        r.clone().any(|i| {
            self.model.elements.get(i as usize).is_some_and(|e| e.has_geometry && !e.is_spatial) && !self.visible.get(i as usize).copied().unwrap_or(true)
        })
    }

    /// Hiện lại mọi cấu kiện bị ẩn của đoạn phần tử `r` (bấm con mắt "một phần" của file).
    /// Bộ lọc theo loại IFC dùng chung cho mọi file: bỏ lọc các loại có trong file này.
    pub fn show_range(&mut self, r: &Range<u32>) {
        self.hidden_elements.retain(|e| !r.contains(e));
        self.hidden_storeys.retain(|e| !r.contains(e));
        if !self.hidden_types.is_empty() {
            let types: FxHashSet<String> = r.clone().filter_map(|i| self.model.elements.get(i as usize)).map(|e| e.ifc_type.clone()).collect();
            self.hidden_types.retain(|t| !types.contains(t));
        }
        // Tầng chứa phần tử của file nằm ở file khác thì không có; tầng của chính file đã bỏ ở trên.
        if let Some(iso) = &mut self.isolated {
            iso.extend(r.clone());
        }
        self.dirty = true;
    }

    fn compute_visible(&self, i: ElementIndex) -> bool {
        if self.hidden_ranges.iter().any(|r| r.contains(&i)) {
            return false;
        }
        if self.overlay().is_some_and(|o| o.hidden.contains(&i)) {
            return false;
        }
        let e = self.model.element(i);
        if self.hidden_elements.contains(&i) || self.hidden_types.contains(&e.ifc_type) {
            return false;
        }
        if let Some(iso) = &self.isolated {
            if !iso.contains(&i) {
                return false;
            }
        }
        let storey = if e.ifc_type == "IfcBuildingStorey" { Some(i) } else { e.storey };
        !storey.is_some_and(|s| self.hidden_storeys.contains(&s))
    }

    /// Lớp tạm đang có hiệu lực (ưu tiên cao nhất).
    pub fn overlay(&self) -> Option<&Overlay> {
        self.layers.values().next_back()
    }

    /// Đặt (`Some`) hoặc bỏ (`None`) lớp tạm `layer`.
    pub fn set_layer(&mut self, layer: Layer, o: Option<Overlay>) {
        match o {
            Some(o) => {
                self.layers.insert(layer, o);
            }
            None => {
                if self.layers.remove(&layer).is_none() {
                    return;
                }
            }
        }
        self.dirty = true;
    }

    /// Có lớp tạm `layer` không.
    pub fn has_layer(&self, layer: Layer) -> bool {
        self.layers.contains_key(&layer)
    }

    /// Gỡ lớp tạm `layer` và trả về (để đặt lại sau, ví dụ khi vẽ ảnh nhỏ của view).
    pub fn take_layer(&mut self, layer: Layer) -> Option<Overlay> {
        let o = self.layers.remove(&layer);
        if o.is_some() {
            self.dirty = true;
        }
        o
    }

    /// Màu tuỳ chỉnh của phần tử `i` (nếu có): phần tử > loại IFC > file.
    pub fn custom_color(&self, i: ElementIndex) -> Option<[u8; 3]> {
        if let Some(c) = self.overlay().and_then(|o| o.colors.get(&i)) {
            return Some(*c);
        }
        if let Some(c) = self.element_colors.get(&i) {
            return Some(*c);
        }
        if let Some(c) = self.type_colors.get(&self.model.element(i).ifc_type) {
            return Some(*c);
        }
        self.range_colors.iter().find(|(r, _)| r.contains(&i)).map(|(_, c)| *c)
    }

    /// Độ trong suốt (0–100 %) của phần tử `i`: phần tử > loại IFC > file.
    pub fn transparency_of(&self, i: ElementIndex) -> u8 {
        if let Some(o) = self.overlay() {
            if o.colors.contains_key(&i) {
                return o.ghost.get(&i).copied().unwrap_or(0);
            }
        }
        if let Some(t) = self.element_transparency.get(&i) {
            return *t;
        }
        if !self.type_transparency.is_empty() {
            if let Some(t) = self.type_transparency.get(&self.model.element(i).ifc_type) {
                return *t;
            }
        }
        self.range_transparency.iter().find(|(r, _)| r.contains(&i)).map(|(_, t)| *t).unwrap_or(0)
    }

    /// Phần tử có đang trong suốt không.
    pub fn is_ghost(&self, i: ElementIndex) -> bool {
        self.transparency_of(i) > 0
    }

    /// Có phần tử nào đang trong suốt không.
    pub fn any_ghost(&self) -> bool {
        self.overlay().is_some_and(|o| !o.ghost.is_empty())
            || self.element_transparency.values().any(|t| *t > 0)
            || self.type_transparency.values().any(|t| *t > 0)
            || self.range_transparency.iter().any(|(_, t)| *t > 0)
    }

    /// Bỏ mọi độ trong suốt theo phần tử và theo loại.
    pub fn clear_transparency(&mut self) {
        self.element_transparency.clear();
        self.type_transparency.clear();
        self.dirty = true;
    }

    /// Nếu có thay đổi: tính lại và trả về dữ liệu texture trạng thái (2 texel RGBA/phần tử).
    pub fn take_state_update(&mut self) -> Option<Vec<u8>> {
        if !self.dirty {
            return None;
        }
        self.dirty = false;
        let n = self.model.elements.len();
        for i in 0..n {
            self.visible[i] = self.compute_visible(i as ElementIndex);
        }
        let rows = (n as u32 * 2).div_ceil(STATE_WIDTH).max(1) as usize;
        let mut rgba = vec![0u8; rows * STATE_WIDTH as usize * 4];
        let any_color = !self.element_colors.is_empty()
            || !self.type_colors.is_empty()
            || !self.range_colors.is_empty()
            || self.overlay().is_some_and(|o| !o.colors.is_empty());
        let any_ghost = self.any_ghost();
        for i in 0..n {
            rgba[i * 8] = if self.visible[i] { 255 } else { 0 };
            if any_ghost {
                let t = self.transparency_of(i as ElementIndex).min(100);
                if t > 0 {
                    rgba[i * 8 + 2] = 255;
                    // A = độ đục (100 % trong suốt → gần như vô hình).
                    rgba[i * 8 + 3] = ((100 - t) as u32 * 255 / 100) as u8;
                }
            }
            if any_color {
                if let Some(c) = self.custom_color(i as ElementIndex) {
                    rgba[i * 8 + 4..i * 8 + 8].copy_from_slice(&[c[0], c[1], c[2], 255]);
                }
            }
        }
        for r in &self.selected_ranges {
            for i in r.clone() {
                if (i as usize) < n {
                    rgba[i as usize * 8 + 1] = 255;
                }
            }
        }
        // Chọn một cụm (assembly) hay phần tử cha: tô sáng cả các phần tử con.
        for &s in self.selected.iter().chain(self.multi.iter()) {
            for d in self.model.descendants(s) {
                if (d as usize) < n {
                    rgba[d as usize * 8 + 1] = 255;
                }
            }
        }
        Some(rgba)
    }

    /// Chọn một phần tử (bỏ mọi lựa chọn khác).
    pub fn select(&mut self, e: Option<ElementIndex>) {
        if self.selected != e || !self.multi.is_empty() || !self.selected_ranges.is_empty() {
            self.selected = e;
            self.multi.clear();
            self.selected_ranges.clear();
            self.dirty = true;
        }
    }

    /// Giữ Ctrl + bấm: thêm vào hoặc bỏ khỏi lựa chọn.
    pub fn toggle_select(&mut self, e: ElementIndex) {
        self.selected_ranges.clear();
        if self.selected == Some(e) {
            self.selected = self.multi.iter().next().copied();
            if let Some(s) = self.selected {
                self.multi.remove(&s);
            }
        } else if !self.multi.remove(&e) {
            if let Some(old) = self.selected.replace(e) {
                self.multi.insert(old);
            }
        }
        self.dirty = true;
    }

    /// Chọn nhiều phần tử (quét vùng). `add`: thêm vào lựa chọn hiện có.
    pub fn select_many(&mut self, list: Vec<ElementIndex>, add: bool) {
        if !add {
            self.selected = None;
            self.multi.clear();
            self.selected_ranges.clear();
        }
        for e in list {
            if self.selected.is_none() {
                self.selected = Some(e);
            } else if self.selected != Some(e) {
                self.multi.insert(e);
            }
        }
        self.dirty = true;
    }

    /// Chọn cả các file (đoạn phần tử).
    pub fn select_ranges(&mut self, r: Vec<Range<u32>>) {
        self.selected = None;
        self.multi.clear();
        self.selected_ranges = r;
        self.dirty = true;
    }

    pub fn is_selected(&self, e: ElementIndex) -> bool {
        self.selected == Some(e) || self.multi.contains(&e) || self.selected_ranges.iter().any(|r| r.contains(&e))
    }

    /// Phần tử đang chọn chứa `e`: chính `e` hoặc cha gần nhất của nó (chọn cả cụm / tầng
    /// thì bấm vào một cấu kiện con vẫn thuộc lựa chọn).
    pub fn selected_owner(&self, e: ElementIndex) -> Option<ElementIndex> {
        let mut cur = Some(e);
        while let Some(c) = cur {
            if self.is_selected(c) {
                return Some(c);
            }
            cur = self.model.element(c).parent;
        }
        None
    }

    /// Đang chọn nhiều hơn một phần tử.
    pub fn multi_selection(&self) -> bool {
        !self.multi.is_empty() || !self.selected_ranges.is_empty()
    }

    /// Các mục được chọn trực tiếp (không kể phần tử con): cấu kiện, assembly, tầng…
    /// Chọn cả file thì là các phần tử cấp cao nhất có hình của file đó.
    pub fn selection_roots(&self) -> Vec<ElementIndex> {
        let mut out: Vec<ElementIndex> = self.multi.iter().copied().collect();
        if let Some(s) = self.selected {
            out.push(s);
        }
        for r in &self.selected_ranges {
            for e in r.clone() {
                let el = self.model.element(e);
                if el.has_geometry && el.parent.is_none_or(|p| self.model.element(p).is_spatial) {
                    out.push(e);
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Các phần tử đang chọn có hình (để ẩn / cô lập / phóng tới).
    pub fn selection_elements(&self) -> Vec<ElementIndex> {
        let mut out: Vec<ElementIndex> = self.selected_ranges.iter().flat_map(|r| r.clone()).collect();
        if let Some(s) = self.selected {
            out.extend(self.model.descendants(s));
        }
        for &m in &self.multi {
            out.extend(self.model.descendants(m));
        }
        if self.multi.len() + self.selected_ranges.len() > 0 {
            out.sort_unstable();
            out.dedup();
        }
        out
    }

    /// Hộp bao phần đang chọn.
    pub fn selection_bounds(&self) -> Option<ifc_core::Aabb> {
        let mut b = ifc_core::Aabb::EMPTY;
        for e in self.selection_elements() {
            let eb = &self.geometry.element_bounds[e as usize];
            if eb.is_valid() {
                b.union(eb);
            }
        }
        b.is_valid().then_some(b)
    }

    pub fn show_all(&mut self) {
        self.hidden_elements.clear();
        self.hidden_storeys.clear();
        self.isolated = None;
        self.dirty = true;
    }

    /// Cô lập một phần tử (và cây con của nó, nếu là phần tử không gian).
    pub fn isolate(&mut self, e: ElementIndex) {
        self.isolated = Some(self.model.descendants(e).into_iter().collect());
        self.dirty = true;
    }

    /// Hộp bao của một phần tử, gồm cả cây con (cho phần tử không gian).
    pub fn bounds_of(&self, e: ElementIndex) -> ifc_core::Aabb {
        let mut b = ifc_core::Aabb::EMPTY;
        for d in self.model.descendants(e) {
            b.union(&self.geometry.element_bounds[d as usize]);
        }
        b
    }

    /// Hộp bao các phần tử đang hiện.
    pub fn visible_bounds(&self) -> ifc_core::Aabb {
        let mut b = ifc_core::Aabb::EMPTY;
        for (i, eb) in self.geometry.element_bounds.iter().enumerate() {
            if self.visible[i] {
                b.union(eb);
            }
        }
        if b.is_valid() { b } else { self.geometry.bounds }
    }

    /// Cụm lắp ghép ngoài cùng chứa `e` (cha không phải phần tử không gian), hoặc chính `e`.
    pub fn assembly_of(&self, e: ElementIndex) -> ElementIndex {
        let mut cur = e;
        while let Some(p) = self.model.element(cur).parent {
            if self.model.element(p).is_spatial {
                break;
            }
            cur = p;
        }
        cur
    }

    /// Phần tử thuộc file đang bị tắt (con mắt trong Directory).
    pub fn in_hidden_file(&self, e: ElementIndex) -> bool {
        self.hidden_ranges.iter().any(|r| r.contains(&e))
    }

    /// Đường từ gốc tới phần tử (để mở cây).
    pub fn ancestors(&self, e: ElementIndex) -> Vec<ElementIndex> {
        let mut out = Vec::new();
        let mut cur = self.model.element(e).parent;
        while let Some(p) = cur {
            out.push(p);
            cur = self.model.element(p).parent;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Scene {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/nha-mau-2-tang.ifc");
        let l = ifc_core::load(&std::fs::read(path).unwrap(), &|_| {}).unwrap();
        Scene::new("mau".into(), l.model, l.geometry)
    }

    fn find(s: &Scene, name: &str) -> ElementIndex {
        (0..s.model.elements.len() as u32).find(|&i| s.model.element(i).name.as_deref() == Some(name)).unwrap()
    }

    /// Lớp so sánh đè lớp Công trường; gỡ lớp so sánh thì lớp Công trường hiện lại.
    #[test]
    fn higher_layer_wins_and_lower_comes_back() {
        let mut s = sample();
        let wall = find(&s, "Tường trục 1");
        let mut site = Overlay::default();
        site.colors.insert(wall, [1, 2, 3]);
        let mut cmp = Overlay::default();
        cmp.colors.insert(wall, [9, 9, 9]);
        s.set_layer(Layer::Site, Some(site));
        s.set_layer(Layer::Compare, Some(cmp));
        assert_eq!(s.custom_color(wall), Some([9, 9, 9]));
        s.set_layer(Layer::Compare, None);
        assert_eq!(s.custom_color(wall), Some([1, 2, 3]));
        let back = s.take_layer(Layer::Site);
        assert!(back.is_some() && s.custom_color(wall).is_none());
    }

    /// Chọn cả tầng (như chọn một cụm assembly): cấu kiện con vẫn thuộc lựa chọn và được tô sáng,
    /// nên bấm chuột phải lên nó không làm mất lựa chọn.
    #[test]
    fn children_of_a_selected_parent_belong_to_the_selection() {
        let mut s = sample();
        let wall = find(&s, "Tường trục 1");
        let storey = s.model.element(wall).storey.unwrap();
        let other = find(&s, "Cột C1.2");
        s.select_many(vec![storey, other], false);
        assert_eq!(s.selected_owner(wall), Some(storey));
        assert_eq!(s.selected_owner(other), Some(other));
        assert!(!s.is_selected(wall));
        let state = s.take_state_update().unwrap();
        assert_eq!(state[wall as usize * 8 + 1], 255, "cấu kiện con phải được tô sáng");
        s.select(Some(other));
        assert_eq!(s.selected_owner(wall), None);
    }
}
