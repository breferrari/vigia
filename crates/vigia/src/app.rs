//! Everything the shell remembers between frames, and the arithmetic on it.

use std::time::{Duration, Instant};

use ratatui_textarea::Input;
use vigia_core::{Counted, Frame, Highlighter, History, Note, Reading, Result, Samples};

use crate::input::{Action, Pointing};
use crate::memory;
use crate::menu::{Caret, Claude, Menu, PROTOCOLS, Row, Settings, TABS};
use crate::notes::{NoteBox, NoteDrag};
use crate::notes_list::Lead;
use crate::positions::{self, Places, Positions};
use crate::post::Advice;
use crate::render::{Body, Chrome, Mode, NoteCount};
use crate::view::{Anchor, Position, View, Viewport, rows_in};

/// Completed frames the status bar's p99 is taken over.
const FRAME_SAMPLES: usize = 128;

/// Rows kept over a note's line when the notes list goes to it.
pub(crate) const NOTE_LEAD: usize = 3;

/// What the footer says where the reading has no commit to flip. *Places* rather
/// than commits, because this fires under `since`, where `B`'s top rows are the live
/// pane and the branch point; and the gesture comes first because the footer clips a
/// notice from the right, which leaves it eighteen columns in the forties.
const NOTHING_TO_READ: &str = "B lists places; only reads one";

/// Where the pane stands and when, as one frame draws it.
///
/// One argument rather than two because the position and the clock are one subject:
/// the token spells the first and the list's ages are measured from the second.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stood<'p> {
    /// Where the frame this chrome describes is standing.
    ///
    /// The position rather than the word it draws, because the chrome needs two
    /// answers off it and the word can only give the first. Deriving both here is
    /// what stops a header saying `only` beside an empty state naming a range.
    pub standing: &'p vigia_core::Standing,
    /// Now, in seconds since the epoch, for the ages the list draws. Passed in rather
    /// than read where it is drawn: a clock read twice in one frame gives two rows
    /// different ideas of the present.
    pub now: i64,
}

/// Where the reader has asked the pane to stand, before anything resolves it.
///
/// Not a [`Standing`] outright, because two of the three answers are requests
/// rather than positions: the branch point is a repository question and this type
/// answers none of those, and coming home names no commit at all. A row of the
/// position list arrives already resolved, since the walk that drew it is what
/// found the commit.
///
/// [`Standing`]: vigia_core::Standing
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Asked {
    /// The live pane.
    #[default]
    Current,
    /// Everything since the branch point, wherever that turns out to be.
    BranchPoint,
    /// Everything since a commit a row named.
    At(vigia_core::Standing),
}

/// Where the reader stood and read in one worktree, kept while the pane is in
/// another.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Kept {
    asked: Asked,
    position: Position,
    /// Where in a wrapped line `position` is, for a pane of another width.
    cut: Option<(Position, crate::view::Cut)>,
    following: bool,
    seen: Option<vigia_core::Landmark>,
}

impl Kept {
    /// This, keeping `old`'s last-held commit where this has none: a switch
    /// that failed leaves the list empty, which is not the reader's.
    #[must_use]
    pub fn over(mut self, old: Option<&Self>) -> Self {
        if self.seen.is_none() {
            self.seen = old.and_then(|old| old.seen.clone());
        }
        self
    }

    /// This, read from `position`.
    #[must_use]
    pub const fn read_at(mut self, position: Position) -> Self {
        self.position = position;
        self.cut = None;
        self
    }

    /// Where it was read from.
    #[must_use]
    pub const fn position(&self) -> Position {
        self.position
    }
}

/// Which of `frame`'s files `anchor`'s line is in, of the run it was drawn in.
fn file_of(anchor: &Anchor, frame: &Frame) -> Option<usize> {
    frame
        .files()
        .iter()
        .position(|file| file.origin == anchor.origin && file.paths().any(|it| it == anchor.path))
}

/// A track fraction resolved against a count, saturating at the last index.
fn scaled(at: u32, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    ((u64::from(at) * count as u64) / u64::from(crate::input::TRACK_SCALE)) as usize
}

/// The bytes a gesture asked to send, and what the footer calls them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sending {
    /// The bytes for the clipboard.
    pub text: String,
    /// What the footer names them.
    pub said: String,
}

impl Sending {
    /// Selected lines, named by how many. **Lines and not rows**: a wrapped line
    /// is several rows and one line, and the count names what was sent.
    fn lines(lines: &[String]) -> Self {
        Self {
            said: crate::menu::lines(lines.len()).into_owned(),
            text: lines.join("\n"),
        }
    }
}

/// How far a shell has got through its opening two frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Paint {
    /// Nothing drawn yet; the next frame draws plain.
    Never,
    /// The plain frame is on screen and a coloured one is owed.
    Plain,
    /// Every frame from here parses.
    Coloured,
}

/// What a message on the footer is: its colour and how it arrives and leaves.
/// Carried rather than derived, since one call site produces two of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Voice {
    /// An act of the reader's, answering.
    Said,
    /// Unasked-for, and nothing is wrong.
    Arrived,
    /// Something went wrong and the reader should know.
    Alert,
}

/// What pressing a toggle or the reset asks for. The value rows are the app's own.
fn flips(row: Row) -> Option<Action> {
    match row {
        Row::Toggle(setting) => Some(setting.action()),
        Row::Reset => Some(Action::MenuReset),
        Row::Protocol | Row::Glyphs | Row::Updates | Row::Claude | Row::Cleanup => None,
    }
}

/// The value rows as the environment sets them.
struct MenuEnv {
    protocol: usize,
    updates: bool,
    glyphs: usize,
    held: Held,
}

/// Which value rows an environment variable holds, read once.
#[derive(Debug, Clone, Copy, Default)]
struct Held {
    pictures: bool,
    updates: bool,
    glyphs: bool,
}

fn menu_env(lookup: impl Fn(&str) -> Option<String>) -> MenuEnv {
    let pictures = crate::colour::override_of(&lookup, "VIGIA_PICTURES").map(|(_, v)| v);
    let protocol = pictures
        .as_deref()
        .and_then(|v| crate::config::PICTURES.iter().position(|w| *w == v));
    let update = crate::colour::override_of(&lookup, "VIGIA_UPDATE").map(|(_, v)| v);
    // An unreadable value was refused before the takeover.
    let glyphs = crate::Glyphs::forced_index(&lookup).ok().flatten();
    MenuEnv {
        protocol: protocol.unwrap_or(0),
        updates: update.as_deref() != Some("off"),
        glyphs: glyphs.unwrap_or(0),
        held: Held {
            pictures: protocol.is_some(),
            updates: update.is_some(),
            glyphs: glyphs.is_some(),
        },
    }
}

/// A place in a file whose diff has not landed.
#[derive(Debug, Clone)]
struct Sought {
    path: String,
    /// Where the pane was put meanwhile. Anywhere else, the reader has moved.
    at: Position,
    goal: Goal,
}

#[derive(Debug, Clone)]
enum Goal {
    Note(Box<Note>),
    /// A step up that reached the file, from where it began in the file at
    /// `below`, `above` rows of the screen under the file it reached.
    Rise {
        from: Position,
        below: Option<String>,
        above: usize,
        rows: usize,
    },
}

/// Steps the next collect resolves, up when negative.
#[derive(Debug, Clone, Copy)]
struct Owed {
    from: Position,
    rows: isize,
    /// Where the pane was put meanwhile. Anywhere else, a jump replaced them.
    at: Position,
}

/// The shell's state.
#[derive(Debug, Clone)]
pub struct App {
    /// Whether a changed image may draw its pictures, which the shell sets once
    /// from the terminal's colour depth.
    pictures: bool,
    /// What `auto` picked, once the terminal has answered.
    protocol_auto: Option<crate::pictures::Picked>,
    /// The device cell pictures are sized at, which the shell sets once the
    /// terminal's is known.
    picture_cell: crate::pictures::Cell,
    /// Top of the viewport.
    position: Position,
    /// What the footer should say instead of the key hints, and its short form
    /// for a footer too narrow for it.
    notice: Option<(String, Option<String>)>,
    /// Shown over `notice` rather than into it: a confirmation must not be erased
    /// by the next tick, nor bury a warning with no expiry. Deadline and voice ride along.
    flash: Option<(String, Instant, Voice)>,
    /// A flash's short form, kept by its whole form.
    flash_narrow: Option<(String, String)>,
    /// Asked for and not sent yet.
    sending: Option<Sending>,
    /// Rows the drag has washed, as offsets into the collected rows.
    selecting: Option<(usize, usize)>,
    /// Whether the last collect resolved that span; the release resolves its own.
    resolved: bool,
    /// Whether the viewport moves itself to what just changed.
    following: bool,
    /// Whether listed paths carry a file-type icon. Config only; no gesture.
    icons: bool,
    /// Whether listed paths are OSC 8 hyperlinks. Config only; on by default.
    links: bool,
    /// The picture protocol row, as an index into [`PROTOCOLS`].
    protocol: usize,
    /// The update row.
    updates: bool,
    held: Held,
    /// The glyph row, as an index into [`crate::config::GLYPHS`].
    glyphs: usize,
    /// The rung `auto` stands for on this terminal.
    glyphs_auto: crate::Glyphs,
    /// Whether `Reset to defaults` ran since the shell last asked.
    reset: bool,
    /// Lines of the config file this version does not use, as the shell last
    /// counted them, or why the file does not parse.
    unused: std::result::Result<usize, String>,
    /// Whether `Clean up config` ran since the shell last asked.
    cleanup: bool,
    /// What the `Claude Code` row says, and whether a press on it waits for
    /// the shell.
    claude: Claude,
    claude_pressed: bool,
    claude_asked: u64,
    /// Whether the footer said that `m` fixes the setup.
    claude_next: bool,
    /// Whether the reader has asked for the list beside the diff. What the pane
    /// can give is [`Body::rail`].
    rail: bool,
    /// Whether the diff shows one file at a time (`s`). Which file is
    /// [`Self::position`]'s.
    single: bool,
    /// Whether the body is the file list alone, with no diff under it (`o`).
    /// What the pane can give is [`Body::overview`].
    overview: bool,
    /// Whether a too-wide content line continues on the row below (`w`).
    wrap: bool,
    /// The reader's notes as the store last listed them, placed by every collect.
    notes: Vec<Note>,
    /// Whether the note rows are drawn under their lines (`c`); the marks stay.
    notes_shown: bool,
    /// Whether Enter sends a new note, rather than keep it.
    auto_send: bool,
    /// The box the reader is typing a note into, or one still drawn while it
    /// leaves; `None` when the pane has no mode.
    note_box: Option<NoteBox>,
    /// The notes list, when it is open.
    notes_list: Option<crate::notes_list::NotesList>,
    /// Whether the diff last drawn takes notes, which a past commit does not.
    takes_notes: bool,
    /// The caret of the question before quitting, while it is asked.
    quitting: Option<bool>,
    /// The list in the header: every note, its agent, and who the next send goes to.
    outbox: crate::outbox::Outbox,
    /// The notes as the footer counts them, from the last collect.
    note_count: NoteCount,
    /// Where the last frame stood when it drew the diff's last row.
    end: Option<Position>,
    /// What the last frame measured the diff by, for a drag on its bar.
    measure: crate::view::Measure,
    /// Where each row the last frame drew opens, from its top.
    steps: Vec<Position>,
    owed: Option<Owed>,
    /// The top of the last frame, and how it cut the line there.
    cut: Option<(Position, crate::view::Cut)>,
    /// The place on screen since files were being counted, and the largest line
    /// number its line-number column was made for.
    numbered: Option<(Position, u32)>,
    /// What the last whole count gave.
    last_whole: Option<crate::view::Whole>,
    /// Where the last scroll step put the top, which later frames keep rather
    /// than trim back to the end of the diff, until one draws that end.
    kept: Option<Position>,
    /// Whether the reader has asked for the staged run (`a`).
    staged: bool,
    /// Where the reader has asked the pane to stand, which `b` toggles and a row
    /// of the position list names outright. Resolving a request is the shell's,
    /// for [`Asked`]'s reason.
    asked: Asked,
    /// How many files the staged run held on the last collect.
    staged_files: usize,
    /// Which page of the gestures sheet is drawn, and `None` when it is not.
    /// Retained between frames, or an agent's write dismisses it.
    sheet: Option<usize>,
    /// Where the reader is inside the config menu, or `None` while it is away.
    /// `SPEC.md` §11.2 B22.
    menu: Option<Caret>,
    /// Rows the config menu's window has on this pane, from [`Body::menu_rows`].
    menu_rows: usize,
    /// Where the reader is inside the position list, or `None` while it is away.
    positions: Option<positions::Caret>,
    /// Rows that list's window has on this pane, from [`Body::positions_rows`].
    positions_rows: usize,
    /// The reading `Tab` chose in the open list, over the pane's own.
    positions_reading: Option<Reading>,
    /// Where the reader is inside the worktree menu, or `None` while it is away.
    worktrees: Option<positions::Caret>,
    /// Whether there is another worktree for the menu to list. Without one `W`
    /// opens nothing, and an open menu closes.
    listable: bool,
    /// `W` pressed with nothing listed, for the shell to read the listing again.
    worktrees_asked: bool,
    /// The worktree menu's rows, and when their activity was read.
    worktree_rows: (
        std::sync::Arc<[crate::worktrees::MenuRow]>,
        std::time::Instant,
    ),
    /// The changed files of the worktree under the menu's cursor.
    worktree_files: Option<std::sync::Arc<vigia_core::Files>>,
    /// The worktree rows folded into the menu's last line.
    worktree_folded: Vec<crate::worktrees::MenuRow>,
    /// Whether the reader opened the folded line since the menu opened.
    worktree_unfolded: bool,
    /// The worktree the reader opened from the menu, until the shell takes it.
    switch: Option<std::path::PathBuf>,
    /// The worktree the pane was in before this one, which `-` opens.
    previous: Option<std::path::PathBuf>,
    /// Whether the menu opened and its first rows have not arrived.
    caret_unplaced: bool,
    /// The places it draws, walked by the shell because history is a repository
    /// question. Kept here so one frame's rows and the caret over them are one
    /// answer.
    places: Places,
    /// Whether the caret is still owed the row the pane is standing on.
    ///
    /// The rows are walked on the frame after the key, so a list opened on a pane that
    /// has never drawn one has nothing to land on yet. Owed rather than derived on
    /// demand, for [`App::landing`]'s reason: the answer arrives later than the ask, and
    /// deriving it every frame would drag the caret back under a reader who moved it.
    caret_owed: bool,
    /// Pages the sheet has on the pane last drawn for. One frame stale after a
    /// resize, which `sheet_plan` clamps.
    sheet_pages: usize,
    /// Whether the position was reached by scrolling rather than by a jump, which
    /// licenses the viewport to back up and fill the pane. Pinned `G` sets it true on
    /// purpose; see its arm.
    anchored: bool,
    /// The last path a tick named, kept while disengaged so `f` can jump to it.
    newest: Option<String>,
    /// Whether the next frame owes the position its row. Following may not diff
    /// or `stat` (I4), so it names the file and [`View::collect`] finds the row.
    landing: bool,
    /// Where the pane was sent in a file a worker is still reading. It is found
    /// again when the diff lands.
    sought: Option<Sought>,
    /// First file the pinned list shows. Carried so `J` survives a redraw.
    list_top: usize,
    /// Whether the list's window is still the diff's to move. `J` takes it over
    /// and anything moving the diff hands it back.
    list_follows: bool,
    /// Rows the pinned list had on the frame last drawn, which `J` clamps to.
    list_rows: usize,
    /// Whether the watch is still live, which the header draws as a word.
    mode: Mode,
    /// What recent frames cost, which the status bar draws the p99 of.
    frames: Samples,
    /// How far this shell has got through its opening two frames.
    paint: Paint,
    /// Resident set size as of the last frame that sampled it. Stored because
    /// [`App::chrome`] is built more than once per frame.
    memory: Option<u64>,
}

