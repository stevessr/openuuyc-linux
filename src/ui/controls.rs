//! Shared control appearance for the center, viewer menus and node editor.
use super::theme;
use egui::{Color32, RichText, Stroke, vec2};
mod audio_quality;
mod diagnostics;
pub(crate) use audio_quality::{
    audio_quality, audio_quality_segments, remote_audio_quality, remote_audio_quality_inline,
};
mod dialogs;
#[cfg(windows)]
pub(crate) use diagnostics::diagnostics_action;
pub(crate) use diagnostics::{
    diagnostics_empty, diagnostics_label, diagnostics_row, diagnostics_row_with_hint,
    diagnostics_table,
};
mod host_notice;
mod inputs;
pub(crate) use host_notice::host_notice;
mod input_rate;
pub(crate) use input_rate::input_rate_warning;
mod notices;
pub(crate) use inputs::{number_input, singleline};
pub(crate) use notices::{
    clear_notice, notice, observe_form_notice, observe_notice, observe_notice_action,
    observe_notice_dismissed, progress_notice, show_notices,
};
pub(crate) mod file_icons;
pub(crate) mod files;
use dialogs::dialog_icon;
pub(crate) use dialogs::{DialogAction, DialogIcon, dialog_actions, dialog_header};
mod mapping;
mod performance;
mod updates;
mod viewer_caption;
pub(crate) use mapping::{
    MappingRow, MappingRowAction, mapping_empty, mapping_row, mapping_table_header,
};
pub(crate) use performance::{
    PerformanceTrace, metric_pair, metric_pair_colored, performance_frame, performance_header,
    performance_trace,
};
pub(crate) use updates::{update_actions, update_device_row, update_prepared_notice};
pub(crate) use viewer_caption::{
    ViewerCaptionIcon, ViewerCaptionState, viewer_caption_button, viewer_caption_button_state,
    viewer_fullscreen_handle, viewer_refresh_button,
};

pub const HEIGHT: f32 = theme::CONTROL_HEIGHT;
pub const COMPACT_HEIGHT: f32 = theme::COMPACT_HEIGHT;
pub const ACCENT: Color32 = theme::ACCENT;

/// Pages use the whole remaining viewport for both scrolling and content.
/// Preserve page IDs so each page retains independent scrolling state.
pub(crate) fn page_scroll(id: impl egui::AsIdSalt) -> egui::ScrollArea {
    egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, false])
}

pub(crate) fn paint_file_icon(p: &egui::Painter, r: egui::Rect, color: Color32, folder: bool) {
    let c = r.center();
    let s = Stroke::new(theme::ICON_STROKE, color);
    let points = if folder {
        vec![
            c + vec2(-8., -5.),
            c + vec2(-2., -5.),
            c + vec2(0., -2.),
            c + vec2(8., -2.),
            c + vec2(8., 7.),
            c + vec2(-8., 7.),
            c + vec2(-8., -5.),
        ]
    } else {
        vec![
            c + vec2(-6., -8.),
            c + vec2(2., -8.),
            c + vec2(6., -4.),
            c + vec2(6., 8.),
            c + vec2(-6., 8.),
            c + vec2(-6., -8.),
        ]
    };
    p.add(egui::Shape::line(points, s));
}

pub(crate) fn device_status_badge(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    label: &str,
    color: Color32,
) {
    let radius = rect.height() / 2.0;
    ui.painter().rect(
        rect,
        radius,
        color.gamma_multiply(0.14),
        Stroke::new(0.75, color.gamma_multiply(0.32)),
        egui::StrokeKind::Inside,
    );
    ui.painter()
        .circle_filled(rect.left_center() + vec2(11.0, 0.0), 3.0, color);
    let mut badge = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(egui::Rect::from_min_max(
                rect.min + vec2(20.0, 2.0),
                rect.max - vec2(8.0, 2.0),
            ))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    badge.add(egui::Label::new(RichText::new(label).size(theme::SMALL).color(color)).truncate());
}

pub(crate) fn paint_port_mapping_icon(p: &egui::Painter, rect: egui::Rect, color: Color32) {
    let center = rect.center();
    let scale = rect.width().min(rect.height()) / 20.0;
    let point = |x, y| center + vec2(x, y) * scale;
    let stroke = Stroke::new(theme::ICON_STROKE, color);
    for direction in [1.0, -1.0] {
        let y = -4.0 * direction;
        p.line_segment(
            [point(-8.0 * direction, y), point(8.0 * direction, y)],
            stroke,
        );
        p.add(egui::Shape::line(
            vec![
                point(4.0 * direction, y - 4.0),
                point(8.0 * direction, y),
                point(4.0 * direction, y + 4.0),
            ],
            stroke,
        ));
    }
}

pub(crate) fn switch(ui: &mut egui::Ui, value: &mut bool) -> egui::Response {
    sized_switch(ui, value, theme::SWITCH_SIZE)
}
pub(crate) fn compact_switch(ui: &mut egui::Ui, value: &mut bool) -> egui::Response {
    sized_switch(ui, value, theme::COMPACT_SWITCH_SIZE)
}
fn sized_switch(ui: &mut egui::Ui, value: &mut bool, size: egui::Vec2) -> egui::Response {
    let enabled = ui.is_enabled();
    let (rect, mut response) = ui.allocate_exact_size(
        size,
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    if enabled {
        response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.clicked() {
            *value = !*value;
            response.mark_changed();
        }
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, enabled, *value, "")
    });
    let how_on = ui.ctx().animate_bool_responsive(response.id, *value);
    paint_switch_animated(ui, rect, how_on, (response.hovered() || response.has_focus()) && ui.is_enabled());
    if ui.is_enabled() {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// Shared appearance for standalone switches and whole-row menu switches (MD3 switch).
#[allow(dead_code)]
pub(crate) fn paint_switch(ui: &egui::Ui, rect: egui::Rect, value: bool) {
    paint_switch_animated(ui, rect, if value { 1.0 } else { 0.0 }, false);
}

/// Animated MD3 switch for interactive menu rows.
pub(crate) fn paint_switch_motion(
    ui: &egui::Ui,
    rect: egui::Rect,
    id: egui::Id,
    value: bool,
    hovered: bool,
) {
    let t = ui.ctx().animate_bool_responsive(id, value);
    paint_switch_animated(ui, rect, t, hovered && ui.is_enabled());
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgba_unmultiplied(
        mix(a.r(), b.r()),
        mix(a.g(), b.g()),
        mix(a.b(), b.b()),
        mix(a.a(), b.a()),
    )
}

fn paint_switch_animated(ui: &egui::Ui, rect: egui::Rect, t: f32, hovered: bool) {
    let p = theme::live();
    let enabled = ui.is_enabled();
    let radius = rect.height() / 2.0;
    let track_off = if enabled {
        p.surface_highest
    } else {
        p.surface
    };
    let track_on = if enabled {
        p.accent
    } else {
        p.line
    };
    let track_fill = lerp_color(track_off, track_on, t);
    let track_stroke = if t < 0.5 {
        let alpha = (1.0 - t * 2.0).clamp(0.0, 1.0);
        let stroke_color = if enabled {
            p.outline
        } else {
            p.line
        };
        Stroke::new(1.5, stroke_color.gamma_multiply(alpha))
    } else {
        Stroke::NONE
    };
    ui.painter().rect(
        rect,
        radius,
        track_fill,
        track_stroke,
        egui::StrokeKind::Inside,
    );
    let thumb_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), t);
    let center = egui::pos2(thumb_x, rect.center().y);
    let thumb_r = egui::lerp((radius * 0.50)..=(radius * 0.78), t);
    if hovered {
        let halo = if t >= 0.5 {
            p.accent.gamma_multiply(0.18)
        } else {
            p.text.gamma_multiply(0.10)
        };
        ui.painter().circle_filled(center, radius * 1.08, halo);
    }
    let thumb_off = if enabled {
        if hovered {
            p.text
        } else {
            p.outline
        }
    } else {
        p.disabled
    };
    let thumb_on = if enabled {
        p.on_primary
    } else {
        p.muted
    };
    ui.painter()
        .circle_filled(center, thumb_r, lerp_color(thumb_off, thumb_on, t));
    // MD3 checkmark inside active thumb when the switch is large enough.
    if t > 0.65 && rect.height() >= 22.0 && enabled {
        let alpha = ((t - 0.65) / 0.35).clamp(0.0, 1.0);
        let check_color = p.accent.gamma_multiply(alpha);
        let s = thumb_r * 0.48;
        ui.painter().add(egui::Shape::line(
            vec![
                center + vec2(-s, 0.0),
                center + vec2(-s * 0.25, s * 0.72),
                center + vec2(s * 1.05, -s * 0.72),
            ],
            Stroke::new(1.8, check_color),
        ));
    }
}

