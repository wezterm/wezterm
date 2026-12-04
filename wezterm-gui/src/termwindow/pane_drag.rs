use crate::termwindow::box_model::*;
use crate::termwindow::modal::Modal;
use crate::termwindow::{DimensionContext, TermWindow, UIItemType};
use ::window::{CursorIcon, MouseEvent, MouseEventKind as WMEK, MousePress, RectF, WindowOps};
use config::keyassignment::BroadcastMode;
use config::Dimension;
use mux::groups::BroadcastRole;
use mux::pane::PaneId;
use mux::tab::{PositionedPane, SplitDirection, SplitRequest, SplitSize};
use mux::Mux;
use std::cell::{Ref, RefCell};
use std::collections::HashMap;
use std::sync::Mutex;
use wezterm_term::{KeyCode, KeyModifiers};
use window::color::LinearRgba;

lazy_static::lazy_static! {
    static ref CUSTOM_PANE_TITLES: Mutex<HashMap<PaneId, String>> = Mutex::new(HashMap::new());
}

pub fn get_custom_pane_title(pane_id: PaneId) -> Option<String> {
    CUSTOM_PANE_TITLES.lock().unwrap().get(&pane_id).cloned()
}

pub fn set_custom_pane_title(pane_id: PaneId, title: Option<String>) {
    let mut map = CUSTOM_PANE_TITLES.lock().unwrap();
    match title.map(|s| s.trim().to_string()) {
        Some(t) if !t.is_empty() => {
            map.insert(pane_id, t);
        }
        _ => {
            map.remove(&pane_id);
        }
    }
}

pub fn clear_custom_pane_title(pane_id: PaneId) {
    CUSTOM_PANE_TITLES.lock().unwrap().remove(&pane_id);
}

pub struct PaneRenameModal {
    pane_id: PaneId,
    input: RefCell<String>,
    element: RefCell<Option<Vec<ComputedElement>>>,
}

impl PaneRenameModal {
    pub fn new(pane_id: PaneId) -> Self {
        let initial = get_custom_pane_title(pane_id).unwrap_or_default();
        Self {
            pane_id,
            input: RefCell::new(initial),
            element: RefCell::new(None),
        }
    }

    fn close(&self, term_window: &mut TermWindow) {
        term_window.cancel_modal();
        if let Some(window) = term_window.window.as_ref() {
            window.set_cursor(Some(CursorIcon::Default));
            window.invalidate();
        }
    }

