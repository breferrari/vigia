//! The threads that build pictures: which job runs next, how many at once, and
//! how much memory they may take together.

use std::sync::{Condvar, MutexGuard, PoisonError};

use super::*;

/// What every build under way and every result not yet taken may hold together.
pub(super) const BUDGET: u64 = 256 * 1024 * 1024;
/// The most one job is charged. Two such never run together, and what is left
/// of [`BUDGET`] is for small pictures beside one. A job dearer than this may
/// hold more than it is charged.
pub(super) const LARGE: u64 = 192 * 1024 * 1024;
/// How many times a job that does not fit is passed over for a cheaper one
/// behind it before nothing passes it.
const PASSES: u32 = 8;

/// How many wanted pictures are built at once.
fn width() -> usize {
    let cores = std::thread::available_parallelism().map_or(2, usize::from);
    (cores / 2).clamp(2, 4)
}

/// What a picture is encoded for: the cell, and which picker given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Look {
    /// In device pixels. `None` until the picker is given.
    pub(super) cell: Option<Cell>,
    /// Whether the terminal reported that cell, so an image of whole cells is
    /// drawn at its own pixels.
    pub(super) exact: bool,
    pub(super) picked: u64,
}

/// Why a build ended without a picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Stop {
    /// Nobody wants it now.
    Unwanted,
    /// It takes this many bytes, more than it was charged.
    Dearer(u64),
    /// It cannot be drawn.
    Undrawn,
}

/// What a build checks as it goes.
pub(super) struct Leave<'a> {
    pub(super) charged: u64,
    /// Bytes its panels take, over what its sides do.
    pub(super) panels: u64,
    pub(super) wanted: &'a dyn Fn() -> bool,
    /// Charge this much instead, if the budget has it now.
    pub(super) raise: &'a dyn Fn(u64) -> bool,
}

impl Leave<'_> {
    /// Go on only while somebody wants the picture.
    pub(super) fn wanted(&self) -> Result<(), Stop> {
        (self.wanted)().then_some(()).ok_or(Stop::Unwanted)
    }

    /// Go on only if `sides` bytes, and the panels', are within what it was
    /// charged, or can be now.
    /// It never waits for them: two builds could wait for each other.
    pub(super) fn afford(&self, sides: u64) -> Result<(), Stop> {
        let need = sides + self.panels;
        if need > self.charged && self.charged < LARGE && !(self.raise)(need) {
            return Err(Stop::Dearer(need));
        }
        Ok(())
    }
}

