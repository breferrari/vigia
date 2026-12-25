//! The worker that diffs the files a paint has no time for.

use std::any::Any;
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use crate::breadth::{Breadths, Gauge};
use crate::change::{FileChange, Origin, PathKey};
use crate::compared::{Compared, Unread};
use crate::error::Result;
use crate::frame::{Cache, Fingerprint, fingerprint};
use crate::hunk::{FileDiff, Outline};
use crate::picture::Picture;
use crate::worktree::Worktree;

/// The size past which a changed file is diffed by the worker, both sides
/// added. Set by the worst diff measured: cost can grow with the square of size.
#[doc(hidden)]
pub const HANDED_BYTES: u64 = 16 * 1024;

/// How long one paint waits for the worker, over every file it draws. An
/// ordinary edit of a large file lands inside it, and is never seen stale.
#[doc(hidden)]
pub const HANDED_WAIT: Duration = Duration::from_millis(5);

/// How long one paint reads again the files it has read before. Past it, the
/// rest of them go to the worker, whatever their size. Asked before each file, so the last one can overrun it
/// by the worst diff at [`HANDED_BYTES`]. Apart from [`HANDED_WAIT`], or a paint
/// that waited for a large file would leave every small one to a busy worker.
pub(crate) const DRAWN_SHARE: Duration = Duration::from_millis(2);

/// How often counts of files off screen may wake the pane while more follow,
/// so a queue of them is one repaint and not one each.
const COUNTS_WAKE: Duration = Duration::from_millis(50);

/// What a caller derives from a diff, computed beside it on the worker.
pub type Derive = fn(&FileDiff) -> Box<dyn Any + Send + Sync>;

/// How much of an answer is wanted, the lesser first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Want {
    /// The file's height and counts.
    Span,
    /// Its whole diff.
    Diff,
}

/// One file to read.
pub(crate) struct Ask {
    pub(crate) change: FileChange,
    pub(crate) want: Want,
    pub(crate) svg: bool,
    /// What measures how wide each row is, if anything does.
    pub(crate) gauge: Option<Gauge>,
    /// The walk this was asked after. The clean filter is built once per walk.
    pub(crate) walk: u64,
    /// The comparison this belongs to. An answer to an older one is dropped.
    pub(crate) epoch: u64,
    /// The last paint that asked for the diff.
    pub(crate) window: u64,
    /// Whether the file's count is wanted too, whatever becomes of the diff.
    pub(crate) counted: bool,
}

/// Changed images whose sizes are wanted, answered all at once: one at a time
/// each would move the scrollbar.
pub(crate) struct Images {
    pub(crate) left: Vec<FileChange>,
    pub(crate) found: Vec<(FileChange, Option<Picture>)>,
    pub(crate) total: usize,
    pub(crate) svg: bool,
    pub(crate) gauge: Gauge,
    /// The walk they were asked after, as [`Ask::walk`].
    pub(crate) walk: u64,
}

/// Files never counted, answered all at once: a part of them gives no total, so
/// a wake for each part would have nothing to draw.
pub(crate) struct Counts {
    /// The last is read first.
    pub(crate) left: Vec<FileChange>,
    pub(crate) found: Vec<Answer>,
    pub(crate) total: usize,
    pub(crate) svg: bool,
    pub(crate) gauge: Option<Gauge>,
    /// As [`Ask::walk`].
    pub(crate) walk: u64,
    /// As [`Ask::epoch`].
    pub(crate) epoch: u64,
    /// When the pane is woken before the end, once, where they are not done.
    pub(crate) tell_at: Option<Instant>,
}

impl Counts {
    fn next(&mut self) -> Option<Ask> {
        Some(Ask {
            change: self.left.pop()?,
            want: Want::Span,
            svg: self.svg,
            gauge: self.gauge,
            walk: self.walk,
            epoch: self.epoch,
            window: 0,
            counted: true,
        })
    }

    fn done(&self) -> bool {
        self.found.len() == self.total
    }
}

/// What a read found.
pub(crate) enum Found {
    Span(Outline),
    Diff(Box<FileDiff>, Box<dyn Any + Send + Sync>, Option<Breadths>),
}

