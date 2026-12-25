//! The `ratatui` + `crossterm` shell over [`vigia_core`].

#![deny(missing_docs)]
#![deny(unsafe_code)]
#![cfg_attr(not(test), warn(clippy::unwrap_used))]
#![deny(rustdoc::broken_intra_doc_links)]

mod app;
mod clipboard;
mod colour;
pub mod commits;
/// What the pane starts as, which spec §11.2 B6 puts in a file.
pub mod config;
pub mod drift;
mod escapes;
mod glyphs;
/// Public where its siblings are private: I3's harness in `soak.rs` is an
/// integration test and must measure through the same reader the shell uses.
pub mod icons;
mod input;
/// The Kitty images [`pictures`] builds, public because its panels hold them.
pub mod kitty;
pub mod limits;
/// The agent's side of spec §11.2 B21: `vigia mcp`, the stdio server
/// over the notes store. Public because the suite drives it as the loop does.
pub mod mcp;
pub mod memory;
/// Spec §11.2 B22's config menu: the pane's settings, drawn where a reader
/// can see them. Public because the suite drives the overlay as the loop does.
pub mod menu;
/// Public for [`theme`]'s reason, and because the pane's motions are its
/// sources: the suite compiles every one, which is what makes a text motion
/// safe to ship.
pub mod motion;
mod notes;
/// Public for [`menu`]'s reason: the suite drives the list as the loop does.
pub mod notes_list;
/// Public for the same reason.
pub mod outbox;
/// The history list's reads and `b`'s branch point, off the loop thread.
pub mod pager;
/// Spec §11.1's pictures of a changed image. Public because the suite
/// builds them as the pane does.
pub mod pictures;
/// Spec §11.1's position list. Public for [`menu`]'s reason: the suite drives the
/// overlay as the loop does.
pub mod positions;
/// Spec §11.2 B21's send rung: what Enter puts on the agent session's
/// socket. Public because the wire is the whole subject and no drawn cell shows
/// it, so the suite drives it as the pane does.
pub mod post;
#[doc(hidden)]
pub mod probe;
/// Public because the suite drives it against a real second process, which no
/// drawn cell shows.
pub mod process;
mod quitting;
mod quote;
mod render;
/// Spec §11.2 B24's Claude Code setup. Public for [`config`]'s reason: the
/// suite reads and writes scratch folders through it.
pub mod setup;
mod signal;
mod state;
mod terminal;
/// Public for [`memory`]'s reason: `tests/palette.rs` is an integration test and
/// can only reach what the crate exports.
pub mod theme;
/// Public for [`theme`]'s reason, and it is where `VIGIA_UPDATE` is read.
pub mod update;
mod view;
mod worked;
/// Spec §11.1's worktree menu. Public for [`positions`]' reason.
pub mod worktrees;
mod writer;

pub use app::{App, Asked, Sending, Stood, Voice};
pub use clipboard::{Carrier, Route, plan, put, remote, system_tools, tmux_command};
pub use colour::{DEPTH_VAR, Depth, DepthError};
pub use config::{CONFIG_FILE, Config, ConfigError};
pub use glyphs::{GLYPHS_VAR, Glyphs, GlyphsError};
pub use input::{
    Action, Deadlines, Grabbed, Held, Hovered, OVERLAY_FRAME, Pointing, Region, Regions,
    STEP_DELAY, STEP_REPEAT, Selection, Sheet, TRACK_SCALE, Token, WHEEL_ROWS, action_for,
    drag_action, hover_after, patience, repainted, scroll_mark, selection_after, settled,
};
pub use menu::{
    Caret, Menu, MenuRoute, OFF, ON, RESET, SETTINGS, Setting, Settings, TABS, menu_route,
};
pub use motion::{
    ALERT_ARRIVING, ARRIVED_LINGER, ARRIVING_FRAME, BOX_ARRIVING, LEAVING, NOTICE_ARRIVING,
    NOTICE_LINGER, RESOLVE_ARRIVING, RESOLVE_BEAT, RESOLVED_DEPARTURE, SAID_ARRIVING, Timed,
    effect_interval, length,
};
pub use notes::{
    Alerts, BoxRoute, Change, Committed, ENDED_NARROW, Enter, Ledger, NoteBox, NoteDrag,
    NoteEffects, Recipient, SWEEP, Settled, TRANSITION, box_entrance, box_exit, box_route,
    choice_ended_said, commit, drag_after, edge_at, ended_narrow, ended_said, has_room, leaving,
    opening, press_at, resolve_arrival, take_back, withdraw, word_arrival,
};
pub use positions::{Facts, Places, Positions, PositionsRoute, positions_route, resume_from};
pub use post::Posted;
pub use quitting::{QuitRoute, quit_route};
pub use quote::{CodeRow, Run};
pub use ratatui_textarea::{Input, Key};
pub use render::{
    Areas, Band, Beat, Body, COUNT_CELL, Chrome, HINT_SEPARATOR, Heat, LIST_SETTLED, MENU_SPLICE,
    Mode, NoteCells, NoteCount, PaintStats, SHEET_PURPOSE, SHEET_SPLICE, WORD_INSET, body_layout,
    box_cells, count_cell, diff_height, menu_cell, note_cells, notes_list_cell, notice_area,
    regions, render, voice_style,
};
pub use state::state_root;
#[cfg(unix)]
pub use terminal::output_flags;
pub use terminal::{
    ANSWERING, BACKGROUND_WAIT, Background, Colours, PICTURES_WAIT, Screen, Session, ask,
    background_of, colours_of, install_abort_hook, install_panic_hook, panic_after_upload,
    panic_mid_frame, panic_mid_upload, picker,
};
pub use theme::{THEME_FILE, THEME_VAR, Theme, ThemeError};
pub use update::{UPDATE_VAR, UpdateError};
pub use view::{
    Anchor, BOX_FRAME, BOX_ROWS, BoxPart, FileEntry, FileNotes, HEAT_BUCKETS, HeatBucket, ListRow,
    Marked, Near, NoteLead, NoteMark, Noted, Placing, Position, Row, Scale, Slot, View, Viewport,
    block_rows, diff_rows, file_at, last_top, list_plan, list_rows_wanted, rediff_in, rows_in,
    rows_of, span_in,
};
pub use worktrees::WorktreeMenu;

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, PoisonError};
use std::time::{Instant, SystemTime};

use self::notes_list::{Routed, Wish};
use ratatui::crossterm::event::{Event, MouseButton, MouseEventKind};
use ratatui::layout::Rect;
use tachyonfx::EffectManager;
use tachyonfx::pattern::{AnyPattern, RadialPattern, SweepPattern};
use vigia_core::{
    Counted, Highlighter, History, Note, Registry, Store, StoreWatch, WatchOptions, Worktree,
};

/// Anything that stops the shell from starting or from drawing.
pub type Failure = Box<dyn std::error::Error>;

/// Why the shell woke up.
enum Wake {
    /// The terminal reported something.
    Input(ratatui::crossterm::event::Event),
    /// The working tree changed, coalesced into one signal by the core.
    Tick(Vec<String>),
    /// An entry was created, removed, renamed or had its metadata changed: sent
    /// just before its tick.
    Moved,
    /// The files the watcher named: sent just before their tick, and only where
    /// the frame asks.
    Named(vigia_core::Named),
    /// The watch stopped, so the shell is a still picture until another arms.
    WatchLost(String),
    /// The worktree's folder was removed or renamed away, and the watch ended
    /// with it, or could not arm on it. Another can be there already.
    FolderLost,
    /// A folder watched while the tree's watch is over came, went or changed.
    Folder,
    /// Terminal input stopped, so nothing can reach the shell any more.
    InputLost,
    /// Something outside this process asked it to stop.
    Signalled,
    /// A warm or a run of lines finished, so rows that drew plain can draw in
    /// colour.
    Warmed,
    /// The worker diffed a file, or a queue of them counted.
    Rediffed,
    /// A changed image's pictures were built, so the rows held for them can draw.
    Pictured,
    /// A newer version exists, so the footer can name it.
    Update(String),
    /// The watch is live but misses something, which the footer says once.
    Notice(String),
    /// The notes store changed under another process's hand.
    Notes,
    /// The config file changed, by the pane's hand or the reader's.
    Config,
    /// The tree's watch is armed, and this changes what it hides.
    Watching(vigia_core::Hider, vigia_core::Stop),
    /// Enter's post to the registered agent sessions came back.
    /// The visit it was sent from, and what the footer says of it.
    Posted(u64, String),
    /// The terminal took enough of what was waiting that a skipped frame can draw.
    Cells,
    /// A write to the terminal failed, so nothing drawn reaches it any more.
    OutputLost,
    /// The repository's other worktrees, or what is written in them, changed.
    Others,
    /// A listed commit's files and changes were counted.
    Counted,
    /// The branch moved against its upstream.
    Drifted,
    /// A read the history list or `b` asked for came back.
    Paged,
    /// Claude Code's setup was read for the menu, for the request numbered
    /// `.0`, with what a press came to.
    Claude(u64, Box<ClaudeAnswer>),
    /// One of these from the worktree the pane was in during visit `.0`: the
    /// loop drops it once the pane has left.
    Tree(u64, Box<Wake>),
}

/// The backlog below which a frame is always drawn, so a small frame never
/// waits on the one before it.
const SKIP_FLOOR: usize = 4096;

/// The backlog above which a frame is held back whatever the last one weighed.
#[doc(hidden)]
pub const SKIP_CEILING: usize = 256 * 1024;

/// How long a frame may be held back before one is drawn anyway.
const STALE: std::time::Duration = std::time::Duration::from_millis(500);

/// How long the first frame has to reach the terminal before the picture query.
const QUERY_DRAIN: std::time::Duration = std::time::Duration::from_millis(500);

/// The alert for what the walk could not read, worded as git warns of it: a
/// folder it left out because it could not be entered, shown with its slash,
/// or an ignore or attributes file.
fn unreadable_alert(name: &str) -> String {
    format!("'{name}' could not be read: permission denied")
}

/// The entries of `now` not in `said`, which becomes `now`. `said` is not
/// replaced while the two agree, which is every paint but the one that
/// changes them.
fn newly_said<T: Clone + PartialEq>(now: &[T], said: &mut Vec<T>) -> Vec<T> {
    if now == said.as_slice() {
        return Vec::new();
    }
    let before = std::mem::replace(said, now.to_vec());
    now.iter()
        .filter(|name| !before.contains(name))
        .cloned()
        .collect()
}

/// Said when the walk lists no untracked files.
const UNTRACKED_NOT_LISTED: &str = "untracked files not listed";

/// The alert for a rule file that cannot be read: what the pane leaves out
/// because of it.
fn rule_alert(rule: &vigia_core::UnreadableRule) -> String {
    let name = &rule.name;
    match &rule.cost {
        vigia_core::RuleCost::Folder(folder) => {
            format!("'{name}' could not be read: '{folder}/' is left out")
        }
        vigia_core::RuleCost::Untracked => {
            format!("'{name}' could not be read: {UNTRACKED_NOT_LISTED}")
        }
        vigia_core::RuleCost::Denied => unreadable_alert(name),
    }
}

/// The alert for untracked files the walk lost, unless a named rule file
/// lost them and says so in its own line.
fn untracked_line(why: &str, rules: &[vigia_core::UnreadableRule]) -> Option<String> {
    let caused = rules
        .iter()
        .any(|rule| rule.cost == vigia_core::RuleCost::Untracked);
    (!caused).then(|| format!("{UNTRACKED_NOT_LISTED}: {why}"))
}

/// A failed first walk's message, followed by the alerts for the rule files
/// it could not read.
fn with_rules(failed: String, named: &[vigia_core::UnreadableRule], past_cap: bool) -> String {
    let mut said = failed;
    for rule in named {
        said = format!("{said}\n{}", rule_alert(rule));
    }
    if past_cap {
        said = format!("{said}\n{RULES_PAST_CAP}");
    }
    said
}

/// What Send says with no note to take.
const NOTHING_DUE: &str = "nothing to send";
/// The alert for a rule file the search stopped before finding.
const RULES_PAST_CAP: &str = "unreadable ignore file: run git status";

/// The alert for folders a walk could not read that the search did not name.
fn more_alert(more: usize) -> String {
    if more == 1 {
        "1 more folder could not be read".to_owned()
    } else {
        format!("{more} more folders could not be read")
    }
}

/// What the terminal writer tells this shell, wired to its wake channel.
fn writer_wakes(tx: &Sender<Wake>) -> writer::Wakes {
    let (cells, lost) = (tx.clone(), tx.clone());
    writer::Wakes {
        cells: Box::new(move || {
            let _ = cells.send(Wake::Cells);
        }),
        lost: Box::new(move || {
            let _ = lost.send(Wake::OutputLost);
        }),
    }
}

/// The staged count an empty pane shows. Counted again only after a tick, or after a
/// frame that did not show it.
fn elsewhere_of(
    kept: Counted,
    stale: &mut bool,
    drawn: bool,
    count: impl FnOnce() -> Counted,
) -> Counted {
    if !drawn {
        *stale = true;
        Counted::default()
    } else if std::mem::take(stale) {
        count()
    } else {
        kept
    }
}

/// Whether a demand is worth handing to a warmer, given what the last one was
/// handed and whether the tree has changed since.
pub fn worth_warming(wanted: &[String], served: &[String], written: bool) -> bool {
    !wanted.is_empty() && (written || wanted != served)
}

/// The callback a warm ends with, wired to this shell's wake channel.
fn warmed(tx: &Sender<Wake>) -> vigia_core::Warmed {
    let tx = tx.clone();
    Box::new(move || {
        let _ = tx.send(Wake::Warmed);
    })
}

/// The version this binary reports, which is the package's.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// What `vigia`'s argument list is asking for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    /// Watch the argument as a path.
    Watch,
    /// Print the version and exit successfully.
    Version,
    /// Serve the notes store to the agent over stdio, spec §11.2 B21.
    Mcp,
    /// Record this agent session's socket, or clear it, from a hook.
    McpRegister,
    /// Say how many notes are open, for a hook to put in front of the agent.
    McpPending,
    /// An argument beginning with `-` that is not a version query.
    NoSuchOption,
    /// A second word after `mcp` that is neither of the server's own.
    NoSuchWord,
    /// More than one argument, when the surface is exactly one, or two after
    /// `mcp`.
    TooManyArguments,
}

/// Classify the arguments `vigia` was given.
pub fn request_for(args: &[OsString]) -> Request {
    match args {
        [] => Request::Watch,
        [arg] => request_for_one(arg),
        // The server has words of its own, which are the server's and not the
        // pane's: they take no terminal and change no frame. Spec §11.2 B6
        // as amended by B21.
        [first, second] if first == OsStr::new("mcp") => match second.to_str() {
            Some("register") => Request::McpRegister,
            Some("pending") => Request::McpPending,
            _ => Request::NoSuchWord,
        },
        _ => Request::TooManyArguments,
    }
}

/// Classify the one argument `vigia` takes.
fn request_for_one(arg: &OsStr) -> Request {
    if arg == OsStr::new("--version") || arg == OsStr::new("-V") {
        return Request::Version;
    }
    // The bare word and nothing else: `./mcp` is still a directory to watch.
    if arg == OsStr::new("mcp") {
        return Request::Mcp;
    }
    // The first byte rather than a decoded character: both encodings behind
    // `OsStr` are self-synchronising at ASCII, so a leading `b'-'` cannot be the
    // tail of another character.
    match arg.as_encoded_bytes().first() {
        Some(b'-') => Request::NoSuchOption,
        _ => Request::Watch,
    }
}

/// Remove the binary the last upgrade displaced, once nothing holds it.
///
/// Windows refuses to replace a running executable, so the upgrade `README.md`
/// documents renames the old one aside, and it cannot be deleted until the last
/// process that started before the upgrade exits. Nothing but a later `vigia` is
/// in a position to notice that moment, so one unlink at startup is the whole of
/// the cleanup: a file still held refuses, which is the ordinary case rather
/// than an error, and the next start tries again.
///
/// It appends to the running image's own path, so the one file it can reach is
/// that sibling, and never the binary a reader runs.
#[cfg(windows)]
pub fn sweep_displaced() {
    let Ok(me) = std::env::current_exe() else {
        return;
    };
    let mut displaced = me.into_os_string();
    displaced.push(".old");
    let _ = std::fs::remove_file(displaced);
}

/// Nothing to sweep: every other platform replaces a running binary in place,
/// so no upgrade ever displaces one.
#[cfg(not(windows))]
pub fn sweep_displaced() {}

/// Tell a frame what the shell's view defaults ask it to walk: `staged` decides
/// which comparisons it makes and `hide` which of their answers it keeps.
#[doc(hidden)]
pub fn arm_frame(frame: &mut vigia_core::Frame, config: &crate::Config) {
    frame.measure_rows(crate::render::breadth_of);
    frame.show_staged(config.staged);
    frame.hide(config.hide.clone());
}

/// The pager in `slot`, its threads started the first time it is needed.
fn started<'p>(
    slot: &'p mut Option<pager::Pager>,
    wakes: &Sender<Wake>,
    visit: u64,
    worktree: &Worktree,
) -> &'p mut pager::Pager {
    slot.get_or_insert_with(|| {
        let wakes = TreeWakes::new(wakes, visit);
        pager::Pager::start(worktree.workdir().to_path_buf(), move || {
            wakes.send(Wake::Paged);
        })
    })
}

/// Now, in seconds since the epoch, or zero on a clock set before it: every age then
/// reads as a moment ago, which a reader can see, where a dead pane cannot.
#[doc(hidden)]
#[must_use]
pub fn epoch_now() -> i64 {
    SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        })
}

/// The paths in one wake's burst that the pane is actually having.
///
/// The history store is fed from the burst and never from the walk, so the walk's
/// own filter cannot reach it: a hidden path left in here spends one of I10's 256
/// tracked slots and holds a sparkline for a row nothing draws. The watcher
/// already drops what the pattern covers, so this is a second guard on one rule.
#[doc(hidden)]
#[must_use]
pub fn shown(mut paths: Vec<String>, hide: Option<&vigia_core::Hidden>) -> Vec<String> {
    if let Some(hide) = hide {
        paths.retain(|path| !hide.is_hidden(path));
    }
    paths
}

/// Watch the working tree at `path` and draw it until the reader quits.
///
/// # Errors
///
/// The path is not a repository, an input the reader controls does not parse, or the
/// terminal cannot be taken. Every one of them is reported before the takeover, on a
/// terminal the reader can still read.
pub fn run(path: &Path) -> Result<(), Failure> {
    let worktree = Worktree::discover(launch_path(path))?;
    let mut frame = worktree.frame();

    // Same rule one input over: an error painted inside a TUI that then hands
    // the terminal back is an error nobody sees. Spec §11.1.
    // The palette is asked for only when it will be used, so the default costs
    // one query and not eighteen.
    let wanted = theme::wants_colours(|key| std::env::var(key).ok());
    let reply = terminal::ask(terminal::BACKGROUND_WAIT, wanted);
    let colours = terminal::colours_of(&reply);
    let depth = Depth::detect()?;
    let theme = theme::from_env(
        depth,
        |key| std::env::var(key).ok(),
        terminal::background_of(&reply),
        colours.as_ref(),
    )?;

    // Resolved once before the screen is taken, so the frame path never asks the
    // environment anything. An unrecognised value is refused, not defaulted.
    let lookup = |key: &str| std::env::var(key).ok();
    Glyphs::forced(&lookup)?;
    let glyphs = Glyphs::detected(cfg!(windows), &lookup);

    // Only the override is read here, so a value it refuses is reported on a
    // terminal the reader can still read. The query itself waits for the first
    // paint.
    let forced = pictures::forced(&|key: &str| std::env::var(key).ok())?;

    // Here rather than inside `App` for the palette's reason: a config file that
    // does not parse has to be reported on a terminal the reader can still read.
    // Spec §11.2 B6.
    let config = config::from_env(|key| std::env::var(key).ok())?;

    // Resolved beside the read rather than at the first flip: a reader with no home
    // has nowhere to keep settings, and that is a fact about the environment the
    // launch already knows. Spec §11.2 B22.
    let config_path = theme::home_file(config::CONFIG_FILE, &|key| std::env::var(key).ok());

    // Read here for that same reason, so a value it refuses is reported on a
    // terminal the reader can still read. The row says whether to ask.
    update::wanted(|key| std::env::var(key).ok())?;

    // Where the reader's notes live, resolved once with the rest of the
    // environment. `None` with no home to keep them under, which the first click
    // says rather than the launch: a pane with no notes is still a pane.
    let store = state::store_for(worktree.workdir(), |key| std::env::var(key).ok()).transpose()?;

    // Beside it, and read only on Enter: which agent sessions have registered a
    // socket against this worktree. A reader with no hook installed has none,
    // which is the common case and costs a directory read that finds nothing.
    let registry =
        state::registry_for(worktree.workdir(), |key| std::env::var(key).ok()).transpose()?;

    // The view defaults reach the frame before its first walk, not just the
    // shell. `staged` is the only key that decides what the frame *walks* rather
    // than how the rows it already holds are arranged, so it must be honoured here.
    arm_frame(&mut frame, &config);
    // No pane yet to raise an alert in, so the failure carries it.
    if let Err(failed) = frame.advance() {
        let said = with_rules(
            failed.to_string(),
            &worktree.unreadable_rules(),
            worktree.rules_past_cap(),
        );
        return Err(said.into());
    }

    // Inert until something sends, so I1 never sees it. Built here because the
    // handler on it is armed on the next line, before the terminal is taken.
    let (tx, rx) = mpsc::channel();

    // Before the terminal is taken, which is the whole point of it being here.
    let armed = signal::forward(tx.clone());

    let pictured = tx.clone();
    let pictures = pictures::Pictures::unpicked(
        pictures::Inks::of(
            &theme,
            colours.as_ref().map(|colours| colours.background),
            terminal::background_of(&reply) == Some(Background::Light),
        ),
        Box::new(move || {
            let _ = pictured.send(Wake::Pictured);
        }),
    );
    let mut shell = Shell {
        pictures,
        session: Session::enter(writer_wakes(&tx))?,
        app: {
            let mut app = App::configured(&config);
            app.detected_glyphs(glyphs);
            app
        },
        hide: config.hide.clone(),
        config_path,
        file: config::Watched::new(config.clone()),
        config_watch: None,
        others: None,
        drifts: None,
        drift: None,
        menu_read: None,
        sessions_read: outbox::Reads::default(),
        asked_reread: None,
        counter: None,
        pager: None,
        returning: None,
        positions_shown: false,
        pulse_due: std::cell::Cell::new(None),
        config_armed: false,
        untracked_said: None,
        unreadable_said: Vec::new(),
        rules_said: Vec::new(),
        past_cap_said: false,
        more_said: 0,
        config_stale: false,
        hider: None,
        update_asked: false,
        answer: pictures::Answer::default(),
        truecolour: false,
        wakes: tx.clone(),
        // Its 318µs of grammar *loading* lands before first paint, which is
        // where it belongs: I7 gives startup 50ms, so this is well under one
        // percent of it and deferring it would only move it onto the first frame
        // that draws something.
        notice_effects: EffectManager::default(),
        painted: Instant::now(),
        held_since: None,
        highlighter: Highlighter::new(),
        // Empty at startup, so every file in an already-dirty worktree draws cold until
        // something writes to it.
        history: History::new(),
        theme,
        name: short_name(worktree.workdir()),
        root: worktree.workdir().to_string_lossy().into_owned(),
        branch: None,
        elsewhere: Counted::default(),
        branch_point: None,
        screen: View::default(),
        regions: Regions::default(),
        laid: Overlays::default(),
        held: None,
        grabbed: None,
        hovered: None,
        selected: None,
        noting: None,
        follow_owed: false,
        scrolling: None,
        scrolling_until: None,
        waiting: Waiting::default(),
        leaving: None,
        served: Vec::new(),
        served_quotes: Vec::new(),
        written: false,
        warming: None,
        store,
        registry,
        store_watch: None,
        watch_over: false,
        rearmed: false,
        folder_watches: Vec::new(),
        notes_stale: false,
        places_stale: false,
        elsewhere_stale: true,
        recount: false,
        ledger: Ledger::default(),
        note_effects: NoteEffects::default(),
        box_effect: None,
        menu_effect: None,
        alerts: Alerts::default(),
        effects_ran: false,
        visit: 0,
        home: vigia_core::worktree_key(worktree.workdir()),
        carried: Vec::new(),
        watch_stop: None,
        kept: std::collections::HashMap::new(),
        fresh: crate::app::Kept::default(),
    };
    shell.fresh = shell.app.kept();

    // Half-blocks until the picture query has answered, after the first paint.
    let truecolour = depth == Depth::Truecolor;
    shell.truecolour = truecolour;
    shell.app.draw_pictures(truecolour);
    frame.draw_svg(truecolour);

    // The arming from above, reported now that there is somewhere to report it. A
    // signal that arrived before this point is not lost: it waits in the channel
    // and the first `recv` below handles it.
    if let Err(e) = armed {
        shell.app.warn(format!(
            "not catching an external stop, so a kill may not restore the terminal: {e}"
        ));
    }

    // The notes a pane before this one left, so the first frame draws them.
    shell.reload_notes(Instant::now());

    // For a screen with rows on it, so a clean worktree spawns nothing.
    // Starting a monitor on a tree nobody has touched is an ordinary way to
    // start one, and there is no grammar to compile for an empty state.
    if !frame.files().is_empty() {
        shell.warming = Some(
            shell.highlighter.warm_ahead(
                worktree.workdir().to_path_buf(),
                frame
                    .files()
                    .iter()
                    .take(vigia_core::WARM_FILES)
                    .map(|change| change.path.clone())
                    .collect(),
                Some(warmed(&tx)),
            ),
        );
    }

    hand_over(&mut frame, TreeWakes::new(&tx, shell.visit));

    // One call, two frames. `Shell::draw` settles the repaint debt itself, so the
    // opening is one mechanism rather than two statements in a row that a future edit
    // can separate.
    shell.draw(&mut frame, &worktree, Instant::now())?;

    // After the first paint, so a terminal slow to answer delays only the
    // pictures, and before the input thread, which would read the answer as
    // keys. Spec §11.1.
    // Unix asks only a terminal that answered the background query; Windows,
    // which sends no other, always asks. Forced half-blocks need no answer.
    // The query writes the terminal directly, so the first frame has to be out
    // before it starts, or its bytes would land inside the frame's. A terminal
    // that has not read it by then is not asked.
    let ask = forced != Some(ratatui_image::picker::ProtocolType::Halfblocks)
        && (cfg!(windows) || !reply.is_empty())
        && shell.session.writer().drain(QUERY_DRAIN);
    let (mut picker, answer) = terminal::picker(ask);
    shell.answer = answer;
    picker.set_protocol_type(shell.use_protocol(&mut frame));
    shell.pictures.cell_reported(answer.heard, answer.cell);
    shell.pictures.pick(picker);
    shell.app.picture_cell(shell.pictures.device_cell());
    // The window the cell was measured in, which a later resize is scaled from.
    shell.follow_window();
    if ask {
        // On Windows the query drops a resize that came in during it, and it is
        // sent blind there, so it may have printed.
        if cfg!(windows) {
            let _ = shell.session.clear();
        }
        shell.draw(&mut frame, &worktree, Instant::now())?;
    }

    // Armed only now.
    shell.arm_watches(&worktree, &tx, Instant::now(), false);

    // And the config file's, so an edit made outside the pane reaches it.
    shell.watch_config(Instant::now());

    if shell.app.settings().updates {
        shell.ask_update();
    }

    // Demands the opening two frames raised, dispatched before the loop blocks.
    // Without this the screen keeps whatever the two paints managed until the
    // agent's next write, which on a tree nobody is touching is never.
    shell.request_colour(&worktree, &tx);

    // Cloned rather than moved, because the loop below keeps `tx` to hand a sender to
    // each warm it spawns.
    spawn_input(tx.clone());

    // Reused across iterations rather than allocated per wake. A monitor is left
    // open for days and I3 is the invariant that notices, so the one buffer the
    // loop needs is the one buffer it keeps.
    let mut batch = Vec::with_capacity(DRAIN_CAP);

    // Every clock the loop owns is folded in `Shell::patience`.
    let mut leave = visit(&mut shell, &worktree, &mut frame, &tx, &rx, &mut batch)?;
    shell.opening(&leave, &mut frame, &worktree)?;
    let mut here = vigia_core::worktree_key(worktree.workdir());
    drop(frame);
    drop(worktree);
    loop {
        shell.leave_worktree(&here);
        let removed = matches!(leave, Leave::Removed(_));
        let (worktree, to) = match leave {
            Leave::Quit => break,
            Leave::Switch(to) => {
                let to = vigia_core::worktree_key(&to);
                match open_tree(&to) {
                    Ok(found) => (found, to),
                    Err(e) => {
                        shell.cannot_open(&to, &e);
                        (Worktree::discover(&here)?, here.clone())
                    }
                }
            }
            Leave::Removed(home) => {
                shell.kept.remove(&here);
                let (wide, narrow) = removed_alert(&short_name(&here), &short_name(&shell.home));
                shell.app.warn_fitted(wide, narrow);
                (*home, shell.home.clone())
            }
        };
        let mut frame = worktree.frame();
        // A worktree the reader asked for goes back on a failed first walk; home
        // after a removal has nowhere to go back to, so it opens with the alert.
        if let Err(e) = shell.enter_worktree(&worktree, &mut frame, &tx, to != shell.home) {
            if to == here {
                return Err(e.to_string().into());
            }
            shell.cannot_open(&to, &e.to_string());
            leave = Leave::Switch(here.clone());
            continue;
        }
        hand_over(&mut frame, TreeWakes::new(&tx, shell.visit));
        let previous = shell.app.previous().cloned();
        shell
            .app
            .set_previous(worktrees::previous_after(previous, here, &to, removed));
        here = to;
        shell.draw(&mut frame, &worktree, Instant::now())?;
        leave = visit(&mut shell, &worktree, &mut frame, &tx, &rx, &mut batch)?;
        shell.opening(&leave, &mut frame, &worktree)?;
    }

    // A release then `q` copies and leaves, and every arm ending the loop does so before
    // the batch reaches its send. `InputLost` returns, and carries its own.
    shell.settle_send(Instant::now());

    Ok(())
}