/// Material Design 3 filter chip with optional leading checkmark when selected.
#[allow(dead_code)]
pub(crate) fn filter_chip(ui: &mut egui::Ui, selected: bool, label: &str) -> egui::Response {
    let p = theme::live();
    let font = egui::FontId::proportional(theme::COMPACT_TEXT);
    let text_color = if selected { p.on_selected } else { p.muted };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, text_color);
    let check_space = if selected { 18.0 } else { 0.0 };
    let width = galley.size().x + 28.0 + check_space;
    let height = 32.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let fill = if selected {
        if response.hovered() {
            p.active
        } else {
            p.selected
        }
    } else if response.hovered() {
        p.hover
    } else {
        Color32::TRANSPARENT
    };
    let stroke = if selected {
        Stroke::NONE
    } else {
        Stroke::new(
            1.0,
            if response.hovered() {
                p.outline
            } else {
                p.line
            },
        )
    };
    ui.painter().rect(
        rect,
        theme::CHIP_RADIUS,
        fill,
        stroke,
        egui::StrokeKind::Inside,
    );
    let mut text_x = rect.left() + 14.0;
    if selected {
        let c = egui::pos2(rect.left() + 18.0, rect.center().y);
        ui.painter().add(egui::Shape::line(
            vec![
                c + vec2(-4.0, 0.0),
                c + vec2(-1.0, 3.0),
                c + vec2(4.5, -3.2),
            ],
            Stroke::new(1.6, p.on_selected),
        ));
        text_x += check_space;
    }
    let final_text_color = if selected {
        p.on_selected
    } else if response.hovered() {
        p.text
    } else {
        p.muted
    };
    ui.painter().galley(
        egui::pos2(text_x, rect.center().y - galley.size().y / 2.0),
        galley,
        final_text_color,
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, ui.is_enabled(), selected, label)
    });
    response
}

pub(crate) fn connection_wallpaper(ui: &egui::Ui, texture: &egui::TextureHandle, details: bool) {
    let p = theme::live();
    let rect = ui.available_rect_before_wrap();
    let size = texture.size_vec2();
    if rect.width() <= 0.0 || rect.height() <= 0.0 || size.x <= 0.0 || size.y <= 0.0 {
        return;
    }
    let scale = (rect.width() / size.x).max(rect.height() / size.y);
    let uv = egui::Rect::from_center_size(egui::pos2(0.5, 0.5), rect.size() / (size * scale));
    ui.painter().image(texture.id(), rect, uv, Color32::WHITE);
    let dim = if details {
        theme::CONNECTION_WALLPAPER_DETAIL_DIM
    } else {
        theme::CONNECTION_WALLPAPER_DIM
    };
    ui.painter().rect_filled(
        rect,
        0.0,
        Color32::from_rgba_unmultiplied(p.bg.r(), p.bg.g(), p.bg.b(), dim),
    );
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShortcutRowAction {
    None,
    Edit,
    Clear,
    Cancel,
}

pub(crate) fn shortcut_row(
    ui: &mut egui::Ui,
    id: usize,
    label: &str,
    binding: Option<&str>,
    recording: bool,
    pending: Option<&str>,
    last: bool,
) -> ShortcutRowAction {
    use egui::{Align2, FontId, Rect, Sense, pos2};
    let p = theme::live();
    let (rect, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), theme::SHORTCUT_ROW_HEIGHT),
        Sense::hover(),
    );
    let painter = ui.painter_at(rect);
    painter.text(
        rect.left_center() + vec2(16.0, 0.0),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(theme::BODY),
        p.text,
    );
    if !last {
        painter.line_segment(
            [
                rect.left_bottom() + vec2(16.0, 0.0),
                rect.right_bottom() - vec2(16.0, 0.0),
            ],
            Stroke::new(0.5, p.line),
        );
    }
    let keys = Rect::from_min_max(
        pos2(
            rect.left() + theme::SHORTCUT_LABEL_WIDTH,
            rect.center().y - 19.0,
        ),
        pos2(rect.right() - 56.0, rect.center().y + 19.0),
    );
    let clear = Rect::from_center_size(
        pos2(rect.right() - 28.0, rect.center().y),
        vec2(COMPACT_HEIGHT, COMPACT_HEIGHT),
    );
    let response = ui
        .interact(keys, ui.id().with((id, "binding")), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, format!("修改{label}快捷键"))
    });
    if recording || response.hovered() {
        painter.rect_filled(
            keys,
            theme::CONTROL_RADIUS,
            if recording { p.selected } else { p.surface },
        );
    }
    if recording {
        painter.rect_stroke(
            keys,
            theme::CONTROL_RADIUS,
            Stroke::new(1.0, p.accent),
            egui::StrokeKind::Inside,
        );
        painter.text(
            keys.center() + vec2(0.0, -7.0),
            Align2::CENTER_CENTER,
            pending.unwrap_or("请按快捷键"),
            FontId::proportional(theme::SMALL),
            p.on_selected,
        );
        painter.text(
            keys.center() + vec2(0.0, 9.0),
            Align2::CENTER_CENTER,
            if pending.is_some() {
                "松开按键完成 · Esc 取消"
            } else {
                "Esc 取消"
            },
            FontId::proportional(theme::TINY),
            p.muted,
        );
    } else if let Some(binding) = binding {
        let key_painter = ui.painter_at(keys);
        let caps: Vec<_> = binding
            .split(" + ")
            .map(|key| {
                let galley = key_painter.layout_no_wrap(
                    key.into(),
                    FontId::proportional(theme::SMALL),
                    p.text,
                );
                let width = (galley.size().x + 16.0).max(28.0);
                (galley, width)
            })
            .collect();
        let total = caps.iter().map(|(_, width)| width).sum::<f32>()
            + 6.0 * caps.len().saturating_sub(1) as f32;
        let mut x = keys.center().x - total * 0.5;
        for (galley, width) in caps {
            let cap = Rect::from_min_size(pos2(x, keys.center().y - 13.0), vec2(width, 26.0));
            key_painter.rect_filled(cap, theme::CONTROL_RADIUS, p.surface);
            key_painter.rect_stroke(
                cap,
                theme::CONTROL_RADIUS,
                Stroke::new(1.0, p.line),
                egui::StrokeKind::Inside,
            );
            key_painter.galley(cap.center() - galley.size() * 0.5, galley, p.text);
            x += width + 6.0;
        }
    } else {
        painter.text(
            keys.center(),
            Align2::CENTER_CENTER,
            "未绑定",
            FontId::proportional(theme::SMALL),
            p.muted,
        );
    }
    let clear_response = ui
        .scope_builder(egui::UiBuilder::new().max_rect(clear), |ui| {
            ui.add_enabled_ui(binding.is_some(), |ui| {
                close_button(ui, "解绑快捷键", COMPACT_HEIGHT)
            })
            .inner
        })
        .inner;
    let action = if clear_response.clicked() {
        ShortcutRowAction::Clear
    } else if response.clicked() {
        if recording {
            ShortcutRowAction::Cancel
        } else {
            ShortcutRowAction::Edit
        }
    } else {
        ShortcutRowAction::None
    };
    response.on_hover_text(if recording {
        "按 Esc 取消录入"
    } else {
        binding.unwrap_or("点击设置快捷键")
    });
    ui.advance_cursor_after_rect(rect);
    action
}

