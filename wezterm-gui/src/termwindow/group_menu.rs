use crate::termwindow::box_model::*;
use crate::termwindow::context_menu::clamp_menu_position;
use crate::termwindow::modal::Modal;
use crate::termwindow::render::corners::{
    BOTTOM_LEFT_ROUNDED_CORNER, BOTTOM_RIGHT_ROUNDED_CORNER, TOP_LEFT_ROUNDED_CORNER,
    TOP_RIGHT_ROUNDED_CORNER,
};
use crate::termwindow::{DimensionContext, TermWindow};
use crate::utilsprites::RenderMetrics;
use ::window::{CursorIcon, MouseEvent, MouseEventKind as WMEK, MousePress, RectF, WindowOps};
use config::keyassignment::{BroadcastMode, KeyAssignment};
use config::Dimension;
use mux::pane::PaneId;
use mux::Mux;
use std::cell::{Ref, RefCell};
use wezterm_term::{KeyCode, KeyModifiers};
use window::color::LinearRgba;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuIndicator {
    None,
    Check(bool),
    Radio(bool),
}

#[derive(Clone, Debug, PartialEq)]
pub enum GroupMenuEntry {
    Action {
        label: String,
        indicator: MenuIndicator,
        action: KeyAssignment,
    },
    Separator,
}

impl GroupMenuEntry {
    pub fn display_label(&self) -> String {
        match self {
            GroupMenuEntry::Separator => String::new(),
            GroupMenuEntry::Action {
                label, indicator, ..
            } => match indicator {
                MenuIndicator::None => format!("    {label}"),
                MenuIndicator::Check(true) => format!("[x] {label}"),
                MenuIndicator::Check(false) => format!("[ ] {label}"),
                MenuIndicator::Radio(true) => format!("(o) {label}"),
                MenuIndicator::Radio(false) => format!("( ) {label}"),
            },
        }
    }

    pub fn is_selectable(&self) -> bool {
        matches!(self, GroupMenuEntry::Action { .. })
    }
}

pub fn build_group_menu_entries(
    pane_group: Option<&str>,
    groups: &[String],
    broadcast_mode: BroadcastMode,
    split_to_group: bool,
    autoclean_groups: bool,
    multiple_tabs: bool,
) -> Vec<GroupMenuEntry> {
    let mut entries = Vec::new();

    entries.push(GroupMenuEntry::Action {
        label: "New group...".to_string(),
        indicator: MenuIndicator::None,
        action: KeyAssignment::PromptNewGroup,
    });
    entries.push(GroupMenuEntry::Action {
        label: "None".to_string(),
        indicator: MenuIndicator::Radio(pane_group.is_none()),
        action: KeyAssignment::SetPaneGroup(None),
    });
    for g in groups {
        entries.push(GroupMenuEntry::Action {
            label: g.clone(),
            indicator: MenuIndicator::Radio(pane_group == Some(g.as_str())),
            action: KeyAssignment::SetPaneGroup(Some(g.clone())),
        });
    }

    entries.push(GroupMenuEntry::Separator);

    entries.push(GroupMenuEntry::Action {
        label: "Split to this group".to_string(),
        indicator: MenuIndicator::Check(split_to_group),
        action: KeyAssignment::ToggleSplitToGroup,
    });
    entries.push(GroupMenuEntry::Action {
        label: "Autoclean groups".to_string(),
        indicator: MenuIndicator::Check(autoclean_groups),
        action: KeyAssignment::ToggleAutocleanGroups,
    });

    entries.push(GroupMenuEntry::Separator);

    entries.push(GroupMenuEntry::Action {
        label: "Group all".to_string(),
        indicator: MenuIndicator::None,
        action: KeyAssignment::GroupAll,
    });
    entries.push(GroupMenuEntry::Action {
        label: "Ungroup all".to_string(),
        indicator: MenuIndicator::None,
        action: KeyAssignment::UngroupAll,
    });
    if multiple_tabs {
        entries.push(GroupMenuEntry::Action {
            label: "Group all in tab".to_string(),
            indicator: MenuIndicator::None,
            action: KeyAssignment::GroupTab,
        });
        entries.push(GroupMenuEntry::Action {
            label: "Ungroup all in tab".to_string(),
            indicator: MenuIndicator::None,
            action: KeyAssignment::UngroupTab,
        });
    }
    if let Some(g) = pane_group {
        entries.push(GroupMenuEntry::Action {
            label: format!("Remove group {g}"),
            indicator: MenuIndicator::None,
            action: KeyAssignment::RemoveGroup(Some(g.to_string())),
        });
        entries.push(GroupMenuEntry::Action {
            label: format!("Close group {g}"),
            indicator: MenuIndicator::None,
            action: KeyAssignment::CloseGroup {
                group: Some(g.to_string()),
                confirm: false,
            },
        });
    }
    if !groups.is_empty() {
        entries.push(GroupMenuEntry::Action {
            label: "Remove all groups".to_string(),
            indicator: MenuIndicator::None,
            action: KeyAssignment::RemoveAllGroups,
        });
    }

    entries.push(GroupMenuEntry::Separator);

    entries.push(GroupMenuEntry::Action {
        label: "Broadcast off".to_string(),
        indicator: MenuIndicator::Radio(broadcast_mode == BroadcastMode::Off),
        action: KeyAssignment::SetBroadcastMode(BroadcastMode::Off),
    });
    entries.push(GroupMenuEntry::Action {
        label: "Broadcast group".to_string(),
        indicator: MenuIndicator::Radio(broadcast_mode == BroadcastMode::Group),
        action: KeyAssignment::SetBroadcastMode(BroadcastMode::Group),
    });
    entries.push(GroupMenuEntry::Action {
        label: "Broadcast all".to_string(),
        indicator: MenuIndicator::Radio(broadcast_mode == BroadcastMode::All),
        action: KeyAssignment::SetBroadcastMode(BroadcastMode::All),
    });

    entries.push(GroupMenuEntry::Separator);

    entries.push(GroupMenuEntry::Action {
        label: "Insert terminal number".to_string(),
        indicator: MenuIndicator::None,
        action: KeyAssignment::InsertTerminalNumber,
    });
    entries.push(GroupMenuEntry::Action {
        label: "Insert padded terminal number".to_string(),
        indicator: MenuIndicator::None,
        action: KeyAssignment::InsertPaddedTerminalNumber,
    });

    entries
}

