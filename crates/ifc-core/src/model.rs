//! Mô hình dữ liệu ngữ nghĩa (không phụ thuộc GPU/UI).

use rustc_hash::FxHashMap;
use serde::Serialize;

/// Chỉ số của một phần tử trong [`IfcModel::elements`].
pub type ElementIndex = u32;

/// Một đối tượng IFC: `IfcProject`, phần tử không gian (Site/Building/Storey/Space)
/// hoặc cấu kiện (Wall, Column, Slab...).
#[derive(Debug, Clone, Serialize)]
pub struct Element {
    /// STEP id (`#123`).
    pub express_id: u32,
    pub global_id: String,
    /// Tên lớp IFC dạng PascalCase, ví dụ `IfcWall`.
    pub ifc_type: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub object_type: Option<String>,
    pub tag: Option<String>,
    /// Cao độ tầng (chỉ `IfcBuildingStorey`), theo đơn vị của file.
    pub elevation: Option<f64>,
    /// Cha trong cây không gian (aggregate hoặc containment).
    pub parent: Option<ElementIndex>,
    pub children: Vec<ElementIndex>,
    /// Tầng chứa phần tử (tự tính từ cây).
    pub storey: Option<ElementIndex>,
    /// Chỉ số vào [`IfcModel::property_sets`] (gồm cả Pset của Type).
    pub property_sets: Vec<u32>,
    /// Tên + lớp của Type object (`IfcWallType`...), nếu có.
    pub type_object: Option<TypeObject>,
    /// Có phải phần tử không gian (Project/Site/Building/Storey/Space...) không.
    pub is_spatial: bool,
    /// Có lịch dựng hình (geometry job) không.
    pub has_geometry: bool,
}

impl Element {
    /// Nhãn hiển thị: tên, nếu không có thì `IfcType #id`.
    pub fn label(&self) -> String {
        match self.name.as_deref().filter(|n| !n.is_empty()) {
            Some(n) => n.to_owned(),
            None => format!("{} #{}", self.ifc_type, self.express_id),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct TypeObject {
    pub express_id: u32,
    pub ifc_type: String,
    pub name: Option<String>,
}

/// Một Property Set hoặc Quantity Set (dùng chung giữa nhiều phần tử).
#[derive(Debug, Clone, Serialize)]
pub struct PropertySet {
    pub express_id: u32,
    pub name: String,
    pub kind: PropertySetKind,
    /// `true` nếu đến từ Type object chứ không gán trực tiếp cho phần tử.
    pub from_type: bool,
    pub properties: Vec<Property>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum PropertySetKind {
    Properties,
    Quantities,
}

#[derive(Debug, Clone, Serialize)]
pub struct Property {
    pub name: String,
    pub value: PropertyValue,
    /// Đơn vị hiển thị nếu biết (với quantity).
    pub unit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum PropertyValue {
    Text(String),
    Real(f64),
    Integer(i64),
    Bool(bool),
    List(Vec<PropertyValue>),
    Null,
}

impl std::fmt::Display for PropertyValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Text(s) => f.write_str(s),
            Self::Real(v) => {
                // Gọn: bỏ số 0 thừa, tối đa 6 chữ số thập phân.
                let s = format!("{v:.6}");
                let s = s.trim_end_matches('0').trim_end_matches('.');
                f.write_str(if s.is_empty() || s == "-" { "0" } else { s })
            }
            Self::Integer(v) => write!(f, "{v}"),
            Self::Bool(b) => f.write_str(if *b { "Có" } else { "Không" }),
            Self::List(items) => {
                for (i, it) in items.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "{it}")?;
                }
                Ok(())
            }
            Self::Null => f.write_str("—"),
        }
    }
}

/// Toàn bộ dữ liệu ngữ nghĩa của một file IFC.
#[derive(Debug, Clone, Default, Serialize)]
pub struct IfcModel {
    /// `FILE_SCHEMA` (ví dụ `IFC2X3`, `IFC4`).
    pub schema: String,
    pub elements: Vec<Element>,
    pub property_sets: Vec<PropertySet>,
    /// Gốc cây: thường là `IfcProject`, cộng các phần tử "mồ côi" có geometry.
    pub roots: Vec<ElementIndex>,
    /// Các tầng, sắp theo cao độ tăng dần.
    pub storeys: Vec<ElementIndex>,
    /// Các lớp IFC có geometry, kèm số lượng (để lọc theo loại).
    pub type_counts: Vec<(String, u32)>,
    #[serde(skip)]
    pub id_to_index: FxHashMap<u32, ElementIndex>,
}

impl IfcModel {
    pub fn element(&self, index: ElementIndex) -> &Element {
        &self.elements[index as usize]
    }

    pub fn by_express_id(&self, id: u32) -> Option<ElementIndex> {
        self.id_to_index.get(&id).copied()
    }

    pub fn project_name(&self) -> Option<&str> {
        self.elements
            .iter()
            .find(|e| e.ifc_type == "IfcProject")
            .and_then(|e| e.name.as_deref())
    }

    /// Các Property Set của một phần tử.
    pub fn property_sets_of(&self, index: ElementIndex) -> impl Iterator<Item = &PropertySet> {
        self.element(index).property_sets.iter().map(|&i| &self.property_sets[i as usize])
    }

    /// Duyệt cây con (gồm chính nó), theo thứ tự trước.
    pub fn descendants(&self, index: ElementIndex) -> Vec<ElementIndex> {
        let mut out = Vec::new();
        let mut stack = vec![index];
        while let Some(i) = stack.pop() {
            out.push(i);
            stack.extend(self.element(i).children.iter().rev());
        }
        out
    }
}