impl Default for App {
    /// Hand-written because [`Samples`] takes its capacity at construction.
    fn default() -> Self {
        let env = menu_env(|key| std::env::var(key).ok());
        Self {
            pictures: false,
            protocol_auto: None,
            picture_cell: crate::pictures::BEFORE_CELL,
            position: Position::default(),
            notice: None,
            flash: None,
            flash_narrow: None,
            sending: None,
            selecting: None,
            resolved: false,
            following: false,
            rail: false,
            single: false,
            overview: false,
            staged: false,
            asked: Asked::default(),
            wrap: false,
            notes: Vec::new(),
            notes_shown: true,
            auto_send: true,
            note_box: None,
            notes_list: None,
            takes_notes: true,
            quitting: None,
            outbox: crate::outbox::Outbox::default(),
            note_count: NoteCount::default(),
            end: None,
            measure: crate::view::Measure::default(),
            steps: Vec::new(),
            owed: None,
            cut: None,
            numbered: None,
            last_whole: None,
            kept: None,
            icons: false,
            // OSC 8 degrades silently, so it costs nothing where unsupported.
            links: true,
            protocol: env.protocol,
            updates: env.updates,
            held: env.held,
            glyphs: env.glyphs,
            glyphs_auto: crate::Glyphs::default(),
            reset: false,
            unused: Ok(0),
            cleanup: false,
            claude: Claude::default(),
            claude_pressed: false,
            claude_asked: 0,
            claude_next: false,
            staged_files: 0,
            sheet: None,
            sheet_pages: 1,
            menu: None,
            menu_rows: 0,
            positions: None,
            worktrees: None,
            listable: false,
            worktrees_asked: false,
            worktree_rows: (std::sync::Arc::new([]), std::time::Instant::now()),
            worktree_files: None,
            worktree_folded: Vec::new(),
            worktree_unfolded: false,
            switch: None,
            previous: None,
            caret_unplaced: false,
            positions_rows: 0,
            positions_reading: None,
            places: Places::default(),
            caret_owed: false,
            anchored: false,
            list_top: 0,
            list_follows: true,
            list_rows: 0,
            newest: None,
            landing: false,
            sought: None,
            mode: Mode::default(),
            paint: Paint::Never,
            frames: Samples::new(FRAME_SAMPLES),
            memory: None,
        }
    }
}

impl App {
    /// A shell looking at the top of the diff, and following (I5).
    pub fn new() -> Self {
        Self {
            following: true,
            ..Self::default()
        }
    }

    /// [`App::new`] with the view toggles a reader's config file asked for.
    pub fn configured(config: &crate::Config) -> Self {
        Self::configured_in(config, |key| std::env::var(key).ok())
    }

    /// [`App::configured`] with the environment read through `lookup`.
    #[doc(hidden)]
    pub fn configured_in(config: &crate::Config, lookup: impl Fn(&str) -> Option<String>) -> Self {
        let env = menu_env(&lookup);
        let shipped = Self::new();
        let held = env.held;
        Self {
            // The environment holds a row over the file.
            protocol: if held.pictures {
                env.protocol
            } else {
                config.pictures
            },
            updates: if held.updates {
                env.updates
            } else {
                config.update
            },
            glyphs: if held.glyphs {
                env.glyphs
            } else {
                config.glyphs
            },
            held,
            rail: config.rail,
            single: config.single,
            overview: config.overview,
            wrap: config.wrap,
            notes_shown: config.notes,
            auto_send: config.auto_send,
            measure: crate::view::Measure::default(),
            steps: Vec::new(),
            owed: None,
            cut: None,
            numbered: None,
            last_whole: None,
            kept: None,
            staged: config.staged,
            following: config.follow,
            icons: config.icons,
            links: config.links,
            ..shipped
        }
    }

    /// A shell already past its opening two frames, so the next one colours.
    #[doc(hidden)]
    pub fn past_first_paint() -> Self {
        Self {
            paint: Paint::Coloured,
            ..Self::new()
        }
    }

    /// Whether a coloured frame is owed for the plain one already on screen.
    pub fn owes_repaint(&self) -> bool {
        self.paint == Paint::Plain
    }

    /// Record what one whole frame cost, once it is on screen.
    pub fn record_frame(&mut self, cost: Duration) {
        self.frames.push(cost);
    }

    /// Read this process's resident set size for the frame about to be drawn.
    pub fn sample_memory(&mut self) {
        self.memory = memory::resident();
    }

    /// Where the viewport currently starts.
    pub fn position(&self) -> Position {
        self.position
    }

    /// Whether the viewport is moving itself to what just changed.
    pub fn following(&self) -> bool {
        self.following
    }

    /// The message the footer is carrying, if any.
    pub fn notice(&self) -> Option<&str> {
        self.flash
            .as_ref()
            .map(|(message, _, _)| message.as_str())
            .or(self.notice.as_ref().map(|(wide, _)| wide.as_str()))
    }

    /// The voice it is carrying that in.
    pub fn voice(&self) -> Option<Voice> {
        self.flash
            .as_ref()
            .map(|(_, _, voice)| *voice)
            .or_else(|| self.notice.as_ref().map(|_| Voice::Alert))
    }

    /// Show `message` over what the footer holds, until `until`.
    pub fn flash(&mut self, message: impl Into<String>, until: Instant, voice: Voice) {
        self.flash = Some((message.into(), until, voice));
    }

    /// The message flashed over the footer, without a standing warning in its
    /// place.
    pub fn flashed(&self) -> Option<&str> {
        self.flash.as_ref().map(|(message, _, _)| message.as_str())
    }

    /// When the message on the footer stops being owed the line, if there is one.
    pub fn flash_until(&self) -> Option<Instant> {
        self.flash.as_ref().map(|(_, until, _)| *until)
    }

    /// Stop showing it. The shell decides when, since a spent message is still
    /// drawn while it leaves.
    pub fn clear_flash(&mut self) {
        self.flash = None;
    }

    /// Record that the watch has stopped, so the header stops claiming
    /// otherwise. Called *with* [`App::warn`], which carries the cause: state
    /// belongs on the header and advice on the footer.
    pub fn watch_lost(&mut self) {
        self.mode = Mode::Lost;
    }

    /// Record that a watch is armed. After a lost one, the reason it was lost
    /// goes too: a pane parked at a commit has no walk to clear it.
    pub fn watching(&mut self) {
        if std::mem::take(&mut self.mode) == Mode::Lost {
            self.clear_notice();
        }
    }

    /// Record that something went wrong without giving up the screen. A runtime
    /// measured in days makes every transient failure a certainty.
    pub fn warn(&mut self, message: impl Into<String>) {
        self.notice = Some((message.into(), None));
    }

    /// [`App::warn`], with a short form for a narrow footer.
    pub fn warn_fitted(&mut self, wide: String, narrow: String) {
        self.notice = Some((wide, Some(narrow)));
    }

    /// Which rows the next collect resolves, from the loop that holds the pointer.
    pub fn select(&mut self, span: Option<(usize, usize)>) {
        self.selecting = span;
        if span.is_none() {
            // The answer goes with the span: the resolve below only runs on a collect.
            self.resolved = false;
        }
    }

    /// Whether the last collect resolved the span it was given to any lines.
    pub fn holds_a_selection(&self) -> bool {
        self.resolved
    }

    /// Queue `lines`, replacing rather than adding: one send leaves a batch, so a
    /// release over blank rows retires the one before it. An empty write clears.
    pub fn send(&mut self, lines: &[String]) {
        self.sending = lines
            .iter()
            .any(|line| !line.is_empty())
            .then(|| Sending::lines(lines));
    }

    /// Taken, so what was asked for is sent once.
    pub fn take_sending(&mut self) -> Option<Sending> {
        self.sending.take()
    }

    /// Drop the current message, because the frame it described has passed.
    pub fn clear_notice(&mut self) {
        self.notice = None;
    }

    /// Take the session `id` out of the open box's cycle.
    pub fn box_drop_target(&mut self, id: &str) {
        if let Some(open) = self.open_mut() {
            open.drop_target(id);
        }
    }

    /// Say `message` in place of the flash, for as long as that had left.
    pub fn reword_flash(&mut self, message: String) {
        if let Some((flashed, _, _)) = &mut self.flash {
            *flashed = message;
        }
    }

    /// A short form for the flash `wide`, where the footer cannot hold it.
    pub fn flash_narrow(&mut self, wide: String, narrow: String) {
        self.flash_narrow = Some((wide, narrow));
    }

    /// Tell the menu what `auto` picked.
    pub fn detected_protocol(&mut self, picked: crate::pictures::Picked) {
        self.protocol_auto = Some(picked);
    }

    /// Let a changed image draw its pictures, or stop it.
    pub fn draw_pictures(&mut self, pictures: bool) {
        self.pictures = pictures;
    }

    /// Size pictures at `cell` device pixels a cell.
    pub fn picture_cell(&mut self, cell: crate::pictures::Cell) {
        self.picture_cell = cell;
    }

    /// Whether a changed image draws its pictures.
    pub fn draws_pictures(&self) -> bool {
        self.pictures
    }

    /// Whether the reader has asked for the staged run.
    pub fn staged(&self) -> bool {
        self.staged
    }

    /// Where the reader has asked the pane to stand.
    pub fn asked(&self) -> &Asked {
        &self.asked
    }

    /// The reading the open list's `show` line chooses: `Tab`'s, or the pane's.
    #[must_use]
    pub fn list_reading(&self) -> Reading {
        self.positions_reading.unwrap_or_else(|| self.reading())
    }

