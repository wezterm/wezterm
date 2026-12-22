use std::any::Any;
use std::cell::RefCell;
use std::cmp::max;
use std::convert::TryInto;
use std::io::Read;
use std::num::NonZeroU32;
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail};
use async_io::Timer;
use async_trait::async_trait;
use config::ConfigHandle;
use promise::{Future, Promise};
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle,
    WaylandWindowHandle, WindowHandle,
};
use smithay_client_toolkit::compositor::{CompositorHandler, SurfaceData, SurfaceDataExt};
use smithay_client_toolkit::data_device_manager::ReadPipe;
use smithay_client_toolkit::globals::GlobalData;
use smithay_client_toolkit::reexports::csd_frame::{
    DecorationsFrame, FrameAction, ResizeEdge, WindowState as SCTKWindowState,
};
use smithay_client_toolkit::reexports::protocols::xdg::shell::client::xdg_toplevel::ResizeEdge as XdgResizeEdge;
use smithay_client_toolkit::seat::pointer::CursorIcon;
use smithay_client_toolkit::shell::xdg::fallback_frame::FallbackFrame;
use smithay_client_toolkit::shell::xdg::window::{
    DecorationMode, Window as XdgWindow, WindowConfigure, WindowDecorations as Decorations,
    WindowHandler,
};
use smithay_client_toolkit::shell::xdg::XdgSurface;
use smithay_client_toolkit::shell::WaylandSurface;
use wayland_client::protocol::wl_callback::WlCallback;
use wayland_client::protocol::wl_keyboard::{Event as WlKeyboardEvent, KeyState};
use wayland_client::protocol::wl_pointer::{ButtonState, WlPointer};
use wayland_client::protocol::wl_region::WlRegion;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection as WConnection, Dispatch, Proxy, QueueHandle};
use wayland_egl::{is_available as egl_is_available, WlEglSurface};
use wayland_protocols::ext::background_effect::v1::client::ext_background_effect_manager_v1::ExtBackgroundEffectManagerV1;
use wayland_protocols::ext::background_effect::v1::client::ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1;
use wayland_protocols_plasma::blur::client::org_kde_kwin_blur::OrgKdeKwinBlur;
use wayland_protocols_plasma::blur::client::org_kde_kwin_blur_manager::OrgKdeKwinBlurManager;
use wezterm_font::FontConfiguration;
use wezterm_input_types::{
    KeyboardLedStatus, Modifiers, MouseButtons, MouseEvent, MouseEventKind, MousePress,
    ScreenPoint, WindowDecorations,
};

use crate::wayland::WaylandConnection;
use crate::x11::KeyboardWithFallback;
use crate::{
    Appearance, Clipboard, Connection, ConnectionOps, Dimensions, Point, Rect,
    RequestedWindowGeometry, ResizeIncrement, ResolvedGeometry, Window, WindowEvent,
    WindowEventSender, WindowKeyEvent, WindowOps, WindowState,
};

/// Wayland-specific coordinate conversion methods for Dimensions
trait WaylandDimensions {
    fn dpi_factor(&self) -> f64;
    fn pixels_to_surface(&self, pixels: i32) -> i32;
    fn surface_to_pixels(&self, surface: i32) -> i32;
}

impl WaylandDimensions for Dimensions {
    fn dpi_factor(&self) -> f64 {
        self.dpi as f64 / crate::DEFAULT_DPI as f64
    }

    fn pixels_to_surface(&self, pixels: i32) -> i32 {
        // Take care to round up, otherwise we can lose a pixel
        // and that can effectively lose the final row of the terminal
        (pixels as f64 / self.dpi_factor()).ceil() as i32
    }

    fn surface_to_pixels(&self, surface: i32) -> i32 {
        (surface as f64 * self.dpi_factor()).ceil() as i32
    }
}

use super::pointer::{PendingMouse, PendingMouseEvent, PointerUserData};
use super::state::WaylandState;

#[derive(Debug)]
pub(super) struct KeyRepeatState {
    pub(super) when: Instant,
    pub(super) event: WindowKeyEvent,
}

impl KeyRepeatState {
    pub(super) fn schedule(state: Arc<Mutex<Self>>, window_id: usize) {
        promise::spawn::spawn_into_main_thread(async move {
            let delay;
            let gap;
            {
                let conn = WaylandConnection::get().unwrap().wayland();
                let (rate, ddelay) = {
                    let wstate = conn.wayland_state.borrow();
                    (
                        wstate.key_repeat_rate as u64,
                        wstate.key_repeat_delay as u64,
                    )
                };
                if rate == 0 {
                    return;
                }
                delay = Duration::from_millis(ddelay);
                gap = Duration::from_millis(1000 / rate);
            }

            let mut initial = true;
            Timer::after(delay).await;
            loop {
                {
                    let handle = {
                        let conn = WaylandConnection::get().unwrap().wayland();
                        match conn.window_by_id(window_id) {
                            Some(handle) => handle,
                            None => return,
                        }
                    };

                    let mut inner = handle.borrow_mut();

                    if inner.key_repeat.as_ref().map(|(_, k)| Arc::as_ptr(k))
                        != Some(Arc::as_ptr(&state))
                    {
                        // Key was released and/or some other key is doing
                        // its own repetition now
                        return;
                    }

                    let mut st = state.lock().unwrap();

                    let mut repeat_count = 1;

                    let mut elapsed = st.when.elapsed();
                    if initial {
                        elapsed -= delay;
                        initial = false;
                    }

                    // If our scheduling interval is longer than the repeat
                    // gap, we need to inflate the repeat count to match
                    // the intended rate
                    while elapsed >= gap {
                        repeat_count += 1;
                        elapsed -= gap;
                    }

                    let event = match st.event.clone() {
                        WindowKeyEvent::KeyEvent(mut key) => {
                            key.repeat_count = repeat_count;
                            WindowEvent::KeyEvent(key)
                        }
                        WindowKeyEvent::RawKeyEvent(mut raw) => {
                            raw.repeat_count = repeat_count;
                            WindowEvent::RawKeyEvent(raw)
                        }
                    };

                    inner.events.dispatch(event);

                    st.when = Instant::now();
                }

                Timer::after(gap).await;
            }
        })
        .detach();
    }
}

enum WaylandWindowEvent {
    Close,
    Request(WindowConfigure),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Ord, PartialOrd)]
pub struct WaylandWindow(usize);

