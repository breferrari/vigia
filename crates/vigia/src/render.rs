//! Drawing a [`View`] into a buffer, and nothing else.

use std::borrow::Cow;
use std::sync::LazyLock;
use std::time::Duration;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span as TextSpan;
use vigia_core::{
    Churn, Class, Counted, HISTORY_BUCKETS, LineKind, Origin, Reading, Recency, SPARK_GROUPS, Span,
};

use crate::app::Voice;
use crate::glyphs::Glyphs;
use crate::input::{Grabbed, Hovered, OVERLAY_FRAME, Region, Regions, Selection, Sheet, Token};
use crate::menu::{self, Menu, TABS, TALLEST};
use crate::positions::{self, Positions};
use crate::quote::Run;
use crate::theme::Theme;
use crate::view::{
    BOX_FRAME, BoxPart, FileEntry, FileNotes, HEAT_BUCKETS, HeatBucket, ListRow, NoteLead,
    NoteMark, Row, Scale, View,
};
use crate::worktrees::{self, MenuRow, WorktreeMenu};

/// Columns a tab advances to the next multiple of.
pub(crate) const TAB_STOP: usize = 4;

/// Characters a column may cost before the walk gives up on the row.
const CHARS_PER_COLUMN: usize = 4;

/// Stands in for a character that cannot be drawn.
const UNPRINTABLE: char = '·';

/// Shown where a path had to lose its head to fit.
const ELIDED: char = '…';

/// Shown where anything else ran past the right edge.
const CONTINUES: &str = "›";

/// What a wrapped content line's continuation draws in the sigil column, and
/// what the first row of an agent's reply draws at the content origin.
const WRAPPED: char = '↳';

/// What the gutter draws under the pointer, and on a line carrying a note with
/// no body. `SPEC.md` §10 records `»` as its CP437 stand-in.
const NOTE_ICON: char = '✎';

/// What a file row draws for a note the agent has resolved, for as long as the
/// departure under the line does.
const RESOLVED_ICON: char = '✓';

/// The bar down the left of a note's rows. `▌` is the recorded stand-in.
const NOTE_BAR: char = '▎';

/// What a control draws where pressing it takes the thing away: the sheet's close,
/// and the cell of a note's left side the pointer rests on. One promise, one glyph.
const DISMISS: &str = "✕";

/// Rules between the status word and the corner it rides in from.
pub const WORD_INSET: usize = 3;

/// What the enclosure's bottom edge carries at its far end: the status word
/// between two blanks, set in from the corner by the rules after it.
///
/// The drawer writes this and [`note_cells`] measures it, so the cells an
/// effect runs over cannot drift from the cells the word was drawn in.
fn word_tail(word: &str) -> String {
    let mut tail = String::with_capacity(word.len() + WORD_INSET + 2);
    tail.push(' ');
    tail.push_str(word);
    tail.push(' ');
    for _ in 0..WORD_INSET {
        tail.push(RULE);
    }
    tail
}

/// What the enclosure's bottom edge needs, measured off the tail the drawer
/// writes rather than spelled again from its parts: the width the walk decides
/// the enclosure on cannot drift from the width the edge is drawn in.
pub(crate) fn edge_width(word: &str) -> usize {
    2 + width_of(&word_tail(word))
}

/// The footer's left-hand side when there is nothing wrong, widest rung first.
const HINT_RUNGS: [&str; 5] = [
    "q quit · f follow · m config · ? keys",
    "q quit · f follow · ? keys",
    "f follow · ? keys",
    "f follow",
    "",
];

/// The rung whose fit decides whether the footer takes a second line.
///
/// One below the widest, because `m config` is a **bonus**: drawn where the line
/// has room to spare and never where it would cost the body a row. It is why the
/// bar gives `m config` up before `q quit` too: `? keys` is still on the line at
/// that rung, and the sheet is where `m` is written down.
const HINT_BASELINE: usize = 1;

/// What joins two hints.
pub const HINT_SEPARATOR: &str = " · ";

/// How many buckets a sparkline may show, widest rung first.
const SPARK_RUNGS: [usize; SPARK_GROUPS.len() + 1] = {
    let mut rungs = [0; SPARK_GROUPS.len() + 1];
    let mut at = 0;
    while at < SPARK_GROUPS.len() {
        rungs[at] = HISTORY_BUCKETS / SPARK_GROUPS[at];
        at += 1;
    }
    rungs
};

/// Where [`SPARK_RUNGS`] keeps the rung that draws no sparkline at all.
const SPARK_NONE: usize = SPARK_GROUPS.len();

// Derived rather than written out and then asserted equal, which is the shape this
// replaced.
const _: () = {
    let mut at = 1;
    while at < SPARK_GROUPS.len() {
        assert!(
            SPARK_GROUPS[at] > SPARK_GROUPS[at - 1],
            "the sparkline groupings are not strictly ascending, so the rung \
             ladder derived from them is not widest-first"
        );
        at += 1;
    }
};

// The divisor property is still asserted, because it is what [`spark_of`] rests on and
// it is worth stating where the reliance is rather than one crate over.
const _: () = {
    let mut rung = 0;
    while rung < SPARK_RUNGS.len() {
        assert!(
            SPARK_RUNGS[rung] == 0 || HISTORY_BUCKETS.is_multiple_of(SPARK_RUNGS[rung]),
            "a sparkline rung does not divide the source resolution, so its \
             newest column would cover less time than the rest"
        );
        rung += 1;
    }
};

/// Columns `buckets` of sparkline occupy at this rung.
const fn spark_cells(buckets: usize, glyphs: Glyphs) -> usize {
    buckets.div_ceil(glyphs.density())
}

// The rounding is asserted rather than only documented, because nothing that runs can
// reach it.
const _: () = {
    assert!(
        spark_cells(7, Glyphs::Braille) == 4,
        "an odd window rounds up"
    );
    assert!(
        spark_cells(1, Glyphs::Braille) == 1,
        "one bucket keeps a cell"
    );
    assert!(
        spark_cells(0, Glyphs::Braille) == 0,
        "no buckets take no cells"
    );
    assert!(
        spark_cells(8, Glyphs::Block) == 8,
        "the floor is the identity"
    );
};

/// The pulse, widest rung first.
const PULSE_RUNGS: [&str; 2] = ["●", ""];

/// The note mark's slot, widest rung first. Columns and not a glyph, because all
/// three of the glyphs [`mark_glyph`] chooses between are one column and which
/// one is drawn is the file's business rather than the layout's.
const MARK_RUNGS: [usize; 2] = [1, 0];

/// One slice of a file, whatever it holds.
const HEAT_SLICE: char = '■';

/// What separates the pinned file list from the diff under it.
const RULE: char = '─';

/// The filled part of a scrollbar: where in the whole you are looking.
const BAR_THUMB: char = '█';

/// The unfilled part, which is drawn rather than left blank.
const BAR_TRACK: char = '│';

/// The step button at the top of a bar, and the one at the bottom.
const STEP_UP: char = '▲';
const STEP_DOWN: char = '▼';

/// The mark after the position token, saying a list lives behind it: the small sibling
/// of [`STEP_DOWN`], the step buttons having taught that a solid triangle is a thing to
/// press. A glyph earns its cell by being on screen at rest, which a hover mark cannot
/// do. No degradation rung, for [`DISMISS`]'s reason.
const OPENS: char = '▾';

/// The same while it is open, so the token says how to put it away.
const OPENED: char = '▴';

/// Rows a stepped bar spends on buttons: one at each end.
const STEP_ROWS: u16 = 2;

/// The shortest track that can still express more than one position.
const MIN_TRACK: u16 = 2;

/// The shortest region whose bar carries step buttons.
const STEP_FLOOR: u16 = STEP_ROWS + MIN_TRACK;

/// What marks the row for the file the diff is currently inside.
const CARET: &str = "▸";

/// How many slices the heat strip may show, widest rung first.
const HEAT_RUNGS: [usize; 5] = [
    HEAT_BUCKETS,
    HEAT_BUCKETS / 2,
    HEAT_BUCKETS / 4,
    HEAT_BUCKETS / 8,
    0,
];

// Asserted rather than documented, because a rung that does not divide the source is
// silent.
const _: () = {
    let mut rung = 0;
    while rung < HEAT_RUNGS.len() {
        assert!(
            HEAT_RUNGS[rung] == 0 || HEAT_BUCKETS.is_multiple_of(HEAT_RUNGS[rung]),
            "a heat rung does not divide the source resolution, so its last \
             slice would cover fewer lines than the rest"
        );
        rung += 1;
    }
};

/// Columns a path keeps before any glance element is allowed to exist.
const MIN_PATH_WIDTH: usize = 12;

/// Columns the kind letter and its gap take at the head of every file row.
const KIND_WIDTH: usize = 2;

/// The narrowest a file row can be and still name its own file.
const ROW_FLOOR: usize = KIND_WIDTH + MIN_PATH_WIDTH;

/// What stands between a content row's sigil and the line itself.
const SIGIL_GAP: &str = " ";

/// Columns a content row spends on the sigil and the gap after it.
const SIGIL_WIDTH: usize = 1 + SIGIL_GAP.len();

/// Columns before a content row's first character of line, gutter included.
pub(crate) const fn line_origin(gutter: usize) -> usize {
    if gutter == 0 {
        SIGIL_WIDTH
    } else {
        gutter + 1 + SIGIL_WIDTH
    }
}

/// Rows of air the body opens with, under the header.
const LEAD_ROWS: usize = 1;

/// The smallest body a second footer line may leave behind.
const MIN_BODY: u16 = 2;

/// The deepest pinned file list drawn below the rung above it.
pub const LIST_SETTLED: usize = 6;

/// Rows of pane the list is owed one row of map for, above [`LIST_SETTLED`].
const LIST_SHARE: usize = 4;

/// Rows of list a pane this tall is generous enough to afford.
const fn deep_of(height: u16) -> usize {
    height as usize / LIST_SHARE
}

/// Rows the pinned file list may take on a pane this tall, before the rule.
const fn list_cap(height: u16) -> usize {
    let deep = deep_of(height);
    if deep > LIST_SETTLED {
        deep
    } else {
        LIST_SETTLED
    }
}

/// Columns the caret glyph itself occupies.
const CARET_WIDTH: usize = 1;

/// Columns the caret takes off the pinned list's own row.
const fn caret_gutter(pane: u16) -> usize {
    CARET_WIDTH.saturating_sub(inset_of(pane) as usize)
}

/// Whether a pane this wide can afford the caret at all.
const fn affords_caret(available: u16, pane: u16) -> bool {
    planning_width(available, pane, caret_gutter(pane) as u16) as usize >= ROW_FLOOR
}

/// Columns a scrollbar costs the region it is drawn beside.
const BAR_WIDTH: usize = reserved(1);

/// The narrowest region that can afford a scrollbar.
const BAR_FLOOR: usize = BAR_WIDTH + ROW_FLOOR;

/// Whether a pane of `width` can afford a scrollbar at all.
const fn affords_bar(width: u16) -> bool {
    width as usize >= BAR_FLOOR
}

/// The pane's whole margin, both sides counted together: blank columns it keeps
/// between its own edge and any glyph. Widest pane first. `SPEC.md` §11.1.
const MARGIN_RUNGS: [(u16, u16); 4] = [(80, 4), (79, 3), (44, 2), (43, 1)];

/// The margin a pane this wide takes, both sides together.
const fn margin_of(pane: u16) -> u16 {
    let mut rung = 0;
    while rung < MARGIN_RUNGS.len() {
        let (from, cells) = MARGIN_RUNGS[rung];
        if pane >= from {
            return cells;
        }
        rung += 1;
    }
    // Under every rung, which is where I6's forty-column pane lands.
    0
}

/// The blank columns the pane keeps on its left and on its right.
const fn margins_of(pane: u16) -> (u16, u16) {
    let total = margin_of(pane);
    (total.div_ceil(2), total / 2)
}

/// The column a pane this wide begins drawing text at.
const fn inset_of(pane: u16) -> u16 {
    margins_of(pane).0
}

/// The columns of `area` a glyph may use, given a pane's margins. Shared with
/// [`Painter::text_area`]: two derivations of one inset come apart unseen.
const fn text_within(area: Rect, margins: (u16, u16)) -> Rect {
    Rect {
        x: area.x.saturating_add(margins.0),
        width: area
            .width
            .saturating_sub(margins.0)
            .saturating_sub(margins.1),
        ..area
    }
}

/// The cells `width` columns of text take at the right edge of `area`, or none
/// where the text is empty or wider than the area. Shared with [`note_cells`],
/// so an effect over the status word covers the cells the word was drawn in.
fn flush_right(area: Rect, width: usize) -> Option<Rect> {
    let width = u16::try_from(width)
        .ok()
        .filter(|width| (1..=area.width).contains(width))?;
    Some(Rect::new(area.x + area.width - width, area.y, width, 1))
}

/// Where a row's glyphs go inside `region`: inset from the left, across the
/// width the region is planned against. The one place that is derived: the span
/// [`regions`] publishes, the rows `Painter::body` draws, and [`Body::diff_width`],
/// which is what the walk wraps a line at, all come from here.
///
/// The bar's reserve is charged whether or not a bar is drawn, and that is not a
/// rounding: whether one is drawn is decided from the rows the walk produced, and
/// the walk needs this width to produce them. Charging it only where a bar
/// appears would make how wide a line wraps a fact about how long the file is.
fn content_span(region: Rect, pane: Rect) -> Rect {
    Rect {
        x: region.x.saturating_add(inset_of(pane.width)),
        width: planning_width(region.width, pane.width, 0),
        ..region
    }
}

/// The pane width from which the pinned list may become a left rail beside
/// the diff rather than a strip above it. `SPEC.md` §11.2 B14.
const RAIL_FROM: u16 = 139;

/// Path columns the rail keeps beside a settled glance cluster.
const RAIL_PATH: usize = MIN_PATH_WIDTH * 2;

/// The narrowest rail worth drawing.
const RAIL_FLOOR: u16 =
    (BAR_WIDTH + inset_of(RAIL_FROM) as usize + KIND_WIDTH + RAIL_PATH + SETTLED_CELLS) as u16;

/// The share of a wide pane the rail takes, above [`RAIL_FLOOR`].
const RAIL_SHARE: u16 = 3;

/// Whether a pane this wide draws the list as a rail beside the diff.
const fn affords_rail(pane: u16) -> bool {
    pane >= RAIL_FROM
}

/// Columns the rail takes on a pane it is drawn on.
const fn rail_of(pane: u16) -> u16 {
    let share = pane / RAIL_SHARE;
    if share > RAIL_FLOOR {
        share
    } else {
        RAIL_FLOOR
    }
}

// What the rail's floor promises, asserted where nothing that runs can reach it.
const _: () = {
    assert!(
        planning_width(RAIL_FLOOR, RAIL_FROM, 0) as usize == KIND_WIDTH + RAIL_PATH + SETTLED_CELLS,
        "the narrowest rail is exactly a kind letter, a path and the settled \
         glance cluster, which is the sum RAIL_FLOOR is written as"
    );
    assert!(
        rail_of(RAIL_FROM) == RAIL_FLOOR,
        "the share overtakes the floor at the width the rail arrives at, so the \
         floor is not what the first rail is"
    );
    // The diff keeps the settled cluster on its own headings at the narrowest pane a
    // rail is drawn on, which is the other half of what makes the arrival width cost no
    // rung.
    assert!(
        planning_width(RAIL_FROM - RAIL_FLOOR, RAIL_FROM, 0) as usize
            >= SETTLED_CELLS + MIN_PATH_WIDTH,
        "the first rail leaves the diff too little for the glance cluster its \
         headings drew one column of pane ago"
    );
    // The caret's affordance reads the region and not the pane.
    assert!(
        !affords_caret(16, 200),
        "a region too narrow for a row still licensed the caret because the pane \
         it sits on is wide"
    );
    assert!(
        affords_caret(200, 200),
        "a pane that is its own region stopped affording the caret"
    );
};

/// Columns the frame time's number gets, whatever it says.
const FRAME_NUMBER: usize = 5;

/// What follows the number, so a bare duration is not left saying what it timed.
const FRAME_LABEL: &str = " frame";

/// What a frame time occupies once it is drawn at all.
const FRAME_CELL: usize = FRAME_NUMBER + FRAME_LABEL.len();

/// Columns the memory readout gets, whatever it says.
const MEMORY_CELL: usize = 6;

/// What separates two facts drawn beside each other on the status bar.
const CELL_GAP: &str = "  ";

/// Shown on the footer while the viewport is moving itself.
const FOLLOWING: &str = "follow ▶";

/// The marker inside [`FOLLOWING`], which is drawn green where the word beside
/// it stays dim.
const FOLLOW_MARK: char = '▶';

/// What joins two facts drawn on one line.
const FACT_SEPARATOR: &str = " · ";

/// What the body says when there is no diff at all.
const NOTHING_CHANGED: &str = "no unstaged changes";

/// The same, for a pane showing both runs.
const NOTHING_ANYWHERE: &str = "no staged or unstaged changes";

/// The same, for a pane standing at one commit that changed nothing.
const NOTHING_IN_THE_COMMIT: &str = "nothing in this commit";

/// The narrowest the text column may get before line numbers are dropped.
const MIN_TEXT_WIDTH: usize = 24;

/// What the monitor is doing, which is the mockup's `watching` and the set that
/// word implies.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Mode {
    /// The watch is live, so the screen follows the working tree.
    #[default]
    Watching,
    /// The watch never armed, or it ended, so this is a still picture.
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
}

/// The header's pulse, as drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Beat {
    /// One glyph a cell, oldest first.
    pub cells: String,
    /// Whether something was written recently enough to draw it bright.
    pub hot: bool,
}

/// `N/M`, or nothing at all when there is no diff to be positioned within.
fn position_of(file: usize, files: usize) -> String {
    if files == 0 {
        String::new()
    } else {
        // Saturating because [`View`] has public fields and [`render`] is public,
        // so nothing stops a caller handing over a position past the end of its
        // own file list. [`View::collect`] always clamps, but the type does not.
        format!("{}/{files}", file.saturating_add(1))
    }
}

/// The state's ladder, widest rung first: the notes count before the position
/// and the follow marker, and the first fact a narrowing footer gives up, since
/// the other two are about where the reader is and the count is about what they
/// left behind.
fn state_rungs(following: bool, position: &str, notes: NoteCount) -> Vec<String> {
    let mut rungs = position_rungs(following, position);
    let counted = count_cell(notes.total, notes.adrift);
    if !counted.is_empty() {
        let widest = match rungs.first().map(String::as_str) {
            Some("") | None => counted,
            Some(widest) => format!("{counted}{CELL_GAP}{widest}"),
        };
        rungs.insert(0, widest);
    }
    rungs
}

/// The position's own ladder, widest rung first and an empty rung last.
fn position_rungs(following: bool, position: &str) -> Vec<String> {
    let mut rungs = Vec::with_capacity(3);
    match (following, position.is_empty()) {
        // `follow ▶ ` with nothing after it would read as a truncation rather
        // than a state, so a clean worktree gets the marker on its own.
        (true, false) => {
            rungs.push(format!("{FOLLOWING}  {position}"));
            rungs.push(FOLLOWING.to_owned());
        }
        (true, true) => rungs.push(FOLLOWING.to_owned()),
        (false, false) => rungs.push(position.to_owned()),
        (false, true) => {}
    }
    rungs.push(String::new());
    rungs
}

/// What a frame cost, in [`FRAME_CELL`] columns exactly.
fn frame_cell(cost: Duration) -> String {
    let micros = cost.as_micros();
    let number = if micros < 9_950 {
        format!("{:.1}ms", micros as f64 / 1000.0)
    } else if micros < 999_500 {
        format!("{}ms", (micros as f64 / 1000.0).round() as u64)
    } else {
        ">1s".to_owned()
    };
    fixed_width(
        format!("{number:>FRAME_NUMBER$}{FRAME_LABEL}"),
        FRAME_CELL,
        "frame",
    )
}

/// Hand back a status-bar cell, having checked it is the width it claims.
fn fixed_width(cell: String, columns: usize, what: &str) -> String {
    debug_assert_eq!(
        width_of(&cell),
        columns,
        "the {what} cell is fixed width, and {cell:?} is not {columns} columns"
    );
    cell
}

/// Resident set size, in [`MEMORY_CELL`] columns exactly.
fn memory_cell(bytes: u64) -> String {
    const MIB: u64 = 1024 * 1024;
    let mib = bytes / MIB;
    // A gibibyte is more than forty times what I3 measures this process at, so past it
    // the sigil says the only thing worth saying: something is very wrong, and the
    // figure is not the interesting part.
    let token = if mib > 999 {
        ">1GiB".to_owned()
    } else {
        format!("{mib}MiB")
    };
    fixed_width(format!("{token:>MEMORY_CELL$}"), MEMORY_CELL, "memory")
}

/// The diagnostics ladder, widest rung first.
fn diagnostic_rungs(frame: Option<Duration>, memory: Option<u64>) -> Vec<String> {
    let mut rungs = Vec::with_capacity(3);
    match (frame.map(frame_cell), memory.map(memory_cell)) {
        (Some(frame), Some(memory)) => {
            rungs.push(format!("{frame}{CELL_GAP}{memory}"));
            rungs.push(frame);
        }
        (Some(frame), None) => rungs.push(frame),
        // Memory without a frame time is the first paint on every platform, and it
        // draws nothing rather than the memory cell alone.
        (None, _) => {}
    }
    rungs.push(String::new());
    rungs
}

/// What the header's right-hand side holds in `room` columns, and the order the
/// three contend in.
///
/// One slot. A dead watch takes it whatever else is true, since a total that
/// cannot update is a number going stale in front of the reader; then the run's
/// total, which is the one figure no amount of looking at the rows adds up; then
/// the word, so the side is never blank. A total of nothing is not a total, which
/// is what leaves an empty tree the word rather than `+0 -0`, and a total wider
/// than the room falls to the word rather than to nothing, so a pane too narrow
/// to count still says whether it is live.
/// What the header's right side says, decided before any of it is inked. Split from the
/// drawing because the left ladder is chosen against the columns this takes and
/// [`regions`] reaches that answer with no theme: ink never changes a width, and a
/// derivation believing otherwise is how the token's cells stop being a click's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Right {
    /// The mode word.
    Word,
    /// The run's total, which only fits where it fits.
    Total {
        /// Lines the run adds.
        added: u32,
        /// Lines it loses.
        removed: u32,
    },
}

impl Right {
    /// Which of the two this frame draws.
    fn of(view: &View, chrome: &Chrome, room: usize, edge: usize) -> Self {
        if chrome.mode == Mode::Lost {
            return Self::Word;
        }
        let Some(Churn { added, removed, .. }) =
            view.churn.filter(|run| run.added > 0 || run.removed > 0)
        else {
            return Self::Word;
        };
        let total = Self::Total { added, removed };
        if total.width(chrome, edge) > room {
            return Self::Word;
        }
        total
    }

    /// Columns it occupies, the trailing edge included.
    fn width(self, chrome: &Chrome, edge: usize) -> usize {
        match self {
            Self::Word => width_of(chrome.mode.word()),
            Self::Total { added, removed } => {
                width_of(&total_cells(added, removed).concat()) + edge
            }
        }
    }

    /// The cells, with their ink.
    fn parts(self, chrome: &Chrome, theme: &Theme, edge: usize) -> Vec<(String, Style)> {
        match self {
            Self::Word => {
                let ink = if chrome.mode == Mode::Lost {
                    theme.alert
                } else {
                    theme.chrome_dim
                };
                vec![(chrome.mode.word().to_owned(), ink)]
            }
            // Each half on the anchor the rows' counts cell gives its half: two
            // numbers are read against each other by their sigils, not by their last
            // digit. One wider than a cell grows left and pushes the other, the total
            // being drawn whole.
            Self::Total { added, removed } => {
                let [plus, gap, minus] = total_cells(added, removed);
                vec![
                    (plus, theme.added),
                    (gap, theme.chrome_dim),
                    (minus, theme.removed),
                    (" ".repeat(edge), theme.chrome_dim),
                ]
            }
        }
    }
}

/// A total's halves and the blank between them, `-M` on the anchor the rows'
/// counts cell gives it.
fn total_cells(added: u32, removed: u32) -> [String; 3] {
    let minus = format!("-{removed}");
    let gap = " ".repeat(COUNT_CELL.saturating_sub(width_of(&minus)) + 1);
    [format!("+{added}"), gap, minus]
}

/// The columns between the chrome's right edge and the one a file row's counts
/// cell ends at, read off [`planning_width`] so the two cannot drift apart.
const fn counts_edge(pane: u16, trailing: u16) -> usize {
    let rows = planning_width(pane, pane, 0).saturating_add(inset_of(pane));
    pane.saturating_sub(trailing).saturating_sub(rows) as usize
}

/// How much of the tree the pane is keeping from the reader, wherever it went.
///
/// The header and the empty state both draw it, and two counts of it one row
/// apart and disagreeing is worse on a glance than either alone.
fn hidden_of(view: &View, chrome: &Chrome) -> usize {
    view.hidden + chrome.elsewhere.hidden
}

/// The facts about the tree, in the order a narrowing header gives them up.
///
/// `N binary` says how much of the run the total leaves out and `N hidden` how
/// much of the tree the count itself does; both draw only where there is some,
/// and hidden is given up first of the two, being the one fact here the reader
/// configured. The staged total is owed whenever the run is on, zero included.
fn facts_of(files: usize, binary: usize, hidden: usize, staged: Option<usize>) -> Vec<String> {
    if files == 0 && hidden == 0 {
        return Vec::new();
    }
    let mut facts = vec![format!("{files} changed")];
    if binary > 0 {
        facts.push(format!("{binary} binary"));
    }
    if hidden > 0 {
        facts.push(format!("{hidden} hidden"));
    }
    if let Some(staged) = staged {
        facts.push(format!("{staged} staged"));
    }
    facts
}

/// The header's left-hand side, widest rung first.
///
/// `vigia · 3 changed`, then the worktree name alone. Both rungs are facts about
/// the tree, which is what puts them on one side (`SPEC.md` §11.1).
///
/// The count is the rung that drops and the name is the token that marks its
/// edge. The count goes first because the name is the one header fact a reader
/// cannot recover from the body, and because B3's empty state leans on it.
///
/// This ladder does not end in an empty rung, unlike every other one here, so it
/// needs [`widest_fitting_or_last`] rather than [`widest_fitting`]. A worktree
/// that draws no name gets the count and no separator: a separator is owed only
/// where both facts exist.
///
/// A name is *drawn* rather than merely non-empty or non-zero-width. `len` is not
/// width, width is not visibility, and what unicode-width reports is not what the
/// buffer agrees to write — `ratatui` drops a grapheme containing a control before
/// it reaches a cell, and zero-width, whitespace and control names are all legal
/// directory names. `U+2800` and `U+115F` escape deliberately: they draw a real
/// glyph that happens to be blank, and whether a font inks something is not a
/// question this process can ask.
fn header_left(chrome: &Chrome, view: &View) -> Vec<(String, Option<usize>)> {
    let (worktree, branch, position) = (
        chrome.worktree.as_str(),
        chrome.branch.as_deref(),
        chrome.position.as_str(),
    );
    let open = chrome.positions.is_some();
    let (files, staged) = (view.files, chrome.staged);
    let binary = view.churn.map_or(0, |run| run.binary);
    let hidden = hidden_of(view, chrome);
    let facts = facts_of(files, binary, hidden, staged);
    let mut rungs = Vec::with_capacity(facts.len() + 2);

    // The branch is drawn always, rather than on the empty state alone.
    let named = branch.map(str::trim).filter(|branch| !branch.is_empty());

    let shown = worktree_name(worktree);
    // Measured rather than tested for emptiness: a worktree called `a zero-width
    // space` is a non-empty string that draws nothing, and joining it would lead
    // the pane with a separator that has nothing on its left to join.
    let name = (width_of(shown.trim()) != 0).then_some(shown.as_str());
    // With another worktree to list, the chevron rides the name on every rung that
    // keeps the name, and goes only when the name is cut.
    let marked = name.and_then(|name| name_text(chrome, name, false));
    let lead_name = marked.as_deref().or(name);
    // Widest first, dropping one fact per rung in the order §11.1 rules: rightmost
    // first, because each qualifies the one before it, then the branch, then the
    // name, which B3's empty state leans on to say which repository this is.
    let kept: Vec<&str> = facts.iter().map(String::as_str).collect();
    // The columns before the token, counted rather than searched for: a worktree
    // may legally be named the same thing the token spells, and finding the word in
    // the joined line would then mark the wrong cells.
    let rung = |kept: &[&str], branch: Option<&str>, standing: Option<&str>| {
        let lead: Vec<&str> = lead_name
            .into_iter()
            .chain(branch)
            .filter(|fact| !fact.is_empty())
            .collect();
        let at = standing.filter(|token| !token.is_empty()).map(|_| {
            lead.iter()
                .map(|fact| width_of(fact) + width_of(FACT_SEPARATOR))
                .sum()
        });
        let text = lead
            .into_iter()
            .chain(standing)
            .chain(kept.iter().copied())
            .filter(|fact| !fact.is_empty())
            .collect::<Vec<_>>()
            .join(FACT_SEPARATOR);
        (text, at)
    };

    // The chevron travels with the word, because the thing a click opens is the
    // token and not the two columns after it, and a rung that kept one without the
    // other would offer half a target.
    let token = format!("{position} {}", if open { OPENED } else { OPENS });
    // `current` names the pane a reader already has, so the token drops first; say
    // anything else and it outlives every fact on this side, the branch included:
    // a pane that stops naming where it stands reads exactly like the live one.
    let standing = Some(token.as_str());
    if position == vigia_core::Standing::CURRENT {
        // One rung with it, then today's whole ladder without it. Pushed with no
        // fact to qualify too: a tree with nothing in it is still standing somewhere.
        rungs.push(rung(&kept, named, standing));
        for end in (1..=kept.len()).rev() {
            rungs.push(rung(&kept[..end], named, None));
        }
        if named.is_some() {
            rungs.push(rung(&[], named, None));
        }
    } else {
        for end in (1..=kept.len()).rev() {
            rungs.push(rung(&kept[..end], named, standing));
        }
        rungs.push(rung(&[], named, standing));
        if named.is_some() {
            rungs.push(rung(&[], None, standing));
        }
    }
    if let Some(marked) = &marked {
        rungs.push((marked.clone(), None));
    }
    rungs.push((name.unwrap_or_default().to_owned(), None));
    // The pulse drops first, ahead of every fact: its rung is the widest.
    if let (Some(name), Some(marked)) = (name, &marked)
        && let Some(pulsed) = name_text(chrome, name, true)
        && let Some((text, at)) = rungs.first()
        && let Some(rest) = text.strip_prefix(marked.as_str())
    {
        let shift = width_of(&pulsed) - width_of(marked);
        let rung = (format!("{pulsed}{rest}"), at.map(|at| at + shift));
        rungs.insert(0, rung);
    }
    rungs
}

