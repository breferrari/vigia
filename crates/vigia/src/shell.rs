//! The pane while it runs: its state, how it starts, and the threads around it.

mod footer;
mod gestures;
mod noting;
mod paint;
mod settings;
mod switch;
mod wake;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Instant, SystemTime};

use ratatui::crossterm::event::{Event, MouseButton, MouseEventKind};
use tachyonfx::EffectManager;
use vigia_core::{Counted, Highlighter, History, Registry, Store, StoreWatch, Worktree};

use self::footer::{Waiting, with_rules};
use self::paint::{MenuRead, Overlays};
use self::switch::{launch_path, open_tree, removed_alert, restore_cwd, there};
use self::wake::{DRAIN_CAP, TreeWakes, current, drain, spawn_input, warmed, writer_wakes};
use crate::app::{App, Voice};
use crate::colour::Depth;
use crate::glyphs::Glyphs;
use crate::input::{
    Action, Grabbed, Held, Hovered, Regions, Selection, action_for, drag_action, hover_after,
    selection_after,
};
use crate::menu::MenuRoute;
use crate::motion::Timed;
use crate::notes::{Alerts, BoxRoute, Ledger, NoteEffects};
use crate::notes_list::{Routed, Wish};
use crate::positions::{PositionsRoute, positions_route};
use crate::quitting::{QuitRoute, quit_route};
use crate::terminal::{Background, Session};
use crate::theme::Theme;
use crate::view::View;
use crate::{
    Failure, commits, config, drift, menu, notes, outbox, pager, pictures, positions, post, probe,
    signal, state, terminal, theme, update, view, worktrees, writer,
};

pub use self::footer::{SCROLL_LINGER, arrival, departure, linger_for};
pub use self::paint::SKIP_CEILING;
pub(crate) use self::wake::Wake;

/// How long the first frame has to reach the terminal before the picture query.
const QUERY_DRAIN: std::time::Duration = std::time::Duration::from_millis(500);

/// The staged count an empty pane shows. Counted again only after a tick, or after a
/// frame that did not show it.
fn elsewhere_of(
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

/// Tell a frame what the shell's view defaults ask it to walk: `staged` decides
/// which comparisons it makes and `hide` which of their answers it keeps.
#[doc(hidden)]
pub fn arm_frame(frame: &mut vigia_core::Frame, config: &crate::Config) {
    frame.measure_rows(crate::render::breadth_of);
    frame.show_staged(config.staged);
    frame.hide(config.hide.clone());
}

/// The pager in `slot`, its threads started the first time it is needed.
fn started<'p>(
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

/// Now, in seconds since the epoch, or zero on a clock set before it: every age then
/// reads as a moment ago, which a reader can see, where a dead pane cannot.
#[doc(hidden)]
#[must_use]
pub fn epoch_now() -> i64 {
    SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        })
}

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