pub(crate) fn next_selectable_row(
    current: Option<usize>,
    entries: &[GroupMenuEntry],
    move_down: bool,
) -> Option<usize> {
    if entries.is_empty() {
        return None;
    }
    match (current, move_down) {
        (None, true) => entries.iter().position(|e| e.is_selectable()),
        (None, false) => entries.iter().rposition(|e| e.is_selectable()),
        (Some(idx), true) => (idx + 1..entries.len())
            .find(|&i| entries[i].is_selectable())
            .or(Some(idx)),
        (Some(idx), false) => (0..idx)
            .rev()
            .find(|&i| entries[i].is_selectable())
            .or(Some(idx)),
    }
}

pub struct GroupMenu {
    pane_id: PaneId,
    anchor: (f32, f32),
    entries: Vec<GroupMenuEntry>,
    selected_row: RefCell<Option<usize>>,
    element: RefCell<Option<Vec<ComputedElement>>>,
}

impl GroupMenu {
    pub fn new(
        term_window: &mut TermWindow,
        pane_id: PaneId,
        explicit_anchor: Option<(f32, f32)>,
    ) -> Self {
        let anchor = explicit_anchor
            .or_else(|| {
                term_window
                    .current_mouse_event
                    .as_ref()
                    .map(|ev| (ev.coords.x as f32, ev.coords.y as f32))
            })
            .or_else(|| {
                let bar_h = term_window.pane_title_bar_pixel_height().max(4.0);
                term_window
                    .get_panes_to_render()
                    .into_iter()
                    .find(|p| p.pane.pane_id() == pane_id)
                    .map(|pos| {
                        let r = term_window.pane_pixel_rect(&pos);
                        (r.min_x() + 4.0, r.min_y() + bar_h)
                    })
            })
            .unwrap_or_else(|| {
                (
                    term_window.dimensions.pixel_width as f32 / 2.0,
                    term_window.dimensions.pixel_height as f32 / 2.0,
                )
            });

        let mux = Mux::get();
        let pane_group = mux.pane_group(pane_id);
        let groups = mux.list_groups();
        let broadcast_mode = mux.broadcast_mode();
        let split_to_group = mux.split_to_group();
        let autoclean_groups = mux.autoclean_groups();
        let multiple_tabs = mux
            .get_window(term_window.mux_window_id)
            .map(|w| w.iter_tabs().count() > 1)
            .unwrap_or(false);

        let entries = build_group_menu_entries(
            pane_group.as_deref(),
            &groups,
            broadcast_mode,
            split_to_group,
            autoclean_groups,
            multiple_tabs,
        );

        Self {
            pane_id,
            anchor,
            entries,
            selected_row: RefCell::new(None),
            element: RefCell::new(None),
        }
    }

