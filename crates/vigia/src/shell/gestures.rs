//! What an action does to the pane: moves, selections and where it stands.

use std::sync::mpsc::Sender;
use std::time::Instant;

use vigia_core::Worktree;

use super::Shell;
use super::footer::SCROLL_LINGER;
use super::wake::{TreeWakes, Wake};
use crate::input::{Action, Grabbed, Held, Hovered, Pointing, Selection};
use crate::positions::Facts;
use crate::render::diff_height;
use crate::{Failure, app, input, notes, pager, view};

/// The pager in `slot`, its threads started the first time it is needed.
pub(super) fn started<'p>(
    slot: &'p mut Option<pager::Pager>,
    wakes: &Sender<Wake>,
    visit: u64,
    worktree: &Worktree,
) -> &'p mut pager::Pager {
    slot.get_or_insert_with(|| {
        let wakes = TreeWakes::new(wakes, visit);
        pager::Pager::start(worktree.workdir().to_path_buf(), move || {
            wakes.send(Wake::Paged);
        })
    })
}

/// Whether a failed walk takes the reader off where they are standing. Only one
/// does: the position's own commit will not resolve, so there is nowhere to stand,
/// and every other leaves them for the next wake to try again. A function rather
/// than a line in its one caller, so the rule can be asserted rather than read for.
#[doc(hidden)]
#[must_use]
pub fn comes_home(e: &vigia_core::Error, standing: &vigia_core::Standing) -> bool {
    matches!(e, vigia_core::Error::Standing(_))
        && !matches!(standing, vigia_core::Standing::Current)
}

/// The pointer's marks, compared across one input event.
type Pointer = (
    Option<Held>,
    Option<Grabbed>,
    Option<Hovered>,
    Option<Selection>,
    Option<notes::NoteDrag>,
);

impl Shell {
    /// The diff region's height for `action`, or zero where it reads none.
    pub(super) fn diff_rows_for(
        &mut self,
        action: Action,
        frame: &vigia_core::Frame,
    ) -> Result<usize, Failure> {
        if !action.needs_height() {
            return Ok(0);
        }
        let files = frame.files();
        let chrome = self.chrome(frame);
        let area = self.area()?;
        Ok(diff_height(
            area,
            &chrome,
            files.len(),
            view::list_rows_wanted(files),
        ))
    }

    /// The cell a step button is being held on, for the frame that draws it lit.
    /// What the pointer is doing this frame, as the one value the chrome takes.
    pub(super) fn pointing(&self) -> Pointing {
        Pointing {
            pressed: self.pressed(),
            gripped: self.gripped(),
            hovered: self.hovered(),
            selected: self.selected,
            noting: self
                .noting
                .as_ref()
                .and_then(|drag| drag.rows(&self.screen, self.regions.diff.top)),
            scrolling: self.scrolling,
        }
    }

    fn pressed(&self) -> Option<(u16, u16)> {
        self.held.map(Held::at)
    }

    /// Which region's bar is being dragged, for the frame that draws its thumb
    /// lit.
    fn gripped(&self) -> Option<Grabbed> {
        self.grabbed
    }

    /// What the pointer is over, for the frame that marks it.
    fn hovered(&self) -> Option<Hovered> {
        self.hovered
    }

    /// Note which way an action is moving the viewport, so the bar can say so.
    pub(super) fn note_scroll(&mut self, action: Action, now: Instant) {
        // The routing lives in `input::scroll_mark`, beside the key map it is a
        // fact about, and is driven directly by a test there. What is left here
        // is arming the clock that expires it.
        if let Some(mark) = input::scroll_mark(action, self.regions) {
            self.scrolling = Some(mark);
            self.scrolling_until = Some(now + SCROLL_LINGER);
        }
    }

    /// Say what a failed walk was, and come home where [`comes_home`] says to.
    ///
    /// A base can be rebased, amended or collected out from under a pane open for
    /// days, and the tick is the only walk that runs with nobody there. Left
    /// standing, the pane holds its last picture for the life of the process, which
    /// on a monitor reads as a tree that stopped changing.
    pub(super) fn walk_failed(&mut self, frame: &mut vigia_core::Frame, e: &vigia_core::Error) {
        self.app.warn(e.to_string());
        if !comes_home(e, frame.standing()) {
            return;
        }
        self.branch_point = None;
        self.app.stands(crate::app::Asked::Current);
        // Owed here as well as in `apply`, which this path does not reach: an open list
        // would keep drawing the branch it was measuring from.
        self.places_stale = true;
        frame.stand(vigia_core::Standing::Current);
        match frame.advance() {
            Ok(()) => self.app.stood(),
            Err(e) => self.app.warn(e.to_string()),
        }
    }

    /// Clear the direction mark once its burst has stopped.
    pub(super) fn settle_scroll(&mut self, now: Instant) {
        if input::settled(self.scrolling_until, now) {
            self.scrolling = None;
            self.scrolling_until = None;
        }
    }