/// The pane in one worktree, until the reader quits or opens another.
fn visit<'w>(
    shell: &mut Shell,
    worktree: &'w Worktree,
    frame: &mut vigia_core::Frame<'w>,
    tx: &Sender<Wake>,
    rx: &Receiver<Wake>,
    batch: &mut Vec<Wake>,
) -> Result<Leave, Failure> {
    let leave = 'awake: loop {
        // Untimed with nothing held, which is the whole invariant. With something
        // held the wait is only as long as the next step is away, so the loop
        // still blocks rather than spinning.
        let wake = if !shell.carried.is_empty() {
            Some(shell.carried.remove(0))
        } else {
            match shell.patience(frame, Instant::now()) {
                None => match rx.recv() {
                    Ok(wake) => Some(wake),
                    Err(_) => break 'awake Leave::Quit,
                },
                Some(patience) => match rx.recv_timeout(patience) {
                    Ok(wake) => Some(wake),
                    // The repeat fell due with nothing else to do, which is the
                    // ordinary case while a button is down.
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break 'awake Leave::Quit,
                },
            }
        };

        // The step, folded to however many intervals actually elapsed. One `apply` and
        // one paint whatever the terminal has been doing, so the rate is a fact about
        // time rather than about paint speed.
        let repeat = shell.held.and_then(|hold| hold.fire(Instant::now()));
        if let Some((step, next)) = repeat {
            shell.held = Some(next);
            // The third of three, and it joined last. `Regions::step_at` yields only
            // `Scroll` and `ScrollList` today, neither of which reads a height, so the
            // literal zero this replaced was right by accident rather than by rule.
            let height = shell.diff_rows_for(step, frame)?;
            match shell.apply(step, frame, worktree, height) {
                Ok(true) => {}
                Ok(false) => break 'awake Leave::Quit,
                Err(e) => shell.app.warn(e.to_string()),
            }
        }

        let Some(wake) = wake else {
            // A timeout woke this, so there is nothing to drain and the paint below is
            // the whole of the frame.
            let began = Instant::now();
            shell.settle_scroll(began);
            shell.settle_footer(began);
            // A departure's end, which is a deadline this frame may be the one to find.
            shell.settle_notes(began);
            // And a config file caught mid-save, read again once its window ends.
            shell.settle_config(frame, began);
            // The margin's end after a print that moved, which no filesystem event marks.
            shell.settle_heights(frame);
            shell.settle_pairs(frame);
            shell.app.sample_memory();
            shell.draw(frame, worktree, began)?;
            shell.request_colour(worktree, tx);
            // A timeout is a frame and belongs in the frame time the bar reports, which
            // spec §5.1 defines as the whole turn of this loop.
            shell.app.record_frame(began.elapsed());
            continue;
        };
        // Started before the drain, not after it, because the drain is part of what a
        // frame costs.
        let began = Instant::now();
        drain(batch, wake, rx, DRAIN_CAP);
        // Before anything newer: the rest of the batch the last worktree left.
        if !shell.carried.is_empty() {
            batch.splice(1..1, shell.carried.drain(..));
        }

        // Whether any wake in the batch did something a paint could show. A repeat
        // step applied above is one.
        let mut touched = repeat.is_some();
        let mut wakes = batch.drain(..);
        while let Some(wake) = wakes.next() {
            let Some(wake) = current(wake, shell.visit) else {
                continue;
            };
            let untouched = !touched;
            touched = true;
            match wake {
                // Returning rather than breaking, so the reason travels with the exit,
                // and `shell` drops on the way out to put the terminal back first.
                Wake::InputLost => {
                    // The one exit by `return`, so the flush after the loop misses it.
                    shell.settle_send(Instant::now());
                    return Err("terminal input ended, so there was no way left to quit".into());
                }
                // The quit key's arm without the key, so `break` and not `return`:
                // nothing failed, and a message printed after the terminal came back
                // would be a message the sender did not ask for.
                Wake::Signalled => break 'awake Leave::Quit,
                Wake::Input(event) => {
                    probe::mark(probe::Mark::Input);
                    shell.relayout(frame)?;
                    let pointer = shell.pointer();
                    // Checked before the event is interpreted, because a release is not
                    // an action and would otherwise fall through the `else` below with
                    // the repeat still armed.
                    let regions = shell.regions();
                    if shell.held.is_some_and(|hold| hold.ends(&event, regions)) {
                        shell.held = None;
                    }
                    // What the pointer is over, before anything asks what it meant.
                    shell.hovered = hover_after(&event, regions, shell.hovered);
                    if let Some(leaves) = shell.app.asks_to_quit() {
                        match quit_route(&event, leaves, regions.quit.as_ref()) {
                            QuitRoute::Quit => break 'awake Leave::Quit,
                            QuitRoute::Stay => {
                                shell.app.ask_to_quit(None);
                                continue;
                            }
                            QuitRoute::Move => {
                                shell.app.ask_to_quit(Some(!leaves));
                                continue;
                            }
                            QuitRoute::Taken => continue,
                            QuitRoute::Through => {}
                        }
                    }
                    // The mode: while the reader's hand is in the box every key but
                    // `Ctrl+L` is the box's and a press anywhere else closes it, and only what the box
                    // does not answer reaches the map below.
                    if shell.app.box_open() {
                        match notes::box_route(&event, shell.box_area()) {
                            BoxRoute::Send => {
                                shell.commit_box(tx, Instant::now());
                                continue;
                            }
                            BoxRoute::Cancel => {
                                shell.cancel_box(Instant::now());
                                continue;
                            }
                            BoxRoute::Edit(input) => {
                                shell.app.box_edit(input);
                                continue;
                            }
                            BoxRoute::Aim(input) => {
                                if !shell.app.box_step_aim() {
                                    shell.app.box_edit(input);
                                }
                                continue;
                            }
                            BoxRoute::Paste(text) => {
                                shell.app.box_paste(&text);
                                continue;
                            }
                            BoxRoute::Inert => continue,
                            BoxRoute::Through => {}
                        }
                    }
                    // The third bounded mode, four keys wide for the menu's reason:
                    // `r` still flips the rail from inside the list. §11.1.
                    if shell.app.positions_open() {
                        match positions::positions_route(&event, regions.positions) {
                            PositionsRoute::Move(rows) => {
                                shell.move_positions(rows, frame, worktree);
                                continue;
                            }
                            PositionsRoute::Pick => {
                                shell.apply_menu(Action::PositionsPick, frame, worktree);
                                continue;
                            }
                            PositionsRoute::Row(offset) => {
                                shell.apply_menu(Action::PositionsRow(offset), frame, worktree);
                                continue;
                            }
                            PositionsRoute::Close => {
                                shell.apply_menu(Action::ClosePositions, frame, worktree);
                                continue;
                            }
                            PositionsRoute::Reading(reading) => {
                                shell.apply_menu(
                                    Action::PositionsReading(reading),
                                    frame,
                                    worktree,
                                );
                                continue;
                            }
                            PositionsRoute::Inert => continue,
                            PositionsRoute::Through => {}
                        }
                    }
                    // The worktree menu takes the history list's route.
                    shell.sync_others();
                    if shell.app.worktrees_open() {
                        let mut through = false;
                        match positions_route(&event, regions.worktrees) {
                            PositionsRoute::Move(rows) => {
                                shell.apply_menu(Action::WorktreesMove(rows), frame, worktree);
                                continue;
                            }
                            PositionsRoute::Close => {
                                shell.apply_menu(Action::CloseWorktrees, frame, worktree);
                                continue;
                            }
                            PositionsRoute::Pick => {
                                shell.apply_menu(Action::WorktreesPick, frame, worktree);
                            }
                            PositionsRoute::Row(offset) => {
                                if let Some(stop) = shell.worktree_stop(frame, offset) {
                                    shell.apply_menu(Action::WorktreesAt(stop), frame, worktree);
                                }
                            }
                            PositionsRoute::Reading(_) | PositionsRoute::Inert => {}
                            PositionsRoute::Through => through = true,
                        }
                        if let Some(to) = shell.app.take_switch() {
                            shell.carried.extend(wakes);
                            break 'awake Leave::Switch(to);
                        }
                        if !through {
                            continue;
                        }
                    }
                    if shell.app.notes_list_open() {
                        let cells = regions.notes.as_ref();
                        match shell.app.notes_list_event(&event, cells, Instant::now()) {
                            Routed::Wish(wish) => {
                                shell.grant(wish, tx, frame, worktree);
                                continue;
                            }
                            Routed::Taken => continue,
                            Routed::Through => {}
                        }
                    }
                    // The pane's second bounded mode, and a narrow one: four keys are
                    // the menu's while it is up and every other one reaches the map
                    // below, so `r` still flips the rail from inside it. B22.
                    if shell.app.menu_open() {
                        match menu::menu_route(&event, regions.menu) {
                            MenuRoute::Move(rows) => {
                                shell.apply_menu(Action::MenuMove(rows), frame, worktree);
                                continue;
                            }
                            MenuRoute::Flip => {
                                shell.flip_menu(Action::MenuFlip, frame, worktree);
                                continue;
                            }
                            MenuRoute::Row(offset) => {
                                shell.flip_menu(Action::MenuRow(offset), frame, worktree);
                                continue;
                            }
                            MenuRoute::Tab(by) => {
                                shell.apply_menu(Action::MenuTab(by), frame, worktree);
                                continue;
                            }
                            MenuRoute::TabTo(to) => {
                                shell.apply_menu(Action::MenuTabTo(to), frame, worktree);
                                continue;
                            }
                            MenuRoute::Change(by) => {
                                shell.flip_menu(Action::MenuChange(by), frame, worktree);
                                continue;
                            }
                            MenuRoute::Close => {
                                shell.apply_menu(Action::CloseMenu, frame, worktree);
                                continue;
                            }
                            MenuRoute::Inert => continue,
                            MenuRoute::Through => {}
                        }
                    }
                    // Before the wash: a drag from a gutter is a note, never a selection.
                    let (noting, ended) =
                        notes::drag_after(&shell.screen, regions, &event, shell.noting.take());
                    shell.noting = noting.map(|held| shell.app.counted(held, frame));
                    if let Some(span) = ended {
                        shell.end_press(&span, frame, worktree)?;
                        continue;
                    }
                    // A drag's own pointer events stop here; a key still reaches Esc,
                    // and the event that ended a drag goes on to its own handler.
                    if shell.noting.is_some() && matches!(event, Event::Mouse(_)) {
                        continue;
                    }
                    // And a press on a note's own left side takes that note back,
                    // answered here for the same reason and in the same place.
                    if let Some(id) = notes::edge_at(&shell.screen, regions, &event) {
                        shell.withdraw_note(&id, Instant::now());
                        continue;
                    }
                    // Before the event is interpreted, for the hold's reason: a press
                    // opening one is an action too, and the wash precedes its clearing.
                    let (standing, ended) = selection_after(&event, regions, shell.selected);
                    shell.selected = standing;
                    if let Some(span) = ended {
                        shell.send_wash(span);
                    }
                    // A drag under way answers before the column is consulted, and that
                    // ordering is the fix.
                    if let Some(on) = shell.grabbed {
                        if let Some(drag) = drag_action(&event, regions, on) {
                            // The height, because a drag on the diff's bar is a
                            // `DiffTo` and `DiffTo` reads one.
                            let height = shell.diff_rows_for(drag, frame)?;
                            match shell.apply(drag, frame, worktree, height) {
                                Ok(true) => continue,
                                Ok(false) => break 'awake Leave::Quit,
                                Err(e) => {
                                    shell.app.warn(e.to_string());
                                    continue;
                                }
                            }
                        }
                        // Anything that is not a motion ends it: a release, a
                        // key, a pointer that moved with nothing down.
                        if Grabbed::ends(&event) {
                            shell.grabbed = None;
                        }
                    }
                    // Armed from the same press that performs the first step, so a
                    // click is one step and a hold is that step continued.
                    if let Event::Mouse(mouse) = &event
                        && matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left))
                        && let Some(step) = regions.step_at(mouse.column, mouse.row)
                    {
                        shell.held =
                            Some(Held::new(step, (mouse.column, mouse.row), Instant::now()));
                    }
                    // A press on the track takes hold of that bar instead,
                    // and keeps it until the button comes up.
                    if let Event::Mouse(mouse) = &event
                        && matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left))
                    {
                        shell.grabbed = regions.grab_at(mouse.column, mouse.row);
                    }
                    let Some(action) = action_for(&event, regions) else {
                        // Not every event is a request, and one that moved no mark
                        // leaves nothing for the paint to show.
                        if untouched && shell.pointer() == pointer {
                            touched = false;
                        }
                        continue;
                    };
                    if action == Action::SendNotes {
                        shell.grant(Wish::Send, tx, frame, worktree);
                        continue;
                    }
                    if action == Action::ToggleNotesList && !shell.app.opens_notes(frame.is_live())
                    {
                        let said = "no notes on a past commit".to_owned();
                        shell.say(said, Voice::Said, Instant::now());
                    }
                    if action == Action::ToggleNotesList {
                        shell.sessions_read.again();
                    }
                    // Asked for only by the one action that reads it, and that is the
                    // drain's doing rather than tidiness.
                    let height = shell.diff_rows_for(action, frame)?;
                    shell.note_scroll(action, Instant::now());
                    match shell.apply(action, frame, worktree, height) {
                        Ok(true) => {}
                        // Out of the batch *and* out of the loop, without the draw
                        // below: leaving was asked for, and painting one more
                        // frame on the way out is a frame nobody asked for.
                        Ok(false) => break 'awake Leave::Quit,
                        Err(e) => shell.app.warn(e.to_string()),
                    }
                    // A question nobody can see would look like a dead key.
                    if action == Action::AskQuit {
                        shell.relayout(frame)?;
                        if shell.regions().quit.is_none() {
                            break 'awake Leave::Quit;
                        }
                    }
                    // `-` asks for a worktree from anywhere.
                    if let Some(to) = shell.app.take_switch() {
                        shell.carried.extend(wakes);
                        break 'awake Leave::Switch(to);
                    }
                }
                Wake::Moved => worktree.retry_untracked(),
                Wake::Named(named) => frame.watcher_named(named),
                Wake::Tick(paths) => {
                    // Before anything reads the burst, because a hidden path is
                    // not a change this pane is having: it must reach neither the
                    // arrival marks below nor the history store under them.
                    let paths = shown(paths, shell.hide.as_ref());
                    // A tick is the world changing, so a demand that could not be
                    // served a moment ago is worth offering again.
                    shell.written = true;
                    // The list's facts describe runs, so a write moves them too.
                    shell.places_stale = true;
                    shell.elsewhere_stale = true;
                    // Sampled here and nowhere else, which is the whole of I10's
                    // relationship with I1: the window is real time and only a wake the
                    // loop was having moves it. Parked too, so the sparkline is whole
                    // the moment the reading goes back.
                    shell
                        .history
                        .record_sized(sized(worktree.workdir(), &paths), began);
                    // Before the walk, which can pass on a deleted folder and find
                    // every file gone. One deleted during it sends another tick.
                    if shell.gone(worktree) {
                        if let Some(home) = shell.follow_folder(worktree, tx, began) {
                            shell.carried.extend(wakes);
                            break 'awake Leave::Removed(Box::new(home));
                        }
                        continue;
                    }
                    restore_cwd(worktree.workdir());
                    // Standing at one commit the body is two trees, so nothing below
                    // could move it. I5 says correct with zero interaction, so what the
                    // reader is owed is that it happened, in the unasked-for-news voice.
                    // Nothing else runs, so a parked pane wakes for less.
                    if !frame.is_live() {
                        if let Some(said) = arrival_line(paths.len()) {
                            shell.say(said, Voice::Arrived, began);
                        }
                        continue;
                    }
                    shell.app.clear_notice();
                    // A walk that fails describes the whole tree rather than one
                    // path in it, so the previous frame is still the best thing to
                    // draw and the footer says why. One file's own failure never
                    // reaches here: `Frame::diff` draws it instead.
                    match frame.advance() {
                        // Advance first, follow second, and the order is the whole of
                        // it: the path is looked up in the file list, and before the
                        // walk that list is the previous frame's.
                        Ok(()) => {
                            if let Some(path) = paths.last() {
                                // A jump would take the pressed line off the screen.
                                if shell.noting.is_some() {
                                    shell.app.changed(path);
                                    shell.follow_owed = true;
                                } else {
                                    shell.app.follow(path, frame);
                                }
                            }
                        }
                        Err(e) => shell.walk_failed(frame, &e),
                    }
                }
                // Both halves, and they are not the same half twice. The mode is
                // durable and goes to the header; the message says which failure it was
                // and goes to the footer, where a notice belongs.
                Wake::WatchLost(message) => {
                    shell.app.watch_lost();
                    frame.watch_lost();
                    shell.app.warn(message);
                    shell.watch_over = true;
                    if shell.gone(worktree)
                        && let Some(home) = shell.open_home()
                    {
                        shell.carried.extend(wakes);
                        break 'awake Leave::Removed(Box::new(home));
                    }
                    shell.watch_folders(worktree, tx);
                    // What failed the arm can be over before the watches above
                    // stood. Once, or a lasting failure would arm without end.
                    if !std::mem::replace(&mut shell.rearmed, true)
                        && let Some(home) = shell.follow_folder(worktree, tx, began)
                    {
                        shell.carried.extend(wakes);
                        break 'awake Leave::Removed(Box::new(home));
                    }
                }
                Wake::FolderLost => {
                    frame.watch_lost();
                    shell.watch_over = true;
                    if let Some(home) = shell.follow_folder(worktree, tx, began) {
                        shell.carried.extend(wakes);
                        break 'awake Leave::Removed(Box::new(home));
                    }
                    if shell.watch_over {
                        shell.app.watch_lost();
                        // One with a home that cannot be opened has said so.
                        if !shell.gone(worktree) {
                            let dir = worktree.workdir();
                            let why = open_tree(dir).err().filter(|_| there(dir));
                            let why = why.unwrap_or_else(|| "the folder is gone".to_owned());
                            shell.app.warn(format!("not watching: {why}"));
                        }
                    }
                }
                Wake::Folder => {
                    shell.rearmed = false;
                    if let Some(home) = shell.follow_folder(worktree, tx, began) {
                        shell.carried.extend(wakes);
                        break 'awake Leave::Removed(Box::new(home));
                    }
                }
                // Deliberately nothing.
                Wake::Warmed
                | Wake::Rediffed
                | Wake::Pictured
                | Wake::Cells
                | Wake::Others
                | Wake::Counted
                | Wake::Drifted => {}
                Wake::Paged => shell.point_landed(frame, worktree),
                Wake::OutputLost => {
                    return Err(writer::STOPPED.into());
                }
                // A check turned off in the menu since it was sent says nothing.
                Wake::Update(_) if !shell.app.settings().updates => {}
                Wake::Update(version) => {
                    shell.say(
                        format!("vigia {version} is available"),
                        Voice::Arrived,
                        began,
                    );
                }
                Wake::Notice(message) => shell.say(message, Voice::Arrived, began),
                // Marked rather than read here, so a burst of writes in one batch
                // is one listing.
                Wake::Notes => shell.notes_stale = true,
                // Marked for the same reason: an editor's save can be several events.
                Wake::Config => shell.config_stale = true,
                // A reload read before the watch was armed changed the pattern too.
                Wake::Watching(hider, stop) => {
                    hider.hide(shell.hide.clone());
                    shell.hider = Some(hider);
                    shell.app.watching();
                    shell.rearmed = false;
                    shell.folder_watches.clear();
                    shell.watch_stop = Some(stop);
                }
                Wake::Claude(asked, answer) => {
                    shell.answer_claude(asked, *answer, began);
                }
                Wake::Tree(..) => {}
                Wake::Posted(visit, said) => {
                    let said = if visit == shell.visit {
                        said
                    } else {
                        post::after_leaving(said)
                    };
                    shell.say(said, Voice::Said, began);
                }
            }
        }

        if shell.noting.is_none() && std::mem::take(&mut shell.follow_owed) {
            touched |= shell.app.catch_up(frame);
        }

        // Nothing to show, unless a deadline is due: under steady motion the
        // timeout never fires, so a due one is settled and painted here.
        if !touched && shell.patience(frame, began) != Some(std::time::Duration::ZERO) {
            continue;
        }

        // Before the paint: a notice either of them raises has to reach this frame.
        shell.settle_footer(began);
        // The store, read back once for the batch, and the departures due.
        shell.settle_notes(began);
        // And the config file, read back once for the batch.
        shell.settle_config(frame, began);
        // And the settle deadline, which can fall due under a drained batch too.
        shell.settle_heights(frame);
        // And a rename the worker scored, which pairs on this frame.
        shell.settle_pairs(frame);

        // Before the paint, so the cell drawn below carries this frame's number rather
        // than the previous one's, and inside the timed region, so the read's own cost
        // lands in the frame time it sits beside.
        shell.app.sample_memory();

        // Once per batch, not once per wake. That is the whole of the
        // coalescing: every wake above was handled, in arrival order, and only
        // the paint is shared. See `drain`.
        probe::mark(probe::Mark::Applied);
        shell.draw(frame, worktree, began)?;

        // After the paint, because the paint is what raises the demand.
        // `Highlighter::wanted` describes the frame that just drew, so asking before it
        // would be acting on the previous screen's answer.
        shell.request_colour(worktree, tx);

        // After the paint, because the paint is the last third of what a frame costs.
        shell.app.record_frame(began.elapsed());
    };
    Ok(leave)
}

/// Why [`visit`] returned.
enum Leave {
    Quit,
    /// The reader opened this worktree from the menu.
    Switch(PathBuf),
    /// The worktree the pane opened from the menu is gone; home, opened.
    Removed(Box<Worktree>),
}

/// The wakes one worktree's sources send, tagged with its visit.
#[derive(Clone)]
struct TreeWakes {
    tx: Sender<Wake>,
    visit: u64,
}

impl TreeWakes {
    fn new(tx: &Sender<Wake>, visit: u64) -> Self {
        Self {
            tx: tx.clone(),
            visit,
        }
    }

    /// Whether the loop is still there to take it.
    fn send(&self, wake: Wake) -> bool {
        self.tx.send(Wake::Tree(self.visit, Box::new(wake))).is_ok()
    }
}

/// The worker `frame` hands files to, which wakes the loop for the
/// visit `wakes` belongs to.
fn hand_over(frame: &mut vigia_core::Frame<'_>, wakes: TreeWakes) {
    let workdir = frame.worktree().workdir().to_path_buf();
    frame.hand_to(view::rediff_in(workdir, move || {
        wakes.send(Wake::Rediffed);
    }));
}

/// `wake` as the loop takes it in visit `visit`, or `None` when it came from a
/// worktree the pane has left. A watch that armed after the pane left is
/// stopped here.
fn current(wake: Wake, visit: u64) -> Option<Wake> {
    match wake {
        Wake::Tree(visited, wake) if visited == visit => Some(*wake),
        Wake::Tree(_, wake) => {
            if let Wake::Watching(_, stop) = *wake {
                stop.stop();
            }
            None
        }
        wake => Some(wake),
    }
}

/// Said when the worktree the pane was in is gone and the pane is back home:
/// the wide form, then the narrow.
fn removed_alert(name: &str, home: &str) -> (String, String) {
    (
        format!("{name} was removed; back in {home}"),
        format!("{name} gone; back in {home}"),
    )
}

/// `path` from the root, so the worktree keeps its place when the working folder
/// is deleted. One going up through `..` is resolved.
fn launch_path(path: &Path) -> PathBuf {
    let whole = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let up = |part| part == std::path::Component::ParentDir;
    if whole.components().any(up) {
        return whole.canonicalize().unwrap_or(whole);
    }
    whole
}

/// Work in `dir` when the process's own working folder was deleted. No
/// repository opens without one, and `vigia .` runs in its worktree.
fn restore_cwd(dir: &Path) {
    if std::env::current_dir().is_err() {
        let _ = std::env::set_current_dir(dir);
    }
}

/// Whether `folder` is there. One that cannot be read counts as there.
fn there(folder: &Path) -> bool {
    !matches!(folder.try_exists(), Ok(false))
}

/// The worktree at `to`, and not the repository above a folder that is not one.
fn open_tree(to: &Path) -> Result<Worktree, String> {
    restore_cwd(to);
    let found = Worktree::discover(to).map_err(|e| e.to_string())?;
    if vigia_core::worktree_key(found.workdir()) != vigia_core::worktree_key(to) {
        return Err("not a worktree".to_owned());
    }
    Ok(found)
}

/// Said when a worktree the reader opened cannot be: the wide form, then the
/// narrow.
fn open_alert(name: &str, reason: &str) -> (String, String) {
    (
        format!("could not open {name}: {reason}"),
        format!("can't open {name}"),
    )
}

