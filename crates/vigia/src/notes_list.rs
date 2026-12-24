//! The notes list the header opens: its caret, its agent list, its question
//! before clearing, and what an event means to each of them.
//!
//! It reads [`Outbox`](crate::outbox::Outbox) and nothing else, so no key or frame of it touches a disk.

use std::time::{Duration, Instant};

use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

use crate::input::NotesCells;
use crate::outbox::{Agent, Entry, Outbox, Post, To, is_answered, is_resolved};

/// How long after a click opened the agent list a second click on the same word
/// is the rest of a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// One line the caret stops on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Line {
    /// Says there are no notes, and names the agent the next one goes to.
    Empty,
    /// Says how to write one. The caret does not stop on it.
    How,
    /// Sends what waits, and names the agent it goes to.
    Send,
    /// Asks, then removes every note.
    Clear,
    /// A note, by its place in [`Outbox::entries`].
    Note(usize),
    /// The setting that draws the notes in the code.
    Shown,
    /// The setting that sends each note as it is written.
    AutoSend,
}

/// What the first line does in a list with no notes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Lead {
    /// Opens the agents, to choose who the next note goes to.
    #[default]
    Agents,
    /// Opens the config menu, where Claude Code is connected.
    Connect,
    /// Nothing: the agent is chosen when the notes are sent.
    Nothing,
}

/// Lines before the first note.
const ACTS: usize = 2;

/// Lines after the last one.
const SETS: usize = 2;

/// The notes and agents a frame drew, by id and in its order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Drawn {
    notes: Vec<String>,
    agents: Vec<Agent>,
    /// The first line of the agent list it drew.
    agents_top: usize,
    /// Whether it drew the list with no notes.
    empty: bool,
}

/// The open list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotesList {
    /// The caret, as an index into the stops.
    at: usize,
    /// The note under the caret, so it stays there when the order changes.
    on: Option<String>,
    /// How many notes there were when the caret last moved, which tells a caret
    /// on the setting from one on a note.
    notes: usize,
    /// The first note drawn. The frame that drew it says where it ended up.
    pub top: usize,
    /// The agent list's caret, while it is open. It holds the agent and not its
    /// place, because the order changes while the list is open.
    picking: Option<To>,
    /// What the last frame drew, so a click takes what was on the row. `None`
    /// before the first.
    drawn: Option<Drawn>,
    /// What the first line does with no notes.
    pub lead: Lead,
    /// When a click opened the agent list.
    clicked: Option<Instant>,
    /// The question's caret, while it is asked: whether it is on the answer that
    /// clears.
    asking: Option<bool>,
}

/// What an event asks of the shell. The rest the list does to itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wish {
    /// Send everything due, and close the list.
    Send,
    /// Send this note alone.
    SendOne(String),
    /// Take this note back.
    Remove(String),
    /// Remove every note.
    Clear,
    /// Put the diff at this note's line.
    Open(String),
    /// Open the config menu on the row that connects Claude Code.
    Connect,
    /// Flip the setting that draws the notes in the code.
    Shown,
    /// Flip the setting that sends each note as it is written.
    AutoSend,
    /// The agent changed, so its word is drawn arriving.
    Chose,
    /// Close the list.
    Close,
}

/// What became of an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Routed {
    /// It was the list's, and the shell has this to do.
    Wish(Wish),
    /// It was the list's, and is done.
    Taken,
    /// It was not the list's.
    Through,
}

/// The list as a frame draws it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotesMenu {
    /// Its caret and what is open over it.
    pub list: NotesList,
    /// What it lists.
    pub outbox: Outbox,
    /// Whether the diff draws the notes.
    pub shown: bool,
    /// Whether each note goes as it is written.
    pub auto_send: bool,
}

/// What the header's token counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tray {
    /// Notes waiting to be sent.
    pub held: usize,
    /// Every note.
    pub total: usize,
    /// Whether the header offers the list with no notes in it.
    pub offered: bool,
}

