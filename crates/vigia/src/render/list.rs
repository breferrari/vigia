//! The file list's row: its counts, heat strip and sparkline, and what each width keeps.

use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use vigia_core::{HISTORY_BUCKETS, Origin, SPARK_GROUPS};

use super::layout::{CARET_WIDTH, ROW_FLOOR, affords_caret, caret_gutter};
use super::scrollbar::{planning_width, reserved};
use super::text::width_of;
use super::{CARET, Heading, Painter};
use crate::glyphs::Glyphs;
use crate::theme::Theme;
use crate::view::{HEAT_BUCKETS, HeatBucket, ListRow, Scale, View};

/// How many buckets a sparkline may show, widest rung first.
pub(super) const SPARK_RUNGS: [usize; SPARK_GROUPS.len() + 1] = {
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
pub(super) const fn spark_cells(buckets: usize, glyphs: Glyphs) -> usize {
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
pub(super) const PULSE_RUNGS: [&str; 2] = ["●", ""];

/// The note mark's slot, widest rung first. Columns and not a glyph, because all
/// three of the glyphs [`mark_glyph`](super::mark_glyph) chooses between are one column and which
/// one is drawn is the file's business rather than the layout's.
const MARK_RUNGS: [usize; 2] = [1, 0];

/// One slice of a file, whatever it holds.
pub(super) const HEAT_SLICE: char = '■';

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
pub(super) const SETTLED: Columns = Columns::new(
    COUNT_CELL,
    MARK_RUNGS[0],
    PULSE_RUNGS[0],
    SETTLED_HEAT,
    SPARK_RUNGS[1],
);

/// [`SETTLED`]'s own width, at the glyph rung where it is widest.
pub(super) const SETTLED_CELLS: usize = reserved(counts_width(COUNT_CELL))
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
pub(super) const fn counts_width(cell: usize) -> usize {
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
pub(super) struct Half {
    /// `+42`, `-7`, or nothing where there is no line diff to count.
    pub(super) text: String,
    /// [`Theme::added`], [`Theme::removed`], or [`Theme::chrome_dim`] where this
    /// half has nothing to say.
    pub(super) ink: Style,
}

/// The two halves of a file row's counts cell, or empty strings when there is no
/// line diff to count.
pub(super) fn counts_of(churn: Option<(u32, u32)>, theme: &Theme) -> (Half, Half) {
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
pub(super) struct Columns {
    /// Columns each half of the counts cell occupies, or zero where the pair
    /// does not fit at all. The two halves stand or fall together, because `+42`
    /// with no `-7` beside it reads as a total rather than as half a pair.
    pub(super) cell: usize,
    /// Columns the note mark is reserved on every row, or zero when none fits.
    pub(super) mark: usize,
    /// The pulse rung reserved on every row, or empty when none fits.
    pub(super) pulse: &'static str,
    /// Heat buckets drawn on every row.
    pub(super) heat: usize,
    /// Sparkline buckets drawn on every row.
    pub(super) spark: usize,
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
    pub(super) fn plan(width: u16, glyphs: Glyphs) -> Self {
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
    pub(super) fn width(&self, glyphs: Glyphs) -> usize {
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
pub(super) struct Slice {
    /// What changed in this part of the file.
    pub(super) heat: Heat,
    /// Whether an unresolved note is pinned inside it. The cell keeps its glyph
    /// and changes ink, because substituting the block would make one slice lie
    /// about its own magnitude.
    pub(super) noted: bool,
}

/// Re-project a heat map onto `width` slices and classify each one.
///
/// `noted` is folded by presence across a chunk the way the counts are folded by
/// sum: a slice at a narrow rung covers several source buckets and a note in any
/// of them is a note in the slice.
pub(super) fn heat_at(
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
pub(super) enum Bucket {
    /// Nothing was written in this cell's slice of the window.
    Empty,
    /// Written: the glyph [`Glyphs::glyph`] spelled it with, and its stop of the
    /// ramp.
    Written(char, Band, u8),
}

impl Bucket {
    /// What this bucket draws and what it is drawn in, together.
    pub(super) fn drawn(
        self,
        theme: &Theme,
        glyphs: Glyphs,
        ramp: Option<&[Color; 8]>,
    ) -> (char, Style) {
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
pub(super) fn spark_of(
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

impl Painter<'_> {
    /// Draw the pinned file list, `SPEC.md` §11.1's upper region.
    pub(super) fn list(&mut self, area: Rect, available: u16, view: &View, pane: u16) {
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
}