/// What each path in one wake's burst now holds, for [`vigia_core::History::record_sized`].
pub fn sized<'p>(
    workdir: &'p Path,
    paths: &'p [String],
) -> impl Iterator<Item = (&'p str, Option<u64>)> + 'p {
    paths
        .iter()
        .map(move |path| (path.as_str(), weigh(workdir, path)))
}

/// What a written path now holds on disk, for [`vigia_core::History::record_sized`].
fn weigh(workdir: &Path, path: &str) -> Option<u64> {
    match std::fs::symlink_metadata(workdir.join(path)) {
        // A directory is not a write with a size, and on the platforms where it has one
        // it is a lie: `relative` admits directory events, and `symlink_metadata`
        // reports 0 for a directory on Windows but 4096 and rising on Linux and macOS.
        Ok(meta) if meta.is_dir() => None,
        Ok(meta) => Some(meta.len()),
        // A file that is gone weighs zero bytes, not "no size", and the difference is
        // the largest edit a reader can make.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(0),
        // Anything else is a size that could not be read rather than a file that is not
        // there: a permission change, a path that stopped being valid Unicode under us.
        Err(_) => None,
    }
}

/// How long the direction arrows stay lit after the last scroll.
pub const SCROLL_LINGER: std::time::Duration = std::time::Duration::from_millis(220);

/// How long a message in `voice` holds the footer, both transitions included.
#[must_use]
pub fn linger_for(voice: Voice) -> std::time::Duration {
    match voice {
        Voice::Said | Voice::Alert => NOTICE_LINGER,
        Voice::Arrived => ARRIVED_LINGER,
    }
}

/// How each voice arrives: the text crossfading into place, glyphs never moving,
/// because revealing characters leaves the line unreadable while it runs. Which
/// colour travels which way, and `None`'s meaning, are §11.1.
#[doc(hidden)]
pub fn arrival(voice: Voice, theme: &Theme) -> Option<tachyonfx::Effect> {
    let from = travels_from(voice, theme)?;
    Some(motion::fading(
        from,
        duration_for(voice),
        travelling(voice),
        false,
    ))
}

/// How each voice leaves: back to the hints' colour, by the road it came. The
/// message stays drawn throughout, or this lands on the hints instead.
#[doc(hidden)]
pub fn departure(voice: Voice, theme: &Theme) -> Option<tachyonfx::Effect> {
    let to = travels_from(voice, theme)?;
    Some(motion::fading(
        to,
        duration_for(voice),
        travelling(voice),
        true,
    ))
}

/// The road each voice's colour takes across the message: a receipt's from the
/// end it was typed at, a warning's from both ends at once, an announcement's
/// all at once, because it is the one nobody is watching arrive.
fn travelling(voice: Voice) -> AnyPattern {
    match voice {
        Voice::Said => SweepPattern::right_to_left(TRAVEL).into(),
        Voice::Arrived => AnyPattern::default(),
        Voice::Alert => RadialPattern::center()
            .with_transition_width(TRAVEL_IN)
            .into(),
    }
}

/// Columns the colour's leading edge is soft over as it crosses the message.
const TRAVEL: u16 = 12;

/// The same, for the warning that resolves from both ends at once.
const TRAVEL_IN: f32 = 10.0;

/// The colour a message travels from, and back to: the hints it replaces.
fn travels_from(voice: Voice, theme: &Theme) -> Option<ratatui::style::Color> {
    theme::contrast(theme.chrome_dim, voice_style(voice, theme))
}

/// Whether a failed walk takes the reader off where they are standing. Only one
/// does: the position's own commit will not resolve, so there is nowhere to stand,
/// and every other leaves them for the next wake to try again. A function rather
/// than a line in its one caller, so the rule can be asserted rather than read for.
#[doc(hidden)]
#[must_use]
pub fn comes_home(e: &vigia_core::Error, standing: &vigia_core::Standing) -> bool {
    matches!(e, vigia_core::Error::Standing(_))
        && !matches!(standing, vigia_core::Standing::Current)
}

/// What the footer says while the pane is parked and the tree moves under it. The
/// burst's count is the one number free: walking to learn more is what parking saves.
#[doc(hidden)]
#[must_use]
pub fn arrival_line(written: usize) -> Option<String> {
    match written {
        0 => None,
        1 => Some("1 file written in the working tree".to_owned()),
        many => Some(format!("{many} files written in the working tree")),
    }
}

/// How long a voice takes, arriving or leaving. One table: copies drift.
const fn duration_for(voice: Voice) -> std::time::Duration {
    match voice {
        Voice::Said => SAID_ARRIVING,
        Voice::Arrived => NOTICE_ARRIVING,
        Voice::Alert => ALERT_ARRIVING,
    }
}

const NOTICE_KEY: &str = "notice";

/// The least an alert gets when it comes back after a receipt cut in: its
/// arrival and departure are 0.9s of it, and under 1s still is a flash.
const ALERT_RETURN: std::time::Duration = std::time::Duration::from_secs(2);

/// What waits for the footer line: alerts in the order they came, each with the
/// time it is owed, and the latest receipt or announcement.
#[derive(Debug, Default)]
struct Waiting {
    alerts: std::collections::VecDeque<(String, std::time::Duration)>,
    notice: Option<(String, Voice)>,
}

/// The line when a message arrives.
#[derive(Debug)]
struct Showing {
    /// The flashed message and what it is still owed, departure included, or
    /// `None` for a standing warning.
    flashed: Option<(String, std::time::Duration)>,
    voice: Voice,
    leaving: bool,
}

/// What a message whose settled time ends at `spent` is still owed at `now`,
/// its departure included.
fn owed(spent: Instant, voice: Voice, now: Instant) -> std::time::Duration {
    (spent + duration_for(voice)).saturating_duration_since(now)
}

/// What an arrival asks of the line.
#[derive(Debug, PartialEq, Eq)]
enum Arrival {
    /// The line is free: show [`Waiting::next`].
    Next,
    /// Send what is showing away, in this voice; [`Waiting::next`] follows.
    Leave(Voice),
    /// The line is taken, and the message waits its turn.
    Wait,
}

impl Waiting {
    /// Take `message` in. An alert is never dropped, and one already showing or
    /// waiting is not taken twice. A receipt cuts in on an alert at once, and the
    /// alert waits first in line with what it had left.
    fn arrive(&mut self, message: String, voice: Voice, showing: Option<Showing>) -> Arrival {
        if voice == Voice::Alert {
            let shown = showing.as_ref().is_some_and(|s| {
                !s.leaving
                    && s.flashed
                        .as_ref()
                        .is_some_and(|(shown, _)| *shown == message)
            });
            if shown || self.alerts.iter().any(|(waiting, _)| *waiting == message) {
                return Arrival::Wait;
            }
            self.alerts.push_back((message, linger_for(Voice::Alert)));
        } else {
            self.notice = Some((message, voice));
        }
        let Some(showing) = showing else {
            return Arrival::Next;
        };
        // With no more than its departure left, its time is up and the next
        // paint sends it away.
        let spent = showing
            .flashed
            .as_ref()
            .is_some_and(|(_, left)| *left <= duration_for(showing.voice));
        if showing.leaving || spent {
            return Arrival::Wait;
        }
        match (showing.voice, showing.flashed) {
            (Voice::Alert, Some((alert, left))) if voice == Voice::Said => {
                self.alerts.push_front((alert, left.max(ALERT_RETURN)));
                Arrival::Leave(Voice::Alert)
            }
            (Voice::Alert, Some(_)) => Arrival::Wait,
            // An announcement is read when the reader looks back, so an alert
            // puts it back in line rather than ending it.
            (Voice::Arrived, Some((announced, _))) if voice == Voice::Alert => {
                self.notice.get_or_insert((announced, Voice::Arrived));
                Arrival::Leave(Voice::Arrived)
            }
            (shown, _) => Arrival::Leave(shown),
        }
    }

    /// Take back advice about the worktree the pane is leaving.
    fn leave_worktree(&mut self) {
        if let Some((message, _)) = &mut self.notice {
            *message = post::after_leaving(std::mem::take(message));
        }
    }

    /// What the line shows next and for how long: a receipt first, since it
    /// answers a key, then the oldest alert, then an announcement.
    fn next(&mut self) -> Option<(String, Voice, std::time::Duration)> {
        let receipt = matches!(self.notice, Some((_, Voice::Said)));
        if !receipt && let Some((message, owed)) = self.alerts.pop_front() {
            return Some((message, Voice::Alert, owed));
        }
        self.notice
            .take()
            .map(|(message, voice)| (message, voice, linger_for(voice)))
    }
}

/// Wakes taken in one go, so one gesture costs one paint.
const DRAIN_CAP: usize = 64;

/// Take the wake that woke the loop, plus everything already queued behind it.
fn drain(batch: &mut Vec<Wake>, first: Wake, rx: &Receiver<Wake>, cap: usize) {
    batch.clear();
    batch.push(first);
    while batch.len() < cap {
        match rx.try_recv() {
            Ok(wake) => batch.push(wake),
            Err(_) => break,
        }
    }
}

/// What helps a note in `workdir` that no session took. `busy` is whether one is
/// known to be there; otherwise every session in `registry` is asked, since a
/// note aimed at one that has gone may still have another to tell.
fn advice_for(workdir: &Path, registry: &vigia_core::Registry, busy: bool) -> post::Advice {
    let env = |key: &str| std::env::var(key).ok();
    let windows = cfg!(windows);
    let Some(files) =
        setup::Files::of(workdir, windows, env).filter(|files| files.in_use(windows, env))
    else {
        return post::Advice::None;
    };
    let there = busy || setup::registered(registry, post::probe);
    post::Advice::of(&setup::read(&files, windows, there), there)
}

/// The agent that gets a note `posted` sent to nobody at its next step: the one it
/// is `aimed` at, or with no session in `workdir` the one started there last.
fn next_reader(
    agents: &vigia_core::Subagents,
    workdir: &Path,
    aimed: Option<&str>,
    posted: &Posted,
) -> Option<vigia_core::Subagent> {
    let runs = vigia_core::Subagent::runs;
    match (posted, aimed) {
        (Posted::Sent(_), _) => None,
        (_, Some(id)) => agents.get(id).filter(runs),
        (Posted::Unregistered, None) => agents.shown_in(workdir).into_iter().rfind(runs),
        _ => None,
    }
}

/// Claude Code's setup, and what a press on it came to when one asked.
type ClaudeAnswer = (setup::Setup, Option<setup::Fixed>);

/// The answer when Claude Code's setup could not be looked at, which a press
/// is refused with.
fn no_setup(why: &str, complete: bool) -> ClaudeAnswer {
    let mut setup = setup::Setup::default();
    setup.trouble = Some(why.to_owned());
    let fixed = complete.then(|| setup::Fixed {
        refused: vec![why.to_owned()],
        ..Default::default()
    });
    (setup, fixed)
}

/// The terminal and everything drawn onto it that outlives one frame.
struct Shell {
    /// A changed image's built pictures, and the threads that build them.
    pictures: pictures::Pictures,
    session: Session,
    app: App,
    /// The footer's messages, clipped to the footer.
    notice_effects: EffectManager<String>,
    /// When the previous frame painted. The time since it is what an effect is
    /// told, through `effect_interval`, which may answer none of it.
    painted: Instant,
    /// Since when a frame has been held back for a terminal that is behind.
    held_since: Option<Instant>,
    /// The syntax classes of whatever is on screen, kept between frames.
    highlighter: Highlighter,
    /// What changed recently: the source for the sparkline, the recency gradient
    /// and the pulse.
    history: History,
    theme: Theme,
    /// What the header calls the working tree.
    name: String,
    /// The worktree's absolute path, spelled once for the links' `file://`
    /// targets.
    root: String,
    /// What the header calls the branch, or `None` when there is none to call.
    branch: Option<String>,
    /// The branch point, resolved once and kept as the standing it produces, so
    /// no frame pays a merge-base and the shell needs no `gix` of its own.
    branch_point: Option<vigia_core::Standing>,
    /// What the run this pane is not drawing holds. Both halves, because a pane
    /// whose only work is staged and hidden would otherwise read as a clean tree:
    /// the shown count is zero and the drawn run hid nothing.
    elsewhere: Counted,
    /// The reader's `hide` pattern, kept because two things outside the frame ask
    /// it: the count of the run this pane is not drawing, and the wake's burst.
    hide: Option<vigia_core::Hidden>,
    /// The reader's own config file, where one can be found. `None` with no home,
    /// which is what a refused write says rather than the launch.
    config_path: Option<PathBuf>,
    /// The file as the pane last knew it, and which refusals it has said.
    file: config::Watched,
    /// The watch on the file, armed once its folder exists.
    config_watch: Option<vigia_core::FileWatch>,
    /// The repository's other worktrees, watched once the tree's own watch is armed.
    others: Option<vigia_core::Others>,
    /// The branch against its upstream, counted while the tree's watch lives.
    drifts: Option<drift::Drifts>,
    /// The last of those counts, read once a paint: the header and the worktree
    /// menu both draw it.
    drift: Option<vigia_core::Drift>,
    /// The worktree menu's rows, read from disk when it opens and when the
    /// listing changes.
    menu_read: Option<MenuRead>,
    /// The session reads the open note box was last handed.
    sessions_read: outbox::Reads,
    /// The re-reads done when `W` found nothing listed, until the one it asked
    /// for is done.
    asked_reread: Option<u64>,
    /// Counts each listed commit while the history list is open, and how many
    /// of its counts the list holds.
    counter: Option<(commits::Counter, u64)>,
    /// The history list's reads and `b`'s branch point, started at the first of either.
    pager: Option<pager::Pager>,
    /// The scroll to restore once the branch point it was read from is found.
    returning: Option<view::Position>,
    /// Whether the history list was open on the last paint.
    positions_shown: bool,
    /// When the pulse drawn last changes with nothing written, so the wait lapses to a frame.
    pulse_due: std::cell::Cell<Option<Instant>>,
    /// Whether arming the watch was tried on a folder that exists, so a failure is
    /// not tried again on every save.
    config_armed: bool,
    /// A wake said the file changed, so the next paint reads it first.
    config_stale: bool,
    /// Why untracked files were last left out, as last said.
    untracked_said: Option<String>,
    /// The folders last said to be left out because they could not be entered.
    unreadable_said: Vec<String>,
    /// The ignore and attribute files last said to be unreadable.
    rules_said: Vec<vigia_core::UnreadableRule>,
    /// Whether [`RULES_PAST_CAP`] was the last thing said of them.
    past_cap_said: bool,
    /// How many unnamed unreadable folders the last alert counted.
    more_said: usize,
    /// What tells the tree's watch the `hide` pattern changed, once it is armed.
    hider: Option<vigia_core::Hider>,
    /// Whether the registry has been asked for a newer version since launch.
    update_asked: bool,
    /// What the terminal answered, for a protocol changed in the menu to be found from.
    answer: pictures::Answer,
    /// Whether the terminal draws 24-bit colour.
    truecolour: bool,
    /// Where a wake is sent from outside the loop.
    wakes: mpsc::Sender<Wake>,
    /// The last view collected successfully.
    screen: View,
    /// Where the last painted screen's regions and scrollbars were.
    regions: Regions,
    /// The overlays [`Self::regions`] was laid out for.
    laid: Overlays,
    /// What a mouse button is currently being held down on, if anything.
    held: Option<Held>,
    /// The bar a drag is currently moving, if one is.
    grabbed: Option<Grabbed>,
    /// What the pointer is resting on, when it is on something a click acts on.
    hovered: Option<Hovered>,
    /// The diff rows a drag has selected, in screen rows of the last paint.
    selected: Option<Selection>,
    /// A drag from a gutter under way, which ends by opening the box.
    noting: Option<notes::NoteDrag>,
    /// Whether a write came while [`Self::noting`] held the viewport still.
    follow_owed: bool,
    /// Which way the viewport is currently being moved, and until when.
    scrolling: Option<(Grabbed, isize)>,
    /// When the mark above stops being true.
    scrolling_until: Option<Instant>,
    /// What waits for the line once the message on it has left.
    waiting: Waiting,
    /// When a spent message has finished leaving. It is still drawn until then,
    /// because an outro over a line the hints have already taken back animates
    /// the wrong thing.
    leaving: Option<Instant>,
    /// The demand the last warm was handed, so a demand nothing can serve is
    /// asked for once rather than on every frame.
    served: Vec<String>,
    /// The same for the blocks an answer quoted, whose grammar a path cannot name.
    served_quotes: Vec<vigia_core::Uncompiled>,
    /// Whether the tree has changed since the last warm was spawned.
    written: bool,
    /// The warm this shell last asked for, if any.
    warming: Option<std::thread::JoinHandle<vigia_core::WarmReport>>,
    /// The reader's notes on this worktree, or `None` when the environment names
    /// no directory to keep them in.
    store: Option<Store>,
    /// The agent sessions that have registered a socket against this worktree,
    /// which Enter posts into. `None` alongside `store`, for the same reason.
    registry: Option<Registry>,
    /// The watch over the store, or `None` until something has written there.
    store_watch: Option<StoreWatch>,
    /// Whether the tree's watch ended or never armed, and no other is arming.
    watch_over: bool,
    /// Whether a failed arm was tried again since a watch or a folder last spoke.
    rearmed: bool,
    /// While the pane waits for its worktree's folder or home's: each, watched
    /// from the folder above, or with `true` for what is in it.
    folder_watches: Vec<((PathBuf, bool), vigia_core::FileWatch)>,
    /// A wake said the store changed and no paint has read it back yet.
    notes_stale: bool,
    /// Whether the list's facts are owed a walk: set when the tree moves, the list opens
    /// or the pane does, so the arrows re-measure nothing.
    places_stale: bool,
    /// Whether `elsewhere` needs a new count. Counting reads every tree under `HEAD`.
    elsewhere_stale: bool,
    /// Whether the last count left sides unweighed.
    recount: bool,
    /// What the pane holds of the store between wakes: the notes as listed and
    /// the ones on their way off the screen.
    ledger: Ledger,
    /// The effects running over notes' rows.
    note_effects: NoteEffects,
    /// The effect over the note box's rows while it arrives or leaves.
    box_effect: Option<Timed>,
    /// The flipped state cell's own, over the cells it drew. B22's only motion.
    menu_effect: Option<Timed>,
    /// What the last listing had to say, so the alert is said when that changes
    /// and not on every wake.
    alerts: Alerts,
    /// Whether an effect was drawing at the previous paint, which decides what the
    /// next one is told passed.
    effects_ran: bool,
    /// Which worktree the pane is in, counted from the first: a wake tagged
    /// with another came from a worktree it left.
    visit: u64,
    /// The worktree the pane was launched in, where it goes back to.
    home: PathBuf,
    /// The wakes of a batch still untaken when the pane opened another worktree.
    carried: Vec<Wake>,
    /// Ends the tree watch's thread when the pane leaves the worktree.
    watch_stop: Option<vigia_core::Stop>,
    /// Where the reader stood and read in each worktree the pane left.
    kept: std::collections::HashMap<PathBuf, crate::app::Kept>,
    /// Where a worktree the pane has not been in starts.
    fresh: crate::app::Kept,
}

// On every way out, while the screen is still this pane's: the terminal keeps
// a Kitty image past this process until told.
impl Drop for Shell {
    fn drop(&mut self) {
        self.pictures.retire_all();
        self.write_retired();
        use std::io::Write;
        let _ = self.session.screen().backend_mut().flush();
    }
}

impl Shell {
    /// Tell the pictures the window's size now, which the cell follows.
    fn follow_window(&mut self) {
        if self.pictures.follows_cell()
            && let Ok(window) = ratatui::crossterm::terminal::window_size()
            && self.pictures.window_sized(window)
        {
            self.app.picture_cell(self.pictures.device_cell());
        }
    }

    /// Send the Kitty deletes owed. A failed write leaves the images to the
    /// terminal's own quota.
    fn write_retired(&mut self) {
        let retired = self.pictures.retired_ids();
        self.delete_images(retired);
    }

    /// Delete Kitty images `ids`, each after its upload stops.
    fn delete_images(&mut self, ids: Vec<u32>) {
        let tmux = self.pictures.tmux();
        for id in ids {
            let _ = self.session.delete(id, kitty::delete(id, tmux));
        }
    }

    /// Hand the writer the Kitty images now on screen, and stop the uploads of
    /// those that left it. A stopped one is deleted, since the terminal may
    /// hold part of it.
    fn write_uploads(&mut self) {
        let (uploads, stopped) = self.pictures.uploads();
        self.delete_images(stopped);
        for upload in uploads {
            let _ = self.session.upload(upload);
        }
    }

    /// The diff region's height for `action`, or zero where it reads none.
    fn diff_rows_for(
        &mut self,
        action: Action,
        frame: &vigia_core::Frame,
    ) -> Result<usize, Failure> {
        if !action.needs_height() {
            return Ok(0);
        }
        let files = frame.files();
        let chrome = self.chrome(frame);
        let area = self.area()?;
        Ok(diff_height(
            area,
            &chrome,
            files.len(),
            view::list_rows_wanted(files),
        ))
    }

    /// The chrome as the pane stands, pulse included.
    fn chrome(&self, frame: &vigia_core::Frame) -> Chrome {
        let mut chrome = self.app.chrome(
            &self.name,
            self.branch.as_deref(),
            crate::app::Stood {
                standing: frame.standing(),
                now: epoch_now(),
            },
            self.pointing(),
            self.elsewhere,
            &self.root,
        );
        // The rows wake the pane only while they are drawn, and before `beat`
        // reads when the pane is next due.
        if let Some(others) = &self.others {
            others.show(chrome.worktrees.is_some());
        }
        chrome.pulse = self.beat();
        chrome.drift.clone_from(&self.drift);
        chrome
    }

    /// Hand the open note box the sessions working here, when they change.
    fn sync_sessions(&mut self, now: Instant) {
        let Some(others) = self.others.as_ref() else {
            return;
        };
        let open = self.app.box_open() || self.app.outbox().wants_agents();
        if !open {
            others.want_sessions(false);
            return;
        }
        // Before the want: a read it asks for can finish before the next line, and
        // is to answer for these.
        let reads = others.agent_reads();
        others.seek(self.sought());
        let wanted = others.want_sessions(true);
        if !wanted {
            self.app.outbox_mut().forget_back();
        }
        let first = !self.sessions_read.landed();
        if !self.sessions_read.due(reads, wanted) {
            return;
        }
        // A `/clear` changes whose a note is and writes nothing in the store.
        self.reload_notes(now);
        let Some(others) = self.others.as_ref() else {
            return;
        };
        // What was asked for waits until each note's agent was looked for.
        if !others.seek(self.sought()) && first {
            self.sessions_read.pass(reads);
            return;
        }
        let mut sessions = self.own_sessions();
        let active: std::collections::HashMap<String, SystemTime> = others
            .agents(others.own_key())
            .into_iter()
            .map(|agent| (agent.id, agent.active))
            .collect();
        // The one prompted last leads. The sort keeps the menu's order on a tie.
        sessions.sort_by_key(|session| std::cmp::Reverse(active.get(&session.id).copied()));
        let (ended, silent) = (others.ended(), others.silent());
        let mut started = others.subagents(others.own_key());
        started.retain(|agent| !silent.contains(&agent.id));
        sessions.extend(worktrees::agents_here(&started, &self.session_names()));
        let aim = self.app.note_box().and_then(notes::NoteBox::recipient);
        let heir = aim.and_then(|aim| Some((aim.id.clone(), others.went_on(&aim.id)?)));
        let next = self.app.outbox().next_agent().map(|agent| agent.session);
        let next_heir = next.as_ref().and_then(|id| others.went_on(id));
        let next_ended = next.is_some_and(|id| ended.contains(&id) || silent.contains(&id));
        let far = worktrees::agents_away(others.away());
        let fallback = worktrees::finished_last(&started).map(|it| it.session.clone());
        let agents = sessions
            .iter()
            .map(|session| outbox::Agent {
                id: session.id.clone(),
                name: session.label.clone(),
                elsewhere: None,
                outdated: false,
            })
            .chain(far)
            .collect();
        let outbox = self.app.outbox_mut();
        outbox.set_fallback(fallback);
        outbox.set_agents(agents);
        let far = outbox.auto().filter(|agent| agent.elsewhere.is_some());
        let far = far.map(|agent| notes::Recipient {
            id: agent.id.clone(),
            label: agent.name.clone(),
        });
        if let Some((was, now)) = heir {
            self.app.box_follow(&was, &now);
        }
        if let Some(said) = self.app.settle_choice(next_heir, next_ended) {
            self.say(said, Voice::Alert, now);
        }
        match far {
            Some(session) => self.app.set_box_elsewhere(session),
            None => self.app.set_box_sessions(sessions),
        }
        if self.app.set_ended(ended, silent)
            && let Some(others) = &self.others
        {
            others.read_again();
        }
    }

    /// The agents the pane needs to know the end of: those with a note here, the
    /// one the open box is aimed at, and the one chosen for the next note.
    fn sought(&self) -> std::collections::HashSet<String> {
        let holders = self.app.outbox().holders();
        let aimed = self.app.note_box().and_then(notes::NoteBox::recipient);
        holders
            .map(|agent| agent.session.clone())
            .chain(aimed.map(|agent| agent.id.clone()))
            .chain(self.app.outbox().next_agent().map(|agent| agent.session))
            .collect()
    }

    /// Start, feed and read the commit counter while the history list is open,
    /// and drop it and its counts when the list closes.
    fn sync_counts(&mut self, worktree: &Worktree) {
        if !self.app.positions_open() {
            // Kept, idle, for the next open: a worker per open would leave one
            // still counting behind each close.
            if let Some((counter, seen)) = self.counter.as_mut()
                && !counter.is_clear()
            {
                counter.reset();
                *seen = counter.counts();
                self.app.set_counted(std::collections::HashMap::new());
                self.app.set_ahead(None);
            }
            return;
        }
        let svg = self.app.draws_pictures();
        if self
            .counter
            .as_ref()
            .is_some_and(|(counter, _)| counter.svg != svg)
        {
            self.counter = None;
        }
        // A new counter starts from nothing, so nothing counted before is kept.
        if self.counter.is_none() {
            self.app.set_counted(std::collections::HashMap::new());
            self.app.set_ahead(None);
        }
        let (counter, seen) = self.counter.get_or_insert_with(|| {
            let wakes = TreeWakes::new(&self.wakes, self.visit);
            let under = commits::Under {
                hide: self.hide.clone(),
                svg,
            };
            let counter =
                commits::Counter::start(worktree.workdir().to_path_buf(), under, move || {
                    wakes.send(Wake::Counted);
                });
            (counter, 0)
        });
        if counter.counts() != *seen {
            let (counted, counts) = counter.counted();
            *seen = counts;
            self.app.set_counted(counted);
        }
        // Asked again when the point moves, so a count is never drawn beside
        // another ref's name.
        if let Some((point, _)) = self.app.places().point.as_ref() {
            counter.ask_ahead(point);
        }
        self.app.set_ahead(counter.ahead());
        counter.ask(&self.app.uncounted());
    }

    /// Tell the app whether there is another worktree for its menu to list, and
    /// fill the menu while it is open.
    fn sync_others(&mut self) {
        self.drift = self.drifts.as_ref().and_then(drift::Drifts::current);
        let any = self.others.as_ref().is_some_and(vigia_core::Others::any);
        self.app.set_listable(any);
        if let Some(others) = self.others.as_ref() {
            if self.app.take_worktrees_asked() && self.asked_reread.is_none() {
                self.asked_reread = Some(others.rereads());
                others.reread();
            }
            if self
                .asked_reread
                .is_some_and(|asked| others.rereads() > asked)
            {
                self.asked_reread = None;
                // Read again: the re-read can land after `any` was read above.
                self.app.set_listable(others.any());
                self.app.worktrees_found();
            }
        }
        let now = Instant::now();
        let Some(others) = self.others.as_ref().filter(|_| self.app.worktrees_open()) else {
            if self.menu_read.take().is_some() {
                self.app.set_worktree_rows(Vec::new(), now);
            }
            return;
        };
        let listed = others.list();
        let branch = &self.branch;
        let reads = others.agent_reads();
        let tallies = others.tally_reads();
        let fresh = self
            .menu_read
            .as_mut()
            .filter(|read| read.listed == listed && &read.branch == branch && read.reads == reads);
        let mut counted = true;
        if let Some(read) = fresh {
            counted = std::mem::replace(&mut read.tallies, tallies) != tallies;
            for row in &mut read.rows {
                if let Some(other) = listed.iter().find(|other| other.key() == row.key) {
                    row.activity = Some(others.activity(other, now));
                }
                if counted {
                    row.take_counts(others, &listed);
                }
            }
        } else {
            let own = worktrees::Own {
                key: others.own_key().to_path_buf(),
                workdir: PathBuf::from(&self.root),
                branch: self.branch.clone(),
            };
            let active: Vec<_> = listed
                .iter()
                .map(|other| (other.clone(), others.activity(other, now)))
                .collect();
            let mut rows = worktrees::menu_rows(&own, &active, |key| others.agents(key));
            worktrees::add_agents(&mut rows, &self.session_names(), |key| {
                others.subagents(key)
            });
            for row in &mut rows {
                row.take_counts(others, &listed);
            }
            self.menu_read = Some(MenuRead {
                listed,
                branch: self.branch.clone(),
                rows,
                reads,
                tallies,
            });
        }
        // The pane's own row says what the header says.
        let own = self.screen.drawn_churn().map(|run| vigia_core::Tally {
            added: run.added,
            removed: run.removed,
            ahead: 0,
            files: u32::try_from(self.screen.files).unwrap_or(u32::MAX),
        });
        let mut rows = self
            .menu_read
            .as_ref()
            .map(|read| read.rows.clone())
            .unwrap_or_default();
        let branch = self.branch.as_deref();
        let own_drift = self.drift.clone().filter(|drift| drift.is_on(branch));
        for row in rows.iter_mut().filter(|row| row.own) {
            row.tally = own;
            row.drift.clone_from(&own_drift);
        }
        self.app.set_worktree_rows(rows, now);
        // Read after the rows are set, since they can move the cursor.
        others.focus(self.app.worktree_at());
        if counted {
            self.app.set_worktree_files(others.files());
        }
    }

    /// The header's pulse, while the repository has another worktree.
    fn beat(&self) -> Option<Beat> {
        self.pulse_due.set(None);
        let others = self.others.as_ref().filter(|others| others.any())?;
        let now = Instant::now();
        // An age in the worktree menu changes with nothing written.
        let ages = self
            .menu_read
            .iter()
            .flat_map(|read| &read.rows)
            .filter_map(|row| {
                let last = row.activity?.last?;
                Some(now + render::age_due(now.saturating_duration_since(last)))
            });
        self.pulse_due
            .set(others.due(now).into_iter().chain(ages).min());
        let (cells, hot) = others.cells(now);
        Some(Beat {
            cells: cells
                .iter()
                .map(|&level| self.app.glyphs().pulse(level))
                .collect(),
            hot,
        })
    }

    /// The cell a step button is being held on, for the frame that draws it lit.
    /// What the pointer is doing this frame, as the one value the chrome takes.
    fn pointing(&self) -> Pointing {
        Pointing {
            pressed: self.pressed(),
            gripped: self.gripped(),
            hovered: self.hovered(),
            selected: self.selected,
            noting: self
                .noting
                .as_ref()
                .and_then(|drag| drag.rows(&self.screen, self.regions.diff.top)),
            scrolling: self.scrolling,
        }
    }

    fn pressed(&self) -> Option<(u16, u16)> {
        self.held.map(Held::at)
    }

    /// Which region's bar is being dragged, for the frame that draws its thumb
    /// lit.
    fn gripped(&self) -> Option<Grabbed> {
        self.grabbed
    }

    /// What the pointer is over, for the frame that marks it.
    fn hovered(&self) -> Option<Hovered> {
        self.hovered
    }

    /// Whether anything drawn is still moving. Asked by the clock that offers
    /// the next frame and by the record of whether one drew, so the two cannot
    /// disagree about what counts as an effect.
    fn effects_running(&self) -> bool {
        self.notice_effects.is_running()
            || self.note_effects.is_running()
            || self.box_effect.as_ref().is_some_and(Timed::is_running)
            || self.menu_effect.as_ref().is_some_and(Timed::is_running)
    }

    /// How long the loop may block before something here has to act.
    fn patience(&self, frame: &vigia_core::Frame, now: Instant) -> Option<std::time::Duration> {
        // Every deadline is folded here rather than at the receive, so `patience`
        // stays the one place that decides whether this program owns a timer.
        input::patience(
            input::Deadlines {
                held: self.held,
                linger: self.scrolling_until,
                // The departure's deadline outranks the message's own, which
                // is spent by then: `patience` folds a past deadline to zero,
                // so offering it would spin the loop flat out until the
                // departure finished instead of asking for frames.
                notice: self.leaving.or_else(|| self.app.flash_until()),
                ageing: self.history.ages_in(now),
                // The frame owns the instant its last waiting file settles, and is
                // asked at decide time, as the window is.
                settling: frame.settles_in(SystemTime::now()),
                recount: self.recount,
                // The effect says when it is finished, so the clock is asked for a
                // frame only while one is running and goes untimed the moment none is.
                arriving: self.effects_running().then(|| now + ARRIVING_FRAME),
                // The frame after a departure ends is the one that drops its rows.
                departing: self.ledger.ends_in(),
                // And the frame after the box has left is the one that drops its.
                closing: self.app.box_ends_in(),
                held_back: forced_at(self.held_since, self.session.writer().unwritten())
                    .into_iter()
                    .chain(self.pager.as_ref().and_then(pager::Pager::held_until))
                    .min(),
                reread: self.file.due(),
                pulse: self.pulse_due.get(),
            },
            now,
        )
    }

    /// The cells the box drew on the last paint, which a press is judged against.
    fn box_area(&self) -> Option<Rect> {
        render::box_cells(&self.regions, &self.screen)
    }

    /// Note which way an action is moving the viewport, so the bar can say so.
    fn note_scroll(&mut self, action: Action, now: Instant) {
        // The routing lives in `input::scroll_mark`, beside the key map it is a
        // fact about, and is driven directly by a test there. What is left here
        // is arming the clock that expires it.
        if let Some(mark) = input::scroll_mark(action, self.regions) {
            self.scrolling = Some(mark);
            self.scrolling_until = Some(now + SCROLL_LINGER);
        }
    }

    /// Walk status once the frame's wait on a moved file has run out, so the
    /// heights it kept are asked again. On every path to a paint, so a spent
    /// deadline is consumed on the turn that finds it and not on a timeout.
    fn settle_heights(&mut self, frame: &mut vigia_core::Frame) {
        if let Err(e) = frame.advance_if_settled(SystemTime::now()) {
            self.walk_failed(frame, &e);
        }
    }

    /// Pair the renames the worker scored since the last frame: the walk again,
    /// once, with their scores filed.
    fn settle_pairs(&mut self, frame: &mut vigia_core::Frame) {
        let found = self.pictures.found_pairs();
        if let Err(e) = self.pictures.pair(frame, found) {
            self.walk_failed(frame, &e);
        }
    }

    /// Say what a failed walk was, and come home where [`comes_home`] says to.
    ///
    /// A base can be rebased, amended or collected out from under a pane open for
    /// days, and the tick is the only walk that runs with nobody there. Left
    /// standing, the pane holds its last picture for the life of the process, which
    /// on a monitor reads as a tree that stopped changing.
    fn walk_failed(&mut self, frame: &mut vigia_core::Frame, e: &vigia_core::Error) {
        self.app.warn(e.to_string());
        if !comes_home(e, frame.standing()) {
            return;
        }
        self.branch_point = None;
        self.app.stands(crate::app::Asked::Current);
        // Owed here as well as in `apply`, which this path does not reach: an open list
        // would keep drawing the branch it was measuring from.
        self.places_stale = true;
        frame.stand(vigia_core::Standing::Current);
        match frame.advance() {
            Ok(()) => self.app.stood(),
            Err(e) => self.app.warn(e.to_string()),
        }
    }

    /// Clear the direction mark once its burst has stopped.
    fn settle_scroll(&mut self, now: Instant) {
        if input::settled(self.scrolling_until, now) {
            self.scrolling = None;
            self.scrolling_until = None;
        }
    }

    /// Apply `action`, taking any wash with it. A wash belongs to a gesture the
    /// pointer is still performing, so anything else arriving ends it, and `Esc`
    /// cancels that gesture rather than leaving. A resize is the exception: it is a
    /// redraw and no state change, and [`repainted`] retires the mark if the regions
    /// really moved.
    fn apply(
        &mut self,
        action: Action,
        frame: &mut vigia_core::Frame,
        worktree: &Worktree,
        height: usize,
    ) -> vigia_core::Result<bool> {
        // Reachable only while the button is down: the drag is what is open then.
        if action == Action::Escape && (self.selected.is_some() || self.noting.is_some()) {
            self.deselect();
            self.noting = None;
            return Ok(true);
        }
        if action == Action::Refresh {
            self.pictures.refresh();
            if let Err(e) = self.session.clear() {
                self.app.warn(format!("redraw: {e}"));
            }
        }
        if matches!(action, Action::Redraw | Action::Refresh) {
            self.follow_window();
        }
        if !matches!(action, Action::Redraw | Action::Refresh) {
            self.deselect();
            self.noting = None;
        }
        let opened = self.app.positions_open();
        let menu_was_open = self.app.menu_open();
        let list_was_open = self.app.notes_list_open();
        let stood = frame.standing().clone();
        let carried = self.app.apply(action, frame, height)?;
        self.stand(frame, worktree);
        let menu_opened = !menu_was_open && self.app.menu_open();
        if menu_opened {
            self.count_unused();
        }
        // The list says when Claude Code is not connected, once it has no notes.
        let list_opened = !list_was_open && self.app.notes_list_open();
        if (menu_opened || list_opened) && !self.app.fixing_claude() {
            self.ask_claude(worktree, false);
        }
        // Owed where the list opened or the pane moved and on no other keystroke: the
        // facts are a walk, and a caret crossing a row re-measures nothing.
        self.places_stale |= opened != self.app.positions_open() || &stood != frame.standing();
        Ok(carried)
    }

    /// Put the frame where the reader asked to stand, and walk it if that moved.
    ///
    /// The request is a bool on `App`, because finding a branch point is a
    /// repository question and `App` answers none of those. A branch with nothing
    /// to measure from keeps the pane where it is and says so, rather than
    /// emptying it for a reason nothing explains.
    ///
    /// Called after every action and answering in a comparison for all but the one
    /// that can change the request. Asking the state rather than keeping a list of
    /// the actions that move it is what stops the list going stale behind a second
    /// gesture that moves it later.
    fn stand(&mut self, frame: &mut vigia_core::Frame, worktree: &Worktree) {
        let wanted = match self.app.asked() {
            crate::app::Asked::Current => vigia_core::Standing::Current,
            // Already resolved: the walk that drew the row is what found the commit.
            crate::app::Asked::At(standing) => standing.clone(),
            crate::app::Asked::BranchPoint => {
                let pager = started(&mut self.pager, &self.wakes, self.visit, worktree);
                let waited = pager.waits();
                match pager.point(&mut self.branch_point) {
                    // A note or a selection begun since: the lines under it must
                    // not change.
                    Ok(Some(_)) if waited && self.marking() => {
                        self.app.stands(self.asked_of(frame.standing()));
                        self.returning = None;
                        return;
                    }
                    Ok(Some(standing)) => standing,
                    // On its way: the pane stays where it is until it lands.
                    Ok(None) => return,
                    Err(e) => {
                        self.app.warn(e);
                        self.app.stands(crate::app::Asked::Current);
                        self.returning = None;
                        return;
                    }
                }
            }
        };
        if !matches!(self.app.asked(), crate::app::Asked::BranchPoint) {
            self.returning = None;
            if let Some(pager) = self.pager.as_mut() {
                pager.forget_point();
            }
        }
        // Against the frame rather than a remembered flag, which is what lets a third
        // place exist: a list of the gestures that move it would go stale.
        if &wanted == frame.standing() {
            return;
        }
        let previous = frame.standing().clone();
        let returning = self.returning.take();
        let unread = self.app.position() == view::Position::default();
        // Asked before the walk, because the walk is what can change it.
        let reaching = matches!(self.app.asked(), crate::app::Asked::BranchPoint);
        frame.stand(wanted);
        // Walked here for `ToggleStaged`'s reason: the frame this paint draws
        // has to be the one the token names. A failed walk leaves the previous
        // frame whole, so the token goes back with it rather than naming a
        // comparison the body underneath is not drawing.
        match frame.advance() {
            Ok(()) => {
                self.app.stood();
                if let Some(position) = returning
                    && unread
                {
                    self.app.read_at(position);
                }
            }
            Err(e) => {
                self.app.warn(e.to_string());
                // Taken again on the next press rather than replayed, and only
                // where the walk that failed is this base's: a branch can be
                // rebased or collected out from under a pane that has been open
                // for days, and a kept base the object database has lost fails
                // the same way for as long as the process lives. A row the list
                // named is not this base, so its failure keeps the resolution.
                if reaching {
                    self.branch_point = None;
                }
                self.app.stands(self.asked_of(&previous));
                frame.stand(previous);
            }
        }
    }

    /// Whether a note or a selection is open on the lines drawn.
    fn marking(&self) -> bool {
        self.app.box_open() || self.selected.is_some() || self.noting.is_some()
    }

    /// Move to the branch point `b` was waiting for, if this read found it.
    fn point_landed(&mut self, frame: &mut vigia_core::Frame, worktree: &Worktree) {
        let stood = frame.standing().clone();
        self.stand(frame, worktree);
        self.places_stale |= &stood != frame.standing();
    }

    /// Drop the wash and the lines it stood for together: clearing one and not the
    /// other leaves a send carrying rows nothing on screen is claiming.
    fn deselect(&mut self) {
        self.selected = None;
        self.app.select(None);
    }

    /// End a drag on the clipboard: `span` is what the last painted frame washed.
    ///
    /// Resolved here rather than read off `App`, whose own resolve runs only on a
    /// frame that collects: the loop paints once per drained batch, so a press and its
    /// release can share one and leave nothing collected in between. `Shell::regions`
    /// is the layout those screen rows were read against.
    fn send_wash(&mut self, span: Selection) {
        if let Some(lines) = self.screen.lines_in(span.offsets(self.regions.diff.top)) {
            self.app.send(&lines);
        }
    }

    /// The button came up from a gutter: open the box on the pressed line where
    /// it stands now. One the diff no longer has opens nothing.
    fn end_press(
        &mut self,
        held: &notes::NoteDrag,
        frame: &mut vigia_core::Frame<'_>,
        worktree: &Worktree,
    ) -> Result<(), Failure> {
        // First the screen as it is, which a write in this batch is not on yet, then
        // the line with a few above it, then alone where those wrap past the screen.
        for lead in [None, Some(app::NOTE_LEAD), Some(0)] {
            let Some(span) = self.held_now(held, frame) else {
                return Ok(());
            };
            if span.is_drawn(&self.screen) {
                break;
            }
            if let Some(lead) = lead {
                if !span.is_click() {
                    return Ok(());
                }
                if let Err(e) = self.app.show_line(span.press(), lead, frame) {
                    self.app.warn(e.to_string());
                }
            }
            self.draw(frame, worktree, Instant::now())?;
        }
        if let Some(span) = self.held_now(held, frame)
            && span.is_drawn(&self.screen)
        {
            self.open_box(&span, Instant::now());
        }
        Ok(())
    }

    /// [`App::held_now`], with a failed read said on the footer.
    fn held_now(
        &mut self,
        held: &notes::NoteDrag,
        frame: &mut vigia_core::Frame<'_>,
    ) -> Option<notes::NoteDrag> {
        self.app.held_now(held, frame).unwrap_or_else(|e| {
            self.app.warn(e.to_string());
            None
        })
    }

    /// Open the box under the line a press landed on, with the text of the open
    /// note already there when there is one, and arm its entrance. With no store
    /// to write to, and on a pane too narrow to draw the box, there is nothing
    /// to open: the footer says so instead.
    fn open_box(&mut self, span: &notes::NoteDrag, now: Instant) {
        if self.store.is_none() {
            self.say(state::no_home(), Voice::Alert, now);
            return;
        }
        if !notes::has_room(self.regions) {
            self.say(
                "no room for a note on this pane".to_owned(),
                Voice::Alert,
                now,
            );
            return;
        }
        let Some((from, to)) = span.offsets(&self.screen, self.regions.diff.top) else {
            return;
        };
        let Some((anchor, existing)) = notes::opening(&self.screen, from, to, self.app.notes())
        else {
            return;
        };
        // A box still leaving stands in for the note it holds, so the screen
        // this press landed on no longer marks that line: without asking the
        // box, the press would open an empty one and Enter would write a second
        // note beside the first.
        let existing = existing.or_else(|| self.app.box_over(&anchor).cloned());
        self.app.open_box(anchor, existing.as_ref());
        self.sessions_read.again();
        self.box_effect = Some(Timed::armed(notes::box_entrance(&self.theme), now));
    }

    /// Enter: write what the box holds, close it at once, and read the store
    /// back so the next frame draws the note arriving under its line. A write
    /// the store refuses is a footer alert and the box stays with its text,
    /// which is B7's rule for a monitor's own writes and the reader's words kept.
    fn commit_box(&mut self, tx: &Sender<Wake>, now: Instant) {
        if self.store.is_none() {
            return;
        }
        let ended = self.app.note_box().and_then(|open| {
            let agent = open.ended()?;
            Some((agent.clone(), open.has_choice()))
        });
        if let Some((agent, others)) = ended {
            self.app.box_drop_target(&agent.id);
            // With nobody else to take it, it is for the next agent here.
            if others {
                self.say(notes::ended_said(&agent.label), Voice::Alert, now);
                return;
            }
        }
        let Some(store) = self.store.clone() else {
            return;
        };
        let Some(open) = self.app.note_box() else {
            return;
        };
        let arrived = match notes::commit(&store, open) {
            Ok(Committed::Written(id) | Committed::Rewritten(id)) => Some(id),
            Ok(Committed::Withdrawn(_) | Committed::Nothing) => None,
            Err(e) => {
                // The box stays, with what was typed.
                self.say(format!("could not save the note: {e}"), Voice::Alert, now);
                return;
            }
        };
        // What goes to the agent is the note as the store took it, never the
        // box's own copy, so the two rungs cannot disagree. A note simply gone
        // was withdrawn by another hand between the two acts, which is a race
        // rather than a fault and says nothing.
        let mut posting = match arrived.as_ref().map(|id| store.get(id)) {
            Some(Err(e)) => {
                self.say(
                    format!("wrote the note but could not read it back: {e}"),
                    Voice::Alert,
                    now,
                );
                None
            }
            Some(Ok(note)) => note,
            None => None,
        };
        let to = match posting.as_ref().map(|it| store.holder(&it.id)) {
            Some(Ok(to)) => to.map(|agent| agent.session),
            Some(Err(e)) => {
                self.say(
                    format!("wrote the note, but no agent was told: {e}"),
                    Voice::Alert,
                    now,
                );
                posting = None;
                None
            }
            None => None,
        };
        let taken = self.app.take_box();
        // The agent chosen for the next note was for this one.
        if arrived.is_some()
            && let Some(open) = taken.filter(|open| open.over().is_none())
        {
            // One kept to send still has to reach that agent.
            if open.enter() == notes::Enter::Keeps {
                self.app.outbox_mut().keep_choice();
            } else {
                self.app.outbox_mut().choose(outbox::To::Auto);
            }
        }
        self.box_effect = None;
        // The first write made the directory, so there is something to watch.
        if arrived.is_some() && self.store_watch.as_ref().is_none_or(StoreWatch::stale) {
            self.watch_store(tx, now);
        }
        self.reload_notes(now);
        if let Some(id) = arrived {
            self.note_effects
                .arm(vec![Change::Written(id)], &self.theme, now);
        }
        if let Some(note) = posting {
            self.post_notes(tx, vec![note], to);
        }
    }

    /// Hand the notes, in one message, to the agent `to`, or to every one in this
    /// worktree without it, which is spec §11.2 B21 ruling 6's second half: the store is written
    /// first either way, and this runs after it.
    ///
    /// On a thread of its own, because opening a socket is the one act here that
    /// waits on something outside this process and a session that has ended must
    /// never be something the pane learns about by waiting. The footer's word
    /// comes back as a wake, and the note is already drawn under its line by
    /// then, so nothing on screen is waiting for it either.
    fn post_notes(&self, tx: &Sender<Wake>, notes: Vec<Note>, to: Option<String>) {
        let Some(registry) = self.registry.clone() else {
            return;
        };
        // Asked on the posting thread, when it lists.
        let registry = registry.reading(process::directories());
        let asked = registry.clone();
        let away = to.clone().map(|to| (registry.clone(), to));
        let (root, tx) = (self.root.clone(), tx.clone());
        let (workdir, visit) = (PathBuf::from(&root), self.visit);
        let started = self.store.as_ref().and_then(|it| it.dir().parent());
        let started =
            started.map(|root| vigia_core::Subagents::open(root).reading(process::directories()));
        let (agents, aimed) = (started.clone(), to.clone());
        let (beside, names) = (started.clone(), self.session_names());
        let named = self.own_sessions();
        let others = self.app.outbox().agents().to_vec();
        let name = move |id: &str| {
            let held = named.iter().find(|session| session.id == id);
            held.map(|session| session.label.clone()).or_else(|| {
                let away = others.iter().find(|agent| agent.id == id);
                away.map(|agent| agent.name.clone())
            })
        };
        post::spawn(
            registry,
            to,
            move || {
                let root = Path::new(&root);
                let placed = |note| {
                    let around = post::context_for(root, &note);
                    (note, around)
                };
                let notes: Vec<post::Placed> = notes.into_iter().map(placed).collect();
                let messages = post::contents(&notes);
                let Some((_, to)) = away.filter(|(registry, to)| registry.away(to).is_some())
                else {
                    return messages;
                };
                let here = agents.map(|it| it.shown_in(root)).unwrap_or_default();
                let finished = worktrees::finished_last(&here).filter(|it| it.session == to);
                let mut said = post::content_away(root);
                said.extend(finished.map(post::content_finished));
                messages.ending(&said)
            },
            move |posted| {
                let busy = posted == Posted::Busy;
                let say = move || {
                    let reader = started
                        .and_then(|it| next_reader(&it, &workdir, aimed.as_deref(), &posted));
                    if let Some(agent) = reader {
                        // Read now: the list can be from before its task was known.
                        let here = beside.map(|it| it.shown_in(&workdir)).unwrap_or_default();
                        let here = worktrees::agents_here(&here, &names);
                        let named = here
                            .iter()
                            .find(|it| it.id == agent.id && agent.task.is_some());
                        let said = named.map_or(agent.called(), |it| it.label.as_str());
                        let said = post::next_step(said);
                        let _ = tx.send(Wake::Posted(visit, said));
                        return;
                    }
                    let advice = match posted {
                        Posted::Sent(_) => post::Advice::None,
                        _ => advice_for(&workdir, &asked, busy),
                    };
                    let _ = tx.send(Wake::Posted(visit, post::words(&posted, name, advice)));
                };
                // This can be the frame's thread, and the advice reads files.
                if busy {
                    std::thread::spawn(say);
                } else {
                    say();
                }
            },
        );
    }

    /// What every session known here is called.
    fn session_names(&self) -> worktrees::Names {
        let Some(others) = &self.others else {
            return worktrees::Names::of(Vec::new(), Vec::new());
        };
        let listed = others.list();
        let (open, closed): (Vec<_>, Vec<_>) = listed
            .iter()
            .partition(|it| it.reach == vigia_core::Reach::Open);
        let keys = std::iter::once(others.own_key()).chain(open.iter().map(|it| it.key()));
        let sessions: Vec<_> = keys.flat_map(|key| others.agents(key)).collect();
        let mut rest: Vec<_> = others.away().into_iter().map(|it| it.agent).collect();
        rest.extend(closed.iter().flat_map(|it| others.agents(it.key())));
        rest.retain(|it| sessions.iter().all(|listed| listed.id != it.id));
        worktrees::Names::of(sessions, rest)
    }

    /// The agent sessions in the pane's own worktree, as the menus name them.
    fn own_sessions(&self) -> Vec<notes::Recipient> {
        let Some(others) = &self.others else {
            return Vec::new();
        };
        let listed = others.list();
        worktrees::own_sessions(others.own_key(), &listed, |key| others.agents(key))
    }

    /// Esc, or a press anywhere outside the box: the keys are the pane's again
    /// now, and the rows stay drawn while the entrance plays backwards.
    /// Apply one of the menu's own actions, which move nothing and read no height.
    fn apply_menu(&mut self, action: Action, frame: &mut vigia_core::Frame, worktree: &Worktree) {
        // The height is not read by any of them, and asking for one would walk the
        // diff to answer a question about a box drawn over it.
        if let Err(e) = self.apply(action, frame, worktree, 0) {
            self.app.warn(e.to_string());
        }
    }

    /// The request naming where a frame already stands, put back after a failed walk so
    /// the token names what the body is drawing. A position that *is* the held branch
    /// point comes back as the request for it: the commit would be the same diff today
    /// and a frozen one tomorrow, and the list could not tell which row it was on.
    fn asked_of(&self, standing: &vigia_core::Standing) -> crate::app::Asked {
        match standing {
            vigia_core::Standing::Current => crate::app::Asked::Current,
            other if self.branch_point.as_ref() == Some(other) => crate::app::Asked::BranchPoint,
            other => crate::app::Asked::At(other.clone()),
        }
    }

    /// Move the list's caret, and ask for the next page where it nears the end.
    fn move_positions(&mut self, rows: isize, frame: &mut vigia_core::Frame, worktree: &Worktree) {
        self.apply_menu(Action::PositionsMove(rows), frame, worktree);
        if let Some(pager) = self.pager.as_mut() {
            pager.moved();
        }
    }

    /// Put what the pager read into the list, and ask it for what an open list
    /// still lacks. Nothing here reads the repository.
    fn refresh_places(
        &mut self,
        frame: &vigia_core::Frame,
        worktree: &Worktree,
        page: usize,
        now: Instant,
    ) {
        let stale = std::mem::take(&mut self.places_stale);
        if !self.app.positions_open()
            && self.pager.as_ref().is_none_or(pager::Pager::rests)
            && !self.app.places().frees(frame.standing())
        {
            return;
        }
        let here = pager::Here {
            standing: frame.standing().clone(),
            // The header's own, so the two cannot disagree about one run, and
            // nothing until every file is counted.
            drawn: self.screen.churn.map(|run| Facts {
                files: self.screen.files,
                added: run.added,
                removed: run.removed,
            }),
            under: pager::Under {
                staged: self.app.staged(),
                hide: self.hide.clone(),
                svg: self.app.draws_pictures(),
            },
            page,
        };
        let pager = started(&mut self.pager, &self.wakes, self.visit, worktree);
        if stale && self.app.positions_open() {
            pager.stale();
        }
        pager.sync(&mut self.app, &here, &mut self.branch_point, now);
    }

    /// Flip a row, and arm the receipt a three-character word needs.
    ///
    /// The cell is armed before the action rather than after it, so the effect runs
    /// over the row the reader aimed at even when flipping it moves the caret.
    fn flip_menu(&mut self, action: Action, frame: &mut vigia_core::Frame, worktree: &Worktree) {
        let before = self.app.settings();
        let was = self.app.config();
        self.apply_menu(action, frame, worktree);
        let (wanted, append) = self.app.menu_writes(&was);
        if !wanted.is_empty() {
            self.save(&wanted, append);
        }
        if self.app.take_cleanup() {
            self.clean_config();
        }
        if self.app.take_claude() {
            self.ask_claude(worktree, true);
        }
        let after = self.app.settings();
        self.settings_moved(before, frame);
        // A pointer can land on the rule and the air around it, and a receipt over a
        // cell that did not change is a receipt for nothing.
        if after == before {
            return;
        }
        self.arm_receipt();
    }

    /// Draw the word that just changed arriving, in whichever menu drew it.
    fn arm_receipt(&mut self) {
        self.menu_effect = Some(Timed::armed(
            motion::coalescing(SAID_ARRIVING),
            Instant::now(),
        ));
    }

    /// Read Claude Code's setup for the menu, after completing it when the
    /// reader asked. On a thread: it reads files and asks each registered
    /// session, and completing it can wait for `claude`.
    fn ask_claude(&mut self, worktree: &Worktree, complete: bool) {
        let asked = self.app.ask_claude();
        let wakes = TreeWakes::new(&self.wakes, self.visit);
        let registry = self.registry.clone();
        let workdir = worktree.workdir().to_path_buf();
        let read = move || {
            let windows = cfg!(windows);
            let env = |key: &str| std::env::var(key).ok();
            // A press in the worktree just left can still be at work on the
            // same files.
            static ONE: Mutex<()> = Mutex::new(());
            let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
            let answer = match setup::Files::of(&workdir, windows, env) {
                Some(files) => {
                    let registered = registry
                        .map(|registry| registry.reading(process::directories()))
                        .is_some_and(|registry| setup::registered(&registry, post::probe));
                    let fixed = complete
                        .then(|| setup::fix(&files, windows, registered, setup::add_server));
                    let mut setup = setup::read(&files, windows, registered);
                    setup.in_use = files.in_use(windows, env);
                    (setup, fixed)
                }
                None => no_setup("no home directory", complete),
            };
            wakes.send(Wake::Claude(asked, Box::new(answer)));
        };
        if let Err(why) = std::thread::Builder::new().spawn(read) {
            let answer = no_setup(&why.to_string(), complete);
            self.answer_claude(asked, answer, Instant::now());
        }
    }

    /// Take the answer to the read numbered `asked`, and say why a press was
    /// refused.
    fn answer_claude(&mut self, asked: u64, answer: ClaudeAnswer, now: Instant) {
        if let Some(why) = self.app.set_claude(asked, answer.0, answer.1) {
            self.say(why, Voice::Alert, now);
        }
    }

    /// Do what the notes list asked for.
    fn grant(
        &mut self,
        wish: Wish,
        tx: &Sender<Wake>,
        frame: &mut vigia_core::Frame,
        worktree: &Worktree,
    ) {
        let now = Instant::now();
        match wish {
            Wish::Send => {
                let refused = self.app.outbox().recipient().is_err();
                let none = self.app.outbox().entries().is_empty();
                // With nobody to take them the list stays, for another choice.
                if self.send_due(tx, now) == outbox::Press::Now && refused || none {
                    return;
                }
                self.app.close_notes_list();
            }
            Wish::SendOne(id) => self.send_notes(&[id], true, tx, now),
            Wish::Remove(id) => self.withdraw_note(&id, now),
            Wish::Clear => {
                let notes = self.app.outbox().entries().len();
                self.clear_notes(now);
                if self.app.outbox().entries().is_empty() {
                    let said = format!("cleared {}", notes_list::counted(notes));
                    self.say(said, Voice::Said, now);
                }
            }
            Wish::Open(id) => self.open_note(&id, frame, worktree, now),
            Wish::Shown => self.flip_menu(Action::ToggleNotes, frame, worktree),
            Wish::AutoSend => self.flip_menu(Action::ToggleAutoSend, frame, worktree),
            Wish::Connect => {
                self.app.point_at_claude(true);
                self.apply_menu(Action::ToggleMenu, frame, worktree);
            }
            Wish::Chose => self.arm_receipt(),
            Wish::Close => self.app.close_notes_list(),
        }
    }

    /// Put the list away and the diff at note `id`'s line, with the notes drawn.
    fn open_note(
        &mut self,
        id: &str,
        frame: &mut vigia_core::Frame,
        worktree: &Worktree,
        now: Instant,
    ) {
        let entries = self.app.outbox().entries();
        let Some(note) = entries.iter().find(|it| it.note.id == id) else {
            return;
        };
        let note = note.note.clone();
        self.app.close_notes_list();
        match self.app.show_note(&note, frame) {
            Ok(true) => {}
            Ok(false) => {
                let name = note.path.rsplit('/').next().unwrap_or(&note.path);
                self.say(format!("{name} is not in this diff"), Voice::Said, now);
                return;
            }
            Err(e) => return self.app.warn(e.to_string()),
        }
        if !self.app.settings().notes {
            self.flip_menu(Action::ToggleNotes, frame, worktree);
            let said = "notes are on again · c hides them".to_owned();
            self.say(said, Voice::Said, now);
        }
    }

    /// Count the lines of the reader's file this version does not use, for the
    /// cleanup row. A file that is missing or will not read has none.
    fn count_unused(&mut self) {
        let source = self
            .config_path
            .as_ref()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .unwrap_or_default();
        self.app
            .set_unused(config::unused_in(&source).map_err(|why| why.to_string()));
    }

    /// Remove the lines of the reader's file this version does not use, and say
    /// how many went.
    fn clean_config(&mut self) {
        let removed = match &self.config_path {
            Some(path) => self.file.clean(path),
            None => Ok(0),
        };
        match removed {
            Ok(removed) => {
                let said = if removed == 0 {
                    "nothing to remove".to_owned()
                } else {
                    format!("removed {} from config", menu::lines(removed))
                };
                self.say(said, Voice::Said, Instant::now());
                self.app.set_unused(Ok(0));
            }
            Err(alert) => {
                if let Some(alert) = alert {
                    self.app.warn(alert);
                }
                self.count_unused();
            }
        }
    }

    /// Write `wanted` into the reader's own file, on the change rather than on exit:
    /// the process can be ended in ways it runs no code for.
    ///
    /// A refusal keeps the change for the session and says so once for each cause in
    /// a row, as [`config::alert`] decides.
    fn save(&mut self, wanted: &[(&str, &str)], append: bool) {
        let alert = match &self.config_path {
            Some(path) => self.file.write(path, wanted, append),
            None => self.file.wrote(
                wanted,
                Err(config::ConfigError::Unwritable {
                    path: PathBuf::from(config::CONFIG_FILE),
                    why: "no home directory".to_owned(),
                }),
            ),
        };
        let landed = alert.is_none() && self.config_path.is_some();
        if let Some(alert) = alert {
            self.app.warn(alert);
        }
        // A write replaces a word the file had, which can be one this version
        // does not read.
        self.count_unused();
        // The first write made the folder, so there is something to watch.
        if landed && (!self.config_armed || self.config_rearm()) {
            self.watch_config(Instant::now());
        }
    }

    /// What follows a change of settings beyond the pane's own state: the picture
    /// protocol, and the update check.
    fn settings_moved(&mut self, before: crate::menu::Settings, frame: &mut vigia_core::Frame) {
        let after = self.app.settings();
        if after.protocol != before.protocol {
            let protocol = self.use_protocol(frame);
            self.pictures.repick(protocol);
        }
        if after.updates && !before.updates {
            self.ask_update();
        }
    }

    /// Whether the config watch waits for the file's folder to be made, or is on a
    /// folder that is gone, so it has to be armed again.
    fn config_rearm(&self) -> bool {
        let Some(watch) = &self.config_watch else {
            return false;
        };
        let folder = self
            .config_path
            .as_deref()
            .and_then(std::path::Path::parent);
        watch.waiting() || watch.lost() || folder.is_some_and(|folder| !folder.is_dir())
    }

    /// Watch the reader's config file, from its folder or the one above it.
    fn watch_config(&mut self, now: Instant) {
        let Some(path) = &self.config_path else {
            return;
        };
        let tx = self.wakes.clone();
        match vigia_core::watch_file(path, move || {
            let _ = tx.send(Wake::Config);
        }) {
            Ok(watch) => {
                let _ = self.file.armed(Ok(()));
                self.config_armed = watch.is_some();
                // A save between the last read and the arm has no event of its own.
                self.config_stale |= self.config_armed;
                self.config_watch = watch;
            }
            Err(e) => {
                self.config_armed = true;
                if let Some(alert) = self.file.armed(Err(e.to_string())) {
                    self.say(alert, Voice::Alert, now);
                }
            }
        }
    }

    /// Read the config file back if a wake said it changed or a read caught it
    /// mid-save, and take what the reader changed in it.
    fn settle_config(&mut self, frame: &mut vigia_core::Frame, now: Instant) {
        if self.config_stale && self.config_rearm() {
            self.watch_config(now);
        }
        let due = self.file.due().is_some_and(|at| at <= now);
        if !std::mem::take(&mut self.config_stale) && !due {
            return;
        }
        let Some(path) = &self.config_path else {
            return;
        };
        match self.file.read(path, now) {
            config::Reread::Quiet => {}
            config::Reread::Alert(alert) => self.app.warn(alert),
            config::Reread::Adopt { to, keys } => self.adopt_file(&to, &keys, frame),
        }
        // An edit that adds or removes an unused line changes no setting.
        if self.app.menu_open() {
            self.count_unused();
        }
    }

    /// Take `to`'s value for each of `keys`, as the file now says it.
    fn adopt_file(&mut self, to: &Config, keys: &[&str], frame: &mut vigia_core::Frame) {
        let before = self.app.settings();
        // Before the rest, so a `staged` change below walks with the new pattern.
        let hidden = keys.contains(&"hide");
        if hidden {
            self.hide.clone_from(&to.hide);
            self.counter = None;
            frame.hide(to.hide.clone());
            if let Some(hider) = &self.hider {
                hider.hide(to.hide.clone());
            }
            if let Some(others) = &self.others {
                others.hide(to.hide.clone());
            }
            self.places_stale = true;
            self.elsewhere_stale = true;
        }
        if let Err(e) = self.app.adopt(to, |key| keys.contains(&key), frame, 0) {
            self.app.warn(e.to_string());
        }
        // The one key whose taking can fail: a refused walk is tried again on the
        // next read rather than left behind the file.
        if keys.contains(&"staged") && self.app.settings().staged != to.staged {
            self.file.refused("staged", &self.app.config());
        }
        // What the walk keeps changed, and no event says so.
        if hidden
            && self.app.settings().staged == before.staged
            && let Err(e) = frame.advance()
        {
            self.walk_failed(frame, &e);
        }
        self.settings_moved(before, frame);
    }

    /// The protocol the menu's row names, with the pane told whether it draws
    /// pictures and SVG with it.
    fn use_protocol(
        &mut self,
        frame: &mut vigia_core::Frame,
    ) -> ratatui_image::picker::ProtocolType {
        let auto = pictures::detected(self.answer, &|key: &str| std::env::var(key).ok());
        let protocol = pictures::named(self.app.settings().protocol).unwrap_or(auto);
        let drawn = pictures::drawn(self.truecolour, protocol);
        self.app
            .detected_protocol(pictures::Picked::of(self.truecolour, auto));
        self.app.draw_pictures(drawn);
        frame.draw_svg(drawn);
        protocol
    }

    /// Ask the registry for a newer version, once a session.
    fn ask_update(&mut self) {
        let tx = self.wakes.clone();
        update::once(&mut self.update_asked, || {
            update::watch(
                || update::check(VERSION),
                move |version| {
                    let _ = tx.send(Wake::Update(version));
                },
            );
        });
    }

    fn cancel_box(&mut self, now: Instant) {
        // The rows stand aside for as long as the sweep runs, which is the
        // motion's own length rather than a constant read twice.
        let exit = notes::box_exit();
        self.app.close_box(now + length(&exit));
        self.box_effect = Some(Timed::armed(exit, now));
    }

    /// Arm the watch over the store, so a write by the agent or another pane is
    /// a wake. With nothing on disk to arm on yet it stays unarmed until this
    /// pane's first write makes the directory; a watch that cannot be made, or one
    /// that ended with nothing left to wait on, is one footer alert, and the store
    /// still reads back on this pane's own writes.
    fn watch_store(&mut self, tx: &Sender<Wake>, now: Instant) {
        let Some(store) = &self.store else {
            return;
        };
        let wakes = TreeWakes::new(tx, self.visit);
        let woken = wakes.clone();
        let watch = store.watch(move || {
            woken.send(Wake::Notes);
        });
        let had = self.store_watch.take().is_some();
        match watch {
            Ok(Some(watch)) => {
                // What changed as it armed can have sent nothing.
                if watch.stale() {
                    wakes.send(Wake::Notes);
                }
                self.store_watch = Some(watch);
            }
            Ok(None) if had => {
                let said = "not watching the notes: the folder is gone".to_owned();
                self.say(said, Voice::Alert, now);
            }
            Ok(None) => {}
            Err(e) => self.say(format!("not watching the notes: {e}"), Voice::Alert, now),
        }
    }

    /// Take a note back: remove its file and read the store back, so the next
    /// frame draws it leaving. A resolved one goes with its answer, and the list's
    /// `x` comes here too. A note the agent resolved between the frame this
    /// press landed on and the press itself is left alone and nothing is said,
    /// since the reader is being answered rather than refused. A removal the
    /// store refuses is one footer alert, as every other write of B21's is.
    fn withdraw_note(&mut self, id: &str, now: Instant) {
        let Some(store) = &self.store else {
            return;
        };
        match notes::take_back(store, &mut self.ledger, id, now) {
            Ok(true) => self.reload_notes(now),
            Ok(false) => {}
            Err(e) => self.say(
                format!("could not take the note back: {e}"),
                Voice::Alert,
                now,
            ),
        }
    }

    /// Read the store, arm an effect for whatever moved, and hand the notes to
    /// the next collect. A file the store cannot read is skipped, and a store
    /// that cannot be read is left as it was; either is said when it changes,
    /// rather than on every wake the agent causes.
    fn reload_notes(&mut self, now: Instant) {
        let Some(store) = &self.store else {
            return;
        };
        let listing = store.list();
        if let Some(told) = self.alerts.of(&listing) {
            self.say(told, Voice::Alert, now);
        }
        if let Ok(listing) = listing {
            let mut entries = outbox::entries_of(&listing);
            let all = listing.notes.into_iter().chain(listing.held).collect();
            let changes = self.ledger.reload(all, now);
            // A resolved note is listed for as long as it is drawn.
            entries.retain(|entry| {
                !outbox::is_resolved(&entry.note) || self.ledger.is_departing(&entry.note.id)
            });
            self.app.set_entries(entries);
            self.note_effects.arm(changes, &self.theme, now);
            self.publish_notes();
        }
    }

    /// Send everything the list has due, now or when the agents have been read,
    /// and say which.
    fn send_due(&mut self, tx: &Sender<Wake>, now: Instant) -> outbox::Press {
        let press = self.app.outbox_mut().press();
        match press {
            outbox::Press::Nothing => self.say(NOTHING_DUE.to_owned(), Voice::Said, now),
            outbox::Press::Now => {
                let due = self.app.outbox().due().ids;
                self.send_notes(&due, false, tx, now);
            }
            outbox::Press::Waits => self.sessions_read.again(),
        }
        press
    }

    /// Make the send that waited for the agents, once they are read.
    fn send_waiting(&mut self, now: Instant) {
        if !self.app.outbox_mut().take_waiting() {
            return;
        }
        let due = self.app.outbox().due().ids;
        if due.is_empty() {
            self.say(NOTHING_DUE.to_owned(), Voice::Said, now);
        } else {
            let tx = self.wakes.clone();
            self.send_notes(&due, false, &tx, now);
        }
        self.app.outbox_mut().sent_waiting();
    }

    /// Send `ids` to the agent the list has chosen, in their order, as one
    /// message, and put the choice back on auto. `picked` is the reader choosing the
    /// one note, which takes it from any agent. Only naming the agent drops an answer.
    fn send_notes(&mut self, ids: &[String], picked: bool, tx: &Sender<Wake>, now: Instant) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let named = *self.app.outbox().to() != outbox::To::Auto;
        let holder = match self.app.outbox_mut().take_recipient() {
            Ok(holder) => holder,
            Err(why) => {
                self.say(why, Voice::Alert, now);
                return;
            }
        };
        let mut sent = Vec::new();
        let outbox = self.app.outbox();
        // Looked for again: one marked as ended can have started since.
        let root = store.dir().parent();
        let present = std::cell::LazyCell::new(|| vigia_core::Registry::present(root?).ok());
        let is_back = |id: &str| present.as_ref().is_some_and(|it| it.contains(id));
        let may = |note: &Note, with: Option<&vigia_core::Holder>| {
            let with = with.map(|it| it.session.as_str());
            let moves = with != holder.as_ref().map(|it| it.session.as_str());
            named
                || (picked && moves && !outbox::is_answered(note))
                || (outbox.is_left(note, with) && !with.is_some_and(is_back))
        };
        let done = store.send_all(ids, holder.as_ref(), may);
        // Answered or sent on since the list was read.
        if done.iter().all(|done| matches!(done, Ok(None))) {
            // The list can still show an agent as ended that is back.
            if let Some(others) = &self.others {
                others.read_again();
            }
            self.say(NOTHING_DUE.to_owned(), Voice::Said, now);
        }
        for done in done {
            match done {
                Ok(note) => sent.extend(note),
                Err(e) => self.say(format!("could not send a note: {e}"), Voice::Alert, now),
            }
        }
        self.reload_notes(now);
        if !sent.is_empty() {
            self.post_notes(tx, sent, holder.map(|it| it.session));
        }
    }

    /// Remove every note the list shows, sent or not.
    fn clear_notes(&mut self, now: Instant) {
        let entries = self.app.outbox().entries();
        let ids: Vec<String> = entries.iter().map(|it| it.note.id.clone()).collect();
        self.remove_notes(&ids, now);
    }

    fn remove_notes(&mut self, ids: &[String], now: Instant) {
        let Some(store) = self.store.clone() else {
            return;
        };
        for done in store.remove_all(ids) {
            if let Err(e) = done {
                self.say(format!("could not remove a note: {e}"), Voice::Alert, now);
            }
        }
        self.ledger.dismiss(ids, now);
        self.reload_notes(now);
    }

    /// Take the notes through one frame: read the store back if a wake said it
    /// changed, sweep the resolves whose beat has run, drop the departures that
    /// have ended, and retire the effects that have run their length. On every
    /// path to a paint, so a departure's end is consumed on the turn that finds
    /// it and not on a timeout.
    fn settle_notes(&mut self, now: Instant) {
        if std::mem::take(&mut self.notes_stale) {
            // Before the read, so nothing falls between the two.
            if self.store_watch.as_ref().is_some_and(StoreWatch::stale) {
                self.watch_store(&self.wakes.clone(), now);
            }
            self.reload_notes(now);
        }
        let settled = self.ledger.settle(now);
        if settled.changed {
            self.publish_notes();
        }
        if settled.reread {
            self.reload_notes(now);
        }
        self.app.outbox_mut().forget(&settled.prune);
        self.app.settle_notes_list();
        // A wake later than the one that read the resolve, because `RESOLVE_BEAT`
        // separates them and the ledger is what holds the clock across it.
        self.note_effects.arm(
            settled.sweeping.into_iter().map(Change::Swept).collect(),
            &self.theme,
            now,
        );
        self.prune_departed(&settled.prune, now);
        self.note_effects.settle(now);
        // A pane narrowed under an open box can no longer draw it, and the rule
        // that a mode is never invisible has to hold after the resize and not
        // only at the press: the box leaves the way Esc sends it, and the
        // footer says why, since the reader did not ask for either.
        if self.app.box_open() && !notes::has_room(self.regions) {
            self.cancel_box(now);
            self.say(
                "no room for a note on this pane".to_owned(),
                Voice::Alert,
                now,
            );
        }
        // The box's own end, on the same terms: dropped on the turn that finds it.
        self.app.settle_box(now);
        self.box_effect.take_if(|armed| armed.spent(now));
        self.menu_effect.take_if(|armed| armed.spent(now));
    }

    /// Hand the next collect what the ledger says is drawn.
    fn publish_notes(&mut self) {
        self.app.set_notes(self.ledger.drawn());
    }

    /// Remove the files of the resolved notes whose departure has just run.
    ///
    /// The pane's, because only the pane knows the reader has watched the line
    /// arrive, which the server cannot see from the other end. A removal that
    /// fails is one footer alert and no more: the id is already remembered as
    /// departed, so the file is never drawn or reached for again.
    fn prune_departed(&mut self, ids: &[String], now: Instant) {
        let Some(store) = &self.store else {
            return;
        };
        // Called on every turn of the loop, and mostly with none.
        if ids.is_empty() {
            return;
        }
        let refused: Vec<String> = store
            .remove_all(ids)
            .into_iter()
            .filter_map(|done| done.err().map(|e| e.to_string()))
            .collect();
        for why in refused {
            self.say(format!("could not remove a note: {why}"), Voice::Alert, now);
        }
    }

    /// Write what a gesture asked for, and say so for `NOTICE_LINGER`, which is
    /// what a receipt gets.
    ///
    /// It says **sent** rather than copied, which is honest and not modest on the
    /// escape's route: OSC 52 has no reply and several terminals ship it disabled.
    /// The tmux route has an exit status, so there the word is checked.
    /// A failed write is reported rather than propagated: a draw that fails has taken
    /// the pane with it, but a copy is one a reader can go on watching without.
    fn settle_send(&mut self, now: Instant) {
        if let Some(sending) = self.app.take_sending() {
            let said = sending.said;
            let plan = clipboard::plan(
                std::env::var_os("TMUX").as_deref(),
                clipboard::remote(|name| std::env::var_os(name).is_some()),
            );
            let (told, voice) = match clipboard::put(&mut self.session, &sending.text, &plan) {
                Ok(()) => (format!("sent {said} to the clipboard"), Voice::Said),
                Err(e) => (format!("could not send {said}: {e}"), Voice::Alert),
            };
            self.say(told, voice, now);
        }
    }

    /// Take the footer through one frame: retire what is spent, start whatever
    /// was waiting behind it, then write what a gesture asked for. Stating that
    /// order once is what stops the two paths to a paint disagreeing about it.
    fn settle_footer(&mut self, now: Instant) {
        self.settle_leaving(now);
        self.settle_send(now);
    }

    /// Retire a spent message and start what replaces it, in the same frame so
    /// there is no gap. The message stays drawn until its departure has run.
    fn settle_leaving(&mut self, now: Instant) {
        if let Some(gone) = self.leaving {
            if now < gone {
                return;
            }
            self.app.clear_flash();
            self.leaving = None;
            self.show_next(now);
            return;
        }
        if !input::settled(self.app.flash_until(), now) {
            return;
        }
        if let Some(voice) = self.app.voice() {
            self.begin_leaving(voice, now);
        }
    }

    /// Say `message`, in the order [`Waiting`] keeps. A message sent away leaves
    /// over its departure, so a change is one thing fading into another rather
    /// than a swap between frames.
    fn say(&mut self, message: String, voice: Voice, now: Instant) {
        let showing = self.app.voice().map(|shown| Showing {
            flashed: self
                .app
                .flashed()
                .zip(self.app.flash_until())
                .map(|(message, spent)| (message.to_owned(), owed(spent, shown, now))),
            voice: shown,
            leaving: self.leaving.is_some(),
        });
        match self.waiting.arrive(message, voice, showing) {
            Arrival::Next => self.show_next(now),
            Arrival::Leave(shown) => self.begin_leaving(shown, now),
            Arrival::Wait => {}
        }
    }

    /// Put what waits first on the line, if anything does.
    fn show_next(&mut self, now: Instant) {
        if let Some((message, voice, linger)) = self.waiting.next() {
            self.show(message, voice, linger, now);
        }
    }

    /// Send what is on the line away, over the frames its voice takes.
    fn begin_leaving(&mut self, voice: Voice, now: Instant) {
        if let Some(effect) = departure(voice, &self.theme) {
            self.notice_effects
                .add_unique_effect(NOTICE_KEY.to_owned(), effect);
        }
        self.leaving = Some(now + duration_for(voice));
    }

    /// Put `message` on the footer now, in `voice`, and arm its arrival.
    ///
    /// The one place a notice is armed, so the one place its effect is.
    fn show(&mut self, message: String, voice: Voice, linger: std::time::Duration, now: Instant) {
        self.leaving = None;
        if let Some(narrow) = notes::ended_narrow(&message) {
            self.app.flash_narrow(message.clone(), narrow.to_owned());
        } else if let Some((narrow, press)) = post::shown(&message) {
            self.app.flash_narrow(message.clone(), narrow.to_owned());
            self.app.point_at_claude(press);
        }
        // The departure comes out of the linger, so it is the whole of the time.
        let spent = now + linger.saturating_sub(duration_for(voice));
        self.app.flash(message, spent, voice);
        if let Some(effect) = arrival(voice, &self.theme) {
            self.notice_effects
                .add_unique_effect(NOTICE_KEY.to_owned(), effect);
        }
    }

    /// The drawable area of the terminal right now.
    fn area(&mut self) -> Result<Rect, Failure> {
        let screen = self.session.screen();
        screen.autoresize()?;
        Ok(screen.get_frame().area())
    }

    /// Where the regions of the last painted screen were.
    fn regions(&self) -> Regions {
        self.regions
    }

    /// One paint as the pane leaves for the worktree the reader opened: the
    /// menu closed and the header naming it, before that worktree's first walk.
    fn opening<'w>(
        &mut self,
        leave: &Leave,
        frame: &mut vigia_core::Frame<'w>,
        worktree: &'w Worktree,
    ) -> Result<(), Failure> {
        if let Leave::Switch(to) = leave {
            self.name = short_name(to);
            self.draw(frame, worktree, Instant::now())?;
        }
        Ok(())
    }

    /// Go home when the folder of the worktree the pane opened is gone, or arm
    /// the watches again when it is there and the last one is over.
    fn follow_folder(
        &mut self,
        worktree: &Worktree,
        tx: &Sender<Wake>,
        now: Instant,
    ) -> Option<Worktree> {
        if self.gone(worktree)
            && let Some(home) = self.open_home()
        {
            return Some(home);
        }
        let mut ready = open_tree(worktree.workdir()).is_ok();
        if !ready {
            self.watch_folders(worktree, tx);
            // Either can be back before its watch stood.
            if self.gone(worktree)
                && let Ok(home) = open_tree(&self.home)
            {
                return Some(home);
            }
            ready = open_tree(worktree.workdir()).is_ok();
        }
        if ready && std::mem::take(&mut self.watch_over) {
            self.arm_watches(worktree, tx, now, true);
        }
        None
    }

    /// Hear of the worktree's folder coming or going, and of home's once the
    /// worktree is gone. One that is there and is no worktree yet, as while git
    /// makes it, is watched inside too.
    fn watch_folders(&mut self, worktree: &Worktree, tx: &Sender<Wake>) {
        let dir = worktree.workdir();
        let git_dir = worktree.git_dir();
        let mut folders = vec![dir.to_path_buf()];
        if self.gone(worktree) {
            folders.push(self.home.clone());
        } else if there(dir) {
            // One whose git dir went is no worktree until that is back.
            folders.push(git_dir.clone());
        }
        // Whether each is there, and whether it is no worktree yet.
        let found = || -> Vec<(bool, bool)> {
            let each = folders.iter().map(|folder| {
                let here = there(folder);
                (
                    here,
                    here && *folder != git_dir && open_tree(folder).is_err(),
                )
            });
            each.collect()
        };
        let before = found();
        let mut wanted = Vec::new();
        for (folder, &(_, unready)) in folders.iter().zip(&before) {
            wanted.push((folder.clone(), false));
            if unready {
                wanted.push((folder.clone(), true));
            }
        }
        // A watch inside a folder can be on one that was made again since.
        self.folder_watches.retain(|(held, watch)| {
            wanted.contains(held) && !held.1 && !watch.waiting() && !watch.lost()
        });
        let wakes = TreeWakes::new(tx, self.visit);
        for (folder, inside) in wanted {
            let key = (folder, inside);
            if self.folder_watches.iter().any(|(held, _)| *held == key) {
                continue;
            }
            let woken = wakes.clone();
            let changed = move || {
                woken.send(Wake::Folder);
            };
            let armed = if inside {
                vigia_core::watch_folder(&key.0, changed).map(Some)
            } else {
                vigia_core::watch_file(&key.0, changed)
            };
            if let Ok(Some(watch)) = armed {
                self.folder_watches.push((key, watch));
            }
        }
        // One that changed before its watch armed sent nothing.
        if found() != before {
            wakes.send(Wake::Folder);
        }
    }

    /// Whether the folder of the worktree the pane opened is gone.
    fn gone(&self, worktree: &Worktree) -> bool {
        !there(worktree.workdir()) && vigia_core::worktree_key(worktree.workdir()) != self.home
    }

    /// Home, opened. One that cannot be is said, and the pane stays.
    fn open_home(&mut self) -> Option<Worktree> {
        match open_tree(&self.home) {
            Ok(home) => Some(home),
            Err(e) => {
                let home = self.home.clone();
                self.cannot_open(&home, &e);
                None
            }
        }
    }

    /// Say that the worktree at `to` could not be opened, and why.
    fn cannot_open(&mut self, to: &Path, reason: &str) {
        let (wide, narrow) = open_alert(&short_name(to), reason);
        self.app.warn_fitted(wide, narrow);
        if self.app.previous().is_some_and(|previous| previous == to) {
            self.app.set_previous(None);
        }
    }

    /// The caret stop of the worktree menu's line `offset` rows down, for a click.
    fn worktree_stop(&mut self, frame: &vigia_core::Frame, offset: u16) -> Option<usize> {
        let area = self.area().ok()?;
        render::worktree_stop(area, &self.chrome(frame), &self.screen, offset)
    }

    /// Let go of the worktree the pane is in: keep where the reader stood in
    /// it, stop its watches, and drop what was drawn from it.
    fn leave_worktree(&mut self, here: &Path) {
        if std::mem::take(&mut self.positions_shown) {
            self.app.mark_seen();
        }
        let mut kept = self.app.kept();
        // The scroll drawn while it waits is the current diff's, not the branch point's.
        if self.pager.as_ref().is_some_and(pager::Pager::waits) {
            kept = kept.read_at(self.returning.take().unwrap_or_default());
        }
        let kept = kept.over(self.kept.get(here));
        self.kept.insert(here.to_path_buf(), kept);
        self.visit += 1;
        if let Some(stop) = self.watch_stop.take() {
            stop.stop();
        }
        self.others = None;
        self.drifts = None;
        self.drift = None;
        self.menu_read = None;
        self.asked_reread = None;
        self.counter = None;
        self.pager = None;
        self.store_watch = None;
        self.watch_over = false;
        self.rearmed = false;
        self.folder_watches.clear();
        self.hider = None;
        self.ledger = Ledger::default();
        self.note_effects = NoteEffects::default();
        self.box_effect = None;
        self.notes_stale = false;
        self.held = None;
        self.grabbed = None;
        self.selected = None;
        self.noting = None;
        self.follow_owed = false;
        self.warming = None;
        self.written = false;
        self.app.leave_worktree();
        self.sessions_read = outbox::Reads::default();
        self.waiting.leave_worktree();
        if let Some(said) = self.app.flashed() {
            let said = post::after_leaving(said.to_owned());
            if let Some((narrow, _)) = post::shown(&said) {
                self.app.flash_narrow(said.clone(), narrow.to_owned());
                self.app.reword_flash(said);
            }
        }
    }

    /// Open `worktree` in the pane, as launch does: its notes, its first walk
    /// at the standing the reader left it at, then its watches.
    ///
    /// # Errors
    ///
    /// The first walk's, which leaves the pane to go back.
    fn enter_worktree<'w>(
        &mut self,
        worktree: &'w Worktree,
        frame: &mut vigia_core::Frame<'w>,
        tx: &Sender<Wake>,
        strict: bool,
    ) -> Result<(), vigia_core::Error> {
        let workdir = worktree.workdir();
        let env = |key: &str| std::env::var(key).ok();
        self.store = state::store_for(workdir, env).and_then(Result::ok);
        self.registry = state::registry_for(workdir, env).and_then(Result::ok);
        self.name = short_name(workdir);
        self.root = workdir.to_string_lossy().into_owned();
        self.branch = None;
        self.branch_point = None;
        self.elsewhere = Counted::default();
        self.screen = View::default();
        self.history = History::new();
        self.served.clear();
        self.served_quotes.clear();
        self.untracked_said = None;
        self.unreadable_said.clear();
        self.rules_said.clear();
        self.past_cap_said = false;
        self.more_said = 0;
        self.places_stale = true;
        self.elsewhere_stale = true;
        frame.measure_rows(crate::render::breadth_of);
        frame.show_staged(self.app.staged());
        frame.hide(self.hide.clone());
        frame.draw_svg(self.app.draws_pictures());
        if let Err(e) = frame.advance() {
            if strict {
                return Err(e);
            }
            self.app.warn(e.to_string());
        }
        let kept = self
            .kept
            .get(&vigia_core::worktree_key(workdir))
            .unwrap_or(&self.fresh)
            .clone();
        self.app.restore_asked(&kept);
        self.stand(frame, worktree);
        let now = Instant::now();
        if let Some(pager) = self.pager.as_mut().filter(|pager| pager.waits()) {
            pager.hold_point(now);
            self.returning = Some(kept.position());
            self.app
                .restore_place(&kept.read_at(view::Position::default()));
        } else {
            self.app.restore_place(&kept);
        }
        self.reload_notes(now);
        self.arm_watches(worktree, tx, now, false);
        self.request_colour(worktree, tx);
        Ok(())
    }

    /// Watch `worktree`, the other worktrees beside it and its note store, and
    /// warm what its tree is made of. `again` is after a watch that ended, so
    /// what changed meanwhile has to be walked.
    fn arm_watches(&mut self, worktree: &Worktree, tx: &Sender<Wake>, now: Instant, again: bool) {
        let wakes = TreeWakes::new(tx, self.visit);
        let counted = wakes.clone();
        let (drifts, recount) = drift::Drifts::start(worktree.workdir().to_path_buf(), move || {
            counted.send(Wake::Drifted);
        });
        self.drifts = Some(drifts);
        spawn_watch(
            worktree.workdir().to_path_buf(),
            wakes.clone(),
            self.hide.clone(),
            recount,
            again,
        );
        let others = watch_others(worktree, &wakes);
        others.hide(self.hide.clone());
        self.others = Some(others);
        // An event source beside the tree's: what the agent writes there is a
        // wake, never a poll.
        self.watch_store(tx, now);
        // What the tree is made of, which the changed set cannot say on a tree
        // nobody has written to yet.
        self.highlighter
            .warm_repository(worktree.workdir().to_path_buf(), Some(warmed(tx)));
    }

    /// Every mark the pointer stands on, so a move that changes none of them
    /// can skip the paint.
    fn pointer(&self) -> Pointer {
        (
            self.held,
            self.grabbed,
            self.hovered,
            self.selected,
            self.noting.clone(),
        )
    }

    /// The sheet's page, and which other overlay is up.
    fn overlays(&self) -> Overlays {
        (
            self.app.sheet_page(),
            self.app.menu_open(),
            self.app.positions_open(),
            self.app.worktree_rows(),
            self.app.notes_list().cloned(),
            self.app.asks_to_quit(),
        )
    }

    /// Lay the regions out again when an overlay opened or closed since the last
    /// paint. A batch paints once, so without this a click in the same batch as
    /// `?` is judged against a screen with no sheet on it.
    fn relayout(&mut self, frame: &vigia_core::Frame) -> Result<(), Failure> {
        self.sync_others();
        if self.overlays() == self.laid {
            return Ok(());
        }
        let chrome = self.chrome(frame);
        let area = self.area()?;
        self.regions = render::regions(area, &chrome, &self.screen);
        self.laid = self.overlays();
        Ok(())
    }

    /// Hand off whatever colour the last paint went without, and let it wake us.
    fn request_colour(&mut self, worktree: &Worktree, tx: &Sender<Wake>) {
        self.highlighter.parse_ahead(warmed(tx));
        self.request_warm(worktree, tx);
    }

    /// Hand the warmer whatever the last paint drew plain, and let it wake us.
    fn request_warm(&mut self, worktree: &Worktree, tx: &Sender<Wake>) {
        if self
            .warming
            .as_ref()
            .is_some_and(|handle| !handle.is_finished())
        {
            return;
        }
        if !worth_warming(self.highlighter.wanted(), &self.served, self.written) {
            self.warming = None;
            if self.highlighter.wanted().is_empty() {
                self.served.clear();
                self.written = false;
            }
            // After the paths, never instead of them: the diff is what the reader
            // is looking at. A fence naming a language of its own is the only
            // demand no path can carry, so this is the only way it is ever warmed.
            let quoted = self.highlighter.uncompiled().to_vec();
            if !quoted.is_empty() && quoted != self.served_quotes {
                self.served_quotes.clone_from(&quoted);
                self.warming = Some(self.highlighter.warm_quoted(quoted, Some(warmed(tx))));
            } else if quoted.is_empty() {
                self.served_quotes.clear();
            }
            return;
        }
        self.served = self.highlighter.wanted().to_vec();
        // Spent here, so one tick buys one re-offer of a demand that has not
        // moved. Left set, every frame after the tick would spawn again.
        self.written = false;
        self.warming = Some(self.highlighter.warm_ahead(
            worktree.workdir().to_path_buf(),
            self.served.clone(),
            Some(warmed(tx)),
        ));
    }

    /// Collect a screenful and paint it, settling any repaint it leaves owed.
    fn draw(
        &mut self,
        frame: &mut vigia_core::Frame<'_>,
        worktree: &Worktree,
        now: Instant,
    ) -> Result<(), Failure> {
        // The window is rolled here because this is where every frame passes.
        self.history.record_sized([], now);
        let lost = worktree.untracked_lost();
        // Again when the named files change, which can change the cause.
        let line = lost
            .as_deref()
            .and_then(|why| untracked_line(why, &worktree.unreadable_rules()));
        if line != self.untracked_said {
            if let Some(line) = &line {
                self.say(line.clone(), Voice::Alert, now);
            }
            self.untracked_said = line;
        }
        for folder in newly_said(&worktree.unreadable(), &mut self.unreadable_said) {
            self.say(unreadable_alert(&format!("{folder}/")), Voice::Alert, now);
        }
        for rule in newly_said(&worktree.unreadable_rules(), &mut self.rules_said) {
            self.say(rule_alert(&rule), Voice::Alert, now);
        }
        let past_cap = worktree.rules_past_cap();
        if past_cap != self.past_cap_said {
            if past_cap {
                self.say(RULES_PAST_CAP.to_owned(), Voice::Alert, now);
            }
            self.past_cap_said = past_cap;
        }
        let more = worktree.unreadable_more();
        if more != self.more_said {
            if more > 0 {
                self.say(more_alert(more), Voice::Alert, now);
            }
            self.more_said = more;
        }
        self.paint(frame, worktree, now)?;
        if self.app.owes_repaint() {
            self.paint(frame, worktree, now)?;
        }
        Ok(())
    }

    /// One collect and one paint, with no view of what it leaves owed.
    fn paint(
        &mut self,
        frame: &mut vigia_core::Frame<'_>,
        worktree: &Worktree,
        now: Instant,
    ) -> Result<(), Failure> {
        // Before the chrome, because the chrome carries it, and from the frame's own
        // file count so the read happens on exactly the frames that draw the answer.
        // That is the whole of I4 for this read.
        self.branch = worktree.branch();

        // The chrome is built before the layout, not after, because the footer takes a
        // second line at narrow widths and `body_layout` has to know whether this frame
        // is one of those.
        self.sync_others();
        self.sync_sessions(now);
        self.send_waiting(now);
        let chrome = self.chrome(frame);
        let area = self.area()?;
        let body = body_layout(
            area,
            &chrome,
            frame.files().len(),
            view::list_rows_wanted(frame.files()),
        );
        // Against this frame's own layout rather than the last paint's, so a wash is
        // judged on the screen it is drawn over.
        self.app.select(
            self.selected
                .map(|had| had.offsets(body.areas(area).diff.y)),
        );
        match self
            .app
            .view(frame, &mut self.highlighter, &self.history, body)
        {
            Ok(view) => {
                self.screen = view;
                self.pictures
                    .attach(&mut self.screen.rows, &self.screen.near, frame);
                // A size the worker found lays its file out again, in this frame.
                let learned = self.pictures.found_sizes();
                if !learned.is_empty() {
                    for (stamp, width, height) in learned {
                        frame.learn_size(stamp, width, height);
                    }
                    if let Ok(view) =
                        self.app
                            .view(frame, &mut self.highlighter, &self.history, body)
                    {
                        self.screen = view;
                        self.pictures
                            .attach(&mut self.screen.rows, &self.screen.near, frame);
                    }
                }
            }
            // The wash goes too: this frame resolved nothing, and keeping the last
            // frame's answer would leave one standing over rows it no longer covers.
            Err(e) => {
                self.app.warn(e.to_string());
                self.app.select(None);
            }
        }
        // Whatever this frame's walks could not afford to pair goes to the worker.
        self.pictures.score_pairs(frame);
        // A span the collect resolved to nothing is not a selection, whatever the
        // pointer did: it draws nothing, and left standing it would take `Esc`.
        if !self.app.holds_a_selection() {
            self.deselect();
        }

        // Beside `elsewhere` and for its reason: both say what a run this pane is not
        // drawing holds, and both are owed only by the frames that draw the answer.
        // Before the walk, which can empty a closed list.
        let open = self.app.positions_open();
        if std::mem::replace(&mut self.positions_shown, open) && !open {
            self.app.mark_seen();
        }
        self.refresh_places(frame, worktree, usize::from(area.height), now);
        // After the walk, so the commits it just loaded are asked for on this
        // frame.
        self.sync_counts(worktree);

        // On a frame with nothing to draw, where the work went, which for a commit
        // that changed nothing is not whatever happens to be staged now.
        let mut owed = false;
        self.elsewhere = elsewhere_of(
            self.elsewhere,
            &mut self.elsewhere_stale,
            self.screen.files == 0 && !self.app.staged() && frame.is_live(),
            || {
                let counted = worktree
                    .count_framed(vigia_core::Origin::Staged, self.hide.as_ref())
                    .unwrap_or_default();
                owed = worktree.count_unweighed();
                counted
            },
        );
        self.recount = owed;
        self.elsewhere_stale |= owed;

        // Rebuilt so a notice raised by the collect above, and the notes it
        // counted, reach this frame rather than the next one. Safe to differ from
        // the chrome the height came from: neither can change how many rows the
        // footer takes, by construction.
        let mut chrome = self.chrome(frame);
        // Before the draw, so the terminal drops the Kitty images of pictures that
        // left the screen, and takes those coming onto it.
        self.write_retired();
        self.write_uploads();
        // Borrowed out of `self` before the draw, not for style: the closure would
        // otherwise hold `&self` while `self.session` is borrowed mutably to reach
        // the terminal.
        let (theme, screen, glyphs) = (&self.theme, &self.screen, self.app.glyphs());
        // What an effect is told passed. Taken before the draw so it and the frame
        // agree on the interval.
        let since = effect_interval(
            self.effects_ran,
            now.saturating_duration_since(self.painted),
        );
        let notice_effects = &mut self.notice_effects;
        let note_effects = &mut self.note_effects;
        let box_effect = &mut self.box_effect;
        let menu_effect = &mut self.menu_effect;
        let was = self.regions;
        // Laid out whether or not the frame is drawn, so a press lands on the
        // layout the input made even while the terminal is behind.
        let painted = render::regions(area, &chrome, screen);
        // A screen-anchored mark does not outlive a relayout, and both have to be
        // retired here, between the layout and the paint that uses them. The copy
        // wash is over the diff alone, so the header moving does not end it.
        chrome.hovered = repainted(chrome.hovered, was, painted);
        chrome.selected = repainted(chrome.selected, was.diff.place(), painted.diff.place());
        chrome.noting = self
            .noting
            .as_ref()
            .and_then(|drag| drag.rows(screen, painted.diff.top));
        // A list that opened short would grow a moment later, and a pane back at
        // its branch point would show the current diff first, so either waits a little.
        if self.pager.as_mut().is_some_and(|pager| pager.holds(now)) {
            self.settle_marks(&chrome, painted);
            return Ok(());
        }
        let writer = self.session.writer();
        let threshold = writer.last_frame().clamp(SKIP_FLOOR, SKIP_CEILING);
        let stale = forced_at(self.held_since, writer.unwritten()).is_some_and(|at| now >= at);
        if writer.backlogged(threshold) && !stale {
            // Past the ceiling the forced draw waits, so the wake has to come as
            // the backlog falls back under it, not only under the threshold.
            if writer.unwritten() > SKIP_CEILING {
                writer.backlogged(SKIP_CEILING);
            }
            self.held_since.get_or_insert(now);
            self.settle_marks(&chrome, painted);
            probe::mark(probe::Mark::Held);
            return Ok(());
        }
        self.held_since = None;
        let mut drawn = area;
        self.session.screen().draw(|f| {
            let area = f.area();
            drawn = area;
            render(f.buffer_mut(), area, screen, theme, glyphs, &chrome);
            // After the widgets, because an effect works on the cells they drew.
            // The notes' own, each over the cells its note drew this frame. A note
            // off screen draws no cells and its effect waits, and `settle_notes`
            // retires it at its own end whether it ever drew or not.
            if note_effects.is_running() {
                let cells = render::note_cells(&painted, screen);
                note_effects.draw(since, f.buffer_mut(), &cells);
            }
            // The box's, over the cells it drew; off screen it waits the same way.
            if let Some(armed) = box_effect.as_mut()
                && let Some(over) = render::box_cells(&painted, screen)
            {
                armed.draw(since, f.buffer_mut(), over);
            }
            // The menu's flipped cell, drawn after the overlay it sits on and
            // clipped to the columns the word takes.
            if let Some(armed) = menu_effect.as_mut()
                && let Some(over) = render::menu_cell(area, &chrome, screen.files)
                    .or_else(|| render::notes_list_cell(area, &chrome, screen))
            {
                armed.draw(since, f.buffer_mut(), over);
            }
            // Separate from the pass above, which is clipped to the diff: a
            // notice effect in that manager would be clipped away unseen.
            if let Some(notice) = render::notice_area(area, &chrome, screen) {
                notice_effects.process_effects(since.into(), f.buffer_mut(), notice);
            }
        })?;
        probe::mark(probe::Mark::Drawn);
        self.painted = now;
        self.effects_ran = self.effects_running();
        // A resize between the layout and the draw: the pointer follows the
        // screen that was drawn.
        let drawn = if drawn == area {
            painted
        } else {
            render::regions(drawn, &chrome, &self.screen)
        };
        self.settle_marks(&chrome, drawn);
        Ok(())
    }

    /// Keep the pointer's marks the layout left standing, and lay the pointer
    /// over `regions`.
    fn settle_marks(&mut self, chrome: &render::Chrome, regions: Regions) {
        self.hovered = chrome.hovered;
        if chrome.selected.is_none() {
            self.deselect();
        }
        if let Some(notes) = &regions.notes {
            self.app.notes_list_drawn(notes);
        }
        self.regions = regions;
        self.laid = self.overlays();
    }
}