pub fn paint_keyboard(painter: &egui::Painter, rect: egui::Rect, color: Color32) {
    let center = rect.center();
    painter.rect_stroke(
        egui::Rect::from_center_size(center, vec2(21.0, 15.0)),
        2.0,
        Stroke::new(1.5, color),
        egui::StrokeKind::Inside,
    );
    for y in [-3.5, 0.0] {
        for x in [-6.0, -2.0, 2.0, 6.0] {
            painter.rect_filled(
                egui::Rect::from_center_size(center + vec2(x, y), vec2(1.8, 1.8)),
                0.0,
                color,
            );
        }
    }
    painter.line_segment(
        [center + vec2(-4.0, 4.0), center + vec2(4.0, 4.0)],
        Stroke::new(1.5, color),
    );
}

pub fn connection_indicator(ui: &mut egui::Ui, failed: bool, ready: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(40.0, 40.0), egui::Sense::hover());
    if failed {
        ui.painter()
            .circle_stroke(rect.center(), 17.0, Stroke::new(1.5, theme::RED));
        paint_close(ui.painter(), rect.shrink(8.0), theme::RED);
    } else if ready {
        let center = rect.center();
        ui.painter()
            .circle_stroke(center, 17.0, Stroke::new(1.5, theme::GREEN));
        ui.painter().add(egui::Shape::line(
            vec![
                center + vec2(-7.0, 0.0),
                center + vec2(-2.0, 5.0),
                center + vec2(8.0, -6.0),
            ],
            Stroke::new(2.0, theme::GREEN),
        ));
    } else {
        ui.put(rect, egui::Spinner::new().size(32.0).color(theme::live().accent));
    }
}

#[derive(Clone, Copy)]
enum StyledTone {
    Primary,
    Danger,
    Quiet,
}

/// Button widget that scopes egui widget visuals so hover, active, and disabled
/// states render cleanly instead of being frozen by `Button::fill` / `.frame(false)`.
pub struct StyledButton<'a> {
    label: &'a str,
    tone: StyledTone,
    centered: bool,
    min_size: egui::Vec2,
    truncate: bool,
    text_size: Option<f32>,
}

impl<'a> StyledButton<'a> {
    pub fn min_size(mut self, min_size: egui::Vec2) -> Self {
        self.min_size = min_size;
        self
    }

    pub fn truncate(mut self) -> Self {
        self.truncate = true;
        self
    }

    pub fn text_size(mut self, size: f32) -> Self {
        self.text_size = Some(size);
        self
    }
}

impl egui::Widget for StyledButton<'_> {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let p = theme::live();
        ui.scope(|ui| {
            // Clear global override_text_color so egui resolves each state's
            // fg_stroke.color using the live MD3 palette.
            ui.visuals_mut().override_text_color = None;
            let widgets = &mut ui.visuals_mut().widgets;
            let primary_hover = lerp_color(p.accent, p.on_primary, 0.08);
            let primary_active = lerp_color(p.accent, p.on_primary, 0.16);
            let danger_hover = lerp_color(p.danger_fill, p.on_danger, 0.10);
            let danger_active = lerp_color(p.danger_fill, p.on_danger, 0.18);
            match self.tone {
                StyledTone::Primary => {
                    widgets.inactive.bg_fill = p.accent;
                    widgets.inactive.weak_bg_fill = p.accent;
                    widgets.inactive.bg_stroke = Stroke::NONE;
                    widgets.inactive.fg_stroke.color = p.on_primary;
                    widgets.hovered.bg_fill = primary_hover;
                    widgets.hovered.weak_bg_fill = primary_hover;
                    widgets.hovered.bg_stroke = Stroke::NONE;
                    widgets.hovered.fg_stroke.color = p.on_primary;
                    widgets.active.bg_fill = primary_active;
                    widgets.active.weak_bg_fill = primary_active;
                    widgets.active.bg_stroke = Stroke::NONE;
                    widgets.active.fg_stroke.color = p.on_primary;
                    widgets.noninteractive = widgets.inactive;
                }
                StyledTone::Danger => {
                    widgets.inactive.bg_fill = p.danger_fill;
                    widgets.inactive.weak_bg_fill = p.danger_fill;
                    widgets.inactive.bg_stroke = Stroke::NONE;
                    widgets.inactive.fg_stroke.color = p.on_danger;
                    widgets.hovered.bg_fill = danger_hover;
                    widgets.hovered.weak_bg_fill = danger_hover;
                    widgets.hovered.bg_stroke = Stroke::NONE;
                    widgets.hovered.fg_stroke.color = p.on_danger;
                    widgets.active.bg_fill = danger_active;
                    widgets.active.weak_bg_fill = danger_active;
                    widgets.active.bg_stroke = Stroke::NONE;
                    widgets.active.fg_stroke.color = p.on_danger;
                    widgets.noninteractive = widgets.inactive;
                }
                StyledTone::Quiet => {
                    widgets.inactive.bg_fill = Color32::TRANSPARENT;
                    widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
                    widgets.inactive.bg_stroke = Stroke::NONE;
                    widgets.inactive.fg_stroke.color = p.muted;
                    widgets.hovered.bg_fill = p.hover;
                    widgets.hovered.weak_bg_fill = p.hover;
                    widgets.hovered.bg_stroke = Stroke::NONE;
                    widgets.hovered.fg_stroke.color = p.text;
                    widgets.active.bg_fill = p.active;
                    widgets.active.weak_bg_fill = p.active;
                    widgets.active.bg_stroke = Stroke::NONE;
                    widgets.active.fg_stroke.color = p.text;
                    widgets.noninteractive = widgets.inactive;
                }
            }
            let text = match self.text_size {
                Some(size) => RichText::new(self.label).size(size),
                None if matches!(self.tone, StyledTone::Quiet) => {
                    RichText::new(self.label).size(theme::SMALL)
                }
                None => RichText::new(self.label).strong(),
            };
            let mut button = if self.centered {
                egui::Button::new((egui::Atom::grow(), text, egui::Atom::grow())).gap(0.0)
            } else {
                egui::Button::new(text)
            }
            .corner_radius(theme::PILL_RADIUS)
            .min_size(self.min_size);
            if self.truncate {
                button = button.truncate();
            }
            let response = ui.add(button);
            if response.has_focus() {
                let stroke = match self.tone {
                    StyledTone::Quiet => Stroke::new(1.0, p.accent),
                    StyledTone::Primary => Stroke::new(1.5, p.on_primary),
                    StyledTone::Danger => Stroke::new(1.5, p.on_danger),
                };
                ui.painter().rect_stroke(
                    response.rect,
                    theme::PILL_RADIUS,
                    stroke,
                    egui::StrokeKind::Inside,
                );
            }
            response
        })
        .inner
    }
}

pub fn quiet_button(label: &str) -> StyledButton<'_> {
    StyledButton {
        label,
        tone: StyledTone::Quiet,
        centered: false,
        min_size: vec2(84.0, HEIGHT),
        truncate: false,
        text_size: None,
    }
}

