//! The pane, driven over a real worktree while an agent works in it. Spec §7.
//! `Pane` copies the loop in `vigia::run`. It does not draw pictures, and leaves out other
//! worktrees, sessions, notes, the upstream count, the update check, alerts on unreadable files,
//! the config file and the terminal.

#[path = "../../vigia-core/tests/support/mod.rs"]
mod support;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use vigia::pictures::{Inks, Pictures};
use vigia::{
    App, Body, Chrome, Config, Deadlines, Glyphs, Pointing, Theme, View, arm_frame, body_layout,
    list_rows_wanted, patience, rediff_in, regions, render, sized, worth_warming,
};
use vigia_core::{
    ChangeKind, Counted, FrameStats, HISTORY_PATHS, HighlightStats, Highlighter, History,
    HistoryStats, Named, Origin, Standing, WARM_FILES, WarmReport, Warmed, WatchOptions,
    WatchStats, Worktree,
};

const TREE: &str = "VIGIA_OBSERVE_TREE";
const SECS: &str = "VIGIA_OBSERVE_SECS";
const STOP: &str = "VIGIA_OBSERVE_STOP";

const DEFAULT_SECS: u64 = 120;

const MAX_SAMPLES: usize = 288;
const MIN_SAMPLES: usize = 12;

const EDGES_US: [u64; 17] = [
    250, 500, 750, 1_000, 1_500, 2_000, 3_000, 4_000, 6_000, 8_000, 12_000, 16_000, 24_000, 32_000,
    48_000, 64_000, 100_000,
];

/// One of [`EDGES_US`], so a breach is a count and not an estimate.
const BUDGET_US: u64 = 16_000;

const WORST: usize = 8;

const DRAIN_CAP: usize = 64;

const AREA: (u16, u16) = (80, 24);

fn env_var<T: std::str::FromStr>(name: &str, fallback: T) -> T {
    std::env::var(name)
        .ok()
        .and_then(|raw| raw.parse().ok())
        .unwrap_or(fallback)
}

fn samples_for(window: Duration) -> usize {
    (window.as_secs() as usize / 2).clamp(MIN_SAMPLES, MAX_SAMPLES)
}

fn tree() -> PathBuf {
    PathBuf::from(std::env::var(TREE).unwrap_or_else(|_| ".".to_owned()))
}

fn tree_name(tree: &Path) -> String {
    if let Some(name) = tree.file_name() {
        return name.to_string_lossy().into_owned();
    }
    if let Ok(resolved) = tree.canonicalize()
        && let Some(name) = resolved.file_name()
    {
        return name.to_string_lossy().into_owned();
    }
    tree.display().to_string()
}

#[derive(Debug, Default, Clone)]
struct Histogram {
    counts: [u64; EDGES_US.len() + 1],
    total: u64,
    max: u64,
    sum: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Interval {
    low: u64,
    high: Option<u64>,
}

impl Histogram {
    fn record(&mut self, cost: Duration) {
        let us = cost.as_micros().min(u128::from(u64::MAX)) as u64;
        let bucket = EDGES_US
            .iter()
            .position(|&edge| us < edge)
            .unwrap_or(EDGES_US.len());
        self.counts[bucket] += 1;
        self.total += 1;
        self.max = self.max.max(us);
        self.sum = self.sum.saturating_add(us);
    }

    fn at_or_over(&self, edge: u64) -> Option<u64> {
        let first = EDGES_US.iter().position(|&e| e == edge)?;
        Some(self.counts[first + 1..].iter().sum())
    }

    fn rank(&self, fraction: f64) -> Option<Interval> {
        if self.total == 0 {
            return None;
        }
        let target = ((fraction * self.total as f64).ceil() as u64).max(1);
        let mut seen = 0;
        for (bucket, &count) in self.counts.iter().enumerate() {
            seen += count;
            if seen >= target {
                return Some(Interval {
                    low: if bucket == 0 { 0 } else { EDGES_US[bucket - 1] },
                    high: EDGES_US.get(bucket).copied(),
                });
            }
        }
        None
    }

    /// Below a hundred frames a p99 is the maximum.
    fn rank_is_max(&self, fraction: f64) -> bool {
        self.total > 0 && ((fraction * self.total as f64).ceil() as u64).max(1) >= self.total
    }

    fn mean(&self) -> Option<u64> {
        (self.total > 0).then(|| self.sum / self.total)
    }

