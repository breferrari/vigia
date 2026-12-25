//! Tests of the shell. Most read its source, because `Shell` holds a terminal.

use std::path::Path;

use vigia_core::Counted;

use super::footer::linger_for;
use super::paint::elsewhere_of;
use super::short_name;
use crate::app::Voice;
use crate::motion::NOTICE_LINGER;

// `visit.rs` comes before `wake.rs`: a scan takes the first `Wake::Tick(`.
const SHELL: [(&str, &str); 9] = [
    ("shell.rs", include_str!("../shell.rs")),
    ("shell/visit.rs", include_str!("visit.rs")),
    ("shell/wake.rs", include_str!("wake.rs")),
    ("shell/footer.rs", include_str!("footer.rs")),
    ("shell/switch.rs", include_str!("switch.rs")),
    ("shell/noting.rs", include_str!("noting.rs")),
    ("shell/settings.rs", include_str!("settings.rs")),
    ("shell/gestures.rs", include_str!("gestures.rs")),
    ("shell/paint.rs", include_str!("paint.rs")),
];

fn shipped() -> String {
    SHELL
        .iter()
        .map(|(_, source)| source.split("#[cfg(test)]").next().expect("split"))
        .collect()
}

#[test]
fn shell_files_listed() {
    let modules: Vec<&str> = include_str!("../shell.rs")
        .lines()
        .filter_map(|line| line.split_once("mod "))
        .filter(|(seen, _)| seen.is_empty() || seen.starts_with("pub"))
        .filter_map(|(_, rest)| rest.strip_suffix(';'))
        .filter(|module| *module != "tests")
        .collect();
    assert!(!modules.is_empty(), "no modules found in shell.rs");
    for module in modules {
        let file = format!("shell/{module}.rs");
        assert!(
            SHELL.iter().any(|(name, _)| *name == file),
            "{file} is not in SHELL, so no scan reads it"
        );
    }
}

#[test]
fn a_relative_worktree_root_still_names_the_folder() {
    // `vigia .` is the invocation the tool is named after, and it headered the
    // screen `.` for a whole phase.
    let here = std::env::current_dir().expect("a current directory");
    let expected = here
        .file_name()
        .expect("the current directory has a name")
        .to_string_lossy()
        .into_owned();

    let drawn = short_name(Path::new("."));
    assert_eq!(drawn, expected);
    // Stated separately rather than left implied by the equality above. A
    // `file_name` is never `"."`, so the two say the same thing today, and
    // this one keeps saying it if the fixture ever changes.
    assert_ne!(drawn, ".", "the header named the path instead of the tree");
}

#[test]
fn an_absolute_worktree_root_still_names_its_last_component() {
    // The other direction, and the one the fix could quietly break: a resolved path
    // must not start reporting a whole path, a drive prefix or a `\\?\`
    // extended-length form.
    let here = std::env::current_dir().expect("a current directory");
    let expected = here
        .file_name()
        .expect("the current directory has a name")
        .to_string_lossy()
        .into_owned();

    assert_eq!(short_name(&here), expected);
}

#[test]
fn a_write_the_agent_makes_arms_no_motion() {
    // Armed per write, it blinks under an agent writing line after line.
    let shipped = shipped();
    let tick = shipped
        .split("Wake::Tick(")
        .nth(1)
        .and_then(|rest| rest.split("Wake::WatchLost(message) =>").next())
        .expect("the tick arm is gone");
    assert!(
        !tick.contains("effect"),
        "the tick arm arms an effect, so every write draws a motion over the diff"
    );
}

/// The names must reach the frame before the walk their tick brings.
#[test]
fn names_before_tick() {
    let shipped = shipped();
    let at = |what: &str| {
        shipped
            .find(what)
            .unwrap_or_else(|| panic!("`{what}` is gone"))
    };
    assert!(
        at("tx.send(Wake::Named(named))") < at("tx.send(Wake::Tick(tick.paths))"),
        "a tick is sent before the names that go with it"
    );
    for told in [
        "Wake::Named(named) => frame.watcher_named(named)",
        "frame.watch_lost()",
    ] {
        at(told);
    }
}

#[test]
fn aside_armed_like_pane() {
    let facts = include_str!("../pager.rs")
        .split("fn facts_at<'w>(")
        .nth(1)
        .and_then(|rest| rest.split("\n}\n").next())
        .expect("facts_at is gone");
    for switch in ["show_staged(", "hide(", "draw_svg("] {
        assert!(
            facts.contains(&format!("held.{switch}")),
            "the aside frame is not armed with {switch}), so its totals disagree with the pane's"
        );
    }
}

#[test]
fn refresh_clears_and_resends() {
    // `Shell` holds a terminal, so the route is read rather than driven.
    let shipped = shipped();
    assert!(
        shipped.contains(
            "if action == Action::Refresh {\n            self.pictures.refresh();\n            if let Err(e) = self.session.clear() {\n                self.app.warn(format!(\"redraw: {e}\"));\n            }"
        ),
        "`Ctrl+L` no longer retires the Kitty pictures and clears the screen"
    );
}

