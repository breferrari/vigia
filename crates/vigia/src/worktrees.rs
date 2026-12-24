//! The worktree menu: the repository's worktrees, dropped from the header's name.
//! Its keys and presses take the history list's route.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use vigia_core::{Activity, Agent, Drift, Files, Head, Other, Reach, Subagent, Tally};

/// A worktree whose folder is gone. Provisional.
const MISSING: &str = "missing";
/// A worktree whose folder or `gitdir` cannot be read. Provisional.
const UNREADABLE: &str = "unreadable";
/// After the name of a worktree with no branch.
const DETACHED: &str = "detached";
/// After the name of a locked worktree that can be read. Provisional.
const LOCKED: &str = "locked";
/// The pane's own worktree, in the activity column.
pub const HERE: [&str; 2] = ["you are here", "here"];
/// What the activity column says on the worktree `-` opens. Provisional.
pub const PREVIOUS: &str = "previous";
/// Session lines a worktree shows before the rest fold into one. Provisional.
pub const SESSION_LINES: usize = 3;
/// The columns of an agent's name in the narrowest agent column. Names that read
/// alike in these are told apart.
pub(crate) const NAME_LEAST: usize = 12;
/// The short id's length, and the most it grows to stay unique.
const SHORT_ID: (usize, usize) = (4, 8);

/// The menu as one frame draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeMenu {
    /// Where the reader is inside it.
    pub caret: crate::positions::Caret,
    /// Its rows, the pane's own first.
    pub rows: Arc<[MenuRow]>,
    /// When the activity was read, which the ages count from.
    pub now: Instant,
    /// The changed files of the worktree under the cursor, once listed.
    pub files: Option<Arc<Files>>,
    /// The worktrees folded into the last line, which the caret stops on
    /// after the rows.
    pub folded: usize,
    /// The worktree the pane was in before, which `-` opens.
    pub previous: Option<PathBuf>,
}

/// One worktree's row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuRow {
    /// Its canonical folder, which holds the cursor on it.
    pub key: PathBuf,
    /// The branch, or the folder with what it lacks.
    pub name: String,
    /// Why it cannot be read; the whole row is dim.
    pub reason: Option<&'static str>,
    /// One label per registered session, oldest first, then one per agent that a
    /// session elsewhere started.
    pub sessions: Vec<String>,
    /// Its writes since the pane started. `None` for the pane's own.
    pub activity: Option<Activity>,
    /// Its changes and commits ahead of the pane's own, once counted.
    pub tally: Option<Tally>,
    /// Its branch against its upstream, once counted.
    pub drift: Option<Drift>,
    /// Whether that count or its commits' is still to come, or failed, so none
    /// drawn does not mean none.
    pub uncounted: bool,
    /// Whether it is the pane's own worktree.
    pub own: bool,
}

impl MenuRow {
    /// Whether it folds into the menu's last line: another readable worktree
    /// with no session, no changed file, no commits and no marks, not being written.
    #[must_use]
    pub fn folds(&self, now: Instant) -> bool {
        let quiet = self
            .tally
            .is_some_and(|tally| tally.files == 0 && tally.ahead == 0);
        let level = !self.uncounted && self.drift.as_ref().is_none_or(Drift::is_level);
        self.opens() && self.sessions.is_empty() && quiet && level && !self.live(now)
    }

    /// Take what `others` has counted of it.
    pub fn take_counts(&mut self, others: &vigia_core::Others, listed: &[Other]) {
        self.tally = others.tally(&self.key);
        let other = listed.iter().find(|other| other.key() == self.key);
        let branch = other.and_then(|other| match &other.head {
            Head::Branch(branch) => Some(branch.as_str()),
            _ => None,
        });
        let counted = others.drift_of(&self.key);
        let counted = counted.filter(|it| it.branch.as_deref() == branch);
        self.uncounted = counted.is_none() || !others.commits_counted(&self.key);
        self.drift = counted
            .and_then(|it| it.drift)
            .filter(|_| self.reason.is_none());
    }

    /// Whether the pane can open it: another worktree it can read.
    #[must_use]
    pub fn opens(&self) -> bool {
        !self.own && self.reason.is_none()
    }

