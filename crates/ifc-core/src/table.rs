//! Bảng thuộc tính: mỗi dòng một phần tử, mỗi cột một thuộc tính do người dùng chọn.
//!
//! Dùng để xuất Excel (`xlsx`), hoặc bất kỳ định dạng bảng nào khác.

use std::collections::{BTreeMap, BTreeSet};

use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

use crate::model::{ElementIndex, IfcModel, PropertyValue};

/// Thuộc tính cơ bản của phần tử (không nằm trong Pset).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Attribute {
    GlobalId,
    ExpressId,
    IfcType,
    Name,
    Description,
    ObjectType,
    Tag,
    TypeName,
    Storey,
}

impl Attribute {
    pub const ALL: [Attribute; 9] = [
        Attribute::GlobalId,
        Attribute::ExpressId,
        Attribute::IfcType,
        Attribute::Name,
        Attribute::Description,
        Attribute::ObjectType,
        Attribute::Tag,
        Attribute::TypeName,
        Attribute::Storey,
    ];

    /// Các cột chọn sẵn khi mở hộp thoại lần đầu.
    pub const DEFAULT: [Attribute; 5] =
        [Attribute::GlobalId, Attribute::IfcType, Attribute::Name, Attribute::Storey, Attribute::TypeName];

    pub fn label(self) -> &'static str {
        match self {
            Attribute::GlobalId => "GlobalId",
            Attribute::ExpressId => "Express ID",
            Attribute::IfcType => "Loại IFC",
            Attribute::Name => "Tên",
            Attribute::Description => "Mô tả",
            Attribute::ObjectType => "ObjectType",
            Attribute::Tag => "Tag",
            Attribute::TypeName => "Type",
            Attribute::Storey => "Tầng",
        }
    }
}

/// Một cột của bảng.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Column {
    Attr(Attribute),
    /// Thuộc tính `name` trong Pset/Qto tên `pset`.
    Prop { pset: String, name: String },
}

impl Column {
    pub fn header(&self) -> String {
        match self {
            Column::Attr(a) => a.label().to_owned(),
            Column::Prop { pset, name } => format!("{pset}.{name}"),
        }
    }
}

/// Giá trị một ô.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Empty,
    Text(String),
    Number(f64),
    Bool(bool),
}

/// Danh mục Pset → tên thuộc tính → số phần tử có thuộc tính đó, trong tập `indices`.
pub fn property_catalog(model: &IfcModel, indices: &[ElementIndex]) -> BTreeMap<String, BTreeMap<String, u32>> {
    let mut out: BTreeMap<String, BTreeMap<String, u32>> = BTreeMap::new();
    let mut seen: BTreeSet<(&str, &str)> = BTreeSet::new();
    for &i in indices {
        seen.clear();
        for ps in model.property_sets_of(i) {
            for p in &ps.properties {
                if seen.insert((ps.name.as_str(), p.name.as_str())) {
                    *out.entry(ps.name.clone()).or_default().entry(p.name.clone()).or_insert(0) += 1;
                }
            }
        }
    }
    out
}

/// Dựng bảng: dòng đầu là tiêu đề, mỗi dòng sau là một phần tử.
pub fn build_rows(model: &IfcModel, indices: &[ElementIndex], columns: &[Column]) -> Vec<Vec<Cell>> {
    let wanted: FxHashMap<(&str, &str), usize> = columns
        .iter()
        .enumerate()
        .filter_map(|(c, col)| match col {
            Column::Prop { pset, name } => Some(((pset.as_str(), name.as_str()), c)),
            Column::Attr(_) => None,
        })
        .collect();

    let mut rows = Vec::with_capacity(indices.len());
    for &i in indices {
        let mut row = vec![Cell::Empty; columns.len()];
        for (c, col) in columns.iter().enumerate() {
            if let Column::Attr(a) = col {
                row[c] = attribute_cell(model, i, *a);
            }
        }
        if !wanted.is_empty() {
            // Pset của phần tử được duyệt trước Pset kế thừa từ Type → giá trị của phần tử được ưu tiên.
            let mut psets: Vec<_> = model.property_sets_of(i).collect();
            psets.sort_by_key(|p| p.from_type);
            for ps in psets {
                for p in &ps.properties {
                    if let Some(&c) = wanted.get(&(ps.name.as_str(), p.name.as_str())) {
                        if row[c] == Cell::Empty {
                            row[c] = value_cell(&p.value);
                        }
                    }
                }
            }
        }
        rows.push(row);
    }
    rows
}

