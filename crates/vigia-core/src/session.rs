//! Where a running agent session records the socket a note can be posted into
//! (spec §11.2 B21's send rung).
//!
//! The agent's session writes one file here from a hook and clears it when it
//! ends; the pane reads them on Enter. It is keyed by worktree exactly as the
//! notes store is, so a pane and a hook that resolved the same tree land on one
//! directory, and a note pinned in one project can never reach the agent
//! working another.
//!
//! It sits *beside* the store rather than inside it. [`Store::watch`] raises on
//! the store directory's own path, so a registration written in there would
//! wake every pane on the worktree at every session start with nothing on
//! screen to redraw.
//!
//! [`Store::watch`]: crate::Store::watch

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::error::{Error, Result};
use crate::git::same_dir;
use crate::notes::{Cursor, Store, is_id, key, temp_name};
use crate::worktree::Worktree;

/// The first line of every registration file. A file whose first line differs
/// was written by a `vigia` this one does not know, and is skipped rather than
/// guessed at.
const VERSION_LINE: &str = "vigia session 1";

/// The extension of a registration file. A write in flight carries `.tmp` and
/// is never listed.
const SESSION_EXT: &str = "session";

/// The extension of a session's title file, which sits beside its
/// registration.
const TITLE_EXT: &str = "title";

/// The first line of every title file.
const TITLE_LINE: &str = "vigia title 1";

/// The extension of the file holding when a session was last prompted, beside
/// its registration.
const PROMPT_EXT: &str = "prompt";

/// The first line of every such file.
const PROMPT_LINE: &str = "vigia prompt 1";

/// The directory registrations live in, under the state root and beside the
/// stores.
const SESSIONS_DIR: &str = "sessions";

/// The directory under [`SESSIONS_DIR`] holding where each session works. Not a
/// worktree key, which is always forty hex digits.
const WHERE_DIR: &str = "where";

/// The first line of every file under [`WHERE_DIR`].
const WHERE_LINE: &str = "vigia where 1";

/// The directory under [`SESSIONS_DIR`] naming the running servers that answer
/// notes from other worktrees, by their session's socket.
const SERVERS_DIR: &str = "servers";

/// The first line of every file under [`SERVERS_DIR`].
const SERVER_LINE: &str = "vigia server 1";

/// The directory [`Lineage`] keeps its files in, under [`SESSIONS_DIR`].
const LINEAGE_DIR: &str = "lineage";

/// The first line of every [`Lineage`] file.
const LINEAGE_LINE: &str = "vigia lineage 1";

/// The file a [`Lineage::turn`] locks. Its name is no session's.
const TURN_FILE: &str = "turn.lock";

/// How often a file operation that fails is tried again, and how far apart.
const STEADY_TRIES: u32 = 5;
const STEADY_WAIT: Duration = Duration::from_millis(2);

/// How long the two hooks of a `/clear` may take between them.
const CLEARING: Duration = Duration::from_secs(60);

/// What a [`Lineage`] file about a socket ends in.
const CLEARED_EXT: &str = "cleared";

/// The extension of the file beside a session's place that is written when a
/// note sent to it changes.
const BELL_EXT: &str = "sent";

/// The directory under [`SESSIONS_DIR`] holding, for each session, the worktrees
/// it was sent notes from. Not a worktree key either.
const SENT_DIR: &str = "sent";

/// The first line of every file under [`SENT_DIR`].
const SENT_LINE: &str = "vigia sent 1";

/// The extension of the file beside a session's place holding its process's
/// directory. A session id has no dot, so it is never read as a place. Not a
/// field of the place, which an older pane would then refuse to read.
const PROCESS_EXT: &str = "process";

/// The first line of every process directory file.
const PROCESS_LINE: &str = "vigia process 1";

/// The directory under [`SESSIONS_DIR`] holding the agents that sessions started.
const AGENTS_DIR: &str = "agents";

/// The first line of every file under [`AGENTS_DIR`].
const AGENT_LINE: &str = "vigia agent 1";

// Not a field of the agent's record, which an older pane would then refuse to read.
const NEXT_EXT: &str = "next";

// Nor is this one, for the same reason.
const TASK_EXT: &str = "task";

/// The first line of every file with an agent's task.
const TASK_LINE: &str = "vigia task 1";

/// The most characters of a task that are kept.
const TASK_MAX: usize = 120;

/// Reads the directory of the process listening on a session's socket, or
/// `None` where it cannot be told. Called wherever sessions are listed, so it
/// must not wait.
#[derive(Clone)]
pub struct Directories(Arc<Reader>);

type Reader = dyn Fn(&str) -> Option<PathBuf> + Send + Sync;

impl Directories {
    /// Directories as `read` gives them for a socket.
    pub fn new(read: impl Fn(&str) -> Option<PathBuf> + Send + Sync + 'static) -> Self {
        Self(Arc::new(read))
    }

    /// The directory of the process listening on `socket`.
    fn of(&self, socket: &str) -> Option<PathBuf> {
        (self.0)(socket)
    }
}

impl std::fmt::Debug for Directories {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Directories")
    }
}

/// One agent session's inbox, as that session's own hook recorded it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registration {
    /// The session's id, which the frame carries so a registration left behind
    /// by a session that has ended cannot deliver into whichever session next
    /// answers to its socket.
    pub session: String,
    /// The socket to open: a path on unix, a named pipe on Windows.
    pub socket: String,
    /// The per-session key the first line of the connection presents. Secret,
    /// which is why the file is the reader's alone to read.
    pub token: String,
    /// When the hook wrote it.
    pub written: SystemTime,
}

/// The agent sessions registered against one worktree, on disk.
#[derive(Debug, Clone)]
pub struct Registry {
    dir: PathBuf,
    key: String,
    root: PathBuf,
    whereabouts: Whereabouts,
    /// Asked where each session's process is, when given.
    directories: Option<Directories>,
}

impl Registry {
    /// The registry for `workdir` under the state `root`. Creates nothing: the
    /// directory appears on the first [`Registry::put`], so a reader who never
    /// runs the hook never gets a directory per project.
    ///
    /// # Errors
    ///
    /// `workdir` cannot be canonicalised.
    pub fn open(root: &Path, workdir: &Path) -> Result<Self> {
        Ok(Self::keyed(root, key(workdir)?))
    }

    fn keyed(root: &Path, key: String) -> Self {
        Self {
            dir: root.join(SESSIONS_DIR).join(&key),
            key,
            root: root.to_path_buf(),
            whereabouts: Whereabouts::open(root),
            directories: None,
        }
    }

    /// This registry, listing each session where its process is now rather
    /// than only where it was last placed.
    #[must_use]
    pub fn reading(mut self, directories: Directories) -> Self {
        self.directories = Some(directories);
        self
    }

    /// Where `session` is: the worktree its process moved to since it was
    /// placed, else where it was placed. A place whose worktree is gone gives
    /// way to the session's own directory.
    #[must_use]
    pub fn place_now(root: &Path, session: &str, directories: &Directories) -> Option<Place> {
        let place = Whereabouts::open(root).get(session)?;
        let registration = Self::of_place(root, &place).get(session);
        Some(Self::moved(
            root,
            session,
            place,
            registration.as_ref(),
            directories,
        ))
    }

    /// [`Registry::place_now`] for a session already read from its files.
    fn moved(
        root: &Path,
        session: &str,
        place: Place,
        registration: Option<&Registration>,
        directories: &Directories,
    ) -> Place {
        let process = registration.and_then(|registration| directories.of(&registration.socket));
        let from = Whereabouts::open(root)
            .process(session)
            .unwrap_or_else(|| PathBuf::from(&place.cwd));
        now_at(process.as_deref(), &from, place)
    }

    /// The session registered with `socket`, the newest when several are.
    #[must_use]
    pub fn session_on(root: &Path, socket: &str) -> Option<String> {
        let whereabouts = Whereabouts::open(root);
        whereabouts
            .sessions()
            .into_iter()
            .filter_map(|session| Self::of_session(root, &session)?.get(&session))
            .filter(|registration| registration.socket == socket)
            .max_by_key(|registration| registration.written)
            .map(|registration| registration.session)
    }

    /// The registry of the worktree `whereabouts` last placed `session` in, if
    /// it placed it anywhere.
    #[must_use]
    pub fn of_session(root: &Path, session: &str) -> Option<Self> {
        Some(Self::of_place(root, &Whereabouts::open(root).get(session)?))
    }