    fn curve(&self) -> String {
        self.counts
            .iter()
            .enumerate()
            .filter(|&(_, &count)| count > 0)
            .map(|(bucket, count)| match EDGES_US.get(bucket) {
                Some(edge) => format!("<{edge}us={count}"),
                None => format!(">={}us={count}", EDGES_US[EDGES_US.len() - 1]),
            })
            .collect::<Vec<_>>()
            .join(",")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cause {
    Tick,
    Worker,
    Deadline,
}

#[derive(Debug, Clone, Copy)]
struct Worst {
    drawn: Drawn,
    at: Duration,
    files: usize,
    rows: usize,
    after: u64,
}

fn offer(worst: &mut Vec<Worst>, candidate: Worst) {
    let at = worst
        .iter()
        .position(|held| candidate.drawn.cost > held.drawn.cost)
        .unwrap_or(worst.len());
    if at >= WORST {
        return;
    }
    worst.insert(at, candidate);
    worst.truncate(WORST);
}

fn median(values: &[u64]) -> Option<u64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    Some(sorted[(sorted.len() - 1) / 2])
}

fn quarters(values: &[u64]) -> Option<[u64; 4]> {
    if values.len() < 4 {
        return None;
    }
    let step = values.len() / 4;
    let mut out = [0u64; 4];
    for (q, slot) in out.iter_mut().enumerate() {
        let start = q * step;
        let end = if q == 3 { values.len() } else { start + step };
        *slot = median(&values[start..end])?;
    }
    Some(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    path: String,
    added: Option<u32>,
    removed: Option<u32>,
}

fn parse_numstat(raw: &str) -> Vec<Row> {
    let mut rows = Vec::new();
    for record in raw.split('\0') {
        let mut parts = record.splitn(3, '\t');
        let (Some(added), Some(removed), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        rows.push(Row {
            path: path.to_owned(),
            added: added.parse().ok(),
            removed: removed.parse().ok(),
        });
    }
    rows.sort_by(|a, b| a.path.cmp(&b.path));
    rows
}

fn parse_porcelain(raw: &str) -> Vec<(String, String)> {
    let mut entries: Vec<(String, String)> = raw
        .split('\0')
        .filter(|entry| entry.len() > 3)
        // A nested repository is listed as a folder even under `-uall`.
        .map(|entry| {
            (
                entry[..2].to_owned(),
                entry[3..].trim_end_matches('/').to_owned(),
            )
        })
        .collect();
    entries.sort_by(|a, b| a.1.cmp(&b.1));
    entries
}

/// Two correct diffs of one edit can differ in length, so `least` is git's shortest.
fn same_change(ours: &Row, least: &Row) -> bool {
    let net = |added: u32, removed: u32| i64::from(added) - i64::from(removed);
    match (ours.added, ours.removed, least.added, least.removed) {
        (Some(added), Some(removed), Some(least_added), Some(least_removed)) => {
            net(added, removed) == net(least_added, least_removed) && added >= least_added
        }
        (None, None, None, None) => true,
        _ => false,
    }
}

fn disagreements(ours: &[Row], theirs: &[Row]) -> Vec<String> {
    let mine: BTreeMap<&str, &Row> = ours.iter().map(|row| (row.path.as_str(), row)).collect();
    let yours: BTreeMap<&str, &Row> = theirs.iter().map(|row| (row.path.as_str(), row)).collect();
    let mut out = Vec::new();
    for (path, row) in &mine {
        match yours.get(path) {
            None => out.push(format!("{path}: vigia has it, git does not")),
            Some(other) if !same_change(row, other) => out.push(format!(
                "{path}: vigia +{} -{}, git at least +{} -{}",
                count(row.added),
                count(row.removed),
                count(other.added),
                count(other.removed)
            )),
            Some(_) => {}
        }
    }
    for path in yours.keys() {
        if !mine.contains_key(path) {
            out.push(format!("{path}: git has it, vigia does not"));
        }
    }
    out
}

fn missing(ours: &BTreeSet<String>, theirs: &BTreeSet<String>, what: &str) -> Vec<String> {
    let mut out: Vec<String> = ours
        .difference(theirs)
        .map(|path| format!("{path}: vigia lists it, {what} does not"))
        .collect();
    out.extend(
        theirs
            .difference(ours)
            .map(|path| format!("{path}: {what} lists it, vigia does not")),
    );
    out
}

fn excluding(rows: &[Row], excluded: &BTreeSet<String>) -> Vec<Row> {
    rows.iter()
        .filter(|row| !excluded.contains(&row.path))
        .cloned()
        .collect()
}

fn count(n: Option<u32>) -> String {
    match n {
        Some(n) => n.to_string(),
        None => "-".to_owned(),
    }
}

fn git(tree: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(tree)
        // Without it the check would refresh the index it is checking.
        .arg("--no-optional-locks")
        .args(args)
        .output()
        .expect("git is on PATH");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

struct Sample {
    at: Duration,
    rss: u64,
    /// Over the last 128 frames, so a breach the histogram keeps can be gone from it.
    readout: Option<Duration>,
    files: usize,
    tracked_diffs: usize,
    tracked_spans: usize,
    tracked_hunks: usize,
    tracked_history: usize,
    body: usize,
}

struct Report {
    tree: String,
    window: Duration,
    step: Duration,
    elapsed: Duration,
    stopped_early: bool,
    samples: Vec<Sample>,
    opening: Duration,
    ticks: u64,
    worker_frames: u64,
    deadline_frames: u64,
    idle_waits: u64,
    failed: u64,
    last_error: Option<String>,
    hist: Histogram,
    worst: Vec<Worst>,
    watch: WatchStats,
    frame: FrameStats,
    ahead: u64,
    highlight: HighlightStats,
    history: HistoryStats,
}

const MIB: f64 = 1024.0 * 1024.0;

fn mib(bytes: u64) -> f64 {
    bytes as f64 / MIB
}

fn ms(us: u64) -> f64 {
    us as f64 / 1000.0
}

fn interval(interval: Option<Interval>) -> String {
    match interval {
        Some(Interval {
            low,
            high: Some(high),
        }) => format!("{:.2}-{:.2}ms", ms(low), ms(high)),
        Some(Interval { low, high: None }) => format!(">={:.2}ms", ms(low)),
        None => "none".to_owned(),
    }
}

impl Report {
    fn rss(&self) -> Vec<u64> {
        self.samples.iter().map(|s| s.rss).collect()
    }

    fn lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        out.push(format!(
            "observe: tree {}, window {:?}, ran {:?}{}, {} samples, {} frames, {} ticks, \
             {} idle waits",
            self.tree,
            self.window,
            self.elapsed,
            if self.stopped_early {
                " (stopped early)"
            } else {
                ""
            },
            self.samples.len(),
            self.hist.total,
            self.ticks,
            self.idle_waits,
        ));
        out.push(format!(
            "observe: opening paint {:.2}ms, not counted below; frames for a tick {}, for a \
             worker {}, for a deadline {}",
            self.opening.as_secs_f64() * 1000.0,
            self.hist.total - self.worker_frames - self.deadline_frames,
            self.worker_frames,
            self.deadline_frames,
        ));
        match self
            .samples
            .windows(2)
            .map(|pair| pair[1].at.saturating_sub(pair[0].at))
            .max()
        {
            Some(widest) => out.push(format!(
                "observe: sample cadence nominal {:?}, widest actual gap {:?}",
                self.step, widest
            )),
            None => out.push("observe: sample cadence has one sample or none".to_owned()),
        }

        out.push(format!(
            "observe: frames at or over I9's {:.0}ms budget: {} of {}, max {:.2}ms, \
             mean {:.2}ms",
            ms(BUDGET_US),
            self.hist
                .at_or_over(BUDGET_US)
                .map(|over| over.to_string())
                .unwrap_or_else(|| "?".to_owned()),
            self.hist.total,
            ms(self.hist.max),
            self.hist.mean().map(ms).unwrap_or(0.0),
        ));
        if self.hist.rank_is_max(0.99) {
            out.push(format!(
                "observe: {} frames is too few for a p99, which at this count is the \
                 maximum above; no percentile is quoted",
                self.hist.total,
            ));
        } else {
            out.push(format!(
                "observe: frame p50 {}, p99 {} (reported, not gated)",
                interval(self.hist.rank(0.50)),
                interval(self.hist.rank(0.99)),
            ));
        }
        out.push(format!("observe: frame curve {}", self.hist.curve()));

        let readouts: Vec<u64> = self
            .samples
            .iter()
            .filter_map(|s| s.readout)
            .map(|d| d.as_micros() as u64)
            .collect();
        match (readouts.iter().max(), median(&readouts)) {
            (Some(&worst), Some(mid)) => out.push(format!(
                "observe: status-bar p99 readout worst {:.2}ms, median {:.2}ms, over {} samples",
                ms(worst),
                ms(mid),
                readouts.len()
            )),
            _ => out.push("observe: status-bar p99 readout never populated".to_owned()),
        }

        for (rank, worst) in self.worst.iter().enumerate() {
            out.push(format!(
                "observe: worst frame {}: {:.2}ms at {:?}, for a {:?}, {} changed files, {} rows, \
                 {} paths in the tick, after {} frames",
                rank + 1,
                worst.drawn.cost.as_secs_f64() * 1000.0,
                worst.at,
                worst.drawn.cause,
                worst.files,
                worst.rows,
                worst.drawn.tick_paths,
                worst.after,
            ));
        }

        let rss = self.rss();
        match (rss.first(), rss.iter().max(), quarters(&rss)) {
            (Some(&first), Some(&peak), Some(q)) => out.push(format!(
                "observe: rss first {:.2} MiB, peak {:.2}, quarters {:.2}, {:.2}, {:.2}, \
                 {:.2} MiB (level only: drift is the soak's gate, over the soak's window)",
                mib(first),
                mib(peak),
                mib(q[0]),
                mib(q[1]),
                mib(q[2]),
                mib(q[3]),
            )),
            _ => out.push(format!(
                "observe: rss from {} samples is too few for a level",
                rss.len()
            )),
        }

        out.push(format!(
            "observe: changed files min {}, max {}; body rows max {}",
            self.samples.iter().map(|s| s.files).min().unwrap_or(0),
            self.samples.iter().map(|s| s.files).max().unwrap_or(0),
            self.samples.iter().map(|s| s.body).max().unwrap_or(0),
        ));
        out.push(format!(
            "observe: tracked diffs max {}, heights max {}, hunks max {}, history max {} of {}",
            self.samples
                .iter()
                .map(|s| s.tracked_diffs)
                .max()
                .unwrap_or(0),
            self.samples
                .iter()
                .map(|s| s.tracked_spans)
                .max()
                .unwrap_or(0),
            self.samples
                .iter()
                .map(|s| s.tracked_hunks)
                .max()
                .unwrap_or(0),
            self.samples
                .iter()
                .map(|s| s.tracked_history)
                .max()
                .unwrap_or(0),
            HISTORY_PATHS,
        ));
        out.push(format!(
            "observe: watch wakeups {}, filtered {}, ticks {} ({:.1}% of wakeups filtered)",
            self.watch.wakeups,
            self.watch.filtered,
            self.watch.ticks,
            100.0 * self.watch.filtered as f64 / self.watch.wakeups.max(1) as f64,
        ));
        out.push(format!(
            "observe: frame computed {}, reused {}, handed over {}, measured {}, waiting {}, probes {}, ahead of the clock {}, {:.2} MiB compared",
            self.frame.computed,
            self.frame.reused,
            self.frame.handed,
            self.frame.measured,
            self.frame.deferred,
            self.frame.probes,
            self.ahead,
            mib(self.frame.bytes),
        ));
        out.push(format!(
            "observe: highlight parsed {}, reused {}, evicted {}, {} lines",
            self.highlight.parsed,
            self.highlight.reused,
            self.highlight.evicted,
            self.highlight.lines,
        ));
        out.push(format!(
            "observe: history recorded {}, evicted {} by cap and {} by window",
            self.history.recorded, self.history.evicted_by_cap, self.history.evicted_by_window,
        ));
        out.push(format!(
            "observe: failed frames {} of {}{}",
            self.failed,
            self.hist.total,
            match &self.last_error {
                Some(e) => format!(", last: {e}"),
                None => String::new(),
            }
        ));
        let curve: Vec<String> = rss.iter().map(|bytes| (bytes / 1024).to_string()).collect();
        out.push(format!("observe: rss KiB = {}", curve.join(",")));
        let files: Vec<String> = self.samples.iter().map(|s| s.files.to_string()).collect();
        out.push(format!("observe: changed files = {}", files.join(",")));
        out
    }

    fn print(&self) {
        for line in self.lines() {
            println!("{line}");
        }
    }
}

enum Wake {
    Moved,
    Named(Named),
    Tick(Vec<String>),
    Worker,
    WatchLost,
}

enum Step {
    Quiet,
    Drew(Drawn),
    WatchLost,
}

#[derive(Debug, Clone, Copy)]
struct Drawn {
    cost: Duration,
    cause: Cause,
    ticks: u64,
    tick_paths: usize,
}

struct Pane<'w> {
    worktree: &'w Worktree,
    app: App,
    frame: vigia_core::Frame<'w>,
    pictures: Pictures,
    batch: Vec<Wake>,
    highlighter: Highlighter,
    history: History,
    theme: Theme,
    area: Rect,
    buffer: Buffer,
    view: View,
    body: Body,
    name: String,
    root: String,
    branch: Option<String>,
    tx: mpsc::Sender<Wake>,
    warming: Option<JoinHandle<WarmReport>>,
    warm_asked: Vec<String>,
    written_since_warm: bool,
    staged: Counted,
    staged_stale: bool,
    staged_owed: bool,
    failed: u64,
    last_error: Option<String>,
}

impl Pane<'_> {
    fn chrome(&self) -> Chrome {
        self.app.chrome(
            &self.name,
            self.branch.as_deref(),
            vigia::Stood {
                standing: &Standing::Current,
                now: 0,
            },
            Pointing::default(),
            self.staged,
            &self.root,
        )
    }

    fn draw(&mut self, now: Instant) {
        self.history.record_sized([], now);
        self.paint();
        if self.app.owes_repaint() {
            self.paint();
        }
    }

    fn paint(&mut self) {
        self.branch = self.worktree.branch();
        let chrome = self.chrome();
        self.body = body_layout(
            self.area,
            &chrome,
            self.frame.files().len(),
            list_rows_wanted(self.frame.files()),
        );
        match self.app.view(
            &mut self.frame,
            &mut self.highlighter,
            &self.history,
            self.body,
        ) {
            Ok(fresh) => self.view = fresh,
            Err(e) => self.fail(&e.to_string()),
        }
        self.pictures.score_pairs(&self.frame);
        self.count_staged();
        let chrome = self.chrome();
        let _regions = regions(self.area, &chrome, &self.view);
        render(
            &mut self.buffer,
            self.area,
            &self.view,
            &self.theme,
            Glyphs::default(),
            &chrome,
        );
    }

    fn count_staged(&mut self) {
        self.staged_owed = false;
        if self.view.files != 0 {
            self.staged_stale = true;
            self.staged = Counted::default();
        } else if std::mem::take(&mut self.staged_stale) {
            let counted = self.worktree.count_framed(Origin::Staged, None);
            self.staged = counted.unwrap_or_default();
            self.staged_owed = self.worktree.count_unweighed();
            self.staged_stale = self.staged_owed;
        }
    }

    fn fail(&mut self, why: &str) {
        self.failed += 1;
        self.last_error = Some(why.to_owned());
        self.app.warn(why);
    }

    fn patience(&self, now: Instant) -> Option<Duration> {
        patience(
            Deadlines {
                ageing: self.history.ages_in(now),
                settling: self.frame.settles_in(SystemTime::now()),
                recount: self.staged_owed,
                ..Deadlines::default()
            },
            now,
        )
    }

    fn step(&mut self, rx: &mpsc::Receiver<Wake>, until: Instant) -> Step {
        let now = Instant::now();
        let left = until.saturating_duration_since(now);
        let clock = self.patience(now).filter(|due| *due < left);
        match rx.recv_timeout(clock.unwrap_or(left)) {
            Ok(wake) => self.turn(Some(wake), rx),
            Err(RecvTimeoutError::Timeout) if clock.is_some() => self.turn(None, rx),
            Err(_) => Step::Quiet,
        }
    }

    fn turn(&mut self, first: Option<Wake>, rx: &mpsc::Receiver<Wake>) -> Step {
        let began = Instant::now();
        let mut cause = match first {
            Some(_) => Cause::Worker,
            None => Cause::Deadline,
        };
        let (mut ticks, mut paths) = (0, 0);
        let mut batch = std::mem::take(&mut self.batch);
        if let Some(first) = first {
            batch.push(first);
            batch.extend(rx.try_iter().take(DRAIN_CAP - 1));
        }
        for wake in batch.drain(..) {
            match wake {
                Wake::Moved => {
                    cause = Cause::Tick;
                    self.worktree.retry_untracked();
                }
                Wake::Named(named) => {
                    cause = Cause::Tick;
                    self.frame.watcher_named(named);
                }
                Wake::Tick(written) => {
                    cause = Cause::Tick;
                    ticks += 1;
                    paths += written.len();
                    self.tick(&written, began);
                }
                Wake::Worker => {}
                Wake::WatchLost => return Step::WatchLost,
            }
        }
        self.batch = batch;
        if let Err(e) = self.frame.advance_if_settled(SystemTime::now()) {
            self.fail(&e.to_string());
        }
        let found = self.pictures.found_pairs();
        if let Err(e) = self.pictures.pair(&mut self.frame, found) {
            self.fail(&e.to_string());
        }
        self.app.sample_memory();
        self.draw(began);
        self.request_colour();
        let cost = began.elapsed();
        self.app.record_frame(cost);
        Step::Drew(Drawn {
            cost,
            cause,
            ticks,
            tick_paths: paths,
        })
    }

    fn tick(&mut self, paths: &[String], began: Instant) {
        self.written_since_warm = true;
        self.staged_stale = true;
        self.history
            .record_sized(sized(self.worktree.workdir(), paths), began);
        self.app.clear_notice();
        match self.frame.advance() {
            Ok(()) => {
                if let Some(path) = paths.last() {
                    self.app.follow(path, &self.frame);
                }
            }
            Err(e) => self.fail(&e.to_string()),
        }
    }

    fn request_colour(&mut self) {
        self.highlighter.parse_ahead(self.warmed());
        if self
            .warming
            .as_ref()
            .is_some_and(|handle| !handle.is_finished())
        {
            return;
        }
        if !worth_warming(
            self.highlighter.wanted(),
            &self.warm_asked,
            self.written_since_warm,
        ) {
            self.warming = None;
            if self.highlighter.wanted().is_empty() {
                self.warm_asked.clear();
                self.written_since_warm = false;
            }
            return;
        }
        self.warm_asked = self.highlighter.wanted().to_vec();
        self.written_since_warm = false;
        self.warm(self.warm_asked.clone());
    }

    fn warm(&mut self, paths: Vec<String>) {
        self.warming = Some(self.highlighter.warm_ahead(
            self.worktree.workdir().to_path_buf(),
            paths,
            Some(self.warmed()),
        ));
    }

    fn warmed(&self) -> Warmed {
        let tx = self.tx.clone();
        Box::new(move || {
            let _ = tx.send(Wake::Worker);
        })
    }

    fn readout(&self) -> Option<Duration> {
        self.chrome().frame
    }
}

impl<'w> Pane<'w> {
    fn open(worktree: &'w Worktree, name: String, tx: mpsc::Sender<Wake>) -> Self {
        let mut frame = worktree.frame();
        arm_frame(&mut frame, &Config::default());
        frame.draw_svg(false);
        frame.advance().expect("the first walk");
        let woken = tx.clone();
        frame.hand_to(rediff_in(worktree.workdir().to_path_buf(), move || {
            let _ = woken.send(Wake::Worker);
        }));
        let mut app = App::new();
        app.draw_pictures(false);
        let inks = Inks {
            canvas: (0, 0, 0),
            changed: (0, 0, 0),
        };
        let scored = tx.clone();
        let pictures = Pictures::unpicked(
            inks,
            Box::new(move || {
                let _ = scored.send(Wake::Worker);
            }),
        );

        let area = Rect::new(0, 0, AREA.0, AREA.1);
        let mut pane = Self {
            worktree,
            app,
            frame,
            pictures,
            batch: Vec::with_capacity(DRAIN_CAP),
            highlighter: Highlighter::new(),
            history: History::new(),
            theme: Theme::default(),
            area,
            buffer: Buffer::empty(area),
            view: View::default(),
            body: Body::default(),
            name,
            root: worktree.workdir().to_string_lossy().into_owned(),
            branch: None,
            tx,
            warming: None,
            warm_asked: Vec::new(),
            written_since_warm: false,
            staged: Counted::default(),
            staged_stale: true,
            staged_owed: false,
            failed: 0,
            last_error: None,
        };
        let files = pane.frame.files().iter().take(WARM_FILES);
        let paths: Vec<String> = files.map(|change| change.path.clone()).collect();
        if !paths.is_empty() {
            pane.warm(paths);
        }
        pane
    }

