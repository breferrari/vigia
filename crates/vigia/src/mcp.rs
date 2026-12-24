//! `vigia mcp`: the notes store served to the agent over stdio (`SPEC.md`
//! §11.2 B21).
//!
//! One JSON-RPC message per line in, at most one out, hand-rolled over
//! `serde_json`. The `initialize` handshake revisions are what Claude Code
//! speaks to a stdio server; a client on the per-request revision probes
//! `server/discover` first and falls back to the handshake on the
//! method-not-found it gets here, which is the answer its fallback rule names.

use std::fs;
use std::io::{self, BufRead, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use vigia_core::{
    CONTEXT, Changed, Directories, FileDiff, Frame, Holder, Hunk, LineKind, Lineage, Listing, Note,
    Placement, Registration, Registry, SentFrom, Servers, Side, Status, Store, StoreWatch,
    Subagent, Subagents, Whereabouts, Worktree, first_of, names_a_record, resolve, run_of,
};

use crate::config::{self, Config};
use crate::notes;
use crate::state;
use crate::{VERSION, post, process, worked};

/// The handshake revisions this server speaks, oldest first. The shapes it
/// sends are the same in every one of them.
pub const PROTOCOL_VERSIONS: [&str; 4] = ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];

/// The one resource, which reads as the default listing.
pub const RESOURCE_URI: &str = "vigia://notes";

/// The variable Claude Code sets in a stdio server's environment to the
/// project root, which is where the pane was started.
pub const PROJECT_VAR: &str = "CLAUDE_PROJECT_DIR";

/// What the client is told the server is for, in the handshake.
const INSTRUCTIONS: &str = "vigia is the live diff monitor in the reader's other pane. A note the \
                            reader pins to a line of the diff is here: call notes, act on the code \
                            it points at, then resolve it by id with one line saying what you did, \
                            or why you declined. Ask only if a note is unclear, in your own \
                            session: the reader cannot answer in the pane. When you start work in \
                            a worktree other than the one this session was launched in, call \
                            worktree with its path, and again after a resume: notes pinned there \
                            then reach you. A subagent passes agent: true with it, or it would \
                            move the session that started it.";

const LIST_CHANGED: &str = r#"{"jsonrpc":"2.0","method":"notifications/resources/list_changed"}"#;

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const INTERNAL_ERROR: i64 = -32603;
const RESOURCE_NOT_FOUND: i64 = -32002;

/// What an agent is told beside the notes sent to it from other worktrees.
const AWAY: &str = "The reader sent you these from worktrees other than the one you work in. Use \
                    absolute paths there. If you cannot read or edit there, reply with the reason \
                    and leave the note open.";

/// The server over one worktree's store, or the one sentence that says why
/// there is none. Never fails to open: a client that spawned it deserves an
/// answer to every request, and the sentence is the answer.
pub struct Server {
    site: Result<Site, String>,
    /// The session this server runs for, when the client names it.
    follows: Option<Follows>,
    /// The session the call in hand is for, or empty where the client names
    /// none: it has the notes sent to no agent in particular.
    session: String,
    /// The site moved since [`Server::take_moved`] last asked.
    moved: bool,
    /// The state root, for a site opened with no session to follow.
    root: Option<PathBuf>,
    /// The view defaults every site is opened with.
    config: Config,
    /// The config file did not parse, so the unstaged diff is read alone.
    notice: Option<String>,
    /// Whether `initialize` has been answered, after which the store's changes
    /// may be announced.
    initialised: bool,
}

/// What a server needs to answer: the worktree, its store, and the view
/// defaults that decide what the frame walks.
struct Site {
    worktree: Worktree,
    /// The worktree root, canonical, as a session's place names it.
    canonical: PathBuf,
    store: Store,
    /// The stores served before this one, where a note listed then still is.
    left: Vec<Store>,
    config: Config,
}

/// The session a server follows, and the state root its place and its stores
/// are kept under.
struct Follows {
    /// The session the client named when it started the server, if it named one.
    session: Option<String>,
    /// The socket in the server's own environment, which outlives a `/clear`
    /// where the session's id does not.
    socket: Option<String>,
    directories: Directories,
    root: PathBuf,
    /// A place that could not be opened, not tried again until the session
    /// moves somewhere else.
    stuck: Option<PathBuf>,
    /// The worktree the server started on, canonical: served again when the
    /// session has no place, as after its end.
    home: Option<PathBuf>,
}

/// A server recorded as one that answers from any worktree. Dropped, it is not.
#[derive(Debug)]
pub struct Offered(Arc<Mutex<Option<Record>>>);

/// The record of a server, taken when it ends.
///
/// Under one lock with the watch on the server's place, which writes it again
/// too: on Linux and Windows a running callback outlives its watch, and could
/// write the record after its removal.
#[derive(Debug)]
struct Record {
    servers: Servers,
    socket: String,
}

/// Write the record again if it was swept: a busy session can look gone.
fn keep(record: &Mutex<Option<Record>>) {
    let record = record.lock().unwrap_or_else(PoisonError::into_inner);
    let process = std::process::id();
    if let Some(Record { servers, socket }) = &*record
        && !servers.has(socket, process)
    {
        let _ = servers.add(socket, process);
    }
}

impl Drop for Offered {
    fn drop(&mut self) {
        let mut record = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(Record { servers, socket }) = record.take() {
            let _ = servers.remove(&socket, std::process::id());
        }
    }
}

/// A JSON-RPC failure: the code and its message.
type Refused = (i64, String);

impl Server {
    /// A server for the worktree at `project`, or the working directory when
    /// there is none, reading the environment through `env` the way the pane
    /// does.
    #[must_use]
    pub fn open(project: Option<&Path>, env: impl Fn(&str) -> Option<String>) -> Self {
        let project = project.map_or_else(|| PathBuf::from("."), Path::to_path_buf);
        let (config, notice) = match config::from_env(&env) {
            Ok(config) => (config, None),
            Err(e) => (
                Config::default(),
                Some(format!("{e}; reading the unstaged diff alone")),
            ),
        };
        let root = state::state_root(cfg!(windows), &env);
        // Observed in the server's environment, not documented.
        let (session, socket) = (env(SESSION_VAR), env(SOCKET_VAR));
        let socket = socket.filter(|socket| !socket.is_empty());
        let follows = root
            .clone()
            .filter(|_| session.is_some() || socket.is_some())
            .map(|root| Follows {
                session,
                socket,
                directories: process::directories(),
                root,
                stuck: None,
                home: None,
            });
        let site = Site::open(&project, root.as_deref(), &config);
        let mut follows = follows;
        if let (Some(follows), Ok(site)) = (&mut follows, &site) {
            follows.home = Some(site.canonical.clone());
        }
        Self {
            site,
            follows,
            session: String::new(),
            root,
            moved: false,
            config,
            notice,
            initialised: false,
        }
    }

    /// Serve the worktree the session was last placed in, when that is not
    /// the one served. Costs three small reads and a connect when nothing moved.
    fn follow_session(&mut self) {
        let Some(follows) = &mut self.follows else {
            return;
        };
        let now = follows.now();
        self.session = now.clone().unwrap_or_default();
        let place = now
            .and_then(|session| Registry::place_now(&follows.root, &session, &follows.directories));
        let Some(wanted) = place
            .map(|place| place.workdir)
            .or_else(|| follows.home.clone())
        else {
            return;
        };
        let served = self.site.as_ref().ok().map(|site| &site.canonical);
        if served == Some(&wanted) {
            follows.stuck = None;
            return;
        }
        if follows.stuck.as_ref() == Some(&wanted) {
            return;
        }
        match Site::open(&wanted, Some(&follows.root), &self.config) {
            Ok(site) => {
                follows.stuck = None;
                self.serve_site(site);
            }
            // The server stays where it was.
            Err(_) => follows.stuck = Some(wanted),
        }
    }

    /// Serve `site` from here on, keeping the stores served before it in
    /// the same repository.
    fn serve_site(&mut self, mut site: Site) {
        let before = std::mem::replace(&mut self.site, Err(String::new()));
        // A session can leave a repository when it was launched in none.
        if let Ok(before) = before
            && before.worktree.same_repository(&site.worktree)
        {
            site.left = before.left;
            site.left.push(before.store);
            site.left.retain(|store| store.dir() != site.store.dir());
        }
        self.site = Ok(site);
        self.moved = true;
    }

    /// The session's place file, when the server follows one: the loop watches
    /// it, so a move is announced before the agent next calls.
    #[must_use]
    pub fn place_file(&self) -> Option<PathBuf> {
        let follows = self.follows.as_ref()?;
        Whereabouts::open(&follows.root).file(&follows.now()?)
    }

    /// Whether the site moved since the last ask, so the loop re-arms its
    /// watch on the new store.
    pub fn take_moved(&mut self) -> bool {
        std::mem::take(&mut self.moved)
    }

    /// The store, when there is one to serve.
    #[must_use]
    pub fn store(&self) -> Option<&Store> {
        self.site.as_ref().ok().map(|site| &site.store)
    }

    /// Why every tool answers one sentence, when that is what they do.
    #[must_use]
    pub fn refusal(&self) -> Option<&str> {
        self.site.as_ref().err().map(String::as_str)
    }

    /// What the config file cost, when it did not parse.
    #[must_use]
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// The handshake's instructions, naming the worktree served or why there
    /// is none. A client that sets no project variable starts the server in
    /// its own directory, which can be another repository's.
    fn instructions(&self) -> String {
        match &self.site {
            Ok(site) => format!(
                "{INSTRUCTIONS} Notes here are for the worktree this session is working in. It \
                 started at {}, and notes names the worktree on every call.",
                site.worktree.workdir().display()
            ),
            Err(why) => format!("{INSTRUCTIONS} There are none to serve: {why}."),
        }
    }

    /// Whether the handshake has happened.
    #[must_use]
    pub fn initialised(&self) -> bool {
        self.initialised
    }

    /// One message in, at most one out: a request gets its response line, a
    /// notification and a response get nothing, and a line that is not JSON
    /// gets a parse error with no id, which is what JSON-RPC says to do.
    pub fn handle(&mut self, line: &str) -> Option<String> {
        if line.trim().is_empty() {
            return None;
        }
        let message: Value = match serde_json::from_str(line) {
            Ok(message) => message,
            Err(e) => {
                return Some(error_line(
                    Value::Null,
                    PARSE_ERROR,
                    &format!("parse error: {e}"),
                    None,
                ));
            }
        };
        // A batch is an array, and this revision of the protocol has none.
        if !message.is_object() {
            return Some(error_line(
                Value::Null,
                INVALID_REQUEST,
                "invalid request: not a single message",
                None,
            ));
        }
        // A response answers a request, and this server sends none.
        if message.get("result").is_some() || message.get("error").is_some() {
            return None;
        }
        let id = message.get("id").cloned();
        let method = message.get("method").and_then(Value::as_str);
        match (id, method) {
            (None, _) => None,
            (Some(id), None) => Some(error_line(
                id,
                INVALID_REQUEST,
                "invalid request: no method",
                None,
            )),
            (Some(id), Some(method)) => {
                let params = message.get("params").cloned().unwrap_or(Value::Null);
                Some(match self.request(method, &params) {
                    Ok(result) => result_line(id, result),
                    Err((code, why)) => {
                        let data = (code == RESOURCE_NOT_FOUND)
                            .then(|| json!({ "uri": params.get("uri").cloned() }));
                        error_line(id, code, &why, data)
                    }
                })
            }
        }
    }

