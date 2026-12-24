//! Trạng thái mô hình đang xem: dữ liệu, ẩn/hiện, chọn.

use std::collections::BTreeMap;
use std::ops::Range;

use ifc_core::merge::{self, Part};
use ifc_core::{ElementIndex, IfcModel, ModelGeometry};
use rustc_hash::FxHashSet;

use crate::gpu::STATE_WIDTH;
use crate::picking::PickIndex;

/// Các lớp ẩn mặc định khi mở file.
pub const HIDDEN_BY_DEFAULT: &[&str] = &["IfcSpace", "IfcSpatialZone", "IfcAnnotation", "IfcGrid"];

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
    pub selected: Option<ElementIndex>,
    /// Đoạn phần tử của các file đang tắt (con mắt trong tab Directory).
    pub hidden_ranges: Vec<Range<u32>>,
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
            hidden_ranges: Vec::new(),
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

    fn compute_visible(&self, i: ElementIndex) -> bool {
        if self.hidden_ranges.iter().any(|r| r.contains(&i)) {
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

    /// Nếu có thay đổi: tính lại và trả về dữ liệu texture trạng thái (RGBA/phần tử).
    pub fn take_state_update(&mut self) -> Option<Vec<u8>> {
        if !self.dirty {
            return None;
        }
        self.dirty = false;
        let n = self.model.elements.len();
        for i in 0..n {
            self.visible[i] = self.compute_visible(i as ElementIndex);
        }
        let rows = (n as u32).div_ceil(STATE_WIDTH).max(1) as usize;
        let mut rgba = vec![0u8; rows * STATE_WIDTH as usize * 4];
        for i in 0..n {
            rgba[i * 4] = if self.visible[i] { 255 } else { 0 };
        }
        if let Some(s) = self.selected {
            rgba[s as usize * 4 + 1] = 255;
        }
        Some(rgba)
    }

    pub fn select(&mut self, e: Option<ElementIndex>) {
        if self.selected != e {
            self.selected = e;
            self.dirty = true;
        }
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