/// When a screen held back since `held_since` is drawn anyway. None once the
/// backlog is past the ceiling, so a terminal that has stopped reading is not
/// handed a frame every [`STALE`] for as long as it stays stopped.
fn forced_at(held_since: Option<Instant>, unwritten: usize) -> Option<Instant> {
    let since = held_since?;
    (unwritten <= SKIP_CEILING).then(|| since + STALE)
}

/// The pointer's marks, compared across one input event.
type Pointer = (
    Option<Held>,
    Option<Grabbed>,
    Option<Hovered>,
    Option<Selection>,
    Option<notes::NoteDrag>,
);
/// The sheet's page, whether the config menu and the position list are drawn,
/// the worktree menu's rows while it is, the notes list's state, and the caret of
/// the question before quitting.
type Overlays = (
    Option<usize>,
    bool,
    bool,
    Option<(usize, usize)>,
    Option<notes_list::NotesList>,
    Option<bool>,
);

/// The worktree menu's rows, and what they were read from.
struct MenuRead {
    listed: Vec<vigia_core::Other>,
    branch: Option<String>,
    rows: Vec<worktrees::MenuRow>,
    /// [`vigia_core::Others::agent_reads`] when they were.
    reads: u64,
    /// [`vigia_core::Others::tally_reads`] when the tallies were.
    tallies: u64,
}

