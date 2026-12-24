//! The box a press on a content row's gutter opens, what Enter and Esc do with
//! it, and what the pane keeps of the store between wakes (spec §11.2
//! B21).

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{
    Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};
use ratatui::layout::{Position, Rect};
use ratatui::style::Style;
use ratatui_textarea::{CursorMove, Input, TextArea};
use tachyonfx::Effect;
use tachyonfx::pattern::AnyPattern;
use vigia_core::{CONTEXT, Holder, Listing, Note, Origin, Result, Status, Store};

use crate::input::{Regions, settled};
use crate::motion::{self, BOX_ARRIVING, LEAVING, RESOLVE_ARRIVING, RESOLVED_DEPARTURE, Timed};
use crate::render::NoteCells;
use crate::theme::{self, Theme};
use crate::view::{Anchor, View};

/// The row of `view` a press on a content row's gutter landed on, or `None` for
/// any other event: `regions` says the pointer is on the gutter, and `view` says
/// whether that row is a line. A press this answers is a note and never a
/// selection, which is B20 and B21 sharing no cell.
#[must_use]
pub fn press_at(view: &View, regions: Regions, event: &Event) -> Option<usize> {
    let (column, row) = pressed(event)?;
    let row = regions.gutter_at(column, row)?;
    let offset = usize::from(row.saturating_sub(regions.diff.top));
    view.anchor_at(offset).map(|_| offset)
}

/// The cell a left button went down on, or `None` for any other event. Both of
/// B21's gestures begin here, and neither answers a move or a release.
fn pressed(event: &Event) -> Option<(u16, u16)> {
    match event {
        Event::Mouse(mouse) if mouse.kind == MouseEventKind::Down(MouseButton::Left) => {
            Some((mouse.column, mouse.row))
        }
        _ => None,
    }
}

/// The note a press on a note's left side landed on, by id, or `None` for any
/// other event: `regions` says the pointer is in the column a note draws that
/// side in, and `view` says whether the row is one of a note's own. A press this
/// answers takes the note back and never begins a selection, which is B20 and
/// B21 sharing no cell for the second time.
#[must_use]
pub fn edge_at(view: &View, regions: Regions, event: &Event) -> Option<String> {
    let (column, row) = pressed(event)?;
    let row = regions.note_edge_at(column, row)?;
    let offset = usize::from(row.saturating_sub(regions.diff.top));
    view.note_at(offset).map(str::to_owned)
}

/// Whether the pane leaves a content row room for the box between its two
/// sides. A mode the reader cannot see is one they cannot leave on purpose, so
/// a press on a pane this narrow opens nothing rather than taking the keys
/// while nothing on screen says where they are going.
#[must_use]
pub fn has_room(regions: Regions) -> bool {
    let (_, gutter) = regions.diff.gutter;
    usize::from(regions.diff.text.saturating_sub(gutter)) > crate::view::BOX_FRAME
}

/// A drag from a gutter under way: the line it was pressed on, and the screen
/// row the pointer has moved to. Held by the line rather than its row, because
/// the agent can write while the button is down and move every row under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteDrag {
    press: Anchor,
    /// The lines of its side that were on screen with it, by number.
    around: HashMap<u32, String>,
    /// How many lines of its side had its text, once counted.
    twins: Option<usize>,
    /// The screen row it was pressed on.
    row: u16,
    /// `None` until the pointer leaves that row, so a click stays on its line
    /// wherever a repaint puts it.
    head: Option<u16>,
}

impl NoteDrag {
    /// The line it was pressed on.
    #[must_use]
    pub const fn press(&self) -> &Anchor {
        &self.press
    }

    /// The number the pressed line has among `rows`, each a number and a text on
    /// its side, in order. Of several with its text it is the one with at least
    /// two of the lines around it that it was pressed among, and the most of
    /// them, then the nearest. Without one, it is the line still at its number,
    /// and another only where no line with its text came or went.
    #[must_use]
    pub fn line_in(&self, rows: &[(u32, &str)]) -> Option<u32> {
        let number = self.press.line;
        let kept = |index: usize| {
            let at = rows[index].0;
            let same = |by: &isize| {
                let (was, now) = (
                    number.checked_add_signed(*by as i32),
                    index.checked_add_signed(*by),
                );
                let was = was.and_then(|was| self.around.get(&was));
                let now = now.and_then(|now| rows.get(now));
                now.zip(was).is_some_and(|((line, now), was)| {
                    at.checked_add_signed(*by as i32) == Some(*line) && now == was
                })
            };
            let below = (1..=BESIDE).take_while(same).count();
            below + (1..=BESIDE).map(|by| -by).take_while(same).count()
        };
        let same = twins_in(rows, &self.press.text);
        let (mut twins, mut best, mut own) = (0, None, false);
        for index in same {
            let at = rows[index].0;
            twins += 1;
            own |= at == number;
            best = best.max(Some((kept(index), Reverse(at.abs_diff(number)), at)));
        }
        let (kept, _, at) = best?;
        if kept >= SURE {
            Some(at)
        } else if own {
            Some(number)
        } else {
            (self.twins.unwrap_or(1) == twins).then_some(at)
        }
    }

    /// The drag with how many of `rows` have its line's text.
    #[must_use]
    pub fn counted_in(mut self, rows: &[(u32, &str)]) -> Self {
        self.twins = Some(twins_in(rows, &self.press.text).count());
        self
    }

    /// Whether [`Self::counted_in`] was asked.
    #[must_use]
    pub const fn is_counted(&self) -> bool {
        self.twins.is_some()
    }

    /// The same drag from `line` of `path`, where the pressed line stands now.
    #[must_use]
    pub fn standing_at(mut self, path: &str, line: u32) -> Self {
        path.clone_into(&mut self.press.path);
        self.press.line = line;
        self
    }

    /// Whether the pointer has not left the row it was pressed on.
    #[must_use]
    pub const fn is_click(&self) -> bool {
        self.head.is_none()
    }

