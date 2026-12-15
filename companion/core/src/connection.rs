//! The connection supervisor and the engine that tracks pane content,
//! decides when a pane needs attention and reports to the app.

use crate::detect::{self, Cursor, Detection};
use crate::keys;
use crate::rpc::{Inbound, MuxRpc};
use crate::ssh::{self, SessionUi};
use crate::types::*;
use crate::CompanionListener;
use anyhow::{bail, Context};
use codec::{
    GetClientList, GetCodecVersion, GetLines, GetPaneRenderChangesResponse, ListPanes, Pdu, Ping,
    SetClientId,
};
use mux::client::ClientId;
use mux::renderable::StableCursorPosition;
use mux::tab::{PaneNode, SplitDirection};
use rangeset::RangeSet;
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use wezterm_term::{Alert, StableRowIndex};

const RPC_TIMEOUT: Duration = Duration::from_secs(20);
const PING_TIMEOUT: Duration = Duration::from_secs(15);
const PING_INTERVAL: Duration = Duration::from_secs(30);
/// How often we list the panes even if nothing announced a change. The
/// server only pushes a title along with new output, and the title it
/// derives from the foreground process can lag behind, e.g. when a program
/// exits and returns to the shell prompt without further output.
const RELIST_INTERVAL: Duration = Duration::from_secs(10);
/// How many lines of scrollback above the viewport we keep per pane
const SCROLLBACK_CONTEXT: StableRowIndex = 300;
/// How long a pane must be quiet before we look for a prompt; avoids
/// reacting to half drawn screens
const SETTLE: Duration = Duration::from_millis(1200);
/// A pane must have been producing output for at least this long before
/// going quiet counts as "idle"; keeps short commands from notifying
const MIN_BUSY: Duration = Duration::from_secs(5);
/// A pane counts as busy if it produced output this recently
const BUSY_WINDOW: Duration = Duration::from_secs(3);
const TICK: Duration = Duration::from_millis(250);
const FETCH_INTERVAL: Duration = Duration::from_millis(150);
const SUMMARY_INTERVAL: Duration = Duration::from_millis(1000);
const SCREEN_INTERVAL: Duration = Duration::from_millis(250);
const BELL_INTERVAL: Duration = Duration::from_secs(30);
const ACTIVITY_CACHE: Duration = Duration::from_secs(5);
const RESYNC_DELAY: Duration = Duration::from_millis(200);
/// Pause between the keys of a multi-key action, so that TUIs that read
/// input in chunks see them as separate key presses
const KEY_DELAY: Duration = Duration::from_millis(60);
const MAX_BACKOFF: Duration = Duration::from_secs(60);