impl WaylandWindow {
    pub async fn new_window<F>(
        class_name: &str,
        name: &str,
        geometry: RequestedWindowGeometry,
        config: Option<&ConfigHandle>,
        _font_config: Rc<FontConfiguration>,
        event_handler: F,
    ) -> anyhow::Result<Window>
    where
        F: 'static + FnMut(WindowEvent, &Window),
    {
        let config = match config {
            Some(c) => c.clone(),
            None => config::configuration(),
        };

        let conn = WaylandConnection::get()
            .ok_or_else(|| {
                anyhow!(
                    "new_window must be called on the gui thread after Connection:init has succeed",
                )
            })?
            .wayland();

        let window_id = conn.next_window_id();
        let pending_event = Arc::new(Mutex::new(PendingEvent::default()));

        let (pending_first_configure, wait_configure) = async_channel::bounded(1);

        let qh = conn.event_queue.borrow().handle();

        // We need user data so we can get the window_id => WaylandWindowInner during a handler
        let surface_data = SurfaceUserData {
            surface_data: SurfaceData::default(),
            window_id,
        };
        let surface = {
            let compositor = &conn.wayland_state.borrow().compositor;
            compositor.create_surface_with_data(&qh, surface_data)
        };

        let ResolvedGeometry {
            x: _,
            y: _,
            width,
            height,
        } = conn.resolve_geometry(geometry);

        let dimensions = Dimensions {
            pixel_width: width,
            pixel_height: height,
            dpi: config.dpi.unwrap_or(crate::DEFAULT_DPI) as usize,
        };

        let window = {
            let xdg_shell = &conn.wayland_state.borrow().xdg;
            let initial_decorations =
                if !config.window_decorations.contains(WindowDecorations::TITLE) {
                    Decorations::None
                } else {
                    Decorations::RequestServer
                };
            xdg_shell.create_window(surface.clone(), initial_decorations, &qh)
        };

        window.set_app_id(class_name.to_string());
        window.set_title(name.to_string());

        let decor_mode = if !config.window_decorations.contains(WindowDecorations::TITLE) {
            None
        } else if config.window_decorations == WindowDecorations::default() {
            Some(DecorationMode::Server)
        } else {
            Some(DecorationMode::Client)
        };
        window.request_decoration_mode(decor_mode);

        let mut window_frame = {
            let wayland_state = &conn.wayland_state.borrow();
            let shm = &wayland_state.shm;
            let subcompositor = wayland_state.subcompositor.clone();
            FallbackFrame::new(&window, shm, subcompositor, qh.clone())
                .expect("failed to create csd frame")
        };
        let hidden = match decor_mode {
            Some(DecorationMode::Client) => false,
            _ => true,
        };
        window_frame.set_hidden(hidden);
        if !hidden {
            window_frame.resize(
                NonZeroU32::new(dimensions.pixel_width as u32)
                    .ok_or_else(|| anyhow!("dimensions {dimensions:?} are invalid"))?,
                NonZeroU32::new(dimensions.pixel_height as u32)
                    .ok_or_else(|| anyhow!("dimensions {dimensions:?} are invalid"))?,
            );
        }

        window.set_min_size(Some((32, 32)));
        let (x, y) = window_frame.location();
        let surface_width = dimensions.pixels_to_surface(dimensions.pixel_width as i32);
        let surface_height = dimensions.pixels_to_surface(dimensions.pixel_height as i32);
        window
            .xdg_surface()
            .set_window_geometry(x, y, surface_width, surface_height);
        window.commit();

        let pending_mouse = PendingMouse::create(window_id, config.clone());

        {
            let surface_to_pending = &mut conn.wayland_state.borrow_mut().surface_to_pending;
            surface_to_pending.insert(surface.id(), Arc::clone(&pending_mouse));
        }

        let appearance = conn.get_appearance();

        let inner = Rc::new(RefCell::new(WaylandWindowInner {
            events: WindowEventSender::new(event_handler),
            surface_factor: 1.0,
            invalidated: false,
            window: Some(window),
            window_frame,
            dimensions,
            resize_increments: None,
            window_state: WindowState::default(),
            last_mouse_coords: Point::new(0, 0),
            mouse_buttons: MouseButtons::NONE,
            dragging: false,

            modifiers: Modifiers::NONE,
            leds: KeyboardLedStatus::empty(),

            key_repeat: None,
            pending_event,
            pending_mouse,

            pending_first_configure: Some(pending_first_configure),
            frame_callback: None,

            text_cursor: None,
            appearance,

            config,

            title: None,

            wegl_surface: None,
            gl_state: None,
            ext_background_effect_surface: None,
        }));

        let window_handle = Window::Wayland(WaylandWindow(window_id));

        inner
            .borrow_mut()
            .events
            .assign_window(window_handle.clone());

        inner.borrow_mut().update_window_background_blur();

        {
            let windows = &conn.wayland_state.borrow().windows;
            windows.borrow_mut().insert(window_id, inner.clone());
        };

        wait_configure.recv().await?;

        Ok(window_handle)
    }
}

#[async_trait(?Send)]
impl WindowOps for WaylandWindow {
    fn show(&self) {
        WaylandConnection::with_window_inner(self.0, |inner| {
            inner.show();
            Ok(())
        });
    }

    fn notify<T: Any + Send + Sync>(&self, t: T)
    where
        Self: Sized,
    {
        WaylandConnection::with_window_inner(self.0, move |inner| {
            inner
                .events
                .dispatch(WindowEvent::Notification(Box::new(t)));
            Ok(())
        });
    }

    async fn enable_opengl(&self) -> anyhow::Result<Rc<glium::backend::Context>> {
        let window = self.0;
        promise::spawn::spawn(async move {
            if let Some(handle) = Connection::get().unwrap().wayland().window_by_id(window) {
                let mut inner = handle.borrow_mut();
                inner.enable_opengl()
            } else {
                anyhow::bail!("invalid window");
            }
        })
        .await
    }

    fn hide(&self) {
        WaylandConnection::with_window_inner(self.0, move |inner| {
            inner.window.as_ref().unwrap().set_minimized();
            Ok(())
        });
    }

    fn close(&self) {
        WaylandConnection::with_window_inner(self.0, |inner| {
            inner.close();
            Ok(())
        });
    }

    fn set_cursor(&self, cursor: Option<CursorIcon>) {
        WaylandConnection::with_window_inner(self.0, move |inner| {
            inner.set_cursor(cursor);
            Ok(())
        });
    }

    fn invalidate(&self) {
        WaylandConnection::with_window_inner(self.0, |inner| {
            inner.invalidate();
            Ok(())
        });
    }

    fn set_text_cursor_position(&self, cursor: Rect) {
        WaylandConnection::with_window_inner(self.0, move |inner| {
            inner.set_text_cursor_position(cursor);
            Ok(())
        });
    }

    fn set_title(&self, title: &str) {
        let title = title.to_owned();
        WaylandConnection::with_window_inner(self.0, |inner| {
            inner.set_title(title);
            Ok(())
        });
    }

    fn set_inner_size(&self, width: usize, height: usize) {
        WaylandConnection::with_window_inner(self.0, move |inner| {
            inner.set_inner_size(width, height);
            Ok(())
        });
    }

    fn request_drag_move(&self) {
        let Some(conn) = WaylandConnection::get() else {
            return;
        };
        let Some((window_id, serial)) = conn.wayland().dispatched_left_press.get() else {
            return;
        };
        if window_id != self.0 {
            return;
        }
        WaylandConnection::with_window_inner(self.0, move |inner| {
            inner.request_drag_move(window_id, serial);
            Ok(())
        });
    }

    fn set_resize_increments(&self, incr: ResizeIncrement) {
        WaylandConnection::with_window_inner(self.0, move |inner| {
            inner.set_resize_increments(incr)
        });
    }

    fn get_clipboard(&self, clipboard: Clipboard) -> Future<String> {
        let mut promise = Promise::new();
        let future = promise.get_future().unwrap();
        let promise = Arc::new(Mutex::new(promise));
        promise::spawn::spawn_into_main_thread(async move {
            let conn = crate::Connection::get().unwrap().wayland();
            // Clone the Arc before dropping the borrow so get_clipboard_data can re-borrow
            // wayland_state internally (so we don't have to pass all state manually).
            let copy_paste_offer = conn.wayland_state.borrow().copy_paste_offer.clone();
            match copy_paste_offer
                .lock()
                .unwrap()
                .get_clipboard_data(clipboard)
            {
                Ok(read) => {
                    std::thread::spawn(move || {
                        let mut promise = promise.lock().unwrap();
                        match read_pipe_with_timeout(read) {
                            Ok(result) => {
                                // Normalize the text to unix line endings, otherwise
                                // copying from eg: firefox inserts a lot of blank
                                // lines, and that is super annoying.
                                promise.ok(result.replace("\r\n", "\n"));
                            }
                            Err(e) => {
                                log::error!("while reading clipboard: {}", e);
                                promise.err(anyhow!("{}", e));
                            }
                        };
                    });
                }
                Err(e) => {
                    // Report the error on the Promise
                    promise.lock().unwrap().err(e);
                }
            };
        })
        .detach();
        future
    }

    fn set_clipboard(&self, clipboard: Clipboard, text: String) {
        promise::spawn::spawn_into_main_thread(async move {
            let conn = crate::Connection::get().unwrap().wayland();
            // Clone the Arc before dropping the borrow so set_clipboard_data can re-borrow
            // wayland_state internally (so we don't have to pass all state manually).
            let copy_paste_offer = conn.wayland_state.borrow().copy_paste_offer.clone();
            copy_paste_offer
                .lock()
                .unwrap()
                .set_clipboard_data(clipboard, text);
        })
        .detach();
    }

    fn toggle_fullscreen(&self) {
        WaylandConnection::with_window_inner(self.0, move |inner| {
            if inner.window_state.contains(WindowState::FULL_SCREEN) {
                inner.window.as_ref().unwrap().unset_fullscreen();
            } else {
                inner.window.as_ref().unwrap().set_fullscreen(None);
            }
            Ok(())
        });
    }

