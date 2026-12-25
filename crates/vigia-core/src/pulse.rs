//! How recently the repository's other worktrees were written, as a row of cells.

use std::time::{Duration, Instant};

/// How long one cell covers.
pub(crate) const PULSE_BIN: Duration = Duration::from_secs(4);
/// Writes inside one step count once, so a burst does not fill a cell.
pub(crate) const PULSE_STEP: Duration = Duration::from_millis(700);
/// Cells the header draws.
pub(crate) const PULSE_CELLS: usize = 4;
/// Cells one worktree's row keeps.
pub(crate) const ROW_CELLS: usize = 8;
/// How far back the header's pulse reaches.
pub const PULSE_SPAN: Duration = Duration::from_secs(PULSE_BIN.as_secs() * PULSE_CELLS as u64);
/// How long after a write the pulse draws hot.
pub(crate) const PULSE_HOT: Duration = Duration::from_secs(12);
/// The tallest a cell gets, in [`PULSE_RISE`] steps from flat.
pub(crate) const PULSE_TOP: u8 = 6;
/// What one written step adds to its cell.
const PULSE_RISE: u8 = 2;

/// The steps that saw a write, over the last `N` bins.
#[derive(Debug, Clone)]
pub(crate) struct Pulse<const N: usize = PULSE_CELLS> {
    start: Instant,
    /// Each written step and the bin its first write fell in, oldest first. A
    /// bin is not a whole number of steps, so the bin is the write's own.
    steps: Vec<(u64, u64)>,
    /// The last write counted, which heat runs from.
    last: Option<Instant>,
}

impl<const N: usize> Pulse<N> {
    /// A flat pulse whose bins count from `start`.
    #[must_use]
    pub(crate) fn new(start: Instant) -> Self {
        Self {
            start,
            steps: Vec::new(),
            last: None,
        }
    }

    /// Record a write at `now`. True when the drawing changed, so the pane redraws.
    pub(crate) fn hit(&mut self, now: Instant) -> bool {
        if self.counted(now) {
            return false;
        }
        let drawn = (self.cells(now), self.hot(now));
        self.steps.push((self.step_of(now), self.bin_of(now)));
        self.last = Some(now);
        let oldest = self.bin_of(now).saturating_sub(N as u64 - 1);
        self.steps.retain(|&(_, bin)| bin >= oldest);
        (self.cells(now), self.hot(now)) != drawn
    }

    /// Whether `now`'s step already saw a write, so another adds nothing.
    #[must_use]
    pub(crate) fn counted(&self, now: Instant) -> bool {
        self.steps.last().map(|&(step, _)| step) == Some(self.step_of(now))
    }

    /// Each cell's height, oldest first, from `0` (flat) to [`PULSE_TOP`].
    #[must_use]
    pub(crate) fn cells(&self, now: Instant) -> [u8; N] {
        let last = self.bin_of(now);
        let mut cells = [0u8; N];
        for &(_, bin) in &self.steps {
            let Some(back) = last.checked_sub(bin) else {
                continue;
            };
            if let Some(cell) = (N as u64)
                .checked_sub(back + 1)
                .and_then(|at| cells.get_mut(at as usize))
            {
                *cell = cell.saturating_add(PULSE_RISE).min(PULSE_TOP);
            }
        }
        cells
    }

    /// Whether something was written in the last [`PULSE_HOT`].
    #[must_use]
    pub(crate) fn hot(&self, now: Instant) -> bool {
        self.last_write()
            .is_some_and(|at| now.saturating_duration_since(at) < PULSE_HOT)
    }

    /// When the drawing next changes with no write: a bin turning over while
    /// any cell stands, or the pulse cooling. `None` once flat and cool.
    #[must_use]
    pub(crate) fn due(&self, now: Instant) -> Option<Instant> {
        let last = self.last_write()?;
        let cool = last + PULSE_HOT;
        let flat = self.bin_start(self.bin_of(last) + N as u64);
        let turn = self.bin_start(self.bin_of(now) + 1);
        [cool, turn.min(flat)]
            .into_iter()
            .filter(|&at| at > now)
            .min()
    }

