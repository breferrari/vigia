//! The worktree menu.

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use super::super::marks::{Marks, capped, drift_marks};
use super::{MENU_EDGE_RULE, age, overlay_target};
use crate::input::{Hovered, Sheet, Token};
use crate::render::footer::Footer;
use crate::render::header::total_cells;
use crate::render::layout::margins_of;
use crate::render::list::{PULSE_RUNGS, counts_of};
use crate::render::text::{elide_head, widest_fitting_or_last, width_of};
use crate::render::{CARET, Chrome, Painter};
use crate::view::View;
use crate::worktrees;
use crate::worktrees::{MenuRow, WorktreeMenu};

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

/// What a cut name keeps beside its marks. Below it no row draws marks.
const MARKED_NAME: usize = 8;

/// The narrowest menu drawn at all.
const WORKTREES_FLOOR: u16 = 20;

/// The agent column's width at the least, which holds `↳ session 3f2a`.
const AGENT_LEAST: usize = worktrees::NAME_LEAST + 2;

/// What an agent's name asks for before the counts.
const AGENT_NAMED: usize = crate::outbox::NAME + 2;

/// The most the agent column takes of a wide pane.
const AGENT_MOST: usize = 40;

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
    /// Whether the marks are drawn, on every row that has some.
    marks: bool,
    /// Where the agent column starts from the name's, when it is drawn.
    agent: Option<usize>,
    /// How wide the agent column is.
    agent_width: usize,
    /// Where the activity column starts from the name's.
    activity: usize,
    /// Whether activity takes its 40-column form.
    narrow: bool,
    /// Where the commits column starts, when it and the changes column, which
    /// ends at the right edge, are drawn.
    commits: Option<usize>,
}

/// What `row` draws after its name.
fn marks_of(row: &MenuRow) -> Option<Marks> {
    row.drift.as_ref().and_then(drift_marks)
}

/// The columns `marks` take, the space before them included.
fn marks_width(marks: &Marks) -> usize {
    1 + width_of(&marks.text())
}

