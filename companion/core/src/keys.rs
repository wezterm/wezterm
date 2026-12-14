//! Translation of phone-side input into mux protocol requests.

use crate::types::{InputAction, Key};
use codec::{InputSerial, Pdu, SendKeyDown, WriteToPane};
use termwiz::input::{KeyCode, KeyEvent, Modifiers};

pub fn key_event(key: Key) -> KeyEvent {
    let (key, modifiers) = match key {
        Key::Enter => (KeyCode::Enter, Modifiers::NONE),
        Key::Escape => (KeyCode::Escape, Modifiers::NONE),
        Key::Tab => (KeyCode::Tab, Modifiers::NONE),
        Key::ShiftTab => (KeyCode::Tab, Modifiers::SHIFT),
        Key::Backspace => (KeyCode::Backspace, Modifiers::NONE),
        Key::Up => (KeyCode::UpArrow, Modifiers::NONE),
        Key::Down => (KeyCode::DownArrow, Modifiers::NONE),
        Key::Left => (KeyCode::LeftArrow, Modifiers::NONE),
        Key::Right => (KeyCode::RightArrow, Modifiers::NONE),
        Key::CtrlC => (KeyCode::Char('c'), Modifiers::CTRL),
        Key::CtrlD => (KeyCode::Char('d'), Modifiers::CTRL),
    };
    KeyEvent { key, modifiers }
}

/// Produces the request that delivers `action` to `pane_id`.
///
/// Keys are sent as key events rather than raw escape sequences so that
/// the server encodes them according to the pane's current modes
/// (application cursor keys, kitty keyboard protocol and so on).
pub fn action_pdu(pane_id: u64, action: &InputAction) -> Pdu {
    let pane_id = pane_id as usize;
    match action {
        InputAction::Text { text } => Pdu::WriteToPane(WriteToPane {
            pane_id,
            data: text.as_bytes().to_vec(),
        }),
        InputAction::Key { key } => Pdu::SendKeyDown(SendKeyDown {
            pane_id,
            event: key_event(*key),
            input_serial: InputSerial::now(),
        }),
    }
}