fn epoch_ms(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

pub enum EngineEvent {
    Inbound(Inbound),
    Stop,
    /// The watched pane changed; send its screen right away
    Refresh,
    /// The user sent input to this pane
    InputSent(u64),
}

#[derive(Clone)]
struct Live {
    rpc: Arc<MuxRpc>,
    tx: Sender<EngineEvent>,
}

#[derive(Default)]
struct Control {
    running: bool,
    stop: bool,
    reconnect_now: bool,
}

pub struct Shared {
    config: ConnectionConfig,
    listener: Box<dyn CompanionListener>,
    control: Mutex<Control>,
    wake: Condvar,
    live: Mutex<Option<Live>>,
    watched: Mutex<Option<u64>>,
    status: Mutex<ConnectionStatus>,
}

impl Shared {
    pub fn new(config: ConnectionConfig, listener: Box<dyn CompanionListener>) -> Arc<Self> {
        Arc::new(Self {
            config,
            listener,
            control: Mutex::new(Control::default()),
            wake: Condvar::new(),
            live: Mutex::new(None),
            watched: Mutex::new(None),
            status: Mutex::new(ConnectionStatus {
                state: ConnectionState::Stopped,
                detail: None,
                remote_version: None,
            }),
        })
    }

    fn set_status(&self, state: ConnectionState, detail: Option<String>) {
        let status = {
            let mut status = self.status.lock().unwrap();
            status.state = state;
            status.detail = detail;
            if state != ConnectionState::Connected {
                status.remote_version = None;
            }
            status.clone()
        };
        self.listener.on_status(status);
    }

    pub fn status(&self) -> ConnectionStatus {
        self.status.lock().unwrap().clone()
    }

    fn stopped(&self) -> bool {
        self.control.lock().unwrap().stop
    }

    fn live(&self) -> Result<Live, CompanionError> {
        self.live
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| CompanionError::NotConnected {
                message: "Not connected".to_string(),
            })
    }

    pub fn start(self: &Arc<Self>) {
        {
            let mut control = self.control.lock().unwrap();
            control.stop = false;
            if control.running {
                control.reconnect_now = true;
                self.wake.notify_all();
                return;
            }
            control.running = true;
        }
        let shared = Arc::clone(self);
        std::thread::Builder::new()
            .name(format!("companion-{}", self.config.host))
            .spawn(move || shared.supervise())
            .expect("failed to spawn supervisor thread");
    }

    pub fn stop(&self) {
        {
            let mut control = self.control.lock().unwrap();
            control.stop = true;
            self.wake.notify_all();
        }
        if let Some(live) = self.live.lock().unwrap().as_ref() {
            live.tx.send(EngineEvent::Stop).ok();
        }
    }

    /// If we are waiting to retry, retries right away
    pub fn retry_now(&self) {
        let mut control = self.control.lock().unwrap();
        control.reconnect_now = true;
        self.wake.notify_all();
    }

    /// Drops the connection, if there is one, and connects again right away
    pub fn reconnect_now(&self) {
        self.retry_now();
        if let Some(live) = self.live.lock().unwrap().as_ref() {
            live.tx.send(EngineEvent::Stop).ok();
        }
    }

    pub fn watch(&self, pane_id: Option<u64>) {
        *self.watched.lock().unwrap() = pane_id;
        if let Some(live) = self.live.lock().unwrap().as_ref() {
            live.tx.send(EngineEvent::Refresh).ok();
        }
    }

    pub fn send(&self, pane_id: u64, actions: &[InputAction]) -> Result<(), CompanionError> {
        let live = self.live()?;
        for (idx, action) in actions.iter().enumerate() {
            if idx > 0 {
                std::thread::sleep(KEY_DELAY);
            }
            live.rpc
                .call(keys::action_pdu(pane_id, action), RPC_TIMEOUT)
                .map_err(CompanionError::from)?;
        }
        live.tx.send(EngineEvent::InputSent(pane_id)).ok();
        Ok(())
    }

    fn supervise(self: Arc<Self>) {
        let mut backoff = Duration::from_secs(1);
        loop {
            if self.stopped() {
                break;
            }
            let started = Instant::now();
            let result = self.run_session();
            if self.stopped() {
                break;
            }
            if started.elapsed() > MAX_BACKOFF {
                // We had a working connection for a while; retry quickly
                backoff = Duration::from_secs(1);
            }
            let reason = match result {
                Ok(()) => "Connection closed".to_string(),
                Err(err) => format!("{err:#}"),
            };
            log::warn!("{}: {reason}", self.config.host);
            if !self.control.lock().unwrap().reconnect_now {
                self.set_status(
                    ConnectionState::Disconnected,
                    Some(format!("{reason}\nRetrying in {}s", backoff.as_secs())),
                );
            }

            let mut control = self.control.lock().unwrap();
            let deadline = Instant::now() + backoff;
            while !control.stop && !control.reconnect_now {
                let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                    break;
                };
                control = self.wake.wait_timeout(control, remaining).unwrap().0;
            }
            if control.reconnect_now {
                backoff = Duration::from_secs(1);
            } else {
                backoff = (backoff * 2).min(MAX_BACKOFF);
            }
            control.reconnect_now = false;
        }
        self.control.lock().unwrap().running = false;
        self.set_status(ConnectionState::Stopped, None);
    }

    fn run_session(self: &Arc<Self>) -> anyhow::Result<()> {
        let conn = ssh::connect(&self.config, &UiAdapter(self))?;
        let ssh::ProxyConnection {
            session,
            stdin,
            stdout,
            stderr,
        } = conn;
        let (tx, rx) = channel();
        let rpc = MuxRpc::spawn(
            Box::new(stdout),
            Box::new(stdin),
            tx.clone(),
            EngineEvent::Inbound,
        );

        let result = (|| {
            let (version, client_id) = handshake(&rpc, &self.config)?;
            *self.live.lock().unwrap() = Some(Live {
                rpc: Arc::clone(&rpc),
                tx,
            });
            {
                let mut status = self.status.lock().unwrap();
                status.remote_version = Some(version.clone());
            }
            self.set_status(
                ConnectionState::Connected,
                Some(format!("wezterm {version}")),
            );
            let mut engine = Engine::new(Arc::clone(self), Arc::clone(&rpc), client_id);
            engine.run(rx)
        })();
        self.live.lock().unwrap().take();
        drop(session);

        result.map_err(|err| {
            // Give the stderr reader a moment to collect the explanation
            std::thread::sleep(Duration::from_millis(300));
            let remote = stderr.lock().unwrap().trim().to_string();
            if remote.is_empty() {
                err
            } else {
                err.context(format!("remote: {remote}"))
            }
        })
    }
}

struct UiAdapter<'a>(&'a Arc<Shared>);

impl SessionUi for UiAdapter<'_> {
    fn state(&self, state: ConnectionState, detail: Option<String>) {
        self.0.set_status(state, detail);
    }
    fn verify_host(&self, message: &str) -> bool {
        self.0.listener.verify_host_key(message.to_string())
    }
}