/// Watch the repository's other worktrees, waking the loop when the pulse moves.
fn watch_others(worktree: &Worktree, wakes: &TreeWakes) -> vigia_core::Others {
    let session = |tree: &Path| {
        state::registry_for(tree, |key| std::env::var(key).ok())
            .and_then(Result::ok)
            .and_then(|registry| registry.list().ok())
            .is_some_and(|sessions| !sessions.is_empty())
    };
    let wakes = wakes.clone();
    let others = vigia_core::Others::start_reading(
        worktree.workdir(),
        worktree.common_dir(),
        state::state_root(cfg!(windows), |key| std::env::var(key).ok()),
        process::directories(),
        session,
        move || {
            wakes.send(Wake::Others);
        },
    );
    others.offer_away(post::is_live);
    others
}

/// Forward coalesced working-tree changes onto the shell's channel.
fn spawn_watch(
    path: PathBuf,
    tx: TreeWakes,
    hide: Option<vigia_core::Hidden>,
    recount: drift::Recount,
    again: bool,
) {
    std::thread::spawn(move || {
        // A folder inside a repository, as while git makes it, is not the tree.
        let Ok(worktree) = open_tree(&path) else {
            // Looked at again by the shell, which says why.
            tx.send(Wake::FolderLost);
            return;
        };
        let mut watcher = match worktree.watch(WatchOptions::default()) {
            Ok(watcher) => watcher,
            Err(e) => {
                // Counted once, as the diff is drawn once.
                recount.ask();
                tx.send(Wake::WatchLost(format!("not watching: {e}")));
                return;
            }
        };
        watcher.hide(hide);
        // Once the watch is armed, so no push falls between the count and it.
        recount.ask();
        watcher.on_refs(move || recount.ask());
        if !tx.send(Wake::Watching(watcher.hider(), watcher.stopper())) {
            return;
        }
        if again && !(tx.send(Wake::Moved) && tx.send(Wake::Tick(Vec::new()))) {
            return;
        }
        // Whether the shell is still there to be told.
        let told = |watcher: &mut vigia_core::Watcher<'_>| match watcher.take_store_notice() {
            Some(message) => tx.send(Wake::Notice(message)),
            None => true,
        };
        if !told(&mut watcher) {
            return;
        }

        // The tick says only that something changed, which is all the shell needs:
        // every tick triggers one status walk, and a walk finds whatever the events
        // missed.
        while let Some(tick) = watcher.next_tick() {
            if tick.entries_moved && !tx.send(Wake::Moved) {
                return;
            }
            if let Some(named) = watcher.take_named()
                && !tx.send(Wake::Named(named))
            {
                return;
            }
            if !tx.send(Wake::Tick(tick.paths)) || !told(&mut watcher) {
                return;
            }
        }

        if watcher.lost() {
            // Windows keeps the folder's name until its watch lets go.
            drop(watcher);
            tx.send(Wake::FolderLost);
            return;
        }

        // A `Stop` from the pane opening another worktree ends it too, and then
        // the loop drops this wake as one from a worktree it left.
        tx.send(Wake::WatchLost(
            "the watch ended; this diff is no longer live".to_owned(),
        ));
    });
}

