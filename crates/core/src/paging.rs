//! Local page boundaries. A task continuation cannot be confused with an operation.

use crate::client::Ref;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Task pages retain their existing serialized shape. An activity key points to
/// an operation, so repeated changes to the same item are distinct.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Cursor {
    Item {
        #[serde(default)]
        lane: u8,
        updated: i64,
        key: Ref,
    },
    Activity {
        at: i64,
        operation: Uuid,
        archive: Uuid,
    },
}

/// Journal metadata is emitted only for the on-demand history view.
/// The version belongs to the current item, while the operation identifies this event.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Activity {
    pub operation: Uuid,
    pub author: Uuid,
    pub version: Uuid,
    pub conflict: bool,
}
