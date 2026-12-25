//! The file list's own rows: which entry each one draws, and where the window over them starts.

use vigia_core::{Frame, History, Origin, Result};

use super::blocks::entry_of;
use super::heat::{heat_of, notes_of};
use super::notes::{Pinned, notes_at};
use super::{FileEntry, View};

/// One row of the pinned list's window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListRow {
    /// A run's separator: `──  staged  2 ─────`.
    Group {
        /// Which run begins here.
        origin: Origin,
        /// How many files that run holds in total, not how many are visible.
        count: usize,
    },
    /// A changed file.
    File(Box<FileEntry>),
}

impl ListRow {
    /// The file this row draws, or `None` for a run separator.
    pub fn entry(&self) -> Option<&FileEntry> {
        match self {
            Self::File(entry) => Some(entry),
            Self::Group { .. } => None,
        }
    }
}

impl From<FileEntry> for ListRow {
    fn from(entry: FileEntry) -> Self {
        Self::File(Box::new(entry))
    }
}

/// One row of the plan, before any file has been diffed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// A run's separator.
    Group {
        /// Which run begins here.
        origin: Origin,
        /// How many files that run holds in total.
        count: usize,
    },
    /// The file at this index in `Frame::files`.
    File(usize),
}

/// The rows the pinned list draws for a window of `rows` starting at file `top`.
pub fn list_plan(files: &[vigia_core::FileChange], top: usize, rows: usize) -> Vec<Slot> {
    plan_with(files, Runs::of(files), top, rows)
}

/// Rows the pinned list wants, which is its files plus its separators.
pub fn list_rows_wanted(files: &[vigia_core::FileChange]) -> usize {
    let runs = Runs::of(files);
    files.len() + runs.separators()
}

/// How many files each run holds, counted once.
#[derive(Debug, Clone, Copy)]
pub(super) struct Runs {
    unstaged: usize,
    staged: usize,
}

impl Runs {
    /// Counted by scanning, because a slice does not carry the boundary.
    fn of(files: &[vigia_core::FileChange]) -> Self {
        let staged = files
            .iter()
            .filter(|change| change.origin == Origin::Staged)
            .count();
        Self {
            unstaged: files.len() - staged,
            staged,
        }
    }

    /// The runs, from the boundary [`vigia_core::Frame::advance`] recorded.
    pub(super) fn at(files: &[vigia_core::FileChange], staged_at: usize) -> Self {
        Self {
            unstaged: staged_at,
            staged: files.len() - staged_at,
        }
    }

    /// Whether the list draws run separators at all.
    pub(super) fn grouped(self) -> bool {
        self.staged > 0
    }

    /// How many separators a grouped list draws: one per run that has files.
    fn separators(self) -> usize {
        if !self.grouped() {
            return 0;
        }
        usize::from(self.unstaged > 0) + usize::from(self.staged > 0)
    }

    fn count(self, origin: Origin) -> usize {
        match origin {
            Origin::Unstaged => self.unstaged,
            Origin::Staged => self.staged,
        }
    }
}

/// [`list_plan`], with the run counts already taken.
fn plan_with(files: &[vigia_core::FileChange], runs: Runs, top: usize, rows: usize) -> Vec<Slot> {
    let mut plan = Vec::with_capacity(rows);
    if rows == 0 || top >= files.len() {
        return plan;
    }
    let grouped = runs.grouped();

    let mut run: Option<Origin> = None;
    for (index, change) in files.iter().enumerate().skip(top) {
        if plan.len() == rows {
            break;
        }
        // A run's label is drawn before any of its files, without exception.
        if grouped && run != Some(change.origin) {
            if plan.len() == rows {
                break;
            }
            plan.push(Slot::Group {
                origin: change.origin,
                count: runs.count(change.origin),
            });
            run = Some(change.origin);
        }
        if plan.len() == rows {
            break;
        }
        plan.push(Slot::File(index));
    }
    plan
}

/// Whether a window of `rows` drawn rows starting at `top` draws `file`.
fn draws_file(
    files: &[vigia_core::FileChange],
    runs: Runs,
    top: usize,
    rows: usize,
    file: usize,
) -> bool {
    plan_with(files, runs, top, rows)
        .iter()
        .any(|slot| matches!(slot, Slot::File(at) if *at == file))
}