impl Tray {
    /// What the token says before its arrow, whole and then short.
    #[must_use]
    pub fn words(self) -> Option<[String; 2]> {
        match self {
            Self {
                total: 0, offered, ..
            } => offered.then(|| ["notes".to_owned(), "notes".to_owned()]),
            Self { held: 0, total, .. } => Some([counted(total), total.to_string()]),
            Self { held, .. } => Some([format!("{held} to send"), held.to_string()]),
        }
    }
}

/// `1 note`, or `3 notes`.
#[must_use]
pub fn counted(notes: usize) -> String {
    if notes == 1 {
        "1 note".to_owned()
    } else {
        format!("{notes} notes")
    }
}

/// How the open list's lines are laid out on a pane.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Layout {
    /// Whether blank lines set the notes apart, which a short pane gives up.
    pub air: bool,
    /// The first note drawn.
    pub top: usize,
    /// How many notes are drawn. Zero is a list with none.
    pub shown: usize,
}

impl Layout {
    /// Lines it takes, blanks between them included.
    #[must_use]
    pub const fn lines(self) -> usize {
        let gaps = match (self.air, self.shown) {
            (false, _) => 0,
            (true, 0) => 1,
            (true, _) => 2,
        };
        ACTS + self.shown + SETS + gaps
    }

    /// The offset the first note is drawn at.
    #[must_use]
    pub const fn notes_at(self) -> usize {
        ACTS + if self.air { 1 } else { 0 }
    }

    /// What the line `offset` down draws, or `None` on a blank one.
    #[must_use]
    pub fn line(self, offset: usize) -> Option<Line> {
        let first = self.notes_at();
        match offset {
            0 if self.shown == 0 => Some(Line::Empty),
            1 if self.shown == 0 => Some(Line::How),
            0 => Some(Line::Send),
            1 => Some(Line::Clear),
            _ if offset < first => None,
            _ if offset < first + self.shown => Some(Line::Note(self.top + offset - first)),
            _ if offset + 2 == self.lines() => Some(Line::Shown),
            _ if offset + 1 == self.lines() => Some(Line::AutoSend),
            _ => None,
        }
    }
}

/// How many places the caret can be at.
fn stops(outbox: &Outbox) -> usize {
    ACTS + outbox.entries().len() + SETS
}

/// The line at place `at`.
fn line_at(at: usize, notes: usize) -> Line {
    match at {
        0 if notes == 0 => Line::Empty,
        1 if notes == 0 => Line::How,
        0 => Line::Send,
        1 => Line::Clear,
        _ if at - ACTS < notes => Line::Note(at - ACTS),
        _ if at - ACTS == notes => Line::Shown,
        _ => Line::AutoSend,
    }
}

/// Whether a send of this note alone would change anything: it waits, or
/// another agent than the one chosen has it. A send drops an answer, so one that
/// has an answer goes only to an agent chosen by name.
#[must_use]
pub fn can_go(entry: &Entry, outbox: &Outbox) -> bool {
    let keeps = *outbox.to() == To::Auto && is_answered(&entry.note);
    match &entry.post {
        _ if is_resolved(&entry.note) => false,
        Post::Held => true,
        _ if keeps => false,
        Post::With { agent, .. } => outbox
            .target()
            .is_some_and(|target| target.id != agent.session),
        Post::Open => outbox.target().is_some(),
    }
}

/// How many of the agents work in this worktree. They lead the list.
fn here(agents: &[Agent]) -> usize {
    agents
        .iter()
        .take_while(|it| it.elsewhere.is_none())
        .count()
}

/// One line of the agent list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickLine {
    /// A choice: zero is auto, and the agents follow.
    Choice(usize),
    /// The gap over the heading.
    Blank,
    /// The heading over the agents of other worktrees.
    Elsewhere,
}

/// The agent list's lines, in order.
#[must_use]
pub fn pick_lines(agents: &[Agent]) -> Vec<PickLine> {
    let near = here(agents);
    let mut lines: Vec<PickLine> = (0..=near).map(PickLine::Choice).collect();
    if near < agents.len() {
        lines.extend([PickLine::Blank, PickLine::Elsewhere]);
        lines.extend((near + 1..=agents.len()).map(PickLine::Choice));
    }
    lines
}

