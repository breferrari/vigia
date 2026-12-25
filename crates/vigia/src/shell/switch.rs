//! Leaving a worktree, entering another, and the watches on each.

use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::Instant;

use vigia_core::{Counted, History, Worktree};

use super::visit::Leave;
use super::wake::{TreeWakes, Wake, spawn_watch, warmed, watch_others};
use super::{Shell, short_name};
use crate::notes::{Ledger, NoteEffects};
use crate::view::View;
use crate::{Failure, drift, outbox, pager, post, render, state, view};

/// Said when the worktree the pane was in is gone and the pane is back home:
/// the wide form, then the narrow.
pub(super) fn removed_alert(name: &str, home: &str) -> (String, String) {
    (
        format!("{name} was removed; back in {home}"),
        format!("{name} gone; back in {home}"),
    )
}

/// `path` from the root, so the worktree keeps its place when the working folder
/// is deleted. One going up through `..` is resolved.
pub(super) fn launch_path(path: &Path) -> PathBuf {
    let whole = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let up = |part| part == std::path::Component::ParentDir;
    if whole.components().any(up) {
        return whole.canonicalize().unwrap_or(whole);
    }
    whole
}

/// Work in `dir` when the process's own working folder was deleted. No
/// repository opens without one, and `vigia .` runs in its worktree.
pub(super) fn restore_cwd(dir: &Path) {
    if std::env::current_dir().is_err() {
        let _ = std::env::set_current_dir(dir);
    }
}

/// Whether `folder` is there. One that cannot be read counts as there.
pub(super) fn there(folder: &Path) -> bool {
    !matches!(folder.try_exists(), Ok(false))
}

/// The worktree at `to`, and not the repository above a folder that is not one.
pub(super) fn open_tree(to: &Path) -> Result<Worktree, String> {
    restore_cwd(to);
    let found = Worktree::discover(to).map_err(|e| e.to_string())?;
    if vigia_core::worktree_key(found.workdir()) != vigia_core::worktree_key(to) {
        return Err("not a worktree".to_owned());
    }
    Ok(found)
}

/// Said when a worktree the reader opened cannot be: the wide form, then the
/// narrow.
fn open_alert(name: &str, reason: &str) -> (String, String) {
    (
        format!("could not open {name}: {reason}"),
        format!("can't open {name}"),
    )
}