#[test]
fn resize_follows_cell() {
    // `Shell` holds a terminal, so the route is read rather than driven.
    let shipped = shipped();
    for route in [
        "    shell.pictures.pick(picker);\n",
        "    shell.follow_window();\n",
        "if matches!(action, Action::Redraw | Action::Refresh) {\n            self.follow_window();",
        "&& self.pictures.window_sized(window)\n        {\n            self.app.picture_cell(self.pictures.device_cell());",
        "    shell.app.picture_cell(shell.pictures.device_cell());\n",
    ] {
        assert!(
            shipped.contains(route),
            "the cell no longer follows the window: {route}"
        );
    }
}

#[test]
fn the_wash_is_dropped_on_every_route_that_ends_it() {
    // `Shell` is private and holds a terminal, so its rules are read here rather
    // than driven. Each of these was a defect: a span the collect resolved to
    // nothing took `Esc`, and a cleared span left its answer standing behind it.
    let shipped = shipped();
    for rule in [
        "if !self.app.holds_a_selection() {",
        "let (standing, ended) = selection_after(",
        "shell.send_wash(span);",
        "self.app.select(None);",
        // Neither is reachable from a test, and both shipped once.
        "if action == Action::Escape && (self.selected.is_some() || self.noting.is_some()) {",
        "if !matches!(action, Action::Redraw | Action::Refresh) {",
        "if chrome.selected.is_none() {",
        // A note drag holds its line, so the layout does not end it.
        ".and_then(|drag| drag.rows(screen, painted.diff.top));",
        "self.screen.lines_in(span.offsets(self.regions.diff.top))",
    ] {
        assert!(
            shipped.contains(rule),
            "`{rule}` is gone, so a wash outlives something that ends it"
        );
    }
    // And the one route that must not end it. Every other arm that touches state
    // deselects, so the tick arm reads like an omission and would survive being
    // "tidied": an agent's write is what this pane exists to watch, and it may not
    // cancel a selection the reader is still making.
    let tick = shipped
        .split("Wake::Tick(paths) => {")
        .nth(1)
        .and_then(|rest| rest.split("Wake::WatchLost").next())
        .expect("the loop no longer has a tick arm");
    for gone in ["deselect()", "select(None)"] {
        assert!(
            !tick.contains(gone),
            "the tick arm calls `{gone}`, so an agent's write cancels a drag the \
             reader is in the middle of"
        );
    }

    let collect = shipped
        .find(".view(frame,")
        .expect("`paint` no longer collects");
    let retire = shipped
        .find("if !self.app.holds_a_selection() {")
        .expect("checked above");
    assert!(
        collect < retire,
        "the wash is retired before the collect that decides whether it resolved \
         to anything, so it is judged on the frame before this one"
    );
}

/// The rules the standing toggle keeps, read rather than driven.
///
/// `Shell` is private and holds a terminal, so nothing here can press `b`, and
/// a gate reaching `App` alone proves only that `App` does what it is told.
#[test]
fn the_pane_moves_on_the_walk_and_not_on_the_press() {
    let shipped = shipped();
    let body = |name: &str| {
        shipped
            .split(name)
            .nth(1)
            .and_then(|rest| rest.split("\n    }\n").next())
            .unwrap_or_else(|| panic!("`{name}` is gone"))
    };
    let stand = body("fn stand(&mut self");
    for rule in [
        // The move belongs to the walk that succeeded.
        "Ok(()) => {\n                self.app.stood();",
        // A failed one puts the request, the frame and the base back.
        "frame.stand(previous);",
        "self.app.stands(self.asked_of(&previous));",
        "if reaching {\n                    self.branch_point = None;\n                }",
        // A branch with nothing to measure from says so and stays put.
        "self.app.stands(crate::app::Asked::Current);",
        // A `b` taken back waits for nothing, or leaving loses the scroll.
        "pager.forget_point();",
        // Compared against the frame, because a list of the actions goes stale.
        "if &wanted == frame.standing() {",
    ] {
        assert!(
            stand.contains(rule),
            "`{rule}` is gone from `Shell::stand`, so the pane moves on a press \
             that resolved nothing, or keeps a token the body is not drawing"
        );
    }
    // No history read on the loop thread, which no test can see by driving: a
    // menu that reads there draws exactly what a correct one draws.
    let refresh = body("fn refresh_places(");
    assert!(
        refresh.contains("pager.sync("),
        "the open list no longer takes its rows from the pager"
    );
    assert!(
        !refresh.contains("worktree.frame()") && !refresh.contains("advance("),
        "a named row is counted on the loop thread again"
    );
    for read in [
        "head_page(",
        "commits_from(",
        "drop_history(",
        ".branch_point()",
        ".drift(",
        "upstream_id(",
    ] {
        assert!(
            !shipped.contains(read),
            "`{read}` runs on the loop thread, where a slow one freezes the pane"
        );
    }

    // A base that goes away under a pane standing at one brings it home, on the
    // walk that runs with nobody there to notice.
    let failed = body("fn walk_failed(");
    for rule in [
        "comes_home(e, frame.standing())",
        "self.branch_point = None;",
        "frame.stand(vigia_core::Standing::Current);",
        // Coming home is a move like any other, and the row the pane was on
        // names an unrelated file in the run it lands in.
        "Ok(()) => self.app.stood(),",
        // And an open list is measuring from the base that just went away.
        "self.places_stale = true;",
    ] {
        assert!(
            failed.contains(rule),
            "`{rule}` is gone, so a base the object database has lost freezes \
             the pane on its last good picture for the life of the process"
        );
    }
    assert!(
        shipped.matches("shell.walk_failed(frame, &e)").count() == 1
            && shipped.contains("self.walk_failed(frame, &e);"),
        "a walk that fails no longer routes through `walk_failed`, so the tick \
         warns and parks the pane on a base that is gone"
    );

    assert!(
        body("fn marking(").contains("self.selected.is_some()"),
        "the diff changes under a selection once `b`'s answer lands"
    );
    assert!(
        body("fn enter_worktree<'w>(").contains("pager.hold_point(now);"),
        "a worktree left at its branch point flashes the current diff first"
    );
    assert!(
        body("fn leave_worktree(&mut self, here").contains("self.returning.take()"),
        "leaving again before the branch point is found loses the place kept"
    );

    // And it is asked after every action rather than for a named one: a list
    // of the gestures that move the pane is a list that goes stale.
    let apply = shipped
        .split("fn apply(\n")
        .nth(1)
        .expect("`Shell::apply` is gone");
    let apply = apply
        .split("\n    }\n")
        .next()
        .expect("`apply` never closes");
    assert!(
        apply.contains("self.stand(frame, worktree);"),
        "`Shell::apply` no longer asks where the pane should stand, so `b` \
         flips a flag nothing acts on"
    );
    assert!(
        !apply.contains("== Action::ToggleStanding"),
        "`Shell::apply` names the gesture that moves the pane, which is the \
         list `Shell::stand` answers from state to avoid"
    );
}