/// The choice the next send goes to, as the agent list counts them, or `None`
/// for an agent that has ended.
#[must_use]
pub fn chosen(outbox: &Outbox) -> Option<usize> {
    choice_of(outbox.to(), outbox.agents())
}

/// Where `to` is among the choices, or `None` for an agent that is not there.
fn choice_of(to: &To, agents: &[Agent]) -> Option<usize> {
    match to {
        To::Auto => Some(0),
        To::Named(id) => agents
            .iter()
            .position(|agent| &agent.id == id)
            .map(|at| at + 1),
    }
}

/// The choice at `at`.
fn to_at(at: usize, agents: &[Agent]) -> To {
    at.checked_sub(1)
        .and_then(|at| agents.get(at))
        .map_or(To::Auto, |agent| To::Named(agent.id.clone()))
}

impl NotesList {
    /// The list as it opens: on Send, or on the first note when nothing waits,
    /// and never on Clear. With no notes, on the first line that does something.
    #[must_use]
    pub fn opened(outbox: &Outbox, lead: Lead) -> Self {
        let at = if outbox.due().ids.is_empty() && !outbox.entries().is_empty() {
            ACTS
        } else {
            0
        };
        let mut list = Self {
            at,
            lead,
            ..Self::default()
        };
        list.go(at, outbox);
        list
    }

    /// The line the caret is on.
    #[must_use]
    pub fn line(&self, outbox: &Outbox) -> Line {
        line_at(self.at, outbox.entries().len())
    }

    /// The agent list's caret, while it is open, as a place among the choices.
    #[must_use]
    pub fn picking(&self, outbox: &Outbox) -> Option<usize> {
        let to = self.picking.as_ref()?;
        Some(choice_of(to, outbox.agents()).unwrap_or(0))
    }

    /// Keep what a frame drew: the notes, the agents, and where each began.
    pub fn drew(&mut self, cells: &NotesCells, outbox: &Outbox) {
        self.top = cells.layout.top;
        let notes = outbox.entries().iter().map(|it| it.note.id.clone());
        self.drawn = Some(Drawn {
            notes: notes.collect(),
            agents: outbox.agents().to_vec(),
            agents_top: cells.agents_top,
            empty: outbox.entries().is_empty(),
        });
    }

    /// Whether the first note came, or the last one went, since the last frame. A
    /// press on the first lines was then aimed at what they no longer say.
    fn is_redrawn(&self, outbox: &Outbox) -> bool {
        let drawn = self.drawn.as_ref();
        drawn.is_some_and(|drawn| drawn.empty != outbox.entries().is_empty())
    }

    fn open_picker(&mut self, outbox: &Outbox) {
        self.picking = Some(to_at(chosen(outbox).unwrap_or(0), outbox.agents()));
    }

    /// The question's caret, while it is asked.
    #[must_use]
    pub const fn asking(&self) -> Option<bool> {
        self.asking
    }

    /// Follow the notes after they changed: the caret stays on its note, or on
    /// the line it was on when that note is gone.
    pub fn settle(&mut self, outbox: &Outbox) {
        let entries = outbox.entries();
        if self.at >= ACTS + self.notes {
            self.at = self.at - self.notes + entries.len();
        } else if let Some(id) = &self.on {
            match entries.iter().position(|it| &it.note.id == id) {
                Some(at) => self.at = ACTS + at,
                // The last note went: the one above it, never the setting.
                None if !entries.is_empty() => {
                    self.at = self.at.min(ACTS + entries.len() - 1);
                }
                None => self.at = 0,
            }
        }
        if let Some(pick) = self.picking.as_mut()
            && choice_of(pick, outbox.agents()).is_none()
        {
            *pick = To::Auto;
        }
        if entries.is_empty() {
            self.asking = None;
        }
        self.go(self.at, outbox);
    }

