use std::cell::RefCell;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use config::ConfigHandle;
use smithay_client_toolkit::compositor::SurfaceData;
use smithay_client_toolkit::reexports::csd_frame::{DecorationsFrame, FrameClick};
use smithay_client_toolkit::seat::pointer::{
    PointerData, PointerDataExt, PointerEvent, PointerEventKind, PointerHandler,
};
use wayland_client::backend::ObjectId;
use wayland_client::protocol::wl_pointer::{ButtonState, WlPointer};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Proxy, QueueHandle};
use wezterm_input_types::{MousePress, DEFAULT_SCROLL_LINES_PER_TICK};

use crate::scroll::ScrollAccumulator;
use crate::wayland::SurfaceUserData;

use super::drag_and_drop::DragAndDropSession;
use super::state::WaylandState;
use super::WaylandConnection;

impl PointerHandler for WaylandState {
    fn pointer_frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        pointer: &WlPointer,
        events: &[PointerEvent],
    ) {
        let mut pstate = pointer
            .data::<PointerUserData>()
            .unwrap()
            .state
            .lock()
            .unwrap();

        for evt in events {
            if let PointerEventKind::Enter { .. } = &evt.kind {
                let surface_id = evt.surface.id();
                self.active_surface_id = RefCell::new(Some(surface_id.clone()));
                pstate.active_surface_id = Some(surface_id);
            }
            if let Some(serial) = event_serial(&evt) {
                *self.last_serial.borrow_mut() = serial;
                pstate.serial = serial;
            }
            let window_id = SurfaceUserData::try_from_wl(&evt.surface).map(|sud| sud.window_id);
            pstate.update_left_press(window_id, &evt.kind);
            // Route each event to its own surface because keyboard focus
            // updates and subsurfaces overwrite the shared active surface ID.
            if let Some(pending) = self.surface_to_pending.get(&evt.surface.id()) {
                let mut pending = pending.lock().unwrap();
                if pending.queue(evt) {
                    WaylandConnection::with_window_inner(pending.window_id, move |inner| {
                        inner.dispatch_pending_mouse();
                        Ok(())
                    });
                }
            }
        }
        self.pointer_window_frame(pointer, events);
    }
}

pub(super) struct PointerUserData {
    pub(super) pdata: PointerData,
    pub(super) state: Mutex<PointerState>,
}

impl PointerUserData {
    pub(super) fn new(seat: WlSeat) -> Self {
        Self {
            pdata: PointerData::new(seat),
            state: Default::default(),
        }
    }
}

/// Per-pointer state tracked across pointer events.
#[derive(Default)]
pub struct PointerState {
    active_surface_id: Option<ObjectId>,
    serial: u32,
    pub(super) left_press: Option<(usize, u32)>,
    /// Active drag-and-drop session, if any.
    pub drag_and_drop_session: Option<DragAndDropSession>,
}

impl PointerState {
    fn update_left_press(&mut self, window_id: Option<usize>, kind: &PointerEventKind) {
        match kind {
            PointerEventKind::Press {
                button: 0x110,
                serial,
                ..
            } => {
                self.left_press = window_id.map(|id| (id, *serial));
            }
            PointerEventKind::Release { button: 0x110, .. } | PointerEventKind::Leave { .. } => {
                self.left_press = None;
            }
            _ => {}
        }
    }
}

