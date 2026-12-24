//! The header: where you are, what is watched, and what a frame cost.

use std::time::Duration;

use ratatui::layout::Rect;
use ratatui::style::Style;
use vigia_core::{Churn, Reading};

use super::layout::{flush_right, inset_of, text_within};
use super::list::COUNT_CELL;
use super::marks::{Marks, drift_marks};
use super::notes::{NoteCount, count_cell};
use super::scrollbar::planning_width;
use super::text::{fitting_at, width_of, worktree_name};
use super::{Chrome, Mode, OPENED, OPENS, Painter};
use crate::input::{Hovered, Token};
use crate::theme::Theme;
use crate::view::View;

/// Columns the frame time's number gets, whatever it says.
const FRAME_NUMBER: usize = 5;

/// What follows the number, so a bare duration is not left saying what it timed.
const FRAME_LABEL: &str = " frame";

/// What a frame time occupies once it is drawn at all.
const FRAME_CELL: usize = FRAME_NUMBER + FRAME_LABEL.len();

/// Columns the memory readout gets, whatever it says.
const MEMORY_CELL: usize = 6;

/// What separates two facts drawn beside each other on the status bar.
pub(super) const CELL_GAP: &str = "  ";

/// Shown on the footer while the viewport is moving itself.
const FOLLOWING: &str = "follow ▶";

/// The marker inside [`FOLLOWING`], which is drawn green where the word beside
/// it stays dim.
const FOLLOW_MARK: char = '▶';

/// What stands where the run's total goes until every file is counted. As wide as
/// `watching`, so neither moves the left side.
const COUNTING: &str = "counting";

/// Columns between the notes' count and what follows it.
const TRAY_GAP: usize = 3;

/// What joins two facts drawn on one line.
pub(super) const FACT_SEPARATOR: &str = " · ";

/// What the body says when there is no diff at all.
const NOTHING_CHANGED: &str = "no unstaged changes";

/// The same, for a pane showing both runs.
const NOTHING_ANYWHERE: &str = "no staged or unstaged changes";

/// The same, for a pane standing at one commit that changed nothing.
const NOTHING_IN_THE_COMMIT: &str = "nothing in this commit";

/// The header's pulse, as drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Beat {
    /// One glyph a cell, oldest first.
    pub cells: String,
    /// Whether something was written recently enough to draw it bright.
    pub hot: bool,
}

