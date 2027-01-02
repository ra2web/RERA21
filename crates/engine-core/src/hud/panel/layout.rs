//! Battle dialogs have fixed control coordinates around the field centre.
//! A touch panel uses the shell's logical size, with chrome anchored to its edges.
use super::{BATTLE_W, CANVAS_H, CANVAS_W, Canvas, RAIL_BACK, RAIL_X, Rail, Rect, menu};
use crate::game::BAR_Y0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Layout {
    pub left: i32,
    pub top: i32,
}

impl Layout {
    pub const TOUCH: Self = Self {
        left: (CANVAS_W - menu::LOGIC_W) / 2,
        top: (CANVAS_H - menu::LOGIC_H) / 2,
    };

    pub fn body(self) -> Rect {
        (
            self.left,
            self.top,
            BATTLE_W - 2 * self.left,
            BAR_Y0 - 2 * self.top,
        )
    }

    pub fn rail(self, row: Rail) -> Rect {
        let y = if row.top == RAIL_BACK {
            row.top - self.top
        } else {
            row.top + self.top
        };
        (RAIL_X - self.left, y, 125, 25)
    }

    pub fn point(self, (x, y): (i32, i32)) -> (i32, i32) {
        if self != Self::TOUCH {
            return (x, y);
        }
        let (x, y) = menu::to_logic(x, y);
        (self.left + x, self.top + y)
    }

    pub fn screen_rect(self, rect: Rect) -> Rect {
        if self != Self::TOUCH {
            return rect;
        }
        let (x, y, w, h) = rect;
        menu::logic_screen_rect((x - self.left, y - self.top, w, h))
    }

    pub fn present(self, c: &mut Canvas) {
        if self != Self::TOUCH {
            return;
        }
        c.labels.rebase(self.left, self.top, menu::LOGIC_W);
        menu::expand_centered_logic(c);
    }
}