impl PointerDataExt for PointerUserData {
    fn pointer_data(&self) -> &PointerData {
        &self.pdata
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PendingMouseEvent {
    Button {
        button: MousePress,
        state: ButtonState,
        serial: u32,
    },
    Leave,
}

#[derive(Debug, PartialEq)]
pub(super) struct PendingMouseBatch {
    pub(super) before_move: Vec<PendingMouseEvent>,
    pub(super) coords: Option<(f64, f64)>,
    pub(super) after_move: Vec<PendingMouseEvent>,
    pub(super) scroll: (i16, i16),
    pub(super) trailing_leave: bool,
}

#[derive(Clone, Debug)]
pub struct PendingMouse {
    window_id: usize,
    surface_coords: Option<(f64, f64)>,
    events: Vec<PendingMouseEvent>,
    /// Scroll accumulated since the last dispatch.
    scroll: ScrollAccumulator,
    /// This window's configuration, used to scale scroll deltas.
    pub(super) config: ConfigHandle,
    in_window: bool,
}

impl PendingMouse {
    pub(super) fn create(window_id: usize, config: ConfigHandle) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self {
            window_id,
            events: vec![],
            scroll: ScrollAccumulator::default(),
            surface_coords: None,
            config,
            in_window: false,
        }))
    }

    pub(super) fn queue(&mut self, evt: &PointerEvent) -> bool {
        self.queue_kind(&evt.kind, evt.position)
    }

    pub(super) fn queue_kind(&mut self, kind: &PointerEventKind, position: (f64, f64)) -> bool {
        match kind {
            PointerEventKind::Enter { .. } => {
                self.in_window = true;
                false
            }
            PointerEventKind::Leave { .. } => {
                self.surface_coords = None;
                if !self.in_window {
                    return false;
                }
                self.in_window = false;
                let changed = self.events.is_empty();
                self.events.push(PendingMouseEvent::Leave);
                changed
            }
            PointerEventKind::Motion { .. } => {
                let changed = self.surface_coords.is_none();
                self.surface_coords.replace(position);
                self.scroll.reset();
                changed
            }
            PointerEventKind::Press { button, serial, .. }
            | PointerEventKind::Release { button, serial, .. } => {
                fn linux_button(b: u32) -> Option<MousePress> {
                    // See BTN_LEFT and friends in <linux/input-event-codes.h>
                    match b {
                        0x110 => Some(MousePress::Left),
                        0x111 => Some(MousePress::Right),
                        0x112 => Some(MousePress::Middle),
                        _ => None,
                    }
                }
                let button = match linux_button(*button) {
                    Some(button) => button,
                    None => return false,
                };
                let changed = self.events.is_empty();
                let state = match kind {
                    PointerEventKind::Press { .. } => ButtonState::Pressed,
                    PointerEventKind::Release { .. } => ButtonState::Released,
                    _ => unreachable!(),
                };
                self.events.push(PendingMouseEvent::Button {
                    button,
                    state,
                    serial: *serial,
                });
                changed
            }
            PointerEventKind::Axis {
                horizontal,
                vertical,
                ..
            } => {
                // Normalize the scroll input into terminal lines here, before the value is stored.
                //
                // - `discrete`, when present, counts effective scrolling ticks.
                // - `absolute` is in surface-local units, but how many per tick isn't defined by
                //   the protocol (compositors vary: Mutter ~10, KWin ~15; Qt assumes 10).
                //   => We fall back to 10 units like Qt.
                const ABSOLUTE_SURFACE_UNITS_PER_TICK: f64 = 10.0;
                let lines_per_tick = self
                    .config
                    .mouse_scroll_lines_per_tick(DEFAULT_SCROLL_LINES_PER_TICK as f64);
                let scroll_delta = |discrete: i32, absolute: f64| -> f64 {
                    let ticks = if discrete != 0 {
                        discrete as f64
                    } else {
                        absolute / ABSOLUTE_SURFACE_UNITS_PER_TICK
                    };
                    ticks * lines_per_tick
                };

                let lines_delta = scroll_delta(vertical.discrete, vertical.absolute);
                let cols_delta = scroll_delta(horizontal.discrete, horizontal.absolute);

                self.scroll.add_frac(lines_delta, cols_delta);
                log::trace!(
                    "wayland scroll: lines={} cols={} accum=({})",
                    lines_delta,
                    cols_delta,
                    self.scroll
                );
                true
            }
        }
    }

    pub(super) fn take(pending: &Arc<Mutex<Self>>) -> PendingMouseBatch {
        let (mut events, coords, scroll, in_window) = {
            let mut pending = pending.lock().unwrap();
            (
                std::mem::take(&mut pending.events),
                pending.surface_coords.take(),
                pending.scroll.take(),
                pending.in_window,
            )
        };
        // Drain events through the last non-trailing leave before saved motion
        // coordinates because leave clears earlier coordinates, while keeping a
        // trailing leave after scroll and skipping empty redundant dispatches.
        let trailing_leave = !in_window && matches!(events.last(), Some(PendingMouseEvent::Leave));
        if trailing_leave {
            events.pop();
        }
        let split = events
            .iter()
            .rposition(|e| matches!(e, PendingMouseEvent::Leave))
            .map_or(0, |i| i + 1);
        let after_move = events.split_off(split);
        PendingMouseBatch {
            before_move: events,
            coords,
            after_move,
            scroll,
            trailing_leave,
        }
    }

    pub(super) fn in_window(pending: &Arc<Mutex<Self>>) -> bool {
        pending.lock().unwrap().in_window
    }

    pub(super) fn window_id(pending: &Arc<Mutex<Self>>) -> usize {
        pending.lock().unwrap().window_id
    }
}

