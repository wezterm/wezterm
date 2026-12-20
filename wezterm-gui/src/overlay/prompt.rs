use crate::scripting::guiwin::GuiWin;
use config::keyassignment::{KeyAssignment, PromptInputLine};
use mux::tab::TabId;
use mux::termwiztermtab::TermWizTerminal;
use mux::window::WindowId;
use mux::Mux;
use mux_lua::MuxPane;
use std::rc::Rc;
use termwiz::input::{InputEvent, KeyCode, KeyEvent, Modifiers};
use termwiz::lineedit::*;
use termwiz::surface::Change;
use termwiz::terminal::Terminal;

struct PromptHost {
    history: BasicHistory,
}

impl PromptHost {
    fn new() -> Self {
        Self {
            history: BasicHistory::default(),
        }
    }
}

impl LineEditorHost for PromptHost {
    fn history(&mut self) -> &mut dyn History {
        &mut self.history
    }

    fn resolve_action(
        &mut self,
        event: &InputEvent,
        editor: &mut LineEditor<'_>,
    ) -> Option<Action> {
        let (line, _cursor) = editor.get_line_and_cursor();
        match event {
            InputEvent::Key(KeyEvent {
                key: KeyCode::Escape,
                ..
            }) => line.is_empty().then_some(Action::Cancel),
            _ => None,
        }
    }
}

#[derive(Default)]
struct RenameTabHost {
    history: BasicHistory,
}

impl LineEditorHost for RenameTabHost {
    fn history(&mut self) -> &mut dyn History {
        &mut self.history
    }

    fn resolve_action(
        &mut self,
        event: &InputEvent,
        editor: &mut LineEditor<'_>,
    ) -> Option<Action> {
        match event {
            InputEvent::Key(KeyEvent {
                key: KeyCode::Escape,
                ..
            })
            | InputEvent::Key(KeyEvent {
                key: KeyCode::Char('D'),
                modifiers: Modifiers::CTRL,
            }) => Some(Action::Cancel),
            InputEvent::Key(KeyEvent {
                key: KeyCode::Enter,
                ..
            })
            | InputEvent::Key(KeyEvent {
                key: KeyCode::Char('J') | KeyCode::Char('M'),
                modifiers: Modifiers::CTRL,
            }) if !valid_tab_title(editor.get_line_and_cursor().0) => Some(Action::NoAction),
            _ => None,
        }
    }

    fn highlight_line(&self, line: &str, cursor: usize) -> (Vec<OutputElement>, usize) {
        // Titles may have been set by the CLI or Lua. Never render their control
        // characters as terminal instructions, including in an initial value.
        let text = visible_title_text(line);
        let cursor =
            termwiz::cell::unicode_column_width(&visible_title_text(&line[..cursor]), None);
        (vec![OutputElement::Text(text)], cursor)
    }

    fn render_preview(&self, line: &str) -> Vec<OutputElement> {
        if valid_tab_title(line) {
            vec![]
        } else {
            vec![OutputElement::Text(
                "Tab names cannot contain line breaks or control characters.".to_string(),
            )]
        }
    }
}

fn valid_tab_title(title: &str) -> bool {
    !title.chars().any(invalid_title_char)
}

fn invalid_title_char(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')
}

fn visible_title_text(title: &str) -> String {
    let mut text = String::new();
    for c in title.chars() {
        if invalid_title_char(c) {
            text.extend(c.escape_default());
        } else {
            text.push(c);
        }
    }
    text
}

fn read_line_prompt(
    term: &mut dyn Terminal,
    description: &str,
    prompt: &str,
    initial_value: Option<&str>,
    host: &mut dyn LineEditorHost,
) -> anyhow::Result<Option<String>> {
    let mut text = description.replace("\r\n", "\n").replace("\n", "\r\n");
    text.push_str("\r\n");
    term.render(&[Change::Text(text)])?;

    let mut editor = LineEditor::new(term);
    editor.set_prompt(prompt);
    Ok(editor.read_line_with_optional_initial_value(host, initial_value)?)
}

pub fn show_rename_tab_overlay(
    mut term: TermWizTerminal,
    window_id: WindowId,
    tab_id: TabId,
    initial_value: String,
) -> anyhow::Result<()> {
    term.no_grab_mouse_in_raw_mode();
    let Some(title) = read_line_prompt(
        &mut term,
        "Rename tab. Leave empty to clear the custom title. Escape or Ctrl+C cancels.",
        "> ",
        Some(&initial_value),
        &mut RenameTabHost::default(),
    )?
    else {
        return Ok(());
    };

    promise::spawn::spawn_into_main_thread(async move {
        if let Some(mux) = Mux::try_get() {
            // A tab can be reordered, but must still belong to the original window.
            let in_window = mux
                .get_window(window_id)
                .is_some_and(|window| window.get_tab_idx_for_id(tab_id).is_some());
            if in_window {
                commit_tab_rename(&mux, tab_id, &initial_value, &title);
            }
        }
        anyhow::Result::<()>::Ok(())
    })
    .detach();

    Ok(())
}

