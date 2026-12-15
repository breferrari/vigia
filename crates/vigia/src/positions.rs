//! The places the pane can stand, drawn as a list behind the header's token.

use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use vigia_core::{Landmark, Reading};

use crate::input::Sheet;

/// One drawn row of the list.
///
/// Not a constant table, which is where this parts from the config menu: two rows
/// are named places and the rest are however much history the reader has scrolled
/// through, so every method below takes the count rather than reading a length off
/// an array.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    /// The live pane, which is the working tree against the index.
    Current,
    /// The branch point, named by the branch rather than by an id.
    Point,
    /// A commit, by its index into the history walked so far.
    Commit(usize),
}

/// What the two named rows draw beside themselves.
///
/// A run's facts, or `None` where nothing has measured them. The row the pane is
/// standing on always has them, because the frame underneath it is that run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Facts {
    /// Changes the run holds.
    pub files: usize,
    /// Lines its working-tree side adds.
    pub added: u32,
    /// Lines its other side loses.
    pub removed: u32,
}

/// The history the shell has walked, and what the named rows say.
///
/// Held by the shell rather than rebuilt per frame: the walk is a repository
/// question, and re-asking it on every paint is what [`Worktree::commits_from`]
/// exists to make unnecessary.
///
/// [`Worktree::commits_from`]: vigia_core::Worktree::commits_from
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Places {
    /// The commits walked so far, newest first.
    pub commits: Vec<Landmark>,
    /// Whether there is history behind the last of them.
    pub more: bool,
    /// What the live pane holds.
    pub current: Option<Facts>,
    /// The branch point, and what everything since it holds. `None` on a branch
    /// with no point to measure from, where the row is not drawn.
    pub point: Option<(vigia_core::Standing, Option<Facts>)>,
    /// Each commit's own files and changes, by full id, as counted so far.
    pub counted: std::collections::HashMap<String, crate::commits::Counted>,
    /// The commit, by index, whose files are drawn under it, and how many
    /// lines they take. Set by [`Places::open_on`].
    pub open: Option<(usize, usize)>,
    /// Commits on the branch point's ref and not on HEAD, once counted.
    pub ahead: Option<u32>,
    /// The newest commit held when the list last closed in this worktree.
    pub seen: Option<vigia_core::Landmark>,
    /// The newest commit held when the list opened.
    pub newest: Option<vigia_core::Landmark>,
}

/// One line of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Line {
    /// A row, by index.
    Row(usize),
    /// A blank line between rows.
    Blank,
    /// The open commit's file, by commit and by file.
    File(usize, usize),
    /// The open commit's files past those drawn.
    More(usize),
}

impl Places {
    /// The branch point's name, where there is one.
    #[must_use]
    pub fn point_name(&self) -> Option<&str> {
        match self.point.as_ref()? {
            (vigia_core::Standing::Since { named, .. }, _) => Some(named),
            _ => None,
        }
    }

    /// Whether the walk has reached the branch point, below which no commit is
    /// drawn.
    #[must_use]
    pub fn reached(&self) -> bool {
        self.branch() < self.commits.len()
    }

    /// Commits drawn: those above the branch point, or every one walked while
    /// there is none or the walk has not reached it.
    #[must_use]
    pub fn branch(&self) -> usize {
        let at = self.point.as_ref().and_then(|(point, _)| point.at());
        at.and_then(|at| self.commits.iter().position(|commit| commit.id == at))
            .unwrap_or(self.commits.len())
    }

    /// The row `at` draws, or `None` past the end: now, the commits newest
    /// first, then the branch point.
    #[must_use]
    pub fn row_at(&self, at: usize) -> Option<Row> {
        let branch = self.branch();
        match at {
            0 => Some(Row::Current),
            _ if at <= branch => Some(Row::Commit(at - 1)),
            _ if at == branch + 1 && self.point.is_some() => Some(Row::Point),
            _ => None,
        }
    }

    /// The rows of the commits that the one on row `at` was made on: its first
    /// parent and everything that reaches. A merge's other parents are not
    /// among them.
    #[must_use]
    pub fn before(&self, at: usize) -> std::collections::HashSet<usize> {
        let drawn = &self.commits[..self.branch()];
        let chosen = at.checked_sub(1).and_then(|nth| drawn.get(nth));
        let row_of: std::collections::HashMap<_, _> = drawn
            .iter()
            .enumerate()
            .map(|(nth, commit)| (commit.id, nth + 1))
            .collect();
        let mut rows = std::collections::HashSet::new();
        // Followed and not read down the list, which goes by time: a parent made
        // in the same second can be listed first.
        let mut next: Vec<_> = chosen
            .and_then(|it| it.parents.first())
            .into_iter()
            .collect();
        while let Some(id) = next.pop() {
            if let Some(&row) = row_of.get(id)
                && rows.insert(row)
            {
                next.extend(&drawn[row - 1].parents);
            }
        }
        rows
    }