/// What the worker made of one [`Ask`].
pub(crate) struct Answer {
    pub(crate) change: FileChange,
    pub(crate) epoch: u64,
    pub(crate) want: Want,
    pub(crate) found: Result<Found>,
    /// The working-tree side before the read and after it. A file that moved
    /// between them was read in two states.
    pub(crate) prints: [Option<Fingerprint>; 2],
    pub(crate) read_started: SystemTime,
    pub(crate) awaiting: Vec<PathBuf>,
}

/// One file of one run.
struct FileId(Origin, PathKey);

impl FileId {
    fn of(change: &FileChange) -> Self {
        Self(change.origin, Box::from(change.key()))
    }

    fn names(&self, change: &FileChange) -> bool {
        self.0 == change.origin && *self.1 == *change.key()
    }
}

/// Whether an ask was taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    /// Put in the queue by this call.
    New,
    /// Already queued, running or answered.
    Held,
    /// There is no worker left to ask.
    Dead,
}

/// The files asked for, by the turn each was asked in. There can be thousands, so
/// nothing here searches them.
#[derive(Default)]
struct Queue {
    /// Read before [`Self::counts`].
    diffs: BTreeMap<u64, Ask>,
    counts: BTreeMap<u64, Ask>,
    /// Which of the two each file is in, and its turn.
    places: Cache<(Want, u64)>,
    turn: u64,
}

impl Queue {
    fn run(&mut self, want: Want) -> &mut BTreeMap<u64, Ask> {
        match want {
            Want::Diff => &mut self.diffs,
            Want::Span => &mut self.counts,
        }
    }

    fn get_mut(&mut self, change: &FileChange) -> Option<&mut Ask> {
        let (want, turn) = *self.places.get(change)?;
        self.run(want).get_mut(&turn)
    }

    /// Queue `ask`, in the turn of the one it replaces where there is one.
    /// Whether there was none.
    fn put(&mut self, mut ask: Ask) -> bool {
        let before = self.places.get(&ask.change).copied();
        let turn = before.map_or(self.turn + 1, |(_, turn)| turn);
        self.turn = self.turn.max(turn);
        if let Some(queued) = before.and_then(|(want, turn)| self.run(want).remove(&turn)) {
            ask.want = ask.want.max(queued.want);
            ask.counted |= queued.counted;
            ask.window = ask.window.max(queued.window);
        }
        self.place(turn, ask);
        before.is_none()
    }

    fn place(&mut self, turn: u64, ask: Ask) {
        self.places.put(&ask.change, (ask.want, turn));
        self.run(ask.want).insert(turn, ask);
    }

    fn pop(&mut self, want: Want) -> Option<Ask> {
        let (_, ask) = self.run(want).pop_first()?;
        self.places.remove(&ask.change);
        Some(ask)
    }

    fn is_empty(&self) -> bool {
        self.diffs.is_empty() && self.counts.is_empty()
    }

    /// Drop the diffs paint `window` did not ask for, down to their counts where
    /// those are still wanted.
    fn drop_undrawn(&mut self, window: u64) {
        let undrawn = self.diffs.extract_if(.., |_, ask| ask.window != window);
        for (turn, mut ask) in undrawn.collect::<Vec<_>>() {
            if ask.counted {
                ask.want = Want::Span;
                self.place(turn, ask);
            } else {
                self.places.remove(&ask.change);
            }
        }
    }

    fn drop_counts(&mut self) {
        for ask in std::mem::take(&mut self.counts).values() {
            self.places.remove(&ask.change);
        }
        for ask in self.diffs.values_mut() {
            ask.counted = false;
        }
    }

    fn clear(&mut self) {
        self.diffs.clear();
        self.counts.clear();
        self.places.clear();
    }
}

