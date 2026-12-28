//! Route widget intents to pure form edits or explicit helper commands.

use super::{
    events::{Action, Message, Panel, Ui},
    jobs::{Job, Work, Write},
    model::App,
};
use iced::{Task, widget::operation};
use sillok::local::api::Request;
use sillok_forms::edit::Field;

impl App {
    /// All asynchronous results carry a session epoch, generation, or originating record identity.
    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Access(event) => return self.assist(event),
            Message::Focused => self.access.focus(true),
            Message::Background => self.access.focus(false),
            Message::Tab(reverse) => return super::focus::step(reverse),
            _ => {}
        }
        let scale = self.preferences.scale();
        let row = self.row_height();
        let resize = matches!(
            message,
            Message::Resize(_) | Message::Ui(Ui::Setting(super::events::Setting::Compact))
        );
        let task = self.reduce(message);
        let task = self.rescale(scale, task);
        let task = if resize || self.preferences.scale() != scale {
            self.reflow_rows(row, task)
        } else {
            task
        };
        if self.access.active() {
            Task::batch([task, self.describe()])
        } else {
            task
        }
    }

    /// Apply one command before querying the new layout.
    fn reduce(&mut self, message: Message) -> Task<Message> {
        match message {
            #[cfg(feature = "probe")]
            Message::Presented(revision) => return self.rendered(revision),
            #[cfg(feature = "probe")]
            Message::EndProbe => return iced::exit(),
            Message::FindParents(revision)
                if revision == self.parents.revision && self.parents.open =>
            {
                return self.find_parents();
            }
            Message::FindParents(_) => return Task::none(),
            Message::Ui(input) => return self.input(input),
            Message::UndoShortcut => {
                if self.panel == Panel::Main
                    && self.search.is_none()
                    && self.error.is_none()
                    && self.banner.is_some()
                {
                    return self.input(Ui::Undo);
                }
                return Task::none();
            }
            Message::Closing(id) => return self.close(Some(id)),
            Message::Shift(held) => self.shift = held,
            Message::Theme(mode) => self.mode = mode,
            Message::Startup(value) => self.startup = value,
            Message::Resize(size) => self.size = size,
            Message::Frame(now) => {
                if self.motion.step(now) {
                    return self.fetch();
                }
            }
            Message::Clock(epoch) if epoch == self.epoch => return self.update_clock(true),
            Message::Background => self.cache.clear(),
            Message::Focused if self.session.is_some() => return self.update_clock(false),
            Message::Draft(revision) if revision == self.draft_revision => return self.flush(),
            Message::Search(revision) if revision == self.search_revision => return self.fetch(),
            Message::Clear(revision) if revision == self.toast_revision => {
                self.banner = None;
                self.undo = None;
            }
            Message::Received { epoch, job, result } if epoch == self.epoch => {
                return self.receive(job, result);
            }
            _ => {}
        }
        Task::none()
    }

    /// Keep locked and unlocked intents disjoint, including global keyboard actions.
    fn input(&mut self, intent: Ui) -> Task<Message> {
        if self.busy || self.closing.is_some() || self.lock_after_save {
            return Task::none();
        }
        if let Ui::Setting(setting @ super::events::Setting::Scale(_)) = intent {
            return self.setting(setting);
        }
        if self.session.is_none() {
            match intent {
                Ui::Gate(super::gate::GateInput::Browse) => return self.gate.choose_file(),
                Ui::Gate(value) => {
                    self.error = None;
                    self.gate.input(value)
                }
                Ui::SubmitGate => return self.submit_gate(false),
                Ui::Keychain => return self.submit_gate(true),
                Ui::Retry => return self.run(Job::Inspect, Work::Inspect(true)),
                Ui::CloseMessage => self.error = None,
                _ => {}
            }
            return Task::none();
        }
        if self.calendar.is_some()
            && let Ui::Outline(super::outline::Action::Walk(right)) = intent
        {
            return self.date_input(Ui::Calendar(super::dates::Pick::Move(if right {
                1
            } else {
                -1
            })));
        }
        if self.calendar.is_some() || matches!(intent, Ui::Calendar(_)) {
            return self.date_input(intent);
        }
        if self.panel == Panel::Share
            && !matches!(
                intent,
                Ui::Link(_)
                    | Ui::CloseMessage
                    | Ui::Back
                    | Ui::Field(..)
                    | Ui::Organize(_)
                    | Ui::Retry
                    | Ui::Rail(_)
                    | Ui::Earlier
                    | Ui::Scrolled(_)
            )
        {
            self.share = Default::default();
        }
        match intent {
            Ui::PageInput(value) => {
                if value.len() <= 10 && value.bytes().all(|b| b.is_ascii_digit()) {
                    self.page_input = value;
                }
            }
            Ui::Travel(apply) => {
                let Some(travel) = self.page.as_ref().and_then(|p| p.travel.as_ref()) else {
                    return Task::none();
                };
                let request = travel.request.clone();
                let write = Write::simple(if apply {
                    "Future schedule moved"
                } else {
                    "Kept the original zone"
                });
                return self.write(Request::Travel { request, apply }, write);
            }
            Ui::Link(value) => return self.link(value),
            Ui::Panel(panel) => return self.panel(panel),
            Ui::Back => return self.back(),
            Ui::Retry => {
                self.error = None;
                return Task::batch([self.call(Job::Metadata, Request::State), self.flush()]);
            }
            Ui::Nav(_)
            | Ui::Journal(_)
            | Ui::Scope(_)
            | Ui::Date(_)
            | Ui::Today
            | Ui::Day(_)
            | Ui::Children(_)
            | Ui::Trend(_)
            | Ui::Chore(_)
            | Ui::View(_)
            | Ui::Group(..)
            | Ui::Previous
            | Ui::Next
            | Ui::FirstPage
            | Ui::JumpPage(_)
            | Ui::PageSize(_)
            | Ui::ToggleSearch(_)
            | Ui::Search(_)
            | Ui::Area(_)
            | Ui::Clear
            | Ui::InsightDays(_) => return self.navigate(intent),
            Ui::Focus(delta) => return self.focus_row(delta),
            Ui::Outline(event) => return self.outline(event),
            Ui::Open(key) => return self.inspect(key),
            Ui::OpenFocused
                if self.panel == Panel::Main
                    && self.search.is_some()
                    && self.query.text.starts_with('>') =>
            {
                let command = super::search::commands(&self.query.text).next();
                if let Some((_, intent)) = command {
                    return self.input(intent);
                }
                return Task::none();
            }
            Ui::OpenFocused
                if self.panel == Panel::Main && !self.loading && self.page.is_some() =>
            {
                if let Some(key) = self.selected {
                    return self.inspect(key);
                }
            }
            Ui::FinishFocused if self.panel == Panel::Main && self.search.is_none() => {
                if let Some(key) = self.selected {
                    return self.toggle(key, Action::Done);
                }
            }
            Ui::Select(key) => self.select(key, false),
            Ui::SelectRange(key) => self.select(key, true),
            Ui::Parent(action) => return self.parent_event(action),
            Ui::Body(action) if self.panel == Panel::Editor => return self.edit_body(action),
            Ui::Toggle(key) => return self.toggle(key, Action::Done),
            Ui::DelayText(text) => {
                if let Some(d) = &mut self.delay {
                    d.custom = text;
                }
            }
            Ui::DelayUntil(minutes) => return self.delay_until(minutes),
            Ui::Slot(slot, action) => return self.slot(*slot, action),

            Ui::New(kind) => return self.create(kind),
            Ui::Field(Field::ArchiveName, value) => self.organizer.archive_name = value,
            Ui::Field(Field::BulkDate, value) => self.bulk_date = value,
            Ui::Save if self.panel == Panel::Editor => return self.save(),
            Ui::Field(Field::Reason, value) if self.panel == Panel::ConfirmDelete => {
                return self.edit(Ui::Field(Field::Reason, value));
            }
            Ui::Delete => return self.trash(false),
            Ui::Restore => return self.trash(true),
            Ui::Undo => {
                if let Some(request) = self.undo.take() {
                    return self.write(*request, Write::simple("Undone"));
                }
            }
            Ui::Resolve(handle, click) if self.panel == Panel::Reminders => {
                return self.write(
                    Request::Resolve { handle, click },
                    Write::simple("Reminder updated"),
                );
            }
            Ui::Reviews(before) => return self.reviews(before),
            Ui::Reviewed(archive, operation) => {
                return self.write(
                    Request::Acknowledge { archive, operation },
                    Write::simple("Marked as reviewed"),
                );
            }
            Ui::History(turn) => {
                if let Some(key) = self.editor.as_ref().map(|e| e.key) {
                    return self.history_page(key, turn);
                }
            }
            Ui::EditAgain => return self.show_editor(),
            Ui::Discard => return self.discard(),
            Ui::ConfirmLock => return self.close(None),
            Ui::Theme(mode) => {
                self.preferences.appearance = mode;
                return self.persist_preferences();
            }
            Ui::Setting(setting) => return self.setting(setting),
            Ui::Earlier => {
                self.earlier = !self.earlier;
                self.rail = 0;
                return operation::scroll_to("rail", operation::AbsoluteOffset { x: 0., y: 0. });
            }
            Ui::Rail(page) => {
                self.rail = page.min(15);
                return operation::scroll_to("rail", operation::AbsoluteOffset { x: 0., y: 0. });
            }
            Ui::Scrolled(offset) => self.offset = offset,
            Ui::Explain => self.explain = !self.explain,
            Ui::Months => self.months = !self.months,
            Ui::Table => self.table = !self.table,
            Ui::ChoresPage(index) => self.chore_index = index,
            Ui::Export => self.panel = Panel::Export,
            Ui::ConfirmExport => return self.export(),
            Ui::Organize(value) => return self.organize(value),
            Ui::Bulk(value) => return self.batch(value),
            Ui::CloseMessage => {
                self.error = None;
                self.banner = None;
                self.undo = None;
            }
            _ if self.panel == Panel::Editor => return self.edit(intent),
            _ => {}
        }
        Task::none()
    }
}