/// The header's name through its chevron, with the pulse's cells when `pulsed`,
/// or `None` without another worktree. The one spelling the ladder, the pointer
/// and the pulse's position read.
fn name_text(chrome: &Chrome, name: &str, pulsed: bool) -> Option<String> {
    let beat = chrome.pulse.as_ref()?;
    let chevron = worktrees_chevron(chrome);
    Some(if pulsed {
        format!("{name} {} {chevron}", beat.cells)
    } else {
        format!("{name} {chevron}")
    })
}

/// The chevron after the header's name, which says the worktree menu opens there.
fn worktrees_chevron(chrome: &Chrome) -> char {
    if chrome.worktrees.is_some() {
        OPENED
    } else {
        OPENS
    }
}

/// Where the header's name token lands, the name through its chevron, or `None`
/// on a rung that cut the name. The one derivation the painter, the
/// pointer and the menu's notch read; `notched` asks for the notch, which also
/// needs a separator after the token.
fn name_token(
    area: Rect,
    chrome: &Chrome,
    view: &View,
    margins: (u16, u16),
    rungs: &[(String, Option<usize>)],
    notched: bool,
) -> Option<Token> {
    if area.width == 0 || area.height == 0 {
        return None;
    }
    let (text, room) = left_room(area, chrome, view, margins);
    let at = fitting_at(rungs.len(), |at| width_of(&rungs[at].0), room);
    let token = name_text(chrome, &worktree_name(&chrome.worktree), at == 0)?;
    rungs[at].0.starts_with(&token).then_some(())?;
    // The notch's right corner takes the separator after the token, so a rung
    // with nothing after it has no notch.
    let after = &rungs[at].0[token.len()..];
    (!notched || after.starts_with(FACT_SEPARATOR)).then_some(())?;
    let end = text.x.saturating_add(text.width);
    let width = u16::try_from(width_of(&token)).ok()?;
    Some(Token {
        left: text.x,
        row: text.y,
        width: width.min(end.saturating_sub(text.x)),
    })
}

/// Where the pulse's cells land, when the drawn rung carries them.
fn pulse_at(
    area: Rect,
    chrome: &Chrome,
    view: &View,
    margins: (u16, u16),
    rungs: &[(String, Option<usize>)],
) -> Option<u16> {
    let name = worktree_name(&chrome.worktree);
    let pulsed = name_text(chrome, &name, true)?;
    let (text, left) = left_room(area, chrome, view, margins);
    // The pulse rides only the widest rung, which header_left puts first, and only
    // when a name led it there.
    let at = fitting_at(rungs.len(), |at| width_of(&rungs[at].0), left);
    let carried = rungs
        .first()
        .is_some_and(|(rung, _)| rung.starts_with(&pulsed));
    (at == 0 && carried).then(|| text.x + u16::try_from(width_of(&name)).unwrap_or(u16::MAX) + 1)
}

/// The header's text area, and the columns its right side leaves the ladder: the
/// two steps the painter takes, laid out right side first.
fn left_room(area: Rect, chrome: &Chrome, view: &View, margins: (u16, u16)) -> (Rect, usize) {
    let header = Rect { height: 1, ..area };
    let text = text_within(header, margins);
    let edge = counts_edge(area.width, margins.1);
    let room = usize::from(text.width);
    let right = Right::of(view, chrome, room, edge).width(chrome, edge);
    let taken = flush_right(text, right).map_or(0, |_| right + 1);
    (text, room.saturating_sub(taken))
}

/// Where the header's position token lands, or `None` on a rung that dropped it. **The
/// one derivation**: the painter marks these cells and [`regions`] tells the pointer
/// about them, and two answers would disagree in silence, invisibly at eighty columns.
fn position_token(area: Rect, chrome: &Chrome, view: &View, margins: (u16, u16)) -> Option<Token> {
    token_in(area, chrome, view, margins, &header_left(chrome, view))
}

/// The same, for a caller holding the ladder already. The painter is one: letting it
/// rebuild the ladder to find the token put a third build on every hovered frame.
fn token_in(
    area: Rect,
    chrome: &Chrome,
    view: &View,
    margins: (u16, u16),
    rungs: &[(String, Option<usize>)],
) -> Option<Token> {
    if area.width == 0 || area.height == 0 {
        return None;
    }
    let (text, room) = left_room(area, chrome, view, margins);
    let (drawn, at) = chosen_rung(rungs, room)?;
    let at = u16::try_from(at).ok()?;
    let token = token_of(chrome);
    let width = u16::try_from(width_of(&token)).ok()?;
    // Clipped against what the row can actually hold: a rung fits by construction,
    // but the cells a pointer is told about may never run past the text area.
    let left = text.x.checked_add(at)?;
    let end = text.x.saturating_add(text.width);
    (left < end && !drawn.is_empty()).then(|| Token {
        left,
        row: text.y,
        width: width.min(end - left),
    })
}

/// What the token spells on this frame, chevron included.
fn token_of(chrome: &Chrome) -> String {
    format!(
        "{} {}",
        chrome.position,
        if chrome.positions.is_some() {
            OPENED
        } else {
            OPENS
        }
    )
}

/// The rung a ladder draws in `room`, and where its token sits. By index, which
/// [`widest_fitting_or_last`] cannot hand back: two rungs can spell the same thing and
/// only one carries the offset that applies.
fn chosen_rung(rungs: &[(String, Option<usize>)], room: usize) -> Option<(&str, usize)> {
    let at = fitting_at(rungs.len(), |at| width_of(&rungs[at].0), room);
    let (text, token) = rungs.get(at)?;
    Some((text.as_str(), (*token)?))
}

/// The one body line a worktree with no changes gets: which comparison found
/// nothing, then where the rest of the work went.
///
/// A pattern that ate every change owns the first clause, because at a width
/// that drops the header's count this row is the only thing left on screen.
fn empty_state_with(
    position: &str,
    reading: Reading,
    staged: Option<usize>,
    elsewhere: usize,
    hidden: usize,
) -> String {
    let historic = position != vigia_core::Standing::CURRENT;
    let held = match (hidden, staged, historic) {
        // The words name the comparison: `no unstaged changes` under `since main`
        // describes a walk this frame did not make. Only one of the two tokens reads
        // as a clause, and the id is on the header above, so the other points.
        (0, _, true) if !reading.is_live() => NOTHING_IN_THE_COMMIT.to_owned(),
        (0, _, true) => format!("no changes {position}"),
        (0, Some(_), false) => NOTHING_ANYWHERE.to_owned(),
        (0, None, false) => NOTHING_CHANGED.to_owned(),
        (hidden, _, _) => format!("{hidden} hidden"),
    };
    match (staged, elsewhere) {
        (None, n) if n > 0 => format!("{held}{FACT_SEPARATOR}{n} staged"),
        _ => held,
    }
}

/// One file heading's parts, gathered so [`Painter::file_row`] takes a shape
/// rather than seven positional arguments that a caller could transpose.
struct Heading<'r> {
    /// Which run this row is in, or `None` where no gutter column exists.
    origin: Option<Origin>,
    kind: char,
    path: &'r str,
    from: Option<&'r str>,
    churn: Option<(u32, u32)>,
    spark: &'r [u32; HISTORY_BUCKETS],
    recency: Recency,
    /// Whether the newest burst named this file, which is what carries the `●`.
    newest: bool,
    heat: &'r [HeatBucket; HEAT_BUCKETS],
    /// What this file's notes put on the row and inside its strip.
    notes: FileNotes,
}

impl<'r> Heading<'r> {
    /// Borrow a heading from the entry either region holds.
    fn of(entry: &'r FileEntry, grouped: bool) -> Self {
        Self {
            origin: grouped.then_some(entry.origin),
            kind: entry.kind,
            path: &entry.path,
            from: entry.from.as_deref(),
            churn: entry.churn,
            spark: &entry.spark,
            recency: entry.recency,
            newest: entry.newest,
            heat: &entry.heat,
            notes: entry.notes,
        }
    }
}

/// Whether a region showing `span` of `of` has anywhere to scroll.
fn scrollable(span: u64, of: u64) -> bool {
    of != 0 && span < of
}

/// What a region's scrollbar is, before anything is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bar {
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
    fn drawn(self) -> bool {
        !matches!(self, Self::None)
    }

    /// `at` less the column this bar takes, when it takes one.
    fn narrows(self, at: Rect) -> Rect {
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
    fn region(self, at: Rect) -> Region {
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
fn bar_for(wide: bool, rows: u16, span: u64, of: u64) -> Bar {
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
const fn planning_width(available: u16, pane: u16, caret: u16) -> u16 {
    available
        .saturating_sub(BAR_WIDTH as u16)
        .saturating_sub(inset_of(pane))
        .saturating_sub(caret)
}

/// Columns something of `width` costs on the right-hand side of a row.
const fn reserved(width: usize) -> usize {
    if width == 0 { 0 } else { width + 1 }
}

/// Narrow `right` past a slot `width` columns wide, drawn or not.
fn past(right: &mut Rect, width: usize) {
    right.width = right.width.saturating_sub(reserved(width) as u16);
}

/// The glyph a file row's note mark draws for each state.
///
/// `↳` is [`WRAPPED`], the same glyph that opens the agent's answer under the
/// line it answers, so a row points at the surface it is about rather than
/// inventing a second vocabulary for it.
const fn mark_glyph(mark: NoteMark) -> char {
    match mark {
        NoteMark::Waiting => NOTE_ICON,
        NoteMark::Replied => WRAPPED,
        NoteMark::Resolved => RESOLVED_ICON,
    }
}

/// Whether this file has any heat strip to draw at all.
fn has_heat(buckets: &[HeatBucket; HEAT_BUCKETS]) -> bool {
    buckets.iter().any(|bucket| bucket.total() > 0)
}

/// Columns one half of the counts cell occupies, whatever that half says. Public
/// because the suite holds the list's own totals against it, the two being laid out
/// against one field and drawn a dozen rows apart.
pub const COUNT_CELL: usize = 5;

/// Every shape a file row's right-hand side may take, widest first.
const ROW_LAYOUTS: [Columns; 11] = [
    Columns::new(
        COUNT_CELL,
        MARK_RUNGS[0],
        PULSE_RUNGS[0],
        HEAT_RUNGS[0],
        SPARK_RUNGS[0],
    ),
    Columns::new(
        COUNT_CELL,
        MARK_RUNGS[0],
        PULSE_RUNGS[0],
        HEAT_RUNGS[1],
        SPARK_RUNGS[0],
    ),
    Columns::new(
        COUNT_CELL,
        MARK_RUNGS[0],
        PULSE_RUNGS[0],
        HEAT_RUNGS[1],
        SPARK_RUNGS[1],
    ),
    SETTLED,
    Columns::new(
        COUNT_CELL,
        MARK_RUNGS[0],
        PULSE_RUNGS[0],
        HEAT_RUNGS[2],
        SPARK_RUNGS[2],
    ),
    Columns::new(
        COUNT_CELL,
        MARK_RUNGS[0],
        PULSE_RUNGS[0],
        HEAT_RUNGS[3],
        SPARK_RUNGS[2],
    ),
    Columns::new(
        COUNT_CELL,
        MARK_RUNGS[0],
        PULSE_RUNGS[0],
        HEAT_RUNGS[3],
        SPARK_NO,
    ),
    Columns::new(
        COUNT_CELL,
        MARK_RUNGS[0],
        PULSE_RUNGS[0],
        HEAT_RUNGS[4],
        SPARK_NO,
    ),
    Columns::new(
        COUNT_CELL,
        MARK_RUNGS[0],
        PULSE_RUNGS[1],
        HEAT_RUNGS[4],
        SPARK_NO,
    ),
    Columns::new(
        COUNT_CELL,
        MARK_RUNGS[1],
        PULSE_RUNGS[1],
        HEAT_RUNGS[4],
        SPARK_NO,
    ),
    Columns::NOTHING,
];

/// The rung that draws no sparkline, named so the table's rows stay one line.
const SPARK_NO: usize = SPARK_RUNGS[SPARK_NONE];

/// The heat slices [`SETTLED`] draws.
const SETTLED_HEAT: usize = HEAT_RUNGS[2];

/// The widest layout below the rung above it.
const SETTLED: Columns = Columns::new(
    COUNT_CELL,
    MARK_RUNGS[0],
    PULSE_RUNGS[0],
    SETTLED_HEAT,
    SPARK_RUNGS[1],
);

/// [`SETTLED`]'s own width, at the glyph rung where it is widest.
const SETTLED_CELLS: usize = reserved(counts_width(COUNT_CELL))
    + reserved(MARK_RUNGS[0])
    + reserved(1)
    + reserved(SETTLED_HEAT)
    + reserved(spark_cells(SPARK_RUNGS[1], Glyphs::Block));

/// The share of a row the glance elements may take, above the settled ladder.
const GLANCE_NUMER: usize = 2;
/// The denominator of [`GLANCE_NUMER`]'s share.
const GLANCE_DENOM: usize = 5;

/// Columns the glance elements may spend on a row this wide, above the settled
/// ladder.
const fn generous_of(width: u16) -> usize {
    width as usize * GLANCE_NUMER / GLANCE_DENOM
}

/// Columns a whole counts cell of `cell`-wide halves occupies, its space included.
const fn counts_width(cell: usize) -> usize {
    if cell == 0 { 0 } else { cell * 2 + 1 }
}

/// One half of a counts cell, right-aligned by its caller into [`COUNT_CELL`].
fn churn_of(sigil: char, lines: u32) -> String {
    let room = COUNT_CELL.saturating_sub(1);
    for (unit, per) in [
        ("", 1u32),
        ("k", 1_000),
        ("M", 1_000_000),
        ("G", 1_000_000_000),
    ] {
        let scaled = lines / per;
        if scaled == 0 && per > 1 {
            // A unit this value is smaller than. Taking it would draw `0k` for
            // 250, which is not an abbreviation but a wrong number.
            continue;
        }
        let text = format!("{scaled}{unit}");
        if text.chars().count() <= room {
            return format!("{sigil}{text}");
        }
    }
    // Unreachable at [`COUNT_CELL`]. Drawn rather than panicked, because a
    // monitor that dies on a number is worse than one that rounds it.
    format!("{sigil}9")
}

/// One half of a file row's counts cell: what it says, and the ink it says it
/// in.
struct Half {
    /// `+42`, `-7`, or nothing where there is no line diff to count.
    text: String,
    /// [`Theme::added`], [`Theme::removed`], or [`Theme::chrome_dim`] where this
    /// half has nothing to say.
    ink: Style,
}

/// The two halves of a file row's counts cell, or empty strings when there is no
/// line diff to count.
fn counts_of(churn: Option<(u32, u32)>, theme: &Theme) -> (Half, Half) {
    let half = |sigil: char, lines: u32, ink: Style| Half {
        text: churn_of(sigil, lines),
        ink: if lines == 0 { theme.chrome_dim } else { ink },
    };
    // Beside `half` rather than inside the arm, and the two are the same rule reached
    // by two routes: a half says nothing when its own count is zero, and both halves
    // say nothing when there is no line diff behind them.
    let empty = || Half {
        text: String::new(),
        ink: theme.chrome_dim,
    };
    match churn {
        Some((added, removed)) => (
            half('+', added, theme.added),
            half('-', removed, theme.removed),
        ),
        None => (empty(), empty()),
    }
}

/// Where each glance element sits on every file row of one region.
#[derive(Clone, Copy)]
struct Columns {
    /// Columns each half of the counts cell occupies, or zero where the pair
    /// does not fit at all. The two halves stand or fall together, because `+42`
    /// with no `-7` beside it reads as a total rather than as half a pair.
    cell: usize,
    /// Columns the note mark is reserved on every row, or zero when none fits.
    mark: usize,
    /// The pulse rung reserved on every row, or empty when none fits.
    pulse: &'static str,
    /// Heat buckets drawn on every row.
    heat: usize,
    /// Sparkline buckets drawn on every row.
    spark: usize,
}

impl Columns {
    /// A row with no room for anything but its path.
    const NOTHING: Self = Self::new(0, 0, "", 0, 0);

    /// Written in the order §11.1 gives the slots, which is priority and not the
    /// order they are drawn in.
    const fn new(cell: usize, mark: usize, pulse: &'static str, heat: usize, spark: usize) -> Self {
        Self {
            cell,
            mark,
            pulse,
            heat,
            spark,
        }
    }

    /// The widest layout a region `width` columns wide both fits and deserves.
    fn plan(width: u16, glyphs: Glyphs) -> Self {
        // Named rather than shadowed, because the docblock above calls them two
        // different questions and the code said `budget` twice.
        let survival = usize::from(width).saturating_sub(ROW_FLOOR);
        // Floored at the settled ladder rather than applied to it, which is what
        // makes every boundary that shipped stay exactly where it was.
        let generous = generous_of(width).max(SETTLED.width(glyphs));
        let budget = survival.min(generous);
        ROW_LAYOUTS
            .iter()
            .copied()
            .find(|layout| layout.width(glyphs) <= budget)
            .unwrap_or(Self::NOTHING)
    }

    /// Columns this layout needs, every gap included.
    fn width(&self, glyphs: Glyphs) -> usize {
        reserved(counts_width(self.cell))
            + reserved(self.mark)
            + reserved(width_of(self.pulse))
            + reserved(self.heat)
            + reserved(spark_cells(self.spark, glyphs))
    }
}

/// What one drawn slice of the heat strip means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heat {
    /// Nothing changed in this slice. Drawn as the track rather than skipped,
    /// because a gap would make the strip's own length ambiguous.
    Cool,
    /// Additions only.
    Added(Band),
    /// Removals only.
    Removed(Band),
    /// Both, which `SPEC.md` §5.1 rules yellow: every alternative paints a
    /// mixed slice as pure, and separating addition from removal by position is
    /// the strip's whole job.
    Mixed(Band),
}

/// How busy one thing is, against whatever the caller measures it against.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Band {
    /// Below a third of the busiest slice.
    Low,
    /// A third or more of it.
    Warm,
    /// Two thirds or more of it.
    Hot,
}

impl Band {
    /// Which band `total` falls in, against the `busiest` the caller chose.
    fn of(total: u32, busiest: u32) -> Self {
        let (total, busiest) = (u64::from(total), u64::from(busiest));
        if total * 3 >= busiest * 2 {
            Self::Hot
        } else if total * 3 >= busiest {
            Self::Warm
        } else {
            Self::Low
        }
    }
}

/// One drawn slice of the heat strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Slice {
    /// What changed in this part of the file.
    heat: Heat,
    /// Whether an unresolved note is pinned inside it. The cell keeps its glyph
    /// and changes ink, because substituting the block would make one slice lie
    /// about its own magnitude.
    noted: bool,
}

/// Re-project a heat map onto `width` slices and classify each one.
///
/// `noted` is folded by presence across a chunk the way the counts are folded by
/// sum: a slice at a narrow rung covers several source buckets and a note in any
/// of them is a note in the slice.
fn heat_at(
    buckets: &[HeatBucket; HEAT_BUCKETS],
    noted: &[bool; HEAT_BUCKETS],
    width: usize,
) -> Vec<Slice> {
    if width == 0 || !has_heat(buckets) {
        return Vec::new();
    }

    // Saturating, because a projection must not be able to kill the pane.
    let group = HEAT_BUCKETS / width;
    let summed: Vec<(HeatBucket, bool)> = buckets
        .chunks(group)
        .zip(noted.chunks(group))
        .map(|(chunk, marks)| {
            let total = chunk
                .iter()
                .fold(HeatBucket::default(), |sum, bucket| HeatBucket {
                    added: sum.added.saturating_add(bucket.added),
                    removed: sum.removed.saturating_add(bucket.removed),
                });
            (total, marks.iter().any(|held| *held))
        })
        .collect();

    let busiest = summed.iter().map(|(b, _)| b.total()).max().unwrap_or(0);
    summed
        .iter()
        .map(|(bucket, noted)| {
            let band = Band::of(bucket.total(), busiest);
            let heat = match (bucket.added > 0, bucket.removed > 0) {
                (false, false) => Heat::Cool,
                (true, false) => Heat::Added(band),
                (false, true) => Heat::Removed(band),
                (true, true) => Heat::Mixed(band),
            };
            Slice {
                heat,
                noted: *noted,
            }
        })
        .collect()
}

/// One bucket of a drawn sparkline: what it says, before how it looks.
#[derive(Clone, Copy)]
enum Bucket {
    /// Nothing was written in this cell's slice of the window.
    Empty,
    /// Written: the glyph [`Glyphs::glyph`] spelled it with, and its stop of the
    /// ramp.
    Written(char, Band, u8),
}

impl Bucket {
    /// What this bucket draws and what it is drawn in, together.
    fn drawn(self, theme: &Theme, glyphs: Glyphs, ramp: Option<&[Color; 8]>) -> (char, Style) {
        match self {
            Self::Empty => (glyphs.glyph(0, 0), theme.spark_track),
            // With a ramp, the stop picks the ink and the band's style keeps
            // any modifier a theme set; without one, the three stops draw what
            // they always drew; see the ladder note on
            // [`Theme::spark_ramp`].
            Self::Written(glyph, band, stop) => {
                let mut style = theme.spark_at(band);
                if let Some(ramp) = ramp {
                    style = style.fg(ramp[usize::from(stop).min(7)]);
                }
                (glyph, style)
            }
        }
    }
}

/// Which level of `levels` a count reaches, against the busiest count on screen.
fn level_to(total: u32, scale: u32, levels: usize) -> usize {
    if scale == 0 || total == 0 || levels == 0 {
        return 0;
    }
    let scaled = (total as u64 * levels as u64).div_ceil(scale as u64) as usize;
    scaled.clamp(1, levels)
}

/// A path's window, re-projected onto `rung` buckets and packed into the cells
/// those buckets are drawn in.
fn spark_of(
    buckets: &[u32; HISTORY_BUCKETS],
    rung: usize,
    scale: Scale,
    glyphs: Glyphs,
) -> [Bucket; HISTORY_BUCKETS] {
    let mut drawn = [Bucket::Empty; HISTORY_BUCKETS];
    // Nothing anywhere on screen has been written, so every bucket is empty and the
    // division below has no denominator.
    if rung == 0 {
        return drawn;
    }
    // Total for a rung wider than the window, and that is a release hazard rather than
    // tidiness.
    let group = HISTORY_BUCKETS / rung;
    if group == 0 {
        return drawn;
    }
    let yardstick = scale.at(group);
    if yardstick == 0 {
        return drawn;
    }
    // Summed into the rung first, then packed into cells, which is two projections
    // rather than one and they answer different questions: the first is how much of the
    // window one drawn bucket covers, the second is how many buckets one terminal cell
    // can hold.
    let mut summed = [0u32; HISTORY_BUCKETS];
    for (at, chunk) in buckets.chunks(group).enumerate() {
        summed[at] = chunk.iter().copied().fold(0, u32::saturating_add);
    }
    // One loop at every rung, and the density is the only thing that moves.
    for (cell, pair) in drawn
        .iter_mut()
        .zip(summed[..rung].chunks(glyphs.density()))
    {
        let (left, right) = (pair[0], pair.get(1).copied().unwrap_or(0));
        // The busier of the pair decides both, and at the block rung the pair is one
        // bucket so this is that bucket.
        let busiest = left.max(right);
        if busiest == 0 {
            continue;
        }
        // Through [`level_to`], which is where the rounding rule lives.
        // Written twice, the rule that keeps one write from drawing as empty
        // could move at one rung and not the other.
        let level = |count: u32| level_to(count, yardstick, glyphs.levels());
        // Against the same `scale` the heights are scaled from, which is `scale_of`'s
        // figure over every bucket on screen rather than over this file.
        let band = Band::of(busiest, yardstick);
        // The ramp stop, from the same figure the heights and the band are
        // scaled from, quantised through the same rounding rule so one write
        // never lands on the ramp's floor colour.
        let stop = (level_to(busiest, yardstick, 8).max(1) - 1) as u8;
        *cell = Bucket::Written(glyphs.glyph(level(left), level(right)), band, stop);
    }
    drawn
}

/// The widest rung of `ladder` that fits in `room`.
fn widest_fitting<S: AsRef<str>>(ladder: &[S], room: usize) -> &str {
    fitting(ladder, room).unwrap_or("")
}

/// The widest rung that fits, or `None` when none does.
fn fitting<S: AsRef<str>>(ladder: &[S], room: usize) -> Option<&str> {
    ladder
        .iter()
        .map(AsRef::as_ref)
        .find(|rung| width_of(rung) <= room)
}

/// The index the ladder rule picks: widest first, the last rung where none fits. Taken
/// by width so the token's ladder, whose rungs carry an offset, reads the same rule.
fn fitting_at(rungs: usize, width: impl Fn(usize) -> usize, room: usize) -> usize {
    (0..rungs)
        .find(|at| width(*at) <= room)
        .unwrap_or(rungs.saturating_sub(1))
}

/// The widest rung of `ladder` that fits, or its last rung when none does.
fn widest_fitting_or_last<S: AsRef<str>>(ladder: &[S], room: usize) -> &str {
    let at = fitting_at(ladder.len(), |at| width_of(ladder[at].as_ref()), room);
    ladder.get(at).map_or("", AsRef::as_ref)
}

/// What the footer will draw, and how many rows it needs.
struct Footer<'a> {
    /// One, or two when a single line cannot hold both halves. Zero on a screen
    /// with no room for a footer at all.
    rows: u16,
    /// Columns the state may take on its line.
    reserved: usize,
    /// The hints rung, or the notice.
    left: &'a str,
    /// Whether `left` is a notice, which is what decides its colour.
    voice: Option<Voice>,
    /// Whether a rule is drawn above the footer's text.
    rule: bool,
    /// The frame-time and memory cells, already narrowed to what is left after
    /// the hints and the state have taken theirs.
    diagnostics: String,
}

impl<'a> Footer<'a> {
    /// Rows the footer takes off the pane, its rule included.
    fn height(&self) -> u16 {
        self.rows + u16::from(self.rule)
    }

    /// Decide the footer's shape from the width, the state, and the file count.
    fn plan(area: Rect, chrome: &'a Chrome, files: usize) -> Self {
        // The room the footer's glyphs actually get, which is the pane less its inset
        // on both sides: chrome has no scrollbar reserve standing in for the right-hand
        // half the way a glance row does.
        let (leading, trailing) = margins_of(area.width);
        let width = usize::from(area.width.saturating_sub(leading).saturating_sub(trailing));
        if area.height < 2 {
            return Self {
                rows: 0,
                reserved: 0,
                left: "",
                voice: None,
                rule: false,
                diagnostics: String::new(),
            };
        }

        // The last file's position is the widest this count can produce, since
        // no position numbers higher than the count itself.
        let widest = position_of(files.saturating_sub(1), files);
        // Whether the footer grows is decided without the notes count: the count
        // moves on a collect, after the layout was taken from this plan, so a
        // count that bought a second line would leave the body a row shorter than
        // the rows collected for it.
        let bare = width_of(widest_fitting(
            &position_rungs(chrome.following, &widest),
            width,
        ));
        let reserved = width_of(widest_fitting(
            &state_rungs(chrome.following, &widest, chrome.notes),
            width,
        ));
        // The gap keeps the state from touching the hints, and is only owed when
        // there is a state to keep away from them.
        let gap = |state: usize| {
            if state == 0 {
                0
            } else {
                state + CELL_GAP.len()
            }
        };
        let taken = gap(reserved);

        // A second line is worth taking only if it buys something: there has to be a
        // state to move up to it, and a body still worth showing underneath.
        let grows = width_of(HINT_RUNGS[HINT_BASELINE]) + gap(bare) > width
            && bare > 0
            // And a hint to fill the line the state leaves, or the row is spent on
            // nothing.
            && !widest_fitting(&HINT_RUNGS, width).is_empty()
            && area.height >= 3 + MIN_BODY;
        let rows = if grows { 2 } else { 1 };
        // Charged the way the second footer line is, against the same floor: one
        // header, the footer's own rows, the rule, and a body still worth showing under
        // it.
        let rule = area.height >= 1 + rows + 1 + MIN_BODY;

        let room = if grows {
            width
        } else {
            width.saturating_sub(taken)
        };
        // A notice is one token: it takes whatever room the line gives it and
        // marks the cut. The hints are a list, so they drop whole rungs instead.
        let hints = widest_fitting(&HINT_RUNGS, room);
        let (left, voice) = match (&chrome.notice, &chrome.notice_narrow) {
            (Some(notice), Some(narrow)) if width_of(notice) > room => {
                (narrow.as_str(), chrome.voice)
            }
            (Some(notice), _) => (notice.as_str(), chrome.voice),
            (None, _) => (hints, None),
        };

        // Last, and out of what is left over, which is the whole design.
        let occupied = taken + CELL_GAP.len() + if grows { 0 } else { width_of(hints) };
        let diagnostics = widest_fitting(
            &diagnostic_rungs(chrome.frame, chrome.memory),
            width.saturating_sub(occupied),
        )
        .to_owned();

        Self {
            rows,
            reserved,
            left,
            voice,
            rule,
            diagnostics,
        }
    }
}

/// The style a message of `voice` settles in: three colours already in the
/// palette, none invented. Shared with the transition, which fades toward
/// exactly this. §11.1.
#[must_use]
pub fn voice_style(voice: Voice, theme: &Theme) -> Style {
    match voice {
        Voice::Said => theme.chrome,
        Voice::Arrived => theme.note,
        Voice::Alert => theme.alert,
    }
}

/// The footer's right-hand token: the readouts and the position, as one string.
/// One placement rather than two, and shared with [`notice_area`], whose answer
/// is what this leaves.
fn footer_right(footer: &Footer<'_>, chrome: &Chrome, view: &View) -> String {
    let position = position_of(view.top.file, view.files);
    // Clamped to what was reserved, not to the width.
    let rungs = state_rungs(chrome.following, &position, chrome.notes);
    let state = widest_fitting(&rungs, footer.reserved);
    match (footer.diagnostics.as_str(), state) {
        ("", state) => state.to_owned(),
        (diagnostics, "") => diagnostics.to_owned(),
        (diagnostics, state) => format!("{diagnostics}{CELL_GAP}{state}"),
    }
}

/// The cells the footer's message occupies, when there is one.
///
/// Beside [`regions`] so an effect and the gate proving it visible address the
/// same columns. Both footer rungs draw it on the pane's bottom row.
#[must_use]
pub fn notice_area(area: Rect, chrome: &Chrome, view: &View) -> Option<Rect> {
    chrome.notice.as_deref()?;
    if area.width == 0 || area.height == 0 {
        return None;
    }
    let footer = Footer::plan(area, chrome, view.files);
    let text = text_within(
        Rect {
            y: area.y + area.height - 1,
            height: 1,
            ..area
        },
        margins_of(area.width),
    );
    // At the one-row rung the readouts share this line, and the message is cut
    // to what they leave. An effect over the whole width would animate them.
    let taken = if footer.rows == 2 {
        0
    } else {
        width_of(&footer_right(&footer, chrome, view)) + CELL_GAP.len()
    };
    let width = text
        .width
        .saturating_sub(u16::try_from(taken).unwrap_or(u16::MAX))
        .min(u16::try_from(width_of(footer.left)).unwrap_or(u16::MAX));
    (width > 0).then_some(Rect { width, ..text })
}