    /// Apply `action`, taking any wash with it. A wash belongs to a gesture the
    /// pointer is still performing, so anything else arriving ends it, and `Esc`
    /// cancels that gesture rather than leaving. A resize is the exception: it is a
    /// redraw and no state change, and [`crate::input::repainted`] retires the mark if the regions
    /// really moved.
    pub(super) fn apply(
        &mut self,
        action: Action,
        frame: &mut vigia_core::Frame,
        worktree: &Worktree,
        height: usize,
    ) -> vigia_core::Result<bool> {
        // Reachable only while the button is down: the drag is what is open then.
        if action == Action::Escape && (self.selected.is_some() || self.noting.is_some()) {
            self.deselect();
            self.noting = None;
            return Ok(true);
        }
        if action == Action::Refresh {
            self.pictures.refresh();
            if let Err(e) = self.session.clear() {
                self.app.warn(format!("redraw: {e}"));
            }
        }
        if matches!(action, Action::Redraw | Action::Refresh) {
            self.follow_window();
        }
        if !matches!(action, Action::Redraw | Action::Refresh) {
            self.deselect();
            self.noting = None;
        }
        let opened = self.app.positions_open();
        let menu_was_open = self.app.menu_open();
        let list_was_open = self.app.notes_list_open();
        let stood = frame.standing().clone();
        let carried = self.app.apply(action, frame, height)?;
        self.stand(frame, worktree);
        let menu_opened = !menu_was_open && self.app.menu_open();
        if menu_opened {
            self.count_unused();
        }
        // The list says when Claude Code is not connected, once it has no notes.
        let list_opened = !list_was_open && self.app.notes_list_open();
        if (menu_opened || list_opened) && !self.app.fixing_claude() {
            self.ask_claude(worktree, false);
        }
        // Owed where the list opened or the pane moved and on no other keystroke: the
        // facts are a walk, and a caret crossing a row re-measures nothing.
        self.places_stale |= opened != self.app.positions_open() || &stood != frame.standing();
        Ok(carried)
    }

    /// Put the frame where the reader asked to stand, and walk it if that moved.
    ///
    /// The request is a bool on `App`, because finding a branch point is a
    /// repository question and `App` answers none of those. A branch with nothing
    /// to measure from keeps the pane where it is and says so, rather than
    /// emptying it for a reason nothing explains.
    ///
    /// Called after every action and answering in a comparison for all but the one
    /// that can change the request. Asking the state rather than keeping a list of
    /// the actions that move it is what stops the list going stale behind a second
    /// gesture that moves it later.
    pub(super) fn stand(&mut self, frame: &mut vigia_core::Frame, worktree: &Worktree) {
        let wanted = match self.app.asked() {
            crate::app::Asked::Current => vigia_core::Standing::Current,
            // Already resolved: the walk that drew the row is what found the commit.
            crate::app::Asked::At(standing) => standing.clone(),
            crate::app::Asked::BranchPoint => {
                let pager = started(&mut self.pager, &self.wakes, self.visit, worktree);
                let waited = pager.waits();
                match pager.point(&mut self.branch_point) {
                    // A note or a selection begun since: the lines under it must
                    // not change.
                    Ok(Some(_)) if waited && self.marking() => {
                        self.app.stands(self.asked_of(frame.standing()));
                        self.returning = None;
                        return;
                    }
                    Ok(Some(standing)) => standing,
                    // On its way: the pane stays where it is until it lands.
                    Ok(None) => return,
                    Err(e) => {
                        self.app.warn(e);
                        self.app.stands(crate::app::Asked::Current);
                        self.returning = None;
                        return;
                    }
                }
            }
        };
        if !matches!(self.app.asked(), crate::app::Asked::BranchPoint) {
            self.returning = None;
            if let Some(pager) = self.pager.as_mut() {
                pager.forget_point();
            }
        }
        // Against the frame rather than a remembered flag, which is what lets a third
        // place exist: a list of the gestures that move it would go stale.
        if &wanted == frame.standing() {
            return;
        }
        let previous = frame.standing().clone();
        let returning = self.returning.take();
        let unread = self.app.position() == view::Position::default();
        // Asked before the walk, because the walk is what can change it.
        let reaching = matches!(self.app.asked(), crate::app::Asked::BranchPoint);
        frame.stand(wanted);
        // Walked here for `ToggleStaged`'s reason: the frame this paint draws
        // has to be the one the token names. A failed walk leaves the previous
        // frame whole, so the token goes back with it rather than naming a
        // comparison the body underneath is not drawing.
        match frame.advance() {
            Ok(()) => {
                self.app.stood();
                if let Some(position) = returning
                    && unread
                {
                    self.app.read_at(position);
                }
            }
            Err(e) => {
                self.app.warn(e.to_string());
                // Taken again on the next press rather than replayed, and only
                // where the walk that failed is this base's: a branch can be
                // rebased or collected out from under a pane that has been open
                // for days, and a kept base the object database has lost fails
                // the same way for as long as the process lives. A row the list
                // named is not this base, so its failure keeps the resolution.
                if reaching {
                    self.branch_point = None;
                }
                self.app.stands(self.asked_of(&previous));
                frame.stand(previous);
            }
        }
    }

    /// Whether a note or a selection is open on the lines drawn.
    fn marking(&self) -> bool {
        self.app.box_open() || self.selected.is_some() || self.noting.is_some()
    }

