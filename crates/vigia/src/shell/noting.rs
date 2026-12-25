//! The reader's notes: the box, the store and the agents they go to.

use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Mutex, PoisonError};
use std::time::{Instant, SystemTime};

use ratatui::layout::Rect;
use vigia_core::{Note, StoreWatch, Worktree};

use super::Shell;
use super::footer::NOTHING_DUE;
use super::wake::{TreeWakes, Wake};
use crate::app::Voice;
use crate::input::Action;
use crate::motion::{SAID_ARRIVING, Timed, length};
use crate::notes::{Change, Committed};
use crate::notes_list::Wish;
use crate::post::Posted;
use crate::{
    clipboard, motion, notes, notes_list, outbox, post, process, render, setup, state, worktrees,
};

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
pub(super) type ClaudeAnswer = (setup::Setup, Option<setup::Fixed>);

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

impl Shell {
    /// Hand the open note box the sessions working here, when they change.
    pub(super) fn sync_sessions(&mut self, now: Instant) {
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

    /// The cells the box drew on the last paint, which a press is judged against.
    pub(super) fn box_area(&self) -> Option<Rect> {
        render::box_cells(&self.regions, &self.screen)
    }

    /// Open the box under the line a press landed on, with the text of the open
    /// note already there when there is one, and arm its entrance. With no store
    /// to write to, and on a pane too narrow to draw the box, there is nothing
    /// to open: the footer says so instead.
    pub(super) fn open_box(&mut self, span: &notes::NoteDrag, now: Instant) {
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
    pub(super) fn commit_box(&mut self, tx: &Sender<Wake>, now: Instant) {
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
    pub(super) fn session_names(&self) -> worktrees::Names {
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

    /// Draw the word that just changed arriving, in whichever menu drew it.
    pub(super) fn arm_receipt(&mut self) {
        self.menu_effect = Some(Timed::armed(
            motion::coalescing(SAID_ARRIVING),
            Instant::now(),
        ));
    }

    /// Read Claude Code's setup for the menu, after completing it when the
    /// reader asked. On a thread: it reads files and asks each registered
    /// session, and completing it can wait for `claude`.
    pub(super) fn ask_claude(&mut self, worktree: &Worktree, complete: bool) {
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
    pub(super) fn answer_claude(&mut self, asked: u64, answer: ClaudeAnswer, now: Instant) {
        if let Some(why) = self.app.set_claude(asked, answer.0, answer.1) {
            self.say(why, Voice::Alert, now);
        }
    }

    /// Do what the notes list asked for.
    pub(super) fn grant(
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

    pub(super) fn cancel_box(&mut self, now: Instant) {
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
    pub(super) fn watch_store(&mut self, tx: &Sender<Wake>, now: Instant) {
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
    pub(super) fn withdraw_note(&mut self, id: &str, now: Instant) {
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
    pub(super) fn reload_notes(&mut self, now: Instant) {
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
    pub(super) fn send_waiting(&mut self, now: Instant) {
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
    pub(super) fn settle_notes(&mut self, now: Instant) {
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
    pub(super) fn settle_send(&mut self, now: Instant) {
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
}