    /// Which of the two readings of a position is on. Derived from the request and
    /// never kept beside it: a second copy is how a token saying one word and a list
    /// titled with the other come about.
    #[must_use]
    pub fn reading(&self) -> Reading {
        match &self.asked {
            Asked::Current | Asked::BranchPoint => Reading::Since,
            Asked::At(standing) => standing.reading(),
        }
    }

    /// Put the request somewhere, and owe the caret its row while a list is open.
    ///
    /// Every path that moves where the pane stands comes through here: the key, a
    /// refusal, a failed walk, and a base lost under a pane standing at one. Which row
    /// the caret is on is the list's only mark for where the pane stands, so a standing
    /// that moves under an open box and leaves the caret behind points at the wrong
    /// row.
    pub fn stands(&mut self, asked: Asked) {
        self.asked = asked;
        self.caret_owed = self.positions.is_some();
    }

    /// Owe the caret its row, for a caller that moved the rows rather than the standing.
    pub const fn owe_caret(&mut self) {
        self.caret_owed = true;
    }

    /// The pane moved somewhere else and the walk that took it there succeeded.
    ///
    /// [`Action::ToggleStaged`]'s reason one step out: the file set changed
    /// wholesale, so the row the pane was on names an unrelated file in the new
    /// one. Separate from the keypress because the walk is the shell's, and a
    /// press that resolved nothing has moved the reader nowhere.
    pub fn stood(&mut self) {
        self.position = Position::default();
        self.unstep();
    }

    /// Replace the notes the next collect places, with what the store lists.
    pub fn set_notes(&mut self, notes: Vec<Note>) {
        self.notes = notes;
    }

    /// The notes and agents the list in the header shows.
    pub const fn outbox(&self) -> &crate::outbox::Outbox {
        &self.outbox
    }

    /// The same, to choose an agent or to be filled.
    pub const fn outbox_mut(&mut self) -> &mut crate::outbox::Outbox {
        &mut self.outbox
    }

    /// The notes the next collect places.
    pub fn notes(&self) -> &[Note] {
        &self.notes
    }

    /// Open the box under `anchor`, holding `existing`'s text when the line
    /// already carries a note. From here until Enter, Esc or a press elsewhere,
    /// every key but `Ctrl+L` is the box's.
    pub fn open_box(&mut self, anchor: Anchor, existing: Option<&Note>) {
        let post = existing.and_then(|note| {
            let entries = self.outbox.entries();
            let entry = entries.iter().find(|entry| entry.note.id == note.id);
            entry.map(|entry| &entry.post)
        });
        let keeps = match existing {
            Some(_) => post == Some(&crate::outbox::Post::Held),
            None => !self.auto_send,
        };
        let open = NoteBox::open(anchor, existing).keeping(keeps);
        self.note_box = Some(match post {
            Some(crate::outbox::Post::With { agent, .. }) => open.with_agent(Some(agent.into())),
            None if existing.is_none() && !keeps => {
                let next = self.outbox.next_agent();
                open.with_choice(next.as_ref().map(Into::into))
            }
            _ => open,
        });
    }

    /// Follow the agent chosen for the next note after a read of the agents: to
    /// `heir`, which it went on as, or back to Auto once it has `ended`, with what
    /// the footer says then. A new note's box goes with it while it is blank.
    pub fn settle_choice(&mut self, heir: Option<String>, ended: bool) -> Option<String> {
        use crate::outbox::To;
        let next = self.outbox.next_agent()?;
        if self.outbox.target().is_some() {
            return None;
        }
        let agents = self.outbox.agents();
        if let Some(heir) = heir.filter(|id| agents.iter().any(|agent| &agent.id == id)) {
            self.outbox.choose(To::Named(heir));
            return None;
        }
        if !ended {
            return None;
        }
        self.outbox.choose(To::Auto);
        let open = self.open_mut().filter(|open| open.over().is_none());
        let moved = open.is_none_or(|open| open.end_choice(&next.session));
        Some(if moved {
            crate::notes::choice_ended_said(&next.name)
        } else {
            crate::notes::ended_said(&next.name)
        })
    }

    /// Whether the reader's hand is in the box, so the keys are its and follow
    /// holds the viewport still under it.
    pub fn box_open(&self) -> bool {
        self.note_box.as_ref().is_some_and(NoteBox::is_open)
    }

    /// The box, open or leaving, for the frame that draws it.
    pub fn note_box(&self) -> Option<&NoteBox> {
        self.note_box.as_ref()
    }

    /// The note a box still on screen holds, when `anchor` is the line it was
    /// opened on. It stands in for that note, so the line stops being marked
    /// and a press landing while the box leaves would otherwise find nothing.
    pub fn box_over(&self, anchor: &Anchor) -> Option<&Note> {
        let open = self.note_box.as_ref()?;
        if open.anchor() != anchor {
            return None;
        }
        let id = open.over()?;
        self.notes.iter().find(|note| note.id == id)
    }

    /// The box while the reader's hand is still in it: one leaving is drawn
    /// and takes nothing.
    fn open_mut(&mut self) -> Option<&mut NoteBox> {
        self.note_box.as_mut().filter(|open| open.is_open())
    }

    /// Hand the open box one key; `true` when the text changed.
    pub fn box_edit(&mut self, input: Input) -> bool {
        self.open_mut().is_some_and(|open| open.edit(input))
    }

    /// The sessions the open box can send to.
    pub fn set_box_sessions(&mut self, sessions: Vec<crate::notes::Recipient>) {
        if let Some(open) = self.open_mut() {
            open.set_targets(sessions);
        }
    }

    /// The one session the open box can send to, which works elsewhere.
    pub fn set_box_elsewhere(&mut self, session: crate::notes::Recipient) {
        if let Some(open) = self.open_mut() {
            open.set_target_elsewhere(session);
        }
    }

    /// Take the agents that have `ended`, for the notes and the open box, and for
    /// the box alone those that are `silent`, which it does not send to either.
    /// `true` when they are to be read again, as [`crate::outbox::Outbox::set_ended`]
    /// says.
    pub fn set_ended(
        &mut self,
        ended: std::collections::HashSet<String>,
        silent: std::collections::HashSet<String>,
    ) -> bool {
        let spared = self.outbox.set_ended(&ended);
        if let Some(open) = self.open_mut() {
            open.set_ended(&(&ended | &silent) - &spared);
        }
        !spared.is_empty()
    }

    /// Aim the open box at the session `now`, which the agent `was` went on as.
    pub fn box_follow(&mut self, was: &str, now: &str) {
        let known = self.outbox.agents().iter().find(|agent| agent.id == now);
        let label = known.map(|agent| agent.name.clone());
        if let (Some(label), Some(open)) = (label, self.open_mut()) {
            let id = now.to_owned();
            open.follow(was, crate::notes::Recipient { id, label });
        }
    }

    /// Take the store's `entries`. The open box goes with its note to the agent
    /// that has it now.
    pub fn set_entries(&mut self, entries: Vec<crate::outbox::Entry>) {
        let over = self.note_box().and_then(NoteBox::over).map(str::to_owned);
        let holder = |outbox: &crate::outbox::Outbox| outbox.holder(over.as_deref()?).cloned();
        let was = holder(&self.outbox);
        self.outbox.set_entries(entries);
        let now = holder(&self.outbox);
        if let (Some(was), Some(now), Some(open)) = (was, now, self.open_mut())
            && was.session != now.session
        {
            open.follow(&was.session, (&now).into());
        }
    }

    /// Tab in the open box: `false` when there is no session to choose.
    pub fn box_step_aim(&mut self) -> bool {
        self.open_mut().is_some_and(crate::notes::NoteBox::step_aim)
    }

    /// Insert pasted text into the open box.
    pub fn box_paste(&mut self, text: &str) -> bool {
        self.open_mut().is_some_and(|open| open.paste(text))
    }

    /// Take the open box, which is Enter: its rows go with it on this frame.
    pub fn take_box(&mut self) -> Option<NoteBox> {
        self.note_box.take_if(|open| open.is_open())
    }

    /// Send the open box away, which is Esc: the keys are the pane's again now,
    /// and the rows stay drawn until `until` while they leave.
    pub fn close_box(&mut self, until: Instant) {
        if let Some(open) = self.open_mut() {
            open.close(until);
        }
    }

    /// Drop a box whose leaving has ended. It answers nothing where the ledger's
    /// settle answers what moved: the box is in no list a collect is handed.
    pub fn settle_box(&mut self, now: Instant) {
        let ended = self
            .note_box
            .as_ref()
            .and_then(NoteBox::ends_in)
            .is_some_and(|until| now >= until);
        if ended {
            self.note_box = None;
        }
    }

    /// When the leaving box has its rows dropped, if one is leaving.
    pub fn box_ends_in(&self) -> Option<Instant> {
        self.note_box.as_ref().and_then(NoteBox::ends_in)
    }

    /// The chrome for this frame.
    pub fn chrome(
        &self,
        worktree: &str,
        branch: Option<&str>,
        stood: Stood<'_>,
        pointing: Pointing,
        elsewhere: Counted,
        root: &str,
    ) -> Chrome {
        let Stood { standing, now } = stood;
        let reading = standing.reading();
        let live = reading.is_live();
        let Pointing {
            pressed,
            gripped,
            hovered,
            scrolling,
            selected,
            noting,
        } = pointing;
        Chrome {
            pressed,
            selected,
            noting,
            // `Some` even at zero: that is the only acknowledgment pressing
            // `a` on a worktree with nothing staged can give. Under `only` the run is
            // not walked, so the header counts nothing rather than a run it has not.
            staged: (self.staged && live).then_some(self.staged_files),
            elsewhere,
            gripped,
            hovered,
            scrolling,
            notes: self.note_count,
            worktree: worktree.to_owned(),
            branch: branch.map(str::to_owned),
            drift: None,
            position: standing.label(),
            reading,
            mode: self.mode,
            notice: self.notice().map(str::to_owned),
            notice_narrow: match &self.flash {
                Some((flashed, _, _)) => self
                    .flash_narrow
                    .as_ref()
                    .filter(|(wide, _)| wide == flashed)
                    .map(|(_, narrow)| narrow.clone()),
                None => self.notice.as_ref().and_then(|(_, narrow)| narrow.clone()),
            },
            voice: self.voice(),
            // The flag is kept and the word is not drawn: `f` reaches nothing while
            // the pane stands at a commit, so the indicator would name a mode that is
            // not acting. Kept, so it returns as it was when the reading goes back.
            following: self.following && live,
            rail: self.rail,
            overview: self.overview,
            icons: self.icons,
            links: self.links,
            root: root.to_owned(),
            sheet: self.sheet,
            now,
            positions: self.positions.map(|caret| Positions {
                caret,
                places: self.places.clone(),
                reading: self.list_reading(),
                before: self.places.before(caret.at),
            }),
            menu: self.menu.map(|caret| Menu {
                caret,
                settings: self.settings(),
                refused: self.unused.as_ref().err().cloned(),
                claude: self.claude.clone(),
            }),
            worktrees: self.worktrees.map(|caret| crate::worktrees::WorktreeMenu {
                caret,
                rows: std::sync::Arc::clone(&self.worktree_rows.0),
                now: self.worktree_rows.1,
                files: self.worktree_files.clone(),
                folded: self.worktree_folded.len(),
                previous: self.previous.clone(),
            }),
            tray: crate::notes_list::Tray {
                held: self.outbox.held(),
                total: self.outbox.entries().len(),
                offered: live && (self.notes_shown || self.notes_list.is_some()),
            },
            notes_list: self
                .notes_list
                .as_ref()
                .map(|list| crate::notes_list::NotesMenu {
                    list: {
                        // The agents can have been read since it was settled.
                        let mut list = list.clone();
                        list.lead = self.lead();
                        list
                    },
                    outbox: self.outbox.clone(),
                    shown: self.notes_shown,
                    auto_send: self.auto_send,
                }),
            quitting: self.quitting,
            frame: self.frames.percentile(0.99),
            memory: self.memory,
            pulse: None,
        }
    }

    /// The rung the pane draws with: the row's choice, or what `auto` stands for.
    #[must_use]
    pub fn glyphs(&self) -> crate::Glyphs {
        crate::Glyphs::named(self.glyphs).unwrap_or(self.glyphs_auto)
    }

    /// Tell the pane what `auto` stands for on this terminal.
    pub fn detected_glyphs(&mut self, glyphs: crate::Glyphs) {
        self.glyphs_auto = glyphs;
    }

    /// Every toggle the config menu draws, as the pane stands.
    #[must_use]
    pub fn settings(&self) -> Settings {
        Settings {
            follow: self.following,
            rail: self.rail,
            single: self.single,
            overview: self.overview,
            staged: self.staged,
            wrap: self.wrap,
            notes: self.notes_shown,
            auto_send: self.auto_send,
            icons: self.icons,
            links: self.links,
            protocol: self.protocol,
            protocol_env: self.held.pictures,
            protocol_auto: self.protocol_auto,
            updates: self.updates,
            updates_env: self.held.updates,
            glyphs: self.glyphs,
            glyphs_env: self.held.glyphs,
            glyphs_auto: self.glyphs_auto,
            unused: self.unused.as_ref().ok().copied(),
        }
    }