    fn maximize(&self) {
        WaylandConnection::with_window_inner(self.0, move |inner| Ok(inner.maximize()));
    }

    fn restore(&self) {
        WaylandConnection::with_window_inner(self.0, move |inner| Ok(inner.restore()));
    }

    fn config_did_change(&self, config: &ConfigHandle) {
        let config = config.clone();
        WaylandConnection::with_window_inner(self.0, move |inner| {
            inner.config_did_change(config);
            Ok(())
        });
    }
}
#[derive(Default, Clone, Debug)]
pub(crate) struct PendingEvent {
    pub(crate) close: bool,
    pub(crate) had_configure_event: bool,
    refresh_decorations: bool,
    // XXX: configure and window_configure could probably be combined, but right now configure only
    // queues a new size, so it can be out of sync. Example would be maximizing and minimizing winodw
    pub(crate) configure: Option<(u32, u32)>,
    pub(crate) window_configure: Option<WindowConfigure>,
    pub(crate) dpi: Option<i32>,
    pub(crate) window_state: Option<WindowState>,
}

pub(crate) fn read_pipe_with_timeout(mut file: ReadPipe) -> anyhow::Result<String> {
    let mut result = Vec::new();

    // set non-blocking I/O on the pipe
    // (adapted from FileDescriptor::set_non_blocking_impl in /filedescriptor/src/unix.rs)
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) } != 0 {
        bail!(
            "failed to change non-blocking mode: {}",
            std::io::Error::last_os_error()
        )
    }

    let mut pfd = libc::pollfd {
        fd: file.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };

    let mut buf = [0u8; 8192];

    loop {
        if unsafe { libc::poll(&mut pfd, 1, 3000) == 1 } {
            match file.read(&mut buf) {
                Ok(size) if size == 0 => {
                    break;
                }
                Ok(size) => {
                    result.extend_from_slice(&buf[..size]);
                }
                Err(e) => bail!("error reading from pipe: {}", e),
            }
        } else {
            bail!("timed out reading from pipe");
        }
    }

    Ok(String::from_utf8(result)?)
}

pub struct WaylandWindowInner {
    pub(crate) events: WindowEventSender,
    surface_factor: f64,
    window: Option<XdgWindow>,
    pub(super) window_frame: FallbackFrame<WaylandState>,
    dimensions: Dimensions,
    resize_increments: Option<ResizeIncrement>,
    window_state: WindowState,
    last_mouse_coords: Point,
    mouse_buttons: MouseButtons,
    dragging: bool,
    modifiers: Modifiers,
    leds: KeyboardLedStatus,
    pub(super) key_repeat: Option<(u32, Arc<Mutex<KeyRepeatState>>)>,
    pub(super) pending_event: Arc<Mutex<PendingEvent>>,
    pub(super) pending_mouse: Arc<Mutex<PendingMouse>>,
    pending_first_configure: Option<async_channel::Sender<()>>,
    frame_callback: Option<WlCallback>,
    invalidated: bool,
    // font_config: Rc<FontConfiguration>,
    text_cursor: Option<Rect>,
    appearance: Appearance,
    config: ConfigHandle,
    // cache the title for comparison to avoid spamming
    // the compositor with updates that don't actually change it
    title: Option<String>,
    // wegl_surface is listed before gl_state because it
    // must be dropped before gl_state otherwise the underlying
    // libraries will segfault on shutdown
    wegl_surface: Option<WlEglSurface>,
    gl_state: Option<Rc<glium::backend::Context>>,
    ext_background_effect_surface: Option<ExtBackgroundEffectSurfaceV1>,
}

impl WaylandWindowInner {
    fn close(&mut self) {
        self.events.dispatch(WindowEvent::Destroyed);
        self.window.take();
    }

    fn show(&mut self) {
        log::trace!("WaylandWindowInner show: {:?}", self.window);
        if self.window.is_none() {
            return;
        }

        // If the do_paint function has been called previously, calling it again will not
        // send the NeedRepaint event. This results in the window not being displayed
        // correctly.
        // Therefore, when frame_callback is set to some, we need to send the NeedRepaint
        // event again to ensure the window is displayed.
        // Fix: https://github.com/wezterm/wezterm/issues/5103
        if self.frame_callback.is_some() {
            self.events.dispatch(WindowEvent::NeedRepaint);
        }

        self.do_paint().unwrap();
    }

    fn refresh_frame(&mut self) {
        if self.window_frame.is_dirty() && !self.window_frame.is_hidden() {
            self.window_frame.draw();
        }
    }

    fn enable_opengl(&mut self) -> anyhow::Result<Rc<glium::backend::Context>> {
        let wayland_conn = Connection::get().unwrap().wayland();
        let mut wegl_surface = None;

        log::trace!("Enable opengl");

        let gl_state = if !egl_is_available() {
            Err(anyhow!("!egl_is_available"))
        } else {
            let window = self
                .window
                .as_ref()
                .ok_or(anyhow!("Window does not exist"))?;
            let object_id = window.wl_surface().id();

            // Align pixel dimensions to the integer buffer scale factor
            // to satisfy the Wayland protocol requirement that buffer
            // dimensions must be an integer multiple of the buffer_scale.
            let surface_udata = SurfaceUserData::from_wl(window.wl_surface());
            let scale = surface_udata.surface_data.scale_factor();
            let pixel_width = (self.dimensions.pixel_width as i32 / scale) * scale;
            let pixel_height = (self.dimensions.pixel_height as i32 / scale) * scale;

            wegl_surface = Some(WlEglSurface::new(object_id, pixel_width, pixel_height)?);

            log::trace!("WEGL Surface here {:?}", wegl_surface);

            match wayland_conn.gl_connection.borrow().as_ref() {
                Some(glconn) => crate::egl::GlState::create_wayland_with_existing_connection(
                    glconn,
                    wegl_surface.as_ref().unwrap(),
                ),
                None => crate::egl::GlState::create_wayland(
                    Some(wayland_conn.connection.backend().display_ptr() as *const _),
                    wegl_surface.as_ref().unwrap(),
                ),
            }
        };
        let gl_state = gl_state.map(Rc::new).and_then(|state| unsafe {
            wayland_conn
                .gl_connection
                .borrow_mut()
                .replace(Rc::clone(state.get_connection()));
            Ok(glium::backend::Context::new(
                Rc::clone(&state),
                true,
                if cfg!(debug_assertions) {
                    glium::debug::DebugCallbackBehavior::DebugMessageOnError
                } else {
                    glium::debug::DebugCallbackBehavior::Ignore
                },
            )?)
        })?;

        self.gl_state.replace(gl_state.clone());
        self.wegl_surface = wegl_surface;

        Ok(gl_state)
    }

    fn surface_to_pixels(&self, surface: i32) -> i32 {
        self.dimensions.surface_to_pixels(surface)
    }

    fn pixels_to_surface(&self, pixels: i32) -> i32 {
        self.dimensions.pixels_to_surface(pixels)
    }

    pub(super) fn dispatch_dropped_files(&mut self, paths: Vec<PathBuf>) {
        self.events.dispatch(WindowEvent::DroppedFile(paths));
    }