    /// The registration of `session` while it works in another worktree than this
    /// registry's, of any repository.
    #[must_use]
    pub fn away(&self, session: &str) -> Option<Registration> {
        if self.list().ok()?.iter().any(|one| one.session == session) {
            return None;
        }
        Self::of_session(&self.root, session)?.get(session)
    }

    /// The registry of the worktree `place` names, under the state `root`.
    #[must_use]
    pub fn of_place(root: &Path, place: &Place) -> Self {
        Self::keyed(root, place.key.clone())
    }

    /// Where the files are, whether or not it exists yet.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Record `registration`, replacing whatever that session had before.
    ///
    /// # Errors
    ///
    /// The session is not one the registry can name a file after; the directory
    /// cannot be created; the file cannot be written or moved into place, in
    /// which case the temporary is removed on the way out.
    pub fn put(&self, registration: &Registration) -> Result<()> {
        let done = self.path_of(&registration.session, SESSION_EXT)?;
        write_into(&self.dir, &done, &encode(registration))
    }

    /// The registration `session` has here, if it has one this version reads.
    #[must_use]
    pub fn get(&self, session: &str) -> Option<Registration> {
        let bytes = read_whole(&self.path_of(session, SESSION_EXT).ok()?)?;
        decode(&bytes).filter(|it| it.session == session)
    }

    /// Forget the session `session`. One already gone is not an error: a
    /// `SessionEnd` hook may run after the file has been cleared some other way.
    ///
    /// # Errors
    ///
    /// The session is not one the registry names files after, or the file exists
    /// and cannot be removed.
    pub fn remove(&self, session: &str) -> Result<()> {
        remove_if_present(&self.path_of(session, SESSION_EXT)?)?;
        remove_if_present(&self.path_of(session, TITLE_EXT)?)?;
        remove_if_present(&self.path_of(session, PROMPT_EXT)?)
    }

    /// Forget `gone` and its title, unless the session has registered again
    /// since. The session's place stays: its notes server follows it. So does
    /// each worktree still holding a note for it, which it finds when resumed.
    ///
    /// # Errors
    ///
    /// As [`Registry::remove`].
    pub fn prune(&self, gone: &Registration) -> Result<()> {
        if self.get(&gone.session).as_ref() == Some(gone) {
            self.remove(&gone.session)?;
            Subagents::open(&self.root).end(&gone.session)?;
            Servers::open(&self.root).forget(&gone.socket);
            SentFrom::open(&self.root, &gone.session)?.prune()?;
        }
        Ok(())
    }

    /// Record `title` as `session`'s name, or forget its name when `title` is
    /// `None` or empty.
    ///
    /// A file of its own rather than a field of the registration: a pane started
    /// before titles existed skips a registration whose format it does not
    /// know, and would stop posting to every session a newer hook registered.
    ///
    /// # Errors
    ///
    /// The session is not one the registry names files after, or the file
    /// cannot be written, moved into place or removed.
    pub fn put_title(&self, session: &str, title: Option<&str>) -> Result<()> {
        let done = self.path_of(session, TITLE_EXT)?;
        let Some(title) = title.filter(|title| !title.is_empty()) else {
            return remove_if_present(&done);
        };
        let mut text = String::new();
        let _ = writeln!(text, "{TITLE_LINE}");
        block(&mut text, "title", title);
        write_into(&self.dir, &done, &text)
    }

    /// The name `session` has, here or in the registry holding its file.
    pub(crate) fn placed_title(&self, session: &str) -> Option<String> {
        self.title(session)
            .or_else(|| Self::of_session(&self.root, session)?.title(session))
    }

    /// The name `session` has here, if it has one this version reads.
    #[must_use]
    pub fn title(&self, session: &str) -> Option<String> {
        let bytes = read_whole(&self.path_of(session, TITLE_EXT).ok()?)?;
        let mut cursor = Cursor::over(&bytes);
        if cursor.line().ok()? != TITLE_LINE {
            return None;
        }
        let title = cursor.block("title").ok()?;
        (cursor.at_end() && !title.is_empty()).then_some(title)
    }

    /// Record that the reader prompted `session` at `at`.
    ///
    /// A file of its own for [`Registry::put_title`]'s reason, and because the
    /// registration's own time orders the worktree menu and ages a dead session.
    ///
    /// # Errors
    ///
    /// The session is not one the registry names files after, or the file cannot
    /// be written or moved into place.
    pub fn put_prompt(&self, session: &str, at: SystemTime) -> Result<()> {
        let done = self.path_of(session, PROMPT_EXT)?;
        write_into(
            &self.dir,
            &done,
            &format!("{PROMPT_LINE}\n{}\n", millis_of(at)),
        )
    }

    /// When the reader last prompted `session`, if that is recorded here.
    #[must_use]
    pub fn prompted(&self, session: &str) -> Option<SystemTime> {
        let bytes = read_whole(&self.path_of(session, PROMPT_EXT).ok()?)?;
        let mut cursor = Cursor::over(&bytes);
        if cursor.line().ok()? != PROMPT_LINE {
            return None;
        }
        time_of(cursor.line().ok()?)
    }

    /// [`Registry::prompted`], here or in the registry holding its file.
    pub(crate) fn placed_prompt(&self, session: &str) -> Option<SystemTime> {
        self.prompted(session)
            .or_else(|| Self::of_session(&self.root, session)?.prompted(session))
    }

    /// Every session registered against this worktree, oldest first. A registry
    /// that does not exist yet lists nothing, which is the common case: most
    /// readers never install the hook.
    ///
    /// A session whose [`Whereabouts`] place it in another worktree is not
    /// listed, so a registration left behind by a move never posts. One with no
    /// place recorded, as an older hook leaves it, is listed.
    ///
    /// With [`Registry::reading`], a session is listed where its process is, by
    /// [`Registry::place_now`], whichever registry holds its file.
    ///
    /// A file that cannot be read as a registration is skipped rather than
    /// reported. Unlike a note, nothing here is the reader's words, so there is
    /// nothing to lose and nothing worth a line on the footer: a session killed
    /// mid-write must not cost the reader the sessions that did register. The
    /// cost of that is at the far end: a registry whose every file is unreadable
    /// lists nothing, and the pane cannot tell it from a reader who never
    /// installed the hook.
    ///
    /// # Errors
    ///
    /// The directory exists and cannot be read.
    pub fn list(&self) -> Result<Vec<Registration>> {
        match &self.directories {
            Some(directories) => self.list_among(&Self::placed_now(&self.root, directories)),
            None => Ok(sorted(self.held()?)),
        }
    }

    /// The sessions that have not ended, anywhere on the machine, and the running
    /// agents they started: a session leaves at its
    /// end, or when a sweep finds its socket gone. One that cannot be read has not
    /// ended, nor has one a `/clear` is replacing.
    ///
    /// # Errors
    ///
    /// The sessions cannot be listed, so none can be taken for ended.
    pub fn present(root: &Path) -> Result<HashSet<String>> {
        // The sessions on both sides of the marks: a `/clear` writes its mark before
        // it removes one session and drops it after it registers the next.
        let mut present = Self::registered(root)?;
        present.extend(Lineage::open(root).awaited(CLEARING)?);
        present.extend(Self::registered(root)?);
        present.extend(Subagents::open(root).running()?);
        Ok(present)
    }

    fn registered(root: &Path) -> Result<HashSet<String>> {
        let mut found: HashSet<String> = Whereabouts::open(root).listed()?.into_iter().collect();
        found.retain(|session| Self::is_present(root, session));
        found.extend(Self::unplaced(root)?);
        Ok(found)
    }

    /// The sessions registered with no place, as where it could not be written.
    fn unplaced(root: &Path) -> Result<Vec<String>> {
        let dir = root.join(SESSIONS_DIR);
        let places = Whereabouts::open(root);
        let mut found = Vec::new();
        for folder in names_in(&dir)?.into_iter().filter(|name| is_key(name)) {
            found.extend(names_in(&dir.join(folder))?.into_iter().filter_map(|name| {
                let session = name.strip_suffix(SESSION_EXT)?.strip_suffix('.')?;
                let placed = places.file(session)?.try_exists().unwrap_or(false);
                (!placed).then(|| session.to_owned())
            }));
        }
        Ok(found)
    }