    fn request(&mut self, method: &str, params: &Value) -> Result<Value, Refused> {
        match method {
            "initialize" => {
                self.initialised = true;
                Ok(initialize(params, &self.instructions()))
            }
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tools() })),
            "tools/call" => {
                self.follow_session();
                self.call(params)
            }
            "resources/list" => Ok(json!({ "resources": [resource()] })),
            "resources/read" => {
                self.follow_session();
                self.read(params)
            }
            other => Err((METHOD_NOT_FOUND, format!("method not found: {other}"))),
        }
    }

    /// Place the session in the worktree its agent says it works in, and serve
    /// that worktree from here on.
    fn declare(&mut self, args: &Value) -> Value {
        let Some(path) = string_arg(args, "path").map(PathBuf::from) else {
            return failed("worktree needs path, the absolute path of the worktree you work in");
        };
        if !path.is_absolute() {
            return failed(&format!(
                "{} is not an absolute path; pass the worktree's whole path",
                path.display()
            ));
        }
        let agent = match args.get("agent") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(agent)) => *agent,
            Some(other) => {
                return failed(&format!(
                    "worktree takes agent as a boolean and {other} is not one; pass true if \
                     another session started you, and leave it out if not"
                ));
            }
        };
        let named = match Worktree::discover(&path) {
            Ok(named) => named,
            Err(_) => return failed(&format!("{} is not inside a git worktree", path.display())),
        };
        if let Ok(site) = &self.site
            && !site.worktree.same_repository(&named)
        {
            return failed(&format!(
                "{} is in another repository than {}, where this session works",
                path.display(),
                site.worktree.workdir().display()
            ));
        }
        let workdir = named.workdir().to_path_buf();
        // Which agent called is in the hook after the call and not here, so that
        // hook does the rest.
        if agent {
            let shown = shown(&workdir);
            return answer(
                format!(
                    "Noted for you alone: the session that started you stays where it is. Where \
                     vigia's hooks are set up, notes pinned in {shown} reach you after your tool \
                     calls. Do not call notes: it lists that session's."
                ),
                json!({ "worktree": shown, "agent": true }),
            );
        }
        let session = self
            .follows
            .as_ref()
            .and_then(|follows| Some((follows, follows.now()?)));
        let reached = match session {
            Some((follows, session)) => match follows.declare(&session, &workdir) {
                Ok(reached) => reached,
                Err(e) => return failed(&format!("could not record the worktree: {e}")),
            },
            None => {
                match Site::open(&workdir, self.root.as_deref(), &self.config) {
                    Ok(site) => {
                        if let Some(follows) = &mut self.follows {
                            follows.home = Some(site.canonical.clone());
                        }
                        self.serve_site(site);
                    }
                    Err(why) => return failed(&why),
                }
                false
            }
        };
        self.follow_session();
        let shown = workdir.display();
        let said = if reached {
            format!("vigia has this session in {shown}. Notes pinned there reach it.")
        } else {
            format!(
                "notes now reads the notes pinned in {shown}. vigia cannot post them to this \
                 session, which has not registered: call notes to read them."
            )
        };
        answer(
            said,
            json!({ "worktree": shown.to_string(), "posted": reached }),
        )
    }

    fn call(&mut self, params: &Value) -> Result<Value, Refused> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| (INVALID_PARAMS, "tools/call needs a tool name".to_owned()))?;
        let args = params.get("arguments").cloned().unwrap_or(Value::Null);
        if name == "worktree" {
            return Ok(self.declare(&args));
        }
        // A tool this server does not have is a protocol error whatever the
        // site; a tool it has answers the site's sentence when there is none.
        Ok(match (name, &self.site) {
            ("notes", _) => {
                // Refused rather than coerced: the two answers differ by
                // whether the resolved notes are read or passed over, and a
                // client that meant one and was given the other has no way to
                // tell. Absent is the default and says nothing.
                let all = match args.get("all") {
                    None | Some(Value::Null) => false,
                    Some(Value::Bool(all)) => *all,
                    Some(other) => {
                        return Ok(failed(&format!(
                            "notes takes all as a boolean and {other} is not one; leave it out \
                             to list the open notes, or pass true to list the resolved ones too"
                        )));
                    }
                };
                match self.document(all) {
                    Ok(document) => answer(pretty(&document), document),
                    Err(why) => failed(&why),
                }
            }
            ("resolve" | "reply", site) => {
                let away = self.away().into_iter().map(|(_, store)| store);
                let stores = Stores {
                    own: site.iter().flat_map(Site::stores).collect(),
                    away: away.collect(),
                    agents: self.agents(),
                };
                match site {
                    Err(why) if stores.away.is_empty() && stores.agents.is_empty() => failed(why),
                    _ if name == "resolve" => resolve_note(&stores, &args, &self.session),
                    _ => reply_note(&stores, &args, &self.session),
                }
            }
            (other, _) => {
                return Err((
                    INVALID_PARAMS,
                    format!(
                        "unknown tool: {other}; the tools are notes, resolve, reply and worktree"
                    ),
                ));
            }
        })
    }

    /// What `notes` and the resource answer: the notes of the worktree served,
    /// then those sent to the session from any other. With no worktree to serve
    /// there can still be those.
    fn document(&self, all: bool) -> Result<Value, String> {
        let mut elsewhere = Vec::new();
        for (workdir, store) in self.away() {
            match listing_away(&workdir, &store, &self.config, all, &self.session) {
                Ok(Some(found)) => elsewhere.push(found),
                Ok(None) => {}
                Err(why) => elsewhere.push(json!({
                    "worktree": shown(&workdir),
                    "warnings": [why],
                })),
            }
        }
        let document = match &self.site {
            Ok(site) => site.listing(all, &self.session),
            Err(why) => Err(why.clone()),
        };
        let mut document = match document {
            Ok(document) => document,
            Err(why) if elsewhere.is_empty() => return Err(why),
            // Those are marked seen by now, so they are answered.
            Err(why) => json!({ "notes": [], "skipped": [], "warnings": [why] }),
        };
        if !elsewhere.is_empty() {
            document["elsewhere"] = json!({ "how": AWAY, "worktrees": elsewhere });
        }
        Ok(document)
    }

    /// The other worktrees the session was sent notes from, and their stores.
    fn away(&self) -> Vec<(PathBuf, Store)> {
        let root = self.follows.as_ref().map(|follows| &follows.root);
        root.map_or_else(Vec::new, |root| away(root, &self.session, self.store()))
    }

    /// The stores the session's agents may have a note in, with the id of each.
    fn agents(&self) -> Vec<(String, Store)> {
        let Some(root) = self.follows.as_ref().map(|follows| &follows.root) else {
            return Vec::new();
        };
        let mut agents = Subagents::open(root).list();
        agents.retain(|agent| agent.session == self.session);
        let stores = agents.iter().flat_map(|agent| {
            let stores = agent_stores(root, agent).into_iter();
            stores.map(|(_, store)| (agent.id.clone(), store))
        });
        stores.collect()
    }

    /// Tell the panes that the session can be sent a note from any worktree,
    /// until the value returned is dropped. `None` where the client names no
    /// session or socket, and no pane offers it one.
    #[must_use]
    pub fn offer(&self) -> Option<Offered> {
        let follows = self.follows.as_ref()?;
        let socket = follows.socket.clone()?;
        let servers = Servers::open(&follows.root);
        servers.add(&socket, std::process::id()).ok()?;
        Some(Offered(Arc::new(Mutex::new(Some(Record {
            servers,
            socket,
        })))))
    }

    /// The file written when a note sent to the session changes, for the loop
    /// to watch.
    #[must_use]
    pub fn bell(&self) -> Option<PathBuf> {
        let follows = self.follows.as_ref()?;
        Some(SentFrom::open(&follows.root, &follows.now()?).ok()?.bell())
    }

    fn read(&self, params: &Value) -> Result<Value, Refused> {
        let uri = params.get("uri").and_then(Value::as_str).unwrap_or("");
        if uri != RESOURCE_URI {
            return Err((RESOURCE_NOT_FOUND, format!("resource not found: {uri}")));
        }
        let document = self.document(false).map_err(|why| (INTERNAL_ERROR, why))?;
        Ok(json!({
            "contents": [{
                "uri": RESOURCE_URI,
                "mimeType": "application/json",
                "text": pretty(&document),
            }],
        }))
    }
}

/// Give `session` the notes in `workdir` that nobody read and whose agent has
/// ended, when it is the only one there. Only a hook does this, under `turn`, so
/// no other hook is halfway. What cannot be told waits for the next prompt.
fn take_over(
    root: &Path,
    workdir: &Path,
    session: &str,
    title: Option<String>,
    turn: Option<fs::File>,
) -> vigia_core::Result<()> {
    let store = Store::open(root, workdir)?;
    let left = |present| Ok(!store.left_by_ended(&store.list()?, present).is_empty());
    if !left(&Registry::present(root)?)? {
        return Ok(());
    }
    let Some(_turn) = turn.or_else(|| Lineage::open(root).turn(true, TURN_WAIT)) else {
        return Ok(());
    };
    let registry = Registry::open(root, workdir)?.reading(process::directories());
    if !registry.is_alone(session) {
        return Ok(());
    }
    let to = Holder {
        name: title.unwrap_or_else(|| crate::worktrees::session_name(session, 4)),
        session: session.to_owned(),
    };
    let mut present = Registry::present(root)?;
    present.insert(to.session.clone());
    store.take_ended(&to, &present)
}

/// The registration of `session`, wherever it is registered.
fn registered(root: &Path, session: &str) -> Option<Registration> {
    Registry::of_session(root, session)?.get(session)
}

impl Follows {
    /// The session now: the one registered last with this server's socket, as
    /// after a `/clear`, else what the one named at the start goes on as, unless
    /// that is another terminal's now.
    fn now(&self) -> Option<String> {
        let Some(socket) = self.socket.as_deref() else {
            let session = self.session.as_deref()?;
            return Some(Lineage::open(&self.root).now(session));
        };
        Registry::session_on(&self.root, socket)
            .or_else(|| Some(Lineage::open(&self.root).now(self.session.as_deref()?)))
            .filter(|session| registered(&self.root, session).is_none_or(|it| it.socket == socket))
    }

    /// Place the session in `workdir`, and say whether a note can be posted to
    /// it there. Its reported directory is kept, so only a move out of that one
    /// ends this.
    fn declare(&self, session: &str, workdir: &Path) -> vigia_core::Result<bool> {
        let _turn = Lineage::open(&self.root).turn(false, TURN_WAIT);
        let places = Whereabouts::open(&self.root);
        let before = places.get(session);
        let registry = match (&before, &self.home) {
            (Some(place), _) => Some(Registry::of_place(&self.root, place)),
            // Registered with no place: it is where it started.
            (None, Some(home)) => Some(Registry::open(&self.root, home)?),
            (None, None) => None,
        };
        // Where it is now: recording the directory it left would make its next
        // prompt look like a move.
        let now = Registry::place_now(&self.root, session, &self.directories);
        let cwd = now.map(|place| place.cwd).or_else(|| {
            let home = self.home.as_deref()?;
            Some(home.to_string_lossy().into_owned())
        });
        let cwd = cwd.unwrap_or_default();
        let registration = registry.as_ref().and_then(|it| it.get(session));
        let (Some(registry), Some(registration)) = (registry, registration) else {
            places.set(session, workdir, &cwd)?;
            return Ok(false);
        };
        let title = registry.title(session);
        place(
            &self.root,
            Some(registry),
            &registration,
            title.as_deref(),
            workdir,
            &cwd,
        )?;
        Ok(true)
    }
}

impl Site {
    fn open(project: &Path, root: Option<&Path>, config: &Config) -> Result<Self, String> {
        let worktree = Worktree::discover(project)
            .map_err(|e| format!("{} is not inside a git worktree: {e}", project.display()))?;
        let store = Store::open(root.ok_or_else(state::no_home)?, worktree.workdir())
            .map_err(|e| e.to_string())?;
        // The reader's state root, one directory per user, is made here so the
        // first note ever written on this machine can be announced: a watch
        // needs a directory on disk, and the store's own directory is still the
        // pane's first write. A root that cannot be made fails the first write
        // instead, which is reported there.
        if let Some(root) = store.dir().parent() {
            let _ = fs::create_dir_all(root);
        }
        let canonical = fs::canonicalize(worktree.workdir())
            .unwrap_or_else(|_| worktree.workdir().to_path_buf());
        Ok(Self {
            worktree,
            canonical,
            store,
            left: Vec::new(),
            config: config.clone(),
        })
    }

    /// The document `notes` and the resource answer: every note `session` may
    /// see placed against
    /// the diff as it is now, open ones marked seen, resolved ones passed over
    /// unless `all` asked to read them.
    ///
    /// A resolved file is left where it is. B21 has the reader watch the agent's
    /// line arrive before the note leaves, and nothing reachable from here knows
    /// whether a pane has drawn it yet: a resolve and the listing after it are
    /// one turn of the agent's loop, and a pane that was closed for either has
    /// not seen the note at all. The pane removes the file at the end of the
    /// departure it draws, which is the only place that knowledge exists.
    fn listing(&self, all: bool, session: &str) -> Result<Value, String> {
        let listing = self.store.list().map_err(|e| e.to_string())?;
        self.described(listing.of_session(session), all, session)
    }