pub fn connection_details_header(ui: &mut egui::Ui, elapsed: &str) -> bool {
    let p = theme::live();
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), egui::Sense::hover());
    ui.painter().text(
        rect.left_center() + vec2(12.0, 0.0),
        egui::Align2::LEFT_CENTER,
        "连接详情",
        egui::FontId::proportional(theme::COMPACT_TEXT),
        p.text,
    );
    ui.painter().text(
        rect.right_center() - vec2(106.0, 0.0),
        egui::Align2::RIGHT_CENTER,
        elapsed,
        egui::FontId::proportional(theme::SMALL),
        p.muted,
    );
    let close_rect =
        egui::Rect::from_min_max(egui::pos2(rect.right() - 94.0, rect.top()), rect.max);
    ui.put(close_rect, quiet_button("收起详情")).clicked()
}

pub fn connection_stage_row(
    ui: &mut egui::Ui,
    label: &str,
    active: bool,
    complete: bool,
    failed: bool,
) {
    let p = theme::live();
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), egui::Sense::hover());
    if active {
        ui.painter()
            .rect_filled(rect, rect.height() / 2.0, p.selected);
    }
    let color = if failed {
        theme::RED
    } else if active {
        p.accent
    } else {
        p.muted
    };
    let center = rect.left_center() + vec2(16.0, 0.0);
    if complete {
        ui.painter().add(egui::Shape::line(
            vec![
                center + vec2(-4.0, 0.0),
                center + vec2(-1.0, 3.0),
                center + vec2(5.0, -4.0),
            ],
            Stroke::new(1.5, color),
        ));
    } else {
        ui.painter()
            .circle_stroke(center, 4.0, Stroke::new(1.5, color));
    }
    ui.painter().text(
        rect.left_center() + vec2(34.0, 0.0),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(theme::COMPACT_TEXT),
        if active { p.on_selected } else { p.muted },
    );
}

pub fn connection_detail_row(
    ui: &mut egui::Ui,
    elapsed: &str,
    title: &str,
    detail: &str,
    current: bool,
    failed: bool,
) -> egui::Rect {
    let p = theme::live();
    let width = ui.available_width();
    let title_left = theme::CONNECTION_DETAIL_TIME_WIDTH + 24.0;
    let detail_left = title_left + theme::CONNECTION_DETAIL_TITLE_WIDTH + 16.0;
    let title_color = if failed { theme::RED } else { p.text };
    let title = ui.painter().layout(
        title.into(),
        egui::FontId::proportional(theme::SMALL),
        title_color,
        theme::CONNECTION_DETAIL_TITLE_WIDTH,
    );
    let detail = ui.painter().layout(
        detail.into(),
        egui::FontId::proportional(theme::SMALL),
        p.muted,
        (width - detail_left - 16.0).max(1.0),
    );
    let height = title.size().y.max(detail.size().y).max(20.0) + 16.0;
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), egui::Sense::hover());
    if current {
        ui.painter()
            .rect_filled(rect, theme::CONTROL_RADIUS, p.surface);
    }
    ui.painter().text(
        rect.min + vec2(theme::CONNECTION_DETAIL_TIME_WIDTH, 10.0),
        egui::Align2::RIGHT_TOP,
        elapsed,
        egui::FontId::monospace(theme::SMALL),
        p.muted,
    );
    if current || failed {
        ui.painter().circle_filled(
            rect.min + vec2(10.0, 16.0),
            2.5,
            if failed { theme::RED } else { p.accent },
        );
    }
    ui.painter()
        .galley(rect.min + vec2(title_left, 8.0), title, title_color);
    ui.painter()
        .galley(rect.min + vec2(detail_left, 8.0), detail, p.muted);
    rect
}

pub fn viewer_device_button_width(ui: &egui::Ui, label: &str) -> f32 {
    let label_width = ui
        .painter()
        .layout_no_wrap(
            label.to_owned(),
            egui::FontId::proportional(theme::COMPACT_TEXT),
            theme::live().text,
        )
        .size()
        .x;
    label_width + 30.0
}

/// A compact caption action; its background follows the label, not the entire title column.
pub fn viewer_device_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let p = theme::live();
    let full_width = viewer_device_button_width(ui, label);
    let allocated_width = full_width.min(ui.available_width()).max(24.0);
    let truncated = allocated_width + 0.5 < full_width;
    let (rect, response) = ui.allocate_exact_size(
        vec2(allocated_width, theme::COMPACT_HEIGHT),
        egui::Sense::click(),
    );
    let response = if ui.is_enabled() {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
    if response.hovered() || response.is_pointer_button_down_on() || open {
        ui.painter().rect_filled(
            rect,
            rect.height() / 2.0,
            if open { p.selected } else { p.hover },
        );
    }
    let text_color = if open { p.on_selected } else { p.text };
    let text_rect = rect.shrink2(vec2(8.0, 0.0));
    let mut text_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(egui::Rect::from_min_max(
                text_rect.min,
                egui::pos2(text_rect.right() - 16.0, text_rect.bottom()),
            ))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    text_ui.add(
        egui::Label::new(
            RichText::new(label)
                .size(theme::COMPACT_TEXT)
                .color(text_color),
        )
        .truncate()
        .show_tooltip_when_elided(false),
    );
    let center = egui::pos2(rect.right() - 12.0, rect.center().y);
    ui.painter().add(egui::Shape::line(
        vec![
            center + vec2(-3.0, -1.5),
            center + vec2(0.0, 1.5),
            center + vec2(3.0, -1.5),
        ],
        Stroke::new(1.2, if open { p.on_selected } else { p.muted }),
    ));
    if truncated {
        response.on_hover_text(format!("{label}\n切换在线设备"))
    } else {
        response.on_hover_text("切换在线设备")
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn viewer_caption_separator(ui: &egui::Ui, center: egui::Pos2) {
    ui.painter().line_segment(
        [center - vec2(0.0, 8.0), center + vec2(0.0, 8.0)],
        Stroke::new(1.0, theme::live().line),
    );
}

pub fn refresh_icon_button(ui: &mut egui::Ui, hint: &str, size: f32, busy: bool) -> egui::Response {
    let p = theme::live();
    if busy {
        let (rect, response) = ui.allocate_exact_size(vec2(size, size), egui::Sense::hover());
        ui.put(
            rect,
            egui::Spinner::new()
                .size((size - 12.0).max(12.0))
                .color(p.accent),
        );
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, false, hint));
        return response.on_hover_text("正在刷新…");
    }
    let (rect, response) = icon_button_area(ui, size);
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), hint));
    let color = if !ui.is_enabled() {
        p.disabled
    } else if response.hovered() {
        p.text
    } else {
        p.muted
    };
    files::paint_refresh_glyph(ui.painter(), rect.center(), 5.8, 0.0, color);
    response.on_hover_text(hint)
}

pub fn device_menu_header(ui: &mut egui::Ui, busy: bool) -> bool {
    let p = theme::live();
    let (rect, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), theme::MENU_HEIGHT),
        egui::Sense::hover(),
    );
    ui.painter().text(
        rect.left_center() + vec2(10.0, 0.0),
        egui::Align2::LEFT_CENTER,
        "切换设备",
        egui::FontId::proportional(theme::SMALL),
        p.muted,
    );
    let button =
        egui::Rect::from_center_size(rect.right_center() - vec2(14.0, 0.0), vec2(26.0, 26.0));
    if busy {
        ui.put(button, egui::Spinner::new().size(14.0).color(p.accent));
        return false;
    }
    let response = ui.interact(
        button,
        ui.id().with("refresh-devices"),
        egui::Sense::click(),
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), "刷新设备列表")
    });
    if response.hovered() {
        ui.painter()
            .rect_filled(button, button.height() / 2.0, p.hover);
    }
    files::paint_refresh_glyph(
        ui.painter(),
        button.center(),
        5.8,
        0.0,
        if response.hovered() { p.text } else { p.muted },
    );
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("刷新设备列表")
        .clicked()
}

