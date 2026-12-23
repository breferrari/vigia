//! A key held over pictures, through a terminal slower than the pane.
//! `SPEC.md` §6, the terminal writer, and §7.
#![cfg(unix)]

#[path = "pty/mod.rs"]
mod pty;
#[path = "../../../xtask/src/scene.rs"]
#[allow(dead_code)]
mod scene;
#[path = "pty/slow.rs"]
mod slow;
#[path = "../../vigia-core/tests/support/mod.rs"]
mod support;
// What the scene takes its images from.
use support as assets;

use std::fs::File;
use std::io::Write;
use std::ops::RangeInclusive;
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use slow::{Pace, Terminal, clock, now};
use support::{
    Scratch, TempDir, absolute_gates_apply, budget, exclusively_timed, holds_p99_rounds, wait_for,
};
use vigia::SKIP_CEILING;
use vigia::probe::Mark;
use vigia_core::Samples;

/// The repository of the pane this file starts as itself.
const CHILD: &str = "VIGIA_HELD_KEY_CHILD";
/// Where that pane writes its marks.
const MARKS: &str = "VIGIA_HELD_KEY_MARKS";

/// What runs [`pane_child`] alone, on the terminal itself.
const CHILD_ARGS: [&str; 4] = ["--exact", "pane_child", "--nocapture", "--test-threads=1"];

/// The pane under test: `vigia::run` as `main.rs` calls it, with a hook that
/// writes down when it did what.
#[test]
fn pane_child() {
    let Some(root) = std::env::var_os(CHILD) else {
        return;
    };
    vigia::install_abort_hook();
    vigia::limits::raise_open_files();
    vigia::probe::set(record);
    vigia::run(Path::new(&root)).expect("the pane");
}

fn record(mark: Mark) {
    static OUT: OnceLock<File> = OnceLock::new();
    let mut out = OUT.get_or_init(|| {
        let path = std::env::var_os(MARKS).expect("where the marks go");
        File::options().append(true).open(path).expect("the marks")
    });
    let (kind, bytes) = match mark {
        Mark::Input => ('i', 0),
        Mark::Applied => ('a', 0),
        Mark::Handed(bytes) => ('h', bytes),
        Mark::Drawn => ('d', 0),
        Mark::Held => ('s', 0),
        Mark::Wrote(bytes) => ('w', bytes),
    };
    let (thread, process) = (
        clock(libc::CLOCK_THREAD_CPUTIME_ID),
        clock(libc::CLOCK_PROCESS_CPUTIME_ID),
    );
    let line = format!("{kind} {bytes} {} {thread} {process}\n", now());
    let _ = out.write_all(line.as_bytes());
}

/// One mark, as the pane wrote it down.
#[derive(Clone, Copy)]
struct Noted {
    kind: char,
    bytes: usize,
    at: u64,
    thread: u64,
    process: u64,
}

/// A pane, the terminal it is in, and the marks it leaves.
struct Pane {
    child: pty::Reaped,
    keys: File,
    terminal: Terminal,
    marks: std::path::PathBuf,
    _home: TempDir,
}

/// `command` with `home` in place of the reader's own.
fn at_home<'a>(command: &'a mut Command, home: &Path) -> &'a mut Command {
    command
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_STATE_HOME", home.join("state"))
}

const SIZE: (u16, u16) = (120, 40);
const CELL: (u16, u16) = (20, 40);

impl Pane {
    fn start(root: &Path, pace: Option<Pace>, pictures: Option<&str>) -> Self {
        Self::sized(root, pace, pictures, SIZE, CELL)
    }

    /// A pane in a terminal of `columns` by `rows` cells of `cell` pixels.
    fn sized(
        root: &Path,
        pace: Option<Pace>,
        pictures: Option<&str>,
        (columns, rows): (u16, u16),
        cell: (u16, u16),
    ) -> Self {
        let home = TempDir::new("held-key-home");
        let marks = home.path().join("marks");
        File::create(&marks).expect("the marks");
        let mut command = Command::new(std::env::current_exe().expect("this test"));
        command.args(CHILD_ARGS).env(CHILD, root).env(MARKS, &marks);
        command.env_remove("VIGIA_PICTURES");
        if let Some(pictures) = pictures {
            command.env("VIGIA_PICTURES", pictures);
        }
        Self::in_terminal(command, home, marks, pace, (columns, rows), cell)
    }