    /// [`Site::listing`] for the notes in `listing`.
    fn described(&self, mut listing: Listing, all: bool, session: &str) -> Result<Value, String> {
        let mut frame = self.worktree.frame();
        // Only the run the file's toggle asks for. The `hide` pattern is not
        // armed here and that is a ruling rather than an omission: it says what
        // the pane draws, and a server has no pane. Armed, an agent asking about
        // a note on a hidden path would be told its file is out of the diff,
        // which is what a clean file looks like, when it is merely out of sight.
        frame.show_staged(self.config.staged);
        frame
            .advance_whole()
            .map_err(|e| format!("could not read the diff: {e}"))?;
        let mut notes = Vec::new();
        let mut warnings = Vec::new();
        for note in &mut listing.notes {
            if note.status == Status::Resolved {
                if all {
                    notes.push(self.describe(&mut frame, note));
                }
                continue;
            }
            if note.status == Status::Open {
                let seen = |note: &mut Note| {
                    if note.status == Status::Open {
                        note.status = Status::Seen;
                    }
                };
                match self.store.change_as(&note.id, session, seen) {
                    // Resolved by another agent since the listing read it.
                    Ok(Changed::Done(now)) if now.status == Status::Resolved => continue,
                    Ok(Changed::Done(now)) => *note = *now,
                    // Withdrawn by the reader or sent to another agent since.
                    Ok(Changed::Elsewhere(_) | Changed::Gone) => continue,
                    Err(e) => {
                        warnings.push(format!("could not mark {} seen: {e}", note.id));
                        // It may have just been sent to another agent.
                        if self.store.holder(&note.id).is_err() {
                            continue;
                        }
                    }
                }
            }
            notes.push(self.describe(&mut frame, note));
        }
        let skipped: Vec<Value> = listing
            .skipped
            .iter()
            .map(|(path, why)| json!({ "file": path.display().to_string(), "why": why }))
            .collect();
        Ok(json!({
            "worktree": shown(self.worktree.workdir()),
            "notes": notes,
            "skipped": skipped,
            "warnings": warnings,
        }))
    }

    /// One note as the agent reads it: the anchor as stored, where the line
    /// is now, and the lines around it.
    fn describe(&self, frame: &mut Frame, note: &Note) -> Value {
        described_at(note, &self.place(frame, note))
    }

    /// Where the note's line is in the diff `frame` holds, by the pane's own
    /// rules: the file is looked for under every path it answers to, and a
    /// file under none of them leaves the note adrift. A path in both runs is
    /// two entries, and the anchor carries no run, so the note is placed
    /// against the run its line resolves best in, the unstaged one first.
    fn place(&self, frame: &mut Frame, note: &Note) -> Placed {
        let indices: Vec<usize> = (0..frame.files().len())
            .filter(|&index| frame.files()[index].paths().any(|path| path == note.path))
            .collect();
        if indices.is_empty() {
            let context = match note.side {
                Side::New => self.around(&note.path, note.line),
                Side::Old => Vec::new(),
            };
            return Placed::adrift(context);
        }
        let at = run_of(frame, &indices, &[note])[0];
        match frame.diff(at) {
            Ok((change, diff)) => {
                let path = change.path.clone();
                self.placed_in(path, diff, note)
            }
            // A diff the frame cannot read is still a file in the diff, which the
            // pane draws with its reason and the note under its heading as gone.
            Err(_) => Placed {
                placement: Some(Placement::Gone),
                current_path: Some(frame.files()[at].path.clone()),
                ..Placed::adrift(Vec::new())
            },
        }
    }

    /// The note placed against one file's diff, listed under `current_path`.
    fn placed_in(&self, current_path: String, diff: &FileDiff, note: &Note) -> Placed {
        let rows = diff.rows_on(note.side);
        let placement = resolve(note, &rows);
        let current_line = match placement {
            Placement::At(number) | Placement::Moved(number) => Some(number),
            Placement::Changed => Some(note.line),
            Placement::Gone => None,
        };
        let current_text = current_line.and_then(|number| {
            rows.iter()
                .find(|(at, _)| *at == number)
                .map(|(_, text)| (*text).to_owned())
        });
        // A removed line is nowhere but the index side of the diff, so its
        // neighbours come from there; a line on the working-tree side has the
        // file itself around it.
        let centre = current_line.unwrap_or(note.line);
        let context = match note.side {
            Side::New => self.around(&current_path, centre),
            Side::Old => around_old(diff, centre),
        };
        let first = note.first.as_ref().and_then(|start| {
            first_of(note, &diff.rows_on(start.side), placement).map(|at| (start.side, at))
        });
        let lines = match (first, current_line) {
            (Some((side, at)), Some(to)) => range_lines(diff, (side, at.line), (note.side, to)),
            _ => Vec::new(),
        };
        Placed {
            placement: Some(placement),
            current_line,
            current_text,
            current_path: Some(current_path),
            context,
            first_line: first.map(|(_, at)| at.line),
            first_changed: first.is_some_and(|(_, at)| at.changed),
            lines,
        }
    }

    /// The store served, then those served before it.
    fn stores(&self) -> impl Iterator<Item = &Store> {
        std::iter::once(&self.store).chain(&self.left)
    }

    /// The working-tree lines around `centre`, which the pane's own rung reads
    /// the same way.
    fn around(&self, path: &str, centre: u32) -> Vec<(u32, String)> {
        notes::around(self.worktree.workdir(), path, centre)
    }
}

/// Where a note an agent answers may be.
struct Stores<'a> {
    /// The worktree it works in, then those it worked in before.
    own: Vec<&'a Store>,
    /// The other worktrees it was sent notes from, where a note for anybody is
    /// not this agent's.
    away: Vec<Store>,
    /// The worktrees its agents work or finished in, with each agent's id.
    agents: Vec<(String, Store)>,
}

fn resolve_note(stores: &Stores<'_>, args: &Value, session: &str) -> Value {
    let Some(id) = string_arg(args, "id") else {
        return failed("resolve needs the note's id, which notes lists");
    };
    let Some(line) = string_arg(args, "note") else {
        return failed(
            "resolve needs a note: one line saying what you did, which the reader watches \
             arrive under theirs",
        );
    };
    rewrite(stores, &id, session, |note| {
        note.status = Status::Resolved;
        note.reply = Some(line);
        format!("resolved {} on {}:{}", note.id, note.path, note.line)
    })
}

fn reply_note(stores: &Stores<'_>, args: &Value, session: &str) -> Value {
    let Some(id) = string_arg(args, "id") else {
        return failed("reply needs the note's id, which notes lists");
    };
    let Some(text) = string_arg(args, "text") else {
        return failed("reply needs the text to draw under the note");
    };
    rewrite(stores, &id, session, |note| {
        if note.status == Status::Open {
            note.status = Status::Seen;
        }
        note.reply = Some(text);
        format!("replied on {} at {}:{}", note.id, note.path, note.line)
    })
}

/// Change the note `id` and write it back, or say that there is no such
/// note, which is not an error: the reader may have withdrawn it, or a
/// listing pruned it. Nor is a note the reader sent to another agent, which
/// is told apart so this one stops work on it.
fn rewrite(
    stores: &Stores<'_>,
    id: &str,
    session: &str,
    change: impl FnOnce(&mut Note) -> String,
) -> Value {
    let holds = |store: &&Store| matches!(store.get(id), Ok(Some(_)));
    let sent = |store: &&Store| !matches!(store.holder(id), Ok(None));
    let store = stores
        .own
        .iter()
        .copied()
        .find(holds)
        .or_else(|| stores.away.iter().find(|store| holds(store) && sent(store)))
        .or_else(|| {
            let mut started = stores.agents.iter().map(|(_, store)| store);
            started.find(holds)
        })
        .or_else(|| stores.own.first().copied());
    let gone = || {
        answer(
            format!("no such note: {id}"),
            json!({ "id": id, "found": false }),
        )
    };
    let Some(store) = store else {
        return gone();
    };
    // A note with one of its agents is answered as that agent: they share this
    // server, which cannot tell who calls.
    let holder = store.holder(id).ok().flatten();
    let holder = holder.filter(|it| stores.agents.iter().any(|(id, _)| *id == it.session));
    let session = holder.as_ref().map_or(session, |it| it.session.as_str());
    let root = store.dir().parent();
    let found = |session: &str| {
        root.is_some_and(|root| {
            let agent = || Subagents::open(root).get(session).filter(Subagent::runs);
            registered(root, session).is_some() || agent().is_some()
        })
    };
    let mut said = String::new();
    match store.change_as(id, session, |note| said = change(note)) {
        Ok(Changed::Done(note)) => answer(
            said,
            json!({ "id": id, "found": true, "status": note.status.name() }),
        ),
        Ok(Changed::Elsewhere(holder)) => answer(
            if found(&holder.session) {
                format!(
                    "{id} is with {} now, another session, so stop any work on it",
                    holder.name
                )
            } else {
                format!(
                    "{id} was sent to {}, a session vigia no longer finds. \
                     The reader can send it to this one",
                    holder.name
                )
            },
            json!({ "id": id, "found": false, "with": holder.name }),
        ),
        Ok(Changed::Gone) => gone(),
        Err(e) => failed(&format!("the store refused the write: {e}")),
    }
}

/// The index-side lines the diff holds within [`CONTEXT`] of `centre`.
fn around_old(diff: &FileDiff, centre: u32) -> Vec<(u32, String)> {
    diff.hunks
        .iter()
        .flat_map(Hunk::positions)
        .filter(|(old, _, line)| line.kind != LineKind::Added && old.abs_diff(centre) <= CONTEXT)
        .map(|(old, _, line)| (old, line.text.clone()))
        .collect()
}

/// The text of every line from `first` to `last`, in hunk order; empty off one
/// hunk.
fn range_lines(diff: &FileDiff, first: (Side, u32), last: (Side, u32)) -> Vec<String> {
    diff.range(first, last)
        .map(|lines| lines.iter().map(|(_, _, line)| line.text.clone()).collect())
        .unwrap_or_default()
}

/// `note` as the agent reads it, found at `placed`.
fn described_at(note: &Note, placed: &Placed) -> Value {
    let (placement, line_changed) = match placed.placement {
        Some(Placement::At(_)) => ("at", false),
        Some(Placement::Moved(_)) => ("moved", false),
        Some(Placement::Changed) => ("changed", true),
        Some(Placement::Gone) => ("gone", false),
        None => ("adrift", false),
    };
    let written = note
        .written
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let context: Vec<Value> = placed
        .context
        .iter()
        .map(|(line, text)| json!({ "line": line, "text": text }))
        .collect();
    json!({
        "id": note.id,
        "path": note.path,
        "side": note.side.name(),
        "line": note.line,
        "text": note.text,
        "first_line": note.first.as_ref().map(|first| first.line),
        "first_text": note.first.as_ref().map(|first| &first.text),
        "body": note.body,
        "status": note.status.name(),
        "reply": note.reply,
        "written": written,
        "placement": placement,
        "resolves": placed.current_line.is_some(),
        "line_changed": line_changed || placed.first_changed,
        "adrift": placed.placement.is_none(),
        "current_line": placed.current_line,
        "current_text": placed.current_text,
        "current_path": placed.current_path,
        "context": context,
        "current_first_line": placed.first_line,
        "lines": placed.lines,
    })
}

/// `path` as an agent can use it. Windows resolves a folder to a `\\?\` path,
/// which git and most tools refuse.
#[must_use]
pub fn shown(path: &Path) -> String {
    let path = path.display().to_string();
    match path.strip_prefix(r"\\?\") {
        Some(rest) => match rest.strip_prefix(r"UNC\") {
            Some(share) => format!(r"\\{share}"),
            None => rest.to_owned(),
        },
        None => path,
    }
}

/// The worktrees `session` was sent notes from, without the one whose store is
/// `own`. What cannot be read is none: the agent's own notes are still answered.
fn away(root: &Path, session: &str, own: Option<&Store>) -> Vec<(PathBuf, Store)> {
    let mut stores = SentFrom::open(root, session)
        .and_then(|sent| sent.stores())
        .unwrap_or_default();
    stores.retain(|(_, store)| own.is_none_or(|own| own.dir() != store.dir()));
    stores
}

/// [`Site::listing`] for another worktree than the one served: only the notes
/// sent to `session`, or `None` when it has none there. Where the worktree or
/// its diff cannot be read, each note is listed as it was written, with why.
fn listing_away(
    workdir: &Path,
    store: &Store,
    config: &Config,
    all: bool,
    session: &str,
) -> Result<Option<Value>, String> {
    let wanted = || -> Result<Listing, String> {
        let listing = store.list().map_err(|e| e.to_string())?;
        let mut listing = listing.sent_to(session);
        // Not this agent's to know of.
        listing.skipped.clear();
        if !all {
            listing.notes.retain(|note| note.status != Status::Resolved);
        }
        Ok(listing)
    };
    let listing = wanted()?;
    if listing.notes.is_empty() {
        return Ok(None);
    }
    let site = Site::open(workdir, store.dir().parent(), config)
        .and_then(|site| {
            let same = site.store.dir() == store.dir();
            same.then_some(site)
                .ok_or_else(|| format!("{} is not that worktree any more", workdir.display()))
        })
        .and_then(|site| site.described(listing, all, session));
    let why = match site {
        Ok(document) => return Ok(Some(document)),
        Err(why) => why,
    };
    let notes: Vec<Value> = wanted()?
        .notes
        .iter()
        .map(|note| described_at(note, &Placed::adrift(Vec::new())))
        .collect();
    Ok(Some(json!({
        "worktree": shown(workdir),
        "notes": notes,
        "skipped": [],
        "warnings": [format!("only what each note was written on is known: {why}")],
    })))
}

