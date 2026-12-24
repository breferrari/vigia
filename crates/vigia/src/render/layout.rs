//! How the pane divides: the margins, the rail, the two regions, and the cells a pointer is told about.

use ratatui::layout::Rect;

use super::Chrome;
use super::footer::{Footer, footer_right};
use super::header::{CELL_GAP, header_left, name_token, position_token, tray_token};
use super::list::SETTLED_CELLS;
use super::notes::word_tail;
use super::overlay::history::{positions_drawn, positions_rows_of};
use super::overlay::menu::{menu_plan, menu_rows_of};
use super::overlay::notes_list::list_drawn;
use super::overlay::question::{quit_area, quit_target};
use super::overlay::sheet::{sheet_pages_of, sheet_plan};
use super::overlay::worktrees::worktrees_plan;
use super::scrollbar::{Bar, bar_for, planning_width, reserved};
use super::text::{gutter_width, width_of};
use crate::input::{Region, Regions};
use crate::view::{NoteLead, Row, View};

/// Columns a path keeps before any glance element is allowed to exist.
const MIN_PATH_WIDTH: usize = 12;

/// Columns the kind letter and its gap take at the head of every file row.
const KIND_WIDTH: usize = 2;

/// The narrowest a file row can be and still name its own file.
pub(super) const ROW_FLOOR: usize = KIND_WIDTH + MIN_PATH_WIDTH;

/// What stands between a content row's sigil and the line itself.
pub(super) const SIGIL_GAP: &str = " ";

/// Columns a content row spends on the sigil and the gap after it.
pub(super) const SIGIL_WIDTH: usize = 1 + SIGIL_GAP.len();

/// Columns before a content row's first character of line, gutter included.
pub(super) const fn line_origin(gutter: usize) -> usize {
    if gutter == 0 {
        SIGIL_WIDTH
    } else {
        gutter + 1 + SIGIL_WIDTH
    }
}

/// Rows of air the body opens with, under the header.
const LEAD_ROWS: usize = 1;

/// The smallest body a second footer line may leave behind.
pub(super) const MIN_BODY: u16 = 2;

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
pub(super) const CARET_WIDTH: usize = 1;

/// Columns the caret takes off the pinned list's own row.
pub(super) const fn caret_gutter(pane: u16) -> usize {
    CARET_WIDTH.saturating_sub(inset_of(pane) as usize)
}

/// Whether a pane this wide can afford the caret at all.
pub(super) const fn affords_caret(available: u16, pane: u16) -> bool {
    planning_width(available, pane, caret_gutter(pane) as u16) as usize >= ROW_FLOOR
}

/// Columns a scrollbar costs the region it is drawn beside.
pub(super) const BAR_WIDTH: usize = reserved(1);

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
pub(super) const fn margin_of(pane: u16) -> u16 {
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
pub(super) const fn margins_of(pane: u16) -> (u16, u16) {
    let total = margin_of(pane);
    (total.div_ceil(2), total / 2)
}

/// The column a pane this wide begins drawing text at.
pub(super) const fn inset_of(pane: u16) -> u16 {
    margins_of(pane).0
}

/// The columns of `area` a glyph may use, given a pane's margins. Shared with
/// [`Painter::text_area`](super::Painter::text_area): two derivations of one inset come apart unseen.
pub(super) const fn text_within(area: Rect, margins: (u16, u16)) -> Rect {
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
pub(super) fn flush_right(area: Rect, width: usize) -> Option<Rect> {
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
pub(super) fn content_span(region: Rect, pane: Rect) -> Rect {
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
        .min(u16::try_from(width_of(&footer.left)).unwrap_or(u16::MAX));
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
pub(super) struct Scroll {
    pub(super) bar: Bar,
    pub(super) at: u64,
    pub(super) span: u64,
    pub(super) of: u64,
}

impl Areas {
    /// Both regions' bars, decided here for the pointer's map and the painter
    /// alike.
    pub(super) fn scrolls(&self, view: &View) -> (Scroll, Scroll) {
        let scroll = |region: Rect, at: usize, span: usize, of: usize| {
            let (at, span, of) = (at as u64, span as u64, of as u64);
            let bar = bar_for(affords_bar(region.width), region.height, span, of);
            Scroll { bar, at, span, of }
        };
        (
            // In files, so the thumb's travel is the drag's.
            scroll(self.list, view.list_top, view.list_span, view.files),
            // In rows of the screen, so neither the span nor the total moves with
            // what this screen holds.
            scroll(
                self.diff,
                view.bar_above(),
                // A view built by hand has no region of its own.
                view.region.max(usize::from(self.diff.height)),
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
        notes: list_drawn(area, footer.height(), chrome, view)
            .zip(chrome.notes_list.as_ref())
            .map(|(plan, menu)| plan.target(menu)),
        quit: chrome
            .quitting
            .and_then(|_| quit_area(area, footer.height(), margins_of(area.width)))
            .map(quit_target),
        tray: tray_token(area, chrome, view, margins_of(area.width)),
        worktrees: chrome.worktrees.as_ref().and_then(|menu| {
            worktrees_plan(area, footer.height(), margins_of(area.width), None, menu)
                .map(|plan| plan.target())
        }),
        name: name_token(
            area,
            chrome,
            view,
            margins_of(area.width),
            &header_left(area, chrome, view, margins_of(area.width)),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glyphs::Glyphs;
    use crate::render::list::SETTLED;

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