    pub(crate) fn dispatch_pending_mouse(&mut self) {
        let window_id = PendingMouse::window_id(&self.pending_mouse);
        let batch = PendingMouse::take(&self.pending_mouse);

        for event in batch.before_move {
            self.dispatch_pending_mouse_event(window_id, event);
        }

        if let Some((x, y)) = batch.coords {
            let coords = Point::new(
                self.surface_to_pixels(x as i32) as isize,
                self.surface_to_pixels(y as i32) as isize,
            );
            self.last_mouse_coords = coords;
            let event = MouseEvent {
                kind: MouseEventKind::Move,
                coords,
                screen_coords: ScreenPoint::new(
                    coords.x + self.dimensions.pixel_width as isize,
                    coords.y + self.dimensions.pixel_height as isize,
                ),
                mouse_buttons: self.mouse_buttons,
                modifiers: self.modifiers,
            };
            self.events.dispatch(WindowEvent::MouseEvent(event));
            self.refresh_frame();
        }

        for event in batch.after_move {
            self.dispatch_pending_mouse_event(window_id, event);
        }

        let (lines_delta, cols_delta) = batch.scroll;

        if cols_delta != 0 {
            let event = MouseEvent {
                kind: MouseEventKind::HorzScrollCols(-cols_delta),
                coords: self.last_mouse_coords,
                screen_coords: ScreenPoint::new(
                    self.last_mouse_coords.x + self.dimensions.pixel_width as isize,
                    self.last_mouse_coords.y + self.dimensions.pixel_height as isize,
                ),
                mouse_buttons: self.mouse_buttons,
                modifiers: self.modifiers,
            };
            self.events.dispatch(WindowEvent::MouseEvent(event));
        }

        if lines_delta != 0 {
            let event = MouseEvent {
                kind: MouseEventKind::VertScrollLines(-lines_delta),
                coords: self.last_mouse_coords,
                screen_coords: ScreenPoint::new(
                    self.last_mouse_coords.x + self.dimensions.pixel_width as isize,
                    self.last_mouse_coords.y + self.dimensions.pixel_height as isize,
                ),
                mouse_buttons: self.mouse_buttons,
                modifiers: self.modifiers,
            };
            self.events.dispatch(WindowEvent::MouseEvent(event));
        }

        if batch.trailing_leave {
            self.dispatch_pending_mouse_event(window_id, PendingMouseEvent::Leave);
        }
    }

    fn dispatch_pending_mouse_event(&mut self, window_id: usize, event: PendingMouseEvent) {
        let outcome = apply_pending_mouse_event(&mut self.mouse_buttons, &mut self.dragging, event);
        if matches!(outcome, MouseEventOutcome::Ignore) {
            return;
        }
        if let Some(conn) = WaylandConnection::get() {
            let mut dispatched = conn.wayland().dispatched_left_press.get();
            update_dispatched_left_press(&mut dispatched, window_id, event);
            conn.wayland().dispatched_left_press.set(dispatched);
        }
        match outcome {
            MouseEventOutcome::Button(kind) => {
                let event = MouseEvent {
                    kind,
                    coords: self.last_mouse_coords,
                    screen_coords: ScreenPoint::new(
                        self.last_mouse_coords.x + self.dimensions.pixel_width as isize,
                        self.last_mouse_coords.y + self.dimensions.pixel_height as isize,
                    ),
                    mouse_buttons: self.mouse_buttons,
                    modifiers: self.modifiers,
                };
                self.events.dispatch(WindowEvent::MouseEvent(event));
            }
            MouseEventOutcome::Leave {
                synthetic_left_release,
            } => {
                if synthetic_left_release {
                    // Clear GUI drag and capture state when the compositor takes
                    // over a requested move, without emitting one for other grabs.
                    let event = MouseEvent {
                        kind: MouseEventKind::Release(MousePress::Left),
                        coords: self.last_mouse_coords,
                        screen_coords: ScreenPoint::new(
                            self.last_mouse_coords.x + self.dimensions.pixel_width as isize,
                            self.last_mouse_coords.y + self.dimensions.pixel_height as isize,
                        ),
                        mouse_buttons: self.mouse_buttons,
                        modifiers: self.modifiers,
                    };
                    self.events.dispatch(WindowEvent::MouseEvent(event));
                }
                self.events.dispatch(WindowEvent::MouseLeave);
                self.refresh_frame();
            }
            MouseEventOutcome::Ignore => unreachable!(),
        }
    }

    pub(crate) fn dispatch_pending_event(&mut self) {
        let mut pending;
        {
            let mut pending_events = self.pending_event.lock().unwrap();
            pending = pending_events.clone();
            *pending_events = PendingEvent::default();
        }

        if pending.close {
            self.events.dispatch(WindowEvent::CloseRequested);
        }

        if let Some(window_state) = pending.window_state.take() {
            log::debug!(
                "dispatch_pending_event self.window_state={:?}, pending:{:?}",
                self.window_state,
                window_state
            );
            self.window_state = window_state;
        }

        if pending.configure.is_none() {
            if pending.dpi.is_some() {
                // Synthesize a pending configure event for the dpi change
                pending.configure.replace((
                    self.pixels_to_surface(self.dimensions.pixel_width as i32) as u32,
                    self.pixels_to_surface(self.dimensions.pixel_height as i32) as u32,
                ));
                log::debug!("synthesize configure with {:?}", pending.configure);
            }
        }

        if let Some(ref window_config) = pending.window_configure {
            self.window_frame.update_state(window_config.state);
            self.window_frame
                .update_wm_capabilities(window_config.capabilities);
        }

        if let Some((mut w, mut h)) = pending.configure.take() {
            log::trace!("Pending configure: w:{w}, h{h} -- {:?}", self.window);
            if self.window.is_some() {
                let surface_udata = SurfaceUserData::from_wl(self.surface());
                let factor = surface_udata.surface_data.scale_factor() as f64;
                let old_dimensions = self.dimensions;

                // FIXME: teach this how to resolve dpi_by_screen
                let dpi = self.config.dpi.unwrap_or(factor * crate::DEFAULT_DPI) as usize;

                // Do this early because this affects surface_to_pixels/pixels_to_surface
                self.dimensions.dpi = dpi;

                let mut pixel_width = self.surface_to_pixels(w.try_into().unwrap());
                let mut pixel_height = self.surface_to_pixels(h.try_into().unwrap());

                if self.window_state.can_resize() {
                    self.window_frame.set_resizable(true);
                    if let Some(incr) = self.resize_increments {
                        let min_width = incr.base_width + incr.x;
                        let min_height = incr.base_height + incr.y;
                        let extra_width = (pixel_width - incr.base_width as i32) % incr.x as i32;
                        let extra_height = (pixel_height - incr.base_height as i32) % incr.y as i32;
                        let desired_pixel_width = max(pixel_width - extra_width, min_width as i32);
                        let desired_pixel_height =
                            max(pixel_height - extra_height, min_height as i32);
                        w = self.pixels_to_surface(desired_pixel_width) as u32;
                        h = self.pixels_to_surface(desired_pixel_height) as u32;
                        pixel_width = self.surface_to_pixels(w.try_into().unwrap());
                        pixel_height = self.surface_to_pixels(h.try_into().unwrap());
                    }
                }

                // Align pixel dimensions to the integer buffer scale factor
                // to satisfy the Wayland protocol requirement that buffer
                // dimensions must be an integer multiple of the buffer_scale.
                let scale = factor as i32;
                pixel_width = (pixel_width / scale) * scale;
                pixel_height = (pixel_height / scale) * scale;

                log::trace!("Resizing frame");
                if !self.window_frame.is_hidden() {
                    // Clamp the size to at least one surface heigh/width.
                    let width = NonZeroU32::new(w).unwrap_or(NonZeroU32::new(1).unwrap());
                    let height = NonZeroU32::new(h).unwrap_or(NonZeroU32::new(1).unwrap());
                    self.window_frame.resize(width, height);
                    pending.refresh_decorations = true
                }
                let (x, y) = self.window_frame.location();
                let surface_width = self.pixels_to_surface(pixel_width);
                let surface_height = self.pixels_to_surface(pixel_height);
                self.window
                    .as_mut()
                    .unwrap()
                    .xdg_surface()
                    .set_window_geometry(x, y, surface_width, surface_height);
                // Compute the new pixel dimensions
                let new_dimensions = Dimensions {
                    pixel_width: pixel_width.try_into().unwrap(),
                    pixel_height: pixel_height.try_into().unwrap(),
                    dpi,
                };

                // Only trigger a resize if the new dimensions are different;
                // this makes things more efficient and a little more smooth
                if new_dimensions != old_dimensions {
                    self.dimensions = new_dimensions;

                    self.events.dispatch(WindowEvent::Resized {
                        dimensions: self.dimensions,
                        window_state: self.window_state,
                        // We don't know if we're live resizing or not, so
                        // assume no.
                        live_resizing: false,
                    });
                    // Avoid blurring by matching the scaling factor of the
                    // compositor; if it is going to double the size then
                    // we render at double the size anyway and tell it that
                    // the buffer is already doubled.
                    // Take care to detach the current buffer (managed by EGL),
                    // so that the compositor doesn't get annoyed by it not
                    // having dimensions that match the scale.
                    // The wegl_surface.resize won't take effect until
                    // we paint later on.
                    // We do this only if the scale has actually changed,
                    // otherwise interactive window resize will keep removing
                    // the window contents!
                    if let Some(wegl_surface) = self.wegl_surface.as_mut() {
                        wegl_surface.resize(pixel_width, pixel_height, 0, 0);
                    }
                    if self.surface_factor != factor {
                        let wayland_conn = Connection::get().unwrap().wayland();
                        let wayland_state = wayland_conn.wayland_state.borrow();
                        let mut pool = wayland_state.mem_pool.borrow_mut();

                        // Make a "fake" buffer with the right dimensions, as
                        // simply detaching the buffer can cause wlroots-derived
                        // compositors consider the window to be unconfigured.
                        if let Ok((buffer, _bytes)) = pool.create_buffer(
                            factor as i32,
                            factor as i32,
                            (factor * 4.0) as i32,
                            wayland_client::protocol::wl_shm::Format::Argb8888,
                        ) {
                            self.surface().attach(Some(buffer.wl_buffer()), 0, 0);
                            self.surface().set_buffer_scale(factor as i32);
                            self.surface_factor = factor;
                        }
                    }
                    self.update_window_background_blur();
                }
                self.do_paint().unwrap();
            }
        }
        if pending.refresh_decorations && self.window.is_some() {
            self.refresh_frame();
        }
        if pending.had_configure_event && self.window.is_some() {
            log::debug!("Had configured an event");
            if let Some(notify) = self.pending_first_configure.take() {
                // Allow window creation to complete
                notify.try_send(()).ok();
            }
        }
    }

