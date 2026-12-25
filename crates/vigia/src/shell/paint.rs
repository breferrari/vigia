//! Drawing a frame, and the counts and colours it needs.

use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::time::{Instant, SystemTime};

use ratatui::layout::Rect;
use vigia_core::{Counted, Worktree};

use super::footer::{
    RULES_PAST_CAP, more_alert, newly_said, rule_alert, unreadable_alert, untracked_line,
};
use super::wake::{TreeWakes, Wake, warmed};
use super::{Shell, epoch_now};
use crate::app::Voice;
use crate::input::{Regions, repainted};
use crate::motion::{ARRIVING_FRAME, Timed, effect_interval};
use crate::render::{Beat, Chrome, body_layout};
use crate::{
    Failure, commits, drift, input, kitty, notes_list, pager, probe, render, view, worktrees,
};

/// The backlog below which a frame is always drawn, so a small frame never
/// waits on the one before it.
const SKIP_FLOOR: usize = 4096;

/// The backlog above which a frame is held back whatever the last one weighed.
#[doc(hidden)]
pub const SKIP_CEILING: usize = 256 * 1024;

/// How long a frame may be held back before one is drawn anyway.
const STALE: std::time::Duration = std::time::Duration::from_millis(500);

/// The staged count an empty pane shows. Counted again only after a tick, or after a
/// frame that did not show it.
pub(super) fn elsewhere_of(
    kept: Counted,
    stale: &mut bool,
    drawn: bool,
    count: impl FnOnce() -> Counted,
) -> Counted {
    if !drawn {
        *stale = true;
        Counted::default()
    } else if std::mem::take(stale) {
        count()
    } else {
        kept
    }
}

/// Whether a demand is worth handing to a warmer, given what the last one was
/// handed and whether the tree has changed since.
pub fn worth_warming(wanted: &[String], served: &[String], written: bool) -> bool {
    !wanted.is_empty() && (written || wanted != served)
}

/// When a screen held back since `held_since` is drawn anyway. None once the
/// backlog is past the ceiling, so a terminal that has stopped reading is not
/// handed a frame every [`STALE`] for as long as it stays stopped.
fn forced_at(held_since: Option<Instant>, unwritten: usize) -> Option<Instant> {
    let since = held_since?;
    (unwritten <= SKIP_CEILING).then(|| since + STALE)
}

/// The sheet's page, whether the config menu and the position list are drawn,
/// the worktree menu's rows while it is, the notes list's state, and the caret of
/// the question before quitting.
pub(super) type Overlays = (
    Option<usize>,
    bool,
    bool,
    Option<(usize, usize)>,
    Option<notes_list::NotesList>,
    Option<bool>,
);

/// The worktree menu's rows, and what they were read from.
pub(super) struct MenuRead {
    listed: Vec<vigia_core::Other>,
    branch: Option<String>,
    rows: Vec<worktrees::MenuRow>,
    /// [`vigia_core::Others::agent_reads`] when they were.
    reads: u64,
    /// [`vigia_core::Others::tally_reads`] when the tallies were.
    tallies: u64,
}

impl Shell {
    /// Tell the pictures the window's size now, which the cell follows.
    pub(super) fn follow_window(&mut self) {
        if self.pictures.follows_cell()
            && let Ok(window) = ratatui::crossterm::terminal::window_size()
            && self.pictures.window_sized(window)
        {
            self.app.picture_cell(self.pictures.device_cell());
        }
    }

    /// Send the Kitty deletes owed. A failed write leaves the images to the
    /// terminal's own quota.
    pub(super) fn write_retired(&mut self) {
        let retired = self.pictures.retired_ids();
        self.delete_images(retired);
    }

    /// Delete Kitty images `ids`, each after its upload stops.
    fn delete_images(&mut self, ids: Vec<u32>) {
        let tmux = self.pictures.tmux();
        for id in ids {
            let _ = self.session.delete(id, kitty::delete(id, tmux));
        }
    }