    fn compute(
        &self,
        term_window: &mut TermWindow,
    ) -> anyhow::Result<Vec<ComputedElement>> {
        if term_window.render_state.is_none() {
            return Ok(vec![]);
        }

        let bar_height = term_window.pane_title_bar_pixel_height().max(
            term_window.render_metrics.cell_size.height as f32,
        );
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

        let label = format!(" Rename #{}: {}_", self.pane_id, self.input.borrow());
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

impl Modal for PaneRenameModal {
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
        match (key, mods) {
            (KeyCode::Escape, KeyModifiers::NONE) | (KeyCode::Char('g'), KeyModifiers::CTRL) => {
                self.close(term_window);
                return Ok(true);
            }
            (KeyCode::Enter, KeyModifiers::NONE) => {
                let text = self.input.borrow().clone();
                set_custom_pane_title(self.pane_id, Some(text));
                self.close(term_window);
                return Ok(true);
            }
            (KeyCode::Backspace, KeyModifiers::NONE) => {
                self.input.borrow_mut().pop();
            }
            (KeyCode::Char('u'), KeyModifiers::CTRL) => {
                self.input.borrow_mut().clear();
            }
            (KeyCode::Char(c), KeyModifiers::NONE) | (KeyCode::Char(c), KeyModifiers::SHIFT) => {
                self.input.borrow_mut().push(c);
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneDropEdge {
    Left,
    Right,
    Top,
    Bottom,
    Center,
}

#[derive(Clone, Debug)]
pub struct PaneDropTarget {
    pub src_pane_id: PaneId,
    pub target_pane_id: PaneId,
    pub edge: PaneDropEdge,
    pub highlight_rect: RectF,
}

pub fn compute_drop_edge(
    local_x: f32,
    local_y: f32,
    pane_rect: RectF,
    allow_swap: bool,
) -> PaneDropEdge {
    let w = pane_rect.width().max(1.0);
    let h = pane_rect.height().max(1.0);
    let nx = ((local_x - pane_rect.min_x()) / w).clamp(0.0, 1.0);
    let ny = ((local_y - pane_rect.min_y()) / h).clamp(0.0, 1.0);

    if allow_swap && (0.25..=0.75).contains(&nx) && (0.25..=0.75).contains(&ny) {
        return PaneDropEdge::Center;
    }

    let d_left = nx;
    let d_right = 1.0 - nx;
    let d_top = ny;
    let d_bottom = 1.0 - ny;

    let min_d = d_left.min(d_right).min(d_top).min(d_bottom);
    if (min_d - d_left).abs() < f32::EPSILON {
        PaneDropEdge::Left
    } else if (min_d - d_right).abs() < f32::EPSILON {
        PaneDropEdge::Right
    } else if (min_d - d_top).abs() < f32::EPSILON {
        PaneDropEdge::Top
    } else {
        PaneDropEdge::Bottom
    }
}

pub fn compute_drop_highlight_rect(pane_rect: RectF, edge: PaneDropEdge) -> RectF {
    let half_w = pane_rect.width() / 2.0;
    let half_h = pane_rect.height() / 2.0;
    match edge {
        PaneDropEdge::Left => euclid::rect(pane_rect.min_x(), pane_rect.min_y(), half_w, pane_rect.height()),
        PaneDropEdge::Right => euclid::rect(
            pane_rect.min_x() + half_w,
            pane_rect.min_y(),
            half_w,
            pane_rect.height(),
        ),
        PaneDropEdge::Top => euclid::rect(pane_rect.min_x(), pane_rect.min_y(), pane_rect.width(), half_h),
        PaneDropEdge::Bottom => euclid::rect(
            pane_rect.min_x(),
            pane_rect.min_y() + half_h,
            pane_rect.width(),
            half_h,
        ),
        PaneDropEdge::Center => {
            if pane_rect.width() > 16.0 && pane_rect.height() > 16.0 {
                euclid::rect(
                    pane_rect.min_x() + 4.0,
                    pane_rect.min_y() + 4.0,
                    pane_rect.width() - 8.0,
                    pane_rect.height() - 8.0,
                )
            } else {
                pane_rect
            }
        }
    }
}

pub fn drop_edge_to_split_request(edge: PaneDropEdge) -> Option<SplitRequest> {
    let (direction, target_is_second) = match edge {
        PaneDropEdge::Left => (SplitDirection::Horizontal, false),
        PaneDropEdge::Right => (SplitDirection::Horizontal, true),
        PaneDropEdge::Top => (SplitDirection::Vertical, false),
        PaneDropEdge::Bottom => (SplitDirection::Vertical, true),
        PaneDropEdge::Center => return None,
    };
    Some(SplitRequest {
        direction,
        target_is_second,
        top_level: false,
        size: SplitSize::Percent(50),
    })
}

fn distance_sq_to_rect(x: f32, y: f32, rect: RectF) -> f32 {
    let cx = x.clamp(rect.min_x(), rect.max_x());
    let cy = y.clamp(rect.min_y(), rect.max_y());
    let dx = x - cx;
    let dy = y - cy;
    dx * dx + dy * dy
}

impl TermWindow {
    pub fn pane_title_bar_rows(&self) -> usize {
        if self.config.show_pane_title_bar {
            1
        } else {
            0
        }
    }

    pub fn pane_title_bar_pixel_height(&self) -> f32 {
        if self.config.show_pane_title_bar {
            self.render_metrics.cell_size.height as f32
        } else {
            0.0
        }
    }

    pub fn pane_pixel_rect(&self, pos: &PositionedPane) -> RectF {
        let border = self.get_os_border();
        let tab_bar_height = if self.show_tab_bar {
            self.tab_bar_pixel_height().unwrap_or(0.0)
        } else {
            0.0
        };
        let top_bar_height = if self.config.tab_bar_at_bottom {
            0.0
        } else {
            tab_bar_height
        };
        let (padding_left, padding_top) = self.padding_left_top();
        let top_pixel_y = top_bar_height + padding_top + border.top.get() as f32;
        let cell_width = self.render_metrics.cell_size.width as f32;
        let cell_height = self.render_metrics.cell_size.height as f32;

        euclid::rect(
            padding_left + border.left.get() as f32 + pos.left as f32 * cell_width,
            top_pixel_y + pos.top as f32 * cell_height,
            pos.width as f32 * cell_width,
            pos.height as f32 * cell_height,
        )
    }

    pub fn resolve_pane_drop_target(
        &self,
        src_pane_id: PaneId,
        local_x: f32,
        local_y: f32,
    ) -> Option<PaneDropTarget> {
        let panes = self.get_panes_to_render();
        if panes.is_empty() {
            return None;
        }

        let pt = euclid::point2(local_x, local_y);
        let best = panes
            .iter()
            .map(|pos| (pos, self.pane_pixel_rect(pos)))
            .find(|(_, rect)| rect.contains(pt))
            .or_else(|| {
                panes
                    .iter()
                    .map(|pos| (pos, self.pane_pixel_rect(pos)))
                    .min_by(|(_, a), (_, b)| {
                        distance_sq_to_rect(local_x, local_y, *a)
                            .partial_cmp(&distance_sq_to_rect(local_x, local_y, *b))
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
            })?;

        let target_pane_id = best.0.pane.pane_id();
        if target_pane_id == src_pane_id {
            return None;
        }

        let allow_swap = panes.iter().any(|p| p.pane.pane_id() == src_pane_id);
        let edge = compute_drop_edge(local_x, local_y, best.1, allow_swap);
        let highlight_rect = compute_drop_highlight_rect(best.1, edge);
        Some(PaneDropTarget {
            src_pane_id,
            target_pane_id,
            edge,
            highlight_rect,
        })
    }

    pub fn paint_pane_title_bars(&mut self, panes: &[PositionedPane]) -> anyhow::Result<()> {
        if !self.config.show_pane_title_bar {
            return Ok(());
        }

        let bar_height = self.pane_title_bar_pixel_height();
        if bar_height <= 0.0 {
            return Ok(());
        }

        let font = self.fonts.default_font()?;
        let metrics = self.render_metrics;
        let dimensions = self.dimensions;
        let gl_state = self.render_state.as_ref().unwrap();

        let mux = Mux::get();
        let broadcast_mode = mux.broadcast_mode();
        let fallback_broadcaster = if self.focused.is_some() {
            panes.iter().find(|p| p.is_active).map(|p| p.pane.pane_id())
        } else {
            None
        };

        let transmit_bg = self.config.pane_title_transmit_bg_color.to_linear();
        let transmit_fg = self.config.pane_title_transmit_fg_color.to_linear();
        let receive_bg = self.config.pane_title_receive_bg_color.to_linear();
        let receive_fg = self.config.pane_title_receive_fg_color.to_linear();
        let inactive_bg = self.config.pane_title_inactive_bg_color.to_linear();
        let inactive_fg = self.config.pane_title_inactive_fg_color.to_linear();
        let box_px = (bar_height * 0.38).clamp(4.0, 8.0);

        for pos in panes {
            let rect = self.pane_pixel_rect(pos);
            let pane_id = pos.pane.pane_id();
            let title = get_custom_pane_title(pane_id).unwrap_or_else(|| pos.pane.get_title());
            let label = format!(" :: {title}");
            let id_label = format!("#{pane_id} ");

            let role = mux.pane_broadcast_role(pane_id, fallback_broadcaster);
            let group_name = mux.pane_group(pane_id);

            let (bg, text) = match role {
                BroadcastRole::Transmit => (transmit_bg, transmit_fg),
                BroadcastRole::Receive => (receive_bg, receive_fg),
                BroadcastRole::Inactive => (inactive_bg, inactive_fg),
            };

            let luminance = 0.2126 * bg.0 + 0.7152 * bg.1 + 0.0722 * bg.2;
            let hover_bg = if luminance > 0.35 {
                LinearRgba::with_components(
                    (bg.0 * 0.88).max(0.0),
                    (bg.1 * 0.88).max(0.0),
                    (bg.2 * 0.88).max(0.0),
                    bg.3,
                )
            } else {
                LinearRgba::with_components(
                    (bg.0 + 0.08).min(1.0),
                    (bg.1 + 0.08).min(1.0),
                    (bg.2 + 0.08).min(1.0),
                    bg.3,
                )
            };

            let hover_colors = ElementColors {
                border: BorderColor::new(LinearRgba::with_components(0.85, 0.90, 0.98, 0.9).into()),
                bg: hover_bg.into(),
                text: text.into(),
            };

            let primary_box_fill = match role {
                BroadcastRole::Transmit => transmit_bg,
                BroadcastRole::Receive => receive_bg,
                BroadcastRole::Inactive => LinearRgba::with_components(0.45, 0.48, 0.52, 1.0),
            };
            let box_outline = LinearRgba::with_components(0.82, 0.86, 0.92, 0.85);
            let hollow_fill = LinearRgba::with_components(0.14, 0.16, 0.20, 0.55);

            let (box1_bg, box2_bg, box3_bg) = match broadcast_mode {
                BroadcastMode::Off => (primary_box_fill, hollow_fill, hollow_fill),
                BroadcastMode::Group => {
                    let b2 = if group_name.is_some() {
                        receive_bg
                    } else {
                        hollow_fill
                    };
                    (primary_box_fill, b2, hollow_fill)
                }
                BroadcastMode::All => (primary_box_fill, receive_bg, receive_bg),
            };

            let make_box = |fill: LinearRgba| {
                Element::new(&font, ElementContent::Children(vec![]))
                    .colors(ElementColors {
                        border: BorderColor::new(box_outline.into()),
                        bg: fill.into(),
                        text: LinearRgba::TRANSPARENT.into(),
                    })
                    .border(BoxDimension::new(Dimension::Pixels(1.0)))
                    .margin(BoxDimension {
                        left: Dimension::Pixels(1.0),
                        right: Dimension::Pixels(1.0),
                        top: Dimension::Pixels(0.0),
                        bottom: Dimension::Pixels(0.0),
                    })
                    .min_width(Some(Dimension::Pixels(box_px)))
                    .min_height(Some(Dimension::Pixels(box_px)))
                    .vertical_align(VerticalAlign::Middle)
            };

            let mut button_children = vec![make_box(box1_bg), make_box(box2_bg), make_box(box3_bg)];
            let v_pad = if let Some(ref gname) = group_name {
                button_children.push(
                    Element::new(&font, ElementContent::Text(format!(" {gname}")))
                        .vertical_align(VerticalAlign::Middle)
                        .colors(ElementColors {
                            border: BorderColor::default(),
                            bg: InheritableColor::Inherited,
                            text: InheritableColor::Inherited,
                        }),
                );
                0.0
            } else {
                2.0
            };

            let group_button = Element::new(&font, ElementContent::Children(button_children))
                .item_type(UIItemType::PaneGroupButton(pane_id))
                .vertical_align(VerticalAlign::Middle)
                .zindex(1)
                .padding(BoxDimension {
                    left: Dimension::Pixels(3.0),
                    right: Dimension::Pixels(3.0),
                    top: Dimension::Pixels(v_pad),
                    bottom: Dimension::Pixels(v_pad),
                })
                .margin(BoxDimension {
                    left: Dimension::Pixels(3.0),
                    right: Dimension::Pixels(2.0),
                    top: Dimension::Pixels(0.0),
                    bottom: Dimension::Pixels(0.0),
                })
                .colors(ElementColors {
                    border: BorderColor::default(),
                    bg: LinearRgba::with_components(0.08, 0.09, 0.12, 0.80).into(),
                    text: LinearRgba::with_components(0.95, 0.97, 1.0, 1.0).into(),
                })
                .hover_colors(Some(ElementColors {
                    border: BorderColor::default(),
                    bg: LinearRgba::with_components(0.18, 0.22, 0.28, 0.95).into(),
                    text: LinearRgba::with_components(1.0, 1.0, 1.0, 1.0).into(),
                }));

            let title_child = Element::new(&font, ElementContent::Text(label))
                .vertical_align(VerticalAlign::Middle)
                .colors(ElementColors {
                    border: BorderColor::default(),
                    bg: InheritableColor::Inherited,
                    text: InheritableColor::Inherited,
                });
            let id_child = Element::new(&font, ElementContent::Text(id_label))
                .float(Float::Right)
                .vertical_align(VerticalAlign::Middle)
                .padding(BoxDimension {
                    left: Dimension::Cells(1.0),
                    right: Dimension::Cells(0.25),
                    top: Dimension::Cells(0.0),
                    bottom: Dimension::Cells(0.0),
                })
                .zindex(1)
                .colors(ElementColors {
                    border: BorderColor::default(),
                    bg: InheritableColor::Inherited,
                    text: InheritableColor::Inherited,
                });

            let element = Element::new(
                &font,
                ElementContent::Children(vec![group_button, title_child, id_child]),
            )
            .item_type(UIItemType::PaneTitleBar(pane_id))
            .colors(ElementColors {
                border: BorderColor::new(
                    LinearRgba::with_components(0.26, 0.30, 0.36, 1.0).into(),
                ),
                bg: bg.into(),
                text: text.into(),
            })
            .hover_colors(Some(hover_colors))
            .border(BoxDimension {
                left: Dimension::Pixels(0.0),
                right: Dimension::Pixels(0.0),
                top: Dimension::Pixels(0.0),
                bottom: Dimension::Pixels(1.0),
            })
            .min_width(Some(Dimension::Pixels(rect.width())))
            .max_width(Some(Dimension::Pixels(rect.width())));

            let mut computed = self.compute_element(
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
                    bounds: euclid::rect(0.0, 0.0, rect.width(), bar_height),
                    metrics: &metrics,
                    gl_state,
                    zindex: 50,
                },
                &element,
            )?;

            computed.translate(euclid::vec2(rect.min_x(), rect.min_y()));
            let mut ui_items = computed.ui_items();
            self.render_element(&computed, gl_state, None)?;
            self.ui_items.append(&mut ui_items);
        }

        Ok(())
    }

    pub fn paint_pane_drag_overlay(&mut self) -> anyhow::Result<()> {
        let Some(target) = self.pane_drag_target.clone() else {
            return Ok(());
        };

        let rect = target.highlight_rect;
        let border_px = 2.0;
        let inner_w = (rect.width() - border_px * 2.0).max(0.0);
        let inner_h = (rect.height() - border_px * 2.0).max(0.0);

        let font = self.fonts.default_font()?;
        let metrics = self.render_metrics;
        let dimensions = self.dimensions;
        let gl_state = self.render_state.as_ref().unwrap();

        let (border_color, bg_color) = match target.edge {
            PaneDropEdge::Center => (
                LinearRgba::with_components(0.30, 0.95, 0.65, 0.95),
                LinearRgba::with_components(0.20, 0.80, 0.55, 0.28),
            ),
            _ => (
                LinearRgba::with_components(0.40, 0.75, 1.0, 0.95),
                LinearRgba::with_components(0.25, 0.55, 0.95, 0.28),
            ),
        };

        let element = Element::new(&font, ElementContent::Children(vec![]))
            .colors(ElementColors {
                border: BorderColor::new(border_color.into()),
                bg: bg_color.into(),
                text: LinearRgba::TRANSPARENT.into(),
            })
            .border(BoxDimension::new(Dimension::Pixels(border_px)))
            .min_width(Some(Dimension::Pixels(inner_w)))
            .min_height(Some(Dimension::Pixels(inner_h)));

        let mut computed = self.compute_element(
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
                bounds: euclid::rect(0.0, 0.0, rect.width(), rect.height()),
                metrics: &metrics,
                gl_state,
                zindex: 90,
            },
            &element,
        )?;
        computed.translate(euclid::vec2(rect.min_x(), rect.min_y()));
        self.render_element(&computed, gl_state, None)?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_drop_edge_selects_nearest_quadrant_and_center() {
        let rect: RectF = euclid::rect(100.0, 200.0, 400.0, 300.0);
        assert_eq!(compute_drop_edge(120.0, 350.0, rect, true), PaneDropEdge::Left);
        assert_eq!(compute_drop_edge(480.0, 350.0, rect, true), PaneDropEdge::Right);
        assert_eq!(compute_drop_edge(300.0, 210.0, rect, true), PaneDropEdge::Top);
        assert_eq!(compute_drop_edge(300.0, 490.0, rect, true), PaneDropEdge::Bottom);
        assert_eq!(compute_drop_edge(300.0, 350.0, rect, true), PaneDropEdge::Center);
        assert_ne!(compute_drop_edge(300.0, 350.0, rect, false), PaneDropEdge::Center);
    }

    #[test]
    fn compute_drop_highlight_rect_splits_pane_or_highlights_center() {
        let rect: RectF = euclid::rect(100.0, 200.0, 400.0, 300.0);
        assert_eq!(
            compute_drop_highlight_rect(rect, PaneDropEdge::Left),
            euclid::rect(100.0, 200.0, 200.0, 300.0)
        );
        assert_eq!(
            compute_drop_highlight_rect(rect, PaneDropEdge::Right),
            euclid::rect(300.0, 200.0, 200.0, 300.0)
        );
        assert_eq!(
            compute_drop_highlight_rect(rect, PaneDropEdge::Top),
            euclid::rect(100.0, 200.0, 400.0, 150.0)
        );
        assert_eq!(
            compute_drop_highlight_rect(rect, PaneDropEdge::Bottom),
            euclid::rect(100.0, 350.0, 400.0, 150.0)
        );
        assert_eq!(
            compute_drop_highlight_rect(rect, PaneDropEdge::Center),
            euclid::rect(104.0, 204.0, 392.0, 292.0)
        );
    }

    #[test]
    fn drop_edge_maps_to_expected_split_request() {
        assert_eq!(
            drop_edge_to_split_request(PaneDropEdge::Left),
            Some(SplitRequest {
                direction: SplitDirection::Horizontal,
                target_is_second: false,
                top_level: false,
                size: SplitSize::Percent(50),
            })
        );
        assert_eq!(
            drop_edge_to_split_request(PaneDropEdge::Right),
            Some(SplitRequest {
                direction: SplitDirection::Horizontal,
                target_is_second: true,
                top_level: false,
                size: SplitSize::Percent(50),
            })
        );
        assert_eq!(
            drop_edge_to_split_request(PaneDropEdge::Top),
            Some(SplitRequest {
                direction: SplitDirection::Vertical,
                target_is_second: false,
                top_level: false,
                size: SplitSize::Percent(50),
            })
        );
        assert_eq!(
            drop_edge_to_split_request(PaneDropEdge::Bottom),
            Some(SplitRequest {
                direction: SplitDirection::Vertical,
                target_is_second: true,
                top_level: false,
                size: SplitSize::Percent(50),
            })
        );
        assert_eq!(drop_edge_to_split_request(PaneDropEdge::Center), None);
    }

    #[test]
    fn custom_pane_title_set_trim_and_clear() {
        let pane_id = 987_654;
        clear_custom_pane_title(pane_id);
        assert_eq!(get_custom_pane_title(pane_id), None);

        set_custom_pane_title(pane_id, Some("  build logs  ".to_string()));
        assert_eq!(
            get_custom_pane_title(pane_id),
            Some("build logs".to_string())
        );

        // Blank input reverts to dynamic title
        set_custom_pane_title(pane_id, Some("   ".to_string()));
        assert_eq!(get_custom_pane_title(pane_id), None);

        set_custom_pane_title(pane_id, Some("server".to_string()));
        clear_custom_pane_title(pane_id);
        assert_eq!(get_custom_pane_title(pane_id), None);
    }
}
