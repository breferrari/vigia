//! Notes a reader pins to lines of the diff for the agent, and the store that
//! holds them between the two processes (spec §11.2 B21).
//!
//! Headless: nothing here draws, and nothing here decides which rows are on
//! screen. The pane hands [`resolve`] the rows it drew and [`run_of`] the entries
//! a path answers to; the store is one
//! directory per worktree under a root the shell resolves, one file per note,
//! and every write is a temp-and-rename so a reader lists whole files or none.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use notify::RecursiveMode;

use crate::error::{Error, Result};
use crate::filewatch::{FileWatch, Within, watch_in};
use crate::frame::Frame;
use crate::hunk::LineKind;
use crate::others::canonical;
use crate::session::{Lineage, SentFrom};
use crate::watch::{ENDS_WITH_FOLDER, roots_of};

/// The first line of every note file. A file whose first line differs was
/// written by a `vigia` this one does not know, and is skipped rather than
/// guessed at.
const VERSION_LINE: &str = "vigia note 1";

/// The extension of a note file. A write in flight carries `.tmp` and is
/// never listed.
const NOTE_EXT: &str = "note";

/// The extension of a note the reader has not sent. A version that does not know
/// it skips the file, so an agent still running one cannot see the note.
const HELD_EXT: &str = "held";

/// The extension of the file beside a sent note that names its agent. Not a
/// field of the note, which a version that does not know it would refuse whole.
const HOLDER_EXT: &str = "with";

/// The longest id the store accepts.
const ID_MAX: usize = 64;

/// How far from its stored number a line is looked for by its text, in rows on
/// its own side, before the note is judged to have lost it.
#[doc(hidden)]
pub const NEAR: u32 = 8;

/// One per process, so two writes in one process never share a temporary and
/// two ids minted in one microsecond differ.
static COUNTER: AtomicU32 = AtomicU32::new(0);

/// A temporary beside `stem` that no other process or thread can be writing.
/// Every record under the state root is written through this and
/// [`rename_into_place`], so the two are one rule rather than one per record.
pub(crate) fn temp_name(stem: &str) -> String {
    format!(
        "{stem}.{:x}-{:x}.tmp",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

/// How long a process waits for its turn at a store. A turn is a few small
/// files, and the pane takes one on its loop thread.
const TURN_WAIT: Duration = Duration::from_millis(100);

/// Move a written temporary onto its final name, taking the temporary with it
/// when it cannot: a failed write must leave nothing behind to be listed.
pub(crate) fn rename_into_place(tmp: &Path, done: &Path) -> io::Result<()> {
    fs::rename(tmp, done).inspect_err(|_| {
        let _ = fs::remove_file(tmp);
    })
}

/// Which side of the diff a line is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The index side: a removed line, numbered by the index.
    Old,
    /// The worktree side: an added or context line, numbered by the file.
    New,
}

impl Side {
    /// The side a line of `kind` is numbered on.
    #[must_use]
    pub fn of(kind: LineKind) -> Self {
        match kind {
            LineKind::Removed => Self::Old,
            LineKind::Added | LineKind::Context => Self::New,
        }
    }

    /// The word the file and the agent both read.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Old => "old",
            Self::New => "new",
        }
    }
}

/// Where a note stands on the ladder the agent climbs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Written by the reader and not yet listed by the agent.
    Open,
    /// Listed by the agent at least once.
    Seen,
    /// Resolved by the agent with a line of its own; the pane draws the
    /// departure and the server prunes the file.
    Resolved,
}

impl Status {
    /// The word the file, the pane and the agent all read.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Seen => "seen",
            Self::Resolved => "resolved",
        }
    }
}

/// One end of a note's range: a line by side, number and text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineRef {
    /// The side it was on when the note was written.
    pub side: Side,
    /// Its 1-based number on that side then.
    pub line: u32,
    /// Its text then, which re-finds it after the number moves.
    pub text: String,
}

/// One note, pinned to a line of the diff, or to a range in one hunk ending
/// at that line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    /// Unique across processes and restarts, and the file's name, so
    /// [`Store`] refuses one it could not name a file after.
    pub id: String,
    /// Repository-relative path of the file the line is in.
    pub path: String,
    /// Which side the line was on when the note was written.
    pub side: Side,
    /// The line's 1-based number on that side when the note was written.
    pub line: u32,
    /// The line's text when the note was written, which is what re-finds it
    /// after an edit above moves the number.
    pub text: String,
    /// The range's first line, where the note covers more than the line it
    /// hangs under. `None` is a range of one.
    pub first: Option<LineRef>,
    /// What the reader typed.
    pub body: String,
    /// Where it stands.
    pub status: Status,
    /// The agent's line: on a resolve, shown once as the note departs, and on
    /// a `reply`, which answers without resolving and leaves the note waiting
    /// on the reader.
    pub reply: Option<String>,
    /// When the reader pressed Enter, to the second.
    pub written: SystemTime,
}

impl Note {
    /// The stored numbers a label names, first and last, when both ends are on
    /// one side; a range across sides has no span of numbers to name.
    #[must_use]
    pub fn span(&self) -> Option<(u32, u32)> {
        self.first
            .as_ref()
            .filter(|first| first.side == self.side && first.line != self.line)
            .map(|first| (first.line, self.line))
    }

    /// The range its stored ends name: `6`, `3-6`, or `-5 +6` across sides,
    /// for a surface with no diff to read the lines between them from.
    #[must_use]
    pub fn label(&self) -> String {
        match &self.first {
            Some(first) if first.side != self.side => {
                let (old, new) = if first.side == Side::Old {
                    (first.line, self.line)
                } else {
                    (self.line, first.line)
                };
                format!("-{old} +{new}")
            }
            _ => match self.span() {
                Some((first, last)) => format!("{first}-{last}"),
                None => self.line.to_string(),
            },
        }
    }
}

/// Where a note's line is among the rows in hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// The stored number still carries the stored text.
    At(u32),
    /// The stored text was found at another number within [`NEAR`] rows,
    /// so an edit above or below moved the line.
    Moved(u32),
    /// The stored number is drawn with other text and the stored text is not
    /// nearby, which is what the line looks like after the agent edits it.
    Changed,
    /// Neither the number nor the text is among the rows.
    Gone,
}

impl Placement {
    /// How well the line was found, for choosing between two runs of one path:
    /// a file staged and then edited further is a diff in each, and the note
    /// belongs under one of them.
    #[must_use]
    pub(crate) fn rank(self) -> u8 {
        match self {
            Self::At(_) => 3,
            Self::Moved(_) => 2,
            Self::Changed => 1,
            Self::Gone => 0,
        }
    }
}

/// Where the line `note` was pinned to is among `rows`, each a `(number, text)`
/// on the note's side. Whether the file is in the diff at all is the caller's
/// knowledge, so an adrift note is not a placement.
#[must_use]
pub fn resolve(note: &Note, rows: &[(u32, &str)]) -> Placement {
    resolve_line(note.line, &note.text, rows)
}