/// Our identity as far as the mux is concerned. The `(pid, epoch, id)`
/// triple survives the proxy rewriting the hostname, so it is what we
/// use to recognize ourselves in the client list.
fn make_client_id(config: &ConnectionConfig) -> ClientId {
    static NEXT_ID: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
    ClientId {
        hostname: config.client_name.clone(),
        username: "android".to_string(),
        pid: std::process::id(),
        epoch: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
        id: NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        ssh_auth_sock: None,
    }
}

fn handshake(rpc: &MuxRpc, config: &ConnectionConfig) -> anyhow::Result<(String, ClientId)> {
    let version = match rpc
        .call(Pdu::GetCodecVersion(GetCodecVersion {}), RPC_TIMEOUT)
        .context("checking the remote wezterm version")?
    {
        Pdu::GetCodecVersionResponse(v) if v.codec_vers == codec::CODEC_VERSION => v,
        Pdu::GetCodecVersionResponse(v) => bail!(
            "The remote wezterm {} speaks mux protocol version {}, but this app \
             speaks version {}. Install a wezterm on the remote host that matches \
             this app's build.",
            v.version_string,
            v.codec_vers,
            codec::CODEC_VERSION
        ),
        other => bail!(
            "unexpected response to GetCodecVersion: {}",
            other.pdu_name()
        ),
    };
    let client_id = make_client_id(config);
    rpc.call(
        Pdu::SetClientId(SetClientId {
            client_id: client_id.clone(),
            is_proxy: false,
        }),
        RPC_TIMEOUT,
    )?;
    Ok((version.version_string, client_id))
}

fn signature(kind: AttentionKind, d: &Detection) -> String {
    let mut hasher = DefaultHasher::new();
    kind.hash(&mut hasher);
    d.prompt.hash(&mut hasher);
    d.context.hash(&mut hasher);
    for opt in &d.options {
        opt.label.hash(&mut hasher);
    }
    format!("{:016x}", hasher.finish())
}

/// Where a pane is in WezTerm's tab order and in its tab's splits
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
struct Layout {
    tab_index: usize,
    pane_index: usize,
    /// Where the pane is from top to bottom
    vertical: Side,
    /// Where the pane is from left to right
    horizontal: Side,
}

/// Where a pane is along one axis of its tab
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
enum Side {
    /// No split along this axis: the pane spans the whole tab
    #[default]
    Whole,
    /// Top or left
    First,
    Middle,
    /// Bottom or right
    Last,
}

impl Side {
    /// The side after descending into one half of a split along this axis
    fn then(self, half: Side) -> Side {
        match self {
            Side::Whole => half,
            same if same == half => same,
            _ => Side::Middle,
        }
    }
}

impl Layout {
    /// Describes where the pane is in its tab: "left", "top right" and so
    /// on, or "" when it fills the tab
    fn position(&self) -> String {
        let vertical = match self.vertical {
            Side::Whole => None,
            Side::First => Some("top"),
            Side::Middle => Some("middle"),
            Side::Last => Some("bottom"),
        };
        let horizontal = match self.horizontal {
            Side::Whole => None,
            Side::First => Some("left"),
            Side::Middle => Some("middle"),
            Side::Last => Some("right"),
        };
        match (vertical, horizontal) {
            (Some("middle"), Some("middle")) => "center".to_string(),
            (Some(v), Some(h)) => format!("{v} {h}"),
            (Some(only), None) | (None, Some(only)) => only.to_string(),
            (None, None) => String::new(),
        }
    }
}

struct PaneState {
    pane_id: usize,
    tab_id: usize,
    window_id: usize,
    workspace: String,
    title: String,
    working_dir: Option<String>,
    is_active: bool,
    layout: Layout,
    cols: usize,
    rows: usize,
    physical_top: StableRowIndex,
    cursor: StableCursorPosition,
    lines: BTreeMap<StableRowIndex, String>,
    pending_fetch: RangeSet<StableRowIndex>,

    last_output: Instant,
    last_output_wall: SystemTime,
    /// Start of the current burst of output
    busy_since: Option<Instant>,
    /// Content changed since we last ran prompt detection
    needs_detect: bool,
    /// Content changed since we last sent the screen to the app
    screen_dirty: bool,

    /// What the screen currently asks of the user
    detected: Option<Attention>,
    /// Signature of the attention that the app was told about
    notified: Option<String>,
    /// Signature of an attention the user already answered
    responded: Option<String>,
    last_bell: Option<Instant>,
    last_status: Option<PaneStatus>,
}

impl PaneState {
    fn window_start(&self) -> StableRowIndex {
        self.physical_top.saturating_sub(SCROLLBACK_CONTEXT).max(0)
    }

    fn window_end(&self) -> StableRowIndex {
        self.physical_top + self.rows as StableRowIndex
    }

    fn clamp_pending(&mut self) {
        self.pending_fetch = self
            .pending_fetch
            .intersection_with_range(self.window_start()..self.window_end());
    }

    fn prune(&mut self) {
        let start = self.window_start();
        let end = self.window_end();
        self.lines.retain(|&idx, _| idx >= start && idx < end);
    }