    /// Take the shell's count of the config file's unused lines.
    pub fn set_unused(&mut self, unused: std::result::Result<usize, String>) {
        self.unused = unused;
    }

    /// Whether `Clean up config` ran since the shell last asked.
    pub const fn take_cleanup(&mut self) -> bool {
        std::mem::replace(&mut self.cleanup, false)
    }

    /// Number a read of Claude Code's setup, for [`App::set_claude`] to know
    /// the last one asked for.
    pub const fn ask_claude(&mut self) -> u64 {
        self.claude_asked += 1;
        self.claude_asked
    }

    /// Take the answer to the read numbered `asked`, and what a press came to
    /// when one asked for it. An answer to an earlier read is dropped: it can
    /// end after the press that made it wrong. Returns why the press was
    /// refused, for the footer: a short pane draws no description.
    pub fn set_claude(
        &mut self,
        asked: u64,
        setup: crate::setup::Setup,
        fixed: Option<crate::setup::Fixed>,
    ) -> Option<String> {
        if asked != self.claude_asked {
            return None;
        }
        let refused = fixed.as_ref().filter(|fixed| !fixed.refused.is_empty());
        let refused = refused.map(|fixed| fixed.refused.join("; "));
        self.claude = Claude {
            setup: Some(setup),
            fixing: false,
            fixed,
        };
        refused
    }

    /// Whether the next `m` opens the menu on the `Claude Code` row, which the
    /// footer says after a note no agent got.
    pub const fn point_at_claude(&mut self, next: bool) {
        self.claude_next = next;
    }

    /// Whether a press on the `Claude Code` row is being carried out.
    #[must_use]
    pub const fn fixing_claude(&self) -> bool {
        self.claude.fixing
    }

    /// Whether the reader asked for the setup to be completed since the shell
    /// last asked. The row says it is being done from here on.
    pub const fn take_claude(&mut self) -> bool {
        std::mem::replace(&mut self.claude_pressed, false)
    }

    /// The menu row the caret is on, while the menu is open.
    #[must_use]
    pub fn menu_row(&self) -> Option<Row> {
        let caret = self.menu?;
        crate::menu::rows(caret.tab).get(caret.at).copied()
    }

    /// Put the window where the caret is, which is what a pane too short needs.
    fn settle_menu(&mut self) {
        let rows = self.menu_rows;
        if let Some(caret) = self.menu.as_mut() {
            caret.top = caret.window(rows);
        }
    }

    /// The same, for the position list, whose row count is its own.
    fn settle_positions(&mut self) {
        let (rows, of) = (self.positions_rows, self.places.rows());
        let mut open = None;
        if let Some(mut caret) = self.positions {
            caret.at = caret.at.min(of.saturating_sub(1));
            if let Some(positions::Row::Commit(nth)) = self.places.row_at(caret.at) {
                open = Some(nth);
            }
            self.places.open_on(open);
            caret.top = self.places.window(caret, rows);
            self.positions = Some(caret);
        } else {
            self.places.open_on(open);
        }
    }

    /// The commits counted so far, by full id.
    pub fn set_counted(
        &mut self,
        counted: std::collections::HashMap<String, crate::commits::Counted>,
    ) {
        self.places.counted = counted;
        self.settle_positions();
    }

    /// The commits whose counts the list draws: those in its window, and the
    /// caret's.
    #[must_use]
    pub fn uncounted(&self) -> Vec<vigia_core::Landmark> {
        let fit = self.positions_rows;
        let Some(caret) = self.positions else {
            return Vec::new();
        };
        let places = &self.places;
        let top = places.window(caret, fit);
        let mut wanted: Vec<vigia_core::Landmark> = Vec::new();
        let mut take = |at: usize| {
            if let Some(positions::Row::Commit(nth)) = places.row_at(at)
                && let Some(commit) = places.commits.get(nth)
                && !places.counted.contains_key(&commit.id.to_string())
                && !wanted.iter().any(|held| held.id == commit.id)
            {
                wanted.push(commit.clone());
            }
        };
        take(caret.at);
        for line in top..top + fit {
            if let Some(at) = places.row_of_line(line) {
                take(at);
            }
        }
        wanted
    }

    /// The page of the gestures sheet, when it is drawn.
    #[must_use]
    pub const fn sheet_page(&self) -> Option<usize> {
        self.sheet
    }

    /// Whether the position list is drawn.
    #[must_use]
    pub const fn positions_open(&self) -> bool {
        self.positions.is_some()
    }

    /// Whether the worktree menu is drawn.
    #[must_use]
    pub const fn worktrees_open(&self) -> bool {
        self.worktrees.is_some()
    }

    /// Say whether there is another worktree for the menu to list.
    pub fn set_listable(&mut self, any: bool) {
        self.listable = any;
        if !any {
            self.worktrees = None;
        }
    }

    /// The worktree under the menu's cursor, while it is open.
    #[must_use]
    pub fn worktree_at(&self) -> Option<&std::path::Path> {
        let caret = self.worktrees?;
        self.worktree_rows
            .0
            .get(caret.at)
            .map(|row| row.key.as_path())
    }

    /// How many rows the worktree menu has, and the file lines under its
    /// cursor, while it is open: what decides how tall it is drawn.
    #[must_use]
    pub fn worktree_rows(&self) -> Option<(usize, usize)> {
        let files = self
            .worktree_files
            .as_deref()
            .filter(|files| Some(files.key.as_path()) == self.worktree_at())
            .map_or(0, |files| files.rows.len() + usize::from(files.more > 0));
        self.worktrees.map(|_| (self.worktree_stops(), files))
    }

    /// The changed files of the worktree under the menu's cursor.
    pub fn set_worktree_files(&mut self, files: Option<vigia_core::Files>) {
        if self.worktree_files.as_deref() != files.as_ref() {
            self.worktree_files = files.map(std::sync::Arc::new);
        }
    }

    /// The worktree menu's rows, with their activity read at `now`. The cursor
    /// stays on the worktree it was on, wherever its row moved to.
    pub fn set_worktree_rows(
        &mut self,
        rows: Vec<crate::worktrees::MenuRow>,
        now: std::time::Instant,
    ) {
        self.worktree_rows.1 = now;
        self.fold_worktrees(rows);
        if self.caret_unplaced && !self.worktree_rows.0.is_empty() {
            self.caret_unplaced = false;
            // On the first worktree being written, else the pane's own.
            let written = self
                .worktree_rows
                .0
                .iter()
                .position(|row| row.opens() && row.live(now));
            if let Some(caret) = self.worktrees.as_mut() {
                caret.at = written.unwrap_or(0);
            }
        }
    }

    /// The worktree `-` opens, which the shell keeps across switches.
    pub fn set_previous(&mut self, previous: Option<std::path::PathBuf>) {
        self.previous = previous;
    }

    /// The worktree `-` opens.
    pub fn previous(&self) -> Option<&std::path::PathBuf> {
        self.previous.as_ref()
    }

    /// The worktree asked for, taken once.
    pub fn take_switch(&mut self) -> Option<std::path::PathBuf> {
        self.switch.take()
    }

    /// Where the reader stands and reads in this worktree, to keep while the
    /// pane is in another.
    #[must_use]
    pub fn kept(&self) -> Kept {
        Kept {
            asked: self.asked.clone(),
            position: self.position,
            cut: self.cut,
            following: self.following,
            seen: self.places.seen.clone(),
        }
    }

    /// Leave the worktree the pane was in: every overlay and the note box
    /// close, and what was drawn from it goes.
    pub fn leave_worktree(&mut self) {
        self.claude = Claude::default();
        self.claude_pressed = false;
        self.claude_next = false;
        self.close_overlays();
        self.worktrees_asked = false;
        self.mode = Mode::default();
        self.clear_notice();
        self.note_box = None;
        self.notes.clear();
        self.outbox = crate::outbox::Outbox::default();
        self.places = Places::default();
        self.worktree_rows.0 = std::sync::Arc::new([]);
        self.worktree_folded.clear();
        self.worktree_files = None;
        self.unstep();
        self.cut = None;
        self.last_whole = None;
    }

    /// Put back where the reader stood and read in the worktree the pane is
    /// entering. The shell walks the frame to `asked` first, then calls
    /// [`App::restore_place`].
    pub fn restore_asked(&mut self, kept: &Kept) {
        self.stands(kept.asked.clone());
    }

    /// The scroll and follow kept with [`App::restore_asked`]'s standing.
    pub fn restore_place(&mut self, kept: &Kept) {
        self.position = kept.position;
        self.cut = kept.cut;
        self.following = kept.following;
        self.places.seen.clone_from(&kept.seen);
    }

    /// The scroll alone, for a standing found after the pane came back.
    pub const fn read_at(&mut self, position: Position) {
        self.position = position;
    }

    /// Hold the newest commit the open list has, once it has one. A last-held
    /// commit not on that page marks nothing for this open, rather than
    /// marking rows as later pages bring it in.
    pub fn hold_newest(&mut self) {
        if self.places.newest.is_none() && !self.places.commits.is_empty() {
            self.places.newest = self.places.commits.first().cloned();
            let places = &self.places;
            if let Some(seen) = &places.seen
                && !places.commits.iter().any(|commit| commit.id == seen.id)
            {
                self.places.seen = None;
            }
        }
    }

    /// The list closed: what it held is no longer new.
    pub fn mark_seen(&mut self) {
        if let Some(commit) = self.places.commits.first() {
            self.places.seen = Some(commit.clone());
        }
        self.places.newest = None;
    }

    /// The branch point's ref's commits not on HEAD, once counted.
    pub fn set_ahead(&mut self, ahead: Option<u32>) {
        self.places.ahead = ahead;
    }

    /// The caret's stops in the worktree menu: its rows, then the folded line.
    fn worktree_stops(&self) -> usize {
        self.worktree_rows.0.len() + usize::from(!self.worktree_folded.is_empty())
    }

    /// Hide the rows that fold behind the last line. Once the reader opens it
    /// they stay at the end until the menu closes. The caret's own row never
    /// folds, and a caret whose row folds moves to the line.
    fn fold_worktrees(&mut self, rows: Vec<crate::worktrees::MenuRow>) {
        let now = self.worktree_rows.1;
        let held = self
            .worktrees
            .and_then(|caret| self.worktree_rows.0.get(caret.at))
            .map(|row| row.key.clone());
        let unfolded = self.worktree_unfolded;
        let (mut folded, mut shown): (Vec<_>, Vec<_>) = rows
            .into_iter()
            .partition(|row| row.folds(now) && (unfolded || Some(&row.key) != held.as_ref()));
        if unfolded {
            shown.append(&mut folded);
        }
        if let Some(caret) = self.worktrees.as_mut() {
            caret.at = match held.and_then(|held| shown.iter().position(|row| row.key == held)) {
                Some(at) => at,
                None if !folded.is_empty() => shown.len(),
                None => caret.at.min(shown.len().saturating_sub(1)),
            };
        }
        self.worktree_folded = folded;
        self.worktree_rows.0 = shown.into();
    }

    /// Every row, the folded ones after the shown.
    fn worktree_all(&mut self) -> Vec<crate::worktrees::MenuRow> {
        let mut rows = self.worktree_rows.0.to_vec();
        rows.append(&mut self.worktree_folded);
        rows
    }

    /// Open the worktree menu over nothing else, its caret to be placed.
    fn open_worktrees(&mut self) {
        self.close_overlays();
        self.worktrees = Some(positions::Caret::default());
        self.worktree_unfolded = false;
        self.caret_unplaced = true;
        let rows = self.worktree_all();
        self.set_worktree_rows(rows, self.worktree_rows.1);
    }

    /// Whether `W` asked for a listing there was none of, taken once.
    pub fn take_worktrees_asked(&mut self) -> bool {
        std::mem::take(&mut self.worktrees_asked)
    }

    /// Open the worktree menu `W` asked for once the listing found one, unless
    /// another overlay or a note box opened meanwhile.
    pub fn worktrees_found(&mut self) {
        let free = self.sheet.is_none()
            && self.menu.is_none()
            && self.positions.is_none()
            && self.notes_list.is_none()
            && self.note_box.is_none();
        if self.listable && free && self.worktrees.is_none() {
            self.open_worktrees();
        }
    }

    /// Put every overlay away, since one is up at a time.
    fn close_overlays(&mut self) {
        self.sheet = None;
        self.menu = None;
        self.positions = None;
        self.worktrees = None;
        self.close_notes_list();
    }

    /// The caret of the question before quitting, while it is asked: whether it is
    /// on the answer that quits.
    #[must_use]
    pub const fn asks_to_quit(&self) -> Option<bool> {
        self.quitting
    }