    /// How many rows there are.
    #[must_use]
    pub fn rows(&self) -> usize {
        1 + self.branch() + usize::from(self.point.is_some())
    }

    /// The commit drawn open, and how many lines its files take under it.
    #[must_use]
    pub const fn opened(&self) -> Option<(usize, usize)> {
        self.open
    }

    /// Open commit `nth`, or none, once its files are counted.
    pub fn open_on(&mut self, nth: Option<usize>) {
        self.open = nth.filter(|nth| *nth < self.branch()).and_then(|nth| {
            let counted = self.counted_of(nth)?;
            let lines = counted.rows.len() + usize::from(counted.more > 0);
            (lines > 0).then_some((nth, lines))
        });
    }

    /// Whether commit `nth` was made after the list last closed and before
    /// it opened.
    #[must_use]
    pub fn is_new(&self, nth: usize) -> bool {
        let index = |held: &Option<vigia_core::Landmark>| {
            let held = held.as_ref()?;
            self.commits.iter().position(|commit| commit.id == held.id)
        };
        match (index(&self.newest), index(&self.seen)) {
            (Some(from), Some(until)) => (from..until).contains(&nth),
            _ => false,
        }
    }

    /// Commit `nth`'s own files and changes, once counted.
    #[must_use]
    pub fn counted_of(&self, nth: usize) -> Option<&crate::commits::Counted> {
        self.counted.get(&self.commits.get(nth)?.id.to_string())
    }

    /// The line row `at` is drawn on. A blank line follows now, another goes
    /// before the branch point when commits sit between them, and the open
    /// commit's files push the rows under it down.
    #[must_use]
    pub fn line_of(&self, at: usize) -> usize {
        let branch = self.branch();
        let line = match at {
            0 => 0,
            _ if at <= branch => at + 1,
            _ if branch > 0 => branch + 3,
            _ => 2,
        };
        match self.opened() {
            Some((nth, lines)) if at > nth + 1 => line + lines,
            _ => line,
        }
    }

    /// What `line` draws: [`Places::line_of`] read backwards.
    #[must_use]
    pub fn line(&self, line: usize) -> Line {
        let mut line = line;
        if let Some((nth, lines)) = self.opened() {
            let under = self.line_of(nth + 1);
            if line > under && line <= under + lines {
                let file = line - under - 1;
                let shown = self.counted[&self.commits[nth].id.to_string()].rows.len();
                return if file < shown {
                    Line::File(nth, file)
                } else {
                    Line::More(nth)
                };
            }
            if line > under {
                line -= lines;
            }
        }
        let branch = self.branch();
        let point = self.point.is_some().then_some(branch + 1);
        let row = match line {
            0 => Some(0),
            1 => None,
            _ if line <= branch + 1 => Some(line - 1),
            2 if branch == 0 => point,
            _ if branch > 0 && line == branch + 3 => point,
            _ => None,
        };
        row.filter(|at| *at < self.rows())
            .map_or(Line::Blank, Line::Row)
    }

    /// The row drawn on `line`, or `None` on any other line.
    #[must_use]
    pub fn row_of_line(&self, line: usize) -> Option<usize> {
        match self.line(line) {
            Line::Row(at) => Some(at),
            _ => None,
        }
    }

    /// Lines the list takes.
    #[must_use]
    pub fn lines(&self) -> usize {
        let last = self.rows() - 1;
        let under = match self.opened() {
            Some((nth, lines)) if nth + 1 == last => lines,
            _ => 0,
        };
        self.line_of(last) + 1 + under
    }

    /// The first line a window of `fit` lines shows, so the caret's row is
    /// drawn.
    #[must_use]
    pub fn window(&self, caret: Caret, fit: usize) -> usize {
        let at = self.line_of(caret.at);
        // The caret's commit keeps its files in view below it, where they fit.
        let below = match self.opened() {
            Some((nth, lines)) if nth + 1 == caret.at => lines,
            _ => 0,
        };
        let top = Caret {
            at: at + below,
            top: caret.top,
        }
        .window(fit, self.lines());
        top.min(at)
    }

