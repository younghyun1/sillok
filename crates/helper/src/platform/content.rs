//! Text nodes for freedesktop and Windows notifications. Actions never contain task text.
use sillok::vault::delivery::Alert;
use std::borrow::Cow;

/// A plain-text server must receive literal ampersands. Markup servers must never interpret a title.
pub(super) fn body(alert: Option<&Alert>, markup: bool) -> Cow<'_, str> {
    let text = match alert {
        None => "Test notification received.",
        Some(value) if value.review => "Open Reminders in Sillok to review overdue items.",
        Some(value) if !value.sensitive => match value.title.as_deref() {
            Some(title) if !title.is_empty() => title,
            _ => "A reminder is due.",
        },
        _ => "A reminder is due.",
    };
    if !markup || !text.contains(['&', '<', '>']) {
        return Cow::Borrowed(text);
    }
    let mut escaped = String::with_capacity(text.len() + 8);
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            _ => escaped.push(ch),
        }
    }
    Cow::Owned(escaped)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_public_titles_are_rendered_and_never_as_markup() {
        let mut alert = Alert {
            handle: uuid::Uuid::nil(),
            fire: 0,
            strong: false,
            sensitive: false,
            review: false,
            title: Some("Water & <tea>".into()),
        };
        assert_eq!(body(Some(&alert), true), "Water &amp; &lt;tea&gt;");
        assert_eq!(body(Some(&alert), false), "Water & <tea>");
        alert.sensitive = true;
        assert_eq!(body(Some(&alert), false), "A reminder is due.");
        alert.sensitive = false;
        alert.title = None;
        assert_eq!(body(Some(&alert), true), "A reminder is due.");
        alert.review = true;
        assert!(body(Some(&alert), true).contains("overdue"));
    }
}