#[test]
fn the_run_the_pane_is_not_drawing_is_counted_once_per_tick() {
    let one = Counted {
        shown: 1,
        hidden: 0,
    };
    let two = Counted {
        shown: 2,
        hidden: 0,
    };
    let mut stale = true;
    let kept = elsewhere_of(Counted::default(), &mut stale, true, || one);
    assert_eq!(kept, one, "the first paint did not count");
    // A repaint with no tick, as the history ages.
    let kept = elsewhere_of(kept, &mut stale, true, || two);
    assert_eq!(kept, one, "a repaint with no tick counted again");
    stale = true;
    let kept = elsewhere_of(kept, &mut stale, true, || two);
    assert_eq!(kept, two, "a tick did not count again");
    // A frame that hides it, then one that shows it again.
    let kept = elsewhere_of(kept, &mut stale, false, || one);
    assert_eq!(kept, Counted::default());
    let kept = elsewhere_of(kept, &mut stale, true, || one);
    assert_eq!(kept, one, "a frame that emptied kept an old count");

    // The pane counts only through `elsewhere_of`, and the tick marks it stale.
    let shipped = shipped();
    assert_eq!(
        shipped
            .matches("count_framed(vigia_core::Origin::Staged")
            .count(),
        1,
        "the staged count is called outside `elsewhere_of`"
    );
    assert!(
        shipped.contains("&mut self.elsewhere_stale,")
            && shipped.contains("elsewhere_stale: true,"),
        "`paint` no longer counts through the stale flag"
    );
    let tick = shipped
        .split("Wake::Tick(paths) => {")
        .nth(1)
        .and_then(|rest| rest.split("Wake::WatchLost").next())
        .expect("the tick arm is gone");
    assert!(
        tick.contains("shell.elsewhere_stale = true;"),
        "a tick no longer marks the staged count stale"
    );
}

/// The footer says **sent** rather than copied, because OSC 52 has no reply. Both
/// spellings live inside a method that owns a terminal, so they are read here.
#[test]
fn the_footer_says_sent_rather_than_copied() {
    let shipped = shipped();
    for said in ["sent {said} to the clipboard", "could not send {said}: {e}"] {
        assert!(
            shipped.contains(said),
            "`{said}` is gone, so the footer claims something OSC 52 cannot promise"
        );
    }
}

/// A press on a note's left side takes the note back before the wash can see
/// it, and acts on the store rather than on the screen it landed on. Both live
/// inside methods that own a terminal, so they are read here.
#[test]
fn a_press_on_a_notes_side_withdraws_before_the_wash_and_goes_through_the_store() {
    let shipped = shipped();
    let press = shipped
        .find("notes::edge_at(&shell.screen, regions, &event)")
        .expect("the input arm no longer routes a press on a note's left side");
    let wash = shipped
        .find("selection_after(&event, regions, shell.selected)")
        .expect("the input arm no longer opens a wash");
    assert!(
        press < wash,
        "a press on a note's left side also begins a selection, so B20 and B21              share a cell"
    );
    let withdraw = shipped
        .split("fn withdraw_note(&mut self, id: &str, now: Instant) {")
        .nth(1)
        .and_then(|rest| rest.split("\n    }\n").next())
        .expect("`withdraw_note` is gone");
    assert!(
        withdraw.contains("notes::take_back(store, &mut self.ledger, id, now)"),
        "`withdraw_note` no longer goes through the store's own read-back, so a              resolve that landed since the frame is deleted with the note"
    );
    assert!(
        withdraw.contains("Ok(true) => self.reload_notes(now)"),
        "`withdraw_note` no longer reads the store back, so the rows of a note              it took stay drawn"
    );
}