/// Where a range's first line stands now, beside its last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct First {
    /// Its number on its own side now.
    pub line: u32,
    /// Whether its text moved under it, which draws the note changed.
    pub changed: bool,
}

/// A range's first line among `rows` on its own side, given where its `last`
/// line landed. `None` for a note on one line, and for a range whose last line
/// is gone or whose first line is: a range follows its last line, and one whose
/// first is gone shrinks to its last.
#[must_use]
pub fn first_of(note: &Note, rows: &[(u32, &str)], last: Placement) -> Option<First> {
    let first = note.first.as_ref()?;
    if last == Placement::Gone {
        return None;
    }
    match resolve_line(first.line, &first.text, rows) {
        Placement::At(line) | Placement::Moved(line) => Some(First {
            line,
            changed: false,
        }),
        Placement::Changed => Some(First {
            line: first.line,
            changed: true,
        }),
        Placement::Gone => None,
    }
}

fn resolve_line(line: u32, text: &str, rows: &[(u32, &str)]) -> Placement {
    let mut number_drawn = false;
    let mut nearest: Option<(u32, u32)> = None;
    for &(n, t) in rows {
        number_drawn |= n == line;
        if t != text {
            continue;
        }
        if n == line {
            return Placement::At(n);
        }
        let distance = n.abs_diff(line);
        // Nearest wins; on a tie the earlier line does, so a repeated line
        // resolves the same way whatever order the rows arrive in.
        let closer = nearest.is_none_or(|(d, at)| distance < d || (distance == d && n < at));
        if distance <= NEAR && closer {
            nearest = Some((distance, n));
        }
    }
    match nearest {
        Some((_, n)) => Placement::Moved(n),
        None if number_drawn => Placement::Changed,
        None => Placement::Gone,
    }
}

/// The entry of `indices` each of `notes` draws under: the one its line resolves
/// best in, the earliest index on a tie, which is the unstaged run since
/// [`crate::Frame::advance`] lays that one down first.
///
/// A file staged and then edited further is a diff in each run and a note
/// belongs under one of them, so the pane and the server choose here rather than
/// each keeping a ladder of its own. An entry whose diff the frame cannot read
/// is passed over rather than ending the caller, which may be reaching entries
/// its own walk never would; when none can be read the first is the answer.
///
/// # Panics
///
/// If `indices` is empty and `notes` is not. Every caller has found the path in
/// the changed set already, so an entry is what it holds.
#[must_use]
pub fn run_of(frame: &mut Frame, indices: &[usize], notes: &[&Note]) -> Vec<usize> {
    let mut best: Vec<Option<(u8, usize)>> = vec![None; notes.len()];
    for &index in indices {
        let Ok((_, diff)) = frame.diff(index) else {
            continue;
        };
        let mut on_new: Option<Vec<(u32, &str)>> = None;
        let mut on_old: Option<Vec<(u32, &str)>> = None;
        for (held, note) in best.iter_mut().zip(notes) {
            let rows = match note.side {
                Side::New => on_new.get_or_insert_with(|| diff.rows_on(Side::New)),
                Side::Old => on_old.get_or_insert_with(|| diff.rows_on(Side::Old)),
            };
            let rank = resolve(note, rows).rank();
            // The first entry that reads is the answer until one strictly beats
            // it, so an unreadable entry never takes a note off a readable one.
            if held.is_none_or(|(held, _)| rank > held) {
                *held = Some((rank, index));
            }
        }
    }
    best.into_iter()
        .map(|held| held.map_or(indices[0], |(_, index)| index))
        .collect()
}

/// The store key of `workdir`: forty hex characters of the SHA-1 of its
/// canonical path, so every process that resolves the same worktree lands on
/// one directory whatever spelling it started from.
///
/// # Errors
///
/// The path cannot be canonicalised, which means it does not exist.
#[doc(hidden)]
pub fn key(workdir: &Path) -> Result<String> {
    let canonical = fs::canonicalize(workdir).map_err(|source| Error::Canonicalise {
        path: workdir.to_owned(),
        source,
    })?;
    // The only failure is a detected collision attack in the bytes hashed,
    // which are a path this process resolved; it is reported as the store
    // failing at that path because the store is what cannot be opened.
    crate::git::sha1_hex(&os_bytes(canonical.as_os_str()))
        .map_err(|why| Error::store(workdir, io::Error::other(why)))
}

/// The bytes of a path as the platform holds them, so two paths that differ
/// only where UTF-8 cannot represent them still hash apart.
#[cfg(unix)]
fn os_bytes(path: &std::ffi::OsStr) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt as _;
    path.as_bytes().to_vec()
}

#[cfg(windows)]
fn os_bytes(path: &std::ffi::OsStr) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt as _;
    path.encode_wide().flat_map(u16::to_le_bytes).collect()
}

/// Whether `id` can be a file name inside the store and nothing else:
/// lowercase ASCII letters, digits and dashes, so a filesystem that folds case
/// cannot give one file two names; and not a Windows device name, which is a
/// device whatever extension follows it, refused on every platform so the
/// store stays one rule.
///
/// Public under [`names_a_record`] because a caller holding a name from outside
/// this crate, a hook's session id among them, has to be able to ask before it
/// attempts a write it cannot finish and has to report.
pub(crate) fn is_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= ID_MAX
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !is_device(id)
}

/// Whether the store and the registry can name a file after `id`, for a caller
/// that has to decide whether there is anything it can do before it tries.
#[must_use]
pub fn names_a_record(id: &str) -> bool {
    is_id(id)
}

fn is_device(id: &str) -> bool {
    let upper = id.to_ascii_uppercase();
    matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && matches!(upper.as_bytes()[3], b'1'..=b'9'))
}

/// The notes of one worktree, on disk.
#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
    /// The worktree, canonical. `None` where only its key is known.
    workdir: Option<PathBuf>,
    /// [`TURN_WAIT`], but for a test.
    wait: Duration,
    /// The last wait for a turn ran out. Shared by every clone.
    stuck: Arc<AtomicBool>,
    /// A watch found the state root or this store. Shared by every clone.
    seen: Arc<AtomicBool>,
}

/// An armed watch over a store's files, alive for as long as it is held.
pub struct StoreWatch {
    watch: FileWatch,
    /// The folder it listens in, and the store's.
    on: PathBuf,
    dir: PathBuf,
}

impl StoreWatch {
    /// Whether it no longer hears the store: a folder it needs went, or one
    /// nearer the store was made. The caller arms again, and then reads the store.
    #[must_use]
    pub fn stale(&self) -> bool {
        self.watch.lost() || nearest(&self.dir).as_ref() != Some(&self.on)
    }
}

/// How often a watch is tried on a folder that goes as it arms.
const ARM_TRIES: u32 = 3;

