//! Drawing a [`View`] into a buffer, and nothing else.

mod body;
mod footer;
mod header;
mod layout;
mod list;
mod marks;
mod notes;
mod overlay;
mod scrollbar;
mod text;

use std::time::Duration;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use vigia_core::{Counted, Reading};

use self::footer::Footer;
pub use self::footer::{HINT_SEPARATOR, voice_style};
pub use self::header::Beat;
use self::header::{empty_state_with, header_left, hidden_of, name_token};
pub use self::layout::{
    Areas, Body, LIST_SETTLED, NoteCells, body_layout, box_cells, diff_height, note_cells,
    notice_area, regions,
};
use self::layout::{content_span, flush_right, margins_of, text_within};
pub use self::list::{Band, COUNT_CELL, Heat};
pub use self::notes::{NoteCount, WORD_INSET, count_cell};
pub(crate) use self::notes::{edge_width, elide_middle};
pub use self::overlay::age_due;
use self::overlay::history::positions_drawn;
use self::overlay::menu::menu_plan;
pub use self::overlay::menu::{MENU_SPLICE, menu_cell};
use self::overlay::notes_list::list_drawn;
pub use self::overlay::notes_list::notes_list_cell;
use self::overlay::question::quit_area;
use self::overlay::sheet::sheet_plan;
pub use self::overlay::sheet::{SHEET_PURPOSE, SHEET_SPLICE};
pub use self::overlay::worktrees::worktree_stop;
use self::overlay::worktrees::worktrees_plan;
use self::text::{CONTINUES, widest_fitting_or_last};
pub(crate) use self::text::{
    breadth_of, breaks_of, clipped, content_width, detabbed, digits_for, indent_of, largest_in,
    span, split_at, width_of,
};
use crate::app::Voice;
use crate::glyphs::Glyphs;
use crate::input::{Grabbed, Hovered, Selection};
use crate::menu::Menu;
use crate::notes_list::{NotesMenu, Tray};
use crate::positions::Positions;
use crate::theme::Theme;
use crate::view::View;
use crate::worktrees::WorktreeMenu;

/// The mark after the position token, saying a list lives behind it: the small sibling
/// of `STEP_DOWN`, the step buttons having taught that a solid triangle is a thing to
/// press. A glyph earns its cell by being on screen at rest, which a hover mark cannot
/// do. No degradation rung, for [`DISMISS`](notes::DISMISS)'s reason.
const OPENS: char = '▾';

/// The same while it is open, so the token says how to put it away.
const OPENED: char = '▴';

/// What marks the row for the file the diff is currently inside.
const CARET: &str = "▸";

/// What the monitor is doing, which is the mockup's `watching` and the set that
/// word implies.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Mode {
    /// The watch is live, so the screen follows the working tree.
    #[default]
    Watching,
    /// The watch never armed, or it ended, so this is a still picture until
    /// another arms.
    Lost,
}

impl Mode {
    /// The word the header draws, on the right, alone.
    pub fn word(self) -> &'static str {
        match self {
            Self::Watching => "watching",
            Self::Lost => "not watching",
        }
    }
}

