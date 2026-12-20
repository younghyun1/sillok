//! Closed diagnostic vocabulary. Unknown fields are discarded before formatting.

use arrayvec::{ArrayString, ArrayVec};
use serde::{Serialize, Serializer, ser::SerializeMap};
use std::fmt::{self, Write};
use tracing::field::{Field, Visit};

/// Text lives in one fixed buffer per record, including the event message.
enum Value {
    Signed(i64),
    Unsigned(u64),
    Float(f64),
    Flag(bool),
    Text(u16, u16),
}

#[derive(Default)]
pub(crate) struct Fields {
    items: ArrayVec<(&'static str, Value), 12>,
    text: ArrayString<512>,
    lab: bool,
    overflow: bool,
}

impl Fields {
    /// Discard previous field descriptors before returning a packet to circulation.
    pub(crate) fn reset(&mut self, lab: bool) {
        self.items.clear();
        self.text.clear();
        self.lab = lab;
        self.overflow = false;
    }

    /// Reject the entire event when it cannot be represented exactly.
    pub(crate) fn valid(&self) -> bool {
        !self.overflow
    }

    /// Accept lab error chains only from the disposable fixture executable.
    fn accepts(&self, name: &str) -> bool {
        matches!(
            name,
            "message"
                | "code"
                | "env_key"
                | "kind"
                | "count"
                | "events"
                | "through"
                | "method"
                | "route"
                | "status"
                | "elapsed_us"
                | "retryable"
                | "operation"
                | "mode"
                | "apns"
                | "fcm"
                | "web"
                | "server"
                | "transport"
                | "provider"
                | "sample"
                | "capacity"
                | "batches"
                | "dropped"
                | "failed"
                | "listen"
                | "snapshot_id"
                | "snapshot_changed"
                | "snapshot_blocks"
                | "snapshot_reused"
                | "snapshot_bytes"
                | "snapshot_time"
        ) || (self.lab && name == "error")
    }

    /// Exclude collisions with the record header and cap the number of fields.
    fn add(&mut self, field: &Field, value: Value) {
        if self.accepts(field.name()) && self.items.try_push((field.name(), value)).is_err() {
            self.overflow = true;
        }
    }

    /// Both offsets delimit complete UTF-8 strings and fit in the 512-byte packet.
    fn string(&mut self, field: &Field, value: fmt::Arguments<'_>) {
        if !self.accepts(field.name()) || self.overflow {
            return;
        }
        let start = self.text.len() as u16;
        match self.text.write_fmt(value) {
            Ok(()) => self.add(field, Value::Text(start, self.text.len() as u16)),
            Err(_) => self.overflow = true,
        }
    }
}

impl Visit for Fields {
    fn record_i64(&mut self, field: &Field, value: i64) {
        self.add(field, Value::Signed(value));
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.add(field, Value::Unsigned(value));
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.add(field, Value::Flag(value));
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        if value.is_finite() {
            self.add(field, Value::Float(value));
        } else if self.accepts(field.name()) {
            self.overflow = true;
        }
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.string(field, format_args!("{value}"));
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.string(field, format_args!("{value:?}"));
    }
}

impl Serialize for Fields {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = match serializer.serialize_map(Some(self.items.len())) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        for (name, value) in &self.items {
            let result = match *value {
                Value::Signed(v) => map.serialize_entry(name, &v),
                Value::Unsigned(v) => map.serialize_entry(name, &v),
                Value::Float(v) => map.serialize_entry(name, &v),
                Value::Flag(v) => map.serialize_entry(name, &v),
                Value::Text(start, end) => {
                    map.serialize_entry(name, &self.text[start as usize..end as usize])
                }
            };
            match result {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
        map.end()
    }
}