    /// Move to the branch point `b` was waiting for, if this read found it.
    pub(super) fn point_landed(&mut self, frame: &mut vigia_core::Frame, worktree: &Worktree) {
        let stood = frame.standing().clone();
        self.stand(frame, worktree);
        self.places_stale |= &stood != frame.standing();
    }

    /// Drop the wash and the lines it stood for together: clearing one and not the
    /// other leaves a send carrying rows nothing on screen is claiming.
    pub(super) fn deselect(&mut self) {
        self.selected = None;
        self.app.select(None);
    }

    /// End a drag on the clipboard: `span` is what the last painted frame washed.
    ///
    /// Resolved here rather than read off `App`, whose own resolve runs only on a
    /// frame that collects: the loop paints once per drained batch, so a press and its
    /// release can share one and leave nothing collected in between. `Shell::regions`
    /// is the layout those screen rows were read against.
    pub(super) fn send_wash(&mut self, span: Selection) {
        if let Some(lines) = self.screen.lines_in(span.offsets(self.regions.diff.top)) {
            self.app.send(&lines);
        }
    }

    /// The button came up from a gutter: open the box on the pressed line where
    /// it stands now. One the diff no longer has opens nothing.
    pub(super) fn end_press(
        &mut self,
        held: &notes::NoteDrag,
        frame: &mut vigia_core::Frame<'_>,
        worktree: &Worktree,
    ) -> Result<(), Failure> {
        // First the screen as it is, which a write in this batch is not on yet, then
        // the line with a few above it, then alone where those wrap past the screen.
        for lead in [None, Some(app::NOTE_LEAD), Some(0)] {
            let Some(span) = self.held_now(held, frame) else {
                return Ok(());
            };
            if span.is_drawn(&self.screen) {
                break;
            }
            if let Some(lead) = lead {
                if !span.is_click() {
                    return Ok(());
                }
                if let Err(e) = self.app.show_line(span.press(), lead, frame) {
                    self.app.warn(e.to_string());
                }
            }
            self.draw(frame, worktree, Instant::now())?;
        }
        if let Some(span) = self.held_now(held, frame)
            && span.is_drawn(&self.screen)
        {
            self.open_box(&span, Instant::now());
        }
        Ok(())
    }

    /// [`crate::app::App::held_now`], with a failed read said on the footer.
    fn held_now(
        &mut self,
        held: &notes::NoteDrag,
        frame: &mut vigia_core::Frame<'_>,
    ) -> Option<notes::NoteDrag> {
        self.app.held_now(held, frame).unwrap_or_else(|e| {
            self.app.warn(e.to_string());
            None
        })
    }

    /// The request naming where a frame already stands, put back after a failed walk so
    /// the token names what the body is drawing. A position that *is* the held branch
    /// point comes back as the request for it: the commit would be the same diff today
    /// and a frozen one tomorrow, and the list could not tell which row it was on.
    fn asked_of(&self, standing: &vigia_core::Standing) -> crate::app::Asked {
        match standing {
            vigia_core::Standing::Current => crate::app::Asked::Current,
            other if self.branch_point.as_ref() == Some(other) => crate::app::Asked::BranchPoint,
            other => crate::app::Asked::At(other.clone()),
        }
    }

    /// Move the list's caret, and ask for the next page where it nears the end.
    pub(super) fn move_positions(
        &mut self,
        rows: isize,
        frame: &mut vigia_core::Frame,
        worktree: &Worktree,
    ) {
        self.apply_menu(Action::PositionsMove(rows), frame, worktree);
        if let Some(pager) = self.pager.as_mut() {
            pager.moved();
        }
    }

    /// Put what the pager read into the list, and ask it for what an open list
    /// still lacks. Nothing here reads the repository.
    pub(super) fn refresh_places(
        &mut self,
        frame: &vigia_core::Frame,
        worktree: &Worktree,
        page: usize,
        now: Instant,
    ) {
        let stale = std::mem::take(&mut self.places_stale);
        if !self.app.positions_open()
            && self.pager.as_ref().is_none_or(pager::Pager::rests)
            && !self.app.places().frees(frame.standing())
        {
            return;
        }
        let here = pager::Here {
            standing: frame.standing().clone(),
            // The header's own, so the two cannot disagree about one run, and
            // nothing until every file is counted.
            drawn: self.screen.churn.map(|run| Facts {
                files: self.screen.files,
                added: run.added,
                removed: run.removed,
            }),
            under: pager::Under {
                staged: self.app.staged(),
                hide: self.hide.clone(),
                svg: self.app.draws_pictures(),
            },
            page,
        };
        let pager = started(&mut self.pager, &self.wakes, self.visit, worktree);
        if stale && self.app.positions_open() {
            pager.stale();
        }
        pager.sync(&mut self.app, &here, &mut self.branch_point, now);
    }

    /// Every mark the pointer stands on, so a move that changes none of them
    /// can skip the paint.
    pub(super) fn pointer(&self) -> Pointer {
        (
            self.held,
            self.grabbed,
            self.hovered,
            self.selected,
            self.noting.clone(),
        )
    }
}