/// The folders a store at `dir` can be heard from: its own, the state root above
/// it, and the one above that. No higher, since on macOS a watch on a home folder
/// is a stream over all of it.
fn hearing(dir: &Path) -> impl Iterator<Item = &Path> {
    dir.ancestors().take(3)
}

/// The first of [`hearing`] that is there.
fn nearest(dir: &Path) -> Option<PathBuf> {
    let found = hearing(dir).find(|folder| folder.is_dir());
    found.map(Path::to_path_buf)
}

/// Every way an event can name `path`, which need not exist if its parent does:
/// on macOS an event carries the resolved path.
fn spellings(path: &Path) -> Vec<PathBuf> {
    let mut all = roots_of(path);
    let resolved = canonical(path);
    if !all.contains(&resolved) {
        all.push(resolved);
    }
    all
}

/// Whether an event at `path` is about the store at `dir`: the directory
/// itself appearing, or a note file inside it. A temporary in flight is not,
/// so one write is one event rather than two, and an agent's file is
/// neither: the note it names is written or moved right after it.
fn concerns(dir: &Path, path: &Path, exts: &[&str]) -> bool {
    path == dir
        || (path.starts_with(dir)
            && path
                .extension()
                .is_some_and(|ext| exts.iter().any(|it| ext == *it)))
}

/// The agent a note was sent to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holder {
    /// Its session id.
    pub session: String,
    /// What the pane called it, kept for when the session is gone.
    pub name: String,
}

/// What became of an agent's change to a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Changed {
    /// Written: the note as it now is.
    Done(Box<Note>),
    /// The reader sent it to this agent instead, and nothing was written.
    Elsewhere(Holder),
    /// There is no such note to change.
    Gone,
}

/// What a listing found: every note that read whole, and every file that did
/// not, with why.
#[derive(Debug, Default)]
pub struct Listing {
    /// The sent notes, oldest first, then by id.
    pub notes: Vec<Note>,
    /// The notes the reader has not sent, in the same order. No agent may be
    /// shown one, or told how many there are.
    pub held: Vec<Note>,
    /// The agent each sent note is with, by note id. One with none is for any
    /// agent in the worktree.
    pub holders: HashMap<String, Holder>,
    /// The sent notes whose agent could not be read, by id. Only the reader is
    /// shown one.
    pub unplaced: HashSet<String>,
    /// Files skipped, each with the reason, so the pane can say so once and
    /// the server can report them beside the rest.
    pub skipped: Vec<(PathBuf, String)>,
}

impl Store {
    /// The store for `workdir` under the state `root`. Creates nothing: the
    /// directory appears on the first [`Store::put`].
    ///
    /// # Errors
    ///
    /// `workdir` cannot be canonicalised.
    pub fn open(root: &Path, workdir: &Path) -> Result<Self> {
        let mut store = Self::keyed(root, &key(workdir)?);
        store.workdir = fs::canonicalize(workdir).ok();
        Ok(store)
    }

    /// The store named `key`, whose worktree may be gone.
    pub(crate) fn keyed(root: &Path, key: &str) -> Self {
        Self {
            dir: root.join(key),
            workdir: None,
            wait: TURN_WAIT,
            stuck: Arc::default(),
            seen: Arc::default(),
        }
    }

    /// Where the files are, whether or not it exists yet.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// An id no other process or restart produces: microseconds, the process
    /// and a counter, all in hex.
    #[must_use]
    pub fn new_id() -> String {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or(Duration::ZERO);
        format!(
            "{:x}-{:x}-{:x}",
            now.as_micros(),
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        )
    }

    /// Write `note` whole, creating the directory on the first call. A reader
    /// listing meanwhile sees the previous file or this one, never a part.
    ///
    /// # Errors
    ///
    /// The id is not one the store can name a file after; the directory cannot
    /// be created; the file cannot be written or moved into place, in which
    /// case the temporary is removed on the way out.
    pub fn put(&self, note: &Note) -> Result<()> {
        self.path_of(&note.id)?;
        self.make()?;
        let _turn = self.turn(true);
        self.write(note, false).map(|_| ())
    }

    /// Write `note` over the file it already has, and only while that file is
    /// still there, so a note the reader withdrew between the read and this
    /// write is not brought back; `false` says it was gone.
    ///
    /// # Errors
    ///
    /// As [`Store::put`].
    pub fn rewrite(&self, note: &Note) -> Result<bool> {
        let _turn = self.turn(true);
        let written = self.write(note, true)?;
        if written {
            self.ring(self.holder(&note.id));
        }
        Ok(written)
    }

    fn make(&self) -> Result<()> {
        fs::create_dir_all(&self.dir).map_err(|source| Error::store(&self.dir, source))
    }

    /// This process's turn at the store, until the value is dropped. Every change
    /// and every listing takes one, because most move more than one file. A lock
    /// is on the open file, so taking a second while holding one waits for
    /// itself. Only a change passes `create`: a listing writes nothing.
    ///
    /// `None` goes ahead without: there is no store or no lock file yet, the file
    /// system has no locks, or another process kept its turn past the wait. After
    /// that the lock is only tried, until it is found free.
    fn turn(&self, create: bool) -> Option<fs::File> {
        if !self.dir.is_dir() {
            return None;
        }
        let path = self.dir.with_extension("lock");
        let file = if create {
            fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(path)
        } else {
            fs::File::open(path)
        }
        .ok()?;
        let until = Instant::now() + self.wait;
        loop {
            match file.try_lock() {
                Ok(()) => {
                    self.stuck.store(false, Ordering::Relaxed);
                    return Some(file);
                }
                Err(fs::TryLockError::WouldBlock) if self.stuck.load(Ordering::Relaxed) => {
                    return None;
                }
                Err(fs::TryLockError::WouldBlock) if Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(fs::TryLockError::WouldBlock) => {
                    self.stuck.store(true, Ordering::Relaxed);
                    return None;
                }
                Err(fs::TryLockError::Error(_)) => return None,
            }
        }
    }

    /// Change the note `id` for the agent `session`, as it is now rather than as
    /// the agent last read it, and only while it is that agent's to answer.
    ///
    /// # Errors
    ///
    /// The note or its agent cannot be read, or the note cannot be written.
    pub fn change_as(
        &self,
        id: &str,
        session: &str,
        change: impl FnOnce(&mut Note),
    ) -> Result<Changed> {
        let _turn = self.turn(true);
        let Some(mut note) = self.get(id)? else {
            return Ok(Changed::Gone);
        };
        if let Some(holder) = self.holder(id)?
            && holder.session != session
        {
            return Ok(Changed::Elsewhere(holder));
        }
        change(&mut note);
        Ok(if self.write(&note, true)? {
            Changed::Done(Box::new(note))
        } else {
            Changed::Gone
        })
    }

