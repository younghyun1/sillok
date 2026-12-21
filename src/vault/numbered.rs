//! Resolve a page number against the authorized projection, then use the ordinary keyset read.
//! A jump reads one boundary key. It never constructs a list of every preceding task.
use super::{
    agenda, journal,
    profile::Vault,
    range,
    report::Span,
    selection::{Projection, Selection},
    visible,
};
use crate::error::SillokError as Error;
use jiff::Timestamp;
use rusqlite::params_from_iter;
use sillok_core::{
    Error as Domain,
    client::{Cursor, Pane, Query, Ref},
    paging::Pagination,
};

/// Only the scheduled prefix has visibility rules that require evaluating the local calendar.
/// Keep two boundaries in memory so a deleted last page can be clamped in the same read.
#[derive(Default)]
struct Prefix {
    count: u32,
    requested: Option<Cursor>,
    last: Option<Cursor>,
    end: Option<Cursor>,
    refresh: Option<i64>,
}

fn scheduled(
    vault: &Vault,
    query: &Query,
    span: &Span,
    now: Timestamp,
    number: u32,
) -> Result<Prefix, Error> {
    let mut prefix = Prefix::default();
    let size = query.limit.max(16);
    loop {
        // Scheduled rows are always independent roots. A calendar prefix does not need
        // the recursive ordinary-task projection, even when the list is a tree.
        let mut source = match Selection::filters(
            &vault.conn,
            query,
            vault.account,
            vault.personal,
            " FROM item",
            Projection::Cards,
        ) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        source.sql.push_str(" AND item_status<>'completed'");
        source.sql.push_str(" AND item_lane=0");
        match source.order(query.pane, prefix.end, size + 1) {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
        let (mut batch, more) = match vault.load_cards(source, size) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if batch.is_empty() {
            return Ok(prefix);
        }
        let rules = match range::fetch(&vault.conn, &batch, span, vault.account) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        let events = match agenda::build(&mut batch, rules, query.pane, span, now, vault.account) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        if let Some(at) = events.refresh_ms
            && prefix.refresh.is_none_or(|prior| at < prior)
        {
            prefix.refresh = Some(at);
        }
        for row in batch {
            if visible::visible(&row, query) {
                let limit = u32::from(query.limit);
                if prefix.count.is_multiple_of(limit) {
                    prefix.last = prefix.end;
                    if prefix.count / limit == number - 1 {
                        prefix.requested = prefix.end;
                    }
                }
                prefix.count = match prefix.count.checked_add(1) {
                    Some(value) => value,
                    None => return Err(Domain::Limit.into()),
                };
            }
            prefix.end = Some(visible::cursor(&row));
        }
        if more.is_none() {
            return Ok(prefix);
        }
    }
}

/// Use the same tie breakers for direct jumps as for sequential reads, including repeated
/// edits to the same task in the journal. The offset is bounded by the actual result count.
fn boundary(vault: &Vault, mut source: Selection, pane: Pane, skip: u32) -> Result<Cursor, Error> {
    let sql = if pane == Pane::Journal {
        format!("SELECT ledger_activity_ms,ledger_id,ledger_archive_id{}
            ORDER BY ledger_activity_ms DESC,ledger_id DESC,ledger_archive_id DESC LIMIT 1 OFFSET ?", source.sql)
    } else {
        match source.order(pane, None, 1) {
            Ok(()) => {}
            Err(error) => return Err(error),
        }
        format!(
            "SELECT {},item_updated_ms,item_archive_id,item_id{} OFFSET ?",
            source.lane(),
            source.sql
        )
    };
    source.args.push(i64::from(skip - 1).into());
    let mut stmt = match vault.conn.prepare_cached(&sql) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let result = stmt.query_row(params_from_iter(&source.args), |row| {
        if pane == Pane::Journal {
            <(_, _, _)>::try_from(row).map(|(at, operation, archive)| Cursor::Activity {
                at,
                operation,
                archive,
            })
        } else {
            <(_, _, _, _)>::try_from(row).map(|(lane, updated, archive, item)| Cursor::Item {
                lane,
                updated,
                key: Ref { archive, item },
            })
        }
    });
    match result {
        Ok(value) => Ok(value),
        Err(error) => Err(error.into()),
    }
}

pub(super) struct Position {
    pub info: Pagination,
    pub after: Option<Cursor>,
    pub refresh: Option<i64>,
}

/// Numbering is opt-in so cursor clients keep their one-row lookahead cost.
pub(super) fn seek(
    vault: &Vault,
    query: &Query,
    span: &Span,
    now: Timestamp,
    number: u32,
) -> Result<Position, Error> {
    if number == 0
        || query.after.is_some()
        || !(1..=128).contains(&query.limit)
        || query.text.len() > 512
    {
        return Err(Domain::Invalid("page number").into());
    }
    let source = match query.pane {
        Pane::Journal => journal::filtered(vault, query, span),
        _ => Selection::matching(
            &vault.conn,
            query,
            vault.account,
            vault.personal,
            Projection::Keys,
        ),
    };
    let mut source = match source {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let prefix = if matches!(query.pane, Pane::Today | Pane::Upcoming) {
        source.sql.push_str(" AND item_lane>0");
        match scheduled(vault, query, span, now, number) {
            Ok(value) => value,
            Err(error) => return Err(error),
        }
    } else {
        Prefix::default()
    };
    let mut count = match vault
        .conn
        .prepare_cached(&format!("SELECT count(*){}", source.sql))
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let ordinary = match count.query_row(params_from_iter(&source.args), |r| r.get::<_, u32>(0)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    drop(count);
    let Some(total) = prefix.count.checked_add(ordinary) else {
        return Err(Domain::Limit.into());
    };
    let info = Pagination::new(total, query.limit, number);
    let skip = (info.number - 1) * u32::from(query.limit);
    let after = if skip == 0 {
        None
    } else if skip < prefix.count {
        if info.number == number {
            prefix.requested
        } else {
            prefix.last
        }
    } else if skip == prefix.count {
        prefix.end
    } else {
        match boundary(vault, source, query.pane, skip - prefix.count) {
            Ok(value) => Some(value),
            Err(error) => return Err(error),
        }
    };
    Ok(Position {
        info,
        after,
        refresh: prefix.refresh,
    })
}