/// What the chrome says that the view itself does not know.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Chrome {
    /// Name of the working tree being watched.
    pub worktree: String,
    /// The branch the empty state names, when there is one.
    pub branch: Option<String>,
    /// The branch against its upstream, once counted. It draws only while its
    /// branch is [`Chrome::branch`].
    pub drift: Option<vigia_core::Drift>,
    /// Where in the history the pane is standing, as the token draws it.
    pub position: String,
    /// Which reading that word is, which the word cannot say: the empty state names
    /// the same place with a different preposition.
    pub reading: Reading,
    /// How many files the staged run holds, or `None` when it is not drawn.
    pub staged: Option<usize>,
    /// How many changes the run that is not drawn holds.
    pub elsewhere: Counted,
    /// Whether the watch is still live.
    pub mode: Mode,
    /// The cell a step button is being held down on, when one is.
    pub pressed: Option<(u16, u16)>,
    /// Which region's bar is being dragged, when one is.
    pub gripped: Option<Grabbed>,
    /// What the pointer is resting on, when it is on something a click acts on.
    pub hovered: Option<Hovered>,
    /// The diff rows a drag has selected, when any are.
    pub selected: Option<Selection>,
    /// The screen rows a drag from a gutter covers, when one is under way.
    pub noting: Option<(u16, u16)>,
    /// Which bar is being scrolled and which way, when one is.
    pub scrolling: Option<(Grabbed, isize)>,
    /// The notes the footer counts beside the position.
    pub notes: NoteCount,
    /// Something the reader should see instead of the key hints.
    pub notice: Option<String>,
    /// The notice's short form, drawn where the whole one does not fit.
    pub notice_narrow: Option<String>,
    /// What that message is, which the string cannot say.
    pub voice: Option<Voice>,
    /// Whether the viewport is moving itself to what just changed.
    pub following: bool,
    /// Whether the reader has asked for the pinned list beside the diff, which `r`
    /// toggles.
    pub rail: bool,
    /// What `o` asked for; [`Body::overview`] is what the pane can give.
    pub overview: bool,
    /// Whether the gestures sheet is drawn over the pane, which `?` toggles.
    pub sheet: Option<usize>,
    /// The position list, when `B` or a click on the token has drawn it. §11.1.
    pub positions: Option<Positions>,
    /// Now, in seconds since the epoch, for the ages the list spells.
    ///
    /// Passed in rather than read where it is drawn: a clock read once per row would
    /// let two rows of one frame disagree about the present, and a frame is one
    /// answer about one moment.
    pub now: i64,
    /// The config menu, when `m` has drawn it. `SPEC.md` §11.2 B22.
    pub menu: Option<Menu>,
    /// Whether listed paths carry a file-type icon, from the config file's
    /// `icons` key.
    pub icons: bool,
    /// Whether listed paths are OSC 8 hyperlinks, from the `links` key, on by
    /// default.
    pub links: bool,
    /// The worktree's absolute path, for the links' `file://` targets.
    pub root: String,
    /// What recent frames cost, which `SPEC.md` §5.1 rules is their p99.
    pub frame: Option<Duration>,
    /// Resident set size in bytes, as of the last change.
    pub memory: Option<u64>,
    /// What is being written in the repository's other worktrees, when it has any.
    pub pulse: Option<Beat>,
    /// The worktree menu, when `W` or a click on the name has drawn it.
    pub worktrees: Option<WorktreeMenu>,
    /// What the header counts of the notes.
    pub tray: Tray,
    /// The notes list, when `N` or a click on that count has drawn it.
    pub notes_list: Option<NotesMenu>,
    /// The caret of the question before quitting, while `q` has drawn it: whether
    /// it is on the answer that quits.
    pub quitting: Option<bool>,
}

/// What one paint cost, in the term that decides whether it followed the pane.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PaintStats {
    /// Rows of file content drawn. Headings, hunk headers and notes are not
    /// content and are bounded by the screen on their own.
    pub rows: u64,
    /// Source characters examined to draw them.
    pub examined: u64,
}

impl std::ops::AddAssign for PaintStats {
    /// Sum two paints, so a run of frames is one figure rather than two
    /// hand-summed ones.
    fn add_assign(&mut self, other: Self) {
        let Self { rows, examined } = other;
        self.rows += rows;
        self.examined += examined;
    }
}