    fn set_cursor(&mut self, cursor: Option<CursorIcon>) {
        if !PendingMouse::in_window(&self.pending_mouse) {
            return;
        }

        let conn = Connection::get().unwrap().wayland();
        let state = conn.wayland_state.borrow_mut();
        let pointer = match &state.pointer {
            Some(pointer) => pointer,
            None => return,
        };

        match cursor {
            Some(cursor) => {
                if let Err(err) = pointer.set_cursor(&conn.connection, cursor) {
                    log::error!("set_cursor: {}", err);
                }
            }
            None => {
                if let Err(err) = pointer.hide_cursor() {
                    log::error!("hide_cursor: {}", err)
                }
            }
        }
    }

    fn invalidate(&mut self) {
        if self.frame_callback.is_some() {
            self.invalidated = true;
            return;
        }
        self.do_paint().unwrap();
    }

    fn set_text_cursor_position(&mut self, rect: Rect) {
        let conn = WaylandConnection::get().unwrap().wayland();
        let state = conn.wayland_state.borrow();
        let surface = self.surface().clone();
        let active_surface_id = state.active_surface_id.borrow();
        let surface_id = surface.id();

        if let Some(active_surface_id) = active_surface_id.as_ref() {
            if surface_id == active_surface_id.clone() {
                if self.text_cursor.map(|prior| prior != rect).unwrap_or(true) {
                    self.text_cursor.replace(rect);

                    let surface_udata = SurfaceUserData::from_wl(&surface);
                    let factor = surface_udata.surface_data().scale_factor();

                    if let Some(text_input) = &state.text_input {
                        if let Some(input) = text_input.get_text_input_for_surface(&surface) {
                            input.set_cursor_rectangle(
                                rect.min_x() as i32 / factor,
                                rect.min_y() as i32 / factor,
                                rect.width() as i32 / factor,
                                rect.height() as i32 / factor,
                            );
                            input.commit();
                        }
                    }
                }
            }
        }
    }

    fn set_title(&mut self, title: String) {
        if let Some(last_title) = self.title.as_ref() {
            if last_title == &title {
                return;
            }
        }
        if let Some(window) = self.window.as_ref() {
            window.set_title(title.clone());
        }
        self.refresh_frame();
        self.title = Some(title);
    }

    fn set_resize_increments(&mut self, incr: ResizeIncrement) -> anyhow::Result<()> {
        self.resize_increments.replace(incr);
        Ok(())
    }

    fn set_inner_size(&mut self, width: usize, height: usize) {
        let pixel_width = width as i32;
        let pixel_height = height as i32;
        let surface_width = self.pixels_to_surface(pixel_width) as u32;
        let surface_height = self.pixels_to_surface(pixel_height) as u32;
        // window.resize() doesn't generate a configure event,
        // so we're going to fake one up, otherwise the window
        // contents don't reflect the real size until eg:
        // the focus is changed.
        self.pending_event
            .lock()
            .unwrap()
            .configure
            .replace((surface_width, surface_height));
        // apply the synthetic configure event to the inner surfaces
        self.dispatch_pending_event();

        self.events.dispatch(WindowEvent::SetInnerSizeCompleted);
    }

    fn do_paint(&mut self) -> anyhow::Result<()> {
        if self.window.is_none() {
            // We're likely in the middle of closing/destroying
            // the window; we've nothing to do here.
            return Ok(());
        }

        if self.frame_callback.is_some() {
            // Painting now won't be productive, so skip it but
            // remember that we need to be painted so that when
            // the compositor is ready for us, we can paint then.
            self.invalidated = true;
            return Ok(());
        }

        self.invalidated = false;

        // Ask the compositor to wake us up when its time to paint the next frame,
        // note that this only happens _after_ the next commit
        let conn = WaylandConnection::get().unwrap().wayland();
        let qh = conn.event_queue.borrow().handle();

        let callback = self.surface().frame(&qh, self.surface().clone());

        log::trace!("do_paint - callback: {:?}", callback);
        self.frame_callback.replace(callback);

        // The repaint has the side of effect of committing the surface,
        // which is necessary for the frame callback to get triggered.
        // Ordering the repaint after requesting the callback ensures that
        // we will get woken at the appropriate time.
        // <https://github.com/wezterm/wezterm/issues/3468>
        // <https://github.com/wezterm/wezterm/issues/3126>
        self.events.dispatch(WindowEvent::NeedRepaint);

        Ok(())
    }

    fn surface(&self) -> &WlSurface {
        self.window
            .as_ref()
            .expect("Window should exist")
            .wl_surface()
    }

    pub(crate) fn next_frame_is_ready(&mut self) {
        self.frame_callback.take();
        if self.invalidated {
            self.do_paint().ok();
        }
    }

    pub(crate) fn emit_focus(&mut self, mapper: &mut KeyboardWithFallback, focused: bool) {
        // Clear the modifiers when we change focus, otherwise weird
        // things can happen.  For instance, if we lost focus because
        // CTRL+SHIFT+N was pressed to spawn a new window, we'd be
        // left stuck with CTRL+SHIFT held down and the window would
        // be left in a broken state.

        self.modifiers = Modifiers::NONE;
        mapper.update_modifier_state(0, 0, 0, 0);
        self.key_repeat.take();
        if !focused {
            self.dragging = false;
        }
        self.events.dispatch(WindowEvent::FocusChanged(focused));
        self.text_cursor.take();
    }

    pub(crate) fn appearance_changed(&mut self, appearance: Appearance) {
        if appearance != self.appearance {
            self.appearance = appearance;
            self.events
                .dispatch(WindowEvent::AppearanceChanged(appearance));
        }
    }