    /// Hand the writer the Kitty images now on screen, and stop the uploads of
    /// those that left it. A stopped one is deleted, since the terminal may
    /// hold part of it.
    fn write_uploads(&mut self) {
        let (uploads, stopped) = self.pictures.uploads();
        self.delete_images(stopped);
        for upload in uploads {
            let _ = self.session.upload(upload);
        }
    }

    /// The chrome as the pane stands, pulse included.
    pub(super) fn chrome(&self, frame: &vigia_core::Frame) -> Chrome {
        let mut chrome = self.app.chrome(
            &self.name,
            self.branch.as_deref(),
            crate::app::Stood {
                standing: frame.standing(),
                now: epoch_now(),
            },
            self.pointing(),
            self.elsewhere,
            &self.root,
        );
        // The rows wake the pane only while they are drawn, and before `beat`
        // reads when the pane is next due.
        if let Some(others) = &self.others {
            others.show(chrome.worktrees().is_some());
        }
        chrome.pulse = self.beat();
        chrome.drift.clone_from(&self.drift);
        chrome
    }

    /// Start, feed and read the commit counter while the history list is open,
    /// and drop it and its counts when the list closes.
    fn sync_counts(&mut self, worktree: &Worktree) {
        if !self.app.positions_open() {
            // Kept, idle, for the next open: a worker per open would leave one
            // still counting behind each close.
            if let Some((counter, seen)) = self.counter.as_mut()
                && !counter.is_clear()
            {
                counter.reset();
                *seen = counter.counts();
                self.app.set_counted(std::collections::HashMap::new());
                self.app.set_ahead(None);
            }
            return;
        }
        let svg = self.app.draws_pictures();
        if self
            .counter
            .as_ref()
            .is_some_and(|(counter, _)| counter.svg != svg)
        {
            self.counter = None;
        }
        // A new counter starts from nothing, so nothing counted before is kept.
        if self.counter.is_none() {
            self.app.set_counted(std::collections::HashMap::new());
            self.app.set_ahead(None);
        }
        let (counter, seen) = self.counter.get_or_insert_with(|| {
            let wakes = TreeWakes::new(&self.wakes, self.visit);
            let under = commits::Under {
                hide: self.hide.clone(),
                svg,
            };
            let counter =
                commits::Counter::start(worktree.workdir().to_path_buf(), under, move || {
                    wakes.send(Wake::Counted);
                });
            (counter, 0)
        });
        if counter.counts() != *seen {
            let (counted, counts) = counter.counted();
            *seen = counts;
            self.app.set_counted(counted);
        }
        // Asked again when the point moves, so a count is never drawn beside
        // another ref's name.
        if let Some((point, _)) = self.app.places().point.as_ref() {
            counter.ask_ahead(point);
        }
        self.app.set_ahead(counter.ahead());
        counter.ask(&self.app.uncounted());
    }

