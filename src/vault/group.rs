//! Archive-scoped category trees and saved views. Navigation is separate from authorization.

use crate::error::SillokError as Error;
use rusqlite::{Connection, OptionalExtension, params};
use sillok_core::{
    Error as Domain,
    task::{Change, Event},
    view::{Predicate, View},
};
use uuid::Uuid;

/// Change a group or filter after checking the observed revision.
pub(crate) fn apply(conn: &Connection, event: &Event, local: bool) -> Result<(), Error> {
    let archive = event.archive;
    let (id, base, query) = match &event.change {
        Change::Group { base, category } => (category.id, *base, GROUP),
        Change::Ungroup { base, category } => (*category, Some(*base), GROUP),
        Change::Filter { base, view } => (view.id, *base, FILTER),
        Change::Forget { base, view } => (*view, Some(*base), FILTER),
        _ => return Err(Domain::Invalid("category event").into()),
    };
    if id.is_nil() {
        return Err(Domain::Invalid("category identity").into());
    }
    let actual = match conn
        .query_row(query, params![archive, id], |r| r.get::<_, Uuid>(0))
        .optional()
    {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if base != actual {
        match super::lineage::choose(conn, event, actual, local) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    match &event.change {
        Change::Group { category, .. } => {
            match check_depth(conn, archive, id, category.parent) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            match conn.execute("INSERT INTO category VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
                ON CONFLICT(category_archive_id,category_id) DO UPDATE SET category_version=excluded.category_version,
                category_name=excluded.category_name,category_icon=excluded.category_icon,category_accent=excluded.category_accent,
                category_parent_id=excluded.category_parent_id,category_position=excluded.category_position",
                params![archive,id,event.id,category.name.as_ref(),category.icon,category.accent,category.parent,category.position]) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Change::Ungroup { .. } => {
            // The old parent becomes the children's parent. The FK removes only the deleted links.
            match conn.execute("UPDATE category SET category_parent_id=(SELECT category_parent_id FROM category WHERE category_archive_id=?1 AND category_id=?2)
                WHERE category_archive_id=?1 AND category_parent_id=?2",params![archive,id]) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            match conn.execute(
                "DELETE FROM category WHERE category_archive_id=?1 AND category_id=?2",
                params![archive, id],
            ) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Change::Filter { view, .. } => {
            match validate_view(conn, archive, view) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
            match conn.execute("INSERT INTO saved_view VALUES(?1,?2,?3,?4)
                ON CONFLICT(saved_view_archive_id,saved_view_id) DO UPDATE SET saved_view_position=excluded.saved_view_position,saved_view_version=excluded.saved_view_version",
                params![archive,id,view.position,event.id]) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Change::Forget { .. } => {
            match conn.execute(
                "DELETE FROM saved_view WHERE saved_view_archive_id=?1 AND saved_view_id=?2",
                params![archive, id],
            ) {
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
        }
        _ => return Err(Domain::Invalid("group mutation").into()),
    }
    Ok(())
}

const GROUP: &str =
    "SELECT category_version FROM category WHERE category_archive_id=?1 AND category_id=?2";
const FILTER: &str =
    "SELECT saved_view_version FROM saved_view WHERE saved_view_archive_id=?1 AND saved_view_id=?2";

/// Validate both ancestor depth and the height of the moved subtree in one bounded traversal.
fn check_depth(
    conn: &Connection,
    archive: Uuid,
    id: Uuid,
    parent: Option<Uuid>,
) -> Result<(), Error> {
    let valid=match conn.query_row("WITH RECURSIVE ancestors(node,depth) AS (
        SELECT category_id,1 FROM category WHERE category_archive_id=?1 AND category_id=?2
        UNION ALL SELECT category_parent_id,depth+1 FROM ancestors JOIN category ON category_id=node
        WHERE category_archive_id=?1 AND category_parent_id IS NOT NULL AND depth<=8),
        descendants(node,depth) AS (SELECT ?3,1 UNION ALL SELECT category_id,depth+1 FROM descendants
        JOIN category ON category_parent_id=node WHERE category_archive_id=?1 AND depth<=8)
        SELECT (?2 IS NULL OR EXISTS(SELECT 1 FROM ancestors)) AND NOT EXISTS(SELECT 1 FROM ancestors WHERE node=?3)
            AND coalesce((SELECT max(depth) FROM ancestors),0)+(SELECT max(depth) FROM descendants)<=8",
        params![archive,parent,id],|row|row.get::<_,bool>(0)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    if valid {
        Ok(())
    } else {
        Err(Domain::Invalid("category parent or depth").into())
    }
}

/// Refuse a deleted reference even in an exclusion. Private definitions alone may span archives.
pub(crate) fn validate_view(conn: &Connection, archive: Uuid, view: &View) -> Result<(), Error> {
    match view.validate(|_| true) {
        Ok(_) => {}
        Err(error) => return Err(error.into()),
    }
    let private = match conn.query_row(
        "SELECT archive_kind='personal' FROM archive WHERE archive_id=?1",
        [archive],
        |r| r.get::<_, bool>(0),
    ) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    for predicate in view.all.iter().chain(&view.any).chain(&view.exclude) {
        let (sql, id) = match predicate {
            Predicate::Archive(id) if private || *id == archive => (
                "SELECT EXISTS(SELECT 1 FROM archive WHERE archive_id=?1)",
                *id,
            ),
            Predicate::Archive(_) => return Err(Domain::Denied.into()),
            Predicate::Category(id) => (
                "SELECT EXISTS(SELECT 1 FROM category WHERE category_id=?1 AND category_archive_id=?2)",
                *id,
            ),
            Predicate::Parent(id) => (
                "SELECT EXISTS(SELECT 1 FROM item WHERE item_id=?1 AND item_archive_id=?2 AND item_reason IS NULL)",
                *id,
            ),
            _ => continue,
        };
        let exists = match predicate {
            Predicate::Archive(_) => conn.query_row(sql, [id], |r| r.get::<_, bool>(0)),
            _ => conn.query_row(sql, params![id, archive], |r| r.get::<_, bool>(0)),
        };
        match exists {
            Ok(true) => {}
            Ok(false) => return Err(Domain::Reference.into()),
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}