    /// Take `page`, freshly walked from HEAD, as the front of this list, and say whether
    /// the rows were replaced rather than grown.
    ///
    /// A commit landing on the branch the list is already on leaves the page reaching
    /// what is held, so only what sits in front of that is new and the reader keeps the
    /// depth they scrolled to. That is the ordinary case here: the pane watches a tree an
    /// agent is committing into, and clearing the rows on every commit would take the
    /// reader's place away several times a minute.
    ///
    /// A checkout reaches nothing held, and then these rows are another branch's.
    /// Replacing them is the only honest answer, because two histories interleaved by
    /// date are a list that is neither, and the caller is told so it can put the caret
    /// back where the pane stands.
    pub fn re_anchor(&mut self, page: vigia_core::Page) -> bool {
        let held = self.commits.first().map(|at| at.id);
        if held == page.commits.first().map(|at| at.id) {
            return false;
        }
        match held.and_then(|id| page.commits.iter().position(|at| at.id == id)) {
            Some(at) => {
                // `more` is a fact about the oldest row held, which gained nothing.
                let mut fresh = page.commits;
                fresh.truncate(at);
                self.commits.splice(0..0, fresh);
                false
            }
            None => {
                self.restart(page);
                true
            }
        }
    }

    /// Whether a closed list is emptied, so it reopens at the top.
    ///
    /// Only once the pane is back on the current state: while it stands on a
    /// commit, the list keeps that commit's row so the caret reopens on it.
    #[must_use]
    pub fn frees(&self, standing: &vigia_core::Standing) -> bool {
        matches!(standing, vigia_core::Standing::Current) && !self.commits.is_empty()
    }

    /// Take `page` as the whole list, dropping the rows later pages added.
    pub fn restart(&mut self, page: vigia_core::Page) {
        self.commits = page.commits;
        self.more = page.more;
    }

    /// Take `page` onto the end of what is already walked.
    ///
    /// The page's own `more` replaces this one's, because what is behind the history is
    /// a fact about the last commit walked and the new page holds it. A commit already
    /// held is dropped rather than appended: a resumed walk skips the tip it was given,
    /// so a repeat means the resume point was wrong and appending it would draw one
    /// commit twice.
    pub fn extend(&mut self, page: vigia_core::Page) {
        for commit in page.commits {
            if !self.commits.iter().any(|held| held.id == commit.id) {
                self.commits.push(commit);
            }
        }
        self.more = page.more;
    }

    /// The standing `row` names, or `None` for the branch point, which only the
    /// repository can resolve.
    #[must_use]
    pub fn commit_at(&self, row: Row) -> Option<&Landmark> {
        match row {
            Row::Commit(at) => self.commits.get(at),
            Row::Current | Row::Point => None,
        }
    }
}

/// The commit to walk on from, where the caret is within a row of the end of what is
/// walked, and `None` while it is not. A page of margin would make the first page ask
/// for the second before the reader had scrolled, which is the laziness this keeps.
///
/// It hands back the commit rather than a bool so the decision and the place it names
/// are one answer; two would let a caret near the end resume from the wrong place.
#[must_use]
pub fn resume_from(caret: Caret, places: &Places) -> Option<&Landmark> {
    if !places.more || places.reached() || caret.at + 3 < places.rows() {
        return None;
    }
    places.commits.last()
}

/// Where the reader is inside the list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Caret {
    /// The row it is on.
    pub at: usize,
    /// The first row the window shows.
    pub top: usize,
}

impl Caret {
    /// The window's first row, clamped so the caret is always drawn.
    ///
    /// Resolved on demand for the config menu's reason: how many rows fit is a
    /// property of the pane, and the pane resizes without anybody pressing
    /// anything.
    #[must_use]
    pub fn window(self, rows: usize, of: usize) -> usize {
        if rows == 0 || rows >= of {
            return 0;
        }
        let top = self.top.min(of - rows);
        if self.at < top {
            self.at
        } else if self.at >= top + rows {
            self.at + 1 - rows
        } else {
            top
        }
    }

    /// Where `by` rows from here lands. Every row is selectable, so this is a
    /// clamped step rather than the menu's hunt over rows a caret may not sit on.
    ///
    /// The ends clamp rather than wrap, which is the menu's ruling: a list that
    /// jumps from its last row to its first moves the eye further than the key
    /// asked it to.
    #[must_use]
    pub fn stepped(self, by: isize, of: usize) -> usize {
        let last = of.saturating_sub(1);
        if by >= 0 {
            self.at.saturating_add(by.unsigned_abs()).min(last)
        } else {
            self.at.saturating_sub(by.unsigned_abs())
        }
    }
}

/// The list as one frame draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Positions {
    /// Where the reader is inside it.
    pub caret: Caret,
    /// What the rows say.
    pub places: Places,
    /// The reading the `show` line has chosen for a commit row.
    pub reading: Reading,
    /// The rows the caret's commit was made on, from [`Places::before`].
    pub before: std::collections::HashSet<usize>,
}