fn event_serial(event: &PointerEvent) -> Option<u32> {
    Some(match event.kind {
        PointerEventKind::Enter { serial, .. } => serial,
        PointerEventKind::Leave { serial, .. } => serial,
        PointerEventKind::Press { serial, .. } => serial,
        PointerEventKind::Release { serial, .. } => serial,
        _ => return None,
    })
}

impl WaylandState {
    pub(super) fn clear_pointer_state(&mut self) {
        for pending in self.surface_to_pending.values() {
            let mut pending = pending.lock().unwrap();
            if pending.queue_kind(&PointerEventKind::Leave { serial: 0 }, (0.0, 0.0)) {
                let window_id = pending.window_id;
                WaylandConnection::with_window_inner(window_id, move |inner| {
                    inner.dispatch_pending_mouse();
                    Ok(())
                });
            }
        }
    }

    fn pointer_window_frame(&mut self, pointer: &WlPointer, events: &[PointerEvent]) {
        let windows = self.windows.borrow();

        for evt in events {
            let surface = &evt.surface;
            if surface.id() == self.active_surface_id.borrow().as_ref().unwrap().clone() {
                let (x, y) = evt.position;
                let parent_surface = match evt.surface.data::<SurfaceData>() {
                    Some(data) => match data.parent_surface() {
                        Some(sd) => sd,
                        None => continue,
                    },
                    None => continue,
                };

                let wid = SurfaceUserData::from_wl(parent_surface).window_id;
                let mut inner = windows.get(&wid).unwrap().borrow_mut();

                match evt.kind {
                    PointerEventKind::Enter { .. } => {
                        inner.window_frame.click_point_moved(
                            Duration::ZERO,
                            &evt.surface.id(),
                            x,
                            y,
                        );
                    }
                    PointerEventKind::Leave { .. } => {
                        inner.window_frame.click_point_left();
                    }
                    PointerEventKind::Motion { .. } => {
                        inner.window_frame.click_point_moved(
                            Duration::ZERO,
                            &evt.surface.id(),
                            x,
                            y,
                        );
                    }
                    PointerEventKind::Press { button, serial, .. }
                    | PointerEventKind::Release { button, serial, .. } => {
                        let pressed = if matches!(evt.kind, PointerEventKind::Press { .. }) {
                            true
                        } else {
                            false
                        };
                        let click = match button {
                            0x110 => FrameClick::Normal,
                            0x111 => FrameClick::Alternate,
                            _ => continue,
                        };
                        if let Some(action) =
                            inner.window_frame.on_click(Duration::ZERO, click, pressed)
                        {
                            inner.frame_action(pointer, serial, action);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay_client_toolkit::seat::pointer::AxisScroll;

    fn test_pending_mouse() -> Arc<Mutex<PendingMouse>> {
        PendingMouse::create(1, ConfigHandle::default_config())
    }

    // Coalesced leave, enter, motion, and press splits leave before motion and press after.
    #[test]
    fn coalesced_leave_enter_motion_press_preserves_leave() {
        let pending = test_pending_mouse();
        {
            let mut p = pending.lock().unwrap();
            p.queue_kind(&PointerEventKind::Enter { serial: 1 }, (0.0, 0.0));
            p.queue_kind(&PointerEventKind::Leave { serial: 2 }, (0.0, 0.0));
            p.queue_kind(&PointerEventKind::Enter { serial: 3 }, (10.0, 20.0));
            p.queue_kind(&PointerEventKind::Motion { time: 4 }, (10.0, 20.0));
            p.queue_kind(
                &PointerEventKind::Press {
                    time: 5,
                    button: 0x110,
                    serial: 6,
                },
                (10.0, 20.0),
            );
        }

        assert!(PendingMouse::in_window(&pending));
        let batch = PendingMouse::take(&pending);
        assert_eq!(batch.before_move, vec![PendingMouseEvent::Leave]);
        assert_eq!(batch.coords, Some((10.0, 20.0)));
        assert_eq!(
            batch.after_move,
            vec![PendingMouseEvent::Button {
                button: MousePress::Left,
                state: ButtonState::Pressed,
                serial: 6,
            }]
        );
        assert!(!batch.trailing_leave);
    }

    // A tail leave followed by re-entry and motion stays non-trailing while in_window is true.
    #[test]
    fn leave_at_tail_with_reentry_motion_is_not_trailing() {
        let pending = test_pending_mouse();
        {
            let mut p = pending.lock().unwrap();
            p.queue_kind(&PointerEventKind::Enter { serial: 1 }, (0.0, 0.0));
            p.queue_kind(
                &PointerEventKind::Press {
                    time: 2,
                    button: 0x110,
                    serial: 3,
                },
                (0.0, 0.0),
            );
            p.queue_kind(&PointerEventKind::Leave { serial: 4 }, (0.0, 0.0));
            p.queue_kind(&PointerEventKind::Enter { serial: 5 }, (30.0, 40.0));
            p.queue_kind(&PointerEventKind::Motion { time: 6 }, (30.0, 40.0));
        }

        assert!(PendingMouse::in_window(&pending));
        let batch = PendingMouse::take(&pending);
        assert_eq!(
            batch.before_move,
            vec![
                PendingMouseEvent::Button {
                    button: MousePress::Left,
                    state: ButtonState::Pressed,
                    serial: 3,
                },
                PendingMouseEvent::Leave,
            ]
        );
        assert_eq!(batch.coords, Some((30.0, 40.0)));
        assert_eq!(batch.after_move, Vec::new());
        assert!(!batch.trailing_leave);
    }

    // Multiple leaves in one batch split at the last leave before trailing events.
    #[test]
    fn multiple_leaves_split_at_last_leave() {
        let pending = test_pending_mouse();
        {
            let mut p = pending.lock().unwrap();
            p.queue_kind(&PointerEventKind::Enter { serial: 1 }, (0.0, 0.0));
            p.queue_kind(&PointerEventKind::Leave { serial: 2 }, (0.0, 0.0));
            p.queue_kind(&PointerEventKind::Enter { serial: 3 }, (0.0, 0.0));
            p.queue_kind(
                &PointerEventKind::Press {
                    time: 4,
                    button: 0x110,
                    serial: 5,
                },
                (0.0, 0.0),
            );
            p.queue_kind(&PointerEventKind::Leave { serial: 6 }, (0.0, 0.0));
            p.queue_kind(&PointerEventKind::Enter { serial: 7 }, (30.0, 40.0));
            p.queue_kind(&PointerEventKind::Motion { time: 8 }, (30.0, 40.0));
            p.queue_kind(
                &PointerEventKind::Press {
                    time: 9,
                    button: 0x111,
                    serial: 10,
                },
                (30.0, 40.0),
            );
        }

        let batch = PendingMouse::take(&pending);
        assert_eq!(
            batch.before_move,
            vec![
                PendingMouseEvent::Leave,
                PendingMouseEvent::Button {
                    button: MousePress::Left,
                    state: ButtonState::Pressed,
                    serial: 5,
                },
                PendingMouseEvent::Leave,
            ]
        );
        assert_eq!(batch.coords, Some((30.0, 40.0)));
        assert_eq!(
            batch.after_move,
            vec![PendingMouseEvent::Button {
                button: MousePress::Right,
                state: ButtonState::Pressed,
                serial: 10,
            }]
        );
        assert!(!batch.trailing_leave);
    }

    // Leaving clears previously queued motion coordinates across a re-enter without motion.
    #[test]
    fn leave_clears_prior_motion_coordinates() {
        let pending = test_pending_mouse();
        {
            let mut p = pending.lock().unwrap();
            p.queue_kind(&PointerEventKind::Enter { serial: 1 }, (0.0, 0.0));
            p.queue_kind(&PointerEventKind::Motion { time: 2 }, (12.0, 34.0));
            p.queue_kind(&PointerEventKind::Leave { serial: 3 }, (0.0, 0.0));
            p.queue_kind(&PointerEventKind::Enter { serial: 4 }, (56.0, 78.0));
        }

        let batch = PendingMouse::take(&pending);
        assert_eq!(batch.coords, None);
        assert_eq!(batch.before_move, vec![PendingMouseEvent::Leave]);
    }

    // Press, scroll, and leave orders button and scroll before trailing leave and empties on take.
    #[test]
    fn press_scroll_leave_orders_trailing_leave_and_empties_second_take() {
        let pending = test_pending_mouse();
        {
            let mut p = pending.lock().unwrap();
            p.queue_kind(&PointerEventKind::Enter { serial: 1 }, (0.0, 0.0));
            p.queue_kind(
                &PointerEventKind::Press {
                    time: 2,
                    button: 0x110,
                    serial: 3,
                },
                (0.0, 0.0),
            );
            p.queue_kind(
                &PointerEventKind::Axis {
                    time: 4,
                    horizontal: AxisScroll::default(),
                    vertical: AxisScroll {
                        discrete: 1,
                        ..AxisScroll::default()
                    },
                    source: None,
                },
                (0.0, 0.0),
            );
            p.queue_kind(&PointerEventKind::Leave { serial: 5 }, (0.0, 0.0));
        }

        assert!(!PendingMouse::in_window(&pending));
        let batch = PendingMouse::take(&pending);
        assert_eq!(batch.before_move, Vec::new());
        assert_eq!(batch.coords, None);
        assert_eq!(
            batch.after_move,
            vec![PendingMouseEvent::Button {
                button: MousePress::Left,
                state: ButtonState::Pressed,
                serial: 3,
            }]
        );
        assert_ne!(batch.scroll.0, 0);
        assert!(batch.trailing_leave);

        let second = PendingMouse::take(&pending);
        assert_eq!(
            second,
            PendingMouseBatch {
                before_move: vec![],
                coords: None,
                after_move: vec![],
                scroll: (0, 0),
                trailing_leave: false,
            }
        );
    }

    // Duplicate leave while already outside the window queues nothing and returns false.
    #[test]
    fn duplicate_leave_outside_window_is_ignored() {
        let pending = test_pending_mouse();
        let queued = pending
            .lock()
            .unwrap()
            .queue_kind(&PointerEventKind::Leave { serial: 1 }, (0.0, 0.0));
        assert!(!queued);
        let batch = PendingMouse::take(&pending);
        assert_eq!(
            batch,
            PendingMouseBatch {
                before_move: vec![],
                coords: None,
                after_move: vec![],
                scroll: (0, 0),
                trailing_leave: false,
            }
        );
    }

    // Left press tracking records window and serial and clears on release, leave, or non-window.
    #[test]
    fn pointer_state_tracks_left_press() {
        let mut state = PointerState::default();
        assert_eq!(state.left_press, None);

        state.update_left_press(
            Some(1),
            &PointerEventKind::Press {
                time: 1,
                button: 0x110,
                serial: 10,
            },
        );
        assert_eq!(state.left_press, Some((1, 10)));

        state.update_left_press(
            Some(1),
            &PointerEventKind::Press {
                time: 2,
                button: 0x111,
                serial: 11,
            },
        );
        state.update_left_press(
            Some(1),
            &PointerEventKind::Release {
                time: 3,
                button: 0x111,
                serial: 12,
            },
        );
        state.update_left_press(Some(2), &PointerEventKind::Enter { serial: 13 });
        state.update_left_press(Some(2), &PointerEventKind::Motion { time: 4 });
        assert_eq!(state.left_press, Some((1, 10)));

        state.update_left_press(
            Some(1),
            &PointerEventKind::Release {
                time: 5,
                button: 0x110,
                serial: 14,
            },
        );
        assert_eq!(state.left_press, None);

        state.update_left_press(
            Some(2),
            &PointerEventKind::Press {
                time: 6,
                button: 0x110,
                serial: 20,
            },
        );
        assert_eq!(state.left_press, Some((2, 20)));
        state.update_left_press(Some(2), &PointerEventKind::Leave { serial: 21 });
        assert_eq!(state.left_press, None);

        state.update_left_press(
            Some(1),
            &PointerEventKind::Press {
                time: 7,
                button: 0x110,
                serial: 30,
            },
        );
        state.update_left_press(
            None,
            &PointerEventKind::Press {
                time: 8,
                button: 0x110,
                serial: 31,
            },
        );
        assert_eq!(state.left_press, None);
    }
}