/// `N/M`, or nothing at all when there is no diff to be positioned within.
pub(super) fn position_of(file: usize, files: usize) -> String {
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
pub(super) fn state_rungs(following: bool, position: &str, notes: NoteCount) -> Vec<String> {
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
pub(super) fn position_rungs(following: bool, position: &str) -> Vec<String> {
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
pub(super) fn diagnostic_rungs(frame: Option<Duration>, memory: Option<u64>) -> Vec<String> {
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
/// [`regions`](super::layout::regions) reaches that answer with no theme: ink never changes a width, and a
/// derivation believing otherwise is how the token's cells stop being a click's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Right {
    /// The mode word.
    Word,
    /// That the total is still being counted.
    Counting,
    /// The place kept for a total that comes at once.
    Nothing,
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
        if view.counting && !view.brief {
            return Self::Counting;
        }
        if view.counting && view.held.is_none() {
            return Self::Nothing;
        }
        let Some(Churn { added, removed, .. }) = view
            .drawn_churn()
            .filter(|run| run.added > 0 || run.removed > 0)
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
            Self::Counting | Self::Nothing => width_of(COUNTING),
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
            Self::Nothing => vec![(" ".repeat(width_of(COUNTING)), theme.chrome_dim)],
            Self::Counting => vec![(COUNTING.to_owned(), theme.chrome_dim)],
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
pub(super) fn total_cells(added: u32, removed: u32) -> [String; 3] {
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
pub(super) fn hidden_of(view: &View, chrome: &Chrome) -> usize {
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

/// One spelling of the header's left-hand side, and the columns its parts start at.
pub(super) struct Rung {
    text: String,
    token: Option<usize>,
    marks: Option<usize>,
}

/// Which of `rungs` is drawn in `room` columns.
fn drawn_rung(rungs: &[Rung], room: usize) -> usize {
    fitting_at(rungs.len(), |at| width_of(&rungs[at].text), room)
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
/// needs [`widest_fitting_or_last`](super::text::widest_fitting_or_last) rather than [`widest_fitting`](super::text::widest_fitting). A worktree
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
pub(super) fn header_left(
    area: Rect,
    chrome: &Chrome,
    view: &View,
    margins: (u16, u16),
) -> Vec<Rung> {
    // With no notes its entry takes only what this leaves.
    let tray = chrome.tray.total > 0 && tray_of(area, chrome, view, margins).is_some();
    let (worktree, branch, position) = (
        chrome.worktree.as_str(),
        chrome.branch.as_deref(),
        chrome.position.as_str(),
    );
    let (files, staged) = (view.files, chrome.staged);
    let binary = view.drawn_churn().map_or(0, |run| run.binary);
    let hidden = hidden_of(view, chrome);
    let facts = facts_of(files, binary, hidden, staged);
    let mut rungs = Vec::with_capacity(facts.len() + 2);

    // The branch is drawn always, rather than on the empty state alone.
    let named = branch.map(str::trim).filter(|branch| !branch.is_empty());
    // Narrowing drops the marks after the facts and before the branch.
    let drifted = marked_branch(chrome);
    let marks_width = marks_of(chrome).map_or(0, |marks| width_of(&marks.text()));
    let widest = drifted.as_deref().or(named);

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
        let widths = lead.iter().map(|fact| width_of(fact));
        let end: usize = widths.map(|width| width + width_of(FACT_SEPARATOR)).sum();
        let token = standing.filter(|token| !token.is_empty()).map(|_| end);
        // The branch ends the lead, and its marks end the branch.
        let marks = (branch.is_some() && branch == drifted.as_deref())
            .then(|| end - width_of(FACT_SEPARATOR) - marks_width);
        let text = lead
            .into_iter()
            .chain(standing)
            .chain(kept.iter().copied())
            .filter(|fact| !fact.is_empty())
            .collect::<Vec<_>>()
            .join(FACT_SEPARATOR);
        Rung { text, token, marks }
    };

    // The chevron travels with the word, because the thing a click opens is the
    // token and not the two columns after it, and a rung that kept one without the
    // other would offer half a target.
    let token = token_of(chrome);
    // `current` names the pane a reader already has, so the token drops first; say
    // anything else and it outlives every fact on this side, the branch included:
    // a pane that stops naming where it stands reads exactly like the live one.
    let standing = Some(token.as_str());
    if position == vigia_core::Standing::CURRENT {
        // One rung with it, then today's whole ladder without it. Pushed with no
        // fact to qualify too: a tree with nothing in it is still standing somewhere.
        rungs.push(rung(&kept, widest, standing));
        // Beside the notes' count the facts give way before the token does, so
        // the count never costs a reader the place they stand.
        if tray {
            for end in (0..kept.len()).rev() {
                rungs.push(rung(&kept[..end], widest, standing));
            }
        }
        for end in (1..=kept.len()).rev() {
            rungs.push(rung(&kept[..end], widest, None));
        }
        if drifted.is_some() {
            rungs.push(rung(&[], widest, None));
        }
        if named.is_some() {
            rungs.push(rung(&[], named, None));
        }
    } else {
        for end in (1..=kept.len()).rev() {
            rungs.push(rung(&kept[..end], widest, standing));
        }
        if drifted.is_some() {
            rungs.push(rung(&[], widest, standing));
        }
        rungs.push(rung(&[], named, standing));
        if named.is_some() {
            rungs.push(rung(&[], None, standing));
        }
    }
    let bare = |text: &str| Rung {
        text: text.to_owned(),
        token: None,
        marks: None,
    };
    if let Some(marked) = &marked {
        rungs.push(bare(marked));
    }
    rungs.push(bare(name.unwrap_or_default()));
    // The pulse drops first, ahead of every fact: its rung is the widest.
    if let (Some(name), Some(marked)) = (name, &marked)
        && let Some(pulsed) = name_text(chrome, name, true)
        && let Some(first) = rungs.first()
        && let Some(rest) = first.text.strip_prefix(marked.as_str())
    {
        let shift = width_of(&pulsed) - width_of(marked);
        let rung = Rung {
            text: format!("{pulsed}{rest}"),
            token: first.token.map(|at| at + shift),
            marks: first.marks.map(|at| at + shift),
        };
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

/// The marks beside the branch on screen, or `None` where nothing is drawn. A
/// count taken on another branch draws none: a checkout moves the name first.
fn marks_of(chrome: &Chrome) -> Option<Marks> {
    let drift = chrome.drift.as_ref();
    drift
        .filter(|drift| drift.is_on(chrome.branch.as_deref()))
        .and_then(drift_marks)
}

/// The branch with its marks, or `None` where it has none.
fn marked_branch(chrome: &Chrome) -> Option<String> {
    let branch = chrome.branch.as_deref().map(str::trim)?;
    marks_of(chrome).map(|marks| format!("{branch} {}", marks.text()))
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
pub(super) fn name_token(
    area: Rect,
    chrome: &Chrome,
    view: &View,
    margins: (u16, u16),
    rungs: &[Rung],
    notched: bool,
) -> Option<Token> {
    if area.width == 0 || area.height == 0 {
        return None;
    }
    let (text, room) = left_room(area, chrome, view, margins);
    let at = drawn_rung(rungs, room);
    let token = name_text(chrome, &worktree_name(&chrome.worktree), at == 0)?;
    rungs[at].text.starts_with(&token).then_some(())?;
    // The notch's right corner takes the separator after the token, so a rung
    // with nothing after it has no notch.
    let after = &rungs[at].text[token.len()..];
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
    rungs: &[Rung],
) -> Option<u16> {
    let name = worktree_name(&chrome.worktree);
    let pulsed = name_text(chrome, &name, true)?;
    let (text, left) = left_room(area, chrome, view, margins);
    // The pulse rides only the widest rung, which header_left puts first, and only
    // when a name led it there.
    let at = drawn_rung(rungs, left);
    let carried = rungs
        .first()
        .is_some_and(|rung| rung.text.starts_with(&pulsed));
    (at == 0 && carried).then(|| text.x + u16::try_from(width_of(&name)).unwrap_or(u16::MAX) + 1)
}

/// The header's text area, and the columns its right side leaves the ladder: the
/// two steps the painter takes, laid out right side first.
fn left_room(area: Rect, chrome: &Chrome, view: &View, margins: (u16, u16)) -> (Rect, usize) {
    let header = Rect { height: 1, ..area };
    let text = text_within(header, margins);
    let edge = counts_edge(area.width, margins.1);
    let right = Right::of(view, chrome, usize::from(text.width), edge).width(chrome, edge)
        + tray_of(area, chrome, view, margins).map_or(0, |tray| width_of(&tray) + TRAY_GAP);
    (text, room_beside(text, right))
}

/// The columns of `text` left of a right side `right` wide.
fn room_beside(text: Rect, right: usize) -> usize {
    let taken = flush_right(text, right).map_or(0, |_| right + 1);
    usize::from(text.width).saturating_sub(taken)
}

/// The notes' count as the header draws it: whole, then short, then not at all.
/// It takes only what the name, the branch, its marks, the position and the right side
/// leave. With no notes its place says `notes`, in columns nothing else would use.
fn tray_of(area: Rect, chrome: &Chrome, view: &View, margins: (u16, u16)) -> Option<String> {
    let words = chrome.tray.words()?;
    let text = text_within(Rect { height: 1, ..area }, margins);
    let room = usize::from(text.width);
    let edge = counts_edge(area.width, margins.1);
    let right = Right::of(view, chrome, room, edge).width(chrome, edge);
    let name = worktree_name(&chrome.worktree);
    let name = name_text(chrome, &name, false).unwrap_or(name);
    let marked = marked_branch(chrome);
    let branch = chrome.branch.as_deref().map_or("", str::trim);
    let branch = marked.as_deref().unwrap_or(branch);
    let token = token_of(chrome);
    let joined = |facts: &[&str]| {
        let widths = facts.iter().map(|fact| width_of(fact));
        let drawn: Vec<usize> = widths.filter(|width| *width > 0).collect();
        drawn.iter().sum::<usize>() + width_of(FACT_SEPARATOR) * drawn.len().saturating_sub(1)
    };
    let mark = if chrome.notes_list.is_some() {
        OPENED
    } else {
        OPENS
    };
    let [whole, short] = words.map(|word| format!("{word} {mark}"));
    let fits = |left: usize, word: &str| left + 1 + width_of(word) + TRAY_GAP + right <= room;
    if chrome.tray.total == 0 {
        let rungs = header_left(area, chrome, view, margins);
        let drawn = rungs.get(drawn_rung(&rungs, room_beside(text, right)))?;
        return fits(width_of(&drawn.text), &whole).then_some(whole);
    }
    let placed = joined(&[&name, branch, &token]);
    if let Some(word) = [&whole, &short].into_iter().find(|word| fits(placed, word)) {
        return Some(word.clone());
    }
    // `current` goes before the facts do, so on a pane that draws no position
    // anyway the count costs it nothing.
    let facts = facts_of(
        view.files,
        view.drawn_churn().map_or(0, |run| run.binary),
        hidden_of(view, chrome),
        chrome.staged,
    );
    let all = joined(&[&name, branch, &token, &facts.join(FACT_SEPARATOR)]);
    let unplaced = chrome.position == vigia_core::Standing::CURRENT && all + 1 + right > room;
    (unplaced && fits(joined(&[&name, branch]), &short)).then_some(short)
}

/// Where the notes' count lands, for the pointer and for the list's notch.
pub(super) fn tray_token(
    area: Rect,
    chrome: &Chrome,
    view: &View,
    margins: (u16, u16),
) -> Option<Token> {
    if area.width == 0 || area.height == 0 {
        return None;
    }
    let width = u16::try_from(width_of(&tray_of(area, chrome, view, margins)?)).ok()?;
    let text = text_within(Rect { height: 1, ..area }, margins);
    let edge = counts_edge(area.width, margins.1);
    let right = Right::of(view, chrome, usize::from(text.width), edge).width(chrome, edge);
    let after = u16::try_from(right + TRAY_GAP).ok()? + width;
    Some(Token {
        left: (text.x + text.width).checked_sub(after)?,
        row: text.y,
        width,
    })
}

/// Where the header's position token lands, or `None` on a rung that dropped it. **The
/// one derivation**: the painter marks these cells and [`regions`](super::layout::regions) tells the pointer
/// about them, and two answers would disagree in silence, invisibly at eighty columns.
pub(super) fn position_token(
    area: Rect,
    chrome: &Chrome,
    view: &View,
    margins: (u16, u16),
) -> Option<Token> {
    token_in(
        area,
        chrome,
        view,
        margins,
        &header_left(area, chrome, view, margins),
    )
}

/// The same, for a caller holding the ladder already. The painter is one: letting it
/// rebuild the ladder to find the token put a third build on every hovered frame.
fn token_in(
    area: Rect,
    chrome: &Chrome,
    view: &View,
    margins: (u16, u16),
    rungs: &[Rung],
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
/// [`widest_fitting_or_last`](super::text::widest_fitting_or_last) cannot hand back: two rungs can spell the same thing and
/// only one carries the offset that applies.
fn chosen_rung(rungs: &[Rung], room: usize) -> Option<(&str, usize)> {
    let at = drawn_rung(rungs, room);
    let Rung { text, token, .. } = rungs.get(at)?;
    Some((text.as_str(), (*token)?))
}

/// The one body line a worktree with no changes gets: which comparison found
/// nothing, then where the rest of the work went.
///
/// A pattern that ate every change owns the first clause, because at a width
/// that drops the header's count this row is the only thing left on screen.
pub(super) fn empty_state_with(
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

impl Painter<'_> {
    pub(super) fn header(&mut self, area: Rect, view: &View, chrome: &Chrome) {
        // The worktree name leads the left, which is the one place the layout departs
        // from `assets/preview.svg` on purpose: a title bar reading `vigia` spends six
        // of forty columns telling the reader which program they started, and what they
        // cannot tell by looking is which *tree*.
        let edge = counts_edge(area.width, self.trailing);
        let mut owned = Right::of(view, chrome, self.text_area(area).width as usize, edge)
            .parts(chrome, self.theme, edge);
        if let Some(tray) = tray_of(area, chrome, view, (self.inset, self.trailing)) {
            let ink = if chrome.notes_list.is_none() && self.hovered == Some(Hovered::Tray) {
                self.theme.path_hover
            } else if chrome.tray.held > 0 {
                self.theme.note_ink("to send")
            } else if chrome.tray.total == 0 {
                self.theme.chrome_dim
            } else {
                self.theme.chrome
            };
            owned.insert(0, (tray, ink));
            owned.insert(1, (" ".repeat(TRAY_GAP), self.theme.chrome_dim));
        }
        let right: Vec<(&str, Style)> = owned
            .iter()
            .map(|(text, ink)| (text.as_str(), *ink))
            .collect();
        // One style across both facts on the left, and that is a ruling. Drawing the
        // count in the mode word's dim grey gives one clause two weights, telling the
        // reader in colour that these are separate claims.
        let rungs = header_left(area, chrome, view, (self.inset, self.trailing));
        let texts: Vec<&str> = rungs.iter().map(|rung| rung.text.as_str()).collect();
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
        if let Some(marks) = marks_of(chrome) {
            let (text, room) = left_room(area, chrome, view, (self.inset, self.trailing));
            let drawn = drawn_rung(&rungs, room);
            if let Some(at) = rungs[drawn].marks {
                let mut x = text.x.saturating_add(at as u16);
                for (half, ink) in marks.parts(self.theme) {
                    let width = width_of(half);
                    self.put(x, area.y, half, width, ink);
                    x = x.saturating_add(width as u16);
                }
            }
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

    /// Give the footer's right-hand side the three colours the picture draws.
    pub(super) fn tint_readouts(&mut self, row: Rect, at: u16, readouts: usize) {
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
}