/// How the body divides between the regions `SPEC.md` §11.1 rules.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Body {
    /// Blank rows between the header and whatever the body opens with.
    pub lead: usize,
    /// Rows the pinned file list takes, zero when there is no room for one.
    pub list: usize,
    /// Whether the rule under the list is drawn, which is exactly when there is
    /// a list to put it under.
    pub rule: bool,
    /// Rows left for the diff, which is what [`View::collect`] is asked for.
    pub diff: usize,
    /// Whether the list is a left rail beside the diff rather than a strip
    /// above it.
    pub rail: bool,
    /// Whether the body is the list alone, with no diff region at all.
    pub overview: bool,
    /// Columns the diff's content is laid out against, and the width its rows are
    /// drawn across. The scrollbar's reserve is charged whether or not a bar is
    /// drawn, so the wrap does not move when a diff outgrows its pane.
    pub diff_width: usize,
    /// Pages the gestures sheet takes on this pane, `Some(0)` on a pane too small
    /// to draw one, and `None` when nothing measured it.
    pub sheet_pages: Option<usize>,
    /// Rows the config menu's window has on this pane, `Some(0)` on a pane too
    /// small to draw one, and `None` when nothing measured it.
    pub menu_rows: Option<usize>,
    /// The same for the position list, whose box is sized to its own rows.
    pub positions_rows: Option<usize>,
}

impl Body {
    /// The layout of a pane with no room for a list: all diff, no rule.
    pub fn diff_only(rows: usize) -> Self {
        Self {
            lead: 0,
            list: 0,
            rule: false,
            diff: rows,
            // Not a rail, whatever the pane is wide enough for. A rail is two regions,
            // and this shape has one.
            diff_width: 0,
            rail: false,
            overview: false,
            // Attached by `body_layout`, which is the only caller that has the
            // pane. A `Body` built for a diff walk has no sheet to count.
            sheet_pages: None,
            menu_rows: None,
            positions_rows: None,
        }
    }

    /// Split a body of `area` minus its header and an already planned footer.
    pub fn split(
        area: Rect,
        footer_rows: u16,
        files: usize,
        list_rows: usize,
        chrome: &Chrome,
    ) -> Self {
        let mut body = Self::split_rows(area, footer_rows, files, list_rows, chrome);
        // Here rather than in each of `split_rows`' four exits, and after them rather
        // than inside, because the width is a function of the *shape* the split chose
        // and of the pane, and both are known once it has chosen.
        body.diff_width = usize::from(content_span(body.areas(area).diff, area).width);
        body
    }

    /// [`Body::split`]'s row arithmetic, which is all of it but the one width.
    fn split_rows(
        area: Rect,
        footer_rows: u16,
        files: usize,
        list_rows: usize,
        chrome: &Chrome,
    ) -> Self {
        let body = usize::from(area.height).saturating_sub(1 + usize::from(footer_rows));

        // Before the rail, which needs a diff to sit beside. `files > 0` is the rail's
        // own guard: the empty-worktree sentence draws in the diff's region.
        if chrome.overview && files > 0 {
            return Self::alone(body);
        }

        // The rail is decided before the row clamps, because it removes two of them.
        if chrome.rail && affords_rail(area.width) && files > 0 {
            return Self::beside(body, list_rows);
        }

        // The rule costs a row and [`LEAD_ROWS`] costs another, so the diff needs
        // `LEAD_ROWS + MIN_BODY + 1` before the list may have its first.
        let affordable = body.saturating_sub(LEAD_ROWS + usize::from(MIN_BODY) + 1);
        // `list_rows` rather than `files`: a grouped list draws a separator per run,
        // and a region sized from the files alone is short by exactly those rows and
        // drops the tail of the last run.
        let list = list_rows.min(list_cap(area.height)).min(affordable);
        if list == 0 {
            return Self::diff_only(body);
        }
        let after = body - LEAD_ROWS - list - 1;

        Self {
            lead: LEAD_ROWS,
            list,
            rule: true,
            diff: after,
            diff_width: 0,
            rail: false,
            overview: false,
            // Attached by `body_layout`, which is the only caller with the pane.
            sheet_pages: None,
            menu_rows: None,
            positions_rows: None,
        }
    }

    /// The same body as the list alone, with no diff region under it.
    fn alone(body: usize) -> Self {
        // `Body::split`'s `affordable` reserves `MIN_BODY` for a diff this shape lacks.
        if body <= LEAD_ROWS {
            return Self::diff_only(body);
        }
        Self {
            lead: LEAD_ROWS,
            // The body, not the entry count: this region *is* the body, and a shorter
            // one would leave rows belonging to nothing. The quarter-pane cap does not
            // apply for the same reason it exists, which is the diff's share.
            list: body - LEAD_ROWS,
            rule: false,
            diff: 0,
            diff_width: 0,
            rail: false,
            overview: true,
            sheet_pages: None,
            menu_rows: None,
            positions_rows: None,
        }
    }

    /// The same body, laid out as a rail beside the diff rather than a strip
    /// above it.
    fn beside(body: usize, list_rows: usize) -> Self {
        // The rail is drawn only where a list would have been drawn at all, and that is
        // [`Body::split`]'s own `affordable` test rather than a floor of this layout's
        // own.
        if body <= LEAD_ROWS + usize::from(MIN_BODY) + 1 {
            return Self::diff_only(body);
        }
        let rows = body - LEAD_ROWS;
        Self {
            lead: LEAD_ROWS,
            // `list_rows` rather than `files`, for the reason [`Body::split`]'s stacked
            // branch takes it: a grouped list draws a separator per run and a region
            // sized from the files alone is short by exactly those rows, so the last
            // run is announced and its tail is not drawn.
            list: list_rows.min(rows),
            // No rule, and it is dissolved rather than declined. §11.2 B11 rules the
            // rule between the regions stays bare, and `Body::split`'s `rule: list > 0`
            // makes the rule and the list coextensive.
            rule: false,
            diff: rows,
            diff_width: 0,
            rail: true,
            overview: false,
            // Attached by `body_layout`, which is the only caller with the pane.
            sheet_pages: None,
            menu_rows: None,
            positions_rows: None,
        }
    }

    /// Every row the body holds, across every region it has.
    pub fn rows(&self) -> usize {
        if self.rail {
            return self.lead + self.diff;
        }
        self.lead + self.list + usize::from(self.rule) + self.diff
    }

    /// Re-divide the body once the view has said how many entries it holds, without
    /// changing how many rows the body has.
    pub fn clamped_to(self, have: usize) -> Self {
        // Shrinking this region would take rows out of the body: here it is the body.
        if self.overview {
            return self;
        }
        // Beside a rail there is nothing to give back. The rows the list does not use
        // are in the rail's own column, and the diff is not below them: handing them
        // over would draw the diff twice, once in each region.
        if self.rail {
            if have == 0 {
                // The page count survives the collapse.
                return Self {
                    sheet_pages: self.sheet_pages,
                    menu_rows: self.menu_rows,
                    positions_rows: self.positions_rows,
                    ..Self::diff_only(self.rows())
                };
            }
            return Self {
                list: self.list.min(have),
                ..self
            };
        }
        let list = self.list.min(have);
        // The lead blank goes with the list, for `Body::split`'s own reason: the two
        // are one region saying what the worktree is doing, and a stale view with no
        // entries draws B3's sentence rather than a blank row over nothing.
        let lead = if list > 0 { self.lead } else { 0 };
        // The diff takes what is left of the body, rather than a give-back term per
        // field.
        let rule = list > 0;
        Self {
            lead,
            list,
            rule,
            diff: self.rows() - (lead + list + usize::from(rule)),
            // Carried, for [`Body::sheet_pages`]' reason two fields down.
            diff_width: self.diff_width,
            rail: false,
            overview: false,
            // Carried, unlike the two constructors above. A clamp re-divides
            // the rows this body already has and does not re-measure the pane, so
            // the sheet it could draw is the same sheet.
            sheet_pages: self.sheet_pages,
            menu_rows: self.menu_rows,
            positions_rows: self.positions_rows,
        }
    }
}

/// Where each part of the body sits inside a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Areas {
    /// The pinned file list, empty when there is no room for one.
    pub list: Rect,
    /// The rule under the list, empty when there is no list to put it under.
    pub rule: Rect,
    /// Everything left for the diff.
    pub diff: Rect,
}

/// A region's scrollbar and what it measures: a screenful of `span` from `at`,
/// out of `of`, all three in the region's own unit.
#[derive(Debug, Clone, Copy)]
struct Scroll {
    bar: Bar,
    at: u64,
    span: u64,
    of: u64,
}

impl Areas {
    /// Both regions' bars, decided here for the pointer's map and the painter
    /// alike.
    fn scrolls(&self, view: &View) -> (Scroll, Scroll) {
        let scroll = |region: Rect, at: usize, span: usize, of: usize| {
            let (at, span, of) = (at as u64, span as u64, of as u64);
            let bar = bar_for(affords_bar(region.width), region.height, span, of);
            Scroll { bar, at, span, of }
        };
        (
            // In files, so the thumb's travel is the drag's.
            scroll(self.list, view.list_top, view.list_span, view.files),
            // In rows of the diff: the screenful stops being the region's height
            // when a line wraps.
            scroll(
                self.diff,
                view.bar_above(),
                view.bar_shown(),
                view.bar_total(),
            ),
        )
    }
}

impl Body {
    /// Where each part of this body sits inside `area`.
    pub fn areas(&self, area: Rect) -> Areas {
        // The two shapes are exclusive and every field here is `pub`, so a caller can
        // build a `Body` claiming both.
        debug_assert!(
            !(self.rail && self.rule),
            "a body cannot draw a rule between regions that are side by side"
        );
        debug_assert!(
            !(self.rail && self.overview),
            "a body cannot put the list beside a diff it does not have"
        );

        // The header's row, then the lead blank.
        let top = area.y.saturating_add(1);
        let under_lead = top.saturating_add(self.lead as u16);

        // The rail, where the two regions share a `y` range and differ in `x`.
        if self.rail {
            let columns = rail_of(area.width);
            let list = Rect {
                y: under_lead,
                height: self.list as u16,
                width: columns.min(area.width),
                ..area
            };
            let diff = Rect {
                x: area.x.saturating_add(list.width),
                y: under_lead,
                width: area.width.saturating_sub(list.width),
                height: self.diff as u16,
            };
            return Areas {
                list,
                // Zero height *and* zero width, so a consumer that asks either question
                // gets the same answer.
                rule: Rect {
                    x: area.x,
                    y: under_lead,
                    width: 0,
                    height: 0,
                },
                diff,
            };
        }

        let list = Rect {
            y: under_lead,
            height: self.list as u16,
            ..area
        };
        let rule = Rect {
            y: list.y.saturating_add(list.height),
            height: u16::from(self.rule),
            ..area
        };
        let diff = Rect {
            y: rule.y.saturating_add(rule.height),
            height: self.diff as u16,
            ..area
        };
        Areas { list, rule, diff }
    }
}

/// Split this area's body between the file list and the diff.
pub fn body_layout(area: Rect, chrome: &Chrome, files: usize, list_rows: usize) -> Body {
    let footer = Footer::plan(area, chrome, files).height();
    let mut body = Body::split(area, footer, files, list_rows, chrome);
    // Attached rather than split, which is [`Body::sheet_pages`]' own docblock: the
    // sheet is not a region and takes no row from one, so it has no place in the split
    // that divides the body between them.
    body.sheet_pages = Some(sheet_pages_of(area, footer, margins_of(area.width)));
    // Attached for the line above's reason, measured against a full menu so the count
    // does not follow the caret, and only while one is drawn: on a short pane it
    // allocates the counter, which a closed menu would pay for on every frame.
    body.menu_rows = chrome
        .menu
        .as_ref()
        .map(|menu| menu_rows_of(area, footer, margins_of(area.width), menu));
    // And the same for the list, whose row count is its own: the menu's is the
    // length of a constant table, and this one is however much history the reader
    // has walked.
    body.positions_rows = chrome
        .positions
        .as_ref()
        .map(|list| positions_rows_of(area, footer, margins_of(area.width), list));
    body
}

/// Rows the diff gets, which is what a caller has to ask [`View::collect`]
/// for and what a page-down step is measured in.
pub fn diff_height(area: Rect, chrome: &Chrome, files: usize, list_rows: usize) -> usize {
    body_layout(area, chrome, files, list_rows).diff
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

/// Where this screen's regions and scrollbars are, for a pointer to be told what
/// it is over.
pub fn regions(area: Rect, chrome: &Chrome, view: &View) -> Regions {
    if area.width == 0 || area.height == 0 {
        return Regions::default();
    }
    let footer = Footer::plan(area, chrome, view.files);
    let body = Body::split(area, footer.height(), view.files, view.list.len(), chrome)
        .clamped_to(view.list.len());
    // The same geometry the painter draws into, asked for by name rather than rebuilt
    // here.
    let areas = body.areas(area);

    // What `render` paints, from the same call.
    let (list, diff) = areas.scrolls(view);
    let (list_bar, diff_bar) = (list.bar, diff.bar);

    let (gutter, text) = if body.diff > 0 && view.files > 0 {
        let span = content_span(areas.diff, area);
        let digits = view
            .gutter
            .unwrap_or_else(|| gutter_width(&view.rows, usize::from(span.width)));
        (
            (
                span.x,
                u16::try_from(line_origin(digits)).unwrap_or(u16::MAX),
            ),
            span.width,
        )
    } else {
        ((0, 0), 0)
    };

    Regions {
        list: list_bar.region(areas.list),
        diff: Region {
            gutter,
            text,
            ..diff_bar.region(areas.diff)
        },
        // From the same plan the painter draws, which is what keeps the pointer and the
        // screen one answer: a sheet the reader can see but the pointer cannot would
        // swallow nothing and let a click seek a bar behind it.
        sheet: chrome
            .sheet
            .and_then(|page| sheet_plan(area, footer.height(), margins_of(area.width), page))
            .map(|plan| plan.target()),
        // From the plan the painter draws, for the line above's reason.
        menu: chrome.menu.as_ref().and_then(|menu| {
            menu_plan(area, footer.height(), margins_of(area.width), menu)
                .map(|plan| plan.target(menu.caret.tab))
        }),
        positions: positions_drawn(area, footer.height(), margins_of(area.width), chrome, view)
            .map(|plan| plan.target()),
        // The token, from the derivation the painter marks it with.
        position: position_token(area, chrome, view, margins_of(area.width)),
        worktrees: chrome.worktrees.as_ref().and_then(|menu| {
            worktrees_plan(area, footer.height(), margins_of(area.width), None, menu)
                .map(|plan| plan.target())
        }),
        name: name_token(
            area,
            chrome,
            view,
            margins_of(area.width),
            &header_left(chrome, view),
            false,
        ),
    }
}

/// Where a display row's own text begins in the diff region and how wide it
/// runs, past the gutter the row does not use; `None` where the region leaves
/// it no column.
fn content_cells(diff: Region) -> Option<(u16, u16)> {
    let (left, columns) = diff.gutter;
    let width = diff.text.saturating_sub(columns);
    (width > 0).then(|| (left.saturating_add(columns), width))
}

/// The cells the note box took on a painted screen, from its top edge to its
/// bottom one, for its effect to run over and for a press to be told it landed
/// inside. `None` on a screen that drew no box.
#[must_use]
pub fn box_cells(laid: &Regions, view: &View) -> Option<Rect> {
    let diff = laid.diff;
    let (x, width) = content_cells(diff)?;
    view.rows
        .iter()
        .enumerate()
        .take(usize::from(diff.rows))
        .filter(|(_, row)| matches!(row, Row::Box { .. }))
        .map(|(offset, _)| Rect::new(x, diff.top.saturating_add(offset as u16), width, 1))
        .reduce(|whole, line| whole.union(line))
}

/// The cells one note's rows took on a painted screen, for an effect to run over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteCells {
    /// Whose rows these are.
    pub id: String,
    /// Every row of the note, from its lead to where its text may run.
    pub rows: Rect,
    /// The status word's own cells, on the last body row.
    pub word: Option<Rect>,
    /// The agent's line, on the rows that draw it.
    pub reply: Option<Rect>,
}

/// Where each note's rows were drawn, from the layout `laid` the pointer was
/// told about and the rows `view` holds. A note's rows are one run, so each
/// appears once; a screen with no note rows answers nothing. The word sits
/// where `Painter::put_right` puts it, at the far end of the row's text.
#[must_use]
pub fn note_cells(laid: &Regions, view: &View) -> Vec<NoteCells> {
    let diff = laid.diff;
    let Some((x, width)) = content_cells(diff) else {
        return Vec::new();
    };
    let mut out: Vec<NoteCells> = Vec::new();
    for (offset, row) in view.rows.iter().enumerate().take(usize::from(diff.rows)) {
        let Row::Note {
            id,
            lead,
            state,
            last,
            ..
        } = row
        else {
            continue;
        };
        let line = Rect::new(x, diff.top.saturating_add(offset as u16), width, 1);
        let cells = match out.last_mut() {
            Some(last) if last.id == *id => last,
            _ => {
                out.push(NoteCells {
                    id: id.clone(),
                    rows: line,
                    word: None,
                    reply: None,
                });
                out.last_mut().expect("just pushed")
            }
        };
        cells.rows = cells.rows.union(line);
        if *last {
            // The word rides the enclosure's bottom edge set in from the corner,
            // and sits flush right on the bar rung under it.
            cells.word = match lead {
                // Inside the tail the drawer writes, which the far corner
                // follows: past the tail's leading blank is the word itself.
                NoteLead::Bottom => {
                    let tail = width_of(&word_tail(state)) + 1;
                    flush_right(line, tail).map(|edge| Rect {
                        x: edge.x + 1,
                        width: width_of(state) as u16,
                        ..edge
                    })
                }
                _ => flush_right(line, width_of(state)),
            };
        }
        if matches!(lead, NoteLead::Reply | NoteLead::Blank) {
            cells.reply = Some(cells.reply.map_or(line, |reply| reply.union(line)));
        }
    }
    out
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
            &header_left(chrome, view),
            true,
        );
        worktrees_plan(area, footer.height(), margins, notch, menu).map(|plan| (plan, menu))
    });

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
            .or_else(|| sheet.as_ref().map(|plan| plan.area)),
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
    if let Some(plan) = sheet {
        painter.sheet(&plan);
    }

    painter.paint
}

/// The worktree menu's bottom edge, widest rung first, indexed by whether
/// `Space` opens the caret's line and then whether `-` has a worktree to open.
const WORKTREES_HINT_RUNGS: [[[&str; 3]; 2]; 2] = [
    [
        [" ↑↓ move · esc close ", " ↑↓ · esc ", ""],
        [" ↑↓ move · - previous · esc close ", " ↑↓ · - · esc ", ""],
    ],
    [
        [
            " ↑↓ move · space open · esc close ",
            " ↑↓ · space · esc ",
            "",
        ],
        [
            " ↑↓ move · space open · - previous · esc close ",
            " ↑↓ · space · - · esc ",
            "",
        ],
    ],
];

/// The menu's column labels, left to right.
const WORKTREES_LABELS: [&str; 5] = ["worktree", "agent", "activity", "commits", "changes"];

/// Rows the menu's frame takes: its top edge, the labels and the blank row under
/// them, and the hint edge.
const WORKTREES_FRAME: u16 = 4;

/// Where a row's first cell starts, from the menu's left edge. The caret hangs
/// two columns inside it.
const WORKTREES_INSET: u16 = 4;

/// Columns between the menu's cells.
const WORKTREES_GAP: usize = 3;

/// The narrowest menu drawn at all.
const WORKTREES_FLOOR: u16 = 20;

/// The agent column's width.
const WORKTREES_AGENT: usize = 14;

/// Where a file row's letter and path start, from the name's column; `●` sits
/// one in.
const FILE_LETTER: u16 = 3;
const FILE_PATH: u16 = 6;

/// The activity column's width, and its 40-column form's, which holds the
/// sparkline or `unreadable`.
const WORKTREES_ACTIVITY: [usize; 2] = [13, 10];

/// One line of the worktree menu's body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MenuLine {
    /// A worktree's own line.
    Row(usize),
    /// A further session of that worktree.
    Session(usize, usize),
    /// The sessions past the cap, counted.
    More(usize, usize),
    /// A changed file of the worktree under the cursor, by its place in
    /// [`WorktreeMenu::files`].
    File(usize, usize),
    /// The files past [`vigia_core::FILE_ROWS`], counted.
    MoreFiles(usize, usize),
    /// The space under the pane's own worktree, and over the folded line.
    Blank,
    /// The worktrees with nothing changed, counted, at the caret stop after
    /// the last row.
    Fold(usize, usize),
}

impl MenuLine {
    /// The caret stop the line belongs to: its worktree's, or the folded
    /// line's.
    const fn stop(self) -> Option<usize> {
        match self {
            MenuLine::Row(at)
            | MenuLine::Session(at, _)
            | MenuLine::More(at, _)
            | MenuLine::File(at, _)
            | MenuLine::MoreFiles(at, _)
            | MenuLine::Fold(at, _) => Some(at),
            MenuLine::Blank => None,
        }
    }
}

/// Where each column of the worktree menu starts, and how wide it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MenuColumns {
    name: usize,
    /// Where the agent column starts from the name's, when it is drawn.
    agent: Option<usize>,
    /// Where the activity column starts from the name's.
    activity: usize,
    /// Whether activity takes its 40-column form.
    narrow: bool,
    /// Where the commits column starts, when it and the changes column, which
    /// ends at the right edge, are drawn.
    commits: Option<usize>,
}

/// The columns for `rows` in `room` columns: the commits and changes columns go
/// first, together, then the agent column, then the activity column narrows,
/// then the name is cut.
fn menu_columns(rows: &[MenuRow], room: usize) -> MenuColumns {
    let longest = rows
        .iter()
        .map(|row| width_of(&row.name))
        .chain([width_of(WORKTREES_LABELS[0])])
        .max()
        .unwrap_or(0);
    let gap = WORKTREES_GAP;
    let [wide, tight] = WORKTREES_ACTIVITY;
    let sessions = rows.iter().any(|row| !row.sessions.is_empty());
    let agent = sessions && longest + gap + WORKTREES_AGENT + gap + wide <= room;
    let narrow = longest + gap + wide > room;
    let name = longest.min(room.saturating_sub(gap + tight));
    let agent = agent.then_some(name + gap);
    let activity = agent.map_or(name, |agent| agent + WORKTREES_AGENT) + gap;
    let changes = rows
        .iter()
        .filter_map(|row| row.tally)
        .map(|tally| width_of(&total_cells(tally.added, tally.removed).concat()))
        .chain([width_of(WORKTREES_LABELS[4])])
        .max()
        .unwrap_or(0);
    let commits = activity + wide + gap;
    let counts = (agent.is_some() || !sessions)
        && commits + width_of(WORKTREES_LABELS[3]) + gap + changes <= room;
    MenuColumns {
        name,
        agent,
        activity,
        narrow,
        commits: counts.then_some(commits),
    }
}

/// The lines `rows` take, in order. Session lines are drawn only with the
/// agent column. The row `files` names lists that many files, then how many
/// more there are.
fn menu_lines(
    rows: &[MenuRow],
    agent: bool,
    files: Option<(usize, usize, usize)>,
    folded: usize,
) -> Vec<MenuLine> {
    let mut lines = Vec::with_capacity(rows.len() + 1);
    for (at, row) in rows.iter().enumerate() {
        lines.push(MenuLine::Row(at));
        if agent {
            let shown = row.sessions.len().min(worktrees::SESSION_LINES);
            lines.extend((1..shown).map(|session| MenuLine::Session(at, session)));
            if row.sessions.len() > worktrees::SESSION_LINES {
                lines.push(MenuLine::More(
                    at,
                    row.sessions.len() - worktrees::SESSION_LINES,
                ));
            }
        }
        if let Some((listed, count, more)) = files.filter(|(listed, ..)| *listed == at) {
            lines.extend((0..count).map(|file| MenuLine::File(listed, file)));
            if more > 0 {
                lines.push(MenuLine::MoreFiles(listed, more));
            }
        }
        if row.own && at + 1 < rows.len() {
            lines.push(MenuLine::Blank);
        }
    }
    if folded > 0 {
        lines.extend([MenuLine::Blank, MenuLine::Fold(rows.len(), folded)]);
    }
    lines
}

/// The first line drawn, so the cursor's worktree is whole on screen.
fn menu_top(lines: &[MenuLine], caret: usize, room: usize) -> usize {
    let first = lines.iter().position(|line| line.stop() == Some(caret));
    let last = lines.iter().rposition(|line| line.stop() == Some(caret));
    match (first, last) {
        (Some(first), Some(last)) if last >= room => (last + 1 - room).min(first),
        _ => 0,
    }
}

/// The caret stop on the worktree menu's line `offset` rows below its first
/// drawn line, for a click: a worktree's row or its lines under it, or the
/// folded line.
#[must_use]
pub fn worktree_stop(area: Rect, chrome: &Chrome, view: &View, offset: u16) -> Option<usize> {
    let menu = chrome.worktrees.as_ref()?;
    let footer = Footer::plan(area, chrome, view.files);
    let plan = worktrees_plan(area, footer.height(), margins_of(area.width), None, menu)?;
    plan.lines.get(usize::from(offset))?.stop()
}

/// Where the worktree menu goes: under the header, one column out from the text
/// on each side where the margins leave one, down as far as its rows need.
struct WorktreesPlan {
    /// The whole box, frame included, from the row under the header.
    area: Rect,
    /// The header's name token the box opens from, when the header draws it.
    notch: Option<Token>,
    /// The body's lines, from the first drawn.
    lines: Vec<MenuLine>,
    /// The columns, from the name's.
    columns: MenuColumns,
}

impl WorktreesPlan {
    /// The cells a pointer is told the box occupies.
    fn target(&self) -> Sheet {
        let mut sheet = overlay_target(self.area, (self.area.x, self.area.y));
        // Under the top edge, the labels and the blank row.
        sheet.first = self.area.y + 3;
        sheet.rows = u16::try_from(self.lines.len()).unwrap_or(u16::MAX);
        sheet
    }
}

/// The plan, or `None` on a pane that cannot hold the menu. Takes the pane and
/// the footer and never the body's split, for the config menu's reason.
fn worktrees_plan(
    area: Rect,
    footer_rows: u16,
    margins: (u16, u16),
    notch: Option<Token>,
    menu: &WorktreeMenu,
) -> Option<WorktreesPlan> {
    let body = area.height.saturating_sub(1 + footer_rows);
    let left = area.x + margins.0.saturating_sub(1);
    let right = (area.x + area.width).min(area.x + area.width - margins.1 + 1);
    let width = right.saturating_sub(left);
    if width < WORKTREES_FLOOR || body < WORKTREES_FRAME {
        return None;
    }
    // The notch needs a column left of the name for its corner.
    let notch = notch.filter(|token| token.left > left && margins.0 > 0);
    // The caret's column, the inset, and a blank and the frame on the right.
    let room = usize::from(width.saturating_sub(WORKTREES_INSET + 2));
    let columns = menu_columns(&menu.rows, room);
    let at = menu.caret.at;
    let files = menu
        .files
        .as_deref()
        .filter(|files| menu.rows.get(at).is_some_and(|row| row.key == files.key))
        .map(|files| (at, files.rows.len(), files.more));
    let lines = menu_lines(&menu.rows, columns.agent.is_some(), files, menu.folded);
    let fit = usize::from(body - WORKTREES_FRAME);
    let top = menu_top(&lines, menu.caret.at, fit);
    let mut lines = lines;
    lines.truncate(top + fit);
    lines.drain(..top);
    Some(WorktreesPlan {
        area: Rect {
            x: left,
            y: area.y + 1,
            width,
            height: WORKTREES_FRAME + u16::try_from(lines.len()).unwrap_or(0),
        },
        notch,
        lines,
        columns,
    })
}