fn opt_text(v: &Option<String>) -> Cell {
    match v {
        Some(s) if !s.is_empty() => Cell::Text(s.clone()),
        _ => Cell::Empty,
    }
}

fn attribute_cell(model: &IfcModel, i: ElementIndex, a: Attribute) -> Cell {
    let e = model.element(i);
    match a {
        Attribute::GlobalId => Cell::Text(e.global_id.clone()),
        Attribute::ExpressId => Cell::Number(e.express_id as f64),
        Attribute::IfcType => Cell::Text(e.ifc_type.clone()),
        Attribute::Name => opt_text(&e.name),
        Attribute::Description => opt_text(&e.description),
        Attribute::ObjectType => opt_text(&e.object_type),
        Attribute::Tag => opt_text(&e.tag),
        Attribute::TypeName => e.type_object.as_ref().map(|t| opt_text(&t.name)).unwrap_or(Cell::Empty),
        Attribute::Storey => e.storey.map(|s| Cell::Text(model.element(s).label())).unwrap_or(Cell::Empty),
    }
}

fn value_cell(v: &PropertyValue) -> Cell {
    match v {
        PropertyValue::Text(s) if s.is_empty() => Cell::Empty,
        PropertyValue::Text(s) => Cell::Text(s.clone()),
        PropertyValue::Real(x) if x.is_finite() => Cell::Number(*x),
        PropertyValue::Real(_) => Cell::Empty,
        PropertyValue::Integer(x) => Cell::Number(*x as f64),
        PropertyValue::Bool(b) => Cell::Bool(*b),
        PropertyValue::List(_) => Cell::Text(v.to_string()),
        PropertyValue::Null => Cell::Empty,
    }
}

/// Xuất bảng ra file Excel (.xlsx): tiêu đề in đậm, cố định dòng đầu, có bộ lọc.
#[cfg(feature = "xlsx")]
pub fn to_xlsx(
    model: &IfcModel,
    indices: &[ElementIndex],
    columns: &[Column],
    sheet_name: &str,
) -> Result<Vec<u8>, rust_xlsxwriter::XlsxError> {
    to_xlsx_with(model, indices, columns, sheet_name, Column::header)
}

/// Như [`to_xlsx`] nhưng tự đặt tên cột (ví dụ tên cột đã dịch).
#[cfg(feature = "xlsx")]
pub fn to_xlsx_with(
    model: &IfcModel,
    indices: &[ElementIndex],
    columns: &[Column],
    sheet_name: &str,
    header_of: impl Fn(&Column) -> String,
) -> Result<Vec<u8>, rust_xlsxwriter::XlsxError> {
    use rust_xlsxwriter::{Format, Workbook};

    let rows = build_rows(model, indices, columns);
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    // Tên sheet: tối đa 31 ký tự, không chứa []:*?/\
    let clean: String = sheet_name.chars().filter(|c| !"[]:*?/\\".contains(*c)).take(31).collect();
    if !clean.trim().is_empty() {
        ws.set_name(clean.trim())?;
    }

    let header = Format::new().set_bold().set_background_color("#DDE5F0").set_border_bottom(rust_xlsxwriter::FormatBorder::Thin);
    let headers: Vec<String> = columns.iter().map(header_of).collect();
    let mut widths: Vec<usize> = headers.iter().map(|h| h.chars().count()).collect();
    for (c, h) in headers.iter().enumerate() {
        ws.write_with_format(0, c as u16, h.as_str(), &header)?;
    }
    for (r, row) in rows.iter().enumerate() {
        let r = r as u32 + 1;
        for (c, cell) in row.iter().enumerate() {
            let cu = c as u16;
            match cell {
                Cell::Empty => {}
                Cell::Text(s) => {
                    ws.write(r, cu, s.as_str())?;
                    widths[c] = widths[c].max(s.chars().count());
                }
                Cell::Number(x) => {
                    ws.write(r, cu, *x)?;
                    widths[c] = widths[c].max(10);
                }
                Cell::Bool(b) => {
                    ws.write(r, cu, *b)?;
                }
            }
        }
    }
    for (c, w) in widths.iter().enumerate() {
        ws.set_column_width(c as u16, (*w as f64 + 2.0).clamp(8.0, 60.0))?;
    }
    if !columns.is_empty() {
        ws.set_freeze_panes(1, 0)?;
        ws.autofilter(0, 0, rows.len() as u32, columns.len() as u16 - 1)?;
    }
    wb.save_to_buffer()
}