/// A press on a content row's gutter goes to the store before the wash can
/// see it, and the store is read back whatever the write answered. Both live
/// inside methods that own a terminal, so they are read here.
#[test]
fn a_gutter_press_opens_the_box_before_the_wash_and_enter_reads_the_store_back() {
    let shipped = shipped();
    // The mode first, then the gutter press, then the wash: a key while the
    // box is open never reaches the map, and a press that opens the box
    // never begins a selection.
    let mode = shipped
        .find("if shell.app.box_open() {")
        .expect("the input arm no longer asks whether the box owns the keys");
    let press = shipped
        .find("notes::drag_after(&shell.screen, regions, &event, shell.noting.take())")
        .expect("the input arm no longer routes a gutter drag to the box");
    let wash = shipped
        .find("selection_after(&event, regions, shell.selected)")
        .expect("the input arm no longer opens a wash");
    assert!(
        mode < press && press < wash,
        "the input arm consults the box, the gutter press and the wash out of \
         order, so a key reaches the pane through an open box or a press that \
         opens it also begins a selection"
    );
    let commit = shipped
        .split("fn commit_box(&mut self, tx: &Sender<Wake>, now: Instant) {")
        .nth(1)
        .and_then(|rest| rest.split("\n    }\n").next())
        .expect("`commit_box` is gone");
    // The box is taken only once the store has answered, after the arm that
    // reports a refusal returns, so a refused write keeps the reader's words.
    let refused = commit
        .find("Err(e) =>")
        .expect("`commit_box` no longer has a failure arm");
    let taken = commit
        .find("self.app.take_box()")
        .expect("`commit_box` no longer takes the box");
    let read_back = commit
        .find("self.reload_notes(now)")
        .expect("`commit_box` no longer reads the store back");
    let arrived = commit
        .find("Change::Written(id)")
        .expect("`commit_box` no longer arms the rows' arrival");
    assert!(
        refused < taken && taken < read_back && read_back < arrived,
        "`commit_box` takes the box, reads the store back and arms the arrival \
         out of order, so a refused write loses the text or the rows arrive \
         before the collect has them"
    );
    let cancel = shipped
        .split("fn cancel_box(&mut self, now: Instant) {")
        .nth(1)
        .and_then(|rest| rest.split("\n    }\n").next())
        .expect("`cancel_box` is gone");
    assert!(
        cancel.contains("self.app.close_box(now + length(&exit))")
            && cancel.contains("notes::box_exit()"),
        "`cancel_box` no longer stands the rows aside for exactly as long              as the sweep it armed runs"
    );
    // Both refusals sit ahead of the open, and the pane's own is the one no
    // drawn screen can catch: without it a press on a pane too narrow to
    // draw the box still takes every key.
    let open = shipped
        .split("fn open_box(&mut self, span: &notes::NoteDrag, now: Instant) {")
        .nth(1)
        .and_then(|rest| rest.split("\n    }\n").next())
        .expect("`open_box` is gone");
    let opened = open
        .find("self.app.open_box(")
        .expect("`open_box` no longer opens one");
    assert!(
        open.contains("self.app.box_over(&anchor)"),
        "`open_box` no longer asks the box still leaving which note it holds, \
         so a press inside its exit opens an empty one and Enter writes a \
         second note on a line that already has one"
    );
    for refusal in ["self.store.is_none()", "!notes::has_room(self.regions)"] {
        let at = open
            .find(refusal)
            .unwrap_or_else(|| panic!("`open_box` no longer refuses on {refusal}"));
        assert!(
            at < opened,
            "`open_box` opens the box before it asks {refusal}, so the reader \
             is put in a mode the pane cannot show them"
        );
    }
}

/// An announcement outlasts a receipt, and the one place a notice is armed
/// reads the table rather than the receipt's constant. The minute itself is
/// `tests/update.rs`'s to hold.
#[test]
fn an_announcement_outlasts_a_receipt_and_show_reads_the_table() {
    assert!(linger_for(Voice::Arrived) > linger_for(Voice::Said));
    assert_eq!(linger_for(Voice::Alert), NOTICE_LINGER);

    let shipped = shipped();
    let waiting = shipped
        .split("impl Waiting {")
        .nth(1)
        .and_then(|rest| rest.split("\n}\n").next())
        .expect("`Waiting` is gone");
    for asked in ["linger_for(voice)", "linger_for(Voice::Alert)"] {
        assert!(
            waiting.contains(asked),
            "`Waiting` no longer asks `{asked}`, so a message is shown for \
             another voice's time"
        );
    }
}

