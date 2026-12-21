//! One bounded activity page per inspector. Publish rows and position together after a successful read.
use super::{events::Message, jobs::Job, model::App, paging::SIZES};
use iced::Task;
use sillok::local::api::Request;
use sillok_core::{
    client::{Entry, Ref},
    paging::Pagination,
};

#[derive(Clone, Copy)]
pub enum Turn {
    First,
    Page(u32),
    Size(u16),
}

#[derive(Clone, Copy)]
pub struct Read {
    pub key: Ref,
    pub revision: u64,
    number: u32,
    size: u16,
}

pub struct History {
    pub rows: Vec<(i64, Entry)>,
    pub position: Pagination,
    pub loading: bool,
    pub revision: u64,
    pub limit: u16,
}

impl Default for History {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            position: Pagination::new(0, 16, 1),
            loading: false,
            revision: 0,
            limit: 16,
        }
    }
}

impl History {
    /// Late responses cannot reopen another item's history, including after a close and reopen.
    pub fn clear(&mut self) {
        *self = Self {
            limit: self.limit,
            revision: self.revision.wrapping_add(1),
            ..Self::default()
        };
    }

    fn read(&mut self, key: Ref, turn: Turn) -> Option<Read> {
        let (size, number) = match turn {
            Turn::First => (self.limit, 1),
            _ if self.loading => return None,
            Turn::Size(size) if SIZES.contains(&size) => (size, 1),
            Turn::Page(page) if page > 0 && page <= self.position.pages => (self.limit, page),
            _ => return None,
        };
        self.revision = self.revision.wrapping_add(1);
        self.loading = true;
        Some(Read {
            key,
            revision: self.revision,
            number,
            size,
        })
    }

    pub fn accept(&mut self, read: Read, position: Pagination, rows: Vec<(i64, Entry)>) {
        if read.revision != self.revision {
            return;
        }
        self.loading = false;
        self.limit = read.size;
        self.position = position;
        self.rows = rows;
    }
}

impl App {
    pub(super) fn history_page(&mut self, key: Ref, turn: Turn) -> Task<Message> {
        let read = match self.history.read(key, turn) {
            Some(value) => value,
            None => return Task::none(),
        };
        self.call(
            Job::History(read),
            Request::HistoryPage {
                key,
                number: read.number,
                limit: read.size,
            },
        )
    }
}
