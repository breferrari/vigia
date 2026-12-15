//! Enter's second act: the note the store just took, posted into the running
//! agent session's socket (`SPEC.md` §11.2 B21's send rung).
//!
//! The wire is two lines on one connection, and the shape of the second is a
//! fact about Claude Code rather than a choice made here: the receiving side
//! dispatches on `type`, takes `user` frames, and drops one whose
//! `message.content` is missing, empty or not a string. `session_id` is
//! optional and *checked* when present, which is why it is always sent: a
//! registration a session left behind cannot then deliver into whichever
//! session next answers to its socket. Read from the client that speaks it
//! and confirmed against a live session, since no documentation carries it.
//!
//! **Nothing is written back.** The connection is accepted, the frame is taken,
//! and the peer says nothing and holds the connection open, so no word here can
//! ever mean *delivered*. [`words`] says `sent`, which claims only that the line
//! left this process.
//!
//! [`words`]: crate::post::words

use std::fmt::Write as _;
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::json;
use vigia_core::{Note, Registration, Registry, Side};

use crate::setup::Setup;

/// How many posts may be in flight at once.
///
/// A peer that accepts a connection and then never reads it blocks the thread
/// writing to it, and on Windows `std` offers no way to bound that wait. So the
/// bound is on how many such threads can exist at all: a monitor is meant to
/// run for days, and I3 is why this is a number rather than nothing.
pub const IN_FLIGHT_MAX: usize = 4;

static IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);

/// A slot to post in, given back when it is dropped, so a thread that ends
/// however it ends returns it.
#[derive(Debug)]
pub struct Permit(());

impl Drop for Permit {
    fn drop(&mut self) {
        IN_FLIGHT.fetch_sub(1, Ordering::Release);
    }
}

/// A slot to post in, or `None` when [`IN_FLIGHT_MAX`] are already out, which
/// is what a wedged peer looks like from here.
#[must_use]
pub fn permit() -> Option<Permit> {
    IN_FLIGHT
        .try_update(Ordering::AcqRel, Ordering::Acquire, |out| {
            (out < IN_FLIGHT_MAX).then_some(out + 1)
        })
        .ok()
        .map(|_| Permit(()))
}

/// What Enter's post came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Posted {
    /// No session has registered against this worktree: the hook is not
    /// installed, or the agent is not Claude Code. Nothing was opened.
    Unregistered,
    /// The sessions that took the line, by id, never empty. One that refused is
    /// left out: a killed session stays registered, so it is mostly one that
    /// has ended.
    Sent(Vec<String>),
    /// A session is there and did not take it, or [`IN_FLIGHT_MAX`] posts were
    /// already out. It is told of the note at its next prompt.
    Busy,
    /// Every registered session has gone, or the registry could not be read.
    Failed,
}

/// What a reader can do about a note no session took.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Advice {
    /// Claude Code is set up and no session is there: one started now is told of
    /// the note at its first prompt.
    Start,
    /// Claude Code is set up and a session is there: it is told of the note at
    /// its next prompt.
    Prompt,
    /// Claude Code is in use and a press in the config menu completes its setup.
    Connect,
    /// Nothing that is known to help.
    None,
}

impl Advice {
    /// The advice under `setup`, with `there` whether a session answers.
    #[must_use]
    pub fn of(setup: &Setup, there: bool) -> Self {
        if setup.hooks_off {
            Self::None
        } else if setup.fixable() {
            Self::Connect
        } else if !setup.ready() {
            Self::None
        } else if there {
            Self::Prompt
        } else {
            Self::Start
        }
    }
}

/// The footer's words for a note no session took, whole and where that does not
/// fit.
const START: (&str, &str) = (
    "saved · start an agent to pick it up",
    "saved · start an agent",
);
const PROMPT: (&str, &str) = (
    "saved · prompt your agent to pick it up",
    "saved · prompt your agent",
);
const CONNECT: (&str, &str) = ("saved · press m to connect Claude Code", "saved · press m");
const SAVED: (&str, &str) = ("saved, but no agent got it", "saved, not sent");