pub fn device_menu_row(
    ui: &mut egui::Ui,
    label: &str,
    status: &str,
    status_color: Color32,
    selected: bool,
    enabled: bool,
    disabled_reason: Option<&str>,
) -> egui::Response {
    let p = theme::live();
    let enabled = enabled && ui.is_enabled();
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), theme::DEVICE_MENU_ROW_HEIGHT),
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    if selected || (enabled && response.hovered()) {
        ui.painter().rect_filled(
            rect,
            theme::CONTROL_RADIUS,
            if selected {
                if response.hovered() {
                    p.active
                } else {
                    p.selected
                }
            } else {
                p.hover
            },
        );
    }
    let color = if selected {
        p.on_selected
    } else if enabled {
        p.text
    } else {
        p.muted
    };
    let center = rect.left_center() + vec2(19.0, -1.0);
    let stroke = Stroke::new(1.3, if selected { p.accent } else { p.muted });
    ui.painter().rect_stroke(
        egui::Rect::from_center_size(center, vec2(16.0, 11.0)),
        2.5,
        stroke,
        egui::StrokeKind::Inside,
    );
    ui.painter()
        .line_segment([center + vec2(0.0, 5.5), center + vec2(0.0, 8.5)], stroke);
    ui.painter()
        .line_segment([center + vec2(-4.0, 8.5), center + vec2(4.0, 8.5)], stroke);
    let status_width = if selected {
        16.0
    } else {
        ui.painter()
            .layout_no_wrap(
                status.into(),
                egui::FontId::proportional(theme::TINY),
                status_color,
            )
            .size()
            .x
    };
    let mut job = egui::text::LayoutJob::simple_singleline(
        label.into(),
        egui::FontId::proportional(theme::COMPACT_TEXT),
        color,
    );
    job.wrap.max_width = (rect.width() - 52.0 - status_width).max(0.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let text = ui.painter().layout_job(job);
    let elided = text.elided;
    ui.painter().galley(
        rect.left_center() + vec2(38.0, -text.size().y / 2.0),
        text,
        color,
    );
    if selected {
        let center = rect.right_center() - vec2(17.0, 0.0);
        ui.painter().add(egui::Shape::line(
            vec![
                center + vec2(-3.5, 0.0),
                center + vec2(-0.5, 3.0),
                center + vec2(4.5, -3.0),
            ],
            Stroke::new(1.6, p.accent),
        ));
    } else {
        ui.painter().text(
            rect.right_center() - vec2(10.0, 0.0),
            egui::Align2::RIGHT_CENTER,
            status,
            egui::FontId::proportional(theme::TINY),
            status_color,
        );
    }
    let response = if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    match (elided, disabled_reason) {
        (true, Some(reason)) => response.on_hover_text(format!("{label}\n{reason}")),
        (true, None) => response.on_hover_text(label),
        (false, Some(reason)) => response.on_hover_text(reason),
        (false, None) => response,
    }
}

pub fn configure(style: &mut egui::Style, height: f32) {
    let p = theme::live();
    theme::typography(style, height);
    style.drag_value_text_style = egui::TextStyle::Body;
    style.spacing.interact_size.y = height;
    style.spacing.button_padding = if height >= HEIGHT {
        vec2(16.0, 7.0)
    } else {
        vec2(10.0, 4.0)
    };
    style.visuals.extreme_bg_color = p.surface_high;
    style.visuals.override_text_color = Some(p.text);
    style.visuals.weak_text_color = Some(p.muted);
    style.visuals.selection.bg_fill = p.selected;
    style.visuals.selection.stroke = Stroke::new(1.2, p.accent);
    for widgets in [
        &mut style.visuals.widgets.inactive,
        &mut style.visuals.widgets.open,
    ] {
        widgets.bg_fill = p.surface_high;
        widgets.weak_bg_fill = p.surface_high;
        widgets.bg_stroke = Stroke::new(1.0, p.line);
        widgets.fg_stroke.color = p.text;
        widgets.corner_radius = theme::CONTROL_RADIUS.into();
    }
    let hovered = &mut style.visuals.widgets.hovered;
    hovered.bg_fill = p.hover;
    hovered.weak_bg_fill = hovered.bg_fill;
    hovered.bg_stroke = Stroke::new(1.0, p.outline);
    hovered.fg_stroke.color = p.text;
    hovered.corner_radius = theme::CONTROL_RADIUS.into();
    let active = &mut style.visuals.widgets.active;
    active.bg_fill = p.selected;
    active.weak_bg_fill = p.active;
    active.bg_stroke = Stroke::new(1.2, p.accent);
    active.fg_stroke.color = p.on_selected;
    active.corner_radius = theme::CONTROL_RADIUS.into();
}

pub fn dialog_frame() -> egui::Frame {
    let p = theme::live();
    egui::Frame::new()
        .fill(p.surface_high)
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(theme::DIALOG_RADIUS)
        .inner_margin(egui::Margin::same(theme::DIALOG_MARGIN))
}

/// Release text is displayed locally; it never loads remote images or HTML.
pub(crate) fn release_notes(ui: &mut egui::Ui, notes: &str) {
    let p = theme::live();
    if notes.trim().is_empty() {
        ui.label(RichText::new("此版本未提供更新说明，可前往发布页查看。").color(p.muted));
        return;
    }
    for line in notes.lines() {
        let line = line.trim_end();
        if line.is_empty() {
            ui.add_space(6.0);
            continue;
        }
        let heading = line.trim_start_matches('#');
        if heading.len() != line.len() && heading.starts_with(' ') {
            ui.add(
                egui::Label::new(
                    RichText::new(heading.trim())
                        .strong()
                        .size(theme::BODY)
                        .color(p.text),
                )
                .wrap()
                .selectable(true),
            );
        } else if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            ui.horizontal_top(|ui| {
                ui.label(RichText::new("•").color(p.muted));
                ui.add(egui::Label::new(RichText::new(item).color(p.text)).wrap().selectable(true));
            });
        } else {
            ui.add(egui::Label::new(RichText::new(line).color(p.text)).wrap().selectable(true));
        }
    }
}

pub fn primary(label: &str) -> StyledButton<'_> {
    StyledButton {
        label,
        tone: StyledTone::Primary,
        centered: false,
        min_size: vec2(64.0, HEIGHT),
        truncate: false,
        text_size: None,
    }
}

pub fn danger(label: &str) -> StyledButton<'_> {
    StyledButton {
        label,
        tone: StyledTone::Danger,
        centered: false,
        min_size: vec2(64.0, HEIGHT),
        truncate: false,
        text_size: None,
    }
}

pub(crate) fn centered_button(label: &str) -> egui::Button<'_> {
    egui::Button::new((egui::Atom::grow(), label, egui::Atom::grow()))
        .gap(0.0)
        .corner_radius(theme::PILL_RADIUS)
        .min_size(vec2(72.0, theme::CONTROL_HEIGHT))
}

pub(crate) fn centered_primary(label: &str) -> StyledButton<'_> {
    StyledButton {
        label,
        tone: StyledTone::Primary,
        centered: true,
        min_size: vec2(64.0, HEIGHT),
        truncate: false,
        text_size: None,
    }
}

pub(crate) fn section_frame() -> egui::Frame {
    let p = theme::live();
    egui::Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.line.gamma_multiply(0.75)))
        .corner_radius(theme::PANEL_RADIUS)
}

