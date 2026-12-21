//! Task outlines keep root page boundaries independent of disclosure state.

use crate::{
    client::{Pane, Query, Ref},
    paging::Pagination,
};
use serde::{Deserialize, Serialize};

/// A full outline adds at most one additional 128-row batch to the current page.
pub const MAX_BRANCHES: usize = 16;
pub const CHILDREN: u16 = 8;

/// Each disclosure remembers one page of direct children, scoped to its archive.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Branch {
    pub key: Ref,
    pub number: u32,
}

/// An empty outline requests just the roots. It carries no titles or task contents.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outline {
    pub expanded: Vec<Branch>,
}

/// A child page exists only while its disclosure is open.
#[derive(Debug, Copy, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Node {
    pub depth: u8,
    pub children: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<Pagination>,
}

impl Query {
    /// Calendar order, saved groups, direct children and search results keep their own semantics.
    pub fn supports_outline(&self) -> bool {
        matches!(self.pane, Pane::All | Pane::History)
            && self.view.is_none()
            && self.only.is_none()
            && self.parent.is_none()
            && self.text.is_empty()
    }
}

impl Outline {
    /// Reject ambiguous or unbounded client input before constructing the local projection.
    pub fn valid(&self) -> bool {
        self.expanded.len() <= MAX_BRANCHES
            && self.expanded.iter().enumerate().all(|(i, b)| {
                b.number > 0 && !self.expanded[..i].iter().any(|prior| prior.key == b.key)
            })
    }
}