    fn viewport(&self) -> Vec<String> {
        (self.physical_top..self.window_end())
            .map(|idx| self.lines.get(&idx).cloned().unwrap_or_default())
            .collect()
    }

    fn viewport_cursor(&self) -> Option<Cursor> {
        let row = self.cursor.y - self.physical_top;
        if row >= 0 && (row as usize) < self.rows {
            Some(Cursor {
                row: row as usize,
                col: self.cursor.x,
            })
        } else {
            None
        }
    }

    fn mark_output(&mut self, now: Instant) {
        self.last_output = now;
        self.last_output_wall = SystemTime::now();
        if self.busy_since.is_none() {
            self.busy_since = Some(now);
        }
        self.needs_detect = true;
        self.screen_dirty = true;
        // New output invalidates an idle notification
        if matches!(&self.detected, Some(a) if a.kind == AttentionKind::Idle) {
            self.detected = None;
        }
    }

    fn status(&self, now: Instant) -> PaneStatus {
        if self.detected.is_some() {
            PaneStatus::NeedsAttention
        } else if now.duration_since(self.last_output) < BUSY_WINDOW {
            PaneStatus::Busy
        } else {
            PaneStatus::Quiet
        }
    }

    fn make_attention(&self, d: Detection) -> Attention {
        let signature = signature(d.kind, &d);
        Attention {
            pane_id: self.pane_id as u64,
            kind: d.kind,
            pane_title: self.title.clone(),
            prompt: d.prompt,
            context: d.context,
            options: d.options,
            accepts_text: d.accepts_text,
            signature,
            detected_at_ms: epoch_ms(SystemTime::now()),
        }
    }

    fn set_detected(&mut self, attention: Option<Attention>) {
        let old = self.detected.as_ref().map(|a| a.signature.as_str());
        let new = attention.as_ref().map(|a| a.signature.as_str());
        if old != new {
            // The screen moved on; a new prompt deserves a new notification
            self.responded = None;
            self.screen_dirty = true;
        }
        self.detected = attention;
    }
}

struct Engine {
    shared: Arc<Shared>,
    rpc: Arc<MuxRpc>,
    client_id: ClientId,
    /// Our local time when the server registered us
    connected_at: chrono::DateTime<chrono::Utc>,
    panes: HashMap<usize, PaneState>,
    tab_titles: HashMap<usize, String>,
    resync_at: Option<Instant>,
    last_fetch: Instant,
    last_ping: Instant,
    last_list: Instant,
    last_summary: Option<Instant>,
    summary_dirty: bool,
    last_screen: Option<Instant>,
    force_screen: bool,
    /// Cached result of "is somebody typing at the computer?"
    activity: Option<(Instant, bool)>,
}

impl Engine {
    fn new(shared: Arc<Shared>, rpc: Arc<MuxRpc>, client_id: ClientId) -> Self {
        let now = Instant::now();
        Self {
            shared,
            rpc,
            client_id,
            connected_at: chrono::Utc::now(),
            panes: HashMap::new(),
            tab_titles: HashMap::new(),
            resync_at: None,
            last_fetch: now,
            last_ping: now,
            last_list: now,
            last_summary: None,
            summary_dirty: true,
            last_screen: None,
            force_screen: true,
            activity: None,
        }
    }

    fn run(&mut self, rx: Receiver<EngineEvent>) -> anyhow::Result<()> {
        self.resync()?;
        self.fetch_pending(true)?;
        loop {
            match rx.recv_timeout(TICK) {
                Ok(EngineEvent::Inbound(Inbound::Unilateral(pdu))) => self.on_pdu(*pdu),
                Ok(EngineEvent::Inbound(Inbound::Closed(reason))) => {
                    bail!("connection lost: {reason}")
                }
                Ok(EngineEvent::Stop) => return Ok(()),
                Ok(EngineEvent::Refresh) => self.force_screen = true,
                Ok(EngineEvent::InputSent(pane_id)) => self.on_input_sent(pane_id as usize),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => bail!("engine channel closed"),
            }
            self.tick()?;
        }
    }

    fn on_pdu(&mut self, pdu: Pdu) {
        match pdu {
            Pdu::GetPaneRenderChangesResponse(changes) => self.on_render_changes(changes),
            Pdu::NotifyAlert(alert) => self.on_alert(alert.pane_id, alert.alert),
            Pdu::PaneRemoved(removed) => {
                if self.panes.remove(&removed.pane_id).is_some() {
                    self.shared
                        .listener
                        .on_attention_cleared(removed.pane_id as u64);
                    self.summary_dirty = true;
                }
            }
            Pdu::TabAddedToWindow(_)
            | Pdu::TabResized(_)
            | Pdu::TabTitleChanged(_)
            | Pdu::WindowTitleChanged(_)
            | Pdu::WindowWorkspaceChanged(_)
            | Pdu::RenameWorkspace(_)
            | Pdu::PaneFocused(_) => self.schedule_resync(),
            _ => {}
        }
    }

