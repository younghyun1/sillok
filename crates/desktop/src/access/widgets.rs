//! Thin builders preserve native layout, IME, press behavior and styling for keyboard and AT users.
use super::control::{Control, Mark};
use crate::app::events::Ui;
use iced::{
    Element, Length, Padding, Theme,
    advanced::widget::Id,
    widget::{
        self, Button, TextInput,
        button::{Status, Style},
    },
};

/// A normal button with one owned command shared by all input paths.
pub struct Press<'a> {
    inner: Button<'a, Ui>,
    mark: Mark,
    context: &'a str,
}

pub fn button<'a>(child: impl Into<Element<'a, Ui>>) -> Press<'a> {
    Press {
        inner: widget::button(child),
        mark: Mark::default(),
        context: "",
    }
}

impl<'a> Press<'a> {
    pub fn width(mut self, v: impl Into<Length>) -> Self {
        self.inner = self.inner.width(v);
        self
    }
    pub fn height(mut self, v: impl Into<Length>) -> Self {
        self.inner = self.inner.height(v);
        self
    }
    pub fn padding(mut self, v: impl Into<Padding>) -> Self {
        self.inner = self.inner.padding(v);
        self
    }
    pub fn clip(mut self, v: bool) -> Self {
        self.inner = self.inner.clip(v);
        self
    }
    pub fn style(mut self, v: impl Fn(&Theme, Status) -> Style + 'a) -> Self {
        self.inner = self.inner.style(v);
        self
    }

    /// Static labels supply icon-only names. Borrow row details for the current layout.
    pub fn name(mut self, label: &'static str) -> Self {
        self.mark.name = label;
        self
    }
    pub fn context(mut self, label: &'a str) -> Self {
        self.context = label;
        self
    }
    pub fn toggle(mut self, checked: bool) -> Self {
        self.mark.toggled = Some(checked);
        self
    }

    /// A disclosure exposes expansion without announcing a task completion checkbox.
    pub fn expanded(mut self, open: bool) -> Self {
        self.mark.expanded = Some(open);
        self
    }

    pub fn on_press(self, action: Ui) -> Self {
        self.on_press_maybe(Some(action))
    }
    pub fn on_press_maybe(mut self, action: Option<Ui>) -> Self {
        self.inner = self
            .inner
            .on_press_maybe(action.is_some().then_some(Ui::Press));
        self.mark.action = action;
        self
    }
}

impl<'a> From<Press<'a>> for Element<'a, Ui> {
    fn from(button: Press<'a>) -> Self {
        let content = button.inner.into();
        Element::new(Control {
            mark: button.mark,
            context: button.context,
            content,
        })
    }
}

/// Native text entry retains focus, composition and clipboard behavior.
pub struct Input<'a> {
    inner: TextInput<'a, Ui>,
    mark: Mark,
}

impl<'a> Input<'a> {
    pub fn new(inner: TextInput<'a, Ui>, name: &'static str) -> Self {
        Self {
            inner,
            mark: Mark {
                name,
                edit: true,
                ..Default::default()
            },
        }
    }
    pub fn id(mut self, id: impl Into<Id>) -> Self {
        self.inner = self.inner.id(id);
        self
    }
    pub fn on_submit(mut self, submit: Ui) -> Self {
        self.inner = self.inner.on_submit(submit);
        self
    }
    pub fn secure(mut self, masked: bool) -> Self {
        self.inner = self.inner.secure(masked);
        self.mark.password = masked;
        self
    }
}

impl<'a> From<Input<'a>> for Element<'a, Ui> {
    fn from(input: Input<'a>) -> Self {
        Element::new(Control {
            mark: input.mark,
            context: "",
            content: input.inner.into(),
        })
    }
}