    /// Whether its worktree was written within the pulse's span of `now`.
    #[must_use]
    pub fn live(&self, now: Instant) -> bool {
        self.activity
            .and_then(|activity| activity.last)
            .is_some_and(|last| now.saturating_duration_since(last) < vigia_core::PULSE_SPAN)
    }
}

/// The pane's own worktree.
#[derive(Debug, Clone)]
pub struct Own {
    /// Its folder, spelled as [`Other::key`] spells the others.
    pub key: PathBuf,
    /// Its folder.
    pub workdir: PathBuf,
    /// Its branch, `None` when detached.
    pub branch: Option<String>,
}

/// The worktree `-` opens once the pane has gone from `here` to `to`.
pub fn previous_after(
    previous: Option<PathBuf>,
    here: PathBuf,
    to: &Path,
    removed: bool,
) -> Option<PathBuf> {
    if here == to {
        return previous;
    }
    // A removed worktree is not one to go back to.
    let before = if removed { previous } else { Some(here) };
    before.filter(|before| before != to)
}

/// The menu's rows: the pane's own, then the others by name.
pub fn menu_rows(
    own: &Own,
    others: &[(Other, Activity)],
    mut sessions: impl FnMut(&Path) -> Vec<Agent>,
) -> Vec<MenuRow> {
    let head = own.branch.clone().map_or(Head::Detached, Head::Branch);
    let mut found = vec![(
        MenuRow {
            key: own.key.clone(),
            name: name_of(&own.workdir, &head, false),
            reason: None,
            sessions: Vec::new(),
            activity: None,
            tally: None,
            drift: None,
            uncounted: false,
            own: true,
        },
        sessions(&own.key),
    )];
    let mut rest: Vec<(MenuRow, Vec<Agent>)> = others
        .iter()
        .map(|(other, activity)| {
            let reason = match other.reach {
                Reach::Open => None,
                Reach::Missing => Some(MISSING),
                Reach::Unreadable => Some(UNREADABLE),
            };
            let row = MenuRow {
                key: other.key().to_path_buf(),
                name: row_name(
                    &other.workdir,
                    &other.head,
                    other.reach,
                    other.locked.is_some(),
                ),
                reason,
                sessions: Vec::new(),
                activity: Some(*activity),
                tally: None,
                drift: None,
                uncounted: true,
                own: false,
            };
            let listed = if reason.is_none() {
                sessions(other.key())
            } else {
                Vec::new()
            };
            (row, listed)
        })
        .collect();
    rest.sort_by(|(a, _), (b, _)| a.name.cmp(&b.name).then_with(|| a.key.cmp(&b.key)));
    found.extend(rest);
    let ids: Vec<&str> = found
        .iter()
        .flat_map(|(_, listed)| listed)
        .filter(|session| session.title.is_none())
        .map(|session| session.id.as_str())
        .collect();
    let short = short_len(&ids);
    found
        .into_iter()
        .map(|(mut row, listed)| {
            row.sessions = labelled(listed, short)
                .into_iter()
                .map(|session| session.label)
                .collect();
            row
        })
        .collect()
}

/// Before the name of an agent that a session started, in the menu.
pub(crate) const STARTED_BY: char = '↳';

/// What each session is called, for naming the agents it started.
#[derive(Debug, Clone)]
pub struct Names {
    named: Vec<crate::notes::Recipient>,
    short: usize,
}

impl Names {
    /// The names of `listed`, the sessions the menus list, as they give them, and
    /// of the `rest` in the same length.
    #[must_use]
    pub fn of(listed: Vec<Agent>, rest: Vec<Agent>) -> Self {
        let untitled = listed.iter().filter(|session| session.title.is_none());
        let ids: Vec<&str> = untitled.map(|session| session.id.as_str()).collect();
        let short = short_len(&ids);
        Self {
            named: labelled(listed.into_iter().chain(rest).collect(), short),
            short,
        }
    }