/// Draw a whole screen: one header line, the body, and one or two footer lines.
///
/// Lays out for the part of `area` inside `buf`. [`regions`] takes no buffer,
/// so a caller hit-testing this frame gives it that same rect.
pub fn render(
    buf: &mut Buffer,
    area: Rect,
    view: &View,
    theme: &Theme,
    glyphs: Glyphs,
    chrome: &Chrome,
) -> PaintStats {
    // Indexing a cell outside the buffer panics.
    let area = buf.area.intersection(area);
    if area.is_empty() {
        return PaintStats::default();
    }

    // One plan, one split, both read by everything below.
    let footer = Footer::plan(area, chrome, view.files);
    let body = Body::split(area, footer.height(), view.files, view.list.len(), chrome)
        .clamped_to(view.list.len());
    let margins = margins_of(area.width);
    // Planned before anything is painted, and painted last.
    let sheet = chrome
        .sheet
        .and_then(|page| sheet_plan(area, footer.height(), margins, page));
    let drawn_menu = chrome
        .menu
        .as_ref()
        .and_then(|menu| menu_plan(area, footer.height(), margins, menu).map(|plan| (plan, menu)));
    let drawn_list = chrome.positions.as_ref().and_then(|list| {
        positions_drawn(area, footer.height(), margins, chrome, view).map(|plan| (plan, list))
    });
    let drawn_worktrees = chrome.worktrees.as_ref().and_then(|menu| {
        let notch = name_token(
            area,
            chrome,
            view,
            margins,
            &header_left(area, chrome, view, margins),
            true,
        );
        worktrees_plan(area, footer.height(), margins, notch, menu).map(|plan| (plan, menu))
    });
    let drawn_notes =
        list_drawn(area, footer.height(), chrome, view).zip(chrome.notes_list.as_ref());
    let drawn_quit = quit_area(area, footer.height(), margins).zip(chrome.quitting);

    let mut painter = Painter {
        buf,
        theme,
        // A parameter beside `theme` rather than a field on `chrome`, and for the same
        // reason `theme` is one: both are properties of the terminal, resolved once
        // before the screen was taken and unchanged for the session, where `chrome`
        // carries what *this frame* says.
        glyphs,
        gutter: 0,
        // From the pane, once, before anything is drawn.
        inset: margins.0,
        trailing: margins.1,
        paint: PaintStats::default(),
        pressed: chrome.pressed,
        gripped: chrome.gripped,
        hovered: chrome.hovered,
        selected: chrome.selected.map(Selection::rows),
        noting: chrome.noting,
        scrolling: chrome.scrolling,
        spark_ramp: theme.spark_ramp(),
        // Whichever overlay is up, and never both: an effect must not run over
        // cells an overlay is drawn on.
        covered: drawn_menu
            .as_ref()
            .map(|(plan, _)| plan.area)
            .or_else(|| drawn_list.as_ref().map(|(plan, _)| plan.area))
            .or_else(|| drawn_worktrees.as_ref().map(|(plan, _)| plan.area))
            .or_else(|| drawn_notes.as_ref().map(|(plan, _)| plan.covers()))
            .or_else(|| sheet.as_ref().map(|plan| plan.area))
            .into_iter()
            .chain(drawn_quit.map(|(area, _)| area))
            .reduce(Rect::union),
        icons: chrome.icons,
        link_root: (chrome.links && !chrome.root.is_empty()).then(|| chrome.root.clone()),
    };

    painter.header(Rect { height: 1, ..area }, view, chrome);

    if footer.rows > 0 {
        painter.footer(area, view, chrome, &footer);
    }

    // The geometry, once, from the same method the pointer reads.
    let areas = body.areas(area);
    // The same bars `regions` reads, so the pointer never seeks a bar the screen
    // declined to draw.
    let (list_scroll, diff_scroll) = areas.scrolls(view);

    if body.list > 0 {
        let full = areas.list;
        // Before the content here, and it does not matter which, because a list row
        // carries no wash: the bar's cell and the row's cells never overlap.
        if list_scroll.bar.drawn() {
            painter.scrollbar(full, Grabbed::List, list_scroll);
        }
        painter.list(list_scroll.bar.narrows(full), full.width, view, area.width);
    }

    if areas.rule.height > 0 {
        painter.rule(areas.rule);
    }

    if body.diff > 0 {
        let full = areas.diff;
        // Zero is *nobody measured*, which is a hand-built [`Body`] in a test and not a
        // real pane: [`Body::split`] fills the field for every shape it returns, and a
        // pane whose diff has no columns draws no content to wrap.
        debug_assert!(
            body.diff_width == 0 || body.diff_width == usize::from(content_span(full, area).width),
            "the rows were wrapped against {} columns and this region lays out with {}",
            body.diff_width,
            content_span(full, area).width
        );
        // Not narrowed: nothing here draws to a narrowed rect.
        painter.body(
            full,
            view,
            area,
            &empty_state_with(
                &chrome.position,
                chrome.reading,
                chrome.staged,
                chrome.elsewhere.shown,
                hidden_of(view, chrome),
            ),
        );
        if diff_scroll.bar.drawn() {
            painter.scrollbar(full, Grabbed::Diff, diff_scroll);
        }
    }

    // Last, over everything, and only if a reader asked.
    if let Some((plan, list)) = drawn_list {
        painter.positions(&plan, list, chrome.now);
    }
    if let Some((plan, menu)) = drawn_menu {
        painter.menu(&plan, menu);
    }
    if let Some((plan, menu)) = drawn_worktrees {
        painter.worktrees(&plan, menu);
    }
    if let Some((plan, menu)) = drawn_notes {
        painter.notes_list(&plan, menu);
    }
    if let Some(plan) = sheet {
        painter.sheet(&plan);
    }
    if let Some((area, leaves)) = drawn_quit {
        painter.quit_question(area, leaves);
    }

    painter.paint
}