    /// `command` in a terminal of its own, with nothing of the reader's
    /// around it.
    fn in_terminal(
        mut command: Command,
        home: TempDir,
        marks: std::path::PathBuf,
        pace: Option<Pace>,
        (columns, rows): (u16, u16),
        cell: (u16, u16),
    ) -> Self {
        at_home(&mut command, home.path())
            .env("TERM", "xterm-kitty")
            .env("COLORTERM", "truecolor")
            .env("VIGIA_UPDATE", "off")
            .env_remove("TERM_PROGRAM")
            .env_remove("TMUX");
        let script = pty::Script {
            quiet: true,
            size: Some((columns, rows, columns * cell.0, rows * cell.1)),
            ..pty::Script::default()
        };
        let (child, keys) = pty::start(command, &script);
        let theirs = keys.try_clone().expect("the terminal's other end");
        let terminal = Terminal::start(theirs, (columns, rows), cell, pace);
        Self {
            child,
            keys,
            terminal,
            marks,
            _home: home,
        }
    }

    fn send(&mut self, bytes: &[u8]) {
        self.keys.write_all(bytes).expect("type into the pane");
    }

    /// Send `key` to a pane whose terminal has stopped, and wait until its
    /// state is applied.
    fn apply(&mut self, key: &[u8]) {
        let applied = self.count('a');
        self.send(key);
        wait_for(
            "the key was not applied while the terminal took nothing",
            || self.count('a') > applied,
        );
    }

    fn marks(&self) -> Vec<Noted> {
        std::fs::read_to_string(&self.marks)
            .expect("the marks")
            .split_inclusive('\n')
            .filter(|line| line.ends_with('\n'))
            .map(|line| {
                let mut words = line.split_whitespace();
                let kind = words.next().and_then(|w| w.chars().next()).expect("a kind");
                let mut number = || words.next().and_then(|w| w.parse().ok()).expect("a number");
                Noted {
                    kind,
                    bytes: number() as usize,
                    at: number(),
                    thread: number(),
                    process: number(),
                }
            })
            .collect()
    }

    fn count(&self, kind: char) -> usize {
        self.marks().iter().filter(|mark| mark.kind == kind).count()
    }

    /// The bytes of every mark of `kind`.
    fn total(&self, kind: char) -> usize {
        let marks = self.marks();
        let of_kind = marks.iter().filter(|mark| mark.kind == kind);
        of_kind.map(|mark| mark.bytes).sum()
    }

    /// Bytes of text handed to the writer and not yet written.
    fn waiting(&self) -> usize {
        let wrote = self.total('w');
        self.total('h').saturating_sub(wrote)
    }

    /// Wait until the pane has drawn, and then nothing for longer than any
    /// picture here takes to build.
    fn settle(&self) {
        assert!(
            self.within(Duration::from_secs(60), |pane| pane.count('d') > 0),
            "the pane never drew"
        );
        let until = Instant::now() + Duration::from_secs(60);
        let state = || (self.marks().len(), self.terminal.seen().bytes);
        let mut last = state();
        let mut since = Instant::now();
        while since.elapsed() < Duration::from_millis(1500) {
            assert!(Instant::now() < until, "the pane never came to rest");
            std::thread::sleep(Duration::from_millis(50));
            let next = state();
            if next != last {
                (last, since) = (next, Instant::now());
            }
        }
    }

    /// Send `events` at their times: when that began, and when each went.
    fn play(&mut self, events: &[(Duration, &[u8])]) -> (u64, Vec<u64>) {
        let (began, from) = (Instant::now(), now());
        let sent = events
            .iter()
            .map(|(at, bytes)| {
                std::thread::sleep(at.saturating_sub(began.elapsed()));
                let sent = now();
                self.send(bytes);
                sent
            })
            .collect();
        (from, sent)
    }

