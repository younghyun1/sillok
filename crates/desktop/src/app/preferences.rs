//! Profile-local display preferences. Stored inside the SQLCipher vault.

use serde::{Deserialize, Serialize};
use sillok_core::client::{Pane, Ref};
use uuid::Uuid;

/// Theme follows the system until explicitly changed.
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
    Contrast,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub appearance: Appearance,
    pub compact: bool,
    pub flat_list: bool,
    pub reduce_motion: bool,
    pub large: u8,
    pub clock12: bool,
    pub sunday: bool,
    pub rtl: bool,
    pub archive: Option<Uuid>,
    pub launch: Pane,
    pub pinned: Option<Ref>,
    pub selected: Option<Ref>,
}

impl Preferences {
    /// Retain legibility on the lock screen without retaining archive or selection identifiers.
    pub(super) fn display_only(&self) -> Self {
        Self {
            appearance: self.appearance,
            large: self.large,
            reduce_motion: self.reduce_motion,
            rtl: self.rtl,
            ..Self::default()
        }
    }

    /// Bound zoom to avoid rendering controls smaller than their hit targets.
    pub fn scale(&self) -> f32 {
        match self.large {
            1 => 1.25,
            2 => 1.5,
            3 => 2.,
            _ => 1.,
        }
    }
}
