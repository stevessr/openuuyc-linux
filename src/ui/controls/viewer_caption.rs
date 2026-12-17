//! Shared icons and interaction states for the player caption.
use crate::ui::theme;

pub(crate) fn viewer_fullscreen_handle(ui: &mut egui::Ui) -> (egui::Response, egui::Rect) {
    let p = theme::live();
    let (hit_rect, response) = ui.allocate_exact_size(
        theme::VIEWER_FULLSCREEN_HANDLE_HIT_SIZE,
        egui::Sense::click(),
    );
    let line = egui::Rect::from_center_size(
        egui::pos2(
            hit_rect.center().x,
            hit_rect.top() + theme::VIEWER_FULLSCREEN_HANDLE_CENTER_Y,
        ),
        theme::VIEWER_FULLSCREEN_HANDLE_SIZE,
    );
    let hovered = response.hovered()
        && ui.input(|i| i.pointer.hover_pos().is_some_and(|pt| hit_rect.contains(pt)));
    // A dark outline keeps the small handle legible over bright desktop content.
    ui.painter().rect(
        line,
        theme::CONTROL_RADIUS,
        if hovered { p.accent } else { p.muted },
        egui::Stroke::new(1.0, p.scrim),
        egui::StrokeKind::Outside,
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), "展开全屏操作栏")
    });
    (response.on_hover_cursor(egui::CursorIcon::PointingHand), hit_rect)
}

#[derive(Clone, Copy)]
pub(crate) enum ViewerCaptionIcon {
    Plugins,
    Annotation,
    OneToOne,
    Fullscreen,
    ExitFullscreen,
    Mouse,
    Microphone,
    Clipboard,
    Privacy,
    Quality,
    Minimize,
    Maximize,
    Restore,
    Close,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ViewerCaptionState {
    Off,
    Standby { warning: bool },
    Active,
}

pub(crate) fn viewer_caption_button(
    ui: &mut egui::Ui,
    icon: ViewerCaptionIcon,
    selected: bool,
    tooltip: &str,
) -> egui::Response {
    viewer_caption_button_state(
        ui,
        icon,
        if selected {
            ViewerCaptionState::Active
        } else {
            ViewerCaptionState::Off
        },
        tooltip,
    )
}

pub(crate) fn viewer_caption_button_state(
    ui: &mut egui::Ui,
    icon: ViewerCaptionIcon,
    state: ViewerCaptionState,
    tooltip: &str,
) -> egui::Response {
    let p = theme::live();
    let (rect, response) = ui.allocate_exact_size(
        egui::Vec2::splat(theme::VIEWER_CAPTION_BUTTON),
        egui::Sense::click(),
    );
    let fill = if !ui.is_enabled() {
        egui::Color32::TRANSPARENT
    } else if matches!(icon, ViewerCaptionIcon::Close) && response.hovered() {
        p.danger_fill
    } else if matches!(state, ViewerCaptionState::Active) {
        if response.hovered() {
            p.active
        } else {
            p.selected
        }
    } else if response.hovered() {
        p.hover
    } else {
        egui::Color32::TRANSPARENT
    };
    let radius = rect.height().min(rect.width()) / 2.0;
    ui.painter().rect_filled(rect, radius, fill);
    if ui.is_enabled() {
        match state {
            ViewerCaptionState::Active if !matches!(icon, ViewerCaptionIcon::Close) => {
                ui.painter().rect_stroke(
                    rect,
                    radius,
                    egui::Stroke::new(1.0, p.accent.gamma_multiply(0.45)),
                    egui::StrokeKind::Inside,
                );
            }
            ViewerCaptionState::Standby { warning } => {
                ui.painter().rect_stroke(
                    rect.shrink(0.5),
                    radius,
                    egui::Stroke::new(1.0, if warning { theme::AMBER } else { p.accent }),
                    egui::StrokeKind::Inside,
                );
            }
            _ => {}
        }
    }
    let color = if !ui.is_enabled() {
        p.disabled
    } else if matches!(icon, ViewerCaptionIcon::Close) && response.hovered() {
        p.on_danger
    } else if matches!(state, ViewerCaptionState::Active) {
        p.on_selected
    } else if matches!(state, ViewerCaptionState::Standby { warning: true }) {
        theme::AMBER
    } else if matches!(state, ViewerCaptionState::Standby { warning: false }) || response.hovered()
    {
        p.text
    } else {
        p.muted
    };
    paint_caption_icon(ui.painter(), rect, icon, color);
    if ui.is_enabled()
        && let ViewerCaptionState::Standby { warning } = state
    {
        ui.painter().circle_filled(
            rect.right_top() + egui::vec2(-5.0, 5.0),
            2.0,
            if warning { theme::AMBER } else { p.accent },
        );
    }
    let response = if ui.is_enabled() {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };
    let accessible_label = if tooltip.is_empty() {
        match icon {
            ViewerCaptionIcon::Minimize => "最小化",
            ViewerCaptionIcon::Maximize => "最大化",
            ViewerCaptionIcon::Restore => "还原",
            ViewerCaptionIcon::Fullscreen => "全屏",
            ViewerCaptionIcon::ExitFullscreen => "退出全屏",
            ViewerCaptionIcon::Close => "关闭",
            _ => "窗口操作",
        }
    } else {
        tooltip
    };
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), accessible_label)
    });
    if tooltip.is_empty() {
        response
    } else {
        response.on_hover_text(tooltip)
    }
}