    fn build_menu_element(
        term_window: &mut TermWindow,
        entries: &[GroupMenuEntry],
        selected_row: Option<usize>,
        row_min_width: Option<f32>,
    ) -> anyhow::Result<ComputedElement> {
        let font = term_window
            .fonts
            .command_palette_font()
            .expect("to resolve command palette font");
        let metrics = RenderMetrics::with_font_metrics(&font.metrics())
            .scale_line_height(term_window.config.command_palette_line_height);

        let solid_bg_color: InheritableColor = term_window
            .config
            .command_palette_bg_color
            .to_linear()
            .into();
        let solid_fg_color: InheritableColor = term_window
            .config
            .command_palette_fg_color
            .to_linear()
            .into();
        let sep_color = term_window
            .config
            .command_palette_fg_color
            .to_linear()
            .mul_alpha(0.35);

        let mut rows = Vec::with_capacity(entries.len());
        for (idx, entry) in entries.iter().enumerate() {
            match entry {
                GroupMenuEntry::Separator => {
                    let mut sep = Element::new(&font, ElementContent::Children(vec![]))
                        .colors(ElementColors {
                            border: BorderColor::default(),
                            bg: sep_color.into(),
                            text: LinearRgba::TRANSPARENT.into(),
                        })
                        .margin(BoxDimension {
                            left: Dimension::Cells(0.25),
                            right: Dimension::Cells(0.25),
                            top: Dimension::Pixels(3.0),
                            bottom: Dimension::Pixels(3.0),
                        })
                        .min_height(Some(Dimension::Pixels(1.0)))
                        .display(DisplayType::Block);
                    if let Some(width) = row_min_width {
                        sep = sep.min_width(Some(Dimension::Pixels((width - 4.0).max(0.0))));
                    }
                    rows.push(sep);
                }
                GroupMenuEntry::Action { .. } => {
                    let is_selected = selected_row == Some(idx);
                    let (bg, text) = if is_selected {
                        (solid_fg_color.clone(), solid_bg_color.clone())
                    } else {
                        (LinearRgba::TRANSPARENT.into(), solid_fg_color.clone())
                    };

                    let mut row = Element::new(&font, ElementContent::Text(entry.display_label()))
                        .colors(ElementColors {
                            border: BorderColor::default(),
                            bg,
                            text,
                        })
                        .padding(BoxDimension {
                            left: Dimension::Cells(0.5),
                            right: Dimension::Cells(0.5),
                            top: Dimension::Cells(0.15),
                            bottom: Dimension::Cells(0.15),
                        })
                        .display(DisplayType::Block);

                    if let Some(width) = row_min_width {
                        row = row.min_width(Some(Dimension::Pixels(width)));
                    }

                    rows.push(row);
                }
            }
        }

        let container = Element::new(&font, ElementContent::Children(rows))
            .colors(ElementColors {
                border: BorderColor::new(
                    term_window
                        .config
                        .command_palette_fg_color
                        .to_linear()
                        .into(),
                ),
                bg: solid_bg_color,
                text: solid_fg_color,
            })
            .padding(BoxDimension {
                left: Dimension::Cells(0.25),
                right: Dimension::Cells(0.25),
                top: Dimension::Cells(0.25),
                bottom: Dimension::Cells(0.25),
            })
            .border(BoxDimension::new(Dimension::Pixels(1.)))
            .border_corners(Some(Corners {
                top_left: SizedPoly {
                    width: Dimension::Cells(0.25),
                    height: Dimension::Cells(0.25),
                    poly: TOP_LEFT_ROUNDED_CORNER,
                },
                top_right: SizedPoly {
                    width: Dimension::Cells(0.25),
                    height: Dimension::Cells(0.25),
                    poly: TOP_RIGHT_ROUNDED_CORNER,
                },
                bottom_left: SizedPoly {
                    width: Dimension::Cells(0.25),
                    height: Dimension::Cells(0.25),
                    poly: BOTTOM_LEFT_ROUNDED_CORNER,
                },
                bottom_right: SizedPoly {
                    width: Dimension::Cells(0.25),
                    height: Dimension::Cells(0.25),
                    poly: BOTTOM_RIGHT_ROUNDED_CORNER,
                },
            }));

        let dimensions = term_window.dimensions;
        let gl_state = term_window
            .render_state
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("render state not initialized"))?;