/// The smallest top a window of `rows` drawn rows can start at and still draw
/// `file`.
fn top_showing(files: &[vigia_core::FileChange], runs: Runs, file: usize, rows: usize) -> usize {
    if rows == 0 || files.is_empty() {
        return 0;
    }
    let file = file.min(files.len() - 1);
    let draws = |top: usize| draws_file(files, runs, top, rows, file);
    let floor = file.saturating_sub(rows);
    let mut best = file;
    for top in (floor..file).rev() {
        if !draws(top) {
            break;
        }
        best = top;
    }
    best
}

/// The last top a window of `rows` drawn rows can start at and still show the
/// last file, which is the tightest such top rather than the largest.
pub fn last_top(files: &[vigia_core::FileChange], rows: usize) -> usize {
    if files.is_empty() {
        return 0;
    }
    top_showing(files, Runs::of(files), files.len() - 1, rows)
}

/// The window a list following the diff should show, given where the diff is.
fn following_top(
    files: &[vigia_core::FileChange],
    from: usize,
    current: usize,
    rows: usize,
) -> usize {
    if files.is_empty() || rows == 0 {
        return 0;
    }
    let runs = Runs::of(files);
    if draws_file(files, runs, from, rows, current) {
        return from;
    }
    if current < from {
        // Off the top: the window starts on it.
        return current;
    }
    // Off the bottom: the smallest window that reaches it, so it lands on the
    // last row rather than the first and the rows above it stay on screen.
    top_showing(files, runs, current, rows)
}

/// The file a drawn list row addresses, or `None` for a separator.
pub fn file_at(
    files: &[vigia_core::FileChange],
    top: usize,
    rows: usize,
    row: usize,
) -> Option<usize> {
    match list_plan(files, top, rows).get(row) {
        Some(Slot::File(index)) => Some(*index),
        _ => None,
    }
}

impl View {
    /// How many files the pinned list is showing, which is not how many rows
    /// it drew.
    pub fn listed_files(&self) -> usize {
        self.list.iter().filter_map(ListRow::entry).count()
    }

    /// Fill the pinned file list, and resolve where it starts.
    pub(super) fn take_list(
        &mut self,
        frame: &mut Frame,
        history: Option<&History>,
        rows: usize,
        follows: bool,
        drawn: &[(usize, FileEntry)],
        pinned: &Pinned<'_>,
    ) -> Result<()> {
        // A pane with no region resolved nothing, so it says nothing.
        if rows == 0 {
            return Ok(());
        }
        // No `files == 0` branch: `View::collect` returns before this on an empty
        // worktree, and a second guard here was unreachable.

        // Always pulled back so the last file can rest on the bottom row rather than
        // leaving blanks a reader would read as "no more files". That is validity, and
        // holds however the window got there.
        let ceiling = last_top(frame.files(), rows);
        // A screenful in files, taken from the ceiling so the bar's travel is the
        // drag's travel. See [`View::list_span`].
        self.list_span = self.files - ceiling;
        let mut top = self.list_top.min(ceiling);
        if follows {
            // And snapped onto the current file, but only when the window is the diff's
            // to move.
            top = following_top(frame.files(), top, self.top.file, rows).min(ceiling);
        }
        self.list_top = top;

        for slot in list_plan(frame.files(), top, rows) {
            let index = match slot {
                Slot::Group { origin, count } => {
                    self.list.push(ListRow::Group { origin, count });
                    continue;
                }
                Slot::File(index) => index,
            };
            self.read += 1;
            // Searched from the back.
            match drawn.iter().rev().find(|(at, _)| *at == index) {
                Some((_, entry)) => self.list.push(ListRow::from(entry.clone())),
                None => {
                    let (change, diff, heat) = frame.row_diff_with(index, heat_of)?;
                    self.note_stale(diff, change.origin);
                    let notes = notes_of(diff, &notes_at(change, index, pinned));
                    let entry = entry_of(&change.kind, change.origin, diff, history, notes, heat);
                    self.list.push(ListRow::from(entry));
                }
            }
        }
        Ok(())
    }
}
