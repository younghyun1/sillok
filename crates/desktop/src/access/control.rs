//! A keyboard stop and a semantic boundary around a native iced control. One intent per control.
use crate::app::events::Action;
use crate::{app::events::Ui, controls::palette::colors};
use iced::{
    Element, Event, Length, Rectangle, Renderer, Size, Theme,
    advanced::{
        Clipboard, Layout, Shell, Widget, layout, mouse,
        renderer::{self, Renderer as _},
        widget::{Operation, Tree, operation::Focusable, tree},
    },
    keyboard::{self, key::Named},
    touch,
};
use sillok_core::{client::Ref, schedule::slot::SlotKey};
#[derive(PartialEq, Eq)]
enum Target {
    Row(Ref),
    Branch(Ref, Option<u32>),
    Slot(SlotKey, Action),
    Day(jiff::civil::Date),
    Group(uuid::Uuid, uuid::Uuid),
    Scope(uuid::Uuid),
}
use std::{
    mem::{self, Discriminant},
    sync::atomic::{AtomicU64, Ordering},
};

/// Zero is reserved for the window. Visible labels keep a separate high-bit ID range.
static NEXT: AtomicU64 = AtomicU64::new(1);

#[derive(Default)]
pub struct Mark {
    pub action: Option<Ui>,
    pub name: &'static str,
    pub toggled: Option<bool>,
    pub expanded: Option<bool>,
    pub edit: bool,
    pub password: bool,
    pub id: u64,
}

pub struct End;

pub struct Control<'a> {
    pub mark: Mark,
    pub context: &'a str,
    pub content: Element<'a, Ui>,
}

/// Position alone must never redirect a completion to the next recycled row.
#[derive(PartialEq, Eq)]
struct Key {
    kind: Option<Discriminant<Ui>>,
    name: &'static str,
    row: Option<Target>,
    edit: bool,
    password: bool,
}
impl Mark {
    fn key(&self) -> Key {
        let row = match self.action.as_ref() {
            Some(
                Ui::Open(key)
                | Ui::Toggle(key)
                | Ui::Select(key)
                | Ui::SelectRange(key)
                | Ui::Trend(key)
                | Ui::Chore(Some(key))
                | Ui::View(key),
            ) => Some(Target::Row(*key)),
            Some(Ui::Outline(crate::app::outline::Action::Show(key, page))) => {
                Some(Target::Branch(*key, *page))
            }
            Some(Ui::Slot(slot, action)) => Some(Target::Slot(slot.key, *action)),
            Some(Ui::Date(day)) => Some(Target::Day(*day)),
            Some(Ui::Group(archive, id)) => Some(Target::Group(*archive, *id)),
            Some(Ui::Scope(Some(id)) | Ui::Target(id) | Ui::Category(id)) => {
                Some(Target::Scope(*id))
            }
            _ => None,
        };
        Key {
            kind: self.action.as_ref().map(mem::discriminant),
            name: self.name,
            row,
            edit: self.edit,
            password: self.password,
        }
    }
}

struct State {
    key: Key,
    id: u64,
    focused: bool,
}

impl State {
    fn new(key: Key) -> Self {
        Self {
            key,
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            focused: false,
        }
    }
}
impl Focusable for State {
    fn is_focused(&self) -> bool {
        self.focused
    }
    fn focus(&mut self) {
        self.focused = true;
    }
    fn unfocus(&mut self) {
        self.focused = false;
    }
}

impl Widget<Ui, Theme, Renderer> for Control<'_> {
    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(State::new(self.mark.key()))
    }
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        let key = self.mark.key();
        let state = tree.state.downcast_mut::<State>();
        if key != state.key {
            *state = State::new(key);
            tree.children = self.children();
        } else {
            tree.diff_children(std::slice::from_ref(&self.content));
        }
    }
    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let Some(child) = tree.children.first_mut() else {
            return layout::Node::new(Size::ZERO);
        };
        self.content.as_widget_mut().layout(child, renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        op: &mut dyn Operation,
    ) {
        let state = tree.state.downcast_mut::<State>();
        self.mark.id = state.id;
        let area = layout.bounds();
        op.custom(None, area, &mut self.mark);
        if self.mark.action.is_some() {
            op.focusable(None, area, state);
        }
        if !self.context.is_empty() {
            op.text(None, area, self.context);
        }
        if let Some(child) = tree.children.first_mut() {
            self.content
                .as_widget_mut()
                .operate(child, layout, renderer, op);
        }
        op.custom(None, area, &mut End);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Ui>,
        viewport: &Rectangle,
    ) {
        let Some(child) = tree.children.first_mut() else {
            return;
        };
        let content = self.content.as_widget_mut();
        let Some(action) = self.mark.action.as_ref() else {
            content.update(
                child, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
            return;
        };
        let state = tree.state.downcast_mut::<State>();
        if state.focused {
            match event {
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(Named::Space | Named::Enter),
                    modifiers,
                    repeat,
                    ..
                }) if modifiers.is_empty() && !shell.is_event_captured() => {
                    if !repeat {
                        shell.publish(action.clone())
                    }
                    shell.capture_event();
                    return;
                }
                Event::Mouse(mouse::Event::ButtonPressed(_))
                | Event::Touch(touch::Event::FingerPressed { .. }) => {
                    state.unfocus();
                    shell.request_redraw();
                }
                _ => {}
            }
        }
        let mut messages = Vec::new();
        let mut native = Shell::new(&mut messages);
        content.update(
            child,
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            &mut native,
            viewport,
        );
        shell.merge(native, |v| {
            if matches!(v, Ui::Press) {
                action.clone()
            } else {
                v
            }
        });
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let Some(child) = tree.children.first() else {
            return;
        };
        self.content
            .as_widget()
            .draw(child, renderer, theme, style, layout, cursor, viewport);
        if tree.state.downcast_ref::<State>().focused && self.mark.action.is_some() {
            renderer.fill_quad(
                renderer::Quad {
                    bounds: layout.bounds().expand(2.),
                    border: iced::border::rounded(7)
                        .width(2)
                        .color(colors(theme).accent),
                    ..Default::default()
                },
                iced::Color::TRANSPARENT,
            );
        }
    }
    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        match tree.children.first() {
            Some(child) => self
                .content
                .as_widget()
                .mouse_interaction(child, layout, cursor, viewport, renderer),
            None => mouse::Interaction::None,
        }
    }
}
