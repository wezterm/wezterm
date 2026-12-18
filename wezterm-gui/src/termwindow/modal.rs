use crate::termwindow::box_model::ComputedElement;
use crate::TermWindow;
use config::keyassignment::KeyAssignment;
use downcast_rs::{impl_downcast, Downcast};
use std::cell::Ref;
use wezterm_term::{KeyCode, KeyModifiers};

pub trait Modal: Downcast {
    fn captures_keyboard(&self) -> bool {
        false
    }
    fn focus_lost(&self, _term_window: &mut TermWindow) {}
    fn perform_assignment(
        &self,
        _assignment: &KeyAssignment,
        _term_window: &mut TermWindow,
    ) -> bool {
        false
    }
    fn mouse_event(
        &self,
        _event: &window::MouseEvent,
        _term_window: &mut TermWindow,
    ) -> anyhow::Result<bool> {
        Ok(false)
    }
    fn text_input(&self, text: &str, term_window: &mut TermWindow) -> anyhow::Result<()> {
        for c in text.chars() {
            self.key_down(KeyCode::Char(c), KeyModifiers::NONE, term_window)?;
        }
        Ok(())
    }
    fn text_cursor_rect(&self) -> Option<window::Rect> {
        None
    }
    fn key_down(
        &self,
        key: KeyCode,
        mods: KeyModifiers,
        term_window: &mut TermWindow,
    ) -> anyhow::Result<bool>;
    fn computed_element(
        &self,
        term_window: &mut TermWindow,
    ) -> anyhow::Result<Ref<'_, [ComputedElement]>>;
    fn reconfigure(&self, term_window: &mut TermWindow);
}
impl_downcast!(Modal);