/// A buffer, a palette, and the one measurement the body rows share.
struct Painter<'a> {
    buf: &'a mut Buffer,
    theme: &'a Theme,
    /// Which glyphs the sparkline draws from, from [`render`]'s own parameter.
    glyphs: Glyphs,
    /// Digits reserved for line numbers, or zero when there is no room.
    gutter: usize,
    /// Blank columns the pane keeps on its left and on its right, from
    /// [`margins_of`] and resolved once against the whole pane.
    inset: u16,
    /// The right-hand half of the pair above.
    trailing: u16,
    /// What the content rows have cost so far, returned by [`render`].
    paint: PaintStats,
    /// The cell a step button is being held on, from [`Chrome::pressed`].
    pressed: Option<(u16, u16)>,
    /// Which region's bar is being dragged, from [`Chrome::gripped`].
    gripped: Option<Grabbed>,
    /// What the pointer is resting on, from [`Chrome::hovered`].
    hovered: Option<Hovered>,
    /// The screen rows a drag has selected, top and bottom inclusive.
    selected: Option<(u16, u16)>,
    /// The rows a drag from a gutter covers, washed in the note's ink.
    noting: Option<(u16, u16)>,
    /// Which bar the keys are scrolling and which way, from
    /// [`Chrome::scrolling`].
    scrolling: Option<(Grabbed, isize)>,
    /// [`Theme::spark_ramp`], computed once per paint: `None` below truecolour
    /// and on palettes whose stops are not RGB, which is the whole ladder.
    spark_ramp: Option<[Color; 8]>,
    /// [`Chrome::icons`]: whether a listed path carries its type's glyph.
    icons: bool,
    /// Where the gestures sheet will be composited, so nothing underneath it
    /// claims a column it will draw over.
    covered: Option<Rect>,
    /// [`Chrome::links`] with [`Chrome::root`]: the `file://` prefix every
    /// linked path shares, or `None` where links are off or rootless.
    link_root: Option<String>,
}