    /// Whether `done` came true within `limit`.
    fn within(&self, limit: Duration, done: impl Fn(&Self) -> bool) -> bool {
        let until = Instant::now() + limit;
        while !done(self) {
            if Instant::now() > until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        true
    }

    fn quit(mut self) {
        self.terminal.allow(usize::MAX);
        self.send(b"qq");
        let ended = self.child.exited_unread(Duration::from_secs(5));
        let ended = ended.expect("the pane did not end");
        assert!(ended.success(), "the pane ended with {ended}");
    }
}

// A pane that ends waits for its terminal to take what it wrote.
impl Drop for Pane {
    fn drop(&mut self) {
        self.terminal.allow(usize::MAX);
    }
}

/// `SPEC.md` I9: a frame at the 99th percentile.
const FRAME: Duration = Duration::from_millis(16);

/// The rate Ghostty read at under herdr, measured on the reader's machine.
const MEASURED_RATE: f64 = 16.2e6;

/// The most one graphics command may cost. `SPEC.md` §7.
const COMMAND: Duration = Duration::from_micros(300);

/// The most placements, deletes and uploads in ten seconds. Measured
/// 1,906, 0 and 63 over the scene bed.
const COMMANDS: [f64; 3] = [4_000.0, 10.0, 130.0];

/// What the reader does, and when from the start: `j` held and bursts of the
/// wheel, then the same back up.
fn motion() -> Vec<(Duration, &'static [u8])> {
    let mut at = Duration::ZERO;
    let mut events = Vec::new();
    for (key, wheel) in [
        (&b"j"[..], &b"\x1b[<65;60;20M"[..]),
        (&b"k"[..], &b"\x1b[<64;60;20M"[..]),
    ] {
        for _ in 0..200 {
            events.push((at, key));
            at += Duration::from_millis(16);
        }
        for _ in 0..8 {
            for _ in 0..12 {
                events.push((at, wheel));
                at += Duration::from_millis(3);
            }
            at += Duration::from_millis(150);
        }
    }
    events
}

/// From an event to each of the four points after it.
struct Points {
    applied: Samples,
    /// The loop's own CPU time inside `applied`.
    applied_cpu: Samples,
    queued: Samples,
    written: Samples,
    read: Samples,
}

/// One run of [`motion`] over a scene.
struct Run {
    points: Points,
    /// Placements, deletes and uploads in ten seconds of it.
    commands: [f64; 3],
    frames: usize,
    /// Cores the pane kept busy on the way down.
    cores: f64,
}

fn run(root: &Path, pace: Pace) -> Run {
    let mut pane = Pane::start(root, Some(pace), None);
    pane.settle();
    let taken = pane.count('i');
    let events = motion();
    let (from, sent) = pane.play(&events);
    let to = now();
    // A debug build may take seconds over the scene's longest file.
    let all = taken + events.len();
    assert!(
        pane.within(Duration::from_secs(60), |pane| {
            let marks = pane.marks();
            let nth = marks.iter().filter(|mark| mark.kind == 'i').nth(all - 1);
            nth.is_some_and(|input| marks.iter().any(|m| m.kind == 'a' && m.at > input.at))
        }),
        "the pane missed an event"
    );
    pane.settle();
    let marks = pane.marks();
    let points = points(&marks, &pane.terminal, taken, &sent);
    let input = marks.iter().filter(|mark| mark.kind == 'i').nth(all - 1);
    let input = input.expect("the last event").at;
    let applied = marks.iter().find(|m| m.kind == 'a' && m.at > input);
    let last = applied.expect("the last event, applied").at;
    let (commands, frames) = {
        let seen = pane.terminal.seen();
        seen.check();
        arrivals_in_view(&seen, last);
        let during = |frame: &&slow::Shown| (from..=to).contains(&frame.at);
        (
            // To the last frame, since a slow build is still drawing at `to`.
            rates(&seen, from..=last.max(to), to - from),
            seen.frames.iter().filter(during).count(),
        )
    };
    let cpu = |at: u64| {
        let before = marks.iter().take_while(|mark| mark.at <= at);
        before.last().map_or(0, |mark| mark.process)
    };
    // The way down, where every picture is new.
    let turn = sent[sent.len() / 2];
    let cores = (cpu(turn) - cpu(from)) as f64 / (turn - from) as f64;
    same_after_redraw(&mut pane);
    pane.quit();
    Run {
        points,
        commands,
        frames,
        cores,
    }
}

/// Placements, deletes and uploads `during` a motion that took `long`, for ten
/// seconds of it.
fn rates(seen: &slow::Seen, during: RangeInclusive<u64>, long: u64) -> [f64; 3] {
    let during = |at: u64| during.contains(&at);
    let mut counts = [0, 0, 0];
    for frame in seen.frames.iter().filter(|frame| during(frame.at)) {
        counts[0] += frame.placed;
    }
    for (_, command) in seen.commands.iter().filter(|(at, _)| during(*at)) {
        let kind = match command {
            slow::Command::Place => 0,
            slow::Command::Delete => 1,
            slow::Command::Upload(_) => 2,
        };
        counts[kind] += 1;
    }
    counts.map(|count| count as f64 * 1e10 / long as f64)
}

/// Once the keys have stopped, only pictures in the final view begin to arrive.
fn arrivals_in_view(seen: &slow::Seen, last: u64) {
    let view = seen.pictures();
    // The frame that shows the last event's view may be the one after next.
    let settled = seen
        .frames
        .iter()
        .filter(|frame| frame.at > last)
        .nth(1)
        .map_or(last, |frame| frame.at);
    for (at, command) in &seen.commands {
        if let slow::Command::Upload(id) = command
            && *at > settled
        {
            assert!(
                view.contains(id),
                "picture {id:#x} was sent {} ms after the keys stopped, and is not in view",
                (at - last) / 1_000_000
            );
        }
    }
}

/// The screen the frames left is the one a full redraw draws.
fn same_after_redraw(pane: &mut Pane) {
    // The footer counts frames and memory, which move on.
    let body = |pane: &Pane| {
        let mut rows = pane.terminal.seen().rows();
        rows.pop();
        rows
    };
    let left = body(pane);
    pane.send(b"\x0c");
    pane.settle();
    let redrawn = body(pane);
    let moved: Vec<_> = left.iter().zip(&redrawn).filter(|(a, b)| a != b).collect();
    assert!(
        moved.is_empty(),
        "a full redraw changed what the frames had left: {moved:#?}"
    );
    pane.terminal.seen().check();
}

/// The four points of each event in `sent`, the first being input `taken`.
fn points(marks: &[Noted], terminal: &Terminal, taken: usize, sent: &[u64]) -> Points {
    let mut handed = 0;
    let mut wrote = Vec::new();
    let mut total = 0;
    // When each frame was drawn, and the bytes handed over by then.
    let mut drawn = Vec::new();
    // The state's marks: inputs taken by then, when, and the loop's CPU time.
    let mut applied = Vec::new();
    let mut inputs = 0;
    for mark in marks {
        match mark.kind {
            'i' => inputs += 1,
            'a' => applied.push((inputs, mark.at, mark.thread)),
            'h' => handed += mark.bytes,
            'd' => drawn.push((mark.at, handed)),
            'w' => {
                total += mark.bytes;
                wrote.push((mark.at, total));
            }
            _ => {}
        }
    }
    let seen = terminal.seen();
    // The takeover hides the cursor too, before any frame.
    let extra = seen.frames.len() - drawn.len();
    assert!(extra <= 2, "{extra} more frames were read than drawn");
    let loop_cpu: Vec<(u64, u64)> = marks
        .iter()
        .filter(|mark| matches!(mark.kind, 'a' | 'd'))
        .map(|mark| (mark.at, mark.thread))
        .collect();
    let mut points = Points {
        applied: Samples::new(sent.len()),
        applied_cpu: Samples::new(sent.len()),
        queued: Samples::new(sent.len()),
        written: Samples::new(sent.len()),
        read: Samples::new(sent.len()),
    };
    for (n, at) in sent.iter().enumerate() {
        let since = |then: u64| Duration::from_nanos(then.saturating_sub(*at));
        let state = applied[applied.partition_point(|(inputs, ..)| *inputs <= taken + n)];
        let frame = drawn.partition_point(|(when, _)| *when < state.1);
        let (queued, bytes) = drawn[frame];
        let written = wrote[wrote.partition_point(|(_, total)| *total < bytes)].0;
        let before = loop_cpu.partition_point(|(when, _)| when <= at).max(1) - 1;
        points.applied.push(since(state.1));
        points
            .applied_cpu
            .push(Duration::from_nanos(state.2 - loop_cpu[before].1));
        points.queued.push(since(queued));
        points.written.push(since(written));
        points.read.push(since(seen.frames[frame + extra].at));
    }
    points
}

/// The scene bed, every change written.
fn scene_bed(dir: &TempDir) {
    let scene = scene::Scene::new(dir.path());
    scene.baseline();
    scene.changes();
}

/// Run the motion over `root` and hold it to every budget.
fn hold(name: &str, root: &Path, pace: Pace) -> Run {
    let first = run(root, pace);
    let Run {
        points,
        commands,
        frames,
        cores,
    } = &first;
    eprintln!(
        "{name}: {frames} frames, {cores:.2} cores, and in 10 s {:.0} placements, {:.0} deletes \
         and {:.0} uploads",
        commands[0], commands[1], commands[2]
    );
    let again = |pick: fn(Points) -> (Samples, Option<Samples>)| pick(run(root, pace).points);
    let detail = || format!("{frames} frames, {cores:.2} cores");
    holds_p99_rounds(
        &format!("{name}: an event to the state applied"),
        budget(FRAME),
        &points.applied,
        detail,
        || again(|points| (points.applied, Some(points.applied_cpu))),
    );
    holds_p99_rounds(
        &format!("{name}: an event to its frame queued"),
        budget(2 * FRAME),
        &points.queued,
        detail,
        || again(|points| (points.queued, None)),
    );
    holds_p99_rounds(
        &format!("{name}: an event to its frame written"),
        budget(2 * FRAME),
        &points.written,
        detail,
        || again(|points| (points.written, None)),
    );
    holds_p99_rounds(
        &format!("{name}: an event to its frame read"),
        budget(3 * FRAME),
        &points.read,
        detail,
        || again(|points| (points.read, None)),
    );
    few_commands(name, commands);
    first
}

fn few_commands(name: &str, commands: &[f64; 3]) {
    let kinds = ["placements", "deletes", "uploads"];
    for ((what, count), ceiling) in kinds.iter().zip(commands).zip(COMMANDS) {
        assert!(
            *count <= ceiling,
            "{name}: {count:.0} {what} in 10 s, over the {ceiling} the terminal is allowed"
        );
    }
}

/// The same motion with no time held: what the terminal is sent, and how
/// many commands that is.
#[test]
fn held_key_sent() {
    let dir = TempDir::new("held-key-sent");
    scene_bed(&dir);
    let pace = Pace {
        rate: MEASURED_RATE,
        command: COMMAND,
    };
    let run = run(dir.path(), pace);
    few_commands("held key", &run.commands);
    assert!(run.commands[2] > 0.0, "no picture was sent while it moved");
}

const HOW: &str = "cargo test --release -p vigia --test held_key -- --test-threads=1";

#[test]
fn held_key() {
    let _alone = exclusively_timed();
    if !absolute_gates_apply(HOW) {
        return;
    }
    let dir = TempDir::new("held-key");
    scene_bed(&dir);
    for (name, rate) in [
        ("16.2 MB/s", MEASURED_RATE),
        ("4 MB/s", MEASURED_RATE / 4.0),
    ] {
        let pace = Pace {
            rate,
            command: COMMAND,
        };
        let run = hold(name, dir.path(), pace);
        assert!(run.commands[2] > 0.0, "no picture was sent while it moved");
    }
}

/// The builders busy throughout: every file is a drawing whose filters cost
/// about as much as one may.
#[test]
fn held_key_building() {
    let _alone = exclusively_timed();
    if !absolute_gates_apply(HOW) {
        return;
    }
    let scratch = Scratch::new("held-key-building");
    let write = |seed: usize| {
        for n in 0..100 {
            let blurs = r#"<feGaussianBlur stdDeviation="3"/>"#.repeat(15);
            let drawing = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="100"><filter id="t"><feTurbulence baseFrequency="0.05" seed="{}"/>{blurs}</filter><rect width="800" height="100" filter="url(#t)"/></svg>"#,
                seed + n
            );
            scratch.write(&format!("{n:02}.svg"), drawing);
        }
    };
    write(0);
    scratch.commit_all("baseline");
    write(1000);
    let pace = Pace {
        rate: MEASURED_RATE,
        command: COMMAND,
    };
    let run = hold("builders busy", scratch.root(), pace);
    assert!(
        run.cores > 1.5,
        "{:.2} cores were busy, so the builders were not",
        run.cores
    );
}

