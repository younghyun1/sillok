//! One bounded activity page per inspector. Move its cursor only after a successful read.
use super::{
    events::Message,
    jobs::Job,
    model::App,
    paging::{SIZES, Trail},
};
use iced::Task;
use sillok::local::api::Request;
use sillok_core::client::{Entry, Ref};

#[derive(Clone, Copy)]
pub enum Turn {
    First,
    Previous,
    Next,
    Size(u16),
}

#[derive(Clone, Copy)]
pub struct Read {
    pub key: Ref,
    pub revision: u64,
    turn: Turn,
    before: Option<i64>,
    size: u16,
}

pub struct History {
    pub rows: Vec<(i64, Entry)>,
    pub trail: Trail<i64>,
    pub more: bool,
    pub loading: bool,
    pub revision: u64,
    pub limit: u16,
    before: Option<i64>,
}

impl Default for History {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            trail: Trail::default(),
            more: false,
            loading: false,
            revision: 0,
            limit: 16,
            before: None,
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
        let (size, before) = match turn {
            Turn::First => (self.limit, None),
            _ if self.loading => return None,
            Turn::Size(size) if SIZES.contains(&size) => (size, None),
            Turn::Next if self.more => (self.limit, self.rows.last().map(|entry| entry.0)),
            Turn::Previous => match self.trail.last() {
                Some(before) => (self.limit, before),
                None => return None,
            },
            _ => return None,
        };
        self.revision = self.revision.wrapping_add(1);
        self.loading = true;
        Some(Read {
            key,
            revision: self.revision,
            turn,
            before,
            size,
        })
    }

    pub fn accept(&mut self, read: Read, mut rows: Vec<(i64, Entry)>) {
        if read.revision != self.revision {
            return;
        }
        self.loading = false;
        match read.turn {
            Turn::Next => self.trail.push(self.before),
            Turn::Previous => {
                self.trail.pop();
            }
            Turn::First | Turn::Size(_) => self.trail.clear(),
        }
        self.limit = read.size;
        self.before = read.before;
        self.more = rows.len() > usize::from(read.size);
        rows.truncate(usize::from(read.size));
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
            Request::History {
                key,
                before: read.before,
                limit: Some(read.size + 1),
            },
        )
    }
}