    pub(super) fn keyboard_event(
        &mut self,
        mapper: &mut KeyboardWithFallback,
        event: WlKeyboardEvent,
    ) {
        match event {
            WlKeyboardEvent::Enter { keys, .. } => {
                let key_codes = keys
                    .chunks_exact(4)
                    .map(|c| u32::from_ne_bytes(c.try_into().unwrap()))
                    .collect::<Vec<_>>();
                log::trace!("keyboard event: Enter with keys: {:?}", key_codes);
                self.emit_focus(mapper, true);
            }
            WlKeyboardEvent::Leave { .. } => {
                self.emit_focus(mapper, false);
            }
            WlKeyboardEvent::Key { key, state, .. } => {
                if let Some(event) = mapper.process_wayland_key(
                    key,
                    state.into_result().unwrap() == KeyState::Pressed,
                    &mut self.events,
                ) {
                    let rep = Arc::new(Mutex::new(KeyRepeatState {
                        when: Instant::now(),
                        event,
                    }));
                    self.key_repeat.replace((key, Arc::clone(&rep)));
                    let window_id = SurfaceUserData::from_wl(
                        self.window
                            .as_ref()
                            .expect("window should exist")
                            .wl_surface(),
                    )
                    .window_id;
                    KeyRepeatState::schedule(rep, window_id);
                } else if let Some((cur_key, _)) = self.key_repeat.as_ref() {
                    // important to check that it's the same key, because the release of the previously
                    // repeated key can come right after the press of the newly held key
                    if *cur_key == key {
                        self.key_repeat.take();
                    }
                }
            }
            WlKeyboardEvent::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => {
                mapper.update_modifier_state(mods_depressed, mods_latched, mods_locked, group);

                let mods = mapper.get_key_modifiers();
                let leds = mapper.get_led_status();

                let changed = (mods != self.modifiers) || (leds != self.leds);

                self.modifiers = mapper.get_key_modifiers();
                self.leds = mapper.get_led_status();

                if changed {
                    self.events
                        .dispatch(WindowEvent::AdviseModifiersLedStatus(mods, leds));
                }
            }
            _ => {}
        }
    }

    fn request_drag_move(&mut self, window_id: usize, expected_serial: u32) {
        if !self.mouse_buttons.contains(MouseButtons::LEFT) {
            return;
        }
        let Some(window) = self.window.as_ref() else {
            return;
        };
        let conn = WaylandConnection::get().unwrap().wayland();
        let state = conn.wayland_state.borrow();
        let Some(pointer) = state.pointer.as_ref() else {
            return;
        };
        let Some(pointer_data) = pointer.pointer().data::<PointerUserData>() else {
            return;
        };
        // Verify the live pointer still holds the exact press that triggered
        // this request so a queued task cannot hijack a newer click.
        if pointer_data.state.lock().unwrap().left_press != Some((window_id, expected_serial)) {
            return;
        }
        self.dragging = true;
        window.move_(pointer_data.pdata.seat(), expected_serial);
    }

    pub(super) fn frame_action(&mut self, pointer: &WlPointer, serial: u32, action: FrameAction) {
        let pointer_data = pointer.data::<PointerUserData>().unwrap();
        let seat = pointer_data.pdata.seat();
        match action {
            FrameAction::Close => self.events.dispatch(WindowEvent::CloseRequested),
            FrameAction::Minimize => self.window.as_ref().unwrap().set_minimized(),
            FrameAction::Maximize => self.window.as_ref().unwrap().set_maximized(),
            FrameAction::UnMaximize => self.window.as_ref().unwrap().unset_maximized(),
            FrameAction::ShowMenu(x, y) => {
                self.window
                    .as_ref()
                    .unwrap()
                    .show_window_menu(seat, serial, (x, y))
            }
            FrameAction::Resize(edge) => {
                let edge = match edge {
                    ResizeEdge::None => XdgResizeEdge::None,
                    ResizeEdge::Top => XdgResizeEdge::Top,
                    ResizeEdge::Bottom => XdgResizeEdge::Bottom,
                    ResizeEdge::Left => XdgResizeEdge::Left,
                    ResizeEdge::TopLeft => XdgResizeEdge::TopLeft,
                    ResizeEdge::BottomLeft => XdgResizeEdge::BottomLeft,
                    ResizeEdge::Right => XdgResizeEdge::Right,
                    ResizeEdge::TopRight => XdgResizeEdge::TopRight,
                    ResizeEdge::BottomRight => XdgResizeEdge::BottomRight,
                    _ => return, // Realistically, there probably won't be any new edges added.
                };
                self.window.as_ref().unwrap().resize(seat, serial, edge)
            }
            FrameAction::Move => self.window.as_ref().unwrap().move_(seat, serial),
            _ => log::warn!("unhandled FrameAction: {:?}", action),
        }
    }

    fn maximize(&mut self) {
        if let Some(window) = self.window.as_mut() {
            window.set_maximized();
        }
    }

    fn restore(&mut self) {
        if let Some(window) = self.window.as_mut() {
            window.unset_maximized();
        }
    }

    fn config_did_change(&mut self, config: ConfigHandle) {
        self.pending_mouse.lock().unwrap().config = config.clone();
        self.config = config;
        self.update_window_background_blur();
    }

    fn update_window_background_blur(&mut self) {
        let conn = WaylandConnection::get().unwrap().wayland();
        let qh = conn.event_queue.borrow().handle();
        let wayland_state = conn.wayland_state.borrow();
        let win_wl_surface = self.surface().clone();
        let bg_blur_wanted =
            self.config.wayland_window_background_blur || self.config.kde_window_background_blur;

        if wayland_state.ext_background_effect_manager.is_some() {
            let manager = &wayland_state.ext_background_effect_manager.clone().unwrap();
            // Check if bg blur is disabled -> cleanup past state & return
            if !bg_blur_wanted {
                if let Some(ext_effect_surface) = self.ext_background_effect_surface.take() {
                    log::trace!(
                        "ext window bg: dropping surface {:?}, associated with win {:?}",
                        ext_effect_surface.id(),
                        win_wl_surface.id(),
                    );
                    ext_effect_surface.destroy();
                }
                return;
            }

            if !wayland_state.ext_background_effect_can_blur {
                // Nothing else to do here
                return;
            }

            // Get or create the associated surface used for background effects
            let blur_surface = self.ext_background_effect_surface.get_or_insert_with(|| {
                log::trace!(
                    "ext window bg: creating blur surface, for win {:?}",
                    win_wl_surface.id(),
                );
                let surface = manager.get_background_effect(&win_wl_surface, &qh, GlobalData);
                log::trace!(
                    "ext window bg: created blur surface {:?}, for win {:?}",
                    surface.id(),
                    win_wl_surface.id(),
                );
                surface
            });

            // Set/Update region for the blur surface
            let region: WlRegion = wayland_state
                .compositor
                .wl_compositor()
                .create_region(&qh, GlobalData);
            region.add(
                0,
                0,
                self.dimensions.pixel_width as i32,
                self.dimensions.pixel_height as i32,
            );
            blur_surface.set_blur_region(Some(&region));
            region.destroy();
        } else if let Some(manager) = &wayland_state.kde_blur_manager {
            let blur_surface = manager.create(&win_wl_surface, &qh, GlobalData);
            if bg_blur_wanted {
                log::trace!(
                    "kde window bg: setting up blur surface for win {:?}",
                    win_wl_surface.id()
                );
                blur_surface.set_region(None);
            } else {
                log::trace!(
                    "kde window bg: clearing blur surface for win {:?}",
                    win_wl_surface.id()
                );
                blur_surface.release();
            }
            blur_surface.commit();
        } else if bg_blur_wanted {
            log::warn!("window bg: blur wanted but no provider available");
        }
    }
}

impl WaylandState {
    pub(super) fn window_by_id(&self, window_id: usize) -> Option<Rc<RefCell<WaylandWindowInner>>> {
        self.windows.borrow().get(&window_id).map(Rc::clone)
    }