    /// Whether `view` draws the pressed line at its own number, not only one
    /// with the same text.
    #[must_use]
    pub fn is_drawn(&self, view: &View) -> bool {
        view.offset_of(&self.press)
            .and_then(|at| view.anchor_at(at))
            .is_some_and(|at| at.line == self.press.line)
    }

    /// The rows of `view` it covers, as offsets from the diff's `top`: from the
    /// pressed line, wherever it stands now, to the pointer, inside that line's
    /// hunk. `None` once the pressed line is off this screen.
    #[must_use]
    pub fn offsets(&self, view: &View, top: u16) -> Option<(usize, usize)> {
        let at = view.offset_of(&self.press)?;
        let Some(head) = self.head else {
            return Some((at, at));
        };
        let (first, last) = view.hunk_rows(at).unwrap_or((at, at));
        let head = usize::from(head.saturating_sub(top)).clamp(first, last);
        Some((at.min(head), at.max(head)))
    }

    /// The same rows as screen rows, for the wash.
    #[must_use]
    pub fn rows(&self, view: &View, top: u16) -> Option<(u16, u16)> {
        let (from, to) = self.offsets(view, top)?;
        let row = |offset: usize| top.saturating_add(u16::try_from(offset).unwrap_or(u16::MAX));
        Some((row(from), row(to)))
    }
}

/// How many of the lines around a pressed line have to stand around another with
/// its text for the two to be the same line.
const SURE: usize = 2;

/// How many lines on each side of a line are compared for that.
const BESIDE: isize = 8;

/// The places in `rows` of the lines with `text`.
fn twins_in<'r>(rows: &'r [(u32, &str)], text: &'r str) -> impl Iterator<Item = usize> + 'r {
    let same = move |(at, (_, it)): (usize, &(u32, &str))| (*it == text).then_some(at);
    rows.iter().enumerate().filter_map(same)
}

/// The lines of `view` in `press`'s file and run and on its side, by number.
fn beside(view: &View, press: &Anchor) -> HashMap<u32, String> {
    (0..view.rows.len())
        .filter_map(|offset| view.anchor_at(offset))
        .filter(|at| (&at.path, at.origin, at.side) == (&press.path, press.origin, press.side))
        .map(|at| (at.line, at.text))
        .collect()
}

/// The drag from a gutter this event leaves standing, and the one it ended,
/// from what was standing before it. A press on a content row's gutter begins
/// one and the button coming up ends it; motion with no button, a lost focus
/// or a press elsewhere drop it, since each means the release will not come.
#[must_use]
pub fn drag_after(
    view: &View,
    regions: Regions,
    event: &Event,
    was: Option<NoteDrag>,
) -> (Option<NoteDrag>, Option<NoteDrag>) {
    let Event::Mouse(mouse) = event else {
        return (was.filter(|_| !matches!(event, Event::FocusLost)), None);
    };
    match (mouse.kind, was) {
        (MouseEventKind::Moved, Some(_)) => (None, None),
        (MouseEventKind::Down(MouseButton::Left), _) => {
            let press = press_at(view, regions, event).and_then(|offset| view.anchor_at(offset));
            (
                press.map(|press| NoteDrag {
                    around: beside(view, &press),
                    twins: None,
                    press,
                    row: mouse.row,
                    head: None,
                }),
                None,
            )
        }
        (MouseEventKind::Drag(MouseButton::Left), Some(drag)) => (
            Some(NoteDrag {
                head: (drag.head.is_some() || mouse.row != drag.row).then_some(mouse.row),
                ..drag
            }),
            None,
        ),
        (MouseEventKind::Up(_), Some(drag)) => (None, Some(drag)),
        (_, was) => (was, None),
    }
}

/// The anchor a drag over rows `from..=to` opens the box on, and the open note
/// hanging under its last line, which a one-row press reopens with its range.
#[must_use]
pub fn opening(
    view: &View,
    from: usize,
    to: usize,
    notes: &[Note],
) -> Option<(Anchor, Option<Note>)> {
    let (last, mut anchor) = view.anchor_over(from, to)?;
    let existing = view
        .marked_at(last)
        .into_iter()
        .find_map(|id| {
            notes
                .iter()
                .find(|note| note.id == id && note.status != Status::Resolved)
        })
        .cloned();
    if anchor.first.is_none()
        && let Some(note) = &existing
    {
        anchor.first.clone_from(&note.first);
    }
    Some((anchor, existing))
}

/// What a paste puts in the box: a carriage return is a line break, as terminals
/// paste one, and escape sequences and other control characters are dropped.
fn pasted_text(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut kept = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.peek() == Some(&'[') {
            // A CSI sequence ends on its first byte from `@` to `~`.
            chars.next();
            for end in chars.by_ref() {
                if ('@'..='~').contains(&end) {
                    break;
                }
            }
        } else if c == '\n' || c == '\t' || !c.is_control() {
            kept.push(c);
        }
    }
    kept
}

/// The box the reader types a note into, open under one line of the diff. It
/// owns the keys while the reader's hand is in it, and its rows stay drawn a
/// moment after Esc while they leave.
#[derive(Debug, Clone)]
pub struct NoteBox {
    anchor: Anchor,
    /// The note the box reopened, when it is over one.
    over: Option<String>,
    editor: TextArea<'static>,
    /// When its rows are dropped, once Esc has sent it away.
    leaving: Option<Instant>,
    /// The id a new note gets, the same on every Enter, so trying again after a
    /// failure cannot leave two.
    id: String,
    /// The agents it can be sent to, in the order Tab takes them.
    targets: Vec<Recipient>,
    /// The one the note goes to.
    aimed: usize,
    /// Whether that one was not listed here when the agents were last read.
    away: bool,
    /// The id of one that works in another worktree.
    elsewhere: Option<String>,
    /// The id of the one chosen in the notes list before the box opened.
    chosen: Option<String>,
    /// One was taken out because it ended, so the one it is aimed at is named.
    dropped: bool,
    /// The agents that have ended, as of that read.
    ended: HashSet<String>,
    /// Whether Enter keeps the note to send later.
    keeps: bool,
    /// Whether the agents were read since it opened.
    read: bool,
}