/// A diff taller than any screen here, its lines `width` cells of `one` and
/// `other` in turn, three bytes each.
fn text_scene(name: &str, width: usize, one: &str, other: &str) -> Scratch {
    let scratch = Scratch::new(name);
    scratch.write("a.txt", "");
    scratch.commit_all("baseline");
    let lines: String = (0..2000)
        .map(|n| format!("{}\n", if n % 2 == 0 { one } else { other }.repeat(width)))
        .collect();
    scratch.write("a.txt", lines);
    scratch
}

/// Type `key`, and whether its frame was held back.
fn held_back(pane: &mut Pane, key: &[u8]) -> bool {
    let (drawn, held) = (pane.count('d'), pane.count('s'));
    pane.apply(key);
    wait_for("the key's frame was neither drawn nor held", || {
        pane.count('d') > drawn || pane.count('s') > held
    });
    pane.count('d') == drawn
}

/// The most a held frame may wait: its 500 ms, and room for a busy machine.
const HELD: Duration = Duration::from_secs(2);

#[test]
fn forced_wake() {
    // The terminal stops with less than 256 KB waiting, and a key's frame is
    // held. It is drawn at its deadline, though nothing else wakes the pane.
    let scratch = text_scene("held-key-forced", 100, "─", "═");
    let mut pane = Pane::start(scratch.root(), None, Some("halfblocks"));
    pane.settle();
    pane.terminal.allow(0);
    let held = (0..40).any(|_| held_back(&mut pane, b"j"));
    let waiting = pane.waiting();
    assert!(
        held && waiting < SKIP_CEILING,
        "no frame was held back, with {waiting} bytes waiting"
    );
    let drawn = pane.count('d');
    assert!(
        pane.within(HELD, |pane| pane.count('d') > drawn),
        "a frame held back with {waiting} bytes waiting was never drawn while the terminal took nothing"
    );
    pane.quit();
}