    /// Whether no agent but `session` is here, for a caller holding a
    /// [`Lineage::turn`]. False while that cannot be told: another's files cannot be
    /// read, or a `/clear` anywhere is between its hooks.
    #[must_use]
    pub fn is_alone(&self, session: &str) -> bool {
        self.others(session).is_ok_and(|others| !others)
    }

    /// Whether another agent than `session` is here, or may be.
    fn others(&self, session: &str) -> Result<bool> {
        let lineage = Lineage::open(&self.root);
        let cleared = lineage.awaited(CLEARING)?;
        let files = names_in(&self.dir)?;
        let mut files = files
            .iter()
            .filter_map(|name| name.strip_suffix(SESSION_EXT)?.strip_suffix('.'));
        let placed = self.whereabouts.listed()?;
        let mut started = Subagents::open(&self.root);
        started.directories.clone_from(&self.directories);
        let started = started.shown();
        Ok(self.list()?.iter().any(|it| it.session != session)
            || started.iter().any(|it| it.runs() && self.covers(&it.place))
            || cleared.iter().any(|it| lineage.now(it) != session)
            || files.any(|it| it != session && self.get(it).is_none())
            || placed.iter().any(|it| {
                it != session
                    && self.whereabouts.get(it).is_none()
                    && Self::is_present(&self.root, it)
            }))
    }

    /// Whether `place` is in this registry's worktree.
    pub(crate) fn covers(&self, place: &Place) -> bool {
        place.key == self.key
    }

    /// Forget `session` in every worktree, and the agents it started: a move that
    /// was cut short leaves it registered in the one it left.
    ///
    /// # Errors
    ///
    /// The folders cannot be listed, or a file exists and cannot be removed.
    pub fn remove_everywhere(root: &Path, session: &str) -> Result<()> {
        let dir = root.join(SESSIONS_DIR);
        for folder in names_in(&dir)?.into_iter().filter(|name| is_key(name)) {
            for ext in [SESSION_EXT, TITLE_EXT, PROMPT_EXT] {
                remove_if_present(&dir.join(&folder).join(format!("{session}.{ext}")))?;
            }
        }
        Subagents::open(root).end(session)
    }

    /// Whether `session` has a place and is registered there, or may be.
    pub(crate) fn is_present(root: &Path, session: &str) -> bool {
        let places = Whereabouts::open(root);
        let there = |file: &Path| file.try_exists().unwrap_or(true);
        for _ in 0..3 {
            let Some(place) = places.get(session) else {
                return places.file(session).is_some_and(|file| there(&file));
            };
            let file = Self::of_place(root, &place).path_of(session, SESSION_EXT);
            if file.is_ok_and(|file| there(&file)) {
                return true;
            }
            // Else it moved between the two reads.
            if places.get(session).as_ref() == Some(&place) {
                return false;
            }
        }
        true
    }

    /// Every placed session and where it is now, each asked once.
    pub(crate) fn placed_now(root: &Path, directories: &Directories) -> Vec<(Place, Registration)> {
        let whereabouts = Whereabouts::open(root);
        whereabouts
            .sessions()
            .into_iter()
            .filter_map(|session| {
                let place = whereabouts.get(&session)?;
                let registration = Self::of_place(root, &place).get(&session)?;
                let place = Self::moved(root, &session, place, Some(&registration), directories);
                Some((place, registration))
            })
            .collect()
    }

    /// [`Registry::list`] from sessions already placed, for a caller listing
    /// several worktrees.
    pub(crate) fn list_among(&self, placed: &[(Place, Registration)]) -> Result<Vec<Registration>> {
        // A placed session is taken from its place alone, so it is listed once.
        let mut found = self.held()?;
        found.retain(|it| !placed.iter().any(|(_, other)| other.session == it.session));
        found.extend(
            placed
                .iter()
                .filter(|(place, _)| place.key == self.key)
                .map(|(_, registration)| registration.clone()),
        );
        Ok(sorted(found))
    }

    /// The registrations in this registry's own folder whose session is not
    /// placed elsewhere.
    fn held(&self) -> Result<Vec<Registration>> {
        let mut found = Vec::new();
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(found),
            Err(source) => return Err(Error::session(&self.dir, source)),
        };
        for entry in entries {
            let entry = entry.map_err(|source| Error::session(&self.dir, source))?;
            let name = entry.file_name();
            let file = Path::new(&name);
            if file.extension().and_then(|ext| ext.to_str()) != Some(SESSION_EXT) {
                continue;
            }
            // A name the registry would not write is not read either: on Windows
            // a device name opens the device.
            let Some(stem) = file
                .file_stem()
                .and_then(|stem| stem.to_str())
                .filter(|stem| is_id(stem))
            else {
                continue;
            };
            // The type of the entry itself, which does not follow a link: this
            // reads whole files into memory, and a registration is only ever
            // written here as one.
            if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
                continue;
            }
            if let Ok(bytes) = fs::read(entry.path())
                && let Some(registration) = decode(&bytes).filter(|it| it.session == stem)
                && self
                    .whereabouts
                    .get(stem)
                    .is_none_or(|place| place.key == self.key)
            {
                found.push(registration);
            }
        }
        Ok(found)
    }

    fn path_of(&self, session: &str, ext: &str) -> Result<PathBuf> {
        checked_id(&self.dir, session)?;
        Ok(self.dir.join(format!("{session}.{ext}")))
    }
}

/// `found`, oldest first.
fn sorted(mut found: Vec<Registration>) -> Vec<Registration> {
    found.sort_by(|a, b| {
        a.written
            .cmp(&b.written)
            .then_with(|| a.session.cmp(&b.session))
    });
    found
}

/// Where a session placed at `place` is, with its process now in `process` and
/// in `from` when it was placed. A place whose worktree is gone gives way to
/// the process's directory, then to the one the session reported.
fn now_at(process: Option<&Path>, from: &Path, place: Place) -> Place {
    if place.stands() {
        return process.map_or_else(|| place.clone(), |process| place.after(from, process));
    }
    let kin = Worktree::discover(from).ok();
    let fallback = process
        .into_iter()
        .chain([Path::new(&place.cwd)])
        .find_map(|dir| {
            let here = Worktree::discover(dir).ok()?;
            kin.as_ref()
                .is_none_or(|kin| here.same_repository(kin))
                .then(|| Place::new(here.workdir(), dir.to_str()?).ok())?
        });
    fallback.unwrap_or(place)
}

/// Where a session last said it works: one file per session, which a hook
/// replaces in one rename. It is what decides which registry lists a session,
/// so a session moving between worktrees is never listed in two of them.
#[derive(Debug, Clone)]
pub struct Whereabouts {
    dir: PathBuf,
}

/// Where [`Whereabouts`] placed a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The worktree root, canonical.
    pub workdir: PathBuf,
    /// The directory the session reported when it was placed, as the hook gave
    /// it, so a hook that sees it unchanged need not resolve anything.
    pub cwd: String,
    key: String,
}

impl Place {
    /// The place of a session in the worktree rooted at `workdir`, reported from
    /// `cwd`.
    fn new(workdir: &Path, cwd: &str) -> Result<Self> {
        let canonical =
            fs::canonicalize(workdir).map_err(|source| Error::session(workdir, source))?;
        if canonical.to_str().is_none() {
            let why = io::Error::new(io::ErrorKind::InvalidData, "not UTF-8");
            return Err(Error::session(&canonical, why));
        }
        Ok(Self {
            key: key(&canonical)?,
            workdir: canonical,
            cwd: cwd.to_owned(),
        })
    }

    /// This place once its session has gone from `from` to `now`: the worktree
    /// `now` is in, or still this one where that is the worktree it came from
    /// or one of another repository.
    #[must_use]
    pub fn after(&self, from: &Path, now: &Path) -> Self {
        if from == now {
            return self.clone();
        }
        let here = Worktree::discover(now).ok().filter(|here| {
            Worktree::discover(&self.workdir).is_ok_and(|placed| placed.same_repository(here))
        });
        let (Some(here), Some(cwd)) = (here, now.to_str()) else {
            return self.clone();
        };
        let stayed =
            Worktree::discover(from).is_ok_and(|before| same_dir(before.workdir(), here.workdir()));
        if stayed {
            return Self {
                cwd: cwd.to_owned(),
                ..self.clone()
            };
        }
        Self::new(here.workdir(), cwd).unwrap_or_else(|_| self.clone())
    }