    /// The last write counted, if any.
    #[must_use]
    pub(crate) fn last_write(&self) -> Option<Instant> {
        self.last
    }

    fn step_of(&self, now: Instant) -> u64 {
        (now.saturating_duration_since(self.start).as_millis() / PULSE_STEP.as_millis()) as u64
    }

    fn bin_of(&self, at: Instant) -> u64 {
        (at.saturating_duration_since(self.start).as_millis() / PULSE_BIN.as_millis()) as u64
    }

    fn bin_start(&self, bin: u64) -> Instant {
        self.start + PULSE_BIN * u32::try_from(bin).unwrap_or(u32::MAX)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, millis: u64) -> Instant {
        start + Duration::from_millis(millis)
    }

    #[test]
    fn pulse_levels() {
        let start = Instant::now();
        let mut pulse: Pulse = Pulse::new(start);
        assert_eq!(pulse.cells(start), [0; 4], "a new pulse is not flat");
        assert!(pulse.hit(at(start, 100)), "the first write changed nothing");
        assert!(
            !pulse.hit(at(start, 600)),
            "a second write in the same step redrew"
        );
        assert_eq!(pulse.cells(at(start, 650)), [0, 0, 0, 2]);
        assert!(pulse.hit(at(start, 800)));
        assert!(pulse.hit(at(start, 1500)));
        assert!(
            !pulse.hit(at(start, 2200)),
            "a write past the top redrew an unchanged pulse"
        );
        assert_eq!(
            pulse.cells(at(start, 2300)),
            [0, 0, 0, PULSE_TOP],
            "four written steps in one bin do not stop at the top"
        );
        // One bin on, the writes have moved one cell left.
        assert_eq!(pulse.cells(at(start, 4100)), [0, 0, PULSE_TOP, 0]);
        // Four bins on, they have left the pulse.
        assert_eq!(pulse.cells(at(start, 16_100)), [0; 4]);
    }

    #[test]
    fn pulse_bin_edge() {
        // 4100 ms is in the second bin, though its 700 ms step began in the first.
        let start = Instant::now();
        let mut pulse: Pulse = Pulse::new(start);
        pulse.hit(at(start, 4100));
        assert_eq!(
            pulse.cells(at(start, 4100)),
            [0, 0, 0, 2],
            "the write missed the newest cell"
        );
        assert_eq!(pulse.cells(at(start, 20_000)), [0; 4]);
        assert_eq!(
            pulse.due(at(start, 16_200)),
            Some(at(start, 20_000)),
            "flat is not when the cells say"
        );
        assert_eq!(
            pulse.due(at(start, 20_000)),
            None,
            "a flat, cool pulse asked for a wake"
        );
    }

    #[test]
    fn pulse_heat() {
        let start = Instant::now();
        let mut pulse: Pulse = Pulse::new(start);
        assert!(!pulse.hot(start), "a pulse with no write is hot");
        pulse.hit(at(start, 1000));
        assert!(
            pulse.hot(at(start, 12_900)),
            "heat counted from the step, not the write"
        );
        assert!(
            !pulse.hot(at(start, 13_500)),
            "a write {PULSE_HOT:?} ago still draws hot"
        );
    }

    #[test]
    fn pulse_due() {
        let start = Instant::now();
        let mut pulse: Pulse = Pulse::new(start);
        assert_eq!(pulse.due(start), None, "a flat pulse asks for a wake");
        pulse.hit(at(start, 1000));
        // The next bin boundary, while a cell stands.
        assert_eq!(pulse.due(at(start, 1000)), Some(at(start, 4000)));
        assert_eq!(pulse.due(at(start, 12_000)), Some(at(start, 13_000)));
        // Cool and flat: nothing left to redraw.
        assert_eq!(pulse.due(at(start, 16_000)), None);
        assert_eq!(pulse.cells(at(start, 16_000)), [0; 4]);
    }
}
