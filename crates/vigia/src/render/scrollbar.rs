//! A region's scrollbar: whether it has one, what that costs, and drawing it.

use ratatui::layout::Rect;
use ratatui::style::Style;

use super::Painter;
use super::layout::{BAR_WIDTH, Scroll, inset_of};
use crate::input::{Grabbed, Hovered, Region};

/// What separates the pinned file list from the diff under it.
pub(super) const RULE: char = '─';

/// The filled part of a scrollbar: where in the whole you are looking.
const BAR_THUMB: char = '█';

/// The unfilled part, which is drawn rather than left blank.
const BAR_TRACK: char = '│';

/// The step button at the top of a bar, and the one at the bottom.
const STEP_UP: char = '▲';
const STEP_DOWN: char = '▼';

/// Rows a stepped bar spends on buttons: one at each end.
const STEP_ROWS: u16 = 2;

/// The shortest track that can still express more than one position.
const MIN_TRACK: u16 = 2;

/// The shortest region whose bar carries step buttons.
const STEP_FLOOR: u16 = STEP_ROWS + MIN_TRACK;

/// Whether a region showing `span` of `of` has anywhere to scroll.
fn scrollable(span: u64, of: u64) -> bool {
    of != 0 && span < of
}

/// What a region's scrollbar is, before anything is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Bar {
    /// No column at all: the region shows everything it holds, or the pane
    /// cannot afford one.
    None,
    /// Track and thumb, from the region's first row to its last.
    Bare,
    /// A step button at each end, with the track between them.
    Stepped,
}

impl Bar {
    /// Whether a column is taken for this at all.
    pub(super) fn drawn(self) -> bool {
        !matches!(self, Self::None)
    }

    /// `at` less the column this bar takes, when it takes one.
    pub(super) fn narrows(self, at: Rect) -> Rect {
        if !self.drawn() {
            return at;
        }
        Rect {
            width: at.width.saturating_sub(BAR_WIDTH as u16),
            ..at
        }
    }

    /// The `(top, rows)` of a region that carry track rather than a button.
    fn track(self, top: u16, rows: u16) -> (u16, u16) {
        match self {
            Self::Stepped => (top.saturating_add(1), rows.saturating_sub(STEP_ROWS)),
            Self::None | Self::Bare => (top, rows),
        }
    }

    /// The whole region a pointer is told about: its rows, and the part of them
    /// this bar leaves as track.
    pub(super) fn region(self, at: Rect) -> Region {
        Region {
            top: at.y,
            rows: at.height,
            left: at.x,
            width: at.width,
            track: self.track(at.y, at.height),
            // The rect's own right edge, which is where `Painter::scrollbar` draws: it
            // takes the region before anything could narrow it and draws down the
            // right of what it was given.
            bar: self.drawn().then(|| bar_column(at)),
            // `regions` fills the diff's from the rows it laid out.
            gutter: (0, 0),
            text: 0,
        }
    }
}

/// The column a region's scrollbar is drawn in.
const fn bar_column(rect: Rect) -> u16 {
    rect.x.saturating_add(rect.width).saturating_sub(1)
}

/// Decide a region's bar from what it holds and what the pane can afford.
pub(super) fn bar_for(wide: bool, rows: u16, span: u64, of: u64) -> Bar {
    if !(wide && rows >= MIN_TRACK && scrollable(span, of)) {
        return Bar::None;
    }
    if rows >= STEP_FLOOR {
        Bar::Stepped
    } else {
        Bar::Bare
    }
}

/// The width a region's glance columns are planned against.
pub(super) const fn planning_width(available: u16, pane: u16, caret: u16) -> u16 {
    available
        .saturating_sub(BAR_WIDTH as u16)
        .saturating_sub(inset_of(pane))
        .saturating_sub(caret)
}

/// Columns something of `width` costs on the right-hand side of a row.
pub(super) const fn reserved(width: usize) -> usize {
    if width == 0 { 0 } else { width + 1 }
}

/// Narrow `right` past a slot `width` columns wide, drawn or not.
pub(super) fn past(right: &mut Rect, width: usize) {
    right.width = right.width.saturating_sub(reserved(width) as u16);
}