/// Builds one picture with the picker given.
pub(super) type Work = dyn Fn(&Job, &Picker, &Leave<'_>) -> Result<Built, Stop> + Send + Sync;

struct Queued {
    job: Job,
    need: u64,
    passed: u32,
}

struct Running {
    serial: u64,
    key: Arc<Key>,
    look: Look,
    charge: u64,
}

/// A picture built, for the pane to take.
pub(super) struct Finished {
    pub(super) key: Arc<Key>,
    pub(super) look: Look,
    pub(super) built: Built,
    /// What it holds until the pane takes it.
    pub(super) held: u64,
}

#[derive(Default)]
struct State {
    queue: Vec<Queued>,
    /// Each picture the pane wants, by its place: the first is built first.
    wanted: HashMap<Arc<Key>, usize>,
    look: Look,
    running: Vec<Running>,
    done: Vec<Finished>,
    picker: Option<Picker>,
    serial: u64,
    threads: usize,
    closed: bool,
}

impl State {
    fn wants(&self, key: &Arc<Key>, look: Look) -> bool {
        look == self.look && self.wanted.contains_key(key)
    }

    /// Wanted pictures being built. One nobody wants does not hold a place.
    fn building(&self) -> usize {
        self.running
            .iter()
            .filter(|run| self.wants(&run.key, run.look))
            .count()
    }

    fn held(&self) -> u64 {
        self.running.iter().map(|run| run.charge).sum::<u64>()
            + self.done.iter().map(|done| done.held).sum::<u64>()
    }

    /// The next job to build, and the entry that says it runs.
    fn take(&mut self, width: usize) -> Option<(Job, u64, u64, Picker)> {
        if self.queue.is_empty() || self.picker.is_none() || self.building() >= width {
            return None;
        }
        self.queue
            .sort_by_key(|queued| self.wanted.get(&queued.job.key).copied());
        let held = self.held();
        let mut at = None;
        for (n, queued) in self.queue.iter().enumerate() {
            if held == 0 || held + queued.need.min(LARGE) <= BUDGET {
                at = Some(n);
                break;
            }
            if queued.passed >= PASSES {
                break;
            }
        }
        let (at, picker) = (at?, self.picker.clone()?);
        for queued in &mut self.queue[..at] {
            queued.passed += 1;
        }
        let Queued { job, need, .. } = self.queue.remove(at);
        self.serial += 1;
        let charge = need.min(LARGE);
        self.running.push(Running {
            serial: self.serial,
            key: Arc::clone(&job.key),
            look: job.look,
            charge,
        });
        Some((job, self.serial, charge, picker))
    }

    /// Charge the build `serial` for `need` bytes, if the budget has them.
    fn raise(&mut self, serial: u64, need: u64) -> bool {
        let held = self.held();
        let Some(run) = self.running.iter_mut().find(|run| run.serial == serial) else {
            return false;
        };
        let charge = need.min(LARGE).max(run.charge);
        let fits = held - run.charge + charge <= BUDGET;
        if fits {
            run.charge = charge;
        }
        fits
    }

    /// Take in how the build `serial` of `job` ended: what is left to free, and
    /// whether the pane has something to draw.
    fn finish(
        &mut self,
        serial: u64,
        job: Job,
        ended: Result<Built, Stop>,
    ) -> (Option<Built>, bool) {
        self.running.retain(|run| run.serial != serial);
        if !self.wants(&job.key, job.look) {
            return (ended.ok(), false);
        }
        let need = match ended {
            Ok(built) => {
                self.done.push(Finished {
                    // Another protocol's cells are counted at the pixels they
                    // were made from.
                    held: built.stored.max(4 * panels(&job)),
                    key: job.key,
                    look: job.look,
                    built,
                });
                return (None, true);
            }
            Err(Stop::Undrawn) => {
                self.done.push(Finished {
                    held: 0,
                    key: job.key,
                    look: job.look,
                    built: undecoded(),
                });
                return (None, true);
            }
            Err(Stop::Dearer(need)) => need,
            // It left and came back.
            Err(Stop::Unwanted) => price(&job),
        };
        self.queue.push(Queued {
            job,
            need,
            passed: 0,
        });
        (None, false)
    }
}

struct Shared {
    state: Mutex<State>,
    /// Something changed that may let a job start.
    ready: Condvar,
    work: Box<Work>,
    wake: Box<dyn Fn() + Send + Sync>,
    width: usize,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The builders, and the list of what they build. Each ends after its build
/// once this is dropped.
pub(super) struct Pool {
    shared: Arc<Shared>,
}

impl Pool {
    /// A pool that builds with `work` once a picker is given, and calls `wake`
    /// for each picture it hands over. No thread runs until there is a job.
    pub(super) fn new(work: Box<Work>, wake: Box<dyn Fn() + Send + Sync>) -> Self {
        Self::of(width(), work, wake)
    }

    fn of(width: usize, work: Box<Work>, wake: Box<dyn Fn() + Send + Sync>) -> Self {
        Self {
            shared: Arc::new(Shared {
                state: Mutex::default(),
                ready: Condvar::new(),
                work,
                wake,
                width,
            }),
        }
    }

    /// Build with `picker` from here on, and the jobs held for one at `look`.
    pub(super) fn pick(&self, picker: Picker, look: Look) {
        let mut state = self.shared.lock();
        state.picker = Some(picker);
        state.look = look;
        for queued in &mut state.queue {
            queued.job.look = look;
            queued.need = price(&queued.job);
        }
        self.staff(&mut state);
        drop(state);
        self.shared.ready.notify_all();
    }

    /// Want nothing.
    pub(super) fn clear(&self) {
        let mut state = self.shared.lock();
        state.wanted.clear();
        state.queue.clear();
    }

    /// Want exactly `order`, the first soonest, encoded for `look`. A job for
    /// anything else does not start, and a build of anything else is dropped.
    pub(super) fn want(&self, order: &[Arc<Key>], look: Look) {
        let mut state = self.shared.lock();
        let state = &mut *state;
        state.look = look;
        state.wanted.clear();
        for (at, key) in order.iter().enumerate() {
            state.wanted.entry(Arc::clone(key)).or_insert(at);
        }
        let wanted = &state.wanted;
        state
            .queue
            .retain(|queued| queued.job.look == look && wanted.contains_key(&queued.job.key));
        // A build this left unwanted makes room for one that waits.
        if !state.queue.is_empty() {
            self.staff(state);
            self.shared.ready.notify_all();
        }
    }

    /// Whether `key` is waiting, being built or built and not yet taken.
    pub(super) fn holds(&self, key: &Arc<Key>) -> bool {
        let state = self.shared.lock();
        let look = state.look;
        state.queue.iter().any(|queued| queued.job.key == *key)
            || state
                .running
                .iter()
                .any(|run| run.key == *key && run.look == look)
            || state
                .done
                .iter()
                .any(|done| done.key == *key && done.look == look)
    }

    /// Add `job`, whose picture [`Pool::want`] named. `false` when no thread is
    /// there to build it.
    pub(super) fn push(&self, job: Job) -> bool {
        let mut state = self.shared.lock();
        let need = price(&job);
        state.queue.push(Queued {
            job,
            need,
            passed: 0,
        });
        let alive = self.staff(&mut state);
        drop(state);
        self.shared.ready.notify_all();
        alive
    }

    /// What was built since the last call.
    pub(super) fn done(&self) -> Vec<Finished> {
        let done = std::mem::take(&mut self.shared.lock().done);
        if !done.is_empty() {
            // What they held is free for the next job.
            self.shared.ready.notify_all();
        }
        done
    }

    /// Whether nothing waits and nothing is being built, wanted or not.
    pub(super) fn idle(&self) -> bool {
        let state = self.shared.lock();
        state.queue.is_empty() && state.running.is_empty() && state.done.is_empty()
    }

    /// Hand over `finished` as a builder does.
    #[cfg(test)]
    pub(super) fn land(&self, finished: Finished) {
        self.shared.lock().done.push(finished);
    }

    /// Start the threads the queue has work for: one for each picture under
    /// way, up to twice the width while builds nobody wants run on. `false`
    /// when there is none and none can be started, which empties the queue.
    fn staff(&self, state: &mut State) -> bool {
        if state.picker.is_none() {
            return true;
        }
        let room = self.shared.width.saturating_sub(state.building());
        let needed = (state.running.len() + state.queue.len().min(room)).min(self.shared.width * 2);
        while state.threads < needed {
            let shared = Arc::clone(&self.shared);
            let started = std::thread::Builder::new()
                .name(WORKER.to_owned())
                .spawn(move || serve(&shared));
            if started.is_err() {
                break;
            }
            state.threads += 1;
        }
        if state.threads == 0 {
            state.queue.clear();
        }
        state.threads > 0
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        let mut state = self.shared.lock();
        state.closed = true;
        state.wanted.clear();
        drop(state);
        self.shared.ready.notify_all();
    }
}

fn serve(shared: &Shared) {
    let mut state = shared.lock();
    loop {
        if state.closed {
            return;
        }
        let Some((job, serial, charged, picker)) = state.take(shared.width) else {
            state = shared
                .ready
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
            continue;
        };
        drop(state);
        let wanted = || shared.lock().wants(&job.key, job.look);
        let raise = |need| shared.lock().raise(serial, need);
        // Everything one picture takes, decode to encode: a file an agent wrote
        // must not be able to close the pane.
        let ended = vigia_core::caught(|| {
            (shared.work)(
                &job,
                &picker,
                &Leave {
                    charged,
                    panels: panels(&job) * PANEL_PIXEL,
                    wanted: &wanted,
                    raise: &raise,
                },
            )
        })
        .unwrap_or(Err(Stop::Undrawn));
        vigia_core::armed(Stage::Worker);
        let (spent, landed) = shared.lock().finish(serial, job, ended);
        drop(spent);
        shared.ready.notify_all();
        if landed {
            (shared.wake)();
        }
        state = shared.lock();
    }
}

/// What the frame path knows of a side takes to build: an image by its pixels,
/// and a document by its length, which is a guess its build corrects.
pub(super) fn price(job: &Job) -> u64 {
    let sides = || [job.sides.0, job.sides.1].into_iter().flatten();
    let bytes = sides().map(|side| side.bytes).max().unwrap_or(0);
    let of = |format| sides().any(|side| side.format == format);
    // Saturating: a header may claim any size.
    let document = if of(Format::Pdf) {
        PDF_BASE.saturating_add(bytes.saturating_mul(2))
    } else if of(Format::Svg) {
        SVG_BASE.saturating_add(bytes.saturating_mul(SVG_BYTE))
    } else {
        let pixels = |side: ImageSide| u64::from(side.width) * u64::from(side.height);
        let most = sides().map(pixels).max().unwrap_or(0);
        // Four bytes a pixel for each side kept, and for the one being decoded
        // its decoder's own copy too.
        sides()
            .map(|side| pixels(side).saturating_mul(4))
            .fold(most.saturating_mul(8), u64::saturating_add)
            .saturating_add(bytes)
    };
    document.saturating_add(PANEL_PIXEL * panels(job))
}

/// The pixels of every panel `job` draws.
fn panels(job: &Job) -> u64 {
    let (cell_width, cell_height) = job.look.cell.unwrap_or(BEFORE_CELL);
    let cell = u64::from(cell_width) * u64::from(cell_height);
    let slots = job.key.shape.slots.iter();
    slots
        .map(|slot| u64::from(slot.width) * u64::from(slot.rows) * cell)
        .sum()
}

/// What a panel's pixel takes while it is encoded: painted, as RGBA, and as the
/// base64 kept for it.
const PANEL_PIXEL: u64 = 16;
/// What any PDF is charged: its parse, its fonts and one small page.
pub(super) const PDF_BASE: u64 = 48 * 1024 * 1024;
/// What any SVG is charged: its two renders.
pub(super) const SVG_BASE: u64 = 24 * 1024 * 1024;
/// What an SVG's parse and render take for each byte of the larger side.
/// Measured, 34 for a document of short paths.
const SVG_BYTE: u64 = 34;

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    const MIB: u64 = 1024 * 1024;
    const WAIT: Duration = Duration::from_secs(20);

    fn key(name: &str) -> Arc<Key> {
        Arc::new(Key {
            path: name.to_owned(),
            before: None,
            after: Some(1),
            shape: Shape {
                kind: Kind::Added,
                rows: 1,
                slots: Vec::new(),
            },
        })
    }

    /// A pool whose builds wait for [`Bench::end`], and what they did.
    struct Bench {
        pool: Pool,
        look: Look,
        inside: Arc<(Mutex<Inside>, Condvar)>,
        wakes: Arc<AtomicUsize>,
    }

    #[derive(Default)]
    struct Inside {
        /// Every build begun, in order, and what it was charged.
        begun: Vec<(String, u64)>,
        /// How each build may end, once it may.
        ends: HashMap<String, Result<(), Stop>>,
        /// Builds that end when nobody wants them, as between two steps.
        steps: HashSet<String>,
        /// What the builds under way are charged, now and at most.
        held: u64,
        most: u64,
    }

    impl Bench {
        fn new(width: usize) -> Self {
            let inside = Arc::new((Mutex::new(Inside::default()), Condvar::new()));
            let theirs = Arc::clone(&inside);
            let wakes = Arc::new(AtomicUsize::new(0));
            let woken = Arc::clone(&wakes);
            let pool = Pool::of(
                width,
                Box::new(move |job, _, leave| {
                    let (inside, turn) = &*theirs;
                    let name = &job.key.path;
                    let mut state = inside.lock().expect("lock");
                    state.begun.push((name.clone(), leave.charged));
                    state.held += leave.charged;
                    state.most = state.most.max(state.held);
                    turn.notify_all();
                    let ended = loop {
                        if let Some(ended) = state.ends.get(name).copied() {
                            break ended;
                        }
                        if state.steps.contains(name)
                            && let Err(stop) = leave.wanted()
                        {
                            break Err(stop);
                        }
                        state = turn
                            .wait_timeout(state, Duration::from_millis(5))
                            .expect("wait")
                            .0;
                    };
                    state.held -= leave.charged;
                    // Dearer once: the second build is charged what it asked.
                    if let Err(Stop::Dearer(need)) = ended
                        && leave.charged >= need.min(LARGE)
                    {
                        return Ok(undecoded());
                    }
                    ended.map(|()| undecoded())
                }),
                Box::new(move || {
                    woken.fetch_add(1, Ordering::Relaxed);
                }),
            );
            let look = Look {
                cell: Some((1, 1)),
                exact: true,
                picked: 1,
            };
            let bench = Self {
                pool,
                look,
                inside,
                wakes,
            };
            bench.pool.pick(Picker::halfblocks(), look);
            bench
        }

        /// Want `names`, first soonest, and send what is not under way, each an
        /// image that is priced at `mib` MiB.
        fn show(&self, names: &[(&str, u64)]) {
            let keys: Vec<_> = names.iter().map(|(name, _)| key(name)).collect();
            self.pool.want(&keys, self.look);
            for (key, (_, mib)) in keys.iter().zip(names) {
                if !self.pool.holds(key) {
                    let side = ImageSide {
                        format: Format::Png,
                        width: 1,
                        height: 1,
                        bytes: mib * MIB - 12,
                        stamp: 1,
                    };
                    let job = Job {
                        key: Arc::clone(key),
                        sources: Sources {
                            before: None,
                            after: None,
                        },
                        sides: (None, Some(side)),
                        look: self.look,
                    };
                    assert_eq!(price(&job), mib * MIB);
                    assert!(self.pool.push(job), "no thread was started");
                }
            }
        }

        fn end(&self, name: &str, how: Result<(), Stop>) {
            let mut inside = self.inside.0.lock().expect("lock");
            inside.ends.insert(name.to_owned(), how);
            self.inside.1.notify_all();
        }

        fn begun(&self) -> Vec<String> {
            let inside = self.inside.0.lock().expect("lock");
            inside.begun.iter().map(|(name, _)| name.clone()).collect()
        }

        fn until(&self, what: &str, done: impl Fn(&Self) -> bool) {
            let began = Instant::now();
            while !done(self) {
                assert!(began.elapsed() < WAIT, "{what}: {:?}", self.begun());
                std::thread::sleep(Duration::from_millis(1));
            }
        }

        fn begins(&self, names: &[&str]) {
            self.until("the builds did not begin", |bench| {
                bench.begun().len() >= names.len()
            });
            // Two started together may reach the bench in either order.
            let (mut begun, mut names) = (self.begun(), names.to_vec());
            begun.sort();
            names.sort_unstable();
            assert_eq!(begun, names, "the wrong builds began");
        }

        /// Long enough for a build that may start to have started.
        fn rest(&self) {
            std::thread::sleep(Duration::from_millis(50));
        }

        fn landed(&self) -> Vec<String> {
            let done = self.pool.done();
            done.iter().map(|done| done.key.path.clone()).collect()
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            self.pool.clear();
            // No thread waits on for a test that failed.
            let mut inside = self.inside.0.lock().unwrap_or_else(PoisonError::into_inner);
            let names: Vec<String> = inside.begun.iter().map(|(name, _)| name.clone()).collect();
            for name in names {
                inside.ends.entry(name).or_insert(Err(Stop::Undrawn));
            }
        }
    }

    #[test]
    fn newest_beside_slow() {
        let bench = Bench::new(2);
        bench.show(&[("a", 1), ("b", 1)]);
        bench.begins(&["a", "b"]);
        bench.show(&[("c", 1), ("d", 1)]);
        bench.until("a picture waited for ones scrolled away", |bench| {
            bench.begun().len() == 4
        });
        // Twice the width, and no more.
        bench.show(&[("e", 1)]);
        bench.rest();
        assert_eq!(
            bench.begun().len(),
            4,
            "a fifth build began on two builders"
        );
        bench.end("a", Ok(()));
        bench.until("the newest never began", |bench| {
            bench.begun().last().is_some_and(|name| name == "e")
        });
    }

    #[test]
    fn width_holds() {
        let bench = Bench::new(2);
        bench.show(&[("a", 1), ("b", 1), ("c", 1)]);
        bench.begins(&["a", "b"]);
        bench.rest();
        assert_eq!(
            bench.begun().len(),
            2,
            "more were built at once than allowed"
        );
        bench.end("b", Ok(()));
        bench.begins(&["a", "b", "c"]);
    }

    #[test]
    fn unwanted_dropped() {
        let bench = Bench::new(2);
        bench.show(&[("a", 1), ("b", 1)]);
        bench.begins(&["a", "b"]);
        bench.show(&[("b", 1)]);
        bench.end("a", Ok(()));
        bench.until("the build never ended", |bench| {
            bench.pool.shared.lock().running.len() == 1
        });
        bench.rest();
        assert_eq!(bench.landed(), [""; 0], "a picture scrolled away was kept");
        assert_eq!(
            bench.wakes.load(Ordering::Relaxed),
            0,
            "a picture nobody wants woke the pane"
        );
        bench.end("b", Ok(()));
        bench.until("the wanted one woke nobody", |bench| {
            bench.wakes.load(Ordering::Relaxed) == 1
        });
        assert_eq!(bench.landed(), ["b"]);
        assert!(bench.pool.idle());
    }

    #[test]
    fn older_look_dropped() {
        // The same picture at another cell is built beside the old build.
        let mut bench = Bench::new(2);
        bench.show(&[("a", 1)]);
        bench.begins(&["a"]);
        bench.look.cell = Some((2, 2));
        bench.show(&[("a", 1)]);
        bench.begins(&["a", "a"]);
        bench.end("a", Ok(()));
        bench.until("the builds never ended", |bench| {
            bench.pool.shared.lock().running.is_empty()
        });
        let done = bench.pool.done();
        assert_eq!(done.len(), 1, "both builds were kept");
        assert_eq!(done[0].look, bench.look, "the older one was kept");
    }

    #[test]
    fn stops_between_steps() {
        let bench = Bench::new(2);
        let steps = HashSet::from(["a".to_owned()]);
        bench.inside.0.lock().expect("lock").steps = steps;
        bench.show(&[("a", 1)]);
        bench.begins(&["a"]);
        bench.show(&[]);
        bench.until("a build nobody wants ran on", |bench| bench.pool.idle());
        assert_eq!(bench.wakes.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn came_back() {
        // Gone and back while it builds: that build is the picture's.
        let bench = Bench::new(2);
        bench.show(&[("a", 1)]);
        bench.begins(&["a"]);
        bench.show(&[]);
        bench.show(&[("a", 1)]);
        bench.rest();
        assert_eq!(bench.begun(), ["a"], "it was built twice");
        // Back only after its build had noticed it was gone.
        bench.end("a", Err(Stop::Unwanted));
        bench.until("it was not built again", |bench| bench.begun().len() > 1);
        bench.end("a", Ok(()));
        bench.until("it never landed", |bench| bench.landed() == ["a"]);
    }

    #[test]
    fn queue_order() {
        let bench = Bench::new(1);
        bench.show(&[("a", 1), ("b", 1), ("c", 1), ("d", 1)]);
        bench.begins(&["a"]);
        // The view moved: `b` is gone, and `d` is above `c`.
        bench.show(&[("a", 1), ("d", 1), ("c", 1)]);
        for name in ["a", "d", "c"] {
            bench.end(name, Ok(()));
        }
        bench.until("the queue never emptied", |bench| {
            bench.pool.idle() || {
                bench.landed();
                false
            }
        });
        assert_eq!(bench.begun(), ["a", "d", "c"]);
    }

    #[test]
    fn budget_holds() {
        let bench = Bench::new(4);
        // Two large ones never together, and a small one beside one.
        bench.show(&[("big", 900), ("huge", 900), ("mid", 100), ("small", 60)]);
        bench.begins(&["big", "small"]);
        bench.rest();
        bench.begins(&["big", "small"]);
        bench.end("small", Ok(()));
        bench.rest();
        assert_eq!(bench.begun().len(), 2, "the budget was passed");
        bench.end("big", Ok(()));
        bench.begins(&["big", "small", "huge"]);
        bench.end("huge", Ok(()));
        bench.begins(&["big", "small", "huge", "mid"]);
        bench.end("mid", Ok(()));
        bench.until("the last never landed", |bench| {
            bench.pool.shared.lock().running.is_empty()
        });
        let most = bench.inside.0.lock().expect("lock").most;
        assert!(most <= BUDGET, "{} MiB were charged at once", most / MIB);
    }

    #[test]
    fn large_not_passed_forever() {
        let bench = Bench::new(2);
        let runs = |bench: &Bench, name: &str| {
            let state = bench.pool.shared.lock();
            state.running.iter().any(|run| run.key.path == name)
        };
        bench.show(&[("s0", 100)]);
        bench.begins(&["s0"]);
        // One of the small ones is always under way, so the large never fits.
        let mut last = "s0".to_owned();
        for n in 1..=PASSES {
            let name = format!("s{n}");
            bench.show(&[(&last, 100), ("large", 190), (&name, 100)]);
            bench.until("a small one was held back", |bench| runs(bench, &name));
            bench.end(&last, Ok(()));
            bench.until("a small one never ended", |bench| !runs(bench, &last));
            last = name;
        }
        bench.show(&[(&last, 100), ("large", 190), ("late", 100)]);
        bench.rest();
        assert!(!runs(&bench, "late"), "the large one was passed again");
        bench.end(&last, Ok(()));
        bench.until("the large one never began", |bench| runs(bench, "large"));
    }

    #[test]
    fn no_thread_says_so() {
        let bench = Bench::new(0);
        let job = Job {
            key: key("a"),
            sources: Sources {
                before: None,
                after: None,
            },
            sides: (None, None),
            look: bench.look,
        };
        bench.pool.want(&[key("a")], bench.look);
        assert!(!bench.pool.push(job), "a job nobody will build was taken");
        assert!(bench.pool.idle(), "it was left in the queue");
    }

    #[test]
    fn dearer_requeued() {
        let bench = Bench::new(2);
        bench.end("a", Err(Stop::Dearer(500 * MIB)));
        bench.show(&[("a", 1)]);
        bench.until("it never landed", |bench| bench.landed() == ["a"]);
        let begun = bench.inside.0.lock().expect("lock").begun.clone();
        assert_eq!(begun, [("a".to_owned(), MIB), ("a".to_owned(), LARGE)]);
    }

    #[test]
    fn raised_in_place() {
        let mut state = State::default();
        let look = state.look;
        for (serial, charge) in [(1, 50 * MIB), (2, 70 * MIB)] {
            state.running.push(Running {
                serial,
                key: key("a"),
                look,
                charge,
            });
        }
        assert!(!state.raise(1, 500 * MIB), "it was charged past the budget");
        assert_eq!(state.held(), 120 * MIB);
        assert!(state.raise(1, 186 * MIB), "room was refused");
        assert!(!state.raise(2, 71 * MIB), "it was charged past the budget");
        assert_eq!(state.held(), BUDGET);
    }

    #[test]
    fn untaken_counted() {
        // A result the pane has not taken still holds its bytes.
        let bench = Bench::new(2);
        bench.pool.land(Finished {
            key: key("done"),
            look: bench.look,
            built: undecoded(),
            held: 200 * MIB,
        });
        bench.show(&[("a", 100)]);
        bench.rest();
        assert_eq!(bench.begun(), [""; 0], "the budget was passed");
        bench.pool.done();
        bench.begins(&["a"]);
    }

    #[test]
    fn ends_when_dropped() {
        let bench = Bench::new(2);
        bench.show(&[("a", 1), ("b", 1), ("c", 1)]);
        bench.begins(&["a", "b"]);
        let shared = Arc::downgrade(&bench.pool.shared);
        let woken = Arc::clone(&bench.wakes);
        drop(bench);
        let began = Instant::now();
        while shared.strong_count() > 0 {
            assert!(began.elapsed() < WAIT, "a builder outlived the pool");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(
            woken.load(Ordering::Relaxed),
            0,
            "it woke a pane that is gone"
        );
    }

    #[test]
    fn price_per_picture() {
        let side = |format, width, height, bytes| ImageSide {
            format,
            width,
            height,
            bytes,
            stamp: 1,
        };
        let priced = |side: ImageSide| {
            price(&Job {
                key: key("a"),
                sources: Sources {
                    before: None,
                    after: None,
                },
                sides: (Some(side), Some(side)),
                look: Look::default(),
            }) / MIB
        };
        // Against what one build was measured to take.
        assert_eq!(priced(side(Format::Png, 1170, 2532, 0)), 45);
        assert_eq!(priced(side(Format::Jpeg, 4000, 4000, 0)), 244);
        assert_eq!(priced(side(Format::Pdf, 0, 0, MIB)), 50);
        assert_eq!(priced(side(Format::Svg, 100, 100, 4 * MIB)), 160);
        // A header can claim anything, and is priced on the frame path.
        let claimed = side(Format::Png, u32::MAX, u32::MAX, u64::MAX);
        assert_eq!(priced(claimed), u64::MAX / MIB);
    }

    #[test]
    fn svg_charged() {
        let path = std::env::temp_dir().join(format!("vigia-charge-{}.svg", std::process::id()));
        let charged = |body: String| {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24">{body}</svg>"#
            );
            std::fs::write(&path, svg).expect("write");
            let job = Job {
                key: key("a"),
                sources: Sources {
                    before: None,
                    after: Some(Source::File(path.clone())),
                },
                sides: (None, None),
                look: Look::default(),
            };
            let leave = Leave {
                charged: 0,
                panels: 0,
                wanted: &|| true,
                raise: &|_| false,
            };
            match svg_sides(&job, &leave) {
                Err(Stop::Dearer(need)) => need,
                _ => panic!("a build that was charged nothing went on"),
            }
        };
        let shape = r#"<rect width="24" height="24"/>"#;
        let plain = charged(shape.to_owned());
        let nodes = charged(shape.repeat(1001));
        assert_eq!(nodes - plain, 1000 * 1200, "nodes were not charged");
        let layered = charged(format!(
            r#"{}{shape}{}"#,
            r#"<g opacity=".5"><path d="M0 0H24"/>"#.repeat(8),
            "</g>".repeat(8)
        ));
        assert!(
            layered - plain > 8 * 4 * MIB,
            "eight open layers were charged {}",
            layered - plain
        );
        let mut png = Vec::new();
        image::GrayImage::new(1000, 1000)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .expect("encode");
        let image = charged(format!(
            r#"<image width="9" height="9" href="data:image/png;base64,{}"/>"#,
            base64_simd::STANDARD.encode_to_string(png)
        ));
        assert!(
            image - plain >= 8_000_000,
            "an image of a million pixels was charged {}",
            image - plain
        );
        std::fs::remove_file(&path).expect("remove");
    }

    #[test]
    fn panels_charged() {
        // One panel of a million pixels.
        let mut key = Key::clone(&key("a"));
        key.shape.slots = vec![Slot {
            x: 0,
            width: 1000,
            rows: 1000,
        }];
        let look = Look {
            cell: Some((1, 1)),
            ..Look::default()
        };
        let job = Job {
            key: Arc::new(key),
            sources: Sources {
                before: None,
                after: None,
            },
            sides: (None, None),
            look,
        };
        assert_eq!(price(&job), 16_000_000, "the panels were built for free");
        let leave = Leave {
            charged: 16_000_000,
            panels: 16_000_000,
            wanted: &|| true,
            raise: &|_| false,
        };
        assert_eq!(leave.afford(0), Ok(()));
        assert_eq!(leave.afford(1), Err(Stop::Dearer(16_000_001)));
        // Not Kitty, so nothing is stored for it.
        let mut state = State {
            wanted: HashMap::from([(Arc::clone(&job.key), 0)]),
            look,
            ..State::default()
        };
        state.finish(1, job, Ok(undecoded()));
        assert_eq!(state.held(), 4_000_000, "a result was held for free");
    }
}