/// Material Design 3 circular tonal refresh button for viewer captions, aligned
/// with screen tabs and featuring a smooth 360-degree spin animation on click.
pub(crate) fn viewer_refresh_button(
    ui: &mut egui::Ui,
    enabled: bool,
    tooltip: &str,
) -> egui::Response {
    let p = theme::live();
    let size = egui::Vec2::splat(theme::VIEWER_CAPTION_BUTTON);
    let (rect, response) = ui.allocate_exact_size(
        size,
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    let spin_key = response.id.with("refresh-spin-started");
    let now = ui.input(|i| i.time);
    if enabled && response.clicked() {
        ui.ctx().data_mut(|d| d.insert_temp(spin_key, now));
    }
    let started: Option<f64> = ui.ctx().data(|d| d.get_temp(spin_key));
    let (rotation, spinning) = if let Some(t0) = started {
        let elapsed = (now - t0) as f32;
        let duration = 0.48_f32;
        if elapsed >= 0.0 && elapsed < duration {
            let u = (elapsed / duration).clamp(0.0, 1.0);
            let eased = 1.0 - (1.0 - u).powi(3);
            ui.ctx().request_repaint();
            (eased * std::f32::consts::TAU, true)
        } else {
            ui.ctx().data_mut(|d| d.remove::<f64>(spin_key));
            (0.0, false)
        }
    } else {
        (0.0, false)
    };

    let radius = rect.height() / 2.0;
    let fill = if !enabled {
        egui::Color32::TRANSPARENT
    } else if spinning {
        p.selected
    } else if response.is_pointer_button_down_on() {
        p.active
    } else if response.hovered() {
        p.hover
    } else {
        p.surface
    };
    ui.painter().rect_filled(rect, radius, fill);
    if enabled {
        ui.painter().rect_stroke(
            rect,
            radius,
            egui::Stroke::new(
                1.0,
                if spinning {
                    p.accent.gamma_multiply(0.55)
                } else if response.hovered() {
                    p.outline.gamma_multiply(0.6)
                } else {
                    p.line.gamma_multiply(0.75)
                },
            ),
            egui::StrokeKind::Inside,
        );
    }
    let color = if !enabled {
        p.disabled
    } else if spinning {
        p.on_selected
    } else if response.hovered() {
        p.text
    } else {
        p.muted
    };
    super::files::paint_refresh_glyph(ui.painter(), rect.center(), 6.3, rotation, color);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, tooltip));
    let response = if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };
    response.on_hover_text(tooltip)
}