    /// The sessions that have a title, each an id and its title.
    pub(crate) fn titled(sessions: impl Iterator<Item = (String, String)>) -> Self {
        let named = sessions.map(|(id, label)| crate::notes::Recipient { id, label });
        Self {
            named: named.collect(),
            short: SHORT_ID.0,
        }
    }

    fn session(&self, id: &str) -> String {
        let named = self.named.iter().find(|session| session.id == id);
        named.map_or_else(
            || session_name(id, self.short),
            |session| session.label.clone(),
        )
    }
}

/// Add to each of `rows` a line for each agent running there, after its sessions:
/// by the name [`agents_here`] gives it, or by its session where no task is known.
pub fn add_agents(
    rows: &mut [MenuRow],
    names: &Names,
    mut agents: impl FnMut(&Path) -> Vec<Subagent>,
) {
    for row in rows.iter_mut().filter(|row| row.reason.is_none()) {
        let found = agents(&row.key);
        let running: Vec<&Subagent> = found.iter().filter(|agent| agent.runs()).collect();
        let labels = running.iter().map(|agent| {
            let name = match &agent.task {
                Some(task) => task_name(agent, task, &running, names),
                None => names.session(&agent.session),
            };
            format!("{STARTED_BY} {name}")
        });
        row.sessions.extend(labels);
    }
}

/// The running ones of `agents`, the agents of one worktree, the one started last
/// first, each by the name every part of the pane calls it: what it was started to
/// do, or its type and its session where that is not known. Its id is in the name
/// too where two would read alike.
#[must_use]
pub fn agents_here(agents: &[Subagent], names: &Names) -> Vec<crate::notes::Recipient> {
    let mut running: Vec<&Subagent> = agents.iter().filter(|agent| agent.runs()).collect();
    running.sort_by_key(|agent| std::cmp::Reverse(agent.started));
    let named = running.iter().map(|agent| crate::notes::Recipient {
        id: agent.id.clone(),
        label: match &agent.task {
            Some(task) => task_name(agent, task, &running, names),
            None => type_name(agent, &running, names),
        },
    });
    named.collect()
}

/// The name of `agent`, one of those `running`, which was started to do `task`.
/// The id comes first, because a name is cut at its end.
fn task_name(agent: &Subagent, task: &str, running: &[&Subagent], names: &Names) -> String {
    let cut = |name: &str| crate::render::clipped(name, NAME_LEAST);
    let shown = cut(task);
    let tasks = running
        .iter()
        .filter(|it| it.task.as_deref().is_some_and(|task| cut(task) == shown));
    let alike: Vec<&str> = tasks.map(|it| it.id.as_str()).collect();
    if alike.len() > 1 || names.named.iter().any(|it| cut(&it.label) == shown) {
        format!("{} {task}", short_id(agent, &alike))
    } else {
        task.to_owned()
    }
}

/// The start of the id of `agent`, as long as tells it apart from those `alike`.
fn short_id(agent: &Subagent, alike: &[&str]) -> String {
    agent.id.chars().take(short_len(alike)).collect()
}

/// The name of `agent`, one of those `running`, by its type and its session.
fn type_name(agent: &Subagent, running: &[&Subagent], names: &Names) -> String {
    let session = names.session(&agent.session);
    let alike = running
        .iter()
        .filter(|it| it.task.is_none() && it.kind == agent.kind && it.session == agent.session);
    let alike: Vec<&str> = alike.map(|it| it.id.as_str()).collect();
    if alike.len() > 1 {
        let id = short_id(agent, &alike);
        format!("{} {id} of {session}", agent.kind)
    } else {
        format!("{} of {session}", agent.kind)
    }
}

/// The agent of `agents` that finished last.
#[must_use]
pub fn finished_last(agents: &[Subagent]) -> Option<&Subagent> {
    let finished = agents.iter().filter(|agent| !agent.runs());
    finished.max_by_key(|agent| agent.finished)
}

