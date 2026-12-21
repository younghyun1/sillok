//! Traverse an actual semantic operation without a display server.
use super::{
    activate::Activate,
    collect::{self, Collect},
    control::{End, Mark},
};
use crate::app::events::Ui;
use accesskit::{Action, NodeId, Role, TreeUpdate};
use iced::{
    Rectangle, Size,
    advanced::widget::{
        Operation,
        operation::{Focusable, Outcome, TextInput},
    },
};
use sillok_core::client::Ref;
use uuid::Uuid;

struct Field(bool);
impl Focusable for Field {
    fn is_focused(&self) -> bool {
        self.0
    }
    fn focus(&mut self) {
        self.0 = true;
    }
    fn unfocus(&mut self) {
        self.0 = false;
    }
}
impl TextInput for Field {
    fn text(&self) -> &str {
        "secret phrase"
    }
    fn move_cursor_to_front(&mut self) {}
    fn move_cursor_to_end(&mut self) {}
    fn move_cursor_to(&mut self, _: usize) {}
    fn select_all(&mut self) {}
    fn select_range(&mut self, _: usize, _: usize) {}
}

fn read(op: &Collect) -> Result<TreeUpdate, &'static str> {
    match op.finish() {
        Outcome::Some(tree) => Ok(tree),
        _ => Err("missing tree"),
    }
}

#[test]
fn private_focus_and_bounds_survive_collection_without_a_password_value() -> Result<(), &'static str>
{
    let mut collector = Collect::new(
        Size::new(200., 140.),
        2.,
        Some("Vault locked"),
        jiff::tz::TimeZone::UTC,
        false,
    );
    let bounds = Rectangle::with_size(Size::new(100., 20.));
    let mut mark = Mark {
        edit: true,
        password: true,
        id: 33,
        name: "Password",
        ..Default::default()
    };
    let mut field = Field(true);
    collector.custom(None, bounds, &mut mark);
    collector.focusable(None, bounds, &mut field);
    collector.text_input(None, bounds, &mut field);
    collector.text(None, bounds, "secret phrase");
    collector.custom(None, bounds, &mut End);
    let tree = match read(&collector) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(tree.focus, NodeId(33));
    let Some((_, input)) = tree.nodes.last() else {
        return Err("missing node");
    };
    assert_eq!(input.role(), Role::PasswordInput);
    assert_eq!(input.label(), Some("Password"));
    assert_eq!(input.value(), None);
    assert_eq!(input.bounds(), Some(collect::rect(bounds, 2.)));
    assert!(read(&collector).is_err());
    let cleared = collect::empty();
    assert_eq!(cleared.nodes.len(), 1);
    assert_eq!(cleared.focus, NodeId(0));
    Ok(())
}

#[test]
fn virtual_row_uses_its_title_and_current_action() {
    let key = Ref {
        archive: Uuid::now_v7(),
        item: Uuid::now_v7(),
    };
    let bounds = Rectangle::with_size(Size::new(100., 20.));
    let mut mark = Mark {
        action: Some(Ui::Toggle(key)),
        name: "Complete",
        toggled: Some(false),
        id: 7,
        ..Default::default()
    };
    let mut op = Collect::new(
        Size::new(100., 20.),
        1.,
        None,
        jiff::tz::TimeZone::UTC,
        false,
    );
    op.custom(None, bounds, &mut mark);
    op.text(None, bounds, "Water");
    op.text(None, bounds, "\u{e210}");
    op.custom(None, bounds, &mut End);
    assert!(
        matches!(read(&op),Ok(t) if t.nodes.last().is_some_and(|(_,n)|n.label()==Some("Complete Water") && n.role()==Role::CheckBox))
    );
    let mut active = Activate::new(NodeId(7), Action::Click);
    active.custom(None, bounds, &mut mark);
    let mut field = Field(false);
    active.focusable(None, bounds, &mut field);
    assert!(field.is_focused());
    assert!(matches!(active.finish(),Outcome::Some(Some(Ui::Toggle(row))) if row==key));
    let mut stale = Activate::new(NodeId(6), Action::Click);
    stale.custom(None, bounds, &mut mark);
    assert!(matches!(stale.finish(), Outcome::Some(None)));
}