    fn schedule_resync(&mut self) {
        if self.resync_at.is_none() {
            self.resync_at = Some(Instant::now() + RESYNC_DELAY);
        }
    }

    fn on_render_changes(&mut self, changes: GetPaneRenderChangesResponse) {
        let now = Instant::now();
        let Some(pane) = self.panes.get_mut(&changes.pane_id) else {
            // Somebody created a pane; learn about it
            self.schedule_resync();
            return;
        };
        if pane.title != changes.title {
            pane.title = changes.title;
            self.summary_dirty = true;
        }
        pane.working_dir = changes.working_dir.map(|u| u.url.to_string());
        pane.cols = changes.dimensions.cols;
        pane.rows = changes.dimensions.viewport_rows;
        pane.physical_top = changes.dimensions.physical_top;
        pane.cursor = changes.cursor_position;

        let (bonus, _images) = changes.bonus_lines.extract_data();
        for range in changes.dirty_lines {
            pane.pending_fetch.add_range(range);
        }
        for (idx, line) in bonus {
            pane.lines.insert(idx, line.as_str().trim_end().to_string());
            pane.pending_fetch.remove(idx);
        }
        pane.clamp_pending();
        pane.prune();
        pane.mark_output(now);
        self.summary_dirty = true;
    }

    fn on_alert(&mut self, pane_id: usize, alert: Alert) {
        let now = Instant::now();
        let (kind, title, body) = match alert {
            Alert::Bell => (AlertKind::Bell, None, "Bell".to_string()),
            Alert::ToastNotification { title, body, .. } => (AlertKind::Toast, title, body),
            Alert::WindowTitleChanged(_)
            | Alert::TabTitleChanged(_)
            | Alert::IconTitleChanged(_) => {
                self.schedule_resync();
                return;
            }
            _ => return,
        };
        let Some(pane) = self.panes.get_mut(&pane_id) else {
            return;
        };
        if kind == AlertKind::Bell {
            if pane
                .last_bell
                .is_some_and(|t| now.duration_since(t) < BELL_INTERVAL)
            {
                return;
            }
            pane.last_bell = Some(now);
        }
        let pane_title = pane.title.clone();
        if self.user_is_active() {
            log::debug!("not forwarding {kind:?} alert: user is active at the computer");
            return;
        }
        self.shared.listener.on_alert(PaneAlert {
            pane_id: pane_id as u64,
            kind,
            pane_title,
            title,
            body,
        });
    }

    fn on_input_sent(&mut self, pane_id: usize) {
        if let Some(pane) = self.panes.get_mut(&pane_id) {
            pane.responded = pane.detected.as_ref().map(|a| a.signature.clone());
            // Treat the response as the start of new activity, so that
            // when the program finishes reacting we notice it going idle
            pane.busy_since = Some(Instant::now());
            if pane.notified.take().is_some() {
                self.shared.listener.on_attention_cleared(pane_id as u64);
            }
            self.summary_dirty = true;
        }
    }

    fn resync(&mut self) -> anyhow::Result<()> {
        self.resync_at = None;
        self.last_list = Instant::now();
        let response = match self.rpc.call(Pdu::ListPanes(ListPanes {}), RPC_TIMEOUT)? {
            Pdu::ListPanesResponse(r) => r,
            other => bail!("unexpected response to ListPanes: {}", other.pdu_name()),
        };

        let now = Instant::now();
        let before = self.topology();
        let mut seen = vec![];
        self.tab_titles.clear();
        for (tab_index, tab) in response.tabs.into_iter().enumerate() {
            let mut entries = vec![];
            collect_entries(tab, Layout::default(), &mut entries);
            if let (Some((first, _)), Some(title)) =
                (entries.first(), response.tab_titles.get(tab_index))
            {
                self.tab_titles.insert(first.tab_id, title.clone());
            }
            for (pane_index, (entry, layout)) in entries.into_iter().enumerate() {
                let layout = Layout {
                    tab_index,
                    pane_index,
                    ..layout
                };
                seen.push(entry.pane_id);
                let pane = self.panes.entry(entry.pane_id).or_insert_with(|| {
                    let mut pending = RangeSet::new();
                    let top = entry.physical_top;
                    pending.add_range(
                        top.saturating_sub(SCROLLBACK_CONTEXT).max(0)
                            ..top + entry.size.rows as StableRowIndex,
                    );
                    PaneState {
                        pane_id: entry.pane_id,
                        tab_id: entry.tab_id,
                        window_id: entry.window_id,
                        workspace: String::new(),
                        title: String::new(),
                        working_dir: None,
                        is_active: false,
                        layout,
                        cols: entry.size.cols,
                        rows: entry.size.rows,
                        physical_top: top,
                        cursor: entry.cursor_pos,
                        lines: BTreeMap::new(),
                        pending_fetch: pending,
                        // Existing panes start out quiet; we don't know
                        // their history
                        last_output: now - SETTLE.max(BUSY_WINDOW),
                        last_output_wall: UNIX_EPOCH,
                        busy_since: None,
                        needs_detect: true,
                        screen_dirty: true,
                        detected: None,
                        notified: None,
                        responded: None,
                        last_bell: None,
                        last_status: None,
                    }
                });
                pane.tab_id = entry.tab_id;
                pane.window_id = entry.window_id;
                pane.workspace = entry.workspace;
                pane.title = entry.title;
                pane.working_dir = entry.working_dir.map(|u| u.url.to_string());
                pane.is_active = entry.is_active_pane;
                pane.layout = layout;
            }
        }
        let removed: Vec<usize> = self
            .panes
            .keys()
            .filter(|id| !seen.contains(id))
            .cloned()
            .collect();
        for id in removed {
            self.panes.remove(&id);
            self.shared.listener.on_attention_cleared(id as u64);
        }
        if self.topology() != before {
            self.summary_dirty = true;
        }
        Ok(())
    }