    /// Tell the app whether there is another worktree for its menu to list, and
    /// fill the menu while it is open.
    pub(super) fn sync_others(&mut self) {
        self.drift = self.drifts.as_ref().and_then(drift::Drifts::current);
        let any = self.others.as_ref().is_some_and(vigia_core::Others::any);
        self.app.set_listable(any);
        if let Some(others) = self.others.as_ref() {
            if self.app.take_worktrees_asked() && self.asked_reread.is_none() {
                self.asked_reread = Some(others.rereads());
                others.reread();
            }
            if self
                .asked_reread
                .is_some_and(|asked| others.rereads() > asked)
            {
                self.asked_reread = None;
                // Read again: the re-read can land after `any` was read above.
                self.app.set_listable(others.any());
                self.app.worktrees_found();
            }
        }
        let now = Instant::now();
        let Some(others) = self.others.as_ref().filter(|_| self.app.worktrees_open()) else {
            if self.menu_read.take().is_some() {
                self.app.set_worktree_rows(Vec::new(), now);
            }
            return;
        };
        let listed = others.list();
        let branch = &self.branch;
        let reads = others.agent_reads();
        let tallies = others.tally_reads();
        let fresh = self
            .menu_read
            .as_mut()
            .filter(|read| read.listed == listed && &read.branch == branch && read.reads == reads);
        let mut counted = true;
        if let Some(read) = fresh {
            counted = std::mem::replace(&mut read.tallies, tallies) != tallies;
            for row in &mut read.rows {
                if let Some(other) = listed.iter().find(|other| other.key() == row.key) {
                    row.activity = Some(others.activity(other, now));
                }
                if counted {
                    row.take_counts(others, &listed);
                }
            }
        } else {
            let own = worktrees::Own {
                key: others.own_key().to_path_buf(),
                workdir: PathBuf::from(&self.root),
                branch: self.branch.clone(),
            };
            let active: Vec<_> = listed
                .iter()
                .map(|other| (other.clone(), others.activity(other, now)))
                .collect();
            let mut rows = worktrees::menu_rows(&own, &active, |key| others.agents(key));
            worktrees::add_agents(&mut rows, &self.session_names(), |key| {
                others.subagents(key)
            });
            for row in &mut rows {
                row.take_counts(others, &listed);
            }
            self.menu_read = Some(MenuRead {
                listed,
                branch: self.branch.clone(),
                rows,
                reads,
                tallies,
            });
        }
        // The pane's own row says what the header says.
        let own = self.screen.drawn_churn().map(|run| vigia_core::Tally {
            added: run.added,
            removed: run.removed,
            ahead: 0,
            files: u32::try_from(self.screen.files).unwrap_or(u32::MAX),
        });
        let mut rows = self
            .menu_read
            .as_ref()
            .map(|read| read.rows.clone())
            .unwrap_or_default();
        let branch = self.branch.as_deref();
        let own_drift = self.drift.clone().filter(|drift| drift.is_on(branch));
        for row in rows.iter_mut().filter(|row| row.own) {
            row.tally = own;
            row.drift.clone_from(&own_drift);
        }
        self.app.set_worktree_rows(rows, now);
        // Read after the rows are set, since they can move the cursor.
        others.focus(self.app.worktree_at());
        if counted {
            self.app.set_worktree_files(others.files());
        }
    }

    /// The header's pulse, while the repository has another worktree.
    fn beat(&self) -> Option<Beat> {
        self.pulse_due.set(None);
        let others = self.others.as_ref().filter(|others| others.any())?;
        let now = Instant::now();
        // An age in the worktree menu changes with nothing written.
        let ages = self
            .menu_read
            .iter()
            .flat_map(|read| &read.rows)
            .filter_map(|row| {
                let last = row.activity?.last?;
                Some(now + render::age_due(now.saturating_duration_since(last)))
            });
        self.pulse_due
            .set(others.due(now).into_iter().chain(ages).min());
        let (cells, hot) = others.cells(now);
        Some(Beat {
            cells: cells
                .iter()
                .map(|&level| self.app.glyphs().pulse(level))
                .collect(),
            hot,
        })
    }

    /// Whether anything drawn is still moving. Asked by the clock that offers
    /// the next frame and by the record of whether one drew, so the two cannot
    /// disagree about what counts as an effect.
    fn effects_running(&self) -> bool {
        self.notice_effects.is_running()
            || self.note_effects.is_running()
            || self.box_effect.as_ref().is_some_and(Timed::is_running)
            || self.menu_effect.as_ref().is_some_and(Timed::is_running)
    }