    /// Give `to` the unread note `id`, seen from now on, and return it. `None` when
    /// it is not `to`'s to read or was read already, so of several calls at once
    /// one gets it. A note that was with nobody is with `to` afterwards.
    ///
    /// # Errors
    ///
    /// The note or its agent cannot be read, or one of them cannot be written.
    pub fn claim(&self, id: &str, to: &Holder) -> Result<Option<Note>> {
        let Some(_turn) = self.turn(true) else {
            return Ok(None);
        };
        let note = self.get(id)?.filter(|note| note.status == Status::Open);
        let Some(mut note) = note else {
            return Ok(None);
        };
        match self.holder(id)? {
            Some(holder) if holder.session != to.session => return Ok(None),
            Some(_) => {}
            None => {
                self.sent_from(to)?;
                let done = self.path_of(id)?;
                let path = done.with_extension(HOLDER_EXT);
                self.replace(id, &path, &encode_holder(to), || self.is_sent(&done))?;
            }
        }
        note.status = Status::Seen;
        Ok(self.write(&note, true)?.then_some(note))
    }

    fn write(&self, note: &Note, only_present: bool) -> Result<bool> {
        let done = self.path_of(&note.id)?;
        self.replace(&note.id, &done, &encode(note), || {
            !only_present || self.is_sent(&done)
        })
    }

    /// Whether the note file `done` is a sent note: one held beside it is the
    /// reader's again, whatever a cut-off write left here.
    fn is_sent(&self, done: &Path) -> bool {
        done.is_file() && !done.with_extension(HELD_EXT).is_file()
    }

    /// Delete the note `id`. A note already gone is not an error: two panes on
    /// one worktree may both withdraw it.
    ///
    /// # Errors
    ///
    /// The id is not one the store names files after, or the file exists and
    /// cannot be removed.
    pub fn remove(&self, id: &str) -> Result<()> {
        let _turn = self.turn(false);
        self.remove_in_turn(id)
    }

    /// [`Store::remove`] for each of `ids` in one turn, with what each came to.
    pub fn remove_all(&self, ids: &[String]) -> Vec<Result<()>> {
        let _turn = self.turn(false);
        ids.iter().map(|id| self.remove_in_turn(id)).collect()
    }

    fn remove_in_turn(&self, id: &str) -> Result<()> {
        let holder = self.holder(id);
        self.delete(id, NOTE_EXT)?;
        self.delete(id, HELD_EXT)?;
        self.delete(id, HOLDER_EXT)?;
        self.ring(holder);
        Ok(())
    }

    /// Tell the agent a note is or was with that the reader changed it. It may
    /// work in another worktree, where it does not watch this store. Only an
    /// announcement: its next listing is right without it.
    fn ring(&self, holder: Result<Option<Holder>>) {
        if let (Some(root), Ok(Some(holder))) = (self.dir.parent(), holder)
            && let Ok(sent) = SentFrom::open(root, &holder.session)
        {
            let _ = sent.ring();
        }
    }