/// What the footer says of `posted`, with `name` giving a session's name where
/// the menus have one.
#[must_use]
pub fn words(posted: &Posted, name: impl Fn(&str) -> Option<String>, advice: Advice) -> String {
    match (posted, advice) {
        (Posted::Sent(ids), _) => match ids.as_slice() {
            [id] => name(id).map_or_else(|| "sent".to_owned(), |name| format!("sent to {name}")),
            _ => "sent".to_owned(),
        },
        (_, Advice::Prompt) => PROMPT.0.to_owned(),
        (_, Advice::Start) => START.0.to_owned(),
        (_, Advice::Connect) => CONNECT.0.to_owned(),
        (_, Advice::None) => SAVED.0.to_owned(),
    }
}

/// `said` of a note in a worktree the pane has left: its advice was for there.
#[must_use]
pub fn after_leaving(said: String) -> String {
    if [START.0, PROMPT.0, CONNECT.0].contains(&said.as_str()) {
        SAVED.0.to_owned()
    } else {
        said
    }
}

/// For a message of [`words`], its short form and whether it says to press `m`.
#[must_use]
pub fn shown(message: &str) -> Option<(&'static str, bool)> {
    if message == "sent" || message.starts_with("sent to ") {
        return Some(("sent", false));
    }
    [
        (START, false),
        (PROMPT, false),
        (CONNECT, true),
        (SAVED, false),
    ]
    .into_iter()
    .find(|((wide, _), _)| *wide == message)
    .map(|((_, narrow), press)| (narrow, press))
}

/// The first line of the connection. Optional on unix and required on native
/// Windows, where it is also the only way the session verifies the poster.
#[must_use]
pub fn auth_line(token: &str) -> String {
    json!({ "type": "auth", "token": token }).to_string()
}

/// The frame that becomes a turn in the agent's session.
///
/// No `from`: that field is a reply address, `vigia` binds no inbox, and the
/// agent's way back is the `resolve` and `reply` the pane already draws under
/// the note.
#[must_use]
pub fn user_frame(session: &str, content: &str) -> String {
    json!({
        "type": "user",
        "session_id": session,
        "message": { "content": content },
    })
    .to_string()
}

/// How every message the pane posts begins.
pub const OPENING: &str = "vigia note";

/// What the agent reads: the anchor, the reader's words, the lines around it,
/// and the id to resolve it by. Plain text, because plain text is all the
/// channel carries.
#[must_use]
pub fn content(note: &Note, context: &[(u32, String)]) -> String {
    // Writing to a String cannot fail, so the results are discarded, which is
    // what `encode` does for the record one crate over.
    let mut out = String::new();
    let from = note.span().map_or(note.line, |(first, _)| first);
    let _ = writeln!(out, "{OPENING} on {}:{}", note.path, note.label());
    let _ = writeln!(out, "\n{}", note.body);
    if !context.is_empty() {
        let width = context
            .iter()
            .map(|(number, _)| number.to_string().len())
            .max()
            .unwrap_or(1);
        out.push('\n');
        for (number, text) in context {
            let mark = if (from..=note.line).contains(number) {
                '>'
            } else {
                ' '
            };
            let _ = writeln!(out, "{mark} {number:>width$} | {text}");
        }
    }
    let _ = writeln!(
        out,
        "\nAct on it, then resolve it with the vigia MCP server: resolve(id: {:?}, note: \
         \"<one line: what you did, or why you declined>\"). Ask only if the note is unclear, \
         and ask here, with options: the pane cannot answer.",
        note.id
    );
    out
}

/// What is put after [`content`] for an agent that works in another worktree than
/// `workdir`, where the note is.
#[must_use]
pub fn content_away(workdir: &Path) -> String {
    // The pane keeps the path it was started with, which is often `.`.
    let whole = std::fs::canonicalize(workdir).or_else(|_| std::path::absolute(workdir));
    format!(
        "\nThis is in {}, which is not the worktree you work in. Use absolute paths there. If you \
         cannot read or edit there, use reply(id, text) to say why, and leave the note open.\n",
        crate::mcp::shown(whole.as_deref().unwrap_or(workdir))
    )
}