#[test]
fn ceiling_wake() {
    // More than 256 KB waits behind a small frame. A held frame is due once
    // the terminal has taken enough to be under it, and no more.
    let scratch = text_scene("held-key-ceiling", 480, "─", "─");
    let size = (500, 250);
    let mut pane = Pane::sized(scratch.root(), None, Some("halfblocks"), size, (10, 20));
    pane.settle();
    let down_to = |pane: &Pane, bytes: usize| {
        let until = Instant::now() + Duration::from_secs(30);
        loop {
            let over = pane.waiting().saturating_sub(bytes);
            if over == 0 {
                break;
            }
            assert!(Instant::now() < until, "the pane stopped writing");
            pane.terminal.allow((over / 2).max(256));
            pane.within(Duration::from_millis(20), |pane| pane.terminal.spent());
        }
    };
    pane.terminal.allow(0);
    let drawn = pane.count('d');
    pane.send(b"\x0c");
    assert!(
        pane.within(Duration::from_secs(10), |pane| {
            pane.count('d') > drawn && pane.waiting() > SKIP_CEILING
        }),
        "the redraw is only {} bytes",
        pane.waiting()
    );
    assert!(
        held_back(&mut pane, b"j"),
        "the first key's frame was drawn"
    );
    // Every line is the same, so its frame is only line numbers. That small
    // frame is the next one's threshold, far below the ceiling.
    let drawn = pane.count('d');
    down_to(&pane, SKIP_CEILING);
    assert!(
        pane.within(Duration::from_secs(10), |pane| pane.count('d') > drawn),
        "the first key's frame was never drawn"
    );
    // Nothing more is taken, once the writer has filled the pipe.
    pane.terminal.allow(0);
    std::thread::sleep(Duration::from_millis(100));
    // Back over the ceiling, if the terminal took more than was asked: under
    // it, a held frame is drawn at its deadline.
    while pane.waiting() <= SKIP_CEILING {
        let drawn = pane.count('d');
        pane.apply(b"j");
        assert!(
            pane.within(HELD, |pane| pane.count('d') > drawn),
            "a frame held under the ceiling was never drawn"
        );
    }
    assert!(
        held_back(&mut pane, b"j"),
        "the second key's frame was drawn"
    );
    // Past the scroll mark's own wake, so only the backlog can wake the pane.
    std::thread::sleep(Duration::from_secs(1));
    let (drawn, waiting) = (pane.count('d'), pane.waiting());
    assert!(waiting > SKIP_CEILING, "only {waiting} bytes wait");
    down_to(&pane, SKIP_CEILING);
    assert!(
        pane.within(HELD, |pane| pane.count('d') > drawn),
        "a frame held back was not drawn with {} bytes waiting",
        pane.waiting()
    );
    pane.quit();
}

