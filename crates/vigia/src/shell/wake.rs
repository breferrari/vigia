//! What wakes the loop, and the threads that send it.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};

use vigia_core::{WatchOptions, Worktree};

use super::noting::ClaudeAnswer;
use super::switch::open_tree;
use crate::{drift, escapes, post, process, state, terminal, writer};

/// Why the shell woke up.
pub(crate) enum Wake {
    /// The terminal reported something.
    Input(ratatui::crossterm::event::Event),
    /// The working tree changed, coalesced into one signal by the core.
    Tick(Vec<String>),
    /// An entry was created, removed, renamed or had its metadata changed: sent
    /// just before its tick.
    Moved,
    /// The files the watcher named: sent just before their tick, and only where
    /// the frame asks.
    Named(vigia_core::Named),
    /// The watch stopped, so the shell is a still picture until another arms.
    WatchLost(String),
    /// The worktree's folder was removed or renamed away, and the watch ended
    /// with it, or could not arm on it. Another can be there already.
    FolderLost,
    /// A folder watched while the tree's watch is over came, went or changed.
    Folder,
    /// Terminal input stopped, so nothing can reach the shell any more.
    InputLost,
    /// Something outside this process asked it to stop.
    Signalled,
    /// A warm or a run of lines finished, so rows that drew plain can draw in
    /// colour.
    Warmed,
    /// The worker diffed a file, or a queue of them counted.
    Rediffed,
    /// A changed image's pictures were built, so the rows held for them can draw.
    Pictured,
    /// A newer version exists, so the footer can name it.
    Update(String),
    /// The watch is live but misses something, which the footer says once.
    Notice(String),
    /// The notes store changed under another process's hand.
    Notes,
    /// The config file changed, by the pane's hand or the reader's.
    Config,
    /// The tree's watch is armed, and this changes what it hides.
    Watching(vigia_core::Hider, vigia_core::Stop),
    /// Enter's post to the registered agent sessions came back.
    /// The visit it was sent from, and what the footer says of it.
    Posted(u64, String),
    /// The terminal took enough of what was waiting that a skipped frame can draw.
    Cells,
    /// A write to the terminal failed, so nothing drawn reaches it any more.
    OutputLost,
    /// The repository's other worktrees, or what is written in them, changed.
    Others,
    /// A listed commit's files and changes were counted.
    Counted,
    /// The branch moved against its upstream.
    Drifted,
    /// A read the history list or `b` asked for came back.
    Paged,
    /// Claude Code's setup was read for the menu, for the request numbered
    /// `.0`, with what a press came to.
    Claude(u64, Box<ClaudeAnswer>),
    /// One of these from the worktree the pane was in during visit `.0`: the
    /// loop drops it once the pane has left.
    Tree(u64, Box<Wake>),
}

/// What the terminal writer tells this shell, wired to its wake channel.
pub(super) fn writer_wakes(tx: &Sender<Wake>) -> writer::Wakes {
    let (cells, lost) = (tx.clone(), tx.clone());
    writer::Wakes {
        cells: Box::new(move || {
            let _ = cells.send(Wake::Cells);
        }),
        lost: Box::new(move || {
            let _ = lost.send(Wake::OutputLost);
        }),
    }
}

/// The callback a warm ends with, wired to this shell's wake channel.
pub(super) fn warmed(tx: &Sender<Wake>) -> vigia_core::Warmed {
    let tx = tx.clone();
    Box::new(move || {
        let _ = tx.send(Wake::Warmed);
    })
}

/// The wakes one worktree's sources send, tagged with its visit.
#[derive(Clone)]
pub(super) struct TreeWakes {
    tx: Sender<Wake>,
    visit: u64,
}

impl TreeWakes {
    pub(super) fn new(tx: &Sender<Wake>, visit: u64) -> Self {
        Self {
            tx: tx.clone(),
            visit,
        }
    }