    fn delete(&self, id: &str, ext: &str) -> Result<()> {
        let path = self.path_of(id)?.with_extension(ext);
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(source) => Err(Error::store(&path, source)),
        }
    }

    /// Keep `note` unsent, where no agent can see it. One already sent is taken
    /// back from its agent.
    ///
    /// # Errors
    ///
    /// As [`Store::put`].
    pub fn hold(&self, note: &Note) -> Result<()> {
        self.path_of(&note.id)?;
        self.make()?;
        let _turn = self.turn(true);
        let holder = self.holder(&note.id);
        self.write_held(note, false)?;
        self.delete(&note.id, NOTE_EXT)?;
        self.delete(&note.id, HOLDER_EXT)?;
        self.ring(holder);
        Ok(())
    }

    /// Write `note` over the held one of its id, or say `false` when that one was
    /// sent or withdrawn meanwhile.
    ///
    /// # Errors
    ///
    /// As [`Store::put`].
    pub fn rewrite_held(&self, note: &Note) -> Result<bool> {
        let _turn = self.turn(true);
        self.write_held(note, true)
    }

    fn write_held(&self, note: &Note, only_present: bool) -> Result<bool> {
        let held = self.path_of(&note.id)?.with_extension(HELD_EXT);
        let note = Note {
            status: Status::Open,
            reply: None,
            ..note.clone()
        };
        self.replace(&note.id, &held, &encode(&note), || {
            !only_present || held.is_file()
        })
    }

    /// Send the note `id` to `holder`, or with `None` to any agent in the
    /// worktree. A held note becomes visible, and a sent one leaves the agent it
    /// is with, unread and unanswered again. The note as the store now has it, or
    /// `None` when there is none to send.
    ///
    /// # Errors
    ///
    /// The note cannot be read, or a file cannot be written or moved into place.
    /// It is then held, or where it was if taking it back is what failed.
    pub fn send(&self, id: &str, holder: Option<&Holder>) -> Result<Option<Note>> {
        let _turn = self.turn(true);
        self.send_in_turn(id, holder)
    }

    /// [`Store::send`] for each of `ids` in one turn, with what each came to, so
    /// no agent lists half of them. One sent before goes only where `may` says so
    /// of the note and its agent as they are now.
    pub fn send_all(
        &self,
        ids: &[String],
        holder: Option<&Holder>,
        may: impl Fn(&Note, Option<&Holder>) -> bool,
    ) -> Vec<Result<Option<Note>>> {
        let _turn = self.turn(true);
        let send = |id: &String| {
            if self.held(id)?.is_none()
                && let Some(note) = self.get(id)?
                // One whose agent cannot be read is repaired by a send.
                && !may(&note, self.holder(id).ok().flatten().as_ref())
            {
                return Ok(None);
            }
            self.send_in_turn(id, holder)
        };
        ids.iter().map(send).collect()
    }

    /// Give `to` the notes no agent has read and whose agent is not in `present`.
    /// Nothing without a turn: the reader may be sending one of them elsewhere.
    ///
    /// # Errors
    ///
    /// The notes cannot be read, or an agent cannot be written.
    pub fn take_ended(&self, to: &Holder, present: &HashSet<String>) -> Result<()> {
        let Some(_turn) = self.turn(true) else {
            return Ok(());
        };
        for id in self.left_by_ended(&self.list_in_turn()?, present) {
            self.sent_from(to)?;
            self.take_left(&id, to, present)?;
        }
        self.ring(Ok(Some(to.clone())));
        Ok(())
    }

    /// Give `to` the note `id`, or say `false` when it is no longer one of
    /// [`Store::left_by_ended`]: a pane that could not wait for its turn sends
    /// without one.
    fn take_left(&self, id: &str, to: &Holder, present: &HashSet<String>) -> Result<bool> {
        let path = self.path_of(id)?.with_extension(HOLDER_EXT);
        let left = || {
            let now = self.list_in_turn();
            now.is_ok_and(|now| {
                let left = self.left_by_ended(&now, present);
                left.iter().any(|it| it == id)
            })
        };
        self.replace(id, &path, &encode_holder(to), left)
    }

    /// The notes of `listing` that [`Store::take_ended`] would take.
    #[must_use]
    pub fn left_by_ended(&self, listing: &Listing, present: &HashSet<String>) -> Vec<String> {
        let Some(lineage) = self.dir.parent().map(Lineage::open) else {
            return Vec::new();
        };
        let left = |note: &&Note| {
            let holder = listing.holders.get(&note.id);
            note.status == Status::Open
                && holder.is_some_and(|it| {
                    !present.contains(&it.session) && lineage.is_last(&it.session)
                })
        };
        let left = listing.notes.iter().filter(left);
        left.map(|note| note.id.clone()).collect()
    }

    fn send_in_turn(&self, id: &str, holder: Option<&Holder>) -> Result<Option<Note>> {
        let done = self.path_of(id)?;
        let held = done.with_extension(HELD_EXT);
        if !held.is_file() {
            let found = self.get(id)?;
            if found.is_none_or(|note| note.status == Status::Resolved) {
                return Ok(None);
            }
            // Taken back first: cut off from here on, it is the reader's again
            // and no agent has half of it.
            if !moved(&done, &held)? {
                return Ok(None);
            }
        }
        let Some(mut note) = self.held(id)? else {
            return Ok(None);
        };
        if note.status == Status::Resolved {
            // Resolved between the two reads, and that stands.
            moved(&held, &done)?;
            return Ok(None);
        }
        if note.status != Status::Open || note.reply.is_some() {
            note.status = Status::Open;
            note.reply = None;
            if !self.write_held(&note, true)? {
                return Ok(None);
            }
        }
        if let Some(holder) = holder {
            self.sent_from(holder)?;
        }
        let before = self.holder(id);
        // Named before it is visible, so no other agent sees it in between.
        match holder {
            Some(holder) => {
                let path = done.with_extension(HOLDER_EXT);
                self.replace(id, &path, &encode_holder(holder), || true)?;
            }
            None => self.delete(id, HOLDER_EXT)?,
        }
        if !moved(&held, &done)? {
            return Ok(None);
        }
        self.ring(before);
        self.ring(Ok(holder.cloned()));
        Ok(Some(note))
    }

    /// Record that `holder` is being sent a note from here, so it finds the note
    /// from whichever worktree it works in by then.
    fn sent_from(&self, holder: &Holder) -> Result<()> {
        let (Some(root), Some(workdir)) = (self.dir.parent(), &self.workdir) else {
            return Ok(());
        };
        SentFrom::open(root, &holder.session)?.add(workdir)
    }

    /// The note `id` while it is held, or `None` when it is not.
    ///
    /// # Errors
    ///
    /// As [`Store::get`].
    pub fn held(&self, id: &str) -> Result<Option<Note>> {
        match self.path_of(id) {
            Ok(path) => read_note(&path.with_extension(HELD_EXT), id),
            Err(_) => Ok(None),
        }
    }

    /// The agent the note `id` is with, or `None` when any agent may have it: the
    /// one it was sent to, or what that one goes on as after a `/clear`.
    ///
    /// # Errors
    ///
    /// The file exists and cannot be read or does not parse, so the note may be
    /// another agent's.
    pub fn holder(&self, id: &str) -> Result<Option<Holder>> {
        Ok(self.sent_to_as_written(id)?.map(|it| self.as_now(it)))
    }

    /// The agent the note `id` was sent to, whatever it goes on as since.
    fn sent_to_as_written(&self, id: &str) -> Result<Option<Holder>> {
        let Ok(path) = self.path_of(id) else {
            return Ok(None);
        };
        let path = path.with_extension(HOLDER_EXT);
        match fs::read(&path) {
            Ok(bytes) => decode_holder(&bytes).map(Some).ok_or_else(|| {
                let why = io::Error::new(
                    io::ErrorKind::InvalidData,
                    "does not name an agent this version reads",
                );
                Error::store(&path, why)
            }),
            Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(source) => Err(Error::store(&path, source)),
        }
    }

    fn as_now(&self, holder: Holder) -> Holder {
        match self.dir.parent() {
            Some(root) => Holder {
                session: Lineage::open(root).now(&holder.session),
                ..holder
            },
            None => holder,
        }
    }

    /// Write `text` to `done` through a temporary, or say `false` when `wanted`
    /// no longer holds.
    fn replace(
        &self,
        id: &str,
        done: &Path,
        text: &str,
        wanted: impl Fn() -> bool,
    ) -> Result<bool> {
        if !wanted() {
            return Ok(false);
        }
        self.make()?;
        let tmp = self.dir.join(temp_name(id));
        fs::write(&tmp, text).map_err(|source| Error::store(&tmp, source))?;
        if !wanted() {
            let _ = fs::remove_file(&tmp);
            return Ok(false);
        }
        rename_into_place(&tmp, done).map_err(|source| Error::store(done, source))?;
        Ok(true)
    }

    /// The note `id`, or `None` when the store holds none: the file is not
    /// there, or the id is one the store would never name a file after.
    ///
    /// # Errors
    ///
    /// The file exists and cannot be read, or reads as something other than a
    /// note of this version.
    pub fn get(&self, id: &str) -> Result<Option<Note>> {
        match self.path_of(id) {
            Ok(path) if !path.with_extension(HELD_EXT).is_file() => read_note(&path, id),
            _ => Ok(None),
        }
    }

    /// Every note in the store. A store that does not exist yet lists nothing.
    ///
    /// # Errors
    ///
    /// The directory exists and cannot be read.
    pub fn list(&self) -> Result<Listing> {
        let _turn = self.turn(false);
        self.list_in_turn()
    }

    /// Run `then` in one turn with finding that no note here was sent to
    /// `session`, so none is in between. Not run where that cannot be told. What
    /// it goes on as is left out: a `/clear` can change that during the reading.
    pub(crate) fn when_none_sent_to(
        &self,
        session: &str,
        then: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let _turn = self.turn(true);
        let none = self.list_in_turn().is_ok_and(|listing| {
            let mut notes = listing.notes.iter();
            listing.skipped.is_empty()
                && notes.all(|note| match self.sent_to_as_written(&note.id) {
                    Ok(holder) => holder.is_none_or(|it| it.session != session),
                    Err(_) => false,
                })
        });
        if none { then() } else { Ok(()) }
    }

    fn list_in_turn(&self) -> Result<Listing> {
        let mut listing = Listing::default();
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(listing),
            Err(source) => return Err(Error::store(&self.dir, source)),
        };
        for entry in entries {
            let entry = entry.map_err(|source| Error::store(&self.dir, source))?;
            let name = entry.file_name();
            let file = Path::new(&name);
            let ext = file.extension().and_then(|ext| ext.to_str());
            let held = ext == Some(HELD_EXT);
            if !held && ext != Some(NOTE_EXT) {
                continue;
            }
            let path = entry.path();
            // A name the store would not write is not read either: on Windows a
            // device name opens the device.
            let Some(stem) = file
                .file_stem()
                .and_then(|stem| stem.to_str())
                .filter(|stem| is_id(stem))
            else {
                listing
                    .skipped
                    .push((path, "is not named by a note id".to_owned()));
                continue;
            };
            // The type of the entry itself, which does not follow a link: this
            // reads whole files into memory, and a note is only ever written
            // here as one.
            if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
                listing
                    .skipped
                    .push((path, "is not a file this store wrote".to_owned()));
                continue;
            }
            match fs::read(&path) {
                Ok(bytes) => match decode(&bytes) {
                    Ok(note) if note.id == stem && held => listing.held.push(note),
                    Ok(note) if note.id == stem => listing.notes.push(note),
                    Ok(note) => {
                        let why = format!("names itself {:?}, which is not its file name", note.id);
                        listing.skipped.push((path, why));
                    }
                    Err(why) => listing.skipped.push((path, why)),
                },
                // Withdrawn between the directory read and the file read.
                Err(source) if source.kind() == io::ErrorKind::NotFound => {}
                Err(source) => listing.skipped.push((path, source.to_string())),
            }
        }
        // Cut off between its two files, a note is held: the reader's latest word.
        let Listing {
            notes,
            held,
            holders,
            unplaced,
            skipped,
        } = &mut listing;
        notes.retain(|note| {
            let path = self.dir.join(format!("{}.{NOTE_EXT}", note.id));
            if !self.is_sent(&path) {
                return false;
            }
            match self.holder(&note.id) {
                Ok(Some(holder)) => {
                    holders.insert(note.id.clone(), holder);
                    true
                }
                Ok(None) => true,
                Err(e) => {
                    skipped.push((path.with_extension(HOLDER_EXT), e.to_string()));
                    unplaced.insert(note.id.clone());
                    true
                }
            }
        });
        for list in [&mut *notes, held] {
            list.sort_by(|a, b| a.written.cmp(&b.written).then_with(|| a.id.cmp(&b.id)));
        }
        Ok(listing)
    }

    /// Call `changed` from the platform's watch thread whenever a note file
    /// under this store is written, moved in or removed, or the store's own
    /// directory appears or goes. The watch arms on the directory when it exists,
    /// else on the state root above it, else on the folder above that, on macOS
    /// only once this handle has seen one of the two. With none to arm on it is
    /// `Ok(None)`: the caller asks again once something has written. A directory
    /// that does not exist cannot be watched, and creating one for the watch
    /// would give a reader who never writes a note a directory per project. Once
    /// [`StoreWatch::stale`], the caller arms another.
    ///
    /// # Errors
    ///
    /// The platform's watcher cannot be created or cannot watch the directory.
    pub fn watch(&self, changed: impl Fn() + Send + 'static) -> Result<Option<StoreWatch>> {
        self.arm(&[NOTE_EXT, HELD_EXT], changed)
    }

    /// [`Store::watch`] for an agent, which a held note never wakes.
    ///
    /// # Errors
    ///
    /// As [`Store::watch`].
    pub fn watch_sent(&self, changed: impl Fn() + Send + 'static) -> Result<Option<StoreWatch>> {
        self.arm(&[NOTE_EXT], changed)
    }

    fn arm(
        &self,
        exts: &'static [&'static str],
        changed: impl Fn() + Send + 'static,
    ) -> Result<Option<StoreWatch>> {
        let changed = Arc::new(Mutex::new(changed));
        let mut tries = 0;
        loop {
            let Some(on) = nearest(&self.dir) else {
                return Ok(None);
            };
            if hearing(&self.dir).nth(2) != Some(on.as_path()) {
                self.seen.store(true, Ordering::Relaxed);
            } else if !ENDS_WITH_FOLDER && !self.seen.load(Ordering::Relaxed) {
                // On macOS every write of another program below that folder wakes
                // the watch's thread, for a state root that may never be made.
                return Ok(None);
            }
            tries += 1;
            let woken = Arc::clone(&changed);
            let armed = self.arm_on(&on, exts, move || {
                (woken.lock().unwrap_or_else(PoisonError::into_inner))();
            });
            match armed {
                Ok(watch) => {
                    let dir = self.dir.clone();
                    return Ok(Some(StoreWatch { watch, on, dir }));
                }
                // It can have gone, and come back, as it was armed on.
                Err(_) if tries < ARM_TRIES => {}
                // There is no store yet, so nothing is lost by not waiting for one.
                Err(_) if hearing(&self.dir).nth(2) == Some(on.as_path()) => {
                    return Ok(None);
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Watch for this store from `on`, one of the folders [`nearest`] finds.
    fn arm_on(
        &self,
        on: &Path,
        exts: &'static [&'static str],
        changed: impl Fn() + Send + 'static,
    ) -> Result<FileWatch> {
        let own = on == self.dir;
        let from_root = self.dir.parent() == Some(on);
        let known = if own || from_root {
            spellings(&self.dir)
        } else {
            self.dir.parent().map(spellings).unwrap_or_default()
        };
        // From above, Windows tells each write in the folder as a change to it.
        let ours = move |path: &Path| {
            known
                .iter()
                .any(|it| concerns(it, path, exts) && !(own && path == it))
        };
        let mode = if from_root {
            RecursiveMode::Recursive
        } else {
            RecursiveMode::NonRecursive
        };
        let above: Vec<PathBuf> = if ENDS_WITH_FOLDER {
            let higher = hearing(&self.dir).skip_while(|it| *it != on);
            higher.skip(1).map(Path::to_path_buf).collect()
        } else {
            Vec::new()
        };
        let watched = above.iter().map(PathBuf::as_path).chain([on]);
        let watched = watched.flat_map(spellings).collect();
        let within = Within {
            above: &above,
            folders: &[on.to_path_buf()],
            mode,
        };
        watch_in(&within, watched, ours, changed)
    }

    /// The file of `id`, or the error a caller can show when `id` could name
    /// something outside the store.
    fn path_of(&self, id: &str) -> Result<PathBuf> {
        if !is_id(id) {
            let why = io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{id:?} is not a note id"),
            );
            return Err(Error::store(&self.dir, why));
        }
        Ok(self.dir.join(format!("{id}.{NOTE_EXT}")))
    }
}

impl Listing {
    /// What the agent `session` may be shown: the notes sent to it and those sent
    /// to any agent.
    #[must_use]
    pub fn of_session(mut self, session: &str) -> Self {
        self.held.clear();
        self.skipped
            .retain(|(path, _)| path.extension().is_none_or(|ext| ext != HELD_EXT));
        self.notes.retain(|note| {
            !self.unplaced.contains(&note.id)
                && self
                    .holders
                    .get(&note.id)
                    .is_none_or(|holder| holder.session == session)
        });
        self
    }

    /// What the agent `session` may be shown from another worktree than its own:
    /// only the notes sent to it.
    #[must_use]
    pub fn sent_to(self, session: &str) -> Self {
        let mut listing = self.of_session(session);
        listing
            .notes
            .retain(|note| listing.holders.contains_key(&note.id));
        listing
    }
}

/// Move one of the store's files, or say `false` when it is gone.
fn moved(from: &Path, to: &Path) -> Result<bool> {
    match fs::rename(from, to) {
        Ok(()) => Ok(true),
        Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(source) => Err(Error::store(from, source)),
    }
}

/// The note `id` in the file `path`, or `None` when there is no file.
fn read_note(path: &Path, id: &str) -> Result<Option<Note>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(Error::store(path, source)),
    };
    decode(&bytes)
        .ok()
        .filter(|note| note.id == id)
        .map(Some)
        .ok_or_else(|| {
            let why = io::Error::new(
                io::ErrorKind::InvalidData,
                "is not a note this version reads",
            );
            Error::store(path, why)
        })
}

