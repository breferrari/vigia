//! The notes of one worktree as the list in the header shows them: which wait to
//! be sent, which agent each sent one is with, and who the next send goes to.
//!
//! Nothing here reads or writes the store. The shell fills it and acts on it.

use std::collections::HashSet;

use vigia_core::{Holder, Listing, Note, Status};

/// Columns of an agent's name on a note's frame, which a pane of forty holds.
pub(crate) const NAME: usize = 16;

/// The fewest columns a name is cut to.
pub(crate) const NAME_ROOM: usize = 6;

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
    /// It works elsewhere with a notes server that cannot answer from there, so
    /// it cannot be picked.
    pub outdated: bool,
}

/// Who the next send goes to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum To {
    /// The one [`Outbox::auto`] picks.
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
    /// The session elsewhere that Auto takes when nobody works here.
    fallback: Option<String>,
    /// The sessions with a note here that had ended when the agents were read.
    ended: HashSet<String>,
    /// The sessions seen to read or answer a note since those were taken.
    back: HashSet<String>,
    to: To,
    open: bool,
    /// The agents were read since the pane entered the worktree.
    read: bool,
    /// The name of the agent chosen, kept for when it is gone.
    chosen: String,
    /// A note waits that was written for the agent chosen, so the choice is for
    /// the send.
    kept: bool,
    /// A send asked for before the agents were read, and who it was for.
    waiting: Option<To>,
    /// The choice for the next note, set aside while the send that waited is made.
    next: To,
}

/// What a press of Send comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    /// There is nothing to send.
    Nothing,
    /// The agents are known: send now.
    Now,
    /// It goes out when the agents have been read.
    Waits,
}

impl Entry {
    /// The word on its row and its frame. `auto` is the agent a send to
    /// [`To::Auto`] goes to, whose name is left out.
    #[must_use]
    pub fn word(&self, auto: Option<&Agent>) -> String {
        self.word_within(auto, usize::MAX)
    }

    /// [`Entry::word`] in `room` columns: the name is shortened, then left out,
    /// and the state stays.
    #[must_use]
    pub fn word_within(&self, auto: Option<&Agent>, room: usize) -> String {
        let named = |agent: &Holder, gap: &str, state: &str| {
            let left = room.saturating_sub(crate::render::width_of(gap) + state.len());
            name_within(&agent.name, left)
                .map_or_else(|| state.to_owned(), |name| format!("{name}{gap}{state}"))
        };
        let state = match self.note.status {
            Status::Resolved => "resolved",
            _ if is_answered(&self.note) => "answered",
            Status::Seen => "seen",
            Status::Open => "sent",
        };
        match &self.post {
            Post::Held => "to send".to_owned(),
            Post::With { agent, ended: true }
                if !is_answered(&self.note) && !is_resolved(&self.note) =>
            {
                named(agent, " ", "ended")
            }
            Post::With { agent, .. } if auto.is_none_or(|auto| auto.id != agent.session) => {
                named(agent, " · ", state)
            }
            Post::With { .. } => state.to_owned(),
            Post::Open if state == "sent" => "saved".to_owned(),
            Post::Open => state.to_owned(),
        }
    }
}

/// An agent's `name` in `room` columns, or `None` when what is left of it would
/// name nobody.
pub(crate) fn name_within(name: &str, room: usize) -> Option<String> {
    use crate::render::{clipped, elide_middle, width_of};
    if room >= NAME || width_of(name) <= room {
        return Some(clipped(name, NAME));
    }
    (room >= NAME_ROOM).then(|| elide_middle(name, room))
}

/// Whether `note` has an answer nobody wrote after. An edit keeps the old answer
/// and asks again.
#[must_use]
pub fn is_answered(note: &Note) -> bool {
    note.reply.is_some() && note.status != Status::Open
}

/// Whether the agent closed `note`. The list shows it until the pane drops it.
#[must_use]
pub fn is_resolved(note: &Note) -> bool {
    note.status == Status::Resolved
}

/// Which reads of the agents were handed over.
#[derive(Debug, Default)]
pub struct Reads {
    /// The count when a read was asked for. What is held then can be old.
    asked: Option<u64>,
    /// The count last handed over.
    taken: Option<u64>,
}

