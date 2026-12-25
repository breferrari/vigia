//! The pane while it runs: its state, how it starts, and the threads around it.

mod footer;
mod gestures;
mod noting;
mod paint;
mod settings;
mod switch;
mod visit;
mod wake;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::time::{Instant, SystemTime};

use tachyonfx::EffectManager;
use vigia_core::{Counted, Highlighter, History, Registry, Store, StoreWatch, Worktree};

use self::footer::{Waiting, with_rules};
use self::paint::{MenuRead, Overlays};
use self::switch::{launch_path, open_tree, removed_alert};
use self::visit::{Leave, visit};
use self::wake::{DRAIN_CAP, TreeWakes, spawn_input, warmed, writer_wakes};
use crate::app::App;
use crate::colour::Depth;
use crate::glyphs::Glyphs;
use crate::input::{Grabbed, Held, Hovered, Regions, Selection};
use crate::motion::Timed;
use crate::notes::{Alerts, Ledger, NoteEffects};
use crate::terminal::{Background, Session};
use crate::theme::Theme;
use crate::view::View;
use crate::{
    Failure, commits, config, drift, notes, outbox, pager, pictures, signal, state, terminal,
    theme, update, view, worktrees,
};

pub use self::footer::{SCROLL_LINGER, arrival, departure, linger_for};
pub use self::paint::SKIP_CEILING;
pub use self::visit::{arrival_line, comes_home, worth_warming};
pub(crate) use self::wake::Wake;

/// How long the first frame has to reach the terminal before the picture query.
const QUERY_DRAIN: std::time::Duration = std::time::Duration::from_millis(500);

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
mod tests;