    fn hold(&mut self, outbox: &Outbox) {
        self.notes = outbox.entries().len();
        self.on = match self.line(outbox) {
            Line::Note(at) => outbox.entries().get(at).map(|it| it.note.id.clone()),
            _ => None,
        };
    }

    /// The stop for the `line` a frame drew, or `None` where a press does nothing:
    /// on a note since gone, or a line that is no stop.
    fn stop_drawn(&self, line: Line, outbox: &Outbox) -> Option<usize> {
        let entries = outbox.entries();
        Some(match line {
            Line::How => return None,
            Line::Empty if self.lead == Lead::Nothing => return None,
            Line::Send | Line::Empty | Line::Clear if self.is_redrawn(outbox) => return None,
            Line::Send | Line::Empty => 0,
            Line::Clear => 1,
            Line::Note(at) => {
                let id = self.drawn.as_ref()?.notes.get(at)?;
                ACTS + entries.iter().position(|it| &it.note.id == id)?
            }
            Line::Shown => ACTS + entries.len(),
            Line::AutoSend => ACTS + entries.len() + 1,
        })
    }

    fn step(&mut self, down: bool, outbox: &Outbox) -> Routed {
        let to = if down {
            self.at + 1
        } else {
            self.at.saturating_sub(1)
        };
        self.go(to, outbox);
        Routed::Taken
    }

    /// Put the caret at `to`, or on the nearest line that does something.
    fn go(&mut self, to: usize, outbox: &Outbox) {
        let down = to > self.at;
        self.at = to.min(stops(outbox) - 1);
        if self.line(outbox) == Line::How {
            self.at = if down { ACTS } else { 0 };
        }
        if self.line(outbox) == Line::Empty && self.lead == Lead::Nothing {
            self.at = ACTS;
        }
        self.hold(outbox);
    }

    /// The id under the caret when a send of it would change something. The
    /// caret then stays on the line, so `s` again sends the next one.
    fn one(&mut self, outbox: &Outbox) -> Routed {
        match self.line(outbox) {
            Line::Note(at) => match outbox.entries().get(at) {
                Some(entry) if can_go(entry, outbox) => {
                    self.on = None;
                    Routed::Wish(Wish::SendOne(entry.note.id.clone()))
                }
                _ => Routed::Taken,
            },
            _ => Routed::Taken,
        }
    }

    fn act(&mut self, outbox: &Outbox) -> Routed {
        Routed::Wish(match self.line(outbox) {
            Line::Send | Line::Empty | Line::Clear if self.is_redrawn(outbox) => {
                return Routed::Taken;
            }
            Line::How => return Routed::Taken,
            Line::Empty => match self.lead {
                Lead::Agents => {
                    self.open_picker(outbox);
                    self.clicked = None;
                    return Routed::Taken;
                }
                Lead::Connect => Wish::Connect,
                Lead::Nothing => return Routed::Taken,
            },
            Line::Send => Wish::Send,
            Line::Clear => {
                self.asking = Some(false);
                return Routed::Taken;
            }
            Line::Note(at) => match outbox.entries().get(at) {
                Some(entry) => Wish::Open(entry.note.id.clone()),
                None => return Routed::Taken,
            },
            Line::Shown => Wish::Shown,
            Line::AutoSend => Wish::AutoSend,
        })
    }

    fn pick(&mut self, outbox: &mut Outbox) -> Routed {
        let refused =
            |to: &To| choice_of(to, outbox.agents()).is_some_and(|choice| outbox.refuses(choice));
        let Some(to) = self.picking.take_if(|to| !refused(to)) else {
            return Routed::Taken;
        };
        let gone = choice_of(&to, outbox.agents()).is_none();
        if gone || &to == outbox.to() {
            return Routed::Taken;
        }
        outbox.choose(to);
        Routed::Wish(Wish::Chose)
    }

    fn answer(&mut self, clear: bool) -> Routed {
        self.asking = None;
        if clear {
            Routed::Wish(Wish::Clear)
        } else {
            Routed::Taken
        }
    }

