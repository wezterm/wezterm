//! Fractional scroll accumulator shared by the platform backends.

use std::time::{Duration, Instant};

/// A gap at least this long between two scroll events starts a new gesture.
///
/// The first event of a new gesture drops any carried fraction and snaps a
/// sub-unit delta to a whole line, so a slow scroll still feels immediate at its start.
const STALE_GESTURE: Duration = Duration::from_millis(250);

/// Accumulates fractional scroll deltas into whole terminal lines and columns.
///
/// Input devices report sub-unit or continuous scroll amounts; the fraction is
/// carried between events so slow, high-resolution scrolling adds up instead of
/// being rounded away.
/// Reversing direction drops the carried fraction so the reversal takes effect
/// immediately rather than being offset by the old sign.
///
/// The first event of a gesture drops the carried fraction and snaps a sub-unit
/// delta to a whole line, so the first move is visible immediately.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ScrollAccumulator {
    /// Fractional column delta carried over from previous events.
    cols: f64,
    /// Fractional line delta carried over from previous events.
    lines: f64,
    /// When the previous event was observed, used to detect a new gesture.
    last_event: Option<Instant>,
}

// Renders the carried fractions for trace logs, e.g. `lines=0.3 cols=0`.
impl std::fmt::Display for ScrollAccumulator {
    fn fmt(&self, fmt: &mut std::fmt::Formatter) -> Result<(), std::fmt::Error> {
        write!(fmt, "lines={} cols={}", self.lines, self.cols)
    }
}

// Some of these are only used by a subset of the platform backends.
#[allow(dead_code)]
impl ScrollAccumulator {
    /// Adds the fractional line and column deltas from one event, starting a
    /// new gesture when the previous event was long enough ago.
    pub(crate) fn add_frac(&mut self, lines: f64, cols: f64) {
        let stale = self
            .last_event
            .is_none_or(|last| last.elapsed() >= STALE_GESTURE);
        self.add_with_stale(lines, cols, stale);
        self.last_event = Some(Instant::now());
    }

    /// Drains whole lines/columns accumulated so far, keeping the fractions.
    pub(crate) fn take(&mut self) -> (i16, i16) {
        (Self::split(&mut self.lines), Self::split(&mut self.cols))
    }

    /// Drops any accumulated fraction.
    pub(crate) fn reset(&mut self) {
        self.lines = 0.0;
        self.cols = 0.0;
    }

    /// Adds `lines`/`cols`, treating `stale` as the start of a new gesture.
    fn add_with_stale(&mut self, lines: f64, cols: f64, stale: bool) {
        if stale {
            // A new gesture does not inherit the old fraction, and a sub-unit
            // delta is strengthened so the first move is visible.
            self.reset();
            Self::push(&mut self.lines, Self::snap(lines));
            Self::push(&mut self.cols, Self::snap(cols));
        } else {
            Self::push(&mut self.lines, lines);
            Self::push(&mut self.cols, cols);
        }
    }

    /// Strengthens a sub-unit delta to a whole unit, leaving other deltas alone.
    fn snap(delta: f64) -> f64 {
        if delta != 0.0 && delta.abs() < 1.0 {
            delta.signum()
        } else {
            delta
        }
    }

    /// Folds `delta` into the fraction `acc`, dropping the carried fraction
    /// when the sign reverses so the reversal applies at once.
    fn push(acc: &mut f64, delta: f64) {
        if delta == 0.0 {
            return;
        }
        if delta.signum() != acc.signum() {
            *acc = 0.0;
        }
        *acc += delta;
    }

    /// Removes the whole part of the fraction `acc`, returns it, and keeps the
    /// remainder for the next event.
    fn split(acc: &mut f64) -> i16 {
        let whole = acc.trunc();
        *acc -= whole;
        whole as i16
    }
}

#[cfg(test)]
mod tests {
    use super::ScrollAccumulator;

    /// Adds both deltas mid-gesture and returns what `take` drains.
    fn add_take(acc: &mut ScrollAccumulator, lines: f64, cols: f64) -> (i16, i16) {
        acc.add_with_stale(lines, cols, false);
        acc.take()
    }

