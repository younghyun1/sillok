//! The multiline editor and the encrypted note refer to one field.
use super::{events::Message, model::App};
use iced::{
    Task,
    widget::text_editor::{Action, Content, Edit},
};
use sillok_forms::edit::Field;

/// Let the window own the save shortcut. Iced would also insert a line break on command-Enter.
pub fn binding(
    event: iced::widget::text_editor::KeyPress,
) -> Option<iced::widget::text_editor::Binding<super::events::Ui>> {
    if event.modifiers.command()
        && event.key == iced::keyboard::Key::Named(iced::keyboard::key::Named::Enter)
    {
        return None;
    }
    iced::widget::text_editor::Binding::from_key_press(event)
}

impl App {
    /// Drop buffered input and search results on dismissal, reconciliation and archive changes.
    pub fn load_fields(&mut self) {
        self.calendar = None;
        self.parents.clear();
        self.body = match self.editor.as_deref() {
            Some(editor) => Content::with_text(&editor.note),
            None => Content::new(),
        };
    }

    /// Cursor motion and selection never dirty an encrypted draft.
    pub fn edit_body(&mut self, action: Action) -> Task<Message> {
        if let Action::Edit(Edit::Paste(raw)) = &action
            && (raw.len() > 8192 || raw.contains('\0'))
        {
            return self.fail("Body accepts up to 2,048 characters of plain text.");
        }
        let Some(form) = self.editor.as_mut() else {
            return Task::none();
        };
        let dirty = action.is_edit();
        self.body.perform(action);
        if !dirty {
            return Task::none();
        }
        let value = self.body.text();
        if value.chars().count() > 2048 || value.contains('\0') {
            self.body = Content::with_text(&form.note);
            return self.fail("Body accepts up to 2,048 characters of plain text.");
        }
        if value == form.note {
            return Task::none();
        }
        form.input(Field::Notes, value);
        form.dirty = true;
        self.changed()
    }
}