    /// What `event` means while the list is open. `cells` is where the last frame
    /// drew it, and `None` on a pane too small for it: then only `Esc` is the
    /// list's, for the history list's reason.
    pub fn route(
        &mut self,
        event: &Event,
        cells: Option<&NotesCells>,
        outbox: &mut Outbox,
        now: Instant,
    ) -> Routed {
        // An event can come before a frame has drawn the notes as they are now.
        self.settle(outbox);
        match event {
            Event::Key(key) if key.kind == KeyEventKind::Release => Routed::Taken,
            // Quit and redraw answer everywhere; the question keeps the rest.
            Event::Key(key) if key.modifiers.contains(KeyModifiers::CONTROL) => match key.code {
                KeyCode::Char('c' | 'l') => Routed::Through,
                _ if self.asking.is_some() && cells.is_some() => Routed::Taken,
                _ => Routed::Through,
            },
            Event::Key(key) if cells.is_none() => match key.code {
                KeyCode::Esc => Routed::Wish(Wish::Close),
                _ => Routed::Through,
            },
            Event::Key(key) if self.asking.is_some() => self.question_key(key),
            Event::Key(key) if self.picking.is_some() => self.pick_key(key, outbox),
            Event::Key(key) => self.key(key, outbox),
            // A pointer moving only lights what it is over, which the regions say.
            Event::Mouse(mouse) if mouse.kind == MouseEventKind::Moved => Routed::Through,
            Event::Mouse(mouse) => match cells {
                Some(cells) if self.asking.is_some() => self.question_mouse(mouse, cells),
                // Aimed at a question that has closed since the frame.
                Some(cells) if cells.answers.is_some() => Routed::Taken,
                Some(cells) if self.picking.is_some() => self.pick_mouse(mouse, cells, outbox, now),
                Some(cells) => self.mouse(mouse, cells, outbox, now),
                None => Routed::Through,
            },
            _ => Routed::Through,
        }
    }

    fn key(&mut self, key: &KeyEvent, outbox: &Outbox) -> Routed {
        // Shift and an arrow scroll the file list, as they do over every menu.
        if key.modifiers.contains(KeyModifiers::SHIFT)
            && matches!(key.code, KeyCode::Up | KeyCode::Down)
        {
            return Routed::Through;
        }
        match key.code {
            KeyCode::Esc => Routed::Wish(Wish::Close),
            KeyCode::Down => self.step(true, outbox),
            KeyCode::Up => self.step(false, outbox),
            KeyCode::Tab if outbox.entries().is_empty() && self.lead != Lead::Agents => {
                Routed::Taken
            }
            KeyCode::Tab => {
                self.go(0, outbox);
                self.open_picker(outbox);
                self.clicked = None;
                Routed::Taken
            }
            KeyCode::Left | KeyCode::Right
                if matches!(self.line(outbox), Line::Shown | Line::AutoSend) =>
            {
                self.act(outbox)
            }
            KeyCode::Char(' ') | KeyCode::Enter => self.act(outbox),
            KeyCode::Char('s') => self.one(outbox),
            KeyCode::Char('x') | KeyCode::Delete | KeyCode::Backspace => match self.line(outbox) {
                Line::Note(at) => match outbox.entries().get(at) {
                    Some(entry) => Routed::Wish(Wish::Remove(entry.note.id.clone())),
                    None => Routed::Taken,
                },
                _ => Routed::Taken,
            },
            _ => Routed::Through,
        }
    }

    fn pick_at(&mut self, at: usize, outbox: &Outbox) {
        self.picking = Some(to_at(at, outbox.agents()));
    }

    fn pick_key(&mut self, key: &KeyEvent, outbox: &mut Outbox) -> Routed {
        let last = outbox.agents().len();
        let at = self.picking(outbox).unwrap_or(0);
        match key.code {
            KeyCode::Esc => self.picking = None,
            KeyCode::Down => self.pick_at((at + 1).min(last), outbox),
            KeyCode::Up => self.pick_at(at.saturating_sub(1), outbox),
            KeyCode::Tab => self.pick_at(if at == last { 0 } else { at + 1 }, outbox),
            KeyCode::Char(' ') | KeyCode::Enter => return self.pick(outbox),
            _ => {
                self.picking = None;
                return Routed::Through;
            }
        }
        Routed::Taken
    }