/// Where a note is now, as the agent is told; no placement is adrift.
struct Placed {
    placement: Option<Placement>,
    current_line: Option<u32>,
    current_text: Option<String>,
    current_path: Option<String>,
    context: Vec<(u32, String)>,
    /// Where a range's first line is now, when it has one and it was found.
    first_line: Option<u32>,
    /// Whether that line's text moved under it.
    first_changed: bool,
    /// Every line of the range as it stands, first to last.
    lines: Vec<String>,
}

impl Placed {
    fn adrift(context: Vec<(u32, String)>) -> Self {
        Self {
            placement: None,
            current_line: None,
            current_text: None,
            current_path: None,
            context,
            first_line: None,
            first_changed: false,
            lines: Vec::new(),
        }
    }
}

fn initialize(params: &Value, instructions: &str) -> Value {
    let asked = params.get("protocolVersion").and_then(Value::as_str);
    let version = asked
        .filter(|version| PROTOCOL_VERSIONS.contains(version))
        .unwrap_or(PROTOCOL_VERSIONS[PROTOCOL_VERSIONS.len() - 1]);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": {}, "resources": { "listChanged": true } },
        "serverInfo": { "name": "vigia", "version": VERSION },
        "instructions": instructions,
    })
}

/// The four tools, each described in the sentence that teaches its step of
/// the loop: read, act, resolve with what you did.
fn tools() -> Value {
    json!([
        {
            "name": "notes",
            "description": "List the reader's notes pinned to lines of the diff in the vigia \
                            pane: open ones by default, resolved ones too with all. Each carries \
                            its id, its anchor, the body, where the line is now and the lines \
                            around it. Listing marks each note seen; act on the code, then \
                            resolve by id with one line saying what you did.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "all": {
                        "type": "boolean",
                        "description": "List the resolved notes too, which are otherwise passed \
                                        over.",
                    },
                },
                "additionalProperties": false,
            },
        },
        {
            "name": "resolve",
            "description": "Resolve a note by id with one line saying what you did, or why you \
                            declined. The reader watches that line arrive under their note before it leaves the pane, \
                            so the line is required.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "The note's id, from notes." },
                    "note": { "type": "string", "description": "One line: what you did, or why you declined." },
                },
                "required": ["id", "note"],
                "additionalProperties": false,
            },
        },
        {
            "name": "reply",
            "description": "Write a line under a note by id without resolving it. The reader \
                            cannot answer in the pane, so this is not for questions.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "The note's id, from notes." },
                    "text": { "type": "string", "description": "What to say to the reader." },
                },
                "required": ["id", "text"],
                "additionalProperties": false,
            },
        },
        {
            "name": "worktree",
            "description": "Say which worktree of this repository you are working in, when it is \
                            not the one the session was launched in. The vigia pane watching that \
                            worktree then lists this session, and notes reads the notes pinned \
                            there. A subagent passes agent: true, or it would move the \
                            session that started it.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "The worktree's absolute path." },
                    "agent": {
                        "type": "boolean",
                        "description": "True if you are an agent that another session started. \
                                        It places you alone, and leaves that session where it is.",
                    },
                },
                "required": ["path"],
                "additionalProperties": false,
            },
        },
    ])
}

fn resource() -> Value {
    json!({
        "uri": RESOURCE_URI,
        "name": "notes",
        "title": "Notes pinned in the vigia pane",
        "description": "The reader's open notes on lines of the diff, placed against the diff as \
                        it is now. Reading marks them seen.",
        "mimeType": "application/json",
    })
}

/// A tool answer: the text the model reads, and the same thing structured.
fn answer(text: String, structured: Value) -> Value {
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": structured,
        "isError": false,
    })
}

/// A tool answer that is one sentence saying why there is no other, kept a
/// result rather than a protocol error so the model can correct itself.
fn failed(why: &str) -> Value {
    json!({
        "content": [{ "type": "text", "text": why }],
        "isError": true,
    })
}

fn string_arg(args: &Value, name: &str) -> Option<String> {
    args.get(name)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn pretty(document: &Value) -> String {
    serde_json::to_string_pretty(document).unwrap_or_else(|_| document.to_string())
}

fn result_line(id: Value, result: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string()
}

fn error_line(id: Value, code: i64, message: &str, data: Option<Value>) -> String {
    let mut error = json!({ "code": code, "message": message });
    if let Some(data) = data {
        error["data"] = data;
    }
    json!({ "jsonrpc": "2.0", "id": id, "error": error }).to_string()
}

type Watch = Option<vigia_core::FileWatch>;

/// Whether the store's changes are being announced, and if not, why not.
enum Armed {
    /// Armed again before the next request is answered, once it is stale.
    Watching(Box<StoreWatch>),
    /// Nothing on disk to watch yet; asked again after the next request.
    NotYet,
    /// The platform refused, said once; not asked again.
    Failed,
}

/// The variable Claude Code exports to a session's own child processes, hooks
/// included, holding that session's inbox socket.
pub const SOCKET_VAR: &str = "CLAUDE_CODE_MESSAGING_SOCKET";

/// The per-session key the first line of a connection to that socket presents.
/// The only way native Windows verifies the poster is the session's own child.
pub const TOKEN_VAR: &str = "CLAUDE_CODE_MESSAGING_TOKEN";

/// The session's id, which the notes server finds in its environment. Observed
/// there, not documented.
pub const SESSION_VAR: &str = "CLAUDE_CODE_SESSION_ID";

/// What a `SessionStart` or `SessionEnd` hook's payload asks the registry for.
///
/// `None` from [`hooked`] is nothing to do and nothing wrong: the payload names
/// no session, or the environment carries no socket because messaging is off or
/// this Claude Code is below the floor that has it. A hook that failed loudly at
/// every session start would be worse than the rung being absent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hooked {
    /// Record the hook's own session, replacing whatever it had.
    Put(Registration),
    /// The session has ended: forget it.
    Clear(String),
}