/// The first line of every holder file.
const HOLDER_LINE: &str = "vigia holder 1";

fn encode_holder(holder: &Holder) -> String {
    let Holder { session, name } = holder;
    format!(
        "{HOLDER_LINE}\nsession {}\n{session}\nname {}\n{name}\n",
        session.len(),
        name.len()
    )
}

/// Anything after the two fields is a later version's, and is passed over.
fn decode_holder(bytes: &[u8]) -> Option<Holder> {
    let mut cursor = Cursor::over(bytes);
    if cursor.line().ok()? != HOLDER_LINE {
        return None;
    }
    Some(Holder {
        session: cursor.block("session").ok()?,
        name: cursor.block("name").ok()?,
    })
}

/// The file: a version line, one `key: value` line per field that cannot hold
/// a newline, then every free-text field announced with its byte length, so
/// no path or line of code can forge a header and a file cut short announces
/// more bytes than follow.
fn encode(note: &Note) -> String {
    let secs = note
        .written
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs();
    let mut out = String::new();
    // Writing to a String cannot fail, so the results are discarded.
    let _ = writeln!(out, "{VERSION_LINE}");
    let _ = writeln!(out, "id: {}", note.id);
    let _ = writeln!(out, "side: {}", note.side.name());
    let _ = writeln!(out, "line: {}", note.line);
    // Only a range writes these, so a note on one line reads in a version
    // that knows nothing of ranges.
    if let Some(first) = &note.first {
        let _ = writeln!(out, "first-side: {}", first.side.name());
        let _ = writeln!(out, "first-line: {}", first.line);
    }
    let _ = writeln!(out, "status: {}", note.status.name());
    let _ = writeln!(out, "written: {secs}");
    let mut block = |name: &str, text: &str| {
        let _ = writeln!(out, "{name} {}", text.len());
        out.push_str(text);
        out.push('\n');
    };
    block("path", &note.path);
    block("text", &note.text);
    if let Some(first) = &note.first {
        block("first-text", &first.text);
    }
    block("body", &note.body);
    if let Some(reply) = &note.reply {
        block("reply", reply);
    }
    out
}