    fn start(&mut self) -> Duration {
        let began = Instant::now();
        self.draw(began);
        let cost = began.elapsed();
        self.highlighter
            .warm_repository(self.worktree.workdir().to_path_buf(), Some(self.warmed()));
        self.request_colour();
        cost
    }
}

fn drive(
    tree: &Path,
    window: Duration,
    tx: mpsc::Sender<Wake>,
    rx: &mpsc::Receiver<Wake>,
) -> Report {
    let name = tree_name(tree);
    let worktree = Worktree::discover(tree).expect("discover the worktree under observation");
    let mut pane = Pane::open(&worktree, name.clone(), tx);
    let opening = pane.start();

    let stop = std::env::var(STOP).ok().map(PathBuf::from);
    let count = samples_for(window);
    let step = window / count as u32;
    let started = Instant::now();

    let mut samples = Vec::with_capacity(count);
    let (mut ticks, mut idle_waits) = (0u64, 0u64);
    let (mut worker_frames, mut deadline_frames) = (0u64, 0u64);
    let mut hist = Histogram::default();
    let mut worst: Vec<Worst> = Vec::with_capacity(WORST + 1);
    let mut stopped_early = false;

    while samples.len() < count {
        let deadline = started + step * (samples.len() as u32 + 1);
        if Instant::now() >= deadline {
            samples.push(Sample {
                at: started.elapsed(),
                rss: vigia::memory::resident().unwrap_or(0),
                readout: pane.readout(),
                files: pane.frame.files().len(),
                tracked_diffs: pane.frame.tracked(),
                tracked_spans: pane.frame.tracked_spans(),
                tracked_hunks: pane.highlighter.tracked(),
                tracked_history: pane.history.tracked(),
                body: pane.body.diff,
            });
            if stop.as_deref().is_some_and(Path::exists) {
                stopped_early = true;
                break;
            }
            continue;
        }

        let drawn = match pane.step(rx, deadline) {
            Step::Quiet => {
                idle_waits += 1;
                continue;
            }
            Step::WatchLost => {
                stopped_early = true;
                pane.last_error = Some("the watch ended before the window did".to_owned());
                break;
            }
            Step::Drew(drawn) => drawn,
        };
        ticks += drawn.ticks;
        worker_frames += u64::from(drawn.cause == Cause::Worker);
        deadline_frames += u64::from(drawn.cause == Cause::Deadline);
        offer(
            &mut worst,
            Worst {
                drawn,
                at: started.elapsed(),
                files: pane.frame.files().len(),
                rows: pane.view.rows.len(),
                after: hist.total,
            },
        );
        hist.record(drawn.cost);
    }

    Report {
        tree: name,
        window,
        step,
        elapsed: started.elapsed(),
        stopped_early,
        samples,
        opening,
        ticks,
        worker_frames,
        deadline_frames,
        idle_waits,
        failed: pane.failed,
        last_error: pane.last_error,
        hist,
        worst,
        watch: WatchStats::default(),
        frame: pane.frame.stats(),
        ahead: pane.frame.ahead(),
        highlight: pane.highlighter.stats(),
        history: pane.history.stats(),
    }
}

/// Run the built binary from outside `target/`: `cargo test` holds the lock the agent's own
/// builds need, and a running binary in `target/` cannot be linked over.
///
/// ```sh
/// cargo test --release --test observe --no-run
/// cp target/release/deps/observe-*.exe /somewhere/else/
/// VIGIA_OBSERVE_TREE=/path/to/worktree VIGIA_OBSERVE_SECS=7200 \
///   VIGIA_OBSERVE_STOP=/somewhere/else/stop /somewhere/else/observe.exe \
///   --ignored --nocapture observe_a_working_session
/// ```
#[test]
#[ignore = "an instrument: it watches a real worktree for as long as it is asked to"]
fn observe_a_working_session() {
    observe(&tree(), Duration::from_secs(env_var(SECS, DEFAULT_SECS))).print();
}

fn observe(tree: &Path, window: Duration) -> Report {
    let (tx, rx) = mpsc::channel();
    let (armed, arming) = mpsc::channel();
    let root = tree.to_path_buf();
    let ticks = tx.clone();

    let watch = std::thread::spawn(move || {
        let worktree = Worktree::discover(&root).expect("discover for the watch thread");
        let mut watcher = worktree
            .watch(WatchOptions::default())
            .expect("arm the watch");
        // Sent before the first tick, since nothing else can end a blocked `next_tick`.
        let _ = armed.send(watcher.stopper());
        while let Some(tick) = watcher.next_tick() {
            let moved = tick.entries_moved.then_some(Wake::Moved);
            let named = watcher.take_named().map(Wake::Named);
            let written = Some(Wake::Tick(tick.paths));
            for wake in [moved, named, written].into_iter().flatten() {
                let _ = ticks.send(wake);
            }
        }
        let _ = ticks.send(Wake::WatchLost);
        watcher.stats()
    });

    let stopper = arming.recv().expect("the watch arms before it ticks");
    let mut report = drive(tree, window, tx, &rx);
    stopper.stop();
    report.watch = watch.join().expect("the watch thread");
    report
}

fn lasting(first: Vec<String>, again: &[String]) -> Vec<String> {
    let path = |line: &str| line.split(": ").next().map(str::to_owned);
    let still: BTreeSet<_> = again.iter().map(|line| path(line)).collect();
    first
        .into_iter()
        .filter(|line| still.contains(&path(line)))
        .collect()
}

fn longer(ours: &[Row], least: &[Row]) -> Vec<String> {
    let least: BTreeMap<&str, &Row> = least.iter().map(|row| (row.path.as_str(), row)).collect();
    ours.iter()
        .filter_map(|row| {
            let other = least.get(row.path.as_str())?;
            (same_change(row, other) && row.added > other.added).then(|| {
                format!(
                    "{}: vigia +{}, git's shortest +{}",
                    row.path,
                    count(row.added),
                    count(other.added)
                )
            })
        })
        .collect()
}

struct Sweep {
    listed: usize,
    compared: usize,
    untracked: usize,
    undiffable: Vec<String>,
    longer: Vec<String>,
    disagreements: Vec<String>,
}

fn sweep(tree: &Path) -> Sweep {
    let worktree = Worktree::discover(tree).expect("discover the worktree under observation");
    let mut frame = worktree.frame();
    // git pairs no moved file whose new name is untracked, so neither side does.
    frame.track_renames(false);
    frame.draw_svg(false);
    frame.advance().expect("the walk");

    let listed: Vec<(String, ChangeKind)> = frame
        .files()
        .iter()
        .map(|change| (change.path.clone(), change.kind.clone()))
        .collect();

    let mut ours = Vec::new();
    let mut undiffable = Vec::new();
    for (index, (path, kind)) in listed.iter().enumerate() {
        let submodule = tree.join(path).is_dir();
        if submodule || matches!(kind, ChangeKind::Conflict | ChangeKind::TypeChange) {
            undiffable.push(path.clone());
            continue;
        }
        let (_, diff) = frame.diff(index).expect("diff a changed file");
        ours.push(Row {
            path: path.clone(),
            added: (!diff.binary).then_some(diff.added),
            removed: (!diff.binary).then_some(diff.removed),
        });
    }

    let numstat = parse_numstat(&git(
        tree,
        &[
            "diff",
            "--no-renames",
            "--diff-algorithm=minimal",
            "--numstat",
            "-z",
        ],
    ));
    let status = git(
        tree,
        &["status", "--porcelain", "-z", "-uall", "--no-renames"],
    );
    let mut porcelain = parse_porcelain(&status);
    // The second column is the worktree's: blank is a change that is only staged.
    porcelain.retain(|(status, _)| !status.ends_with(' '));

    let untracked: BTreeSet<String> = porcelain
        .iter()
        .filter(|(status, _)| status.starts_with('?'))
        .map(|(_, path)| path.clone())
        .collect();
    // Left out on both sides, so leaving one out cannot hide a disagreement.
    let excluded: BTreeSet<String> = untracked
        .iter()
        .cloned()
        .chain(undiffable.iter().cloned())
        .collect();
    let mine = excluding(&ours, &excluded);
    let theirs = excluding(&numstat, &excluded);

    let mut found = disagreements(&mine, &theirs);
    let listed_paths: BTreeSet<String> = listed.iter().map(|(path, _)| path.clone()).collect();
    let status_paths: BTreeSet<String> = porcelain.iter().map(|(_, path)| path.clone()).collect();
    found.extend(missing(&listed_paths, &status_paths, "git status"));
    Sweep {
        listed: listed_paths.len(),
        compared: mine.len(),
        untracked: untracked.len(),
        undiffable,
        longer: longer(&mine, &theirs),
        disagreements: found,
    }
}

#[test]
#[ignore = "an instrument: it sweeps a real worktree against git"]
fn observe_the_diff_against_git() {
    let mut found = sweep(&tree());
    if !found.disagreements.is_empty() {
        // The tree can move between vigia's reading and git's.
        let again = sweep(&tree()).disagreements;
        found.disagreements = lasting(found.disagreements, &again);
    }
    let sweep = found;
    println!(
        "oracle: {} changed paths, {} compared against numstat, {} untracked and listed only, \
         {} not line-diffable",
        sweep.listed,
        sweep.compared,
        sweep.untracked,
        sweep.undiffable.len(),
    );
    if !sweep.undiffable.is_empty() {
        println!("oracle: not line-diffable: {}", sweep.undiffable.join(", "));
    }
    for line in &sweep.longer {
        println!("oracle: longer than git's shortest: {line}");
    }
    for line in &sweep.disagreements {
        println!("oracle: DISAGREEMENT {line}");
    }
    if sweep.disagreements.is_empty() {
        println!("oracle: agrees with git on every changed path");
    }
}

mod wiring {
    use super::*;
    use support::Scratch;
    use vigia::{Action, TRACK_SCALE};

