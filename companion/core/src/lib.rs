//! Core of the WezTerm Android companion app.
//!
//! Connects to a wezterm instance over SSH (by running
//! `wezterm cli proxy` on the remote host, as wezterm's own ssh domains
//! do), follows the content of every pane through the mux protocol, and
//! tells the app when a pane needs the user: a menu to pick from, a
//! confirmation, a question, or a long running task that went quiet.
//!
//! The app interacts with this crate through the UniFFI generated
//! Kotlin bindings.

uniffi::setup_scaffolding!();

mod connection;
pub mod detect;
mod keygen;
mod keys;
mod rpc;
mod ssh;
pub mod types;

use connection::Shared;
use std::sync::Arc;
pub use types::*;

/// Receives events from a `HostConnection`. All methods are called from
/// background threads.
#[uniffi::export(callback_interface)]
pub trait CompanionListener: Send + Sync {
    fn on_status(&self, status: ConnectionStatus);
    /// The server's host key is not yet known. Return true to trust it;
    /// it is then recorded in the known_hosts file. This call may block
    /// while the user decides.
    fn verify_host_key(&self, message: String) -> bool;
    /// The set of panes, or their state, changed
    fn on_panes(&self, panes: Vec<PaneSummary>);
    /// New content for the pane selected by `HostConnection::watch_pane`
    fn on_screen(&self, screen: PaneScreen);
    /// A pane needs the user
    fn on_attention(&self, attention: Attention);
    /// A pane no longer needs the user (they answered, or the prompt went away)
    fn on_attention_cleared(&self, pane_id: u64);
    /// A program in a pane rang the bell or posted a notification
    fn on_alert(&self, alert: PaneAlert);
}

/// A connection to one wezterm instance, re-established automatically
/// until stopped.
#[derive(uniffi::Object)]
pub struct HostConnection {
    shared: Arc<Shared>,
}

#[uniffi::export]
impl HostConnection {
    #[uniffi::constructor]
    pub fn new(config: ConnectionConfig, listener: Box<dyn CompanionListener>) -> Arc<Self> {
        Arc::new(Self {
            shared: Shared::new(config, listener),
        })
    }

    /// Starts connecting in the background. Calling this while running
    /// skips any pending reconnect delay.
    pub fn start(&self) {
        self.shared.start();
    }

    /// Disconnects and stops reconnecting
    pub fn stop(&self) {
        self.shared.stop();
    }

    /// Skips the delay before the next connection attempt, e.g. when the
    /// network comes back. Leaves a working connection alone.
    pub fn retry_now(&self) {
        self.shared.retry_now();
    }

    /// Drops the connection, if there is one, and connects again right
    /// away, e.g. because the network changed or the user asked to
    pub fn reconnect_now(&self) {
        self.shared.reconnect_now();
    }

    pub fn status(&self) -> ConnectionStatus {
        self.shared.status()
    }

    /// Selects the pane whose screen is delivered via `on_screen`
    pub fn watch_pane(&self, pane_id: Option<u64>) {
        self.shared.watch(pane_id);
    }

    /// Delivers input to a pane. Blocks until the server accepted it.
    pub fn send(&self, pane_id: u64, actions: Vec<InputAction>) -> Result<(), CompanionError> {
        self.shared.send(pane_id, &actions)
    }

    /// Types `text` into a pane, followed by Enter if `submit` is true
    pub fn send_text(
        &self,
        pane_id: u64,
        text: String,
        submit: bool,
    ) -> Result<(), CompanionError> {
        let mut actions = vec![];
        if !text.is_empty() {
            actions.push(InputAction::Text { text });
        }
        if submit {
            actions.push(InputAction::Key { key: Key::Enter });
        }
        self.shared.send(pane_id, &actions)
    }
}

impl Drop for HostConnection {
    fn drop(&mut self) {
        self.shared.stop();
    }
}

/// Routes `log` output to logcat. Safe to call more than once.
#[uniffi::export]
pub fn init_logging() {
    #[cfg(target_os = "android")]
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("WezTermCompanion"),
    );
}

/// The mux protocol version this build speaks. The remote wezterm must
/// match it.
#[uniffi::export]
pub fn codec_version() -> u32 {
    codec::CODEC_VERSION as u32
}

#[uniffi::export]
pub fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[uniffi::export]
pub fn generate_ssh_key(comment: String) -> Result<GeneratedKey, CompanionError> {
    keygen::generate_ed25519(&comment)
}

#[uniffi::export]
pub fn inspect_private_key(
    private_key: String,
    passphrase: Option<String>,
) -> Result<KeyInfo, CompanionError> {
    keygen::inspect_private_key(&private_key, passphrase.as_deref())
}

#[uniffi::export]
pub fn inspect_certificate(certificate: String) -> Result<CertificateInfo, CompanionError> {
    keygen::inspect_certificate(&certificate)
}

#[uniffi::export]
pub fn certificate_matches_key(
    private_key: String,
    certificate: String,
) -> Result<bool, CompanionError> {
    keygen::certificate_matches_key(&private_key, &certificate)
}

/// Runs prompt detection over arbitrary text; used by the app's tests
/// and debug screen.
#[uniffi::export]
pub fn detect_attention(
    lines: Vec<String>,
    cursor_row: Option<u32>,
    cursor_col: u32,
) -> Option<Attention> {
    let cursor = cursor_row.map(|row| detect::Cursor {
        row: row as usize,
        col: cursor_col as usize,
    });
    detect::detect(&lines, cursor).map(|d| Attention {
        pane_id: 0,
        kind: d.kind,
        pane_title: String::new(),
        prompt: d.prompt,
        context: d.context,
        options: d.options,
        accepts_text: d.accepts_text,
        signature: String::new(),
        detected_at_ms: 0,
    })
}