    /// Put that question up with its caret there, or away.
    pub const fn ask_to_quit(&mut self, caret: Option<bool>) {
        self.quitting = caret;
    }

    /// Whether the notes list is open.
    #[must_use]
    pub const fn notes_list_open(&self) -> bool {
        self.notes_list.is_some()
    }

    /// The open list's caret and what is open over it, for a layout to notice a
    /// change.
    #[must_use]
    pub const fn notes_list(&self) -> Option<&crate::notes_list::NotesList> {
        self.notes_list.as_ref()
    }

    /// Put the notes list away.
    pub fn close_notes_list(&mut self) {
        if self.notes_list.take().is_some() {
            self.outbox.show(false);
        }
    }

    /// What `event` means to the open notes list, last drawn at `cells`.
    pub fn notes_list_event(
        &mut self,
        event: &ratatui::crossterm::event::Event,
        cells: Option<&crate::input::NotesCells>,
        now: std::time::Instant,
    ) -> crate::notes_list::Routed {
        let lead = self.lead();
        match self.notes_list.as_mut() {
            Some(list) => {
                list.lead = lead;
                list.route(event, cells, &mut self.outbox, now)
            }
            None => crate::notes_list::Routed::Through,
        }
    }

    /// What the first line of the notes list does with no notes in it.
    fn lead(&self) -> Lead {
        // The agents stay while the reader is choosing among them.
        let picking = self.notes_list.as_ref();
        if picking.is_some_and(|list| list.picking(&self.outbox).is_some()) {
            return Lead::Agents;
        }
        let setup = self.claude.setup.as_ref();
        if !self.auto_send {
            Lead::Nothing
        } else if self.outbox.has_read()
            && self.outbox.agents().is_empty()
            && setup.is_some_and(|it| it.in_use && Advice::of(it, false) == Advice::Connect)
        {
            Lead::Connect
        } else {
            Lead::Agents
        }
    }

    /// Whether `N` opens the notes list. A past commit takes no notes, so with
    /// none there is nothing to open there.
    #[must_use]
    pub fn opens_notes(&self, live: bool) -> bool {
        live || !self.outbox.entries().is_empty()
    }

    /// Bring the open list up to date with the notes.
    pub fn settle_notes_list(&mut self) {
        if !self.opens_notes(self.takes_notes) {
            self.close_notes_list();
        }
        let lead = self.lead();
        if let Some(list) = self.notes_list.as_mut() {
            list.lead = lead;
            list.settle(&self.outbox);
        } else if !self.auto_send && self.outbox.next_agent().is_some() {
            // Chosen at the send then, and nothing on screen names this one.
            self.outbox.choose(crate::outbox::To::Auto);
        }
    }

    /// Keep what the last frame drew the list with.
    pub fn notes_list_drawn(&mut self, cells: &crate::input::NotesCells) {
        if let Some(list) = self.notes_list.as_mut() {
            list.drew(cells, &self.outbox);
        }
    }

    /// Put `note`'s line near the top of the diff, or say that its file is not in
    /// it.
    pub fn show_note(&mut self, note: &Note, frame: &mut Frame) -> Result<bool> {
        let files = frame.files();
        let Some(file) = files
            .iter()
            .position(|file| file.paths().any(|it| it == note.path))
        else {
            return Ok(false);
        };
        let (_, diff) = frame.diff(file)?;
        let row = crate::view::note_row(diff, note);
        let owed = diff.freshness != vigia_core::Freshness::Current;
        self.following = false;
        self.stand_at(file, row.saturating_sub(NOTE_LEAD));
        self.sought = owed.then(|| Sought {
            path: diff.path.clone(),
            at: self.position,
            goal: Goal::Note(Box::new(note.clone())),
        });
        Ok(true)
    }

    /// Put row `row` of `file` at the top of the diff.
    fn stand_at(&mut self, file: usize, row: usize) {
        self.landing = false;
        self.list_follows = true;
        self.jump_to(file);
        self.position.row = row;
    }

    /// `held` with how often its line's text stands in the diff, counted once.
    pub fn counted(&self, held: NoteDrag, frame: &mut Frame) -> NoteDrag {
        if held.is_counted() {
            return held;
        }
        // A file that cannot be read says so when it is drawn.
        match file_of(held.press(), frame).and_then(|file| frame.diff(file).ok()) {
            Some((_, diff)) => {
                let rows = diff.rows_on(held.press().side);
                held.counted_in(&rows)
            }
            None => held,
        }
    }

    /// `held` from where its line stands in the diff now. `None` once the diff no
    /// longer has it.
    ///
    /// # Errors
    ///
    /// The file could not be read.
    pub fn held_now(&self, held: &NoteDrag, frame: &mut Frame) -> Result<Option<NoteDrag>> {
        let Some(file) = file_of(held.press(), frame) else {
            return Ok(None);
        };
        // A rename gives the rows another path.
        let path = frame.files()[file].path.clone();
        let (_, diff) = frame.diff(file)?;
        let line = held.line_in(&diff.rows_on(held.press().side));
        Ok(line.map(|line| held.clone().standing_at(&path, line)))
    }

    /// Put `anchor`'s line in the diff under `lead` rows, still following if the
    /// pane was.
    ///
    /// # Errors
    ///
    /// The file could not be read.
    pub fn show_line(&mut self, anchor: &Anchor, lead: usize, frame: &mut Frame) -> Result<()> {
        let Some(file) = file_of(anchor, frame) else {
            return Ok(());
        };
        let (_, diff) = frame.diff(file)?;
        let row = crate::view::note_row(diff, &crate::notes::pinned(anchor));
        self.stand_at(file, row.saturating_sub(lead));
        Ok(())
    }

    /// Put the pane where it was sent, once the worker has read that file,
    /// unless the reader has moved since.
    fn find_sought(&mut self, frame: &mut Frame) -> Result<()> {
        let Some(sought) = self.sought.take() else {
            return Ok(());
        };
        let holds = frame
            .files()
            .get(sought.at.file)
            .is_some_and(|file| file.path == sought.path);
        if self.position != sought.at || !holds {
            return Ok(());
        }
        if frame.diff(sought.at.file)?.1.freshness != vigia_core::Freshness::Current {
            self.sought = Some(sought);
            return Ok(());
        }
        match sought.goal {
            Goal::Note(note) => {
                self.show_note(&note, frame)?;
            }
            Goal::Rise {
                from,
                below,
                above,
                rows,
            } => {
                let (from, rows) = self.climb_from(from, below.as_ref(), above, rows, frame);
                if let Some(from) = from {
                    self.position = from;
                    self.rise(rows, frame)?;
                    self.kept = Some(self.position);
                } else {
                    let foot = rows_in(frame, sought.at.file)?;
                    self.position.row = foot.saturating_sub(rows);
                }
            }
        }
        Ok(())
    }

    /// Where its caret is, for the shell to resolve a pick against.
    #[must_use]
    pub fn positions_caret(&self) -> Option<positions::Caret> {
        self.positions
    }
    /// Put the places the list draws where the shell walked them.
    ///
    /// The caret is settled with them, because a page that grew or a branch point
    /// that stopped resolving changes how many rows there are.
    pub fn set_places(&mut self, places: Places) {
        self.edit_places(|held| *held = places);
    }

    /// The same, changing the places held.
    pub fn edit_places(&mut self, edit: impl FnOnce(&mut Places)) {
        // The branch point row is last, so new rows above it move its index.
        let on_point = self
            .positions
            .is_some_and(|caret| self.places.row_at(caret.at) == Some(positions::Row::Point));
        edit(&mut self.places);
        if on_point && let Some(caret) = self.positions.as_mut() {
            caret.at = self.places.rows() - 1;
        }
        // Only where the list holds the row: a checkout takes the pane's commit off
        // the branch the list walks without taking the pane off it, and a caret sent
        // to row 0 there marks a commit the reader is not at as the one they are.
        // Owed until then: the row can arrive in a later answer.
        if self.caret_owed
            && let Some(at) = self.standing_row()
            && let Some(caret) = self.positions.as_mut()
        {
            caret.at = at;
            self.caret_owed = false;
        }
        self.settle_positions();
    }

    /// What the list is drawing, so the shell can extend the walk it came from.
    #[must_use]
    pub fn places(&self) -> &Places {
        &self.places
    }

    /// The pane's view settings as a [`crate::Config`], less the `hide` the shell
    /// launched with, which no gesture reaches and the menu never writes.
    #[must_use]
    pub fn config(&self) -> crate::Config {
        let it = self.settings();
        crate::Config {
            follow: it.follow,
            rail: it.rail,
            single: it.single,
            overview: it.overview,
            staged: it.staged,
            wrap: it.wrap,
            notes: it.notes,
            auto_send: it.auto_send,
            icons: it.icons,
            links: it.links,
            pictures: it.protocol,
            glyphs: it.glyphs,
            update: it.updates,
            hide: None,
        }
    }

    /// Take `to`'s value for each key `named` takes, except a key the environment holds and
    /// `hide`, which the shell owns. `staged` goes through the toggle that walks it,
    /// so a walk that fails leaves it as it was.
    ///
    /// # Errors
    ///
    /// The staged walk failed.
    pub fn adopt(
        &mut self,
        to: &crate::Config,
        named: impl Fn(&str) -> bool,
        frame: &mut vigia_core::Frame,
        height: usize,
    ) -> vigia_core::Result<bool> {
        // Destructured with no `..`, so a new setting stops this compiling rather than
        // being silently left where it was.
        let crate::Config {
            follow,
            rail,
            single,
            overview,
            staged,
            wrap,
            notes,
            auto_send,
            icons,
            links,
            pictures,
            glyphs,
            update,
            hide: _,
        } = *to;
        for (key, field, value) in [
            ("follow", &mut self.following, follow),
            ("rail", &mut self.rail, rail),
            ("single", &mut self.single, single),
            ("overview", &mut self.overview, overview),
            ("wrap", &mut self.wrap, wrap),
            ("notes", &mut self.notes_shown, notes),
            ("auto-send", &mut self.auto_send, auto_send),
            ("icons", &mut self.icons, icons),
            ("links", &mut self.links, links),
        ] {
            if named(key) {
                *field = value;
            }
        }
        if named("pictures") && !self.held.pictures {
            self.protocol = pictures;
        }
        if named("glyphs") && !self.held.glyphs {
            self.glyphs = glyphs;
        }
        if named("update") && !self.held.updates {
            self.updates = update;
        }
        if named("staged") && self.staged != staged {
            return self.apply(Action::ToggleStaged, frame, height);
        }
        Ok(true)
    }

    /// What the menu changed since `was`, as the file's keys with their words, and
    /// whether a key the file lacks is added. `Reset to defaults` writes each key
    /// the environment does not hold as the pane now has it, which is the shipped
    /// value unless a walk refused it, and adds none, since an absent key is already
    /// the shipped value.
    pub fn menu_writes(
        &mut self,
        was: &crate::Config,
    ) -> (Vec<(&'static str, &'static str)>, bool) {
        if !std::mem::replace(&mut self.reset, false) {
            return (crate::config::changed(was, &self.config()), true);
        }
        let now = self.config();
        let held = self.held;
        let keys = crate::config::KEYS
            .iter()
            .chain(&crate::config::VALUES)
            .filter(|key| match **key {
                "pictures" => !held.pictures,
                "glyphs" => !held.glyphs,
                "update" => !held.updates,
                _ => true,
            })
            .filter_map(|key| Some((*key, crate::config::word_for(key, &now)?)))
            .collect();
        (keys, false)
    }

    /// Whether the config menu is drawn.
    #[must_use]
    pub const fn menu_open(&self) -> bool {
        self.menu.is_some()
    }

    /// The row a click `offset` rows down the drawn window landed on.
    fn menu_at(&self, offset: usize) -> Option<usize> {
        let caret = self.menu?;
        // A line under the `Claude Code` row that reads `no` is that row.
        if let Some(line) = crate::menu::claude_line(caret.tab, self.menu_rows, offset) {
            let broken = self.claude.lines().is_some_and(|lines| !lines[line].1);
            return (broken && self.claude.fixable())
                .then(|| crate::menu::rows(caret.tab).len() - 1);
        }
        let top = caret.window(self.menu_rows);
        (offset < self.menu_rows && crate::menu::rows(caret.tab).get(top + offset).is_some())
            .then_some(top + offset)
    }