#[test]
fn redraw_unasked() {
    // `Ctrl+L` draws the screen again without asking the terminal anything,
    // so a terminal that takes nothing does not hold the pane.
    let scratch = text_scene("held-key-redraw", 100, "─", "═");
    let mut pane = Pane::start(scratch.root(), None, Some("halfblocks"));
    pane.settle();
    pane.terminal.allow(0);
    let handed = pane.total('h');
    pane.apply(b"\x0c");
    pane.terminal.allow(usize::MAX);
    pane.settle();
    pane.terminal.seen().check();
    assert!(
        pane.total('h') - handed > 10_000,
        "the screen was not drawn again"
    );
    pane.quit();
}

#[test]
fn deletes_between_chunks() {
    // The terminal stops part way through a picture, and the picture leaves
    // the view. Its delete comes after its chunks, never among them.
    let scratch = Scratch::new("held-key-deletes");
    let noisy = |seed: u64| {
        let pixels = support::noise(seed, 600 * 600 * 4);
        let image = image::RgbaImage::from_raw(600, 600, pixels).expect("a picture");
        support::encode_image(&image, image::ImageFormat::Png)
    };
    scratch.write("a.png", noisy(1));
    scratch.write("b.txt", "");
    scratch.commit_all("baseline");
    scratch.write("a.png", noisy(2));
    scratch.write("b.txt", "line\n".repeat(400));
    let slow = Pace {
        rate: 2e6,
        command: Duration::ZERO,
    };
    let mut pane = Pane::start(scratch.root(), Some(slow), None);
    assert!(
        pane.within(Duration::from_secs(60), |pane| {
            let part = pane.terminal.seen().open().is_some();
            if part {
                pane.terminal.allow(0);
            }
            part
        }),
        "no picture was ever part sent"
    );
    std::thread::sleep(Duration::from_millis(50));
    let open = pane.terminal.seen().open();
    let open = open.expect("the picture finished before the terminal stopped");
    pane.apply(b"G");
    std::thread::sleep(Duration::from_millis(300));
    pane.terminal.allow(usize::MAX);
    pane.settle();
    {
        let seen = pane.terminal.seen();
        seen.check();
        assert!(
            seen.commands
                .iter()
                .any(|(_, command)| *command == slow::Command::Delete),
            "the picture that left the view was never deleted"
        );
        assert!(
            !seen.whole.contains_key(&open),
            "the picture went on arriving after it left the view"
        );
        assert!(
            seen.pictures().is_empty(),
            "a picture is still on the screen"
        );
    }
    pane.quit();
}