    /// Whether the worktree is still there: git removes the folder, and one
    /// left behind has no `.git`.
    #[must_use]
    pub fn stands(&self) -> bool {
        self.workdir.join(".git").exists()
    }
}

impl Whereabouts {
    /// The places under the state `root`. Creates nothing.
    #[must_use]
    pub fn open(root: &Path) -> Self {
        Self {
            dir: root.join(SESSIONS_DIR).join(WHERE_DIR),
        }
    }

    /// Where the places are kept, whether or not it exists.
    #[must_use]
    #[doc(hidden)]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The file `session`'s place is kept in, whether or not it exists.
    #[must_use]
    pub fn file(&self, session: &str) -> Option<PathBuf> {
        is_id(session).then(|| self.dir.join(session))
    }

    /// Every session with a place, in no order.
    fn sessions(&self) -> Vec<String> {
        self.listed().unwrap_or_default()
    }

    /// [`Whereabouts::sessions`], or why they cannot be read.
    fn listed(&self) -> Result<Vec<String>> {
        let mut found = names_in(&self.dir)?;
        found.retain(|name| is_id(name));
        Ok(found)
    }

    /// The directory `session`'s process was in when it was placed, where it
    /// could be read.
    #[must_use]
    pub fn process(&self, session: &str) -> Option<PathBuf> {
        let bytes = read_whole(&self.process_file(session)?)?;
        let mut cursor = Cursor::over(&bytes);
        if cursor.line().ok()? != PROCESS_LINE {
            return None;
        }
        let directory = cursor.block("directory").ok()?;
        cursor.at_end().then(|| PathBuf::from(directory))
    }

    /// Record the directory `session`'s process is in, or forget it. Written
    /// before [`Whereabouts::set`]: a process that moves later is told by the
    /// difference.
    ///
    /// # Errors
    ///
    /// The session cannot name a file, or the file cannot be written, moved
    /// into place or removed.
    pub fn set_process(&self, session: &str, directory: Option<&Path>) -> Result<()> {
        checked_id(&self.dir, session)?;
        let Some(file) = self.process_file(session) else {
            return Ok(());
        };
        let Some(directory) = directory.and_then(Path::to_str) else {
            return remove_if_present(&file);
        };
        let mut text = String::new();
        let _ = writeln!(text, "{PROCESS_LINE}");
        block(&mut text, "directory", directory);
        write_into(&self.dir, &file, &text)
    }

    fn process_file(&self, session: &str) -> Option<PathBuf> {
        is_id(session).then(|| self.dir.join(format!("{session}.{PROCESS_EXT}")))
    }

    /// Where `session` was placed, or `None` when it never was, or the file is
    /// not one this version wrote.
    #[must_use]
    pub fn get(&self, session: &str) -> Option<Place> {
        if !is_id(session) {
            return None;
        }
        let bytes = read_whole(&self.dir.join(session))?;
        let mut cursor = Cursor::over(&bytes);
        if cursor.line().ok()? != WHERE_LINE {
            return None;
        }
        let key = cursor.line().ok()?.strip_prefix("key: ")?.to_owned();
        // Joined into a path the registry removes from.
        if !is_key(&key) {
            return None;
        }
        let workdir = PathBuf::from(cursor.block("workdir").ok()?);
        let cwd = cursor.block("cwd").ok()?;
        cursor.at_end().then_some(Place { workdir, cwd, key })
    }

    /// Place `session` in the worktree at `workdir`, reported from `cwd`.
    ///
    /// # Errors
    ///
    /// The session cannot name a file, `workdir` cannot be canonicalised or is
    /// not UTF-8, or the file cannot be written and moved into place.
    pub fn set(&self, session: &str, workdir: &Path, cwd: &str) -> Result<()> {
        checked_id(&self.dir, session)?;
        let place = Place::new(workdir, cwd)?;
        let mut text = String::new();
        let _ = writeln!(text, "{WHERE_LINE}");
        let _ = writeln!(text, "key: {}", place.key);
        block(&mut text, "workdir", &place.workdir.to_string_lossy());
        block(&mut text, "cwd", cwd);
        write_into(&self.dir, &self.dir.join(session), &text)
    }

    /// Forget where `session` was. One never placed is not an error.
    ///
    /// # Errors
    ///
    /// The file exists and cannot be removed.
    pub fn clear(&self, session: &str) -> Result<()> {
        if !is_id(session) {
            return Ok(());
        }
        remove_if_present(&self.dir.join(session))?;
        remove_if_present(&self.dir.join(format!("{session}.{BELL_EXT}")))?;
        self.process_file(session)
            .map_or(Ok(()), |file| remove_if_present(&file))
    }
}

/// The worktrees a session was sent notes from, so it finds the notes that are
/// not in the one it works in, sent from there or left behind when it moved. One
/// file per worktree, named by the worktree's key. It only says where to look:
/// the store there decides what the session may see.
///
/// A live session's file is never removed for pointing at nothing: the pane
/// writes it before its note is visible, so removing it could lose that note.
#[derive(Debug, Clone)]
pub struct SentFrom {
    root: PathBuf,
    session: String,
    dir: PathBuf,
}

impl SentFrom {
    /// The worktrees `session` was sent notes from, under the state `root`.
    /// Creates nothing.
    ///
    /// # Errors
    ///
    /// The session cannot name a directory.
    pub fn open(root: &Path, session: &str) -> Result<Self> {
        let sent = root.join(SESSIONS_DIR).join(SENT_DIR);
        checked_id(&sent, session)?;
        Ok(Self {
            root: root.to_path_buf(),
            session: session.to_owned(),
            dir: sent.join(session),
        })
    }

    /// Where the files are, whether or not it exists yet.
    #[must_use]
    #[doc(hidden)]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Record that the session is being sent a note from `workdir`.
    /// [`Store::send`] calls it before the note is visible, so no note is sent
    /// that its agent could not find.
    ///
    /// # Errors
    ///
    /// `workdir` cannot be canonicalised or is not UTF-8, or the file cannot be
    /// written and moved into place.
    #[doc(hidden)]
    pub fn add(&self, workdir: &Path) -> Result<()> {
        let place = Place::new(workdir, "")?;
        let mut text = String::new();
        let _ = writeln!(text, "{SENT_LINE}");
        block(&mut text, "workdir", &place.workdir.to_string_lossy());
        write_into(&self.dir, &self.dir.join(&place.key), &text)
    }

    /// Every worktree recorded, by path, and its store. One that has been
    /// removed is listed too: its notes are still there. A file this version did
    /// not write is skipped.
    ///
    /// # Errors
    ///
    /// The directory exists and cannot be read.
    pub fn stores(&self) -> Result<Vec<(PathBuf, Store)>> {
        Ok(self.stores_in(self.records()?))
    }

    /// [`SentFrom::stores`] without those of the sessions that go on as this one,
    /// which an agent never has and which cost a read of every lineage.
    ///
    /// # Errors
    ///
    /// As [`SentFrom::stores`].
    pub fn own_stores(&self) -> Result<Vec<(PathBuf, Store)>> {
        let own = self.keys()?.into_iter().map(|key| (self.dir.clone(), key));
        Ok(self.stores_in(own.collect()))
    }

    fn stores_in(&self, records: Vec<(PathBuf, String)>) -> Vec<(PathBuf, Store)> {
        let mut found: Vec<(PathBuf, Store)> = records
            .into_iter()
            .filter_map(|(dir, key)| {
                let bytes = fs::read(dir.join(&key)).ok()?;
                let mut cursor = Cursor::over(&bytes);
                if cursor.line().ok()? != SENT_LINE {
                    return None;
                }
                let workdir = PathBuf::from(cursor.block("workdir").ok()?);
                (cursor.at_end() && workdir.is_absolute())
                    .then(|| (workdir, Store::keyed(&self.root, &key)))
            })
            .collect();
        found.sort_by(|a, b| a.0.cmp(&b.0));
        found.dedup_by(|a, b| a.0 == b.0);
        found
    }

    /// Tell the session's server that a note sent to it changed. Called once the
    /// change is in the store, which the server reads when told. One that has
    /// ended has no place and is told nothing.
    ///
    /// # Errors
    ///
    /// The file cannot be written and moved into place.
    #[doc(hidden)]
    pub fn ring(&self) -> Result<()> {
        let now = Self::open(&self.root, &Lineage::open(&self.root).now(&self.session))?;
        if Whereabouts::open(&self.root).get(&now.session).is_none() {
            return Ok(());
        }
        let bell = now.bell();
        let dir = bell.parent().unwrap_or(&self.root);
        write_into(dir, &bell, SENT_LINE)
    }