/// The sessions working in the pane's own worktree, oldest first, named as
/// the menu names them.
pub fn own_sessions(
    own: &Path,
    others: &[Other],
    mut sessions: impl FnMut(&Path) -> Vec<Agent>,
) -> Vec<crate::notes::Recipient> {
    let mine = sessions(own);
    let rest: Vec<Agent> = others
        .iter()
        .filter(|other| other.reach == Reach::Open)
        .flat_map(|other| sessions(other.key()))
        .collect();
    let ids: Vec<&str> = mine
        .iter()
        .chain(&rest)
        .filter(|session| session.title.is_none())
        .map(|session| session.id.as_str())
        .collect();
    let short = short_len(&ids);
    labelled(mine, short)
}

/// The agents working outside the pane's own worktree, as the notes list offers
/// them: each by its title or short id, with its folder, the one prompted last
/// first and those that cannot be picked at the end.
#[must_use]
pub fn agents_away(mut away: Vec<vigia_core::Away>) -> Vec<crate::outbox::Agent> {
    away.sort_by_key(|it| (!it.answers, std::cmp::Reverse(it.agent.active)));
    let agents: Vec<Agent> = away.iter().map(|it| it.agent.clone()).collect();
    let named = Names::of(agents.clone(), Vec::new()).named;
    let last = |path: &Path| {
        let name = path.file_name().unwrap_or(path.as_os_str());
        name.to_string_lossy().into_owned()
    };
    away.iter()
        .map(|it| {
            let folder = last(&it.workdir);
            // Two checkouts of one name are told apart by what holds them.
            let shared = away
                .iter()
                .any(|other| other.workdir != it.workdir && last(&other.workdir) == folder);
            let folder = match it.workdir.parent().filter(|_| shared) {
                Some(parent) => format!("{}/{folder}", last(parent)),
                None => folder,
            };
            let name = named.iter().find(|named| named.id == it.agent.id);
            crate::outbox::Agent {
                id: it.agent.id.clone(),
                name: name.map_or_else(String::new, |named| named.label.clone()),
                elsewhere: Some(folder),
                outdated: !it.answers,
            }
        })
        .collect()
}

/// `listed`, oldest first, each named by its title or its short id.
fn labelled(mut listed: Vec<Agent>, short: usize) -> Vec<crate::notes::Recipient> {
    listed.sort_by(|a, b| a.written.cmp(&b.written).then_with(|| a.id.cmp(&b.id)));
    listed
        .into_iter()
        .map(|session| {
            let label = session
                .title
                .unwrap_or_else(|| session_name(&session.id, short));
            crate::notes::Recipient {
                id: session.id,
                label,
            }
        })
        .collect()
}

/// What an untitled session is called, by the first `short` of its id.
pub fn session_name(id: &str, short: usize) -> String {
    let id: String = id.chars().take(short).collect();
    format!("session {id}")
}

/// The shortest id length, from four to eight, at which `ids` are told apart.
fn short_len(ids: &[&str]) -> usize {
    (SHORT_ID.0..SHORT_ID.1)
        .find(|&len| {
            let mut seen: Vec<String> = ids
                .iter()
                .map(|id| id.chars().take(len).collect())
                .collect();
            seen.sort();
            seen.windows(2).all(|pair| pair[0] != pair[1])
        })
        .unwrap_or(SHORT_ID.1)
}

/// An other worktree's name. One that cannot be read is named by its folder.
fn row_name(workdir: &Path, head: &Head, reach: Reach, locked: bool) -> String {
    match reach {
        Reach::Unreadable => name_of(workdir, &Head::Unknown, false),
        Reach::Open | Reach::Missing => name_of(workdir, head, locked && reach == Reach::Open),
    }
}