/// Write the whole conversation into `sink`: the auth line, then one frame,
/// each its own line. This is the entire protocol, so it is what the gates
/// drive rather than a socket that only one platform can stand a server up for.
///
/// # Errors
///
/// `sink` refused a write.
pub fn write_to(
    sink: &mut impl Write,
    registration: &Registration,
    content: &str,
) -> io::Result<()> {
    writeln!(sink, "{}", auth_line(&registration.token))?;
    writeln!(sink, "{}", user_frame(&registration.session, content))?;
    sink.flush()
}

/// Open `registration`'s socket, say the two lines and close.
///
/// The connection is opened only once the message is ready and dropped as soon
/// as it is written, which is what the peer asks for: it closes a connection
/// that has not sent a complete line within thirty seconds.
///
/// # Errors
///
/// The socket cannot be opened, which is what a session that has ended looks
/// like, or the write fails.
pub fn post(registration: &Registration, content: &str) -> io::Result<()> {
    let mut socket = connect(&registration.socket)?;
    write_to(&mut socket, registration, content)
}

/// Whether `socket` names a Windows named pipe, which is the only thing that
/// transport may open.
///
/// `OpenOptions` opens an ordinary file just as willingly as a pipe, and would
/// write the frame over the first bytes of whatever a stale or hand-edited
/// registration happened to name, while the footer said it was sent. Unix gets
/// this for free, since `UnixStream::connect` refuses anything that is not a
/// socket. Checked before the open, so nothing else is ever opened at all.
#[must_use]
pub fn names_a_pipe(socket: &str) -> bool {
    let spelling = socket.replace('/', r"\").to_ascii_lowercase();
    let Some(rest) = spelling.strip_prefix(r"\\") else {
        return false;
    };
    // The host, then `pipe`, then a name. The pipe namespace is that second
    // component and nowhere else, so a file share with a folder called `pipe`
    // somewhere inside it stays an ordinary path.
    let mut segments = rest.split('\\');
    segments.next().is_some_and(|host| !host.is_empty())
        && segments.next() == Some("pipe")
        && segments.next().is_some_and(|name| !name.is_empty())
}

/// Open `socket` and close it again, writing nothing, to learn whether a
/// session is there. The peer closes a connection that sends no line.
///
/// # Errors
///
/// As the connect a post makes.
pub fn probe(socket: &str) -> io::Result<()> {
    connect(socket).map(drop)
}

/// Whether `socket` is there at all, without opening it. A killed session leaves
/// its unix socket behind.
#[cfg(unix)]
#[must_use]
pub fn is_bound(socket: &str) -> bool {
    std::fs::symlink_metadata(socket)
        .map_or_else(|why| why.kind() != io::ErrorKind::NotFound, |_| true)
}

/// Whether `socket` is there, which is while its session runs. Read from the list
/// of pipes and not by opening one: a pipe serves a few clients at a time, and
/// opening it would take a place from a message on its way.
#[cfg(windows)]
#[must_use]
pub fn is_bound(socket: &str) -> bool {
    let spelling = socket.replace('/', r"\").to_lowercase();
    let Some(name) = names_a_pipe(socket)
        .then(|| spelling.splitn(5, '\\').nth(4))
        .flatten()
    else {
        return false;
    };
    // What cannot be read says nothing of the socket, so it counts as there.
    std::fs::read_dir(r"\\.\pipe\").map_or(true, |mut pipes| {
        pipes.any(|pipe| {
            pipe.map_or(true, |pipe| {
                pipe.file_name().to_string_lossy().to_lowercase() == name
            })
        })
    })
}

/// Whether a session runs behind `socket`, for one nothing may ever be sent to.
/// A busy one does.
#[must_use]
pub fn is_live(socket: &str) -> bool {
    if cfg!(windows) {
        return is_bound(socket);
    }
    let gone = [io::ErrorKind::NotFound, io::ErrorKind::ConnectionRefused];
    !probe(socket).is_err_and(|why| gone.contains(&why.kind()))
}

/// A unix domain socket, which is what every platform but Windows binds.
#[cfg(unix)]
fn connect(socket: &str) -> io::Result<impl Write> {
    // The peer closes a connection that has not sent a complete line inside
    // thirty seconds, so this is well under anything a working one needs, and
    // it is what stops a peer that never reads from holding the thread.
    const WRITE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

    let stream = std::os::unix::net::UnixStream::connect(socket)?;
    stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
    Ok(stream)
}

/// A named pipe, which `CreateFile` opens, which is what `OpenOptions` calls.
/// That is the whole of the Windows transport, and why this needs no crate.
#[cfg(windows)]
fn connect(socket: &str) -> io::Result<impl Write> {
    if !names_a_pipe(socket) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{socket:?} is not a named pipe"),
        ));
    }
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(socket)
}