/// What Enter does with the note in the box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Enter {
    /// Sends it.
    Sends,
    /// Keeps it to send later.
    Keeps,
    /// Saves it, with no agent there to take it.
    Saves,
}

/// A session a note can be sent to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recipient {
    /// Its session id.
    pub id: String,
    /// What the worktree menu calls it.
    pub label: String,
}

impl From<&Holder> for Recipient {
    fn from(holder: &Holder) -> Self {
        Self {
            id: holder.session.clone(),
            label: holder.name.clone(),
        }
    }
}

impl Recipient {
    fn holder(&self) -> Holder {
        Holder {
            session: self.id.clone(),
            name: self.label.clone(),
        }
    }
}

/// The box as the walk places it: an anchor in a note's shape, so it resolves
/// against the diff by the note's own rules, and the text the rows draw.
pub struct Standing<'b> {
    /// The anchor, with nothing written in it.
    pub note: Note,
    /// The run the reader pressed in, which a note has no field for: the store
    /// holds one placement and this holds a gesture.
    pub origin: Origin,
    /// The note the box is open over, whose rows the box stands in for.
    pub over: Option<&'b str>,
    /// The reader's text, one entry per line the editor holds.
    pub lines: &'b [String],
    /// The editor's cursor, as a line and a character within it.
    pub cursor: (usize, usize),
    /// Who the note goes to, when the box names it.
    pub to: Option<String>,
    /// Whether Tab chooses another.
    pub choice: bool,
    /// What Enter does with it.
    pub enter: Enter,
}

impl NoteBox {
    /// Open the box on `anchor`, holding `existing`'s text when the line
    /// already carries a note, with the caret at the end.
    #[must_use]
    pub fn open(anchor: Anchor, existing: Option<&Note>) -> Self {
        let lines = existing
            .map(|note| note.body.split('\n').map(str::to_owned).collect())
            .unwrap_or_default();
        let mut editor = TextArea::new(lines);
        editor.move_cursor(CursorMove::Bottom);
        editor.move_cursor(CursorMove::End);
        Self {
            anchor,
            over: existing.map(|note| note.id.clone()),
            editor,
            leaving: None,
            id: Store::new_id(),
            targets: Vec::new(),
            aimed: 0,
            away: false,
            elsewhere: None,
            chosen: None,
            dropped: false,
            ended: HashSet::new(),
            keeps: false,
            read: false,
        }
    }

    /// The box with whether Enter keeps its note. It holds while the box is open,
    /// so what its edge says is what Enter does.
    #[must_use]
    pub fn keeping(mut self, keeps: bool) -> Self {
        self.keeps = keeps;
        self
    }

    /// The box aimed at the agent that has its note.
    #[must_use]
    pub fn with_agent(mut self, agent: Option<Recipient>) -> Self {
        self.targets = agent.into_iter().collect();
        self
    }

    /// The box aimed at the agent the reader chose for this note, and naming it.
    #[must_use]
    pub fn with_choice(mut self, agent: Option<Recipient>) -> Self {
        self.chosen = agent.as_ref().map(|agent| agent.id.clone());
        self.with_agent(agent)
    }

    /// The agents it can be sent to, the one Auto picks first. The aim stays on
    /// the agent it was on, listed or not, and so does the order Tab goes in.
    pub fn set_targets(&mut self, mut targets: Vec<Recipient>) {
        // Ended under the box: kept aimed, so Enter says so rather than send to
        // another.
        let aimed = self.targets.get(self.aimed);
        let gone = aimed.filter(|held| targets.iter().all(|target| target.id != held.id));
        self.away = gone.is_some();
        self.elsewhere = None;
        targets.extend(gone.cloned());
        let place = |id: &str| self.targets.iter().position(|was| was.id == id);
        targets.sort_by_key(|target| place(&target.id).unwrap_or(usize::MAX));
        let held = self.targets.get(self.aimed);
        self.aimed = held
            .and_then(|held| targets.iter().position(|target| target.id == held.id))
            .unwrap_or(0);
        self.targets = targets;
        self.read = true;
    }

    /// [`NoteBox::set_targets`] with `agent` alone, which works in another
    /// worktree, so the box names it.
    pub fn set_target_elsewhere(&mut self, agent: Recipient) {
        let id = agent.id.clone();
        self.set_targets(vec![agent]);
        self.elsewhere = Some(id);
    }

    /// Take the agents that have `ended`. One the box is aimed at stays aimed, so
    /// Enter says so once there is another to take the note.
    pub fn set_ended(&mut self, ended: HashSet<String>) {
        self.ended = ended;
    }

    /// Aim at `now` where the box was aimed at `was`.
    pub fn follow(&mut self, was: &str, now: Recipient) {
        if self.recipient().is_none_or(|agent| agent.id != was) {
            return;
        }
        // One not listed here is named, as one that left the list is.
        self.away = self.targets.iter().all(|target| target.id != now.id);
        self.targets
            .retain(|target| target.id == was || target.id != now.id);
        if self.chosen.as_deref() == Some(was) {
            self.chosen = Some(now.id.clone());
        }
        let at = self.targets.iter().position(|target| target.id == was);
        self.aimed = at.unwrap_or(0);
        self.targets[self.aimed] = now;
    }

    /// Whether the agent the box is aimed at has ended.
    fn is_aim_ended(&self) -> bool {
        self.recipient()
            .is_some_and(|agent| self.ended.contains(&agent.id))
    }

    /// Whether no agent is there to take the note.
    fn saves(&self) -> bool {
        self.read && (self.targets.is_empty() || (self.is_aim_ended() && !self.has_choice()))
    }

    /// What Enter does now. Until the agents are read it is taken to send.
    #[must_use]
    pub fn enter(&self) -> Enter {
        if self.keeps {
            Enter::Keeps
        } else if self.saves() {
            Enter::Saves
        } else {
            Enter::Sends
        }
    }