/// The branch, or the folder; then what it lacks or holds, in brackets.
fn name_of(workdir: &Path, head: &Head, locked: bool) -> String {
    let folder = workdir
        .file_name()
        .map_or_else(|| workdir.to_string_lossy(), |name| name.to_string_lossy())
        .into_owned();
    let (base, detached) = match head {
        Head::Branch(branch) => (branch.clone(), false),
        Head::Detached => (folder, true),
        Head::Unknown => (folder, false),
    };
    let marks: Vec<&str> = [(detached, DETACHED), (locked, LOCKED)]
        .into_iter()
        .filter_map(|(on, mark)| on.then_some(mark))
        .collect();
    if marks.is_empty() {
        base
    } else {
        format!("{base} ({})", marks.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: &str, title: Option<&str>, at: u64) -> Agent {
        Agent {
            id: id.to_owned(),
            title: title.map(str::to_owned),
            written: std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(at),
            active: std::time::SystemTime::UNIX_EPOCH,
        }
    }

    #[test]
    fn away_named() {
        let away = |id: &str, title, tree: &str, answers| vigia_core::Away {
            agent: session(id, title, 1),
            workdir: tree.into(),
            answers,
        };
        let agents = agents_away(vec![
            away("aaaa", Some("fix the login"), "/w/one/api", true),
            away("bbbb", None, "/w/two/api", true),
            away("cccc", None, "/w/web", false),
            vigia_core::Away {
                agent: Agent {
                    active: std::time::UNIX_EPOCH + std::time::Duration::from_secs(9),
                    ..session("dddd", None, 1)
                },
                workdir: "/w/last".into(),
                answers: true,
            },
            vigia_core::Away {
                agent: Agent {
                    active: std::time::UNIX_EPOCH + std::time::Duration::from_secs(99),
                    ..session("eeee", None, 1)
                },
                workdir: "/w/old".into(),
                answers: false,
            },
        ]);
        let shown: Vec<_> = agents
            .iter()
            .map(|it| (it.name.as_str(), it.elsewhere.as_deref(), it.outdated))
            .collect();
        assert_eq!(
            shown,
            [
                ("session dddd", Some("last"), false),
                ("fix the login", Some("one/api"), false),
                ("session bbbb", Some("two/api"), false),
                ("session eeee", Some("old"), true),
                ("session cccc", Some("web"), true),
            ]
        );
    }

    /// An agent read back from a record, since only the core makes one.
    fn on_record() -> Subagent {
        let root =
            std::env::temp_dir().join(format!("vigia-names-{}", vigia_core::Store::new_id()));
        let tree = root.join("tree");
        std::fs::create_dir_all(&tree).expect("folder");
        let registry = vigia_core::Registry::open(&root, &root).expect("registry");
        registry
            .put(&vigia_core::Registration {
                session: "s1".to_owned(),
                socket: "/w/s1.sock".to_owned(),
                token: "token".to_owned(),
                written: std::time::SystemTime::now(),
            })
            .expect("register");
        vigia_core::Whereabouts::open(&root)
            .set("s1", &root, "/w")
            .expect("place");
        let agents = vigia_core::Subagents::open(&root);
        let done = agents.start("a1", "s1", "general-purpose", &tree, "/w/own");
        assert!(done.expect("start"));
        let agent = agents.get("a1").expect("on record");
        std::fs::remove_dir_all(&root).expect("clean");
        agent
    }

    fn started(id: &str, session: &str, task: Option<&str>) -> Subagent {
        let mut agent = on_record();
        agent.id = id.to_owned();
        agent.session = session.to_owned();
        agent.task = task.map(str::to_owned);
        agent.started = std::time::UNIX_EPOCH;
        agent
    }

    /// The names of `agents` in the note box and in the menu, beside sessions
    /// called `vigia` and `Fix the login`.
    fn both(agents: &[Subagent]) -> (Vec<String>, Vec<String>) {
        let listed = vec![
            session("s1", Some("vigia"), 1),
            session("s2", Some("Fix the login"), 2),
        ];
        let names = Names::of(listed, Vec::new());
        let boxed = agents_here(agents, &names).into_iter();
        let own = Own {
            key: "/w/own".into(),
            workdir: "/w/own".into(),
            branch: None,
        };
        let mut rows = menu_rows(&own, &[], |_| Vec::new());
        add_agents(&mut rows, &names, |_| agents.to_vec());
        (boxed.map(|it| it.label).collect(), rows[0].sessions.clone())
    }

    #[test]
    fn task_names() {
        let long = "Take issue 1102: name agents by task";
        let (boxed, menu) = both(&[
            started("a1111", "s1", Some("Fix issue 19")),
            started("a2222", "s1", Some(long)),
            started("a4444", "s1", Some("Review the diff")),
            started("a3333", "s1", None),
        ]);
        assert_eq!(
            boxed,
            [
                "Fix issue 19",
                long,
                "Review the diff",
                "general-purpose of vigia"
            ]
        );
        let long = format!("↳ {long}");
        assert_eq!(
            menu,
            ["↳ Fix issue 19", &*long, "↳ Review the diff", "↳ vigia"]
        );
    }

    #[test]
    fn alike_task_names() {
        // The same task, of two sessions; one that differs after the cut; one that
        // reads like a session; wide ones that differ after the cut.
        let (boxed, menu) = both(&[
            started("a1111", "s1", Some("Review the unread fixes")),
            started("a1112", "s2", Some("Review the unread fixes")),
            started("a2222", "s1", Some("Review the unread tests")),
            started("a3333", "s1", Some("Fix the login")),
            started("a4444", "s1", Some("修正修正修正修正一")),
            started("a5555", "s1", Some("修正修正修正修正二")),
            // Alike in 12 columns and not in 16.
            started("a6666", "s1", Some("Take issue 19")),
            started("a7777", "s1", Some("Take issue 1102")),
        ]);
        assert_eq!(
            boxed,
            [
                "a1111 Review the unread fixes",
                "a1112 Review the unread fixes",
                "a2222 Review the unread tests",
                "a333 Fix the login",
                "a444 修正修正修正修正一",
                "a555 修正修正修正修正二",
                "a666 Take issue 19",
                "a777 Take issue 1102",
            ]
        );
        let marked: Vec<String> = boxed.iter().map(|name| format!("↳ {name}")).collect();
        assert_eq!(menu, marked, "the menu calls them something else");
    }

    #[test]
    fn own_order() {
        let own = Path::new("/w/own");
        let listed = own_sessions(own, &[], |_| {
            vec![
                session("bbbb", Some("late"), 20),
                session("aaaa", None, 10),
                session("cccc", Some("tie"), 20),
            ]
        });
        let labels: Vec<&str> = listed
            .iter()
            .map(|session| session.label.as_str())
            .collect();
        assert_eq!(labels, ["session aaaa", "late", "tie"]);
    }

    #[test]
    fn names() {
        let dir = Path::new("/w/spike");
        assert_eq!(
            name_of(dir, &Head::Branch("feat/a".into()), false),
            "feat/a"
        );
        assert_eq!(name_of(dir, &Head::Detached, false), "spike (detached)");
        assert_eq!(
            name_of(dir, &Head::Branch("feat/a".into()), true),
            "feat/a (locked)"
        );
        assert_eq!(
            name_of(dir, &Head::Detached, true),
            "spike (detached, locked)"
        );
        assert_eq!(name_of(dir, &Head::Unknown, false), "spike");
    }

    #[test]
    fn unreadable_name() {
        let dir = Path::new("/w/.git/worktrees/spike");
        let head = Head::Branch("feat/spike".into());
        assert_eq!(row_name(dir, &head, Reach::Unreadable, true), "spike");
        assert_eq!(row_name(dir, &head, Reach::Missing, true), "feat/spike");
        assert_eq!(
            row_name(dir, &head, Reach::Open, true),
            "feat/spike (locked)"
        );
    }

    #[test]
    fn short_ids() {
        assert_eq!(short_len(&["3f2a9b", "77aa01"]), 4);
        assert_eq!(short_len(&["3f2a9b", "3f2a01"]), 5);
        assert_eq!(short_len(&["3f2a9b01x", "3f2a9b01y"]), 8);
    }

    #[test]
    fn sessions_ordered() {
        let own = Own {
            key: PathBuf::from("/w/main"),
            workdir: PathBuf::from("/w/main"),
            branch: Some("main".into()),
        };
        let rows = menu_rows(&own, &[], |_| {
            vec![
                session("bbbb1", None, 20),
                session("aaaa1", Some("review pass"), 10),
                session("cccc1", None, 20),
            ]
        });
        assert_eq!(
            rows[0].sessions,
            ["review pass", "session bbbb", "session cccc"]
        );
        assert!(rows[0].own);
    }
}