/// One row of the gestures sheet: how to ask for a thing, and what it does.
struct Gesture {
    /// The keys cell. Aliases live inside it rather than in rows of their own.
    keys: [&'static str; 2],
    /// What the gesture does.
    verb: [&'static str; 2],
}

/// The keyboard half, in the order a reader reads it, which is not the order
/// the ladder drops it in.
const KEYBOARD: [Gesture; 19] = [
    Gesture {
        keys: ["j  k  ↓  ↑", "j  k  ↓  ↑"],
        verb: ["scroll a row", "scroll a row"],
    },
    Gesture {
        keys: ["Space  PgDn  PgUp", "Space  PgDn"],
        verb: ["page", "page"],
    },
    Gesture {
        keys: ["d  u", "d  u"],
        verb: ["half a page", "half a page"],
    },
    Gesture {
        keys: ["g  Home  /  G  End", "g  /  G"],
        verb: ["first / last changed file", "first / last file"],
    },
    Gesture {
        // The arrows at the wide spelling and not at the tight one, and that is
        // measured rather than preferred.
        keys: ["n  →  /  p  ←", "n  /  p"],
        verb: ["next / previous changed file", "next / prev file"],
    },
    Gesture {
        keys: ["1  to  6", "1  to  6"],
        verb: ["jump to that row of the list", "jump to a list row"],
    },
    Gesture {
        keys: ["J  K  Shift+↑  Shift+↓", "J  K"],
        verb: ["scroll the pinned file list", "scroll the list"],
    },
    Gesture {
        keys: ["f", "f"],
        verb: ["follow the newest change", "follow the newest"],
    },
    Gesture {
        keys: ["r", "r"],
        verb: ["show or hide the left rail", "the left rail"],
    },
    // Both cells sit inside the field maxima this table already had, so no rung's width
    // moves: the wide verb field is 28 on `next / previous changed file` and the tight
    // one is 19 on the mouse group's `a row, held repeats`, where these are 27 and 13.
    Gesture {
        keys: ["s", "s"],
        verb: ["one file, or the whole diff", "one file only"],
    },
    // The two spellings share `list alone`, so one token names this row at every rung.
    Gesture {
        keys: ["o", "o"],
        verb: ["the file list alone, no diff", "the list alone"],
    },
    // Both cells sit inside the field maxima this table already had, for the reason
    // B16's row above states: the wide verb field is 28 on `next / previous changed
    // file` and the tight one is 19 on the mouse group's `a row, held repeats`, where
    // these are 26 and 14.
    Gesture {
        keys: ["a", "a"],
        verb: ["show or hide staged changes", "staged changes"],
    },
    // Three senses of one concept in one row, the shape `g  Home  /  G  End` already
    // has: a row of its own would grow a table whose rung figures are ruled. The tight
    // keys cell drops the separators rather than a key, because twelve columns is what
    // §11.1's *71 narrowest two-column* is measured from and `Space  PgDn` spends
    // them all. The tight verb keeps `branch point`, the half both spellings share.
    Gesture {
        keys: ["b  /  B  /  O", "b  B  O"],
        verb: ["branch point, list, reading", "branch point"],
    },
    Gesture {
        keys: ["w", "w"],
        verb: ["wrap a long line, or clip it", "wrap long lines"],
    },
    // Both cells sit inside the field maxima above, so no rung's width moves.
    Gesture {
        keys: ["c", "c"],
        verb: ["show or hide the note rows", "the note rows"],
    },
    // Reach nothing while the box is closed, and are the whole keymap while it is open.
    Gesture {
        keys: ["Enter  Esc", "Enter  Esc"],
        verb: ["send the note, or cancel", "send the note"],
    },
    // Both cells sit inside the field maxima this table already had, so no rung's
    // width moves: the wide verb field is 28 on `next / previous changed file` and the
    // tight one is 19 on the mouse group's `a row, held repeats`, where these are 25
    // and 5.
    Gesture {
        keys: ["m  W  -  Esc", "m  W  -"],
        verb: ["menus · previous worktree", "menus"],
    },
    // `Ctrl+L` shares this row to keep 80 by 24 one page; tight drops it.
    Gesture {
        keys: ["?  Esc  Ctrl+L", "?  Esc"],
        verb: ["this sheet · redraw the pane", "this sheet"],
    },
    // `Esc` sits a row up, where it leaves the frontmost thing rather than quitting
    // outright.
    Gesture {
        keys: ["q  Ctrl+C  Ctrl+D", "q"],
        verb: ["quit", "quit"],
    },
];

/// The order the width ladder gives keyboard rows up, first to go, as indices
/// into [`KEYBOARD`].
///
/// The two toggles that change what the frame *walks* outlive the body's other
/// rows, and between them the older outlives the newer. **The config menu's row
/// outlives every view toggle**, on the rule the ladder is sorted by: the rail
/// cannot fire below [`RAIL_FROM`] and the menu draws wherever its box fits, so a
/// narrow pane keeping `r` over `m` would keep the one it cannot honour.
///
/// The box's keys rank second for the reason `q` ranks first: the box writes
/// `Enter sends · Esc cancels` along its own bottom edge, so the moment they can be
/// pressed is the moment they are on screen. They are also the widest keys cell a
/// dropping rung keeps, so ranking them later costs a narrow pane `J K`.
const DROP_ORDER: [usize; KEYBOARD.len()] = [
    18, 15, 0, 1, 2, 3, 4, 5, 6, 14, 8, 9, 10, 13, 12, 16, 11, 7, 17,
];

/// The keyboard rows a rung with `from` dropped still draws, in display order.
fn kept_keyboard(from: usize) -> impl Iterator<Item = &'static Gesture> {
    KEYBOARD
        .iter()
        .enumerate()
        .filter(move |(i, _)| !DROP_ORDER[..from].contains(i))
        .map(|(_, row)| row)
}

/// The mouse half, which is the first thing the width ladder drops.
const MOUSE: [Gesture; 13] = [
    Gesture {
        keys: ["wheel", "wheel"],
        verb: ["scroll what you point at", "what you point at"],
    },
    Gesture {
        keys: ["drag a scrollbar", "drag a bar"],
        verb: ["move that region", "move that region"],
    },
    Gesture {
        keys: ["click a track", "click a track"],
        verb: ["send that region there", "send it there"],
    },
    Gesture {
        keys: ["click  ▲ ▼", "click  ▲ ▼"],
        verb: ["one row, and repeats held", "a row, held repeats"],
    },
    Gesture {
        keys: ["click a listed file", "click a file"],
        verb: ["jump the diff to it", "jump the diff to it"],
    },
    // Eighteen columns at the wide rung against the nineteen `click a listed file`
    // above already set, and eleven at the tight one against a field of thirteen. One
    // verb at both rungs, which three rows here already do, so the verb is the half
    // both spellings share: the keys cell cannot be, `position` not fitting the
    // narrow one.
    Gesture {
        keys: ["click the position", "click where"],
        verb: ["where it stands", "where it stands"],
    },
    Gesture {
        keys: ["click the name", "click name"],
        verb: ["the worktree menu", "worktrees"],
    },
    Gesture {
        keys: ["drag the diff", "drag the diff"],
        verb: ["copy those rows", "copy rows"],
    },
    // Both spellings name the number, not the icon: the glyph cells above earn theirs by
    // being on screen at rest, where the icon exists only under a pointer. The article is
    // what comes out, at fourteen columns to a tight keys field of thirteen.
    Gesture {
        keys: ["click a line number", "click number"],
        verb: ["open a note there", "open a note"],
    },
    // Nineteen columns because `click a listed file` set that maximum and a twentieth
    // widens every rung, so `left` is the document's word and not this cell's.
    Gesture {
        keys: ["click a note's side", "click a note"],
        verb: ["take it back", "take it back"],
    },
    // The tail is the three rows this table most easily omits, and `README.md`'s Mouse
    // table is the other place each is named; a gate holds the two against each other.
    // The last is the only row here the pane does not answer, since the terminal hands
    // selection back while the modifier is held, and it keeps one spelling at both rungs
    // because a gesture token has to be a substring of each.
    Gesture {
        keys: ["click  ✕", "click  ✕"],
        verb: ["close the sheet", "close the sheet"],
    },
    Gesture {
        keys: ["just point", "just point"],
        verb: ["it marks itself", "it marks itself"],
    },
    Gesture {
        keys: ["Shift+drag", "Shift+drag"],
        verb: ["the terminal selects text", "select text"],
    },
];

/// Which rows a [`Section`] heads.
#[derive(Debug, Clone, Copy)]
enum Rows {
    /// `KEYBOARD[from..to]`.
    Keyboard {
        /// First row of the run.
        from: usize,
        /// One past the last.
        to: usize,
    },
    /// The whole of [`MOUSE`].
    Mouse,
}

impl Rows {
    /// The rows themselves.
    fn rows(self) -> &'static [Gesture] {
        match self {
            Rows::Keyboard { from, to } => &KEYBOARD[from..to],
            Rows::Mouse => &MOUSE,
        }
    }
}

/// One labelled run of the sheet's table, which the roomy rung draws as a section
/// and every other rung draws unlabelled.
#[derive(Debug, Clone, Copy)]
struct Section {
    /// What the heading spells. Plain text on the roomy rung, standing back from
    /// its own rows rather than ruled to the frame.
    label: &'static str,
    /// The rows under it.
    rows: Rows,
}

/// The reader's own sections, in the order the roomy rung's mock draws them.
const SECTIONS: [Section; 6] = [
    Section {
        label: "moving",
        rows: Rows::Keyboard { from: 0, to: 3 },
    },
    Section {
        label: "files",
        rows: Rows::Keyboard { from: 3, to: 7 },
    },
    Section {
        label: "view",
        rows: Rows::Keyboard { from: 7, to: 14 },
    },
    Section {
        label: "notes",
        rows: Rows::Keyboard { from: 14, to: 16 },
    },
    Section {
        label: "mouse",
        rows: Rows::Mouse,
    },
    Section {
        label: "leaving",
        rows: Rows::Keyboard { from: 16, to: 19 },
    },
];

// What [`SECTIONS`]' *shape* promises, asserted where nothing that runs can reach it.
const _: () = {
    let (mut at, mut i, mut mice) = (0usize, 0usize, 0usize);
    while i < SECTIONS.len() {
        match SECTIONS[i].rows {
            Rows::Keyboard { from, to } => {
                assert!(
                    from == at,
                    "the sections leave a gap in KEYBOARD or overlap in it, which \
                     is a row drawn twice or not at all"
                );
                assert!(from < to, "a section names an empty run of KEYBOARD");
                at = to;
            }
            Rows::Mouse => mice += 1,
        }
        i += 1;
    }
    assert!(
        at == KEYBOARD.len(),
        "the sections do not reach the end of KEYBOARD, so the roomy rung draws \
         fewer gestures than the ladder promises"
    );
    assert!(mice == 1, "the mouse group is not named exactly once");

    // [`DROP_ORDER`] is a permutation of the table's rows. A repeated index leaves one
    // row undroppable and gives another up twice, so a rung's row count and the rows it
    // draws come apart.
    let mut seen = [false; KEYBOARD.len()];
    let mut i = 0;
    while i < DROP_ORDER.len() {
        assert!(
            !seen[DROP_ORDER[i]],
            "DROP_ORDER names a row twice, so another row can never be given up"
        );
        seen[DROP_ORDER[i]] = true;
        i += 1;
    }
};

/// Blank columns between the roomy rung's frame and its keys cells.
const ROOMY_INSET: usize = 4;

/// Blank columns between the roomy rung's frame and its section headings.
const ROOMY_HEADING_INSET: usize = 2;

/// Blank columns between a roomy row's keys cell and its verb.
const ROOMY_GAP: usize = 8;

/// The keyboard rows the width ladder never drops, by their first key. The
/// last entries of [`DROP_ORDER`] are these, in this order.
const SHEET_KEEP: [&str; 3] = ["a", "f", "?  Esc  Ctrl+L"];

/// The fewest body rows a sheet page is worth drawing.
const SHEET_FLOOR: usize = 3;

/// Rows the sheet's frame costs, one border at each end.
const SHEET_FRAME: usize = 2;

/// What the sheet's own title bar spells, corner excluded.
const SHEET_TITLE: &str = "─ gestures ";

/// What the rounded rungs splice into the top border, `┐` and `┌` either side.
pub const SHEET_SPLICE: &str = " gestures ";

/// What the sheet says the pane is, above the gestures, widest spelling first.
pub const SHEET_PURPOSE: [&str; 2] = [
    "working tree's diff, live · it follows on its own",
    "working tree's diff, live",
];

/// Rows [`SHEET_PURPOSE`] costs a one-column rung, the line and a blank under it.
/// `SPEC.md` §11.1 says what each of the three rungs pays and why.
const PURPOSE_ROWS: usize = 2;

/// What the mouse group's heading spells, spaces included.
const SHEET_MOUSE_LABEL: &str = " mouse ";

/// What the keyboard group's heading spells, and it is drawn only on the
/// two-column rung.
const SHEET_KEYBOARD_LABEL: &str = " keyboard ";

/// The widest keys cell and the widest verb over a group, at one spelling.
fn fields_of<'a>(rows: impl IntoIterator<Item = &'a Gesture>, level: usize) -> (usize, usize) {
    let (mut keys, mut verb) = (0, 0);
    for row in rows {
        keys = keys.max(width_of(row.keys[level]));
        verb = verb.max(width_of(row.verb[level]));
    }
    (keys, verb)
}

/// The three widths a one-column rung needs: keys field, verb field, and the
/// whole sheet.
fn sheet_fields(level: usize, from: usize, mouse: bool) -> (usize, usize, usize) {
    let (mut keys, mut verb) = fields_of(kept_keyboard(from), level);
    if mouse {
        let (mk, mv) = fields_of(&MOUSE, level);
        keys = keys.max(mk);
        verb = verb.max(mv);
    }
    // Border, space, keys, two of gap, verb, space, border. Floored at the width the
    // title bar needs, so a narrow table cannot draw a truncated heading.
    let total = sheet_floor(sheet_span(keys, verb) - SHEET_GAP + 4);
    (keys, verb, total)
}

/// Columns a group's own block occupies: its keys field, two of gap, its verb
/// field, and the two columns of separation that follow it.
const fn sheet_span(keys: usize, verb: usize) -> usize {
    keys + SHEET_GAP + verb + SHEET_GAP
}

/// Blank columns between a keys cell and its verb, and between one group's block
/// and the next.
const SHEET_GAP: usize = 2;

/// The floor every rung's width takes, so a narrow table cannot draw a truncated
/// heading. Named once because all three rung shapes charge it.
fn sheet_floor(total: usize) -> usize {
    total.max(width_of(SHEET_TITLE) + *SHEET_COUNTER_FLOOR + 6)
}

/// The two-column rung's groups and the whole sheet's width.
fn sheet_beside(level: usize) -> (Group, Group, usize) {
    let (kb_keys, kb_verb) = fields_of(&KEYBOARD, level);
    let (ms_keys, ms_verb) = fields_of(&MOUSE, level);
    // Border and the space inside it, then each group's block in turn, then the
    // space and border that close the row.
    let keyboard = Group {
        at: 1,
        keys: kb_keys,
        verb: kb_verb,
        gap: SHEET_GAP,
    };
    // The heading row is measured too, not only the gesture rows.
    let mouse = Group {
        at: (keyboard.at + sheet_span(kb_keys, kb_verb))
            .max(keyboard.at + width_of(SHEET_KEYBOARD_LABEL)),
        keys: ms_keys,
        verb: ms_verb,
        gap: SHEET_GAP,
    };
    // The mouse group's block, then the space and the border that close the row.
    // `Group::at` points at the space *before* a group's keys, so the span from it
    // is one wider than the span the block itself occupies.
    let total = sheet_floor(mouse.at + sheet_span(ms_keys, ms_verb) + 1);
    (keyboard, mouse, total)
}

/// The roomy rung's one placed group and the whole sheet's width.
fn sheet_roomy() -> (Group, usize) {
    // Over [`SECTIONS`], not over the two tables.
    let (keys, verb) = fields_of(SECTIONS.iter().flat_map(|s| s.rows.rows()), 0);
    let group = Group {
        at: ROOMY_INSET,
        keys,
        verb,
        gap: ROOMY_GAP,
    };
    // Border, the inset, the keys field, the gap, the verb field, the inset again, and
    // the border, summed from the group that was just placed rather than from the
    // constants it was built out of.
    let mut total = group.at + group.keys + group.gap + group.verb + ROOMY_INSET + 2;
    for section in SECTIONS.iter() {
        total = total.max(ROOMY_HEADING_INSET + width_of(section.label) + 2);
    }
    (group, sheet_floor(total))
}

/// Rows the roomy rung draws, frame excluded.
fn sheet_roomy_rows() -> usize {
    // Walked rather than summed as `2 * SECTIONS.len() + KEYBOARD.len() +
    // MOUSE.len()`, for `sheet_roomy`'s reason one measurement over: the painter
    // walks the sections, and a formula agreeing with it by arithmetic is a second
    // copy of the number rather than the same one.
    // The line is unconditional here, where the paged rungs weigh it, because it
    // costs this rung nothing: it goes in the blank row already kept under the
    // title bar, and this rung has no row to spare at the pane it is pinned to.
    1 + SECTIONS
        .iter()
        .map(|section| section.rows.rows().len() + 2)
        .sum::<usize>()
}

/// One group of gestures, placed: where its block starts inside the sheet, and
/// the two fields its rows are drawn in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Group {
    /// Columns in from the sheet's left edge where this group's frame-relative
    /// block begins. The keys cells start one further in.
    at: usize,
    /// The keys field's width.
    keys: usize,
    /// The verb field's width.
    verb: usize,
    /// Blank columns between this group's keys cells and its verbs.
    gap: usize,
}

impl Group {
    /// The screen column this group's keys cells start in.
    fn keys_at(self, left: u16) -> u16 {
        left + self.at as u16 + 1
    }

    /// The screen column this group's verb cells start in.
    fn verb_at(self, left: u16) -> u16 {
        self.keys_at(left) + self.keys as u16 + self.gap as u16
    }
}

/// Rows a one-column rung draws, frame excluded.
fn sheet_rows(from: usize, mouse: bool, purpose: bool) -> usize {
    column_lines(from, mouse, purpose).count()
}