        term_window.compute_element(
            &LayoutContext {
                height: DimensionContext {
                    dpi: dimensions.dpi as f32,
                    pixel_max: dimensions.pixel_height as f32,
                    pixel_cell: metrics.cell_size.height as f32,
                },
                width: DimensionContext {
                    dpi: dimensions.dpi as f32,
                    pixel_max: dimensions.pixel_width as f32,
                    pixel_cell: metrics.cell_size.width as f32,
                },
                bounds: euclid::rect(
                    0.,
                    0.,
                    dimensions.pixel_width as f32,
                    dimensions.pixel_height as f32,
                ),
                metrics: &metrics,
                gl_state,
                zindex: 100,
            },
            &container,
        )
    }

    fn compute(
        term_window: &mut TermWindow,
        anchor: (f32, f32),
        entries: &[GroupMenuEntry],
        selected_row: Option<usize>,
    ) -> anyhow::Result<Vec<ComputedElement>> {
        if term_window.render_state.is_none() {
            return Ok(vec![]);
        }

        let measured = Self::build_menu_element(term_window, entries, selected_row, None)?;
        let max_row_content_width = match &measured.content {
            ComputedElementContent::Children(kids) => kids
                .iter()
                .zip(entries.iter())
                .filter(|(_, entry)| entry.is_selectable())
                .map(|(kid, _)| kid.content_rect.width())
                .fold(0.0f32, f32::max),
            _ => 0.0,
        };

        let mut computed = Self::build_menu_element(
            term_window,
            entries,
            selected_row,
            Some(max_row_content_width),
        )?;

        let dimensions = term_window.dimensions;
        let (x, y) = clamp_menu_position(
            anchor,
            (computed.bounds.width(), computed.bounds.height()),
            (
                dimensions.pixel_width as f32,
                dimensions.pixel_height as f32,
            ),
        );
        computed.translate(euclid::vec2(x, y));

        Ok(vec![computed])
    }

    fn hit_test(&self, x: f32, y: f32) -> (bool, Option<usize>) {
        let element = self.element.borrow();
        let Some(elements) = element.as_ref() else {
            return (false, None);
        };
        let Some(menu) = elements.first() else {
            return (false, None);
        };
        let pt = euclid::point2(x, y);
        if !menu.bounds.contains(pt) {
            return (false, None);
        }
        if let ComputedElementContent::Children(kids) = &menu.content {
            for (idx, kid) in kids.iter().enumerate() {
                if kid.bounds.contains(pt) {
                    if self
                        .entries
                        .get(idx)
                        .map(|e| e.is_selectable())
                        .unwrap_or(false)
                    {
                        return (true, Some(idx));
                    }
                    return (true, None);
                }
            }
        }
        (true, None)
    }

    fn activate_item(&self, idx: usize, term_window: &mut TermWindow) {
        let Some(GroupMenuEntry::Action { action, .. }) = self.entries.get(idx) else {
            return;
        };
        let action = action.clone();
        term_window.cancel_modal();
        if let Some(window) = term_window.window.as_ref() {
            window.set_cursor(Some(CursorIcon::Default));
            window.invalidate();
        }

        let pane = Mux::get()
            .get_pane(self.pane_id)
            .or_else(|| term_window.get_active_pane_or_overlay());
        if let Some(pane) = pane {
            if let Err(err) = term_window.perform_key_assignment(&pane, &action) {
                log::error!("Error performing group menu action {action:?}: {err:#}");
            }
        }
    }

    fn close(&self, term_window: &mut TermWindow) {
        term_window.cancel_modal();
        if let Some(window) = term_window.window.as_ref() {
            window.set_cursor(Some(CursorIcon::Default));
            window.invalidate();
        }
    }
}

