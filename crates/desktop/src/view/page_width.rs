//! Fit the navigation controls to the content column, including split panes and zoom.

/// Geometry depends on the largest page number, never the active page or the number of rows.
pub(super) struct Layout {
    pub key: f32,
    pub width: f32,
    pub gap: f32,
    pub slots: u32,
    pub size: bool,
    pub jump: bool,
    pub total: bool,
    pub label: f32,
}

impl Layout {
    /// Keep at least three page numbers before offering an extra jump field on a small screen.
    pub fn fit(available: f32, pages: u32, resize: bool, go: bool) -> Self {
        let digits = (pages.max(1).ilog10() + 1) as f32;
        let compact = available < 460.;
        let key = if compact { 26. } else { 32. };
        let gap = if compact { 2. } else { 4. };
        let width = (8. * digits + 8.).max(if compact { 30. } else { 36. });
        let label = (22. + digits * 8.).max(46.);
        let pitch = width + gap;
        let room = available - 4. * (key + gap);
        let minimum = pages.min(3) as f32 * pitch;
        let size = resize && room >= minimum + 78.;
        let room = if size { room - 78. } else { room };
        let jump = go && pages > 1 && room >= minimum + 64. + label;
        let room = if jump { room - 64. - label } else { room };
        let slots = match (room / pitch) as u32 {
            7.. => 7,
            5.. => 5,
            3.. => 3,
            2 if pages == 2 => 2,
            _ => 1,
        };
        let total = jump || room >= pitch * pages.min(slots) as f32 + label + gap;
        Self {
            key,
            width,
            gap,
            slots,
            size,
            jump,
            total,
            label,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Crossing a page boundary or a power of ten must leave the same room for arrows and numbers.
    #[test]
    fn adjacent_numbers_fit_even_with_a_four_digit_last_page() {
        for available in 268..=1040 {
            for pages in [1, 2, 3, 48, 307, 921, 1250, 10_000] {
                let available = available as f32;
                let bar = Layout::fit(available, pages, true, true);
                let mut used =
                    4. * (bar.key + bar.gap) + bar.slots.min(pages) as f32 * (bar.width + bar.gap);
                if bar.jump {
                    used += 54. + bar.gap;
                }
                if bar.total {
                    used += bar.label + bar.gap;
                }
                if bar.size {
                    used += 67. + bar.gap;
                }
                assert!(used <= available, "{used} > {available} for {pages} pages");
                assert!(bar.slots >= pages.min(3));
                if available >= 520. && pages > 1 {
                    assert!(bar.jump && bar.size);
                }
            }
        }
    }
}