/// One drawn line of a one-column rung.
#[derive(Clone, Copy)]
enum Line {
    /// A gesture.
    Row(&'static Gesture),
    /// The mouse group's heading, which costs a row and is not a gesture.
    Heading(&'static str),
    /// What the pane is, and the blank under it. Neither is a gesture.
    Said,
    Blank,
}

/// Every line a one-column rung draws, in the order it draws them.
fn column_lines(from: usize, mouse: bool, purpose: bool) -> impl Iterator<Item = Line> {
    let said = purpose
        .then_some([Line::Said, Line::Blank])
        .into_iter()
        .flatten();
    said.chain(kept_keyboard(from).map(Line::Row)).chain(
        mouse
            .then(|| {
                std::iter::once(Line::Heading(SHEET_MOUSE_LABEL)).chain(MOUSE.iter().map(Line::Row))
            })
            .into_iter()
            .flatten(),
    )
}

/// Columns a sheet `total` wide leaves for text `at` columns in from its frame.
const fn sheet_room(total: usize, at: usize) -> usize {
    total.saturating_sub(at + 2)
}

/// Whether a page of `capacity` rows may spend [`PURPOSE_ROWS`] of them saying
/// what the pane is, given the `bare` rows its gestures need. Width takes
/// gestures away two ways, a keyboard row at a time through [`DROP_ORDER`] and
/// the mouse group all at once, and height takes them by paging. Prose goes
/// before any of the three, so all three are asked here.
const fn purpose_fits(from: usize, mouse: bool, bare: usize, capacity: usize) -> bool {
    from == 0 && mouse && bare + PURPOSE_ROWS <= capacity
}

/// Gestures the whole sheet holds, which is what the page counter counts against.
const SHEET_TOTAL: usize = KEYBOARD.len() + MOUSE.len();

/// The page counter the title bar carries: which gestures this page draws, and how
/// many the tables hold.
fn sheet_counter(shown: (usize, usize)) -> String {
    let (first, last) = shown;
    if first == last {
        format!(" {first} of {SHEET_TOTAL} ")
    } else {
        format!(" {first}-{last} of {SHEET_TOTAL} ")
    }
}

/// The widest [`sheet_counter`] can ever be, which every rung's width charges.
static SHEET_COUNTER_FLOOR: LazyLock<usize> = LazyLock::new(|| {
    (1..=SHEET_TOTAL)
        .flat_map(|first| (first..=SHEET_TOTAL).map(move |last| (first, last)))
        .map(|shown| width_of(&sheet_counter(shown)))
        .max()
        .unwrap_or_default()
});

/// The ordinals of the gestures a page draws, or `None` when it draws them all.
fn shown_of(page: Column) -> Option<(usize, usize)> {
    let lines = || column_lines(page.from, page.mouse, page.purpose);
    let is_row = |line: &Line| matches!(line, Line::Row(_));
    let before = lines().take(page.skip).filter(is_row).count();
    let count = lines()
        .skip(page.skip)
        .take(page.take)
        .filter(is_row)
        .count();
    (count < SHEET_TOTAL).then_some((before + 1, before + count))
}

/// Rows the two-column rung draws, frame excluded: what the pane is, the heading
/// under it, and the taller column. The line costs one row rather than
/// [`PURPOSE_ROWS`] because a rule separates as well as a blank does.
fn sheet_beside_rows(purpose: bool) -> usize {
    usize::from(purpose) + 1 + KEYBOARD.len().max(MOUSE.len())
}

/// `text` broken at spaces into at most two lines of `room` columns.
fn wrapped_two(text: &str, room: usize) -> Vec<String> {
    let mut lines: Vec<String> = vec![String::new()];
    for word in text.split(' ') {
        let full = lines.len() == 2;
        let line = lines.last_mut().expect("a line");
        if line.is_empty() || width_of(line) + 1 + width_of(word) <= room || full {
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        } else {
            lines.push(word.to_string());
        }
    }
    lines
}

/// The bottom edge, widest rung first.
const MENU_HINT_RUNGS: [&str; 3] = [
    " Tab switch · ↑↓ move · ←→ Space change · Esc close ",
    " Tab · ↑↓ · ←→ Space · Esc ",
    "",
];

/// Columns between the widest label and the value cell at the tight rung.
const MENU_GAP: usize = 2;

/// The gap the roomy rung wants, which is what buys the wider inset.
const MENU_AIR: usize = 6;

/// Rule cells the bottom edge keeps after its legend, at least.
const MENU_EDGE_RULE: usize = 2;

/// The widest label any row draws. Every label is ASCII, so bytes are columns.
const MENU_LABEL: usize = {
    let (mut tab, mut most) = (0, 0);
    while tab < TABS.len() {
        let mut row = 0;
        while row < TABS[tab].1.len() {
            if TABS[tab].1[row].label().len() > most {
                most = TABS[tab].1[row].label().len();
            }
            row += 1;
        }
        tab += 1;
    }
    most
};

/// The longest of `words`, and no shorter than `least`.
const fn widest(words: &[&str], least: usize) -> usize {
    let (mut at, mut most) = (0, least);
    while at < words.len() {
        if words[at].len() > most {
            most = words[at].len();
        }
        at += 1;
    }
    most
}

/// Columns the value cell takes, the widest word a value row draws.
pub const VALUE_WIDTH: usize = widest(
    &menu::PROTOCOLS,
    widest(&crate::config::GLYPHS, menu::OFF.len()),
);

/// Where a row's label starts and the gap that rung wants. Widest first.
const MENU_INSETS: [(usize, usize); 2] = [(5, MENU_AIR), (4, MENU_GAP)];

/// What one rung costs.
const fn menu_span(rung: (usize, usize)) -> usize {
    rung.0 * 2 + MENU_LABEL + rung.1 + VALUE_WIDTH
}

/// The narrowest box that can carry a row at all.
const MENU_FLOOR: usize = menu_span(MENU_INSETS[1]);

/// A menu row's ink: colour says the caret is on it, an underline says the pointer is.
fn row_ink(theme: &Theme, carets: bool, pointed: bool) -> Style {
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

/// Each tab's title as the strip draws it, padding inside the title so the
/// reversed active tab reads as a block.
fn tab_titles() -> [String; TABS.len()] {
    TABS.map(|(name, _)| format!(" {name} "))
}

/// Columns the whole strip takes: every padded title and a divider between.
/// Tab names are ASCII, so bytes are columns.
const STRIP_WIDTH: usize = {
    let (mut at, mut sum) = (0, TABS.len() - 1);
    while at < TABS.len() {
        sum += TABS[at].0.len() + 2;
        at += 1;
    }
    sum
};

/// The widest tab name. Tab names are ASCII, so bytes are columns.
const NAME_WIDTH: usize = {
    let (mut at, mut most) = (0, 0);
    while at < TABS.len() {
        if TABS[at].0.len() > most {
            most = TABS[at].0.len();
        }
        at += 1;
    }
    most
};

/// The title bar, corner excluded.
const MENU_TITLE: &str = "─ config ";

/// The title spliced into a bar that already has its rule.
pub const MENU_SPLICE: &str = " config ";

/// Rows the description takes: the blank above it and its two lines.
const MENU_DESCRIBE: usize = 3;

/// Rows the box costs beyond its row slots and description: two edges and the strip.
const MENU_FIXED: usize = 3;

/// Where the config menu goes, or `None` on a pane that cannot hold one.
///
/// [`menu::BOX_WIDTH`] by [`menu::BOX_HEIGHT`], clamped to the pane. A short pane
/// gives up the description first, then the blank rows (empty slots, then the
/// air), and only then do the rows scroll under the pinned strip and edge.
fn menu_plan(area: Rect, footer_rows: u16, margins: (u16, u16), menu: &Menu) -> Option<MenuPlan> {
    let body = usize::from(area.height.saturating_sub(1 + footer_rows));
    let room = usize::from(area.width.saturating_sub(margins.0 + margins.1));
    if room < MENU_FLOOR {
        return None;
    }
    let wanted_width = usize::from(menu::BOX_WIDTH);
    let wanted_height = usize::from(menu::BOX_HEIGHT);
    // Two rows of air: under the strip and above the bottom edge.
    let wanted_slots = wanted_height
        .saturating_sub(MENU_FIXED + 2 + MENU_DESCRIBE)
        .max(1);
    let cost = |slots: usize, air: bool, describe: bool| {
        MENU_FIXED + slots + if air { 2 } else { 0 } + if describe { MENU_DESCRIBE } else { 0 }
    };
    let floor = TALLEST.min(wanted_slots);
    let (rows, air, describe) = if cost(wanted_slots, true, true) <= body {
        (wanted_slots, true, true)
    } else if cost(wanted_slots, true, false) <= body {
        (wanted_slots, true, false)
    } else if cost(floor, true, false) <= body {
        (body - cost(0, true, false), true, false)
    } else if body > MENU_FIXED {
        (floor.min(body - MENU_FIXED), false, false)
    } else {
        return None;
    };
    let of = menu::rows(menu.caret.tab).len();
    let top = menu.caret.window(rows);
    let counter = (rows < of).then(|| overlay_counter(top, rows, of));
    let titled = width_of(MENU_TITLE) + counter.as_deref().map_or(0, width_of) + 5;
    let total = wanted_width.min(room).max(titled);
    if total > room {
        return None;
    }
    let inset = MENU_INSETS
        .iter()
        .find(|rung| menu_span(**rung) <= total)
        .unwrap_or(&MENU_INSETS[1])
        .0;

    let width = u16::try_from(total).unwrap_or(u16::MAX);
    let height = u16::try_from(cost(rows, air, describe)).unwrap_or(u16::MAX);
    let left = area.x + margins.0 + (u16::try_from(room).unwrap_or(u16::MAX) - width) / 2;
    let top_row = area.y + 1 + (u16::try_from(body).unwrap_or(0) - height) / 2;
    // Whole when it fits beside the label column, else one name and its place.
    let collapsed = inset - 1 + STRIP_WIDTH > total - 2;
    Some(MenuPlan {
        area: Rect {
            x: left,
            y: top_row,
            width,
            height,
        },
        inset,
        rows,
        air,
        describe,
        collapsed,
        counter,
        overflow: rows < of,
        close: (left + width - 3, top_row),
    })
}

/// The history menu's bottom edge on a commit row, widest rung first.
const HISTORY_HINT_RUNGS: [&str; 3] = [
    " ↑↓ move · tab since / only · space show · esc close ",
    " ↑↓ · tab · space · esc ",
    "",
];

/// The same on now and the branch point, which have one reading.
const HISTORY_FIXED_RUNGS: [&str; 3] = [
    " ↑↓ move · space show · esc close ",
    " ↑↓ · space · esc ",
    "",
];

/// The menu's column labels, left to right.
const HISTORY_LABELS: [&str; 5] = ["when", "commit", "what it did", "files", "changes"];

/// What the now row says in the subject column.
const HISTORY_NOW: [&str; 2] = ["now", "not committed yet"];

/// The `show` line's label.
const HISTORY_SHOW: &str = "show";

/// What the branch point row says after the branch's name.
const HISTORY_POINT: &str = "where this branch began";

/// The mark on a commit made since the list last closed.
const HISTORY_NEW: &str = "new";

/// How far the branch point's ref has moved past it, or `None` at zero.
fn ahead_clause(named: &str, ahead: u32) -> Option<String> {
    match ahead {
        0 => None,
        1 => Some(format!(" · {named} is 1 commit ahead")),
        _ if ahead > vigia_core::AHEAD_CAP => Some(format!(
            " · {named} is {}+ commits ahead",
            vigia_core::AHEAD_CAP
        )),
        _ => Some(format!(" · {named} is {ahead} commits ahead")),
    }
}

/// Rows the menu's frame takes: its top edge, the labels and the blank row under
/// them, the rule and the `show` line, and the hint edge.
const HISTORY_FRAME: u16 = 6;

/// Columns a commit's abbreviation takes, fixed by [`vigia_core::SHORT_ID`].
const POSITIONS_ID: usize = vigia_core::SHORT_ID;

/// Columns the age cell takes: the widest [`spelled_age`]
/// produces, fixed so the subjects beside it do not shuffle as the rows age.
const HISTORY_WHEN: usize = 4;

/// Columns between cells, wide and in the tight form.
const HISTORY_GAP: [usize; 2] = [3, 1];

/// Where the caret, the rail and a row's first cell sit from the box's left
/// edge, wide and in the tight form.
const HISTORY_INSETS: [[u16; 3]; 2] = [[2, 4, 6], [1, 3, 5]];

/// A box narrower than this takes the tight form.
const HISTORY_TIGHT: u16 = 50;

/// The subject width the box grows to before it cuts one, and the least a
/// subject keeps before the counts columns go.
const HISTORY_SUBJECT: [usize; 2] = [50, 20];

/// The narrowest menu drawn at all.
const HISTORY_FLOOR: u16 = 30;

/// How far an open commit's files sit in from its subject.
const HISTORY_FILE_INDENT: u16 = 2;

/// The files column's width, which is its label's.
const HISTORY_FILES: usize = 5;

/// Where the history menu's columns start, from the box's left edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HistoryColumns {
    /// The tight form.
    tight: bool,
    when: u16,
    commit: u16,
    subject: u16,
    /// Where the files column starts, when it is drawn.
    files: Option<u16>,
    /// Where the changes column starts, when it is drawn; it ends at the edge.
    changes: Option<u16>,
    /// The last column before the blank and the frame on the right.
    end: u16,
}

/// Where the history menu goes: under the header, from the left margin, wide
/// enough for its subjects and for the token it drops from.
struct PositionsPlan {
    /// The whole box, frame included, from the row under the header.
    area: Rect,
    /// The header's position token the box opens from, when the header draws it.
    notch: Option<Token>,
    /// The first line drawn, and how many.
    top: usize,
    rows: usize,
    columns: HistoryColumns,
    /// The `show` line's two readings, `since` then `only`, on a commit row.
    readings: Option<[(u16, u16); 2]>,
    /// Where each of the `show` line's words is drawn.
    words: Vec<(u16, u16)>,
}

impl PositionsPlan {
    /// The cells a pointer is told the box occupies.
    fn target(&self) -> Sheet {
        let mut sheet = overlay_target(self.area, (self.area.x, self.area.y));
        sheet.first = self.area.y + 3;
        sheet.rows = u16::try_from(self.rows).unwrap_or(u16::MAX);
        if let Some([since, only]) = self.readings {
            sheet.strip.row = self.show_row();
            sheet.strip.spans[0] = since;
            sheet.strip.spans[1] = only;
        }
        sheet
    }

    /// The `show` line's screen row.
    fn show_row(&self) -> u16 {
        self.area.y + self.area.height - 2
    }
}

/// What the `show` line spells for the caret's row: the label, then the
/// readings, the chosen one first in the pair's order.
fn show_words(list: &Positions, tight: bool) -> Vec<String> {
    let since = |named: &str| {
        if tight {
            format!("since {named}")
        } else {
            format!("everything since {named}")
        }
    };
    match list.places.row_at(list.caret.at) {
        Some(positions::Row::Commit(nth)) => list
            .places
            .commits
            .get(nth)
            .map(|commit| vec![since(&commit.named), format!("only {}", commit.named)])
            .unwrap_or_default(),
        Some(positions::Row::Point) => list.places.point_name().map(since).into_iter().collect(),
        Some(positions::Row::Current) => vec![vigia_core::Standing::CURRENT.to_owned()],
        None => Vec::new(),
    }
}

/// Where each `show` line word goes: after `show` and a gap, a gap apart, cut
/// at the last column.
fn show_spans(area: Rect, columns: HistoryColumns, words: &[String]) -> Vec<(u16, u16)> {
    let gap = u16::try_from(HISTORY_GAP[0]).unwrap_or(0);
    let lead = gap - u16::from(columns.tight);
    let end = area.x + columns.end;
    let mut x = area.x + 2 + u16::try_from(width_of(HISTORY_SHOW)).unwrap_or(0) + lead;
    words
        .iter()
        .map(|word| {
            let to = x.saturating_add(u16::try_from(width_of(word)).unwrap_or(u16::MAX));
            let span = (x.min(end), to.min(end));
            x = to.saturating_add(gap);
            span
        })
        .collect()
}

/// The facts of what the caret's row would show, where a run has measured
/// them.
fn show_facts(list: &Positions) -> Option<positions::Facts> {
    match list.places.row_at(list.caret.at)? {
        positions::Row::Current => list.places.current,
        positions::Row::Point => list.places.point.as_ref()?.1,
        positions::Row::Commit(_) => None,
    }
}

/// The columns for `list` in a box `width` wide.
fn history_columns(list: &Positions, width: u16, shown: std::ops::Range<usize>) -> HistoryColumns {
    let tight = width < HISTORY_TIGHT;
    let form = usize::from(tight);
    let gap = HISTORY_GAP[form];
    let [_, _, first] = HISTORY_INSETS[form];
    let at = |offset: usize| u16::try_from(offset).unwrap_or(u16::MAX);
    let commit = first + at(HISTORY_WHEN + gap);
    let subject = commit + at(POSITIONS_ID + gap);
    let end = width.saturating_sub(2);
    let changes_width = changes_width(list, shown);
    let floor = usize::from(subject) + longest_subject(list).min(HISTORY_SUBJECT[1]);
    let with_changes = floor + gap + changes_width <= usize::from(end);
    let with_files =
        with_changes && floor + gap + HISTORY_FILES + gap + changes_width <= usize::from(end);
    let changes = with_changes.then(|| end - at(changes_width));
    let files = changes
        .filter(|_| with_files)
        .map(|changes| changes - at(gap + HISTORY_FILES));
    HistoryColumns {
        tight,
        when: first,
        commit,
        subject,
        files,
        changes,
        end,
    }
}

/// The changes column's width: its label, or the widest pair a row draws.
fn changes_width(list: &Positions, shown: std::ops::Range<usize>) -> usize {
    let places = &list.places;
    // Only the lines in the window: a count scrolled past or gone from the list
    // would cut the subjects drawn.
    let counts = shown.filter_map(|line| match places.line(line) {
        positions::Line::Row(at) => match places.row_at(at)? {
            positions::Row::Commit(nth) => {
                let facts = places.counted_of(nth)?.facts;
                Some((facts.added, facts.removed))
            }
            positions::Row::Current | positions::Row::Point => None,
        },
        positions::Line::File(nth, file) => places.counted_of(nth)?.rows.get(file)?.churn,
        positions::Line::Blank | positions::Line::More(_) => None,
    });
    [
        places.current,
        places.point.as_ref().and_then(|point| point.1),
    ]
    .into_iter()
    .flatten()
    .map(|facts| (facts.added, facts.removed))
    .chain(counts)
    .map(|(added, removed)| width_of(&total_cells(added, removed).concat()))
    .chain([width_of(HISTORY_LABELS[4])])
    .max()
    .unwrap_or(0)
}

/// The widest subject column a row needs.
fn longest_subject(list: &Positions) -> usize {
    list.places.commits[..list.places.branch()]
        .iter()
        .map(|commit| width_of(&commit.subject))
        .chain([width_of(HISTORY_NOW[1]), width_of(HISTORY_LABELS[2])])
        .max()
        .unwrap_or(0)
}

/// The width the menu would take with room to spare: every subject whole up to
/// the cap, then the counts.
fn history_wanted(list: &Positions, shown: std::ops::Range<usize>) -> usize {
    let [_, _, first] = HISTORY_INSETS[0];
    let gap = HISTORY_GAP[0];
    let longest = longest_subject(list).min(HISTORY_SUBJECT[0]);
    let rows = usize::from(first)
        + HISTORY_WHEN
        + gap
        + POSITIONS_ID
        + gap
        + longest
        + gap
        + HISTORY_FILES
        + gap
        + changes_width(list, shown)
        + 2;
    // The branch point row, its ahead clause whole.
    let point = list.places.point_name().map_or(0, |named| {
        let clause = list
            .places
            .ahead
            .and_then(|ahead| ahead_clause(named, ahead))
            .map_or(0, |clause| width_of(&clause));
        usize::from(first)
            + (HISTORY_WHEN + gap).max(width_of(named) + gap)
            + width_of(HISTORY_POINT)
            + clause
            + 2
    });
    rows.max(point)
}

/// The plan, or `None` on a pane that cannot hold the menu. Takes the pane and
/// the footer and never the body's split, for the config menu's reason.
fn positions_plan(
    area: Rect,
    footer_rows: u16,
    margins: (u16, u16),
    notch: Option<Token>,
    list: &Positions,
) -> Option<PositionsPlan> {
    let body = area.height.saturating_sub(1 + footer_rows);
    let left = area.x + margins.0.saturating_sub(1);
    let right = (area.x + area.width).min(area.x + area.width - margins.1 + 1);
    let room = right.saturating_sub(left);
    if room < HISTORY_FLOOR || body <= HISTORY_FRAME {
        return None;
    }
    // The notch's left side needs a column of frame before the token, and its
    // right corner one inside the box's.
    let notch = notch.filter(|token| token.left > left && margins.0 > 0);
    // Hung from the token down to the right margin, leaving the pane to its left
    // in view, while even the tight form fits there; spanning from the left
    // otherwise.
    let hung = notch
        .map(|token| token.left - 1)
        .filter(|hang| right.saturating_sub(*hang) >= HISTORY_FLOOR);
    let reach = notch.map_or(0, |token| token.left + token.width + 2 - left);
    let fit = usize::from(body - HISTORY_FRAME);
    let rows = list.places.lines().min(fit);
    let top = list.places.window(list.caret, rows);
    let wanted = u16::try_from(history_wanted(list, top..top + rows)).unwrap_or(u16::MAX);
    let (left, width) = match hung {
        Some(hang) => (hang, right - hang),
        None => (left, wanted.max(reach).max(HISTORY_FLOOR).min(room)),
    };
    let notch = notch.filter(|token| token.left + token.width + 1 < left + width);
    let columns = history_columns(list, width, top..top + rows);
    let height = HISTORY_FRAME + u16::try_from(rows).unwrap_or(0);
    let area = Rect {
        x: left,
        y: area.y + 1,
        width,
        height,
    };
    let words = show_spans(area, columns, &show_words(list, columns.tight));
    let readings = (list.on_commit() && words.len() == 2).then(|| [words[0], words[1]]);
    Some(PositionsPlan {
        area,
        notch,
        top,
        rows,
        columns,
        readings,
        words,
    })
}

/// The cells a pointer is told an overlay occupies. One derivation for all three
/// boxes: a field added to [`Sheet`] otherwise needs the same edit three times.
fn overlay_target(area: Rect, close: (u16, u16)) -> Sheet {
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

/// The plan for the open list, or `None` where the pane draws none. **Every
/// caller comes through here**, so the drawn box and the box the pointer is
/// told about are one derivation.
fn positions_drawn(
    area: Rect,
    footer_rows: u16,
    margins: (u16, u16),
    chrome: &Chrome,
    view: &View,
) -> Option<PositionsPlan> {
    let list = chrome.positions.as_ref()?;
    let notch = position_token(area, chrome, view, margins);
    positions_plan(area, footer_rows, margins, notch, list)
}

/// How many lines the list's window has on this pane, and zero where it draws none.
/// The notch moves the box's width and never its rows, so none is needed here.
fn positions_rows_of(area: Rect, footer_rows: u16, margins: (u16, u16), list: &Positions) -> usize {
    positions_plan(area, footer_rows, margins, None, list).map_or(0, |plan| plan.rows)
}

/// How long ago `when` was, in the widest unit that leaves it two digits. An age rather
/// than a stamp, the question being how recent and never which day, and `now` is passed
/// in because a clock read twice in one frame gives two rows two presents.
fn spelled_age(when: i64, now: i64) -> String {
    let since = now.saturating_sub(when).max(0);
    for (unit, each) in [
        ('y', 60 * 60 * 24 * 365),
        ('w', 60 * 60 * 24 * 7),
        ('d', 60 * 60 * 24),
        ('h', 60 * 60),
        ('m', 60),
    ] {
        if since >= each {
            return format!("{}{unit}", since / each);
        }
    }
    format!("{since}s")
}

/// How long ago a write was: `now` or `4s` inside the pulse's span, then
/// `22s ago`, `3m ago` or `2h ago`.
fn age(since: std::time::Duration) -> String {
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

/// The value cell of the row the caret is on, for its receipt to run over.
#[must_use]
pub fn menu_cell(area: Rect, chrome: &Chrome, files: usize) -> Option<Rect> {
    let menu = chrome.menu.as_ref()?;
    let row = *menu::rows(menu.caret.tab).get(menu.caret.at)?;
    let value = row.value(menu.settings)?;
    let footer = Footer::plan(area, chrome, files).height();
    let plan = menu_plan(area, footer, margins_of(area.width), menu)?;
    let window = menu.caret.window(plan.rows);
    let offset = menu.caret.at.checked_sub(window)?;
    Some(plan.drawn_value(offset, row, &value.word, value.short).1)
}

/// How many rows the config menu's window has on this pane, and zero where it
/// draws none.
fn menu_rows_of(area: Rect, footer_rows: u16, margins: (u16, u16), menu: &Menu) -> usize {
    menu_plan(area, footer_rows, margins, menu).map_or(0, |plan| plan.rows)
}

/// `1-6 of 9`, in the gestures sheet's own words: a box that cannot draw everything it
/// holds says so the same way wherever it happens.
fn overlay_counter(top: usize, rows: usize, of: usize) -> String {
    format!("{}-{} of {of} ", top + 1, top + rows)
}

/// Where the config menu is drawn and how its rows are laid out inside it.
struct MenuPlan {
    /// The whole box, frame included.
    area: Rect,
    /// Columns in from the frame where a label starts.
    inset: usize,
    /// Row slots the window has, the same on every tab.
    rows: usize,
    /// Whether the blank rows under the strip and above the bottom edge are drawn.
    air: bool,
    /// Whether the description lines are drawn.
    describe: bool,
    /// Whether the tab's rows are more than the window draws.
    overflow: bool,
    /// Whether the strip is one name and its place rather than every tab.
    collapsed: bool,
    /// The counter its title bar carries, where it cannot draw them all.
    counter: Option<String>,
    /// The close control's cell.
    close: (u16, u16),
}

impl MenuPlan {
    /// The strip's row.
    const fn strip_row(&self) -> u16 {
        self.area.y + 1
    }

    /// The screen row of the slot `offset` rows down the window.
    fn row_y(&self, offset: usize) -> u16 {
        self.area.y + 2 + u16::from(self.air) + u16::try_from(offset).unwrap_or(0)
    }

    /// The left column of the strip.
    fn strip_x(&self) -> u16 {
        self.area.x + u16::try_from(self.inset).unwrap_or(1) - 1
    }

    /// Each tab's columns when the strip is whole.
    fn spans(&self) -> [(u16, u16); TABS.len()] {
        let mut spans = [(0, 0); TABS.len()];
        let mut x = self.strip_x();
        for (at, (name, _)) in TABS.iter().enumerate() {
            let w = u16::try_from(name.len() + 2).unwrap_or(0);
            spans[at] = (x, x + w);
            x += w + 1;
        }
        spans
    }

    /// The collapsed strip's text between its arrows for tab `tab`, and the
    /// two arrow cells.
    fn collapsed_strip(&self, tab: usize) -> (String, (u16, u16)) {
        // Padded to the widest name, so the arrows keep their cells on every tab.
        let text = format!("{:<NAME_WIDTH$} {}/{}", TABS[tab].0, tab + 1, TABS.len());
        let x = self.area.x + u16::try_from(self.inset).unwrap_or(0);
        let end = x + u16::try_from(width_of(&text) + 3).unwrap_or(1);
        (text, (x, end))
    }

    /// What a pointer needs to know about it.
    fn target(&self, tab: usize) -> Sheet {
        let mut sheet = overlay_target(self.area, self.close);
        sheet.first = self.row_y(0);
        sheet.rows = u16::try_from(self.rows).unwrap_or(0);
        sheet.strip = crate::input::Strip {
            row: self.strip_row(),
            spans: if self.collapsed {
                [(0, 0); TABS.len()]
            } else {
                self.spans()
            },
            steps: self.collapsed.then(|| self.collapsed_strip(tab).1),
        };
        sheet.overflow = self.overflow;
        sheet
    }

    /// The word a value row draws and the cells it takes. A wider value grows
    /// left over the gap after its own label, and takes its short form where
    /// the row has no room for it.
    fn drawn_value<'a>(
        &self,
        offset: usize,
        row: menu::Row,
        word: &'a str,
        short: Option<&'static str>,
    ) -> (&'a str, Rect) {
        let room = usize::from(self.area.width).saturating_sub(self.inset * 2 + VALUE_WIDTH);
        let spare = room.saturating_sub(width_of(row.label()) + MENU_GAP);
        let word = match short {
            Some(short) if width_of(word) > VALUE_WIDTH + spare => short,
            _ => word,
        };
        let cell = self.value_cell(offset);
        let width = u16::try_from(width_of(word)).unwrap_or(0);
        let end = cell.x + cell.width;
        let x = end.saturating_sub(width);
        (
            word,
            Rect {
                x,
                width: end - x,
                ..cell
            },
        )
    }

    /// The value cell of the slot `offset` rows down the window.
    fn value_cell(&self, offset: usize) -> Rect {
        let x =
            self.area.x + self.area.width - u16::try_from(self.inset + VALUE_WIDTH).unwrap_or(0);
        Rect {
            x,
            y: self.row_y(offset),
            width: u16::try_from(VALUE_WIDTH).unwrap_or(0),
            height: 1,
        }
    }
}

/// Where the gestures sheet goes, or `None` on a pane that cannot hold one.
fn sheet_plan(area: Rect, footer_rows: u16, margins: (u16, u16), page: usize) -> Option<SheetPlan> {
    let body = area.height.saturating_sub(1 + footer_rows);
    let room = area.width.saturating_sub(margins.0 + margins.1);
    let level = usize::from(sheet_fields(0, 0, true).2 > usize::from(room));

    // Rows the body has for a page, which is the whole of the height axis now.
    let capacity = usize::from(body).saturating_sub(SHEET_FRAME);
    // The floor, stated once and early rather than folded into the rung sequence. Below
    // it no rung fits on the height axis at all, and not only the paged ones: the
    // shortest rung above them is the two-column one, which is many times as tall.
    if capacity < SHEET_FLOOR {
        return None;
    }
    // The row sets, widest first, so a pane with the columns for the mouse group
    // pages it rather than dropping it.
    let sets = std::iter::once((0, true))
        .chain((0..=KEYBOARD.len() - SHEET_KEEP.len()).map(|from| (from, false)));

    // The order is the ruling's: the roomy rung where there is room for it, then
    // every row in one column, then the two-column rung that buys height with
    // width, then the paged rungs, widest row set first. A rung the line costs a
    // row is offered with it and then without; the roomy rung once because the
    // line is free there, and a paged one because it can weigh the line itself.
    let rungs = std::iter::once_with(roomy_fit)
        .chain(
            [true, false]
                .into_iter()
                .map(move |said| column_fit(level, 0, true, said)),
        )
        .chain([0, 1].into_iter().flat_map(|spelling| {
            let placed = sheet_beside(spelling);
            [true, false]
                .into_iter()
                .map(move |said| beside_fit(spelling, placed, said))
        }))
        .chain(sets.map(move |(from, mouse)| paged_fit(level, from, mouse, page, capacity, true)));
    for fit in rungs {
        let height = fit.rows + SHEET_FRAME;
        if fit.total > usize::from(room) || height > usize::from(body) {
            continue;
        }
        let width = fit.total as u16;
        let height = height as u16;
        let left = area.x + margins.0 + (room - width) / 2;
        let top = area.y + 1 + (body - height) / 2;
        return Some(SheetPlan {
            area: Rect {
                x: left,
                y: top,
                width,
                height,
            },
            level: fit.level,
            shape: fit.shape,
            // Three in from the right edge: `┐`, the space before it, and this.
            close: (left + width - 3, top),
            pages: fit.pages,
        });
    }
    None
}

/// How many pages `?` walks through on this pane before the sheet closes, and
/// zero on a pane that draws none.
fn sheet_pages_of(area: Rect, footer_rows: u16, margins: (u16, u16)) -> usize {
    sheet_plan(area, footer_rows, margins, 0).map_or(0, |plan| plan.pages)
}

/// What one rung would cost and what it would draw, before it is known to fit.
struct Fit {
    /// Which spelling this rung takes.
    level: usize,
    /// The whole sheet's width at this rung.
    total: usize,
    /// Rows it draws, frame excluded.
    rows: usize,
    /// What the drawer will be told to draw.
    shape: Shape,
    /// How many pages `?` walks through before it closes.
    pages: usize,
}

/// One column, every row drawn, headed and with air around it.
fn roomy_fit() -> Fit {
    let (group, total) = sheet_roomy();
    Fit {
        level: 0,
        total,
        rows: sheet_roomy_rows(),
        shape: Shape::Roomy { group },
        pages: 1,
    }
}

/// One column, at a spelling the pane picked, with the mouse group below the
/// keyboard group or dropped, and `from` keyboard rows already gone.
fn column_fit(level: usize, from: usize, mouse: bool, offer: bool) -> Fit {
    // A capacity nothing can exceed is one page by arithmetic, which is the whole of
    // what makes this rung and the paged ones one constructor.
    paged_fit(level, from, mouse, 0, usize::MAX, offer)
}

/// One column, `capacity` rows of it at a time, showing page `page`.
fn paged_fit(
    level: usize,
    from: usize,
    mouse: bool,
    page: usize,
    capacity: usize,
    offer: bool,
) -> Fit {
    let (keys, verb, total) = sheet_fields(level, from, mouse);
    let bare = sheet_rows(from, mouse, false);
    let purpose = offer && purpose_fits(from, mouse, bare, capacity);
    let lines = if purpose {
        sheet_rows(from, mouse, true)
    } else {
        bare
    };
    let pages = lines.div_ceil(capacity.max(1)).max(1);
    let page = page.min(pages - 1);
    let skip = page * capacity;
    let take = capacity.min(lines - skip);
    Fit {
        level,
        total,
        // The box is the pane's, not this page's.
        rows: capacity.min(lines),
        shape: Shape::Column(Column {
            from,
            mouse,
            purpose,
            group: Group {
                at: 1,
                keys,
                verb,
                gap: SHEET_GAP,
            },
            skip,
            take,
        }),
        pages,
    }
}

/// Two columns, keyboard beside mouse, every row drawn.
fn beside_fit(level: usize, placed: (Group, Group, usize), purpose: bool) -> Fit {
    let (keyboard, mouse, total) = placed;
    Fit {
        level,
        total,
        rows: sheet_beside_rows(purpose),
        shape: Shape::Beside {
            keyboard,
            mouse,
            purpose,
        },
        pages: 1,
    }
}

/// Which of the sheet's three shapes a rung draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// One column: the first `from` entries of [`DROP_ORDER`] already given up,
    /// the mouse group below the keyboard group or gone.
    Column(Column),
    /// One column, every row drawn, the sections headed and air around them.
    Roomy {
        /// The single column every section's rows share.
        group: Group,
    },
    /// Two columns, every row drawn, each group placed by the layout.
    Beside {
        /// The keyboard group, on the left.
        keyboard: Group,
        /// The mouse group, on the right.
        mouse: Group,
        /// Whether [`SHEET_PURPOSE`] heads the two of them.
        purpose: bool,
    },
}

/// One page of a one-column rung: what it draws, and where in the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Column {
    /// How many entries of [`DROP_ORDER`] have been given up.
    from: usize,
    /// Whether the mouse group is drawn below the keyboard group.
    mouse: bool,
    /// Whether [`SHEET_PURPOSE`] heads the stream, which [`purpose_fits`] rules.
    purpose: bool,
    /// The single column both groups share, so their rows stay a table.
    group: Group,
    /// Lines of [`column_lines`] this page starts after.
    skip: usize,
    /// Lines this page draws, which on the last page is fewer than the box has
    /// rows.
    take: usize,
}

impl Shape {
    /// The ordinals the page counter draws, or `None` when this shape draws every
    /// gesture the tables hold.
    fn shown(self) -> Option<(usize, usize)> {
        match self {
            Self::Column(page) => shown_of(page),
            // Both draw the whole table or are not selected, so there is never
            // anything for a counter to say.
            Self::Roomy { .. } | Self::Beside { .. } => None,
        }
    }
}

/// A laid-out gestures sheet: where it goes and which rung it draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SheetPlan {
    /// The whole sheet, frame included.
    area: Rect,
    /// Which spelling every cell takes: 0 wide, 1 tight.
    level: usize,
    /// Roomy, one column or two, with each group's fields and placement.
    shape: Shape,
    /// The close control's cell.
    close: (u16, u16),
    /// How many pages `?` walks through on this pane before it closes.
    pages: usize,
}

impl SheetPlan {
    /// What a pointer needs to know about it.
    fn target(&self) -> Sheet {
        overlay_target(self.area, self.close)
    }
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

    fn header(&mut self, area: Rect, view: &View, chrome: &Chrome) {
        // The worktree name leads the left, which is the one place the layout departs
        // from `assets/preview.svg` on purpose: a title bar reading `vigia` spends six
        // of forty columns telling the reader which program they started, and what they
        // cannot tell by looking is which *tree*.
        let edge = counts_edge(area.width, self.trailing);
        let owned = Right::of(view, chrome, self.text_area(area).width as usize, edge)
            .parts(chrome, self.theme, edge);
        let right: Vec<(&str, Style)> = owned
            .iter()
            .map(|(text, ink)| (text.as_str(), *ink))
            .collect();
        // One style across both facts on the left, and that is a ruling. Drawing the
        // count in the mode word's dim grey gives one clause two weights, telling the
        // reader in colour that these are separate claims.
        let rungs = header_left(chrome, view);
        let texts: Vec<&str> = rungs.iter().map(|(text, _)| text.as_str()).collect();
        self.status_line(area, &texts, self.theme.chrome, &right);
        if let Some(beat) = &chrome.pulse
            && let Some(x) = pulse_at(area, chrome, view, (self.inset, self.trailing), &rungs)
        {
            let ink = if beat.hot {
                self.theme.spark_hot
            } else {
                self.theme.chrome_dim
            };
            self.put(x, area.y, &beat.cells, width_of(&beat.cells), ink);
        }
        // Over the rung that was just drawn, so a pointer resting on the token lifts
        // the same cells the pointer was told about. B10's ladder minus its top rung,
        // which is the close control's rule: a hover says clickable, nothing more.
        if chrome.worktrees.is_none()
            && self.hovered == Some(Hovered::Name)
            && let Some(token) = name_token(
                area,
                chrome,
                view,
                (self.inset, self.trailing),
                &rungs,
                false,
            )
        {
            let name = worktree_name(&chrome.worktree);
            self.put(
                token.left,
                token.row,
                &name,
                width_of(&name).min(usize::from(token.width)),
                self.theme.path_hover,
            );
        }
        if chrome.positions.is_none()
            && self.hovered == Some(Hovered::Position)
            && let Some(token) = token_in(area, chrome, view, (self.inset, self.trailing), &rungs)
        {
            self.put(
                token.left,
                token.row,
                &token_of(chrome),
                usize::from(token.width),
                self.theme.path_hover,
            );
        }
    }

    /// The footer, on the bottom one or two rows of `area`.
    fn footer(&mut self, area: Rect, view: &View, chrome: &Chrome, footer: &Footer<'_>) {
        let right = footer_right(footer, chrome, view);

        let style = footer.voice.map_or(self.theme.chrome_dim, |voice| {
            voice_style(voice, self.theme)
        });
        let bottom = Rect {
            y: area.y + area.height - 1,
            height: 1,
            ..area
        };

        // Above the footer's own rows, and full bleed like the one over the diff.
        if footer.rule {
            self.rule(Rect {
                y: bottom.y - footer.rows,
                height: 1,
                ..area
            });
        }

        // Where `put_right` will place that string, and how much of its head the
        // readouts occupy. Computed from the same two strings it is drawn from,
        // so the tint below cannot address a column the text does not.
        let text = self.text_area(bottom);
        let placed = text.x + text.width - width_of(&right).min(usize::from(text.width)) as u16;
        let readouts = width_of(&footer.diagnostics);

        if footer.rows == 2 {
            // State above, hints below. The hints keep the bottom row they had
            // at eighty columns, so narrowing a pane moves the new line in
            // rather than moving the old one out from under the reader.
            let upper = Rect {
                y: bottom.y - 1,
                ..bottom
            };
            self.status_line(
                upper,
                &[""],
                self.theme.chrome_dim,
                &[(right.as_str(), self.theme.chrome_dim)],
            );
            // The inset row for the reason `placed` uses one: the walk is bounded
            // by its `row`'s right edge, and the text's edge is not the pane's.
            self.tint_readouts(Rect { y: upper.y, ..text }, placed, readouts);
            self.status_line(bottom, &[footer.left], style, &[]);
        } else {
            self.status_line(
                bottom,
                &[footer.left],
                style,
                &[(right.as_str(), self.theme.chrome_dim)],
            );
            self.tint_readouts(text, placed, readouts);
        }
    }

    /// Give the footer's right-hand side the three colours the picture draws.
    fn tint_readouts(&mut self, row: Rect, at: u16, readouts: usize) {
        // A measurement and its unit: a run opening with a digit or the
        // over-magnitude sigil, carried through the letters that name the unit.
        // The label `frame` opens with a letter and so is never picked up.
        if row.y >= self.buf.area.bottom() {
            return;
        }
        let edge = row.x.saturating_add(row.width).min(self.buf.area.right());
        let end = at.saturating_add(readouts as u16).min(edge);
        let opening = |c: char| c.is_ascii_digit() || c == '>';
        let carrying = |c: char| c.is_ascii_digit() || c == '.' || c.is_ascii_alphabetic();
        let mut x = at.min(edge);
        while x < end {
            let head = self.buf[(x, row.y)].symbol().chars().next();
            if !head.is_some_and(opening) {
                x += 1;
                continue;
            }
            self.buf[(x, row.y)].set_style(self.theme.chrome);
            x += 1;
            while x < end
                && self.buf[(x, row.y)]
                    .symbol()
                    .chars()
                    .next()
                    .is_some_and(carrying)
            {
                self.buf[(x, row.y)].set_style(self.theme.chrome);
                x += 1;
            }
        }

        // Bounded to the state's own columns, which start where the diagnostics end.
        let mut glyph = [0u8; 4];
        let glyph: &str = FOLLOW_MARK.encode_utf8(&mut glyph);
        for x in end.min(edge)..edge {
            if self.buf[(x, row.y)].symbol() == glyph {
                self.buf[(x, row.y)].set_style(self.theme.added);
                return;
            }
        }
    }

    /// Draw the pinned file list, `SPEC.md` §11.1's upper region.
    fn list(&mut self, area: Rect, available: u16, view: &View, pane: u16) {
        // Against this region's full width rather than the rect it was handed: `area`
        // has already lost the bar's columns when one is drawn, and deciding from it
        // would make the caret's presence depend on whether the list happens to be
        // scrollable.
        let caret = affords_caret(available, pane);
        let gutter = if caret { caret_gutter(pane) as u16 } else { 0 };

        // The caret sits on the pane's own leading column, and the row starts after
        // whatever margin is left over.
        let left = area.x;

        // From the pane, less the caret's gutter and less a scrollbar column whether or
        // not one was taken, for [`affords_caret`]'s reason one element out.
        let shown = usize::from(area.height);
        let inner = planning_width(available, pane, gutter);
        let columns = Columns::plan(inner, self.glyphs);
        // Hoisted beside the width it goes with, because it is a property of the region
        // and not of any row.
        let origin_x = area.x.saturating_add(self.inset).saturating_add(gutter);

        // The file index is walked rather than added to the offset: with run separators
        // in the window a drawn row and a file are not the same ordinal, so `list_top +
        // offset` names the wrong file from the first separator onwards — and it names
        // it *silently*, putting the caret on a neighbour.
        let mut file = view.list_top;
        for (offset, row) in view.list.iter().take(shown).enumerate() {
            let y = area.y + offset as u16;
            let entry = match row {
                ListRow::Group { origin, count } => {
                    self.group_row(
                        Rect {
                            y,
                            height: 1,
                            x: origin_x,
                            width: inner,
                        },
                        *origin,
                        *count,
                    );
                    continue;
                }
                ListRow::File(entry) => entry,
            };
            let at = file;
            file += 1;
            // Saturating, because `list_top` is not bounded by the file count: a pane
            // too short for a region hands the reader's request back untouched, so
            // `View::collect` can legitimately report `usize::MAX` here.
            let current = caret && at == view.top.file;
            if current {
                self.put(left, y, CARET, CARET_WIDTH, self.theme.pulse);
            }
            self.file_row(
                Rect {
                    y,
                    height: 1,
                    // `area.x` is this region's leading column: `Bar::narrows` takes the
                    // *width* on the right without moving the origin, so it is the
                    // origin `render` handed down.
                    x: origin_x,
                    width: inner,
                },
                &Heading::of(entry, view.grouped),
                view.scale,
                &columns,
                current,
                // The one region hover answers on, and a literal for the same
                // reason `current` is one at the other call site: a mark confined
                // by a parameter cannot reach a region that was never meant to
                // carry it, where one confined by geometry is only ever as safe as
                // the layout that happens to be drawn.
                true,
            );
        }
    }

    /// One run's separator: `──  staged  2 ─────────`.
    fn group_row(&mut self, area: Rect, origin: Origin, count: usize) {
        let room = usize::from(area.width);
        let ink = match origin {
            Origin::Staged => self.theme.staged,
            Origin::Unstaged => self.theme.chrome,
        };
        let word = origin.label();
        if room < width_of(word) {
            return;
        }

        // Widest first, and every rung is built rather than measured twice: the
        // leading rule is what places the word, so the two cannot disagree about
        // where it starts.
        let lead = "\u{2500}\u{2500}  ";
        let tally = format!("  {count} ");
        let (lead, tally) = if width_of(lead) + width_of(word) + width_of(&tally) <= room {
            (lead, tally)
        } else if width_of(lead) + width_of(word) < room {
            (lead, String::new())
        } else {
            ("", String::new())
        };

        let mut at = area.x;
        if !lead.is_empty() {
            at = self.put(at, area.y, lead, room, self.theme.chrome_dim);
        }
        let used = usize::from(at - area.x);
        at = self.put(at, area.y, word, room - used, ink);
        let used = usize::from(at - area.x);
        if !tally.is_empty() {
            at = self.put(at, area.y, &tally, room - used, self.theme.chrome_dim);
        }

        // The trailing rule takes whatever is left, which is what makes the row
        // read as a rule with a word on it rather than as a word with two dashes
        // in front. Nothing is drawn where nothing is left.
        let rest = room - usize::from(at - area.x);
        if rest > 0 {
            self.rule(Rect {
                x: at,
                width: rest as u16,
                height: 1,
                ..area
            });
        }
    }