    fn opened(worktree: &Worktree) -> (Pane<'_>, mpsc::Receiver<Wake>) {
        let (tx, rx) = mpsc::channel();
        let mut pane = Pane::open(worktree, "observe".to_owned(), tx);
        if let Some(warming) = pane.warming.take() {
            warming.join().expect("the warmer thread");
        }
        (pane, rx)
    }

    const TEST_LIMIT: Duration = Duration::from_secs(60);

    fn added(pane: &Pane<'_>) -> Option<u32> {
        pane.view.churn.map(|churn| churn.added)
    }

    /// Names no file, so the churn window arms no clock that could stand in for another.
    fn empty_tick() -> Wake {
        Wake::Tick(Vec::new())
    }

    fn step_until(
        pane: &mut Pane<'_>,
        rx: &mpsc::Receiver<Wake>,
        what: &str,
        done: impl Fn(&Pane<'_>) -> bool,
    ) {
        let until = Instant::now() + support::ceiling(TEST_LIMIT);
        while !done(pane) {
            assert!(
                matches!(pane.step(rx, until), Step::Drew(_)),
                "{what}: {:?}",
                pane.last_error
            );
        }
    }

    #[test]
    fn late_grammar_colours() {
        let scratch = Scratch::new("observe-late-grammar");
        scratch.write("notes.txt", "one\n");
        scratch.commit_all("base");
        let worktree = scratch.worktree();
        let (mut pane, rx) = opened(&worktree);
        pane.start();

        scratch.write("late.py", "def late():\n    return 1\n");
        pane.tx.send(empty_tick()).expect("send");
        step_until(&mut pane, &rx, "the tick drew nothing", |pane| {
            pane.view.files == 1
        });
        step_until(&mut pane, &rx, "the new grammar never compiled", |pane| {
            pane.highlighter.wanted().is_empty() && pane.highlighter.stats().lines > 0
        });
    }

    #[test]
    fn clean_tree_warms() {
        let scratch = Scratch::new("observe-clean-warm");
        scratch.write("src/main.rs", "fn main() {}\n");
        scratch.commit_all("base");
        let worktree = scratch.worktree();
        let (mut pane, rx) = opened(&worktree);
        pane.start();
        assert!(
            matches!(
                rx.recv_timeout(support::ceiling(TEST_LIMIT)),
                Ok(Wake::Worker)
            ),
            "the repository's own grammars were not compiled"
        );
    }

    #[test]
    fn settle_wakes_loop() {
        let scratch = Scratch::new("observe-settle");
        scratch.write("a.txt", "");
        scratch.commit_all("base");
        let worktree = scratch.worktree();
        let (mut pane, rx) = opened(&worktree);
        pane.draw(Instant::now());

        scratch.write("a.txt", "a line of text\n".repeat(4_000));
        pane.tx.send(empty_tick()).expect("send");
        step_until(&mut pane, &rx, "the file was never counted", |pane| {
            added(pane) == Some(4_000)
        });
        let settles = |pane: &Pane<'_>| pane.frame.settles_in(SystemTime::now());
        assert!(
            settles(&pane).is_some(),
            "the worker read a young file and armed no clock"
        );
        step_until(&mut pane, &rx, "no wake at the margin's end", |pane| {
            settles(pane).is_none()
        });
    }

    #[test]
    fn large_file_leaves_frame() {
        let scratch = Scratch::new("observe-large");
        scratch.write("large.txt", "");
        scratch.commit_all("base");
        scratch.write("large.txt", "a line of text\n".repeat(4_000));
        let worktree = scratch.worktree();
        let (mut pane, rx) = opened(&worktree);
        pane.frame.worker().expect("a worker").hold(true);
        pane.draw(Instant::now());
        assert!(
            pane.frame.stats().handed > 0 && pane.frame.stats().computed == 0,
            "the frame diffed the large file itself"
        );

        while rx.try_recv().is_ok() {}
        pane.frame.worker().expect("a worker").hold(false);
        step_until(&mut pane, &rx, "the worker's diff was not drawn", |pane| {
            added(pane) == Some(4_000)
        });
    }

    #[test]
    fn deep_rows_colour() {
        let scratch = Scratch::new("observe-deep");
        scratch.write("deep.rs", "");
        scratch.commit_all("base");
        scratch.write("deep.rs", support::generated(4_000, "f"));
        let worktree = scratch.worktree();
        let (mut pane, rx) = opened(&worktree);
        pane.start();
        step_until(&mut pane, &rx, "the file was never counted", |pane| {
            added(pane) == Some(4_000)
        });

        let height = pane.body.diff;
        let jump = Action::DiffTo(TRACK_SCALE / 100 * 90);
        pane.app.apply(jump, &mut pane.frame, height).expect("jump");
        pane.turn(None, &rx);
        step_until(&mut pane, &rx, "the rows there stayed plain", |pane| {
            pane.highlighter.stats().lines > 3_000
        });
    }

    #[test]
    fn large_rename_pairs() {
        let scratch = Scratch::new("observe-rename");
        let mut state = 7u64;
        let mut bytes: Vec<u8> = (0..2 * 1024 * 1024)
            .map(|_| {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1);
                (state >> 56) as u8
            })
            .collect();
        scratch.write("old.bin", &bytes);
        scratch.commit_all("base");
        scratch.remove("old.bin");
        bytes.truncate(1536 * 1024);
        scratch.write("new.bin", &bytes);
        let worktree = scratch.worktree();
        let (mut pane, rx) = opened(&worktree);
        pane.start();
        step_until(&mut pane, &rx, "the move was never paired", |pane| {
            pane.frame.files().len() == 1
        });
    }