    /// A digest of what a pane listing tells us, to see whether a listing
    /// changed anything
    fn topology(&self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for p in self.panes.values() {
            (
                p.pane_id,
                p.tab_id,
                p.window_id,
                &p.workspace,
                &p.title,
                &p.working_dir,
                p.is_active,
                p.layout,
                self.tab_titles.get(&p.tab_id),
            )
                .hash(&mut hasher);
        }
        hasher.finish()
    }

    /// Fetches lines that we know changed but don't have yet
    fn fetch_pending(&mut self, force: bool) -> anyhow::Result<()> {
        let now = Instant::now();
        if !force && now.duration_since(self.last_fetch) < FETCH_INTERVAL {
            return Ok(());
        }
        self.last_fetch = now;
        let wanted: Vec<(usize, Vec<std::ops::Range<StableRowIndex>>)> = self
            .panes
            .values()
            .filter(|p| !p.pending_fetch.is_empty())
            .map(|p| (p.pane_id, p.pending_fetch.iter().cloned().collect()))
            .collect();
        for (pane_id, lines) in wanted {
            let response = self.rpc.call(
                Pdu::GetLines(GetLines {
                    pane_id,
                    lines: lines.clone(),
                }),
                RPC_TIMEOUT,
            );
            let response = match response {
                Ok(Pdu::GetLinesResponse(r)) => r,
                Ok(other) => bail!("unexpected response to GetLines: {}", other.pdu_name()),
                Err(err) if err.to_string().contains("no such pane") => {
                    self.schedule_resync();
                    continue;
                }
                Err(err) => return Err(err),
            };
            let Some(pane) = self.panes.get_mut(&pane_id) else {
                continue;
            };
            for range in lines {
                pane.pending_fetch.remove_range(range);
            }
            let (lines, _images) = response.lines.extract_data();
            for (idx, line) in lines {
                pane.lines.insert(idx, line.as_str().trim_end().to_string());
            }
            pane.prune();
            pane.needs_detect = true;
            pane.screen_dirty = true;
            self.summary_dirty = true;
        }
        Ok(())
    }

    /// Returns true if somebody other than us typed into wezterm recently.
    fn user_is_active(&mut self) -> bool {
        let window = self.shared.config.suppress_when_active_secs;
        if window == 0 {
            return false;
        }
        let now = Instant::now();
        if let Some((at, active)) = self.activity {
            if now.duration_since(at) < ACTIVITY_CACHE {
                return active;
            }
        }
        let active = match self
            .rpc
            .call(Pdu::GetClientList(GetClientList), RPC_TIMEOUT)
        {
            Ok(Pdu::GetClientListResponse(list)) => {
                let is_me = |c: &ClientId| {
                    c.pid == self.client_id.pid
                        && c.epoch == self.client_id.epoch
                        && c.id == self.client_id.id
                };
                // Compare against the server's clock rather than ours: our
                // own entry was stamped by the server when we connected.
                let skew = list
                    .clients
                    .iter()
                    .find(|c| is_me(&c.client_id))
                    .map(|me| me.connected_at.signed_duration_since(self.connected_at))
                    .unwrap_or_else(chrono::Duration::zero);
                let server_now = chrono::Utc::now() + skew;
                let newest_other = list
                    .clients
                    .iter()
                    .filter(|c| !is_me(&c.client_id))
                    .map(|c| c.last_input)
                    .max();
                match newest_other {
                    Some(last_input) => {
                        let age = server_now.signed_duration_since(last_input);
                        age.num_seconds() < window as i64
                    }
                    None => false,
                }
            }
            Ok(_) | Err(_) => false,
        };
        self.activity = Some((now, active));
        active
    }