fn paint_caption_icon(
    painter: &egui::Painter,
    rect: egui::Rect,
    icon: ViewerCaptionIcon,
    color: egui::Color32,
) {
    let center = rect.center();
    let stroke = egui::Stroke::new(1.55, color);
    match icon {
        ViewerCaptionIcon::Microphone => {
            // Material Symbols Rounded `mic`: smooth capsule + semicircular cradle + stem
            painter.rect_stroke(
                egui::Rect::from_center_size(
                    center + egui::vec2(0.0, -3.2),
                    egui::vec2(5.8, 9.2),
                ),
                2.9,
                stroke,
                egui::StrokeKind::Inside,
            );
            let cradle: Vec<egui::Pos2> = (0..=16)
                .map(|i| {
                    let a = std::f32::consts::PI * (i as f32 / 16.0);
                    center + egui::vec2(-5.4 * a.cos(), -1.5 + 5.4 * a.sin())
                })
                .collect();
            painter.add(egui::Shape::line(cradle, stroke));
            painter.line_segment(
                [center + egui::vec2(0.0, 3.9), center + egui::vec2(0.0, 7.2)],
                stroke,
            );
            painter.line_segment(
                [
                    center + egui::vec2(-3.6, 7.2),
                    center + egui::vec2(3.6, 7.2),
                ],
                stroke,
            );
        }
        ViewerCaptionIcon::Annotation => super::annotation::paint_annotation_icon(
            painter,
            egui::Rect::from_center_size(center, egui::vec2(16., 16.)),
            super::AnnotationIcon::Pen,
            color,
        ),
        ViewerCaptionIcon::Plugins => crate::plugins::paint_plugin_icon(painter, rect, color),
        ViewerCaptionIcon::OneToOne => {
            // Material Symbols Rounded `center_focus_strong` / 1:1 frame
            for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let corner = center + egui::vec2(x * 6.5, y * 5.8);
                painter.line(
                    vec![
                        corner - egui::vec2(x * 3.8, 0.0),
                        corner,
                        corner - egui::vec2(0.0, y * 3.6),
                    ],
                    stroke,
                );
            }
            painter.circle_filled(center, 2.1, color);
        }
        ViewerCaptionIcon::Mouse => {
            // Material Symbols Rounded `mouse`: sleek pill silhouette + scroll wheel capsule
            let body = egui::Rect::from_center_size(center, egui::vec2(11.4, 15.6));
            painter.rect_stroke(body, 5.7, stroke, egui::StrokeKind::Inside);
            painter.rect_filled(
                egui::Rect::from_center_size(center + egui::vec2(0.0, -3.2), egui::vec2(2.0, 4.2)),
                1.0,
                color,
            );
        }
        ViewerCaptionIcon::Clipboard => {
            // Material Symbols Rounded `assignment` / `content_paste`: rounded board + clip + lines
            let board =
                egui::Rect::from_center_size(center + egui::vec2(0.0, 1.2), egui::vec2(11.6, 13.4));
            painter.rect_stroke(board, 2.5, stroke, egui::StrokeKind::Inside);
            let clip = egui::Rect::from_center_size(
                egui::pos2(center.x, board.top() + 0.4),
                egui::vec2(5.8, 3.0),
            );
            painter.rect_filled(clip, 1.5, color);
            let inner = egui::Stroke::new(1.3, color);
            painter.line_segment(
                [center + egui::vec2(-2.8, 0.6), center + egui::vec2(2.8, 0.6)],
                inner,
            );
            painter.line_segment(
                [center + egui::vec2(-2.8, 3.8), center + egui::vec2(1.4, 3.8)],
                inner,
            );
        }
        ViewerCaptionIcon::Privacy => {
            // Crisp shield silhouette + hidden eye slash representing Privacy Screen & Security.
            painter.add(egui::Shape::closed_line(
                vec![
                    center + egui::vec2(0.0, -7.5),
                    center + egui::vec2(6.5, -4.8),
                    center + egui::vec2(5.5, 2.2),
                    center + egui::vec2(0.0, 7.5),
                    center + egui::vec2(-5.5, 2.2),
                    center + egui::vec2(-6.5, -4.8),
                ],
                stroke,
            ));
            painter.circle_stroke(center + egui::vec2(0.0, -0.3), 2.2, stroke);
            painter.line_segment(
                [
                    center + egui::vec2(-3.6, 3.3),
                    center + egui::vec2(3.6, -3.9),
                ],
                stroke,
            );
        }
        ViewerCaptionIcon::Quality => {
            // Material Symbols Rounded `tune`: split tracks around crisp ringed slider knobs
            let knob_r = 2.3;
            for (offset, knob_x) in [(-4.8_f32, -2.6_f32), (0.0, 3.2), (4.8, -0.8)] {
                let y = center.y + offset;
                let lx = center.x - 6.8;
                let rx = center.x + 6.8;
                let kx = center.x + knob_x;
                if kx - knob_r - 0.8 > lx {
                    painter.line_segment([egui::pos2(lx, y), egui::pos2(kx - knob_r - 0.5, y)], stroke);
                }
                if kx + knob_r + 0.8 < rx {
                    painter.line_segment([egui::pos2(kx + knob_r + 0.5, y), egui::pos2(rx, y)], stroke);
                }
                painter.circle_stroke(egui::pos2(kx, y), knob_r, stroke);
            }
        }
        ViewerCaptionIcon::Fullscreen | ViewerCaptionIcon::ExitFullscreen => {
            let exiting = matches!(icon, ViewerCaptionIcon::ExitFullscreen);
            let (distance, direction) = if exiting {
                (egui::vec2(2.6, 2.2), 1.0)
            } else {
                (egui::vec2(6.6, 5.6), -1.0)
            };
            for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let corner = center + egui::vec2(x * distance.x, y * distance.y);
                painter.line(
                    vec![
                        corner + egui::vec2(x * 3.8 * direction, 0.0),
                        corner,
                        corner + egui::vec2(0.0, y * 3.6 * direction),
                    ],
                    stroke,
                );
            }
        }
        ViewerCaptionIcon::Minimize => {
            painter.rect_filled(
                egui::Rect::from_center_size(
                    center + egui::vec2(0.0, 3.6),
                    egui::vec2(11.0, 1.6),
                ),
                0.8,
                color,
            );
        }
        ViewerCaptionIcon::Maximize => {
            painter.rect_stroke(
                egui::Rect::from_center_size(center, egui::vec2(11.0, 9.6)),
                2.2,
                stroke,
                egui::StrokeKind::Inside,
            );
        }
        ViewerCaptionIcon::Restore => {
            let back = egui::Rect::from_min_size(
                egui::pos2(center.x - 3.8, center.y - 5.6),
                egui::vec2(9.0, 8.2),
            );
            let front = back.translate(egui::vec2(-2.4, 2.4));
            let inset = 0.5;
            painter.line(
                vec![
                    egui::pos2(back.left() + inset, front.top()),
                    egui::pos2(back.left() + inset, back.top() + inset),
                    egui::pos2(back.right() - inset, back.top() + inset),
                    egui::pos2(back.right() - inset, back.bottom() - inset),
                    egui::pos2(front.right(), back.bottom() - inset),
                ],
                stroke,
            );
            painter.rect_stroke(front, 1.8, stroke, egui::StrokeKind::Inside);
        }
        ViewerCaptionIcon::Close => {
            painter.line_segment(
                [center - egui::vec2(4.6, 4.6), center + egui::vec2(4.6, 4.6)],
                stroke,
            );
            painter.line_segment(
                [
                    center + egui::vec2(-4.6, 4.6),
                    center + egui::vec2(4.6, -4.6),
                ],
                stroke,
            );
        }
    }
}