/// Two properties of `run` that no test can execute, because `run` owns a
/// terminal, and that are load bearing enough to gate by reading the source.
#[test]
fn the_signal_arming_covers_the_takeover_and_the_wake_ends_the_loop() {
    // Only what ships, so the strings below cannot match this test itself.
    let shipped = shipped();
    assert!(
        shipped.len() > 200,
        "the shell was not read, so scanning it proves nothing"
    );

    // Comments stripped, because both names appear in prose in the shell and a
    // check that reads prose is a check on prose.
    let code: String = shipped
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");

    // Order. The handler has to be armed before the first step of the takeover, not
    // after the fourth: a signal arriving mid-takeover is otherwise still an
    // uncaught kill.
    let arming = code
        .find("signal::forward(")
        .expect("`run` no longer arms the signal handler at all");
    let takeover = code
        .find("Session::enter(")
        .expect("`run` no longer takes the terminal");
    assert!(
        arming < takeover,
        "the signal handler is armed after the terminal is taken, so a signal \
         arriving during the takeover is uncaught"
    );

    // Every input a reader can get wrong is read before the takeover too, and the
    // same scan is what says so.
    for reader in [
        "Worktree::discover(",
        "frame.advance()",
        "theme::from_env(",
        "Glyphs::forced(",
        "config::from_env(",
        "update::wanted(",
    ] {
        let at = code
            .find(reader)
            .unwrap_or_else(|| panic!("`run` no longer calls {reader}"));
        assert!(
            at < takeover,
            "{reader} is read after the terminal is taken, so an error in it \
             is painted inside a screen that is about to be handed back"
        );
    }

    // Form. `signal`'s escalation latches after one ask: the second goes to the
    // default disposition and kills the process. That is only safe because this arm
    // leaves the loop unconditionally, so one ask is always enough.
    assert!(
        code.contains("Wake::Signalled => break 'awake"),
        "the signalled wake no longer unconditionally leaves the loop, which is \
         what makes `signal`'s one-way escalation latch safe"
    );

    // Order, again, and this one fixes the state and not the screen when it is
    // wrong.
    let layout = code
        .find("render::regions(area, &chrome, screen)")
        .expect("`draw` no longer computes the layout it is about to paint");
    let paint = code
        .find("render(f.buffer_mut()")
        .expect("`draw` no longer paints");
    // Either outside the window is drawn against stale geometry.
    for mark in ["chrome.hovered", "chrome.selected", "chrome.noting"] {
        let retire = code
            .find(&format!("{mark} = "))
            .unwrap_or_else(|| panic!("`draw` no longer retires {mark}"));
        assert!(
            layout < retire && retire < paint,
            "{mark} is retired outside the window between the layout and the \
             paint, so a relayout draws a mark against geometry it was never \
             resolved against and nothing repaints to correct it"
        );
    }

    // Every frame rolls the window before it paints, and `Shell::draw` is where
    // every frame passes.
    let drawer = &code[code.find("fn draw(").expect("`Shell::draw` is gone")..];
    let signature = &drawer[..drawer
        .find("-> Result<(), Failure>")
        .expect("`Shell::draw` no longer returns a `Result`")];
    assert!(
        signature.contains("now: Instant"),
        "`Shell::draw` no longer takes the turn's instant, so it is back to \
         rolling on a clock of its own"
    );

    // And every caller inside the loop hands it the turn's own instant, which the
    // two checks above cannot see.
    let turns = &code[code.find("'awake: loop {").expect("the loop is gone")..];
    let calls: Vec<&str> = turns
        .match_indices("shell.draw(")
        .map(|(at, _)| {
            let rest = &turns[at..];
            &rest[..rest.find(')').map_or(rest.len(), |end| end + 1)]
        })
        .collect();
    assert_eq!(calls.len(), 2, "the loop no longer has its two paints");
    for call in calls {
        assert!(
            call.contains("began") && !call.contains("Instant::now()"),
            "a draw inside the loop reads a clock of its own rather than the \
             turn's, so a sample boundary landing between a tick and its \
             paint erases the pulse of the burst that caused the frame"
        );
    }

    // The burst is narrowed to what the pane is having before anything reads
    // it. The store is fed from here and never from the walk, so the walk's
    // own filter cannot reach it and a `hide` pattern would otherwise leave a
    // path in the history with no row to draw it on.
    let tick = &turns[turns
        .find("Wake::Tick(paths) => {")
        .expect("the loop no longer has a tick arm")..];
    let narrowed = tick
        .find("shown(paths, ")
        .expect("the tick no longer narrows its burst to what the pane shows");
    for reader in [".add_unique_effect(", ".record_sized(sized("] {
        let reads = tick
            .find(reader)
            .unwrap_or_else(|| panic!("the tick no longer calls {reader}"));
        assert!(
            narrowed < reads,
            "the tick reads its burst at {reader} before narrowing it, so a \
             hidden path arrives as a mark on a row nothing drew and as a \
             sample against one of I10's 256 tracked paths"
        );
    }

    let recorded = &turns[turns
        .find(".record_sized(sized(")
        .expect("the tick no longer records its burst")..];
    let recorded = &recorded[..recorded
        .find(';')
        .expect("the tick's record is not a statement")];
    assert!(
        recorded.contains("began") && !recorded.contains("Instant::now()"),
        "a tick timestamps its burst on a clock of its own, so it and the \
         paint that draws it can straddle a sample boundary and the burst \
         loses its pulse on the one frame it caused"
    );
    let rolled = drawer.find("self.history.record_sized([], ").expect(
        "`Shell::draw` no longer rolls the window, so a frame can draw one that stopped moving",
    );
    let painted = drawer
        .find("self.paint(frame, worktree")
        .expect("`Shell::draw` no longer paints");
    assert!(
        rolled < painted,
        "the draw paints before it rolls the window, so a frame shows the \
         picture it was woken to change and the next one corrects it a beat \
         late"
    );

    // And it rolls on the caller's clock, not its own.
    assert!(
        drawer[..painted].contains("self.history.record_sized([], now)"),
        "`Shell::draw` rolls on a clock of its own rather than the turn's, so \
         a sample boundary falling between a tick and its paint erases the \
         pulse of the burst that caused the frame"
    );

    // The timeout arm walks status only through the frame's own settle check: a
    // walk on the ageing path is the difference spec §11.1 prices on.
    let arm = &code[code
        .find("let Some(wake) = wake else {")
        .expect("the loop no longer has a timeout arm")..];
    let arm = &arm[..arm
        .find("continue;")
        .expect("the timeout arm no longer continues")];
    assert!(
        !arm.contains("frame.advance("),
        "the timeout arm walks status on every timeout, so an ageing wake now \
         costs a tick and the measurement I1's amendment was granted on no \
         longer holds"
    );

    // And it reads a config file caught mid-save back, or that deadline stays
    // in the past and the loop spins on a zero timeout.
    assert!(
        arm.contains("shell.settle_config("),
        "the timeout arm never reads the config file back, so a re-read that \
         falls due on a quiet pane spins the loop"
    );

    // The arm draws, and that is a liveness gate rather than a tidiness one.
    let drew = arm.find("shell.draw(").expect(
        "the timeout arm no longer draws, so the ageing deadline never \
         advances and the loop spins on a zero timeout",
    );

    // And the frame it draws is one the bar counts. Without this, deleting
    // the call leaves the whole suite green, because a frame time nobody
    // asserts on is invisible to every test in the repo.
    let timed = arm.find("record_frame(").expect(
        "a timeout frame is not recorded, so the readout spec §5.1 \
         defines as the whole turn of the loop silently omits what is now the \
         most common frame on a quiet tree",
    );
    // Position, not presence.
    assert!(
        drew < timed,
        "the timeout arm records its frame time before it paints, so the \
         number the bar draws for the most common frame on a quiet tree \
         excludes the paint that frame exists to do"
    );

    // The idle receive is untimed, and that is I1's budget as a structure rather
    // than as an observation.
    let untimed = code
        .find("None => match rx.recv()")
        .expect("the loop no longer has an untimed receive for the idle case");
    let timed = code
        .find("rx.recv_timeout(")
        .expect("the loop no longer has a bounded receive for a held step");
    assert!(
        untimed < timed,
        "the loop reaches `recv_timeout` before it has decided whether \
         anything is held, so an idle monitor is being given a deadline"
    );
    // One function answers for every clock. A deadline asked separately would
    // be another chance to leave one armed on an idle monitor, and the gate
    // above can only see the branch, not what fed it.
    let asked = code.find("input::patience(").expect(
        "`Shell::patience` is gone, so nothing decides *is there a timer at all* in one place",
    );
    // Bounded on `patience`'s closing brace rather than a byte count, so the
    // scan cannot reach a clock named by the next function.
    let sources = &code[asked..];
    let sources = &sources[..sources
        .find("\n    }\n")
        .expect("`Shell::patience` never closes")];
    for clock in [
        "held: self.held",
        "linger: self.scrolling_until",
        "notice: self.leaving.or_else(|| self.app.flash_until())",
        "ageing: self.history.ages_in",
        "settling: frame.settles_in(",
        "arriving: self.effects_running()",
        "departing: self.ledger.ends_in()",
        "closing: self.app.box_ends_in()",
    ] {
        assert!(
            sources.contains(clock),
            "`{clock}` is no longer among the deadlines `patience` is given, so \
             that clock is either armed somewhere else or has stopped: {sources}"
        );
    }
    // And every manager is inside the one predicate the clock above asks,
    // since a manager dropped from it is an effect the loop stops offering
    // frames to and no gate over a drawn screen can see that.
    let running = code
        .split("fn effects_running(&self) -> bool {")
        .nth(1)
        .and_then(|rest| rest.split("\n    }\n").next())
        .expect("`Shell::effects_running` is gone");
    // Read off `Shell`'s own fields rather than listed here: a list goes stale
    // the moment a fifth effect lands, and the gate then passes over exactly
    // the manager nobody thought to add to it.
    let fields = code
        .split("struct Shell {")
        .nth(1)
        .and_then(|rest| rest.split("\n}\n").next())
        .expect("`Shell` is gone");
    let managers: Vec<&str> = fields
        .lines()
        .filter_map(|line| line.trim().strip_suffix(','))
        .filter_map(|line| line.split_once(':'))
        .map(|(name, _)| name)
        .filter(|name| name.ends_with("effect") || name.ends_with("effects"))
        .collect();
    assert!(
        managers.len() >= 4,
        "`Shell` declares {} effect fields, so this gate is reading its shape \
         wrongly rather than its fields: {managers:?}",
        managers.len()
    );
    for manager in managers {
        assert!(
            running.contains(&format!("self.{manager}")),
            "`{manager}` is no longer one of the effects `effects_running` \
             answers for, so the loop stops offering it frames: {running}"
        );
    }
    // Each path to a paint settles the footer on the way: an announcement
    // never taken is one this run never says.
    let paints: Vec<usize> = code
        .match_indices("shell.draw(frame, worktree, began)?")
        .map(|(at, _)| at)
        .collect();
    assert_eq!(
        paints.len(),
        2,
        "the loop no longer has exactly two paints, so this gate is checking a shape that moved"
    );
    let mut previous = 0;
    for paint in paints {
        let settled = code[previous..paint]
            .rfind("shell.settle_footer(began)")
            .map(|at| previous + at)
            .expect("a paint with no `settle_footer` before it in the same arm");
        assert!(settled < paint);
        let walked = code[previous..paint]
            .rfind("shell.settle_heights(frame)")
            .map(|at| previous + at)
            .expect(
                "a paint with no `settle_heights` before it in the same arm, so a \
                 settled height on that path waits for the next event",
            );
        assert!(walked < paint);
        let paired = code[previous..paint]
            .rfind("shell.settle_pairs(frame)")
            .map(|at| previous + at)
            .expect(
                "a paint with no `settle_pairs` before it in the same arm, so a \
                 rename the worker scored waits for the next event",
            );
        assert!(paired < paint);
        let noted = code[previous..paint]
            .rfind("shell.settle_notes(began)")
            .map(|at| previous + at)
            .expect(
                "a paint with no `settle_notes` before it in the same arm, so a \
                 departure that ended on that path keeps its rows until the next \
                 event",
            );
        assert!(noted < paint);
        previous = paint;
    }

    assert!(
        code.contains("match shell.patience(frame, Instant::now())"),
        "the loop no longer decides how long to wait through `Held::wait`, so \
         the one function that can answer *is there a timer at all* is not the \
         one being asked"
    );
}