#[derive(Default)]
struct State {
    asks: Queue,
    running: Option<(FileId, Want)>,
    answers: Vec<Answer>,
    /// The files the last walk left unread. Read last, since one written all the
    /// time is never done.
    unread: VecDeque<Unread>,
    /// The last file read of those. The next is the one after it by path, so one
    /// written all the time does not keep the others waiting.
    unread_last: Option<PathKey>,
    /// As [`Ask::walk`].
    unread_walk: u64,
    /// The one being read, while the last walk still asks for it.
    comparing: Option<Unread>,
    compared: Vec<Compared>,
    /// The files being counted for the first time, or counted and not taken yet.
    counts: Option<Counts>,
    /// Goes up when [`Self::counts`] are stopped, so a file read meanwhile is not
    /// taken for one of the next.
    counts_round: u64,
    /// The images being sized, or sized and not taken yet.
    images: Option<Images>,
    /// Old diffs, freed on the worker: a million lines take tens of
    /// milliseconds to free.
    spent: Vec<Box<dyn Any + Send>>,
    /// What the paint is waiting for, which needs no wake when it lands.
    waiting: Option<Waiting>,
    held: bool,
    /// Takes still to come back empty. A test seam, as `held` is.
    late: usize,
    closed: bool,
    dead: bool,
}

enum Waiting {
    Diff(FileId),
    Spans,
}

impl State {
    fn awaited(&self, change: &FileChange, want: Want) -> bool {
        match &self.waiting {
            Some(Waiting::Diff(file)) => want == Want::Diff && file.names(change),
            Some(Waiting::Spans) => want == Want::Span,
            None => false,
        }
    }

    /// Whether `change` is being read or has been, for at least `want`.
    fn under_way(&self, change: &FileChange, want: Want) -> bool {
        self.answers
            .iter()
            .any(|held| held.want >= want && held.change.same_file(change))
            || self
                .running
                .as_ref()
                .is_some_and(|(file, held)| *held >= want && file.names(change))
    }

    fn spans_owed(&self) -> bool {
        !self.asks.counts.is_empty() || matches!(self.running, Some((_, Want::Span)))
    }

    /// The next file to count for the first time, once no file asked for on its
    /// own is left.
    fn next_count(&mut self) -> Option<(Ask, u64)> {
        if self.held {
            return None;
        }
        let round = self.counts_round;
        Some((self.counts.as_mut()?.next()?, round))
    }

    /// The next image to size, once no file is left to read.
    fn next_image(&mut self) -> Option<(FileChange, bool, Gauge, u64)> {
        if self.held {
            return None;
        }
        let images = self.images.as_mut()?;
        let change = images.left.pop()?;
        Some((change, images.svg, images.gauge, images.walk))
    }

    /// The next file to read for `want`.
    fn next(&mut self, want: Want) -> Option<Ask> {
        if self.held {
            return None;
        }
        self.asks.pop(want)
    }

    /// The next file a walk left unread.
    fn next_unread(&mut self) -> Option<(Unread, u64)> {
        if self.held {
            return None;
        }
        self.comparing = self.unread.pop_front();
        if let Some(now) = &self.comparing {
            self.unread_last = Some(now.key.clone());
        }
        Some((self.comparing.clone()?, self.unread_walk))
    }
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    /// Something for the worker to do.
    ready: Condvar,
    /// Something for a waiting paint to take.
    landed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A thread that diffs files for a [`Frame`](crate::Frame), handed over
/// with [`Frame::hand_to`](crate::Frame::hand_to). It ends when this is
/// dropped, after the diff it is computing.
pub struct Rediff {
    shared: Arc<Shared>,
}

impl Rediff {
    /// A worker on its own thread, which opens `workdir` for itself on the
    /// first ask. `wake` is called when an answer no paint is waiting for has
    /// landed.
    #[must_use]
    pub fn start(workdir: PathBuf, derive: Derive, wake: impl Fn() + Send + 'static) -> Self {
        let shared = Arc::new(Shared::default());
        let theirs = Arc::clone(&shared);
        let spawned = std::thread::Builder::new()
            .name("vigia-rediff".to_owned())
            .spawn(move || {
                serve(&theirs, &workdir, derive, &wake);
                let mut state = theirs.lock();
                state.dead = true;
                state.running = None;
                state.asks.clear();
                state.unread.clear();
                state.comparing = None;
                state.counts = None;
                state.images = None;
                let closed = state.closed;
                drop(state);
                theirs.landed.notify_all();
                // What it was asked is diffed on the frame from here on.
                if !closed {
                    wake();
                }
            });
        if spawned.is_err() {
            shared.lock().dead = true;
        }
        Self { shared }
    }