    #[test]
    fn clean_tree_counts_staged() {
        let scratch = Scratch::new("observe-staged-count");
        scratch.write("a.txt", "one\n");
        scratch.commit_all("base");
        scratch.write("a.txt", "two\n");
        scratch.git(&["add", "a.txt"]);
        let worktree = scratch.worktree();
        let (mut pane, _rx) = opened(&worktree);
        pane.start();
        assert_eq!(pane.staged.shown, 1, "the staged run was not counted");
    }

    #[test]
    fn burst_draws_once() {
        let scratch = Scratch::new("observe-burst");
        scratch.write("a.txt", "one\n");
        scratch.commit_all("base");
        let worktree = scratch.worktree();
        let (mut pane, rx) = opened(&worktree);
        scratch.write("a.txt", "two\n");
        for _ in 0..3 {
            pane.tx.send(empty_tick()).expect("send");
        }
        let Step::Drew(drawn) = pane.step(&rx, Instant::now() + support::ceiling(TEST_LIMIT))
        else {
            panic!("three ticks drew nothing");
        };
        assert_eq!((drawn.cause, drawn.ticks), (Cause::Tick, 3));
        assert!(rx.try_iter().all(|wake| matches!(wake, Wake::Worker)));
    }

    fn agrees(scratch: &Scratch, listed: usize) {
        let sweep = sweep(scratch.root());
        assert_eq!(sweep.disagreements, Vec::<String>::new());
        assert_eq!(sweep.listed, listed, "the sweep compared something else");
    }

