//! Bind borrowed bytes and decode fixed-size IDs directly from SQLite. No heap buffer per record.
use crate::domain::id::{EventId, RecordId};
use rusqlite::{
    ToSql,
    types::{Assign, FromSql, FromSqlResult, ValueRef},
};

macro_rules! identifier {
    ($id:ty) => {
        impl ToSql for $id {
            fn to_sql(&self, target: Assign) -> rusqlite::Result<()> {
                self.as_ref().to_sql(target)
            }
        }

        impl FromSql for $id {
            fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
                let bytes = match <[u8; 16]>::column_result(value) {
                    Ok(bytes) => bytes,
                    Err(error) => return Err(error),
                };
                Ok(Self::from_bytes(bytes))
            }
        }
    };
}

identifier!(RecordId);
identifier!(EventId);
