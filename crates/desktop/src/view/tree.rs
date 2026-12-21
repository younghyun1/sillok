//! Paint directory-style connectors in each visible row, including rows that start mid-branch.
use crate::{app::events::Ui, controls::palette::colors};
use iced::{
    Length, Rectangle, Renderer, Size, Theme,
    advanced::{
        Layout, Widget, layout, mouse,
        renderer::{self, Renderer as _},
        widget::Tree,
    },
};
use sillok_core::outline::Node;

/// The arrow is centered over its own branch, regardless of the number of digits beside it.
pub(super) const ARROW: f32 = 20.;
const WEIGHT: f32 = 1.5;

/// Keep the first levels generous and give every deeper level a distinct column.
/// Identical prefixes keep their x coordinates when another branch opens or closes.
pub(super) fn indent(depth: u8, width: f32) -> f32 {
    let (first, next) = if width < 430. {
        (22., 6.)
    } else if width < 740. {
        (26., 10.)
    } else {
        (36., 16.)
    };
    f32::from(depth.min(3)) * first + f32::from(depth.saturating_sub(3)) * next
}

/// No retained paths or widget state. At most one quad per active level plus the elbow and stem.
pub(super) struct Guides {
    pub node: Node,
    pub window: f32,
    pub width: f32,
    pub height: f32,
    pub pager: bool,
}

impl Guides {
    /// The immediate parent's line stops halfway down its last visible child's row.
    /// A branch pager belongs to the parent and carries its live lines straight through.
    fn segments(&self, bounds: Rectangle, mut paint: impl FnMut(Rectangle)) {
        let center = bounds.center_y();
        let x = |level| bounds.x + indent(level, self.window) + (ARROW - WEIGHT) / 2.;
        let depth = self.node.depth.min(u16::BITS as u8);
        for level in 0..depth {
            let through = self.node.continuations & (1u16 << level) != 0;
            let junction = !self.pager && level + 1 == depth;
            if through || junction {
                paint(Rectangle {
                    x: x(level),
                    y: bounds.y,
                    width: WEIGHT,
                    height: if through {
                        bounds.height
                    } else {
                        (bounds.height + WEIGHT) / 2.
                    },
                });
            }
            if junction {
                let end = if self.node.children == 0 {
                    bounds.x + bounds.width
                } else {
                    x(depth) - 5.
                };
                paint(Rectangle {
                    x: x(level),
                    y: center - WEIGHT / 2.,
                    width: (end - x(level)).max(WEIGHT),
                    height: WEIGHT,
                });
            }
        }
        if self.node.page.is_some() {
            let y = if self.pager { bounds.y } else { center + 9. };
            let height = bounds.y + bounds.height - y;
            if height > 0. {
                paint(Rectangle {
                    x: x(depth),
                    y,
                    width: WEIGHT,
                    height,
                });
            }
        }
    }
}

impl Widget<Ui, Theme, Renderer> for Guides {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.width), Length::Fixed(self.height))
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, self.width, self.height)
    }

    fn draw(
        &self,
        _: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if !bounds.intersects(viewport) || bounds.height < WEIGHT {
            return;
        }
        let line = colors(theme).soft.scale_alpha(0.72);
        self.segments(bounds, |bounds| {
            renderer.fill_quad(
                renderer::Quad {
                    bounds,
                    ..Default::default()
                },
                line,
            );
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sillok_core::outline::MAX_BRANCHES;

    /// Closing a sibling must remove only its own vertical continuation, even on a narrow screen.
    #[test]
    fn every_depth_has_a_column_and_only_live_ancestors_reach_the_bottom() {
        for width in [388., 600., 1232.] {
            let mut node = Node::default();
            for level in 0..MAX_BRANCHES {
                node = node.child(level % 2 == 0);
                let offset = indent(node.depth, width);
                assert!(offset > indent(node.depth - 1, width));
                let guides = Guides {
                    node,
                    window: width,
                    width: offset + 46.,
                    height: 40.,
                    pager: false,
                };
                let mut through = 0;
                let mut elbows = 0;
                guides.segments(
                    Rectangle {
                        x: 0.,
                        y: 0.,
                        width: guides.width,
                        height: 40.,
                    },
                    |line| {
                        if line.height == 40. {
                            through += 1;
                        }
                        if line.height == WEIGHT {
                            elbows += 1;
                        }
                    },
                );
                assert_eq!(through, level / 2 + 1);
                assert_eq!(elbows, 1);
            }
        }
    }
}