/// Spec §11.2 B21 ruling 6: Enter writes the store first either way, so
/// a note no socket takes is still the reader's.
///
/// The order is inside a private method, which the suite cannot drive, so it
/// is held by reading the source the way the loop's own ordering is below.
#[test]
fn the_note_reaches_the_store_before_it_reaches_a_socket() {
    let shipped = shipped();
    let tail = shipped
        .split_once("fn commit_box(")
        .expect("the shell no longer has `commit_box`")
        .1;
    // Bounded at the closing brace, or a call moved out of `commit_box` into
    // anything defined below it would still be found and still read as in
    // order.
    let body = tail
        .split_once("\n    }\n")
        .expect("`commit_box` never closes")
        .0;

    let wrote = body
        .find("notes::commit(&store, open)")
        .expect("`commit_box` no longer writes the store");
    let posted = body
        .find("self.post_notes(")
        .expect("`commit_box` no longer posts the note");
    assert!(
        wrote < posted,
        "`commit_box` posts before it writes, so a socket could take a note \
         the store then refuses"
    );
}

#[test]
fn picture_query_after_paint() {
    let shipped = shipped();
    let code: String = shipped
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    let first_paint = code
        .find("shell.draw(&mut frame, &worktree, Instant::now())?")
        .expect("`run` no longer paints before the loop");
    let query = code
        .find("terminal::picker(")
        .expect("`run` no longer asks for the picture protocol");
    let input = code
        .find("spawn_input(tx.clone())")
        .expect("`run` no longer spawns the input thread");
    assert!(
        first_paint < query && query < input,
        "the picture query runs before the first paint, which it would delay, \
         or after the input thread, which would read its answer as keys"
    );
    assert_eq!(
        code.matches("terminal::picker(").count(),
        1,
        "the picture query is asked more than once"
    );
}