    /// The file [`SentFrom::ring`] writes, for the server to watch. Beside the
    /// session's place, whose folder is there before any note is sent.
    #[must_use]
    pub fn bell(&self) -> PathBuf {
        let places = Whereabouts::open(&self.root);
        places.dir.join(format!("{}.{BELL_EXT}", self.session))
    }

    /// Forget the worktrees holding no note for the session. Only for one that
    /// has ended: a live one may be about to be sent the next.
    ///
    /// # Errors
    ///
    /// The directory exists and cannot be read, or a file cannot be removed.
    pub fn prune(&self) -> Result<()> {
        let mut ended = Lineage::open(&self.root).before(&self.session);
        ended.push(self.session.clone());
        for session in ended {
            let sent = Self::open(&self.root, &session)?;
            for key in sent.keys()? {
                let record = sent.dir.join(&key);
                Store::keyed(&self.root, &key)
                    .when_none_sent_to(&session, || remove_if_present(&record))?;
            }
            // Refused while anything is left in it.
            let _ = fs::remove_dir(&sent.dir);
        }
        Ok(())
    }

    /// The worktrees recorded for the session and for those that go on as it, as
    /// the folder and the key of each.
    fn records(&self) -> Result<Vec<(PathBuf, String)>> {
        let mut found = Vec::new();
        for session in Lineage::open(&self.root).before(&self.session) {
            let before = Self::open(&self.root, &session)?;
            found.extend(
                before
                    .keys()?
                    .into_iter()
                    .map(|key| (before.dir.clone(), key)),
            );
        }
        found.extend(self.keys()?.into_iter().map(|key| (self.dir.clone(), key)));
        Ok(found)
    }

    /// The worktree keys recorded.
    fn keys(&self) -> Result<Vec<String>> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(source) => return Err(Error::session(&self.dir, source)),
        };
        // A write in flight has a dot in its name, and a key has none.
        Ok(entries
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|name| is_key(name))
            .collect())
    }
}

fn millis_of(at: SystemTime) -> u128 {
    let since = at.duration_since(UNIX_EPOCH);
    since.unwrap_or_default().as_millis()
}

fn time_of(millis: &str) -> Option<SystemTime> {
    let since = Duration::from_millis(millis.parse().ok()?);
    UNIX_EPOCH.checked_add(since)
}

/// An agent that a session started, in a worktree other than its session's.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Subagent {
    /// Its id, which no other agent has and a resumed one keeps.
    pub id: String,
    /// The session that started it, by the id that session has now.
    pub session: String,
    /// Its type, such as `general-purpose`.
    pub kind: String,
    /// What it was started to do, such as `Take issue 19`, where that is known.
    pub task: Option<String>,
    /// Where it works.
    pub place: Place,
    /// When it started, or was last resumed.
    pub started: SystemTime,
    /// When it finished, once it has.
    pub finished: Option<SystemTime>,
}

impl Subagent {
    /// Whether it has not finished.
    #[must_use]
    pub const fn runs(&self) -> bool {
        self.finished.is_none()
    }

    /// What it was started to do, else its type.
    #[must_use]
    pub fn called(&self) -> &str {
        self.task.as_deref().unwrap_or(&self.kind)
    }
}

/// `text` as one line that is safe to draw, cut to [`TASK_MAX`] characters. A
/// character that turns the direction of text, or that nobody can see, is left out.
fn one_line(text: &str) -> String {
    let hidden = |c: &char| {
        matches!(c, '\u{061c}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}' | '\u{feff}')
    };
    let spaced = text.chars().filter(|c| !hidden(c));
    let spaced: String = spaced
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let words: Vec<&str> = spaced.split_whitespace().collect();
    let line: String = words.join(" ").chars().take(TASK_MAX).collect();
    line.trim_end().to_owned()
}

/// The agents that sessions started, one file each. Apart from the
/// registrations: an agent has no socket, so nothing can be posted to it.
///
/// A finished one goes on as its session by its [`Lineage`], so the notes it had
/// are read as its session's.
#[derive(Debug, Clone)]
pub struct Subagents {
    dir: PathBuf,
    root: PathBuf,
    directories: Option<Directories>,
}

impl Subagents {
    /// The agents under the state `root`. Creates nothing.
    #[must_use]
    pub fn open(root: &Path) -> Self {
        Self {
            dir: root.join(SESSIONS_DIR).join(AGENTS_DIR),
            root: root.to_path_buf(),
            directories: None,
        }
    }

    /// These, taking each session to be where its process is now rather than
    /// only where it was last placed.
    #[must_use]
    pub fn reading(mut self, directories: Directories) -> Self {
        self.directories = Some(directories);
        self
    }

    /// Where the files are, whether or not it exists yet.
    #[must_use]
    #[doc(hidden)]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Record that `session` has the agent `id` at work in `workdir`, reported
    /// from `cwd`, and say whether it did. One beside its session is not
    /// recorded, since the session there takes the notes, nor is one whose
    /// session is not registered.
    ///
    /// # Errors
    ///
    /// Either id cannot name a file, `workdir` cannot be canonicalised or is not
    /// UTF-8, or a file cannot be written, moved into place or removed.
    pub fn start(
        &self,
        id: &str,
        session: &str,
        kind: &str,
        workdir: &Path,
        cwd: &str,
    ) -> Result<bool> {
        checked_id(&self.dir, id)?;
        checked_id(&self.dir, session)?;
        let lineage = Lineage::open(&self.root);
        let session = lineage.now(session);
        if !Registry::is_present(&self.root, &session) {
            return Ok(false);
        }
        let place = Place::new(workdir, cwd)?;
        let before = self.get(id);
        if self.is_beside(&session, &place) {
            if before.is_some_and(|it| it.runs()) {
                lineage.put(id, &session)?;
                self.remove(id)?;
            }
            return Ok(false);
        }
        self.tidy(None)?;
        // Work elsewhere before this counts on while it stays.
        let stayed = before.as_ref().is_some_and(|it| it.place.key == place.key);
        // One that only moved keeps its start.
        let started = before
            .filter(Subagent::runs)
            .map_or_else(SystemTime::now, |it| it.started);
        self.put(&Subagent {
            id: id.to_owned(),
            session,
            kind: kind.to_owned(),
            task: None,
            place,
            started,
            finished: None,
        })?;
        // After the record: until then its notes are its session's, which is there.
        lineage.forget(id)?;
        if !stayed {
            self.stays(id)?;
        }
        Ok(true)
    }

    /// Record that the agent `id` finished. One not running is left as it is.
    ///
    /// # Errors
    ///
    /// A file cannot be written, moved into place or removed.
    pub fn finish(&self, id: &str) -> Result<()> {
        let Some(agent) = self.get(id).filter(Subagent::runs) else {
            return Ok(());
        };
        Lineage::open(&self.root).put(id, &agent.session)?;
        self.put(&Subagent {
            finished: Some(SystemTime::now()),
            ..agent.clone()
        })?;
        self.tidy(Some(&agent))
    }

    /// Finish the agents `session` started and forget them.
    ///
    /// # Errors
    ///
    /// The agents cannot be listed, or a file cannot be written or removed.
    #[doc(hidden)]
    pub fn end(&self, session: &str) -> Result<()> {
        let lineage = Lineage::open(&self.root);
        for name in self.names()? {
            // By the id in the file: a `/clear` can have gone on from it already.
            let Some(agent) = self.read(&name).filter(|it| it.session == session) else {
                continue;
            };
            if agent.runs() {
                lineage.put(&agent.id, &lineage.now(session))?;
            }
            self.remove(&agent.id)?;
        }
        Ok(())
    }

    /// Note that the agent `id`, which is recorded elsewhere, worked in `workdir`,
    /// and say whether its work before that was there too. One call elsewhere is
    /// not a move: an agent builds a copy of its worktree to compare with.
    ///
    /// # Errors
    ///
    /// The id cannot name a file, or the file cannot be written.
    pub fn moves_to(&self, id: &str, workdir: &Path) -> Result<bool> {
        checked_id(&self.dir, id)?;
        let file = self.next_file(id);
        let key = key(workdir)?;
        if read_whole(&file).is_some_and(|before| before == key.as_bytes()) {
            return Ok(true);
        }
        write_into(&self.dir, &file, &key)?;
        Ok(false)
    }