impl Positions {
    /// Whether the diff the caret's row would show holds row `at`: every
    /// commit the caret's was not made on under `since`, that one alone under
    /// `only`.
    #[must_use]
    pub fn lit(&self, at: usize) -> bool {
        match self.places.row_at(self.caret.at) {
            Some(Row::Current) => at == 0,
            Some(Row::Point) => at < self.caret.at,
            Some(Row::Commit(_)) => match self.reading {
                Reading::Since => at <= self.places.branch() && !self.before.contains(&at),
                Reading::Only => at == self.caret.at,
            },
            None => false,
        }
    }

    /// Whether the caret is on a commit, the one row with two readings.
    #[must_use]
    pub fn on_commit(&self) -> bool {
        matches!(self.places.row_at(self.caret.at), Some(Row::Commit(_)))
    }
}

/// What one terminal event means while the list is open.
///
/// The config menu's shape, and deliberately as narrow: four keys change meaning
/// and every other one reaches the map underneath, so a reader who knows the
/// letters keeps them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PositionsRoute {
    /// Move the caret by this many rows, negative for up.
    Move(isize),
    /// Stand where the caret is.
    Pick,
    /// Stand where the row this many rows down the drawn window is.
    Row(u16),
    /// Set the reading the `show` line chooses, or flip it at `None`.
    Reading(Option<Reading>),
    /// Put the list away and do nothing else with the event.
    Close,
    /// The list's own, and it means nothing: a press on its frame, a key's
    /// release.
    Inert,
    /// Not the list's to answer.
    Through,
}

/// Where `event` goes while the list is drawn over `over`.
///
/// A press outside it closes it, which is the gestures sheet's rule and the config
/// menu's: all three are overlays over cells that are already drawn, and none
/// holds anything a reader could lose by clicking away.
#[must_use]
pub fn positions_route(event: &Event, over: Option<Sheet>) -> PositionsRoute {
    match event {
        Event::Key(key) => key_route(key, over.is_some()),
        Event::Mouse(mouse) => mouse_route(mouse, over),
        _ => PositionsRoute::Through,
    }
}

/// The four keys the mode owns, and everything else passing through.
///
/// `drawn` is what makes this a mode rather than a state, for the config menu's
/// reason: a pane too short for the box keeps the request, and a request that is
/// not on screen may not take the arrows, or a reader presses `B`, sees nothing,
/// and loses scrolling with no way to know why. `Esc` closes either way, so the
/// state cannot be stuck.
fn key_route(key: &KeyEvent, drawn: bool) -> PositionsRoute {
    if key.kind == KeyEventKind::Release {
        return PositionsRoute::Inert;
    }
    // Shift-arrows scroll the pinned list, and that keeps working: the mode owns
    // the bare arrows and not the modified ones.
    if key
        .modifiers
        .intersects(KeyModifiers::SHIFT | KeyModifiers::CONTROL)
    {
        return PositionsRoute::Through;
    }
    match key.code {
        KeyCode::Esc => PositionsRoute::Close,
        _ if !drawn => PositionsRoute::Through,
        KeyCode::Down => PositionsRoute::Move(1),
        KeyCode::Up => PositionsRoute::Move(-1),
        // The menu's pair, for the menu's reason: `Space` chooses a list row in
        // every toolkit there is, and `Enter` is universal for the same act.
        KeyCode::Char(' ') | KeyCode::Enter => PositionsRoute::Pick,
        KeyCode::Tab => PositionsRoute::Reading(None),
        // `j` and `k` are not the caret's. They scroll the diff behind the list,
        // which is what every other letter does, and taking them would make the
        // mode wider than its own edge says it is.
        _ => PositionsRoute::Through,
    }
}

/// A press inside the box is the box's; anywhere else closes it.
fn mouse_route(mouse: &MouseEvent, over: Option<Sheet>) -> PositionsRoute {
    let Some(over) = over else {
        return PositionsRoute::Through;
    };
    let inside = over.covers(mouse.column, mouse.row);
    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) if inside => {
            if (mouse.column, mouse.row) == over.close {
                return PositionsRoute::Close;
            }
            // The `show` line's two readings, `since` first.
            if let Some(crate::input::StripHit::Tab(tab)) = over.strip.hit(mouse.column, mouse.row)
            {
                let reading = if tab == 0 {
                    Reading::Since
                } else {
                    Reading::Only
                };
                return PositionsRoute::Reading(Some(reading));
            }
            over.row_at(mouse.row)
                .map_or(PositionsRoute::Inert, PositionsRoute::Row)
        }
        MouseEventKind::Down(_) if !inside => PositionsRoute::Close,
        MouseEventKind::ScrollDown if inside => PositionsRoute::Move(1),
        MouseEventKind::ScrollUp if inside => PositionsRoute::Move(-1),
        // Outside the box the wheel scrolls the diff behind.
        _ => PositionsRoute::Through,
    }
}
