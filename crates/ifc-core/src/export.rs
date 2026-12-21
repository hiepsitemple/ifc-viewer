//! Xuất dữ liệu ra JSON (để tích hợp công cụ khác).

use serde::Serialize;

use crate::model::{ElementIndex, IfcModel, PropertySet};

#[derive(Serialize)]
struct ElementJson<'a> {
    express_id: u32,
    global_id: &'a str,
    ifc_type: &'a str,
    name: Option<&'a str>,
    storey: Option<&'a str>,
    type_name: Option<&'a str>,
    property_sets: Vec<&'a PropertySet>,
}

#[derive(Serialize)]
struct ModelJson<'a> {
    schema: &'a str,
    project: Option<&'a str>,
    elements: Vec<ElementJson<'a>>,
}

/// Xuất các phần tử (kèm Pset) thành JSON. `only`: chỉ xuất các phần tử này; `None` = tất cả.
pub fn to_json(model: &IfcModel, only: Option<&[ElementIndex]>, pretty: bool) -> serde_json::Result<String> {
    let all: Vec<ElementIndex>;
    let indices = match only {
        Some(i) => i,
        None => {
            all = (0..model.elements.len() as u32).collect();
            &all
        }
    };
    let elements = indices
        .iter()
        .map(|&i| {
            let e = model.element(i);
            ElementJson {
                express_id: e.express_id,
                global_id: &e.global_id,
                ifc_type: &e.ifc_type,
                name: e.name.as_deref(),
                storey: e.storey.and_then(|s| model.element(s).name.as_deref()),
                type_name: e.type_object.as_ref().and_then(|t| t.name.as_deref()),
                property_sets: model.property_sets_of(i).collect(),
            }
        })
        .collect();
    let doc = ModelJson { schema: &model.schema, project: model.project_name(), elements };
    if pretty {
        serde_json::to_string_pretty(&doc)
    } else {
        serde_json::to_string(&doc)
    }
}