/// The store is an event source beside the tree's: its watch is armed once
/// the first frame is up, its wake marks the store stale rather than reading
/// it, and the read happens where every path to a paint passes.
#[test]
fn the_store_watch_is_armed_after_the_first_paint_and_its_wake_is_read_before_the_paint() {
    let shipped = shipped();
    let code: String = shipped
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");

    let first_paint = code
        .find("shell.draw(&mut frame, &worktree, Instant::now())?")
        .expect("`run` no longer paints before the loop");
    let armed = code
        .find("shell.arm_watches(&worktree, &tx, Instant::now(), false)")
        .expect("`run` no longer arms the store watch");
    let input = code
        .find("spawn_input(tx.clone())")
        .expect("`run` no longer spawns the input thread");
    assert!(
        first_paint < armed && armed < input,
        "the store watch is armed before the first paint or after input is \
         live, so either a wake precedes the screen it redraws or a write \
         between the two is missed"
    );

    let arm = code
        .find("Wake::Notes => shell.notes_stale = true")
        .expect("the loop no longer marks the store stale on its wake");
    let paints: Vec<usize> = code
        .match_indices("shell.draw(frame, worktree, began)?")
        .map(|(at, _)| at)
        .collect();
    assert!(
        paints.iter().any(|paint| arm < *paint),
        "the wake's arm sits after the batch's paint, so the listing it marks \
         stale is read one frame late"
    );

    // The menu writes the file and a key does not. `Shell` is private and no test
    // can build one, so this is the join read rather than driven. A write in
    // `Shell::apply` would reach every key, and one missing from `flip_menu` would
    // leave every gate over the writer green with nothing saved.
    let applies = code
        .find("fn apply(\n        &mut self,\n        action: Action,")
        .expect("`Shell::apply` is gone");
    let body = &code[applies..];
    let body = &body[..body.find("\n    }\n").expect("`Shell::apply` never closes")];
    assert!(
        !body.contains("self.save("),
        "a key press writes the reader's file: {body}"
    );
    let flip = code
        .find("fn flip_menu(")
        .expect("`Shell::flip_menu` is gone");
    let body = &code[flip..];
    let body = &body[..body.find("\n    }\n").expect("`flip_menu` never closes")];
    // After the change rather than before it, or the file keeps what the reader left.
    let (applied, wrote) = (
        body.find("self.apply_menu(action, frame, worktree);")
            .expect("`flip_menu` no longer applies"),
        body.find("self.save(&wanted, append);")
            .expect("a change in the menu no longer writes the file"),
    );
    assert!(applied < wrote, "the write runs before the change: {body}");
    // The menu arms its receipt for a press that moved something and no other: the
    // rule and the air around it are rows a pointer can land on.
    assert!(
        body.contains("if after == before {"),
        "the menu arms a receipt over a cell no press changed: {body}"
    );

    let settle = code
        .find("fn settle_notes(&mut self, now: Instant)")
        .expect("`Shell::settle_notes` is gone");
    let body = &code[settle..];
    let body = &body[..body.find("\n    }\n").expect("`settle_notes` never closes")];
    for step in [
        "if std::mem::take(&mut self.notes_stale) {",
        "self.reload_notes(now)",
        "self.ledger.settle(now)",
        // Whole to the `collect`, so an adapter dropping ids on the way is a
        // red rather than a sweep nothing on screen ever runs.
        "settled.sweeping.into_iter().map(Change::Swept).collect(),",
        "self.note_effects.settle(now)",
        "self.app.settle_box(now)",
        "self.box_effect.take_if(|armed| armed.spent(now))",
        "self.menu_effect.take_if(|armed| armed.spent(now))",
        "if self.app.box_open() && !notes::has_room(self.regions) {",
    ] {
        assert!(
            body.contains(step),
            "`settle_notes` no longer runs `{step}`, so one of a stale store, a \
             beat that has run, an ended departure, a spent effect and the box's \
             own end outlives the frame that should have settled it"
        );
    }

    // The list above is presence and says nothing about order, which is right
    // for steps that do not depend on each other. These two do: the settle is
    // what names the beats that have run, so arming ahead of it arms nothing
    // and the sweep waits a frame that never comes.
    let ran = body.find("self.ledger.settle(now)").expect("checked above");
    let armed = body
        .find("settled.sweeping.into_iter()")
        .expect("checked above");
    assert!(
        ran < armed,
        "`settle_notes` arms the sweep before the settle that names it"
    );

    // And the paint asks the interval rule with what the previous paint
    // recorded, and records for the next one after the effects have drawn.
    let paint = code.find("fn paint(").expect("`Shell::paint` is gone");
    let paint = &code[paint..];
    let paint = &paint[..paint.find("\n    }\n").expect("`paint` never closes")];
    // What the walks could not afford to pair goes to the worker after the
    // view is attached, on every paint.
    let attached = paint
        .rfind(".attach(&mut self.screen.rows, &self.screen.near, frame)")
        .expect("`paint` no longer attaches pictures");
    let sent = paint
        .find("self.pictures.score_pairs(frame)")
        .expect("`paint` no longer sends the unscored pairs to be scored");
    assert!(
        attached < sent,
        "`paint` sends pairs before the view is attached"
    );
    let asked = paint
        .find("effect_interval(\n            self.effects_ran,")
        .expect("`paint` no longer asks `effect_interval` with the previous paint's answer");
    let drawn = paint
        .find("process_effects(")
        .expect("`paint` no longer processes effects");
    let recorded = paint
        .find("self.effects_ran = self.effects_running()")
        .expect("`paint` no longer records whether an effect drew");
    assert!(
        asked < drawn && drawn < recorded,
        "the interval is asked or recorded on the wrong side of the draw, so an \
         effect armed after a quiet spell is told the whole of it"
    );
}

