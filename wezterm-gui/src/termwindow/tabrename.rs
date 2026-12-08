//! Direct tab-title editing, without replacing the terminal pane.
use super::box_model::*;
use super::keyevent::Key;
use super::modal::Modal;
use super::{TermWindow, TermWindowNotif, UIItemType};
use crate::customglyph::BlockKey;
use crate::tabbar::TabBarItem;
use crate::utilsprites::RenderMetrics;
use config::keyassignment::{ClipboardCopyDestination, ClipboardPasteSource, KeyAssignment};
use config::{Dimension, DimensionContext};
use mux::tab::TabId;
use mux::window::WindowId;
use mux::Mux;
use std::cell::{Cell, Ref, RefCell};
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use unicode_segmentation::UnicodeSegmentation;
use wezterm_font::LoadedFont;
use wezterm_term::{KeyCode, KeyModifiers};
use window::{
    Clipboard, CursorIcon, DeadKeyStatus, MouseEvent, MouseEventKind, MousePress, RectF, WindowOps,
};

static NEXT_EDITOR: AtomicU64 = AtomicU64::new(1);

fn valid_title(text: &str) -> bool {
    !text
        .chars()
        .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
}

fn visible_title(text: &str) -> String {
    text.chars()
        .flat_map(|c| {
            if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
                c.escape_default().collect::<Vec<_>>()
            } else {
                vec![c]
            }
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Edit {
    text: String,
    cursor: usize,
    anchor: usize,
}

#[derive(Debug)]
struct Input {
    initial: String,
    edit: Edit,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    error: bool,
    view_start: usize,
    last_typed: Option<std::time::Instant>,
}

impl Input {
    fn new(initial: String) -> Self {
        Self {
            edit: Edit {
                cursor: initial.len(),
                anchor: 0,
                text: initial.clone(),
            },
            initial,
            undo: vec![],
            redo: vec![],
            error: false,
            view_start: 0,
            last_typed: None,
        }
    }

    fn selection(&self) -> Range<usize> {
        self.edit.anchor.min(self.edit.cursor)..self.edit.anchor.max(self.edit.cursor)
    }

    fn selected_text(&self) -> &str {
        &self.edit.text[self.selection()]
    }

    fn save_undo(&mut self) {
        if self.undo.len() == 100 {
            self.undo.remove(0);
        }
        self.undo.push(self.edit.clone());
        self.redo.clear();
    }

    fn replace(&mut self, text: &str) {
        self.last_typed = None;
        self.replace_range(self.selection(), text, true);
    }

    fn type_char(&mut self, c: char) {
        let now = std::time::Instant::now();
        let grouped = self.selection().is_empty()
            && self.last_typed.map_or(false, |last| {
                now.duration_since(last) < std::time::Duration::from_secs(1)
            });
        self.replace_range(self.selection(), &c.to_string(), !grouped);
        self.last_typed = Some(now);
    }

    fn replace_range(&mut self, selection: Range<usize>, text: &str, save_undo: bool) {
        if !valid_title(text) {
            self.error = true;
            return;
        }
        if text.is_empty() && selection.is_empty() {
            return;
        }
        if save_undo {
            self.save_undo();
        }
        self.edit.text.replace_range(selection.clone(), text);
        let cursor = selection.start + text.len();
        // Insertion can join an existing combining sequence. Keep the caret at
        // a grapheme boundary rather than inside the resulting character.
        self.edit.cursor = self
            .edit
            .text
            .grapheme_indices(true)
            .map(|(idx, _)| idx)
            .chain(std::iter::once(self.edit.text.len()))
            .find(|&idx| idx >= cursor)
            .unwrap();
        self.edit.anchor = self.edit.cursor;
        self.error = false;
    }

    fn previous(&self, word: bool) -> usize {
        if word {
            self.edit
                .text
                .unicode_word_indices()
                .map(|(idx, _)| idx)
                .filter(|&idx| idx < self.edit.cursor)
                .last()
                .unwrap_or(0)
        } else {
            self.edit.text[..self.edit.cursor]
                .grapheme_indices(true)
                .next_back()
                .map(|(idx, _)| idx)
                .unwrap_or(0)
        }
    }

    fn next(&self, word: bool) -> usize {
        if word {
            self.edit
                .text
                .unicode_word_indices()
                .map(|(idx, _)| idx)
                .find(|&idx| idx > self.edit.cursor)
                .unwrap_or(self.edit.text.len())
        } else {
            self.edit.text[self.edit.cursor..]
                .graphemes(true)
                .next()
                .map(|text| self.edit.cursor + text.len())
                .unwrap_or(self.edit.cursor)
        }
    }

    fn move_to(&mut self, cursor: usize, extend: bool) {
        self.last_typed = None;
        // A mouse event can arrive before a newly edited string is painted.
        // Never trust a byte offset measured for the previous frame's text.
        let cursor = self
            .edit
            .text
            .grapheme_indices(true)
            .map(|(idx, _)| idx)
            .chain(std::iter::once(self.edit.text.len()))
            .take_while(|&idx| idx <= cursor.min(self.edit.text.len()))
            .last()
            .unwrap_or(0);
        self.edit.cursor = cursor;
        if !extend {
            self.edit.anchor = cursor;
        }
    }

    fn move_horizontal(&mut self, right: bool, extend: bool, word: bool) {
        let selected = self.selection();
        let cursor = if !extend && !selected.is_empty() {
            if right {
                selected.end
            } else {
                selected.start
            }
        } else if right {
            self.next(word)
        } else {
            self.previous(word)
        };
        self.move_to(cursor, extend);
    }

    fn delete(&mut self, right: bool, word: bool) {
        self.last_typed = None;
        let selection = if self.selection().is_empty() {
            if right {
                self.edit.cursor..self.next(word)
            } else {
                self.previous(word)..self.edit.cursor
            }
        } else {
            self.selection()
        };
        self.replace_range(selection, "", true);
    }

    fn undo(&mut self, redo: bool) {
        self.last_typed = None;
        let (source, destination) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        if let Some(edit) = source.pop() {
            destination.push(std::mem::replace(&mut self.edit, edit));
            self.error = false;
        }
    }

    fn changed_title(&self) -> Option<&str> {
        (self.edit.text != self.initial && valid_title(&self.edit.text))
            .then_some(self.edit.text.as_str())
    }

    fn select_all(&mut self) {
        self.last_typed = None;
        self.edit.anchor = 0;
        self.edit.cursor = self.edit.text.len();
    }

    fn select_word(&mut self, position: usize) {
        self.last_typed = None;
        let range = self.word_range(position);
        self.edit.anchor = range.start;
        self.edit.cursor = range.end;
    }

    fn word_range(&self, position: usize) -> Range<usize> {
        let position = position.min(self.edit.text.len().saturating_sub(1));
        if let Some((start, text)) = self
            .edit
            .text
            .split_word_bound_indices()
            .find(|(start, text)| position < start + text.len())
        {
            start..start + text.len()
        } else {
            0..0
        }
    }

    fn extend_word_selection(&mut self, base: &Range<usize>, position: usize) {
        let word = self.word_range(position);
        if word.start < base.start {
            self.edit.anchor = base.end;
            self.edit.cursor = word.start;
        } else {
            self.edit.anchor = base.start;
            self.edit.cursor = word.end.max(base.end);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Edit,
    Menu,
}

#[derive(Clone, Copy)]
enum SelectionKind {
    Character,
    Word,
    All,
}

struct SelectionDrag {
    origin: (isize, isize),
    kind: SelectionKind,
    base: Range<usize>,
}

struct MeasuredText {
    font: std::rc::Rc<LoadedFont>,
    generation: usize,
    text: String,
    positions: Vec<(usize, f32)>,
}

fn pasted_title(text: &str) -> &str {
    text.trim_end_matches(['\r', '\n'])
}

fn composition_active(status: &DeadKeyStatus) -> bool {
    matches!(status, DeadKeyStatus::Composing(text) if !text.is_empty())
}

pub struct TabRename {
    tab_id: TabId,
    session: u64,
    input: RefCell<Input>,
    mode: Cell<Mode>,
    menu_origin: Cell<Option<(f32, f32)>>,
    menu_row: Cell<usize>,
    elements: RefCell<Vec<ComputedElement>>,
    bounds: Cell<Option<RectF>>,
    caret: Cell<Option<window::Rect>>,
    hit_positions: RefCell<Vec<(usize, f32)>>,
    drag: RefCell<Option<SelectionDrag>>,
    measured: RefCell<Option<MeasuredText>>,
}

impl TabRename {
    pub fn new(term_window: &TermWindow, tab_id: TabId) -> Option<Self> {
        if term_window.tab_state(tab_id).overlay.is_some() {
            return None;
        }
        let mux = Mux::get();
        let window = mux.get_window(term_window.mux_window_id)?;
        window.get_tab_idx_for_id(tab_id)?;
        let tab = mux.get_tab(tab_id)?;
        let title = tab.get_title();
        let title = if title.is_empty() {
            tab.get_active_pane()
                .map(|pane| pane.get_title())
                .unwrap_or_default()
        } else {
            title
        };
        Some(Self {
            tab_id,
            session: NEXT_EDITOR.fetch_add(1, Ordering::Relaxed),
            input: RefCell::new(Input::new(visible_title(&title))),
            mode: Cell::new(Mode::Edit),
            menu_origin: Cell::new(None),
            menu_row: Cell::new(0),
            elements: RefCell::new(vec![]),
            bounds: Cell::new(None),
            caret: Cell::new(None),
            hit_positions: RefCell::new(vec![]),
            drag: RefCell::new(None),
            measured: RefCell::new(None),
        })
    }

    pub fn context_menu(
        term_window: &TermWindow,
        tab_id: TabId,
        position: window::Point,
    ) -> Option<Self> {
        let menu = Self::new(term_window, tab_id)?;
        menu.mode.set(Mode::Menu);
        menu.menu_origin
            .set(Some((position.x as f32, position.y as f32)));
        Some(menu)
    }

    fn target_index(&self, term_window: &TermWindow) -> Option<usize> {
        Mux::get()
            .get_window(term_window.mux_window_id)?
            .get_tab_idx_for_id(self.tab_id)
    }

    fn finish(&self, term_window: &mut TermWindow, commit: bool) {
        let title = if commit {
            self.input.borrow().changed_title().map(str::to_owned)
        } else {
            None
        };
        term_window.cancel_modal();
        commit_title_in_window(
            &Mux::get(),
            term_window.mux_window_id,
            self.tab_id,
            title.as_deref(),
        );
        term_window.update_title_post_status();
    }

    fn insert(&self, text: &str, term_window: &mut TermWindow) {
        self.drag.borrow_mut().take();
        if self.target_index(term_window).is_none() {
            self.finish(term_window, false);
            return;
        }
        if self.mode.get() == Mode::Edit {
            self.input.borrow_mut().replace(text);
            self.reconfigure(term_window);
        }
    }

    fn copy(&self, term_window: &mut TermWindow, destination: ClipboardCopyDestination, cut: bool) {
        if self.mode.get() != Mode::Edit {
            return;
        }
        let selected = self.input.borrow().selected_text().to_owned();
        if !selected.is_empty() {
            term_window.copy_to_clipboard(destination, selected);
            if cut {
                self.input.borrow_mut().replace("");
            }
        }
    }

    fn paste(&self, term_window: &TermWindow, source: ClipboardPasteSource) {
        if self.mode.get() != Mode::Edit {
            return;
        }
        let window = match term_window.window.as_ref() {
            Some(window) => window.clone(),
            None => return,
        };
        let session = self.session;
        let clipboard = match source {
            ClipboardPasteSource::Clipboard => Clipboard::Clipboard,
            ClipboardPasteSource::PrimarySelection => Clipboard::PrimarySelection,
        };
        let future = window.get_clipboard(clipboard);
        promise::spawn::spawn(async move {
            if let Ok(text) = future.await {
                window.notify(TermWindowNotif::Apply(Box::new(move |term_window| {
                    if let Some(modal) = term_window.get_modal() {
                        if let Some(editor) = modal.downcast_ref::<TabRename>() {
                            // Never paste a late clipboard response into another
                            // editor or into a terminal after this editor closes.
                            if editor.session == session {
                                editor.insert(pasted_title(&text), term_window);
                            }
                        }
                    }
                })));
            }
        })
        .detach();
    }

    fn menu_action(&self, term_window: &mut TermWindow) {
        match self.menu_row.get() {
            0 => {
                if let Some(index) = self.target_index(term_window) {
                    let editor = match Self::new(term_window, self.tab_id) {
                        Some(editor) => editor,
                        None => {
                            self.finish(term_window, false);
                            return;
                        }
                    };
                    term_window.activate_tab(index as isize).ok();
                    *self.input.borrow_mut() = editor.input.into_inner();
                    self.mode.set(Mode::Edit);
                    self.bounds.set(None);
                    self.caret.set(None);
                    self.reconfigure(term_window);
                } else {
                    self.finish(term_window, false);
                }
            }
            1 => {
                if self.target_index(term_window).is_some() {
                    if let Some(tab) = Mux::get().get_tab(self.tab_id) {
                        tab.set_title("");
                    }
                }
                self.finish(term_window, false);
            }
            _ => {
                self.finish(term_window, false);
                term_window.show_tab_navigator();
            }
        }
    }

    fn hit_index(&self, x: f32) -> usize {
        self.hit_positions
            .borrow()
            .iter()
            .min_by(|(_, a), (_, b)| (a - x).abs().total_cmp(&(b - x).abs()))
            .map(|(idx, _)| *idx)
            .unwrap_or(0)
    }

    fn hit_grapheme(&self, x: f32) -> usize {
        let positions = self.hit_positions.borrow();
        grapheme_at(&positions, x)
    }

    fn compute(&self, term_window: &mut TermWindow) -> anyhow::Result<Vec<ComputedElement>> {
        let index = match self.target_index(term_window) {
            Some(index) => index,
            None => {
                term_window.cancel_modal();
                return Ok(vec![]);
            }
        };
        let font = term_window.fonts.title_font()?;
        let metrics = RenderMetrics::with_font_metrics(&font.metrics());
        let dpi = term_window.dimensions.dpi as f32;
        let scale = dpi / 96.;
        let width = term_window.dimensions.pixel_width as f32;
        let height = term_window.dimensions.pixel_height as f32;
        let palette = term_window.palette().clone();
        let fg = term_window
            .config
            .command_palette_fg_color
            .to_linear()
            .into();
        let bg = term_window
            .config
            .command_palette_bg_color
            .to_linear()
            .into();
        // A transparent selection foreground means "keep the normal text
        // color", rather than invisible black (the terminal's default).
        let selected_fg = if palette.selection_fg.3 == 0. {
            fg
        } else {
            palette.selection_fg.to_linear().into()
        };
        let selected_bg = palette.selection_bg.to_linear().into();
        let accent = fg;
        let colors = |fg, bg| ElementColors {
            text: InheritableColor::Color(fg),
            bg: InheritableColor::Color(bg),
            border: BorderColor::default(),
        };

        let tab_bounds: Option<RectF> = term_window.ui_items.iter().find(|item| matches!(
            item.item_type, UIItemType::TabBar(TabBarItem::Tab { tab_idx, .. }) if tab_idx == index
        )).map(|item| euclid::rect(item.x as f32, item.y as f32, item.width as f32, item.height as f32));
        let narrow_tab = tab_bounds.map_or(false, |bounds| bounds.width() < 120. * scale);
        let mut anchor = tab_bounds.unwrap_or_else(|| {
            let border = term_window.get_os_border();
            euclid::rect(
                border.left.get() as f32 + 4. * scale,
                border.top.get() as f32 + 4. * scale,
                240. * scale,
                metrics.cell_size.height as f32 + 10. * scale,
            )
        });
        if let Some(close) = term_window
            .fancy_tab_bar
            .as_ref()
            .and_then(|bar| find_close_button(bar, index))
        {
            if close.border_rect.min_x() > anchor.min_x() {
                anchor.size.width =
                    (close.border_rect.min_x() - anchor.min_x() - 2. * scale).max(1.);
            }
        }
        let mut computed = vec![];
        if self.mode.get() == Mode::Menu {
            let menu_width = (220. * scale).min((width - 8. * scale).max(1.));
            let row_height = metrics.cell_size.height as f32 + 12. * scale;
            let menu_height = row_height * 3. + 2.;
            let (x, y) = self
                .menu_origin
                .get()
                .unwrap_or((anchor.min_x(), anchor.max_y()));
            let rect = euclid::rect(
                x.clamp(0., (width - menu_width).max(0.)),
                y.clamp(0., (height - menu_height).max(0.)),
                menu_width,
                menu_height,
            );
            self.bounds.set(Some(rect));
            self.caret.set(None);
            computed.push(compute_element(
                term_window,
                &metrics,
                rect,
                Element::new(&font, ElementContent::Text(String::new()))
                    .min_width(Some(Dimension::Pixels((rect.width() - 2.).max(0.))))
                    .min_height(Some(Dimension::Pixels((rect.height() - 2.).max(0.))))
                    .border(BoxDimension::new(Dimension::Pixels(1.)))
                    .colors(ElementColors {
                        border: BorderColor::new(accent),
                        ..colors(fg, bg)
                    }),
            )?);
            for (row, label) in ["Rename tab", "Use automatic title", "Tab Navigator"]
                .iter()
                .enumerate()
            {
                let rect = euclid::rect(
                    rect.min_x() + 1.,
                    rect.min_y() + 1. + row as f32 * row_height,
                    menu_width - 2.,
                    row_height,
                );
                let (text, background) = if row == self.menu_row.get() {
                    (selected_fg, selected_bg)
                } else {
                    (fg, bg)
                };
                computed.push(compute_element(
                    term_window,
                    &metrics,
                    rect,
                    Element::new(&font, ElementContent::Text(label.to_string()))
                        .min_width(Some(Dimension::Pixels(
                            (rect.width() - 20. * scale).max(0.),
                        )))
                        .padding(BoxDimension {
                            left: Dimension::Pixels(10. * scale),
                            right: Dimension::Pixels(10. * scale),
                            top: Dimension::Pixels(6. * scale),
                            bottom: Dimension::Pixels(6. * scale),
                        })
                        .colors(colors(text, background)),
                )?);
            }
            return Ok(computed);
        }

        if narrow_tab {
            // Keep a usable editor beside a narrow tab rather than painting
            // over its neighbours or reducing input to a few visible letters.
            anchor.origin.y = if term_window.config.tab_bar_at_bottom {
                anchor.min_y() - anchor.height() - 4. * scale
            } else {
                anchor.max_y() + 4. * scale
            };
            anchor.size.width = 200. * scale;
        }
        let field_width = anchor
            .width()
            .max(40. * scale)
            .min((width - 8. * scale).max(1.));
        let field_height = anchor
            .height()
            .max(metrics.cell_size.height as f32 + 8. * scale);
        let rect = euclid::rect(
            anchor.min_x().clamp(0., (width - field_width).max(0.)),
            anchor.min_y().clamp(0., (height - field_height).max(0.)),
            field_width,
            field_height,
        );
        self.bounds.set(Some(rect));
        computed.push(compute_element(
            term_window,
            &metrics,
            rect,
            Element::new(&font, ElementContent::Text(String::new()))
                .min_width(Some(Dimension::Pixels((field_width - 2.).max(0.))))
                .min_height(Some(Dimension::Pixels((field_height - 2.).max(0.))))
                .border(BoxDimension::new(Dimension::Pixels(1.)))
                .colors(ElementColors {
                    border: BorderColor::new(accent),
                    ..colors(fg, bg)
                }),
        )?);
        let inset = 5. * scale;
        let text_x = rect.min_x() + inset;
        let text_y = rect.min_y() + ((field_height - metrics.cell_size.height as f32) / 2.).max(1.);
        let available = (field_width - inset * 2. - 3.).max(1.);
        let mut input = self.input.borrow_mut();
        let composition = match &term_window.dead_key_status {
            DeadKeyStatus::Composing(text) if !text.is_empty() => Some(visible_title(text)),
            _ => None,
        };
        let mut display_text = input.edit.text.clone();
        let (cursor, selection, preedit) = if let Some(composition) = &composition {
            let selection = input.selection();
            display_text.replace_range(selection.clone(), composition);
            let end = selection.start + composition.len();
            (end, end..end, selection.start..end)
        } else {
            (input.edit.cursor, input.selection(), 0..0)
        };
        let cached = self
            .measured
            .borrow()
            .as_ref()
            .filter(|cached| {
                cached.text == display_text
                    && cached.generation == term_window.shape_generation
                    && std::rc::Rc::ptr_eq(&cached.font, &font)
            })
            .map(|cached| cached.positions.clone());
        let measured = match cached {
            Some(measured) => measured,
            None => {
                let positions = text_positions(&font, &display_text)?;
                self.measured.borrow_mut().replace(MeasuredText {
                    font: font.clone(),
                    generation: term_window.shape_generation,
                    text: display_text.clone(),
                    positions: positions.clone(),
                });
                positions
            }
        };
        let cursor_index = measured.iter().position(|(idx, _)| *idx >= cursor).unwrap();
        let mut start_index = measured
            .iter()
            .rposition(|(idx, _)| *idx <= input.view_start.min(cursor))
            .unwrap_or(0);
        while start_index < cursor_index
            && measured[cursor_index].1 - measured[start_index].1 > available
        {
            start_index += 1;
        }
        let start = measured[start_index].0;
        input.view_start = start;
        let end_index = (start_index..measured.len())
            .take_while(|&idx| measured[idx].1 - measured[start_index].1 <= available)
            .last()
            .unwrap_or(start_index);
        let end = measured[end_index].0;
        let mut x = text_x;
        let mut boundaries = vec![
            start,
            selection.start.clamp(start, end),
            selection.end.clamp(start, end),
            preedit.start.clamp(start, end),
            preedit.end.clamp(start, end),
            end,
        ];
        boundaries.sort_unstable();
        boundaries.dedup();
        for pair in boundaries.windows(2) {
            let range = pair[0]..pair[1];
            if range.is_empty() {
                continue;
            }
            let text = &display_text[range.clone()];
            let selected = range.start >= selection.start
                && range.end <= selection.end
                && !selection.is_empty();
            let (text_color, background) = if selected {
                (selected_fg, selected_bg)
            } else {
                (fg, bg)
            };
            let preediting =
                !preedit.is_empty() && range.start >= preedit.start && range.end <= preedit.end;
            let span = compute_element(
                term_window,
                &metrics,
                euclid::rect(
                    x,
                    text_y,
                    (rect.max_x() - inset - x).max(1.),
                    metrics.cell_size.height as f32,
                ),
                Element::new(&font, ElementContent::Text(text.to_string()))
                    .border(BoxDimension {
                        bottom: Dimension::Pixels(if preediting { 1. } else { 0. }),
                        ..BoxDimension::default()
                    })
                    .colors(ElementColors {
                        border: BorderColor::new(accent),
                        ..colors(text_color, background)
                    }),
            )?;
            x += span.bounds.width();
            computed.push(span);
        }
        let caret_x = text_x + (measured[cursor_index].1 - measured[start_index].1).min(available);
        let caret = euclid::rect(
            caret_x as isize,
            text_y as isize,
            1,
            metrics.cell_size.height,
        );
        self.caret.set(Some(caret));
        if let Some(window) = &term_window.window {
            window.set_text_cursor_position(caret);
        }
        computed.push(compute_element(
            term_window,
            &metrics,
            euclid::rect(caret_x, text_y, 1., metrics.cell_size.height as f32),
            Element::new(&font, ElementContent::Text(String::new()))
                .min_width(Some(Dimension::Pixels(1.)))
                .min_height(Some(Dimension::Pixels(metrics.cell_size.height as f32)))
                .colors(colors(fg, fg)),
        )?);
        let positions = measured[start_index..=end_index]
            .iter()
            .map(|(idx, width)| (*idx, text_x + width - measured[start_index].1))
            .collect();
        *self.hit_positions.borrow_mut() = positions;
        if input.error {
            let error_y = if rect.max_y() + metrics.cell_size.height as f32 + 8. * scale <= height {
                rect.max_y() + 2.
            } else {
                (rect.min_y() - metrics.cell_size.height as f32 - 8. * scale).max(0.)
            };
            computed.push(compute_element(
                term_window,
                &metrics,
                euclid::rect(
                    rect.min_x(),
                    error_y,
                    (width - rect.min_x()).max(1.),
                    metrics.cell_size.height as f32 + 8. * scale,
                ),
                Element::new(
                    &font,
                    ElementContent::Text(
                        "Use a single line without control characters.".to_string(),
                    ),
                )
                .padding(BoxDimension::new(Dimension::Pixels(4. * scale)))
                .colors(colors(fg, bg)),
            )?);
        }
        Ok(computed)
    }
}

fn find_close_button(element: &ComputedElement, tab_idx: usize) -> Option<&ComputedElement> {
    if element.item_type == Some(UIItemType::CloseTab(tab_idx)) {
        return Some(element);
    }
    if let ComputedElementContent::Children(children) = &element.content {
        return children
            .iter()
            .find_map(|child| find_close_button(child, tab_idx));
    }
    None
}

fn text_positions(font: &LoadedFont, text: &str) -> anyhow::Result<Vec<(usize, f32)>> {
    let shaped = font.shape(
        text,
        || {},
        BlockKey::filter_out_synthetic,
        None,
        wezterm_bidi::Direction::LeftToRight,
        None,
        None,
    )?;
    let mut clusters = std::collections::BTreeMap::<usize, f32>::new();
    for glyph in shaped {
        *clusters.entry(glyph.cluster as usize).or_default() += glyph.x_advance.get() as f32;
    }
    Ok(cluster_positions(
        text,
        &clusters.into_iter().collect::<Vec<_>>(),
    ))
}

fn cluster_positions(text: &str, clusters: &[(usize, f32)]) -> Vec<(usize, f32)> {
    let boundaries = text
        .grapheme_indices(true)
        .map(|(index, _)| index)
        .chain(std::iter::once(text.len()))
        .collect::<Vec<_>>();
    let mut advances = vec![0.; boundaries.len().saturating_sub(1)];
    for (idx, &(start, advance)) in clusters.iter().enumerate() {
        if advances.is_empty() {
            break;
        }
        let end = clusters
            .get(idx + 1)
            .map(|(start, _)| *start)
            .unwrap_or(text.len());
        let first = boundaries
            .partition_point(|&boundary| boundary <= start)
            .saturating_sub(1)
            .min(advances.len() - 1);
        let last = boundaries
            .partition_point(|&boundary| boundary < end)
            .max(first + 1)
            .min(advances.len());
        let part = advance / (last - first) as f32;
        for value in &mut advances[first..last] {
            *value += part;
        }
    }
    let mut width = 0.;
    let mut positions = vec![(0, 0.)];
    for (index, advance) in boundaries.into_iter().skip(1).zip(advances) {
        width += advance;
        positions.push((index, width));
    }
    positions
}

fn compute_element(
    term_window: &mut TermWindow,
    metrics: &RenderMetrics,
    bounds: RectF,
    element: Element,
) -> anyhow::Result<ComputedElement> {
    term_window.compute_element(
        &LayoutContext {
            width: DimensionContext {
                dpi: term_window.dimensions.dpi as f32,
                pixel_max: term_window.dimensions.pixel_width as f32,
                pixel_cell: metrics.cell_size.width as f32,
            },
            height: DimensionContext {
                dpi: term_window.dimensions.dpi as f32,
                pixel_max: term_window.dimensions.pixel_height as f32,
                pixel_cell: metrics.cell_size.height as f32,
            },
            bounds,
            metrics,
            gl_state: term_window.render_state.as_ref().unwrap(),
            zindex: 100,
        },
        &element,
    )
}

impl Modal for TabRename {
    fn captures_keyboard(&self) -> bool {
        true
    }

    fn focus_lost(&self, term_window: &mut TermWindow) {
        if self.mode.get() == Mode::Edit && composition_active(&term_window.dead_key_status) {
            return;
        }
        self.finish(term_window, self.mode.get() == Mode::Edit);
    }
    fn perform_assignment(&self, assignment: &KeyAssignment, term_window: &mut TermWindow) -> bool {
        match assignment {
            KeyAssignment::RenameTab => true,
            KeyAssignment::SendString(text) => {
                self.insert(text, term_window);
                true
            }
            KeyAssignment::SendKey(key) => {
                match term_window.win_key_code_to_modal_key_code(
                    &key.key.resolve(term_window.config.key_map_preference),
                ) {
                    Key::Code(code) => {
                        self.key_down(code, key.mods, term_window).ok();
                    }
                    Key::Composed(text) => self.insert(&text, term_window),
                    Key::None => {}
                }
                true
            }
            KeyAssignment::CopyTo(destination) => {
                self.copy(term_window, *destination, false);
                true
            }
            KeyAssignment::PasteFrom(source) => {
                self.paste(term_window, *source);
                true
            }
            _ => false,
        }
    }

    fn mouse_event(
        &self,
        event: &MouseEvent,
        term_window: &mut TermWindow,
    ) -> anyhow::Result<bool> {
        let rect = match self.bounds.get() {
            Some(rect) => rect,
            None => {
                if matches!(event.kind, MouseEventKind::Press(_)) {
                    self.finish(term_window, self.mode.get() == Mode::Edit);
                    return Ok(false);
                }
                return Ok(true);
            }
        };
        let inside = event.coords.x as f32 >= rect.min_x()
            && (event.coords.x as f32) < rect.max_x()
            && event.coords.y as f32 >= rect.min_y()
            && (event.coords.y as f32) < rect.max_y();
        if self.mode.get() == Mode::Menu {
            if inside {
                let row_height = (rect.height() - 2.) / 3.;
                let row = (((event.coords.y as f32 - rect.min_y() - 1.) / row_height).max(0.)
                    as usize)
                    .min(2);
                self.menu_row.set(row);
                if event.kind == MouseEventKind::Press(MousePress::Left) {
                    self.menu_action(term_window);
                }
            } else if matches!(event.kind, MouseEventKind::Press(_)) {
                self.finish(term_window, false);
                return Ok(false);
            }
        } else {
            // The OS owns an in-progress IME composition. Do not turn its
            // preview offsets into byte positions in the committed text.
            // Keep its destination alive until it finishes; dismissing here
            // could deliver the pending IME result to the terminal instead.
            if composition_active(&term_window.dead_key_status) {
                return Ok(true);
            }
            let dragging = self.drag.borrow().is_some();
            if !inside
                && !dragging
                && matches!(
                    event.kind,
                    MouseEventKind::Move
                        | MouseEventKind::VertWheel(_)
                        | MouseEventKind::HorzWheel(_)
                )
            {
                return Ok(false);
            }
            match event.kind {
                MouseEventKind::Press(MousePress::Left) if inside => {
                    let streak = term_window
                        .last_mouse_click
                        .as_ref()
                        .map(|click| click.streak)
                        .unwrap_or(1);
                    let index = if streak == 2 {
                        self.hit_grapheme(event.coords.x as f32)
                    } else {
                        self.hit_index(event.coords.x as f32)
                    };
                    let mut input = self.input.borrow_mut();
                    let kind = match streak {
                        2 => {
                            input.select_word(index);
                            SelectionKind::Word
                        }
                        3 => {
                            input.select_all();
                            SelectionKind::All
                        }
                        _ => {
                            input
                                .move_to(index, event.modifiers.contains(window::Modifiers::SHIFT));
                            SelectionKind::Character
                        }
                    };
                    *self.drag.borrow_mut() = Some(SelectionDrag {
                        origin: (event.coords.x, event.coords.y),
                        kind,
                        base: input.selection(),
                    });
                }
                MouseEventKind::Move if dragging => {
                    if !event.mouse_buttons.contains(window::MouseButtons::LEFT) {
                        self.drag.borrow_mut().take();
                        return Ok(true);
                    }
                    let drag = self.drag.borrow();
                    let drag = drag.as_ref().unwrap();
                    if (event.coords.x - drag.origin.0).abs() < 3
                        && (event.coords.y - drag.origin.1).abs() < 3
                    {
                        return Ok(true);
                    }
                    let index = self.hit_index(event.coords.x as f32);
                    let mut input = self.input.borrow_mut();
                    match drag.kind {
                        SelectionKind::All => input.select_all(),
                        SelectionKind::Word => input.extend_word_selection(
                            &drag.base,
                            self.hit_grapheme(event.coords.x as f32),
                        ),
                        SelectionKind::Character => {
                            if event.coords.x as f32 >= rect.max_x() - 4. {
                                input.move_horizontal(true, true, false);
                            } else if (event.coords.x as f32) < rect.min_x() + 4. {
                                input.move_horizontal(false, true, false);
                            } else {
                                input.move_to(index, true);
                            }
                        }
                    }
                }
                MouseEventKind::Release(MousePress::Left) => {
                    self.drag.borrow_mut().take();
                }
                MouseEventKind::Press(_) if !inside => {
                    self.finish(term_window, true);
                    return Ok(false);
                }
                _ => {}
            }
        }
        if let Some(window) = &term_window.window {
            window.set_cursor(Some(if inside && self.mode.get() == Mode::Edit {
                CursorIcon::Text
            } else {
                CursorIcon::Default
            }));
            window.invalidate();
        }
        Ok(true)
    }

    fn key_down(
        &self,
        key: KeyCode,
        mods: KeyModifiers,
        term_window: &mut TermWindow,
    ) -> anyhow::Result<bool> {
        if !key.is_modifier() {
            self.drag.borrow_mut().take();
        }
        if self.target_index(term_window).is_none() {
            self.finish(term_window, false);
            return Ok(true);
        }
        // Let the OS finish or cancel composition before a subsequent Enter
        // or Escape dismisses the field that must receive its result.
        if self.mode.get() == Mode::Edit
            && composition_active(&term_window.dead_key_status)
            && matches!(key, KeyCode::Enter | KeyCode::Escape)
        {
            return Ok(true);
        }
        if key == KeyCode::Escape {
            self.finish(term_window, false);
            return Ok(true);
        }
        if self.mode.get() == Mode::Menu {
            match key {
                KeyCode::UpArrow => self.menu_row.set((self.menu_row.get() + 2) % 3),
                KeyCode::DownArrow => self.menu_row.set((self.menu_row.get() + 1) % 3),
                KeyCode::Enter => self.menu_action(term_window),
                _ => {}
            }
            self.reconfigure(term_window);
            return Ok(true);
        }
        if key == KeyCode::Enter {
            self.finish(term_window, true);
            return Ok(true);
        }
        let shift = mods.contains(KeyModifiers::SHIFT);
        let altgr = mods.contains(KeyModifiers::CTRL | KeyModifiers::ALT);
        let control =
            (mods.contains(KeyModifiers::CTRL) && !altgr) || mods.contains(KeyModifiers::SUPER);
        let word = control || (cfg!(target_os = "macos") && mods.contains(KeyModifiers::ALT));
        match key {
            KeyCode::Char(c) if control => match c.to_ascii_lowercase() {
                'a' => {
                    self.input.borrow_mut().select_all();
                }
                'c' => self.copy(term_window, ClipboardCopyDestination::Clipboard, false),
                'x' => self.copy(term_window, ClipboardCopyDestination::Clipboard, true),
                'v' => self.paste(term_window, ClipboardPasteSource::Clipboard),
                'z' => self.input.borrow_mut().undo(shift),
                'y' => self.input.borrow_mut().undo(true),
                'u' => {
                    let mut input = self.input.borrow_mut();
                    input.select_all();
                    input.replace("");
                }
                _ => {}
            },
            KeyCode::Char(c)
                if altgr
                    || !mods.intersects(KeyModifiers::ALT | KeyModifiers::SUPER)
                    || (cfg!(target_os = "macos")
                        && !c.is_ascii()
                        && !mods.intersects(KeyModifiers::CTRL | KeyModifiers::SUPER)) =>
            {
                self.input.borrow_mut().type_char(c)
            }
            KeyCode::Insert if control => {
                self.copy(term_window, ClipboardCopyDestination::Clipboard, false)
            }
            KeyCode::Insert if shift => self.paste(term_window, ClipboardPasteSource::Clipboard),
            KeyCode::Delete if shift && !control => {
                self.copy(term_window, ClipboardCopyDestination::Clipboard, true)
            }
            KeyCode::LeftArrow
                if cfg!(target_os = "macos") && mods.contains(KeyModifiers::SUPER) =>
            {
                self.input.borrow_mut().move_to(0, shift)
            }
            KeyCode::RightArrow
                if cfg!(target_os = "macos") && mods.contains(KeyModifiers::SUPER) =>
            {
                let mut input = self.input.borrow_mut();
                let end = input.edit.text.len();
                input.move_to(end, shift);
            }
            KeyCode::LeftArrow => self.input.borrow_mut().move_horizontal(false, shift, word),
            KeyCode::RightArrow => self.input.borrow_mut().move_horizontal(true, shift, word),
            KeyCode::Home => self.input.borrow_mut().move_to(0, shift),
            KeyCode::End => {
                let mut input = self.input.borrow_mut();
                let end = input.edit.text.len();
                input.move_to(end, shift);
            }
            KeyCode::Backspace => self.input.borrow_mut().delete(false, word),
            KeyCode::Delete => self.input.borrow_mut().delete(true, word),
            _ => {}
        }
        self.reconfigure(term_window);
        Ok(true)
    }

    fn text_input(&self, text: &str, term_window: &mut TermWindow) -> anyhow::Result<()> {
        self.insert(text, term_window);
        Ok(())
    }

    fn text_cursor_rect(&self) -> Option<window::Rect> {
        self.caret.get()
    }

    fn computed_element(
        &self,
        term_window: &mut TermWindow,
    ) -> anyhow::Result<Ref<'_, [ComputedElement]>> {
        *self.elements.borrow_mut() = self.compute(term_window)?;
        Ok(Ref::map(self.elements.borrow(), |elements| {
            elements.as_slice()
        }))
    }

    fn reconfigure(&self, term_window: &mut TermWindow) {
        self.measured.borrow_mut().take();
        if let Some(window) = &term_window.window {
            window.invalidate();
        }
    }
}

fn commit_title_in_window(mux: &Mux, window_id: WindowId, tab_id: TabId, title: Option<&str>) {
    if !mux
        .get_window(window_id)
        .map_or(false, |window| window.get_tab_idx_for_id(tab_id).is_some())
    {
        return;
    }
    commit_title(mux, tab_id, title);
}

fn commit_title(mux: &Mux, tab_id: TabId, title: Option<&str>) {
    if let Some(title) = title.filter(|title| valid_title(title)) {
        if let Some(tab) = mux.get_tab(tab_id) {
            tab.set_title(title);
        }
    }
}

fn grapheme_at(positions: &[(usize, f32)], x: f32) -> usize {
    positions
        .iter()
        .take(positions.len().saturating_sub(1))
        .rev()
        .find(|(_, position)| *position <= x)
        .or_else(|| positions.first())
        .map(|(index, _)| *index)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mux::tab::Tab;
    use std::sync::Arc;
    use wezterm_term::TerminalSize;

    #[test]
    fn rename_typing_replaces_the_selected_name() {
        let mut input = Input::new("Old project".into());
        assert_eq!(input.selected_text(), "Old project");
        input.replace("專案 👩‍💻");
        assert_eq!(input.edit.text, "專案 👩‍💻");
        assert!(input.selection().is_empty());
    }

    #[test]
    fn rename_unchanged_seed_does_not_freeze_automatic_titles() {
        let mut input = Input::new("Dynamic shell title".into());
        assert_eq!(input.changed_title(), None);
        input.replace("Different");
        input.undo(false);
        assert_eq!(input.changed_title(), None);
        input.replace("");
        assert_eq!(input.changed_title(), Some(""));
    }

    #[test]
    fn rename_navigation_and_delete_keep_graphemes_whole() {
        let mut input = Input::new("Ae\u{301}👩‍💻國".into());
        input.move_to(input.edit.text.len(), false);
        input.delete(false, false);
        assert_eq!(input.edit.text, "Ae\u{301}👩‍💻");
        input.delete(false, false);
        assert_eq!(input.edit.text, "Ae\u{301}");
        input.move_horizontal(false, true, false);
        assert_eq!(input.selected_text(), "e\u{301}");
        input.replace("日");
        assert_eq!(input.edit.text, "A日");
    }

    #[test]
    fn rename_insertion_can_join_a_combining_sequence() {
        let mut input = Input::new("\u{301}B".into());
        input.move_to(0, false);
        input.replace("e");
        assert_eq!(input.edit.text, "e\u{301}B");
        assert_eq!(input.edit.cursor, "e\u{301}".len());
        input.delete(false, false);
        assert_eq!(input.edit.text, "B");
    }

    #[test]
    fn rename_undo_restores_the_pre_delete_caret_and_redo() {
        let mut input = Input::new("abc日".into());
        input.move_to(input.edit.text.len(), false);
        let before = input.edit.clone();
        input.delete(false, false);
        input.undo(false);
        assert_eq!(input.edit, before);
        input.undo(true);
        assert_eq!(input.edit.text, "abc");
        input.replace("本");
        input.undo(true);
        assert_eq!(input.edit.text, "abc本");
    }

    #[test]
    fn rename_undo_groups_continuous_typing_but_not_a_new_edit() {
        let mut input = Input::new("Old name".into());
        for c in "New name".chars() {
            input.type_char(c);
        }
        input.undo(false);
        assert_eq!(input.edit.text, "Old name");
        assert_eq!(input.selected_text(), "Old name");
        input.undo(true);
        assert_eq!(input.edit.text, "New name");
        input.move_to(0, false);
        input.type_char('A');
        input.undo(false);
        assert_eq!(input.edit.text, "New name");
    }

    #[test]
    fn rename_mouse_word_selection_can_be_replaced_or_cut() {
        let mut input = Input::new("First second name".into());
        input.select_word(8);
        assert_eq!(input.selected_text(), "second");
        input.replace("renamed");
        assert_eq!(input.edit.text, "First renamed name");
        input.select_all();
        input.replace("");
        assert_eq!(input.changed_title(), Some(""));
    }

    #[test]
    fn rename_word_drag_does_not_shrink_the_original_word() {
        let mut input = Input::new("First second last".into());
        input.select_word(8);
        let base = input.selection();
        input.extend_word_selection(&base, 7);
        assert_eq!(input.selected_text(), "second");
        input.extend_word_selection(&base, 15);
        assert_eq!(input.selected_text(), "second last");
        input.extend_word_selection(&base, 2);
        assert_eq!(input.selected_text(), "First second");
    }

    #[test]
    fn rename_double_click_hits_the_glyph_instead_of_the_next_space() {
        let positions = (0..=12).map(|i| (i, i as f32 * 10.)).collect::<Vec<_>>();
        let mut input = Input::new("First second".into());
        input.select_word(grapheme_at(&positions, 48.));
        assert_eq!(input.selected_text(), "First");
        input.select_word(grapheme_at(&positions, 200.));
        assert_eq!(input.selected_text(), "second");
    }

    #[test]
    fn rename_caret_uses_shaped_cluster_advances_including_ligatures() {
        assert_eq!(
            cluster_positions("fiX", &[(0, 12.), (2, 10.)]),
            vec![(0, 0.), (1, 6.), (2, 12.), (3, 22.)]
        );
        let emoji = "👩‍💻";
        let positions = cluster_positions(emoji, &[(0, 10.), (4, 0.), (7, 12.)]);
        assert_eq!(positions, vec![(0, 0.), (emoji.len(), 22.)]);
        assert_eq!(cluster_positions("", &[]), vec![(0, 0.)]);
    }

    #[test]
    fn rename_clipboard_accepts_a_copied_line_ending_but_not_multiple_lines() {
        let mut input = Input::new("Original".into());
        input.replace(pasted_title("Project\r\n"));
        assert_eq!(input.edit.text, "Project");
        input.select_all();
        input.replace(pasted_title("two\nlines\n"));
        assert_eq!(input.selected_text(), "Project");
        assert!(input.error);
    }

    #[test]
    fn rename_stale_mouse_offsets_cannot_split_or_exceed_the_new_text() {
        let mut input = Input::new("A much longer previous frame".into());
        input.replace("國日");
        input.move_to(100, false);
        input.type_char('本');
        assert_eq!(input.edit.text, "國日本");
        input.move_to(1, false);
        input.type_char('A');
        assert_eq!(input.edit.text, "A國日本");
    }

    #[test]
    fn rename_selection_collapses_without_deleting_text() {
        let mut input = Input::new("Name".into());
        input.move_horizontal(false, false, false);
        assert_eq!(input.edit.cursor, 0);
        assert!(input.selection().is_empty());
        input.move_horizontal(true, true, false);
        assert_eq!(input.selected_text(), "N");
        input.move_horizontal(true, false, false);
        assert_eq!(input.edit.cursor, 1);
    }

    #[test]
    fn rename_word_navigation_supports_unicode() {
        let mut input = Input::new("alpha 日本語 beta".into());
        input.move_to(input.edit.text.len(), false);
        input.move_horizontal(false, false, true);
        assert_eq!(&input.edit.text[input.edit.cursor..], "beta");
        input.delete(false, true);
        assert_eq!(input.edit.text, "alpha 日本beta");
        // Unicode word boundaries, rather than byte stepping, keep every edit
        // on a complete character even for scripts without separating spaces.
        assert!(input.edit.text.is_char_boundary(input.edit.cursor));
    }

    #[test]
    fn rename_ctrl_right_moves_to_the_next_word_start() {
        let mut input = Input::new("first second last".into());
        input.move_to(0, false);
        input.move_horizontal(true, false, true);
        assert_eq!(input.edit.cursor, 6);
        input.delete(true, true);
        assert_eq!(input.edit.text, "first last");
    }

    #[test]
    fn rename_rejects_controls_without_losing_the_selection() {
        for bad in [
            "line\nbreak",
            "\x1b[31m",
            "\r",
            "\0",
            "\u{2028}",
            "\u{2029}",
        ] {
            let mut input = Input::new("Keep me".into());
            let before = input.edit.clone();
            input.replace(bad);
            assert_eq!(input.edit, before);
            assert!(input.error);
            input.replace("Good");
            assert_eq!(input.edit.text, "Good");
            assert!(!input.error);
        }
    }

    #[test]
    fn rename_preserves_spaces_and_escapes_unsafe_prefills() {
        let mut input = Input::new(visible_title("prefix\x1b[31m\n"));
        assert_eq!(input.selected_text(), "prefix\\u{1b}[31m\\n");
        assert_eq!(input.changed_title(), None);
        input.replace("  專案　A  ");
        assert_eq!(input.changed_title(), Some("  專案　A  "));
    }

    #[test]
    fn rename_commit_uses_the_captured_identity_and_can_clear() {
        let mux = Mux::new(None);
        let original = Arc::new(Tab::new(&TerminalSize::default()));
        let other = Arc::new(Tab::new(&TerminalSize::default()));
        mux.add_tab_no_panes(&original);
        mux.add_tab_no_panes(&other);
        original.set_title("original");
        other.set_title("other");
        commit_title(&mux, original.tab_id(), Some("專案 A"));
        assert_eq!(original.get_title(), "專案 A");
        assert_eq!(other.get_title(), "other");
        commit_title(&mux, original.tab_id(), None);
        assert_eq!(original.get_title(), "專案 A");
        commit_title(&mux, original.tab_id(), Some(""));
        assert_eq!(original.get_title(), "");
    }

    #[test]
    fn rename_commit_never_substitutes_another_or_closed_tab() {
        let mux = Mux::new(None);
        let closed = Arc::new(Tab::new(&TerminalSize::default()));
        closed.set_title("closed");
        mux.add_tab_no_panes(&closed);
        mux.remove_tab(closed.tab_id());
        let other = Arc::new(Tab::new(&TerminalSize::default()));
        other.set_title("other");
        mux.add_tab_no_panes(&other);
        commit_title(&mux, closed.tab_id(), Some("wrong"));
        assert_eq!(closed.get_title(), "closed");
        assert_eq!(other.get_title(), "other");
        commit_title(&mux, other.tab_id(), Some("bad\nname"));
        assert_eq!(other.get_title(), "other");
    }

    #[test]
    fn rename_commit_requires_the_originating_window() {
        // A captured tab may remain in the mux after its original window is
        // gone. Existence of the tab alone must not authorize a title write.
        let mux = Mux::new(None);
        let tab = Arc::new(Tab::new(&TerminalSize::default()));
        tab.set_title("original");
        mux.add_tab_no_panes(&tab);
        commit_title_in_window(&mux, 0, tab.tab_id(), Some("wrong window"));
        assert_eq!(tab.get_title(), "original");
    }
}
