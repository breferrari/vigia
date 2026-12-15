//! What the panels drawn over the pane share: their frame, their head and where a click closes them.

pub(super) mod history;
pub(super) mod menu;
pub(super) mod sheet;
pub(super) mod worktrees;

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use self::history::spelled_age;
use super::Painter;
use super::list::COUNT_CELL;
use super::notes::DISMISS;
use super::scrollbar::RULE;
use super::text::width_of;
use crate::glyphs::Glyphs;
use crate::input::{Hovered, OVERLAY_FRAME, Sheet, Token};
use crate::theme::Theme;

/// Rule cells the bottom edge keeps after its legend, at least.
pub(super) const MENU_EDGE_RULE: usize = 2;

/// A menu row's ink: colour says the caret is on it, an underline says the pointer is.
pub(super) fn row_ink(theme: &Theme, carets: bool, pointed: bool) -> Style {
    let ink = if carets {
        theme.chrome
    } else {
        theme.path_hover.remove_modifier(Modifier::UNDERLINED)
    };
    if pointed {
        ink.add_modifier(Modifier::UNDERLINED)
    } else {
        ink
    }
}

/// The cells a pointer is told an overlay occupies. One derivation for all three
/// boxes: a field added to [`Sheet`] otherwise needs the same edit three times.
pub(super) fn overlay_target(area: Rect, close: (u16, u16)) -> Sheet {
    Sheet {
        left: area.x,
        top: area.y,
        width: area.width,
        height: area.height,
        close,
        first: area.y + 2,
        rows: area
            .height
            .saturating_sub(u16::try_from(OVERLAY_FRAME).unwrap_or(0)),
        strip: crate::input::Strip::default(),
        overflow: false,
    }
}

/// How long ago a write was: `now` or `4s` inside the pulse's span, then
/// `22s ago`, `3m ago` or `2h ago`.
pub(super) fn age(since: std::time::Duration) -> String {
    let secs = i64::try_from(since.as_secs()).unwrap_or(i64::MAX);
    if since >= vigia_core::PULSE_SPAN {
        format!("{} ago", spelled_age(0, secs))
    } else if secs == 0 {
        "now".to_owned()
    } else {
        format!("{secs}s")
    }
}

/// How long until [`age`] says something else for a write `since` ago.
#[must_use]
pub fn age_due(since: std::time::Duration) -> std::time::Duration {
    // The units `spelled_age` counts in, in milliseconds, and the second under them.
    const UNITS: [u128; 5] = [31_536_000_000, 604_800_000, 86_400_000, 3_600_000, 60_000];
    let unit = UNITS
        .into_iter()
        .find(|&unit| since.as_millis() >= unit)
        .unwrap_or(1_000);
    let left = unit - since.as_millis() % unit;
    std::time::Duration::from_millis(u64::try_from(left).unwrap_or(u64::MAX))
}