    /// The agent Enter sends to, or `None` when it sends to nobody in particular
    /// or keeps the note.
    #[must_use]
    pub fn recipient(&self) -> Option<&Recipient> {
        self.targets.get(self.aimed).filter(|_| !self.keeps)
    }

    /// [`NoteBox::recipient`] when the box names it: there is another to choose,
    /// the reader chose it, it is not the one agent here, or another was taken out.
    #[must_use]
    pub fn aim(&self) -> Option<&Recipient> {
        let named = |to: &Recipient| {
            let id = Some(&to.id);
            self.elsewhere.as_ref() == id || self.chosen.as_ref() == id
        };
        self.recipient().filter(|to| {
            !self.saves() && (self.away || self.dropped || self.has_choice() || named(to))
        })
    }

    /// The agent the reader chose for a note that Enter keeps to send.
    fn kept_for(&self) -> Option<&Recipient> {
        let to = self.targets.get(self.aimed).filter(|_| self.keeps)?;
        (self.chosen.as_ref() == Some(&to.id)).then_some(to)
    }

    /// Whether Tab has another agent to choose.
    #[must_use]
    pub const fn has_choice(&self) -> bool {
        !self.keeps && self.targets.len() > 1
    }

    /// Tab: the next agent, then the first again. `false` when there is no
    /// choice to make.
    pub fn step_aim(&mut self) -> bool {
        if !self.has_choice() {
            return false;
        }
        self.away = false;
        self.aimed = (self.aimed + 1) % self.targets.len();
        true
    }

    /// The agent Enter would send to, when it has ended.
    #[must_use]
    pub fn ended(&self) -> Option<&Recipient> {
        self.recipient()
            .filter(|_| self.is_aim_ended() && !self.body().is_empty())
    }

    /// Take the agent `id` out of the cycle; the aim moves to the next if it
    /// was there. From then on the box names its agent, also when only one is left.
    pub fn drop_target(&mut self, id: &str) {
        let Some(at) = self.targets.iter().position(|target| target.id == id) else {
            return;
        };
        self.targets.remove(at);
        self.away = false;
        self.dropped = true;
        if at < self.aimed {
            self.aimed -= 1;
        }
        if self.aimed == self.targets.len() {
            self.aimed = 0;
        }
    }

    /// The chosen agent `id` ended: aim at the one Auto picks, unless Tab has
    /// moved the aim. `false` with text in the box, which stays aimed at `id`, so
    /// Enter says that it ended before the note goes to another.
    pub fn end_choice(&mut self, id: &str) -> bool {
        if self.recipient().is_some_and(|to| to.id == id) {
            if !self.body().is_empty() {
                return false;
            }
            // The next read of the agents then orders and aims afresh.
            self.targets.clear();
            self.aimed = 0;
        }
        self.drop_target(id);
        true
    }

    /// The id a new note gets.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The line the box is open under.
    #[must_use]
    pub fn anchor(&self) -> &Anchor {
        &self.anchor
    }

    /// The note the box reopened, by id.
    #[must_use]
    pub fn over(&self) -> Option<&str> {
        self.over.as_deref()
    }

    /// The reader's text, one entry per line the editor holds.
    #[must_use]
    pub fn lines(&self) -> &[String] {
        self.editor.lines()
    }

    /// The editor's cursor, as a line and a character within it.
    #[must_use]
    pub fn cursor(&self) -> (usize, usize) {
        let cursor = self.editor.cursor();
        (cursor.0, cursor.1)
    }

    /// What Enter would write: the lines joined, trimmed at both ends.
    #[must_use]
    pub fn body(&self) -> String {
        self.editor.lines().join("\n").trim().to_owned()
    }

    /// Hand the editor one key; `true` when the text changed.
    pub fn edit(&mut self, input: Input) -> bool {
        self.editor.input(input)
    }

    /// Insert pasted text at the caret; `true` when anything went in.
    ///
    /// Tabs are expanded on the way in rather than left for the wrap, which
    /// prices one at its stop while the buffer draws it as nothing and would
    /// stand the caret a column off its own character. A paste is the only way
    /// one arrives, since `Tab` is the editor's own soft indent.
    pub fn paste(&mut self, text: &str) -> bool {
        self.editor
            .insert_str(crate::render::detabbed(&pasted_text(text)))
    }

    /// Whether the reader's hand is still in it, so keys are its.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.leaving.is_none()
    }

    /// Send it away: the keys are the pane's again at once, and the rows stay
    /// drawn until `until` while they leave.
    pub fn close(&mut self, until: Instant) {
        self.leaving = Some(until);
    }

    /// When its rows are dropped, once it is leaving.
    #[must_use]
    pub fn ends_in(&self) -> Option<Instant> {
        self.leaving
    }

    /// The box in the walk's terms.
    #[must_use]
    pub fn stand_in(&self) -> Standing<'_> {
        Standing {
            origin: self.anchor.origin,
            note: pinned(&self.anchor),
            over: self.over.as_deref(),
            lines: self.editor.lines(),
            cursor: self.cursor(),
            to: self
                .aim()
                .or_else(|| self.kept_for())
                .map(|agent| agent.label.clone()),
            choice: self.has_choice(),
            enter: self.enter(),
        }
    }
}

/// `anchor` in a note's shape, with nothing written in it.
pub(crate) fn pinned(anchor: &Anchor) -> Note {
    Note {
        id: String::new(),
        path: anchor.path.clone(),
        side: anchor.side,
        line: anchor.line,
        text: anchor.text.clone(),
        first: anchor.first.clone(),
        body: String::new(),
        status: Status::Open,
        reply: None,
        written: SystemTime::UNIX_EPOCH,
    }
}

/// The footer when the session a note was aimed at has ended.
#[must_use]
pub fn ended_said(label: &str) -> String {
    format!("{label}{ENDED}")
}

const ENDED: &str = " ended; note not sent";

/// The footer when the agent chosen for the next note has ended.
#[must_use]
pub fn choice_ended_said(label: &str) -> String {
    format!("{label}{CHOICE_ENDED}")
}

