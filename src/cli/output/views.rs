//! JSON shapes for individual records and small lists.
//!
//! Compact by design: absent optional fields are omitted and the work
//! context appears only with `--full`, because agents pay for every token.

use serde_json::{Value, json};

use crate::domain::record::Record;

/// Move prebuilt subtrees into the response. Passing a Value to json! would
/// serialize every label, subtree and activity array a second time.
pub fn object<const N: usize>(fields: [(&'static str, Value); N]) -> Value {
    let mut map = serde_json::Map::with_capacity(N);
    for (key, value) in fields {
        map.insert(key.to_owned(), value);
    }
    Value::Object(map)
}

/// One record.
pub fn record(record: &Record, full: bool) -> Value {
    let mut value = match serde_json::to_value(record) {
        Ok(value) => value,
        Err(_) => json!({ "id": record.id }),
    };
    if full && let Value::Object(map) = &mut value {
        match serde_json::to_value(&record.context) {
            Ok(context) => {
                map.insert("context".to_string(), context);
            }
            Err(_) => {}
        }
    }
    value
}

/// A list of records.
pub fn records(list: &[Record], full: bool) -> Value {
    Value::Array(list.iter().map(|item| record(item, full)).collect())
}