/// The columns for `rows` in `room` columns: the commits and changes columns go
/// first, together, then the agent column, then the activity column narrows,
/// then the name is cut, then the marks go. The agent column takes what is left
/// once those are placed, as far as its longest name needs it. All but the last two need every name
/// whole beside its marks, so a wider pane never hides the marks again.
fn menu_columns(rows: &[MenuRow], room: usize) -> MenuColumns {
    let named = || {
        rows.iter()
            .map(|row| (width_of(&row.name), marks_of(row).as_ref().map(marks_width)))
    };
    let longest = named()
        .map(|(name, marks)| name + marks.unwrap_or(0))
        .chain([width_of(WORKTREES_LABELS[0])])
        .max()
        .unwrap_or(0);
    let gap = WORKTREES_GAP;
    let [wide, tight] = WORKTREES_ACTIVITY;
    let sessions = rows.iter().any(|row| !row.sessions.is_empty());
    let widest = |wanted: fn(&&String) -> bool| {
        let labels = rows.iter().flat_map(|row| &row.sessions).filter(wanted);
        let widths = labels.map(|label| width_of(label));
        widths.max().unwrap_or(0).max(AGENT_LEAST)
    };
    let started = widest(|label| label.starts_with(worktrees::STARTED_BY));
    let fits = |width: usize| longest + gap + width + gap + wide <= room;
    let agent = sessions && fits(AGENT_LEAST);
    let mut agent_width = Some(started.min(AGENT_NAMED))
        .filter(|&width| fits(width))
        .unwrap_or(AGENT_LEAST);
    let narrow = longest + gap + wide > room;
    let name = longest.min(room.saturating_sub(gap + tight));
    let marks = named()
        .all(|(whole, marks)| marks.is_none_or(|marks| marks + whole.min(MARKED_NAME) <= name));
    let changes = rows
        .iter()
        .filter_map(|row| row.tally)
        .map(|tally| width_of(&total_cells(tally.added, tally.removed).concat()))
        .chain([width_of(WORKTREES_LABELS[4])])
        .max()
        .unwrap_or(0);
    let counted = gap + width_of(WORKTREES_LABELS[3]) + gap + changes;
    let before = |width: usize| name + gap + if agent { width + gap } else { 0 };
    let counts = (agent || !sessions) && before(agent_width) + wide + counted <= room;
    if agent {
        let taken = before(agent_width) + wide + if counts { counted } else { 0 };
        let whole = widest(|_| true).min(AGENT_MOST);
        agent_width = whole.clamp(agent_width, agent_width + room.saturating_sub(taken));
    }
    let activity = before(agent_width);
    MenuColumns {
        name,
        marks,
        agent: agent.then_some(name + gap),
        agent_width,
        activity,
        narrow,
        commits: counts.then_some(activity + wide + gap),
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
pub(in crate::render) struct WorktreesPlan {
    /// The whole box, frame included, from the row under the header.
    pub(in crate::render) area: Rect,
    /// The header's name token the box opens from, when the header draws it.
    notch: Option<Token>,
    /// The body's lines, from the first drawn.
    lines: Vec<MenuLine>,
    /// The columns, from the name's.
    columns: MenuColumns,
}

impl WorktreesPlan {
    /// The cells a pointer is told the box occupies.
    pub(in crate::render) fn target(&self) -> Sheet {
        let mut sheet = overlay_target(self.area, (self.area.x, self.area.y));
        // Under the top edge, the labels and the blank row.
        sheet.first = self.area.y + 3;
        sheet.rows = u16::try_from(self.lines.len()).unwrap_or(u16::MAX);
        sheet
    }
}

/// The plan, or `None` on a pane that cannot hold the menu. Takes the pane and
/// the footer and never the body's split, for the config menu's reason.
pub(in crate::render) fn worktrees_plan(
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

impl Painter<'_> {
    /// The worktree menu, dropped from the header's name.
    pub(in crate::render) fn worktrees(&mut self, plan: &WorktreesPlan, menu: &WorktreeMenu) {
        let area = plan.area;
        let frame = self.theme.chrome_dim;
        let width = usize::from(area.width);
        let bottom = self.corners(false);
        self.blank(area, frame);
        let right = area.x + area.width - 1;
        self.drop_top(area, plan.notch);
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
                painter.put_marked(agent, y, label, columns.agent_width.min(room), dim);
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
        let marks = marks_of(item).filter(|_| columns.marks);
        let taken = marks.as_ref().map_or(0, marks_width);
        let limit = columns.name.min(room).saturating_sub(taken);
        self.put_marked(x, y, &item.name, limit, named);
        if let Some(marks) = marks {
            let mut x = at(width_of(&item.name).min(limit) + 1);
            for (half, ink) in marks.parts(self.theme) {
                x = self.put(x, y, half, usize::from(end.saturating_sub(x)), ink);
            }
        }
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
        if tally.ahead > 0 {
            self.put(x, y, &capped(tally.ahead), room, ink);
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
}

#[cfg(test)]
mod menu_tests {
    //! The worktree menu's columns and lines.

    use std::path::PathBuf;

    use super::{MenuLine, MenuRow, menu_columns, menu_lines, menu_top};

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
            drift: None,
            uncounted: false,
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
    fn agent_width() {
        let widths = |label: &str, room: usize| {
            let mut rows = [row("main", 1, true), row("feat/a", 1, false)];
            rows[1].sessions = vec![label.to_owned()];
            let columns = menu_columns(&rows, room);
            (
                columns.agent.map(|_| columns.agent_width),
                columns.commits.is_some(),
            )
        };
        // Name 8, then 3 + agent + 3 + activity 13, then 3 + 7 + 3 + 7 of counts.
        let long = "↳ Take issue 19: reuse gix's stat";
        assert_eq!(widths(long, 80), (Some(33), true));
        assert_eq!(widths(long, 65), (Some(18), true));
        // The name is worth more than the counts, whose room it then has.
        assert_eq!(widths(long, 64), (Some(33), false));
        assert_eq!(widths(long, 45), (Some(18), false));
        assert_eq!(widths(long, 44), (Some(17), false));
        assert_eq!(widths(long, 41), (Some(14), false));
        assert_eq!(widths(long, 40), (None, false));
        assert_eq!(widths("↳ vigia", 80), (Some(14), true));
        // A session's title gives way to the counts, as it did.
        assert_eq!(widths("a session with a long title", 61), (Some(14), true));
        assert_eq!(widths(&"↳ ".repeat(40), 200), (Some(40), true));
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