impl Painter<'_> {
    /// A dropped menu's top edge, open under the header token it drops from,
    /// which the token's own box wraps on the header row. `pad` is the blank
    /// columns between the token and its right corner.
    pub(super) fn drop_top(&mut self, area: Rect, notch: Option<Token>, pad: u16) {
        let frame = self.theme.chrome_dim;
        let (top_left, top_right) = self.corners(true);
        let bottom = self.corners(false);
        let right = area.x + area.width - 1;
        let Some(token) = notch else {
            self.box_edge(
                area.x,
                area.y,
                usize::from(area.width),
                (top_left, top_right),
                ("", ""),
                frame,
            );
            return;
        };
        let header = area.y - 1;
        let open = token.left - 1;
        let close = token.left + token.width + pad;
        self.put(open, header, &top_left.to_string(), 1, frame);
        self.put(close, header, &top_right.to_string(), 1, frame);
        if open > area.x {
            let rule: String = std::iter::once(top_left)
                .chain(std::iter::repeat_n(RULE, usize::from(open - area.x - 1)))
                .collect();
            self.put(area.x, area.y, &rule, usize::from(open - area.x), frame);
        }
        // A rule from the left turns up into the token's box; a box that starts
        // under the token goes straight down.
        let turn = if open > area.x {
            bottom.1.to_string()
        } else {
            "│".to_owned()
        };
        self.put(open, area.y, &turn, 1, frame);
        self.put(close, area.y, &bottom.0.to_string(), 1, frame);
        let rule: String = std::iter::repeat_n(RULE, usize::from(right.saturating_sub(close + 1)))
            .chain(std::iter::once(top_right))
            .collect();
        self.put(close + 1, area.y, &rule, usize::from(right - close), frame);
    }

    /// `+N` and `-M` ending at `end`, `-M` on the anchor the header's total and
    /// the pane's counts cell give it; a wider `+N` grows left.
    pub(super) fn menu_pair(
        &mut self,
        plus: (&str, Style),
        minus: (&str, Style),
        y: u16,
        end: u16,
    ) {
        let gap = COUNT_CELL.saturating_sub(width_of(minus.0)) + 1;
        let wide = u16::try_from(width_of(plus.0) + gap + width_of(minus.0)).unwrap_or(u16::MAX);
        let at = end.saturating_sub(wide);
        let after = self.put(at, y, plus.0, usize::from(end.saturating_sub(at)), plus.1);
        let at = after.saturating_add(u16::try_from(gap).unwrap_or(u16::MAX));
        self.put(at, y, minus.0, usize::from(end.saturating_sub(at)), minus.1);
    }

    /// The frame down both edges of every interior row from `first` down.
    pub(super) fn sheet_pipes_over(&mut self, area: Rect, first: u16) {
        for y in first..area.y + area.height - 1 {
            self.sheet_pipes(area, y);
        }
    }

    /// The frame down both edges of one row.
    pub(super) fn sheet_pipes(&mut self, area: Rect, y: u16) {
        self.put(area.x, y, "│", 1, self.theme.chrome_dim);
        self.put(area.x + area.width - 1, y, "│", 1, self.theme.chrome_dim);
    }

    /// An overlay's ground and its title bar: the cells blanked, the frame's top
    /// edge with the word spliced into it, and the close control. Shared, because
    /// the glyph rung decides the corners and the splice together (`SPEC.md` §11.2
    /// B18) and a second copy would be left behind by the next rung.
    pub(super) fn overlay_head(
        &mut self,
        area: Rect,
        title: &str,
        splice: &str,
        counter: &str,
        close: (u16, u16),
    ) {
        let frame = self.theme.chrome_dim;
        let lit = self.theme.chrome;
        let width = usize::from(area.width);

        for y in area.y..area.y.saturating_add(area.height) {
            for x in area.x..area.x.saturating_add(area.width) {
                // Clipped rather than assumed: any area is legal here, including
                // one the buffer has shrunk under.
                if let Some(cell) = self.buf.cell_mut((x, y)) {
                    cell.reset();
                    cell.set_symbol(" ").set_style(frame);
                }
            }
        }

        let rounded = !matches!(self.glyphs, Glyphs::Block);
        let mut top = String::with_capacity(width * 3);
        if rounded {
            top.push('╭');
            top.push('┐');
            top.push_str(splice);
            top.push_str(counter);
            top.push('┌');
            // The same fixed cells the square spelling costs, which is what keeps
            // every width rung where it was.
            let fixed = 3 + width_of(splice) + width_of(counter) + 4;
            for _ in 0..width.saturating_sub(fixed) {
                top.push(RULE);
            }
            top.push_str("   ╮");
        } else {
            top.push('┌');
            top.push_str(title);
            top.push_str(counter);
            // The rule cannot go negative because each plan's own floor charges
            // the title and the counter before it chooses a width.
            for _ in 0..width.saturating_sub(width_of(title) + width_of(counter) + 5) {
                top.push(RULE);
            }
            top.push_str("   ┐");
        }
        self.put(area.x, area.y, &top, width, frame);
        if rounded {
            // In the chrome's own weight, which is what makes the title read as a
            // label on the box rather than a break in it.
            self.put(area.x + 2, area.y, splice, width_of(splice), lit);
        }
        // A hover rung says it is clickable: B10's ladder minus its top one.
        let hovered = self.hovered == Some(Hovered::Button(close.0, close.1));
        let control = if hovered { self.theme.bar_hover } else { lit };
        self.put(close.0, close.1, DISMISS, 1, control);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{age, age_due};

    #[test]
    fn age_turns() {
        let cases = [
            (0, 1_000),
            (4_300, 700),
            (59_999, 1),
            (60_000, 60_000),
            (190_000, 50_000),
            (7_200_000, 3_600_000),
        ];
        for (since, left) in cases {
            let due = age_due(Duration::from_millis(since));
            assert_eq!(due, Duration::from_millis(left), "{since}ms");
            let before = age(Duration::from_millis(since));
            let after = age(Duration::from_millis(since) + due);
            assert_ne!(before, after, "{since}ms: nothing changed at the due");
        }
    }

    #[test]
    fn ages() {
        let cases = [
            (0, "now"),
            (4, "4s"),
            (16, "16s ago"),
            (180, "3m ago"),
            (7_200, "2h ago"),
            (400 * 86_400, "1y ago"),
        ];
        for (secs, want) in cases {
            assert_eq!(age(std::time::Duration::from_secs(secs)), want, "{secs}s");
        }
    }
}