/// The same window stays on the same screen pixels through zoom, even on a second monitor.
#[test]
fn display_origin_is_independent_of_application_zoom() {
    let origin = iced::Point::new(-178., 121.);
    let mut screen = collect::window_bounds(origin, Size::new(712., 660.), 1.5, 1.);
    assert_eq!(screen, accesskit::Rect::new(-267., 181.5, 801., 1171.5));
    screen = collect::window_bounds(origin, Size::new(356., 330.), 1.5, 2.);
    assert_eq!(screen, accesskit::Rect::new(-267., 181.5, 801., 1171.5));
}

/// Two instances of the same task remain distinct in the screen reader's list of controls.
#[test]
fn repeated_actions_include_the_planned_time() -> Result<(), &'static str> {
    use sillok_core::{
        client::Occasion,
        schedule::slot::{Nominal, Slot, SlotKey},
    };
    let bounds = Rectangle::with_size(Size::new(100., 20.));
    let mut op = Collect::new(
        Size::new(100., 40.),
        1.,
        None,
        jiff::tz::TimeZone::UTC,
        false,
    );
    let archive = Uuid::now_v7();
    let series = Uuid::now_v7();
    let revision = Uuid::now_v7();
    for hour in [8_i8, 11] {
        let wall = jiff::civil::date(2026, 3, 4).at(hour, 0, 0, 0);
        let when = match jiff::tz::TimeZone::UTC.to_timestamp(wall) {
            Ok(at) => at,
            Err(_) => return Err("invalid fixture"),
        };
        let nominal = Nominal::Wall(wall);
        let check = Box::new(Occasion {
            key: SlotKey {
                archive,
                series,
                revision,
                nominal,
                member: None,
            },
            slot: Slot {
                nominal,
                wall,
                when,
                offset_seconds: 0,
                adjusted: false,
                moved: false,
                paused: false,
                skipped: false,
            },
            amount: 1,
            eligible: true,
            action: None,
            actor: None,
            actual: None,
            outcome: None,
        });
        let mut mark = Mark {
            action: Some(Ui::Slot(check, crate::app::events::Action::Done)),
            name: "Done",
            id: hour as u64,
            ..Default::default()
        };
        op.custom(None, bounds, &mut mark);
        op.text(None, bounds, "Water");
        op.custom(None, bounds, &mut End);
    }
    let tree = match read(&op) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let labels: Vec<_> = tree
        .nodes
        .iter()
        .skip(1)
        .filter_map(|(_, n)| n.label())
        .collect();
    assert_eq!(
        labels,
        ["Done Water · 4 Mar 08:00", "Done Water · 4 Mar 11:00"]
    );
    Ok(())
}

/// A parent expander is a button. Only its completion control should read as a checkbox.
#[test]
fn disclosure_announces_the_task_name_and_branch_state() -> Result<(), &'static str> {
    let mut op = Collect::new(
        Size::new(200., 140.),
        1.,
        None,
        jiff::tz::TimeZone::UTC,
        false,
    );
    let area = Rectangle::with_size(Size::new(44., 30.));
    let mut mark = Mark {
        id: 48,
        name: "Collapse subtasks",
        expanded: Some(true),
        action: Some(Ui::Outline(crate::app::outline::Action::Show(
            Ref {
                archive: Uuid::nil(),
                item: Uuid::from_u128(8),
            },
            None,
        ))),
        ..Default::default()
    };
    op.custom(None, area, &mut mark);
    op.text(None, area, "Garden project");
    op.text(None, area, "9");
    op.custom(None, area, &mut End);
    let tree = match read(&op) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let Some((_, button)) = tree.nodes.last() else {
        return Err("missing branch button");
    };
    assert_eq!(button.role(), Role::Button);
    assert_eq!(button.is_expanded(), Some(true));
    assert_eq!(button.label(), Some("Collapse subtasks Garden project 9"));
    Ok(())
}