pub(crate) fn visibility_button(ui: &mut egui::Ui, visible: &mut bool) -> egui::Response {
    let p = theme::live();
    let (_, response) = icon_button_area(ui, HEIGHT);
    let hint = if *visible {
        "隐藏验证码"
    } else {
        "显示验证码"
    };
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), hint));
    if response.clicked() {
        *visible = !*visible;
    }
    let center = response.rect.center();
    let color = if !ui.is_enabled() {
        p.disabled
    } else if response.hovered() || response.has_focus() {
        p.text
    } else {
        p.muted
    };
    let stroke = Stroke::new(theme::ICON_STROKE, color);
    let points = [
        (-9., 0.),
        (-5., -5.),
        (0., -6.),
        (5., -5.),
        (9., 0.),
        (5., 5.),
        (0., 6.),
        (-5., 5.),
    ]
    .map(|(x, y)| center + vec2(x, y))
    .to_vec();
    ui.painter().add(egui::Shape::closed_line(points, stroke));
    ui.painter().circle_stroke(center, 2.5, stroke);
    if !*visible {
        ui.painter()
            .line_segment([center + vec2(-8., 8.), center + vec2(8., -8.)], stroke);
    }
    response.on_hover_text(hint).on_disabled_hover_text(hint)
}

/// A full button target with a vector chevron, independent of font glyphs.
pub fn back_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let p = theme::live();
    let text =
        ui.painter()
            .layout_no_wrap(label.into(), egui::FontId::proportional(theme::BODY), p.text);
    let (rect, response) =
        ui.allocate_exact_size(vec2(text.size().x + 48.0, HEIGHT), egui::Sense::click());
    let enabled = ui.is_enabled();
    let response = if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    if enabled
        && (response.hovered() || response.is_pointer_button_down_on() || response.has_focus())
    {
        let fill = if response.is_pointer_button_down_on() {
            p.active
        } else {
            p.hover
        };
        let stroke = if response.has_focus() {
            Stroke::new(1.0, p.accent)
        } else {
            Stroke::NONE
        };
        ui.painter().rect(
            rect,
            rect.height() / 2.0,
            fill,
            stroke,
            egui::StrokeKind::Inside,
        );
    }
    let center = rect.left_center() + vec2(18.0, 0.0);
    let color = if !enabled {
        p.disabled
    } else if response.hovered() || response.is_pointer_button_down_on() {
        p.text
    } else {
        p.muted
    };
    ui.painter().add(egui::Shape::line(
        vec![
            center + vec2(3.0, -5.0),
            center + vec2(-2.0, 0.0),
            center + vec2(3.0, 5.0),
        ],
        Stroke::new(theme::ICON_STROKE, color),
    ));
    ui.painter().galley(
        rect.left_center() + vec2(34.0, -text.size().y / 2.0),
        text,
        if enabled { p.text } else { p.disabled },
    );
    response.on_hover_text("返回上一页（Esc）")
}

pub fn paint_close(painter: &egui::Painter, rect: egui::Rect, color: Color32) {
    let center = rect.center();
    let stroke = Stroke::new(1.4, color);
    for sign in [-1.0, 1.0] {
        painter.line_segment(
            [
                center + vec2(-4.5, -4.5 * sign),
                center + vec2(4.5, 4.5 * sign),
            ],
            stroke,
        );
    }
}

pub(crate) fn edit_button(ui: &mut egui::Ui, hint: &str, size: f32) -> egui::Response {
    let p = theme::live();
    let (rect, response) = icon_button_area(ui, size);
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), hint));
    let center = rect.center();
    let color = if !ui.is_enabled() {
        p.disabled
    } else if response.hovered() {
        p.text
    } else {
        p.muted
    };
    let stroke = Stroke::new(theme::ICON_STROKE, color);
    ui.painter().add(egui::Shape::closed_line(
        vec![
            center + vec2(-6.0, 6.0),
            center + vec2(-5.0, 1.0),
            center + vec2(2.0, -6.0),
            center + vec2(6.0, -2.0),
            center + vec2(-1.0, 5.0),
        ],
        stroke,
    ));
    ui.painter()
        .line_segment([center + vec2(0.0, -4.0), center + vec2(4.0, 0.0)], stroke);
    response.on_hover_text(hint).on_disabled_hover_text(hint)
}

pub(crate) fn icon_button_area(ui: &mut egui::Ui, size: f32) -> (egui::Rect, egui::Response) {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), egui::Sense::click());
    let visuals = ui.style().interact(&response);
    if ui.is_enabled()
        && (response.hovered() || response.is_pointer_button_down_on() || response.has_focus())
    {
        ui.painter().rect(
            rect,
            size / 2.0,
            visuals.weak_bg_fill,
            if response.has_focus() {
                visuals.bg_stroke
            } else {
                Stroke::NONE
            },
            egui::StrokeKind::Inside,
        );
    }
    (
        rect,
        response.on_hover_cursor(egui::CursorIcon::PointingHand),
    )
}

/// An unobtrusive button with the same hover/pressed states as icon controls.
pub(crate) fn value_button(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    label: impl Into<egui::WidgetText>,
) -> egui::Response {
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(0.0, 0.0);
        let disabled = &mut ui.visuals_mut().widgets.noninteractive;
        disabled.weak_bg_fill = Color32::TRANSPARENT;
        disabled.bg_fill = Color32::TRANSPARENT;
        disabled.bg_stroke = Stroke::NONE;
        let inactive = &mut ui.visuals_mut().widgets.inactive;
        inactive.weak_bg_fill = Color32::TRANSPARENT;
        inactive.bg_fill = Color32::TRANSPARENT;
        inactive.bg_stroke = Stroke::NONE;
        ui.add_sized(
            size,
            egui::Button::new((label.into(), egui::Atom::grow())).gap(0.0),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
    })
    .inner
}

pub fn paint_back_chevron(painter: &egui::Painter, rect: egui::Rect, color: Color32) {
    let center = rect.center();
    let stroke = Stroke::new(1.4, color);
    painter.add(egui::Shape::line(
        vec![
            center + vec2(2.5, -5.0),
            center + vec2(-2.5, 0.0),
            center + vec2(2.5, 5.0),
        ],
        stroke,
    ));
}

pub fn back_icon_button(ui: &mut egui::Ui, hint: &str, size: f32) -> egui::Response {
    let p = theme::live();
    let (rect, response) = icon_button_area(ui, size);
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), hint));
    paint_back_chevron(
        ui.painter(),
        rect,
        if !ui.is_enabled() {
            p.disabled
        } else if response.hovered() {
            p.text
        } else {
            p.muted
        },
    );
    response.on_hover_text(hint).on_disabled_hover_text(hint)
}

pub fn close_button(ui: &mut egui::Ui, hint: &str, size: f32) -> egui::Response {
    let p = theme::live();
    let (rect, response) = icon_button_area(ui, size);
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), hint));
    paint_close(
        ui.painter(),
        rect,
        if !ui.is_enabled() {
            p.disabled
        } else if response.hovered() {
            p.text
        } else {
            p.muted
        },
    );
    response.on_hover_text(hint).on_disabled_hover_text(hint)
}

pub(crate) fn audio_output_button(ui: &mut egui::Ui, hint: &str, size: f32) -> egui::Response {
    audio_output_button_highlighted(ui, hint, size, false)
}

pub(crate) fn audio_output_button_highlighted(
    ui: &mut egui::Ui,
    hint: &str,
    size: f32,
    selected: bool,
) -> egui::Response {
    let p = theme::live();
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), egui::Sense::click());
    if ui.is_enabled() && (selected || response.hovered() || response.is_pointer_button_down_on()) {
        ui.painter().rect_filled(
            rect,
            size / 2.0,
            if selected {
                p.selected
            } else if response.is_pointer_button_down_on() {
                p.active
            } else {
                p.hover
            },
        );
    }
    let response = if ui.is_enabled() {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), hint));
    let color = if !ui.is_enabled() {
        p.disabled
    } else if selected {
        p.on_selected
    } else if response.hovered() {
        p.text
    } else {
        p.muted
    };
    paint_headphones(ui.painter(), rect, color);
    response.on_hover_text(hint)
}