/// How [`choice_ended_said`] ends, and what it says where it does not fit.
const CHOICE_ENDED: &str = " ended; back to Auto";
const CHOICE_ENDED_NARROW: &str = "back to Auto";

/// The short form of `message` when it is one of [`ended_said`] or
/// [`choice_ended_said`].
#[must_use]
pub fn ended_narrow(message: &str) -> Option<&'static str> {
    let forms = [(ENDED, ENDED_NARROW), (CHOICE_ENDED, CHOICE_ENDED_NARROW)];
    let form = forms.iter().find(|(wide, _)| message.ends_with(wide));
    form.map(|(_, narrow)| *narrow)
}

/// [`ended_said`] where the whole of it does not fit.
pub const ENDED_NARROW: &str = "not sent";

/// What one terminal event means while the box is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoxRoute {
    /// Enter: write the note and close the box.
    Send,
    /// Esc, or a press outside the box: close it, write nothing, and do
    /// nothing else with the event.
    Cancel,
    /// A key for the editor, Alt+Enter's newline included.
    Edit(Input),
    /// Tab: the next session to send to, or the editor's when there is no
    /// choice.
    Aim(Input),
    /// Pasted text for the editor.
    Paste(String),
    /// A press inside the box, or a key's release: nothing.
    Inert,
    /// Not the box's to answer: `Ctrl+L`, the wheel, a resize, focus and the
    /// pointer moving, which the pane takes as it always does.
    Through,
}

/// Where `event` goes while the box is open over `over`, the cells it drew on
/// the last paint. Every key but `Ctrl+L` is the box's, which is the mode; the
/// pointer's buttons close it from anywhere else; the rest passes through.
#[must_use]
pub fn box_route(event: &Event, over: Option<Rect>) -> BoxRoute {
    match event {
        Event::Key(key) if key.kind == KeyEventKind::Release => BoxRoute::Inert,
        Event::Key(key) => match key.code {
            KeyCode::Enter if !key.modifiers.contains(KeyModifiers::ALT) => BoxRoute::Send,
            KeyCode::Esc => BoxRoute::Cancel,
            KeyCode::Tab if key.modifiers.is_empty() => BoxRoute::Aim(Input::from(*key)),
            // The redraw, which keeps the box and what it holds.
            KeyCode::Char('l') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                BoxRoute::Through
            }
            _ => BoxRoute::Edit(Input::from(*key)),
        },
        Event::Paste(text) => BoxRoute::Paste(text.clone()),
        Event::Mouse(mouse) => match mouse.kind {
            MouseEventKind::Down(_) => {
                if over.is_some_and(|over| over.contains(Position::new(mouse.column, mouse.row))) {
                    BoxRoute::Inert
                } else {
                    BoxRoute::Cancel
                }
            }
            _ => BoxRoute::Through,
        },
        Event::Resize(_, _) | Event::FocusGained | Event::FocusLost => BoxRoute::Through,
    }
}

/// What Enter did to the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Committed {
    /// A note was written, under this id.
    Written(String),
    /// The note the box was over took the new text and is open again.
    Rewritten(String),
    /// The box was emptied over a note, which was withdrawn.
    Withdrawn(String),
    /// The box was empty over nothing, so nothing was written.
    Nothing,
}

/// The note `id` names as the store holds it *now*, when it is still the
/// reader's to act on, and whether it is held.
///
/// The screen a press landed on may be a frame behind the store: a resolve that
/// landed since answers the old text and keeps its file, so both roads to a
/// withdrawal read the note back here before they touch it. The read sits as
/// close to its caller's write as it can, and the two are still not one act: a
/// resolve landing between them is lost.
fn standing(store: &Store, id: &str) -> Option<Note> {
    if let Ok(Some(note)) = store.held(id) {
        return Some(note);
    }
    match store.get(id) {
        Ok(Some(note)) if note.status != Status::Resolved => Some(note),
        _ => None,
    }
}

/// Take the note `id` names out of the store, which is what a press on its left
/// side asks for. `false` where the store no longer holds a note the reader may
/// take back, which is a race with the agent rather than a fault and says
/// nothing.
///
/// # Errors
///
/// The store could not remove the file.
pub fn withdraw(store: &Store, id: &str) -> Result<bool> {
    let Some(note) = standing(store, id) else {
        return Ok(false);
    };
    store.remove(&note.id)?;
    Ok(true)
}

/// What a press on a note's `✕` and `x` on its row in the list both do:
/// [`withdraw`] it, or end a resolved one's stay with its answer. `false` as
/// there, which a resolve the pane has not read yet also gets.
///
/// # Errors
///
/// The store could not remove the file.
pub fn take_back(store: &Store, ledger: &mut Ledger, id: &str, now: Instant) -> Result<bool> {
    if !ledger.is_answer(id) {
        return withdraw(store, id);
    }
    store.remove(id)?;
    ledger.dismiss(&[id.to_owned()], now);
    Ok(true)
}

/// Put `note`, which is not in the store, with the agent the box is aimed at, or
/// keep it. One that cannot be sent is not left behind, so Enter can try again.
fn place(store: &Store, note: &Note, open: &NoteBox) -> Result<()> {
    if open.keeps {
        return store.hold(note);
    }
    let Some(agent) = open.recipient() else {
        return store.put(note);
    };
    // Held until it has its agent, so no other one sees it.
    let sent = store
        .hold(note)
        .and_then(|()| store.send(&note.id, Some(&agent.holder())));
    if let Err(e) = sent {
        let _ = store.remove(&note.id);
        return Err(e);
    }
    Ok(())
}