    /// How long the loop may block before something here has to act.
    pub(super) fn patience(
        &self,
        frame: &vigia_core::Frame,
        now: Instant,
    ) -> Option<std::time::Duration> {
        // Every deadline is folded here rather than at the receive, so `patience`
        // stays the one place that decides whether this program owns a timer.
        input::patience(
            input::Deadlines {
                held: self.held,
                linger: self.scrolling_until,
                // The departure's deadline outranks the message's own, which
                // is spent by then: `patience` folds a past deadline to zero,
                // so offering it would spin the loop flat out until the
                // departure finished instead of asking for frames.
                notice: self.leaving.or_else(|| self.app.flash_until()),
                ageing: self.history.ages_in(now),
                // The frame owns the instant its last waiting file settles, and is
                // asked at decide time, as the window is.
                settling: frame.settles_in(SystemTime::now()),
                recount: self.recount,
                // The effect says when it is finished, so the clock is asked for a
                // frame only while one is running and goes untimed the moment none is.
                arriving: self.effects_running().then(|| now + ARRIVING_FRAME),
                // The frame after a departure ends is the one that drops its rows.
                departing: self.ledger.ends_in(),
                // And the frame after the box has left is the one that drops its.
                closing: self.app.box_ends_in(),
                held_back: forced_at(self.held_since, self.session.writer().unwritten())
                    .into_iter()
                    .chain(self.pager.as_ref().and_then(pager::Pager::held_until))
                    .min(),
                reread: self.file.due(),
                pulse: self.pulse_due.get(),
            },
            now,
        )
    }

    /// Walk status once the frame's wait on a moved file has run out, so the
    /// heights it kept are asked again. On every path to a paint, so a spent
    /// deadline is consumed on the turn that finds it and not on a timeout.
    pub(super) fn settle_heights(&mut self, frame: &mut vigia_core::Frame) {
        if let Err(e) = frame.advance_if_settled(SystemTime::now()) {
            self.walk_failed(frame, &e);
        }
    }

    /// Pair the renames the worker scored since the last frame: the walk again,
    /// once, with their scores filed.
    pub(super) fn settle_pairs(&mut self, frame: &mut vigia_core::Frame) {
        let found = self.pictures.found_pairs();
        if let Err(e) = self.pictures.pair(frame, found) {
            self.walk_failed(frame, &e);
        }
    }

    /// The drawable area of the terminal right now.
    pub(super) fn area(&mut self) -> Result<Rect, Failure> {
        let screen = self.session.screen();
        screen.autoresize()?;
        Ok(screen.get_frame().area())
    }

    /// Where the regions of the last painted screen were.
    pub(super) fn regions(&self) -> Regions {
        self.regions
    }

    /// The sheet's page, and which other overlay is up.
    fn overlays(&self) -> Overlays {
        (
            self.app.sheet_page(),
            self.app.menu_open(),
            self.app.positions_open(),
            self.app.worktree_rows(),
            self.app.notes_list().cloned(),
            self.app.asks_to_quit(),
        )
    }

    /// Lay the regions out again when an overlay opened or closed since the last
    /// paint. A batch paints once, so without this a click in the same batch as
    /// `?` is judged against a screen with no sheet on it.
    pub(super) fn relayout(&mut self, frame: &vigia_core::Frame) -> Result<(), Failure> {
        self.sync_others();
        if self.overlays() == self.laid {
            return Ok(());
        }
        let chrome = self.chrome(frame);
        let area = self.area()?;
        self.regions = render::regions(area, &chrome, &self.screen);
        self.laid = self.overlays();
        Ok(())
    }

    /// Hand off whatever colour the last paint went without, and let it wake us.
    pub(super) fn request_colour(&mut self, worktree: &Worktree, tx: &Sender<Wake>) {
        self.highlighter.parse_ahead(warmed(tx));
        self.request_warm(worktree, tx);
    }