    /// Keep the worker from starting another file, or let it go on. A test seam.
    #[doc(hidden)]
    pub fn hold(&self, held: bool) {
        self.shared.lock().held = held;
        self.shared.ready.notify_all();
    }

    /// Have the next `takes` takes find nothing, as if every answer landed just
    /// after them. A test seam.
    #[doc(hidden)]
    pub fn land_late(&self, takes: usize) {
        self.shared.lock().late = takes;
    }

    /// Whether `change` is already asked for as it stands, which keeps it
    /// queued past paint `window`.
    pub(crate) fn keep_queued(&self, change: &FileChange, want: Want, window: u64) -> bool {
        let mut state = self.shared.lock();
        if state.dead {
            return false;
        }
        if let Some(queued) = state
            .asks
            .get_mut(change)
            .filter(|queued| queued.want >= want && queued.change.same_sides(change))
        {
            match want {
                Want::Span => queued.counted = true,
                Want::Diff => queued.window = window,
            }
            return true;
        }
        state.under_way(change, want)
    }

    pub(crate) fn ask(&self, ask: Ask) -> Asked {
        let mut state = self.shared.lock();
        if state.dead {
            return Asked::Dead;
        }
        if state.under_way(&ask.change, ask.want) {
            return Asked::Held;
        }
        if !state.asks.put(ask) {
            return Asked::Held;
        }
        drop(state);
        self.shared.ready.notify_all();
        Asked::New
    }

    /// Everything answered so far.
    pub(crate) fn take(&self) -> Vec<Answer> {
        let mut state = self.shared.lock();
        if let Some(late) = state.late.checked_sub(1) {
            state.late = late;
            return Vec::new();
        }
        std::mem::take(&mut state.answers)
    }

    /// Count `counts` once every file asked for on its own is read, and after
    /// them what is left of any not stopped before.
    pub(crate) fn count(&self, mut counts: Counts) {
        let mut state = self.shared.lock();
        // Under one lock, or the file being read now would be in neither.
        if let Some(before) = state.counts.take() {
            counts.tell_at = before.tell_at;
            counts.total += before.total;
            counts.found = before.found;
            counts.left.splice(0..0, before.left);
        }
        state.counts = Some(counts);
        drop(state);
        self.shared.ready.notify_all();
    }

    /// The files counted, once all of them are.
    pub(crate) fn take_counted(&self) -> Option<Counts> {
        self.shared.lock().counts.take_if(|counts| counts.done())
    }

    /// The files counted so far, with those left forgotten.
    pub(crate) fn stop_counts(&self) -> Option<Counts> {
        let mut state = self.shared.lock();
        state.counts_round += 1;
        state.counts.take()
    }

    /// Read what walk `walk` left `unread`, in place of what an earlier one did.
    /// One read already, or being read, is not read again.
    pub(crate) fn compare(&self, mut unread: Vec<Unread>, walk: u64) {
        let mut state = self.shared.lock();
        if state.dead {
            return;
        }
        // With the newer `listed`.
        let mut held = |now: &mut Unread| {
            let at = unread.iter().position(|new| new.same_version(now));
            at.map(|at| *now = unread.swap_remove(at)).is_some()
        };
        state.compared.retain_mut(|read| held(&mut read.unread));
        state.comparing.take_if(|now| !held(now));
        unread.sort_unstable_by(|a, b| a.key.cmp(&b.key));
        let done = unread.partition_point(|new| Some(&new.key) <= state.unread_last.as_ref());
        unread.rotate_left(done);
        state.unread = unread.into();
        state.unread_walk = walk;
        drop(state);
        self.shared.ready.notify_all();
    }

    /// The files read for a walk so far.
    pub(crate) fn take_compared(&self) -> Vec<Compared> {
        std::mem::take(&mut self.shared.lock().compared)
    }

    /// Size `images` once every file asked for is read, in place of any asked
    /// before.
    pub(crate) fn size(&self, images: Images) {
        self.shared.lock().images = Some(images);
        self.shared.ready.notify_all();
    }