/// Parse one file, or say in a sentence why it cannot be trusted. Nothing in
/// a file, however large a number it names, may panic: a corrupt note costs
/// that note and never the process.
fn decode(bytes: &[u8]) -> std::result::Result<Note, String> {
    let mut cursor = Cursor { bytes, at: 0 };
    let version = cursor.line()?;
    if version != VERSION_LINE {
        return Err(format!(
            "written as {version:?}, which this version does not read"
        ));
    }
    let mut id = None;
    let mut side = None;
    let mut line = None;
    let mut first_side = None;
    let mut first_line = None;
    let mut status = None;
    let mut written = None;
    loop {
        if cursor.starts_with("path ") {
            break;
        }
        let header = cursor.line()?;
        let (name, value) = header
            .split_once(": ")
            .ok_or_else(|| format!("header line {header:?} is not a field"))?;
        let twice = |taken: bool| {
            if taken {
                Err(format!("the {name} field appears twice"))
            } else {
                Ok(())
            }
        };
        match name {
            "id" if is_id(value) => {
                twice(id.is_some())?;
                id = Some(value.to_owned());
            }
            "id" => return Err(format!("id {value:?} is not a note id")),
            "side" => {
                twice(side.is_some())?;
                side = Some(side_of(value)?);
            }
            "first-side" => {
                twice(first_side.is_some())?;
                first_side = Some(side_of(value)?);
            }
            "first-line" => {
                twice(first_line.is_some())?;
                first_line = Some(number(name, value)?);
            }
            "line" => {
                twice(line.is_some())?;
                line = Some(number(name, value)?);
            }
            "status" => {
                twice(status.is_some())?;
                status = Some(match value {
                    "open" => Status::Open,
                    "seen" => Status::Seen,
                    "resolved" => Status::Resolved,
                    other => return Err(format!("status {other:?} is not on the ladder")),
                });
            }
            "written" => {
                twice(written.is_some())?;
                let secs = value
                    .parse::<u64>()
                    .map_err(|_| format!("written {value:?} is not a number"))?;
                let at = UNIX_EPOCH
                    .checked_add(Duration::from_secs(secs))
                    .ok_or_else(|| format!("written {value:?} is past any time"))?;
                written = Some(at);
            }
            other => return Err(format!("field {other:?} is not one this version writes")),
        }
    }
    let path = cursor.block("path")?;
    let text = cursor.block("text")?;
    let first_text = if cursor.starts_with("first-text ") {
        Some(cursor.block("first-text")?)
    } else {
        None
    };
    let first = match (first_side, first_line, first_text) {
        (Some(side), Some(line), Some(text)) => Some(LineRef { side, line, text }),
        (None, None, None) => None,
        _ => return Err("the range's first line is missing a field".to_owned()),
    };
    let body = cursor.block("body")?;
    let reply = if cursor.at_end() {
        None
    } else {
        Some(cursor.block("reply")?)
    };
    if !cursor.at_end() {
        return Err("bytes follow the last field".to_owned());
    }
    let missing = |name: &str| format!("the {name} field is missing");
    Ok(Note {
        id: id.ok_or_else(|| missing("id"))?,
        path,
        side: side.ok_or_else(|| missing("side"))?,
        line: line.ok_or_else(|| missing("line"))?,
        text,
        first,
        body,
        status: status.ok_or_else(|| missing("status"))?,
        reply,
        written: written.ok_or_else(|| missing("written"))?,
    })
}

fn number(name: &str, value: &str) -> std::result::Result<u32, String> {
    value
        .parse::<u32>()
        .map_err(|_| format!("{name} {value:?} is not a number"))
}

