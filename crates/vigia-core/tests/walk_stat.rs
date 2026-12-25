//! Heights kept on the status walk's own `stat`, which on Windows comes from a
//! folder listing with no change time.

mod support;

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::sync::mpsc;
use std::time::{Duration, SystemTime};

use support::{Scratch, delta, settle_spans};
use vigia_core::{Frame, FrameStats, Named, WatchOptions, Watcher, Worktree};

const FILES: usize = 4;
/// Enough that a file's turn does not come again within a test.
const MANY: usize = 200;
/// The files an undated tick looks at in turn.
const ROUND: u64 = 16;
const FIRST: &str = "src/f0.txt";

fn path(file: usize) -> String {
    format!("src/f{file}.txt")
}

/// Eight lines, those in `edited` changed without changing the length.
fn text(edited: std::ops::Range<usize>) -> String {
    (0..8)
        .map(|n| format!("{} {n}\n", if edited.contains(&n) { "new" } else { "old" }))
        .collect()
}

/// As long as [`text`], with one line fewer.
fn joined() -> String {
    text(0..1).replacen('\n', " ", 1)
}

/// `files` committed files, each with its first line edited.
fn fixture(name: &str, files: usize) -> Scratch {
    let scratch = Scratch::new(name);
    for file in 0..files {
        scratch.write(&path(file), text(0..0));
    }
    scratch.commit_all("base");
    for file in 0..files {
        scratch.write(&path(file), text(0..1));
    }
    scratch
}

fn new_fixture(name: &str, files: usize) -> Scratch {
    let scratch = Scratch::new(name);
    scratch.write("base.txt", text(0..0));
    scratch.commit_all("base");
    for file in 0..files {
        scratch.write(&path(file), text(0..0));
    }
    scratch
}

/// Changed lines over the whole diff.
fn rows(frame: &mut Frame) -> usize {
    frame
        .height(|_, span| (span.added + span.removed) as usize)
        .expect("height")
}

/// The same from a frame that remembers nothing.
fn truth(worktree: &Worktree) -> usize {
    let mut cold = worktree.frame();
    cold.advance().expect("advance");
    rows(&mut cold)
}

/// A tick in which the watcher named `named`: its rows and what it cost.
fn tick(frame: &mut Frame, named: Named) -> (usize, FrameStats) {
    let before = frame.stats();
    frame.watcher_named(named);
    frame.advance().expect("advance");
    let rows = rows(frame);
    (rows, delta(before, frame.stats()))
}

/// A frame whose heights are proved and whose watcher has been heard from.
fn primed(worktree: &Worktree, undated: bool) -> Frame<'_> {
    let mut frame = worktree.frame();
    if undated {
        frame.undate_walk();
    }
    settle_spans(&mut frame);
    tick(&mut frame, Named::default());
    frame
}

fn mtime(scratch: &Scratch, file: &str) -> SystemTime {
    std::fs::metadata(scratch.path_of(file))
        .and_then(|meta| meta.modified())
        .expect("mtime")
}

/// An idle tick proves every height with no `stat` of the frame's own. Where the
/// walk has no change time it takes sixteen, and with no watcher all of them.
#[test]
fn idle_tick_stats() {
    let scratch = fixture("walk-stat-idle", MANY);
    let worktree = scratch.worktree();
    for undated in [false, true] {
        let mut frame = primed(&worktree, undated);
        let own = undated || cfg!(windows);
        let before = rows(&mut frame);
        let (after, cost) = tick(&mut frame, Named::default());
        assert_eq!(after, before);
        assert_eq!(
            (cost.probes, cost.measured),
            (if own { ROUND } else { 0 }, 0),
            "an idle tick (undated: {undated})"
        );
        frame.watch_lost();
        for _ in 0..2 {
            let before = frame.stats();
            frame.advance().expect("advance");
            rows(&mut frame);
            assert_eq!(
                delta(before, frame.stats()).probes,
                if own { MANY as u64 } else { 0 },
                "with no watcher (undated: {undated})"
            );
        }
    }
}