    /// Hand the warmer whatever the last paint drew plain, and let it wake us.
    fn request_warm(&mut self, worktree: &Worktree, tx: &Sender<Wake>) {
        if self
            .warming
            .as_ref()
            .is_some_and(|handle| !handle.is_finished())
        {
            return;
        }
        if !worth_warming(self.highlighter.wanted(), &self.served, self.written) {
            self.warming = None;
            if self.highlighter.wanted().is_empty() {
                self.served.clear();
                self.written = false;
            }
            // After the paths, never instead of them: the diff is what the reader
            // is looking at. A fence naming a language of its own is the only
            // demand no path can carry, so this is the only way it is ever warmed.
            let quoted = self.highlighter.uncompiled().to_vec();
            if !quoted.is_empty() && quoted != self.served_quotes {
                self.served_quotes.clone_from(&quoted);
                self.warming = Some(self.highlighter.warm_quoted(quoted, Some(warmed(tx))));
            } else if quoted.is_empty() {
                self.served_quotes.clear();
            }
            return;
        }
        self.served = self.highlighter.wanted().to_vec();
        // Spent here, so one tick buys one re-offer of a demand that has not
        // moved. Left set, every frame after the tick would spawn again.
        self.written = false;
        self.warming = Some(self.highlighter.warm_ahead(
            worktree.workdir().to_path_buf(),
            self.served.clone(),
            Some(warmed(tx)),
        ));
    }

    /// Collect a screenful and paint it, settling any repaint it leaves owed.
    pub(super) fn draw(
        &mut self,
        frame: &mut vigia_core::Frame<'_>,
        worktree: &Worktree,
        now: Instant,
    ) -> Result<(), Failure> {
        // The window is rolled here because this is where every frame passes.
        self.history.record_sized([], now);
        let lost = worktree.untracked_lost();
        // Again when the named files change, which can change the cause.
        let line = lost
            .as_deref()
            .and_then(|why| untracked_line(why, &worktree.unreadable_rules()));
        if line != self.untracked_said {
            if let Some(line) = &line {
                self.say(line.clone(), Voice::Alert, now);
            }
            self.untracked_said = line;
        }
        for folder in newly_said(&worktree.unreadable(), &mut self.unreadable_said) {
            self.say(unreadable_alert(&format!("{folder}/")), Voice::Alert, now);
        }
        for rule in newly_said(&worktree.unreadable_rules(), &mut self.rules_said) {
            self.say(rule_alert(&rule), Voice::Alert, now);
        }
        let past_cap = worktree.rules_past_cap();
        if past_cap != self.past_cap_said {
            if past_cap {
                self.say(RULES_PAST_CAP.to_owned(), Voice::Alert, now);
            }
            self.past_cap_said = past_cap;
        }
        let more = worktree.unreadable_more();
        if more != self.more_said {
            if more > 0 {
                self.say(more_alert(more), Voice::Alert, now);
            }
            self.more_said = more;
        }
        self.paint(frame, worktree, now)?;
        if self.app.owes_repaint() {
            self.paint(frame, worktree, now)?;
        }
        Ok(())
    }

