//! Shared virtual row arithmetic for keyboard, scroll restoration and
//! the visible widget slice. A header never becomes a selectable task.
use sillok_core::client::Page;
pub const HEADER: f32 = 26.;

/// Sum headers through a bounded prefix. Without saved sections the
/// fast path uses the number of rows alone.
pub fn top(page: &Page, height: f32, index: usize) -> f32 {
    let n = index.min(page.items.len());
    let y = n as f32 * height;
    if page.items.first().is_none_or(|row| row.section.is_none()) {
        return y;
    }
    y + page
        .items
        .iter()
        .take(n)
        .filter(|v| v.section.is_some())
        .count() as f32
        * HEADER
}

/// Return the visible record including its optional header.
pub fn at(page: &Page, height: f32, y: f32) -> usize {
    if page.items.first().is_none_or(|row| row.section.is_none()) {
        return ((y / height) as usize).min(page.items.len());
    }
    let mut end = 0.;
    for (n, card) in page.items.iter().enumerate() {
        end += height + if card.section.is_some() { HEADER } else { 0. };
        if y < end {
            return n;
        }
    }
    page.items.len()
}