/// The watcher naming one file costs one `stat`, once.
#[test]
fn named_file_stats_once() {
    let scratch = fixture("walk-stat-named", MANY);
    let worktree = scratch.worktree();
    let mut frame = primed(&worktree, true);
    let (_, cost) = tick(&mut frame, Named::of(&[FIRST]));
    assert_eq!((cost.probes, cost.measured), (ROUND + 1, 0));
    let (_, cost) = tick(&mut frame, Named::default());
    assert_eq!(cost.probes, ROUND, "a file asked once is asked again");

    // A walk nobody measured after does not spend the name.
    frame.watcher_named(Named::of(&[FIRST]));
    frame.advance().expect("advance");
    let (_, cost) = tick(&mut frame, Named::default());
    assert_eq!(
        cost.probes,
        2 * ROUND + 1,
        "a name was lost with the walk that took it"
    );

    // Nor does a walk that fails.
    let index = std::fs::read(scratch.path_of(".git/index")).expect("read");
    let at = mtime(&scratch, ".git/index");
    frame.watcher_named(Named::of(&[FIRST]));
    scratch.corrupt_index();
    assert!(frame.advance().is_err(), "a corrupt index did not fail");
    // With its time, which is how git tells an edit made in the commit's second.
    scratch.write_at(".git/index", index, at);
    let (_, cost) = tick(&mut frame, Named::default());
    assert_eq!(cost.probes, ROUND + 1, "a name was lost with a failed walk");
}

/// The first walk after a watcher is heard from asks every file, since a write
/// before the watch was armed was never named.
#[test]
fn first_named_asks_all() {
    let scratch = fixture("walk-stat-first", MANY);
    let worktree = scratch.worktree();
    let mut frame = worktree.frame();
    frame.undate_walk();
    settle_spans(&mut frame);
    let (_, cost) = tick(&mut frame, Named::default());
    assert_eq!(cost.probes, MANY as u64);
}

/// Apply `edit` to the first file of a proved frame, tick once with what
/// `names` gives and once with nothing, then settle. The edit has to be found.
fn finds(name: &str, names: &[&str], edit: impl Fn(&Scratch)) {
    for undated in [false, true] {
        let scratch = fixture(name, MANY);
        let worktree = scratch.worktree();
        let mut frame = primed(&worktree, undated);
        let before = rows(&mut frame);
        edit(&scratch);
        let (inside, cost) = tick(&mut frame, Named::of(names));
        assert_eq!((inside, cost.deferred), (before, 1), "undated: {undated}");
        // Named once and still waiting, so the walk may not confirm it now.
        let (_, cost) = tick(&mut frame, Named::default());
        assert_eq!(cost.deferred, 1, "a waiting file was taken as unmoved");
        scratch.wait_settled();
        let (after, cost) = tick(&mut frame, Named::default());
        assert_eq!(cost.measured, 1, "undated: {undated}");
        assert_eq!(after, truth(&worktree), "undated: {undated}");
        assert_ne!(after, before, "the edit moved no row, so nothing is proved");
    }
}

/// A same-length edit that puts the modification time back. The change time
/// shows it, and where the walk has none, the watcher's name does.
#[test]
fn restored_mtime_named() {
    finds("walk-stat-restored", &[FIRST], |scratch| {
        scratch.write_at(FIRST, text(0..2), mtime(scratch, FIRST));
    });
}

/// A file put in place of another with its length and modification time.
#[test]
fn replaced_file() {
    finds("walk-stat-replaced", &[FIRST], |scratch| {
        let at = mtime(scratch, FIRST);
        scratch.write_at(".git/new", text(0..2), at);
        std::fs::rename(scratch.path_of(".git/new"), scratch.path_of(FIRST)).expect("rename");
    });
}

/// An edit the walk's `stat` does not show and no event names is found once the
/// file's turn comes. This is what a write to a file held open is on Windows.
#[test]
fn unnamed_edit_found() {
    for scratch in [
        fixture("walk-stat-unnamed", MANY),
        new_fixture("walk-stat-new-unnamed", MANY),
    ] {
        let worktree = scratch.worktree();
        let mut frame = primed(&worktree, true);
        let before = rows(&mut frame);
        scratch.write_at(FIRST, joined(), mtime(&scratch, FIRST));
        scratch.wait_settled();
        let turns = (MANY as u64).div_ceil(ROUND);
        let found = (1..=turns).any(|_| tick(&mut frame, Named::default()).0 != before);
        assert!(found, "not found in {turns} ticks");
        assert_eq!(rows(&mut frame), truth(&worktree));
    }
}