    /// Note that the agent `id` worked where it is recorded, so work elsewhere
    /// before that was no move.
    ///
    /// # Errors
    ///
    /// The id cannot name a file, or the file exists and cannot be removed.
    pub fn stays(&self, id: &str) -> Result<()> {
        checked_id(&self.dir, id)?;
        remove_if_present(&self.next_file(id))
    }

    fn next_file(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.{NEXT_EXT}"))
    }

    /// Record that the agent `id` was started to do `task`. One that is not on
    /// record is not named, nor is any by a task with nothing to read in it.
    ///
    /// # Errors
    ///
    /// The file cannot be written and moved into place.
    pub fn put_task(&self, id: &str, task: &str) -> Result<()> {
        let task = one_line(task);
        let known = self.get(id);
        if task.is_empty() || known.is_none_or(|it| it.task.as_ref() == Some(&task)) {
            return Ok(());
        }
        let mut text = String::new();
        let _ = writeln!(text, "{TASK_LINE}");
        block(&mut text, "task", &task);
        write_into(&self.dir, &self.task_file(id), &text)
    }

    fn task(&self, id: &str) -> Option<String> {
        let bytes = read_whole(&self.task_file(id))?;
        let mut cursor = Cursor::over(&bytes);
        if cursor.line().ok()? != TASK_LINE {
            return None;
        }
        let task = one_line(&cursor.block("task").ok()?);
        (cursor.at_end() && !task.is_empty()).then_some(task)
    }

    fn task_file(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.{TASK_EXT}"))
    }

    /// Forget the agent `id`.
    fn remove(&self, id: &str) -> Result<()> {
        remove_if_present(&self.dir.join(id))?;
        remove_if_present(&self.task_file(id))?;
        remove_if_present(&self.next_file(id))
    }

    /// The agent `id`, if it is recorded.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<Subagent> {
        let agent = is_id(id).then(|| self.read(id))??;
        let session = Lineage::open(&self.root).now(&agent.session);
        Some(Subagent { session, ..agent })
    }

    /// Every agent recorded, oldest first.
    #[must_use]
    pub fn list(&self) -> Vec<Subagent> {
        let names = self.names().unwrap_or_default();
        let mut found: Vec<Subagent> = names.iter().filter_map(|id| self.get(id)).collect();
        found.sort_by(|a, b| a.started.cmp(&b.started).then_with(|| a.id.cmp(&b.id)));
        found
    }

    /// The agents a pane tells of, oldest first: each running one that works in
    /// another worktree than its session, and each finished one still on record.
    #[must_use]
    #[doc(hidden)]
    pub fn shown(&self) -> Vec<Subagent> {
        let mut found = self.list();
        found.retain(|it| {
            Registry::is_present(&self.root, &it.session)
                && !(it.runs() && self.is_beside_session(it))
        });
        found
    }

    /// Those of [`Subagents::shown`] in the worktree at `workdir`.
    #[must_use]
    pub fn shown_in(&self, workdir: &Path) -> Vec<Subagent> {
        let Ok(place) = Place::new(workdir, "") else {
            return Vec::new();
        };
        let mut found = self.shown();
        found.retain(|it| it.place.key == place.key);
        found
    }

    /// The ids of those running. One that cannot be read has not finished.
    fn running(&self) -> Result<Vec<String>> {
        let mut found = self.names()?;
        found.retain(|id| match self.get(id) {
            Some(agent) => agent.runs() && Registry::is_present(&self.root, &agent.session),
            None => self.dir.join(id).try_exists().unwrap_or(true),
        });
        Ok(found)
    }

    /// Whether the session that started `agent` works in the same worktree.
    #[must_use]
    pub(crate) fn is_beside_session(&self, agent: &Subagent) -> bool {
        self.is_beside(&agent.session, &agent.place)
    }

    fn is_beside(&self, session: &str, place: &Place) -> bool {
        self.session_place(session)
            .is_some_and(|it| it.key == place.key)
    }

    /// Where `session` works, as these take it.
    #[must_use]
    pub fn session_place(&self, session: &str) -> Option<Place> {
        match &self.directories {
            Some(directories) => Registry::place_now(&self.root, session, directories),
            None => Whereabouts::open(&self.root).get(session),
        }
    }

    /// Forget the finished agents whose worktree is gone, and those that finished
    /// where `last` did before it.
    fn tidy(&self, last: Option<&Subagent>) -> Result<()> {
        for agent in self.list().iter().filter(|it| !it.runs()) {
            let older =
                last.is_some_and(|last| last.id != agent.id && last.place.key == agent.place.key);
            if older || !agent.place.stands() {
                self.remove(&agent.id)?;
            }
        }
        Ok(())
    }

    fn names(&self) -> Result<Vec<String>> {
        let mut found = names_in(&self.dir)?;
        found.retain(|name| is_id(name));
        Ok(found)
    }

    fn put(&self, agent: &Subagent) -> Result<()> {
        let mut text = String::new();
        let _ = writeln!(text, "{AGENT_LINE}");
        let _ = writeln!(text, "key: {}", agent.place.key);
        let _ = writeln!(text, "started: {}", millis_of(agent.started));
        let finished = agent.finished.map(millis_of);
        let finished = finished.map_or_else(|| "no".to_owned(), |at| at.to_string());
        let _ = writeln!(text, "finished: {finished}");
        block(&mut text, "session", &agent.session);
        block(&mut text, "kind", &agent.kind);
        block(&mut text, "workdir", &agent.place.workdir.to_string_lossy());
        block(&mut text, "cwd", &agent.place.cwd);
        write_into(&self.dir, &self.dir.join(&agent.id), &text)
    }

    /// The agent in the file `id`, with the session it was started by.
    fn read(&self, id: &str) -> Option<Subagent> {
        let bytes = read_whole(&self.dir.join(id))?;
        let mut cursor = Cursor::over(&bytes);
        if cursor.line().ok()? != AGENT_LINE {
            return None;
        }
        let key = cursor.line().ok()?.strip_prefix("key: ")?.to_owned();
        let started = time_of(cursor.line().ok()?.strip_prefix("started: ")?)?;
        let finished = match cursor.line().ok()?.strip_prefix("finished: ")? {
            "no" => None,
            millis => Some(time_of(millis)?),
        };
        let session = cursor.block("session").ok()?;
        let kind = cursor.block("kind").ok()?;
        let workdir = PathBuf::from(cursor.block("workdir").ok()?);
        let cwd = cursor.block("cwd").ok()?;
        let known = cursor.at_end() && is_key(&key) && is_id(&session);
        known.then(|| Subagent {
            id: id.to_owned(),
            session,
            kind,
            task: self.task(id),
            place: Place { workdir, cwd, key },
            started,
            finished,
        })
    }
}

/// The running notes servers that answer a note sent from another worktree. One
/// from before that could not be told of such a note, so the pane asks here
/// before it offers a session.
///
/// Named by the socket a server shares with its session, which outlives a
/// `/clear` where the session's id does not.
#[derive(Debug, Clone)]
pub struct Servers {
    dir: PathBuf,
}

impl Servers {
    /// The servers under the state `root`. Creates nothing.
    #[must_use]
    pub fn open(root: &Path) -> Self {
        Self {
            dir: root.join(SESSIONS_DIR).join(SERVERS_DIR),
        }
    }

    /// Record that the server `process` of the session on `socket` is running. A
    /// session can have two, and one that ends leaves the other's record.
    ///
    /// # Errors
    ///
    /// The file cannot be written and moved into place.
    pub fn add(&self, socket: &str, process: u32) -> Result<()> {
        let mut text = String::new();
        let _ = writeln!(text, "{SERVER_LINE}");
        block(&mut text, "socket", socket);
        write_into(&self.dir, &self.file(socket, process)?, &text)
    }

    /// Whether the session on `socket` has such a server.
    #[must_use]
    #[doc(hidden)]
    pub fn answers(&self, socket: &str) -> bool {
        self.finished().any(|(_, held)| held == socket)
    }

    /// Forget the server `process` of the session on `socket`. One never recorded
    /// is not an error.
    ///
    /// # Errors
    ///
    /// The file exists and cannot be removed.
    pub fn remove(&self, socket: &str, process: u32) -> Result<()> {
        remove_if_present(&self.file(socket, process)?)
    }

