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
    let mut collector = Collect::new(Size::new(200., 140.), 2., Some("Vault locked"));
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
    let mut op = Collect::new(Size::new(100., 20.), 1., None);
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