    /// Draw a one-column scrollbar down the right of `area`.
    fn scrollbar(&mut self, area: Rect, whose: Grabbed, scroll: Scroll) {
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
    fn rule(&mut self, area: Rect) {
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

    /// Draw the gestures sheet over whatever the regions already drew.
    /// The config menu, drawn over cells the regions have already painted.
    /// `SPEC.md` §11.2 B22. It shares the sheet's frame, splice, counter and close
    /// control, so the two read as one kind of thing.
    fn menu(&mut self, plan: &MenuPlan, menu: &Menu) {
        let area = plan.area;
        let frame = self.theme.chrome_dim;
        let width = usize::from(area.width);
        let rounded = !matches!(self.glyphs, Glyphs::Block);

        self.overlay_head(
            area,
            MENU_TITLE,
            MENU_SPLICE,
            plan.counter.as_deref().unwrap_or_default(),
            plan.close,
        );
        self.sheet_pipes_over(area, area.y + 1);
        self.menu_strip(plan, menu.caret.tab, !rounded);

        let rows = menu::rows(menu.caret.tab);
        let window = menu.caret.window(plan.rows);
        for offset in 0..plan.rows {
            let Some(row) = rows.get(window + offset).copied() else {
                break;
            };
            self.menu_row(plan, menu, offset, row, window);
        }

        if plan.describe
            && let Some(row) = rows.get(menu.caret.at)
        {
            let inset = u16::try_from(plan.inset).unwrap_or(0);
            let y = area.y + area.height - 4;
            let room = width.saturating_sub(plan.inset * 2);
            for (line, text) in wrapped_two(&menu.describe(*row), room).iter().enumerate() {
                let y = y + u16::try_from(line).unwrap_or(0);
                self.put_marked(area.x + inset, y, text, room, frame);
            }
        }

        let hint =
            widest_fitting_or_last(&MENU_HINT_RUNGS, width.saturating_sub(2 + MENU_EDGE_RULE));
        let corners = if rounded {
            ('╰', '╯')
        } else {
            ('└', '┘')
        };
        self.box_edge(
            area.x,
            area.y + area.height - 1,
            width,
            corners,
            (hint, ""),
            frame,
        );
        if !hint.is_empty() {
            self.put(
                area.x + 1,
                area.y + area.height - 1,
                hint,
                width_of(hint),
                frame,
            );
        }
    }

    /// The tab strip, ratatui's own `Tabs` when whole.
    fn menu_strip(&mut self, plan: &MenuPlan, tab: usize, ascii: bool) {
        let y = plan.strip_row();
        let lit = self.theme.chrome;
        let active = lit.add_modifier(Modifier::REVERSED | Modifier::BOLD);
        if plan.collapsed {
            let (text, (back, on)) = plan.collapsed_strip(tab);
            self.put(back + 2, y, &text, width_of(&text), lit);
            let arrows = if ascii { ["<", ">"] } else { ["‹", "›"] };
            for (cell, glyph) in [back, on].into_iter().zip(arrows) {
                let ink = if self.hovered == Some(Hovered::Button(cell, y)) {
                    self.theme.path_hover
                } else {
                    lit
                };
                self.put(cell, y, glyph, 1, ink);
            }
            // The name of the active tab in the same marking the whole strip uses.
            let name_x = back + 2;
            self.put(name_x, y, TABS[tab].0, width_of(TABS[tab].0), active);
            return;
        }
        let spans = plan.spans();
        let strip = Rect {
            x: plan.strip_x(),
            y,
            width: u16::try_from(STRIP_WIDTH).unwrap_or(0),
            height: 1,
        };
        ratatui::widgets::Widget::render(
            ratatui::widgets::Tabs::new(tab_titles().to_vec())
                .select(tab)
                .style(lit)
                .highlight_style(active)
                .divider(ratatui::text::Span::styled("·", self.theme.chrome_dim))
                .padding("", ""),
            strip,
            self.buf,
        );
        if let Some(Hovered::MenuTab(at)) = self.hovered
            && at != tab
            && let Some((from, to)) = spans.get(at)
        {
            for x in *from..*to {
                if let Some(cell) = self.buf.cell_mut((x, y)) {
                    cell.set_style(self.theme.path_hover);
                }
            }
        }
    }

    /// One row: its mark, its name, and its value.
    fn menu_row(
        &mut self,
        plan: &MenuPlan,
        menu: &Menu,
        offset: usize,
        row: menu::Row,
        window: usize,
    ) {
        let area = plan.area;
        let y = plan.row_y(offset);
        let at = window + offset;
        let inset = u16::try_from(plan.inset).unwrap_or(0);
        let carets = at == menu.caret.at;
        let pointed = self.hovered == Some(Hovered::MenuRow(y));
        let value = row.value(menu.settings);
        let held = value.as_ref().is_some_and(|value| value.held);
        let name = if held {
            self.theme.chrome_dim
        } else {
            row_ink(self.theme, carets, pointed)
        };

        if carets {
            self.put(area.x + inset - 2, y, CARET, 1, name);
        }
        let room = usize::from(area.width).saturating_sub(plan.inset * 2 + VALUE_WIDTH);
        self.put(area.x + inset, y, row.label(), room, name);

        let Some(menu::Value {
            word,
            short,
            on,
            held,
        }) = value
        else {
            return;
        };
        let ink = match row {
            _ if held => self.theme.chrome_dim,
            menu::Row::Protocol | menu::Row::Glyphs => self.theme.chrome,
            menu::Row::Cleanup if on => self.theme.chrome,
            menu::Row::Cleanup => self.theme.chrome_dim,
            _ if on => self.theme.added,
            _ => self.theme.removed,
        };
        let (word, cell) = plan.drawn_value(offset, row, &word, short);
        self.put(cell.x, y, word, usize::from(cell.width), ink);
    }

    /// The history menu, dropped from the header's position token.
    fn positions(&mut self, plan: &PositionsPlan, list: &Positions, now: i64) {
        let area = plan.area;
        let frame = self.theme.chrome_dim;
        let width = usize::from(area.width);
        self.blank(area, frame);
        self.drop_top(area, plan.notch, 0);
        self.sheet_pipes_over(area, area.y + 1);
        let columns = plan.columns;
        let x = area.x;
        let end = x + columns.end;
        let room = |from: u16| usize::from(end.saturating_sub(from));
        let labels = [
            (Some(columns.when), HISTORY_LABELS[0]),
            (Some(columns.commit), HISTORY_LABELS[1]),
            (Some(columns.subject), HISTORY_LABELS[2]),
            (columns.files, HISTORY_LABELS[3]),
            (
                columns
                    .changes
                    .map(|_| columns.end - u16::try_from(width_of(HISTORY_LABELS[4])).unwrap_or(0)),
                HISTORY_LABELS[4],
            ),
        ];
        for (offset, label) in labels {
            if let Some(offset) = offset {
                self.put(x + offset, area.y + 1, label, room(x + offset), frame);
            }
        }
        // The row a line belongs to: its own, or for a file line the commit's.
        let owner = |line: usize| match list.places.line(line) {
            positions::Line::Row(at) => Some(at),
            positions::Line::File(nth, _) | positions::Line::More(nth) => Some(nth + 1),
            positions::Line::Blank => None,
        };
        for (line, y) in (plan.top..plan.top + plan.rows).zip(area.y + 3..) {
            match list.places.line(line) {
                positions::Line::Row(at) => self.history_row(plan, list, at, y, now),
                positions::Line::Blank => {
                    // A blank line carries the rail, lit where both its rows are.
                    let lit = line
                        .checked_sub(1)
                        .and_then(owner)
                        .is_some_and(|at| list.lit(at))
                        && owner(line + 1).is_some_and(|at| list.lit(at));
                    self.history_rail(x, y, columns.tight, lit, false);
                }
                positions::Line::File(nth, file) => {
                    self.history_rail(x, y, columns.tight, list.lit(nth + 1), false);
                    self.history_file(plan, list, nth, file, y);
                }
                positions::Line::More(nth) => {
                    self.history_rail(x, y, columns.tight, list.lit(nth + 1), false);
                    self.history_more(plan, list, nth, y);
                }
            }
        }
        // The rule over the `show` line.
        let rule_y = area.y + area.height - 3;
        let rule: String = std::iter::once('├')
            .chain(std::iter::repeat_n(RULE, width.saturating_sub(2)))
            .chain(std::iter::once('┤'))
            .collect();
        self.put(x, rule_y, &rule, width, frame);
        self.history_show(plan, list);
        let hint = widest_fitting_or_last(
            if list.on_commit() {
                &HISTORY_HINT_RUNGS
            } else {
                &HISTORY_FIXED_RUNGS
            },
            width.saturating_sub(2 + MENU_EDGE_RULE),
        );
        let bottom = self.corners(false);
        self.box_edge(
            x,
            area.y + area.height - 1,
            width,
            bottom,
            (hint, ""),
            frame,
        );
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

    /// A dropped menu's top edge, open under the header token it drops from,
    /// which the token's own box wraps on the header row. `pad` is the blank
    /// columns between the token and its right corner.
    fn drop_top(&mut self, area: Rect, notch: Option<Token>, pad: u16) {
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

    /// The rail's cell on one line: lit over what the diff holds, `┴` at the
    /// branch point.
    fn history_rail(&mut self, x: u16, y: u16, tight: bool, lit: bool, point: bool) {
        let [_, rail, _] = HISTORY_INSETS[usize::from(tight)];
        let (glyph, style) = match (point, lit) {
            (true, _) => ("┴", self.theme.chrome_dim),
            (false, true) => ("┃", self.theme.chrome),
            (false, false) => ("╎", self.theme.chrome_dim),
        };
        self.put(x + rail, y, glyph, 1, style);
    }

    /// One row of the history menu: now, a commit, or the branch point.
    fn history_row(&mut self, plan: &PositionsPlan, list: &Positions, at: usize, y: u16, now: i64) {
        let columns = plan.columns;
        let x = plan.area.x;
        let end = x + columns.end;
        let dim = self.theme.chrome_dim;
        let carets = at == list.caret.at;
        let pointed = self.hovered == Some(Hovered::PositionRow(y));
        let ink = row_ink(self.theme, carets, pointed);
        let [caret, _, _] = HISTORY_INSETS[usize::from(columns.tight)];
        if carets {
            self.put(x + caret, y, CARET, 1, ink);
        }
        let row = list.places.row_at(at);
        self.history_rail(
            x,
            y,
            columns.tight,
            list.lit(at),
            row == Some(positions::Row::Point),
        );
        // A subject stops before the first counts column drawn.
        let stop = columns
            .files
            .or(columns.changes)
            .map_or(end, |from| x + from)
            .saturating_sub(u16::try_from(HISTORY_GAP[usize::from(columns.tight)]).unwrap_or(0));
        let subject_at = x + columns.subject;
        let subject_room = usize::from(stop.saturating_sub(subject_at));
        match row {
            Some(positions::Row::Current) => {
                self.put(
                    x + columns.when,
                    y,
                    HISTORY_NOW[0],
                    usize::from(end - x - columns.when),
                    ink,
                );
                self.put(subject_at, y, HISTORY_NOW[1], subject_room, dim);
                if let Some(facts) = list.places.current {
                    self.history_facts(columns, x, y, facts);
                }
            }
            Some(positions::Row::Point) => {
                let named = list.places.point_name().unwrap_or_default();
                let from = x + columns.when;
                let after = self.put(from, y, named, usize::from(end.saturating_sub(from)), ink);
                let gap = u16::try_from(HISTORY_GAP[usize::from(columns.tight)]).unwrap_or(0);
                let said = (x + columns.commit).max(after + gap);
                let after = self.put(
                    said,
                    y,
                    HISTORY_POINT,
                    usize::from(end.saturating_sub(said)),
                    dim,
                );
                // Whole or not at all: a cut count reads as a smaller one.
                if let Some(clause) = list
                    .places
                    .ahead
                    .and_then(|ahead| ahead_clause(named, ahead))
                    && width_of(&clause) <= usize::from(end.saturating_sub(after))
                {
                    self.put(after, y, &clause, width_of(&clause), dim);
                }
            }
            Some(positions::Row::Commit(nth)) => {
                let Some(commit) = list.places.commits.get(nth) else {
                    return;
                };
                let age = spelled_age(commit.when, now);
                self.put(x + columns.when, y, &age, width_of(&age), dim);
                self.put(x + columns.commit, y, &commit.named, POSITIONS_ID, dim);
                let gap = HISTORY_GAP[usize::from(columns.tight)];
                // The subject column is never narrower than `not committed
                // yet`, so `new` always fits beside some of the subject.
                let room = if list.places.is_new(nth) {
                    let word = width_of(HISTORY_NEW);
                    let at = stop.saturating_sub(u16::try_from(word).unwrap_or(0));
                    self.put(at, y, HISTORY_NEW, word, self.theme.path_live);
                    subject_room.saturating_sub(word + gap)
                } else {
                    subject_room
                };
                self.put_marked(subject_at, y, &commit.subject, room, ink);
                if let Some(counted) = list.places.counted_of(nth) {
                    self.history_facts(columns, x, y, counted.facts);
                }
            }
            None => {}
        }
    }

    /// Where an open commit's file lines start, and how far they may run.
    fn history_file_room(plan: &PositionsPlan) -> (u16, usize) {
        let columns = plan.columns;
        let x = plan.area.x;
        let stop = columns
            .files
            .or(columns.changes)
            .map_or(x + columns.end, |from| x + from)
            .saturating_sub(u16::try_from(HISTORY_GAP[usize::from(columns.tight)]).unwrap_or(0));
        let from = x + columns.subject + HISTORY_FILE_INDENT;
        (from, usize::from(stop.saturating_sub(from)))
    }

    /// One file an open commit changed, under its subject, with its own changes
    /// where the changes column is drawn.
    fn history_file(
        &mut self,
        plan: &PositionsPlan,
        list: &Positions,
        nth: usize,
        file: usize,
        y: u16,
    ) {
        let Some(row) = list
            .places
            .counted_of(nth)
            .and_then(|counted| counted.rows.get(file))
        else {
            return;
        };
        let (from, room) = Self::history_file_room(plan);
        self.put_marked(from, y, &row.path, room, self.theme.chrome_dim);
        if plan.columns.changes.is_some()
            && let Some((added, removed)) = row.churn
        {
            let [plus, _, minus] = total_cells(added, removed);
            self.menu_pair(
                (&plus, self.theme.added),
                (&minus, self.theme.removed),
                y,
                plan.area.x + plan.columns.end,
            );
        }
    }

    /// The open commit's files past those drawn.
    fn history_more(&mut self, plan: &PositionsPlan, list: &Positions, nth: usize, y: u16) {
        let Some(counted) = list.places.counted_of(nth) else {
            return;
        };
        let (from, room) = Self::history_file_room(plan);
        let more = format!("+{} more", counted.more);
        self.put(from, y, &more, room, self.theme.chrome_dim);
    }

    /// A row's files count and changes, under their columns where drawn.
    fn history_facts(&mut self, columns: HistoryColumns, x: u16, y: u16, facts: positions::Facts) {
        if let Some(files) = columns.files {
            let count = facts.files.to_string();
            let end = x + files + u16::try_from(HISTORY_FILES).unwrap_or(0);
            let from = end.saturating_sub(u16::try_from(width_of(&count)).unwrap_or(0));
            self.put(from, y, &count, width_of(&count), self.theme.chrome_dim);
        }
        if columns.changes.is_some() {
            let [plus, _, minus] = total_cells(facts.added, facts.removed);
            self.menu_pair(
                (&plus, self.theme.added),
                (&minus, self.theme.removed),
                y,
                x + columns.end,
            );
        }
    }

    /// The `show` line: what Space shows for the caret's row, the chosen
    /// reading marked, and its totals where measured.
    fn history_show(&mut self, plan: &PositionsPlan, list: &Positions) {
        let area = plan.area;
        let y = plan.show_row();
        let dim = self.theme.chrome_dim;
        self.put(area.x + 2, y, HISTORY_SHOW, width_of(HISTORY_SHOW), dim);
        let words = show_words(list, plan.columns.tight);
        let chosen = usize::from(list.on_commit() && list.reading == Reading::Only);
        for (nth, (word, (from, to))) in words.iter().zip(&plan.words).enumerate() {
            let style = if nth == chosen {
                self.theme.path_current
            } else {
                dim
            };
            self.put(*from, y, word, usize::from(to - from), style);
        }
        if let Some(facts) = show_facts(list) {
            self.history_facts(plan.columns, area.x, y, facts);
        }
    }

    fn sheet(&mut self, plan: &SheetPlan) {
        let area = plan.area;
        let frame = self.theme.chrome_dim;
        let width = usize::from(area.width);
        let rounded = !matches!(self.glyphs, Glyphs::Block);

        let counter = plan.shape.shown().map(sheet_counter).unwrap_or_default();
        self.overlay_head(area, SHEET_TITLE, SHEET_SPLICE, &counter, plan.close);

        match plan.shape {
            Shape::Roomy { group } => self.sheet_roomy(plan, group),
            Shape::Column(page) => self.sheet_column(plan, page),
            Shape::Beside {
                keyboard,
                mouse,
                purpose,
            } => self.sheet_beside(plan, keyboard, mouse, purpose),
        }

        let mut bottom = String::with_capacity(width * 3);
        bottom.push(if rounded { '╰' } else { '└' });
        for _ in 0..width.saturating_sub(2) {
            bottom.push(RULE);
        }
        bottom.push(if rounded { '╯' } else { '┘' });
        self.put(area.x, area.y + area.height - 1, &bottom, width, frame);
    }

    /// One column: the keyboard rows a rung kept, then the mouse group under its
    /// own heading or gone.
    fn sheet_column(&mut self, plan: &SheetPlan, page: Column) {
        let area = plan.area;
        let width = usize::from(area.width);

        // The pipes first, over every interior row, which is the roomy rung's own shape
        // one rung over: the last page draws fewer lines than its box has rows, and a
        // frame open down its tail is not a box.
        self.sheet_pipes_over(area, area.y + 1);
        // The plan's slice, not one recomputed here. `skip` and `take` name
        // the page, so drawing anything else is drawing a different page from
        // the one that was asked for.
        let lines = column_lines(page.from, page.mouse, page.purpose)
            .skip(page.skip)
            .take(page.take);
        for (y, line) in (area.y + 1..).zip(lines) {
            match line {
                Line::Row(row) => self.sheet_row(y, row, plan.level, page.group, area.x),
                // The group's own rule, which is the same shape the title bar has
                // and for the same reason: a heading inside a table is furniture,
                // so it runs to the frame rather than standing back from it.
                Line::Heading(label) => self.sheet_heading(area.x, y, width, label),
                Line::Said => self.sheet_said(y, page.group, area),
                Line::Blank => {}
            }
        }
    }

    /// What the pane is, at the column this rung's keys cells start in. The
    /// spelling is picked off the room rather than the rung's own `level`, which
    /// disagree: the two-column rung takes the tight `level` at seventy-one
    /// columns and the one-column rung takes it at thirty-eight.
    fn sheet_said(&mut self, y: u16, group: Group, area: Rect) {
        let room = sheet_room(usize::from(area.width), group.at);
        self.put(
            group.keys_at(area.x),
            y,
            widest_fitting_or_last(&SHEET_PURPOSE, room),
            room,
            self.theme.chrome,
        );
    }

    /// Every section headed, with air around it, which is the rung a pane with
    /// room to spare buys.
    fn sheet_roomy(&mut self, plan: &SheetPlan, group: Group) {
        let area = plan.area;

        self.sheet_pipes_over(area, area.y + 1);
        self.sheet_said(area.y + 1, group, area);

        // The line under the title bar, then each section: its heading, its rows,
        // and the blank row that separates it from the next.
        let mut y = area.y + 2;
        for section in SECTIONS.iter() {
            // Capped against the frame rather than against the label's own width, which
            // is `sheet_heading`'s `width - 3` one heading over: a label written at its
            // own width has nothing to clip it, so a long one would run through the
            // right pipe instead of being cut.
            self.put(
                area.x + ROOMY_HEADING_INSET as u16 + 1,
                y,
                section.label,
                sheet_room(usize::from(area.width), ROOMY_HEADING_INSET),
                self.theme.chrome_dim,
            );
            y += 1;
            for row in section.rows.rows() {
                self.sheet_row(y, row, plan.level, group, area.x);
                y += 1;
            }
            y += 1;
        }
    }

    /// The two groups side by side, which is the rung a wide pane buys.
    fn sheet_beside(&mut self, plan: &SheetPlan, keyboard: Group, mouse: Group, purpose: bool) {
        let area = plan.area;
        let width = usize::from(area.width);

        // The pipes reach the line; the heading below draws its own as part of
        // the rule that carries the labels.
        let head = area.y + 1 + u16::from(purpose);
        if purpose {
            self.sheet_pipes(area, area.y + 1);
            self.sheet_said(area.y + 1, keyboard, area);
        }

        // One rule carrying two labels, not two headings butted together.
        self.sheet_heading(area.x, head, width, SHEET_KEYBOARD_LABEL);
        self.put(
            mouse.keys_at(area.x) - 1,
            head,
            SHEET_MOUSE_LABEL,
            width_of(SHEET_MOUSE_LABEL),
            self.theme.chrome_dim,
        );

        self.sheet_pipes_over(area, head + 1);
        for (group, rows) in [(keyboard, &KEYBOARD[..]), (mouse, &MOUSE[..])] {
            for (n, row) in rows.iter().enumerate() {
                self.sheet_row(head + 1 + n as u16, row, plan.level, group, area.x);
            }
        }
    }

    /// A group's heading: its name, then rule to the frame.
    fn sheet_heading(&mut self, x: u16, y: u16, width: usize, label: &str) {
        // Cell by cell through [`Painter::rule`] rather than a built string, which is
        // that method's own measurement reused: writing cells is six times cheaper than
        // either fix to the allocation a built rule costs.
        let style = self.theme.chrome_dim;
        self.put(x, y, "│", 1, style);
        let after = self.put(x + 1, y, label, sheet_room(width, 1), style);
        let right = x + width as u16 - 1;
        self.rule(Rect {
            x: after,
            y,
            width: right.saturating_sub(after).saturating_sub(1),
            height: 1,
        });
        // The space is written rather than left to the blank pass that ran before
        // this, so a heading is correct on its own terms: this is called from two
        // places and neither should have to know what painted the cells first.
        self.put(right - 1, y, " ", 1, style);
        self.put(right, y, "│", 1, style);
    }

    /// The worktree menu, dropped from the header's name.
    fn worktrees(&mut self, plan: &WorktreesPlan, menu: &WorktreeMenu) {
        let area = plan.area;
        let frame = self.theme.chrome_dim;
        let width = usize::from(area.width);
        let bottom = self.corners(false);
        self.blank(area, frame);
        let right = area.x + area.width - 1;
        self.drop_top(area, plan.notch, 1);
        self.sheet_pipes_over(area, area.y + 1);
        let x = area.x + WORKTREES_INSET;
        // The last column before the blank and the frame on the right.
        let end = right.saturating_sub(1);
        let columns = plan.columns;
        let at = |offset: usize| x.saturating_add(u16::try_from(offset).unwrap_or(u16::MAX));
        let room = |from: u16| usize::from(end.saturating_sub(from));
        let changes = columns
            .commits
            .map(|_| room(x).saturating_sub(width_of(WORKTREES_LABELS[4])));
        let labels = [
            (Some(0), WORKTREES_LABELS[0]),
            (columns.agent, WORKTREES_LABELS[1]),
            (Some(columns.activity), WORKTREES_LABELS[2]),
            (columns.commits, WORKTREES_LABELS[3]),
            (changes, WORKTREES_LABELS[4]),
        ];
        for (offset, label) in labels {
            if let Some(offset) = offset {
                self.put(at(offset), area.y + 1, label, room(at(offset)), frame);
            }
        }
        for (line, y) in plan.lines.iter().zip(area.y + 3..) {
            self.worktree_line(menu, *line, columns, (x, y, end));
        }
        let opens = match menu.rows.get(menu.caret.at) {
            Some(row) => row.opens(),
            None => menu.folded > 0,
        };
        let hint = widest_fitting_or_last(
            &WORKTREES_HINT_RUNGS[usize::from(opens)][usize::from(menu.previous.is_some())],
            width.saturating_sub(2 + MENU_EDGE_RULE),
        );
        self.box_edge(
            area.x,
            area.y + area.height - 1,
            width,
            bottom,
            (hint, ""),
            frame,
        );
    }

    /// One line of the worktree menu, from the name's column `x` on row `y` to
    /// the column before `end`.
    fn worktree_line(
        &mut self,
        menu: &WorktreeMenu,
        line: MenuLine,
        columns: MenuColumns,
        (x, y, end): (u16, u16, u16),
    ) {
        let dim = self.theme.chrome_dim;
        let hovered = self.hovered == Some(Hovered::WorktreeRow(y));
        let pointed = |style: Style| {
            if hovered {
                style.add_modifier(Modifier::UNDERLINED)
            } else {
                style
            }
        };
        let at = |offset: usize| x.saturating_add(u16::try_from(offset).unwrap_or(u16::MAX));
        let agent = |painter: &mut Self, label: &str| {
            if let Some(agent) = columns.agent.map(at) {
                let room = usize::from(end.saturating_sub(agent));
                painter.put_marked(agent, y, label, WORKTREES_AGENT.min(room), dim);
            }
        };
        let row = match line {
            MenuLine::Blank => return,
            MenuLine::Session(row, session) => {
                return agent(self, &menu.rows[row].sessions[session]);
            }
            MenuLine::More(_, more) => return agent(self, &format!("+{more} more")),
            MenuLine::File(row, file) => {
                // `●` marks a file being written, as on the pane's own rows.
                let written = menu.rows[row].live(menu.now);
                if let Some(listed) = menu.files.as_deref().and_then(|files| files.rows.get(file)) {
                    self.menu_file(listed, file == 0 && written, columns, (x, y, end));
                }
                return;
            }
            MenuLine::MoreFiles(_, more) => {
                let room = usize::from(end.saturating_sub(x + FILE_PATH));
                self.put(x + FILE_PATH, y, &format!("+{more} more"), room, dim);
                return;
            }
            MenuLine::Fold(at, folded) => {
                let on = menu.caret.at == at;
                let style = if on { self.theme.path_current } else { dim };
                let style = pointed(style);
                if on {
                    self.put(x.saturating_sub(2), y, CARET, 1, style);
                }
                let room = usize::from(end.saturating_sub(x));
                self.put(x, y, &format!("{folded} more with no changes"), room, style);
                return;
            }
            MenuLine::Row(row) => row,
        };
        let item = &menu.rows[row];
        let on = row == menu.caret.at;
        let since = item
            .activity
            .and_then(|activity| activity.last)
            .map(|last| menu.now.saturating_duration_since(last));
        let live = item.live(menu.now);
        let style = if on {
            self.theme.path_current
        } else if item.reason.is_some() || item.own {
            dim
        } else if live {
            self.theme.path_live
        } else {
            self.theme.path
        };
        if on {
            self.put(x.saturating_sub(2), y, CARET, 1, self.theme.path_current);
        }
        let room = usize::from(end.saturating_sub(x));
        let named = if item.opens() { pointed(style) } else { style };
        self.put_marked(x, y, &item.name, columns.name.min(room), named);
        if let Some(label) = item.sessions.first() {
            agent(self, label);
        }
        if let (Some(commits), Some(tally)) = (columns.commits, item.tally) {
            self.menu_counts(tally, (at(commits), y, end), style);
        }
        let x = at(columns.activity);
        let room = usize::from(end.saturating_sub(x));
        // A live sparkline says more than `previous`, so it wins.
        let word = if item.own {
            Some(worktrees::HERE[usize::from(columns.narrow)])
        } else {
            item.reason.or_else(|| {
                (!live && menu.previous.as_ref() == Some(&item.key)).then_some(worktrees::PREVIOUS)
            })
        };
        if let Some(word) = word {
            self.put(x, y, word, room, dim);
            return;
        }
        let (Some(since), Some(activity)) = (since, item.activity) else {
            return;
        };
        let age = age(since);
        if !live {
            self.put(x, y, &age, room, dim);
            return;
        }
        let cells: String = activity
            .cells
            .iter()
            .map(|&level| self.glyphs.pulse(level))
            .collect();
        let next = self.put(x, y, &cells, room, self.theme.spark_hot);
        if !columns.narrow {
            let room = usize::from(end.saturating_sub(next + 1));
            self.put(next + 1, y, &age, room, self.theme.path_live);
        }
    }

    /// One changed file under the cursor's worktree: `●` on the newest, its
    /// letter and path, and its counts while the changes column is drawn.
    fn menu_file(
        &mut self,
        file: &vigia_core::FileRow,
        newest: bool,
        columns: MenuColumns,
        (x, y, end): (u16, u16, u16),
    ) {
        if newest {
            self.put(x + 1, y, PULSE_RUNGS[0], 1, self.theme.pulse);
        }
        let letter = crate::view::letter(&file.kind).to_string();
        self.put(x + FILE_LETTER, y, &letter, 1, self.theme.kind);
        let path_at = x + FILE_PATH;
        let stop = columns.commits.map_or(end, |commits| {
            x.saturating_add(u16::try_from(commits).unwrap_or(u16::MAX))
        });
        let room = usize::from(stop.saturating_sub(path_at));
        self.put(
            path_at,
            y,
            &elide_head(&file.path, room),
            room,
            self.theme.path,
        );
        if columns.commits.is_none() {
            return;
        }
        if file.churn.is_some() {
            let (added, removed) = counts_of(file.churn, self.theme);
            self.menu_pair(
                (&added.text, added.ink),
                (&removed.text, removed.ink),
                y,
                end,
            );
        }
    }

    /// A worktree's commits from `x`, and its changes ending at `end`. Either is
    /// blank at none.
    fn menu_counts(&mut self, tally: vigia_core::Tally, (x, y, end): (u16, u16, u16), ink: Style) {
        let room = usize::from(end.saturating_sub(x));
        if tally.ahead > vigia_core::AHEAD_CAP {
            self.put(x, y, &format!("{}+", vigia_core::AHEAD_CAP), room, ink);
        } else if tally.ahead > 0 {
            self.put(x, y, &tally.ahead.to_string(), room, ink);
        }
        if tally.added == 0 && tally.removed == 0 {
            return;
        }
        let [plus, _, minus] = total_cells(tally.added, tally.removed);
        self.menu_pair(
            (&plus, self.theme.added),
            (&minus, self.theme.removed),
            y,
            end,
        );
    }

    /// `+N` and `-M` ending at `end`, `-M` on the anchor the header's total and
    /// the pane's counts cell give it; a wider `+N` grows left.
    fn menu_pair(&mut self, plus: (&str, Style), minus: (&str, Style), y: u16, end: u16) {
        let gap = COUNT_CELL.saturating_sub(width_of(minus.0)) + 1;
        let wide = u16::try_from(width_of(plus.0) + gap + width_of(minus.0)).unwrap_or(u16::MAX);
        let at = end.saturating_sub(wide);
        let after = self.put(at, y, plus.0, usize::from(end.saturating_sub(at)), plus.1);
        let at = after.saturating_add(u16::try_from(gap).unwrap_or(u16::MAX));
        self.put(at, y, minus.0, usize::from(end.saturating_sub(at)), minus.1);
    }

    /// The frame down both edges of every interior row from `first` down.
    fn sheet_pipes_over(&mut self, area: Rect, first: u16) {
        for y in first..area.y + area.height - 1 {
            self.sheet_pipes(area, y);
        }
    }

    /// The frame down both edges of one row.
    fn sheet_pipes(&mut self, area: Rect, y: u16) {
        self.put(area.x, y, "│", 1, self.theme.chrome_dim);
        self.put(area.x + area.width - 1, y, "│", 1, self.theme.chrome_dim);
    }

    /// An overlay's ground and its title bar: the cells blanked, the frame's top
    /// edge with the word spliced into it, and the close control. Shared, because
    /// the glyph rung decides the corners and the splice together (`SPEC.md` §11.2
    /// B18) and a second copy would be left behind by the next rung.
    fn overlay_head(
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

    /// One row of a group: the keys cell lit, the verb dim.
    fn sheet_row(&mut self, y: u16, row: &Gesture, level: usize, group: Group, left: u16) {
        self.put(
            group.keys_at(left),
            y,
            row.keys[level],
            group.keys,
            self.theme.chrome,
        );
        self.put(
            group.verb_at(left),
            y,
            row.verb[level],
            group.verb,
            self.theme.chrome_dim,
        );
    }

    /// A built picture's panels in `area`, `part` rows of them above its top, and
    /// the bar of an added or deleted image in its first column.
    fn picture(
        &mut self,
        area: Rect,
        key: &crate::pictures::Key,
        part: u16,
        built: &crate::pictures::Built,
    ) {
        for (slot, panel) in &built.panels {
            let x = area.x.saturating_add(slot.x);
            let width = slot.width.min(area.right().saturating_sub(x));
            if width == 0 {
                continue;
            }
            let room = Rect { x, width, ..area };
            // An image the terminal paints is not cells, so an overlay drawn over it
            // would not hide it.
            if panel.drawn_by_terminal() && self.covered.is_some_and(|over| over.intersects(room)) {
                continue;
            }
            panel.render(room, self.buf, part);
        }
        let bar = built.bar.or(key.shape.kind.bar()).map(|bar| match bar {
            crate::pictures::Bar::Added => self.theme.added_bar,
            crate::pictures::Bar::Removed => self.theme.removed_bar,
        });
        if let (Some(bar), Some(slot)) = (bar, built.panels.first().map(|(slot, _)| slot)) {
            let rows = slot.rows.saturating_sub(part).min(area.height);
            for y in area.y..area.y + rows {
                if let Some(cell) = self.buf.cell_mut((area.x, y)) {
                    cell.set_symbol(" ").set_style(bar);
                }
            }
        }
    }

    /// Draw the body: the pinned list, the rule and the diff.
    fn body(&mut self, area: Rect, view: &View, pane: Rect, empty: &str) {
        // `line_row` paints the left bar in `self.inset` and `content_span` insets
        // from the pane, so a painter built for another pane bars the wrong column.
        debug_assert_eq!(
            margins_of(pane.width),
            (self.inset, self.trailing),
            "a region is being drawn against a different pane than the painter was \
             built for, so its margin and the chrome's have come apart"
        );
        // The region draws both roles: the wash spans it whole, the bar's column
        // included, and the glyphs stop short of that column.
        let washed = area.width;
        let glyphs = content_span(area, pane);
        if view.files == 0 {
            self.put_marked(
                glyphs.x,
                glyphs.y,
                empty,
                usize::from(glyphs.width),
                self.theme.chrome_dim,
            );
            return;
        }

        // The stream's own width rather than the list's: `SPEC.md` §11.1 rules each
        // region plans its own slots and the two are entitled to differ.
        let shown = usize::from(area.height);
        let columns = Columns::plan(glyphs.width, self.glyphs);
        self.gutter = view
            .gutter
            .unwrap_or_else(|| gutter_width(&view.rows, usize::from(glyphs.width)));

        // The line row the pointer's gutter mark lands on: the row itself when it is
        // a line, the line a continuation belongs to, and nothing over a heading, a
        // hunk header or a note row, which are no target.
        let hovered = match self.hovered {
            Some(Hovered::Gutter(y)) if y >= area.y => {
                let offset = usize::from(y - area.y);
                view.rows.get(offset).and_then(|row| match row {
                    Row::Line { .. } => Some(offset),
                    Row::Wrap { .. } => Some(view.head_of(offset))
                        .filter(|head| matches!(view.rows[*head], Row::Line { .. })),
                    _ => None,
                })
            }
            _ => None,
        };
        // And the note row the pointer's left side is on: only a note spends that column.
        let edged = match self.hovered {
            Some(Hovered::NoteEdge(y)) if y >= area.y => {
                let offset = usize::from(y - area.y);
                view.note_at(offset).map(|_| offset)
            }
            _ => None,
        };
        // The rows carrying a note's mark, and whether the note is the anchor alone.
        // Built only for a screen that has one, so a pane with no notes allocates
        // nothing for them.
        let marks: Option<Vec<Option<bool>>> =
            (!view.notes.marked.is_empty() || view.notes.boxed.is_some()).then(|| {
                let mut marks = vec![None; shown];
                // A range's lines above the one it hangs under take the ink too.
                for &row in &view.notes.ranged {
                    if let Some(slot) = marks.get_mut(row) {
                        *slot = Some(false);
                    }
                }
                for mark in &view.notes.marked {
                    if let Some(slot) = marks.get_mut(mark.row) {
                        *slot = Some(slot.unwrap_or(true) && mark.bare);
                    }
                }
                // The line the box is open under keeps the note's ink, so the box
                // can be traced to its line from across the pane.
                if let Some(slot) = view.notes.boxed.and_then(|row| marks.get_mut(row)) {
                    *slot = Some(false);
                }
                marks
            });

        // And the two are allowed to differ, which is the ruling rather than a gap.
        for (offset, row) in view.rows.iter().take(shown).enumerate() {
            let y = area.y + offset as u16;
            let row_wash = Rect {
                y,
                height: 1,
                width: washed,
                ..area
            };
            let mark = if hovered == Some(offset) {
                Mark::Hover
            } else {
                match marks.as_ref().and_then(|marks| marks[offset]) {
                    Some(true) => Mark::Bare,
                    Some(false) => Mark::Noted,
                    None => Mark::None,
                }
            };
            match row {
                Row::File(entry) => self.file_row(
                    Rect {
                        y,
                        x: glyphs.x,
                        width: glyphs.width,
                        ..area
                    },
                    &Heading::of(entry, view.grouped),
                    view.scale,
                    &columns,
                    // A literal, which is the whole reason this is a parameter. No
                    // heading in the stream is *the* file the diff is inside; every one
                    // of them is a file the diff contains.
                    false,
                    // And the same literal for the hover mark, which is the
                    // sentence above coming true: beside a rail the two regions
                    // *do* share a `y`, and the mark that was confined by
                    // geometry reached this row.
                    false,
                ),
                Row::Hunk {
                    old_start,
                    old_lines,
                    new_start,
                    new_lines,
                } => {
                    // Named `header` rather than `text`, because the `Row::Line`
                    // arm below binds a `text` field of its own and two `text`
                    // bindings one arm apart, meaning different things, is how the
                    // wrong one gets read.
                    let header = format!(
                        "@@ -{} +{} @@",
                        span(*old_start, *old_lines),
                        span(*new_start, *new_lines)
                    );
                    // Marked rather than clipped, and this is the row where it
                    // matters most: `@@ -258,7 +25` is not a shortened header,
                    // it is a header naming a different line.
                    self.put_marked(
                        glyphs.x,
                        y,
                        &header,
                        usize::from(glyphs.width),
                        self.theme.hunk,
                    );
                }
                // Empty on purpose, and the arm exists to say so. A gap is the blank
                // that closes a file's block, and an unwritten row is already blank: it
                // is what every row below a short diff has always been.
                Row::Gap => {}
                Row::Reason(reason) => {
                    let drawn = format!("  {reason}");
                    self.put_marked(
                        glyphs.x,
                        y,
                        &drawn,
                        usize::from(glyphs.width),
                        self.theme.note,
                    );
                }
                Row::Sized { line, ready, .. } => {
                    let drawn = match ready.as_ref().and_then(|ready| ready.0.suffix()) {
                        Some(found) => format!("  {line} · {found}"),
                        None => format!("  {line}"),
                    };
                    self.put_marked(
                        glyphs.x,
                        y,
                        &drawn,
                        usize::from(glyphs.width),
                        self.theme.note,
                    );
                }
                // Drawn whole from the first of its rows on screen; the rest are
                // the cells that drawing covers.
                Row::Picture {
                    key, part, ready, ..
                } => {
                    let first = offset == 0 || !view.rows[offset - 1].pictures(key);
                    if first && let Some(ready) = ready {
                        let rows = view.rows[offset..shown.min(view.rows.len())]
                            .iter()
                            .take_while(|row| row.pictures(key))
                            .count();
                        self.picture(
                            Rect {
                                x: glyphs.x + 2,
                                y,
                                width: glyphs.width.saturating_sub(2),
                                height: u16::try_from(rows).unwrap_or(u16::MAX),
                            },
                            key,
                            *part,
                            &ready.0,
                        );
                    }
                }
                Row::Note {
                    lead,
                    text,
                    runs,
                    indent,
                    state,
                    last,
                    faded,
                    ..
                } => {
                    self.note_row(
                        Rect {
                            y,
                            height: 1,
                            x: glyphs.x,
                            width: glyphs.width,
                        },
                        *lead,
                        text,
                        runs,
                        *indent,
                        state,
                        *last,
                        *faded,
                        edged == Some(offset),
                    );
                }
                Row::Box { part } => {
                    self.box_row(
                        Rect {
                            y,
                            height: 1,
                            x: glyphs.x,
                            width: glyphs.width,
                        },
                        part,
                    );
                }
                Row::Line {
                    kind,
                    number,
                    text,
                    spans,
                    emph,
                } => {
                    // One row tall, explicitly.
                    self.line_row(
                        row_wash,
                        Rect {
                            y,
                            height: 1,
                            x: glyphs.x,
                            width: glyphs.width,
                        },
                        *kind,
                        Some(*number),
                        text,
                        spans,
                        emph,
                        0,
                        mark,
                    );
                }
                // The same drawer, told it has no number, which is what keeps the wash,
                // the left bar, the two-tone gutter, the word patch and the degradation
                // ladder one rule rather than two.
                Row::Wrap {
                    kind,
                    text,
                    spans,
                    emph,
                    indent,
                } => {
                    self.line_row(
                        row_wash,
                        Rect {
                            y,
                            height: 1,
                            x: glyphs.x,
                            width: glyphs.width,
                        },
                        *kind,
                        None,
                        text,
                        spans,
                        emph,
                        *indent,
                        Mark::None,
                    );
                }
            }
            // After the row and at its own wash's width: `set_style` patches.
            if self
                .selected
                .is_some_and(|(top, bottom)| y >= top && y <= bottom)
            {
                self.buf.set_style(row_wash, self.theme.selection);
            }
            if self
                .noting
                .is_some_and(|(top, bottom)| (top..=bottom).contains(&y))
            {
                self.buf
                    .set_style(row_wash, self.theme.selection.patch(self.theme.note_line));
            }
        }
    }

    /// `M src/engine/watch.rs                ● ████████████ ▁▁▂▃▆▄▆█   +42    -7`
    fn file_row(
        &mut self,
        area: Rect,
        heading: &Heading<'_>,
        scale: Scale,
        columns: &Columns,
        current: bool,
        hoverable: bool,
    ) {
        let mut right = area;

        // Every slot is subtracted whether or not this row fills it, which is the whole
        // of the fixed-slot ruling: otherwise a row without a sparkline lets its
        // neighbours' elements slide right into the space, and a row with a
        // two-column-narrower counts cell moves everything outside it.
        if columns.cell > 0 {
            // Each half right-anchored in its own sub-column, so the digits change
            // under a reader without moving anything beside them, and an eye running
            // down the additions of three files compares them.
            let (added, removed) = counts_of(heading.churn, self.theme);
            let end = right.x + right.width;
            let field = |width: usize, from_right: usize| Rect {
                x: end.saturating_sub(from_right as u16),
                width: width as u16,
                ..right
            };
            self.put_right(
                field(columns.cell, counts_width(columns.cell)),
                &added.text,
                added.ink,
            );
            self.put_right(
                field(columns.cell, columns.cell),
                &removed.text,
                removed.ink,
            );
        }
        past(&mut right, counts_width(columns.cell));

        // Drawn right to left, so each block knows where the one outside it
        // ended. The strip drawn is the whole window at every rung, rather
        // than the tail of one with the oldest on the left.
        let slot = spark_cells(columns.spark, self.glyphs);
        if columns.spark > 0 {
            // Cell by cell rather than as one string, for the reason the heat strip
            // below gives and one more that the strip does not have: the style differs
            // *per cell* now, so a single styled write could not draw this row anyway.
            debug_assert!(
                SPARK_RUNGS.contains(&columns.spark),
                "a layout asked for {} sparkline buckets, which is not a rung of \
                 {SPARK_RUNGS:?}, so its yardstick would be one set for another \
                 width",
                columns.spark
            );
            // Counted in cells rather than buckets, which is the one thing the glyph
            // rung changes here.
            let strip = spark_of(heading.spark, columns.spark, scale, self.glyphs);
            // The cells `spark_of` actually filled.
            let filled = slot.min(spark_cells(HISTORY_BUCKETS, self.glyphs));
            let take = filled.min(right.width as usize);
            let x = right.x + right.width.saturating_sub(take as u16);
            for (offset, bucket) in strip[filled - take..filled].iter().enumerate() {
                // Both out of the one value, which is [`Bucket`]'s whole reason.
                let (glyph, style) =
                    bucket.drawn(self.theme, self.glyphs, self.spark_ramp.as_ref());
                // `set_char` rather than an `encode_utf8` into a local buffer,
                // which is what `Cell::set_char` does internally: the heat strip
                // below can hoist its encode out of the loop because every slice
                // is the same glyph, and this cannot, so the hand-rolled form
                // here would be the library's own three lines written again.
                if let Some(cell) = self.buf.cell_mut((x + offset as u16, right.y)) {
                    cell.set_char(glyph).set_style(style);
                }
            }
        }
        // `slot` here and `take` above, deliberately.
        past(&mut right, slot);

        // Unguarded, because `heat_at` opens by returning nothing for a zero
        // width, so an outer `if` would be the same precondition twice.
        let heat = heat_at(heading.heat, &heading.notes.at, columns.heat);
        if !heat.is_empty() {
            // Cell by cell rather than as one string: every slice is the same
            // glyph and only the style differs, which is the whole design.
            let mut glyph = [0u8; 4];
            let glyph = HEAT_SLICE.encode_utf8(&mut glyph);
            let x = right.x + right.width - heat.len() as u16;
            for (offset, slice) in heat.iter().enumerate() {
                let ink = if slice.noted {
                    self.theme.heat_note
                } else {
                    self.theme.heat(slice.heat)
                };
                // `cell_mut` rather than `Index`.
                if let Some(cell) = self.buf.cell_mut((x + offset as u16, right.y)) {
                    cell.set_symbol(glyph).set_style(ink);
                }
            }
        }
        past(&mut right, columns.heat);
        // Into its reserved slot like everything else, so a file starting or
        // stopping to pulse moves nothing.
        if heading.newest && !columns.pulse.is_empty() {
            let width = width_of(columns.pulse) as u16;
            self.put_right(
                Rect {
                    x: right.x + right.width - width,
                    width,
                    ..right
                },
                columns.pulse,
                self.theme.pulse,
            );
        }
        past(&mut right, width_of(columns.pulse));
        // Leftmost of the cluster, which is why its arrival moved nothing already
        // on the row, and reserved whether or not this file has a note for it.
        if let Some(mark) = heading.notes.mark.filter(|_| columns.mark > 0)
            && let Some(x) = right.width.checked_sub(columns.mark as u16)
            && let Some(cell) = self.buf.cell_mut((right.x + x, right.y))
        {
            cell.set_char(mark_glyph(mark))
                .set_style(self.theme.note_mark(mark));
        }
        past(&mut right, columns.mark);

        let mut room = usize::from(right.width);
        let at = area.x;

        // The kind letter carries the staged mark rather than a column beside it
        // carrying one.
        let ink = match heading.origin {
            Some(Origin::Staged) => self.theme.staged,
            _ => self.theme.kind,
        };
        let letter = format!("{} ", heading.kind);
        let x = self.put(at, area.y, &letter, room, ink);
        room = room.saturating_sub(usize::from(x - at));

        // Which file it *was* is the whole content of a rename, so it is part of
        // the label rather than something to reveal on a keypress.
        let full = heading
            .from
            .map(|from| format!("{} ← {from}", heading.path));
        let label = match &full {
            Some(pair) if width_of(pair) <= room => pair.as_str(),
            _ => heading.path,
        };
        // Two marks on one path, and they are resolved on two channels rather than as a
        // priority order. The pointer chooses the colour and the underline; the caret
        // adds the weight.
        let ink = if hoverable && self.hovered == Some(Hovered::Row(area.y)) {
            self.theme.path_hover
        } else {
            self.theme.recency(heading.recency)
        };
        let ink = if current {
            ink.patch(self.theme.path_current)
        } else {
            ink
        };
        // The type's glyph, in the row's own ink so it dims with its file, and only
        // where the reader turned it on: off is byte-identical output, which the gate
        // holds as a buffer comparison.
        let x = if self.icons {
            let mark = format!("{} ", crate::icons::icon_of(heading.path));
            let next = self.put(x, area.y, &mark, room, ink);
            room = room.saturating_sub(usize::from(next - x));
            next
        } else {
            x
        };
        let drawn = elide_head(label, room);
        match self.link_root.clone() {
            Some(root) => self.put_linked(x, area.y, &drawn, &root, heading.path, ink),
            None => {
                self.put(x, area.y, &drawn, room, ink);
            }
        }
    }

    /// Walk a line into styled runs, stopping at the pane's edge, and say
    /// whether anything was left over.
    fn content_runs(
        &mut self,
        runs: &mut Vec<(Cow<'static, str>, Style)>,
        text: &str,
        spans: &[Span],
        content: usize,
        emphasis: Option<(Color, &[std::ops::Range<u32>])>,
    ) -> bool {
        let mut column = 0usize;
        // One walk for the whole row, however many runs it is cut into.
        let mut walked = 0u64;
        let mut at = 0usize;
        for span in spans {
            let end = (at + span.len).min(text.len());
            let Some(piece) = text.get(at..end) else {
                // A span boundary that is not a character boundary. It should not
                // happen and it must not panic, because the alternative to one
                // uncoloured line is a monitor that dies on a file.
                break;
            };
            let start = at;
            at = end;
            if piece.is_empty() {
                continue;
            }
            if self.push_split(
                runs,
                text,
                start..end,
                span.class,
                (&mut column, &mut walked),
                content,
                emphasis,
            ) {
                return true;
            }
        }
        if at < text.len() {
            // Whatever the spans did not reach, which is the whole line when
            // there are none: an unrecognised file type, or a row a test built
            // by hand.
            return self.push_split(
                runs,
                text,
                at..text.len(),
                Class::Plain,
                (&mut column, &mut walked),
                content,
                emphasis,
            );
        }
        false
    }

    /// Push one classified range, cut wherever a word-emphasis range crosses
    /// it, so the hotter background lands on exactly the bytes the pair diff
    /// marked and nothing downstream ever learns emphasis exists.
    #[allow(clippy::too_many_arguments)]
    fn push_split(
        &mut self,
        runs: &mut Vec<(Cow<'static, str>, Style)>,
        text: &str,
        range: std::ops::Range<usize>,
        class: Class,
        (column, walked): (&mut usize, &mut u64),
        content: usize,
        emphasis: Option<(Color, &[std::ops::Range<u32>])>,
    ) -> bool {
        let plain = |painter: &mut Self,
                     runs: &mut Vec<(Cow<'static, str>, Style)>,
                     column: &mut usize,
                     walked: &mut u64| {
            let piece = text.get(range.start..range.end).unwrap_or_default();
            painter.push_run(runs, piece, class, (column, walked), content, None)
        };
        // The colour and the ranges are one value: a patch with no ranges is
        // not a patch, so the pairing is in the type rather than in a filter
        // every caller has to remember.
        let Some((word, emph)) = emphasis.filter(|(_, emph)| !emph.is_empty()) else {
            return plain(self, runs, column, walked);
        };
        let mut at = range.start;
        for span in emph {
            let (from, to) = (span.start as usize, span.end as usize);
            if to <= at {
                continue;
            }
            if from >= range.end {
                break;
            }
            let from = from.max(at);
            let to = to.min(range.end);
            let (Some(before), Some(inside)) = (text.get(at..from), text.get(from..to)) else {
                return plain(self, runs, column, walked);
            };
            if !before.is_empty()
                && self.push_run(runs, before, class, (column, walked), content, None)
            {
                return true;
            }
            if self.push_run(runs, inside, class, (column, walked), content, Some(word)) {
                return true;
            }
            at = to;
        }
        if at < range.end {
            let piece = text.get(at..range.end).unwrap_or_default();
            return self.push_run(runs, piece, class, (column, walked), content, None);
        }
        false
    }

    /// Add one run to a row, and say whether the pane cut it short.
    fn push_run(
        &mut self,
        runs: &mut Vec<(Cow<'static, str>, Style)>,
        piece: &str,
        class: Class,
        (column, walked): (&mut usize, &mut u64),
        content: usize,
        word: Option<Color>,
    ) -> bool {
        if *column >= content || *walked >= walk_of(content) {
            // Room or the row's walk is spent and this run has something to say,
            // so the row continues.
            return true;
        }
        let printed = printable(piece, column, content, *walked);
        *walked += printed.examined;
        self.paint.examined += printed.examined;
        let mut style = self.theme.class(class);
        if let Some(bg) = word {
            // The word patch: a background over the run, syntax foreground
            // untouched, so it composes with the row wash exactly as the wash
            // composes with the pane.
            style = style.bg(bg);
        }
        runs.push((printed.text.into(), style));
        printed.clipped
    }

    /// `  128 +    let value = 1;`
    #[allow(clippy::too_many_arguments)]
    fn line_row(
        &mut self,
        area: Rect,
        glyphs: Rect,
        kind: LineKind,
        number: Option<u32>,
        text: &str,
        spans: &[Span],
        emph: &[std::ops::Range<u32>],
        indent: usize,
        mark: Mark,
    ) {
        let (diff, sigil) = match kind {
            LineKind::Added => (self.theme.added, '+'),
            LineKind::Removed => (self.theme.removed, '-'),
            LineKind::Context => (self.theme.context, ' '),
        };
        // `None` is a continuation, and it changes exactly two cells: the sigil becomes
        // [`WRAPPED`] and the gutter goes blank.
        let sigil = if number.is_some() { sigil } else { WRAPPED };
        // The mark takes the number cell where there is a gutter, and the sigil's
        // cell where there is none: the sigil and its gap are then the whole
        // target, and the sigil is the cell of the two that draws something.
        let marked = mark.ink(self.theme);
        let (sigil, sigil_style) = match marked {
            Some(ink) if self.gutter == 0 => (if mark.is_icon() { NOTE_ICON } else { sigil }, ink),
            _ => (sigil, diff),
        };

        let (wash, bar) = match kind {
            LineKind::Added => self.theme.row(true),
            LineKind::Removed => self.theme.row(false),
            LineKind::Context => (Style::new(), Style::new()),
        };
        if wash.bg.is_some() {
            self.buf.set_style(area, wash);
        }

        // §5.1's left bar, and it costs no column. The pane's leading cell is blank
        // margin that the wash above has already bled under, so setting its background
        // spends nothing that was carrying content.
        if bar.bg.is_some()
            && self.inset > 0
            && let Some(cell) = self.buf.cell_mut((area.x, area.y))
        {
            cell.set_style(bar);
        }

        // The wash above took the whole row and the glyphs take the inset one, which is
        // the half of `SPEC.md` §5.3 that makes the inset design rather than padding: a
        // band the content sits *on* reads as a band, and a band that stopped where the
        // text stopped would read as a highlight someone misaligned.
        let mut x = glyphs.x;
        let mut room = usize::from(glyphs.width);
        if self.gutter > 0 {
            let gutter = self.gutter;
            // A continuation has no number, and the blank where one would be is `bat
            // --style=numbers`' own signal that this row is not a new line. Under
            // the pointer, and on a line whose note is the anchor alone, the number
            // becomes the icon; on a line with a note under it the number keeps the
            // icon's ink, so the anchored line can be found from across the pane.
            let numbered = match number {
                Some(_) if mark.is_icon() => format!("{NOTE_ICON:>gutter$} "),
                Some(number) => format!("{number:>gutter$} "),
                None => " ".repeat(gutter + 1),
            };
            // crush's two-tone gutter (`SPEC.md` §11.2 B18): on a changed row the
            // number cells take a tone one step off the wash, so the gutter reads as a
            // column with no border spent.
            let tone = match kind {
                LineKind::Added => self.theme.added_gutter,
                LineKind::Removed => self.theme.removed_gutter,
                LineKind::Context => Style::new(),
            };
            // `patch` on an unset style is the identity, so the context row
            // and the palettes that draw no tone need no arm of their own.
            let ink = marked
                .into_iter()
                .fold(self.theme.gutter.patch(tone), Style::patch);
            x = self.put(x, area.y, &numbered, room, ink);
            room = room.saturating_sub(gutter + 1);
        }

        // Capped by the pane as well as by the span count, because the walk now stops
        // at the edge: a minified line of three hundred spans in an eighty-column pane
        // pushes a handful of runs, and reserving for all three hundred is fourteen
        // kilobytes a row of churn.
        let mut runs = Vec::with_capacity((spans.len() + 3).min(room + 2));
        // The three common sigils borrow rather than allocate, on every row.
        let sigil: Cow<'static, str> = match sigil {
            '+' => "+".into(),
            '-' => "-".into(),
            ' ' => " ".into(),
            other => other.to_string().into(),
        };
        runs.push((sigil, sigil_style));

        // The gap `assets/preview.svg` has drawn since before any of this existed.
        runs.push((SIGIL_GAP.into(), diff));

        // Tab stops are counted from the start of the line's own content, not from the
        // left edge of the screen.
        let content = room.saturating_sub(SIGIL_WIDTH);
        // The agreement with [`gutter_width`], asserted rather than left to be read.
        debug_assert_eq!(
            content,
            usize::from(glyphs.width).saturating_sub(line_origin(self.gutter)),
            "the content bound and the gutter's affordability rule disagree \
             about what a row spends before its first character"
        );
        // The word patch's colour, when this row is a paired side.
        let emphasis = match kind {
            LineKind::Added => self.theme.added_word.bg,
            LineKind::Removed => self.theme.removed_word.bg,
            LineKind::Context => None,
        }
        .map(|word| (word, emph));
        // Neovim's `'breakindent'`, paid out of the tail's own budget.
        let indent = indent.min(content);
        if indent > 0 {
            runs.push((" ".repeat(indent).into(), Style::new()));
        }
        let clipped = self.content_runs(&mut runs, text, spans, content - indent, emphasis);
        self.paint.rows += 1;

        // Content is the one thing that can neither break nor elide: wrapping it would
        // move every line below it, and no part of a line is its identifying part the
        // way a path's tail is. So it says it continues and nothing more.
        self.put_runs_marked(x, area.y, &runs, clipped, room);
    }

    /// `      ▎ use saturating_mul and drop the unwrap_or.               open`
    ///
    /// At the content origin, so the gutter runs on unbroken above and below it,
    /// in the chrome's dim weight so it never reads as a line of the diff.
    #[allow(clippy::too_many_arguments)]
    fn note_row(
        &mut self,
        glyphs: Rect,
        lead: NoteLead,
        text: &str,
        runs: &[Run],
        indent: usize,
        state: &str,
        last: bool,
        faded: bool,
        edged: bool,
    ) {
        let origin = line_origin(self.gutter);
        let room = usize::from(glyphs.width).saturating_sub(origin);
        if room == 0 {
            return;
        }
        let x = glyphs.x.saturating_add(origin as u16);
        let dim = if faded {
            Modifier::DIM
        } else {
            Modifier::empty()
        };
        let word = last.then_some(state);
        let state = self.theme.note_ink(state);
        // A row with no room for the frame draws none of it, the way the box
        // being typed in does. The walk hands the bar rung down here instead, so
        // this is a floor under a caller rather than a rung a reader meets.
        if matches!(lead, NoteLead::Top | NoteLead::Body | NoteLead::Bottom) && room <= BOX_FRAME {
            return;
        }
        match lead {
            NoteLead::Top => {
                let corners = self.corners(true);
                self.box_edge(
                    x,
                    glyphs.y,
                    room,
                    corners,
                    ("", ""),
                    state.add_modifier(dim),
                );
            }
            NoteLead::Body => {
                // Saturating, and the sides drawn last: a row narrower than the
                // frame it is asked for is a caller's mistake, and this pane
                // aborts on a panic, so it is drawn cramped rather than fatally.
                let inner = room.saturating_sub(BOX_FRAME);
                let frame = state.add_modifier(dim);
                self.put(x, glyphs.y, "│ ", 2, frame);
                self.put(
                    x + 2,
                    glyphs.y,
                    text,
                    inner,
                    self.theme.chrome.add_modifier(dim),
                );
                let right = x.saturating_add(room.saturating_sub(2) as u16);
                self.put(right, glyphs.y, " │", 2, frame);
            }
            NoteLead::Bottom => {
                let corners = self.corners(false);
                // The word rides the far end of the edge, set in from the corner
                // so it reads as a label on the frame rather than as the frame
                // running out.
                self.box_edge(
                    x,
                    glyphs.y,
                    room,
                    corners,
                    ("", &word_tail(text)),
                    state.add_modifier(dim),
                );
            }
            NoteLead::Bar | NoteLead::Reply | NoteLead::Blank => {
                let reply = self.theme.note_reply.add_modifier(dim);
                let (glyph, glyph_ink) = match lead {
                    NoteLead::Reply => (WRAPPED, reply),
                    NoteLead::Blank => (' ', reply),
                    _ => (NOTE_BAR, state.add_modifier(dim)),
                };
                // The word first, so the lead and the text are bounded by what it leaves.
                let taken = match word {
                    Some(word) => self.put_right(
                        Rect {
                            x,
                            width: room as u16,
                            ..glyphs
                        },
                        word,
                        state.add_modifier(dim),
                    ),
                    None => 0,
                };
                let left = room.saturating_sub(taken);
                let next = self.put(x, glyphs.y, &format!("{glyph} "), left, glyph_ink);
                let spent = usize::from(next - x);
                let body = match lead {
                    NoteLead::Reply | NoteLead::Blank => reply,
                    _ => self.theme.chrome_dim.add_modifier(dim),
                };
                let limit = left.saturating_sub(spent);
                if runs.is_empty() && indent == 0 {
                    self.put_marked(next, glyphs.y, text, limit, body);
                } else {
                    // Neovim's `'breakindent'`, paid out of the tail's own budget,
                    // which is `line_row`'s rule over a wrapped diff line.
                    let indent = indent.min(limit);
                    let mut painted = Vec::with_capacity(runs.len() + 2);
                    if indent > 0 {
                        painted.push((" ".repeat(indent), Style::new()));
                    }
                    painted.extend(self.note_runs(text, runs, body, dim));
                    let room = limit - indent;
                    self.put_runs_marked(next, glyphs.y, &painted, width_of(text) > room, limit);
                }
            }
        }
        // Over whatever the lead drew there, since the mark is what the pointer
        // is promising and the frame beneath it is not on offer.
        if edged {
            self.put(
                x,
                glyphs.y,
                DISMISS,
                1,
                self.theme.bar_hover.add_modifier(dim),
            );
        }
    }

    /// A note row's text as styled runs: the voice's own ink where the agent
    /// wrote words, and the diff's own syntax inks where it quoted code.
    ///
    /// A run that does not land on a character boundary ends the walk and the
    /// rest of the row takes the voice, because this draws under a panic hook
    /// that takes the pane down with it and a miscounted run is not worth that.
    fn note_runs(
        &self,
        text: &str,
        runs: &[Run],
        voice: Style,
        dim: Modifier,
    ) -> Vec<(String, Style)> {
        let mut out = Vec::with_capacity(runs.len() + 1);
        let mut at = 0usize;
        for run in runs {
            let end = (at + run.len).min(text.len());
            let Some(piece) = text.get(at..end) else {
                break;
            };
            if !piece.is_empty() {
                out.push((
                    piece.to_owned(),
                    match run.class {
                        Some(class) => self.theme.class(class).add_modifier(dim),
                        None => voice,
                    },
                ));
            }
            at = end;
        }
        if let Some(rest) = text.get(at..)
            && !rest.is_empty()
        {
            out.push((rest.to_owned(), voice));
        }
        out
    }

    /// ```text
    ///       ┌ note · src/watch.rs:5 ─────────────────────────────────┐
    ///       │ checked_mul on a Duration cannot overflow here; use    │
    ///       │ saturating_mul and drop the unwrap_or.▏                │
    ///       └ Enter sends · Esc cancels ─────────────────────────────┘
    /// ```
    ///
    /// At the content origin like a note's rows, across the content width, the
    /// frame and its labels in the note's own ink and the reader's text in the
    /// chrome's, so nothing in it reads as a line of the diff. The
    /// corners follow the glyph rung the sheet's do.
    fn box_row(&mut self, glyphs: Rect, part: &BoxPart) {
        let origin = line_origin(self.gutter);
        let room = usize::from(glyphs.width).saturating_sub(origin);
        if room <= BOX_FRAME {
            return;
        }
        let x = glyphs.x.saturating_add(origin as u16);
        let frame = self.theme.note_frame;
        match part {
            BoxPart::Top { label, to } => {
                let corners = self.corners(true);
                // The label between the corners, with a rule after it: the whole
                // anchor, then the anchor alone, then the anchor's tail marked
                // the way a heading's path is, down to the mark by itself. Who
                // the note goes to rides after the anchor, its end cut first.
                let inner = room - 2;
                let named = format!(" note · {label} ");
                let bare = format!(" {label} ");
                let aimed = to.as_deref().and_then(|name| {
                    [named.trim_end(), bare.trim_end()]
                        .into_iter()
                        .find_map(|lead| {
                            let room = inner.checked_sub(width_of(lead) + BOX_TO.len() + 1)?;
                            (room >= BOX_NAME_ROOM.min(width_of(name)))
                                .then(|| format!("{lead}{BOX_TO}{} ", elide_middle(name, room)))
                        })
                });
                let title = if let Some(aimed) = aimed {
                    aimed
                } else if width_of(&named) <= inner {
                    named
                } else if width_of(&bare) <= inner {
                    bare
                } else {
                    format!(" {} ", elide_head(label, inner - 2))
                };
                self.box_edge(x, glyphs.y, room, corners, (&title, ""), frame);
            }
            BoxPart::Body { text, caret } => {
                let inner = room - BOX_FRAME;
                self.put(x, glyphs.y, "│ ", 2, frame);
                self.put(x + 2, glyphs.y, text, inner, self.theme.chrome);
                self.put(x + (room - 2) as u16, glyphs.y, " │", 2, frame);
                // The editor's own caret: the cell it stands in, reversed, which
                // survives every rung a palette has.
                if let Some(column) = caret.filter(|column| *column < inner) {
                    let at = x + 2 + column as u16;
                    if let Some(cell) = self.buf.cell_mut((at, glyphs.y)) {
                        // A caret past the text stands on a blank in the text's ink,
                        // so it reads as the text's block wherever it is.
                        cell.set_style(cell.style().patch(self.theme.chrome));
                        cell.modifier.insert(Modifier::REVERSED);
                    }
                }
            }
            BoxPart::Bottom { aimed } => {
                let corners = self.corners(false);
                let inner = room - 2;
                let rungs = if *aimed {
                    &BOX_AIM_RUNGS
                } else {
                    &BOX_HINT_RUNGS
                };
                let hint = widest_fitting_or_last(rungs, inner);
                self.box_edge(x, glyphs.y, room, corners, (hint, ""), frame);
            }
        }
    }

    /// The corners a framed surface draws, rounded where the font carries them.
    fn corners(&self, top: bool) -> (char, char) {
        match (matches!(self.glyphs, Glyphs::Block), top) {
            (true, true) => ('┌', '┐'),
            (true, false) => ('└', '┘'),
            (false, true) => ('╭', '╮'),
            (false, false) => ('╰', '╯'),
        }
    }

    /// One edge of a box: a corner, a label, the rule, and a second label
    /// against the far corner, which is where a committed note's word rides.
    fn box_edge(
        &mut self,
        x: u16,
        y: u16,
        room: usize,
        corners: (char, char),
        labels: (&str, &str),
        frame: Style,
    ) {
        let (label, tail) = labels;
        let mut edge = String::with_capacity(room * 3);
        edge.push(corners.0);
        edge.push_str(label);
        let spent = width_of(label) + width_of(tail);
        for _ in 0..room.saturating_sub(2).saturating_sub(spent) {
            edge.push(RULE);
        }
        edge.push_str(tail);
        edge.push(corners.1);
        self.put(x, y, &edge, room, frame);
    }
}

/// What the box's bottom edge spells, widest rung first.
const BOX_HINT_RUNGS: [&str; 3] = [" Enter sends · Esc cancels ", " Enter · Esc ", ""];

/// The same, when Tab chooses who the note goes to.
const BOX_AIM_RUNGS: [&str; 3] = [
    " Enter sends · Tab changes who · Esc cancels ",
    " Enter · Tab who · Esc ",
    "",
];

/// Between the anchor and who the note goes to.
const BOX_TO: &str = " · to ";

/// The fewest columns of a name the top edge cuts it to.
const BOX_NAME_ROOM: usize = 6;

/// `text` within `room` columns, its middle given up for a mark.
fn elide_middle(text: &str, room: usize) -> String {
    if width_of(text) <= room {
        return text.to_owned();
    }
    let Some(budget) = room.checked_sub(1) else {
        return String::new();
    };
    let (mut head, mut used) = (0, 0);
    for (i, c) in text.char_indices() {
        let next = used + width_of(&text[i..i + c.len_utf8()]);
        if next > budget.div_ceil(2) {
            break;
        }
        used = next;
        head = i + c.len_utf8();
    }
    format!(
        "{}{}",
        &text[..head],
        elide_head(&text[head..], room - used)
    )
}

/// What a content row's gutter draws instead of, or over, its number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    /// The number as it always was.
    None,
    /// The icon in the pointer's ink: the pointer rests here.
    Hover,
    /// The icon in the note's ink: the note under this line is the anchor alone,
    /// so nothing else on screen would say the line is marked.
    Bare,
    /// The number in the note's ink: a note with a body sits under this line.
    Noted,
}

impl Mark {
    /// Whether the icon stands where the number would.
    fn is_icon(self) -> bool {
        matches!(self, Self::Hover | Self::Bare)
    }

    /// The ink over the gutter's own, or none. A note's ink is its own, made bold: bold is what survives a palette with no colour, and it
    /// is what keeps the persisted mark brighter than the pointer resting on it.
    fn ink(self, theme: &Theme) -> Option<Style> {
        match self {
            Self::None => None,
            Self::Hover => Some(theme.bar_hover),
            Self::Bare | Self::Noted => Some(theme.note_line.add_modifier(Modifier::BOLD)),
        }
    }
}

/// How many notes the reader has and how many of them are adrift, which the
/// footer counts beside the position.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NoteCount {
    /// Every note the pane draws, the ones leaving with it: the rows, not the store.
    pub total: usize,
    /// Those whose file is not in the diff, drawn nowhere.
    pub adrift: usize,
}

/// The footer's count of the notes: nothing without any, then `1 note`,
/// `2 notes`, and `2 notes · 1 adrift` once a file has left the diff.
#[must_use]
pub fn count_cell(notes: usize, adrift: usize) -> String {
    let counted = match notes {
        0 => return String::new(),
        1 => "1 note".to_owned(),
        n => format!("{n} notes"),
    };
    if adrift == 0 {
        counted
    } else {
        format!("{counted}{FACT_SEPARATOR}{adrift} adrift")
    }
}

pub(crate) fn width_of(text: &str) -> usize {
    TextSpan::raw(text).width()
}

/// `text` with each tab expanded to the stop it advances to, the column
/// restarting at every newline. Borrowed unchanged where there is no tab,
/// which is every note body but a pasted one, since this runs per drawn note
/// row per frame.
///
/// A note's prose is measured two ways that agree only once the tabs are gone:
/// [`width_of`] gives a tab the nothing the buffer draws it as, a grapheme
/// holding a control character never reaching a cell, while [`split_at`] walks
/// it out to its stop the way a diff line is drawn. Left in, the body breaks
/// against columns its rows never spend. Expanding keeps pasted indentation
/// visible instead of silently gone.
pub(crate) fn detabbed(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains('\t') {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + TAB_STOP);
    let mut column = 0usize;
    for c in text.chars() {
        match c {
            '\t' => {
                let stop = TAB_STOP - (column % TAB_STOP);
                out.extend(std::iter::repeat_n(' ', stop));
                column += stop;
            }
            '\n' => {
                out.push(c);
                column = 0;
            }
            c => {
                out.push(c);
                column += width_of(c.encode_utf8(&mut [0u8; 4]));
            }
        }
    }
    std::borrow::Cow::Owned(out)
}

/// One side of a hunk header, in git's own shorthand.
pub(crate) fn span(start: u32, lines: u32) -> String {
    if lines == 1 {
        format!("{start}")
    } else {
        format!("{start},{lines}")
    }
}

/// Digits to reserve for line numbers, or zero to draw none.
pub(crate) fn gutter_width(rows: &[Row], width: usize) -> usize {
    let largest = rows
        .iter()
        .filter_map(|row| match row {
            Row::Line { number, .. } => Some(*number),
            // A continuation carries no number, named rather than swept up by the arm
            // below. It adds no protection today and is not pretending to: both arms
            // answer `None` and deleting this one changes nothing.
            Row::Wrap { .. } => None,
            _ => None,
        })
        .max()
        .unwrap_or(0);

    let digits = largest.max(1).ilog10() as usize + 1;
    // Through [`line_origin`] rather than a literal: `digits + 2` is exact while the
    // sigil stands alone and a column behind the moment it gets its gap, so the gutter
    // survives on 23 columns of text where `MIN_TEXT_WIDTH` rules 24.
    if width.saturating_sub(line_origin(digits)) >= MIN_TEXT_WIDTH {
        digits
    } else {
        0
    }
}

/// Columns a content row has for its text, once the gutter and the sigil are paid.
pub(crate) fn content_width(gutter: usize, width: usize) -> usize {
    width.saturating_sub(line_origin(gutter))
}

/// Keep the tail of `text`, marking the loss, when it will not fit.
fn elide_head(text: &str, room: usize) -> String {
    if width_of(text) <= room {
        return text.to_owned();
    }
    if room == 0 {
        return String::new();
    }

    // Walked backwards, accumulating width, rather than forwards testing each
    // suffix. The forward form re-measures the whole tail once per candidate,
    // which is quadratic in the path length and runs once per visible file row.
    let budget = room - 1;
    let mut start = text.len();
    let mut kept_width = 0usize;
    for (i, c) in text.char_indices().rev() {
        let next = kept_width + width_of(&text[i..i + c.len_utf8()]);
        if next > budget {
            break;
        }
        kept_width = next;
        start = i;
    }

    let mut kept = String::with_capacity(text.len() - start + ELIDED.len_utf8());
    kept.push(ELIDED);
    kept.push_str(&text[start..]);
    kept
}

/// One run of a line, made safe for the screen and stopped at the pane's edge.
struct Printed {
    text: String,
    /// Source characters examined to produce it, for [`PaintStats::examined`].
    examined: u64,
    /// Whether the source had more to give than the room allowed.
    clipped: bool,
    /// Byte offset after the last character that left the walk inside `room`,
    /// or the source's length where the source ran out first.
    at: usize,
    /// Columns the walk reached, so a caller can tell *the room ran out* from
    /// *the character bound ran out*.
    column: usize,
}

/// Characters a row of `room` columns may examine, across all its runs.
fn walk_of(room: usize) -> u64 {
    room.saturating_mul(CHARS_PER_COLUMN)
        .saturating_add(TAB_STOP) as u64
}

/// A worktree's name as a content row draws it, so what is measured is what is drawn.
pub(crate) fn worktree_name(name: &str) -> String {
    printable(name, &mut 0, usize::MAX, 0).text
}

/// Make one line of file content safe to write into terminal cells.
fn printable(text: &str, column: &mut usize, room: usize, spent: u64) -> Printed {
    // Sized from what will be kept rather than from what was offered. Four bytes
    // a column is the widest UTF-8 encoding, and a tab can expand past the end
    // by at most one stop.
    let out = String::with_capacity(
        text.len()
            .min(room.saturating_mul(4).saturating_add(TAB_STOP)),
    );
    walk_printable(text, column, room, Some(out), spent)
}

/// Where a line has to break to fit `room` columns, or `None` when it fits.
pub(crate) fn split_at(text: &str, room: usize) -> Option<usize> {
    let mut column = 0usize;
    let cut = walk_printable(text, &mut column, room, None, 0);
    // `column >= room` as well as `clipped`.
    (cut.clipped && cut.column >= room && cut.at > 0 && cut.at < text.len()).then_some(cut.at)
}

/// Every byte offset a line breaks at, in order, to fit `room` columns a row.
pub(crate) fn breaks_of(text: &str, room: usize, limit: usize) -> Vec<usize> {
    let mut cuts = Vec::new();
    let mut at = match split_at(text, room) {
        Some(at) => at,
        None => return cuts,
    };
    // The continuation stands in by the line's own indent, so every row after the
    // first has that much less to give. `indent_of` caps it at half the content,
    // so this cannot reach zero and the walk cannot fail to advance.
    let tail = room.saturating_sub(indent_of(text, room)).max(1);
    while cuts.len() < limit {
        cuts.push(at);
        match split_at(&text[at..], tail) {
            // `+ at` because the split is measured from the tail's own start, and
            // every offset this returns is into the whole line.
            Some(next) => at += next,
            None => break,
        }
    }
    cuts
}

/// Columns a wrapped line's continuation stands in by, so a block keeps its shape.
pub(crate) fn indent_of(text: &str, content: usize) -> usize {
    let mut column = 0usize;
    for c in text.chars() {
        match c {
            '\t' => column += TAB_STOP - (column % TAB_STOP),
            ' ' => column += 1,
            _ => break,
        }
    }
    column.min(content / 2)
}

/// Write `times` copies of `c` into the walk's output, where there is one.
fn emit(out: &mut Option<String>, c: char, times: usize) {
    if let Some(out) = out.as_mut() {
        out.extend(std::iter::repeat_n(c, times));
    }
}

/// [`printable`] and [`split_at`] as one walk, with the string made optional.
fn walk_printable(
    text: &str,
    column: &mut usize,
    room: usize,
    mut out: Option<String>,
    spent: u64,
) -> Printed {
    // `None` is [`split_at`] asking where the break falls, and it must stay `None` all
    // the way down rather than becoming an empty `String`: an empty one allocates the
    // moment anything is pushed into it, and this runs once per drawn content row per
    // frame.

    // What is left of the row's walk after the runs before this one.
    let walk = walk_of(room).saturating_sub(spent);
    let mut examined = 0u64;
    // Where the grapheme being measured began, and what it has cost so far.
    let mut cluster = 0usize;
    let mut cluster_width = 0usize;
    // Where the walk still fitted. Advanced at the end of each character's
    // arm, so a character that took the row past `room` leaves this on the byte
    // before it. See [`Printed::at`].
    let mut fitted = 0usize;
    for (i, c) in text.char_indices() {
        if *column >= room || examined >= walk {
            // Stopped with source left over, which is the caller's signal to
            // mark the row and stop asking the rest of the spans for anything.
            return Printed {
                text: out.unwrap_or_default(),
                examined,
                clipped: true,
                at: fitted,
                column: *column,
            };
        }
        examined += 1;
        match c {
            // The emoji presentation selector is dropped, not drawn.
            '\u{fe0f}' => {}
            '\t' => {
                let stop = TAB_STOP - (*column % TAB_STOP);
                emit(&mut out, ' ', stop);
                *column += stop;
            }
            c if c.is_control() => {
                emit(&mut out, UNPRINTABLE, 1);
                *column += 1;
            }
            c if c.is_ascii() => {
                emit(&mut out, c, 1);
                *column += 1;
                (cluster, cluster_width) = (i, 1);
            }
            c => {
                emit(&mut out, c, 1);
                // Only the non-ASCII tail pays for a width lookup, which keeps
                // the common line off the measuring path entirely.
                let end = i + c.len_utf8();
                let width = width_of(&text[i..end]);
                if width == 0 && cluster_width > 0 {
                    // A zero-width character joins what came before it and can
                    // change what the pair is worth, so the pair is what gets
                    // measured, and only the difference is charged.
                    let joined = width_of(&text[cluster..end]);
                    *column += joined.saturating_sub(cluster_width);
                    cluster_width = joined;
                } else {
                    *column += width;
                    (cluster, cluster_width) = (i, width);
                }
            }
        }
        if *column <= room {
            fitted = i + c.len_utf8();
        }
    }
    Printed {
        text: out.unwrap_or_default(),
        at: text.len(),
        column: *column,
        // The source ran out rather than the room, so the only way this row
        // still overflows is a two-column glyph that straddled the last cell.
        clipped: *column > room,
        examined,
    }
}

#[cfg(test)]
mod tests {
    //! What [`Painter::scrollbar`] draws when two regions start on one row.

    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;
    use ratatui::style::Color;

    use super::*;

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
        // The folder is absent until a module moves into it.
        let calls = [src.join("render.rs"), src.join("render")]
            .iter()
            .filter(|path| path.exists())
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

    /// The rail's floor is the sum it is written as, checked against a
    /// computed glance cluster rather than against its own expansion.
    #[test]
    fn the_rails_floor_is_the_settled_cluster_and_a_path() {
        assert_eq!(
            SETTLED_CELLS,
            SETTLED.width(Glyphs::Block),
            "the settled cluster's width is written out as {SETTLED_CELLS} and \
             computes to {}, so RAIL_FLOOR is a floor for a cluster the ladder no \
             longer draws",
            SETTLED.width(Glyphs::Block)
        );

        // The block rung is the widest, so a floor safe there is safe at every
        // rung. Asserted rather than argued, because it is the half that makes
        // the sum above the right one to build the floor from.
        for glyphs in [Glyphs::Block, Glyphs::Braille, Glyphs::Octant] {
            assert!(
                SETTLED.width(glyphs) <= SETTLED_CELLS,
                "{glyphs:?} draws the settled cluster in {} columns, over the \
                 {SETTLED_CELLS} the rail's floor reserves for it",
                SETTLED.width(glyphs)
            );
        }

        assert_eq!(
            RAIL_FLOOR as usize,
            BAR_WIDTH
                + inset_of(RAIL_FROM) as usize
                + KIND_WIDTH
                + RAIL_PATH
                + SETTLED.width(Glyphs::Block),
            "the rail's floor is no longer a bar's reserve, the pane's inset, a \
             kind letter, {RAIL_PATH} columns of path and the settled cluster"
        );

        // And what the floor is *for*: a rail at it plans a row with room for the
        // cluster and the path, with the kind letter's own cell on top.
        assert_eq!(
            planning_width(RAIL_FLOOR, RAIL_FROM, 0) as usize,
            KIND_WIDTH + RAIL_PATH + SETTLED.width(Glyphs::Block),
            "the narrowest rail no longer plans a row of exactly what its floor \
             was built from"
        );
    }
}

#[cfg(test)]
mod sheet_tables {
    //! The gestures sheet's two orders, which no gate above this level can reach.

    use super::*;

    #[test]
    fn the_last_rows_to_go_are_the_unguessable_three() {
        // §11.1: the unguessable outlives the reflexive.
        let kept: Vec<&str> = DROP_ORDER[DROP_ORDER.len() - SHEET_KEEP.len()..]
            .iter()
            .map(|&i| KEYBOARD[i].keys[0])
            .collect();
        assert_eq!(
            kept, SHEET_KEEP,
            "the rows the ladder keeps longest are not the ones SHEET_KEEP names"
        );
    }

    #[test]
    fn the_first_row_to_go_is_the_one_the_hint_bar_already_names() {
        // The other end of the same rule, and the one an identity `DROP_ORDER`
        // would break without touching the keep-set: `q` is on the hint bar at
        // every rung, so it is the row a sheet can most afford to lose.
        assert_eq!(
            KEYBOARD[DROP_ORDER[0]].keys[0], "q  Ctrl+C  Ctrl+D",
            "the first row the ladder gives up is not `q`"
        );
    }

    #[test]
    fn the_drop_order_is_not_the_display_order() {
        // The gate on the separation itself. Every assertion above is also satisfiable
        // by re-conflating the two orders *and* reordering the table back, which is a
        // plausible tidy-up: one array is simpler than two.
        assert_ne!(
            DROP_ORDER,
            std::array::from_fn::<usize, { KEYBOARD.len() }, _>(|i| i),
            "DROP_ORDER has become the display order, so the two are one order \
             again and reordering KEYBOARD silently re-ranks what the height \
             ladder keeps"
        );
    }

    #[test]
    fn the_roomy_rungs_reach_over_the_mouse_group_is_slack_rather_than_a_rung() {
        // A third branch nothing can currently make fire, found by mutation
        // rather than by reading, and recorded here for the same reason
        // `the_two_guards_no_rung_reaches_are_still_the_right_size` records the
        // other two.
        let (kb_keys, kb_verb) = fields_of(&KEYBOARD, 0);
        let (ms_keys, ms_verb) = fields_of(&MOUSE, 0);
        assert!(
            ms_keys < kb_keys && ms_verb < kb_verb,
            "the mouse group has caught the keyboard group at the wide spelling \
             ({ms_keys}/{ms_verb} against {kb_keys}/{kb_verb}), so the roomy \
             rung's reach over both tables is now a rung rather than slack and \
             wants a gate on a drawn pane"
        );

        // The heading row's own two terms are slack in the same way, and a mutation run
        // found both: deleting the heading term from `sheet_roomy`'s width, and
        // widening the label's clip in the drawer to the whole sheet, each change
        // nothing a pane can show.
        let (keys, verb) = fields_of(SECTIONS.iter().flat_map(|s| s.rows.rows()), 0);
        let block = ROOMY_INSET + keys + ROOMY_GAP + verb + ROOMY_INSET + 2;
        for section in SECTIONS.iter() {
            let heading = ROOMY_HEADING_INSET + width_of(section.label) + 2;
            assert!(
                heading < block,
                "the section label {:?} needs {heading} columns against the \
                 table's {block}, so the roomy rung's heading term and its \
                 label clip have stopped being slack and are now what keeps a \
                 heading inside the frame",
                section.label
            );
        }
    }

    #[test]
    fn no_section_label_hides_inside_a_cell_or_another_label() {
        // `tests/sheet.rs` decides *which rung a pane took* by looking for a label with
        // `contains`, so a label that is a substring of a cell would report a plain
        // rung as a roomy one and every additivity assertion built on that reading
        // would be vacuous.
        for section in SECTIONS.iter() {
            for row in KEYBOARD.iter().chain(MOUSE.iter()) {
                for cell in row.keys.iter().chain(row.verb.iter()) {
                    assert!(
                        !cell.contains(section.label),
                        "the label {:?} hides inside the cell {cell:?}, so a pane \
                         drawing that cell reads as one that took the roomy rung",
                        section.label
                    );
                }
            }
        }
        for (i, a) in SECTIONS.iter().enumerate() {
            for (j, b) in SECTIONS.iter().enumerate() {
                assert!(
                    i == j || !b.label.contains(a.label),
                    "the label {:?} hides inside the label {:?}",
                    a.label,
                    b.label
                );
            }
        }
    }
    #[test]
    fn the_rows_given_up_last_are_the_view_toggles_under_the_standing_one() {
        // Addressed by the cell it draws, not by its index. View toggles outlive
        // notes, and the standing toggle outlives them: it changes what is walked.
        // The menu's door outlives all of them, which is `DROP_ORDER`'s own rule.
        const EXPECTED: [&str; 5] = ["s", "o", "w", "b  /  B  /  O", "m  W  -  Esc"];
        let outside: Vec<&str> = DROP_ORDER[DROP_ORDER.len() - SHEET_KEEP.len() - EXPECTED.len()..]
            .iter()
            .take(EXPECTED.len())
            .map(|&row| KEYBOARD[row].keys[0])
            .collect();
        assert_eq!(
            outside, EXPECTED,
            "the rows given up before the keep-set are {outside:?} rather than the \
             pin, then the overview, then the wrap, then the branch point, then \
             the config menu, so a pane at the floor is spending it on a gesture \
             that could have fired there"
        );
    }

    #[test]
    fn the_whole_table_in_one_column_fits_i6s_forty_columns() {
        // The arithmetic behind `SPEC.md` §11.2 B13's promise, asserted where a copy
        // edit will trip over it.
        let (keys, verb, total) = sheet_fields(1, 0, true);
        assert_eq!(
            (keys, verb),
            (13, 19),
            "the tight fields are not what the ruling measured"
        );
        assert!(
            total <= 40,
            "the whole table in one column is {total} columns at the tight \
             spelling, and a pane at I6's forty has forty to give, so the mouse \
             group is unreachable there however tall the pane is"
        );
        assert_eq!(
            total, 38,
            "the tight one-column sheet is not the 38 §11.1 states"
        );
        assert_eq!(
            margin_of(40),
            0,
            "a forty column pane has stopped having forty columns of room"
        );
    }
    /// Every rung that can carry [`SHEET_PURPOSE`] has the columns for the
    /// spelling it would choose, walked over the layout rather than over drawn
    /// panes so a rung no sweep reaches is measured too.
    #[test]
    fn every_rung_that_carries_the_line_has_the_columns_for_it() {
        let mut rooms = Vec::new();
        for level in [0, 1] {
            for mouse in [true, false] {
                rooms.push(sheet_room(sheet_fields(level, 0, mouse).2, 1));
            }
            rooms.push(sheet_room(sheet_beside(level).2, 1));
        }
        rooms.push(sheet_room(sheet_roomy().1, ROOMY_INSET));

        for room in rooms {
            let spelling = widest_fitting_or_last(&SHEET_PURPOSE, room);
            assert!(
                width_of(spelling) <= room,
                "a rung with {room} columns of room would draw {spelling:?}, which \
                 is {} wide, so it would be written through the sheet's own frame",
                width_of(spelling)
            );
        }
    }

    /// A rung that has given a gesture up refuses the line at every capacity. No
    /// sweep over drawn panes can isolate that, since a pane too narrow for the
    /// whole table is short of rows for its own reasons.
    #[test]
    fn a_rung_that_has_given_up_a_gesture_refuses_the_line() {
        for from in 1..=KEYBOARD.len() - SHEET_KEEP.len() {
            for mouse in [true, false] {
                assert!(
                    !purpose_fits(from, mouse, sheet_rows(from, mouse, false), usize::MAX),
                    "a rung {from} rows into DROP_ORDER accepted the line even with \
                     unbounded height, so width and height have stopped being one \
                     rule"
                );
            }
        }
        // And the height half, at the boundary rather than well inside it.
        // The mouse group is not in `DROP_ORDER`, so it is asked for separately.
        let mouseless = sheet_rows(0, false, false);
        assert!(
            !purpose_fits(0, false, mouseless, usize::MAX),
            "a rung that gave up the whole mouse group accepted the line, so the \
             two ways width drops a gesture are not one rule"
        );

        let whole = sheet_rows(0, true, false);
        assert!(
            purpose_fits(0, true, whole, whole + PURPOSE_ROWS),
            "a page with room for the whole table and the line refused the line"
        );
        assert!(
            !purpose_fits(0, true, whole, whole + PURPOSE_ROWS - 1),
            "a page one row short of the whole table and the line took the line \
             anyway, so the sheet would page to pay for prose"
        );
    }
}

#[cfg(test)]
mod menu_tests {
    //! The worktree menu's columns and lines.

    use std::path::PathBuf;

    use std::time::Duration;

    use super::{MenuLine, MenuRow, age, age_due, menu_columns, menu_lines, menu_top};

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

    fn row(name: &str, sessions: usize, own: bool) -> MenuRow {
        MenuRow {
            key: PathBuf::from(name),
            name: name.to_owned(),
            reason: None,
            sessions: (0..sessions).map(|at| format!("s{at}")).collect(),
            activity: (!own).then_some(vigia_core::Activity {
                cells: [0; 8],
                last: None,
            }),
            tally: None,
            own,
        }
    }

    #[test]
    fn column_ladder() {
        let rows = [row("main", 1, true), row("feat/a-long-name", 0, false)];
        // name 16, then 3 + agent 14 + 3 + activity 13.
        let full = menu_columns(&rows, 49);
        assert_eq!((full.agent, full.narrow, full.name), (Some(19), false, 16));
        let no_agent = menu_columns(&rows, 48);
        assert_eq!(
            (no_agent.agent, no_agent.narrow, no_agent.name),
            (None, false, 16)
        );
        let narrow = menu_columns(&rows, 31);
        assert_eq!((narrow.agent, narrow.narrow, narrow.name), (None, true, 16));
        let cut = menu_columns(&rows, 20);
        assert_eq!((cut.narrow, cut.name), (true, 7));
    }

    #[test]
    fn session_cap() {
        let rows = [row("main", 0, true), row("a", 5, false), row("b", 2, false)];
        let lines = menu_lines(&rows, true, None, 0);
        assert_eq!(
            lines,
            [
                MenuLine::Row(0),
                MenuLine::Blank,
                MenuLine::Row(1),
                MenuLine::Session(1, 1),
                MenuLine::Session(1, 2),
                MenuLine::More(1, 2),
                MenuLine::Row(2),
                MenuLine::Session(2, 1),
            ]
        );
        assert_eq!(
            menu_lines(&rows, false, None, 0),
            [
                MenuLine::Row(0),
                MenuLine::Blank,
                MenuLine::Row(1),
                MenuLine::Row(2)
            ],
            "session lines are drawn only with the agent column"
        );
    }

    #[test]
    fn window_follows() {
        let rows = [row("main", 0, true), row("a", 5, false), row("b", 2, false)];
        let lines = menu_lines(&rows, true, None, 0);
        assert_eq!(menu_top(&lines, 0, 4), 0);
        // `b` and its session end on line 7, so a window of 4 starts at 4.
        assert_eq!(menu_top(&lines, 2, 4), 4);
        // A worktree taller than the window shows from its own line.
        assert_eq!(menu_top(&lines, 1, 2), 2);
    }
}