    /// Whether the server `process` of the session on `socket` is recorded.
    #[must_use]
    pub fn has(&self, socket: &str, process: u32) -> bool {
        self.file(socket, process).is_ok_and(|file| file.is_file())
    }

    /// Forget the servers recorded longer than `aged` ago whose socket is not
    /// `there`: one that was killed does not remove its own record, and one just
    /// started can be recorded before its session has bound the socket.
    pub fn sweep(&self, aged: Duration, mut there: impl FnMut(&str) -> bool) {
        for (file, socket) in self.listed() {
            if is_aged(&file, aged) && !there(&socket) {
                let _ = remove_if_present(&file);
            }
        }
    }

    /// Forget every server on `socket`, whose session is taken for gone. One that
    /// still runs records itself again.
    fn forget(&self, socket: &str) {
        for (file, held) in self.finished() {
            if held == socket {
                let _ = remove_if_present(&file);
            }
        }
    }

    /// [`Servers::listed`] without those still being written. One of those has
    /// another name a moment later, so counting it answers yes and then no.
    fn finished(&self) -> impl Iterator<Item = (PathBuf, String)> {
        let records = self.listed().into_iter();
        records.filter(|(file, _)| file.extension().is_none())
    }

    /// Each record and the socket it names, with any a killed server had not
    /// finished writing. One that cannot be read is no server.
    fn listed(&self) -> Vec<(PathBuf, String)> {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        entries
            .filter_map(|entry| {
                let path = entry.ok()?.path();
                let bytes = fs::read(&path).ok()?;
                let mut cursor = Cursor::over(&bytes);
                if cursor.line().ok()? != SERVER_LINE {
                    return None;
                }
                let socket = cursor.block("socket").ok()?.to_owned();
                cursor.at_end().then_some((path, socket))
            })
            .collect()
    }

    fn file(&self, socket: &str, process: u32) -> Result<PathBuf> {
        let name = socket_name(&self.dir, socket)?;
        Ok(self.dir.join(format!("{name}-{process}")))
    }
}

/// What a file in `dir` about `socket` is named, as a socket's own name can hold
/// any character.
fn socket_name(dir: &Path, socket: &str) -> Result<String> {
    crate::git::sha1_hex(socket.as_bytes())
        .map_err(|why| Error::session(dir, io::Error::other(why)))
}

/// Which session each one that a `/clear` ended goes on as. The same agent has a
/// new id then, so a note with the old one is with the new one. Only this says
/// so: no note changes, and forgetting it gives the old session its notes back.
#[derive(Debug, Clone)]
pub struct Lineage {
    dir: PathBuf,
    root: PathBuf,
}

impl Lineage {
    /// The lineage under the state `root`. Creates nothing.
    #[must_use]
    pub fn open(root: &Path) -> Self {
        Self {
            dir: root.join(SESSIONS_DIR).join(LINEAGE_DIR),
            root: root.to_path_buf(),
        }
    }

    /// This process's turn at the lineage, until the value is dropped. A hook takes
    /// one over all it does, since both hooks of a `/clear` can run at once and
    /// each reads what the other writes. Taking a second while holding one waits
    /// for itself. `None` goes ahead without: another kept its turn past `wait`,
    /// the file system has no locks, or nothing was recorded yet and this does not
    /// `create`.
    #[must_use]
    pub fn turn(&self, create: bool, wait: Duration) -> Option<fs::File> {
        if create {
            fs::create_dir_all(&self.dir).ok()?;
        } else if !self.dir.is_dir() {
            return None;
        }
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.dir.join(TURN_FILE))
            .ok()?;
        let until = Instant::now() + wait;
        loop {
            match file.try_lock() {
                Ok(()) => return Some(file),
                Err(fs::TryLockError::WouldBlock) if Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(_) => return None,
            }
        }
    }

    /// Record that `old` goes on as `new`.
    ///
    /// # Errors
    ///
    /// Either is not a session id, or the file cannot be written and moved into
    /// place.
    pub fn put(&self, old: &str, new: &str) -> Result<()> {
        checked_id(&self.dir, old)?;
        checked_id(&self.dir, new)?;
        // `new` is the one running, so it goes on as nothing.
        self.forget(new)?;
        self.write(&self.dir.join(old), new)
    }

    /// Forget that `session` went on as another: it runs again as itself.
    ///
    /// # Errors
    ///
    /// The session is not a session id, or the file exists and cannot be removed.
    pub fn forget(&self, session: &str) -> Result<()> {
        checked_id(&self.dir, session)?;
        remove_if_present(&self.dir.join(session))
    }

    /// Whether `session` went on as another after `then`, so that what began before
    /// is out of date.
    #[must_use]
    pub fn went_on_since(&self, session: &str, then: SystemTime) -> bool {
        let link = is_id(session).then(|| self.dir.join(session));
        let written = link.and_then(|link| fs::metadata(link).ok()?.modified().ok());
        written.is_some_and(|at| at > then)
    }

    /// What `session` goes on as, through every `/clear` since: itself when there
    /// was none.
    #[must_use]
    pub fn now(&self, session: &str) -> String {
        last_of(session, |session| self.next(session))
    }

    /// The sessions that go on as `session`, without itself.
    #[must_use]
    #[doc(hidden)]
    pub fn before(&self, session: &str) -> Vec<String> {
        ends_at(&self.links(), session)
    }

    /// Forget each that no note needs: what it goes on as is not registered, and
    /// neither that one nor any that goes on as it was sent one. And each `/clear` recorded longer
    /// than `aged` ago that no session went on from.
    pub fn sweep(&self, aged: Duration) {
        let sent = |session: &String| {
            SentFrom::open(&self.root, session).is_ok_and(|sent| sent.dir().exists())
        };
        let links = self.links();
        for old in links.keys() {
            let now = last_of(old, |session| links.get(session).cloned());
            let live = Registry::of_session(&self.root, &now)
                .is_some_and(|registry| registry.get(&now).is_some());
            if !live && !sent(&now) && !ends_at(&links, &now).iter().any(sent) {
                let _ = self.forget(old);
            }
        }
        for entry in fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let file = entry.path();
            if file.extension().is_some_and(|ext| ext == CLEARED_EXT) && is_aged(&file, aged) {
                let _ = remove_if_present(&file);
            }
        }
    }

    /// The sessions a `/clear` ended within `recent` and what each goes on as, until
    /// that one is registered.
    fn awaited(&self, recent: Duration) -> Result<HashSet<String>> {
        let mut found = HashSet::new();
        for name in names_in(&self.dir)? {
            let file = self.dir.join(name);
            let marks = file.extension().is_some_and(|ext| ext == CLEARED_EXT);
            if !marks || is_aged(&file, recent) {
                continue;
            }
            if let Some(old) = self.read(&file) {
                found.extend([self.now(&old), old]);
            } else if file.try_exists().unwrap_or(true) {
                let why = io::Error::from(io::ErrorKind::InvalidData);
                return Err(Error::session(&file, why));
            }
        }
        Ok(found)
    }

    /// Whether `session` went on as no other. False where that cannot be read.
    pub(crate) fn is_last(&self, session: &str) -> bool {
        let there = |file: PathBuf| file.try_exists().unwrap_or(true);
        is_id(session) && !there(self.dir.join(session))
    }

    /// The session a `/clear` ended on `socket`, until the next one there is
    /// known.
    #[must_use]
    pub fn cleared(&self, socket: &str) -> Option<String> {
        self.read(&self.cleared_file(socket).ok()?)
    }

    /// Record that a `/clear` ended `session` on `socket`.
    ///
    /// # Errors
    ///
    /// The file cannot be written and moved into place.
    pub fn put_cleared(&self, socket: &str, session: &str) -> Result<()> {
        self.write(&self.cleared_file(socket)?, session)
    }

    /// Forget the session a `/clear` ended on `socket`.
    ///
    /// # Errors
    ///
    /// The file exists and cannot be removed.
    pub fn forget_cleared(&self, socket: &str) -> Result<()> {
        remove_if_present(&self.cleared_file(socket)?)
    }

    /// What `session` went on as, when a `/clear` ended it.
    #[must_use]
    pub fn next(&self, session: &str) -> Option<String> {
        checked_id(&self.dir, session).ok()?;
        self.read(&self.dir.join(session))
    }

    /// Every session recorded, and the one it goes on as.
    fn links(&self) -> HashMap<String, String> {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return HashMap::new();
        };
        entries
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter_map(|name| {
                let next = self.next(&name)?;
                Some((name, next))
            })
            .collect()
    }

    /// The extension keeps it from being read as a session's.
    fn cleared_file(&self, socket: &str) -> Result<PathBuf> {
        let name = socket_name(&self.dir, socket)?;
        Ok(self.dir.join(format!("{name}.{CLEARED_EXT}")))
    }

    fn read(&self, file: &Path) -> Option<String> {
        let bytes = read_whole(file)?;
        let mut cursor = Cursor::over(&bytes);
        let known = cursor.line().ok()? == LINEAGE_LINE;
        let session = cursor.block("session").ok()?;
        (known && cursor.at_end() && is_id(&session)).then_some(session)
    }

    fn write(&self, file: &Path, session: &str) -> Result<()> {
        let mut text = String::new();
        let _ = writeln!(text, "{LINEAGE_LINE}");
        block(&mut text, "session", session);
        write_into(&self.dir, file, &text)
    }
}