fn commit_tab_rename(mux: &Mux, tab_id: TabId, initial: &str, title: &str) {
    if title == initial || !valid_tab_title(title) {
        return;
    }
    // Don't retarget a closed tab or overwrite a newer Lua or CLI title.
    if let Some(tab) = mux.get_tab(tab_id) {
        if tab.get_title() == initial {
            tab.set_title(title);
        }
    }
}

pub fn show_line_prompt_overlay(
    mut term: TermWizTerminal,
    args: PromptInputLine,
    window: GuiWin,
    pane: MuxPane,
) -> anyhow::Result<()> {
    let name = match *args.action {
        KeyAssignment::EmitEvent(id) => id,
        _ => anyhow::bail!(
            "PromptInputLine requires action to be defined by wezterm.action_callback"
        ),
    };

    term.no_grab_mouse_in_raw_mode();
    let line = read_line_prompt(
        &mut term,
        &args.description,
        &args.prompt,
        args.initial_value.as_deref(),
        &mut PromptHost::new(),
    )?;

    promise::spawn::spawn_into_main_thread(async move {
        trampoline(name, window, pane, line);
        anyhow::Result::<()>::Ok(())
    })
    .detach();

    Ok(())
}

fn trampoline(name: String, window: GuiWin, pane: MuxPane, line: Option<String>) {
    promise::spawn::spawn(async move {
        config::with_lua_config_on_main_thread(move |lua| do_event(lua, name, window, pane, line))
            .await
    })
    .detach();
}

