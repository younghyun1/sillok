//! Capture cheap typed fields on the caller and encode UTC and JSON on the writer.

use crate::{Role, fields::Fields};
use jiff::Timestamp;
use serde::Serialize;
use std::sync::atomic::{AtomicU64, Ordering};
use tracing::{Event, Subscriber};
use tracing_subscriber::{layer::Context, registry::LookupSpan};

static THREADS: AtomicU64 = AtomicU64::new(1);
thread_local! {
    static THREAD: u64 = THREADS.fetch_add(1, Ordering::Relaxed);
}

/// Never pass fields from a driver, protocol library or other dependency to the visitor.
fn first_party(target: &str) -> bool {
    let root = match target.split("::").next() {
        Some(value) => value,
        None => return false,
    };
    matches!(
        root,
        "sillok"
            | "sillok_relay"
            | "sillok_helper"
            | "sillok_desktop"
            | "sillok_lab"
            | "sillok_replica"
            | "sillok_mobile"
            | "sillok_link"
            | "sillok_core"
            | "sillok_wire"
            | "sillok_logging"
            | "sillok_update"
            | "sillok_pack"
            | "sillok_backup"
    )
}

#[derive(Serialize)]
pub(crate) struct Record {
    timestamp: Timestamp,
    component: Role,
    level: &'static str,
    target: &'static str,
    thread_id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    span: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    span_id: Option<u64>,
    #[serde(flatten)]
    fields: Fields,
    #[serde(skip)]
    pub(crate) generation: u64,
}

impl Record {
    /// Packet allocation is confined to setup for background writers.
    pub(crate) fn new(component: Role) -> Self {
        Self {
            timestamp: Timestamp::UNIX_EPOCH,
            component,
            level: "",
            target: "",
            thread_id: 0,
            span: None,
            span_id: None,
            fields: Fields::default(),
            generation: 0,
        }
    }

    /// Capture the emitting thread and innermost span, never span fields or the caller's data.
    pub(crate) fn capture<S>(
        &mut self,
        event: &Event<'_>,
        ctx: Context<'_, S>,
        generation: u64,
    ) -> bool
    where
        S: Subscriber + for<'a> LookupSpan<'a>,
    {
        self.generation = generation;
        self.timestamp = Timestamp::now();
        self.thread_id = THREAD.with(|id| *id);
        let meta = event.metadata();
        self.level = meta.level().as_str();
        self.target = meta.target();
        let span = ctx
            .event_span(event)
            .filter(|s| first_party(s.metadata().target()));
        self.span = span.as_ref().map(|s| s.name());
        self.span_id = span.map(|s| s.id().into_u64());
        self.fields.reset(
            self.component == Role::Lab && self.target.split("::").next() == Some("sillok_lab"),
        );
        if first_party(self.target) {
            event.record(&mut self.fields);
        }
        self.fields.valid()
    }
}

/// Bound even worst-case JSON escaping. Failed encodes never commit a partial line.
pub(crate) const LINE: usize = 4096;

/// Return only the bytes of a complete, newline-delimited JSON document.
pub(crate) fn encode<'a>(out: &'a mut [u8], value: &impl Serialize) -> Option<&'a [u8]> {
    let mut rest = out.get_mut(..LINE - 1);
    let remaining = match &mut rest {
        Some(cursor) => match serde_json::to_writer(&mut *cursor, value) {
            Ok(()) => cursor.len(),
            Err(_) => return None,
        },
        None => return None,
    };
    let used = LINE - 1 - remaining;
    match out.get_mut(used) {
        Some(c) => *c = b'\n',
        None => return None,
    }
    out.get(..=used)
}