/// A file whose own `stat` once differed from the walk's is asked on every tick,
/// whether a height or a paint asked it, and an event for it does not end that:
/// on Windows the look itself brings one.
#[test]
fn behind_file_kept() {
    for asked in ["a height", "a paint", "a first paint"] {
        let scratch = fixture("walk-stat-behind", MANY);
        let worktree = scratch.worktree();
        let mut frame = primed(&worktree, true);
        let at = support::index_of(&frame, FIRST);
        if asked == "a paint" {
            frame.diff(at).expect("diff");
        }
        if asked == "a height" {
            frame.watcher_named(Named::of(&[FIRST]));
        }
        frame.advance().expect("advance");
        scratch.write(FIRST, text(0..2));
        if asked != "a height" {
            frame.diff(at).expect("diff");
        }
        rows(&mut frame);
        scratch.wait_settled();
        tick(&mut frame, Named::default());
        for named in [&[][..], &[FIRST], &[]] {
            let (_, cost) = tick(&mut frame, Named::of(named));
            assert_eq!(cost.probes, ROUND + 1, "not kept after {asked}");
        }
    }
}

/// The same from a first count, which has no older one to prove.
#[test]
fn behind_first_count() {
    let scratch = fixture("walk-stat-first-count", MANY);
    scratch.write(FIRST, text(0..0));
    let worktree = scratch.worktree();
    let mut frame = primed(&worktree, true);
    scratch.write(FIRST, text(0..1));
    frame.advance().expect("advance");
    scratch.write(FIRST, text(0..2));
    rows(&mut frame);
    scratch.wait_settled();
    tick(&mut frame, Named::default());
    let (_, cost) = tick(&mut frame, Named::default());
    assert_eq!(cost.probes, ROUND + 1);
}

/// A plain edit of the same length needs no name: its modification time moved.
#[test]
fn same_size_edit() {
    finds("walk-stat-same-size", &[], |scratch| {
        scratch.write(FIRST, text(0..2));
    });
}

/// A write after the walk and before the height: the old height stands for that
/// tick, and the next walk finds the write.
#[test]
fn write_after_walk() {
    for undated in [false, true] {
        let scratch = fixture("walk-stat-race", FILES);
        let worktree = scratch.worktree();
        let mut frame = primed(&worktree, undated);
        let before = rows(&mut frame);
        frame.advance().expect("advance");
        scratch.write(FIRST, text(0..2));
        assert_eq!(rows(&mut frame), before);
        let (_, cost) = tick(&mut frame, Named::of(&[FIRST]));
        assert_eq!(cost.deferred, 1, "the next walk did not find the write");
        scratch.wait_settled();
        let (after, _) = tick(&mut frame, Named::default());
        assert_eq!(after, truth(&worktree), "undated: {undated}");
        assert_ne!(after, before);
    }
}

/// A clock that moves once a second gives two writes one modification time. The
/// height read between them is read again once the second has passed.
#[test]
fn coarse_clock() {
    for undated in [false, true] {
        let scratch = fixture("walk-stat-coarse", FILES);
        let worktree = scratch.worktree();
        let second = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("after 1970")
            .as_secs();
        let second = SystemTime::UNIX_EPOCH + Duration::from_secs(second);
        // Read inside its second.
        scratch.write_at(FIRST, text(0..1), second);
        let mut frame = worktree.frame();
        if undated {
            frame.undate_walk();
        }
        let (before, cost) = tick(&mut frame, Named::default());
        assert_eq!(cost.measured, FILES as u64);
        // No name and no other sign: only the margin can catch it.
        scratch.write_at(FIRST, text(0..2), second);
        tick(&mut frame, Named::default());
        scratch.wait_settled();
        let (after, _) = tick(&mut frame, Named::default());
        assert_eq!(after, truth(&worktree), "undated: {undated}");
        assert_ne!(after, before);
    }
}