async fn do_event(
    lua: Option<Rc<mlua::Lua>>,
    name: String,
    window: GuiWin,
    pane: MuxPane,
    line: Option<String>,
) -> anyhow::Result<()> {
    if let Some(lua) = lua {
        let args = lua.pack_multi((window, pane, line))?;

        if let Err(err) = config::lua::emit_event(&lua, (name.clone(), args)).await {
            log::error!("while processing {} event: {:#}", name, err);
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use mux::tab::Tab;
    use std::collections::VecDeque;
    use std::sync::Arc;
    use std::time::Duration;
    use termwiz::terminal::{ScreenSize, TerminalWaker};
    use wezterm_term::TerminalSize;

    struct TestTerminal {
        input: VecDeque<InputEvent>,
    }

    impl Terminal for TestTerminal {
        fn set_raw_mode(&mut self) -> termwiz::Result<()> {
            Ok(())
        }
        fn set_cooked_mode(&mut self) -> termwiz::Result<()> {
            Ok(())
        }
        fn enter_alternate_screen(&mut self) -> termwiz::Result<()> {
            Ok(())
        }
        fn exit_alternate_screen(&mut self) -> termwiz::Result<()> {
            Ok(())
        }
        fn get_screen_size(&self) -> termwiz::Result<ScreenSize> {
            Ok(ScreenSize {
                rows: 24,
                cols: 80,
                xpixel: 0,
                ypixel: 0,
            })
        }
        fn set_screen_size(&mut self, _size: ScreenSize) -> termwiz::Result<()> {
            Ok(())
        }
        fn render(&mut self, _changes: &[Change]) -> termwiz::Result<()> {
            Ok(())
        }
        fn flush(&mut self) -> termwiz::Result<()> {
            Ok(())
        }
        fn poll_input(&mut self, _wait: Option<Duration>) -> termwiz::Result<Option<InputEvent>> {
            Ok(Some(
                self.input.pop_front().expect("prompt exhausted test input"),
            ))
        }
        fn waker(&self) -> TerminalWaker {
            unreachable!("line editor does not request a terminal waker")
        }
    }

    fn key(key: KeyCode, modifiers: Modifiers) -> InputEvent {
        InputEvent::Key(KeyEvent { key, modifiers })
    }

    fn run_prompt(
        initial: &str,
        input: Vec<InputEvent>,
        host: &mut dyn LineEditorHost,
    ) -> Option<String> {
        let mut term = TestTerminal {
            input: input.into(),
        };
        read_line_prompt(&mut term, "Rename tab", "> ", Some(initial), host).unwrap()
    }

    #[test]
    fn rename_prompt_cancels_prefilled_and_edited_input() {
        // Exercise the actual editor both before and after editing a prefill.
        let escape = key(KeyCode::Escape, Modifiers::NONE);
        for input in [
            vec![escape.clone()],
            vec![InputEvent::Paste("edited".into()), escape],
            vec![key(KeyCode::Char('C'), Modifiers::CTRL)],
            vec![key(KeyCode::Char('D'), Modifiers::CTRL)],
        ] {
            assert_eq!(
                run_prompt("original", input, &mut RenameTabHost::default()),
                None
            );
        }
    }

    #[test]
    fn rename_prompt_preserves_unicode_and_clears_a_prefill() {
        assert_eq!(
            run_prompt(
                "",
                vec![
                    InputEvent::Paste(" 專案・名前 👩‍💻 ".to_string()),
                    key(KeyCode::Enter, Modifiers::NONE),
                ],
                &mut RenameTabHost::default(),
            ),
            Some(" 專案・名前 👩‍💻 ".to_string())
        );
        assert_eq!(
            run_prompt(
                "original",
                vec![
                    key(KeyCode::Char('U'), Modifiers::CTRL),
                    key(KeyCode::Enter, Modifiers::NONE),
                ],
                &mut RenameTabHost::default(),
            ),
            Some(String::new())
        );
    }

    #[test]
    fn rename_does_not_change_generic_prompt_escape_behavior() {
        // Generic PromptInputLine deliberately ignores Escape in a nonempty
        // field. RenameTab's unconditional cancellation must not leak into it.
        assert_eq!(
            run_prompt(
                "original",
                vec![
                    key(KeyCode::Escape, Modifiers::NONE),
                    key(KeyCode::Char('!'), Modifiers::NONE),
                    key(KeyCode::Enter, Modifiers::NONE),
                ],
                &mut PromptHost::new(),
            ),
            Some("original!".to_string())
        );
        assert_eq!(
            run_prompt(
                "",
                vec![key(KeyCode::Escape, Modifiers::NONE)],
                &mut PromptHost::new(),
            ),
            None
        );
    }

    #[test]
    fn rename_prompt_rejects_pasted_controls_without_committing() {
        // All of termwiz's accept keys must keep invalid input editable.
        // Repairing it afterwards proves the prompt did not silently close.
        for accept in [
            key(KeyCode::Enter, Modifiers::NONE),
            key(KeyCode::Char('J'), Modifiers::CTRL),
            key(KeyCode::Char('M'), Modifiers::CTRL),
        ] {
            for invalid in ["two\nlines\x1b[2J", "two\u{2028}lines", "two\u{2029}lines"] {
                assert_eq!(
                    run_prompt(
                        "",
                        vec![
                            InputEvent::Paste(invalid.to_string()),
                            accept.clone(),
                            key(KeyCode::Char('U'), Modifiers::CTRL),
                            InputEvent::Paste("repaired".to_string()),
                            accept.clone(),
                        ],
                        &mut RenameTabHost::default(),
                    ),
                    Some("repaired".to_string())
                );
            }
        }
    }

    #[test]
    fn rename_prefill_displays_controls_literally_with_a_matching_cursor() {
        let host = RenameTabHost::default();
        let (elements, cursor) = host.highlight_line("專案\tA\x1b", "專案\t".len());
        match &elements[0] {
            OutputElement::Text(text) => assert_eq!(text, "專案\\tA\\u{1b}"),
            _ => panic!("expected literal title text"),
        }
        assert_eq!(cursor, 6);
        assert_eq!(
            visible_title_text("a\u{2028}b\u{2029}c"),
            "a\\u{2028}b\\u{2029}c"
        );
        assert!(!host.render_preview("two\nlines").is_empty());
        assert!(host.render_preview("專案 A").is_empty());
    }

    #[test]
    fn rename_commit_uses_the_captured_tab_identity() {
        let mux = Mux::new(None);
        let original = Arc::new(Tab::new(&TerminalSize::default()));
        let other = Arc::new(Tab::new(&TerminalSize::default()));
        mux.add_tab_no_panes(&original);
        mux.add_tab_no_panes(&other);
        original.set_title("original");
        other.set_title("other");

        commit_tab_rename(&mux, original.tab_id(), "original", "專案 A");
        assert_eq!(original.get_title(), "專案 A");
        assert_eq!(other.get_title(), "other");
        commit_tab_rename(&mux, original.tab_id(), "專案 A", "");
        assert_eq!(original.get_title(), "");
    }

    #[test]
    fn rename_commit_does_not_mutate_a_closed_tab_or_another_tab() {
        let mux = Mux::new(None);
        let closed = Arc::new(Tab::new(&TerminalSize::default()));
        closed.set_title("closed");
        mux.add_tab_no_panes(&closed);
        mux.remove_tab(closed.tab_id());

        let other = Arc::new(Tab::new(&TerminalSize::default()));
        other.set_title("other");
        mux.add_tab_no_panes(&other);
        commit_tab_rename(&mux, closed.tab_id(), "closed", "wrong");
        assert_eq!(closed.get_title(), "closed");
        assert_eq!(other.get_title(), "other");
    }

    #[test]
    fn rename_preserves_a_newer_title_and_rejects_invalid_input() {
        let mux = Mux::new(None);
        let tab = Arc::new(Tab::new(&TerminalSize::default()));
        mux.add_tab_no_panes(&tab);
        tab.set_title("newer");
        commit_tab_rename(&mux, tab.tab_id(), "old", "draft");
        assert_eq!(tab.get_title(), "newer");
        commit_tab_rename(&mux, tab.tab_id(), "newer", "bad\nname");
        assert_eq!(tab.get_title(), "newer");
    }
}