#[cfg(target_os = "linux")]
/// The herdr to run [`held_key_herdr`] through.
const HERDR: &str = "VIGIA_HERDR";

#[cfg(target_os = "linux")]
/// CPU time in seconds of every process running the program at `path`.
fn cpu_of(path: &Path) -> f64 {
    let Ok(processes) = std::fs::read_dir("/proc") else {
        return 0.0;
    };
    // SAFETY: no pointers.
    let tick = unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as f64;
    processes
        .flatten()
        .filter(|process| {
            std::fs::read_link(process.path().join("exe")).is_ok_and(|exe| exe == path)
        })
        .filter_map(|process| std::fs::read_to_string(process.path().join("stat")).ok())
        .filter_map(|stat| {
            // User and system time, the 12th and 13th fields after the name.
            let fields = stat.rsplit_once(')')?.1;
            let mut times = fields.split_whitespace().skip(11);
            let user: f64 = times.next()?.parse().ok()?;
            let system: f64 = times.next()?.parse().ok()?;
            Some((user + system) / tick)
        })
        .sum()
}

/// The motion through herdr: what the pane costs a multiplexer that draws
/// every picture again. It prints that and holds no budget.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs a herdr binary, named by VIGIA_HERDR"]
fn held_key_herdr() {
    let herdr = std::env::var_os(HERDR).expect("VIGIA_HERDR names a herdr binary");
    let herdr = std::fs::canonicalize(herdr).expect("the herdr binary");
    let dir = TempDir::new("held-key-herdr");
    scene_bed(&dir);
    let home = TempDir::new("held-key-herdr-home");
    let marks = home.path().join("marks");
    File::create(&marks).expect("the marks");
    // herdr's shell is a program without arguments. The pane starts as herdr
    // does, before herdr can answer what it draws, so it is told.
    let shell = home.path().join("pane.sh");
    let test = std::env::current_exe().expect("this test");
    let script = format!(
        "#!/bin/sh\nexport VIGIA_PICTURES=kitty {CHILD}='{}' {MARKS}='{}'\nexec '{}' {}\n",
        dir.path().display(),
        marks.display(),
        test.display(),
        CHILD_ARGS.join(" ")
    );
    std::fs::write(&shell, script).expect("the pane's script");
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o700)).expect("chmod");
    let config = home.path().join("herdr.toml");
    let settings = format!(
        "onboarding = false\n[terminal]\ndefault_shell = \"{}\"\nshell_mode = \"non_login\"\n\
         kitty_graphics = true\n[update]\nversion_check = false\nmanifest_check = false\n",
        shell.display()
    );
    std::fs::write(&config, settings).expect("herdr's config");
    let with_config = |command: &mut Command| {
        // A herdr this test runs inside must not be the one it stops.
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("HERDR_") {
                command.env_remove(name);
            }
        }
        command
            .env("HERDR_CONFIG_PATH", &config)
            .env("SHELL", &shell);
    };
    let mut command = Command::new(&herdr);
    with_config(&mut command);
    let mut stop = Command::new(&herdr);
    with_config(&mut stop);
    at_home(&mut stop, home.path()).args(["server", "stop"]);
    let pace = Pace {
        rate: MEASURED_RATE,
        command: COMMAND,
    };
    let mut pane = Pane::in_terminal(command, home, marks, Some(pace), SIZE, CELL);
    // Dropped before the pane, whose home it needs.
    let _server = Stopped(stop);
    pane.settle();
    let taken = pane.count('i');
    let (cpu, began) = (cpu_of(&herdr), Instant::now());
    let (from, sent) = pane.play(&motion());
    let to = now();
    let cores = (cpu_of(&herdr) - cpu) / began.elapsed().as_secs_f64();
    pane.settle();
    let marks = pane.marks();
    let inputs = marks.iter().filter(|mark| mark.kind == 'i').count() - taken;
    assert!(inputs > sent.len() / 2, "herdr passed on {inputs} events");
    let [placed, deletes, uploads] = rates(&pane.terminal.seen(), from..=to, to - from);
    eprintln!(
        "herdr: {cores:.2} cores, {inputs} events passed on, and in 10 s {placed:.0} placements, \
         {deletes:.0} deletes and {uploads:.0} uploads"
    );
    assert!(cores > 0.0, "herdr's CPU time was not found");
    assert!(
        placed > 0.0,
        "herdr placed no picture, so this measured text: {:#?}",
        pane.terminal.seen().rows()
    );
}

#[cfg(target_os = "linux")]
/// herdr's server outlives its client, and is asked to stop at the end.
struct Stopped(Command);

#[cfg(target_os = "linux")]
impl Drop for Stopped {
    fn drop(&mut self) {
        let _ = self.0.output();
    }
}