    /// One collect and one paint, with no view of what it leaves owed.
    fn paint(
        &mut self,
        frame: &mut vigia_core::Frame<'_>,
        worktree: &Worktree,
        now: Instant,
    ) -> Result<(), Failure> {
        // Before the chrome, because the chrome carries it, and from the frame's own
        // file count so the read happens on exactly the frames that draw the answer.
        // That is the whole of I4 for this read.
        self.branch = worktree.branch();

        // The chrome is built before the layout, not after, because the footer takes a
        // second line at narrow widths and `body_layout` has to know whether this frame
        // is one of those.
        self.sync_others();
        self.sync_sessions(now);
        self.send_waiting(now);
        let chrome = self.chrome(frame);
        let area = self.area()?;
        let body = body_layout(
            area,
            &chrome,
            frame.files().len(),
            view::list_rows_wanted(frame.files()),
        );
        // Against this frame's own layout rather than the last paint's, so a wash is
        // judged on the screen it is drawn over.
        self.app.select(
            self.selected
                .map(|had| had.offsets(body.areas(area).diff.y)),
        );
        match self
            .app
            .view(frame, &mut self.highlighter, &self.history, body)
        {
            Ok(view) => {
                self.screen = view;
                self.pictures
                    .attach(&mut self.screen.rows, &self.screen.near, frame);
                // A size the worker found lays its file out again, in this frame.
                let learned = self.pictures.found_sizes();
                if !learned.is_empty() {
                    for (stamp, width, height) in learned {
                        frame.learn_size(stamp, width, height);
                    }
                    if let Ok(view) =
                        self.app
                            .view(frame, &mut self.highlighter, &self.history, body)
                    {
                        self.screen = view;
                        self.pictures
                            .attach(&mut self.screen.rows, &self.screen.near, frame);
                    }
                }
            }
            // The wash goes too: this frame resolved nothing, and keeping the last
            // frame's answer would leave one standing over rows it no longer covers.
            Err(e) => {
                self.app.warn(e.to_string());
                self.app.select(None);
            }
        }
        // Whatever this frame's walks could not afford to pair goes to the worker.
        self.pictures.score_pairs(frame);
        // A span the collect resolved to nothing is not a selection, whatever the
        // pointer did: it draws nothing, and left standing it would take `Esc`.
        if !self.app.holds_a_selection() {
            self.deselect();
        }

        // Beside `elsewhere` and for its reason: both say what a run this pane is not
        // drawing holds, and both are owed only by the frames that draw the answer.
        // Before the walk, which can empty a closed list.
        let open = self.app.positions_open();
        if std::mem::replace(&mut self.positions_shown, open) && !open {
            self.app.mark_seen();
        }
        self.refresh_places(frame, worktree, usize::from(area.height), now);
        // After the walk, so the commits it just loaded are asked for on this
        // frame.
        self.sync_counts(worktree);

        // On a frame with nothing to draw, where the work went, which for a commit
        // that changed nothing is not whatever happens to be staged now.
        let mut owed = false;
        self.elsewhere = elsewhere_of(
            self.elsewhere,
            &mut self.elsewhere_stale,
            self.screen.files == 0 && !self.app.staged() && frame.is_live(),
            || {
                let counted = worktree
                    .count_framed(vigia_core::Origin::Staged, self.hide.as_ref())
                    .unwrap_or_default();
                owed = worktree.count_unweighed();
                counted
            },
        );
        self.recount = owed;
        self.elsewhere_stale |= owed;

        // Rebuilt so a notice raised by the collect above, and the notes it
        // counted, reach this frame rather than the next one. Safe to differ from
        // the chrome the height came from: neither can change how many rows the
        // footer takes, by construction.
        let mut chrome = self.chrome(frame);
        // Before the draw, so the terminal drops the Kitty images of pictures that
        // left the screen, and takes those coming onto it.
        self.write_retired();
        self.write_uploads();
        // Borrowed out of `self` before the draw, not for style: the closure would
        // otherwise hold `&self` while `self.session` is borrowed mutably to reach
        // the terminal.
        let (theme, screen, glyphs) = (&self.theme, &self.screen, self.app.glyphs());
        // What an effect is told passed. Taken before the draw so it and the frame
        // agree on the interval.
        let since = effect_interval(
            self.effects_ran,
            now.saturating_duration_since(self.painted),
        );
        let notice_effects = &mut self.notice_effects;
        let note_effects = &mut self.note_effects;
        let box_effect = &mut self.box_effect;
        let menu_effect = &mut self.menu_effect;
        let was = self.regions;
        // Laid out whether or not the frame is drawn, so a press lands on the
        // layout the input made even while the terminal is behind.
        let painted = render::regions(area, &chrome, screen);
        // A screen-anchored mark does not outlive a relayout, and both have to be
        // retired here, between the layout and the paint that uses them. The copy
        // wash is over the diff alone, so the header moving does not end it.
        chrome.hovered = repainted(chrome.hovered, was, painted);
        chrome.selected = repainted(chrome.selected, was.diff.place(), painted.diff.place());
        chrome.noting = self
            .noting
            .as_ref()
            .and_then(|drag| drag.rows(screen, painted.diff.top));
        // A list that opened short would grow a moment later, and a pane back at
        // its branch point would show the current diff first, so either waits a little.
        if self.pager.as_mut().is_some_and(|pager| pager.holds(now)) {
            self.settle_marks(&chrome, painted);
            return Ok(());
        }
        let writer = self.session.writer();
        let threshold = writer.last_frame().clamp(SKIP_FLOOR, SKIP_CEILING);
        let stale = forced_at(self.held_since, writer.unwritten()).is_some_and(|at| now >= at);
        if writer.backlogged(threshold) && !stale {
            // Past the ceiling the forced draw waits, so the wake has to come as
            // the backlog falls back under it, not only under the threshold.
            if writer.unwritten() > SKIP_CEILING {
                writer.backlogged(SKIP_CEILING);
            }
            self.held_since.get_or_insert(now);
            self.settle_marks(&chrome, painted);
            probe::mark(probe::Mark::Held);
            return Ok(());
        }
        self.held_since = None;
        let mut drawn = area;
        self.session.screen().draw(|f| {
            let area = f.area();
            drawn = area;
            render(f.buffer_mut(), area, screen, theme, glyphs, &chrome);
            // After the widgets, because an effect works on the cells they drew.
            // The notes' own, each over the cells its note drew this frame. A note
            // off screen draws no cells and its effect waits, and `settle_notes`
            // retires it at its own end whether it ever drew or not.
            if note_effects.is_running() {
                let cells = render::note_cells(&painted, screen);
                note_effects.draw(since, f.buffer_mut(), &cells);
            }
            // The box's, over the cells it drew; off screen it waits the same way.
            if let Some(armed) = box_effect.as_mut()
                && let Some(over) = render::box_cells(&painted, screen)
            {
                armed.draw(since, f.buffer_mut(), over);
            }
            // The menu's flipped cell, drawn after the overlay it sits on and
            // clipped to the columns the word takes.
            if let Some(armed) = menu_effect.as_mut()
                && let Some(over) = render::menu_cell(area, &chrome, screen.files)
                    .or_else(|| render::notes_list_cell(area, &chrome, screen))
            {
                armed.draw(since, f.buffer_mut(), over);
            }
            // Separate from the pass above, which is clipped to the diff: a
            // notice effect in that manager would be clipped away unseen.
            if let Some(notice) = render::notice_area(area, &chrome, screen) {
                notice_effects.process_effects(since.into(), f.buffer_mut(), notice);
            }
        })?;
        probe::mark(probe::Mark::Drawn);
        self.painted = now;
        self.effects_ran = self.effects_running();
        // A resize between the layout and the draw: the pointer follows the
        // screen that was drawn.
        let drawn = if drawn == area {
            painted
        } else {
            render::regions(drawn, &chrome, &self.screen)
        };
        self.settle_marks(&chrome, drawn);
        Ok(())
    }

    /// Keep the pointer's marks the layout left standing, and lay the pointer
    /// over `regions`.
    fn settle_marks(&mut self, chrome: &render::Chrome, regions: Regions) {
        self.hovered = chrome.hovered;
        if chrome.selected.is_none() {
            self.deselect();
        }
        if let Some(notes) = regions.notes() {
            self.app.notes_list_drawn(notes);
        }
        self.regions = regions;
        self.laid = self.overlays();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forced_bounded() {
        let since = Instant::now();
        assert_eq!(forced_at(None, 0), None, "nothing held, nothing forced");
        assert_eq!(
            forced_at(Some(since), SKIP_CEILING),
            Some(since + STALE),
            "a held screen under the ceiling was not drawn after STALE"
        );
        assert_eq!(
            forced_at(Some(since), SKIP_CEILING + 1),
            None,
            "a terminal past the ceiling would be handed a frame every STALE"
        );
    }
}