    /// Every key is the question's, so one meant for the list cannot clear it.
    fn question_key(&mut self, key: &KeyEvent) -> Routed {
        let clear = self.asking.unwrap_or(false);
        match key.code {
            KeyCode::Left | KeyCode::Right | KeyCode::Up | KeyCode::Down | KeyCode::Tab => {
                self.asking = Some(!clear);
                Routed::Taken
            }
            KeyCode::Char(' ') | KeyCode::Enter => self.answer(clear),
            KeyCode::Esc => self.answer(false),
            _ => Routed::Taken,
        }
    }

    fn mouse(
        &mut self,
        mouse: &MouseEvent,
        cells: &NotesCells,
        outbox: &Outbox,
        now: Instant,
    ) -> Routed {
        let (x, y) = (mouse.column, mouse.row);
        let inside = cells.list.covers(x, y);
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) if inside => {
                let Some(line) = cells.line_at(y) else {
                    return Routed::Taken;
                };
                // The cells can be newer than the frame the press was aimed at.
                let line = match line {
                    Line::Note(at) => Line::Note((at + self.top).saturating_sub(cells.layout.top)),
                    line => line,
                };
                let Some(stop) = self.stop_drawn(line, outbox) else {
                    return Routed::Taken;
                };
                self.go(stop, outbox);
                if !cells.on_word(x, y) || line == Line::Empty && self.lead == Lead::Connect {
                    return self.act(outbox);
                }
                if matches!(line, Line::Send | Line::Empty) {
                    self.open_picker(outbox);
                    self.clicked = Some(now);
                    return Routed::Taken;
                }
                self.one(outbox)
            }
            MouseEventKind::Down(_) if !inside => Routed::Wish(Wish::Close),
            MouseEventKind::ScrollDown if inside => self.step(true, outbox),
            MouseEventKind::ScrollUp if inside => self.step(false, outbox),
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => Routed::Through,
            _ if inside => Routed::Taken,
            _ => Routed::Through,
        }
    }

    fn pick_mouse(
        &mut self,
        mouse: &MouseEvent,
        cells: &NotesCells,
        outbox: &mut Outbox,
        now: Instant,
    ) -> Routed {
        let (x, y) = (mouse.column, mouse.row);
        let Some(over) = cells.agents.filter(|over| over.covers(x, y)) else {
            if matches!(mouse.kind, MouseEventKind::Down(_)) {
                let twice = self
                    .clicked
                    .is_some_and(|at| now.saturating_duration_since(at) < DOUBLE_CLICK);
                if !(twice && cells.on_word(x, y)) {
                    self.picking = None;
                }
            }
            return Routed::Taken;
        };
        let last = outbox.agents().len();
        let at = self.picking(outbox).unwrap_or(0);
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let Some(drawn) = &self.drawn else {
                    return Routed::Taken;
                };
                let line = over.row_at(y);
                let line = line.map(|offset| drawn.agents_top + usize::from(offset));
                let line = line.and_then(|line| pick_lines(&drawn.agents).get(line).copied());
                if let Some(PickLine::Choice(choice)) = line {
                    self.picking = Some(to_at(choice, &drawn.agents));
                    return self.pick(outbox);
                }
            }
            MouseEventKind::ScrollDown => self.pick_at((at + 1).min(last), outbox),
            MouseEventKind::ScrollUp => self.pick_at(at.saturating_sub(1), outbox),
            _ => {}
        }
        Routed::Taken
    }

    fn question_mouse(&mut self, mouse: &MouseEvent, cells: &NotesCells) -> Routed {
        match cells.answer_at(mouse.column, mouse.row) {
            Some(clear) if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) => {
                self.answer(clear)
            }
            _ => Routed::Taken,
        }
    }
}
