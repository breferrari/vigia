//! The event loop, in one worktree at a time.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::Instant;

use ratatui::crossterm::event::{Event, MouseButton, MouseEventKind};
use vigia_core::Worktree;

use super::Shell;
use super::switch::{open_tree, restore_cwd, there};
use super::wake::{DRAIN_CAP, Wake, current, drain};
use crate::app::Voice;
use crate::input::{Action, Grabbed, Held, action_for, drag_action, hover_after, selection_after};
use crate::menu::MenuRoute;
use crate::notes::BoxRoute;
use crate::notes_list::{Routed, Wish};
use crate::positions::{PositionsRoute, positions_route};
use crate::quitting::{QuitRoute, quit_route};
use crate::{Failure, menu, notes, positions, post, probe, writer};

/// The paths in one wake's burst that the pane is actually having.
///
/// The history store is fed from the burst and never from the walk, so the walk's
/// own filter cannot reach it: a hidden path left in here spends one of I10's 256
/// tracked slots and holds a sparkline for a row nothing draws. The watcher
/// already drops what the pattern covers, so this is a second guard on one rule.
#[doc(hidden)]
#[must_use]
pub fn shown(mut paths: Vec<String>, hide: Option<&vigia_core::Hidden>) -> Vec<String> {
    if let Some(hide) = hide {
        paths.retain(|path| !hide.is_hidden(path));
    }
    paths
}

