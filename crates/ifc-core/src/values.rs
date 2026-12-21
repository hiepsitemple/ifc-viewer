//! Chuyển giá trị STEP (`AttributeValue`) sang [`PropertyValue`].

use ifc_lite_core::{AttributeValue, DecodedEntity};

use crate::model::PropertyValue;

pub fn text(e: &DecodedEntity, i: usize) -> Option<String> {
    e.get(i).and_then(as_text)
}

fn as_text(v: &AttributeValue) -> Option<String> {
    match v {
        AttributeValue::String(s) => Some(s.clone()),
        AttributeValue::Enum(s) => Some(s.clone()),
        AttributeValue::Typed { value, .. } => as_text(value),
        _ => None,
    }
    .filter(|s| !s.is_empty())
}

pub fn real(e: &DecodedEntity, i: usize) -> Option<f64> {
    e.get(i).and_then(|v| v.as_float())
}

pub fn refs(e: &DecodedEntity, i: usize) -> Vec<u32> {
    match e.get(i) {
        Some(AttributeValue::EntityRef(id)) => vec![*id],
        Some(AttributeValue::List(items)) => items.iter().filter_map(|v| v.as_entity_ref()).collect(),
        _ => Vec::new(),
    }
}

/// Giá trị IFC có kiểu (`IFCLABEL('abc')`, `IFCBOOLEAN(.T.)`, `IFCLENGTHMEASURE(3.)`...).
pub fn to_property_value(v: &AttributeValue) -> PropertyValue {
    match v {
        AttributeValue::String(s) => PropertyValue::Text(s.clone()),
        AttributeValue::Integer(i) => PropertyValue::Integer(*i),
        AttributeValue::Float(f) => PropertyValue::Real(*f),
        AttributeValue::Enum(s) => match s.to_ascii_uppercase().as_str() {
            "T" | "TRUE" => PropertyValue::Bool(true),
            "F" | "FALSE" => PropertyValue::Bool(false),
            "U" | "UNKNOWN" => PropertyValue::Null,
            _ => PropertyValue::Text(s.clone()),
        },
        AttributeValue::Typed { value, .. } => to_property_value(value),
        AttributeValue::List(items) => PropertyValue::List(items.iter().map(to_property_value).collect()),
        AttributeValue::Binary(s) => PropertyValue::Text(s.clone()),
        AttributeValue::EntityRef(id) => PropertyValue::Text(format!("#{id}")),
        AttributeValue::Null | AttributeValue::Derived => PropertyValue::Null,
    }
}
