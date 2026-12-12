//! Touchscreen scrolling for the Wayland backend.
//!
//! A single-finger drag on the terminal surface is translated into vertical
//! scroll-wheel events (`MouseEventKind::VertScrollLines`) so that it reuses the
//! existing scrollback machinery in the GUI layer.  When the finger is lifted
//! with sufficient velocity we keep emitting scroll events with a decaying
//! velocity to produce a kinetic / inertial "fling" that feels native.

use async_io::Timer;
use smithay_client_toolkit::seat::touch::TouchHandler;
use std::collections::VecDeque;
use std::time::Duration;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::protocol::wl_touch::WlTouch;
use wayland_client::{Connection, QueueHandle};

use super::state::WaylandState;
use super::{SurfaceUserData, WaylandConnection};
use crate::connection::ConnectionOps;

/// Logical pixels of finger travel that correspond to one line of scroll.
/// Roughly one terminal row, which yields an approximately 1:1 "grab the
/// content and drag it" feel.
const PIXELS_PER_LINE: f64 = 20.0;

/// Momentum tick interval (~60fps).
const MOMENTUM_TICK: Duration = Duration::from_millis(16);

/// Fraction of the velocity that is retained on each momentum tick.
/// Smaller == more friction == the fling stops sooner.
const MOMENTUM_FRICTION: f64 = 0.92;

/// Lift-off speed (logical px/ms) at or above which a fling is started.
const MOMENTUM_START_SPEED: f64 = 0.08;

/// Speed (logical px/ms) below which momentum stops.
const MOMENTUM_MIN_SPEED: f64 = 0.01;

/// Number of trailing motion samples averaged to estimate the release
/// velocity.  A short window stays responsive to a last-moment flick or
/// direction reversal, unlike an exponential average that lags the finger.
const VELOCITY_SAMPLE_WINDOW: usize = 5;

/// Maximum gap (compositor ms) between the last motion event and lift-off for
/// the gesture to still count as a fling.  A stationary finger produces no
/// motion events, so if the finger is held still longer than this before
/// lifting, the trailing samples are stale and no momentum is started.
const MOMENTUM_MAX_LIFT_IDLE: u32 = 50;

/// Scroll state for the bound seat. We only track a single finger (the first
/// one to touch down) as the scroll gesture; additional simultaneous fingers
/// are ignored.
#[derive(Default)]
pub(super) struct TouchScroll {
    active: Option<ActiveTouch>,
    /// Bumped whenever a new gesture begins.  Any in-flight momentum task
    /// captured the previous value and stops itself once it observes a
    /// mismatch, so a fresh touch immediately cancels a running fling.
    generation: usize,
    /// Fractional-line remainder carried between events so that sub-line
    /// finger movement is not lost.  Shared between the active drag and the
    /// momentum phase for continuity.
    accum: f64,
}

struct ActiveTouch {
    /// wl_touch point id that owns the gesture.
    id: i32,
    window_id: usize,
    last_pos: (f64, f64),
    /// Compositor event timestamp (milliseconds) of the last motion.
    last_time: u32,
    /// Recent `(dy, dt)` motion samples, newest last, bounded to
    /// `VELOCITY_SAMPLE_WINDOW`.  The release velocity is estimated from this
    /// window (positive dy == downward).
    samples: VecDeque<(f64, f64)>,
}

impl ActiveTouch {
    /// Record a motion sample, evicting the oldest once the window is full.
    fn push_sample(&mut self, dy: f64, dt: f64) {
        self.samples.push_back((dy, dt));
        if self.samples.len() > VELOCITY_SAMPLE_WINDOW {
            self.samples.pop_front();
        }
    }

    /// Release velocity (logical px/ms) over the trailing sample window, i.e.
    /// total travel divided by total elapsed time.  Windowing keeps the
    /// estimate faithful to a last-moment flick instead of lagging behind it.
    fn release_velocity(&self, time: u32) -> f64 {
        // Holding a finger still may generate no motion events before lift.
        if time.wrapping_sub(self.last_time) > MOMENTUM_MAX_LIFT_IDLE {
            return 0.0;
        }
        let (sum_dy, sum_dt) = self
            .samples
            .iter()
            .fold((0.0, 0.0), |(dy, dt), s| (dy + s.0, dt + s.1));
        if sum_dt > 0.0 {
            sum_dy / sum_dt
        } else {
            0.0
        }
    }
}

impl TouchScroll {
    /// Abandon any active gesture and invalidate any running momentum.
    pub(super) fn cancel(&mut self) {
        self.active = None;
        self.generation = self.generation.wrapping_add(1);
        self.accum = 0.0;
    }

    /// Fold `delta` logical pixels into the accumulator and return the whole
    /// number of scroll lines that have accrued.  The sign of the result
    /// matches the sign of the finger travel: dragging downward (positive)
    /// reveals older scrollback, matching a natural touchscreen gesture.
    fn take_lines(&mut self, delta: f64) -> i16 {
        self.accum += delta;
        let lines = (self.accum / PIXELS_PER_LINE).trunc();
        self.accum -= lines * PIXELS_PER_LINE;
        lines as i16
    }
}

impl TouchHandler for WaylandState {
    fn down(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _touch: &WlTouch,
        _serial: u32,
        time: u32,
        surface: WlSurface,
        id: i32,
        position: (f64, f64),
    ) {
        let ts = &mut self.touch_scroll;
        // A second finger arriving mid-gesture is ignored; check this before
        // the surface lookup so extra fingers do no wasted work.
        if ts.active.is_some() {
            return;
        }
        // Only the main window surface carries a window id; ignore touches on
        // e.g. the client-side-decoration frame.
        let Some(window_id) = SurfaceUserData::try_from_wl(&surface).map(|s| s.window_id) else {
            return;
        };
        // Starting a gesture cancels any momentum from the previous one.
        ts.cancel();
        ts.active = Some(ActiveTouch {
            id,
            window_id,
            last_pos: position,
            last_time: time,
            samples: VecDeque::new(),
        });
    }

