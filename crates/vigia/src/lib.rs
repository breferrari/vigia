//! The `ratatui` + `crossterm` shell over [`vigia_core`].

#![deny(missing_docs)]
#![deny(unsafe_code)]
#![cfg_attr(not(test), warn(clippy::unwrap_used))]
#![deny(rustdoc::broken_intra_doc_links)]

mod app;
mod bounded;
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
mod shell;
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
    Action, Deadlines, Grabbed, Held, Hovered, NotesCells, OVERLAY_FRAME, OverlayCells, Pointing,
    Region, Regions, STEP_DELAY, STEP_REPEAT, Selection, Sheet, TRACK_SCALE, Token, WHEEL_ROWS,
    action_for, drag_action, hover_after, patience, repainted, scroll_mark, selection_after,
    settled,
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
    Mode, NoteCells, NoteCount, Overlay, PaintStats, SHEET_PURPOSE, SHEET_SPLICE, WORD_INSET,
    body_layout, box_cells, count_cell, diff_height, menu_cell, note_cells, notes_list_cell,
    notice_area, regions, render, voice_style,
};
pub use shell::{
    SCROLL_LINGER, SKIP_CEILING, arm_frame, arrival, arrival_line, comes_home, departure,
    epoch_now, linger_for, run, shown, sized, worth_warming,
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

/// Anything that stops the shell from starting or from drawing.
pub type Failure = Box<dyn std::error::Error>;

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