/// Forward terminal events onto the shell's channel.
fn spawn_input(tx: Sender<Wake>) {
    std::thread::spawn(move || {
        use ratatui::crossterm::event;
        let mut escapes = escapes::Escapes::default();
        loop {
            // crossterm reads 1,024 bytes and, on Linux, is told of the rest only once
            // more comes. By then a paste would be read as keys.
            if escapes.wait().is_some()
                && matches!(event::poll(std::time::Duration::ZERO), Ok(false))
            {
                terminal::wake_unread();
            }
            let Ok(ready) = escapes.wait().map_or(Ok(true), event::poll) else {
                break;
            };
            let events = if ready {
                let Ok(event) = event::read() else { break };
                // On Windows crossterm reads console records, which nothing splits.
                if cfg!(unix) {
                    escapes.take(event)
                } else {
                    [Some(event), None]
                }
            } else {
                [escapes.quiet(), None]
            };
            for event in events.into_iter().flatten() {
                if tx.send(Wake::Input(event)).is_err() {
                    return;
                }
            }
        }
        let _ = tx.send(Wake::InputLost);
    });
}

/// The last component of the worktree path, which is what a reader recognises.
fn short_name(workdir: &Path) -> String {
    if let Some(name) = workdir.file_name() {
        return name.to_string_lossy().into_owned();
    }
    if let Ok(resolved) = workdir.canonicalize()
        && let Some(name) = resolved.file_name()
    {
        return name.to_string_lossy().into_owned();
    }
    workdir.display().to_string()
}

#[cfg(test)]
mod tests {
    //! The one rule in this file that is arithmetic rather than plumbing.

    use super::*;

    mod footer {
        use super::*;
        use std::time::Duration;

        const FULL: Duration = NOTICE_LINGER;

        fn on(message: &str, voice: Voice, left: u64) -> Option<Showing> {
            Some(Showing {
                flashed: Some((message.to_owned(), Duration::from_secs(left))),
                voice,
                leaving: false,
            })
        }

        fn leaving() -> Option<Showing> {
            Some(Showing {
                flashed: Some(("gone".to_owned(), Duration::ZERO)),
                voice: Voice::Said,
                leaving: true,
            })
        }

        fn said(waiting: &mut Waiting) -> Vec<(String, Voice, Duration)> {
            std::iter::from_fn(|| waiting.next()).collect()
        }

        fn line(rows: &[(&str, Voice, Duration)]) -> Vec<(String, Voice, Duration)> {
            rows.iter()
                .map(|(m, v, d)| ((*m).to_owned(), *v, *d))
                .collect()
        }

        #[test]
        fn alert_over_notice() {
            let mut waiting = Waiting::default();
            let asked = waiting.arrive("A".into(), Voice::Alert, on("copied", Voice::Said, 3));
            assert_eq!(
                asked,
                Arrival::Leave(Voice::Said),
                "an alert waited behind a receipt"
            );
            assert_eq!(said(&mut waiting), line(&[("A", Voice::Alert, FULL)]));
        }

        #[test]
        fn notice_over_alert() {
            let mut waiting = Waiting::default();
            let asked = waiting.arrive("copied".into(), Voice::Said, on("A", Voice::Alert, 3));
            assert_eq!(
                asked,
                Arrival::Leave(Voice::Alert),
                "a receipt waited behind an alert"
            );
            assert_eq!(
                said(&mut waiting),
                line(&[
                    ("copied", Voice::Said, linger_for(Voice::Said)),
                    ("A", Voice::Alert, Duration::from_secs(3)),
                ]),
                "the receipt did not answer first, or the alert lost what it had left"
            );
        }

        #[test]
        fn leaving_alert_then_notice() {
            let mut waiting = Waiting::default();
            assert_eq!(
                waiting.arrive("A".into(), Voice::Alert, leaving()),
                Arrival::Wait
            );
            assert_eq!(
                waiting.arrive("copied".into(), Voice::Said, leaving()),
                Arrival::Wait
            );
            assert_eq!(
                said(&mut waiting),
                line(&[
                    ("copied", Voice::Said, linger_for(Voice::Said)),
                    ("A", Voice::Alert, FULL),
                ]),
                "an alert said while the line was leaving was lost"
            );
        }

        #[test]
        fn leaving_notice_then_alert() {
            let mut waiting = Waiting::default();
            waiting.arrive("copied".into(), Voice::Said, leaving());
            waiting.arrive("A".into(), Voice::Alert, leaving());
            assert_eq!(
                said(&mut waiting),
                line(&[
                    ("copied", Voice::Said, linger_for(Voice::Said)),
                    ("A", Voice::Alert, FULL),
                ])
            );
        }

        #[test]
        fn alert_over_alert() {
            let mut waiting = Waiting::default();
            let asked = waiting.arrive("A2".into(), Voice::Alert, on("A1", Voice::Alert, 3));
            assert_eq!(asked, Arrival::Wait, "an alert cut another short");
            assert_eq!(said(&mut waiting), line(&[("A2", Voice::Alert, FULL)]));
        }

        #[test]
        fn leaving_two_alerts() {
            let mut waiting = Waiting::default();
            waiting.arrive("A1".into(), Voice::Alert, leaving());
            waiting.arrive("A2".into(), Voice::Alert, leaving());
            assert_eq!(
                said(&mut waiting),
                line(&[("A1", Voice::Alert, FULL), ("A2", Voice::Alert, FULL)]),
                "the first of two alerts was lost"
            );
        }

        #[test]
        fn same_alert_once() {
            let mut waiting = Waiting::default();
            assert_eq!(
                waiting.arrive("A".into(), Voice::Alert, on("A", Voice::Alert, 3)),
                Arrival::Wait
            );
            waiting.arrive("B".into(), Voice::Alert, leaving());
            waiting.arrive("B".into(), Voice::Alert, leaving());
            assert_eq!(said(&mut waiting), line(&[("B", Voice::Alert, FULL)]));
        }

        #[test]
        fn notice_over_notice() {
            let mut waiting = Waiting::default();
            let asked = waiting.arrive("sent".into(), Voice::Said, on("copied", Voice::Said, 3));
            assert_eq!(asked, Arrival::Leave(Voice::Said));
            assert_eq!(
                said(&mut waiting),
                line(&[("sent", Voice::Said, linger_for(Voice::Said))])
            );
        }