impl Modal for GroupMenu {
    fn mouse_event(&self, event: MouseEvent, term_window: &mut TermWindow) -> anyhow::Result<bool> {
        let _ = self.computed_element(term_window)?;

        let x = event.coords.x as f32;
        let y = event.coords.y as f32;
        let (inside_menu, hit_item) = self.hit_test(x, y);

        match event.kind {
            WMEK::Move => {
                let changed = {
                    let mut selected = self.selected_row.borrow_mut();
                    if *selected != hit_item {
                        *selected = hit_item;
                        true
                    } else {
                        false
                    }
                };
                if let Some(window) = term_window.window.as_ref() {
                    window.set_cursor(Some(if hit_item.is_some() {
                        CursorIcon::Pointer
                    } else {
                        CursorIcon::Default
                    }));
                }
                if changed {
                    term_window.invalidate_modal();
                }
            }
            WMEK::Press(MousePress::Left) => {
                if let Some(idx) = hit_item {
                    self.activate_item(idx, term_window);
                } else if !inside_menu {
                    self.close(term_window);
                }
            }
            WMEK::Press(MousePress::Right) => {
                self.close(term_window);
            }
            WMEK::Release(_) => {}
            _ => {}
        }

        Ok(true)
    }

    fn key_down(
        &self,
        key: KeyCode,
        mods: KeyModifiers,
        term_window: &mut TermWindow,
    ) -> anyhow::Result<bool> {
        match (key, mods) {
            (KeyCode::Escape, KeyModifiers::NONE) | (KeyCode::Char('g'), KeyModifiers::CTRL) => {
                self.close(term_window);
                return Ok(true);
            }
            (KeyCode::UpArrow, KeyModifiers::NONE) | (KeyCode::Char('p'), KeyModifiers::CTRL) => {
                let mut selected = self.selected_row.borrow_mut();
                *selected = next_selectable_row(*selected, &self.entries, false);
            }
            (KeyCode::DownArrow, KeyModifiers::NONE) | (KeyCode::Char('n'), KeyModifiers::CTRL) => {
                let mut selected = self.selected_row.borrow_mut();
                *selected = next_selectable_row(*selected, &self.entries, true);
            }
            (KeyCode::Enter, KeyModifiers::NONE) | (KeyCode::Char(' '), KeyModifiers::NONE) => {
                let selected = *self.selected_row.borrow();
                if let Some(idx) = selected {
                    self.activate_item(idx, term_window);
                }
                return Ok(true);
            }
            _ => return Ok(false),
        }

        term_window.invalidate_modal();
        Ok(true)
    }

    fn computed_element(
        &self,
        term_window: &mut TermWindow,
    ) -> anyhow::Result<Ref<'_, [ComputedElement]>> {
        if self.element.borrow().is_none() {
            let element = Self::compute(
                term_window,
                self.anchor,
                &self.entries,
                *self.selected_row.borrow(),
            )?;
            self.element.borrow_mut().replace(element);
        }