/// The pane in one worktree, until the reader quits or opens another.
pub(super) fn visit<'w>(
    shell: &mut Shell,
    worktree: &'w Worktree,
    frame: &mut vigia_core::Frame<'w>,
    tx: &Sender<Wake>,
    rx: &Receiver<Wake>,
    batch: &mut Vec<Wake>,
) -> Result<Leave, Failure> {
    let leave = 'awake: loop {
        // Untimed with nothing held, which is the whole invariant. With something
        // held the wait is only as long as the next step is away, so the loop
        // still blocks rather than spinning.
        let wake = if !shell.carried.is_empty() {
            Some(shell.carried.remove(0))
        } else {
            match shell.patience(frame, Instant::now()) {
                None => match rx.recv() {
                    Ok(wake) => Some(wake),
                    Err(_) => break 'awake Leave::Quit,
                },
                Some(patience) => match rx.recv_timeout(patience) {
                    Ok(wake) => Some(wake),
                    // The repeat fell due with nothing else to do, which is the
                    // ordinary case while a button is down.
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break 'awake Leave::Quit,
                },
            }
        };

        // The step, folded to however many intervals actually elapsed. One `apply` and
        // one paint whatever the terminal has been doing, so the rate is a fact about
        // time rather than about paint speed.
        let repeat = shell.held.and_then(|hold| hold.fire(Instant::now()));
        if let Some((step, next)) = repeat {
            shell.held = Some(next);
            // The third of three, and it joined last. `Regions::step_at` yields only
            // `Scroll` and `ScrollList` today, neither of which reads a height, so the
            // literal zero this replaced was right by accident rather than by rule.
            let height = shell.diff_rows_for(step, frame)?;
            match shell.apply(step, frame, worktree, height) {
                Ok(true) => {}
                Ok(false) => break 'awake Leave::Quit,
                Err(e) => shell.app.warn(e.to_string()),
            }
        }

        let Some(wake) = wake else {
            // A timeout woke this, so there is nothing to drain and the paint below is
            // the whole of the frame.
            let began = Instant::now();
            shell.settle_scroll(began);
            shell.settle_footer(began);
            // A departure's end, which is a deadline this frame may be the one to find.
            shell.settle_notes(began);
            // And a config file caught mid-save, read again once its window ends.
            shell.settle_config(frame, began);
            // The margin's end after a print that moved, which no filesystem event marks.
            shell.settle_heights(frame);
            shell.settle_pairs(frame);
            shell.app.sample_memory();
            shell.draw(frame, worktree, began)?;
            shell.request_colour(worktree, tx);
            // A timeout is a frame and belongs in the frame time the bar reports, which
            // spec §5.1 defines as the whole turn of this loop.
            shell.app.record_frame(began.elapsed());
            continue;
        };
        // Started before the drain, not after it, because the drain is part of what a
        // frame costs.
        let began = Instant::now();
        drain(batch, wake, rx, DRAIN_CAP);
        // Before anything newer: the rest of the batch the last worktree left.
        if !shell.carried.is_empty() {
            batch.splice(1..1, shell.carried.drain(..));
        }

        // Whether any wake in the batch did something a paint could show. A repeat
        // step applied above is one.
        let mut touched = repeat.is_some();
        let mut wakes = batch.drain(..);
        while let Some(wake) = wakes.next() {
            let Some(wake) = current(wake, shell.visit) else {
                continue;
            };
            let untouched = !touched;
            touched = true;
            match wake {
                // Returning rather than breaking, so the reason travels with the exit,
                // and `shell` drops on the way out to put the terminal back first.
                Wake::InputLost => {
                    // The one exit by `return`, so the flush after the loop misses it.
                    shell.settle_send(Instant::now());
                    return Err("terminal input ended, so there was no way left to quit".into());
                }
                // The quit key's arm without the key, so `break` and not `return`:
                // nothing failed, and a message printed after the terminal came back
                // would be a message the sender did not ask for.
                Wake::Signalled => break 'awake Leave::Quit,
                Wake::Input(event) => {
                    probe::mark(probe::Mark::Input);
                    shell.relayout(frame)?;
                    let pointer = shell.pointer();
                    // Checked before the event is interpreted, because a release is not
                    // an action and would otherwise fall through the `else` below with
                    // the repeat still armed.
                    let regions = shell.regions();
                    if shell.held.is_some_and(|hold| hold.ends(&event, regions)) {
                        shell.held = None;
                    }
                    // What the pointer is over, before anything asks what it meant.
                    shell.hovered = hover_after(&event, regions, shell.hovered);
                    if let Some(leaves) = shell.app.asks_to_quit() {
                        match quit_route(&event, leaves, regions.quit.as_ref()) {
                            QuitRoute::Quit => break 'awake Leave::Quit,
                            QuitRoute::Stay => {
                                shell.app.ask_to_quit(None);
                                continue;
                            }
                            QuitRoute::Move => {
                                shell.app.ask_to_quit(Some(!leaves));
                                continue;
                            }
                            QuitRoute::Taken => continue,
                            QuitRoute::Through => {}
                        }
                    }
                    // The mode: while the reader's hand is in the box every key but
                    // `Ctrl+L` is the box's and a press anywhere else closes it, and only what the box
                    // does not answer reaches the map below.
                    if shell.app.box_open() {
                        match notes::box_route(&event, shell.box_area()) {
                            BoxRoute::Send => {
                                shell.commit_box(tx, Instant::now());
                                continue;
                            }
                            BoxRoute::Cancel => {
                                shell.cancel_box(Instant::now());
                                continue;
                            }
                            BoxRoute::Edit(input) => {
                                shell.app.box_edit(input);
                                continue;
                            }
                            BoxRoute::Aim(input) => {
                                if !shell.app.box_step_aim() {
                                    shell.app.box_edit(input);
                                }
                                continue;
                            }
                            BoxRoute::Paste(text) => {
                                shell.app.box_paste(&text);
                                continue;
                            }
                            BoxRoute::Inert => continue,
                            BoxRoute::Through => {}
                        }
                    }
                    // The third bounded mode, four keys wide for the menu's reason:
                    // `r` still flips the rail from inside the list. §11.1.
                    if shell.app.positions_open() {
                        match positions::positions_route(&event, regions.positions) {
                            PositionsRoute::Move(rows) => {
                                shell.move_positions(rows, frame, worktree);
                                continue;
                            }
                            PositionsRoute::Pick => {
                                shell.apply_menu(Action::PositionsPick, frame, worktree);
                                continue;
                            }
                            PositionsRoute::Row(offset) => {
                                shell.apply_menu(Action::PositionsRow(offset), frame, worktree);
                                continue;
                            }
                            PositionsRoute::Close => {
                                shell.apply_menu(Action::ClosePositions, frame, worktree);
                                continue;
                            }
                            PositionsRoute::Reading(reading) => {
                                shell.apply_menu(
                                    Action::PositionsReading(reading),
                                    frame,
                                    worktree,
                                );
                                continue;
                            }
                            PositionsRoute::Inert => continue,
                            PositionsRoute::Through => {}
                        }
                    }
                    // The worktree menu takes the history list's route.
                    shell.sync_others();
                    if shell.app.worktrees_open() {
                        let mut through = false;
                        match positions_route(&event, regions.worktrees) {
                            PositionsRoute::Move(rows) => {
                                shell.apply_menu(Action::WorktreesMove(rows), frame, worktree);
                                continue;
                            }
                            PositionsRoute::Close => {
                                shell.apply_menu(Action::CloseWorktrees, frame, worktree);
                                continue;
                            }
                            PositionsRoute::Pick => {
                                shell.apply_menu(Action::WorktreesPick, frame, worktree);
                            }
                            PositionsRoute::Row(offset) => {
                                if let Some(stop) = shell.worktree_stop(frame, offset) {
                                    shell.apply_menu(Action::WorktreesAt(stop), frame, worktree);
                                }
                            }
                            PositionsRoute::Reading(_) | PositionsRoute::Inert => {}
                            PositionsRoute::Through => through = true,
                        }
                        if let Some(to) = shell.app.take_switch() {
                            shell.carried.extend(wakes);
                            break 'awake Leave::Switch(to);
                        }
                        if !through {
                            continue;
                        }
                    }
                    if shell.app.notes_list_open() {
                        let cells = regions.notes.as_ref();
                        match shell.app.notes_list_event(&event, cells, Instant::now()) {
                            Routed::Wish(wish) => {
                                shell.grant(wish, tx, frame, worktree);
                                continue;
                            }
                            Routed::Taken => continue,
                            Routed::Through => {}
                        }
                    }
                    // The pane's second bounded mode, and a narrow one: four keys are
                    // the menu's while it is up and every other one reaches the map
                    // below, so `r` still flips the rail from inside it. B22.
                    if shell.app.menu_open() {
                        match menu::menu_route(&event, regions.menu) {
                            MenuRoute::Move(rows) => {
                                shell.apply_menu(Action::MenuMove(rows), frame, worktree);
                                continue;
                            }
                            MenuRoute::Flip => {
                                shell.flip_menu(Action::MenuFlip, frame, worktree);
                                continue;
                            }
                            MenuRoute::Row(offset) => {
                                shell.flip_menu(Action::MenuRow(offset), frame, worktree);
                                continue;
                            }
                            MenuRoute::Tab(by) => {
                                shell.apply_menu(Action::MenuTab(by), frame, worktree);
                                continue;
                            }
                            MenuRoute::TabTo(to) => {
                                shell.apply_menu(Action::MenuTabTo(to), frame, worktree);
                                continue;
                            }
                            MenuRoute::Change(by) => {
                                shell.flip_menu(Action::MenuChange(by), frame, worktree);
                                continue;
                            }
                            MenuRoute::Close => {
                                shell.apply_menu(Action::CloseMenu, frame, worktree);
                                continue;
                            }
                            MenuRoute::Inert => continue,
                            MenuRoute::Through => {}
                        }
                    }
                    // Before the wash: a drag from a gutter is a note, never a selection.
                    let (noting, ended) =
                        notes::drag_after(&shell.screen, regions, &event, shell.noting.take());
                    shell.noting = noting.map(|held| shell.app.counted(held, frame));
                    if let Some(span) = ended {
                        shell.end_press(&span, frame, worktree)?;
                        continue;
                    }
                    // A drag's own pointer events stop here; a key still reaches Esc,
                    // and the event that ended a drag goes on to its own handler.
                    if shell.noting.is_some() && matches!(event, Event::Mouse(_)) {
                        continue;
                    }
                    // And a press on a note's own left side takes that note back,
                    // answered here for the same reason and in the same place.
                    if let Some(id) = notes::edge_at(&shell.screen, regions, &event) {
                        shell.withdraw_note(&id, Instant::now());
                        continue;
                    }
                    // Before the event is interpreted, for the hold's reason: a press
                    // opening one is an action too, and the wash precedes its clearing.
                    let (standing, ended) = selection_after(&event, regions, shell.selected);
                    shell.selected = standing;
                    if let Some(span) = ended {
                        shell.send_wash(span);
                    }
                    // A drag under way answers before the column is consulted, and that
                    // ordering is the fix.
                    if let Some(on) = shell.grabbed {
                        if let Some(drag) = drag_action(&event, regions, on) {
                            // The height, because a drag on the diff's bar is a
                            // `DiffTo` and `DiffTo` reads one.
                            let height = shell.diff_rows_for(drag, frame)?;
                            match shell.apply(drag, frame, worktree, height) {
                                Ok(true) => continue,
                                Ok(false) => break 'awake Leave::Quit,
                                Err(e) => {
                                    shell.app.warn(e.to_string());
                                    continue;
                                }
                            }
                        }
                        // Anything that is not a motion ends it: a release, a
                        // key, a pointer that moved with nothing down.
                        if Grabbed::ends(&event) {
                            shell.grabbed = None;
                        }
                    }
                    // Armed from the same press that performs the first step, so a
                    // click is one step and a hold is that step continued.
                    if let Event::Mouse(mouse) = &event
                        && matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left))
                        && let Some(step) = regions.step_at(mouse.column, mouse.row)
                    {
                        shell.held =
                            Some(Held::new(step, (mouse.column, mouse.row), Instant::now()));
                    }
                    // A press on the track takes hold of that bar instead,
                    // and keeps it until the button comes up.
                    if let Event::Mouse(mouse) = &event
                        && matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left))
                    {
                        shell.grabbed = regions.grab_at(mouse.column, mouse.row);
                    }
                    let Some(action) = action_for(&event, regions) else {
                        // Not every event is a request, and one that moved no mark
                        // leaves nothing for the paint to show.
                        if untouched && shell.pointer() == pointer {
                            touched = false;
                        }
                        continue;
                    };
                    if action == Action::SendNotes {
                        shell.grant(Wish::Send, tx, frame, worktree);
                        continue;
                    }
                    if action == Action::ToggleNotesList && !shell.app.opens_notes(frame.is_live())
                    {
                        let said = "no notes on a past commit".to_owned();
                        shell.say(said, Voice::Said, Instant::now());
                    }
                    if action == Action::ToggleNotesList {
                        shell.sessions_read.again();
                    }
                    // Asked for only by the one action that reads it, and that is the
                    // drain's doing rather than tidiness.
                    let height = shell.diff_rows_for(action, frame)?;
                    shell.note_scroll(action, Instant::now());
                    match shell.apply(action, frame, worktree, height) {
                        Ok(true) => {}
                        // Out of the batch *and* out of the loop, without the draw
                        // below: leaving was asked for, and painting one more
                        // frame on the way out is a frame nobody asked for.
                        Ok(false) => break 'awake Leave::Quit,
                        Err(e) => shell.app.warn(e.to_string()),
                    }
                    // A question nobody can see would look like a dead key.
                    if action == Action::AskQuit {
                        shell.relayout(frame)?;
                        if shell.regions().quit.is_none() {
                            break 'awake Leave::Quit;
                        }
                    }
                    // `-` asks for a worktree from anywhere.
                    if let Some(to) = shell.app.take_switch() {
                        shell.carried.extend(wakes);
                        break 'awake Leave::Switch(to);
                    }
                }
                Wake::Moved => worktree.retry_untracked(),
                Wake::Named(named) => frame.watcher_named(named),
                Wake::Tick(paths) => {
                    // Before anything reads the burst, because a hidden path is
                    // not a change this pane is having: it must reach neither the
                    // arrival marks below nor the history store under them.
                    let paths = shown(paths, shell.hide.as_ref());
                    // A tick is the world changing, so a demand that could not be
                    // served a moment ago is worth offering again.
                    shell.written = true;
                    // The list's facts describe runs, so a write moves them too.
                    shell.places_stale = true;
                    shell.elsewhere_stale = true;
                    // Sampled here and nowhere else, which is the whole of I10's
                    // relationship with I1: the window is real time and only a wake the
                    // loop was having moves it. Parked too, so the sparkline is whole
                    // the moment the reading goes back.
                    shell
                        .history
                        .record_sized(sized(worktree.workdir(), &paths), began);
                    // Before the walk, which can pass on a deleted folder and find
                    // every file gone. One deleted during it sends another tick.
                    if shell.gone(worktree) {
                        if let Some(home) = shell.follow_folder(worktree, tx, began) {
                            shell.carried.extend(wakes);
                            break 'awake Leave::Removed(Box::new(home));
                        }
                        continue;
                    }
                    restore_cwd(worktree.workdir());
                    // Standing at one commit the body is two trees, so nothing below
                    // could move it. I5 says correct with zero interaction, so what the
                    // reader is owed is that it happened, in the unasked-for-news voice.
                    // Nothing else runs, so a parked pane wakes for less.
                    if !frame.is_live() {
                        if let Some(said) = arrival_line(paths.len()) {
                            shell.say(said, Voice::Arrived, began);
                        }
                        continue;
                    }
                    shell.app.clear_notice();
                    // A walk that fails describes the whole tree rather than one
                    // path in it, so the previous frame is still the best thing to
                    // draw and the footer says why. One file's own failure never
                    // reaches here: `Frame::diff` draws it instead.
                    match frame.advance() {
                        // Advance first, follow second, and the order is the whole of
                        // it: the path is looked up in the file list, and before the
                        // walk that list is the previous frame's.
                        Ok(()) => {
                            if let Some(path) = paths.last() {
                                // A jump would take the pressed line off the screen.
                                if shell.noting.is_some() {
                                    shell.app.changed(path);
                                    shell.follow_owed = true;
                                } else {
                                    shell.app.follow(path, frame);
                                }
                            }
                        }
                        Err(e) => shell.walk_failed(frame, &e),
                    }
                }
                // Both halves, and they are not the same half twice. The mode is
                // durable and goes to the header; the message says which failure it was
                // and goes to the footer, where a notice belongs.
                Wake::WatchLost(message) => {
                    shell.app.watch_lost();
                    frame.watch_lost();
                    shell.app.warn(message);
                    shell.watch_over = true;
                    if shell.gone(worktree)
                        && let Some(home) = shell.open_home()
                    {
                        shell.carried.extend(wakes);
                        break 'awake Leave::Removed(Box::new(home));
                    }
                    shell.watch_folders(worktree, tx);
                    // What failed the arm can be over before the watches above
                    // stood. Once, or a lasting failure would arm without end.
                    if !std::mem::replace(&mut shell.rearmed, true)
                        && let Some(home) = shell.follow_folder(worktree, tx, began)
                    {
                        shell.carried.extend(wakes);
                        break 'awake Leave::Removed(Box::new(home));
                    }
                }
                Wake::FolderLost => {
                    frame.watch_lost();
                    shell.watch_over = true;
                    if let Some(home) = shell.follow_folder(worktree, tx, began) {
                        shell.carried.extend(wakes);
                        break 'awake Leave::Removed(Box::new(home));
                    }
                    if shell.watch_over {
                        shell.app.watch_lost();
                        // One with a home that cannot be opened has said so.
                        if !shell.gone(worktree) {
                            let dir = worktree.workdir();
                            let why = open_tree(dir).err().filter(|_| there(dir));
                            let why = why.unwrap_or_else(|| "the folder is gone".to_owned());
                            shell.app.warn(format!("not watching: {why}"));
                        }
                    }
                }
                Wake::Folder => {
                    shell.rearmed = false;
                    if let Some(home) = shell.follow_folder(worktree, tx, began) {
                        shell.carried.extend(wakes);
                        break 'awake Leave::Removed(Box::new(home));
                    }
                }
                // Deliberately nothing.
                Wake::Warmed
                | Wake::Rediffed
                | Wake::Pictured
                | Wake::Cells
                | Wake::Others
                | Wake::Counted
                | Wake::Drifted => {}
                Wake::Paged => shell.point_landed(frame, worktree),
                Wake::OutputLost => {
                    return Err(writer::STOPPED.into());
                }
                // A check turned off in the menu since it was sent says nothing.
                Wake::Update(_) if !shell.app.settings().updates => {}
                Wake::Update(version) => {
                    shell.say(
                        format!("vigia {version} is available"),
                        Voice::Arrived,
                        began,
                    );
                }
                Wake::Notice(message) => shell.say(message, Voice::Arrived, began),
                // Marked rather than read here, so a burst of writes in one batch
                // is one listing.
                Wake::Notes => shell.notes_stale = true,
                // Marked for the same reason: an editor's save can be several events.
                Wake::Config => shell.config_stale = true,
                // A reload read before the watch was armed changed the pattern too.
                Wake::Watching(hider, stop) => {
                    hider.hide(shell.hide.clone());
                    shell.hider = Some(hider);
                    shell.app.watching();
                    shell.rearmed = false;
                    shell.folder_watches.clear();
                    shell.watch_stop = Some(stop);
                }
                Wake::Claude(asked, answer) => {
                    shell.answer_claude(asked, *answer, began);
                }
                Wake::Tree(..) => {}
                Wake::Posted(visit, said) => {
                    let said = if visit == shell.visit {
                        said
                    } else {
                        post::after_leaving(said)
                    };
                    shell.say(said, Voice::Said, began);
                }
            }
        }

        if shell.noting.is_none() && std::mem::take(&mut shell.follow_owed) {
            touched |= shell.app.catch_up(frame);
        }

        // Nothing to show, unless a deadline is due: under steady motion the
        // timeout never fires, so a due one is settled and painted here.
        if !touched && shell.patience(frame, began) != Some(std::time::Duration::ZERO) {
            continue;
        }

        // Before the paint: a notice either of them raises has to reach this frame.
        shell.settle_footer(began);
        // The store, read back once for the batch, and the departures due.
        shell.settle_notes(began);
        // And the config file, read back once for the batch.
        shell.settle_config(frame, began);
        // And the settle deadline, which can fall due under a drained batch too.
        shell.settle_heights(frame);
        // And a rename the worker scored, which pairs on this frame.
        shell.settle_pairs(frame);

        // Before the paint, so the cell drawn below carries this frame's number rather
        // than the previous one's, and inside the timed region, so the read's own cost
        // lands in the frame time it sits beside.
        shell.app.sample_memory();

        // Once per batch, not once per wake. That is the whole of the
        // coalescing: every wake above was handled, in arrival order, and only
        // the paint is shared. See `drain`.
        probe::mark(probe::Mark::Applied);
        shell.draw(frame, worktree, began)?;

        // After the paint, because the paint is what raises the demand.
        // `Highlighter::wanted` describes the frame that just drew, so asking before it
        // would be acting on the previous screen's answer.
        shell.request_colour(worktree, tx);

        // After the paint, because the paint is the last third of what a frame costs.
        shell.app.record_frame(began.elapsed());
    };
    Ok(leave)
}