    #[test]
    fn carries_fraction_until_whole() {
        let mut acc = ScrollAccumulator::default();
        assert_eq!(add_take(&mut acc, 0.4, 0.0).0, 0);
        assert_eq!(add_take(&mut acc, 0.4, 0.0).0, 0);
        assert_eq!(add_take(&mut acc, 0.4, 0.0).0, 1);
        assert_eq!(add_take(&mut acc, 0.4, 0.0).0, 0);
    }

    #[test]
    fn negative_fraction_carries() {
        let mut acc = ScrollAccumulator::default();
        assert_eq!(add_take(&mut acc, -0.6, 0.0).0, 0);
        assert_eq!(add_take(&mut acc, -0.6, 0.0).0, -1);
        assert_eq!(add_take(&mut acc, -0.6, 0.0).0, 0);
    }

    #[test]
    fn whole_deltas_pass_through() {
        let mut acc = ScrollAccumulator::default();
        assert_eq!(add_take(&mut acc, 3.0, 0.0), (3, 0));
        assert_eq!(add_take(&mut acc, 0.0, -2.0), (0, -2));
    }

    #[test]
    fn reversal_drops_carried_fraction() {
        let mut acc = ScrollAccumulator::default();
        assert_eq!(add_take(&mut acc, 0.6, 0.0).0, 0);
        // The +0.6 is dropped, so the reversal yields a whole line immediately.
        assert_eq!(add_take(&mut acc, -1.0, 0.0).0, -1);
    }

    #[test]
    fn add_then_take_drains_whole() {
        let mut acc = ScrollAccumulator::default();
        assert_eq!(add_take(&mut acc, 2.5, -1.25), (2, -1));
        // Fractions are retained.
        assert_eq!(add_take(&mut acc, 0.0, 0.0), (0, 0));
        assert_eq!(add_take(&mut acc, 0.5, -0.75), (1, -1));
    }

    #[test]
    fn zero_delta_keeps_fraction() {
        let mut acc = ScrollAccumulator::default();
        assert_eq!(add_take(&mut acc, 0.6, 0.0).0, 0);
        // A zero delta on one axis must not disturb the other.
        assert_eq!(add_take(&mut acc, 0.0, 1.1), (0, 1));
        assert_eq!(add_take(&mut acc, 0.5, 0.0).0, 1);
    }

    #[test]
    fn reset_clears_fraction() {
        let mut acc = ScrollAccumulator::default();
        acc.add_with_stale(1.3, 0.9, false);
        acc.reset();
        assert_eq!(acc.take(), (0, 0));
    }

    #[test]
    fn display_renders_retained_fraction() {
        let mut acc = ScrollAccumulator::default();
        acc.add_with_stale(1.5, -0.25, false);
        // `take` drains the whole line, leaving only the fraction behind.
        assert_eq!(acc.take(), (1, 0));
        assert_eq!(acc.to_string(), "lines=0.5 cols=-0.25");
    }

    #[test]
    fn new_gesture_snaps_sub_unit_delta() {
        let mut acc = ScrollAccumulator::default();
        acc.add_with_stale(0.2, -0.3, true);
        assert_eq!(acc.take(), (1, -1));
    }

    #[test]
    fn new_gesture_drops_carried_fraction() {
        let mut acc = ScrollAccumulator::default();
        assert_eq!(add_take(&mut acc, 0.6, 0.0).0, 0);
        // The carried 0.6 is dropped, and the 0.1 is snapped to a whole line.
        acc.add_with_stale(0.1, 0.0, true);
        assert_eq!(acc.take(), (1, 0));
    }

    #[test]
    fn new_gesture_leaves_whole_delta_alone() {
        let mut acc = ScrollAccumulator::default();
        acc.add_with_stale(3.0, 0.0, true);
        assert_eq!(acc.take(), (3, 0));
    }

    #[test]
    fn first_event_is_treated_as_a_new_gesture() {
        let mut acc = ScrollAccumulator::default();
        acc.add_frac(0.2, 0.0);
        assert_eq!(acc.take(), (1, 0));
    }

    #[test]
    fn consecutive_events_accumulate() {
        let mut acc = ScrollAccumulator::default();
        acc.add_frac(3.0, 0.0);
        assert_eq!(acc.take(), (3, 0));
        // Well within the gesture window, so this fraction is carried.
        acc.add_frac(0.4, 0.0);
        assert_eq!(acc.take(), (0, 0));
    }
}
