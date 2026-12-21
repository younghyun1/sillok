//! Fetch short parent labels directly, independently of the active list, saved view and schedule.
use super::{archive, profile::Vault, search, selection::id};
use crate::error::SillokError as Error;
use rusqlite::{OptionalExtension, Row, params, params_from_iter, types::Value};
use serde::{Deserialize, Serialize};
use sillok_core::{Error as Domain, paging::Pagination};
use uuid::Uuid;

const PER_PAGE: usize = 6;

/// The archive is checked on every call, including reads for an existing parent label.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lookup {
    pub archive: Uuid,
    pub chosen: Option<Uuid>,
    pub exclude: Vec<Uuid>,
    pub text: String,
    pub completed: bool,
    /// A task may also be placed under a known task ID in a nested list.
    #[serde(default)]
    pub exact_task: bool,
    pub after: Option<After>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u32>,
}

/// Keep 64-bit millisecond ordering and a unique tiebreaker for bulk imports.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct After {
    pub updated: i64,
    pub item: Uuid,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Label {
    pub id: Uuid,
    pub title: String,
    pub completed: bool,
}

#[derive(Default, Debug, Serialize, Deserialize)]
pub struct Matches {
    pub selected: Option<Label>,
    pub items: Vec<Label>,
    pub next: Option<After>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pagination: Option<Pagination>,
}

fn label(row: &Row<'_>) -> rusqlite::Result<Label> {
    let (id, title, completed) = match <(Uuid, String, bool)>::try_from(row) {
        Ok(values) => values,
        Err(e) => return Err(e),
    };
    Ok(Label {
        id,
        title,
        completed,
    })
}

const FIELDS: &str = "SELECT item_id,substr(item_title,1,140),item_status='completed'";
const CHOSEN: &str = "SELECT item_id,substr(item_title,1,140),item_status='completed' FROM item
    WHERE item_archive_id=?1 AND item_id=?2 AND item_reason IS NULL";

impl Lookup {
    /// A literal title or exact UUID is matched before the lookahead. Never page through unrelated tasks.
    fn query(&self) -> (String, Vec<Value>) {
        let mut sql = String::from(" FROM item WHERE item_archive_id=? AND item_reason IS NULL");
        let mut values = vec![id(self.archive)];
        let term = self.text.trim();
        match Uuid::parse_str(term) {
            Ok(key) => {
                sql.push_str(" AND item_id=?");
                values.push(id(key));
                if !self.exact_task {
                    sql.push_str(" AND item_kind='objective'");
                }
            }
            Err(_) => {
                sql.push_str(" AND item_kind='objective'");
                if !term.is_empty() {
                    let fold = if term.is_ascii() {
                        "lower"
                    } else {
                        "sillok_lower"
                    };
                    sql.push_str(&format!(" AND instr({fold}(item_title),?)>0"));
                    values.push(search::normalize(term).into());
                }
            }
        }
        if !self.completed {
            sql.push_str(" AND item_status<>'completed'");
        }
        if !self.exclude.is_empty() {
            // Descendants would introduce a cycle. UNION terminates even on a damaged older tree.
            sql.push_str(
                " AND item_id NOT IN (WITH RECURSIVE blocked(node) AS (
                SELECT item_id FROM item WHERE item_archive_id=?1 AND item_id IN (",
            );
            for (index, excluded) in self.exclude.iter().enumerate() {
                if index != 0 {
                    sql.push(',');
                }
                sql.push('?');
                values.push(id(*excluded));
            }
            sql.push_str(
                ") UNION SELECT i.item_id FROM item i JOIN blocked ON i.item_parent_id=node
                WHERE i.item_archive_id=?1) SELECT node FROM blocked)",
            );
        }
        if let Some(after) = self.after {
            sql.push_str(" AND item_updated_ms<=? AND (item_updated_ms<? OR item_id>?)");
            values.extend([after.updated.into(), after.updated.into(), id(after.item)]);
        }
        (sql, values)
    }
}

impl Vault {
    /// The current parent may be completed, outside the filter, or a task from a nested Work tree.
    pub fn parents(&self, input: &Lookup) -> Result<Matches, Error> {
        if input.text.len() > 512 || input.text.contains('\0') || input.exclude.len() > 128 {
            return Err(Domain::Limit.into());
        }
        match archive::access(&self.conn, input.archive, self.account) {
            Ok(_) => {}
            Err(e) => return Err(e),
        }
        let selected = match input.chosen {
            Some(item) => match self
                .conn
                .query_row(CHOSEN, params![input.archive, item], label)
                .optional()
            {
                Ok(value) => value,
                Err(e) => return Err(e.into()),
            },
            None => None,
        };
        let (filter, mut args) = input.query();
        let pagination = match input.number {
            Some(0) => return Err(Domain::Invalid("parent page").into()),
            Some(_) if input.after.is_some() => return Err(Domain::Invalid("parent cursor").into()),
            Some(number) => {
                let mut count = match self
                    .conn
                    .prepare_cached(&format!("SELECT count(*){filter}"))
                {
                    Ok(value) => value,
                    Err(error) => return Err(error.into()),
                };
                match count.query_row(params_from_iter(&args), |r| r.get(0)) {
                    Ok(total) => Some(Pagination::new(total, PER_PAGE as u16, number)),
                    Err(error) => return Err(error.into()),
                }
            }
            None => None,
        };
        let offset = match pagination {
            Some(position) => i64::from(position.number - 1) * PER_PAGE as i64,
            None => 0,
        };
        let sql = format!(
            "{FIELDS},item_updated_ms{filter} ORDER BY item_updated_ms DESC,item_id LIMIT ? OFFSET ?"
        );
        args.extend([((PER_PAGE + 1) as i64).into(), offset.into()]);
        let mut statement = match self.conn.prepare_cached(&sql) {
            Ok(stmt) => stmt,
            Err(e) => return Err(e.into()),
        };
        let mut rows = match statement.query(params_from_iter(&args)) {
            Ok(v) => v,
            Err(e) => return Err(e.into()),
        };
        let mut items = Vec::with_capacity(PER_PAGE);
        let mut after = None;
        loop {
            let row = match rows.next() {
                Ok(Some(r)) => r,
                Ok(None) => {
                    return Ok(Matches {
                        pagination,
                        selected,
                        items,
                        next: None,
                    });
                }
                Err(e) => return Err(e.into()),
            };
            if items.len() == PER_PAGE {
                return Ok(Matches {
                    pagination,
                    selected,
                    items,
                    next: after,
                });
            }
            let (id, title, completed, updated) = match <(Uuid, String, bool, i64)>::try_from(row) {
                Ok(value) => value,
                Err(e) => return Err(e.into()),
            };
            after = Some(After { updated, item: id });
            items.push(Label {
                id,
                title,
                completed,
            });
        }
    }
}
