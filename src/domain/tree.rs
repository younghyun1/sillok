//! Ordered, borrowed display rows. Parent depth never becomes Rust call depth.
use crate::{
    domain::{id::RecordId, record::Record},
    error::SillokError,
};
use std::{cmp::Reverse, collections::HashMap};

/// A preorder row. A parent always precedes its contiguous block of descendants.
#[derive(Debug)]
pub struct TreeNode<'a> {
    pub record: &'a Record,
    /// A context-only ancestor has no activity in the selected window.
    pub activity: Vec<&'static str>,
    pub depth: usize,
}

/// Missing parents start a visible branch. Reject duplicate records or parent cycles rather than
/// silently omitting unreachable work. All indices borrow the projection until formatting finishes.
pub fn build_forest<'a>(
    records: &'a [Record],
    mut activity: HashMap<RecordId, Vec<&'static str>>,
) -> Result<Vec<TreeNode<'a>>, SillokError> {
    let mut children = HashMap::with_capacity(records.len());
    for record in records {
        if children.insert(record.id, Vec::new()).is_some() {
            return Err(SillokError::datashape(
                "invalid_datashape",
                "duplicate record in Work projection",
            ));
        }
    }
    let mut pending = Vec::new();
    for record in records {
        match record.parent.and_then(|parent| children.get_mut(&parent)) {
            Some(siblings) => siblings.push(record),
            None => pending.push((record, 0usize)),
        }
    }
    // Pop from the end, oldest sibling first, with a deterministic tie break for equal times.
    pending.sort_unstable_by_key(|(record, _)| Reverse((record.created_at, record.id)));
    let mut rows = Vec::with_capacity(records.len());
    while let Some((record, depth)) = pending.pop() {
        let labels = match activity.remove(&record.id) {
            Some(labels) => labels,
            None => Vec::new(),
        };
        rows.push(TreeNode {
            record,
            activity: labels,
            depth,
        });
        let Some(mut next) = children.remove(&record.id) else {
            return Err(SillokError::datashape(
                "invalid_datashape",
                "repeated Work branch",
            ));
        };
        next.sort_unstable_by_key(|child| Reverse((child.created_at, child.id)));
        pending.extend(next.into_iter().map(|child| (child, depth + 1)));
    }
    if !children.is_empty() {
        return Err(SillokError::datashape(
            "invalid_datashape",
            "parent cycle in Work projection",
        ));
    }
    Ok(rows)
}
