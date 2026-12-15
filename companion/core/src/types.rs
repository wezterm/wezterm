//! Types that cross the FFI boundary into the Android app.

/// A key that the phone can send to a pane.
/// Only the handful of keys that are useful when answering prompts
/// are exposed; free-form text is sent via `InputAction::Text`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum Key {
    Enter,
    Escape,
    Tab,
    ShiftTab,
    Backspace,
    Up,
    Down,
    Left,
    Right,
    CtrlC,
    CtrlD,
}

/// One step of input to deliver to a pane.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum InputAction {
    /// Type the text as though it were entered on the keyboard
    Text { text: String },
    /// Press a key
    Key { key: Key },
}

impl InputAction {
    pub fn text(s: impl Into<String>) -> Self {
        Self::Text { text: s.into() }
    }
    pub fn key(key: Key) -> Self {
        Self::Key { key }
    }
}

/// What kind of attention a pane needs from the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum AttentionKind {
    /// A menu of options; pick one
    Choice,
    /// A yes/no confirmation
    Confirm,
    /// "Press enter to continue"
    Continue,
    /// A question that wants a free-form text answer
    Question,
    /// The pane was busy for a while and has now gone quiet.
    /// Typically an agent finished its task and is waiting for the
    /// next instruction.
    Idle,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct AttentionOption {
    pub label: String,
    /// The input to send to the pane to pick this option
    pub actions: Vec<InputAction>,
    /// True if this option is currently highlighted/the default
    pub selected: bool,
}

/// Something that needs the user's attention in a given pane.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Attention {
    pub pane_id: u64,
    pub kind: AttentionKind,
    /// The pane (or tab) title, to tell the user where this came from
    pub pane_title: String,
    /// The question or headline
    pub prompt: String,
    /// Lines of text preceding the prompt that help explain it
    pub context: Vec<String>,
    pub options: Vec<AttentionOption>,
    /// True if a free-form text reply makes sense
    pub accepts_text: bool,
    /// Stable identity for this attention; used to de-duplicate
    /// notifications. The same prompt yields the same signature.
    pub signature: String,
    /// Unix epoch milliseconds when this was first detected
    pub detected_at_ms: u64,
}

/// Explicit notifications emitted by programs running in the pane.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum AlertKind {
    /// The terminal bell rang
    Bell,
    /// The program sent a notification escape sequence (OSC 9 / OSC 777)
    Toast,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PaneAlert {
    pub pane_id: u64,
    pub kind: AlertKind,
    pub pane_title: String,
    pub title: Option<String>,
    pub body: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PaneStatus {
    /// Output has been produced recently
    Busy,
    /// No recent output
    Quiet,
    /// The pane needs attention; see `PaneSummary::attention`
    NeedsAttention,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PaneSummary {
    pub pane_id: u64,
    pub tab_id: u64,
    pub window_id: u64,
    pub workspace: String,
    pub title: String,
    pub tab_title: String,
    pub working_dir: Option<String>,
    pub cols: u32,
    pub rows: u32,
    pub is_active: bool,
    /// Position of the pane's tab in WezTerm's tab order, counting from 0
    pub tab_index: u32,
    /// Position of the pane in its tab, in WezTerm's order: left before
    /// right and top before bottom
    pub pane_index: u32,
    /// Where the pane sits in its tab, e.g. "left" or "top right"; empty
    /// when it fills the tab
    pub position: String,
    pub status: PaneStatus,
    /// The last non-empty line of the screen
    pub last_line: String,
    /// Unix epoch milliseconds of the last output
    pub last_output_ms: u64,
    pub attention: Option<Attention>,
}

/// The text content of a pane, for display on the phone.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PaneScreen {
    pub pane_id: u64,
    pub title: String,
    /// Recent scrollback followed by the viewport, oldest first.
    /// Trailing whitespace is trimmed, and so are empty rows below both
    /// the cursor and the last text.
    pub lines: Vec<String>,
    /// Index into `lines` of the first viewport row
    pub viewport_start: u32,
    /// Index into `lines` of the cursor row, if it is visible
    pub cursor_line: Option<u32>,
    pub cursor_col: u32,
    pub cols: u32,
    pub attention: Option<Attention>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ConnectionState {
    Connecting,
    Authenticating,
    Connected,
    /// Waiting before the next reconnection attempt
    Disconnected,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ConnectionStatus {
    pub state: ConnectionState,
    /// Human readable detail; an error message when disconnected
    pub detail: Option<String>,
    /// The version string of the remote wezterm, once connected
    pub remote_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ConnectionConfig {
    pub host: String,
    pub port: u16,
    pub username: String,
    /// OpenSSH (or PEM) encoded private key
    pub private_key: String,
    /// Passphrase for `private_key`, if it is encrypted
    pub passphrase: Option<String>,
    /// OpenSSH certificate (`ssh-ed25519-cert-v01@openssh.com ...`)
    /// signed by a CA that the server trusts. Optional.
    pub certificate: Option<String>,
    /// Used if the server asks for a password (or keyboard-interactive)
    pub password: Option<String>,
    /// Path of the known_hosts file used to verify the server
    pub known_hosts_path: String,
    /// A private, app-owned directory used to stage key material
    /// for the duration of authentication
    pub work_dir: String,
    /// Path of the wezterm executable on the remote host.
    /// Empty means auto-detect.
    pub remote_wezterm_path: String,
    /// Connect to a background mux server rather than a running GUI
    pub prefer_mux: bool,
    /// Name this device reports to the mux (shown in `wezterm cli list-clients`)
    pub client_name: String,
    /// Seconds of silence, after a period of activity, before the
    /// pane is reported as Idle. 0 disables idle notifications.
    pub idle_after_secs: u32,
    /// Don't raise attention while somebody has typed into wezterm
    /// on the computer within this many seconds. 0 disables.
    pub suppress_when_active_secs: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct GeneratedKey {
    /// OpenSSH private key, PEM armored
    pub private_key: String,
    /// `ssh-ed25519 AAAA... comment`
    pub public_key: String,
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct KeyInfo {
    pub public_key: String,
    pub fingerprint: String,
    pub algorithm: String,
    pub encrypted: bool,
    /// Whether the passphrase given to `inspect_private_key` unlocks the key
    pub passphrase: PassphraseStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PassphraseStatus {
    /// The key is not encrypted
    NotNeeded,
    /// The key is encrypted and no passphrase was given
    Missing,
    /// The passphrase does not decrypt the key
    Wrong,
    /// The passphrase decrypts the key
    Correct,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CertificateInfo {
    pub key_id: String,
    pub principals: Vec<String>,
    pub valid_after_secs: u64,
    pub valid_before_secs: u64,
    pub ca_fingerprint: String,
    pub public_key_fingerprint: String,
}

#[derive(Debug, thiserror::Error, uniffi::Error)]
#[uniffi(flat_error)]
pub enum CompanionError {
    #[error("{message}")]
    NotConnected { message: String },
    #[error("{message}")]
    InvalidKey { message: String },
    #[error("{message}")]
    Failed { message: String },
}

impl CompanionError {
    pub fn failed(err: impl std::fmt::Display) -> Self {
        Self::Failed {
            message: format!("{err:#}"),
        }
    }
}

impl From<anyhow::Error> for CompanionError {
    fn from(err: anyhow::Error) -> Self {
        Self::Failed {
            message: format!("{err:#}"),
        }
    }
}
