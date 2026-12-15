//! The history panel.

use ratatui::layout::Rect;
use vigia_core::Reading;

use super::{MENU_EDGE_RULE, overlay_target, row_ink};
use crate::input::{Hovered, Sheet, Token};
use crate::positions;
use crate::positions::Positions;
use crate::render::header::{position_token, total_cells};
use crate::render::scrollbar::RULE;
use crate::render::text::{widest_fitting_or_last, width_of};
use crate::render::{CARET, Chrome, Painter};
use crate::view::View;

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
pub(in crate::render) struct PositionsPlan {
    /// The whole box, frame included, from the row under the header.
    pub(in crate::render) area: Rect,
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
    pub(in crate::render) fn target(&self) -> Sheet {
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

/// The plan for the open list, or `None` where the pane draws none. **Every
/// caller comes through here**, so the drawn box and the box the pointer is
/// told about are one derivation.
pub(in crate::render) fn positions_drawn(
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
pub(in crate::render) fn positions_rows_of(
    area: Rect,
    footer_rows: u16,
    margins: (u16, u16),
    list: &Positions,
) -> usize {
    positions_plan(area, footer_rows, margins, None, list).map_or(0, |plan| plan.rows)
}

/// How long ago `when` was, in the widest unit that leaves it two digits. An age rather
/// than a stamp, the question being how recent and never which day, and `now` is passed
/// in because a clock read twice in one frame gives two rows two presents.
pub(super) fn spelled_age(when: i64, now: i64) -> String {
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

impl Painter<'_> {
    /// The history menu, dropped from the header's position token.
    pub(in crate::render) fn positions(
        &mut self,
        plan: &PositionsPlan,
        list: &Positions,
        now: i64,
    ) {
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
}