/// Write what the box holds: a new note under its anchor, the reopened note
/// rewritten with the new text and its status back to open so the agent reads
/// it again, and moved when the box is aimed at another agent, or that note
/// withdrawn when the box was emptied. Empty text over nothing writes nothing.
///
/// # Errors
///
/// The store could not write or remove the file. The box is the caller's to
/// keep, so nothing the reader typed is lost with it.
pub fn commit(store: &Store, open: &NoteBox) -> Result<Committed> {
    let body = open.body();
    let held = open.over.as_deref().and_then(|id| standing(store, id));
    match (held, body.is_empty()) {
        (Some(note), true) => {
            store.remove(&note.id)?;
            Ok(Committed::Withdrawn(note.id))
        }
        (Some(note), false) => {
            let rewritten = Note {
                body,
                status: Status::Open,
                written: SystemTime::now(),
                first: open.anchor.first.clone(),
                ..note
            };
            let held = store.rewrite_held(&rewritten)?;
            if held || store.rewrite(&rewritten)? {
                let with = store.holder(&rewritten.id).ok().flatten();
                let to = open.recipient();
                let moves = to.is_some_and(|to| with.is_none_or(|agent| agent.session != to.id));
                // One not sent yet stays so when that is what the box says.
                let stays = open.keeps || !(held || moves);
                if stays
                    || store
                        .send(&rewritten.id, to.map(Recipient::holder).as_ref())?
                        .is_some()
                {
                    return Ok(Committed::Rewritten(rewritten.id));
                }
            }
            // Withdrawn or resolved under the box by another hand; the words are
            // still the reader's to send.
            let fresh = Note {
                id: open.id.clone(),
                ..rewritten
            };
            place(store, &fresh, open)?;
            Ok(Committed::Written(fresh.id))
        }
        (None, true) => Ok(Committed::Nothing),
        (None, false) => {
            let note = Note {
                id: open.id.clone(),
                path: open.anchor.path.clone(),
                side: open.anchor.side,
                line: open.anchor.line,
                text: open.anchor.text.clone(),
                first: open.anchor.first.clone(),
                body,
                status: Status::Open,
                reply: None,
                written: SystemTime::now(),
            };
            place(store, &note, open)?;
            Ok(Committed::Written(note.id))
        }
    }
}

/// The working-tree lines within [`CONTEXT`] of `centre` in `path`, numbered,
/// and none when the file cannot be read.
///
/// Both rungs to the agent read it, so a note it meets over the socket and the
/// same note it lists over MCP show it one neighbourhood. Only the working-tree
/// side: a removed line is nowhere in the file, and what the server puts around
/// one comes from the diff it already holds.
#[must_use]
pub fn around(workdir: &Path, path: &str, centre: u32) -> Vec<(u32, String)> {
    around_span(workdir, path, centre, centre)
}

/// [`around`] for the lines `from..=to` and [`CONTEXT`] on either side.
#[must_use]
pub fn around_span(workdir: &Path, path: &str, from: u32, to: u32) -> Vec<(u32, String)> {
    let Ok(text) = fs::read_to_string(workdir.join(path)) else {
        return Vec::new();
    };
    let first = from.saturating_sub(CONTEXT).max(1);
    let last = to.saturating_add(CONTEXT);
    text.lines()
        .enumerate()
        .map(|(at, line)| (u32::try_from(at + 1).unwrap_or(u32::MAX), line))
        .filter(|(number, _)| (first..=last).contains(number))
        .map(|(number, line)| (number, line.to_owned()))
        .collect()
}

/// The radial edge's softness where a note's cells arrive, in cells.
pub const TRANSITION: f32 = 10.0;

/// Columns the sweep's leading edge is soft over as it clears a note away.
pub const SWEEP: u32 = 35;

/// How a note's cells arrive, and how they leave.
fn evolving(ink: Style, over: Duration) -> Effect {
    motion::evolving(ink, over, TRANSITION)
}

fn sweeping(over: Duration) -> Effect {
    motion::sweeping(over, SWEEP)
}

/// How the box arrives: the reader's words evolving in behind its frame's ink,
/// over what a changed file takes.
#[must_use]
pub fn box_entrance(theme: &Theme) -> Effect {
    evolving(theme.note_frame, BOX_ARRIVING)
}

/// How the box leaves on Esc.
#[must_use]
pub fn box_exit() -> Effect {
    sweeping(BOX_ARRIVING)
}

/// What the last listing had to say for itself, so the footer's alert is said
/// when that changes and not on every wake the agent causes.
#[derive(Debug, Default)]
pub struct Alerts {
    skipped: Vec<(PathBuf, String)>,
    failed: Option<String>,
}

impl Alerts {
    /// The one footer alert `listing` earns, when it differs from the last: the
    /// first file skipped and how many more, or why the store could not be read.
    /// `None` when nothing changed, a store that reads whole again included:
    /// files that read again are not news.
    pub fn of(&mut self, listing: &Result<Listing>) -> Option<String> {
        let listing = match listing {
            Ok(listing) => listing,
            Err(e) => {
                let told = format!("could not read the notes: {e}");
                if self.failed.as_ref() == Some(&told) {
                    return None;
                }
                self.failed = Some(told.clone());
                return Some(told);
            }
        };
        self.failed = None;
        // Compared sorted, because the store lists its files in the directory's
        // order and a write beside them can move that; copied only on a change.
        let mut seen: Vec<&(PathBuf, String)> = listing.skipped.iter().collect();
        seen.sort();
        if seen.len() == self.skipped.len() && seen.iter().zip(&self.skipped).all(|(a, b)| *a == b)
        {
            return None;
        }
        self.skipped = seen.into_iter().cloned().collect();
        let (path, why) = self.skipped.first()?;
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        Some(match listing.skipped.len() - 1 {
            0 => format!("skipped the note file {name}: {why}"),
            more => format!("skipped the note file {name} and {more} more: {why}"),
        })
    }
}

/// What one turn of the ledger found had moved, a reload of the store or a
/// settle of its clocks, each naming the note's id, for the effect that draws it
/// moving.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// The reader pressed Enter, so the note's rows are new under its line.
    Written(String),
    /// The agent listed the note, so its word climbed from *open* to *seen*.
    Seen(String),
    /// The agent answered without closing the note, so its line is new or has
    /// changed.
    Replied(String),
    /// The agent resolved it: the agent's line arrives over the rows, which
    /// then hold it until [`Change::Swept`].
    Resolved(String),
    /// A resolve's beat has run and its rows are going.
    Swept(String),
    /// It is leaving without the agent's line: its file is gone from the store,
    /// by the reader's press here, another pane's, or the server's prune before
    /// this pane saw it resolved.
    Left(String),
}