    /// The images sized, once all of them are.
    pub(crate) fn take_sized(&self) -> Option<Images> {
        let mut state = self.shared.lock();
        let done = |images: &mut Images| images.found.len() == images.total;
        state.images.take_if(done)
    }

    /// Whether counts asked for are still to be read.
    pub(crate) fn counting(&self) -> bool {
        let state = self.shared.lock();
        state.spans_owed() || state.counts.is_some()
    }

    pub(crate) fn dead(&self) -> bool {
        self.shared.lock().dead
    }

    /// The diff of `change`, waiting up to `left` for it and taking off `left`
    /// what the wait cost.
    pub(crate) fn wait_diff(&self, change: &FileChange, left: &mut Duration) -> Option<Answer> {
        let waiting = Waiting::Diff(FileId::of(change));
        let mut state = self.wait(waiting, left, |state| {
            state
                .answers
                .iter()
                .any(|held| held.want == Want::Diff && held.change.same_file(change))
        });
        let at = state
            .answers
            .iter()
            .position(|held| held.want == Want::Diff && held.change.same_file(change))?;
        Some(state.answers.remove(at))
    }

    /// The counts answered, waiting up to `left` for every one asked for.
    pub(crate) fn wait_spans(&self, left: &mut Duration) -> Vec<Answer> {
        let mut state = self.wait(Waiting::Spans, left, |state| !state.spans_owed());
        let (spans, rest) = std::mem::take(&mut state.answers)
            .into_iter()
            .partition(|held| held.want == Want::Span);
        state.answers = rest;
        spans
    }

    fn wait(
        &self,
        waiting: Waiting,
        left: &mut Duration,
        done: impl Fn(&State) -> bool,
    ) -> MutexGuard<'_, State> {
        let began = Instant::now();
        let mut state = self.shared.lock();
        state.waiting = Some(waiting);
        while !done(&state) && !state.dead {
            let Some(rest) = left.checked_sub(began.elapsed()).filter(|r| !r.is_zero()) else {
                break;
            };
            state = self
                .shared
                .landed
                .wait_timeout(state, rest)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        state.waiting = None;
        *left = left.saturating_sub(began.elapsed());
        state
    }

    /// Forget every queued diff that paint `window` did not ask for, down to
    /// its count where that is still wanted.
    pub(crate) fn drop_undrawn(&self, window: u64) {
        self.shared.lock().asks.drop_undrawn(window);
    }

    /// Forget every queued count, which the next frame asks for again if it
    /// still needs it.
    pub(crate) fn drop_counts(&self) {
        self.shared.lock().asks.drop_counts();
    }

    /// Free `old` on the worker.
    pub(crate) fn free(&self, old: Box<dyn Any + Send>) {
        let mut state = self.shared.lock();
        if !state.dead {
            state.spent.push(old);
            drop(state);
            self.shared.ready.notify_all();
        }
    }
}

impl Drop for Rediff {
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.ready.notify_all();
    }
}