/// Watch the working tree at `path` and draw it until the reader quits.
///
/// # Errors
///
/// The path is not a repository, an input the reader controls does not parse, or the
/// terminal cannot be taken. Every one of them is reported before the takeover, on a
/// terminal the reader can still read.
pub fn run(path: &Path) -> Result<(), Failure> {
    let worktree = Worktree::discover(launch_path(path))?;
    let mut frame = worktree.frame();

    // Same rule one input over: an error painted inside a TUI that then hands
    // the terminal back is an error nobody sees. Spec §11.1.
    // The palette is asked for only when it will be used, so the default costs
    // one query and not eighteen.
    let wanted = theme::wants_colours(|key| std::env::var(key).ok());
    let reply = terminal::ask(terminal::BACKGROUND_WAIT, wanted);
    let colours = terminal::colours_of(&reply);
    let depth = Depth::detect()?;
    let theme = theme::from_env(
        depth,
        |key| std::env::var(key).ok(),
        terminal::background_of(&reply),
        colours.as_ref(),
    )?;

    // Resolved once before the screen is taken, so the frame path never asks the
    // environment anything. An unrecognised value is refused, not defaulted.
    let lookup = |key: &str| std::env::var(key).ok();
    Glyphs::forced(&lookup)?;
    let glyphs = Glyphs::detected(cfg!(windows), &lookup);

    // Only the override is read here, so a value it refuses is reported on a
    // terminal the reader can still read. The query itself waits for the first
    // paint.
    let forced = pictures::forced(&|key: &str| std::env::var(key).ok())?;

    // Here rather than inside `App` for the palette's reason: a config file that
    // does not parse has to be reported on a terminal the reader can still read.
    // Spec §11.2 B6.
    let config = config::from_env(|key| std::env::var(key).ok())?;

    // Resolved beside the read rather than at the first flip: a reader with no home
    // has nowhere to keep settings, and that is a fact about the environment the
    // launch already knows. Spec §11.2 B22.
    let config_path = theme::home_file(config::CONFIG_FILE, &|key| std::env::var(key).ok());

    // Read here for that same reason, so a value it refuses is reported on a
    // terminal the reader can still read. The row says whether to ask.
    update::wanted(|key| std::env::var(key).ok())?;

    // Where the reader's notes live, resolved once with the rest of the
    // environment. `None` with no home to keep them under, which the first click
    // says rather than the launch: a pane with no notes is still a pane.
    let store = state::store_for(worktree.workdir(), |key| std::env::var(key).ok()).transpose()?;

    // Beside it, and read only on Enter: which agent sessions have registered a
    // socket against this worktree. A reader with no hook installed has none,
    // which is the common case and costs a directory read that finds nothing.
    let registry =
        state::registry_for(worktree.workdir(), |key| std::env::var(key).ok()).transpose()?;

    // The view defaults reach the frame before its first walk, not just the
    // shell. `staged` is the only key that decides what the frame *walks* rather
    // than how the rows it already holds are arranged, so it must be honoured here.
    arm_frame(&mut frame, &config);
    // No pane yet to raise an alert in, so the failure carries it.
    if let Err(failed) = frame.advance() {
        let said = with_rules(
            failed.to_string(),
            &worktree.unreadable_rules(),
            worktree.rules_past_cap(),
        );
        return Err(said.into());
    }

    // Inert until something sends, so I1 never sees it. Built here because the
    // handler on it is armed on the next line, before the terminal is taken.
    let (tx, rx) = mpsc::channel();

    // Before the terminal is taken, which is the whole point of it being here.
    let armed = signal::forward(tx.clone());

    let pictured = tx.clone();
    let pictures = pictures::Pictures::unpicked(
        pictures::Inks::of(
            &theme,
            colours.as_ref().map(|colours| colours.background),
            terminal::background_of(&reply) == Some(Background::Light),
        ),
        Box::new(move || {
            let _ = pictured.send(Wake::Pictured);
        }),
    );
    let mut shell = Shell {
        pictures,
        session: Session::enter(writer_wakes(&tx))?,
        app: {
            let mut app = App::configured(&config);
            app.detected_glyphs(glyphs);
            app
        },
        hide: config.hide.clone(),
        config_path,
        file: config::Watched::new(config.clone()),
        config_watch: None,
        others: None,
        drifts: None,
        drift: None,
        menu_read: None,
        sessions_read: outbox::Reads::default(),
        asked_reread: None,
        counter: None,
        pager: None,
        returning: None,
        positions_shown: false,
        pulse_due: std::cell::Cell::new(None),
        config_armed: false,
        untracked_said: None,
        unreadable_said: Vec::new(),
        rules_said: Vec::new(),
        past_cap_said: false,
        more_said: 0,
        config_stale: false,
        hider: None,
        update_asked: false,
        answer: pictures::Answer::default(),
        truecolour: false,
        wakes: tx.clone(),
        // Its 318µs of grammar *loading* lands before first paint, which is
        // where it belongs: I7 gives startup 50ms, so this is well under one
        // percent of it and deferring it would only move it onto the first frame
        // that draws something.
        notice_effects: EffectManager::default(),
        painted: Instant::now(),
        held_since: None,
        highlighter: Highlighter::new(),
        // Empty at startup, so every file in an already-dirty worktree draws cold until
        // something writes to it.
        history: History::new(),
        theme,
        name: short_name(worktree.workdir()),
        root: worktree.workdir().to_string_lossy().into_owned(),
        branch: None,
        elsewhere: Counted::default(),
        branch_point: None,
        screen: View::default(),
        regions: Regions::default(),
        laid: Overlays::default(),
        held: None,
        grabbed: None,
        hovered: None,
        selected: None,
        noting: None,
        follow_owed: false,
        scrolling: None,
        scrolling_until: None,
        waiting: Waiting::default(),
        leaving: None,
        served: Vec::new(),
        served_quotes: Vec::new(),
        written: false,
        warming: None,
        store,
        registry,
        store_watch: None,
        watch_over: false,
        rearmed: false,
        folder_watches: Vec::new(),
        notes_stale: false,
        places_stale: false,
        elsewhere_stale: true,
        recount: false,
        ledger: Ledger::default(),
        note_effects: NoteEffects::default(),
        box_effect: None,
        menu_effect: None,
        alerts: Alerts::default(),
        effects_ran: false,
        visit: 0,
        home: vigia_core::worktree_key(worktree.workdir()),
        carried: Vec::new(),
        watch_stop: None,
        kept: std::collections::HashMap::new(),
        fresh: crate::app::Kept::default(),
    };
    shell.fresh = shell.app.kept();

    // Half-blocks until the picture query has answered, after the first paint.
    let truecolour = depth == Depth::Truecolor;
    shell.truecolour = truecolour;
    shell.app.draw_pictures(truecolour);
    frame.draw_svg(truecolour);

    // The arming from above, reported now that there is somewhere to report it. A
    // signal that arrived before this point is not lost: it waits in the channel
    // and the first `recv` below handles it.
    if let Err(e) = armed {
        shell.app.warn(format!(
            "not catching an external stop, so a kill may not restore the terminal: {e}"
        ));
    }

    // The notes a pane before this one left, so the first frame draws them.
    shell.reload_notes(Instant::now());

    // For a screen with rows on it, so a clean worktree spawns nothing.
    // Starting a monitor on a tree nobody has touched is an ordinary way to
    // start one, and there is no grammar to compile for an empty state.
    if !frame.files().is_empty() {
        shell.warming = Some(
            shell.highlighter.warm_ahead(
                worktree.workdir().to_path_buf(),
                frame
                    .files()
                    .iter()
                    .take(vigia_core::WARM_FILES)
                    .map(|change| change.path.clone())
                    .collect(),
                Some(warmed(&tx)),
            ),
        );
    }

    hand_over(&mut frame, TreeWakes::new(&tx, shell.visit));

    // One call, two frames. `Shell::draw` settles the repaint debt itself, so the
    // opening is one mechanism rather than two statements in a row that a future edit
    // can separate.
    shell.draw(&mut frame, &worktree, Instant::now())?;

    // After the first paint, so a terminal slow to answer delays only the
    // pictures, and before the input thread, which would read the answer as
    // keys. Spec §11.1.
    // Unix asks only a terminal that answered the background query; Windows,
    // which sends no other, always asks. Forced half-blocks need no answer.
    // The query writes the terminal directly, so the first frame has to be out
    // before it starts, or its bytes would land inside the frame's. A terminal
    // that has not read it by then is not asked.
    let ask = forced != Some(ratatui_image::picker::ProtocolType::Halfblocks)
        && (cfg!(windows) || !reply.is_empty())
        && shell.session.writer().drain(QUERY_DRAIN);
    let (mut picker, answer) = terminal::picker(ask);
    shell.answer = answer;
    picker.set_protocol_type(shell.use_protocol(&mut frame));
    shell.pictures.cell_reported(answer.heard, answer.cell);
    shell.pictures.pick(picker);
    shell.app.picture_cell(shell.pictures.device_cell());
    // The window the cell was measured in, which a later resize is scaled from.
    shell.follow_window();
    if ask {
        // On Windows the query drops a resize that came in during it, and it is
        // sent blind there, so it may have printed.
        if cfg!(windows) {
            let _ = shell.session.clear();
        }
        shell.draw(&mut frame, &worktree, Instant::now())?;
    }

    // Armed only now.
    shell.arm_watches(&worktree, &tx, Instant::now(), false);

    // And the config file's, so an edit made outside the pane reaches it.
    shell.watch_config(Instant::now());

    if shell.app.settings().updates {
        shell.ask_update();
    }

    // Demands the opening two frames raised, dispatched before the loop blocks.
    // Without this the screen keeps whatever the two paints managed until the
    // agent's next write, which on a tree nobody is touching is never.
    shell.request_colour(&worktree, &tx);

    // Cloned rather than moved, because the loop below keeps `tx` to hand a sender to
    // each warm it spawns.
    spawn_input(tx.clone());

    // Reused across iterations rather than allocated per wake. A monitor is left
    // open for days and I3 is the invariant that notices, so the one buffer the
    // loop needs is the one buffer it keeps.
    let mut batch = Vec::with_capacity(DRAIN_CAP);

    // Every clock the loop owns is folded in `Shell::patience`.
    let mut leave = visit(&mut shell, &worktree, &mut frame, &tx, &rx, &mut batch)?;
    shell.opening(&leave, &mut frame, &worktree)?;
    let mut here = vigia_core::worktree_key(worktree.workdir());
    drop(frame);
    drop(worktree);
    loop {
        shell.leave_worktree(&here);
        let removed = matches!(leave, Leave::Removed(_));
        let (worktree, to) = match leave {
            Leave::Quit => break,
            Leave::Switch(to) => {
                let to = vigia_core::worktree_key(&to);
                match open_tree(&to) {
                    Ok(found) => (found, to),
                    Err(e) => {
                        shell.cannot_open(&to, &e);
                        (Worktree::discover(&here)?, here.clone())
                    }
                }
            }
            Leave::Removed(home) => {
                shell.kept.remove(&here);
                let (wide, narrow) = removed_alert(&short_name(&here), &short_name(&shell.home));
                shell.app.warn_fitted(wide, narrow);
                (*home, shell.home.clone())
            }
        };
        let mut frame = worktree.frame();
        // A worktree the reader asked for goes back on a failed first walk; home
        // after a removal has nowhere to go back to, so it opens with the alert.
        if let Err(e) = shell.enter_worktree(&worktree, &mut frame, &tx, to != shell.home) {
            if to == here {
                return Err(e.to_string().into());
            }
            shell.cannot_open(&to, &e.to_string());
            leave = Leave::Switch(here.clone());
            continue;
        }
        hand_over(&mut frame, TreeWakes::new(&tx, shell.visit));
        let previous = shell.app.previous().cloned();
        shell
            .app
            .set_previous(worktrees::previous_after(previous, here, &to, removed));
        here = to;
        shell.draw(&mut frame, &worktree, Instant::now())?;
        leave = visit(&mut shell, &worktree, &mut frame, &tx, &rx, &mut batch)?;
        shell.opening(&leave, &mut frame, &worktree)?;
    }

    // A release then `q` copies and leaves, and every arm ending the loop does so before
    // the batch reaches its send. `InputLost` returns, and carries its own.
    shell.settle_send(Instant::now());

    Ok(())
}