pub(crate) fn paint_headphones(painter: &egui::Painter, rect: egui::Rect, color: Color32) {
    let center = rect.center();
    let stroke = Stroke::new(1.55, color);
    let band = (0..=20)
        .map(|step| {
            let angle = std::f32::consts::PI * (1.0 + step as f32 / 20.0);
            center + vec2(6.0 * angle.cos(), 6.0 * angle.sin() - 0.6)
        })
        .collect();
    painter.add(egui::Shape::line(band, stroke));
    for x in [-5.8, 5.8] {
        painter.rect_stroke(
            egui::Rect::from_center_size(center + vec2(x, 2.8), vec2(3.6, 6.4)),
            1.6,
            stroke,
            egui::StrokeKind::Middle,
        );
    }
}

/// Compact display tabs for the viewer caption (MD3 tonal pill style).
pub fn screen_tab(
    ui: &mut egui::Ui,
    label: &str,
    tooltip: &str,
    selected: bool,
    pending: bool,
    draggable: bool,
    close_label: Option<&str>,
) -> (egui::Response, bool) {
    let p = theme::live();
    let closable = close_label.is_some();
    let font = egui::FontId::proportional(theme::SMALL);
    let color = if selected { p.on_selected } else { p.muted };
    let text = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), color);
    let width =
        (text.size().x + 48.0).clamp(theme::SCREEN_TAB_MIN_WIDTH, theme::SCREEN_TAB_MAX_WIDTH);
    let (rect, layout) =
        ui.allocate_exact_size(vec2(width, theme::SCREEN_TAB_HEIGHT), egui::Sense::hover());
    let close_rect =
        egui::Rect::from_center_size(rect.left_center() + vec2(16.0, 0.0), vec2(22.0, 22.0));
    let body = if closable {
        egui::Rect::from_min_max(rect.min + vec2(28.0, 0.0), rect.max)
    } else {
        rect
    };
    let response = ui
        .interact(
            body,
            layout.id.with("body"),
            if draggable {
                egui::Sense::click_and_drag()
            } else {
                egui::Sense::click()
            },
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let close = closable.then(|| {
        ui.interact(close_rect, layout.id.with("close"), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
    });
    let hovered = layout.contains_pointer()
        || response.hovered()
        || close.as_ref().is_some_and(|r| r.hovered());
    let radius = rect.height() / 2.0;
    if selected || hovered {
        ui.painter().rect_filled(
            rect,
            radius,
            if selected {
                if hovered { p.active } else { p.selected }
            } else {
                p.hover
            },
        );
    }
    if selected {
        ui.painter().rect_stroke(
            rect,
            radius,
            Stroke::new(1.0, p.accent.gamma_multiply(0.35)),
            egui::StrokeKind::Inside,
        );
    }
    if let Some(close) = close
        .as_ref()
        .filter(|r| hovered || r.has_focus() || r.is_pointer_button_down_on())
    {
        if close.hovered() || close.has_focus() {
            ui.painter()
                .rect_filled(close_rect, close_rect.height() / 2.0, p.hover);
        }
        paint_close(
            ui.painter(),
            close_rect,
            if close.hovered() { p.text } else { p.muted },
        );
    } else {
        let center = rect.left_center() + vec2(16.0, -1.0);
        let icon = egui::Rect::from_center_size(center, vec2(13.6, 9.6));
        let stroke = Stroke::new(1.45, if selected { p.accent } else { p.muted });
        ui.painter()
            .rect_stroke(icon, 2.4, stroke, egui::StrokeKind::Inside);
        ui.painter()
            .line_segment([center + vec2(0.0, 4.4), center + vec2(0.0, 7.0)], stroke);
        ui.painter()
            .line_segment([center + vec2(-3.6, 7.0), center + vec2(3.6, 7.0)], stroke);
    }
    let mut job = egui::text::LayoutJob::simple(label.to_owned(), font, color, width - 48.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let text = ui.fonts_mut(|fonts| fonts.layout_job(job));
    ui.painter().galley(
        rect.left_center() + vec2(30.0, -text.size().y / 2.0),
        text,
        color,
    );
    if pending {
        let center = rect.right_center() - vec2(11.0, 0.0);
        let angle = ui.input(|i| i.time) as f32 * 5.0;
        ui.painter()
            .circle_stroke(center, 3.5, Stroke::new(1.0, p.line));
        ui.painter()
            .circle_filled(center + vec2(angle.cos(), angle.sin()) * 3.5, 1.3, p.accent);
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(33));
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, ui.is_enabled(), selected, label)
    });
    let mut response = if tooltip.is_empty() {
        response
    } else {
        response.on_hover_text(tooltip)
    };
    let mut closed = false;
    if let Some(close) = close {
        let close_text = close_label.unwrap_or("关闭");
        closed = close.clicked();
        close.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), close_text)
        });
        let close = close.on_hover_text(close_text);
        // Union after per-zone tooltips so right-click context_menu covers the
        // full tab while hovering the close button never shows dual tooltips.
        response = response.union(close);
    }
    (response, closed)
}

pub fn screen_add(ui: &mut egui::Ui, enabled: bool) -> egui::Response {
    let p = theme::live();
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, response) = ui.allocate_exact_size(
            vec2(theme::SCREEN_TAB_HEIGHT, theme::SCREEN_TAB_HEIGHT),
            if enabled {
                egui::Sense::click()
            } else {
                egui::Sense::hover()
            },
        );
        let response = if enabled {
            response.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            response
        };
        if response.hovered() && enabled {
            ui.painter()
                .rect_filled(rect, rect.height() / 2.0, p.hover);
        }
        let stroke = Stroke::new(
            theme::ICON_STROKE,
            if !enabled {
                p.disabled
            } else if response.hovered() {
                p.text
            } else {
                p.muted
            },
        );
        let center = rect.center();
        ui.painter()
            .line_segment([center - vec2(4.5, 0.0), center + vec2(4.5, 0.0)], stroke);
        ui.painter()
            .line_segment([center - vec2(0.0, 4.5), center + vec2(0.0, 4.5)], stroke);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, "添加虚拟屏")
        });
        if enabled {
            response.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            response
        }
    })
    .inner
}

/// Shared viewer popover switch row.
pub(crate) fn switch_row(ui: &mut egui::Ui, label: &str, value: &mut bool) -> egui::Response {
    let p = theme::live();
    let enabled = ui.is_enabled();
    let (row, mut response) = ui.allocate_exact_size(
        vec2(ui.available_width(), theme::MENU_HEIGHT),
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    if enabled {
        response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.clicked() {
            *value = !*value;
            response.mark_changed();
        }
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, enabled, *value, label)
    });
    if enabled && response.hovered() {
        ui.painter().rect_filled(row, theme::CONTROL_RADIUS, p.hover);
    }
    ui.painter().text(
        row.left_center() + vec2(10.0, 0.0),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(theme::COMPACT_TEXT),
        if enabled { p.text } else { p.disabled },
    );
    let size = theme::COMPACT_SWITCH_SIZE;
    let rect =
        egui::Rect::from_center_size(row.right_center() - vec2(8.0 + size.x / 2.0, 0.0), size);
    paint_switch_animated(
        ui,
        rect,
        ui.ctx().animate_bool_responsive(response.id, *value),
        enabled && (response.hovered() || response.has_focus()),
    );
    response
}

