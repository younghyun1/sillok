//! Control which authorized fields participate in local search.
use sillok_core::client::SearchArea;

#[derive(uniffi::Enum)]
pub enum SearchScope {
    Summary,
    Notes,
    History,
}

impl From<SearchScope> for SearchArea {
    fn from(scope: SearchScope) -> Self {
        match scope {
            SearchScope::Summary => Self::Summary,
            SearchScope::Notes => Self::Notes,
            SearchScope::History => Self::History,
        }
    }
}
