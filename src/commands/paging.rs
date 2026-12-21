//! Bounded Work reads. Cursors use a stable keyset, with a filter check to catch accidental reuse.
use super::ctx::Ctx;
use crate::{
    cli::{
        args::read::PageArgs,
        output::{
            outcome::Outcome,
            rows::{self, List, Page},
        },
    },
    domain::id::RecordId,
    error::SillokError as Error,
    storage::sqlite::reads::RecordFilter,
};
use serde::Serialize;

/// Bind continuations to the resolved date and filters, never to the requested size.
pub(super) struct Window {
    pub size: usize,
    pub before: Option<(i64, RecordId)>,
    prefix: String,
}

impl Window {
    /// Invocation also crosses IPC, so validate bounds independently of clap.
    pub fn from(args: PageArgs, filter: impl Serialize) -> Result<Option<Self>, Error> {
        let size = match args.page_size {
            Some(size @ 1..=128) => usize::from(size),
            None if args.cursor.is_none() => return Ok(None),
            _ => {
                return Err(Error::invalid(
                    "invalid_page_size",
                    "expected --page-size between 1 and 128",
                ));
            }
        };
        let bytes = match serde_json::to_vec(&filter) {
            Ok(bytes) => bytes,
            Err(error) => return Err(error.into()),
        };
        let digest = blake3::hash(&bytes).to_hex();
        let prefix = format!("v1.{}.", &digest[..16]);
        let before = match args.cursor {
            Some(value) => match parse(&value, &prefix) {
                Some(key) => Some(key),
                None => {
                    return Err(Error::invalid(
                        "invalid_cursor",
                        "use next_cursor with the original command, filters and date",
                    ));
                }
            },
            None => None,
        };
        Ok(Some(Self {
            size,
            before,
            prefix,
        }))
    }

    /// The boundary points to the last match returned, excluding any context-only parents.
    pub fn page(&self, key: Option<(i64, RecordId)>) -> Page {
        Page {
            size: self.size,
            next_cursor: key.map(|(at, id)| format!("{}{at}.{id}", self.prefix)),
        }
    }
}

/// No cursor text reaches a SQL statement. Accept only the canonical output format.
fn parse(raw: &str, prefix: &str) -> Option<(i64, RecordId)> {
    let (instant, item) = match raw.strip_prefix(prefix).and_then(|s| s.split_once('.')) {
        Some((instant, item)) if instant.len() <= 20 && item.len() == 36 => (instant, item),
        _ => return None,
    };
    match (instant.parse::<i64>(), RecordId::parse(item)) {
        (Ok(at), Ok(id)) if at.to_string() == instant && id.to_string() == item => Some((at, id)),
        _ => None,
    }
}

/// Fetch at most one lookahead record. Keep oldest-first order within each page.
pub(super) fn list(
    ctx: &mut Ctx,
    command: &'static str,
    title: &str,
    mut filter: RecordFilter,
    args: PageArgs,
) -> Result<Outcome, Error> {
    let window = match Window::from(args, (command, &filter)) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    if let Some(page) = &window {
        filter.before = page.before;
        filter.limit = page.size + 1;
    }
    let records = match ctx.open() {
        Ok(Some(store)) => match store.query(&filter) {
            Ok(value) => value,
            Err(error) => return Err(error),
        },
        Ok(None) => Vec::new(),
        Err(error) => return Err(error),
    };
    let mut visible = records.as_slice();
    let page = window.map(|window| {
        let mut boundary = None;
        if visible.len() > window.size {
            visible = &visible[1..];
            boundary = visible
                .first()
                .map(|record| (record.created_at.as_millis(), record.id));
        }
        window.page(boundary)
    });
    rows::result(
        command,
        ctx.mode,
        std::mem::take(&mut ctx.warnings),
        &rows::Rows {
            records: List(visible, ctx.full),
            page: page.as_ref(),
        },
        || {
            let out = crate::cli::human::records::list(title, visible, &ctx.zone);
            match page.as_ref() {
                Some(value) => value.footer(out),
                None => out,
            }
        },
    )
}