    /// Change the caret's row: a value steps `by`, a toggle flips either way.
    fn change_menu(&mut self, by: isize, frame: &mut Frame, height: usize) -> Result<bool> {
        let Some(caret) = self.menu else {
            return Ok(true);
        };
        let Some(row) = crate::menu::rows(caret.tab).get(caret.at).copied() else {
            return Ok(true);
        };
        match row {
            Row::Protocol if !self.held.pictures => {
                self.protocol =
                    (self.protocol + PROTOCOLS.len()).wrapping_add_signed(by) % PROTOCOLS.len();
            }
            Row::Glyphs if !self.held.glyphs => {
                let words = crate::config::GLYPHS.len();
                self.glyphs = (self.glyphs + words).wrapping_add_signed(by) % words;
            }
            Row::Updates if !self.held.updates => self.updates = !self.updates,
            Row::Cleanup if self.unused.is_ok() => self.cleanup = true,
            Row::Claude if self.claude.fixable() => {
                self.claude.fixing = true;
                self.claude.fixed = None;
                self.claude_pressed = true;
            }
            _ => {}
        }
        match flips(row) {
            Some(action) => self.apply(action, frame, height),
            None => Ok(true),
        }
    }

    /// The row the pane is standing on, where the list opens, or `None` where the
    /// list does not hold it. Found by id rather than by a remembered index: the walk
    /// can have grown, and an index into a changed list names a different commit.
    fn standing_row(&self) -> Option<usize> {
        let wanted = |at: usize| match (&self.asked, self.places.row_at(at)) {
            (Asked::Current, Some(positions::Row::Current))
            | (Asked::BranchPoint, Some(positions::Row::Point)) => true,
            (Asked::At(standing), Some(positions::Row::Commit(nth))) => self
                .places
                .commits
                .get(nth)
                .is_some_and(|commit| Some(commit.id) == standing.at()),
            _ => false,
        };
        (0..self.places.rows()).find(|at| wanted(*at)).or_else(|| {
            // A commit under the branch point has no row, and the point's stands
            // for what is below it.
            let Asked::At(standing) = &self.asked else {
                return None;
            };
            let hidden = self.places.commits.get(self.places.branch()..)?;
            hidden
                .iter()
                .any(|commit| Some(commit.id) == standing.at())
                .then(|| self.places.rows() - 1)
        })
    }

    /// What standing the row at `at` asks for, under the reading the list is titled
    /// with, so a second commit does not put the reader quietly back in the other.
    fn asked_at(&self, at: usize) -> Option<Asked> {
        let reading = self.list_reading();
        match self.places.row_at(at)? {
            positions::Row::Current => Some(Asked::Current),
            positions::Row::Point => Some(Asked::BranchPoint),
            positions::Row::Commit(nth) => {
                let commit = self.places.commits.get(nth)?;
                let (at, named) = (commit.id, commit.named.clone());
                Some(Asked::At(match reading {
                    Reading::Since => vigia_core::Standing::From { at, named },
                    Reading::Only => vigia_core::Standing::Only { at, named },
                }))
            }
        }
    }

    /// The same for the position list, where every row is selectable.
    fn positions_at(&self, offset: usize) -> Option<usize> {
        let top = self.places.window(self.positions?, self.positions_rows);
        (offset < self.positions_rows)
            .then(|| self.places.row_of_line(top + offset))
            .flatten()
    }

    /// Record what changed most recently, and move to it if following (I5).
    pub fn follow(&mut self, path: &str, frame: &Frame) -> bool {
        self.changed(path);
        self.catch_up(frame)
    }

    /// Record what changed most recently, and stay where the pane is.
    pub fn changed(&mut self, path: &str) {
        // Stored even while disengaged, so `f` has somewhere to jump to.
        self.newest = Some(path.to_owned());
    }

    /// Move to what changed most recently, if following.
    pub fn catch_up(&mut self, frame: &Frame) -> bool {
        // Not while the reader's hand is in the box: a jump would carry the box
        // off the screen with the keys still its, and the next tick jumps anyway.
        self.following && !self.box_open() && self.jump_to_newest(frame)
    }

    /// Move the viewport to the newest changed file, if it is still one.
    fn jump_to_newest(&mut self, frame: &Frame) -> bool {
        let Some(newest) = self.newest.as_deref() else {
            return false;
        };
        // Linear over the changed files rather than the worktree, once per
        // tick: string comparison against a list already in memory.
        let Some(file) = frame
            .files()
            .iter()
            .position(|change| change.path == newest)
        else {
            return false;
        };
        self.jump_to(file);
        // On a diff running to several screens the heading and the change are
        // not the same place, and I5 promises the change.
        self.landing = true;
        // A jump moves the diff, so the map follows it again.
        self.list_follows = true;
        true
    }

    /// Whether the viewport still points at the file [`Self::newest`] names.
    /// The guard on an owed landing; see the call site in [`Self::view`].
    fn still_the_followed_file(&self, frame: &Frame) -> bool {
        let Some(newest) = self.newest.as_deref() else {
            return false;
        };
        frame
            .files()
            .get(self.position.file)
            .is_some_and(|change| change.path == newest)
    }

    /// Apply one intention.
    pub fn apply(&mut self, action: Action, frame: &mut Frame, height: usize) -> Result<bool> {
        // Once, above the match, rather than repeated in each arm that moves the view.
        if action.is_manual_scroll() {
            self.following = false;
            // And an owed landing is settled, which belongs here for the reason the
            // line above does.
            self.landing = false;
            // And the map is handed back.
            self.list_follows = true;
        }

        // Above the match rather than inside three arms, so the menu's rows go inert
        // with the keys: both arrive here as the same action.
        if !frame.is_live() && action.needs_the_working_tree() {
            return Ok(true);
        }

        match action {
            Action::Quit => return Ok(false),
            Action::AskQuit => self.quitting = Some(false),
            // `Esc` leaves the frontmost thing and never the program.
            Action::Escape if self.menu.is_some() => self.menu = None,
            Action::Escape if self.worktrees.is_some() => self.worktrees = None,
            Action::Escape if self.sheet.is_some() => self.sheet = None,
            Action::Escape if self.notes_list.is_some() => self.close_notes_list(),
            Action::Escape | Action::Redraw | Action::Refresh => {}
            // Re-engaging jumps rather than arming: `less +F` goes to the end when you
            // ask it to follow, and a reader who presses `f` is asking to see what
            // changed, not to wait for the next thing that does.
            Action::ToggleFollow => {
                self.following = !self.following;
                if self.following {
                    self.jump_to_newest(frame);
                } else {
                    // Disengaging settles an owed landing.
                    self.landing = false;
                }
            }
            // No jump, unlike follow. Re-engaging follow is a move as well as a state
            // change because a reader asking to follow is asking to see what changed.
            Action::ToggleRail => self.rail = !self.rail,
            // No jump and no clamp here, which is the arm doing the least of the three
            // and is deliberate.
            Action::ToggleSingle => self.single = !self.single,
            Action::ToggleOverview => self.overview = !self.overview,
            // The next frame finds the place in the line at the new width.
            Action::ToggleWrap => self.wrap = !self.wrap,
            // Display rows too, and the marks stay: a hidden note is still on its
            // line, and a click there still withdraws it.
            Action::ToggleNotes => self.notes_shown = !self.notes_shown,
            Action::ToggleAutoSend => self.auto_send = !self.auto_send,
            // The other toggle that changes what the frame walks, and the only
            // one that changes what it walks *against*. It moves nothing here: the
            // walk is the shell's, because a branch point is a repository question,
            // and a request that is refused or fails to walk must leave the reader
            // where they were rather than at the top of a run they never left.
            Action::ToggleStanding => {
                // Anywhere else comes home, so the key stays a toggle rather than
                // becoming a cycle once the list can name a third place.
                self.stands(match self.asked {
                    Asked::Current => Asked::BranchPoint,
                    Asked::BranchPoint | Asked::At(_) => Asked::Current,
                });
            }
            // The same place read the other way, so only what the diff is measured
            // *between* changes. A position with no commit in it has none to flip,
            // and the branch point's is a commit this branch did not make, so both
            // refuse rather than move a reader somewhere unasked. §11.1.
            Action::ToggleReading => {
                let flipped = match &self.asked {
                    Asked::At(standing) => standing.flipped().map(Asked::At),
                    Asked::Current | Asked::BranchPoint => None,
                };
                match flipped {
                    Some(asked) => self.stands(asked),
                    None => self.warn(NOTHING_TO_READ.to_owned()),
                }
                self.positions_reading = None;
            }
            // The one toggle that changes what the frame *walks*.
            Action::ToggleStaged => {
                let (was, had) = (self.staged, self.position);
                self.staged = !was;
                frame.show_staged(self.staged);
                self.position = Position::default();
                self.unstep();
                // And the frame is walked here, which no other toggle needs. A walk
                // that fails leaves the previous frame whole, so the state goes back
                // with it: `SPEC.md` §11.2 B22's menu draws this one as a word, and a
                // row reading `on` over a run the pane is not drawing is the
                // disagreement `stand` already refuses one gesture over.
                if let Err(e) = frame.advance() {
                    self.warn(e.to_string());
                    self.staged = was;
                    frame.show_staged(was);
                    // The viewport with it: the frame is the one the reader was
                    // already reading, so sending them to its first row would be
                    // this gesture moving them for a walk that never happened.
                    self.position = had;
                }
            }
            // No jump and no move at all, and unlike the toggles above it does not
            // even resize a region: it draws over rows the diff keeps.
            Action::ToggleSheet => {
                // One overlay at a time, from this side too. B22.
                let sheet = self.sheet;
                self.close_overlays();
                self.sheet = match sheet {
                    None => Some(0),
                    Some(page) if page + 1 < self.sheet_pages => Some(page + 1),
                    Some(_) => None,
                };
            }
            // The control means close, where `?` means the sheet, which is why B13
            // needs a second variant.
            Action::CloseSheet => self.sheet = None,
            // Neither reaches a key. The menu is the only gesture that flips them, which
            // is what B22 gives B18's two config-only settings.
            Action::ToggleIcons => self.icons = !self.icons,
            Action::ToggleLinks => self.links = !self.links,
            // Every row back to the shipped pane, apart from one an environment
            // variable holds.
            Action::MenuReset => {
                self.reset = true;
                return self.adopt(&crate::Config::default(), |_| true, frame, height);
            }
            // One overlay at a time, so opening either puts the other away. B22.
            Action::ToggleMenu => {
                let menu = self.menu;
                self.close_overlays();
                self.menu = match menu {
                    None if std::mem::take(&mut self.claude_next) => Some(Caret::on(Row::Claude)),
                    None => Some(Caret::default()),
                    Some(_) => None,
                };
                self.claude.fixed = None;
            }
            Action::CloseMenu => self.menu = None,
            Action::MenuMove(rows) => {
                if let Some(caret) = self.menu.as_mut() {
                    caret.at = caret.stepped(rows);
                }
                // Resolved here so the state and the screen agree about which rows are
                // drawn, which is `sheet_pages`' rule one overlay over.
                self.settle_menu();
            }
            Action::MenuFlip => return self.change_menu(1, frame, height),
            Action::MenuChange(by) => {
                // These are acts, not values: the arrows leave them alone.
                if !matches!(
                    self.menu_row(),
                    Some(Row::Reset | Row::Cleanup | Row::Claude)
                ) {
                    return self.change_menu(by, frame, height);
                }
            }
            Action::MenuTab(by) => {
                if let Some(caret) = self.menu {
                    let to =
                        caret.tab.wrapping_add_signed(by).wrapping_add(TABS.len()) % TABS.len();
                    self.menu = Some(caret.tabbed(to));
                }
            }
            Action::MenuTabTo(to) => {
                if let Some(caret) = self.menu {
                    self.menu = Some(caret.tabbed(to));
                }
            }
            // One overlay at a time, which is B22's rule, so opening this puts the
            // other two away.
            Action::TogglePositions => {
                let positions = self.positions;
                self.close_overlays();
                self.positions = match positions {
                    // Opened on the row the pane is standing on, so a list of
                    // destinations says where you are in no ink at all.
                    None => Some(positions::Caret {
                        at: self.standing_row().unwrap_or(0),
                        top: 0,
                    }),
                    Some(_) => None,
                };
                // And asked again once the rows arrive: pressing `b` then `B` opens the
                // list on a pane whose branch point row has not been walked yet, so the
                // row the pane stands on does not exist to land on.
                self.caret_owed = self.positions.is_some();
                self.positions_reading = None;
                self.settle_positions();
            }
            Action::ClosePositions => self.positions = None,
            // Only a commit has two readings.
            Action::PositionsReading(reading) => {
                let on_commit = self.positions.is_some_and(|caret| {
                    matches!(
                        self.places.row_at(caret.at),
                        Some(positions::Row::Commit(_))
                    )
                });
                if on_commit {
                    let flipped = match self.list_reading() {
                        Reading::Since => Reading::Only,
                        Reading::Only => Reading::Since,
                    };
                    self.positions_reading = Some(reading.unwrap_or(flipped));
                }
            }
            Action::ToggleWorktrees if self.listable => {
                if self.worktrees.is_some() {
                    self.worktrees = None;
                } else {
                    self.open_worktrees();
                }
            }
            Action::ToggleNotesList => {
                let open = self.notes_list.is_some();
                if !open && !self.opens_notes(frame.is_live()) {
                    return Ok(true);
                }
                self.close_overlays();
                if !open {
                    self.outbox.show(true);
                    let lead = self.lead();
                    let list = crate::notes_list::NotesList::opened(&self.outbox, lead);
                    self.notes_list = Some(list);
                }
            }
            // The shell's, which holds the store and the agents.
            Action::SendNotes => {}
            Action::ToggleWorktrees => self.worktrees_asked = true,
            Action::CloseWorktrees => self.worktrees = None,
            Action::WorktreesMove(rows) => {
                let stops = self.worktree_stops();
                if let Some(caret) = self.worktrees.as_mut() {
                    caret.at = caret.stepped(rows, stops);
                }
            }
            Action::WorktreesAt(stop) => {
                if let Some(caret) = self.worktrees.as_mut() {
                    caret.at = stop;
                }
                self.apply(Action::WorktreesPick, frame, height)?;
            }
            // Not while a note box, the config menu or the keys sheet is up: each
            // is a mode the key would leave without being asked to.
            Action::WorktreesPrevious => {
                if self.note_box.is_none()
                    && self.menu.is_none()
                    && self.sheet.is_none()
                    && let Some(previous) = self.previous.clone()
                {
                    self.switch = Some(previous);
                    self.worktrees = None;
                }
            }
            Action::WorktreesPick => {
                let fold = self.worktree_rows.0.len();
                let at = self.worktrees.map(|caret| caret.at);
                let row = at.and_then(|at| self.worktree_rows.0.get(at));
                if let Some(row) = row.filter(|row| row.opens()) {
                    self.switch = Some(row.key.clone());
                    self.worktrees = None;
                } else if at == Some(fold) && !self.worktree_folded.is_empty() {
                    // Opened in place: the caret stays where the line was, on
                    // the first worktree it held.
                    self.worktree_unfolded = true;
                    self.worktree_rows.0 = self.worktree_all().into();
                }
            }
            Action::PositionsMove(rows) => {
                let of = self.places.rows();
                // The reader has moved it, so it is no longer owed a row: landing it
                // again when the next page arrives would drag them back up.
                self.caret_owed = false;
                if let Some(caret) = self.positions.as_mut() {
                    caret.at = caret.stepped(rows, of);
                }
                // Resolved here for `MenuMove`'s reason: the state and the screen
                // have to agree about which rows are drawn.
                self.settle_positions();
            }
            Action::PositionsPick => {
                if let Some(asked) = self.positions.and_then(|caret| self.asked_at(caret.at)) {
                    // Closed before the standing moves, which is where this parts from
                    // the menu: a flip is one of several a reader makes and a place is
                    // the whole gesture, so leaving the box up would cover the body they
                    // just asked to look at, and a closed box owes its caret nothing.
                    self.positions = None;
                    self.stands(asked);
                }
            }
            Action::PositionsRow(offset) => {
                if let Some(at) = self.positions_at(usize::from(offset)) {
                    // The caret follows the pointer, so the mouse and the keyboard
                    // cannot disagree about which row is live.
                    if let Some(caret) = self.positions.as_mut() {
                        caret.at = at;
                    }
                    self.settle_positions();
                    return self.apply(Action::PositionsPick, frame, height);
                }
            }
            Action::MenuRow(offset) => {
                if let Some(at) = self.menu_at(usize::from(offset)) {
                    // The caret follows the pointer, so the mouse and the keyboard
                    // cannot disagree about which row is live.
                    if let Some(caret) = self.menu.as_mut() {
                        caret.at = at;
                    }
                    // The click landed on a drawn row, so the window already holds
                    // it, but settling here is what keeps that a fact rather than an
                    // unstated invariant `MenuMove` happens to maintain alone.
                    self.settle_menu();
                    return self.change_menu(1, frame, height);
                }
            }
            Action::Scroll(rows) => {
                self.scroll(rows, frame)?;
            }
            // Moves the window and nothing else, which is the whole of
            // `SPEC.md` §11.1's ruling: the diff does not move, follow is not
            // disengaged (see `Action::is_manual_scroll`), and `anchored` is
            // untouched because that word is about how the *diff's* position was
            // reached.
            Action::ScrollList(rows) => {
                self.browse(self.list_top.saturating_add_signed(rows), frame);
            }
            // Dragging the list's own bar. The fraction is resolved against the
            // changed-file count here rather than in `input`, which has no frame to
            // ask.
            Action::ListTo(at) => {
                // The same ceiling `browse` clamps with, for the same reason: the track
                // maps onto travel, and travel is how far the window can actually go
                // rather than how many files there are.
                let travel = crate::view::last_top(frame.files(), self.list_rows.max(1));
                self.browse(scaled(at, travel), frame);
            }
            // A click on a listed file, or one of the digits `1`-`6`.
            Action::ListRow(offset) => {
                // Resolved through the list's own plan, not by adding the offset to the
                // window's first file.
                let offset = usize::from(offset);
                if offset >= self.list_rows {
                    return Ok(true);
                }
                if let Some(file) =
                    crate::view::file_at(frame.files(), self.list_top, self.list_rows, offset)
                {
                    self.jump_to(file);
                }
            }
            // One rule: step the file index, land on the heading, do nothing when there
            // is no such file.
            Action::File(step) => {
                if let Some(file) = self.position.file.checked_add_signed(step)
                    && file < frame.files().len()
                {
                    self.jump_to(file);
                }
            }
            // Dragging the diff's bar, which counts rows, so this resolves a
            // row of the whole diff back into the file it falls inside and the
            // offset within it.
            Action::DiffTo(at) => self.diff_to(at, height, frame)?,
            // A page keeps one row of overlap, which is what stops a reader
            // losing their place at the seam between two screens.
            Action::Page(pages) => {
                self.step_by(pages, self.page(height).saturating_sub(1), frame)?;
            }
            // And a half page keeps none, which is not an inconsistency with the arm
            // above.
            Action::HalfPage(halves) => {
                self.step_by(halves, self.page(height) / 2, frame)?;
            }
            // The first row of what the reader can reach, which is the first changed
            // file unpinned and the pinned file's own heading under B16.
            Action::Top => {
                self.jump_to(if self.single { self.position.file } else { 0 });
            }
            // The last *file*, from its top, rather than the last row of the
            // whole diff. Finding that row would mean diffing every file to add
            // up their heights, which is the read I4 forbids.
            Action::Bottom => {
                if let Some(file) = self.pinned_file(frame) {
                    // `true`, unlike every other jump on this map, and it is what makes
                    // the resting row survive a stale height.
                    self.anchored = true;
                    self.unstep();
                    // The resting row rather than the file's height, and the difference
                    // is a whole batch of keystrokes.
                    let span = crate::view::span_in(frame, file)?;
                    self.position = Position {
                        file,
                        // Unchanged by B19, and that is a finding rather than an
                        // oversight.
                        row: span.saturating_sub(height),
                        under: 0,
                    };
                } else {
                    self.jump_to(frame.files().len().saturating_sub(1));
                }
            }
        }
        Ok(true)
    }