/// Structural, because the loop cannot be driven: a batch that asked for
/// nothing and moved no mark skips the paint unless a deadline is due.
#[test]
fn idle_motion_paints_nothing() {
    let shipped = shipped();
    let code: String = shipped
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    let turns = &code[code.find("'awake: loop {").expect("the loop is gone")..];

    let drained = turns
        .find("while let Some(wake) = wakes.next()")
        .expect("the batch is no longer drained");
    let quiet = turns[drained..]
        .find("action_for(&event, regions) else {")
        .map(|at| drained + at)
        .expect("the no-action arm is gone");
    let arm = &turns[quiet..quiet + turns[quiet..].find("continue;").expect("no continue")];
    assert!(
        arm.contains("shell.pointer() == pointer") && arm.contains("touched = false"),
        "an event that asked for nothing no longer checks the pointer's marks, so \
         pointer motion paints a frame again:\n{arm}"
    );

    let guard = turns[quiet..]
        .find("if !touched && shell.patience(")
        .map(|at| quiet + at)
        .expect("the paint is no longer behind the batch's flag");
    let paint = turns[quiet..]
        .find("shell.draw(")
        .map(|at| quiet + at)
        .expect("the batch no longer paints");
    assert!(
        guard < paint,
        "the batch paints before it asks whether anything happened"
    );
    // A repeat step applied before the drain counts as work.
    assert!(
        turns.contains("let mut touched = repeat.is_some();"),
        "a repeat step no longer marks its batch, so motion can swallow its paint"
    );
}

/// Structural, because the loop cannot be driven: every input event is judged
/// against regions laid out for the overlays up now, not the last paint's.
#[test]
fn input_reads_fresh_regions() {
    let shipped = shipped();
    let code: String = shipped
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    let arm = &code[code.find("Wake::Input(event) => {").expect("no input arm")..];
    let relaid = arm
        .find("shell.relayout(frame)?;")
        .expect("the arm no longer relays out");
    let read = arm
        .find("shell.regions()")
        .expect("the arm no longer reads regions");
    assert!(
        relaid < read,
        "an input event reads the regions before they are laid out for the overlays up"
    );

    let drawer = &code[code.find("fn draw(").expect("`Shell::draw` is gone")..];
    assert!(
        drawer.contains("self.laid = self.overlays();"),
        "the paint no longer records what it laid out, so every event relays out"
    );
}
