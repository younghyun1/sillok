//! Opt-in timing hooks used only by the isolated process lab. No production subscription or IPC.
use super::{
    events::{Message, Ui},
    model::App,
};
use iced::Task;
use sillok_core::client::Pane;
use std::{
    io::{self, Write},
    time::{Duration, Instant},
};

pub struct Run {
    turns: usize,
    idle: Duration,
    start: Option<Instant>,
    samples: Vec<u64>,
}

impl Run {
    /// Measurements require both the build feature and explicit, bounded environment settings.
    pub fn load() -> Option<Self> {
        let turns = match std::env::var("SILLOK_PROBE_TURNS") {
            Ok(v) => match v.parse::<usize>() {
                Ok(n @ 0..=10_000) => n,
                _ => return None,
            },
            Err(_) => return None,
        };
        let seconds = match std::env::var("SILLOK_PROBE_IDLE") {
            Ok(v) => match v.parse::<u64>() {
                Ok(n @ 0..=86400) => n,
                _ => return None,
            },
            Err(_) => 0,
        };
        Some(Self {
            turns,
            idle: Duration::from_secs(seconds),
            start: None,
            samples: Vec::with_capacity(turns),
        })
    }
}

impl App {
    /// Measure the first frame with actual rows. Subsequent panes can legitimately be empty.
    pub(super) fn ready_for_probe(&self) -> bool {
        self.probe.is_some()
            && self.settings_ready
            && !self.loading
            && !self.busy
            && self.page.is_some()
            && self.session.is_some()
            && self.error.is_none()
    }

    /// The redraw event is delivered to update after the present call. Compositor scanout is external.
    pub(super) fn rendered(&mut self, revision: u64) -> Task<Message> {
        if revision != self.revision || !self.ready_for_probe() {
            return Task::none();
        }
        let Some(run) = self.probe.as_mut() else {
            return Task::none();
        };
        if let Some(start) = run.start.take() {
            run.samples.push(start.elapsed().as_micros() as u64);
        } else {
            if self.query.pane != Pane::Today
                || self.page.as_ref().is_none_or(|p| p.items.is_empty())
            {
                tracing::error!("Timing fixture needs visible Today rows");
                return iced::exit();
            }
            if let Err(error) = writeln!(io::stdout().lock(), "SILLOK_FRAME") {
                tracing::error!(kind=?error.kind(),"Timing observer disconnected");
                return iced::exit();
            }
        }
        if run.samples.len() < run.turns {
            let panes = [
                Pane::Inbox,
                Pane::All,
                Pane::History,
                Pane::Upcoming,
                Pane::Today,
            ];
            let pane = panes[run.samples.len() % panes.len()];
            run.start = Some(Instant::now());
            return self.navigate(Ui::Nav(pane));
        }
        let Some(complete) = self.probe.take() else {
            return iced::exit();
        };
        let raw = match serde_json::to_string(&(complete.samples, self.cache.summary())) {
            Ok(raw) => raw,
            Err(error) => {
                tracing::error!(kind=?error.classify(),"Cannot encode timing observations");
                return iced::exit();
            }
        };
        if let Err(error) = writeln!(io::stdout().lock(), "SILLOK_IDLE {raw}") {
            tracing::error!(kind=?error.kind(),"Timing observer disconnected");
            return iced::exit();
        }
        let wait = complete.idle;
        if wait.is_zero() {
            return iced::exit();
        }
        Task::perform(async move { tokio::time::sleep(wait).await }, |()| {
            Message::EndProbe
        })
    }
}
