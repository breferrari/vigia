use std::time::Duration;

/// A fixed-capacity collection of frame durations for percentile reporting.
#[derive(Debug, Clone)]
pub struct Samples {
    values: Vec<Duration>,
    next: usize,
    filled: bool,
}

impl Samples {
    /// Create a buffer retaining the most recent `capacity` samples.
    /// # Panics
    ///
    /// Panics if `capacity` is zero.
    pub fn new(capacity: usize) -> Self {
        assert!(capacity > 0, "Samples needs room for at least one value");
        Self {
            values: vec![Duration::ZERO; capacity],
            next: 0,
            filled: false,
        }
    }

    /// Record one sample, evicting the oldest once full.
    pub fn push(&mut self, value: Duration) {
        self.values[self.next] = value;
        self.next += 1;
        if self.next == self.values.len() {
            self.next = 0;
            self.filled = true;
        }
    }

    /// How many samples are currently retained.
    #[doc(hidden)]
    pub fn len(&self) -> usize {
        if self.filled {
            self.values.len()
        } else {
            self.next
        }
    }

    /// Whether no samples have been recorded.
    #[doc(hidden)]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The `q`th percentile, with `q` in `0.0..=1.0`, or `None` when empty.
    pub fn percentile(&self, q: f64) -> Option<Duration> {
        let len = self.len();
        if len == 0 {
            return None;
        }
        let mut sorted: Vec<Duration> = self.values[..len].to_vec();
        sorted.sort_unstable();
        let rank = (q.clamp(0.0, 1.0) * len as f64).ceil() as usize;
        Some(sorted[rank.saturating_sub(1).min(len - 1)])
    }

    /// The largest retained sample.
    #[doc(hidden)]
    pub fn max(&self) -> Option<Duration> {
        self.values[..self.len()].iter().copied().max()
    }

    /// Every retained sample added together.
    #[doc(hidden)]
    pub fn total(&self) -> Duration {
        self.values[..self.len()]
            .iter()
            .fold(Duration::ZERO, |sum, each| sum.saturating_add(*each))
    }

    /// How much of this round sat above `budget`, summed over the samples
    /// that exceeded it.
    #[doc(hidden)]
    pub fn excess_over(&self, budget: Duration) -> Duration {
        self.values[..self.len()]
            .iter()
            .fold(Duration::ZERO, |sum, each| {
                sum.saturating_add(each.saturating_sub(budget))
            })
    }

    /// Over the samples that exceeded `budget`: their whole wall time, and the
    /// part of it `cpu` did not spend running. `cpu` holds the same frames in the
    /// same order.
    ///
    /// # Panics
    ///
    /// The two hold different numbers of samples, so they cannot be the same frames.
    #[doc(hidden)]
    pub fn breach_over(&self, cpu: &Samples, budget: Duration) -> (Duration, Duration) {
        assert_eq!(
            self.len(),
            cpu.len(),
            "wall and CPU samples are not the same frames"
        );
        self.values[..self.len()]
            .iter()
            .zip(&cpu.values[..cpu.len()])
            .filter(|(wall, _)| **wall > budget)
            .fold((Duration::ZERO, Duration::ZERO), |(wall, off), (w, c)| {
                (wall + *w, off + w.saturating_sub(*c))
            })
    }
}