impl Reads {
    /// Whether the read numbered `reads` is new. `wanted` is false on the turn
    /// that asks for one.
    pub fn due(&mut self, reads: u64, wanted: bool) -> bool {
        if !wanted {
            self.pass(reads);
            return false;
        }
        if self.asked == Some(reads) || self.taken == Some(reads) {
            return false;
        }
        self.taken = Some(reads);
        true
    }

    /// Whether a read landed since one was asked for.
    #[must_use]
    pub const fn landed(&self) -> bool {
        self.taken.is_some()
    }

    /// Wait for the read after the one numbered `reads`.
    pub const fn pass(&mut self, reads: u64) {
        *self = Self {
            asked: Some(reads),
            taken: None,
        };
    }

    /// Hand the last read over again, once the one asked for has landed.
    pub const fn again(&mut self) {
        self.taken = None;
    }
}

/// What the list shows of a store's `listing`.
#[must_use]
pub fn entries_of(listing: &Listing) -> Vec<Entry> {
    let held = listing.held.iter().map(|note| (note, Post::Held));
    let sent = listing.notes.iter().map(|note| {
        let post = match listing.holders.get(&note.id) {
            Some(agent) => Post::With {
                // The outbox says, once the agents are read.
                ended: false,
                agent: agent.clone(),
            },
            // No agent is shown it, and sending it again repairs it.
            None if listing.unplaced.contains(&note.id)
                && !is_answered(note)
                && !is_resolved(note) =>
            {
                Post::Held
            }
            None => Post::Open,
        };
        (note, post)
    });
    held.chain(sent)
        .map(|(note, post)| Entry {
            note: note.clone(),
            post,
        })
        .collect()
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
        // Read or answered since, so its agent is there after all.
        for entry in &entries {
            let moved = |before: &&Entry| {
                before.note.id == entry.note.id
                    && before.note.status == Status::Open
                    && entry.note.status != Status::Open
            };
            if let Post::With { agent, .. } = &entry.post
                && self.entries.iter().any(|before| moved(&before))
            {
                self.ended.remove(&agent.session);
                self.back.insert(agent.session.clone());
            }
        }
        for entry in &mut entries {
            if let Post::With { agent, ended } = &mut entry.post {
                *ended |= self.ended.contains(&agent.session);
            }
        }
        entries.sort_by(|a, b| {
            let held = |entry: &Entry| entry.post == Post::Held;
            let done = |entry: &Entry| is_resolved(&entry.note);
            let group = done(a).cmp(&done(b)).then(held(b).cmp(&held(a)));
            group.then_with(|| {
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
        self.name_agents();
    }

    /// Leave out the notes `ids` names, which the pane has dropped.
    pub fn forget(&mut self, ids: &[String]) {
        self.entries.retain(|entry| !ids.contains(&entry.note.id));
    }

    /// Whether the list is open, which is when its agents are kept up to date.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.open
    }

    /// Open or close the list. Closing puts the choice back on [`To::Auto`], so one
    /// made once takes no later note along, but with no notes it is for the next
    /// one, which cannot be written with the list open, and with a note kept for
    /// it, it is for the send. Opening waits for the agents again.
    pub fn show(&mut self, open: bool) {
        self.open = open;
        self.read &= !open;
        if let Some(to) = self.waiting.as_ref().filter(|_| open) {
            // The send under way, which is what the list is to show.
            self.to = to.clone();
        }
        if !open && !self.entries.is_empty() && !self.kept {
            self.to = To::Auto;
        }
    }

    /// Whether the agents were read since the list opened.
    #[must_use]
    pub const fn has_read(&self) -> bool {
        self.read
    }

    /// The agent chosen for the next note: with no notes in the list, or with the
    /// list closed.
    #[must_use]
    pub fn next_agent(&self) -> Option<Holder> {
        let To::Named(id) = &self.to else {
            return None;
        };
        if self.open && !self.entries.is_empty() {
            return None;
        }
        let name = self.target().map_or(&self.chosen, |agent| &agent.name);
        Some(Holder {
            session: id.clone(),
            name: name.clone(),
        })
    }

    /// A note was kept to send while an agent was chosen for it: the choice now
    /// lasts until the send.
    pub fn keep_choice(&mut self) {
        self.kept = matches!(self.to, To::Named(_));
    }

    /// Send was pressed. With the list closed the agents may be long out of date,
    /// so the send waits for one read of them. A second press adds none.
    pub fn press(&mut self) -> Press {
        if self.waiting.is_some() {
            return Press::Waits;
        }
        if self.entries.is_empty() {
            return Press::Nothing;
        }
        if self.open && self.read {
            return if self.due().ids.is_empty() {
                Press::Nothing
            } else {
                Press::Now
            };
        }
        self.read = false;
        // With the list closed a choice is for the next note, and nothing shows it,
        // unless a note was kept for it.
        let chosen = self.open || self.kept;
        self.waiting = Some(if chosen { self.to.clone() } else { To::Auto });
        Press::Waits
    }

    /// Whether the agents are wanted: the list shows them, or a send waits.
    #[must_use]
    pub const fn wants_agents(&self) -> bool {
        self.open || self.waiting.is_some()
    }

    /// The send that waited may go now, to whom it was pressed for. True once.
    pub fn take_waiting(&mut self) -> bool {
        if !self.read {
            return false;
        }
        let Some(to) = self.waiting.take() else {
            return false;
        };
        self.next = std::mem::replace(&mut self.to, to);
        if self.kept {
            self.next = To::Auto;
        }
        true
    }

    /// The send that waited is over, whatever it came to. Its choice goes with it
    /// unless the list is open to show it, and the one for the next note is back.
    pub fn sent_waiting(&mut self) {
        let next = std::mem::take(&mut self.next);
        if !self.open {
            self.to = next;
        }
    }

    /// Take the agents alone. A chosen one that is gone stays chosen, so a send
    /// says so rather than go to another.
    pub fn set_agents(&mut self, agents: Vec<Agent>) {
        self.agents = agents;
        self.read = true;
        self.name_agents();
    }

    /// Have Auto take the agent `session`, which works elsewhere, when nobody works
    /// here: it started the agent that finished here last.
    pub fn set_fallback(&mut self, session: Option<String>) {
        self.fallback = session;
    }

    /// Show each note's agent by the name it has now. A gone one keeps the last.
    fn name_agents(&mut self) {
        for entry in &mut self.entries {
            if let Post::With { agent, .. } = &mut entry.post
                && let Some(now) = self.agents.iter().find(|it| it.id == agent.session)
            {
                agent.name.clone_from(&now.name);
            }
        }
    }

    /// The agents the notes here are with.
    pub fn holders(&self) -> impl Iterator<Item = &Holder> {
        self.entries.iter().filter_map(|entry| match &entry.post {
            Post::With { agent, .. } => Some(agent),
            _ => None,
        })
    }

    /// The agent the note `id` is with.
    #[must_use]
    pub fn holder(&self, id: &str) -> Option<&Holder> {
        let entry = self.entries.iter().find(|entry| entry.note.id == id)?;
        match &entry.post {
            Post::With { agent, .. } => Some(agent),
            _ => None,
        }
    }

    /// Take the `sessions` that have ended. A note with one of them has nobody to
    /// answer it. Those that have read a note since the last time are left out and
    /// handed back, since they can have done so after they were looked for. They are
    /// to be read again then.
    pub fn set_ended(&mut self, sessions: &HashSet<String>) -> HashSet<String> {
        self.ended.clear();
        let back = std::mem::take(&mut self.back);
        let mut spared = HashSet::new();
        for entry in &mut self.entries {
            if let Post::With { agent, ended } = &mut entry.post {
                *ended = sessions.contains(&agent.session);
                if *ended && back.contains(&agent.session) {
                    *ended = false;
                    spared.insert(agent.session.clone());
                }
                if *ended {
                    self.ended.insert(agent.session.clone());
                }
            }
        }
        spared
    }

    /// The agents are read anew: what a note told before says nothing of them now.
    pub fn forget_back(&mut self) {
        self.back.clear();
    }

    /// Whether a plain Send may take `note`, which is with `session` or with any
    /// agent.
    #[must_use]
    pub fn is_left(&self, note: &Note, session: Option<&str>) -> bool {
        !is_answered(note) && session.is_none_or(|session| self.ended.contains(session))
    }

    /// The notes as the list orders them: the held by file and line, then the
    /// sent, newest first, then the resolved.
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

    /// Whether the agent list's row `choice` is an agent that cannot be sent a
    /// note yet. Row 0 is Auto.
    #[must_use]
    pub fn refuses(&self, choice: usize) -> bool {
        let agent = choice.checked_sub(1).and_then(|at| self.agents().get(at));
        agent.is_some_and(|agent| agent.outdated)
    }

    /// The agents to offer: this worktree's, then the others.
    #[must_use]
    pub fn agents(&self) -> &[Agent] {
        &self.agents
    }

    /// The agent active last in this worktree, or with none here the session that
    /// [`Outbox::set_fallback`] named.
    #[must_use]
    pub fn auto(&self) -> Option<&Agent> {
        let here = self
            .agents
            .first()
            .filter(|agent| agent.elsewhere.is_none());
        here.or_else(|| {
            let id = self.fallback.as_ref()?;
            let mut pickable = self.agents.iter().filter(|agent| !agent.outdated);
            pickable.find(|agent| agent.id == *id)
        })
    }

    /// Who the next send goes to.
    #[must_use]
    pub const fn to(&self) -> &To {
        &self.to
    }

    /// Choose who the next send goes to, until that send or [`Outbox::show`] says
    /// otherwise.
    pub fn choose(&mut self, to: To) {
        self.kept &= matches!(to, To::Named(_));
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

    /// [`Outbox::recipient`] for a send made now, which puts the choice back on
    /// [`To::Auto`]. A refused one keeps it, so a second press goes to no other
    /// agent.
    ///
    /// # Errors
    ///
    /// As [`Outbox::recipient`].
    pub fn take_recipient(&mut self) -> Result<Option<Holder>, String> {
        let holder = self.recipient()?;
        self.to = To::Auto;
        self.kept = false;
        Ok(holder)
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
            .filter(|entry| !is_resolved(&entry.note))
            .filter(|entry| match &entry.post {
                Post::Held => true,
                Post::With { agent, ended } => {
                    // Sending drops an answer, so only a named send takes one.
                    let lost = *ended && !is_answered(&entry.note);
                    match target {
                        Some(id) => id != agent.session && (named || lost),
                        // Any agent may have it then, so the next one does.
                        None => !named && lost,
                    }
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
            outdated: false,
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
    fn resolved_last() {
        let mut outbox = filled();
        let mut entries = outbox.entries().to_vec();
        for id in ["sent-new", "gone"] {
            let done = entries.iter_mut().find(|it| it.note.id == id);
            done.expect("listed").note.status = Status::Resolved;
        }
        outbox.set_entries(entries);
        let ids = |outbox: &Outbox| -> Vec<String> {
            let all = outbox.entries().iter();
            all.map(|it| it.note.id.clone()).collect()
        };
        assert_eq!(
            ids(&outbox),
            ["held-a", "held-b", "open", "sent-old", "sent-new", "gone"]
        );
        let gone = outbox.entries().last().expect("listed");
        assert_eq!(gone.word(None), "ended · resolved", "its agent's end won");
        assert_eq!(outbox.due().ids, ["held-a", "held-b"], "auto took one");
        outbox.choose(To::Named("far".to_owned()));
        assert_eq!(
            outbox.due().ids,
            ["sent-old", "held-a", "held-b", "open"],
            "a named agent took one"
        );
        outbox.forget(&["gone".to_owned()]);
        assert_eq!(ids(&outbox).last().map(String::as_str), Some("sent-new"));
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
        outbox.set_agents(vec![agent("far", Some("web"))]);
        assert_eq!(outbox.recipient(), Ok(None), "Auto took one elsewhere");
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
        assert_eq!(word(Post::Open), "saved");
    }

    #[test]
    fn ended_agent_shows() {
        let mut outbox = Outbox::default();
        let mut answered = entry("answered", "b.rs", 1, with("one", false));
        answered.note.reply = Some("done".to_owned());
        answered.note.status = Status::Seen;
        let sent = entry("sent", "a.rs", 1, with("one", false));
        let there = entry("there", "c.rs", 1, with("two", false));
        let entries = vec![sent, answered, there];
        outbox.fill(entries.clone(), vec![agent("two", None)]);
        outbox.set_ended(&HashSet::new());
        assert!(outbox.due().ids.is_empty(), "an agent that is there");

        outbox.set_ended(&["one".to_owned()].into());
        let word = |outbox: &Outbox, id: &str| {
            let mut entries = outbox.entries().iter();
            let found = entries.find(|it| it.note.id == id).expect("an entry");
            found.word(outbox.auto())
        };
        assert_eq!(word(&outbox, "sent"), "one ended");
        assert_eq!(word(&outbox, "answered"), "one · answered");
        assert_eq!(word(&outbox, "there"), "sent");
        assert_eq!(outbox.due().ids, ["sent"], "Auto drops an answer");
        let note = |id: &str| {
            let mut entries = outbox.entries().iter();
            entries
                .find(|it| it.note.id == id)
                .expect("an entry")
                .note
                .clone()
        };
        assert!(outbox.is_left(&note("sent"), Some("one")));
        assert!(outbox.is_left(&note("sent"), None));
        assert!(!outbox.is_left(&note("answered"), None), "answered by any");
        assert!(
            !outbox.is_left(&note("answered"), Some("one")),
            "answered since"
        );
        assert!(!outbox.is_left(&note("sent"), Some("two")), "moved since");

        // Its agent went on as another, not asked after yet.
        let mut renamed = entries.clone();
        renamed[0].post = with("next", false);
        outbox.set_entries(renamed);
        outbox.set_ended(&["one".to_owned()].into());
        assert_ne!(word(&outbox, "sent"), "next ended");
        outbox.set_entries(entries.clone());
        outbox.set_ended(&["one".to_owned()].into());

        // The store changed, and the agents were not read again.
        outbox.set_entries(entries);
        assert_eq!(word(&outbox, "sent"), "one ended");

        let can_go = |outbox: &Outbox| {
            let entries = outbox.entries().iter();
            let can = entries.filter(|it| crate::notes_list::can_go(it, outbox));
            can.map(|it| it.note.id.clone()).collect::<Vec<_>>()
        };
        assert_eq!(can_go(&outbox), ["sent"], "one note drops its answer");

        outbox.choose(To::Named("two".to_owned()));
        assert_eq!(outbox.due().ids, ["sent", "answered"]);
        assert_eq!(can_go(&outbox), ["sent", "answered"]);

        // Resumed.
        outbox.set_ended(&HashSet::new());
        assert_eq!(word(&outbox, "sent"), "one · sent");
    }

    #[test]
    fn waiting_choice_ends() {
        // Chosen in a list closed since, and gone by the time the agents are read.
        let mut outbox = filled();
        outbox.show(true);
        outbox.choose(To::Named("two".to_owned()));
        assert_eq!(outbox.press(), Press::Waits);
        outbox.show(false);
        outbox.set_agents(vec![agent("one", None)]);
        assert!(outbox.take_waiting());
        assert!(outbox.take_recipient().is_err());
        outbox.sent_waiting();
        assert_eq!(*outbox.to(), To::Auto, "the next send is to that agent too");
    }

    #[test]
    fn edited_answer_asks_again() {
        // The reader wrote more under an answer, so the note waits for an agent.
        let mut outbox = Outbox::default();
        let mut note = entry("n", "a.rs", 1, with("one", false));
        note.note.reply = Some("done".to_owned());
        outbox.fill(vec![note], vec![agent("two", None)]);
        assert_eq!(outbox.entries()[0].word(outbox.auto()), "one · sent");
        outbox.set_ended(&["one".to_owned()].into());
        assert_eq!(outbox.entries()[0].word(outbox.auto()), "one ended");
        assert_eq!(outbox.due().ids, ["n"]);
    }

    #[test]
    fn ended_note_without_agent() {
        // Nobody is here to take it, so Send leaves it to the next agent.
        let mut outbox = Outbox::default();
        outbox.fill(
            vec![entry("n", "a.rs", 1, with("one", false))],
            vec![agent("far", Some("api"))],
        );
        outbox.set_ended(&["one".to_owned()].into());
        assert_eq!(outbox.due().ids, ["n"]);
        assert_eq!(outbox.recipient(), Ok(None));
    }

    #[test]
    fn read_note_drops_mark() {
        let mut outbox = Outbox::default();
        let mut note = entry("n", "a.rs", 1, with("one", false));
        let other = entry("m", "b.rs", 1, with("one", false));
        outbox.fill(vec![note.clone(), other.clone()], vec![agent("two", None)]);
        outbox.set_ended(&["one".to_owned()].into());
        note.note.status = Status::Seen;
        outbox.set_entries(vec![note, other]);
        let words: Vec<String> = outbox.entries().iter().map(|it| it.word(None)).collect();
        assert!(words.iter().all(|it| !it.contains("ended")), "{words:?}");
        assert!(outbox.due().ids.is_empty(), "taken from a resumed agent");
    }

    #[test]
    fn long_name_keeps_state() {
        let mut note = entry("n", "a.rs", 1, with("session 1a2b", true));
        assert_eq!(note.word(None), "session 1a2b ended");
        assert_eq!(note.word_within(None, 15), "sess…1a2b ended");
        assert_eq!(note.word_within(None, 11), "ended");
        note.note.reply = Some("done".to_owned());
        note.note.status = Status::Seen;
        assert_eq!(note.word_within(None, 23), "session 1a2b · answered");
        assert_eq!(note.word_within(None, 17), "ses…2b · answered");
        assert_eq!(note.word_within(None, 16), "answered");
    }

    #[test]
    fn old_read_is_kept_back() {
        let mut reads = Reads::default();
        assert!(!reads.due(3, false));
        reads.again();
        assert!(!reads.due(3, true), "agents read before the ask");
        assert!(reads.due(4, true));
        assert!(!reads.due(4, true), "the same read twice");
        reads.again();
        assert!(reads.due(4, true), "the list opened on a read it has");
    }

    #[test]
    fn refused_send_keeps_choice() {
        let mut outbox = filled();
        outbox.show(true);
        outbox.set_agents(vec![agent("one", None), agent("two", None)]);
        outbox.choose(To::Named("two".to_owned()));
        outbox.set_agents(vec![agent("one", None)]);
        for press in ["first", "second"] {
            assert_eq!(outbox.press(), Press::Now);
            assert_eq!(
                outbox.take_recipient(),
                Err("two ended; not sent".to_owned()),
                "the {press} press"
            );
            assert_eq!(*outbox.to(), To::Named("two".to_owned()));
        }

        outbox.choose(To::Named("one".to_owned()));
        assert!(outbox.take_recipient().is_ok());
        assert_eq!(*outbox.to(), To::Auto, "a choice outlived its send");
    }

    #[test]
    fn unplaced_is_to_send() {
        let note = |id| entry(id, "a.rs", 1, Post::Held).note;
        let mut listing = Listing {
            notes: vec![note("lost"), note("open")],
            ..Listing::default()
        };
        listing.unplaced.insert("lost".to_owned());
        let posts: Vec<Post> = entries_of(&listing).into_iter().map(|it| it.post).collect();
        assert_eq!(
            posts,
            [Post::Held, Post::Open],
            "a note no agent can read is not due"
        );
    }

    #[test]
    fn closed_send_is_auto() {
        // Chosen with no notes, and then another pane wrote some.
        let mut outbox = Outbox::default();
        outbox.show(true);
        outbox.set_agents(vec![agent("one", None), agent("two", None)]);
        outbox.choose(To::Named("two".to_owned()));
        outbox.show(false);
        assert_eq!(outbox.press(), Press::Nothing);
        assert!(
            outbox.next_agent().is_some(),
            "no send, and the choice went"
        );
        outbox.set_entries(filled().entries().to_vec());
        assert_eq!(outbox.press(), Press::Waits);
        assert!(outbox.next_agent().is_some(), "a box opened now drops it");
        outbox.set_agents(vec![agent("one", None), agent("two", None)]);
        assert!(outbox.take_waiting());
        assert_eq!(*outbox.to(), To::Auto, "sent to an agent nothing shows");
        assert!(outbox.take_recipient().is_ok());
        outbox.sent_waiting();
        let next = outbox.next_agent().map(|agent| (agent.session, agent.name));
        let two = "two".to_owned();
        assert_eq!(
            next,
            Some((two.clone(), two)),
            "the send used up the choice"
        );
        assert_eq!(outbox.press(), Press::Waits);
        outbox.show(true);
        assert_eq!(
            *outbox.to(),
            To::Auto,
            "the list names another than the send"
        );
    }

    #[test]
    fn kept_choice_lasts() {
        let two = || To::Named("two".to_owned());
        let mut outbox = Outbox::default();
        outbox.show(true);
        outbox.set_agents(vec![agent("one", None), agent("two", None)]);
        outbox.choose(two());
        outbox.show(false);
        outbox.keep_choice();
        outbox.set_entries(filled().entries().to_vec());
        outbox.show(true);
        outbox.show(false);
        assert_eq!(*outbox.to(), two(), "closing the list dropped it");
        assert_eq!(outbox.press(), Press::Waits);
        outbox.set_agents(vec![agent("one", None), agent("two", None)]);
        assert!(outbox.take_waiting());
        let to = outbox.take_recipient().expect("an agent");
        assert_eq!(to.map(|agent| agent.session).as_deref(), Some("two"));
        outbox.sent_waiting();
        assert_eq!(*outbox.to(), To::Auto, "outlived its send");
    }

    #[test]
    fn closed_list_sends_once() {
        let mut outbox = filled();
        assert_eq!(outbox.press(), Press::Waits);
        assert!(outbox.wants_agents(), "nothing asks for the agents");
        assert!(
            !outbox.take_waiting(),
            "sent to the agents of the last read"
        );
        assert_eq!(outbox.press(), Press::Waits);
        outbox.set_agents(vec![agent("new", None)]);
        assert!(outbox.take_waiting());
        assert_eq!(
            outbox.recipient().map(|to| to.map(|agent| agent.session)),
            Ok(Some("new".to_owned()))
        );
        assert!(!outbox.take_waiting(), "two presses sent twice");
        assert!(!outbox.wants_agents());
    }

    #[test]
    fn opened_list_keeps_send() {
        let mut outbox = filled();
        outbox.press();
        outbox.show(true);
        assert!(!outbox.take_waiting(), "opening the list did not wait");
        outbox.set_agents(vec![agent("one", None), agent("two", None)]);
        outbox.choose(To::Named("two".to_owned()));
        assert!(outbox.take_waiting());
        assert_eq!(
            *outbox.to(),
            To::Auto,
            "a choice made after the press took its notes"
        );
        assert!(!outbox.take_waiting());
    }

    #[test]
    fn open_list_sends_now() {
        let mut outbox = filled();
        outbox.show(true);
        outbox.set_agents(vec![agent("one", None)]);
        assert_eq!(outbox.press(), Press::Now);
        outbox.set_entries(Vec::new());
        assert_eq!(outbox.press(), Press::Nothing);
        outbox.show(false);
        assert_eq!(outbox.press(), Press::Nothing);
    }

    #[test]
    fn reader_not_ended() {
        // The read was older than the note's agent reading it.
        let mut outbox = Outbox::default();
        let mut note = entry("n", "a.rs", 1, with("one", false));
        outbox.fill(vec![note.clone()], vec![agent("two", None)]);
        let gone = ["one".to_owned()].into();
        assert!(outbox.set_ended(&gone).is_empty());
        assert_eq!(outbox.entries()[0].word(None), "one ended");
        note.note.status = Status::Seen;
        outbox.set_entries(vec![note]);
        assert_eq!(outbox.set_ended(&gone), gone, "no newer read was asked for");
        assert_eq!(outbox.entries()[0].word(None), "one · seen");
        assert!(outbox.due().ids.is_empty(), "a send would move it");
        assert!(outbox.set_ended(&gone).is_empty());
        assert_eq!(outbox.entries()[0].word(None), "one ended");

        // Read long before the list was opened.
        let mut note = entry("n", "a.rs", 1, with("one", false));
        outbox.set_entries(vec![note.clone()]);
        note.note.status = Status::Seen;
        outbox.set_entries(vec![note]);
        outbox.forget_back();
        assert!(outbox.set_ended(&gone).is_empty());
        assert_eq!(outbox.entries()[0].word(None), "one ended");
    }

    #[test]
    fn auto_order() {
        let mut outbox = Outbox::default();
        let auto = |outbox: &Outbox| outbox.auto().map(|agent| agent.id.clone());
        let far = agent("far", Some("web"));
        outbox.set_fallback(Some("far".to_owned()));
        outbox.set_agents(vec![agent("one", None), far.clone()]);
        assert_eq!(auto(&outbox).as_deref(), Some("one"));
        outbox.set_agents(vec![agent("other", Some("api")), far.clone()]);
        assert_eq!(auto(&outbox).as_deref(), Some("far"));
        assert_eq!(outbox.who(), format!("auto: {}", far.name));
        outbox.set_agents(vec![Agent {
            outdated: true,
            ..far.clone()
        }]);
        assert_eq!(auto(&outbox), None, "Auto took one that cannot answer");
        outbox.set_fallback(None);
        outbox.set_agents(vec![far]);
        assert_eq!(auto(&outbox), None);
    }
}