/// The last session `next` leads to from `session`.
fn last_of(session: &str, next: impl Fn(&str) -> Option<String>) -> String {
    let mut seen = vec![session.to_owned()];
    while let Some(next) = seen.last().and_then(|last| next(last)) {
        if seen.contains(&next) {
            break;
        }
        seen.push(next);
    }
    seen.pop().unwrap_or_default()
}

/// The sessions in `links` that lead to `session`.
fn ends_at(links: &HashMap<String, String>, session: &str) -> Vec<String> {
    let last = |old: &String| last_of(old, |session| links.get(session).cloned());
    let found = links
        .keys()
        .filter(|old| *old != session && last(old) == session);
    found.cloned().collect()
}

/// Whether `file` was written `aged` ago or longer.
fn is_aged(file: &Path, aged: Duration) -> bool {
    let written = fs::metadata(file).and_then(|meta| meta.modified());
    written.is_ok_and(|at| at.elapsed().is_ok_and(|age| age >= aged))
}

/// What `dir` holds, by name. One that is not there holds nothing.
fn names_in(dir: &Path) -> Result<Vec<String>> {
    let failed = |source| Error::session(dir, source);
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => return Err(failed(source)),
    };
    let mut found = Vec::new();
    for entry in entries {
        found.extend(entry.map_err(failed)?.file_name().into_string());
    }
    Ok(found)
}

/// Whether `name` is a worktree key: forty hex digits.
fn is_key(name: &str) -> bool {
    name.len() == 40 && name.bytes().all(|b| b.is_ascii_hexdigit())
}

/// An error unless `session` is an id the registry can name a file after.
fn checked_id(dir: &Path, session: &str) -> Result<()> {
    if is_id(session) {
        return Ok(());
    }
    let why = io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("{session:?} is not a session id"),
    );
    Err(Error::session(dir, why))
}

/// Write `text` to `done` in `dir` through a private temporary moved into
/// place, so a reader sees the old file or the new one and never part of one.
fn write_into(dir: &Path, done: &Path, text: &str) -> Result<()> {
    fs::create_dir_all(dir).map_err(|source| Error::session(dir, source))?;
    let stem = done.file_name().unwrap_or_default().to_string_lossy();
    let tmp = dir.join(temp_name(&stem));
    write_private(&tmp, text).map_err(|source| Error::session(&tmp, source))?;
    steadily(done, || fs::rename(&tmp, done)).map_err(|source| {
        let _ = fs::remove_file(&tmp);
        Error::session(done, source)
    })
}

/// What `path` holds, or `None` when it is not there or stays unreadable.
fn read_whole(path: &Path) -> Option<Vec<u8>> {
    steadily(path, || fs::read(path)).ok()
}

/// `work`, tried again for a moment when it fails for any reason but a missing
/// file: Windows refuses a file that another process is replacing. Where that did
/// not help for `path`, this thread tries it once from then on, since the pane
/// draws on one.
fn steadily<T>(path: &Path, mut work: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    thread_local!(static GAVE_UP: RefCell<HashSet<PathBuf>> = RefCell::default());
    let failed = |done: &io::Result<T>| {
        let why = done.as_ref().err();
        why.is_some_and(|why| why.kind() != io::ErrorKind::NotFound)
    };
    let mut done = work();
    if !failed(&done) {
        return done;
    }
    if GAVE_UP.with_borrow(|paths| paths.contains(path)) {
        return done;
    }
    for _ in 0..STEADY_TRIES {
        std::thread::sleep(STEADY_WAIT);
        done = work();
        if !failed(&done) {
            return done;
        }
    }
    GAVE_UP.with_borrow_mut(|paths| paths.insert(path.to_owned()));
    done
}

/// Remove the file at `path`. One already gone is not an error.
fn remove_if_present(path: &Path) -> Result<()> {
    match steadily(path, || fs::remove_file(path)) {
        Ok(()) => Ok(()),
        Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(Error::session(path, source)),
    }
}

/// Write the file, readable by nobody else where the platform has modes.
///
/// The mode is set as the file is created rather than after it is written: the
/// token is the whole of the authority the file carries, and a chmod after the
/// write leaves a window in which anyone on the machine can read it. Windows has
/// no modes and inherits a per-user root instead.
fn write_private(path: &Path, text: &str) -> io::Result<()> {
    use std::io::Write as _;

    let mut file = create_private(path)?;
    file.write_all(text.as_bytes())
}

/// The name carries this process and a counter, so an existing one is a
/// collision worth failing on rather than a file to write over. Only the mode
/// differs by platform.
#[cfg(unix)]
fn create_private(path: &Path) -> io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt as _;

    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

#[cfg(not(unix))]
fn create_private(path: &Path) -> io::Result<fs::File> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
}

/// The file: a version line, the two fields that cannot hold a newline, then
/// the socket and the token announced with their byte lengths, so a path or a
/// token cannot forge a header and a file cut short announces more bytes than
/// follow.
fn encode(registration: &Registration) -> String {
    let secs = registration
        .written
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs();
    let mut out = String::new();
    // Writing to a String cannot fail, so the results are discarded.
    let _ = writeln!(out, "{VERSION_LINE}");
    let _ = writeln!(out, "session: {}", registration.session);
    let _ = writeln!(out, "written: {secs}");
    block(&mut out, "socket", &registration.socket);
    block(&mut out, "token", &registration.token);
    out
}

/// One field announced with its byte length, as `Cursor::block` reads it back.
fn block(out: &mut String, name: &str, text: &str) {
    // Writing to a String cannot fail.
    let _ = writeln!(out, "{name} {}", text.len());
    out.push_str(text);
    out.push('\n');
}

/// Parse one file, or `None` when it is not one this version can trust. The
/// fields are in the order [`encode`] writes them, since nothing but that
/// function writes this file. Nothing in a file, however large a number it
/// names, may panic: a corrupt registration costs that session and never the
/// process.
fn decode(bytes: &[u8]) -> Option<Registration> {
    let mut cursor = Cursor::over(bytes);
    if cursor.line().ok()? != VERSION_LINE {
        return None;
    }
    let session = cursor.line().ok()?.strip_prefix("session: ")?.to_owned();
    if !is_id(&session) {
        return None;
    }
    let secs: u64 = cursor
        .line()
        .ok()?
        .strip_prefix("written: ")?
        .parse()
        .ok()?;
    let socket = cursor.block("socket").ok()?;
    let token = cursor.block("token").ok()?;
    if !cursor.at_end() {
        return None;
    }
    Some(Registration {
        session,
        socket,
        token,
        // Checked: adding to a `SystemTime` panics on overflow, and this number
        // came off the disk.
        written: UNIX_EPOCH.checked_add(Duration::from_secs(secs))?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gives_up_retrying() {
        let tries = std::cell::Cell::new(0);
        let refused = || {
            tries.set(tries.get() + 1);
            Err::<(), _>(io::Error::from(io::ErrorKind::PermissionDenied))
        };
        let (bad, other) = (Path::new("bad"), Path::new("other"));
        assert!(steadily(bad, refused).is_err());
        assert_eq!(tries.replace(0), STEADY_TRIES + 1);
        assert!(steadily(bad, refused).is_err());
        assert_eq!(tries.replace(0), 1, "a pane would sleep for every note");
        assert!(steadily(other, refused).is_err());
        assert_eq!(tries.get(), STEADY_TRIES + 1, "one file is not every file");
    }
}
