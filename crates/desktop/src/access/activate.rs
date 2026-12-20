//! Screen reader actions resolve against the live widget tree, never a retained command list.
use super::control::{End, Mark};
use crate::app::events::Ui;
use accesskit::{Action, NodeId};
use iced::{
    Rectangle,
    advanced::widget::{
        Id, Operation,
        operation::{Focusable, Outcome},
    },
};
use std::{any::Any, cell::Cell};

pub struct Activate {
    target: NodeId,
    action: Action,
    current: bool,
    command: Cell<Option<Ui>>,
}

impl Activate {
    pub fn new(target: NodeId, action: Action) -> Self {
        Self {
            target,
            action,
            current: false,
            command: Cell::new(None),
        }
    }
}
impl Operation<Option<Ui>> for Activate {
    fn traverse(&mut self, next: &mut dyn FnMut(&mut dyn Operation<Option<Ui>>)) {
        next(self);
    }
    fn custom(&mut self, _: Option<&Id>, _: Rectangle, state: &mut dyn Any) {
        if let Some(mark) = state.downcast_ref::<Mark>() {
            self.current = self.target == NodeId(mark.id);
            if self.current && self.action == Action::Click {
                self.command.set(mark.action.clone());
            }
        } else if state.is::<End>() {
            self.current = false;
        }
    }
    fn focusable(&mut self, _: Option<&Id>, _: Rectangle, control: &mut dyn Focusable) {
        if self.current {
            control.focus()
        } else {
            control.unfocus()
        }
    }
    fn finish(&self) -> Outcome<Option<Ui>> {
        Outcome::Some(self.command.take())
    }
}