/// Một sheet của file Excel nhiều sheet.
pub struct Sheet {
    pub name: String,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
    /// Dòng cuối là dòng tổng (in đậm, không nằm trong bộ lọc).
    pub total_row: bool,
}

/// Ghi nhiều sheet ra `.xlsx`: tiêu đề in đậm, cố định khi cuộn, có bộ lọc; số làm tròn 3 chữ số.
#[cfg(feature = "xlsx")]
pub fn sheets_to_xlsx(sheets: &[Sheet]) -> Result<Vec<u8>, rust_xlsxwriter::XlsxError> {
    use rust_xlsxwriter::{Format, Workbook};

    let mut wb = Workbook::new();
    let header = Format::new().set_bold().set_background_color("#DDE5F0").set_border_bottom(rust_xlsxwriter::FormatBorder::Thin);
    let num = Format::new().set_num_format("#,##0.000");
    let bold = Format::new().set_bold().set_border_top(rust_xlsxwriter::FormatBorder::Thin);
    let bold_num = Format::new().set_bold().set_num_format("#,##0.000").set_border_top(rust_xlsxwriter::FormatBorder::Thin);
    for sheet in sheets {
        let ws = wb.add_worksheet();
        let clean: String = sheet.name.chars().filter(|c| !"[]:*?/\\".contains(*c)).take(31).collect();
        if !clean.trim().is_empty() {
            ws.set_name(clean.trim())?;
        }
        let mut widths: Vec<usize> = sheet.headers.iter().map(|h| h.chars().count()).collect();
        for (c, h) in sheet.headers.iter().enumerate() {
            ws.write_with_format(0, c as u16, h.as_str(), &header)?;
        }
        let last = sheet.rows.len().saturating_sub(1);
        for (r, row) in sheet.rows.iter().enumerate() {
            let is_total = sheet.total_row && r == last;
            let rr = r as u32 + 1;
            for (c, cell) in row.iter().enumerate() {
                let cu = c as u16;
                match cell {
                    Cell::Empty => {}
                    Cell::Text(s) => {
                        if is_total { ws.write_with_format(rr, cu, s.as_str(), &bold)?; } else { ws.write(rr, cu, s.as_str())?; }
                        if let Some(w) = widths.get_mut(c) {
                            *w = (*w).max(s.chars().count());
                        }
                    }
                    Cell::Number(x) => {
                        ws.write_with_format(rr, cu, *x, if is_total { &bold_num } else { &num })?;
                        if let Some(w) = widths.get_mut(c) {
                            *w = (*w).max(12);
                        }
                    }
                    Cell::Bool(b) => {
                        ws.write(rr, cu, *b)?;
                    }
                }
            }
        }
        for (c, w) in widths.iter().enumerate() {
            ws.set_column_width(c as u16, (*w as f64 + 2.0).clamp(8.0, 60.0))?;
        }
        if !sheet.headers.is_empty() {
            ws.set_freeze_panes(1, 0)?;
            let n = if sheet.total_row { sheet.rows.len().saturating_sub(1) } else { sheet.rows.len() };
            ws.autofilter(0, 0, n as u32, sheet.headers.len() as u16 - 1)?;
        }
    }
    wb.save_to_buffer()
}