fn side_of(value: &str) -> std::result::Result<Side, String> {
    match value {
        "old" => Ok(Side::Old),
        "new" => Ok(Side::New),
        other => Err(format!("side {other:?} is neither old nor new")),
    }
}

/// A position in the bytes being decoded.
pub(crate) struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    /// A cursor at the start of `bytes`.
    pub(crate) fn over(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }
}

impl Cursor<'_> {
    /// The next line without its newline. A file that ends first, at a line's
    /// end or inside one, was cut short.
    pub(crate) fn line(&mut self) -> std::result::Result<&str, String> {
        let rest = &self.bytes[self.at..];
        let end = rest.iter().position(|&b| b == b'\n').ok_or_else(|| {
            if rest.is_empty() {
                "the file ends before its last field".to_owned()
            } else {
                "the file ends in the middle of a line".to_owned()
            }
        })?;
        let line = std::str::from_utf8(&rest[..end])
            .map_err(|_| "a header line is not UTF-8".to_owned())?;
        self.at += end + 1;
        Ok(line)
    }

    /// Whether the bytes at the cursor begin with `prefix`.
    fn starts_with(&self, prefix: &str) -> bool {
        self.bytes[self.at..].starts_with(prefix.as_bytes())
    }

    /// A block announced as `<what> <len>` on its own line: exactly `len`
    /// bytes, then a newline, as UTF-8.
    pub(crate) fn block(&mut self, what: &str) -> std::result::Result<String, String> {
        let header = self.line()?;
        let len = header
            .strip_prefix(what)
            .and_then(|rest| rest.strip_prefix(' '))
            .ok_or_else(|| format!("{header:?} is not the {what} block"))?
            .parse::<usize>()
            .map_err(|_| format!("the {what} length in {header:?} is not a number"))?;
        let rest = &self.bytes[self.at..];
        if rest.get(len) != Some(&b'\n') {
            return Err(format!(
                "the {what} is shorter than its {len} announced bytes"
            ));
        }
        let block = std::str::from_utf8(&rest[..len])
            .map_err(|_| format!("the {what} is not UTF-8"))?
            .to_owned();
        self.at += len + 1;
        Ok(block)
    }

    pub(crate) fn at_end(&self) -> bool {
        self.at == self.bytes.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A store that waits `wait` for its turn, in a folder of its own.
    fn store(name: &str, wait: Duration) -> (PathBuf, Store) {
        let base = std::env::temp_dir().join(format!("vigia-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).expect("a folder");
        let mut store = Store::open(&base, &base).expect("open");
        store.wait = wait;
        (base, store)
    }

    fn note(id: &str) -> Note {
        Note {
            id: id.to_owned(),
            path: "a.rs".to_owned(),
            side: Side::New,
            line: 1,
            text: String::new(),
            first: None,
            body: "look".to_owned(),
            status: Status::Open,
            reply: None,
            written: UNIX_EPOCH,
        }
    }

    fn agent(session: &str) -> Holder {
        Holder {
            session: session.to_owned(),
            name: session.to_owned(),
        }
    }

    #[test]
    fn late_send_kept() {
        // The reader sends the note elsewhere after a hook listed it as left.
        let (_base, store) = store("notes-late-send", Duration::from_secs(60));
        for id in ["n1", "n2"] {
            store.hold(&note(id)).expect("hold");
            store.send(id, Some(&agent("gone"))).expect("send");
        }
        let present = HashSet::from(["next".to_owned(), "picked".to_owned()]);
        let listed = store.left_by_ended(&store.list().expect("list"), &present);
        assert_eq!(listed.len(), 2);
        store.send("n1", Some(&agent("picked"))).expect("send");

        let next = agent("next");
        assert!(!store.take_left("n1", &next, &present).expect("take"));
        assert!(store.take_left("n2", &next, &present).expect("take"));
        let holders = store.list().expect("list").holders;
        assert_eq!(holders["n1"].session, "picked", "the choice was undone");
        assert_eq!(holders["n2"].session, "next");
    }

    #[test]
    fn panes_take_turns() {
        // A wait no slow machine runs out, so every listing has its turn.
        let (base, store) = store("notes-turns", Duration::from_secs(60));
        store.hold(&note("n1")).expect("hold");
        let mut other = Store::open(&base, &base).expect("a second pane");
        other.wait = store.wait;
        let mover = std::thread::spawn(move || {
            for round in 0..200 {
                let name = if round % 2 == 0 { "one" } else { "two" };
                other.send("n1", Some(&agent(name))).expect("send");
                if round % 3 == 0 {
                    other.hold(&note("n1")).expect("hold");
                }
                std::thread::yield_now();
            }
        });
        while !mover.is_finished() {
            let listing = store.list().expect("list");
            assert_eq!(
                listing.notes.len() + listing.held.len(),
                1,
                "a note was lost or listed twice between two files"
            );
            assert_eq!(
                listing.notes.len(),
                listing.holders.len(),
                "a moving note was open to every agent"
            );
        }
        mover.join().expect("the second pane");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn stuck_turn_waits_once() {
        let wait = Duration::from_secs(2);
        let (base, store) = store("notes-stuck", wait);
        let ids: Vec<String> = (0..23).map(|n| format!("n{n}")).collect();
        for id in &ids {
            store.hold(&note(id)).expect("hold");
        }
        let other = fs::File::open(store.dir().with_extension("lock")).expect("the lock");
        other.lock().expect("lock");

        let started = Instant::now();
        let sent = store.send_all(&ids, Some(&agent("one")), |_, _| true);
        assert!(sent.iter().all(|it| matches!(it, Ok(Some(_)))), "{sent:?}");
        for _ in 0..3 {
            assert_eq!(store.clone().list().expect("list").notes.len(), ids.len());
        }
        let took = started.elapsed();
        assert!(took >= wait, "went ahead without waiting: {took:?}");
        assert!(took < wait * 2, "waited more than once: {took:?}");

        other.unlock().expect("unlock");
        assert!(store.turn(false).is_some());
        assert!(
            !store.stuck.load(Ordering::Relaxed),
            "a lock found free is not waited for again"
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn change_takes_turn() {
        let (base, store) = store("notes-change-turn", Duration::from_millis(20));
        store.put(&note("n1")).expect("put");
        let other = fs::File::open(store.dir().with_extension("lock")).expect("the lock");
        other.lock().expect("lock");
        store.change_as("n1", "one", |_| {}).expect("change");
        assert!(
            store.stuck.load(Ordering::Relaxed),
            "an agent changed a note while another process had its turn"
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn listing_makes_no_lock() {
        let (base, store) = store("notes-no-lock", TURN_WAIT);
        fs::create_dir_all(store.dir()).expect("an older vigia's store");
        store.list().expect("list");
        assert!(
            !store.dir().with_extension("lock").exists(),
            "opening a pane wrote to the state directory"
        );
        let _ = fs::remove_dir_all(&base);
    }
}