    fn motion(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _touch: &WlTouch,
        time: u32,
        id: i32,
        position: (f64, f64),
    ) {
        let (window_id, lines) = {
            let ts = &mut self.touch_scroll;
            let Some(active) = ts.active.as_mut() else {
                return;
            };
            if active.id != id {
                return;
            }

            let dy = position.1 - active.last_pos.1;
            let dt = time.wrapping_sub(active.last_time).max(1) as f64;
            active.push_sample(dy, dt);
            active.last_pos = position;
            active.last_time = time;

            let window_id = active.window_id;
            (window_id, ts.take_lines(dy))
        };

        if lines != 0 {
            // Like pointer events, dispatch after the Wayland event loop
            // releases its mutable borrow of WaylandState.
            WaylandConnection::with_window_inner(window_id, move |inner| {
                inner.dispatch_touch_scroll(lines, position);
                Ok(())
            });
        }
    }

    fn up(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _touch: &WlTouch,
        _serial: u32,
        time: u32,
        id: i32,
    ) {
        let ts = &mut self.touch_scroll;
        // Lifting another finger must not end the primary gesture.
        let Some(active) = ts.active.take_if(|active| active.id == id) else {
            return;
        };

        let velocity = active.release_velocity(time);

        if velocity.abs() >= MOMENTUM_START_SPEED {
            start_momentum(active.window_id, ts.generation, velocity, active.last_pos);
        }
    }

    fn shape(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _touch: &WlTouch,
        _id: i32,
        _major: f64,
        _minor: f64,
    ) {
    }

    fn orientation(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _touch: &WlTouch,
        _id: i32,
        _orientation: f64,
    ) {
    }

    fn cancel(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _touch: &WlTouch) {
        self.touch_scroll.cancel();
    }
}

/// Spawn a kinetic-scroll task that keeps emitting scroll events with a
/// velocity that decays each tick until it falls below the stop threshold.
///
/// `generation` is the gesture id captured at lift-off; if a new gesture
/// starts (bumping the generation) this task stops on its next tick.
fn start_momentum(window_id: usize, generation: usize, mut velocity: f64, position: (f64, f64)) {
    promise::spawn::spawn_into_main_thread(async move {
        loop {
            Timer::after(MOMENTUM_TICK).await;

            let conn = match WaylandConnection::get() {
                Some(conn) => conn.wayland(),
                None => return,
            };

            let lines = {
                let mut state = conn.wayland_state.borrow_mut();
                let ts = &mut state.touch_scroll;
                // Superseded by a newer gesture (or a cancel) -> stop.
                if ts.generation != generation {
                    return;
                }
                let dy = velocity * MOMENTUM_TICK.as_millis() as f64;
                velocity *= MOMENTUM_FRICTION;
                ts.take_lines(dy)
            };

            // The window may have closed mid-fling; stop the task rather than
            // keep waking the main thread every tick until velocity decays.
            let Some(win) = conn.window_by_id(window_id) else {
                return;
            };
            if lines != 0 {
                win.borrow_mut().dispatch_touch_scroll(lines, position);
            }

            if velocity.abs() < MOMENTUM_MIN_SPEED {
                return;
            }
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_preserves_fractional_lines_in_both_directions() {
        let mut scroll = TouchScroll::default();
        assert_eq!(scroll.take_lines(0.75 * PIXELS_PER_LINE), 0);
        assert_eq!(scroll.take_lines(1.5 * PIXELS_PER_LINE), 2);
        assert_eq!(scroll.take_lines(-PIXELS_PER_LINE), 0);
        assert_eq!(scroll.take_lines(-0.25 * PIXELS_PER_LINE), -1);
    }

    #[test]
    fn cancel_invalidates_momentum_and_clears_partial_line() {
        let mut scroll = TouchScroll::default();
        let generation = scroll.generation;
        scroll.take_lines(0.75 * PIXELS_PER_LINE);
        scroll.cancel();
        assert_ne!(scroll.generation, generation);
        assert_eq!(scroll.take_lines(0.5 * PIXELS_PER_LINE), 0);
    }

    #[test]
    fn fling_velocity_uses_only_recent_travel_and_elapsed_time() {
        let mut touch = ActiveTouch {
            id: 0,
            window_id: 0,
            last_pos: (0.0, 0.0),
            last_time: 0,
            samples: VecDeque::new(),
        };
        assert_eq!(touch.release_velocity(0), 0.0);
        touch.push_sample(100.0, 1.0);
        for _ in 1..VELOCITY_SAMPLE_WINDOW {
            touch.push_sample(-2.0, 4.0);
        }
        touch.push_sample(0.0, 8.0);
        let travel = -2.0 * (VELOCITY_SAMPLE_WINDOW - 1) as f64;
        let elapsed = 4.0 * (VELOCITY_SAMPLE_WINDOW - 1) as f64 + 8.0;
        // The first (fast, opposite direction) sample has fallen out of the window.
        assert_eq!(touch.release_velocity(0), travel / elapsed);

        // Compositor timestamps are wrapping millisecond counters.
        touch.last_time = u32::MAX - 5;
        assert_eq!(touch.release_velocity(2), travel / elapsed);
        assert_eq!(touch.release_velocity(MOMENTUM_MAX_LIFT_IDLE), 0.0);
    }
}