        #[test]
        fn notices_over_suspended() {
            let mut waiting = Waiting::default();
            waiting.arrive("copied".into(), Voice::Said, on("A", Voice::Alert, 3));
            let first = waiting.next();
            assert_eq!(first.map(|(m, ..)| m).as_deref(), Some("copied"));
            let asked = waiting.arrive("sent".into(), Voice::Said, on("copied", Voice::Said, 2));
            assert_eq!(asked, Arrival::Leave(Voice::Said));
            assert_eq!(
                said(&mut waiting),
                line(&[
                    ("sent", Voice::Said, linger_for(Voice::Said)),
                    ("A", Voice::Alert, Duration::from_secs(3)),
                ]),
                "a second receipt lost the alert that was waiting"
            );
        }

        #[test]
        fn alert_while_suspended() {
            let mut waiting = Waiting::default();
            waiting.arrive("copied".into(), Voice::Said, on("A1", Voice::Alert, 3));
            waiting.next();
            let asked = waiting.arrive("A2".into(), Voice::Alert, on("copied", Voice::Said, 2));
            assert_eq!(asked, Arrival::Leave(Voice::Said));
            assert_eq!(
                said(&mut waiting),
                line(&[
                    ("A1", Voice::Alert, Duration::from_secs(3)),
                    ("A2", Voice::Alert, FULL),
                ]),
                "the suspended alert did not come back before the new one"
            );
        }

        #[test]
        fn return_floor() {
            let mut waiting = Waiting::default();
            let little = Some(Showing {
                flashed: Some(("A".to_owned(), Duration::from_millis(600))),
                voice: Voice::Alert,
                leaving: false,
            });
            waiting.arrive("copied".into(), Voice::Said, little);
            waiting.next();
            assert_eq!(
                waiting.next(),
                Some(("A".to_owned(), Voice::Alert, ALERT_RETURN)),
                "an alert with almost nothing left came back as a flash"
            );
        }

        #[test]
        fn arrived_waits() {
            let mut waiting = Waiting::default();
            let asked = waiting.arrive("note".into(), Voice::Arrived, on("A", Voice::Alert, 3));
            assert_eq!(asked, Arrival::Wait, "an announcement cut an alert short");
            waiting.arrive("B".into(), Voice::Alert, leaving());
            assert_eq!(
                said(&mut waiting),
                line(&[
                    ("B", Voice::Alert, FULL),
                    ("note", Voice::Arrived, linger_for(Voice::Arrived)),
                ])
            );
        }

        #[test]
        fn alert_over_arrived() {
            let mut waiting = Waiting::default();
            let asked = waiting.arrive("A".into(), Voice::Alert, on("update", Voice::Arrived, 50));
            assert_eq!(asked, Arrival::Leave(Voice::Arrived));
            assert_eq!(
                said(&mut waiting),
                line(&[
                    ("A", Voice::Alert, FULL),
                    ("update", Voice::Arrived, linger_for(Voice::Arrived)),
                ]),
                "an alert ended an announcement for good"
            );
        }

        #[test]
        fn receipt_over_arrived() {
            let mut waiting = Waiting::default();
            let asked = waiting.arrive(
                "copied".into(),
                Voice::Said,
                on("update", Voice::Arrived, 50),
            );
            assert_eq!(
                asked,
                Arrival::Leave(Voice::Arrived),
                "a receipt waited behind an announcement"
            );
            assert_eq!(
                said(&mut waiting),
                line(&[("copied", Voice::Said, linger_for(Voice::Said))])
            );
        }

        #[test]
        fn spent_alert() {
            let mut waiting = Waiting::default();
            let spent = Some(Showing {
                flashed: Some(("A".to_owned(), ALERT_ARRIVING)),
                voice: Voice::Alert,
                leaving: false,
            });
            assert_eq!(
                waiting.arrive("copied".into(), Voice::Said, spent),
                Arrival::Wait
            );
            assert_eq!(
                said(&mut waiting),
                line(&[("copied", Voice::Said, linger_for(Voice::Said))]),
                "an alert whose time was up came back"
            );
        }

        #[test]
        fn owed_time() {
            let now = Instant::now();
            let spent = now + Duration::from_secs(2);
            assert_eq!(
                owed(spent, Voice::Alert, now),
                Duration::from_secs(2) + ALERT_ARRIVING,
                "the departure was not counted in what the alert is owed"
            );
            assert_eq!(
                owed(now, Voice::Alert, now + ALERT_ARRIVING * 2),
                Duration::ZERO
            );
        }

        #[test]
        fn left_worktree() {
            let mut waiting = Waiting::default();
            let connect = "saved · press m to connect Claude Code";
            waiting.arrive(connect.into(), Voice::Said, leaving());
            waiting.arrive("A".into(), Voice::Alert, leaving());
            waiting.leave_worktree();
            let left: Vec<String> = said(&mut waiting).into_iter().map(|it| it.0).collect();
            assert_eq!(left, ["saved, but no agent got it", "A"]);
        }

        #[test]
        fn no_cap() {
            let mut waiting = Waiting::default();
            for n in 0..10 {
                waiting.arrive(format!("A{n}"), Voice::Alert, leaving());
            }
            assert_eq!(said(&mut waiting).len(), 10, "an alert was dropped");
        }

        #[test]
        fn standing_warning() {
            let mut waiting = Waiting::default();
            let standing = Some(Showing {
                flashed: None,
                voice: Voice::Alert,
                leaving: false,
            });
            let asked = waiting.arrive("copied".into(), Voice::Said, standing);
            assert_eq!(asked, Arrival::Leave(Voice::Alert));
            assert_eq!(
                said(&mut waiting),
                line(&[("copied", Voice::Said, linger_for(Voice::Said))]),
                "a standing warning was queued as if it were flashed"
            );
        }
    }

    #[test]
    fn forced_bounded() {
        let since = Instant::now();
        assert_eq!(forced_at(None, 0), None, "nothing held, nothing forced");
        assert_eq!(
            forced_at(Some(since), SKIP_CEILING),
            Some(since + STALE),
            "a held screen under the ceiling was not drawn after STALE"
        );
        assert_eq!(
            forced_at(Some(since), SKIP_CEILING + 1),
            None,
            "a terminal past the ceiling would be handed a frame every STALE"
        );
    }

