//! Translate the current widget traversal only while an assistive client is attached.
use super::control::{End, Mark};
use crate::app::events::Ui;
use accesskit::{Action, Live, Node, NodeId, Rect, Role, TreeId, TreeInfo, TreeUpdate};
use iced::{
    Rectangle, Size, Vector,
    advanced::widget::{
        Id, Operation,
        operation::{Focusable, Outcome, Scrollable, TextInput},
    },
};
use jiff::{Timestamp, tz::TimeZone};
use std::fmt::Write;
use std::{any::Any, cell::Cell};

const ROOT: NodeId = NodeId(0);
const TEXT: u64 = 1 << 63;

/// Initialise synchronously so platform backends can answer an activation without blocking the UI.
pub fn empty() -> TreeUpdate {
    let mut window = Node::new(Role::Window);
    window.set_label("Sillok");
    let mut tree = TreeInfo::new(ROOT);
    tree.toolkit_name = Some("iced".into());
    TreeUpdate {
        nodes: vec![(ROOT, window)],
        tree: Some(tree),
        tree_id: TreeId::ROOT,
        focus: ROOT,
    }
}

/// AccessKit takes physical bounds relative to the native client area.
pub fn rect(bounds: Rectangle, scale: f32) -> Rect {
    let factor = f64::from(scale);
    Rect::new(
        f64::from(bounds.x) * factor,
        f64::from(bounds.y) * factor,
        f64::from(bounds.x + bounds.width) * factor,
        f64::from(bounds.y + bounds.height) * factor,
    )
}

/// Opening and window-position queries return display points. Zoom scales only the client area.
pub fn window_bounds(origin: iced::Point, size: Size, display: f32, zoom: f32) -> Rect {
    let extent = Size::new(size.width * zoom, size.height * zoom);
    rect(Rectangle::new(origin, extent), display)
}

struct Pending {
    id: NodeId,
    node: Node,
    label: String,
    planned: Option<Timestamp>,
    edit: bool,
    password: bool,
}

impl Pending {
    fn start(mark: &Mark, area: Rect) -> Self {
        let role = if mark.password {
            Role::PasswordInput
        } else if mark.edit {
            Role::TextInput
        } else if mark.toggled.is_some() {
            Role::CheckBox
        } else {
            Role::Button
        };
        let mut node = Node::new(role);
        node.set_bounds(area);
        if let Some(on) = mark.toggled {
            node.set_toggled(on.into())
        }
        if let Some(open) = mark.expanded {
            node.set_expanded(open);
        }
        if mark.edit || mark.action.is_some() {
            node.add_action(Action::Focus);
            node.add_action(Action::ScrollIntoView);
            if !mark.edit {
                node.add_action(Action::Click)
            }
        } else {
            node.set_disabled()
        }
        Self {
            id: NodeId(mark.id),
            node,
            label: mark.name.into(),
            planned: match &mark.action {
                Some(Ui::Slot(slot, _)) => Some(slot.slot.when),
                _ => None,
            },
            edit: mark.edit,
            password: mark.password,
        }
    }
}

/// Operation::finish receives a shared reference. Move the owned tree once, with no retained clone.
pub struct Collect {
    tree: Cell<Option<TreeUpdate>>,
    control: Option<Pending>,
    offset: Vector,
    next: Option<Vector>,
    scale: f32,
    zone: TimeZone,
    clock12: bool,
}

impl Collect {
    pub fn new(
        size: Size,
        scale: f32,
        announcement: Option<&str>,
        zone: TimeZone,
        clock12: bool,
    ) -> Self {
        let mut tree = empty();
        let area = rect(Rectangle::with_size(size), scale);
        if let Some((_, window)) = tree.nodes.first_mut() {
            window.set_bounds(area)
        }
        let mut this = Self {
            tree: Cell::new(Some(tree)),
            control: None,
            offset: Vector::ZERO,
            next: None,
            scale,
            zone,
            clock12,
        };
        if let Some(message) = announcement {
            let mut status = Node::new(Role::Label);
            status.set_value(message);
            status.set_live(Live::Polite);
            this.push(NodeId(TEXT), status);
        }
        this
    }

    fn push(&mut self, id: NodeId, node: Node) {
        if let Some(tree) = self.tree.get_mut() {
            if let Some((_, root)) = tree.nodes.first_mut() {
                root.push_child(id);
            }
            tree.nodes.push((id, node));
        }
    }
    fn area(&self, bounds: Rectangle) -> Rect {
        rect(bounds - self.offset, self.scale)
    }
}

impl Operation<TreeUpdate> for Collect {
    fn traverse(&mut self, operation: &mut dyn FnMut(&mut dyn Operation<TreeUpdate>)) {
        let before = self.offset;
        if let Some(translation) = self.next.take() {
            self.offset += translation;
        }
        operation(self);
        self.offset = before;
    }
    fn scrollable(
        &mut self,
        _: Option<&Id>,
        _: Rectangle,
        _: Rectangle,
        translation: Vector,
        _: &mut dyn Scrollable,
    ) {
        self.next = Some(translation);
    }
    fn custom(&mut self, _: Option<&Id>, bounds: Rectangle, state: &mut dyn Any) {
        if let Some(mark) = state.downcast_ref::<Mark>() {
            self.control = Some(Pending::start(mark, self.area(bounds)));
        } else if state.is::<End>()
            && let Some(mut item) = self.control.take()
        {
            // Repeated buttons need a distinct name without allocating time labels for every frame.
            if let Some(at) = item.planned {
                let format = if self.clock12 {
                    "%-d %b %-I:%M %p"
                } else {
                    "%-d %b %H:%M"
                };
                if write!(
                    item.label,
                    " · {}",
                    self.zone.to_datetime(at).strftime(format)
                )
                .is_err()
                {
                    tracing::warn!("Could not format accessible reminder time");
                }
            }
            if !item.label.is_empty() {
                item.node.set_label(item.label);
            }
            self.push(item.id, item.node);
        }
    }
    fn focusable(&mut self, _: Option<&Id>, _: Rectangle, state: &mut dyn Focusable) {
        if state.is_focused()
            && let (Some(active), Some(tree)) = (&self.control, self.tree.get_mut())
        {
            tree.focus = active.id;
        }
    }
    fn text_input(&mut self, _: Option<&Id>, _: Rectangle, field: &mut dyn TextInput) {
        if let Some(input) = &mut self.control
            && input.edit
            && !input.password
        {
            input.node.set_value(field.text());
        }
    }
    fn text(&mut self, _: Option<&Id>, bounds: Rectangle, text: &str) {
        let visible = text.trim();
        // Exclude the private-use Lucide glyphs. Labels come from the adjacent text or tooltip.
        if visible.is_empty()
            || visible
                .chars()
                .all(|c| matches!(c, '\u{e000}'..='\u{f8ff}'))
        {
            return;
        }
        if let Some(control) = &mut self.control {
            if !control.edit {
                if !control.label.is_empty() {
                    control.label.push(' ')
                }
                control.label.push_str(visible);
            }
            return;
        }
        let Some(tree) = self.tree.get_mut() else {
            return;
        };
        let id = NodeId(TEXT + tree.nodes.len() as u64);
        let mut label = Node::new(Role::Label);
        label.set_value(visible);
        label.set_bounds(self.area(bounds));
        self.push(id, label);
    }
    fn finish(&self) -> Outcome<TreeUpdate> {
        match self.tree.take() {
            Some(tree) => Outcome::Some(tree),
            None => Outcome::None,
        }
    }
}