impl Painter<'_> {
    /// Draw a one-column scrollbar down the right of `area`.
    pub(super) fn scrollbar(&mut self, area: Rect, whose: Grabbed, scroll: Scroll) {
        let Scroll { bar, at, span, of } = scroll;
        // Width and height guarded here as well as by the caller. `render` only calls
        // this above `BAR_FLOOR` and only through `bar_for`, so a zero width cannot
        // reach it today, and the subtractions below would underflow if one ever did.
        if area.height == 0 || area.width == 0 || !scrollable(span, of) {
            return;
        }

        // The track, not the region.
        let (track_top, track_rows) = bar.track(area.y, area.height);
        let rows = u64::from(track_rows);
        if rows == 0 {
            return;
        }

        let thumb = ((span * rows) / of).max(1).min(rows);
        // The scroll's travel mapped onto the track's travel, not the position mapped
        // onto the whole track.
        let travel = of - span;
        let start = (at.min(travel) * (rows - thumb)) / travel;
        // Through [`bar_column`], so the column a pointer is told about and the
        // column this paints in are one formula rather than two that agree.
        let x = bar_column(area);

        // Lit while the reader is dragging this bar, which is the same reading the step
        // buttons already carry one block down: bright means *you are doing this now*.
        // The thumb is the thing being moved, so it is the thing that answers.
        let dragging = self.gripped == Some(whose);
        let hovering = self.hovered == Some(Hovered::Track(whose));
        let thumb_style = if dragging {
            self.theme.bar_active
        } else if hovering {
            self.theme.bar_hover
        } else {
            self.theme.bar
        };
        for row in 0..rows {
            let filled = row >= start && row < start + thumb;
            let (glyph, style) = if filled {
                (BAR_THUMB, thumb_style)
            } else {
                (BAR_TRACK, self.theme.bar_track)
            };
            self.bar_cell(x, track_top + row as u16, glyph, style);
        }

        // The buttons last, and after the track rather than around it.
        if matches!(bar, Bar::Stepped) {
            let bottom = area.y + area.height - 1;
            for (y, glyph, way) in [(area.y, STEP_UP, -1isize), (bottom, STEP_DOWN, 1)] {
                // Three ways an arrow lights, and they are one state rather than three:
                // the reader is holding *this* button, the reader is dragging *this*
                // bar, or the keys are moving this region *that* way.
                let held = self.pressed == Some((x, y));
                // This bar's own scroll, not any scroll.
                let keyed = self
                    .scrolling
                    .is_some_and(|(on, by)| on == whose && by.signum() == way)
                    && self.gripped != Some(whose);
                // Three rungs, and a press beats a hover. `bar_track` at rest, `bar`
                // under a pointer, `bar_active` while a gesture is on it.
                let hovered = self.hovered == Some(Hovered::Button(x, y));
                let style = if held || keyed {
                    self.theme.bar_active
                } else if hovered {
                    self.theme.bar_hover
                } else {
                    self.theme.bar_track
                };
                self.bar_cell(x, y, glyph, style);
            }
        }
    }

    /// Write one cell of a scrollbar's column.
    fn bar_cell(&mut self, x: u16, y: u16, glyph: char, style: Style) {
        if let Some(cell) = self.buf.cell_mut((x, y)) {
            // The band's background is kept; the bar owns everything else.
            let behind = cell.bg;
            cell.set_symbol(glyph.encode_utf8(&mut [0u8; 4]));
            cell.fg = style.fg.unwrap_or(cell.fg);
            cell.bg = style.bg.unwrap_or(behind);
            cell.modifier = style.add_modifier;
        }
    }

    /// Draw the rule that separates the two regions.
    pub(super) fn rule(&mut self, area: Rect) {
        // Cell by cell for the reason [`Painter::scrollbar`] gives. The allocation a
        // built string costs is the small half: measured at two hundred columns it was
        // 5% of the row, and segmenting two hundred graphemes was the rest.
        let style = self.theme.chrome_dim;
        let mut glyph = [0u8; 4];
        let glyph = RULE.encode_utf8(&mut glyph);
        for x in area.x..area.x + area.width {
            // Clipped, for the reason the heat strip gives.
            let Some(cell) = self.buf.cell_mut((x, area.y)) else {
                continue;
            };
            cell.set_symbol(glyph).set_style(style);
        }
    }
}

#[cfg(test)]
mod tests {
    //! What [`Painter::scrollbar`] draws when two regions start on one row.

    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;
    use ratatui::style::{Color, Modifier};

    use super::*;
    use crate::glyphs::Glyphs;
    use crate::render::PaintStats;
    use crate::theme::Theme;

    /// Each bar's span and total are decided in one place, so the map the pointer
    /// reads and the bar the painter draws cannot part.
    #[test]
    fn bars_decided_once() {
        fn calls_in(path: &std::path::Path) -> usize {
            if path.is_dir() {
                return std::fs::read_dir(path)
                    .expect("a folder of modules")
                    .map(|entry| calls_in(&entry.expect("an entry").path()))
                    .sum();
            }
            if path.extension().is_none_or(|kind| kind != "rs") {
                return 0;
            }
            let source = std::fs::read_to_string(path).expect("a module");
            let code = source.split("#[cfg(test)]").next().expect("code");
            code.matches("bar_for(").count()
        }
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let calls = [src.join("render.rs"), src.join("render")]
            .iter()
            .map(|path| calls_in(path))
            .sum::<usize>();
        assert_eq!(
            calls, 2,
            "`bar_for(` appears {calls} times outside the tests; a second caller \
             respells a bar's span, which is how two sites came apart before"
        );
    }