    /// The file a pin is on, resolved against the files that actually exist.
    /// Clamped rather than refused: [`vigia_core::Frame::rows_of`] panics on a
    /// stale index, and a monitor left open sits on a changed set that moves.
    fn pinned_file(&self, frame: &Frame) -> Option<usize> {
        let files = frame.files().len();
        (self.single && files > 0).then(|| self.position.file.min(files - 1))
    }

    /// Put the viewport at the top of `file`, which is what a jump means.
    fn jump_to(&mut self, file: usize) {
        self.anchored = false;
        self.unstep();
        self.position = Position {
            file,
            row: 0,
            under: 0,
        };
    }

    /// Move the list's window, and take the map over only if it moved.
    fn browse(&mut self, to: usize, frame: &Frame) {
        // The list's own ceiling, not `files - rows`.
        let bound = crate::view::last_top(frame.files(), self.list_rows.max(1));
        let moved = to.min(bound);
        if moved != self.list_top {
            self.list_top = moved;
            self.list_follows = false;
        }
    }

    /// Move `count` steps of `rows` each, for the actions measured in screens
    /// rather than in rows.
    fn step_by(&mut self, count: isize, rows: usize, frame: &mut Frame) -> Result<()> {
        let step = isize::try_from(rows.max(1)).unwrap_or(isize::MAX);
        self.scroll(count.saturating_mul(step), frame)
    }

    /// Move the top by `rows` rows of the screen, from where it stands or from
    /// what earlier steps still owe: several keys can land between two frames.
    fn scroll(&mut self, rows: isize, frame: &mut Frame) -> Result<()> {
        // At the end a step down has nowhere to go, and taking it backs a short
        // pane up a screenful.
        if rows > 0 && self.end == Some(self.position) {
            return Ok(());
        }
        self.anchored = true;
        // No row under the file to count a climb into it from: its foot is
        // where the steps are taken once it is read.
        let foot = self.single || self.position.file + 1 >= frame.files().len();
        if let Some(sought) = &mut self.sought
            && let Goal::Rise { rows: owed, .. } = &mut sought.goal
            && foot
            && rows < 0
            && sought.at == self.position
        {
            *owed += rows.unsigned_abs();
            return Ok(());
        }
        let (from, owed) = self.owed_from(frame)?;
        self.position = from;
        let rows = owed.saturating_add(rows);
        match rows.cmp(&0) {
            std::cmp::Ordering::Equal => {}
            std::cmp::Ordering::Greater => self.down(rows.unsigned_abs()),
            std::cmp::Ordering::Less => self.rise(rows.unsigned_abs(), frame)?,
        }
        self.kept = Some(self.position);
        Ok(())
    }

    /// Where the steps no frame has resolved began, and how many they are. A
    /// step up into a file still being read is one of them.
    fn owed_from(&mut self, frame: &mut Frame) -> Result<(Position, isize)> {
        if let Some(sought) = self.sought.take_if(|sought| sought.at == self.position)
            && let Goal::Rise {
                from,
                below,
                above,
                rows,
            } = sought.goal
            && let (Some(from), rows) = self.climb_from(from, below.as_ref(), above, rows, frame)
        {
            return Ok((from, 0isize.saturating_sub_unsigned(rows)));
        }
        Ok(self
            .take_owed()
            .map_or((self.position, 0), |owed| (owed.from, owed.rows)))
    }

    /// Where a climb of `rows` from `from`, in the file at `below`, is counted
    /// from now, and its rows. With another file there now, it is the foot of
    /// the file it reached, and with the pin on it or nothing under it there is
    /// no place to name that.
    fn climb_from(
        &self,
        from: Position,
        below: Option<&String>,
        above: usize,
        rows: usize,
        frame: &Frame,
    ) -> (Option<Position>, usize) {
        let files = frame.files();
        if !self.single && files.get(from.file).map(|file| &file.path) == below {
            return (Some(from), rows);
        }
        let next = Position {
            file: self.position.file + 1,
            ..Position::default()
        };
        let next = (!self.single && next.file < files.len()).then_some(next);
        (next, rows.saturating_sub(above).max(1))
    }

    /// The steps owed, unless a jump replaced them.
    fn take_owed(&mut self) -> Option<Owed> {
        self.owed.take().filter(|owed| owed.at == self.position)
    }

    /// Forget what a scroll step left for the next collect, for a gesture that
    /// puts the viewport somewhere itself.
    fn unstep(&mut self) {
        self.owed = None;
        self.kept = None;
        self.numbered = None;
    }

    /// Step down through the last frame's steps, from wherever among them the
    /// position is. The collect finds the rows past them.
    fn down(&mut self, by: usize) {
        let mut left = by;
        if let Some(at) = self.steps.iter().position(|step| *step == self.position) {
            let to = (at + by).min(self.steps.len() - 1);
            self.position = self.steps[to];
            left -= to - at;
        }
        self.owed = (left > 0).then(|| Owed {
            from: self.position,
            rows: isize::try_from(left).unwrap_or(isize::MAX),
            at: self.position,
        });
    }

    /// Step up through the rows of the top line first. The rest go up as rows of
    /// the diff, and the collect finds the step they owe.
    fn rise(&mut self, by: usize, frame: &mut Frame) -> Result<()> {
        if by <= self.position.under {
            self.position.under -= by;
            return Ok(());
        }
        let from = self.position;
        self.position.under = 0;
        // Rows of the diff are fewer than its wrapped lines take, so the walk back
        // can reach an unread file the step does not.
        let unread = self.up(by - from.under, frame)?;
        let next = self.position.file + 1;
        let above = match unread {
            Some(_) => crate::view::rows_between(frame, next, from, self.measure)?,
            None => 0,
        };
        if unread.is_some() && by <= above {
            self.position = Position {
                file: next,
                ..Position::default()
            };
        } else if let Some(path) = unread {
            let below = frame.files().get(from.file);
            self.sought = Some(Sought {
                path,
                at: self.position,
                goal: Goal::Rise {
                    from,
                    below: below.map(|file| file.path.clone()),
                    above,
                    rows: by,
                },
            });
            return Ok(());
        }
        self.owed = Some(Owed {
            from,
            rows: 0isize.saturating_sub_unsigned(by),
            at: self.position,
        });
        Ok(())
    }