    fn handle_window_event(&self, window: &XdgWindow, event: WaylandWindowEvent) {
        let surface_data = SurfaceUserData::from_wl(window.wl_surface());
        let window_id = surface_data.window_id;

        let window_inner = self
            .window_by_id(window_id)
            .expect("Inner Window should exist");

        let p = window_inner.borrow().pending_event.clone();
        let mut pending_event = p.lock().unwrap();

        let changed = match event {
            WaylandWindowEvent::Close => {
                // TODO: This should the new queue function
                // p.queue_close()
                if !pending_event.close {
                    pending_event.close = true;
                    true
                } else {
                    false
                }
            }
            WaylandWindowEvent::Request(configure) => {
                pending_event.window_configure.replace(configure.clone());
                // TODO: This should the new queue function
                // p.queue_configure(&configure)
                //
                let mut changed;
                pending_event.had_configure_event = true;
                if let (Some(w), Some(h)) = configure.new_size {
                    changed = pending_event.configure.is_none();
                    pending_event.configure.replace((w.get(), h.get()));
                } else {
                    changed = true;
                }

                let mut state = WindowState::default();
                if configure.state.contains(SCTKWindowState::FULLSCREEN) {
                    state |= WindowState::FULL_SCREEN;
                }
                if configure.state.contains(SCTKWindowState::MAXIMIZED) {
                    state |= WindowState::MAXIMIZED;
                }

                log::debug!(
                    "Config: self.window_state={:?}, states: {:?} {:?}",
                    pending_event.window_state,
                    state,
                    configure.state
                );

                if pending_event.window_state.is_none() && state != WindowState::default() {
                    changed = true;
                }

                pending_event.window_state.replace(state);
                changed
            }
        };
        if changed {
            WaylandConnection::with_window_inner(window_id, move |inner| {
                inner.dispatch_pending_event();
                Ok(())
            });
        }
    }
}

impl CompositorHandler for WaylandState {
    fn scale_factor_changed(
        &mut self,
        _conn: &WConnection,
        _qh: &wayland_client::QueueHandle<Self>,
        _surface: &wayland_client::protocol::wl_surface::WlSurface,
        _new_factor: i32,
    ) {
        // We do nothing, we get the scale_factor from surface_data
    }

    fn frame(
        &mut self,
        _conn: &WConnection,
        _qh: &wayland_client::QueueHandle<Self>,
        surface: &wayland_client::protocol::wl_surface::WlSurface,
        _time: u32,
    ) {
        log::trace!("frame: CompositorHandler");
        let surface_data = SurfaceUserData::from_wl(surface);
        let window_id = surface_data.window_id;

        WaylandConnection::with_window_inner(window_id, |inner| {
            inner.next_frame_is_ready();
            Ok(())
        });
    }

    fn transform_changed(
        &mut self,
        _conn: &WConnection,
        _qh: &wayland_client::QueueHandle<Self>,
        _surface: &wayland_client::protocol::wl_surface::WlSurface,
        _new_transform: wayland_client::protocol::wl_output::Transform,
    ) {
        // TODO: do we need to do anything here?
    }

    fn surface_enter(
        &mut self,
        _conn: &WConnection,
        _qh: &wayland_client::QueueHandle<Self>,
        _surface: &wayland_client::protocol::wl_surface::WlSurface,
        _output: &wayland_client::protocol::wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _conn: &WConnection,
        _qh: &wayland_client::QueueHandle<Self>,
        _surface: &wayland_client::protocol::wl_surface::WlSurface,
        _output: &wayland_client::protocol::wl_output::WlOutput,
    ) {
    }
}

impl WindowHandler for WaylandState {
    fn request_close(
        &mut self,
        _conn: &WConnection,
        _qh: &wayland_client::QueueHandle<Self>,
        window: &XdgWindow,
    ) {
        self.handle_window_event(window, WaylandWindowEvent::Close);
    }

    fn configure(
        &mut self,
        _conn: &WConnection,
        _qh: &wayland_client::QueueHandle<Self>,
        window: &XdgWindow,
        configure: WindowConfigure,
        _serial: u32,
    ) {
        self.handle_window_event(window, WaylandWindowEvent::Request(configure));
    }
}

impl Dispatch<OrgKdeKwinBlurManager, GlobalData> for WaylandState {
    fn event(
        _state: &mut Self,
        _proxy: &OrgKdeKwinBlurManager,
        _event: <OrgKdeKwinBlurManager as Proxy>::Event,
        _data: &GlobalData,
        _conn: &WConnection,
        _qhandle: &wayland_client::QueueHandle<Self>,
    ) {
        // No events from OrgKdeKwinBlurManager...
    }
}

impl Dispatch<OrgKdeKwinBlur, GlobalData> for WaylandState {
    fn event(
        _state: &mut Self,
        _proxy: &OrgKdeKwinBlur,
        _event: <OrgKdeKwinBlur as Proxy>::Event,
        _data: &GlobalData,
        _conn: &WConnection,
        _qhandle: &wayland_client::QueueHandle<Self>,
    ) {
        // No events from OrgKdeKwinBlur...
    }
}

impl Dispatch<WlRegion, GlobalData> for WaylandState {
    fn event(
        _state: &mut Self,
        _proxy: &WlRegion,
        _event: <WlRegion as Proxy>::Event,
        _data: &GlobalData,
        _conn: &WConnection,
        _qhandle: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtBackgroundEffectManagerV1, GlobalData> for WaylandState {
    fn event(
        state: &mut Self,
        _proxy: &ExtBackgroundEffectManagerV1,
        event: <ExtBackgroundEffectManagerV1 as Proxy>::Event,
        _data: &GlobalData,
        _conn: &WConnection,
        _qhandle: &QueueHandle<Self>,
    ) {
        use wayland_protocols::ext::background_effect::v1::client::ext_background_effect_manager_v1::Event;
        const BLUR_CAPABILITY_FLAG: u32 = 1;
        if let Event::Capabilities { flags } = event {
            let flags: u32 = flags.into();
            log::trace!("ext window bg: got capabilities: {flags:#x?}");
            state.ext_background_effect_can_blur = flags & BLUR_CAPABILITY_FLAG != 0;
            log::trace!(
                "ext window bg: can blur: {}",
                state.ext_background_effect_can_blur
            );
        }
    }
}

impl Dispatch<ExtBackgroundEffectSurfaceV1, GlobalData> for WaylandState {
    fn event(
        _state: &mut Self,
        _proxy: &ExtBackgroundEffectSurfaceV1,
        _event: <ExtBackgroundEffectSurfaceV1 as Proxy>::Event,
        _data: &GlobalData,
        _conn: &WConnection,
        _qhandle: &QueueHandle<Self>,
    ) {
    }
}

/// User-data attached to each [`WlSurface`] via [`smithay_client_toolkit`].
///
/// Associates a surface with its owning window ID, allowing lookups
/// from raw surface references (e.g. during DnD or pointer events).
pub struct SurfaceUserData {
    /// [`smithay_client_toolkit`] surface data
    surface_data: SurfaceData,
    /// ID of the window
    pub window_id: usize,
}

impl SurfaceUserData {
    /// Returns the [`SurfaceUserData`] associated with the given [`WlSurface`].
    pub fn from_wl(wl: &WlSurface) -> &Self {
        wl.data()
            .expect("User data should be associated with WlSurface")
    }

    /// Returns an [`Option`] with the [`SurfaceUserData`] associated with the given [`WlSurface`],
    /// `None` if the surface has no associated user-data.
    pub fn try_from_wl(wl: &WlSurface) -> Option<&SurfaceUserData> {
        wl.data()
    }
}

impl SurfaceDataExt for SurfaceUserData {
    fn surface_data(&self) -> &SurfaceData {
        &self.surface_data
    }
}

impl HasDisplayHandle for WaylandWindowInner {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        let conn = WaylandConnection::get().unwrap().wayland();
        let backend = conn.connection.backend();
        let handle = backend.display_handle()?;
        Ok(unsafe { DisplayHandle::borrow_raw(handle.as_raw()) })
    }
}

impl HasWindowHandle for WaylandWindowInner {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let handle = WaylandWindowHandle::new(
            NonNull::new(self.surface().id().as_ptr() as _).expect("non-null"),
        );
        unsafe { Ok(WindowHandle::borrow_raw(RawWindowHandle::Wayland(handle))) }
    }
}

impl HasDisplayHandle for WaylandWindow {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        let conn = WaylandConnection::get().unwrap().wayland();
        let backend = conn.connection.backend();
        let handle = backend.display_handle()?;
        Ok(unsafe { DisplayHandle::borrow_raw(handle.as_raw()) })
    }
}

impl HasWindowHandle for WaylandWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let conn = Connection::get().expect("raw_window_handle only callable on main thread");
        let handle = conn
            .wayland()
            .window_by_id(self.0)
            .expect("window handle invalid!?");

        let inner = handle.borrow();
        let handle = inner.window_handle()?;
        unsafe { Ok(WindowHandle::borrow_raw(handle.as_raw())) }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum MouseEventOutcome {
    Button(MouseEventKind),
    Leave { synthetic_left_release: bool },
    Ignore,
}