    #[test]
    fn untracked_folder_agrees() {
        let scratch = Scratch::new("observe-untracked");
        scratch.write("a.txt", "one\n");
        scratch.commit_all("base");
        scratch.write("new/b.txt", "b\n");
        scratch.write("new/deep/c.txt", "c\n");
        agrees(&scratch, 2);
    }

    #[test]
    fn nested_repository_agrees() {
        let scratch = Scratch::new("observe-nested");
        scratch.write("a.txt", "one\n");
        scratch.commit_all("base");
        scratch.write("inner/b.txt", "b\n");
        scratch.git(&["init", "-q", "inner"]);
        agrees(&scratch, 1);
    }

    #[test]
    fn moved_submodule_skipped() {
        let scratch = Scratch::new("observe-submodule");
        scratch.write("a.txt", "one\n");
        scratch.commit_all("base");
        scratch.git(&["init", "-q", "lib"]);
        scratch.configure("lib");
        scratch.git(&["-C", "lib", "commit", "-q", "--allow-empty", "-m", "one"]);
        scratch.git(&["add", "lib"]);
        scratch.git(&["commit", "-q", "-m", "submodule"]);
        scratch.git(&["-C", "lib", "commit", "-q", "--allow-empty", "-m", "two"]);
        agrees(&scratch, 1);
    }