    fn tick(&mut self) -> anyhow::Result<()> {
        let now = Instant::now();

        if self.resync_at.is_some_and(|t| now >= t)
            || now.duration_since(self.last_list) >= RELIST_INTERVAL
        {
            self.resync()?;
        }
        self.fetch_pending(false)?;

        if now.duration_since(self.last_ping) >= PING_INTERVAL {
            self.last_ping = now;
            match self.rpc.call(Pdu::Ping(Ping {}), PING_TIMEOUT) {
                Ok(_) => {}
                Err(err) => return Err(err).context("the connection stopped responding"),
            }
        }

        self.update_attention(now);
        self.emit(now);
        Ok(())
    }

    fn update_attention(&mut self, now: Instant) {
        let idle_after = Duration::from_secs(self.shared.config.idle_after_secs as u64);
        let mut to_notify = vec![];
        let mut to_clear = vec![];

        for pane in self.panes.values_mut() {
            let quiet_for = now.duration_since(pane.last_output);
            let complete = pane
                .pending_fetch
                .intersection_with_range(pane.physical_top..pane.window_end())
                .is_empty();

            if pane.needs_detect && quiet_for >= SETTLE && complete {
                pane.needs_detect = false;
                let detection = detect::detect(&pane.viewport(), pane.viewport_cursor());
                match detection {
                    Some(d) => {
                        let attention = pane.make_attention(d);
                        pane.set_detected(Some(attention));
                    }
                    None => {
                        if !matches!(&pane.detected, Some(a) if a.kind == AttentionKind::Idle) {
                            pane.set_detected(None);
                        }
                    }
                }
            }

            if let Some(busy_since) = pane.busy_since {
                if quiet_for >= idle_after.max(SETTLE) && complete && !pane.needs_detect {
                    pane.busy_since = None;
                    let was_busy_long_enough =
                        pane.last_output.duration_since(busy_since) >= MIN_BUSY;
                    if !idle_after.is_zero() && was_busy_long_enough && pane.detected.is_none() {
                        if let Some(d) = detect::summarize_idle(&pane.viewport()) {
                            let attention = pane.make_attention(d);
                            pane.set_detected(Some(attention));
                        }
                    }
                }
            }

            let desired = pane
                .detected
                .as_ref()
                .filter(|a| pane.responded.as_deref() != Some(a.signature.as_str()));
            match (desired, &pane.notified) {
                (Some(a), notified) if notified.as_deref() != Some(a.signature.as_str()) => {
                    to_notify.push(pane.pane_id);
                }
                (None, Some(_)) => to_clear.push(pane.pane_id),
                _ => {}
            }

            let status = pane.status(now);
            if pane.last_status != Some(status) {
                pane.last_status = Some(status);
                self.summary_dirty = true;
            }
        }

        for pane_id in to_clear {
            if let Some(pane) = self.panes.get_mut(&pane_id) {
                pane.notified = None;
            }
            self.shared.listener.on_attention_cleared(pane_id as u64);
            self.summary_dirty = true;
        }

        if !to_notify.is_empty() && !self.user_is_active() {
            // The app describes where a pane is from the pane list, so it
            // must have an up to date list before it hears about the pane,
            // e.g. just after connecting to a prompt that is already shown
            if self.summary_dirty || self.last_summary.is_none() {
                self.send_summary(now);
            }
            for pane_id in to_notify {
                let Some(pane) = self.panes.get_mut(&pane_id) else {
                    continue;
                };
                let Some(attention) = pane.detected.clone() else {
                    continue;
                };
                pane.notified = Some(attention.signature.clone());
                self.shared.listener.on_attention(attention);
                self.summary_dirty = true;
            }
        }
    }

    fn emit(&mut self, now: Instant) {
        let summary_due = self
            .last_summary
            .is_none_or(|t| now.duration_since(t) >= SUMMARY_INTERVAL);
        if self.summary_dirty && summary_due {
            self.send_summary(now);
        }

        let watched = *self.shared.watched.lock().unwrap();
        if let Some(pane_id) = watched {
            let screen_due = self
                .last_screen
                .is_none_or(|t| now.duration_since(t) >= SCREEN_INTERVAL);
            let force = std::mem::take(&mut self.force_screen);
            if let Some(pane) = self.panes.get_mut(&(pane_id as usize)) {
                if force || (pane.screen_dirty && screen_due) {
                    pane.screen_dirty = false;
                    self.last_screen = Some(now);
                    let screen = screen_of(pane);
                    self.shared.listener.on_screen(screen);
                }
            }
        }
    }

    fn send_summary(&mut self, now: Instant) {
        self.summary_dirty = false;
        self.last_summary = Some(now);
        let mut summaries: Vec<PaneSummary> = self
            .panes
            .values()
            .map(|p| self.summarize(p, now))
            .collect();
        summaries.sort_by_key(|s| (s.window_id, s.tab_id, s.pane_id));
        self.shared.listener.on_panes(summaries);
    }