/// Answer asks until the handle is dropped, or a panic or a repository that
/// does not open leaves nothing to answer with.
fn serve(shared: &Shared, workdir: &std::path::Path, derive: Derive, wake: &dyn Fn()) {
    let mut opened: Option<Worktree> = None;
    let mut walk = None;
    let mut woken: Option<Instant> = None;
    // An answer landed with no wake, because more were queued behind it.
    let mut owed = false;
    loop {
        let (ask, unread, count, image, spent) = {
            let mut state = shared.lock();
            loop {
                if state.closed {
                    return;
                }
                let spent = std::mem::take(&mut state.spent);
                let ask = state.next(Want::Diff);
                let ask = ask.or_else(|| state.next(Want::Span));
                state.running = ask.as_ref().map(|ask| (FileId::of(&ask.change), ask.want));
                let free = ask.is_none();
                let count = free.then(|| state.next_count()).flatten();
                let free = free && count.is_none();
                let image = free.then(|| state.next_image()).flatten();
                let free = free && image.is_none();
                let unread = free.then(|| state.next_unread()).flatten();
                if !free || unread.is_some() || !spent.is_empty() {
                    break (ask, unread, count, image, spent);
                }
                if std::mem::take(&mut owed) && !state.answers.is_empty() {
                    drop(state);
                    wake();
                    state = shared.lock();
                    continue;
                }
                state = shared
                    .ready
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        };
        let asked = ask
            .as_ref()
            .or(count.as_ref().map(|(ask, _)| ask))
            .map(|ask| ask.walk)
            .or(unread.as_ref().map(|(_, walk)| *walk))
            .or(image.as_ref().map(|image| image.3));
        if let Some(asked) = asked {
            if opened.is_none() {
                opened = Worktree::discover(workdir).ok();
            }
            let Some(worktree) = &opened else { return };
            if walk != Some(asked) {
                walk = Some(asked);
                worktree.follow_sources();
            }
        }
        if let Some((unread, _)) = unread {
            let Some(worktree) = &opened else { return };
            let verdict = crate::caught(|| {
                crate::armed(crate::Stage::Rediff);
                worktree.compare(&unread)
            });
            let Some(verdict) = verdict else { return };
            let mut state = shared.lock();
            let read = state
                .comparing
                .take()
                .map(|unread| Compared { unread, verdict });
            let due = read.as_ref().is_some_and(Compared::walk_due);
            state.compared.extend(read);
            drop(state);
            if due {
                wake();
            }
        }
        if let Some((change, svg, gauge, _)) = image {
            let Some(worktree) = &opened else { return };
            let picture = crate::caught(|| {
                crate::armed(crate::Stage::Rediff);
                worktree.picture_of(&change, svg, gauge)
            });
            let Some(picture) = picture else { return };
            let mut state = shared.lock();
            let done = state.images.as_mut().is_some_and(|images| {
                images.found.push((change, picture));
                images.found.len() == images.total
            });
            drop(state);
            if done {
                wake();
            }
        }
        let answer_to = |ask: Ask| {
            let worktree = opened.as_ref()?;
            crate::caught(|| {
                crate::armed(crate::Stage::Rediff);
                read(worktree, ask, derive)
            })
        };
        if let Some((ask, round)) = count {
            let Some(answer) = answer_to(ask) else { return };
            let mut state = shared.lock();
            let stopped = state.counts_round != round;
            let tell = state
                .counts
                .as_mut()
                .filter(|_| !stopped)
                .is_some_and(|counts| {
                    counts.found.push(answer);
                    let now = Instant::now();
                    counts.tell_at.take_if(|at| now >= *at).is_some() || counts.done()
                });
            drop(state);
            if tell {
                wake();
            }
        }
        let answer = ask.map(answer_to);
        if let Some(answer) = answer {
            let Some(answer) = answer else { return };
            let mut state = shared.lock();
            state.running = None;
            let awaited = state.awaited(&answer.change, answer.want);
            let more = answer.want == Want::Span && !state.asks.is_empty();
            state.answers.push(answer);
            drop(state);
            shared.landed.notify_all();
            let soon = woken.is_some_and(|at| at.elapsed() < COUNTS_WAKE);
            // One owed stays owed past an answer a paint waited for.
            if !awaited {
                owed = more && soon;
                if !owed {
                    woken = Some(Instant::now());
                    wake();
                }
            }
        }
        // Last, so no answer waits for it.
        drop(spent);
    }
}

fn read(worktree: &Worktree, ask: Ask, derive: Derive) -> Answer {
    let Ask {
        change,
        want,
        svg,
        gauge,
        ..
    } = ask;
    let path = change.disk_path(worktree.workdir());
    let print = || {
        change
            .reads_worktree()
            .then(|| fingerprint(&path))
            .flatten()
    };
    let before = print();
    let read_started = SystemTime::now();
    let found: Result<Found> = match want {
        Want::Span => worktree
            .measure_counted(&change, svg, gauge, true, &mut 0)
            .map(Found::Span),
        Want::Diff => worktree.diff_counted(&change, svg, &mut 0).map(|mut diff| {
            diff.hunks.iter_mut().for_each(crate::Hunk::digest);
            let derived = derive(&diff);
            let breadths = gauge.map(|gauge| Breadths::of(&diff, gauge));
            Found::Diff(Box::new(diff), derived, breadths)
        }),
    };
    Answer {
        prints: [before, print()],
        epoch: ask.epoch,
        want,
        found,
        read_started,
        awaiting: worktree.take_lfs_missing(),
        change,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::change::{ChangeKind, Side};
    use crate::compared::Version;
    use crate::frame::WalkStat;

    fn ask(path: &str, want: Want) -> Ask {
        Ask {
            change: FileChange {
                path: path.to_owned(),
                kind: ChangeKind::Added,
                origin: Origin::Unstaged,
                before: None,
                after: Some(Side::Worktree),
                maybe_symlink: false,
                regular: true,
                mode_changed: false,
                walked: None,
                raw: None,
                raw_from: None,
            },
            want,
            svg: true,
            gauge: None,
            walk: 0,
            epoch: 0,
            window: 0,
            counted: false,
        }
    }

    /// Diffs before counts, each in the order asked for, and a file asked for
    /// again keeps its place.
    #[test]
    fn queue_order() {
        let worker = Rediff {
            shared: Arc::default(),
        };
        for (path, want) in [
            ("count_1", Want::Span),
            ("diff_1", Want::Diff),
            ("count_2", Want::Span),
            ("diff_2", Want::Diff),
            ("diff_3", Want::Diff),
            ("diff_1", Want::Diff),
        ] {
            worker.ask(ask(path, want));
        }
        let mut state = worker.shared.lock();
        let order: Vec<_> =
            std::iter::from_fn(|| state.next(Want::Diff).or_else(|| state.next(Want::Span)))
                .map(|ask| ask.change.path)
                .collect();
        assert_eq!(order, ["diff_1", "diff_2", "diff_3", "count_1", "count_2"]);
    }

    /// A file written again before every read leaves the others their turn.
    #[test]
    fn unread_turns() {
        let worker = Rediff {
            shared: Arc::default(),
        };
        let at = SystemTime::now();
        let unread = |name: &str, len| Unread {
            key: Box::from(name.as_bytes()),
            version: Version {
                print: WalkStat::new(len, at, at).print(),
                id: gix::ObjectId::null(gix::hash::Kind::Sha1),
                stored: 0,
                config: 0,
            },
            listed: true,
        };
        let mut read = Vec::new();
        for walk in 0..4 {
            worker.compare(vec![unread("b", 0), unread("c", 0), unread("a", walk)], 0);
            let (next, _) = worker.shared.lock().next_unread().expect("one left");
            read.push(next.key[0]);
        }
        assert_eq!(read, *b"abca");
    }

    /// A file keeps its turn as its ask goes from a count to a diff and back, and
    /// one whose count nothing wants is forgotten.
    #[test]
    fn asks_change() {
        let mut queue = Queue::default();
        let put = |queue: &mut Queue, path: &str, want, counted, window| {
            queue.put(Ask {
                counted,
                window,
                ..ask(path, want)
            })
        };
        assert!(put(&mut queue, "a", Want::Diff, false, 1));
        assert!(put(&mut queue, "b", Want::Span, true, 0));
        assert!(put(&mut queue, "c", Want::Span, true, 0));
        assert!(put(&mut queue, "d", Want::Diff, false, 2));
        assert!(!put(&mut queue, "b", Want::Diff, false, 1), "queued twice");
        let order = |queue: &Queue| -> Vec<_> {
            let asks = queue.diffs.values().chain(queue.counts.values());
            asks.map(|ask| (ask.change.path.clone(), ask.want))
                .collect()
        };
        let [a, b, c, d] = ["a", "b", "c", "d"].map(str::to_owned);
        assert_eq!(
            order(&queue),
            [
                (a, Want::Diff),
                (b.clone(), Want::Diff),
                (d.clone(), Want::Diff),
                (c.clone(), Want::Span),
            ]
        );
        queue.drop_undrawn(2);
        assert_eq!(
            order(&queue),
            [(d.clone(), Want::Diff), (b, Want::Span), (c, Want::Span)]
        );
        queue.drop_counts();
        assert_eq!(order(&queue), [(d, Want::Diff)]);
        assert!(
            put(&mut queue, "b", Want::Span, true, 0),
            "forgotten, and still held"
        );
        assert!(!put(&mut queue, "d", Want::Diff, false, 3));
        assert_eq!(queue.diffs.len() + queue.counts.len(), 2);
    }
}