    /// Resolve a drag on the diff's bar into a position: the row of the screen
    /// whose thumb is under the pointer.
    fn diff_to(&mut self, at: u32, height: usize, frame: &mut Frame) -> Result<()> {
        let single = self.pinned_file(frame);
        let total = crate::view::extent(frame, single, self.measure)?;
        // A bar held since before the count, with no total to place the pointer in.
        if single.is_none() && frame.churn()?.is_none() {
            return Ok(());
        }
        self.unstep();
        // As a scroll is, so a drag to the end rests on the last screenful.
        self.anchored = true;
        let target = if at >= crate::input::TRACK_SCALE {
            // Past the end, which the collect clamps.
            total
        } else {
            scaled(at, total.saturating_sub(height))
        };
        self.position = crate::view::seek(frame, target, single, self.measure)?;
        self.kept = Some(self.position);
        Ok(())
    }

    /// Clamps the walk-back index: it reaches the frame before the collect can.
    /// The path of a file never read, where the walk stops short at one.
    fn up(&mut self, rows: usize, frame: &mut Frame) -> Result<Option<String>> {
        // The upper clamp B16 needs, and the only one that cannot live in the walk.
        // Scrolling *down* overruns into a row number `View::collect` resolves, so the
        // pin is enforced there by the walk simply not advancing.
        if self.single {
            self.position.row = self.position.row.saturating_sub(rows);
            return Ok(None);
        }
        // The walk back reaches the frame before anything has clamped, so it panics on
        // a stale index without the clamp below.
        let files = frame.files().len();
        if files == 0 {
            self.position = Position::default();
            return Ok(None);
        }
        self.position.file = self.position.file.min(files - 1);
        // A large file is worth the wait here: its foot is where this goes.
        frame.open_window()?;
        let mut left = rows;
        loop {
            if left <= self.position.row {
                self.position.row -= left;
                return Ok(None);
            }
            // Everything this file can absorb is absorbed; the rest comes out of
            // the ones above it.
            left -= self.position.row;
            if self.position.file == 0 {
                self.position.row = 0;
                return Ok(None);
            }
            self.position.file -= 1;
            // One past the previous file's last row, so consuming the next step
            // lands on that last row rather than one before it.
            self.position.row = rows_in(frame, self.position.file)?;
            let (change, diff) = frame.diff(self.position.file)?;
            if diff.freshness == vigia_core::Freshness::Pending {
                return Ok(Some(change.path.clone()));
            }
        }
    }

    /// Collect the rows this screen needs, and keep where they came from.
    pub fn view(
        &mut self,
        frame: &mut Frame,
        highlighter: &mut Highlighter,
        history: &History,
        body: Body,
    ) -> Result<View> {
        frame.open_window()?;
        self.find_sought(frame)?;
        // Refused is settled, not deferred, and taking it out of the clear below is
        // what makes that true.
        let owed = self.landing && self.still_the_followed_file(frame);
        // Recorded here because this is the one call every frame makes with the
        // pane's own layout in hand. `?` advancing needs to know which page is
        // the last, and `Action` carries no pane; see [`App::sheet_pages`].
        if let Some(pages) = body.sheet_pages {
            self.sheet_pages = pages;
            // And the page is clamped to what this pane has, so the state and the
            // screen agree about which page is up.
            if let (true, Some(page)) = (pages > 0, self.sheet) {
                self.sheet = Some(page.min(pages - 1));
            }
        }
        let steps = self.take_owed();
        let numbered = self
            .numbered
            .take()
            .filter(|(at, _)| *at == self.position && steps.is_none())
            .map(|(_, largest)| largest);
        let fall = steps.map_or(0, |owed| owed.rows.max(0).unsigned_abs());
        let rise = steps
            .filter(|owed| owed.rows < 0)
            .map(|owed| (owed.from, owed.rows.unsigned_abs()))
            .or_else(|| (self.kept == Some(self.position)).then_some((self.position, 0)));
        let stood = rise.map_or(self.position, |(from, _)| from);
        let cut = self.cut.filter(|(at, _)| *at == stood).map(|(_, cut)| cut);
        let auto = self.outbox.auto();
        let words = self.outbox.entries().iter();
        // A resolved note's rows are the agent's line, under its own word.
        let words = words
            .filter(|entry| !crate::outbox::is_resolved(&entry.note))
            .map(|entry| (entry.note.id.clone(), entry.word(auto)))
            .collect();
        let mut view = View::collect_noted(
            frame,
            highlighter,
            history,
            Viewport {
                position: self.position,
                anchored: self.anchored,
                diff_rows: body.diff,
                list_top: self.list_top,
                list_rows: body.list,
                list_follows: self.list_follows,
                // Asked for whenever a bar could be drawn, which is what
                // `body_layout` already decided by giving the diff more than one
                // row. A pane too short for a bar pays nothing.
                measured: body.diff > 1,
                // Only for the file it was armed for, which is the whole of the
                // staleness rule and is one rule rather than a list of the ways an
                // index can go stale.
                landing: owed,
                // Passed through rather than resolved here, for the reason the
                // arm that sets it gives: the walk is where a position meets the
                // file it is inside, so the walk is where a pin can be enforced
                // without asking the frame anything twice.
                single: self.single,
                // From the layout rather than from this method's idea of the
                // pane, which is the reason `body` is a parameter at all: the
                // width a row is laid out against decides where a line breaks,
                // and a second derivation of it here is a pane whose rows were
                // counted against one width and drawn against another.
                width: body.diff_width,
                wrap: self.wrap,
                // Read before the advance below, so the first frame through
                // here is the plain one and every later frame colours. See
                // [`Self::paint`].
                highlight: self.paint != Paint::Never,
                pictures: self.pictures.then_some(self.picture_cell),
                rise,
                fall,
                cut,
                numbered,
            },
            crate::view::Placing {
                notes: &self.notes,
                words: &words,
                hidden: !self.notes_shown,
            },
            self.note_box.as_ref(),
        )?;
        // Off the screen the collect built rather than off the store: under `only`
        // nothing is placed, and a store count would name another tree's notes.
        self.takes_notes = view.notes.writable;
        self.note_count = NoteCount {
            total: if view.notes.writable {
                self.notes.len()
            } else {
                0
            },
            adrift: view.notes.adrift,
        };
        // Advanced here rather than by the caller, because this is the call
        // that *is* a frame: a shell that painted without coming through here
        // has not drawn a screen.
        self.paint = match self.paint {
            Paint::Never => Paint::Plain,
            Paint::Plain | Paint::Coloured => Paint::Coloured,
        };
        self.position = view.top;
        // A short count changes nothing on the screen until it ends.
        if let Some(churn) = view.churn {
            let single = self.pinned_file(frame).is_some();
            self.last_whole = Some(crate::view::Whole {
                churn,
                above: view.bar_above(),
                rows: if single { 0 } else { view.bar_total() },
            });
        } else if view.brief && frame.count_known() {
            view.held = self.last_whole;
        }
        // The count ends with nothing pressed, so text already on the screen does
        // not move for it. The next move takes the column the whole diff needs.
        self.numbered = view
            .numbered
            .filter(|_| view.counting || numbered.is_some())
            .map(|largest| (view.top, largest));
        self.end = view.ended.then_some(view.top);
        // A span the walk had no rows for is not a selection, whatever the pointer did.
        self.resolved = self.selecting.is_some_and(|span| view.resolves(span));
        // Cleared only once it was served. A pane with no diff region
        // resolves nothing, and forgetting the request there would leave a
        // reader on the heading for good: the tick that armed it is spent.
        self.landing = owed && !view.landed;
        self.list_rows = body.list;
        // Recorded for `sheet_pages`' reason: the caret's window is a property of the
        // pane, and a resize moves it with nobody pressing anything.
        if let Some(rows) = body.menu_rows {
            self.menu_rows = rows;
            self.settle_menu();
        }
        if let Some(rows) = body.positions_rows {
            self.positions_rows = rows;
            self.settle_positions();
        }
        // The staged total, below the collect and for the reason `elsewhere` is.
        self.staged_files = frame.files().len() - frame.staged_at();
        // Stored back for the reason the position is: resolution happens once,
        // in the code that knows where the diff landed, and a caller that kept
        // its own answer would be a second rule for the same fact.
        self.list_top = view.list_top;
        self.measure = view.measure;
        self.cut = Some((view.top, view.cut));
        self.steps.clear();
        self.steps.extend_from_slice(view.steps());
        self.kept = (rise.is_some() && !view.ended).then_some(view.top);
        Ok(view)
    }

    /// Steps one page moves: every row the last frame drew.
    fn page(&self, height: usize) -> usize {
        if self.steps.is_empty() {
            height
        } else {
            self.steps.len().min(height)
        }
    }
}

#[cfg(test)]
mod tests {
    //! What this type turns state into, which no rendering test can reach.

    use super::*;
    // Named here rather than at the top of the file: since the four pointer facts
    // travel as one [`Pointing`], the module itself has no use for either type and
    // this is the only place that spells a mark out.
    use crate::input::{Grabbed, Hovered};

    #[test]
    fn the_chrome_carries_every_gesture_mark_it_is_handed() {
        // The wire nothing else covers, and it is invisible from both ends.
        let app = App::new();
        let chrome = app.chrome(
            "fixture",
            None,
            Stood {
                standing: &vigia_core::Standing::Current,
                now: 0,
            },
            Pointing {
                pressed: Some((79, 5)),
                gripped: Some(Grabbed::Diff),
                hovered: Some(Hovered::Button(79, 19)),
                selected: None,
                noting: None,
                scrolling: Some((Grabbed::List, -1)),
            },
            Counted::default(),
            "",
        );

        assert_eq!(chrome.pressed, Some((79, 5)), "the pressed cell");
        assert_eq!(chrome.gripped, Some(Grabbed::Diff), "the dragged bar");
        assert_eq!(
            chrome.hovered,
            Some(Hovered::Button(79, 19)),
            "the hover mark"
        );
        assert_eq!(
            chrome.scrolling,
            Some((Grabbed::List, -1)),
            "the scrolled bar"
        );
    }

    #[test]
    fn a_shell_starts_watching_and_a_lost_watch_is_one_way() {
        // Asserted through `chrome`, which is the only way the mode leaves this
        // type and therefore the only path that can be wrong. A bare accessor
        // beside it would let this pass while the chrome dropped the field.
        let mut app = App::new();
        assert_eq!(
            app.chrome(
                "fixture",
                None,
                Stood {
                    standing: &vigia_core::Standing::Current,
                    now: 0
                },
                Pointing::default(),
                Counted::default(),
                ""
            )
            .mode,
            Mode::Watching
        );

        app.watch_lost();
        assert_eq!(
            app.chrome(
                "fixture",
                None,
                Stood {
                    standing: &vigia_core::Standing::Current,
                    now: 0
                },
                Pointing::default(),
                Counted::default(),
                ""
            )
            .mode,
            Mode::Lost
        );

        // Only a new watch ends it, not the notice going or another taking its place.
        app.clear_notice();
        app.warn("a file vanished between being named and being read");
        assert_eq!(
            app.chrome(
                "fixture",
                None,
                Stood {
                    standing: &vigia_core::Standing::Current,
                    now: 0
                },
                Pointing::default(),
                Counted::default(),
                ""
            )
            .mode,
            Mode::Lost
        );
        app.watching();
        assert!(app.notice.is_none(), "the alert outlived the lost watch");
        assert_eq!(
            app.chrome(
                "fixture",
                None,
                Stood {
                    standing: &vigia_core::Standing::Current,
                    now: 0
                },
                Pointing::default(),
                Counted::default(),
                ""
            )
            .mode,
            Mode::Watching
        );
    }

    #[test]
    fn the_chrome_carries_the_branch_it_was_handed() {
        // The branch is deliberately not this type's state: it is read per frame
        // and passed in, so the only thing here is that it travels unchanged and
        // that nothing invents one when there is none.
        let app = App::new();
        assert_eq!(
            app.chrome(
                "fixture",
                Some("main"),
                Stood {
                    standing: &vigia_core::Standing::Current,
                    now: 0
                },
                Pointing::default(),
                Counted::default(),
                ""
            )
            .branch
            .as_deref(),
            Some("main")
        );
        assert_eq!(
            app.chrome(
                "fixture",
                None,
                Stood {
                    standing: &vigia_core::Standing::Current,
                    now: 0
                },
                Pointing::default(),
                Counted::default(),
                ""
            )
            .branch,
            None
        );
    }
}