    /// Whether the loop is still there to take it.
    pub(super) fn send(&self, wake: Wake) -> bool {
        self.tx.send(Wake::Tree(self.visit, Box::new(wake))).is_ok()
    }
}

/// `wake` as the loop takes it in visit `visit`, or `None` when it came from a
/// worktree the pane has left. A watch that armed after the pane left is
/// stopped here.
pub(super) fn current(wake: Wake, visit: u64) -> Option<Wake> {
    match wake {
        Wake::Tree(visited, wake) if visited == visit => Some(*wake),
        Wake::Tree(_, wake) => {
            if let Wake::Watching(_, stop) = *wake {
                stop.stop();
            }
            None
        }
        wake => Some(wake),
    }
}

/// Wakes taken in one go, so one gesture costs one paint.
pub(super) const DRAIN_CAP: usize = 64;

/// Take the wake that woke the loop, plus everything already queued behind it.
pub(super) fn drain(batch: &mut Vec<Wake>, first: Wake, rx: &Receiver<Wake>, cap: usize) {
    batch.clear();
    batch.push(first);
    while batch.len() < cap {
        match rx.try_recv() {
            Ok(wake) => batch.push(wake),
            Err(_) => break,
        }
    }
}

/// Watch the repository's other worktrees, waking the loop when the pulse moves.
pub(super) fn watch_others(worktree: &Worktree, wakes: &TreeWakes) -> vigia_core::Others {
    let session = |tree: &Path| {
        state::registry_for(tree, |key| std::env::var(key).ok())
            .and_then(Result::ok)
            .and_then(|registry| registry.list().ok())
            .is_some_and(|sessions| !sessions.is_empty())
    };
    let wakes = wakes.clone();
    let others = vigia_core::Others::start_reading(
        worktree.workdir(),
        worktree.common_dir(),
        state::state_root(cfg!(windows), |key| std::env::var(key).ok()),
        process::directories(),
        session,
        move || {
            wakes.send(Wake::Others);
        },
    );
    others.offer_away(post::is_live);
    others
}

/// Forward coalesced working-tree changes onto the shell's channel.
pub(super) fn spawn_watch(
    path: PathBuf,
    tx: TreeWakes,
    hide: Option<vigia_core::Hidden>,
    recount: drift::Recount,
    again: bool,
) {
    std::thread::spawn(move || {
        // A folder inside a repository, as while git makes it, is not the tree.
        let Ok(worktree) = open_tree(&path) else {
            // Looked at again by the shell, which says why.
            tx.send(Wake::FolderLost);
            return;
        };
        let mut watcher = match worktree.watch(WatchOptions::default()) {
            Ok(watcher) => watcher,
            Err(e) => {
                // Counted once, as the diff is drawn once.
                recount.ask();
                tx.send(Wake::WatchLost(format!("not watching: {e}")));
                return;
            }
        };
        watcher.hide(hide);
        // Once the watch is armed, so no push falls between the count and it.
        recount.ask();
        watcher.on_refs(move || recount.ask());
        if !tx.send(Wake::Watching(watcher.hider(), watcher.stopper())) {
            return;
        }
        if again && !(tx.send(Wake::Moved) && tx.send(Wake::Tick(Vec::new()))) {
            return;
        }
        // Whether the shell is still there to be told.
        let told = |watcher: &mut vigia_core::Watcher<'_>| match watcher.take_store_notice() {
            Some(message) => tx.send(Wake::Notice(message)),
            None => true,
        };
        if !told(&mut watcher) {
            return;
        }

        // The tick says only that something changed, which is all the shell needs:
        // every tick triggers one status walk, and a walk finds whatever the events
        // missed.
        while let Some(tick) = watcher.next_tick() {
            if tick.entries_moved && !tx.send(Wake::Moved) {
                return;
            }
            if let Some(named) = watcher.take_named()
                && !tx.send(Wake::Named(named))
            {
                return;
            }
            if !tx.send(Wake::Tick(tick.paths)) || !told(&mut watcher) {
                return;
            }
        }

        if watcher.lost() {
            // Windows keeps the folder's name until its watch lets go.
            drop(watcher);
            tx.send(Wake::FolderLost);
            return;
        }

        // A `Stop` from the pane opening another worktree ends it too, and then
        // the loop drops this wake as one from a worktree it left.
        tx.send(Wake::WatchLost(
            "the watch ended; this diff is no longer live".to_owned(),
        ));
    });
}