/// A file whose executable bit changed comes back from the walk with no `stat`,
/// so it keeps its own, and its height follows an edit.
#[cfg(unix)]
#[test]
fn mode_change_own_stat() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = fixture("walk-stat-mode", FILES);
    let mode = |file: &str, bits| {
        std::fs::set_permissions(scratch.path_of(file), std::fs::Permissions::from_mode(bits))
            .expect("chmod");
    };
    mode(FIRST, 0o755);
    // One whose mode is all that changed.
    let second = path(1);
    scratch.write(&second, text(0..0));
    mode(&second, 0o755);
    let worktree = scratch.worktree();
    let mut frame = primed(&worktree, false);
    assert_eq!(frame.files().len(), FILES, "a mode change is not listed");
    let before = rows(&mut frame);
    let (_, cost) = tick(&mut frame, Named::default());
    assert_eq!((cost.probes, cost.measured), (2, 0), "one stat each");

    scratch.write(FIRST, text(0..2));
    tick(&mut frame, Named::default());
    scratch.wait_settled();
    let (after, _) = tick(&mut frame, Named::default());
    assert_eq!(after, truth(&worktree));
    assert_ne!(after, before);

    // With the bit back the walk has its stat again.
    mode(FIRST, 0o644);
    tick(&mut frame, Named::default());
    scratch.wait_settled();
    tick(&mut frame, Named::default());
    let (_, cost) = tick(&mut frame, Named::default());
    assert_eq!((cost.probes, cost.measured), (1, 0));
}

/// A file from before 1970, whose time the walk cannot give, is not read again
/// on every tick.
#[cfg(unix)]
#[test]
fn old_file_kept() {
    let scratch = fixture("walk-stat-old", FILES);
    let old = SystemTime::UNIX_EPOCH - Duration::from_secs(1_000_000);
    scratch.write_at(FIRST, text(0..1), old);
    let worktree = scratch.worktree();
    let mut frame = primed(&worktree, false);
    let (_, cost) = tick(&mut frame, Named::default());
    assert_eq!((cost.probes, cost.measured), (1, 0));
}

/// A frame that walks on each tick of a real watcher, as the pane does.
struct Live<'w> {
    watcher: Watcher<'w>,
    frame: Frame<'w>,
}

impl<'w> Live<'w> {
    fn new(worktree: &'w Worktree) -> Self {
        let watcher = worktree.watch(WatchOptions::default()).expect("watch");
        let mut frame = worktree.frame();
        settle_spans(&mut frame);
        // As after the pane's first tick.
        tick(&mut frame, Named::default());
        tick(&mut frame, Named::default());
        Self { watcher, frame }
    }

    /// Walk on up to `most` ticks, until none comes for `quiet`: how many came.
    fn follow(&mut self, most: u32, quiet: Duration) -> u32 {
        for ticks in 0..most {
            let stopper = self.watcher.stopper();
            let (done, finished) = mpsc::channel::<()>();
            let guard = std::thread::spawn(move || {
                if finished.recv_timeout(quiet).is_err() {
                    stopper.stop();
                }
            });
            let tick = self.watcher.next_tick();
            let _ = done.send(());
            guard.join().expect("the guard ran");
            if tick.is_none() {
                return ticks;
            }
            if let Some(named) = self.watcher.take_named() {
                self.frame.watcher_named(named);
            }
            self.frame.advance().expect("advance");
            rows(&mut self.frame);
        }
        most
    }

    /// The rows once everything has settled, by the wake the frame asked for.
    fn settled_rows(&mut self) -> usize {
        std::thread::sleep(Duration::from_millis(2500));
        self.frame
            .advance_if_settled(SystemTime::now())
            .expect("advance");
        rows(&mut self.frame)
    }

    fn rows_of(&mut self, path: &str) -> usize {
        let index = support::index_of(&self.frame, path);
        self.frame
            .rows_of(index, |_, span| (span.added + span.removed) as usize)
            .expect("rows")
    }
}

/// Longer than any tick is held back.
const QUIET: Duration = Duration::from_secs(1);