impl Shell {
    /// One paint as the pane leaves for the worktree the reader opened: the
    /// menu closed and the header naming it, before that worktree's first walk.
    pub(super) fn opening<'w>(
        &mut self,
        leave: &Leave,
        frame: &mut vigia_core::Frame<'w>,
        worktree: &'w Worktree,
    ) -> Result<(), Failure> {
        if let Leave::Switch(to) = leave {
            self.name = short_name(to);
            self.draw(frame, worktree, Instant::now())?;
        }
        Ok(())
    }

    /// Go home when the folder of the worktree the pane opened is gone, or arm
    /// the watches again when it is there and the last one is over.
    pub(super) fn follow_folder(
        &mut self,
        worktree: &Worktree,
        tx: &Sender<Wake>,
        now: Instant,
    ) -> Option<Worktree> {
        if self.gone(worktree)
            && let Some(home) = self.open_home()
        {
            return Some(home);
        }
        let mut ready = open_tree(worktree.workdir()).is_ok();
        if !ready {
            self.watch_folders(worktree, tx);
            // Either can be back before its watch stood.
            if self.gone(worktree)
                && let Ok(home) = open_tree(&self.home)
            {
                return Some(home);
            }
            ready = open_tree(worktree.workdir()).is_ok();
        }
        if ready && std::mem::take(&mut self.watch_over) {
            self.arm_watches(worktree, tx, now, true);
        }
        None
    }

    /// Hear of the worktree's folder coming or going, and of home's once the
    /// worktree is gone. One that is there and is no worktree yet, as while git
    /// makes it, is watched inside too.
    pub(super) fn watch_folders(&mut self, worktree: &Worktree, tx: &Sender<Wake>) {
        let dir = worktree.workdir();
        let git_dir = worktree.git_dir();
        let mut folders = vec![dir.to_path_buf()];
        if self.gone(worktree) {
            folders.push(self.home.clone());
        } else if there(dir) {
            // One whose git dir went is no worktree until that is back.
            folders.push(git_dir.clone());
        }
        // Whether each is there, and whether it is no worktree yet.
        let found = || -> Vec<(bool, bool)> {
            let each = folders.iter().map(|folder| {
                let here = there(folder);
                (
                    here,
                    here && *folder != git_dir && open_tree(folder).is_err(),
                )
            });
            each.collect()
        };
        let before = found();
        let mut wanted = Vec::new();
        for (folder, &(_, unready)) in folders.iter().zip(&before) {
            wanted.push((folder.clone(), false));
            if unready {
                wanted.push((folder.clone(), true));
            }
        }
        // A watch inside a folder can be on one that was made again since.
        self.folder_watches.retain(|(held, watch)| {
            wanted.contains(held) && !held.1 && !watch.waiting() && !watch.lost()
        });
        let wakes = TreeWakes::new(tx, self.visit);
        for (folder, inside) in wanted {
            let key = (folder, inside);
            if self.folder_watches.iter().any(|(held, _)| *held == key) {
                continue;
            }
            let woken = wakes.clone();
            let changed = move || {
                woken.send(Wake::Folder);
            };
            let armed = if inside {
                vigia_core::watch_folder(&key.0, changed).map(Some)
            } else {
                vigia_core::watch_file(&key.0, changed)
            };
            if let Ok(Some(watch)) = armed {
                self.folder_watches.push((key, watch));
            }
        }
        // One that changed before its watch armed sent nothing.
        if found() != before {
            wakes.send(Wake::Folder);
        }
    }

    /// Whether the folder of the worktree the pane opened is gone.
    pub(super) fn gone(&self, worktree: &Worktree) -> bool {
        !there(worktree.workdir()) && vigia_core::worktree_key(worktree.workdir()) != self.home
    }

    /// Home, opened. One that cannot be is said, and the pane stays.
    pub(super) fn open_home(&mut self) -> Option<Worktree> {
        match open_tree(&self.home) {
            Ok(home) => Some(home),
            Err(e) => {
                let home = self.home.clone();
                self.cannot_open(&home, &e);
                None
            }
        }
    }

    /// Say that the worktree at `to` could not be opened, and why.
    pub(super) fn cannot_open(&mut self, to: &Path, reason: &str) {
        let (wide, narrow) = open_alert(&short_name(to), reason);
        self.app.warn_fitted(wide, narrow);
        if self.app.previous().is_some_and(|previous| previous == to) {
            self.app.set_previous(None);
        }
    }

    /// The caret stop of the worktree menu's line `offset` rows down, for a click.
    pub(super) fn worktree_stop(
        &mut self,
        frame: &vigia_core::Frame,
        offset: u16,
    ) -> Option<usize> {
        let area = self.area().ok()?;
        render::worktree_stop(area, &self.chrome(frame), &self.screen, offset)
    }

    /// Let go of the worktree the pane is in: keep where the reader stood in
    /// it, stop its watches, and drop what was drawn from it.
    pub(super) fn leave_worktree(&mut self, here: &Path) {
        if std::mem::take(&mut self.positions_shown) {
            self.app.mark_seen();
        }
        let mut kept = self.app.kept();
        // The scroll drawn while it waits is the current diff's, not the branch point's.
        if self.pager.as_ref().is_some_and(pager::Pager::waits) {
            kept = kept.read_at(self.returning.take().unwrap_or_default());
        }
        let kept = kept.over(self.kept.get(here));
        self.kept.insert(here.to_path_buf(), kept);
        self.visit += 1;
        if let Some(stop) = self.watch_stop.take() {
            stop.stop();
        }
        self.others = None;
        self.drifts = None;
        self.drift = None;
        self.menu_read = None;
        self.asked_reread = None;
        self.counter = None;
        self.pager = None;
        self.store_watch = None;
        self.watch_over = false;
        self.rearmed = false;
        self.folder_watches.clear();
        self.hider = None;
        self.ledger = Ledger::default();
        self.note_effects = NoteEffects::default();
        self.box_effect = None;
        self.notes_stale = false;
        self.held = None;
        self.grabbed = None;
        self.selected = None;
        self.noting = None;
        self.follow_owed = false;
        self.warming = None;
        self.written = false;
        self.app.leave_worktree();
        self.sessions_read = outbox::Reads::default();
        self.waiting.leave_worktree();
        if let Some(said) = self.app.flashed() {
            let said = post::after_leaving(said.to_owned());
            if let Some((narrow, _)) = post::shown(&said) {
                self.app.flash_narrow(said.clone(), narrow.to_owned());
                self.app.reword_flash(said);
            }
        }
    }

    /// Open `worktree` in the pane, as launch does: its notes, its first walk
    /// at the standing the reader left it at, then its watches.
    ///
    /// # Errors
    ///
    /// The first walk's, which leaves the pane to go back.
    pub(super) fn enter_worktree<'w>(
        &mut self,
        worktree: &'w Worktree,
        frame: &mut vigia_core::Frame<'w>,
        tx: &Sender<Wake>,
        strict: bool,
    ) -> Result<(), vigia_core::Error> {
        let workdir = worktree.workdir();
        let env = |key: &str| std::env::var(key).ok();
        self.store = state::store_for(workdir, env).and_then(Result::ok);
        self.registry = state::registry_for(workdir, env).and_then(Result::ok);
        self.name = short_name(workdir);
        self.root = workdir.to_string_lossy().into_owned();
        self.branch = None;
        self.branch_point = None;
        self.elsewhere = Counted::default();
        self.screen = View::default();
        self.history = History::new();
        self.served.clear();
        self.served_quotes.clear();
        self.untracked_said = None;
        self.unreadable_said.clear();
        self.rules_said.clear();
        self.past_cap_said = false;
        self.more_said = 0;
        self.places_stale = true;
        self.elsewhere_stale = true;
        frame.measure_rows(crate::render::breadth_of);
        frame.show_staged(self.app.staged());
        frame.hide(self.hide.clone());
        frame.draw_svg(self.app.draws_pictures());
        if let Err(e) = frame.advance() {
            if strict {
                return Err(e);
            }
            self.app.warn(e.to_string());
        }
        let kept = self
            .kept
            .get(&vigia_core::worktree_key(workdir))
            .unwrap_or(&self.fresh)
            .clone();
        self.app.restore_asked(&kept);
        self.stand(frame, worktree);
        let now = Instant::now();
        if let Some(pager) = self.pager.as_mut().filter(|pager| pager.waits()) {
            pager.hold_point(now);
            self.returning = Some(kept.position());
            self.app
                .restore_place(&kept.read_at(view::Position::default()));
        } else {
            self.app.restore_place(&kept);
        }
        self.reload_notes(now);
        self.arm_watches(worktree, tx, now, false);
        self.request_colour(worktree, tx);
        Ok(())
    }

    /// Watch `worktree`, the other worktrees beside it and its note store, and
    /// warm what its tree is made of. `again` is after a watch that ended, so
    /// what changed meanwhile has to be walked.
    pub(super) fn arm_watches(
        &mut self,
        worktree: &Worktree,
        tx: &Sender<Wake>,
        now: Instant,
        again: bool,
    ) {
        let wakes = TreeWakes::new(tx, self.visit);
        let counted = wakes.clone();
        let (drifts, recount) = drift::Drifts::start(worktree.workdir().to_path_buf(), move || {
            counted.send(Wake::Drifted);
        });
        self.drifts = Some(drifts);
        spawn_watch(
            worktree.workdir().to_path_buf(),
            wakes.clone(),
            self.hide.clone(),
            recount,
            again,
        );
        let others = watch_others(worktree, &wakes);
        others.hide(self.hide.clone());
        self.others = Some(others);
        // An event source beside the tree's: what the agent writes there is a
        // wake, never a poll.
        self.watch_store(tx, now);
        // What the tree is made of, which the changed set cannot say on a tree
        // nobody has written to yet.
        self.highlighter
            .warm_repository(worktree.workdir().to_path_buf(), Some(warmed(tx)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_tree_exact() {
        // A folder inside a repository that is not itself a worktree.
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let dir = std::env::temp_dir().join(format!("vigia-open-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(dir.join("b")).expect("dir");
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(&dir)
            .args(["init", "-q"])
            .output()
            .expect("git");
        assert!(out.status.success(), "git init");
        let opened = open_tree(&dir.join("b"));
        let whole = open_tree(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            opened.is_err(),
            "a folder that is not a worktree opened the repository above it"
        );
        assert!(whole.is_ok(), "the repository's own worktree did not open");
    }
}