    #[test]
    fn staged_file_skipped() {
        let scratch = Scratch::new("observe-staged");
        scratch.write("a.txt", "one\n");
        scratch.write("b.txt", "one\n");
        scratch.commit_all("base");
        scratch.write("a.txt", "two\n");
        scratch.write("b.txt", "two\n");
        scratch.git(&["add", "a.txt", "b.txt"]);
        scratch.write("b.txt", "two\nthree\n");
        agrees(&scratch, 1);
    }

    #[test]
    fn moved_file_agrees() {
        let scratch = Scratch::new("observe-moved");
        scratch.write("a.txt", support::generated(20, "a"));
        scratch.commit_all("base");
        std::fs::rename(scratch.path_of("a.txt"), scratch.path_of("b.txt")).expect("move");
        agrees(&scratch, 2);
    }

    #[test]
    fn svg_counts_agree() {
        let scratch = Scratch::new("observe-svg");
        scratch.write("a.svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"/>\n");
        scratch.commit_all("base");
        scratch.write(
            "a.svg",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>\n",
        );
        agrees(&scratch, 1);
    }

    #[test]
    fn one_draw_settles_the_repaint_debt_and_colours_the_frame() {
        let scratch = Scratch::new("observe-wiring");
        scratch.write("src/main.rs", "fn main() {\n    let x = 1;\n}\n");
        scratch.commit_all("base");
        scratch.write(
            "src/main.rs",
            "fn main() {\n    let x = 2;\n    let y = 3;\n}\n",
        );

        let worktree = scratch.worktree();
        let (mut pane, _wakes) = opened(&worktree);
        assert!(
            !pane.app.owes_repaint(),
            "nothing is owed before the first collect"
        );

        pane.draw(Instant::now());

        assert_eq!(pane.failed, 0, "the draw failed: {:?}", pane.last_error);
        assert!(
            !pane.app.owes_repaint(),
            "one draw must settle the debt it raises, or the harness times the \
             plain half of a frame the reader sees painted twice"
        );
        assert!(
            pane.highlighter.stats().lines > 0,
            "the coloured pass never ran, so this frame is the plain one and the \
             grammar compile landed on some later frame instead"
        );
        assert!(
            !pane.view.rows.is_empty(),
            "a frame over a changed file drew nothing, so what the two \
             assertions above measured was an empty screen"
        );
    }

    #[test]
    fn every_tree_draws_its_branch_because_the_header_names_it() {
        for (name, dirty) in [
            ("observe-branch-clean", false),
            ("observe-branch-dirty", true),
        ] {
            let scratch = Scratch::new(name);
            scratch.write("src/main.rs", "fn main() {}\n");
            scratch.commit_all("base");
            if dirty {
                scratch.write("src/main.rs", "fn main() { let x = 1; }\n");
            }

            let worktree = scratch.worktree();
            let (mut pane, _wakes) = opened(&worktree);
            assert_eq!(
                pane.frame.files().is_empty(),
                !dirty,
                "{name} is not in the state this case is about"
            );

            pane.draw(Instant::now());

            assert_eq!(
                pane.failed, 0,
                "{name}: the draw failed: {:?}",
                pane.last_error
            );
            assert_eq!(
                pane.branch,
                worktree.branch(),
                "{name}: the header names the branch on every frame, so every \
                 frame pays the read, and a harness that skipped it would \
                 under-measure them"
            );
            assert!(
                pane.branch.is_some(),
                "{name}: the fixture has a commit on a named branch, so a `None` \
                 here means the assertion above compared two nothings"
            );
        }
    }
}

mod statistic {
    use super::*;

    fn hist_of(us: &[u64]) -> Histogram {
        let mut hist = Histogram::default();
        for &v in us {
            hist.record(Duration::from_micros(v));
        }
        hist
    }

    fn frame(us: u64) -> Worst {
        Worst {
            drawn: Drawn {
                cost: Duration::from_micros(us),
                cause: Cause::Tick,
                ticks: 1,
                tick_paths: 0,
            },
            at: Duration::ZERO,
            files: 0,
            rows: 0,
            after: 0,
        }
    }

    #[test]
    fn a_sample_lands_in_the_bucket_whose_upper_bound_it_is_under() {
        let hist = hist_of(&[0, 249, 250, 999, 1_000, 15_999, 16_000, 1_000_000]);
        assert_eq!(hist.counts[0], 2, "0 and 249 are under the first edge");
        assert_eq!(hist.total, 8);
        assert_eq!(hist.max, 1_000_000);
        assert_eq!(
            hist.counts[EDGES_US.len()],
            1,
            "a second-scale outlier lands in the open-topped bucket rather than \
             being clamped into the one below it"
        );
        assert_eq!(hist.counts.iter().sum::<u64>(), hist.total);
    }

    #[test]
    fn the_budget_edge_is_a_boundary_so_over_budget_is_a_count_rather_than_an_estimate() {
        let hist = hist_of(&[15_999, 16_000, 16_001, 500_000]);
        assert_eq!(
            hist.at_or_over(BUDGET_US),
            Some(3),
            "16000us itself is at budget and counts; 15999 does not"
        );
        assert_eq!(
            hist.at_or_over(BUDGET_US + 1),
            None,
            "a threshold that is not a bucket edge has no exact answer here, and \
             refusing is the only honest one"
        );
    }

    #[test]
    fn a_percentile_reports_an_interval_and_the_interval_contains_the_true_value() {
        let mut values: Vec<u64> = vec![800; 99];
        values.push(50_000);
        let hist = hist_of(&values);

        let mut sorted = values.clone();
        sorted.sort_unstable();
        let true_p99 = sorted[((0.99 * 100.0f64).ceil() as usize) - 1];

        let got = hist.rank(0.99).expect("a percentile over 100 samples");
        assert!(
            got.low <= true_p99 && got.high.is_some_and(|high| true_p99 < high),
            "the true p99 {true_p99} is not inside {got:?}"
        );
        assert_eq!(
            hist.rank(1.0),
            Some(Interval {
                low: 48_000,
                high: Some(64_000)
            }),
            "the top rank is the bucket the outlier fell in"
        );
        assert_eq!(hist_of(&[]).rank(0.99), None, "no frames, no percentile");
    }

    #[test]
    fn a_p99_is_the_maximum_below_a_hundred_frames_and_the_report_is_told_so() {
        assert!(hist_of(&[800; 99]).rank_is_max(0.99), "99 frames");
        assert!(!hist_of(&[800; 100]).rank_is_max(0.99), "100 frames");
        assert!(
            hist_of(&[800; 55]).rank_is_max(0.99),
            "the window that found it"
        );
        assert!(
            !hist_of(&[]).rank_is_max(0.99),
            "no frames is not a maximum"
        );
        assert!(!hist_of(&[800; 55]).rank_is_max(0.50));
    }

    #[test]
    fn the_retained_worst_frames_keep_the_worst_frame() {
        for at in [0usize, 20, 39] {
            let mut costs: Vec<u64> = (1..=40).collect();
            costs[at] = 9_999;
            let mut worst = Vec::new();
            for cost in costs {
                offer(&mut worst, frame(cost));
            }
            assert_eq!(worst.len(), WORST, "the keeper is bounded");
            assert_eq!(
                worst[0].drawn.cost,
                Duration::from_micros(9_999),
                "the worst frame survived arriving at index {at}"
            );
            assert!(
                worst
                    .windows(2)
                    .all(|pair| pair[0].drawn.cost >= pair[1].drawn.cost),
                "kept biggest first"
            );
        }
    }