    /// A cell's style reduced to what the bar's rungs actually differ in.
    fn weight(style: Style) -> (Option<Color>, Modifier) {
        (style.fg, style.add_modifier)
    }

    /// Paint both regions' bars into one buffer, side by side over one row range.
    fn rail(
        gripped: Option<Grabbed>,
        hovered: Option<Hovered>,
        scrolling: Option<(Grabbed, isize)>,
    ) -> Buffer {
        let mut buf = Buffer::empty(Rect::new(0, 0, 80, 24));
        let theme = Theme::default();
        let (list, diff) = (Rect::new(0, 1, 30, 20), Rect::new(30, 1, 50, 20));
        assert_eq!(
            (list.y, list.height),
            (diff.y, diff.height),
            "the fixture is not the case this module exists for"
        );

        let mut painter = Painter {
            buf: &mut buf,
            theme: &theme,
            glyphs: Glyphs::default(),
            selected: None,
            noting: None,
            gutter: 0,
            inset: 0,
            trailing: 0,
            paint: PaintStats::default(),
            pressed: None,
            gripped,
            hovered,
            scrolling,
            spark_ramp: None,
            covered: None,
            icons: false,
            link_root: None,
        };
        // Scrollable by a wide margin, so both bars draw a thumb well short of
        // their track and the arrows exist to be read.
        let scrolling = Scroll {
            bar: Bar::Stepped,
            at: 0,
            span: 10,
            of: 100,
        };
        painter.scrollbar(list, Grabbed::List, scrolling);
        painter.scrollbar(diff, Grabbed::Diff, scrolling);
        buf
    }

    #[test]
    fn only_the_scrolled_regions_arrows_light_when_both_start_on_one_row() {
        // The assertion that would have caught 0.5.0, on the layout that brings the
        // defect back.
        let theme = Theme::default();
        let buf = rail(None, None, Some((Grabbed::Diff, -1)));
        let at = |x: u16, y: u16| weight(buf[(x, y)].style());

        assert_eq!(
            at(79, 1),
            weight(theme.bar_active),
            "the scrolled region's own up arrow did not light"
        );
        assert_eq!(
            at(29, 1),
            weight(theme.bar_track),
            "scrolling the diff lit the *list's* up arrow, because both bars \
             start on one row"
        );
        // The direction half, so a mark that lit its whole bar would still fail.
        assert_eq!(
            at(79, 20),
            weight(theme.bar_track),
            "the arrow the scroll moves away from lit"
        );
    }

    #[test]
    fn only_the_gripped_regions_thumb_lights_when_both_start_on_one_row() {
        // The drag mark, on the same fixture. `Chrome::gripped` carried its
        // region from the start and was correct throughout, and it was correct
        // *because* the tops differed rather than because it said which region.
        let theme = Theme::default();
        let buf = rail(Some(Grabbed::Diff), None, None);
        let thumbs = |x: u16| {
            (2..20)
                .filter(|y| buf[(x, *y)].symbol() == BAR_THUMB.to_string())
                .map(|y| weight(buf[(x, y)].style()))
                .collect::<Vec<(Option<Color>, Modifier)>>()
        };

        let (list, diff) = (thumbs(29), thumbs(79));
        assert!(
            !list.is_empty() && !diff.is_empty(),
            "the fixture drew no thumb on one of the bars"
        );
        assert!(
            diff.iter().all(|f| *f == weight(theme.bar_active)),
            "the gripped region's thumb did not light"
        );
        assert!(
            list.iter().all(|f| *f == weight(theme.bar)),
            "gripping the diff lit the *list's* thumb, because both bars start \
             on one row"
        );
    }

    #[test]
    fn only_the_hovered_regions_thumb_lights_when_both_start_on_one_row() {
        // Added because a mutation survived, which is the only reason worth adding a
        // test for.
        let theme = Theme::default();
        let buf = rail(None, Some(Hovered::Track(Grabbed::Diff)), None);
        let thumbs = |x: u16| {
            (2..20)
                .filter(|y| buf[(x, *y)].symbol() == BAR_THUMB.to_string())
                .map(|y| weight(buf[(x, y)].style()))
                .collect::<Vec<(Option<Color>, Modifier)>>()
        };

        let (list, diff) = (thumbs(29), thumbs(79));
        assert!(
            !list.is_empty() && !diff.is_empty(),
            "the fixture drew no thumb on one of the bars"
        );
        assert!(
            diff.iter().all(|f| *f == weight(theme.bar_hover)),
            "the hovered region's thumb did not take the hover rung"
        );
        assert!(
            list.iter().all(|f| *f == weight(theme.bar)),
            "hovering the diff lit the list's thumb, both bars starting on one row"
        );
    }
}