/// The pane in one worktree, until the reader quits or opens another.
fn visit<'w>(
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
enum Leave {
    Quit,
    /// The reader opened this worktree from the menu.
    Switch(PathBuf),
    /// The worktree the pane opened from the menu is gone; home, opened.
    Removed(Box<Worktree>),
}

/// The worker `frame` hands files to, which wakes the loop for the
/// visit `wakes` belongs to.
fn hand_over(frame: &mut vigia_core::Frame<'_>, wakes: TreeWakes) {
    let workdir = frame.worktree().workdir().to_path_buf();
    frame.hand_to(view::rediff_in(workdir, move || {
        wakes.send(Wake::Rediffed);
    }));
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

/// The terminal and everything drawn onto it that outlives one frame.
struct Shell {
    /// A changed image's built pictures, and the threads that build them.
    pictures: pictures::Pictures,
    session: Session,
    app: App,
    /// The footer's messages, clipped to the footer.
    notice_effects: EffectManager<String>,
    /// When the previous frame painted. The time since it is what an effect is
    /// told, through `effect_interval`, which may answer none of it.
    painted: Instant,
    /// Since when a frame has been held back for a terminal that is behind.
    held_since: Option<Instant>,
    /// The syntax classes of whatever is on screen, kept between frames.
    highlighter: Highlighter,
    /// What changed recently: the source for the sparkline, the recency gradient
    /// and the pulse.
    history: History,
    theme: Theme,
    /// What the header calls the working tree.
    name: String,
    /// The worktree's absolute path, spelled once for the links' `file://`
    /// targets.
    root: String,
    /// What the header calls the branch, or `None` when there is none to call.
    branch: Option<String>,
    /// The branch point, resolved once and kept as the standing it produces, so
    /// no frame pays a merge-base and the shell needs no `gix` of its own.
    branch_point: Option<vigia_core::Standing>,
    /// What the run this pane is not drawing holds. Both halves, because a pane
    /// whose only work is staged and hidden would otherwise read as a clean tree:
    /// the shown count is zero and the drawn run hid nothing.
    elsewhere: Counted,
    /// The reader's `hide` pattern, kept because two things outside the frame ask
    /// it: the count of the run this pane is not drawing, and the wake's burst.
    hide: Option<vigia_core::Hidden>,
    /// The reader's own config file, where one can be found. `None` with no home,
    /// which is what a refused write says rather than the launch.
    config_path: Option<PathBuf>,
    /// The file as the pane last knew it, and which refusals it has said.
    file: config::Watched,
    /// The watch on the file, armed once its folder exists.
    config_watch: Option<vigia_core::FileWatch>,
    /// The repository's other worktrees, watched once the tree's own watch is armed.
    others: Option<vigia_core::Others>,
    /// The branch against its upstream, counted while the tree's watch lives.
    drifts: Option<drift::Drifts>,
    /// The last of those counts, read once a paint: the header and the worktree
    /// menu both draw it.
    drift: Option<vigia_core::Drift>,
    /// The worktree menu's rows, read from disk when it opens and when the
    /// listing changes.
    menu_read: Option<MenuRead>,
    /// The session reads the open note box was last handed.
    sessions_read: outbox::Reads,
    /// The re-reads done when `W` found nothing listed, until the one it asked
    /// for is done.
    asked_reread: Option<u64>,
    /// Counts each listed commit while the history list is open, and how many
    /// of its counts the list holds.
    counter: Option<(commits::Counter, u64)>,
    /// The history list's reads and `b`'s branch point, started at the first of either.
    pager: Option<pager::Pager>,
    /// The scroll to restore once the branch point it was read from is found.
    returning: Option<view::Position>,
    /// Whether the history list was open on the last paint.
    positions_shown: bool,
    /// When the pulse drawn last changes with nothing written, so the wait lapses to a frame.
    pulse_due: std::cell::Cell<Option<Instant>>,
    /// Whether arming the watch was tried on a folder that exists, so a failure is
    /// not tried again on every save.
    config_armed: bool,
    /// A wake said the file changed, so the next paint reads it first.
    config_stale: bool,
    /// Why untracked files were last left out, as last said.
    untracked_said: Option<String>,
    /// The folders last said to be left out because they could not be entered.
    unreadable_said: Vec<String>,
    /// The ignore and attribute files last said to be unreadable.
    rules_said: Vec<vigia_core::UnreadableRule>,
    /// Whether [`footer::RULES_PAST_CAP`] was the last thing said of them.
    past_cap_said: bool,
    /// How many unnamed unreadable folders the last alert counted.
    more_said: usize,
    /// What tells the tree's watch the `hide` pattern changed, once it is armed.
    hider: Option<vigia_core::Hider>,
    /// Whether the registry has been asked for a newer version since launch.
    update_asked: bool,
    /// What the terminal answered, for a protocol changed in the menu to be found from.
    answer: pictures::Answer,
    /// Whether the terminal draws 24-bit colour.
    truecolour: bool,
    /// Where a wake is sent from outside the loop.
    wakes: mpsc::Sender<Wake>,
    /// The last view collected successfully.
    screen: View,
    /// Where the last painted screen's regions and scrollbars were.
    regions: Regions,
    /// The overlays [`Self::regions`] was laid out for.
    laid: Overlays,
    /// What a mouse button is currently being held down on, if anything.
    held: Option<Held>,
    /// The bar a drag is currently moving, if one is.
    grabbed: Option<Grabbed>,
    /// What the pointer is resting on, when it is on something a click acts on.
    hovered: Option<Hovered>,
    /// The diff rows a drag has selected, in screen rows of the last paint.
    selected: Option<Selection>,
    /// A drag from a gutter under way, which ends by opening the box.
    noting: Option<notes::NoteDrag>,
    /// Whether a write came while [`Self::noting`] held the viewport still.
    follow_owed: bool,
    /// Which way the viewport is currently being moved, and until when.
    scrolling: Option<(Grabbed, isize)>,
    /// When the mark above stops being true.
    scrolling_until: Option<Instant>,
    /// What waits for the line once the message on it has left.
    waiting: Waiting,
    /// When a spent message has finished leaving. It is still drawn until then,
    /// because an outro over a line the hints have already taken back animates
    /// the wrong thing.
    leaving: Option<Instant>,
    /// The demand the last warm was handed, so a demand nothing can serve is
    /// asked for once rather than on every frame.
    served: Vec<String>,
    /// The same for the blocks an answer quoted, whose grammar a path cannot name.
    served_quotes: Vec<vigia_core::Uncompiled>,
    /// Whether the tree has changed since the last warm was spawned.
    written: bool,
    /// The warm this shell last asked for, if any.
    warming: Option<std::thread::JoinHandle<vigia_core::WarmReport>>,
    /// The reader's notes on this worktree, or `None` when the environment names
    /// no directory to keep them in.
    store: Option<Store>,
    /// The agent sessions that have registered a socket against this worktree,
    /// which Enter posts into. `None` alongside `store`, for the same reason.
    registry: Option<Registry>,
    /// The watch over the store, or `None` until something has written there.
    store_watch: Option<StoreWatch>,
    /// Whether the tree's watch ended or never armed, and no other is arming.
    watch_over: bool,
    /// Whether a failed arm was tried again since a watch or a folder last spoke.
    rearmed: bool,
    /// While the pane waits for its worktree's folder or home's: each, watched
    /// from the folder above, or with `true` for what is in it.
    folder_watches: Vec<((PathBuf, bool), vigia_core::FileWatch)>,
    /// A wake said the store changed and no paint has read it back yet.
    notes_stale: bool,
    /// Whether the list's facts are owed a walk: set when the tree moves, the list opens
    /// or the pane does, so the arrows re-measure nothing.
    places_stale: bool,
    /// Whether `elsewhere` needs a new count. Counting reads every tree under `HEAD`.
    elsewhere_stale: bool,
    /// Whether the last count left sides unweighed.
    recount: bool,
    /// What the pane holds of the store between wakes: the notes as listed and
    /// the ones on their way off the screen.
    ledger: Ledger,
    /// The effects running over notes' rows.
    note_effects: NoteEffects,
    /// The effect over the note box's rows while it arrives or leaves.
    box_effect: Option<Timed>,
    /// The flipped state cell's own, over the cells it drew. B22's only motion.
    menu_effect: Option<Timed>,
    /// What the last listing had to say, so the alert is said when that changes
    /// and not on every wake.
    alerts: Alerts,
    /// Whether an effect was drawing at the previous paint, which decides what the
    /// next one is told passed.
    effects_ran: bool,
    /// Which worktree the pane is in, counted from the first: a wake tagged
    /// with another came from a worktree it left.
    visit: u64,
    /// The worktree the pane was launched in, where it goes back to.
    home: PathBuf,
    /// The wakes of a batch still untaken when the pane opened another worktree.
    carried: Vec<Wake>,
    /// Ends the tree watch's thread when the pane leaves the worktree.
    watch_stop: Option<vigia_core::Stop>,
    /// Where the reader stood and read in each worktree the pane left.
    kept: std::collections::HashMap<PathBuf, crate::app::Kept>,
    /// Where a worktree the pane has not been in starts.
    fresh: crate::app::Kept,
}

// On every way out, while the screen is still this pane's: the terminal keeps
// a Kitty image past this process until told.
impl Drop for Shell {
    fn drop(&mut self) {
        self.pictures.retire_all();
        self.write_retired();
        use std::io::Write;
        let _ = self.session.screen().backend_mut().flush();
    }
}

/// The last component of the worktree path, which is what a reader recognises.
fn short_name(workdir: &Path) -> String {
    if let Some(name) = workdir.file_name() {
        return name.to_string_lossy().into_owned();
    }
    if let Ok(resolved) = workdir.canonicalize()
        && let Some(name) = resolved.file_name()
    {
        return name.to_string_lossy().into_owned();
    }
    workdir.display().to_string()
}

#[cfg(test)]
mod tests {
    //! The rules a test can only read, because `Shell` holds a terminal.

    use super::*;
    use crate::motion::NOTICE_LINGER;

    /// The shell's files, as the scans below read them.
    const SHELL: [(&str, &str); 9] = [
        ("lib.rs", include_str!("lib.rs")),
        ("shell.rs", include_str!("shell.rs")),
        ("shell/wake.rs", include_str!("shell/wake.rs")),
        ("shell/footer.rs", include_str!("shell/footer.rs")),
        ("shell/switch.rs", include_str!("shell/switch.rs")),
        ("shell/noting.rs", include_str!("shell/noting.rs")),
        ("shell/settings.rs", include_str!("shell/settings.rs")),
        ("shell/gestures.rs", include_str!("shell/gestures.rs")),
        ("shell/paint.rs", include_str!("shell/paint.rs")),
    ];

    /// What ships of [`SHELL`], as one text.
    fn shipped() -> String {
        SHELL
            .iter()
            .map(|(_, source)| source.split("#[cfg(test)]").next().expect("split"))
            .collect()
    }

    #[test]
    fn shell_files_listed() {
        let modules = include_str!("shell.rs")
            .lines()
            .filter_map(|line| line.strip_prefix("mod ")?.strip_suffix(';'))
            .filter(|module| *module != "tests");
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
        let facts = include_str!("pager.rs")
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

        // Comments stripped, because both names appear in prose in this file and a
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
}