/// Why [`visit`] returned.
pub(super) enum Leave {
    Quit,
    /// The reader opened this worktree from the menu.
    Switch(PathBuf),
    /// The worktree the pane opened from the menu is gone; home, opened.
    Removed(Box<Worktree>),
}

/// What each path in one wake's burst now holds, for [`vigia_core::History::record_sized`].
pub fn sized<'p>(
    workdir: &'p Path,
    paths: &'p [String],
) -> impl Iterator<Item = (&'p str, Option<u64>)> + 'p {
    paths
        .iter()
        .map(move |path| (path.as_str(), weigh(workdir, path)))
}

/// What a written path now holds on disk, for [`vigia_core::History::record_sized`].
fn weigh(workdir: &Path, path: &str) -> Option<u64> {
    match std::fs::symlink_metadata(workdir.join(path)) {
        // A directory is not a write with a size, and on the platforms where it has one
        // it is a lie: `relative` admits directory events, and `symlink_metadata`
        // reports 0 for a directory on Windows but 4096 and rising on Linux and macOS.
        Ok(meta) if meta.is_dir() => None,
        Ok(meta) => Some(meta.len()),
        // A file that is gone weighs zero bytes, not "no size", and the difference is
        // the largest edit a reader can make.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(0),
        // Anything else is a size that could not be read rather than a file that is not
        // there: a permission change, a path that stopped being valid Unicode under us.
        Err(_) => None,
    }
}

/// What the footer says while the pane is parked and the tree moves under it. The
/// burst's count is the one number free: walking to learn more is what parking saves.
#[doc(hidden)]
#[must_use]
pub fn arrival_line(written: usize) -> Option<String> {
    match written {
        0 => None,
        1 => Some("1 file written in the working tree".to_owned()),
        many => Some(format!("{many} files written in the working tree")),
    }
}
