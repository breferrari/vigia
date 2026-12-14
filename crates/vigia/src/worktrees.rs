//! The worktree menu: the repository's worktrees, dropped from the header's name.
//! Its keys and presses take the history list's route.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use vigia_core::{Activity, Head, Other, Reach};

/// A worktree whose folder is gone. Provisional.
pub const MISSING: &str = "missing";
/// A worktree whose folder or `gitdir` cannot be read. Provisional.
pub const UNREADABLE: &str = "unreadable";
/// After the name of a worktree with no branch.
pub const DETACHED: &str = "detached";
/// After the name of a locked worktree that can be read. Provisional.
pub const LOCKED: &str = "locked";
/// The pane's own worktree, in the activity column.
pub const HERE: [&str; 2] = ["you are here", "here"];
/// Session lines a worktree shows before the rest fold into one. Provisional.
pub const SESSION_LINES: usize = 3;
/// How long a write keeps a row's sparkline drawn, the header pulse's span.
pub const LIVE: Duration = Duration::from_secs(16);
/// The short id's length, and the most it grows to stay unique.
const SHORT_ID: (usize, usize) = (4, 8);

/// The menu as one frame draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeMenu {
    /// Where the reader is inside it.
    pub caret: crate::positions::Caret,
    /// Its rows, the pane's own first.
    pub rows: Vec<MenuRow>,
    /// When the rows were read, which their ages count from.
    pub now: Instant,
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
    /// One label per registered session, oldest first.
    pub sessions: Vec<String>,
    /// Its writes since the pane started. `None` for the pane's own.
    pub activity: Option<Activity>,
}

impl MenuRow {
    /// Whether this is the pane's own worktree.
    #[must_use]
    pub const fn own(&self) -> bool {
        self.activity.is_none() && self.reason.is_none()
    }
}

/// One registered session, as the menu names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    /// The session's id.
    pub id: String,
    /// Its title, when it was named.
    pub title: Option<String>,
    /// When it registered.
    pub written: SystemTime,
}

/// The pane's own worktree.
#[derive(Debug, Clone)]
pub struct Own {
    /// Its canonical folder.
    pub key: PathBuf,
    /// Its folder.
    pub workdir: PathBuf,
    /// Its branch, `None` when detached.
    pub branch: Option<String>,
}

/// The menu's rows: the pane's own, then the others by name.
pub fn menu_rows(
    own: &Own,
    others: &[(Other, Activity)],
    mut sessions: impl FnMut(&Path) -> Vec<Session>,
) -> Vec<MenuRow> {
    let head = own.branch.clone().map_or(Head::Detached, Head::Branch);
    let mut found = vec![(
        MenuRow {
            key: own.key.clone(),
            name: name_of(&own.workdir, &head, false),
            reason: None,
            sessions: Vec::new(),
            activity: None,
        },
        sessions(&own.workdir),
    )];
    let mut rest: Vec<(MenuRow, Vec<Session>)> = others
        .iter()
        .map(|(other, activity)| {
            let reason = match other.reach {
                Reach::Open => None,
                Reach::Missing => Some(MISSING),
                Reach::Unreadable => Some(UNREADABLE),
            };
            let locked = other.locked.is_some() && reason.is_none();
            let row = MenuRow {
                key: other.key().to_path_buf(),
                name: name_of(&other.workdir, &other.head, locked),
                reason,
                sessions: Vec::new(),
                activity: Some(*activity),
            };
            let listed = if reason.is_none() {
                sessions(&other.workdir)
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
        .map(|(mut row, mut listed)| {
            listed.sort_by(|a, b| a.written.cmp(&b.written).then_with(|| a.id.cmp(&b.id)));
            row.sessions = listed
                .into_iter()
                .map(|session| {
                    session.title.unwrap_or_else(|| {
                        let id: String = session.id.chars().take(short).collect();
                        format!("session {id}")
                    })
                })
                .collect();
            row
        })
        .collect()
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

/// How long ago a write was: `now` and `4s` while live, `22s ago`, `3m ago`,
/// `2h ago` or `5d ago` after.
#[must_use]
pub fn age(since: Duration) -> String {
    let secs = since.as_secs();
    if since < LIVE {
        return if secs == 0 {
            "now".to_owned()
        } else {
            format!("{secs}s")
        };
    }
    let (count, unit) = match secs {
        0..60 => (secs, "s"),
        60..3_600 => (secs / 60, "m"),
        3_600..86_400 => (secs / 3_600, "h"),
        _ => (secs / 86_400, "d"),
    };
    format!("{count}{unit} ago")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: &str, title: Option<&str>, at: u64) -> Session {
        Session {
            id: id.to_owned(),
            title: title.map(str::to_owned),
            written: SystemTime::UNIX_EPOCH + Duration::from_secs(at),
        }
    }

    #[test]
    fn ages() {
        let cases = [
            (0, "now"),
            (4, "4s"),
            (16, "16s ago"),
            (59, "59s ago"),
            (180, "3m ago"),
            (7_200, "2h ago"),
            (5 * 86_400, "5d ago"),
        ];
        for (secs, want) in cases {
            assert_eq!(age(Duration::from_secs(secs)), want, "{secs}s");
        }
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
        assert!(rows[0].own());
    }
}