/// Every plain way to save a file is counted, through a real watcher.
#[test]
fn plain_edits_counted() {
    type Save = fn(&Scratch, &str, &str);
    let ways: [(&str, Save); 7] = [
        ("in place", |scratch, file, text| scratch.write(file, text)),
        ("without truncating", |scratch, file, text| {
            let mut out = OpenOptions::new()
                .write(true)
                .open(scratch.path_of(file))
                .expect("open");
            out.write_all(text.as_bytes()).expect("write");
            out.set_len(text.len() as u64).expect("cut");
        }),
        ("in steps", |scratch, file, text| {
            let mut out = File::create(scratch.path_of(file)).expect("open");
            for part in text.as_bytes().chunks(7) {
                out.write_all(part).expect("write");
                std::thread::sleep(Duration::from_millis(5));
            }
        }),
        ("renamed over", |scratch, file, text| {
            let beside = format!("{file}.tmp");
            scratch.write(&beside, text);
            std::fs::rename(scratch.path_of(&beside), scratch.path_of(file)).expect("rename");
        }),
        ("with its old time", |scratch, file, text| {
            scratch.write_at(file, text, mtime(scratch, file));
        }),
        ("renamed over with its old time", |scratch, file, text| {
            let (beside, at) = (format!("{file}.tmp"), mtime(scratch, file));
            scratch.write_at(&beside, text, at);
            std::fs::rename(scratch.path_of(&beside), scratch.path_of(file)).expect("rename");
        }),
        ("removed and made", |scratch, file, text| {
            scratch.remove(file);
            scratch.write(file, text);
        }),
    ];
    // Two files for each way: one keeps its length and one grows.
    let scratch = fixture("walk-stat-plain", ways.len() * 2);
    let worktree = scratch.worktree();
    let mut live = Live::new(&worktree);
    for round in 1..4 {
        for (at, (_, save)) in ways.iter().enumerate() {
            let same = text(0..round + 1);
            save(&scratch, &path(at * 2), &same);
            save(
                &scratch,
                &path(at * 2 + 1),
                &(same + &"more\n".repeat(round)),
            );
        }
        assert!(live.follow(200, QUIET) > 0, "no save was heard");
        live.settled_rows();
        for (at, (way, _)) in ways.iter().enumerate() {
            let same = 2 * (round + 1);
            assert_eq!(
                live.rows_of(&path(at * 2)),
                same,
                "saved {way} at one length, round {round}"
            );
            assert_eq!(
                live.rows_of(&path(at * 2 + 1)),
                same + round,
                "saved {way} and grown, round {round}"
            );
        }
    }
}

/// A program that holds the file open between its writes. Windows sends no event
/// for them and lists the old length, so the next tick of any file finds them.
#[test]
fn held_open_counted() {
    held_open(&fixture("walk-stat-held", MANY), 2);
    held_open(&new_fixture("walk-stat-new-held", MANY), 8);
}

fn held_open(scratch: &Scratch, rows: usize) {
    let worktree = scratch.worktree();
    let mut live = Live::new(&worktree);
    let mut held = OpenOptions::new()
        .append(true)
        .open(scratch.path_of(FIRST))
        .expect("open");
    for writes in 1..6 {
        held.write_all(b"more\n").expect("write");
        live.follow(200, QUIET);
        // Another file's ticks, with this one still open. Windows lists the first
        // write by itself, the second waits for the file's turn, and the rest are
        // found by the next tick.
        for _ in 0..if writes < 3 { 14 } else { 1 } {
            scratch.write(&path(1), text(0..1));
            live.follow(1, QUIET);
        }
        live.settled_rows();
        assert_eq!(
            live.rows_of(FIRST),
            rows + writes,
            "held open, write {writes}"
        );
    }
    drop(held);
    live.follow(200, QUIET);
    live.settled_rows();
    assert_eq!(
        live.rows_of(FIRST),
        rows + 5,
        "the count is wrong after close"
    );
}

/// A file with a second name when it was read is always asked itself, since a
/// folder listing can miss a write made through the other name.
#[test]
fn second_name_counted() {
    second_name(&fixture("walk-stat-linked", MANY), 2);
    second_name(&new_fixture("walk-stat-new-linked", MANY), 8);
}