/// Standard viewer menu row, shared by setting pages and cascading submenus.
pub fn menu_row(
    ui: &mut egui::Ui,
    label: &str,
    detail: &str,
    selected: Option<bool>,
    enabled: bool,
    more: bool,
) -> egui::Response {
    menu_row_highlighted(ui, label, detail, selected, enabled, more, false)
}

/// Viewer menu row with optional `submenu_open` highlight for cascading parent items.
pub fn menu_row_highlighted(
    ui: &mut egui::Ui,
    label: &str,
    detail: &str,
    selected: Option<bool>,
    enabled: bool,
    more: bool,
    submenu_open: bool,
) -> egui::Response {
    let p = theme::live();
    let enabled = enabled && ui.is_enabled();
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), theme::MENU_HEIGHT),
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    response.widget_info(|| {
        if let Some(is_selected) = selected {
            egui::WidgetInfo::selected(egui::WidgetType::Button, enabled, is_selected, label)
        } else {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label)
        }
    });
    let highlighted = selected == Some(true) || submenu_open;
    if highlighted || (response.hovered() && enabled) {
        ui.painter().rect_filled(
            rect,
            theme::CONTROL_RADIUS,
            if selected == Some(true) {
                p.selected
            } else if submenu_open {
                p.active
            } else {
                p.hover
            },
        );
    }
    let color = if selected == Some(true) || submenu_open {
        p.on_selected
    } else if enabled {
        p.text
    } else {
        p.disabled
    };
    if selected == Some(true) {
        let origin = rect.left_center() + vec2(13.0, 0.0);
        let stroke = Stroke::new(1.6, p.accent);
        ui.painter()
            .line_segment([origin + vec2(-3.0, 0.0), origin + vec2(-0.5, 2.5)], stroke);
        ui.painter()
            .line_segment([origin + vec2(-0.5, 2.5), origin + vec2(4.5, -3.0)], stroke);
    }
    let label_left = rect.left() + if selected.is_some() { 28.0 } else { 10.0 };
    let detail_color = if selected == Some(true) || submenu_open {
        p.on_selected.gamma_multiply(0.82)
    } else if enabled {
        p.muted
    } else {
        p.disabled
    };
    let mut detail_job = egui::text::LayoutJob::simple_singleline(
        detail.to_owned(),
        egui::FontId::proportional(theme::SMALL),
        detail_color,
    );
    detail_job.wrap.max_width = rect.width() * 0.5;
    detail_job.wrap.max_rows = 1;
    detail_job.wrap.break_anywhere = true;
    let detail_galley = ui.painter().layout_job(detail_job);
    let detail_width = detail_galley.size().x;
    let label_width =
        (rect.right() - label_left - detail_width - if more { 36.0 } else { 20.0 }).max(0.0);
    let mut job = egui::text::LayoutJob::simple_singleline(
        label.to_owned(),
        egui::FontId::proportional(theme::COMPACT_TEXT),
        color,
    );
    job.wrap.max_width = label_width;
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(
        egui::pos2(label_left, rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
    ui.painter().galley(
        rect.right_center()
            - vec2(
                (if more { 26.0 } else { 10.0 }) + detail_width,
                detail_galley.size().y / 2.0,
            ),
        detail_galley,
        detail_color,
    );
    if more {
        let center = rect.right_center() - vec2(12.0, 0.0);
        let arrow_color = if submenu_open { p.accent } else { detail_color };
        let stroke = Stroke::new(1.3, arrow_color);
        ui.painter()
            .line_segment([center + vec2(-2.0, -3.5), center + vec2(1.8, 0.0)], stroke);
        ui.painter()
            .line_segment([center + vec2(1.8, 0.0), center + vec2(-2.0, 3.5)], stroke);
    }
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

pub fn secondary(label: &str) -> egui::Button<'_> {
    egui::Button::new(label)
        .corner_radius(theme::PILL_RADIUS)
        .min_size(vec2(72.0, HEIGHT))
}

/// Transient status and optional action share a fixed row without moving the form.
pub(crate) fn status_row(
    ui: &mut egui::Ui,
    message: &str,
    color: Color32,
    action: Option<&str>,
) -> bool {
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), egui::Sense::hover());
    let mut row = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    let clicked = action.is_some_and(|label| row.add(secondary(label)).clicked());
    row.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.add(egui::Label::new(RichText::new(message).color(color)).truncate());
    });
    clicked
}

/// Keep setting edits inside the same menu row, without adding a button footer.
pub fn setting_row(
    ui: &mut egui::Ui,
    label: &str,
    detail: &str,
    edited: bool,
    pending: bool,
) -> (egui::Response, bool, bool) {
    let (rect, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), theme::MENU_HEIGHT),
        egui::Sense::hover(),
    );
    let actions_width = if edited || pending {
        2.0 * COMPACT_HEIGHT + 4.0
    } else {
        0.0
    };
    let mut row = ui.new_child(egui::UiBuilder::new().id_salt(("setting", label)).max_rect(
        egui::Rect::from_min_max(rect.min, rect.right_bottom() - vec2(actions_width, 0.0)),
    ));
    let response = menu_row(&mut row, label, detail, None, true, !edited && !pending);
    if !edited && !pending {
        return (response, false, false);
    }
    let mut actions = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("setting-actions", label))
            .max_rect(egui::Rect::from_min_max(
                rect.right_top() - vec2(actions_width, 0.0),
                rect.max,
            ))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    actions.spacing_mut().item_spacing.x = 4.0;
    let cancel = close_button(
        &mut actions,
        &if edited {
            format!("撤销{label}修改")
        } else {
            "停止等待，不会撤回已发送的修改".into()
        },
        COMPACT_HEIGHT,
    )
    .clicked();
    let apply = if edited {
        let p = theme::live();
        let (apply_rect, response) =
            actions.allocate_exact_size(vec2(COMPACT_HEIGHT, COMPACT_HEIGHT), egui::Sense::click());
        let enabled = actions.is_enabled();
        let response = if enabled {
            response.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            response
        };
        let fill = if !enabled {
            p.surface
        } else if response.is_pointer_button_down_on() {
            p.active
        } else if response.hovered() {
            p.hover
        } else {
            p.selected
        };
        let stroke = if enabled && (response.hovered() || response.has_focus()) {
            Stroke::new(1.0, p.accent)
        } else {
            Stroke::NONE
        };
        actions.painter().rect(
            apply_rect,
            apply_rect.height() / 2.0,
            fill,
            stroke,
            egui::StrokeKind::Inside,
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, format!("应用{label}"))
        });
        let center = apply_rect.center();
        actions.painter().line(
            vec![
                center + vec2(-4.0, 0.0),
                center + vec2(-1.0, 3.0),
                center + vec2(5.0, -3.0),
            ],
            Stroke::new(1.6, if enabled { p.accent } else { p.disabled }),
        );
        response.on_hover_text(format!("应用{label}")).clicked()
    } else {
        actions.add_sized(
            vec2(COMPACT_HEIGHT, COMPACT_HEIGHT),
            egui::Spinner::new().size(16.0).color(theme::live().accent),
        );
        false
    };
    (response, apply, cancel)
}
#[cfg_attr(not(windows), allow(dead_code))]
mod annotation;
#[cfg_attr(not(windows), allow(dead_code))]
mod annotation_color;
// The caption icon renders on both platforms; the panel widgets are driven by
// the Windows viewer only.
pub(crate) use annotation::AnnotationIcon;
#[cfg(windows)]
pub(crate) use annotation::{
    annotation_board, annotation_button, annotation_clear_dialog, annotation_color,
    annotation_frame, annotation_header, annotation_tool_button, annotation_tool_frame,
    annotation_width,
};

mod task_status;
pub(crate) use task_status::task_button_progress;