/// Forward terminal events onto the shell's channel.
pub(super) fn spawn_input(tx: Sender<Wake>) {
    std::thread::spawn(move || {
        use ratatui::crossterm::event;
        let mut escapes = escapes::Escapes::default();
        loop {
            // crossterm reads 1,024 bytes and, on Linux, is told of the rest only once
            // more comes. By then a paste would be read as keys.
            if escapes.wait().is_some()
                && matches!(event::poll(std::time::Duration::ZERO), Ok(false))
            {
                terminal::wake_unread();
            }
            let Ok(ready) = escapes.wait().map_or(Ok(true), event::poll) else {
                break;
            };
            let events = if ready {
                let Ok(event) = event::read() else { break };
                // On Windows crossterm reads console records, which nothing splits.
                if cfg!(unix) {
                    escapes.take(event)
                } else {
                    [Some(event), None]
                }
            } else {
                [escapes.quiet(), None]
            };
            for event in events.into_iter().flatten() {
                if tx.send(Wake::Input(event)).is_err() {
                    return;
                }
            }
        }
        let _ = tx.send(Wake::InputLost);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Instant;

    #[test]
    fn left_wakes_dropped() {
        // A to B to A: the first A visit was 0, B was 1, the second A is 2.
        let (tx, rx) = mpsc::channel();
        for visit in 0..3 {
            let wakes = TreeWakes::new(&tx, visit);
            wakes.send(Wake::Tick(vec![format!("tick {visit}")]));
            wakes.send(Wake::Notes);
            wakes.send(Wake::Others);
        }
        tx.send(Wake::Config).expect("send");
        let taken: Vec<String> = rx
            .try_iter()
            .filter_map(|wake| current(wake, 2))
            .map(|wake| match wake {
                Wake::Tick(paths) => paths.join(","),
                Wake::Notes => "notes".to_owned(),
                Wake::Others => "others".to_owned(),
                Wake::Config => "config".to_owned(),
                _ => "other".to_owned(),
            })
            .collect();
        assert_eq!(
            taken,
            ["tick 2", "notes", "others", "config"],
            "a wake from a worktree the pane left was taken"
        );
    }

    /// The watch thread forwards every tick, not only the first.
    #[test]
    fn watch_forwards_ticks() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let dir =
            std::env::temp_dir().join(format!("vigia-forward-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .output()
                .expect("git");
            assert!(out.status.success(), "git {args:?}");
        };
        git(&["init", "-q"]);
        std::fs::write(dir.join("a.txt"), "x\n").expect("write");
        git(&["add", "a.txt"]);
        git(&["commit", "-q", "-m", "initial"]);
        let (tx, rx) = mpsc::channel();
        let (_, recount) = drift::Drifts::start(dir.clone(), || {});
        spawn_watch(dir.clone(), TreeWakes::new(&tx, 0), None, recount, false);
        // Written until it ticks, since the watch arms on its own thread.
        let ticked = |round: usize| {
            for attempt in 0..10 {
                std::fs::write(dir.join("a.txt"), format!("{round} {attempt}\n")).expect("write");
                let deadline = Instant::now() + std::time::Duration::from_secs(1);
                while let Some(left) = deadline.checked_duration_since(Instant::now()) {
                    match rx.recv_timeout(left) {
                        Ok(Wake::Tree(0, wake)) if matches!(*wake, Wake::Tick(_)) => return true,
                        Ok(_) => {}
                        Err(_) => break,
                    }
                }
            }
            false
        };
        let first = ticked(0);
        let second = first && ticked(1);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(first, "the watch never ticked");
        assert!(second, "the watch stopped after its first tick");
    }

    /// A tick naming one path, which is the cheapest [`Wake`] to build.
    fn tick(at: usize) -> Wake {
        Wake::Tick(vec![format!("src/mod_{at}.rs")])
    }

    fn paths(batch: &[Wake]) -> Vec<String> {
        batch
            .iter()
            .map(|wake| match wake {
                Wake::Tick(paths) => paths.join(","),
                _ => "other".to_owned(),
            })
            .collect()
    }

    #[test]
    fn a_burst_of_wakes_arrives_as_one_batch() {
        // The reported symptom, in the only form a test can hold it: a trackpad
        // reports one flick as a stream of events, and a redraw per event is
        // what this rules out. One batch is one paint.
        let (tx, rx) = mpsc::channel();
        for at in 1..=5 {
            tx.send(tick(at)).expect("send");
        }

        let mut batch = Vec::new();
        drain(&mut batch, tick(0), &rx, DRAIN_CAP);

        assert_eq!(
            batch.len(),
            6,
            "the batch took {} of the 6 wakes queued, so the rest are still \
             waiting and will each cost their own frame",
            batch.len()
        );
    }

    #[test]
    fn a_batch_preserves_arrival_order() {
        // Coalescing is about the paint and not about the events.
        let (tx, rx) = mpsc::channel();
        for at in 1..=3 {
            tx.send(tick(at)).expect("send");
        }

        let mut batch = Vec::new();
        drain(&mut batch, tick(0), &rx, DRAIN_CAP);

        assert_eq!(
            paths(&batch),
            vec![
                "src/mod_0.rs",
                "src/mod_1.rs",
                "src/mod_2.rs",
                "src/mod_3.rs"
            ],
            "the wake that woke the loop has to come first and the queue has to \
             follow it in order"
        );
    }

    #[test]
    fn a_batch_stops_at_the_cap_so_the_screen_cannot_be_starved() {
        // The guard, and it is not a tuning knob. An event source faster than the shell
        // would otherwise keep the queue non-empty forever and the screen would never
        // be painted again: a stuck key, or a build touching thousands of files.
        let (tx, rx) = mpsc::channel();
        for at in 0..50 {
            tx.send(tick(at)).expect("send");
        }

        let mut batch = Vec::new();
        drain(&mut batch, tick(999), &rx, 4);

        assert_eq!(batch.len(), 4, "the cap did not bound the batch");
        // And what it left behind is still there, rather than dropped on the
        // floor: the next `recv` picks up exactly where this stopped.
        assert!(rx.try_recv().is_ok(), "the remainder was discarded");
    }

    #[test]
    fn a_batch_with_nothing_behind_it_is_the_wake_alone() {
        // The ordinary case, and the one a cap could break by waiting for more.
        // `try_recv` must not block: an idle monitor that woke for one keypress
        // has to draw for that keypress and go back to sleep, which is I1.
        let (_tx, rx) = mpsc::channel::<Wake>();
        let mut batch = Vec::new();
        drain(&mut batch, tick(0), &rx, DRAIN_CAP);
        assert_eq!(batch.len(), 1);
    }

    #[test]
    fn a_hung_up_sender_ends_the_batch_rather_than_the_process() {
        // Both `try_recv` failures mean the same thing here, and conflating them
        // deliberately is worth stating: empty means nothing more *yet*, and
        // disconnected means nothing more *ever*, and either way this batch is
        // complete.
        let (tx, rx) = mpsc::channel();
        tx.send(tick(1)).expect("send");
        drop(tx);

        let mut batch = Vec::new();
        drain(&mut batch, tick(0), &rx, DRAIN_CAP);
        assert_eq!(batch.len(), 2, "the queued wake was lost with the sender");
    }
}