fn apply_pending_mouse_event(
    mouse_buttons: &mut MouseButtons,
    dragging: &mut bool,
    event: PendingMouseEvent,
) -> MouseEventOutcome {
    match event {
        PendingMouseEvent::Button { button, state, .. } => {
            let kind = match state {
                ButtonState::Pressed => MouseEventKind::Press(button),
                ButtonState::Released => MouseEventKind::Release(button),
                _ => return MouseEventOutcome::Ignore,
            };
            let button_mask = match button {
                MousePress::Left => MouseButtons::LEFT,
                MousePress::Right => MouseButtons::RIGHT,
                MousePress::Middle => MouseButtons::MIDDLE,
            };

            if state == ButtonState::Pressed {
                *mouse_buttons |= button_mask;
            } else {
                *mouse_buttons -= button_mask;
            }
            if button == MousePress::Left {
                *dragging = false;
            }
            MouseEventOutcome::Button(kind)
        }
        PendingMouseEvent::Leave => {
            *mouse_buttons = MouseButtons::NONE;
            MouseEventOutcome::Leave {
                synthetic_left_release: std::mem::take(dragging),
            }
        }
    }
}

fn update_dispatched_left_press(
    current: &mut Option<(usize, u32)>,
    window_id: usize,
    event: PendingMouseEvent,
) {
    match event {
        PendingMouseEvent::Button {
            button: MousePress::Left,
            state: ButtonState::Pressed,
            serial,
        } => {
            *current = Some((window_id, serial));
        }
        PendingMouseEvent::Button {
            button: MousePress::Left,
            state: ButtonState::Released,
            ..
        }
        | PendingMouseEvent::Leave => {
            if current.map(|(id, _)| id) == Some(window_id) {
                *current = None;
            }
        }
        PendingMouseEvent::Button { .. } => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use config::ConfigHandle;
    use smithay_client_toolkit::seat::pointer::PointerEventKind;

    // Leaving while idle clears held buttons without synthesizing a left release.
    #[test]
    fn leave_while_idle_clears_buttons_without_synthetic_release() {
        let mut buttons = MouseButtons::LEFT | MouseButtons::RIGHT;
        let mut dragging = false;

        let outcome =
            apply_pending_mouse_event(&mut buttons, &mut dragging, PendingMouseEvent::Leave);
        assert_eq!(
            outcome,
            MouseEventOutcome::Leave {
                synthetic_left_release: false,
            }
        );
        assert_eq!(buttons, MouseButtons::NONE);
        assert!(!dragging);
    }

    // Leaving while dragging synthesizes a left release, and unrelated right clicks keep dragging set.
    #[test]
    fn leave_while_dragging_emits_synthetic_release_even_after_right_click() {
        let mut buttons = MouseButtons::LEFT;
        let mut dragging = true;

        assert_eq!(
            apply_pending_mouse_event(
                &mut buttons,
                &mut dragging,
                PendingMouseEvent::Button {
                    button: MousePress::Right,
                    state: ButtonState::Pressed,
                    serial: 1,
                },
            ),
            MouseEventOutcome::Button(MouseEventKind::Press(MousePress::Right))
        );
        assert!(dragging);

        assert_eq!(
            apply_pending_mouse_event(
                &mut buttons,
                &mut dragging,
                PendingMouseEvent::Button {
                    button: MousePress::Right,
                    state: ButtonState::Released,
                    serial: 2,
                },
            ),
            MouseEventOutcome::Button(MouseEventKind::Release(MousePress::Right))
        );
        assert!(dragging);

        assert_eq!(
            apply_pending_mouse_event(&mut buttons, &mut dragging, PendingMouseEvent::Leave),
            MouseEventOutcome::Leave {
                synthetic_left_release: true,
            }
        );
        assert_eq!(buttons, MouseButtons::NONE);
        assert!(!dragging);
    }

    // Releasing the left button before leave clears dragging and suppresses synthetic release.
    #[test]
    fn left_release_before_leave_suppresses_synthetic_release() {
        let mut buttons = MouseButtons::LEFT;
        let mut dragging = true;

        assert_eq!(
            apply_pending_mouse_event(
                &mut buttons,
                &mut dragging,
                PendingMouseEvent::Button {
                    button: MousePress::Left,
                    state: ButtonState::Released,
                    serial: 5,
                },
            ),
            MouseEventOutcome::Button(MouseEventKind::Release(MousePress::Left))
        );
        assert!(!dragging);
        assert_eq!(buttons, MouseButtons::NONE);

        assert_eq!(
            apply_pending_mouse_event(&mut buttons, &mut dragging, PendingMouseEvent::Leave),
            MouseEventOutcome::Leave {
                synthetic_left_release: false,
            }
        );
    }

    // Coalesced leave, enter, and motion while dragging places leave before coords and clears dragging.
    #[test]
    fn coalesced_leave_enter_motion_while_dragging_clears_before_motion() {
        let pending = PendingMouse::create(1, ConfigHandle::default_config());
        {
            let mut p = pending.lock().unwrap();
            p.queue_kind(&PointerEventKind::Enter { serial: 1 }, (0.0, 0.0));
            p.queue_kind(&PointerEventKind::Leave { serial: 2 }, (0.0, 0.0));
            p.queue_kind(&PointerEventKind::Enter { serial: 3 }, (25.0, 35.0));
            p.queue_kind(&PointerEventKind::Motion { time: 4 }, (25.0, 35.0));
        }

        let batch = PendingMouse::take(&pending);
        assert_eq!(batch.before_move, vec![PendingMouseEvent::Leave]);
        assert_eq!(batch.coords, Some((25.0, 35.0)));

        let mut buttons = MouseButtons::LEFT;
        let mut dragging = true;
        for event in batch.before_move {
            assert_eq!(
                apply_pending_mouse_event(&mut buttons, &mut dragging, event),
                MouseEventOutcome::Leave {
                    synthetic_left_release: true,
                }
            );
        }
        assert_eq!(buttons, MouseButtons::NONE);
        assert!(!dragging);
    }

    // Dispatched left press updates track owning window and ignore other windows or right clicks.
    #[test]
    fn dispatched_left_press_updates_isolate_windows_and_buttons() {
        let mut current = None;

        update_dispatched_left_press(
            &mut current,
            1,
            PendingMouseEvent::Button {
                button: MousePress::Left,
                state: ButtonState::Pressed,
                serial: 10,
            },
        );
        assert_eq!(current, Some((1, 10)));

        update_dispatched_left_press(&mut current, 2, PendingMouseEvent::Leave);
        update_dispatched_left_press(
            &mut current,
            2,
            PendingMouseEvent::Button {
                button: MousePress::Left,
                state: ButtonState::Released,
                serial: 11,
            },
        );
        assert_eq!(current, Some((1, 10)));

        update_dispatched_left_press(
            &mut current,
            1,
            PendingMouseEvent::Button {
                button: MousePress::Right,
                state: ButtonState::Pressed,
                serial: 12,
            },
        );
        update_dispatched_left_press(
            &mut current,
            1,
            PendingMouseEvent::Button {
                button: MousePress::Right,
                state: ButtonState::Released,
                serial: 13,
            },
        );
        assert_eq!(current, Some((1, 10)));

        update_dispatched_left_press(
            &mut current,
            1,
            PendingMouseEvent::Button {
                button: MousePress::Left,
                state: ButtonState::Pressed,
                serial: 20,
            },
        );
        assert_eq!(current, Some((1, 20)));

        update_dispatched_left_press(
            &mut current,
            1,
            PendingMouseEvent::Button {
                button: MousePress::Left,
                state: ButtonState::Released,
                serial: 21,
            },
        );
        assert_eq!(current, None);

        update_dispatched_left_press(
            &mut current,
            1,
            PendingMouseEvent::Button {
                button: MousePress::Left,
                state: ButtonState::Pressed,
                serial: 30,
            },
        );
        assert_eq!(current, Some((1, 30)));
        update_dispatched_left_press(&mut current, 1, PendingMouseEvent::Leave);
        assert_eq!(current, None);
    }
}
