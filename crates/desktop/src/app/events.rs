//! View intents carry stable IDs, never complete record snapshots.

use super::{
    catalog::CatalogEdit,
    gate::GateInput,
    jobs::{Job, Payload},
    preferences::Appearance,
};
use iced::time::Instant;
use jiff::civil::Date;
use sillok::error::SillokError;
use sillok_core::{
    client::{Pane, Ref},
    task::Status,
};
use sillok_forms::{
    edit::{Creation, Field},
    schedule::{Preset, RuleField},
};
use uuid::Uuid;

pub enum Message {
    Access(crate::access::session::Event),
    #[cfg(feature = "probe")]
    Presented(u64),
    #[cfg(feature = "probe")]
    EndProbe,
    Ui(Ui),
    Tab(bool),
    UndoShortcut,
    Shift(bool),
    Closing(iced::window::Id),
    Received {
        epoch: u64,
        job: Job,
        result: Result<Payload, SillokError>,
    },
    Startup(crate::login::startup::Startup),
    Theme(iced::theme::Mode),
    Frame(Instant),
    Clock(u64),
    Focused,
    Background,
    Search(u64),
    FindParents(u64),
    Draft(u64),
    Clear(u64),
    Resize(iced::Size),
}

/// A notification and its matching timeline tick share the same command.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Done,
    Skip,
    Snooze,
    Until(jiff::Timestamp),
    Undo,
}

/// Panels collapse responsively into a single back stack.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Panel {
    #[default]
    Main,
    Menu,
    Timeline,
    Finished,
    Reminders,
    Review,
    Editor,
    Settings,
    Organize,
    Snooze,
    ConfirmDelete,
    ConfirmLock,
    Bulk,
    Share,
    Export,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    Compact,
    Motion,
    Scale(Zoom),
    Clock,
    Sunday,
    Rtl,
    Pin,
    Test,
    Log,
    ClearDiagnostics,
    Mute,
    Forget,
    Startup,
    Section(super::preferences::Section),
}

/// Keyboard steps and explicit text-size selections use the same bounded scale.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Zoom {
    In,
    Out,
    Level(u8),
}

#[derive(Clone)]
pub enum Ui {
    /// Replaced by the enclosing control before any native pointer event reaches update.
    Press,
    Link(super::sharing::Link),
    Gate(GateInput),
    SubmitGate,
    Keychain,
    Nav(Pane),
    Journal(bool),
    Panel(Panel),
    Back,
    Date(Date),
    Calendar(super::dates::Pick),
    Day(i16),
    Today,
    Travel(bool),
    Scope(Option<Uuid>),
    Group(Uuid, Uuid),
    View(Ref),
    Target(Uuid),
    ToggleSearch(bool),
    Search(String),
    Area(sillok_core::client::SearchArea),
    Focus(i8),
    Outline(super::outline::Action),
    OpenFocused,
    FinishFocused,
    Open(Ref),
    Children(Ref),
    Trend(Ref),
    Chore(Option<Ref>),
    ChoresPage(usize),
    Select(Ref),
    Parent(super::parents::Pick),
    Body(iced::widget::text_editor::Action),
    Toggle(Ref),
    Slot(Box<sillok_core::client::Occasion>, Action),
    DelayText(String),
    DelayUntil(Option<u16>),
    New(Creation),
    Kind(Creation),
    Field(Field, String),
    Status(Status),
    Rule(RuleField, String),
    Preset(Preset),
    FocusTimes,
    EditTime(super::times::Edit),
    MoreSchedules,
    DayMask(u8),
    Weekday(u8),
    Reminder,
    Quiet,
    Strong,
    Sensitive,
    Advanced,
    PreviewDay(usize),
    Follow,
    MoveOnce,
    ClearPauses,
    Category(Uuid),
    Save,
    Delete,
    Restore,
    Copy(Uuid),
    Move(Option<Uuid>),
    Mute,
    Explain,
    Undo,
    History(super::history::Turn),
    Reviews(Option<i64>),
    Resolve(Uuid, sillok::vault::delivery::Click),
    Reviewed(Uuid, Uuid),
    EditAgain,
    AcceptLatest,
    KeepProposed,
    Discard,
    Theme(Appearance),
    Setting(Setting),
    ConfirmLock,
    Retry,
    Clear,
    Next,
    Previous,
    FirstPage,
    JumpPage(u32),
    PageInput(String),
    PageSize(u16),
    Rail(usize),
    Earlier,
    Scrolled(f32),
    InsightDays(u16),
    Table,
    Months,
    Export,
    Organize(CatalogEdit),
    Bulk(Bulk),
    CloseMessage,
    ConfirmExport,
    SelectRange(Ref),
}

#[derive(Clone)]
pub enum Bulk {
    Complete,
    Attach(Uuid),
    Due,
    Move(Option<Uuid>),
    Trash,
}
