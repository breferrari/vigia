//! The notes of one worktree as the list in the header shows them: which wait to
//! be sent, which agent each sent one is with, and who the next send goes to.
//!
//! Nothing here reads or writes the store. The shell fills it and acts on it.

use vigia_core::{Holder, Note, Status};

/// Columns of an agent's name on a note's frame, which a pane of forty holds.
const NAME: usize = 16;

/// One note, with where it stands between the reader and the agents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The note as the store holds it.
    pub note: Note,
    /// Where it stands.
    pub post: Post,
}

/// Where a note stands between the reader and the agents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Post {
    /// Kept by the reader, and no agent can see it.
    Held,
    /// With one agent, and no other can see it.
    With {
        /// The agent.
        agent: Holder,
        /// Whether that agent's session is gone, so nobody will answer.
        ended: bool,
    },
    /// Written with no agent to take it, or by an older vigia. Any agent in the
    /// worktree can read it.
    Open,
}

/// An agent a note can be sent to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    /// Its session id.
    pub id: String,
    /// What the worktree menu calls it.
    pub name: String,
    /// The folder it works in, for one outside this worktree.
    pub elsewhere: Option<String>,
}

/// Who the next send goes to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum To {
    /// The agent active last in this worktree.
    #[default]
    Auto,
    /// The agent whose session id this is.
    Named(String),
}

/// What a send would take.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Due {
    /// The notes, by file and line, which is the order they are sent in.
    pub ids: Vec<String>,
    /// How many of them are with another agent now.
    pub moved: usize,
}

/// The list's notes and agents, and who the next send goes to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outbox {
    entries: Vec<Entry>,
    agents: Vec<Agent>,
    to: To,
    open: bool,
    /// The agents were read since the pane entered the worktree.
    read: bool,
    /// The name of the agent chosen, kept for when it is gone.
    chosen: String,
}

impl Entry {
    /// The word on its row and its frame. `auto` is the agent a send to
    /// [`To::Auto`] goes to, whose name is left out.
    #[must_use]
    pub fn word(&self, auto: Option<&Agent>) -> String {
        let state = match (self.note.status, self.note.reply.is_some()) {
            (Status::Resolved, _) => "resolved",
            (_, true) => "answered",
            (Status::Seen, false) => "seen",
            (Status::Open, false) => "sent",
        };
        match &self.post {
            Post::Held => "to send".to_owned(),
            Post::With { agent, .. } if auto.is_none_or(|auto| auto.id != agent.session) => {
                format!("{} · {state}", crate::render::clipped(&agent.name, NAME))
            }
            Post::With { .. } => state.to_owned(),
            Post::Open if state == "sent" => "noted".to_owned(),
            Post::Open => state.to_owned(),
        }
    }
}

impl Outbox {
    /// Take what the store and the register hold now. `agents` is this worktree's
    /// first, the one active last leading, then the others.
    pub fn fill(&mut self, entries: Vec<Entry>, agents: Vec<Agent>) {
        self.set_entries(entries);
        self.set_agents(agents);
    }

    /// Take the notes alone.
    pub fn set_entries(&mut self, mut entries: Vec<Entry>) {
        entries.retain(|entry| entry.note.status != Status::Resolved);
        entries.sort_by(|a, b| {
            let held = |entry: &Entry| entry.post == Post::Held;
            held(b).cmp(&held(a)).then_with(|| {
                if held(a) {
                    by_line(&a.note, &b.note)
                } else {
                    b.note
                        .written
                        .cmp(&a.note.written)
                        .then_with(|| b.note.id.cmp(&a.note.id))
                }
            })
        });
        self.entries = entries;
    }