/// A note on its way off the screen: drawn as it was until `ends`, then dropped.
#[derive(Debug)]
struct Departing {
    /// The note as it draws while it goes.
    note: Note,
    /// When the sweep over its rows is armed, while a resolve is still holding
    /// the agent's line; `None` once it has been armed, and from the start for a
    /// departure with no line to show first. `RESOLVE_BEAT` is why it is a
    /// deadline here rather than a sleep inside the effect.
    holds: Option<Instant>,
    /// When its rows are dropped and the diff below closes up.
    ends: Instant,
    /// Whether the last listing holds it again, after one that did not.
    back: bool,
}

/// What one settle came to: whether the rows the next collect places moved, the
/// resolves whose beat has run, and the resolved notes whose departure has run
/// and whose files the caller now owns the removal of.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Settled {
    /// A departure ended, so the drawn set is not what it was.
    pub changed: bool,
    /// Ids whose beat ended this turn, so the sweep over their rows is armed.
    pub sweeping: Vec<String>,
    /// Resolved ids whose files are to be removed, in the order they ended.
    pub prune: Vec<String>,
    /// One that left is in the store again, so the store is to be read.
    pub reread: bool,
}

/// What the pane holds of the store: the notes as last listed, the ones leaving,
/// and the resolved ones already gone from the screen whose files have not been
/// removed yet, so nothing resolved is ever drawn twice.
#[derive(Debug, Default)]
pub struct Ledger {
    listed: Vec<Note>,
    departing: Vec<Departing>,
    departed: HashSet<String>,
}

impl Ledger {
    /// Take a fresh listing and answer what moved since the last one, starting a
    /// departure for every note that is leaving. A note already leaving is not
    /// brought back by a listing that still holds it: whichever of a withdrawal
    /// and a resolve landed first is the one drawn. One whose file came back is
    /// read again once it has left.
    pub fn reload(&mut self, notes: Vec<Note>, now: Instant) -> Vec<Change> {
        let mut changes = Vec::new();
        let previous = std::mem::take(&mut self.listed);
        // Only ids the store still holds stay remembered, so the set is bounded by
        // the store rather than by the session.
        self.departed
            .retain(|id| notes.iter().any(|note| note.id == *id));
        let mut listed = Vec::with_capacity(notes.len());
        for gone in &mut self.departing {
            gone.back = gone.note.status != Status::Resolved
                && notes.iter().any(|note| note.id == gone.note.id);
        }
        for note in notes {
            if self.is_departing(&note.id) || self.departed.contains(&note.id) {
                continue;
            }
            if note.status == Status::Resolved {
                changes.push(Change::Resolved(note.id.clone()));
                // The sweep comes out of the departure rather than after it,
                // which is the rule the footer's linger keeps too.
                self.departing.push(Departing {
                    note,
                    holds: Some(now + RESOLVED_DEPARTURE - LEAVING),
                    ends: now + RESOLVED_DEPARTURE,
                    back: false,
                });
                continue;
            }
            if let Some(before) = previous.iter().find(|before| before.id == note.id) {
                if before.status == Status::Open && note.status == Status::Seen {
                    changes.push(Change::Seen(note.id.clone()));
                }
                if note.reply.is_some() && before.reply != note.reply {
                    changes.push(Change::Replied(note.id.clone()));
                }
            }
            listed.push(note);
        }
        // Gone from the store, whichever hand removed it: the reader's press here
        // reads back the same way as another pane's or the server's prune.
        for gone in previous {
            if listed.iter().any(|note| note.id == gone.id) || self.is_departing(&gone.id) {
                continue;
            }
            changes.push(Change::Left(gone.id.clone()));
            self.departing.push(Departing {
                note: gone,
                holds: None,
                ends: now + LEAVING,
                back: false,
            });
        }
        self.listed = listed;
        changes
    }

    /// End every beat that has run, drop every departure that has ended, and
    /// name the resolved ones whose files are now the caller's to remove.
    ///
    /// The pane is what knows a resolve has been drawn, so the pane is what
    /// prunes: the server leaves a resolved file where it is precisely because
    /// it cannot tell a note the reader watched leave from one written while
    /// there was no pane open at all. A resolved id is remembered either way, so
    /// a removal that fails costs the file rather than a second departure.
    pub fn settle(&mut self, now: Instant) -> Settled {
        let before = self.departing.len();
        let departed = &mut self.departed;
        let mut prune = Vec::new();
        let mut reread = false;
        self.departing.retain(|gone| {
            if now < gone.ends {
                return true;
            }
            reread |= gone.back;
            if gone.note.status == Status::Resolved {
                departed.insert(gone.note.id.clone());
                prune.push(gone.note.id.clone());
            }
            false
        });
        // After the drop and not before it, so a turn that finds both deadlines
        // spent takes the rows away rather than arming a sweep over rows that
        // are no longer drawn. The loop is offered the beat's end as its own
        // deadline, so that turn is a pane which was blocked past the whole
        // departure, or one that met the resolve already older than it.
        let mut sweeping = Vec::new();
        for gone in &mut self.departing {
            if settled(gone.holds, now) {
                gone.holds = None;
                sweeping.push(gone.note.id.clone());
            }
        }
        Settled {
            changed: self.departing.len() != before,
            sweeping,
            prune,
            reread,
        }
    }

    /// Sweep the leaving notes `ids` names now, not at the end of their hold.
    pub fn dismiss(&mut self, ids: &[String], now: Instant) {
        for gone in &mut self.departing {
            if gone.holds.is_some() && ids.contains(&gone.note.id) {
                gone.holds = Some(now);
                gone.ends = now + LEAVING;
            }
        }
    }