    #[test]
    fn a_binary_numstat_row_reads_as_binary_rather_than_as_no_change() {
        assert_eq!(
            parse_numstat("-\t-\tassets/preview.png\u{0}"),
            vec![Row {
                path: "assets/preview.png".to_owned(),
                added: None,
                removed: None,
            }],
            "a `-` is a refusal to count and must not become a zero, or every \
             binary file agrees with a diff nobody took"
        );
    }

    #[test]
    fn porcelain_keeps_status() {
        assert_eq!(
            parse_porcelain("A  src/new.rs\u{0}?? scratch.txt\u{0} M SPEC.md\u{0}"),
            vec![
                (" M".to_owned(), "SPEC.md".to_owned()),
                ("??".to_owned(), "scratch.txt".to_owned()),
                ("A ".to_owned(), "src/new.rs".to_owned()),
            ],
            "a status or a path was lost"
        );
    }

    #[test]
    fn longer_diff_agrees() {
        let row = |added, removed| Row {
            path: "a".to_owned(),
            added,
            removed,
        };
        let least = row(Some(3), Some(1));
        for (ours, agrees, why) in [
            (
                row(Some(5), Some(3)),
                true,
                "a longer diff of the same edit",
            ),
            (row(Some(2), Some(0)), false, "shorter than the shortest"),
            (row(Some(5), Some(1)), false, "another net"),
            (row(None, None), false, "binary on one side"),
        ] {
            assert_eq!(same_change(&ours, &least), agrees, "{why}");
        }
    }

    #[test]
    fn longer_diff_shown() {
        let row = |added, removed| Row {
            path: "a".to_owned(),
            added: Some(added),
            removed: Some(removed),
        };
        let least = [row(1, 1)];
        assert_eq!(
            longer(&[row(1_000, 1_000)], &least),
            ["a: vigia +1000, git's shortest +1"]
        );
        assert!(longer(&least, &least).is_empty(), "an equal diff was shown");
    }

    #[test]
    fn moving_disagreement_kept() {
        let first = vec![
            "a: vigia +1 -0, git at least +2 -0".to_owned(),
            "b: vigia has it, git does not".to_owned(),
        ];
        let again = ["a: vigia +3 -0, git at least +4 -0".to_owned()];
        assert_eq!(lasting(first.clone(), &again), first[..1]);
    }

    #[test]
    fn a_disagreement_is_reported_in_both_directions() {
        let ours = vec![
            Row {
                path: "a".to_owned(),
                added: Some(1),
                removed: Some(0),
            },
            Row {
                path: "only-ours".to_owned(),
                added: Some(2),
                removed: Some(2),
            },
        ];
        let theirs = vec![
            Row {
                path: "a".to_owned(),
                added: Some(9),
                removed: Some(0),
            },
            Row {
                path: "only-theirs".to_owned(),
                added: Some(1),
                removed: Some(1),
            },
        ];
        let found = disagreements(&ours, &theirs);
        assert_eq!(found.len(), 3, "one count and one path each way: {found:?}");
        assert!(
            found
                .iter()
                .any(|line| line == "a: vigia +1 -0, git at least +9 -0")
        );
        assert!(
            found
                .iter()
                .any(|line| line == "only-ours: vigia has it, git does not")
        );
        assert!(
            found
                .iter()
                .any(|line| line == "only-theirs: git has it, vigia does not"),
            "a one-directional sweep reads exactly like a two-directional one \
             when it comes back clean"
        );
    }

    #[test]
    fn a_missing_path_is_reported_in_both_directions_too() {
        let ours: BTreeSet<String> = ["a".to_owned(), "ours".to_owned()].into();
        let theirs: BTreeSet<String> = ["a".to_owned(), "theirs".to_owned()].into();
        assert_eq!(
            missing(&ours, &theirs, "git status"),
            vec![
                "ours: vigia lists it, git status does not".to_owned(),
                "theirs: git status lists it, vigia does not".to_owned(),
            ]
        );
    }

    #[test]
    fn identical_sides_report_no_disagreement() {
        let rows = vec![
            Row {
                path: "a".to_owned(),
                added: Some(1),
                removed: Some(0),
            },
            Row {
                path: "b".to_owned(),
                added: None,
                removed: None,
            },
        ];
        assert!(
            disagreements(&rows, &rows).is_empty(),
            "two identical descriptions of one worktree disagree about nothing, \
             binary rows included"
        );
        let paths: BTreeSet<String> = ["a".to_owned(), "b".to_owned()].into();
        assert!(missing(&paths, &paths, "git status").is_empty());
    }

    fn thin_report() -> Report {
        Report {
            tree: "vigia.a".to_owned(),
            window: Duration::from_secs(7200),
            step: Duration::from_secs(25),
            elapsed: Duration::from_secs(650),
            stopped_early: true,
            samples: (0..4)
                .map(|n| Sample {
                    at: Duration::from_secs(25 * n),
                    rss: 46_000_000 + n * 1024,
                    readout: Some(Duration::from_micros(1_600)),
                    files: 2,
                    tracked_diffs: 2,
                    tracked_spans: 2,
                    tracked_hunks: 3,
                    tracked_history: 4,
                    body: 20,
                })
                .collect(),
            opening: Duration::from_millis(5),
            ticks: 6,
            worker_frames: 0,
            deadline_frames: 0,
            idle_waits: 26,
            failed: 0,
            last_error: None,
            hist: hist_of(&[1_600, 7_200, 9_890, 12_130, 53_010, 93_090]),
            worst: Vec::new(),
            watch: WatchStats {
                wakeups: 14_470,
                filtered: 14_435,
                ticks: 6,
            },
            frame: FrameStats::default(),
            ahead: 0,
            highlight: HighlightStats::default(),
            history: HistoryStats::default(),
        }
    }

    #[test]
    fn a_run_that_measured_nothing_says_so_rather_than_printing_a_percentile() {
        let lines = thin_report().lines();
        let page = lines.join("\n");
        assert!(
            page.contains("too few for a p99"),
            "six frames must reach a reader as no percentile: {page}"
        );
        assert!(
            !page.contains("frame p50"),
            "and the percentile line must not also be there: {page}"
        );
        assert!(page.contains("at or over I9's 16ms budget: 2 of 6"));
        assert!(page.contains("max 93.09ms"));
        assert!(
            page.contains("nominal 25s"),
            "a run stopped early still knows what it planned: {page}"
        );
    }

    #[test]
    fn a_report_with_frames_to_spare_does_quote_its_percentile() {
        let mut report = thin_report();
        report.hist = hist_of(&[800; 200]);
        let page = report.lines().join("\n");
        assert!(page.contains("frame p50"), "{page}");
        assert!(!page.contains("too few for a p99"), "{page}");
    }

    #[test]
    fn quarter_medians_need_four_quarters_and_take_the_lower_middle() {
        assert_eq!(
            quarters(&[1, 2, 3]),
            None,
            "three samples are not four quarters"
        );
        assert_eq!(
            quarters(&[10, 12, 20, 22, 30, 32, 40, 42]),
            Some([10, 20, 30, 40]),
            "the lower of two middles, so every printed figure is a sample that \
             was actually taken"
        );
        assert_eq!(median(&[]), None);
    }
}