    fn summarize(&self, p: &PaneState, now: Instant) -> PaneSummary {
        let last_line = crate::detect::preview(&p.viewport());
        PaneSummary {
            pane_id: p.pane_id as u64,
            tab_id: p.tab_id as u64,
            window_id: p.window_id as u64,
            workspace: p.workspace.clone(),
            title: p.title.clone(),
            tab_title: self.tab_titles.get(&p.tab_id).cloned().unwrap_or_default(),
            working_dir: p.working_dir.clone(),
            cols: p.cols as u32,
            rows: p.rows as u32,
            is_active: p.is_active,
            tab_index: p.layout.tab_index as u32,
            pane_index: p.layout.pane_index as u32,
            position: p.layout.position(),
            status: p.status(now),
            last_line: last_line.trim().to_string(),
            last_output_ms: epoch_ms(p.last_output_wall),
            attention: p.detected.clone(),
        }
    }
}

fn screen_of(pane: &PaneState) -> PaneScreen {
    let start = pane
        .lines
        .keys()
        .next()
        .cloned()
        .unwrap_or(pane.physical_top)
        .min(pane.physical_top);
    let end = pane.window_end();
    let mut lines: Vec<String> = (start..end)
        .map(|idx| pane.lines.get(&idx).cloned().unwrap_or_default())
        .collect();
    let cursor_line = usize::try_from(pane.cursor.y - start)
        .ok()
        .filter(|row| *row < lines.len());
    // Leave out the empty screen below the cursor and the last text, as a
    // phone shows the bottom of the screen and would show only blank rows
    let used = lines
        .iter()
        .rposition(|line| !line.trim().is_empty())
        .map_or(0, |row| row + 1)
        .max(cursor_line.map_or(0, |row| row + 1));
    lines.truncate(used);
    PaneScreen {
        pane_id: pane.pane_id as u64,
        title: pane.title.clone(),
        viewport_start: ((pane.physical_top - start) as usize).min(lines.len()) as u32,
        cursor_line: cursor_line.map(|row| row as u32),
        cursor_col: pane.cursor.x as u32,
        cols: pane.cols as u32,
        lines,
        attention: pane.detected.clone(),
    }
}

/// Lists the panes of a tab's split tree in WezTerm's order, with where
/// each one sits in the tab
fn collect_entries(node: PaneNode, at: Layout, out: &mut Vec<(mux::tab::PaneEntry, Layout)>) {
    match node {
        PaneNode::Empty => {}
        PaneNode::Leaf(entry) => out.push((entry, at)),
        PaneNode::Split { left, right, node } => {
            collect_entries(*left, at.split(node.direction, Side::First), out);
            collect_entries(*right, at.split(node.direction, Side::Last), out);
        }
    }
}

impl Layout {
    /// The layout of one half of a split of this area
    fn split(self, direction: SplitDirection, half: Side) -> Layout {
        match direction {
            // A horizontal split puts its halves side by side
            SplitDirection::Horizontal => Layout {
                horizontal: self.horizontal.then(half),
                ..self
            },
            SplitDirection::Vertical => Layout {
                vertical: self.vertical.then(half),
                ..self
            },
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use SplitDirection::{Horizontal, Vertical};

    /// A split tree of panes, without the pane details
    enum Tree {
        Pane,
        Split(SplitDirection, Box<Tree>, Box<Tree>),
    }

    fn split(direction: SplitDirection, first: Tree, second: Tree) -> Tree {
        Tree::Split(direction, Box::new(first), Box::new(second))
    }

    fn positions(tree: &Tree) -> Vec<String> {
        fn walk(tree: &Tree, at: Layout, out: &mut Vec<String>) {
            match tree {
                Tree::Pane => out.push(at.position()),
                Tree::Split(direction, first, second) => {
                    walk(first, at.split(*direction, Side::First), out);
                    walk(second, at.split(*direction, Side::Last), out);
                }
            }
        }
        let mut out = vec![];
        walk(tree, Layout::default(), &mut out);
        out
    }

    #[test]
    fn single_pane_has_no_position() {
        assert_eq!(positions(&Tree::Pane), vec![""]);
    }

    #[test]
    fn positions_of_split_panes() {
        use Tree::Pane;
        // An agent on the left, a shell and a small status pane on the right
        let agent = split(Horizontal, Pane, split(Vertical, Pane, Pane));
        assert_eq!(positions(&agent), vec!["left", "top right", "bottom right"]);

        let rows = split(Vertical, Pane, split(Vertical, Pane, Pane));
        assert_eq!(positions(&rows), vec!["top", "middle", "bottom"]);

        let columns = split(Horizontal, split(Horizontal, Pane, Pane), Pane);
        assert_eq!(positions(&columns), vec!["left", "middle", "right"]);

        // Three rows of three columns, made as WezTerm would
        let row = || split(Horizontal, Pane, split(Horizontal, Pane, Pane));
        let grid = split(Vertical, row(), split(Vertical, row(), row()));
        assert_eq!(
            positions(&grid),
            vec![
                "top left",
                "top middle",
                "top right",
                "middle left",
                "center",
                "middle right",
                "bottom left",
                "bottom middle",
                "bottom right",
            ]
        );
    }
}