/// Post to every session registered against this worktree, through `send`, and
/// say what came of it.
///
/// `content` is a closure and is called only once a registration is in hand,
/// because building the message reads the file the note's neighbours come from
/// and most readers never install the hook: the common Enter must not spend a
/// whole-file read on a message nobody is listening for.
///
/// Each registration `to` names gets exactly one message: one session, or with
/// `None` every one registered here. A session named may work in another
/// worktree. One registered nowhere takes nothing, and the note is only in the
/// store.
///
/// A refusal is not a reason to forget a registration: `SessionEnd` clears it,
/// and dropping a live session over one busy socket would cost the reader the
/// rung entirely.
pub fn post_each(
    registry: &Registry,
    to: Option<&str>,
    content: impl FnOnce() -> String,
    mut send: impl FnMut(&Registration, &str) -> io::Result<()>,
) -> Posted {
    // A registry that cannot be read is not the same as an empty one: nothing
    // was sent and the reader should be told the note only got as far as the
    // store, which is what `Failed` says.
    let Ok(mut registered) = registry.list() else {
        return Posted::Failed;
    };
    if let Some(to) = to {
        registered.retain(|registration| registration.session == to);
        if registered.is_empty() {
            registered.extend(registry.away(to));
        }
    }
    if registered.is_empty() {
        return Posted::Unregistered;
    }
    let content = content();
    let mut busy = false;
    registered.retain(|registration| match send(registration, &content) {
        Ok(()) => true,
        Err(e) => {
            // As `mcp::sweep` tells a session that has gone from a busy one, and
            // a name no socket can have, which no session is behind.
            let gone = [
                io::ErrorKind::NotFound,
                io::ErrorKind::ConnectionRefused,
                io::ErrorKind::InvalidInput,
            ];
            busy |= !gone.contains(&e.kind());
            false
        }
    });
    if registered.is_empty() {
        return if busy { Posted::Busy } else { Posted::Failed };
    }
    Posted::Sent(registered.into_iter().map(|taker| taker.session).collect())
}

/// The lines the agent is shown around the note's own, read from the working
/// tree under `workdir`.
///
/// A removed line is nowhere in the working tree, so a note on the old side has
/// none, and the agent has its neighbours from `notes` over MCP instead.
#[must_use]
pub fn context_for(workdir: &Path, note: &Note) -> Vec<(u32, String)> {
    match note.side {
        Side::New => {
            let from = note.span().map_or(note.line, |(first, _)| first);
            crate::notes::around_span(workdir, &note.path, from, note.line)
        }
        Side::Old => Vec::new(),
    }
}

/// Post on a thread of its own, and hand the answer to `report`.
///
/// The slot is taken here rather than inside the thread, so a post refused for
/// want of one is refused without spawning anything, and it is given back when
/// the thread ends however it ends.
///
/// Nothing joins the thread: the pane must never wait on a socket, so a pane
/// that quits between Enter and the write takes it with it, and the note is in
/// the store either way.
///
/// Nothing on this thread may panic. A panic outside a picture's catch aborts,
/// so a panic here takes the pane with it and the slot is moot; every
/// value it touches comes off the disk and is decoded accordingly.
pub fn spawn(
    registry: Registry,
    to: Option<String>,
    message: impl FnOnce() -> String + Send + 'static,
    report: impl FnOnce(Posted) + Send + 'static,
) {
    let Some(permit) = permit() else {
        report(Posted::Busy);
        return;
    };
    std::thread::spawn(move || {
        let _permit = permit;
        report(post_all(&registry, to.as_deref(), message));
    });
}

/// [`post_each`] over the real transport.
pub fn post_all(registry: &Registry, to: Option<&str>, content: impl FnOnce() -> String) -> Posted {
    post_each(registry, to, content, post)
}