    /// Whether the list is open, which is when its agents are kept up to date.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.open
    }

    /// Open or close the list, with the choice back on [`To::Auto`], so one made
    /// once takes no later note along. Opening waits for the agents again.
    pub fn show(&mut self, open: bool) {
        self.open = open;
        self.read &= !open;
        self.to = To::Auto;
    }

    /// Take the agents alone. A chosen one that is gone stays chosen, so a send
    /// says so rather than go to another.
    pub fn set_agents(&mut self, agents: Vec<Agent>) {
        self.agents = agents;
        self.read = true;
    }

    /// The notes as the list orders them: the held by file and line, then the
    /// sent, newest first.
    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// How many wait to be sent.
    #[must_use]
    pub fn held(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.post == Post::Held)
            .count()
    }

    /// The agents to offer: this worktree's, then the others.
    #[must_use]
    pub fn agents(&self) -> &[Agent] {
        &self.agents
    }

    /// The agent active last in this worktree.
    #[must_use]
    pub fn auto(&self) -> Option<&Agent> {
        self.agents
            .first()
            .filter(|agent| agent.elsewhere.is_none())
    }

    /// Who the next send goes to.
    #[must_use]
    pub const fn to(&self) -> &To {
        &self.to
    }

    /// Choose who the next send goes to, until that send or the list's close.
    pub fn choose(&mut self, to: To) {
        self.to = to;
        self.chosen = self
            .target()
            .map(|agent| agent.name.clone())
            .unwrap_or_default();
    }

    /// Who a send made now gives its notes to, `None` for any agent in the
    /// worktree.
    ///
    /// # Errors
    ///
    /// What the footer says when nothing may be sent: the chosen agent has ended,
    /// or the agents are not read yet.
    pub fn recipient(&self) -> Result<Option<Holder>, String> {
        if !self.read {
            return Err("still looking for agents; not sent".to_owned());
        }
        match (self.target(), &self.to) {
            (Some(agent), _) => Ok(Some(Holder {
                session: agent.id.clone(),
                name: agent.name.clone(),
            })),
            (None, To::Auto) => Ok(None),
            (None, To::Named(_)) => Err(format!("{} ended; not sent", self.chosen)),
        }
    }

    /// Who the Send row names: `auto` alone until the agents are read.
    #[must_use]
    pub fn who(&self) -> String {
        match (&self.to, self.target()) {
            (To::Auto, _) if !self.read => "auto".to_owned(),
            (To::Auto, None) => "no agent here".to_owned(),
            (To::Auto, Some(agent)) => format!("auto: {}", agent.name),
            (To::Named(_), Some(agent)) => format!("to {}", agent.name),
            (To::Named(_), None) => format!("{} ended", self.chosen),
        }
    }

    /// The agent the next send goes to, or `None` with nobody to take it.
    #[must_use]
    pub fn target(&self) -> Option<&Agent> {
        match &self.to {
            To::Auto => self.auto(),
            To::Named(id) => self.agents.iter().find(|agent| &agent.id == id),
        }
    }

    /// What Send takes: the held notes and those whose agent is gone, and for an
    /// agent chosen by name every other note it does not have.
    #[must_use]
    pub fn due(&self) -> Due {
        let target = self.target().map(|agent| agent.id.as_str());
        let named = matches!(self.to, To::Named(_));
        let mut due: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|entry| match &entry.post {
                Post::Held => true,
                Post::With { agent, ended } => {
                    target.is_some_and(|id| id != agent.session) && (named || *ended)
                }
                Post::Open => named,
            })
            .collect();
        due.sort_by(|a, b| by_line(&a.note, &b.note));
        Due {
            moved: due
                .iter()
                .filter(|entry| matches!(entry.post, Post::With { .. }))
                .count(),
            ids: due.iter().map(|entry| entry.note.id.clone()).collect(),
        }
    }
}