    /// When a beat next runs out or a departure next ends, which is the next
    /// frame something here changes on its own; `None` with nothing leaving, so
    /// an idle pane owns no clock for this.
    #[must_use]
    pub fn ends_in(&self) -> Option<Instant> {
        self.departing
            .iter()
            .map(|gone| gone.holds.unwrap_or(gone.ends))
            .min()
    }

    /// Every note the next collect places: the ones listed and the ones still
    /// leaving, in that order.
    #[must_use]
    pub fn drawn(&self) -> Vec<Note> {
        self.listed
            .iter()
            .chain(self.departing.iter().map(|gone| &gone.note))
            .cloned()
            .collect()
    }

    /// Whether the note `id` is resolved and its answer is still being held.
    fn is_answer(&self, id: &str) -> bool {
        let resolved = |gone: &Departing| gone.note.status == Status::Resolved;
        let mut held = self.departing.iter().filter(|gone| gone.holds.is_some());
        held.any(|gone| gone.note.id == id && resolved(gone))
    }

    /// Whether the note `id` is drawn while it leaves.
    #[must_use]
    pub fn is_departing(&self, id: &str) -> bool {
        self.departing.iter().any(|gone| gone.note.id == id)
    }
}

/// How a word the agent moved arrives: from an announcement's ink into the
/// chrome's dim it is drawn in, the way the footer's text does. `None` where
/// the depth has flattened the two together, and then the word simply changes,
/// which is the whole of what a crossfade says.
#[must_use]
pub fn word_arrival(theme: &Theme) -> Option<Effect> {
    let from = theme::contrast(theme.note, theme.chrome_dim)?;
    Some(motion::fading(
        from,
        RESOLVE_ARRIVING,
        AnyPattern::default(),
        false,
    ))
}

/// How a resolve's departure begins: the agent's line arriving over the rows.
///
/// The beat after it and the sweep that ends it are the ledger's, not this
/// effect's, so the pane runs no motion while the line is simply being read.
#[must_use]
pub fn resolve_arrival(theme: &Theme) -> Effect {
    evolving(theme.note_reply, RESOLVE_ARRIVING)
}

/// How a note's rows leave, whichever way the note went: swept away. The end of
/// a resolve's departure, once its beat has run, and the whole of a withdrawal's
/// and of one whose file vanished, which have no line to show first.
#[must_use]
pub fn leaving() -> Effect {
    sweeping(LEAVING)
}

/// Which of a note's cells an effect runs over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    /// Every row the note draws.
    Rows,
    /// The status word alone.
    Word,
    /// The agent's line alone.
    Reply,
}

impl NoteCells {
    /// The cells `target` names, when this frame drew them.
    #[must_use]
    pub(crate) fn of(&self, target: Target) -> Option<Rect> {
        match target {
            Target::Rows => Some(self.rows),
            Target::Word => self.word,
            Target::Reply => self.reply,
        }
    }
}

/// An effect over one note's cells, found by id on every frame that draws it.
struct NoteEffect {
    id: String,
    target: Target,
    timed: Timed,
}

impl NoteEffect {
    /// The motion `change` arms, or `None` for the one change that needs two
    /// inks to say anything: a word crossfading on a palette that has none.
    fn armed(change: Change, theme: &Theme, now: Instant) -> Option<Self> {
        let (id, target, motion) = match change {
            // The rows arrive in the ink of the state they arrive in, which for
            // a note the reader just wrote or rewrote is always open.
            Change::Written(id) => (
                id,
                Target::Rows,
                evolving(theme.note_open, RESOLVE_ARRIVING),
            ),
            Change::Seen(id) => (id, Target::Word, word_arrival(theme)?),
            Change::Replied(id) => (
                id,
                Target::Reply,
                evolving(theme.note_reply, RESOLVE_ARRIVING),
            ),
            Change::Resolved(id) => (id, Target::Rows, resolve_arrival(theme)),
            Change::Swept(id) | Change::Left(id) => (id, Target::Rows, leaving()),
        };
        Some(Self {
            id,
            target,
            timed: Timed::armed(motion, now),
        })
    }
}

/// The effects running over notes' cells, one per note and target.
#[derive(Default)]
pub struct NoteEffects {
    running: Vec<NoteEffect>,
}

impl NoteEffects {
    /// Arm one effect per change. A change landing on cells already moving
    /// replaces the effect over them rather than stacking on it.
    pub fn arm(&mut self, changes: Vec<Change>, theme: &Theme, now: Instant) {
        // The whole of a note's rows outranks a word or a line on them, whichever
        // arrives second, or two effects would draw the same cells at once.
        let whole = |effect: &NoteEffect| effect.target == Target::Rows;
        for change in changes {
            let Some(armed) = NoteEffect::armed(change, theme, now) else {
                continue;
            };
            if !whole(&armed)
                && self
                    .running
                    .iter()
                    .any(|running| running.id == armed.id && whole(running))
            {
                continue;
            }
            self.running.retain(|running| {
                running.id != armed.id || (!whole(&armed) && running.target != armed.target)
            });
            self.running.push(armed);
        }
    }

    /// Retire every effect that has run its length.
    pub fn settle(&mut self, now: Instant) {
        self.running.retain(|armed| !armed.timed.spent(now));
    }

    /// Whether anything is running, which is what keeps the frame clock armed.
    #[must_use]
    pub fn is_running(&self) -> bool {
        !self.running.is_empty()
    }

    /// How many effects are live.
    #[must_use]
    pub fn live(&self) -> usize {
        self.running.len()
    }

    /// Advance every effect by `since` over the cells its note drew this frame,
    /// which `cells` names. A note off screen has no cells and its effect waits.
    pub fn draw(&mut self, since: Duration, buf: &mut Buffer, cells: &[NoteCells]) {
        for armed in &mut self.running {
            let Some(found) = cells.iter().find(|cells| cells.id == armed.id) else {
                continue;
            };
            if let Some(over) = found.of(armed.target) {
                armed.timed.draw(since, buf, over);
            }
        }
    }
}