impl Painter<'_> {
    /// The columns of `area` a glyph may use.
    fn text_area(&self, area: Rect) -> Rect {
        text_within(area, (self.inset, self.trailing))
    }

    /// Write `text` at `x`, clipped to `limit` columns, and return the next
    /// column.
    fn put(&mut self, x: u16, y: u16, text: &str, limit: usize, style: Style) -> u16 {
        if limit == 0 {
            return x;
        }
        let (next, _) = self.buf.set_stringn(x, y, text, limit, style);
        next
    }

    /// Write `text` clipped to `limit`, and say so when it did not fit.
    fn put_marked(&mut self, x: u16, y: u16, text: &str, limit: usize, style: Style) {
        if limit == 0 || text.is_empty() {
            return;
        }
        if width_of(text) <= limit {
            self.put(x, y, text, limit, style);
            return;
        }
        // `limit` is always derived from a screen width, so it fits in a `u16`.
        self.put(x, y, text, limit - 1, style);
        self.buf
            .set_stringn(x + limit as u16 - 1, y, CONTINUES, 1, style);
    }

    /// Write a sequence of styled runs under one limit, marking the edge.
    fn put_runs_marked(
        &mut self,
        x: u16,
        y: u16,
        runs: &[(impl AsRef<str>, Style)],
        clipped: bool,
        limit: usize,
    ) {
        if limit == 0 {
            return;
        }

        let budget = if clipped { limit - 1 } else { limit };

        // The style the mark inherits: whichever run ran out of room, so a
        // clipped comment is marked in the comment's colour rather than in
        // whatever the row started with.
        let mut marked_in = runs.first().map_or(self.theme.context, |(_, style)| *style);
        let end = x + budget as u16;
        let mut at = x;
        for (text, style) in runs {
            if at >= end {
                break;
            }
            marked_in = *style;
            at = self.put(at, y, text.as_ref(), usize::from(end - at), *style);
        }

        if clipped {
            self.buf
                .set_stringn(x + limit as u16 - 1, y, CONTINUES, 1, marked_in);
        }
    }

    /// Write `text` so that it ends at the right edge of `area`.
    fn put_right(&mut self, area: Rect, text: &str, style: Style) -> usize {
        self.put_right_parts(area, &[(text, style)])
    }

    /// Write `parts` flush right in order, each in its own ink, and answer what the
    /// whole cost including the gap comes to.
    ///
    /// One write per part, because the header's total is a green half and a red
    /// half and no single style carries both. Borrowed rather than owned, since
    /// the one-part case draws every list row's counters.
    fn put_right_parts(&mut self, area: Rect, parts: &[(&str, Style)]) -> usize {
        let width: usize = parts.iter().map(|(text, _)| width_of(text)).sum();
        let Some(at) = flush_right(area, width) else {
            return 0;
        };
        let mut x = at.x;
        for (text, style) in parts {
            let drawn = width_of(text);
            self.buf.set_stringn(x, at.y, text, drawn, *style);
            x = x.saturating_add(drawn as u16);
        }
        // The gap keeps the right-hand text from touching whatever is drawn from
        // the left, which at forty columns happens constantly.
        width + 1
    }

    /// One line of chrome: a ladder on the left, one token on the right, and the
    /// right-hand side wins the space.
    fn status_line<S: AsRef<str>>(
        &mut self,
        area: Rect,
        left: &[S],
        style: Style,
        right: &[(&str, Style)],
    ) {
        // The wash takes the whole row and the text takes the inset one,
        // which is §5.3's furniture rule and the reason these two lines address
        // different rectangles. See [`Painter::text_area`].
        self.buf.set_style(area, self.theme.chrome_dim);
        let text = self.text_area(area);
        let taken = self.put_right_parts(text, right);
        let room = usize::from(text.width).saturating_sub(taken);
        let rung = widest_fitting_or_last(left, room);
        self.put_marked(text.x, text.y, rung, room, style);
    }

    /// Put `label` as one OSC 8 hyperlink to `root/path`, tui-link's shape.
    fn put_linked(&mut self, x: u16, y: u16, label: &str, root: &str, path: &str, ink: Style) {
        let width = width_of(label) as u16;
        if width == 0 {
            return;
        }
        // A claim that reaches under the sheet is not made at all, because the differ
        // would then skip the sheet's own cells across it and the row would show
        // through the overlay.
        if let Some(sheet) = self.covered {
            let rows = sheet.y..sheet.y.saturating_add(sheet.height);
            let reaches = x.saturating_add(width) > sheet.x && x < sheet.right();
            if rows.contains(&y) && reaches {
                self.put(x, y, label, usize::from(width), ink);
                return;
            }
        }
        let mut uri = String::with_capacity(root.len() + path.len() + 8);
        uri.push_str("file://");
        for half in [root, "/", path] {
            for byte in half.bytes() {
                match byte {
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                        uri.push(byte as char);
                    }
                    other => {
                        uri.push('%');
                        uri.push_str(&format!("{other:02X}"));
                    }
                }
            }
        }
        let wrapped = format!("\x1b]8;;{uri}\x1b\\{label}\x1b]8;;\x1b\\");
        // The shadow: what the terminal will actually be showing in the columns
        // the cell below claims. Styled like the label so a later `set_style`
        // over the row cannot make the record disagree with the paint.
        for (offset, grapheme) in label.chars().skip(1).enumerate() {
            let at = x + 1 + offset as u16;
            if at >= x + width {
                break;
            }
            if let Some(cell) = self.buf.cell_mut((at, y)) {
                cell.reset();
                cell.set_char(grapheme);
                cell.set_style(ink);
            }
        }
        if let Some(cell) = self.buf.cell_mut((x, y)) {
            cell.set_symbol(&wrapped);
            cell.set_style(ink);
            cell.diff_option = ratatui::buffer::CellDiffOption::ForcedWidth(
                std::num::NonZeroU16::new(width).expect("width is checked nonzero above"),
            );
        }
    }

    /// Every cell of `area` blanked in `style`.
    fn blank(&mut self, area: Rect, style: Style) {
        for y in area.y..area.y.saturating_add(area.height) {
            for x in area.x..area.x.saturating_add(area.width) {
                if let Some(cell) = self.buf.cell_mut((x, y)) {
                    cell.reset();
                    cell.set_symbol(" ").set_style(style);
                }
            }
        }
    }
}