/// A hook's payload, or `Value::Null` for one that is not JSON at all, which
/// asks for the same nothing an empty one does.
#[must_use]
pub fn hook_payload(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

/// Read a hook's payload and say what the registry should do about it.
///
/// The event decides the direction: `SessionEnd` clears and everything else
/// records, so a session that starts, resumes, is cleared or is forked all
/// leave one current registration behind them.
#[must_use]
pub fn hooked(hook: &Value, env: impl Fn(&str) -> Option<String>) -> Option<Hooked> {
    let session = hook.get("session_id").and_then(Value::as_str)?;
    // A session the registry could not name a file after leaves nothing to
    // record and nothing to clear, which is this function's `None` rather than
    // a write attempted and reported: a hook installed once runs at the start
    // and end of every session in every project the reader opens, so a line on
    // stderr here is a line on all of them.
    if !names_a_record(session) {
        return None;
    }
    // A subagent's event carries its parent's session and its own directory.
    if of_agent(hook) {
        return None;
    }
    if hook_event(hook) == Some("SessionEnd") {
        return Some(Hooked::Clear(session.to_owned()));
    }
    let present = |name: &str| env(name).filter(|value| !value.is_empty());
    Some(Hooked::Put(Registration {
        session: session.to_owned(),
        socket: present(SOCKET_VAR)?,
        token: present(TOKEN_VAR)?,
        written: SystemTime::now(),
    }))
}

/// Whether a hook's payload is of an agent that the session started.
fn of_agent(hook: &Value) -> bool {
    hook.get("agent_id").is_some_and(|agent| !agent.is_null())
}

fn hook_event(hook: &Value) -> Option<&str> {
    hook.get("hook_event_name").and_then(Value::as_str)
}

/// The worktree the variable Claude Code sets for a server or a hook names, if
/// it names one.
fn project_dir(env: &impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    env(PROJECT_VAR)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// The session's own title from a hook's payload, present only when the
/// session was named: Claude Code leaves its generated title out.
fn hook_title(hook: &Value) -> Option<&str> {
    hook.get("session_title")
        .and_then(Value::as_str)
        .filter(|title| !title.is_empty())
}

/// The directory a hook's payload says the session is in now. Claude Code moves
/// it with a `cd` and a worktree entry, and every event carries it.
fn hook_cwd(hook: &Value) -> Option<&str> {
    hook.get("cwd").and_then(Value::as_str)
}

/// The worktree a hook registers its session in: the one its cwd is in, when
/// that is of the project's own repository; else where it was placed; else the
/// project's. `CLAUDE_PROJECT_DIR` stays where the session started, so it
/// cannot decide alone.
fn hook_worktree(
    hook: &Value,
    env: &impl Fn(&str) -> Option<String>,
    root: &Path,
) -> Option<PathBuf> {
    let project = project_dir(env).and_then(|dir| Worktree::discover(dir).ok());
    let here = hook_cwd(hook).and_then(|dir| Worktree::discover(dir).ok());
    let placed = || {
        let session = hook.get("session_id").and_then(Value::as_str)?;
        Some(Whereabouts::open(root).get(session)?.workdir)
    };
    let worktree = match (project, here) {
        (Some(project), Some(here)) if project.same_repository(&here) => here,
        (None, Some(here)) => here,
        (project, _) => match placed() {
            Some(workdir) => return Some(workdir),
            None => project.or_else(|| Worktree::discover(".").ok())?,
        },
    };
    Some(worktree.workdir().to_path_buf())
}

/// The worktree and directory to record for a hook's session: the placed ones
/// while it has not gone to another worktree, so a worktree its agent named
/// holds, else the one [`hook_worktree`] reads.
fn hook_place(
    hook: &Value,
    env: &impl Fn(&str) -> Option<String>,
    root: &Path,
) -> Option<(PathBuf, String)> {
    let cwd = hook_cwd(hook).unwrap_or_default().to_owned();
    let placed = hook
        .get("session_id")
        .and_then(Value::as_str)
        .and_then(|session| Whereabouts::open(root).get(session))
        .filter(vigia_core::Place::stands);
    if let Some(placed) = placed {
        let now = placed.after(Path::new(&placed.cwd), Path::new(&cwd));
        if now.cwd == cwd {
            return Some((now.workdir, cwd));
        }
        // Outside the repository, which is a move only for a session launched
        // in none. Where it is not, the directory is kept too, so coming back
        // is not a move either.
        let launched_outside = project_dir(env)
            .is_some_and(|project| project.is_dir() && Worktree::discover(&project).is_err());
        return Some(match Worktree::discover(&cwd) {
            Ok(here) if launched_outside => (here.workdir().to_path_buf(), cwd),
            _ => (placed.workdir, placed.cwd),
        });
    }
    Some((hook_worktree(hook, env, root)?, cwd))
}

/// Register `registration` in the worktree at `workdir`, and move the session
/// there from `before`, the registry that held it.
///
/// The order is what keeps a session in one worktree. The new registration is
/// written first and lists nowhere, because the session's place still names the
/// old worktree; the place then moves in one rename, which is the switch; the
/// old file goes last, and a crash before that leaves it unlisted.
fn place(
    root: &Path,
    before: Option<Registry>,
    registration: &Registration,
    title: Option<&str>,
    workdir: &Path,
    cwd: &str,
) -> vigia_core::Result<()> {
    let registry = Registry::open(root, workdir)?;
    registry.put(registration)?;
    registry.put_title(&registration.session, title)?;
    if let Some(old) = before.as_ref().filter(|old| old.dir() != registry.dir())
        && let Some(at) = old.prompted(&registration.session)
    {
        registry.put_prompt(&registration.session, at)?;
    }
    let places = Whereabouts::open(root);
    let process = process::directory_of(&registration.socket);
    let moved = before
        .as_ref()
        .is_none_or(|old| old.dir() != registry.dir());
    // One failed read keeps the directory recorded for this same worktree.
    if moved || process.is_some() {
        places.set_process(&registration.session, process.as_deref())?;
    }
    places.set(&registration.session, workdir, cwd)?;
    match before {
        Some(old) if old.dir() != registry.dir() => old.remove(&registration.session),
        _ => Ok(()),
    }
}

/// How old a registration must be before a sweep may remove it, so a session
/// whose socket is not bound yet is never taken for a dead one.
pub const SWEEP_AFTER: Duration = Duration::from_secs(5 * 60);

/// How long a `/clear` waits for the session that goes on from it. One whose
/// terminal was killed first is never claimed.
const CLEARED_FOR: Duration = Duration::from_secs(24 * 60 * 60);

/// How long a sweep waits before it probes a refusing socket again.
pub const SWEEP_WAIT: Duration = Duration::from_secs(1);

/// The same for an end hook. Claude Code gives those 1.5 seconds in all.
const END_SWEEP_WAIT: Duration = Duration::from_millis(300);

/// How long a hook waits for its turn at the lineage.
const TURN_WAIT: Duration = Duration::from_secs(2);

/// The same for an end hook.
const END_TURN_WAIT: Duration = Duration::from_millis(500);

/// Remove the registrations in `registry`, other than `own`'s, whose session is
/// gone: past [`SWEEP_AFTER`], and its socket not there, or refusing both
/// before and after `wait`. A killed session leaves its unix socket behind,
/// and a connect to it is refused. A busy one can refuse once, so one refusal
/// is not enough. Busy and timed out are what a live session looks like.
pub fn sweep(
    registry: &Registry,
    own: &str,
    mut probe: impl FnMut(&str) -> io::Result<()>,
    wait: impl FnOnce(),
) {
    let Ok(listed) = registry.list() else {
        return;
    };
    let now = SystemTime::now();
    let aged = |registration: &Registration| {
        now.duration_since(registration.written)
            .is_ok_and(|age| age > SWEEP_AFTER)
    };
    let failed = |probe: &mut dyn FnMut(&str) -> io::Result<()>, registration: &Registration| {
        probe(&registration.socket).err().map(|e| e.kind())
    };
    let mut refused = Vec::new();
    for registration in listed
        .into_iter()
        .filter(|registration| registration.session != own && aged(registration))
    {
        match failed(&mut probe, &registration) {
            Some(io::ErrorKind::NotFound) => {
                let _ = registry.prune(&registration);
            }
            Some(io::ErrorKind::ConnectionRefused) => refused.push(registration),
            _ => {}
        }
    }
    if refused.is_empty() {
        return;
    }
    wait();
    for registration in refused {
        if matches!(
            failed(&mut probe, &registration),
            Some(io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused)
        ) {
            let _ = registry.prune(&registration);
        }
    }
}

/// Clear `session` from the worktree it was placed in, the one it ends in and
/// the project's, where an older hook put it, then forget its place.
fn forget(root: &Path, session: &str) -> vigia_core::Result<()> {
    Registry::remove_everywhere(root, session)?;
    Whereabouts::open(root).clear(session)?;
    SentFrom::open(root, session)?.prune()
}

/// Move a placed session to the worktree its prompt now comes from, bring its
/// registration and title up to date, and say where it is. One with no place is
/// registered, or is `None` when there is nothing to register. A prompt from
/// where it already is costs three small reads.
fn follow(hook: &Value, env: &impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let session = hook.get("session_id").and_then(Value::as_str)?;
    let cwd = hook_cwd(hook)?;
    let root = state::state_root(cfg!(windows), env)?;
    let title = hook_title(hook);
    let places = Whereabouts::open(&root);
    let Some(placed) = places.get(session) else {
        return enroll(hook, env, &root);
    };
    let registry = Registry::of_place(&root, &placed);
    if placed.cwd == cwd && placed.stands() {
        if restore(&registry, hook, env) {
            // The sweep took the server's record too. The server watches this
            // file, and writes its record again when the file is written.
            let _ = places.set(session, &placed.workdir, cwd);
        }
        retitle(&registry, session, title);
        // None is recorded by an older hook, or where the read failed.
        if places.process(session).is_none()
            && let Some(registration) = registry.get(session)
            && let Some(process) = process::directory_of(&registration.socket)
        {
            let _ = places.set_process(session, Some(&process));
        }
        return Some(placed.workdir);
    }
    // The registration moves as it was written: the socket variables are
    // documented only for the hooks before SessionStart.
    restore(&registry, hook, env);
    if let Some((workdir, cwd)) = hook_place(hook, env, &root) {
        let moved = match registry.get(session) {
            Some(registration) => {
                let before = Some(registry.clone());
                place(&root, before, &registration, title, &workdir, &cwd)
            }
            // Placed by the `worktree` tool with nothing registered.
            None => places.set(session, &workdir, &cwd),
        };
        // A failed move retries on the next prompt.
        if moved.is_ok() {
            return Some(workdir);
        }
    }
    retitle(&registry, session, title);
    Some(placed.workdir)
}

/// Register a session that was open before the register hook was added, which
/// never runs for it, and say where. A failed write retries on the next prompt.
fn enroll(hook: &Value, env: &impl Fn(&str) -> Option<String>, root: &Path) -> Option<PathBuf> {
    let Hooked::Put(registration) = hooked(hook, env)? else {
        return None;
    };
    let (workdir, cwd) = hook_place(hook, env, root)?;
    let title = hook_title(hook);
    place(root, None, &registration, title, &workdir, &cwd).ok()?;
    Some(workdir)
}

/// Write a placed session's registration again when its file is gone, as after
/// a sweep took a live session for a dead one, from the socket variables the
/// prompt hook sees (observed, not documented). A failed write retries on the
/// next prompt. Returns whether it wrote the registration.
fn restore(registry: &Registry, hook: &Value, env: &impl Fn(&str) -> Option<String>) -> bool {
    matches!(hooked(hook, env), Some(Hooked::Put(registration))
        if registry.get(&registration.session).is_none() && registry.put(&registration).is_ok())
}

/// Bring a registered session's title up to what its prompt says. No hook runs
/// on a rename, so this is where one shows. A failed write retries on the next
/// prompt.
fn retitle(registry: &Registry, session: &str, title: Option<&str>) {
    if registry.title(session).as_deref() != title {
        let _ = registry.put_title(session, title);
    }
}

/// A hook's stdin, or nothing when it is a terminal, so the word run by hand
/// does not wait for input.
fn hook_stdin() -> String {
    use std::io::IsTerminal as _;

    let mut payload = String::new();
    if !io::stdin().is_terminal() {
        let _ = io::stdin().read_to_string(&mut payload);
    }
    payload
}

/// `vigia mcp register`: record the hook's own session and its socket from a
/// `SessionStart` hook, or clear it from a `SessionEnd` one.
///
/// Silent and successful whenever there is nothing to do, including outside a
/// repository, since a hook a reader installed once runs in every project they
/// open. Only a write it actually attempted and could not finish is reported.
pub fn register() -> ExitCode {
    // A hook with no payload is not an error: the words still say what to do
    // for everything but the session id, and without one there is nothing to do.
    register_with(&hook_stdin(), |key: &str| std::env::var(key).ok())
}

/// [`register`] with its payload and environment given.
pub fn register_with(payload: &str, env: impl Fn(&str) -> Option<String>) -> ExitCode {
    let began = SystemTime::now();
    let hook = hook_payload(payload);
    if of_agent(&hook) {
        if let Some(said) = agent_registers(&hook, &env) {
            println!("{said}");
        }
        return ExitCode::SUCCESS;
    }
    let Some(wanted) = hooked(&hook, &env) else {
        return ExitCode::SUCCESS;
    };
    let Some(root) = state::state_root(cfg!(windows), &env) else {
        return ExitCode::SUCCESS;
    };
    let done = match &wanted {
        Hooked::Put(registration) => {
            let asked = Asked::before(&root, &registration.socket, None);
            let lineage = Lineage::open(&root);
            let turn = lineage.turn(true, TURN_WAIT);
            // A resumed one runs again, whatever it went on as.
            let resumes = hook.get("source").and_then(Value::as_str) == Some("resume");
            if !resumes && went_on(&root, registration, began) {
                return ExitCode::SUCCESS;
            }
            let Some((workdir, cwd)) = hook_place(&hook, &env, &root) else {
                return ExitCode::SUCCESS;
            };
            // Only `SessionStart` of the events this runs on carries the title,
            // so a payload without one on any other keeps what the session has.
            let starting = hook_event(&hook) == Some("SessionStart");
            let opened = if starting {
                opens(&root, registration, &hook)
            } else {
                Ok(())
            };
            // Before the registration, which is what wakes a pane.
            let continued = carry_on(&root, &registration.socket, &registration.session, &asked);
            let before = Registry::of_session(&root, &registration.session);
            let kept = before
                .as_ref()
                .filter(|_| !starting)
                .and_then(|registry| registry.title(&registration.session));
            let title = hook_title(&hook).or(kept.as_deref());
            let placed = place(&root, before, registration, title, &workdir, &cwd);
            if placed.is_ok() && continued.is_ok() {
                let _ = settle(&root, &registration.socket, &registration.session);
            }
            // Before the sweep, which can take a busy agent for a dead one: what it
            // removes keeps its notes until the next prompt.
            if placed.is_ok() && starting {
                let title = title.map(str::to_owned);
                let _ = take_over(&root, &workdir, &registration.session, title, turn);
            } else {
                drop(turn);
            }
            // Written first, so a failed sweep costs nothing but a later one.
            if placed.is_ok()
                && starting
                && let Ok(registry) = Registry::open(&root, &workdir)
            {
                sweep(&registry, &registration.session, post::probe, || {
                    std::thread::sleep(SWEEP_WAIT);
                });
                Servers::open(&root).sweep(SWEEP_AFTER, post::is_bound);
                let lineage = Lineage::open(&root);
                let _turn = lineage.turn(true, TURN_WAIT);
                lineage.sweep(CLEARED_FOR);
            }
            placed.and(opened).and(continued)
        }
        Hooked::Clear(session) => {
            let here = env(SOCKET_VAR).filter(|socket| !socket.is_empty());
            let asked = Asked::before(&root, here.as_deref().unwrap_or_default(), Some(session));
            let _turn = Lineage::open(&root).turn(true, END_TURN_WAIT);
            let registered = registered(&root, session).map(|it| it.socket);
            if let (Some(here), Some(there)) = (&here, &registered)
                && asked.runs_on(there, here)
            {
                return ExitCode::SUCCESS;
            }
            let closed = here.or(registered).map_or(Ok(()), |socket| {
                closes(&root, &socket, session, &hook, &asked)
            });
            forget(&root, session).and(closed)
        }
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("vigia mcp register: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The event after a tool call, in a session or in an agent it started.
const TOOL_EVENT: &str = "PostToolUse";

/// The most one hook gives an agent. Past 10,000 characters Claude Code puts the
/// text in a file and gives the agent its first 2,000 (read 2026-12-22 in the
/// hooks reference).
pub const HANDED_MAX: usize = 9_000;

/// The most of one note's words an agent is given, when the note alone passes
/// [`HANDED_MAX`].
const BODY_MAX: usize = 6_000;

/// The tool that starts an agent, now and before Claude Code renamed it.
const START_TOOLS: [&str; 2] = ["Agent", "Task"];

/// The most of the file on an agent that is read. Those seen are under 1 KiB.
const ABOUT_MAX: u64 = 64 * 1024;

/// The tool an agent gives its report with, as its last call.
const REPORT_TOOL: &str = "SubagentHandback";

/// How the messages begin that keep an agent from stopping: Claude Code's own, that
/// its text is no report, and the one of another hook that refuses the stop. The
/// agent still reads what this hook answers (observed on 2.1.358, macOS, 2026-12-24).
const REFUSALS: [&str; 2] = ["[handback-send-enforce]", "Stop hook feedback:\n"];

/// The attachments that can follow an agent's last answer while it still reads: a
/// copy of its prompt, and what other hooks of the same stop left (observed on
/// 2.1.358, macOS, 2026-12-24). After `hook_stopped_continuation` it reads nothing.
const BESIDE_ANSWER: [&str; 5] = [
    "hook_success",
    "hook_additional_context",
    "hook_system_message",
    "hook_non_blocking_error",
    "prompt_snapshot",
];

/// How much of a transcript's end is read first. The last answer was within 20 KiB
/// of the end in 99% of 1,626 on one machine, and within 209 KB in all.
const TAIL: u64 = 64 * 1024;

/// What an agent is told after its notes.
const TO_AGENT: &str = "\nYou are an agent that another session started. Do not call vigia's notes \
                        tool: it lists that session's notes. Without the resolve tool, give the \
                        note's id and what you did in your final reply. You cannot ask the \
                        reader: if a note is unclear, say so in your final reply and leave it \
                        open.\n";

/// What `register` does at an agent's start and at its stop, and what it answers.
pub fn agent_registers(hook: &Value, env: &impl Fn(&str) -> Option<String>) -> Option<String> {
    let root = state::state_root(cfg!(windows), env)?;
    let id = hook.get("agent_id").and_then(Value::as_str)?;
    match hook_event(hook)? {
        "SubagentStart" => {
            start_agent(&root, hook, env, None);
            None
        }
        event @ "SubagentStop" => {
            let agents = Subagents::open(&root);
            let agent = agents.get(id).filter(Subagent::runs)?;
            let said = handed(&root, &agent, event, || ended_with_text(hook));
            if said.is_none() {
                finish_agent(&root, id);
            }
            said
        }
        _ => None,
    }
}

/// Whether the agent that stops ended with text, after which it reads what the
/// hook answers. After the call that gives its report it reads nothing. The hook
/// says nothing of which it was, and the transcript can be written late, so what
/// it does not show counts as no.
fn ended_with_text(hook: &Value) -> bool {
    let text = |name: &str| hook.get(name).and_then(Value::as_str);
    let (Some(path), Some(said)) = (
        text("agent_transcript_path"),
        text("last_assistant_message"),
    ) else {
        return false;
    };
    let said = said.trim();
    let first = hook["stop_hook_active"] != true;
    let ended = fs::File::open(path).and_then(|file| answer_is(file, said, first));
    !said.is_empty() && ended.unwrap_or(false)
}

/// Whether the agent of `transcript` ended with the text `said`. Read from the end,
/// since a transcript can be 20 MB.
fn answer_is(mut transcript: impl Read + Seek, said: &str, first: bool) -> io::Result<bool> {
    let end = transcript.seek(SeekFrom::End(0))?;
    let mut length = TAIL;
    loop {
        let start = end.saturating_sub(length);
        transcript.seek(SeekFrom::Start(start))?;
        let mut tail = Vec::new();
        transcript.read_to_end(&mut tail)?;
        let mut lines = tail.split(|byte| *byte == b'\n');
        if start > 0 {
            // It can begin before what was read.
            lines.next();
        }
        if let Some(ended) = lines.rev().find_map(|line| line_verdict(line, said, first)) {
            return Ok(ended);
        }
        if start == 0 {
            return Ok(false);
        }
        length *= 4;
    }
}

/// Whether a transcript whose newest line is `line` ends with the text `said`.
/// `None` where an older line decides. A line that does not parse is half written,
/// and a message or a request after the answer began another turn. A refusal keeps
/// the agent reading only at the `first` stop of a run: at a later one it can be
/// that earlier stop's, with the report still missing.
fn line_verdict(line: &[u8], said: &str, first: bool) -> Option<bool> {
    if line.trim_ascii().is_empty() {
        return None;
    }
    let Ok(record) = serde_json::from_slice::<Value>(line) else {
        return Some(false);
    };
    let message = &record["message"];
    let passes = match record["type"].as_str() {
        Some("assistant") => {
            let blocks = message["content"].as_array();
            let shown = blocks.and_then(|blocks| blocks.last()?.get("text")?.as_str());
            let whole = message["stop_reason"] == "end_turn";
            return Some(whole && shown.is_some_and(|shown| shown.trim() == said));
        }
        Some("attachment") => match record["attachment"]["type"].as_str() {
            Some("hook_blocking_error") => first,
            // Without it the user cancelled the agent.
            Some("hook_cancelled") => record["attachment"]["timedOut"] == true,
            kind => kind.is_some_and(|kind| BESIDE_ANSWER.contains(&kind)),
        },
        Some("user") => message["content"]
            .as_str()
            .is_some_and(|told| first && REFUSALS.iter().any(|begins| told.starts_with(begins))),
        _ => false,
    };
    (!passes).then_some(false)
}

/// What `pending` does after a tool call, and what it answers. Every tool call of
/// every session runs it, so for one that is not an agent's it reads no file,
/// but where the call started or stopped an agent.
fn agent_steps(
    hook: &Value,
    env: &impl Fn(&str) -> Option<String>,
    began: SystemTime,
) -> Option<String> {
    let session = hook.get("session_id").and_then(Value::as_str)?;
    let tool = hook.get("tool_name").and_then(Value::as_str);
    if tool == Some("TaskStop") {
        stopped_agent(&state::state_root(cfg!(windows), env)?, hook, session);
    }
    if tool.is_some_and(|tool| START_TOOLS.contains(&tool)) {
        started_agent(&state::state_root(cfg!(windows), env)?, hook);
    }
    // Its stop can be reported before this call, so the call is no sign that it
    // works, and a note given now would be given to one that reads no more.
    if !of_agent(hook) || tool == Some(REPORT_TOOL) {
        return None;
    }
    let root = state::state_root(cfg!(windows), env)?;
    let id = hook.get("agent_id").and_then(Value::as_str)?;
    let cwd = hook_cwd(hook)?;
    let agents = Subagents::open(&root).reading(process::directories());
    let known = agents.get(id);
    let beside = agents.session_place(&Lineage::open(&root).now(session));
    let evidence = beside.as_ref().and_then(|at| {
        let on_record = known.as_ref().map(|it| it.place.workdir.as_path());
        let found = evidence(hook, env, at, on_record)?;
        // Beside its session and on no record is where it already is.
        (known.is_some() || found.workdir != at.workdir).then_some(found)
    });
    let settled = known.as_ref().filter(|it| {
        let beside = beside.as_ref().map(|at| &at.workdir);
        it.runs() && it.place.stands() && beside != Some(&it.place.workdir)
    });
    let evidence =
        evidence.filter(|it| settled.is_none_or(|agent| it.said || moves(&agents, agent, it)));
    if let Some(agent) = settled.filter(|it| it.place.cwd == cwd)
        && evidence.is_none()
    {
        return handed(
            &root,
            &tasked(&root, hook, agent.clone()),
            TOOL_EVENT,
            || true,
        );
    }
    // It finished while this hook ran, as when its session stops it.
    if known.is_some_and(|it| it.finished.is_some_and(|at| at > began)) {
        return None;
    }
    start_agent(&root, hook, env, evidence.map(|it| it.workdir));
    let agent = agents.get(id).filter(Subagent::runs)?;
    handed(&root, &tasked(&root, hook, agent), TOOL_EVENT, || true)
}

/// Name the agent that the call of `hook` started by its task. One in the
/// foreground has finished by then, and [`tasked`] has named it.
fn started_agent(root: &Path, hook: &Value) {
    let text = |part: &str, name: &str| hook.get(part)?.get(name)?.as_str();
    let task = text("tool_response", "description").or_else(|| text("tool_input", "description"));
    if let (Some(id), Some(task)) = (text("tool_response", "agentId"), task) {
        record_task(root, id, task);
    }
}

fn record_task(root: &Path, id: &str, task: &str) {
    // The record can be on its way out, and the task would outlive it.
    let _turn = Lineage::open(root).turn(true, TURN_WAIT);
    let _ = Subagents::open(root).put_task(id, task);
}

/// `agent`, with its task from the file Claude Code keeps on it where none is on
/// record. That file is not there yet when `SubagentStart` runs.
fn tasked(root: &Path, hook: &Value, agent: Subagent) -> Subagent {
    if agent.task.is_some() {
        return agent;
    }
    let Some(task) = task_on_file(hook, &agent.id) else {
        return agent;
    };
    record_task(root, &agent.id, &task);
    Subagents::open(root).get(&agent.id).unwrap_or(agent)
}

/// What Claude Code's own file on the agent `id` says it was started to do.
/// Seen on 2.1.357 and not documented, so anything unexpected is no answer.
fn task_on_file(hook: &Value, id: &str) -> Option<String> {
    let transcript = hook.get("transcript_path").and_then(Value::as_str)?;
    let session = Path::new(transcript).with_extension("");
    let about = session.join(format!("subagents/agent-{id}.meta.json"));
    let mut said = Vec::new();
    let file = fs::File::open(about).ok()?;
    file.take(ABOUT_MAX).read_to_end(&mut said).ok()?;
    let about: Value = serde_json::from_slice(&said).ok()?;
    Some(about.get("description")?.as_str()?.to_owned())
}

/// What an agent's tool call says about where it works.
struct Evidence {
    /// The root of a worktree of its session's repository.
    workdir: PathBuf,
    /// Whether the agent named it with the `worktree` tool, rather than worked
    /// there.
    said: bool,
}

/// Where the tool call of `hook` worked, or where it says its agent works, for an
/// agent of the session at `session` that is on record in `known`. Nothing where
/// that is no worktree of the session's repository, or more than one, nor for work
/// by an agent with a worktree of its own.
fn evidence(
    hook: &Value,
    env: &impl Fn(&str) -> Option<String>,
    session: &vigia_core::Place,
    known: Option<&Path>,
) -> Option<Evidence> {
    let tool = hook.get("tool_name").and_then(Value::as_str)?;
    let input = hook.get("tool_input")?;
    let cwd = hook_cwd(hook)?;
    // The reader names the server, so only the tool's own name is known.
    let said = tool.starts_with("mcp__") && tool.ends_with("__worktree");
    let mut roots: Vec<PathBuf> = Vec::new();
    if said {
        let path = input.get("path").and_then(Value::as_str).map(Path::new);
        let path = path.filter(|it| it.is_absolute() && input.get("agent") == Some(&json!(true)));
        roots.extend(holds_git(path?));
    } else {
        let home = env(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
        let paths = worked::Paths {
            cwd: Path::new(cwd),
            home: home.as_deref().map(Path::new),
            windows: cfg!(windows),
        };
        for path in worked::worked(tool, input, paths) {
            // Nothing for one the call then removed, which can have been in another.
            if let Some(root) = holds_git(path)
                && !roots.contains(&root)
            {
                roots.push(root);
            }
        }
    }
    // An agent with a worktree of its own can name any but its session's, where it
    // would be on no record.
    let named = said && !roots.contains(&session.workdir);
    if roots.is_empty() || !(named || shares_folder(session, cwd, env)) {
        return None;
    }
    // Opening a repository is the slow part, and most work is where it was.
    let own = std::cell::LazyCell::new(|| Worktree::discover(&session.workdir).ok());
    roots.retain(|root| {
        let same = |it: Worktree| own.as_ref().is_some_and(|own| own.same_repository(&it));
        *root == session.workdir || known == Some(root) || Worktree::discover(root).is_ok_and(same)
    });
    let [workdir] = <[PathBuf; 1]>::try_from(roots).ok()?;
    Some(Evidence { workdir, said })
}

/// Note that `agent`, which can stay where it is recorded, worked in the worktree of
/// `evidence`, and say whether that moves it.
fn moves(agents: &Subagents, agent: &Subagent, evidence: &Evidence) -> bool {
    if evidence.workdir == agent.place.workdir {
        let _ = agents.stays(&agent.id);
        return false;
    }
    let again = agents.moves_to(&agent.id, &evidence.workdir);
    again.unwrap_or(false)
}

/// Whether `cwd` is in the worktree of a session placed at `place`, or in one it
/// was started or is in: the folder of every agent it gives no worktree of its
/// own, which says nothing of where that agent works.
fn shares_folder(
    place: &vigia_core::Place,
    cwd: &str,
    env: &impl Fn(&str) -> Option<String>,
) -> bool {
    if place.cwd == cwd {
        return true;
    }
    let Some(here) = holds_git(cwd) else {
        return false;
    };
    let started = || project_dir(env).and_then(holds_git);
    here == place.workdir
        || holds_git(&place.cwd).as_ref() == Some(&here)
        || started().as_ref() == Some(&here)
}

/// Finish the agent that the `TaskStop` call of `hook` stopped, which reports no
/// stop of its own. The answer names it by its id, whatever the call named it by.
fn stopped_agent(root: &Path, hook: &Value, session: &str) {
    let named = |part: &str| hook.get(part)?.get("task_id")?.as_str();
    let agents = Subagents::open(root);
    let agent = named("tool_response").and_then(|id| agents.get(id));
    let agent = agent.or_else(|| agents.get(named("tool_input")?));
    if let Some(agent) = agent.filter(|it| it.session == Lineage::open(root).now(session)) {
        finish_agent(root, &agent.id);
    }
}

/// Record the agent of `hook` where it works: in `workdir`, else where it was while
/// its folder is the same, else where its folder is. A failed write is tried again
/// at its next tool call.
fn start_agent(
    root: &Path,
    hook: &Value,
    env: &impl Fn(&str) -> Option<String>,
    workdir: Option<PathBuf>,
) {
    let text = |name: &str| hook.get(name).and_then(Value::as_str);
    let (Some(id), Some(session), Some(cwd)) =
        (text("agent_id"), text("session_id"), hook_cwd(hook))
    else {
        return;
    };
    // Claude Code runs agents of its own, which have no type.
    let Some(kind) = text("agent_type").filter(|kind| !kind.is_empty()) else {
        return;
    };
    let agents = Subagents::open(root).reading(process::directories());
    let found = || {
        let known = agents.get(id);
        // Most agents work beside their session and are never recorded, so each of
        // their tool calls comes here.
        let beside = || agents.session_place(&Lineage::open(root).now(session));
        if known.is_none() && beside().is_some_and(|it| shares_folder(&it, cwd, env)) {
            return None;
        }
        let here = holds_git(cwd);
        let kept = known.filter(|it| it.place.stands() && holds_git(&it.place.cwd) == here);
        match kept {
            Some(known) => Some(known.place.workdir),
            None => Some(Worktree::discover(cwd).ok()?.workdir().to_path_buf()),
        }
    };
    let Some(workdir) = workdir.or_else(found) else {
        return;
    };
    let _turn = Lineage::open(root).turn(true, TURN_WAIT);
    let _ = agents.start(id, session, kind, &workdir, cwd);
}

/// The nearest folder at or above `cwd` with a `.git` in it, as a [`Place`] spells
/// it.
///
/// [`Place`]: vigia_core::Place
fn holds_git(cwd: impl AsRef<Path>) -> Option<PathBuf> {
    let cwd = fs::canonicalize(cwd).ok()?;
    let found = cwd.ancestors().find(|dir| dir.join(".git").exists())?;
    Some(found.to_path_buf())
}

fn finish_agent(root: &Path, id: &str) {
    let _turn = Lineage::open(root).turn(true, TURN_WAIT);
    let _ = Subagents::open(root).finish(id);
}

/// The answer that gives `agent` its unread notes, as the hook of `event` says it.
/// `reads` says whether the agent still reads, and is asked only for a note to give.
fn handed(root: &Path, agent: &Subagent, event: &str, reads: impl Fn() -> bool) -> Option<String> {
    let mut said = unread(root, agent, reads);
    if said.is_empty() {
        return None;
    }
    said.push_str(TO_AGENT);
    let answer = json!({
        "hookSpecificOutput": { "hookEventName": event, "additionalContext": said }
    });
    Some(answer.to_string())
}

/// The stores `agent` may have a note in, its own worktree's first.
fn agent_stores(root: &Path, agent: &Subagent) -> Vec<(PathBuf, Store)> {
    let here = agent.place.workdir.clone();
    let mut stores: Vec<(PathBuf, Store)> = Vec::new();
    stores.extend(Store::open(root, &here).ok().map(|store| (here, store)));
    let sent = SentFrom::open(root, &agent.id).and_then(|sent| sent.own_stores());
    for (workdir, store) in sent.unwrap_or_default() {
        if stores.iter().all(|(_, known)| known.dir() != store.dir()) {
            stores.push((workdir, store));
        }
    }
    stores
}

/// The notes `agent` has not read, as many as one hook gives, each marked seen.
/// Only the hook that marks a note says it, so two at once say it once.
fn unread(root: &Path, agent: &Subagent, reads: impl Fn() -> bool) -> String {
    let size = |text: &str| text.encode_utf16().count();
    let room = HANDED_MAX - size(TO_AGENT);
    // Listing the agents beside it is only worth it for a note to give.
    let reader = std::cell::LazyCell::new(|| Holder {
        session: agent.id.clone(),
        name: name_beside(root, agent),
    });
    let mut said = String::new();
    let by_path = holds_git(&agent.place.cwd).is_none_or(|here| here != agent.place.workdir);
    for (workdir, store) in agent_stores(root, agent) {
        let Ok(listing) = store.list() else { continue };
        let own = workdir == agent.place.workdir;
        let listing = if own {
            listing.of_session(&agent.id)
        } else {
            listing.sent_to(&agent.id)
        };
        let mut notes = listing.notes;
        notes.retain(|note| note.status == Status::Open);
        if notes.is_empty() {
            continue;
        }
        if !reads() {
            return said;
        }
        notes.sort_by(|a, b| (&a.path, a.line, &a.id).cmp(&(&b.path, b.line, &b.id)));
        for note in notes {
            let around = post::context_for(&workdir, &note);
            let told = |note: &Note| {
                let mut told = post::content_for_agent(note, &around);
                if size(&told) > room {
                    told = cut_short(&store, note);
                }
                if !own {
                    told.push_str(&post::content_away(&workdir));
                } else if by_path {
                    told.push_str(&post::content_by_path(&workdir));
                }
                told
            };
            if !said.is_empty() && size(&said) + size(&told(&note)) > room {
                return said;
            }
            if let Ok(Some(note)) = store.claim(&note.id, &reader) {
                if !said.is_empty() {
                    said.push('\n');
                }
                said.push_str(&told(&note));
            }
        }
    }
    said
}

/// What the pane calls `agent` among those that work beside it, by its type alone
/// where no task is known.
fn name_beside(root: &Path, agent: &Subagent) -> String {
    let beside = || {
        let agents = Subagents::open(root).shown_in(&agent.place.workdir);
        let sessions = Registry::present(root).unwrap_or_default().into_iter();
        let titled = sessions.filter_map(|id| {
            let title = Registry::of_session(root, &id)?.title(&id)?;
            Some((id, title))
        });
        let names = crate::worktrees::Names::titled(titled);
        let named = crate::worktrees::agents_here(&agents, &names);
        named.into_iter().find(|it| it.id == agent.id)
    };
    let known = agent.task.as_ref().and_then(|_| beside());
    known.map_or_else(|| agent.called().to_owned(), |it| it.label)
}

/// `note` with no lines around it and at most [`BODY_MAX`] of its words, for one
/// that no hook can give whole.
fn cut_short(store: &Store, note: &Note) -> String {
    let mut short = note.clone();
    let mut left = BODY_MAX;
    let kept = note.body.chars().take_while(|letter| {
        let fits = letter.len_utf16() <= left;
        left = left.saturating_sub(letter.len_utf16());
        fits
    });
    short.body = kept.collect();
    if short.body.len() < note.body.len() {
        let file = store.dir().join(format!("{}.note", note.id));
        let rest = format!("\n[cut here; the whole note is in {}]", shown(&file));
        short.body.push_str(&rest);
    }
    post::content_for_agent(&short, &[])
}

/// Note what `new` is to the session that was on its socket: the same agent after
/// a `/clear`, and another conversation after anything else but a compaction.
fn opens(root: &Path, new: &Registration, hook: &Value) -> vigia_core::Result<()> {
    let lineage = Lineage::open(root);
    let before = Registry::session_on(root, &new.socket).filter(|it| *it != new.session);
    match hook.get("source").and_then(Value::as_str) {
        Some("compact") => Ok(()),
        Some("clear") => match before {
            // Its end was not reported.
            Some(before) => {
                // In place of a mark a late end left, whose session is known.
                lineage.put_cleared(&new.socket, &before)
            }
            None => Ok(()),
        },
        _ => {
            lineage.forget_cleared(&new.socket)?;
            if let Some(before) = before {
                unregister(root, &before)?;
            }
            lineage.forget(&new.session)
        }
    }
}

/// Note that `session` ends on `socket`. After a `/clear` the next one there goes
/// on as it.
fn closes(
    root: &Path,
    socket: &str,
    session: &str,
    hook: &Value,
    asked: &Asked,
) -> vigia_core::Result<()> {
    let lineage = Lineage::open(root);
    // For a start that was never reported.
    let continued = carry_on(root, socket, session, asked);
    let cleared = hook.get("reason").and_then(Value::as_str) == Some("clear");
    // The next one can have started first, and taken this one over.
    if cleared && lineage.next(session).is_none() {
        lineage.put_cleared(socket, session)?;
    } else if continued.is_ok() {
        settle(root, socket, session)?;
    }
    continued
}

/// Record that `session` is what the session a `/clear` ended on `socket` goes on
/// as, unless that one runs on in another terminal. Doing it twice changes
/// nothing, and the next prompt does it when a hook did not.
fn carry_on(root: &Path, socket: &str, session: &str, asked: &Asked) -> vigia_core::Result<()> {
    let lineage = Lineage::open(root);
    let Some(old) = lineage.cleared(socket).filter(|old| old != session) else {
        return Ok(());
    };
    let there = registered(root, &old).map(|it| it.socket);
    if there
        .as_deref()
        .is_none_or(|there| !asked.runs_on(there, socket))
    {
        lineage.put(&old, session)?;
        if there.is_some() {
            unregister(root, &old)?;
        }
    }
    Ok(())
}

/// Forget the `/clear` on `socket`, once `session`, which follows it, is
/// registered. Until then the mark is what says the agent has not ended.
fn settle(root: &Path, socket: &str, session: &str) -> vigia_core::Result<()> {
    let lineage = Lineage::open(root);
    match lineage.cleared(socket) {
        Some(old) if old != session => lineage.forget_cleared(socket),
        _ => Ok(()),
    }
}

/// Whether the session of a hook that `began` then went on as another on the same
/// socket since, so the hook is out of date.
fn went_on(root: &Path, here: &Registration, began: SystemTime) -> bool {
    let lineage = Lineage::open(root);
    let now = lineage.now(&here.session);
    now != here.session
        && lineage.went_on_since(&here.session, began)
        && registered(root, &now).is_some_and(|it| it.socket == here.socket)
}

/// The sockets a hook may have to ask, asked before its turn: one that refuses is
/// asked again later, and every other hook would wait for that.
struct Asked(Vec<(String, bool)>);

impl Asked {
    /// Asks for the session a `/clear` ended on `here`, and for the one that `ends`.
    fn before(root: &Path, here: &str, ends: Option<&str>) -> Self {
        let wait = if ends.is_some() {
            END_SWEEP_WAIT
        } else {
            SWEEP_WAIT
        };
        let cleared = Lineage::open(root).cleared(here);
        let sessions = [ends.map(str::to_owned), cleared];
        let sockets = sessions.into_iter().flatten().filter_map(|session| {
            let there = registered(root, &session)?.socket;
            (there != here).then_some(there)
        });
        let mut sockets: Vec<String> = sockets.collect();
        sockets.dedup();
        let asked = sockets.into_iter().map(|there| {
            let runs = runs_on(&there, here, wait);
            (there, runs)
        });
        Self(asked.collect())
    }

    /// As [`runs_on`], asking now only where the state changed since.
    fn runs_on(&self, there: &str, here: &str) -> bool {
        let known = self.0.iter().find(|(socket, _)| socket == there);
        known.map_or_else(
            || runs_on(there, here, END_SWEEP_WAIT),
            |(_, runs)| there != here && *runs,
        )
    }
}

/// Whether a session registered at `there` runs on in another terminal than the
/// one on `here`. One that was killed left its registration behind.
fn runs_on(there: &str, here: &str, wait: Duration) -> bool {
    let gone = || {
        let failed = post::probe(there).err().map(|e| e.kind());
        match failed {
            Some(io::ErrorKind::NotFound) => Some(true),
            Some(io::ErrorKind::ConnectionRefused) => None,
            _ => Some(false),
        }
    };
    if there == here {
        return false;
    }
    let gone = gone().or_else(|| {
        // Busy, or killed: as in `sweep`, one refusal does not tell.
        std::thread::sleep(wait);
        gone()
    });
    gone == Some(false)
}

/// Forget that `session` is registered, for one whose end was not reported.
fn unregister(root: &Path, session: &str) -> vigia_core::Result<()> {
    Registry::remove_everywhere(root, session)?;
    Whereabouts::open(root).clear(session)
}

/// What the store holds that is not resolved, split by what each note is
/// waiting on.
///
/// Three counts rather than three arguments: transposing two of them is a
/// silent wrong answer, and the type is what stops it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pending {
    /// Written by the reader and not yet listed by the agent.
    pub open: usize,
    /// Listed, not answered, not resolved: the agent still owes it work.
    pub read: usize,
    /// Answered with `reply` and left unresolved, so it waits on the reader.
    pub replied: usize,
}

/// What a listing is waiting on, which is the half of this that no test could
/// reach while it lived inside [`pending`].
#[must_use]
pub fn pending_of(listing: &Listing) -> Pending {
    let mut counts = Pending::default();
    for note in &listing.notes {
        match (note.status, note.reply.is_some()) {
            (Status::Resolved, _) => {}
            (Status::Open, _) => counts.open += 1,
            // A reply leaves the note unresolved, so it waits on the reader
            // and the agent owes this one nothing further.
            (Status::Seen, true) => counts.replied += 1,
            (Status::Seen, false) => counts.read += 1,
        }
    }
    counts
}

/// The line a `UserPromptSubmit` hook puts in front of the agent, or `None`
/// when nothing is pending: an empty store should cost the reader's next
/// prompt nothing at all.
#[must_use]
pub fn pending_line(pending: Pending) -> Option<String> {
    let mut said: Vec<String> = Vec::new();
    match pending.open {
        0 => {}
        1 => said.push(
            "1 open note in vigia. Call the vigia MCP server's notes tool to read it.".to_owned(),
        ),
        many => said.push(format!(
            "{many} open notes in vigia. Call the vigia MCP server's notes tool to read them."
        )),
    }
    match pending.read {
        0 => {}
        1 => said.push(
            "1 note in vigia is read and not resolved. Resolve it with the resolve tool when \
             its work is done."
                .to_owned(),
        ),
        many => said.push(format!(
            "{many} notes in vigia are read and not resolved. Resolve each with the resolve \
             tool when its work is done."
        )),
    }
    match pending.replied {
        0 => {}
        1 => said.push("1 note in vigia is waiting on the reader after your reply.".to_owned()),
        many => said.push(format!(
            "{many} notes in vigia are waiting on the reader after your replies."
        )),
    }
    (!said.is_empty()).then(|| said.join(" "))
}

/// `vigia mcp pending`: say how many notes are waiting, for the hook rung that
/// every reader gets whether or not a socket is registered.
///
/// A store it cannot read counts none and says nothing, rather than reporting.
/// This runs on every prompt the reader types, and a hook that writes to stderr
/// or exits non-zero puts a line in front of them every one of them; the notes
/// are still in the store for the agent's own listing.
pub fn pending() -> ExitCode {
    if let Some(line) = pending_with(&hook_stdin(), |key: &str| std::env::var(key).ok()) {
        println!("{line}");
    }
    ExitCode::SUCCESS
}

/// How a prompt begins that no reader typed: a note from the pane, a message from
/// another session, the end of a background task, and word that a session went
/// idle. Observed on Claude Code 2.1.347, whose payload has no field for it. A
/// scheduled prompt looks like a typed one.
const AUTOMATIC: [&str; 4] = [
    post::OPENING,
    "<cross-session-message ",
    "<task-notification>",
    "[Cross-session idle notice]",
];

/// Whether the reader typed `prompt`, as far as it shows.
fn typed(prompt: &str) -> bool {
    !AUTOMATIC.iter().any(|opening| prompt.starts_with(opening))
}

/// Record that the reader has just prompted `session`, which orders the agents a
/// pane sends to. A write that fails leaves the time before.
fn note_prompt(session: &str, workdir: &Path, env: &impl Fn(&str) -> Option<String>) {
    let registry = state::state_root(cfg!(windows), env)
        .and_then(|root| Registry::open(&root, workdir).ok())
        .filter(|registry| registry.get(session).is_some());
    if let Some(registry) = registry {
        let _ = registry.put_prompt(session, SystemTime::now());
    }
}

/// The line [`pending`] puts up, given its payload and environment. The payload
/// first registers a session that is not, or moves one whose prompt comes from
/// another worktree, and the line is about the notes of the one it is in.
pub fn pending_with(payload: &str, env: impl Fn(&str) -> Option<String>) -> Option<String> {
    let began = SystemTime::now();
    let payload = hook_payload(payload);
    if hook_event(&payload) == Some(TOOL_EVENT) {
        return agent_steps(&payload, &env, began);
    }
    let session = payload.get("session_id").and_then(Value::as_str);
    let root = state::state_root(cfg!(windows), &env);
    let here = match hooked(&payload, &env) {
        Some(Hooked::Put(here)) => Some(here),
        _ => None,
    };
    let mut turn = None;
    let mut continued = false;
    if let (Some(root), Some(here)) = (&root, &here) {
        let asked = Asked::before(root, &here.socket, None);
        let lineage = Lineage::open(root);
        turn = lineage.turn(false, TURN_WAIT);
        if went_on(root, here, began) {
            return None;
        }
        continued = carry_on(root, &here.socket, &here.session, &asked).is_ok();
        // It runs, so it is itself: one resumed whose start was not reported.
        let _ = lineage.forget(&here.session);
    }
    let followed = follow(&payload, &env);
    if let (Some(root), Some(session)) = (&root, session)
        && let Some(registry) = Registry::of_session(root, session)
        && registry.get(session).is_some()
    {
        if let Some(here) = here.filter(|_| continued) {
            let _ = settle(root, &here.socket, session);
        }
        if let Some(workdir) = &followed {
            let _ = take_over(root, workdir, session, registry.title(session), turn);
        }
    }
    let prompt = payload.get("prompt").and_then(Value::as_str);
    if prompt.is_none_or(typed)
        && let Some((session, workdir)) = session.zip(followed.as_deref())
    {
        note_prompt(session, workdir, &env);
    }
    let workdir = followed.or_else(|| {
        let project = project_dir(&env).unwrap_or_else(|| PathBuf::from("."));
        Some(Worktree::discover(project).ok()?.workdir().to_path_buf())
    });
    let own = workdir.and_then(|workdir| state::store_for(&workdir, &env)?.ok());
    let pending = own
        .as_ref()
        .and_then(|store| store.list().ok())
        .map_or_else(Pending::default, |listing| {
            pending_of(&listing.of_session(session.unwrap_or_default()))
        });
    let mut said: Vec<String> = pending_line(pending).into_iter().collect();
    if let (Some(root), Some(session)) = (state::state_root(cfg!(windows), &env), session) {
        for (workdir, store) in away(&root, session, own.as_ref()) {
            let Ok(listing) = store.list() else { continue };
            if let Some(line) = pending_line(pending_of(&listing.sent_to(session))) {
                said.push(format!("In {}: {line}", shown(&workdir)));
            }
        }
    }
    (!said.is_empty()).then(|| said.join(" "))
}

/// The loop: read stdin a line at a time until it closes, answer on stdout,
/// and announce the store's changes from the watch thread on the same stdout
/// under one lock, so no two messages interleave.
pub fn serve() -> ExitCode {
    let env = |key: &str| std::env::var(key).ok();
    let project = project_dir(&env);
    let mut server = Server::open(project.as_deref(), env);
    if let Some(notice) = server.notice() {
        eprintln!("vigia mcp: {notice}");
    }
    if let Some(why) = server.refusal() {
        eprintln!("vigia mcp: {why}");
    }
    let offered = server.offer();
    let out = Arc::new(Mutex::new(io::stdout()));
    let mut armed = Armed::NotYet;
    // The watch on the session's place, so a move is announced and a client that
    // reads the resource then is served the new store, and the one that tells of
    // a note in another worktree.
    let mut place: Option<(Option<PathBuf>, Watch, Watch)> = None;
    let stdin = io::stdin();
    for line in stdin.lock().lines() {
        let line = match line {
            Ok(line) => line,
            // A line that is not UTF-8 is not a message, and the protocol says
            // what to answer; the bytes are consumed, so the next line still reads.
            Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                let refused =
                    error_line(Value::Null, PARSE_ERROR, &format!("parse error: {e}"), None);
                if emit(&out, &refused).is_err() {
                    return ExitCode::SUCCESS;
                }
                continue;
            }
            Err(e) => {
                eprintln!("vigia mcp: could not read stdin: {e}");
                return ExitCode::FAILURE;
            }
        };
        if let Some(offered) = &offered {
            keep(&offered.0);
        }
        // Before the answer, so what it reads is what the new watch goes on from.
        if matches!(&armed, Armed::Watching(watch) if watch.stale()) {
            armed = arm(&server, &out);
        }
        if let Some(reply) = server.handle(&line)
            && emit(&out, &reply).is_err()
        {
            // The client went away; there is nobody to answer.
            return ExitCode::SUCCESS;
        }
        // A move changes what the resource reads, so it is announced as a
        // store change is.
        if server.take_moved() {
            armed = Armed::NotYet;
            if server.initialised() && emit(&out, LIST_CHANGED).is_err() {
                return ExitCode::SUCCESS;
            }
        }
        // Announcing before the handshake would be a message the client did
        // not ask for, so the watch waits for it, and then for the store to
        // exist.
        if matches!(armed, Armed::NotYet) && server.initialised() {
            armed = arm(&server, &out);
        }
        // Armed again when the session's id changed, as after a `/clear`.
        let file = server.place_file();
        let stale = place.as_ref().is_none_or(|(armed, watch, bell)| {
            *armed != file || (file.is_some() && (unarmed(watch) || unarmed(bell)))
        });
        if server.initialised() && stale {
            let watch = file.as_deref().and_then(|file| {
                let announce = announcer(&out);
                let record = offered.as_ref().map(|offered| Arc::clone(&offered.0));
                let placed = move || {
                    if let Some(record) = &record {
                        keep(record);
                    }
                    announce();
                };
                vigia_core::watch_file(file, placed).ok().flatten()
            });
            let bell = server.bell().and_then(|bell| {
                vigia_core::watch_file(&bell, announcer(&out))
                    .ok()
                    .flatten()
            });
            place = Some((file, watch, bell));
        }
    }
    ExitCode::SUCCESS
}

/// Whether `watch` is not on its file's own folder, as before the first session
/// of all made that folder.
fn unarmed(watch: &Watch) -> bool {
    watch
        .as_ref()
        .is_none_or(|watch| watch.waiting() || watch.lost())
}

fn arm(server: &Server, out: &Arc<Mutex<io::Stdout>>) -> Armed {
    let Some(store) = server.store() else {
        return Armed::Failed;
    };
    let watch = match store.watch_sent(announcer(out)) {
        Ok(Some(watch)) => watch,
        Ok(None) => return Armed::NotYet,
        Err(e) => {
            eprintln!("vigia mcp: cannot watch the store: {e}");
            return Armed::Failed;
        }
    };
    // What changed as it armed can have sent nothing. The client's next request
    // arms again.
    if watch.stale() {
        let _ = emit(out, LIST_CHANGED);
    }
    Armed::Watching(Box::new(watch))
}

/// A callback that announces `list_changed` from a thread of its own, which
/// ends when the callback is dropped.
fn announcer(out: &Arc<Mutex<io::Stdout>>) -> impl Fn() + Send + 'static {
    // One slot: an event that arrives while an announcement is pending is that
    // announcement, so a burst is one line and a client that stops reading
    // holds one unit, not a queue of them.
    let (tx, rx) = mpsc::sync_channel::<()>(1);
    let out = Arc::clone(out);
    std::thread::spawn(move || {
        while rx.recv().is_ok() {
            if emit(&out, LIST_CHANGED).is_err() {
                break;
            }
        }
    });
    move || {
        let _ = tx.try_send(());
    }
}

/// One message, one line, flushed, under the lock the watch thread shares.
fn emit(out: &Mutex<io::Stdout>, line: &str) -> io::Result<()> {
    let mut out = out.lock().unwrap_or_else(PoisonError::into_inner);
    out.write_all(line.as_bytes())?;
    out.write_all(b"\n")?;
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file that counts the bytes read from it.
    struct Counted(io::Cursor<Vec<u8>>, u64);

    impl Read for Counted {
        fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
            let read = self.0.read(to)?;
            self.1 += read as u64;
            Ok(read)
        }
    }

    impl Seek for Counted {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.0.seek(to)
        }
    }

    /// Whether a transcript of 2 MB, then an answer, then a record of `after` bytes
    /// ends with that answer, and how much of it was read to say so.
    fn read_back(after: usize) -> (bool, u64) {
        let record = |bytes: usize| {
            let content = "x".repeat(bytes);
            json!({ "type": "attachment", "attachment": { "type": "hook_success", "content": content } })
        };
        let answer = json!({ "type": "assistant", "message": {
            "stop_reason": "end_turn",
            "content": [{ "type": "text", "text": "done" }],
        }});
        let whole = format!("{}\n{answer}\n{}\n", record(2_000_000), record(after));
        let mut file = Counted(io::Cursor::new(whole.into_bytes()), 0);
        (answer_is(&mut file, "done", true).expect("read"), file.1)
    }

    #[test]
    fn transcript_read_from_end() {
        assert_eq!(read_back(10), (true, TAIL));
        assert_eq!(read_back(100_000), (true, TAIL + 4 * TAIL));
    }

    /// A watch callback that writes the record as the server ends, or after it,
    /// leaves none behind.
    #[test]
    fn ended_server_forgotten() {
        let root = std::env::temp_dir().join(format!("vigia-ended-{}", std::process::id()));
        let servers = Servers::open(&root);
        let socket = "inbox.sock".to_owned();
        let offered = Offered(Arc::new(Mutex::new(Some(Record {
            servers: servers.clone(),
            socket: socket.clone(),
        }))));
        let record = Arc::clone(&offered.0);
        keep(&record);
        assert!(servers.answers(&socket));

        // A callback halfway through its write.
        let writing = record.lock().expect("lock");
        let ending = std::thread::spawn(move || drop(offered));
        std::thread::sleep(Duration::from_millis(50));
        servers.add(&socket, std::process::id()).expect("add");
        drop(writing);
        ending.join().expect("the server ended");
        assert!(!servers.answers(&socket), "the write outlived the server");

        keep(&record);
        let kept = servers.answers(&socket);
        let _ = fs::remove_dir_all(&root);
        assert!(!kept, "written after the server ended");
    }

    #[test]
    fn shown_path() {
        for (path, said) in [
            (r"\\?\C:\api", r"C:\api"),
            (r"\\?\UNC\host\share\api", r"\\host\share\api"),
            ("/home/me/api", "/home/me/api"),
        ] {
            assert_eq!(shown(Path::new(path)), said);
        }
    }
}