fn by_line(a: &Note, b: &Note) -> std::cmp::Ordering {
    (&a.path, a.line, &a.id).cmp(&(&b.path, b.line, &b.id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};
    use vigia_core::Side;

    fn entry(id: &str, path: &str, line: u32, post: Post) -> Entry {
        Entry {
            note: Note {
                id: id.to_owned(),
                path: path.to_owned(),
                side: Side::New,
                line,
                text: String::new(),
                first: None,
                body: String::new(),
                status: Status::Open,
                reply: None,
                written: UNIX_EPOCH + Duration::from_secs(u64::from(line)),
            },
            post,
        }
    }

    fn with(session: &str, ended: bool) -> Post {
        Post::With {
            agent: Holder {
                session: session.to_owned(),
                name: session.to_owned(),
            },
            ended,
        }
    }

    fn agent(id: &str, elsewhere: Option<&str>) -> Agent {
        Agent {
            id: id.to_owned(),
            name: id.to_owned(),
            elsewhere: elsewhere.map(str::to_owned),
        }
    }

    fn filled() -> Outbox {
        let mut outbox = Outbox::default();
        outbox.fill(
            vec![
                entry("sent-old", "a.rs", 1, with("one", false)),
                entry("held-b", "b.rs", 2, Post::Held),
                entry("sent-new", "a.rs", 9, with("two", false)),
                entry("held-a", "a.rs", 5, Post::Held),
                entry("gone", "c.rs", 3, with("ended", true)),
                entry("open", "d.rs", 4, Post::Open),
            ],
            vec![
                agent("one", None),
                agent("two", None),
                agent("far", Some("api")),
            ],
        );
        outbox
    }

    #[test]
    fn held_first() {
        let outbox = filled();
        let ids: Vec<_> = outbox
            .entries()
            .iter()
            .map(|it| it.note.id.as_str())
            .collect();
        assert_eq!(
            ids,
            ["held-a", "held-b", "sent-new", "open", "gone", "sent-old"]
        );
        assert_eq!(outbox.held(), 2);
    }

    #[test]
    fn auto_takes_nothing_back() {
        let due = filled().due();
        assert_eq!(
            due.ids,
            ["held-a", "held-b", "gone"],
            "auto took a note from an agent that has it, or left one nobody will answer"
        );
        assert_eq!(due.moved, 1);
    }

    #[test]
    fn named_takes_the_rest() {
        let mut outbox = filled();
        outbox.choose(To::Named("far".to_owned()));
        assert_eq!(
            outbox.due().ids,
            ["sent-old", "held-a", "sent-new", "held-b", "gone", "open"]
        );
        assert_eq!(outbox.due().moved, 3);
        outbox.choose(To::Named("one".to_owned()));
        assert!(!outbox.due().ids.contains(&"sent-old".to_owned()));
    }

    #[test]
    fn ended_choice_refused() {
        let mut outbox = filled();
        outbox.choose(To::Named("two".to_owned()));
        outbox.set_agents(vec![agent("one", None)]);
        assert_eq!(outbox.recipient(), Err("two ended; not sent".to_owned()));
        outbox.choose(To::Auto);
        assert_eq!(
            outbox.recipient().map(|to| to.map(|agent| agent.session)),
            Ok(Some("one".to_owned()))
        );
    }

    #[test]
    fn unread_agents_refused() {
        let mut outbox = Outbox::default();
        outbox.set_entries(Vec::new());
        assert!(
            outbox.recipient().is_err(),
            "a note went to anyone before the agents were read"
        );
        outbox.set_agents(Vec::new());
        assert_eq!(outbox.recipient(), Ok(None));
        outbox.show(true);
        assert!(
            outbox.recipient().is_err(),
            "a reopened list sent to an agent read the last time"
        );
    }

    #[test]
    fn close_forgets_choice() {
        let mut outbox = filled();
        outbox.show(true);
        outbox.choose(To::Named("two".to_owned()));
        outbox.show(false);
        assert_eq!(
            *outbox.to(),
            To::Auto,
            "a choice made once takes later notes along"
        );
    }

    #[test]
    fn auto_stays_here() {
        let mut outbox = Outbox::default();
        outbox.fill(Vec::new(), vec![agent("far", Some("api"))]);
        assert_eq!(outbox.auto(), None, "auto left the worktree");
        assert_eq!(outbox.target(), None);
    }

    #[test]
    fn word_names_others() {
        let one = agent("one", None);
        let word = |post| entry("n", "a.rs", 1, post).word(Some(&one));
        assert_eq!(word(Post::Held), "to send");
        assert_eq!(word(with("one", false)), "sent");
        assert_eq!(word(with("two", false)), "two · sent");
        assert_eq!(word(Post::Open), "noted");
    }
}