    #[test]
    fn open_tree_exact() {
        // A folder inside a repository that is not itself a worktree.
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let dir = std::env::temp_dir().join(format!("vigia-open-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(dir.join("b")).expect("dir");
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(&dir)
            .args(["init", "-q"])
            .output()
            .expect("git");
        assert!(out.status.success(), "git init");
        let opened = open_tree(&dir.join("b"));
        let whole = open_tree(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            opened.is_err(),
            "a folder that is not a worktree opened the repository above it"
        );
        assert!(whole.is_ok(), "the repository's own worktree did not open");
    }

    #[test]
    fn left_wakes_dropped() {
        // A to B to A: the first A visit was 0, B was 1, the second A is 2.
        let (tx, rx) = mpsc::channel();
        for visit in 0..3 {
            let wakes = TreeWakes::new(&tx, visit);
            wakes.send(Wake::Tick(vec![format!("tick {visit}")]));
            wakes.send(Wake::Notes);
            wakes.send(Wake::Others);
        }
        tx.send(Wake::Config).expect("send");
        let taken: Vec<String> = rx
            .try_iter()
            .filter_map(|wake| current(wake, 2))
            .map(|wake| match wake {
                Wake::Tick(paths) => paths.join(","),
                Wake::Notes => "notes".to_owned(),
                Wake::Others => "others".to_owned(),
                Wake::Config => "config".to_owned(),
                _ => "other".to_owned(),
            })
            .collect();
        assert_eq!(
            taken,
            ["tick 2", "notes", "others", "config"],
            "a wake from a worktree the pane left was taken"
        );
    }

    /// The watch thread forwards every tick, not only the first.
    #[test]
    fn watch_forwards_ticks() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let dir =
            std::env::temp_dir().join(format!("vigia-forward-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .output()
                .expect("git");
            assert!(out.status.success(), "git {args:?}");
        };
        git(&["init", "-q"]);
        std::fs::write(dir.join("a.txt"), "x\n").expect("write");
        git(&["add", "a.txt"]);
        git(&["commit", "-q", "-m", "initial"]);
        let (tx, rx) = mpsc::channel();
        let (_, recount) = drift::Drifts::start(dir.clone(), || {});
        spawn_watch(dir.clone(), TreeWakes::new(&tx, 0), None, recount, false);
        // Written until it ticks, since the watch arms on its own thread.
        let ticked = |round: usize| {
            for attempt in 0..10 {
                std::fs::write(dir.join("a.txt"), format!("{round} {attempt}\n")).expect("write");
                let deadline = Instant::now() + std::time::Duration::from_secs(1);
                while let Some(left) = deadline.checked_duration_since(Instant::now()) {
                    match rx.recv_timeout(left) {
                        Ok(Wake::Tree(0, wake)) if matches!(*wake, Wake::Tick(_)) => return true,
                        Ok(_) => {}
                        Err(_) => break,
                    }
                }
            }
            false
        };
        let first = ticked(0);
        let second = first && ticked(1);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(first, "the watch never ticked");
        assert!(second, "the watch stopped after its first tick");
    }

    #[test]
    fn a_relative_worktree_root_still_names_the_folder() {
        // `vigia .` is the invocation the tool is named after, and it headered the
        // screen `.` for a whole phase.
        let here = std::env::current_dir().expect("a current directory");
        let expected = here
            .file_name()
            .expect("the current directory has a name")
            .to_string_lossy()
            .into_owned();

        let drawn = short_name(Path::new("."));
        assert_eq!(drawn, expected);
        // Stated separately rather than left implied by the equality above. A
        // `file_name` is never `"."`, so the two say the same thing today, and
        // this one keeps saying it if the fixture ever changes.
        assert_ne!(drawn, ".", "the header named the path instead of the tree");
    }

    #[test]
    fn an_absolute_worktree_root_still_names_its_last_component() {
        // The other direction, and the one the fix could quietly break: a resolved path
        // must not start reporting a whole path, a drive prefix or a `\\?\`
        // extended-length form.
        let here = std::env::current_dir().expect("a current directory");
        let expected = here
            .file_name()
            .expect("the current directory has a name")
            .to_string_lossy()
            .into_owned();

        assert_eq!(short_name(&here), expected);
    }

    /// A tick naming one path, which is the cheapest [`Wake`] to build.
    fn tick(at: usize) -> Wake {
        Wake::Tick(vec![format!("src/mod_{at}.rs")])
    }

    fn paths(batch: &[Wake]) -> Vec<String> {
        batch
            .iter()
            .map(|wake| match wake {
                Wake::Tick(paths) => paths.join(","),
                _ => "other".to_owned(),
            })
            .collect()
    }

    #[test]
    fn a_burst_of_wakes_arrives_as_one_batch() {
        // The reported symptom, in the only form a test can hold it: a trackpad
        // reports one flick as a stream of events, and a redraw per event is
        // what this rules out. One batch is one paint.
        let (tx, rx) = mpsc::channel();
        for at in 1..=5 {
            tx.send(tick(at)).expect("send");
        }

        let mut batch = Vec::new();
        drain(&mut batch, tick(0), &rx, DRAIN_CAP);

        assert_eq!(
            batch.len(),
            6,
            "the batch took {} of the 6 wakes queued, so the rest are still \
             waiting and will each cost their own frame",
            batch.len()
        );
    }

    #[test]
    fn a_batch_preserves_arrival_order() {
        // Coalescing is about the paint and not about the events.
        let (tx, rx) = mpsc::channel();
        for at in 1..=3 {
            tx.send(tick(at)).expect("send");
        }

        let mut batch = Vec::new();
        drain(&mut batch, tick(0), &rx, DRAIN_CAP);

        assert_eq!(
            paths(&batch),
            vec![
                "src/mod_0.rs",
                "src/mod_1.rs",
                "src/mod_2.rs",
                "src/mod_3.rs"
            ],
            "the wake that woke the loop has to come first and the queue has to \
             follow it in order"
        );
    }

    #[test]
    fn a_batch_stops_at_the_cap_so_the_screen_cannot_be_starved() {
        // The guard, and it is not a tuning knob. An event source faster than the shell
        // would otherwise keep the queue non-empty forever and the screen would never
        // be painted again: a stuck key, or a build touching thousands of files.
        let (tx, rx) = mpsc::channel();
        for at in 0..50 {
            tx.send(tick(at)).expect("send");
        }

        let mut batch = Vec::new();
        drain(&mut batch, tick(999), &rx, 4);

        assert_eq!(batch.len(), 4, "the cap did not bound the batch");
        // And what it left behind is still there, rather than dropped on the
        // floor: the next `recv` picks up exactly where this stopped.
        assert!(rx.try_recv().is_ok(), "the remainder was discarded");
    }

    #[test]
    fn a_batch_with_nothing_behind_it_is_the_wake_alone() {
        // The ordinary case, and the one a cap could break by waiting for more.
        // `try_recv` must not block: an idle monitor that woke for one keypress
        // has to draw for that keypress and go back to sleep, which is I1.
        let (_tx, rx) = mpsc::channel::<Wake>();
        let mut batch = Vec::new();
        drain(&mut batch, tick(0), &rx, DRAIN_CAP);
        assert_eq!(batch.len(), 1);
    }

    #[test]
    fn a_hung_up_sender_ends_the_batch_rather_than_the_process() {
        // Both `try_recv` failures mean the same thing here, and conflating them
        // deliberately is worth stating: empty means nothing more *yet*, and
        // disconnected means nothing more *ever*, and either way this batch is
        // complete.
        let (tx, rx) = mpsc::channel();
        tx.send(tick(1)).expect("send");
        drop(tx);

        let mut batch = Vec::new();
        drain(&mut batch, tick(0), &rx, DRAIN_CAP);
        assert_eq!(batch.len(), 2, "the queued wake was lost with the sender");
    }

    #[test]
    fn a_write_the_agent_makes_arms_no_motion() {
        // Armed per write, it blinks under an agent writing line after line.
        let source = include_str!("lib.rs");
        let shipped = source.split("#[cfg(test)]").next().expect("split");
        let tick = shipped
            .split("Wake::Tick(")
            .nth(1)
            .and_then(|rest| rest.split("Wake::WatchLost(message) =>").next())
            .expect("the tick arm is gone");
        assert!(
            !tick.contains("effect"),
            "the tick arm arms an effect, so every write draws a motion over the diff"
        );
    }

    /// The names must reach the frame before the walk their tick brings.
    #[test]
    fn names_before_tick() {
        let source = include_str!("lib.rs");
        let shipped = source.split("#[cfg(test)]").next().expect("split");
        let at = |what: &str| {
            shipped
                .find(what)
                .unwrap_or_else(|| panic!("`{what}` is gone"))
        };
        assert!(
            at("tx.send(Wake::Named(named))") < at("tx.send(Wake::Tick(tick.paths))"),
            "a tick is sent before the names that go with it"
        );
        for told in [
            "Wake::Named(named) => frame.watcher_named(named)",
            "frame.watch_lost()",
        ] {
            at(told);
        }
    }

    #[test]
    fn aside_armed_like_pane() {
        let facts = include_str!("pager.rs")
            .split("fn facts_at<'w>(")
            .nth(1)
            .and_then(|rest| rest.split("\n}\n").next())
            .expect("facts_at is gone");
        for switch in ["show_staged(", "hide(", "draw_svg("] {
            assert!(
                facts.contains(&format!("held.{switch}")),
                "the aside frame is not armed with {switch}), so its totals disagree with the pane's"
            );
        }
    }

    #[test]
    fn refresh_clears_and_resends() {
        // `Shell` holds a terminal, so the route is read rather than driven.
        let source = include_str!("lib.rs");
        let shipped = source.split("#[cfg(test)]").next().expect("split");
        assert!(
            shipped.contains(
                "if action == Action::Refresh {\n            self.pictures.refresh();\n            if let Err(e) = self.session.clear() {\n                self.app.warn(format!(\"redraw: {e}\"));\n            }"
            ),
            "`Ctrl+L` no longer retires the Kitty pictures and clears the screen"
        );
    }

    #[test]
    fn resize_follows_cell() {
        // `Shell` holds a terminal, so the route is read rather than driven.
        let source = include_str!("lib.rs");
        let shipped = source.split("#[cfg(test)]").next().expect("split");
        for route in [
            "    shell.pictures.pick(picker);\n",
            "    shell.follow_window();\n",
            "if matches!(action, Action::Redraw | Action::Refresh) {\n            self.follow_window();",
            "&& self.pictures.window_sized(window)\n        {\n            self.app.picture_cell(self.pictures.device_cell());",
            "    shell.app.picture_cell(shell.pictures.device_cell());\n",
        ] {
            assert!(
                shipped.contains(route),
                "the cell no longer follows the window: {route}"
            );
        }
    }

    #[test]
    fn the_wash_is_dropped_on_every_route_that_ends_it() {
        // `Shell` is private and holds a terminal, so its rules are read here rather
        // than driven. Each of these was a defect: a span the collect resolved to
        // nothing took `Esc`, and a cleared span left its answer standing behind it.
        let source = include_str!("lib.rs");
        let shipped = source.split("#[cfg(test)]").next().expect("split");
        for rule in [
            "if !self.app.holds_a_selection() {",
            "let (standing, ended) = selection_after(",
            "shell.send_wash(span);",
            "self.app.select(None);",
            // Neither is reachable from a test, and both shipped once.
            "if action == Action::Escape && (self.selected.is_some() || self.noting.is_some()) {",
            "if !matches!(action, Action::Redraw | Action::Refresh) {",
            "if chrome.selected.is_none() {",
            // A note drag holds its line, so the layout does not end it.
            ".and_then(|drag| drag.rows(screen, painted.diff.top));",
            "self.screen.lines_in(span.offsets(self.regions.diff.top))",
        ] {
            assert!(
                shipped.contains(rule),
                "`{rule}` is gone, so a wash outlives something that ends it"
            );
        }
        // And the one route that must not end it. Every other arm that touches state
        // deselects, so the tick arm reads like an omission and would survive being
        // "tidied": an agent's write is what this pane exists to watch, and it may not
        // cancel a selection the reader is still making.
        let tick = shipped
            .split("Wake::Tick(paths) => {")
            .nth(1)
            .and_then(|rest| rest.split("Wake::WatchLost").next())
            .expect("the loop no longer has a tick arm");
        for gone in ["deselect()", "select(None)"] {
            assert!(
                !tick.contains(gone),
                "the tick arm calls `{gone}`, so an agent's write cancels a drag the \
                 reader is in the middle of"
            );
        }

        let collect = shipped
            .find(".view(frame,")
            .expect("`paint` no longer collects");
        let retire = shipped
            .find("if !self.app.holds_a_selection() {")
            .expect("checked above");
        assert!(
            collect < retire,
            "the wash is retired before the collect that decides whether it resolved \
             to anything, so it is judged on the frame before this one"
        );
    }

    /// The rules the standing toggle keeps, read rather than driven.
    ///
    /// `Shell` is private and holds a terminal, so nothing here can press `b`, and
    /// a gate reaching `App` alone proves only that `App` does what it is told.
    #[test]
    fn the_pane_moves_on_the_walk_and_not_on_the_press() {
        let source = include_str!("lib.rs");
        let shipped = source.split("#[cfg(test)]").next().expect("split");
        let body = |name: &str| {
            shipped
                .split(name)
                .nth(1)
                .and_then(|rest| rest.split("\n    }\n").next())
                .unwrap_or_else(|| panic!("`{name}` is gone"))
        };
        let stand = body("fn stand(&mut self");
        for rule in [
            // The move belongs to the walk that succeeded.
            "Ok(()) => {\n                self.app.stood();",
            // A failed one puts the request, the frame and the base back.
            "frame.stand(previous);",
            "self.app.stands(self.asked_of(&previous));",
            "if reaching {\n                    self.branch_point = None;\n                }",
            // A branch with nothing to measure from says so and stays put.
            "self.app.stands(crate::app::Asked::Current);",
            // A `b` taken back waits for nothing, or leaving loses the scroll.
            "pager.forget_point();",
            // Compared against the frame, because a list of the actions goes stale.
            "if &wanted == frame.standing() {",
        ] {
            assert!(
                stand.contains(rule),
                "`{rule}` is gone from `Shell::stand`, so the pane moves on a press \
                 that resolved nothing, or keeps a token the body is not drawing"
            );
        }
        // No history read on the loop thread, which no test can see by driving: a
        // menu that reads there draws exactly what a correct one draws.
        let refresh = body("fn refresh_places(");
        assert!(
            refresh.contains("pager.sync("),
            "the open list no longer takes its rows from the pager"
        );
        assert!(
            !refresh.contains("worktree.frame()") && !refresh.contains("advance("),
            "a named row is counted on the loop thread again"
        );
        for read in [
            "head_page(",
            "commits_from(",
            "drop_history(",
            ".branch_point()",
            ".drift(",
            "upstream_id(",
        ] {
            assert!(
                !shipped.contains(read),
                "`{read}` runs on the loop thread, where a slow one freezes the pane"
            );
        }

        // A base that goes away under a pane standing at one brings it home, on the
        // walk that runs with nobody there to notice.
        let failed = body("fn walk_failed(");
        for rule in [
            "comes_home(e, frame.standing())",
            "self.branch_point = None;",
            "frame.stand(vigia_core::Standing::Current);",
            // Coming home is a move like any other, and the row the pane was on
            // names an unrelated file in the run it lands in.
            "Ok(()) => self.app.stood(),",
            // And an open list is measuring from the base that just went away.
            "self.places_stale = true;",
        ] {
            assert!(
                failed.contains(rule),
                "`{rule}` is gone, so a base the object database has lost freezes \
                 the pane on its last good picture for the life of the process"
            );
        }
        assert!(
            shipped.matches("shell.walk_failed(frame, &e)").count() == 1
                && shipped.contains("self.walk_failed(frame, &e);"),
            "a walk that fails no longer routes through `walk_failed`, so the tick \
             warns and parks the pane on a base that is gone"
        );

        assert!(
            body("fn marking(").contains("self.selected.is_some()"),
            "the diff changes under a selection once `b`'s answer lands"
        );
        assert!(
            body("fn enter_worktree<'w>(").contains("pager.hold_point(now);"),
            "a worktree left at its branch point flashes the current diff first"
        );
        assert!(
            body("fn leave_worktree(&mut self, here").contains("self.returning.take()"),
            "leaving again before the branch point is found loses the place kept"
        );

        // And it is asked after every action rather than for a named one: a list
        // of the gestures that move the pane is a list that goes stale.
        let apply = shipped
            .split("fn apply(\n")
            .nth(1)
            .expect("`Shell::apply` is gone");
        let apply = apply
            .split("\n    }\n")
            .next()
            .expect("`apply` never closes");
        assert!(
            apply.contains("self.stand(frame, worktree);"),
            "`Shell::apply` no longer asks where the pane should stand, so `b` \
             flips a flag nothing acts on"
        );
        assert!(
            !apply.contains("== Action::ToggleStanding"),
            "`Shell::apply` names the gesture that moves the pane, which is the \
             list `Shell::stand` answers from state to avoid"
        );
    }

    #[test]
    fn the_run_the_pane_is_not_drawing_is_counted_once_per_tick() {
        let one = Counted {
            shown: 1,
            hidden: 0,
        };
        let two = Counted {
            shown: 2,
            hidden: 0,
        };
        let mut stale = true;
        let kept = elsewhere_of(Counted::default(), &mut stale, true, || one);
        assert_eq!(kept, one, "the first paint did not count");
        // A repaint with no tick, as the history ages.
        let kept = elsewhere_of(kept, &mut stale, true, || two);
        assert_eq!(kept, one, "a repaint with no tick counted again");
        stale = true;
        let kept = elsewhere_of(kept, &mut stale, true, || two);
        assert_eq!(kept, two, "a tick did not count again");
        // A frame that hides it, then one that shows it again.
        let kept = elsewhere_of(kept, &mut stale, false, || one);
        assert_eq!(kept, Counted::default());
        let kept = elsewhere_of(kept, &mut stale, true, || one);
        assert_eq!(kept, one, "a frame that emptied kept an old count");

        // The pane counts only through `elsewhere_of`, and the tick marks it stale.
        let source = include_str!("lib.rs");
        let shipped = source.split("#[cfg(test)]").next().expect("split");
        assert_eq!(
            shipped
                .matches("count_framed(vigia_core::Origin::Staged")
                .count(),
            1,
            "the staged count is called outside `elsewhere_of`"
        );
        assert!(
            shipped.contains("&mut self.elsewhere_stale,")
                && shipped.contains("elsewhere_stale: true,"),
            "`paint` no longer counts through the stale flag"
        );
        let tick = shipped
            .split("Wake::Tick(paths) => {")
            .nth(1)
            .and_then(|rest| rest.split("Wake::WatchLost").next())
            .expect("the tick arm is gone");
        assert!(
            tick.contains("shell.elsewhere_stale = true;"),
            "a tick no longer marks the staged count stale"
        );
    }

    /// The footer says **sent** rather than copied, because OSC 52 has no reply. Both
    /// spellings live inside a method that owns a terminal, so they are read here.
    #[test]
    fn the_footer_says_sent_rather_than_copied() {
        let source = include_str!("lib.rs");
        let shipped = source.split("#[cfg(test)]").next().expect("split");
        for said in ["sent {said} to the clipboard", "could not send {said}: {e}"] {
            assert!(
                shipped.contains(said),
                "`{said}` is gone, so the footer claims something OSC 52 cannot promise"
            );
        }
    }

    /// A press on a note's left side takes the note back before the wash can see
    /// it, and acts on the store rather than on the screen it landed on. Both live
    /// inside methods that own a terminal, so they are read here.
    #[test]
    fn a_press_on_a_notes_side_withdraws_before_the_wash_and_goes_through_the_store() {
        let source = include_str!("lib.rs");
        let shipped = source.split("#[cfg(test)]").next().expect("split");
        let press = shipped
            .find("notes::edge_at(&shell.screen, regions, &event)")
            .expect("the input arm no longer routes a press on a note's left side");
        let wash = shipped
            .find("selection_after(&event, regions, shell.selected)")
            .expect("the input arm no longer opens a wash");
        assert!(
            press < wash,
            "a press on a note's left side also begins a selection, so B20 and B21              share a cell"
        );
        let withdraw = shipped
            .split("fn withdraw_note(&mut self, id: &str, now: Instant) {")
            .nth(1)
            .and_then(|rest| {
                rest.split(
                    "
    }
",
                )
                .next()
            })
            .expect("`withdraw_note` is gone");
        assert!(
            withdraw.contains("notes::take_back(store, &mut self.ledger, id, now)"),
            "`withdraw_note` no longer goes through the store's own read-back, so a              resolve that landed since the frame is deleted with the note"
        );
        assert!(
            withdraw.contains("Ok(true) => self.reload_notes(now)"),
            "`withdraw_note` no longer reads the store back, so the rows of a note              it took stay drawn"
        );
    }

    /// A press on a content row's gutter goes to the store before the wash can
    /// see it, and the store is read back whatever the write answered. Both live
    /// inside methods that own a terminal, so they are read here.
    #[test]
    fn a_gutter_press_opens_the_box_before_the_wash_and_enter_reads_the_store_back() {
        let source = include_str!("lib.rs");
        let shipped = source.split("#[cfg(test)]").next().expect("split");
        // The mode first, then the gutter press, then the wash: a key while the
        // box is open never reaches the map, and a press that opens the box
        // never begins a selection.
        let mode = shipped
            .find("if shell.app.box_open() {")
            .expect("the input arm no longer asks whether the box owns the keys");
        let press = shipped
            .find("notes::drag_after(&shell.screen, regions, &event, shell.noting.take())")
            .expect("the input arm no longer routes a gutter drag to the box");
        let wash = shipped
            .find("selection_after(&event, regions, shell.selected)")
            .expect("the input arm no longer opens a wash");
        assert!(
            mode < press && press < wash,
            "the input arm consults the box, the gutter press and the wash out of \
             order, so a key reaches the pane through an open box or a press that \
             opens it also begins a selection"
        );
        let commit = shipped
            .split("fn commit_box(&mut self, tx: &Sender<Wake>, now: Instant) {")
            .nth(1)
            .and_then(|rest| rest.split("\n    }\n").next())
            .expect("`commit_box` is gone");
        // The box is taken only once the store has answered, after the arm that
        // reports a refusal returns, so a refused write keeps the reader's words.
        let refused = commit
            .find("Err(e) =>")
            .expect("`commit_box` no longer has a failure arm");
        let taken = commit
            .find("self.app.take_box()")
            .expect("`commit_box` no longer takes the box");
        let read_back = commit
            .find("self.reload_notes(now)")
            .expect("`commit_box` no longer reads the store back");
        let arrived = commit
            .find("Change::Written(id)")
            .expect("`commit_box` no longer arms the rows' arrival");
        assert!(
            refused < taken && taken < read_back && read_back < arrived,
            "`commit_box` takes the box, reads the store back and arms the arrival \
             out of order, so a refused write loses the text or the rows arrive \
             before the collect has them"
        );
        let cancel = shipped
            .split("fn cancel_box(&mut self, now: Instant) {")
            .nth(1)
            .and_then(|rest| rest.split("\n    }\n").next())
            .expect("`cancel_box` is gone");
        assert!(
            cancel.contains("self.app.close_box(now + length(&exit))")
                && cancel.contains("notes::box_exit()"),
            "`cancel_box` no longer stands the rows aside for exactly as long              as the sweep it armed runs"
        );
        // Both refusals sit ahead of the open, and the pane's own is the one no
        // drawn screen can catch: without it a press on a pane too narrow to
        // draw the box still takes every key.
        let open = shipped
            .split("fn open_box(&mut self, span: &notes::NoteDrag, now: Instant) {")
            .nth(1)
            .and_then(|rest| rest.split("\n    }\n").next())
            .expect("`open_box` is gone");
        let opened = open
            .find("self.app.open_box(")
            .expect("`open_box` no longer opens one");
        assert!(
            open.contains("self.app.box_over(&anchor)"),
            "`open_box` no longer asks the box still leaving which note it holds, \
             so a press inside its exit opens an empty one and Enter writes a \
             second note on a line that already has one"
        );
        for refusal in ["self.store.is_none()", "!notes::has_room(self.regions)"] {
            let at = open
                .find(refusal)
                .unwrap_or_else(|| panic!("`open_box` no longer refuses on {refusal}"));
            assert!(
                at < opened,
                "`open_box` opens the box before it asks {refusal}, so the reader \
                 is put in a mode the pane cannot show them"
            );
        }
    }

    #[test]
    fn unreadable_words() {
        assert_eq!(
            super::unreadable_alert("deep/a/"),
            "'deep/a/' could not be read: permission denied"
        );
        assert_eq!(
            super::unreadable_alert("sub/.gitignore"),
            "'sub/.gitignore' could not be read: permission denied"
        );
        assert_eq!(super::more_alert(1), "1 more folder could not be read");
        use vigia_core::{RuleCost, UnreadableRule};
        let rule = |name: &str, cost| UnreadableRule {
            name: name.to_owned(),
            cost,
        };
        assert_eq!(
            super::with_rules(
                "walk failed".to_owned(),
                &[rule("sub/.gitattributes", RuleCost::Denied)],
                false
            ),
            "walk failed\n'sub/.gitattributes' could not be read: permission denied"
        );
        assert_eq!(
            super::with_rules("walk failed".to_owned(), &[], true),
            "walk failed\nunreadable ignore file: run git status"
        );
        assert_eq!(
            super::with_rules("walk failed".to_owned(), &[], false),
            "walk failed"
        );
        let left_out = rule("sub/.gitattributes", RuleCost::Folder("sub".to_owned()));
        assert_eq!(
            super::rule_alert(&left_out),
            "'sub/.gitattributes' could not be read: 'sub/' is left out"
        );
        let ignore = rule("sub/.gitignore", RuleCost::Untracked);
        assert_eq!(
            super::rule_alert(&ignore),
            "'sub/.gitignore' could not be read: untracked files not listed"
        );
        assert_eq!(
            super::rule_alert(&rule(".gitattributes", RuleCost::Denied)),
            "'.gitattributes' could not be read: permission denied"
        );
        // The generic line goes only when a named file is the cause.
        assert_eq!(super::untracked_line("why", &[ignore]), None);
        assert_eq!(
            super::untracked_line("why", &[left_out]),
            Some("untracked files not listed: why".to_owned())
        );
        assert_eq!(super::more_alert(3), "3 more folders could not be read");
    }

    /// An announcement outlasts a receipt, and the one place a notice is armed
    /// reads the table rather than the receipt's constant. The minute itself is
    /// `tests/update.rs`'s to hold.
    #[test]
    fn an_announcement_outlasts_a_receipt_and_show_reads_the_table() {
        assert!(linger_for(Voice::Arrived) > linger_for(Voice::Said));
        assert_eq!(linger_for(Voice::Alert), NOTICE_LINGER);

        let source = include_str!("lib.rs");
        let shipped = source.split("#[cfg(test)]").next().expect("split");
        let waiting = shipped
            .split("impl Waiting {")
            .nth(1)
            .and_then(|rest| rest.split("\n}\n").next())
            .expect("`Waiting` is gone");
        for asked in ["linger_for(voice)", "linger_for(Voice::Alert)"] {
            assert!(
                waiting.contains(asked),
                "`Waiting` no longer asks `{asked}`, so a message is shown for \
                 another voice's time"
            );
        }
    }

    /// Two properties of `run` that no test can execute, because `run` owns a
    /// terminal, and that are load bearing enough to gate by reading the source.
    #[test]
    fn the_signal_arming_covers_the_takeover_and_the_wake_ends_the_loop() {
        // Only what ships, so the strings below cannot match this test itself.
        let source = include_str!("lib.rs");
        let shipped = source.split("#[cfg(test)]").next().expect("split");
        assert!(
            shipped.len() > 200,
            "lib.rs was not read, so scanning it proves nothing"
        );

        // Comments stripped, because both names appear in prose in this file and a
        // check that reads prose is a check on prose.
        let code: String = shipped
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");

        // Order. The handler has to be armed before the first step of the takeover, not
        // after the fourth: a signal arriving mid-takeover is otherwise still an
        // uncaught kill.
        let arming = code
            .find("signal::forward(")
            .expect("`run` no longer arms the signal handler at all");
        let takeover = code
            .find("Session::enter(")
            .expect("`run` no longer takes the terminal");
        assert!(
            arming < takeover,
            "the signal handler is armed after the terminal is taken, so a signal \
             arriving during the takeover is uncaught"
        );

        // Every input a reader can get wrong is read before the takeover too, and the
        // same scan is what says so.
        for reader in [
            "Worktree::discover(",
            "frame.advance()",
            "theme::from_env(",
            "Glyphs::forced(",
            "config::from_env(",
            "update::wanted(",
        ] {
            let at = code
                .find(reader)
                .unwrap_or_else(|| panic!("`run` no longer calls {reader}"));
            assert!(
                at < takeover,
                "{reader} is read after the terminal is taken, so an error in it \
                 is painted inside a screen that is about to be handed back"
            );
        }

        // Form. `signal`'s escalation latches after one ask: the second goes to the
        // default disposition and kills the process. That is only safe because this arm
        // leaves the loop unconditionally, so one ask is always enough.
        assert!(
            code.contains("Wake::Signalled => break 'awake"),
            "the signalled wake no longer unconditionally leaves the loop, which is \
             what makes `signal`'s one-way escalation latch safe"
        );

        // Order, again, and this one fixes the state and not the screen when it is
        // wrong.
        let layout = code
            .find("render::regions(area, &chrome, screen)")
            .expect("`draw` no longer computes the layout it is about to paint");
        let paint = code
            .find("render(f.buffer_mut()")
            .expect("`draw` no longer paints");
        // Either outside the window is drawn against stale geometry.
        for mark in ["chrome.hovered", "chrome.selected", "chrome.noting"] {
            let retire = code
                .find(&format!("{mark} = "))
                .unwrap_or_else(|| panic!("`draw` no longer retires {mark}"));
            assert!(
                layout < retire && retire < paint,
                "{mark} is retired outside the window between the layout and the \
                 paint, so a relayout draws a mark against geometry it was never \
                 resolved against and nothing repaints to correct it"
            );
        }

        // Every frame rolls the window before it paints, and `Shell::draw` is where
        // every frame passes.
        let drawer = &code[code.find("\n    fn draw(").expect("`Shell::draw` is gone")..];
        let signature = &drawer[..drawer
            .find("-> Result<(), Failure>")
            .expect("`Shell::draw` no longer returns a `Result`")];
        assert!(
            signature.contains("now: Instant"),
            "`Shell::draw` no longer takes the turn's instant, so it is back to \
             rolling on a clock of its own"
        );

        // And every caller inside the loop hands it the turn's own instant, which the
        // two checks above cannot see.
        let turns = &code[code.find("'awake: loop {").expect("the loop is gone")..];
        let calls: Vec<&str> = turns
            .match_indices("shell.draw(")
            .map(|(at, _)| {
                let rest = &turns[at..];
                &rest[..rest.find(')').map_or(rest.len(), |end| end + 1)]
            })
            .collect();
        assert_eq!(calls.len(), 2, "the loop no longer has its two paints");
        for call in calls {
            assert!(
                call.contains("began") && !call.contains("Instant::now()"),
                "a draw inside the loop reads a clock of its own rather than the \
                 turn's, so a sample boundary landing between a tick and its \
                 paint erases the pulse of the burst that caused the frame"
            );
        }

        // The burst is narrowed to what the pane is having before anything reads
        // it. The store is fed from here and never from the walk, so the walk's
        // own filter cannot reach it and a `hide` pattern would otherwise leave a
        // path in the history with no row to draw it on.
        let tick = &turns[turns
            .find("Wake::Tick(paths) => {")
            .expect("the loop no longer has a tick arm")..];
        let narrowed = tick
            .find("shown(paths, ")
            .expect("the tick no longer narrows its burst to what the pane shows");
        for reader in [".add_unique_effect(", ".record_sized(sized("] {
            let reads = tick
                .find(reader)
                .unwrap_or_else(|| panic!("the tick no longer calls {reader}"));
            assert!(
                narrowed < reads,
                "the tick reads its burst at {reader} before narrowing it, so a \
                 hidden path arrives as a mark on a row nothing drew and as a \
                 sample against one of I10's 256 tracked paths"
            );
        }

        let recorded = &turns[turns
            .find(".record_sized(sized(")
            .expect("the tick no longer records its burst")..];
        let recorded = &recorded[..recorded
            .find(';')
            .expect("the tick's record is not a statement")];
        assert!(
            recorded.contains("began") && !recorded.contains("Instant::now()"),
            "a tick timestamps its burst on a clock of its own, so it and the \
             paint that draws it can straddle a sample boundary and the burst \
             loses its pulse on the one frame it caused"
        );
        let rolled = drawer.find("self.history.record_sized([], ").expect(
            "`Shell::draw` no longer rolls the window, so a frame can draw one that stopped moving",
        );
        let painted = drawer
            .find("self.paint(frame, worktree")
            .expect("`Shell::draw` no longer paints");
        assert!(
            rolled < painted,
            "the draw paints before it rolls the window, so a frame shows the \
             picture it was woken to change and the next one corrects it a beat \
             late"
        );

        // And it rolls on the caller's clock, not its own.
        assert!(
            drawer[..painted].contains("self.history.record_sized([], now)"),
            "`Shell::draw` rolls on a clock of its own rather than the turn's, so \
             a sample boundary falling between a tick and its paint erases the \
             pulse of the burst that caused the frame"
        );

        // The timeout arm walks status only through the frame's own settle check: a
        // walk on the ageing path is the difference spec §11.1 prices on.
        let arm = &code[code
            .find("let Some(wake) = wake else {")
            .expect("the loop no longer has a timeout arm")..];
        let arm = &arm[..arm
            .find("continue;")
            .expect("the timeout arm no longer continues")];
        assert!(
            !arm.contains("frame.advance("),
            "the timeout arm walks status on every timeout, so an ageing wake now \
             costs a tick and the measurement I1's amendment was granted on no \
             longer holds"
        );

        // And it reads a config file caught mid-save back, or that deadline stays
        // in the past and the loop spins on a zero timeout.
        assert!(
            arm.contains("shell.settle_config("),
            "the timeout arm never reads the config file back, so a re-read that \
             falls due on a quiet pane spins the loop"
        );

        // The arm draws, and that is a liveness gate rather than a tidiness one.
        let drew = arm.find("shell.draw(").expect(
            "the timeout arm no longer draws, so the ageing deadline never \
             advances and the loop spins on a zero timeout",
        );

        // And the frame it draws is one the bar counts. Without this, deleting
        // the call leaves the whole suite green, because a frame time nobody
        // asserts on is invisible to every test in the repo.
        let timed = arm.find("record_frame(").expect(
            "a timeout frame is not recorded, so the readout spec §5.1 \
             defines as the whole turn of the loop silently omits what is now the \
             most common frame on a quiet tree",
        );
        // Position, not presence.
        assert!(
            drew < timed,
            "the timeout arm records its frame time before it paints, so the \
             number the bar draws for the most common frame on a quiet tree \
             excludes the paint that frame exists to do"
        );

        // The idle receive is untimed, and that is I1's budget as a structure rather
        // than as an observation.
        let untimed = code
            .find("None => match rx.recv()")
            .expect("the loop no longer has an untimed receive for the idle case");
        let timed = code
            .find("rx.recv_timeout(")
            .expect("the loop no longer has a bounded receive for a held step");
        assert!(
            untimed < timed,
            "the loop reaches `recv_timeout` before it has decided whether \
             anything is held, so an idle monitor is being given a deadline"
        );
        // One function answers for every clock. A deadline asked separately would
        // be another chance to leave one armed on an idle monitor, and the gate
        // above can only see the branch, not what fed it.
        let asked = code.find("input::patience(").expect(
            "`Shell::patience` is gone, so nothing decides *is there a timer at all* in one place",
        );
        // Bounded on `patience`'s closing brace rather than a byte count, so the
        // scan cannot reach a clock named by the next function.
        let sources = &code[asked..];
        let sources = &sources[..sources
            .find("\n    }\n")
            .expect("`Shell::patience` never closes")];
        for clock in [
            "held: self.held",
            "linger: self.scrolling_until",
            "notice: self.leaving.or_else(|| self.app.flash_until())",
            "ageing: self.history.ages_in",
            "settling: frame.settles_in(",
            "arriving: self.effects_running()",
            "departing: self.ledger.ends_in()",
            "closing: self.app.box_ends_in()",
        ] {
            assert!(
                sources.contains(clock),
                "`{clock}` is no longer among the deadlines `patience` is given, so \
                 that clock is either armed somewhere else or has stopped: {sources}"
            );
        }
        // And every manager is inside the one predicate the clock above asks,
        // since a manager dropped from it is an effect the loop stops offering
        // frames to and no gate over a drawn screen can see that.
        let running = code
            .split("fn effects_running(&self) -> bool {")
            .nth(1)
            .and_then(|rest| rest.split("\n    }\n").next())
            .expect("`Shell::effects_running` is gone");
        // Read off `Shell`'s own fields rather than listed here: a list goes stale
        // the moment a fifth effect lands, and the gate then passes over exactly
        // the manager nobody thought to add to it.
        let fields = code
            .split("struct Shell {")
            .nth(1)
            .and_then(|rest| rest.split("\n}\n").next())
            .expect("`Shell` is gone");
        let managers: Vec<&str> = fields
            .lines()
            .filter_map(|line| line.trim().strip_suffix(','))
            .filter_map(|line| line.split_once(':'))
            .map(|(name, _)| name)
            .filter(|name| name.ends_with("effect") || name.ends_with("effects"))
            .collect();
        assert!(
            managers.len() >= 4,
            "`Shell` declares {} effect fields, so this gate is reading its shape \
             wrongly rather than its fields: {managers:?}",
            managers.len()
        );
        for manager in managers {
            assert!(
                running.contains(&format!("self.{manager}")),
                "`{manager}` is no longer one of the effects `effects_running` \
                 answers for, so the loop stops offering it frames: {running}"
            );
        }
        // Each path to a paint settles the footer on the way: an announcement
        // never taken is one this run never says.
        let paints: Vec<usize> = code
            .match_indices("shell.draw(frame, worktree, began)?")
            .map(|(at, _)| at)
            .collect();
        assert_eq!(
            paints.len(),
            2,
            "the loop no longer has exactly two paints, so this gate is checking a shape that moved"
        );
        let mut previous = 0;
        for paint in paints {
            let settled = code[previous..paint]
                .rfind("shell.settle_footer(began)")
                .map(|at| previous + at)
                .expect("a paint with no `settle_footer` before it in the same arm");
            assert!(settled < paint);
            let walked = code[previous..paint]
                .rfind("shell.settle_heights(frame)")
                .map(|at| previous + at)
                .expect(
                    "a paint with no `settle_heights` before it in the same arm, so a \
                     settled height on that path waits for the next event",
                );
            assert!(walked < paint);
            let paired = code[previous..paint]
                .rfind("shell.settle_pairs(frame)")
                .map(|at| previous + at)
                .expect(
                    "a paint with no `settle_pairs` before it in the same arm, so a \
                     rename the worker scored waits for the next event",
                );
            assert!(paired < paint);
            let noted = code[previous..paint]
                .rfind("shell.settle_notes(began)")
                .map(|at| previous + at)
                .expect(
                    "a paint with no `settle_notes` before it in the same arm, so a \
                     departure that ended on that path keeps its rows until the next \
                     event",
                );
            assert!(noted < paint);
            previous = paint;
        }

        assert!(
            code.contains("match shell.patience(frame, Instant::now())"),
            "the loop no longer decides how long to wait through `Held::wait`, so \
             the one function that can answer *is there a timer at all* is not the \
             one being asked"
        );
    }

    /// Spec §11.2 B21 ruling 6: Enter writes the store first either way, so
    /// a note no socket takes is still the reader's.
    ///
    /// The order is inside a private method, which the suite cannot drive, so it
    /// is held by reading the source the way the loop's own ordering is below.
    #[test]
    fn the_note_reaches_the_store_before_it_reaches_a_socket() {
        let source = include_str!("lib.rs");
        let shipped = source.split("#[cfg(test)]").next().expect("split");
        let tail = shipped
            .split_once("fn commit_box(")
            .expect("the shell no longer has `commit_box`")
            .1;
        // Bounded at the next method, or a call moved out of `commit_box` into
        // anything defined below it would still be found and still read as in
        // order.
        let body = tail.split_once("\n    fn ").map_or(tail, |(body, _)| body);

        let wrote = body
            .find("notes::commit(&store, open)")
            .expect("`commit_box` no longer writes the store");
        let posted = body
            .find("self.post_notes(")
            .expect("`commit_box` no longer posts the note");
        assert!(
            wrote < posted,
            "`commit_box` posts before it writes, so a socket could take a note \
             the store then refuses"
        );
    }

    #[test]
    fn picture_query_after_paint() {
        let source = include_str!("lib.rs");
        let shipped = source.split("#[cfg(test)]").next().expect("split");
        let code: String = shipped
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        let first_paint = code
            .find("shell.draw(&mut frame, &worktree, Instant::now())?")
            .expect("`run` no longer paints before the loop");
        let query = code
            .find("terminal::picker(")
            .expect("`run` no longer asks for the picture protocol");
        let input = code
            .find("spawn_input(tx.clone())")
            .expect("`run` no longer spawns the input thread");
        assert!(
            first_paint < query && query < input,
            "the picture query runs before the first paint, which it would delay, \
             or after the input thread, which would read its answer as keys"
        );
        assert_eq!(
            code.matches("terminal::picker(").count(),
            1,
            "the picture query is asked more than once"
        );
    }

    /// The store is an event source beside the tree's: its watch is armed once
    /// the first frame is up, its wake marks the store stale rather than reading
    /// it, and the read happens where every path to a paint passes.
    #[test]
    fn the_store_watch_is_armed_after_the_first_paint_and_its_wake_is_read_before_the_paint() {
        let source = include_str!("lib.rs");
        let shipped = source.split("#[cfg(test)]").next().expect("split");
        let code: String = shipped
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");

        let first_paint = code
            .find("shell.draw(&mut frame, &worktree, Instant::now())?")
            .expect("`run` no longer paints before the loop");
        let armed = code
            .find("shell.arm_watches(&worktree, &tx, Instant::now(), false)")
            .expect("`run` no longer arms the store watch");
        let input = code
            .find("spawn_input(tx.clone())")
            .expect("`run` no longer spawns the input thread");
        assert!(
            first_paint < armed && armed < input,
            "the store watch is armed before the first paint or after input is \
             live, so either a wake precedes the screen it redraws or a write \
             between the two is missed"
        );

        let arm = code
            .find("Wake::Notes => shell.notes_stale = true")
            .expect("the loop no longer marks the store stale on its wake");
        let paints: Vec<usize> = code
            .match_indices("shell.draw(frame, worktree, began)?")
            .map(|(at, _)| at)
            .collect();
        assert!(
            paints.iter().any(|paint| arm < *paint),
            "the wake's arm sits after the batch's paint, so the listing it marks \
             stale is read one frame late"
        );

        // The menu writes the file and a key does not. `Shell` is private and no test
        // can build one, so this is the join read rather than driven. A write in
        // `Shell::apply` would reach every key, and one missing from `flip_menu` would
        // leave every gate over the writer green with nothing saved.
        let applies = code
            .find("fn apply(\n        &mut self,\n        action: Action,")
            .expect("`Shell::apply` is gone");
        let body = &code[applies..];
        let body = &body[..body.find("\n    }\n").expect("`Shell::apply` never closes")];
        assert!(
            !body.contains("self.save("),
            "a key press writes the reader's file: {body}"
        );
        let flip = code
            .find("fn flip_menu(&mut self, action: Action")
            .expect("`Shell::flip_menu` is gone");
        let body = &code[flip..];
        let body = &body[..body.find("\n    }\n").expect("`flip_menu` never closes")];
        // After the change rather than before it, or the file keeps what the reader left.
        let (applied, wrote) = (
            body.find("self.apply_menu(action, frame, worktree);")
                .expect("`flip_menu` no longer applies"),
            body.find("self.save(&wanted, append);")
                .expect("a change in the menu no longer writes the file"),
        );
        assert!(applied < wrote, "the write runs before the change: {body}");
        // The menu arms its receipt for a press that moved something and no other: the
        // rule and the air around it are rows a pointer can land on.
        assert!(
            body.contains("if after == before {"),
            "the menu arms a receipt over a cell no press changed: {body}"
        );

        let settle = code
            .find("fn settle_notes(&mut self, now: Instant)")
            .expect("`Shell::settle_notes` is gone");
        let body = &code[settle..];
        let body = &body[..body.find("\n    }\n").expect("`settle_notes` never closes")];
        for step in [
            "if std::mem::take(&mut self.notes_stale) {",
            "self.reload_notes(now)",
            "self.ledger.settle(now)",
            // Whole to the `collect`, so an adapter dropping ids on the way is a
            // red rather than a sweep nothing on screen ever runs.
            "settled.sweeping.into_iter().map(Change::Swept).collect(),",
            "self.note_effects.settle(now)",
            "self.app.settle_box(now)",
            "self.box_effect.take_if(|armed| armed.spent(now))",
            "self.menu_effect.take_if(|armed| armed.spent(now))",
            "if self.app.box_open() && !notes::has_room(self.regions) {",
        ] {
            assert!(
                body.contains(step),
                "`settle_notes` no longer runs `{step}`, so one of a stale store, a \
                 beat that has run, an ended departure, a spent effect and the box's \
                 own end outlives the frame that should have settled it"
            );
        }

        // The list above is presence and says nothing about order, which is right
        // for steps that do not depend on each other. These two do: the settle is
        // what names the beats that have run, so arming ahead of it arms nothing
        // and the sweep waits a frame that never comes.
        let ran = body.find("self.ledger.settle(now)").expect("checked above");
        let armed = body
            .find("settled.sweeping.into_iter()")
            .expect("checked above");
        assert!(
            ran < armed,
            "`settle_notes` arms the sweep before the settle that names it"
        );

        // And the paint asks the interval rule with what the previous paint
        // recorded, and records for the next one after the effects have drawn.
        let paint = code.find("fn paint(").expect("`Shell::paint` is gone");
        let paint = &code[paint..];
        let paint = &paint[..paint.find("\n    }\n").expect("`paint` never closes")];
        // What the walks could not afford to pair goes to the worker after the
        // view is attached, on every paint.
        let attached = paint
            .rfind(".attach(&mut self.screen.rows, &self.screen.near, frame)")
            .expect("`paint` no longer attaches pictures");
        let sent = paint
            .find("self.pictures.score_pairs(frame)")
            .expect("`paint` no longer sends the unscored pairs to be scored");
        assert!(
            attached < sent,
            "`paint` sends pairs before the view is attached"
        );
        let asked = paint
            .find("effect_interval(\n            self.effects_ran,")
            .expect("`paint` no longer asks `effect_interval` with the previous paint's answer");
        let drawn = paint
            .find("process_effects(")
            .expect("`paint` no longer processes effects");
        let recorded = paint
            .find("self.effects_ran = self.effects_running()")
            .expect("`paint` no longer records whether an effect drew");
        assert!(
            asked < drawn && drawn < recorded,
            "the interval is asked or recorded on the wrong side of the draw, so an \
             effect armed after a quiet spell is told the whole of it"
        );
    }

    /// Structural, because the loop cannot be driven: a batch that asked for
    /// nothing and moved no mark skips the paint unless a deadline is due.
    #[test]
    fn idle_motion_paints_nothing() {
        let source = include_str!("lib.rs");
        let shipped = source.split("#[cfg(test)]").next().expect("split");
        let code: String = shipped
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        let turns = &code[code.find("'awake: loop {").expect("the loop is gone")..];

        let drained = turns
            .find("while let Some(wake) = wakes.next()")
            .expect("the batch is no longer drained");
        let quiet = turns[drained..]
            .find("action_for(&event, regions) else {")
            .map(|at| drained + at)
            .expect("the no-action arm is gone");
        let arm = &turns[quiet..quiet + turns[quiet..].find("continue;").expect("no continue")];
        assert!(
            arm.contains("shell.pointer() == pointer") && arm.contains("touched = false"),
            "an event that asked for nothing no longer checks the pointer's marks, so \
             pointer motion paints a frame again:\n{arm}"
        );

        let guard = turns[quiet..]
            .find("if !touched && shell.patience(")
            .map(|at| quiet + at)
            .expect("the paint is no longer behind the batch's flag");
        let paint = turns[quiet..]
            .find("shell.draw(")
            .map(|at| quiet + at)
            .expect("the batch no longer paints");
        assert!(
            guard < paint,
            "the batch paints before it asks whether anything happened"
        );
        // A repeat step applied before the drain counts as work.
        assert!(
            turns.contains("let mut touched = repeat.is_some();"),
            "a repeat step no longer marks its batch, so motion can swallow its paint"
        );
    }

    /// Structural, because the loop cannot be driven: every input event is judged
    /// against regions laid out for the overlays up now, not the last paint's.
    #[test]
    fn input_reads_fresh_regions() {
        let source = include_str!("lib.rs");
        let shipped = source.split("#[cfg(test)]").next().expect("split");
        let code: String = shipped
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        let arm = &code[code.find("Wake::Input(event) => {").expect("no input arm")..];
        let relaid = arm
            .find("shell.relayout(frame)?;")
            .expect("the arm no longer relays out");
        let read = arm
            .find("shell.regions()")
            .expect("the arm no longer reads regions");
        assert!(
            relaid < read,
            "an input event reads the regions before they are laid out for the overlays up"
        );

        let drawer = &code[code.find("\n    fn draw(").expect("`Shell::draw` is gone")..];
        assert!(
            drawer.contains("self.laid = self.overlays();"),
            "the paint no longer records what it laid out, so every event relays out"
        );
    }
}