        Ok(Ref::map(self.element.borrow(), |v| {
            v.as_ref().unwrap().as_slice()
        }))
    }

    fn reconfigure(&self, _term_window: &mut TermWindow) {
        self.element.borrow_mut().take();
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroupNameEditMode {
    NewGroup,
    EditPaneGroup,
    RenameGroup { old_group: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroupNameInputAction {
    Continue,
    Cancel,
    Commit(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupNameInputState {
    pub mode: GroupNameEditMode,
    pub text: String,
    pub all_selected: bool,
}

impl GroupNameInputState {
    pub fn new(mode: GroupNameEditMode, initial: String) -> Self {
        Self {
            mode,
            text: initial,
            all_selected: true,
        }
    }

    pub fn prompt_label(&self) -> String {
        let prefix = match self.mode {
            GroupNameEditMode::NewGroup => "New group:",
            GroupNameEditMode::EditPaneGroup => "Group:",
            GroupNameEditMode::RenameGroup { .. } => "Rename group:",
        };
        if self.all_selected {
            format!(" {prefix} [{}]", self.text)
        } else {
            format!(" {prefix} {}_", self.text)
        }
    }

    pub fn handle_key(&mut self, key: KeyCode, mods: KeyModifiers) -> Option<GroupNameInputAction> {
        match (key, mods) {
            (KeyCode::Escape, KeyModifiers::NONE) | (KeyCode::Char('g'), KeyModifiers::CTRL) => {
                Some(GroupNameInputAction::Cancel)
            }
            (KeyCode::Enter, KeyModifiers::NONE) => {
                Some(GroupNameInputAction::Commit(self.text.clone()))
            }
            (KeyCode::Backspace, KeyModifiers::NONE) => {
                if self.all_selected {
                    self.text.clear();
                    self.all_selected = false;
                } else {
                    self.text.pop();
                }
                Some(GroupNameInputAction::Continue)
            }
            (KeyCode::Char('u'), KeyModifiers::CTRL) => {
                self.text.clear();
                self.all_selected = false;
                Some(GroupNameInputAction::Continue)
            }
            (KeyCode::LeftArrow, KeyModifiers::NONE)
            | (KeyCode::RightArrow, KeyModifiers::NONE) => {
                self.all_selected = false;
                Some(GroupNameInputAction::Continue)
            }
            (KeyCode::Char(c), KeyModifiers::NONE) | (KeyCode::Char(c), KeyModifiers::SHIFT) => {
                if self.all_selected {
                    self.text.clear();
                    self.all_selected = false;
                }
                self.text.push(c);
                Some(GroupNameInputAction::Continue)
            }
            _ => None,
        }
    }
}

pub struct GroupNameModal {
    pane_id: PaneId,
    state: RefCell<GroupNameInputState>,
    element: RefCell<Option<Vec<ComputedElement>>>,
}

impl GroupNameModal {
    pub fn new_group(pane_id: PaneId) -> Self {
        let suggested = Mux::get().generate_group_name();
        Self {
            pane_id,
            state: RefCell::new(GroupNameInputState::new(
                GroupNameEditMode::NewGroup,
                suggested,
            )),
            element: RefCell::new(None),
        }
    }

    pub fn edit_pane_group(pane_id: PaneId) -> Self {
        let mux = Mux::get();
        let initial = mux
            .pane_group(pane_id)
            .unwrap_or_else(|| mux.generate_group_name());
        Self {
            pane_id,
            state: RefCell::new(GroupNameInputState::new(
                GroupNameEditMode::EditPaneGroup,
                initial,
            )),
            element: RefCell::new(None),
        }
    }

    pub fn rename_group(pane_id: PaneId) -> Self {
        let mux = Mux::get();
        match mux.pane_group(pane_id) {
            Some(old_group) => Self {
                pane_id,
                state: RefCell::new(GroupNameInputState::new(
                    GroupNameEditMode::RenameGroup {
                        old_group: old_group.clone(),
                    },
                    old_group,
                )),
                element: RefCell::new(None),
            },
            None => Self::new_group(pane_id),
        }
    }

    fn apply_commit(pane_id: PaneId, mode: &GroupNameEditMode, text: String) {
        let mux = Mux::get();
        let trimmed = text.trim().to_string();
        match mode {
            GroupNameEditMode::NewGroup => {
                let created = mux.create_group(if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed)
                });
                mux.set_pane_group(pane_id, Some(created));
            }
            GroupNameEditMode::EditPaneGroup => {
                let val = if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed)
                };
                mux.set_pane_group(pane_id, val);
            }
            GroupNameEditMode::RenameGroup { old_group } => {
                mux.rename_group(old_group, trimmed);
            }
        }
    }

    fn close(&self, term_window: &mut TermWindow) {
        term_window.cancel_modal();
        if let Some(window) = term_window.window.as_ref() {
            window.set_cursor(Some(CursorIcon::Default));
            window.invalidate();
        }
    }

    fn compute(&self, term_window: &mut TermWindow) -> anyhow::Result<Vec<ComputedElement>> {
        if term_window.render_state.is_none() {
            return Ok(vec![]);
        }

        let bar_height = term_window
            .pane_title_bar_pixel_height()
            .max(term_window.render_metrics.cell_size.height as f32);
        let target_rect: RectF = term_window
            .get_panes_to_render()
            .into_iter()
            .find(|p| p.pane.pane_id() == self.pane_id)
            .map(|pos| {
                let r = term_window.pane_pixel_rect(&pos);
                euclid::rect(r.min_x(), r.min_y(), r.width(), bar_height)
            })
            .unwrap_or_else(|| {
                euclid::rect(
                    0.0,
                    0.0,
                    term_window.dimensions.pixel_width as f32,
                    bar_height,
                )
            });

        let font = term_window.fonts.default_font()?;
        let metrics = term_window.render_metrics;
        let dimensions = term_window.dimensions;
        let gl_state = term_window.render_state.as_ref().unwrap();

        let label = self.state.borrow().prompt_label();
        let element = Element::new(&font, ElementContent::Text(label))
            .colors(ElementColors {
                border: BorderColor::new(
                    LinearRgba::with_components(0.40, 0.75, 1.0, 1.0).into(),
                ),
                bg: LinearRgba::with_components(0.14, 0.22, 0.34, 1.0).into(),
                text: LinearRgba::with_components(1.0, 1.0, 1.0, 1.0).into(),
            })
            .border(BoxDimension::new(Dimension::Pixels(1.0)))
            .min_width(Some(Dimension::Pixels((target_rect.width() - 2.0).max(0.0))))
            .max_width(Some(Dimension::Pixels(target_rect.width())));

        let mut computed = term_window.compute_element(
            &LayoutContext {
                height: DimensionContext {
                    dpi: dimensions.dpi as f32,
                    pixel_max: bar_height,
                    pixel_cell: metrics.cell_size.height as f32,
                },
                width: DimensionContext {
                    dpi: dimensions.dpi as f32,
                    pixel_max: dimensions.pixel_width as f32,
                    pixel_cell: metrics.cell_size.width as f32,
                },
                bounds: euclid::rect(0.0, 0.0, target_rect.width(), bar_height),
                metrics: &metrics,
                gl_state,
                zindex: 100,
            },
            &element,
        )?;
        computed.translate(euclid::vec2(target_rect.min_x(), target_rect.min_y()));
        Ok(vec![computed])
    }
}

impl Modal for GroupNameModal {
    fn mouse_event(&self, event: MouseEvent, term_window: &mut TermWindow) -> anyhow::Result<bool> {
        let _ = self.computed_element(term_window)?;
        match event.kind {
            WMEK::Press(MousePress::Left) | WMEK::Press(MousePress::Right) => {
                let pt = euclid::point2(event.coords.x as f32, event.coords.y as f32);
                let inside = self
                    .element
                    .borrow()
                    .as_ref()
                    .and_then(|v| v.first())
                    .map(|e| e.bounds.contains(pt))
                    .unwrap_or(false);
                if !inside {
                    self.close(term_window);
                }
            }
            WMEK::Release(_) => {}
            _ => {}
        }
        Ok(true)
    }

    fn key_down(
        &self,
        key: KeyCode,
        mods: KeyModifiers,
        term_window: &mut TermWindow,
    ) -> anyhow::Result<bool> {
        let action = self.state.borrow_mut().handle_key(key, mods);
        match action {
            Some(GroupNameInputAction::Cancel) => {
                self.close(term_window);
                Ok(true)
            }
            Some(GroupNameInputAction::Commit(text)) => {
                let mode = self.state.borrow().mode.clone();
                Self::apply_commit(self.pane_id, &mode, text);
                self.close(term_window);
                Ok(true)
            }
            Some(GroupNameInputAction::Continue) => {
                term_window.invalidate_modal();
                Ok(true)
            }
            None => Ok(false),
        }
    }

    fn computed_element(
        &self,
        term_window: &mut TermWindow,
    ) -> anyhow::Result<Ref<'_, [ComputedElement]>> {
        if self.element.borrow().is_none() {
            let elements = self.compute(term_window)?;
            self.element.borrow_mut().replace(elements);
        }
        Ok(Ref::map(self.element.borrow(), |v| {
            v.as_ref().unwrap().as_slice()
        }))
    }

    fn reconfigure(&self, _term_window: &mut TermWindow) {
        self.element.borrow_mut().take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_menu_entries_single_tab_ungrouped() {
        let entries =
            build_group_menu_entries(None, &[], BroadcastMode::Group, false, true, false);
        let labels: Vec<String> = entries.iter().map(|e| e.display_label()).collect();
        assert_eq!(
            labels,
            vec![
                "    New group...",
                "(o) None",
                "",
                "[ ] Split to this group",
                "[x] Autoclean groups",
                "",
                "    Group all",
                "    Ungroup all",
                "",
                "( ) Broadcast off",
                "(o) Broadcast group",
                "( ) Broadcast all",
                "",
                "    Insert terminal number",
                "    Insert padded terminal number",
            ]
        );
    }

    #[test]
    fn build_menu_entries_multi_tab_and_grouped() {
        let groups = vec!["Alpha".to_string(), "Beta".to_string()];
        let entries = build_group_menu_entries(
            Some("Beta"),
            &groups,
            BroadcastMode::All,
            true,
            false,
            true,
        );
        let labels: Vec<String> = entries.iter().map(|e| e.display_label()).collect();
        assert!(labels.contains(&"( ) None".to_string()));
        assert!(labels.contains(&"( ) Alpha".to_string()));
        assert!(labels.contains(&"(o) Beta".to_string()));
        assert!(labels.contains(&"[x] Split to this group".to_string()));
        assert!(labels.contains(&"[ ] Autoclean groups".to_string()));
        assert!(labels.contains(&"    Group all in tab".to_string()));
        assert!(labels.contains(&"    Ungroup all in tab".to_string()));
        assert!(labels.contains(&"    Remove group Beta".to_string()));
        assert!(labels.contains(&"    Close group Beta".to_string()));
        assert!(labels.contains(&"    Remove all groups".to_string()));
        assert!(labels.contains(&"(o) Broadcast all".to_string()));
    }

    #[test]
    fn next_selectable_row_skips_separators() {
        let entries = vec![
            GroupMenuEntry::Action {
                label: "A".into(),
                indicator: MenuIndicator::None,
                action: KeyAssignment::GroupAll,
            },
            GroupMenuEntry::Separator,
            GroupMenuEntry::Action {
                label: "B".into(),
                indicator: MenuIndicator::None,
                action: KeyAssignment::UngroupAll,
            },
        ];

        assert_eq!(next_selectable_row(None, &entries, true), Some(0));
        assert_eq!(next_selectable_row(Some(0), &entries, true), Some(2));
        assert_eq!(next_selectable_row(Some(2), &entries, true), Some(2));

        assert_eq!(next_selectable_row(None, &entries, false), Some(2));
        assert_eq!(next_selectable_row(Some(2), &entries, false), Some(0));
        assert_eq!(next_selectable_row(Some(0), &entries, false), Some(0));
    }

    #[test]
    fn group_name_input_state_transitions() {
        // Immediate Enter accepts pre-filled Greek suggestion
        let mut s = GroupNameInputState::new(GroupNameEditMode::NewGroup, "Phi".into());
        assert_eq!(s.prompt_label(), " New group: [Phi]");
        assert_eq!(
            s.handle_key(KeyCode::Enter, KeyModifiers::NONE),
            Some(GroupNameInputAction::Commit("Phi".into()))
        );

        // Typing first character replaces pre-selected suggestion
        let mut s = GroupNameInputState::new(GroupNameEditMode::NewGroup, "Phi".into());
        assert_eq!(
            s.handle_key(KeyCode::Char('w'), KeyModifiers::NONE),
            Some(GroupNameInputAction::Continue)
        );
        assert!(!s.all_selected);
        assert_eq!(s.text, "w");
        assert_eq!(
            s.handle_key(KeyCode::Char('e'), KeyModifiers::NONE),
            Some(GroupNameInputAction::Continue)
        );
        assert_eq!(
            s.handle_key(KeyCode::Char('b'), KeyModifiers::NONE),
            Some(GroupNameInputAction::Continue)
        );
        assert_eq!(s.text, "web");
        assert_eq!(s.prompt_label(), " New group: web_");

        // Backspace when all_selected clears entire suggestion; otherwise pops one char
        let mut s = GroupNameInputState::new(GroupNameEditMode::EditPaneGroup, "Alpha".into());
        assert_eq!(
            s.handle_key(KeyCode::Backspace, KeyModifiers::NONE),
            Some(GroupNameInputAction::Continue)
        );
        assert_eq!(s.text, "");
        assert!(!s.all_selected);

        let mut s = GroupNameInputState::new(
            GroupNameEditMode::RenameGroup {
                old_group: "Alpha".into(),
            },
            "Alpha".into(),
        );
        assert_eq!(
            s.handle_key(KeyCode::RightArrow, KeyModifiers::NONE),
            Some(GroupNameInputAction::Continue)
        );
        assert!(!s.all_selected);
        assert_eq!(
            s.handle_key(KeyCode::Backspace, KeyModifiers::NONE),
            Some(GroupNameInputAction::Continue)
        );
        assert_eq!(s.text, "Alph");
        assert_eq!(
            s.handle_key(KeyCode::Escape, KeyModifiers::NONE),
            Some(GroupNameInputAction::Cancel)
        );
    }
}