fn second_name(scratch: &Scratch, rows: usize) {
    // Outside the worktree, so its events name nothing here.
    let aside = Scratch::new("walk-stat-aside");
    let other = aside.path_of("other.txt");
    if std::fs::hard_link(scratch.path_of(FIRST), &other).is_err() {
        eprintln!("note: no hard links here");
        return;
    }
    let worktree = scratch.worktree();
    let mut live = Live::new(&worktree);
    let mut out = OpenOptions::new().append(true).open(&other).expect("open");
    out.write_all(b"more\n").expect("write");
    drop(out);
    // Any other file's tick finds it.
    scratch.write(&path(1), text(0..1));
    assert!(live.follow(200, QUIET) > 0, "no tick");
    live.settled_rows();
    assert_eq!(live.rows_of(FIRST), rows + 1);
}

/// A second name made after the file was last read, and an edit through it.
#[test]
fn late_second_name() {
    let scratch = fixture("walk-stat-late-link", FILES);
    let worktree = scratch.worktree();
    let mut live = Live::new(&worktree);
    let aside = Scratch::new("walk-stat-aside");
    let other = aside.path_of("other.txt");
    if std::fs::hard_link(scratch.path_of(FIRST), &other).is_err() {
        eprintln!("note: no hard links here");
        return;
    }
    live.follow(200, QUIET);
    live.settled_rows();
    let mut out = OpenOptions::new().append(true).open(&other).expect("open");
    out.write_all(b"more\n").expect("write");
    drop(out);
    scratch.write(&path(1), text(0..1));
    live.follow(200, QUIET);
    live.settled_rows();
    assert_eq!(live.rows_of(FIRST), 3);
    scratch.write(FIRST, text(0..2));
    live.follow(200, QUIET);
    live.settled_rows();
    assert_eq!(live.rows_of(FIRST), 4, "the next save did not put it right");
}

#[test]
fn new_files_idle() {
    let scratch = new_fixture("walk-stat-new-idle", MANY);
    let worktree = scratch.worktree();
    let mut frame = primed(&worktree, true);
    let before = rows(&mut frame);
    let (after, cost) = tick(&mut frame, Named::default());
    assert_eq!(after, before);
    assert_eq!((cost.probes, cost.measured), (ROUND, 0), "an idle tick");

    frame.watch_lost();
    let before = frame.stats();
    frame.advance().expect("advance");
    rows(&mut frame);
    assert_eq!(
        delta(before, frame.stats()).probes,
        MANY as u64,
        "with no watcher"
    );
}

#[test]
fn listing_turned_off() {
    let scratch = new_fixture("walk-stat-new-off", MANY);
    scratch.git(&["config", "core.fsCache", "false"]);
    let worktree = scratch.worktree();
    let mut frame = primed(&worktree, true);
    let (_, cost) = tick(&mut frame, Named::default());
    assert_eq!(cost.probes, MANY as u64);
}

#[test]
fn new_file_lost_event() {
    for (what, edited) in [
        ("another length", format!("{}more\n", text(0..0))),
        ("the same length", joined()),
    ] {
        let scratch = new_fixture("walk-stat-new-lost", MANY);
        let worktree = scratch.worktree();
        let mut frame = primed(&worktree, true);
        let before = rows(&mut frame);
        scratch.write(&path(MANY - 1), &edited);
        scratch.wait_settled();
        let (after, cost) = tick(&mut frame, Named::default());
        assert_ne!(after, before, "{what}");
        assert_eq!((after, cost.measured), (truth(&worktree), 1), "{what}");
    }
}

#[test]
fn new_file_named() {
    let scratch = new_fixture("walk-stat-new-named", MANY);
    let worktree = scratch.worktree();
    let mut frame = primed(&worktree, true);
    let last = path(MANY - 1);
    scratch.write_at(&last, joined(), mtime(&scratch, &last));
    scratch.wait_settled();
    let (after, _) = tick(&mut frame, Named::of(&[&last]));
    assert_eq!(after, MANY * 8 - 1, "the named file was not asked");
}
