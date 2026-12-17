//! Cascading Material Design 3 stream-control menu for viewer windows.
//!
//! Instead of switching the entire popup into nested pages with a back button,
//! hovering or clicking any parent item smoothly expands its child submenu panel
//! alongside the parent (preferring leftward expansion when anchored near the
//! right edge of the viewer, flipping automatically if space is tight), just like
//! a native desktop cascading context menu.
use egui::{Align, FontId, RichText, Sense, Stroke, vec2};

use crate::features::stream_control::{
    ClipboardStatus, MouseMode, StreamControlHandle, StreamControlSettings, StreamQuality,
};
use crate::media::FrameRateChoice;
use crate::ui::controls::{menu_row, menu_row_highlighted};
use crate::ui::theme;
#[allow(unused_imports)]
use crate::ui::theme::MUTED;

mod display_menu;
pub(super) mod topology_menu;

pub(super) fn tab_display_menu(
    ui: &mut egui::Ui,
    handle: &StreamControlHandle,
    screen_id: i32,
    local_size: Option<(u32, u32)>,
) -> Option<String> {
    display_menu::context_menu(ui, handle, screen_id, local_size)
}

const WIDTH: f32 = 284.0;
const AUDIO_SUBMENU_WIDTH: f32 = 320.0;
const SUB_GAP: f32 = 6.0;
const ROW_HEIGHT: f32 = theme::MENU_HEIGHT;
const ROW_GAP: f32 = 2.0;
const SECTION_GAP: f32 = 4.0;
const HOVER_CLOSE_GRACE_SECS: f64 = 0.22;
const SLIDE_ANIM_SECS: f32 = 0.14;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SubL1 {
    Codec,
    Custom,
    Display,
    Advanced,
    Audio,
}

impl SubL1 {
    fn title(self) -> &'static str {
        match self {
            Self::Codec => "此设备编码偏好",
            Self::Custom => "自定义码率",
            Self::Display => "显示设置",
            Self::Advanced => "高级设置",
            Self::Audio => "音频设置",
        }
    }

    fn width(self) -> f32 {
        match self {
            Self::Audio => AUDIO_SUBMENU_WIDTH,
            Self::Advanced => 296.0,
            _ => WIDTH,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SubL2 {
    Resolution,
    Dpi,
    DisplayAspect,
    Windows,
    Mouse,
    Microphone,
}

impl SubL2 {
    fn title(self) -> &'static str {
        match self {
            Self::Resolution => "分辨率",
            Self::Dpi => "DPI 缩放",
            Self::DisplayAspect => "本地显示比例",
            Self::Windows => "远端窗口",
            Self::Mouse => "鼠标模式",
            Self::Microphone => "麦克风",
        }
    }

    fn width(self) -> f32 {
        match self {
            Self::Microphone => AUDIO_SUBMENU_WIDTH,
            Self::Windows => 340.0,
            Self::Mouse => 300.0,
            _ => WIDTH,
        }
    }
}

#[derive(Default)]
pub(super) struct StreamControlUi {
    pub(super) open: bool,
    l1: Option<SubL1>,
    l1_anchor_y: f32,
    l1_opened_at: f64,
    l1_rect: Option<egui::Rect>,
    l2: Option<SubL2>,
    l2_anchor_y: f32,
    l2_opened_at: f64,
    l2_rect: Option<egui::Rect>,
    hover_close_l1_since: Option<f64>,
    hover_close_l2_since: Option<f64>,
    settings: Option<StreamControlSettings>,
    dirty: bool,
    display: display_menu::DisplayMenu,
    pub(super) local_error: Option<String>,
    format_confirm: Option<(i32, StreamControlSettings)>,
}

impl StreamControlUi {
    fn reset_submenus(&mut self) {
        self.l1 = None;
        self.l1_rect = None;
        self.l2 = None;
        self.l2_rect = None;
        self.hover_close_l1_since = None;
        self.hover_close_l2_since = None;
    }

    fn open_l1(&mut self, sub: SubL1, anchor_y: f32, now: f64) -> bool {
        self.hover_close_l1_since = None;
        let changed = self.l1 != Some(sub);
        if changed {
            self.l1 = Some(sub);
            self.l1_anchor_y = anchor_y;
            self.l1_opened_at = now;
            self.l1_rect = None;
            self.l2 = None;
            self.l2_rect = None;
            self.hover_close_l2_since = None;
        } else {
            self.l1_anchor_y = anchor_y;
        }
        changed
    }

    fn open_l2(&mut self, sub: SubL2, anchor_y: f32, now: f64) -> bool {
        self.hover_close_l2_since = None;
        let changed = self.l2 != Some(sub);
        if changed {
            self.l2 = Some(sub);
            self.l2_anchor_y = anchor_y;
            self.l2_opened_at = now;
            self.l2_rect = None;
        } else {
            self.l2_anchor_y = anchor_y;
        }
        changed
    }
}

pub(super) struct LocalViewSettings {
    pub performance_mode: super::PerformancePanelMode,
    pub performance_always_visible: bool,
    pub intercept_shortcuts: bool,
    pub window_control_enabled: bool,
    pub send_ctrl_alt_del: bool,
}

enum Action {
    Apply,
    Color(bool),
    Hdr(bool),
}

fn info_icon(ui: &mut egui::Ui, hint: &str) -> egui::Response {
    let p = theme::live();
    let (rect, response) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
    if response.hovered() && ui.is_enabled() {
        ui.painter()
            .rect_filled(rect, rect.height() / 2.0, p.hover);
    }
    let center = rect.center();
    let color = if response.hovered() { p.text } else { p.muted };
    let stroke = Stroke::new(1.4, color);
    ui.painter().circle_stroke(center, 6.2, stroke);
    ui.painter()
        .circle_filled(center + vec2(0.0, -2.5), 0.9, color);
    ui.painter().line_segment(
        [center + vec2(0.0, -0.3), center + vec2(0.0, 3.2)],
        stroke,
    );
    response.on_hover_text(hint)
}

fn separator(ui: &mut egui::Ui) {
    let p = theme::live();
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().line_segment(
        [rect.left_center(), rect.right_center()],
        Stroke::new(1.0, p.line.gamma_multiply(0.8)),
    );
}

fn section_separator(ui: &mut egui::Ui) {
    ui.add_space(SECTION_GAP);
    separator(ui);
    ui.add_space(SECTION_GAP);
}

fn menu_frame(ctx: &egui::Context) -> egui::Frame {
    let p = theme::live();
    let egui_theme = if p.dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    egui::Frame::new()
        .fill(p.surface_high)
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(theme::PANEL_RADIUS)
        .shadow(ctx.style_of(egui_theme).visuals.popup_shadow)
        .inner_margin(egui::Margin::symmetric(10, 8))
}

fn submenu_header(ui: &mut egui::Ui, title: &str) {
    let p = theme::live();
    ui.horizontal(|ui| {
        ui.add_space(4.0);
        let (dot_rect, _) = ui.allocate_exact_size(vec2(6.0, 14.0), Sense::hover());
        ui.painter()
            .circle_filled(dot_rect.center(), 2.5, p.accent);
        ui.label(
            RichText::new(title)
                .size(theme::SMALL)
                .color(p.muted)
                .strong(),
        );
    });
    ui.add_space(SECTION_GAP);
    separator(ui);
    ui.add_space(SECTION_GAP);
}

fn switch_row(ui: &mut egui::Ui, label: &str, value: &mut bool) -> egui::Response {
    let p = theme::live();
    let enabled = ui.is_enabled();
    let (row, mut response) = ui.allocate_exact_size(
        vec2(ui.available_width(), ROW_HEIGHT),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    if enabled && response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, enabled, *value, label)
    });
    if enabled && response.hovered() {
        ui.painter()
            .rect_filled(row, theme::CONTROL_RADIUS, p.hover);
    }
    ui.painter().text(
        row.left_center() + vec2(10.0, 0.0),
        egui::Align2::LEFT_CENTER,
        label,
        FontId::proportional(theme::COMPACT_TEXT),
        if enabled { p.text } else { p.disabled },
    );
    let size = theme::COMPACT_SWITCH_SIZE;
    let rect =
        egui::Rect::from_center_size(row.right_center() - vec2(8.0 + size.x / 2.0, 0.0), size);
    crate::ui::controls::paint_switch_motion(ui, rect, response.id, *value, response.hovered());
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// Material Design 3 pill segmented button used for FPS / Chroma / Performance / Throttle choices.
fn md3_segment(
    ui: &mut egui::Ui,
    width: f32,
    label: &str,
    selected: bool,
) -> egui::Response {
    let p = theme::live();
    let enabled = ui.is_enabled();
    let (rect, response) = ui.allocate_exact_size(
        vec2(width, ROW_HEIGHT),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let radius = rect.height() / 2.0;
    let fill = if !enabled {
        p.surface
    } else if selected {
        if response.hovered() {
            p.active
        } else {
            p.selected
        }
    } else if response.hovered() {
        p.hover
    } else {
        p.surface
    };
    let stroke = if selected && enabled {
        Stroke::new(1.0, p.accent.gamma_multiply(0.55))
    } else {
        Stroke::new(1.0, p.line)
    };
    ui.painter()
        .rect(rect, radius, fill, stroke, egui::StrokeKind::Inside);
    let fg = if !enabled {
        p.disabled
    } else if selected {
        p.on_selected
    } else {
        p.text
    };
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        FontId::proportional(theme::SMALL),
        fg,
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, enabled, selected, label)
    });
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// Material Design 3 tonal pill refresh button with smooth spin feedback on click.
fn tonal_refresh_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> egui::Response {
    let p = theme::live();
    let font = FontId::proportional(theme::SMALL);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, p.on_selected);
    let width = (galley.size().x + 40.0).max(96.0);
    let (rect, response) = ui.allocate_exact_size(
        vec2(width, ROW_HEIGHT),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let spin_key = response.id.with("tonal-refresh-spin");
    let now = ui.input(|i| i.time);
    if enabled && response.clicked() {
        ui.ctx().data_mut(|d| d.insert_temp(spin_key, now));
    }
    let started: Option<f64> = ui.ctx().data(|d| d.get_temp(spin_key));
    let rotation = if let Some(t0) = started {
        let elapsed = (now - t0) as f32;
        if elapsed >= 0.0 && elapsed < 0.48 {
            let u = (elapsed / 0.48).clamp(0.0, 1.0);
            ui.ctx().request_repaint();
            (1.0 - (1.0 - u).powi(3)) * std::f32::consts::TAU
        } else {
            ui.ctx().data_mut(|d| d.remove::<f64>(spin_key));
            0.0
        }
    } else {
        0.0
    };

    let radius = rect.height() / 2.0;
    let fill = if !enabled {
        p.surface
    } else if response.is_pointer_button_down_on() {
        p.active
    } else if response.hovered() {
        p.active
    } else {
        p.selected
    };
    let fg = if enabled { p.on_selected } else { p.disabled };
    ui.painter().rect(
        rect,
        radius,
        fill,
        Stroke::new(1.0, if enabled { p.accent.gamma_multiply(0.45) } else { p.line }),
        egui::StrokeKind::Inside,
    );
    crate::ui::controls::files::paint_refresh_glyph(
        ui.painter(),
        rect.left_center() + vec2(15.0, 0.0),
        5.4,
        rotation,
        fg,
    );
    ui.painter().galley(
        rect.left_center() + vec2(27.0, -galley.size().y / 2.0),
        galley,
        fg,
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

fn speaker_button(ui: &mut egui::Ui, volume: u8, muted: &mut bool) {
    let p = theme::live();
    let (rect, mut response) = ui.allocate_exact_size(vec2(ROW_HEIGHT, ROW_HEIGHT), Sense::click());
    if response.clicked() {
        *muted = !*muted;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *muted, "静音")
    });
    if response.hovered() || response.has_focus() {
        ui.painter()
            .rect_filled(rect, rect.height() / 2.0, p.hover);
    }
    let stage = if *muted || volume == 0 {
        0
    } else if volume <= 33 {
        1
    } else if volume <= 66 {
        2
    } else {
        3
    };
    let color = if stage == 0 { p.muted } else { p.text };
    let stroke = Stroke::new(1.5, color);
    let center = rect.center();
    // Material Symbols Rounded `volume_up` / `volume_off` silhouette
    ui.painter().add(egui::Shape::closed_line(
        [
            (-8.0, -2.8),
            (-5.2, -2.8),
            (-1.8, -6.2),
            (-1.8, 6.2),
            (-5.2, 2.8),
            (-8.0, 2.8),
        ]
        .into_iter()
        .map(|(x, y)| center + vec2(x, y))
        .collect(),
        stroke,
    ));
    if stage == 0 {
        ui.painter()
            .line_segment([center + vec2(2.6, -2.8), center + vec2(8.0, 2.8)], stroke);
        ui.painter()
            .line_segment([center + vec2(2.6, 2.8), center + vec2(8.0, -2.8)], stroke);
    } else {
        for arc in 0..stage {
            let radius = 4.6 + arc as f32 * 2.6;
            let points = (0..=12)
                .map(|step| {
                    let angle = -0.78 + step as f32 * (1.56 / 12.0);
                    center + vec2(-1.6 + radius * angle.cos(), radius * angle.sin())
                })
                .collect();
            ui.painter().add(egui::Shape::line(points, stroke));
        }
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if *muted { "取消静音" } else { "静音" });
}

#[derive(Clone, Copy)]
struct VolumeMeterMotion {
    levels: [f32; 2],
    time: f64,
}

fn volume_bar(
    ui: &mut egui::Ui,
    volume: &mut u8,
    muted: &mut bool,
    audio: &crate::media::audio::AudioPlayback,
    audio_submenu_open: bool,
) -> (egui::Response, egui::Response) {
    let p = theme::live();
    ui.horizontal(|ui| {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(33));
        speaker_button(ui, *volume, muted);
        ui.spacing_mut().slider_width =
            (ui.available_width() - ROW_HEIGHT - ui.spacing().item_spacing.x - 4.0).max(40.0);
        ui.spacing_mut().interact_size.y = ROW_HEIGHT;
        // Reserve a short extension for amplification; 100% remains a clear stop.
        let gain_span = 25.0_f32;
        let gain_range = f32::from(crate::media::audio::MAX_VOLUME - 100);
        let mut position = if *volume <= 100 {
            f32::from(*volume)
        } else {
            100.0 + f32::from(*volume - 100) / gain_range * gain_span
        };
        let response = ui.add(
            egui::Slider::new(&mut position, 0.0..=100.0 + gain_span)
                .show_value(false)
                .step_by(1.0)
                .smart_aim(false)
                .handle_shape(egui::style::HandleShape::Rect { aspect_ratio: 0.0 }),
        );
        // Slider allocates Sense::drag(), which never reports double clicks.
        let changed = response.changed();
        let mut response = response.interact(Sense::click_and_drag());
        let snap_id = response.id.with("volume-unity-snap");
        let pointer_action = response.is_pointer_button_down_on()
            || response.dragged()
            || response.drag_stopped()
            || response.clicked();
        if pointer_action && let Some(pointer) = response.interact_pointer_pos() {
            let unity_x =
                response.rect.left() + response.rect.width() * 100.0 / (100.0 + gain_span);
            let was_snapped = ui
                .ctx()
                .data(|data| data.get_temp::<bool>(snap_id).unwrap_or(false));
            let snapped = (pointer.x - unity_x).abs() <= if was_snapped { 8.0 } else { 4.0 };
            ui.ctx().data_mut(|data| data.insert_temp(snap_id, snapped));
            if snapped {
                position = 100.0;
            }
        } else {
            ui.ctx().data_mut(|data| data.remove::<bool>(snap_id));
        }
        if response.double_clicked() {
            position = 100.0;
            ui.ctx().data_mut(|data| data.remove::<bool>(snap_id));
        }
        if changed || pointer_action || response.double_clicked() {
            let next = if position <= 100.0 {
                position.round() as u8
            } else {
                (100.0 + (position - 100.0) / gain_span * gain_range).round() as u8
            }
            .min(crate::media::audio::MAX_VOLUME);
            if *volume != next {
                *volume = next;
                response.mark_changed();
            }
        }
        let input = audio.input_levels().into_iter().fold(0.0_f32, f32::max);
        let output = if *muted || *volume == 0 {
            0.0
        } else {
            audio.output_levels().into_iter().fold(0.0_f32, f32::max)
        };
        let target = [input, output].map(|amplitude| {
            if amplitude > 0.0 {
                ((20.0 * amplitude.log10() + 60.0) / 60.0).clamp(0.0, 1.0)
            } else {
                0.0
            }
        });
        let now = ui.input(|input| input.time);
        let levels = ui.ctx().data_mut(|data| {
            let id = response.id.with("volume-meter-motion");
            let mut motion = data
                .get_temp::<VolumeMeterMotion>(id)
                .unwrap_or(VolumeMeterMotion {
                    levels: target,
                    time: now,
                });
            let elapsed = now - motion.time;
            if !(0.0..=0.5).contains(&elapsed) {
                motion.levels = target;
            } else {
                for (shown, target) in motion.levels.iter_mut().zip(target) {
                    let tau = if target > *shown { 0.12 } else { 0.45 };
                    *shown += (target - *shown) * (1.0 - (-elapsed / tau).exp()) as f32;
                    if target == 0.0 && *shown < 0.002 {
                        *shown = 0.0;
                    }
                }
            }
            if *muted || *volume == 0 {
                motion.levels[1] = 0.0;
            }
            motion.time = now;
            data.insert_temp(id, motion);
            motion.levels
        });
        let rect = response.rect;
        // Overpaint default slider rail with an MD3 slim track + live meter.
        ui.painter().rect_filled(rect, 0.0, p.surface_high);
        let track = egui::Rect::from_center_size(rect.center(), vec2(rect.width(), 6.0));
        ui.painter().rect_filled(track, 3.0, p.surface);
        let normal_width = track.width() * 100.0 / (100.0 + gain_span);
        let unity_x = track.left() + normal_width;
        let gain_track = egui::Rect::from_min_max(egui::pos2(unity_x, track.top()), track.max);
        ui.painter()
            .rect_filled(gain_track, 3.0, theme::AMBER.gamma_multiply(0.20));
        if *volume > 100 && !*muted {
            let boost_width = gain_track.width() * f32::from(*volume - 100) / gain_range;
            ui.painter().rect_filled(
                egui::Rect::from_min_size(gain_track.min, vec2(boost_width, gain_track.height())),
                3.0,
                theme::AMBER,
            );
        }
        for (level, color) in [(levels[0], p.muted), (levels[1], theme::GREEN)] {
            if level > 0.0 {
                let fill = egui::Rect::from_min_max(
                    track.min,
                    egui::pos2(track.left() + normal_width * level, track.bottom()),
                );
                ui.painter()
                    .with_clip_rect(fill.intersect(ui.clip_rect()))
                    .rect_filled(track, 3.0, color);
            }
        }
        ui.painter().line_segment(
            [
                egui::pos2(unity_x, track.top() - 2.0),
                egui::pos2(unity_x, track.bottom() + 2.0),
            ],
            Stroke::new(1.0, p.muted),
        );
        let handle_x = (rect.left() + rect.width() * position / (100.0 + gain_span))
            .clamp(rect.left() + 3.0, rect.right() - 3.0);
        ui.painter().rect_filled(
            egui::Rect::from_center_size(egui::pos2(handle_x, rect.center().y), vec2(4.0, 16.0)),
            2.0,
            if *volume > 100 { theme::AMBER } else { p.accent },
        );
        if response.hovered() || response.dragged() || response.has_focus() {
            ui.painter().rect_stroke(
                track,
                3.0,
                Stroke::new(1.0, p.accent),
                egui::StrokeKind::Inside,
            );
        }
        ui.add_space(4.0);
        let audio_btn = crate::ui::controls::audio_output_button_highlighted(
            ui,
            "音频设置（音质与输出设备）",
            ROW_HEIGHT,
            audio_submenu_open,
        );
        let hint = if *volume > 100 {
            format!(
                "音量 {}% · 增益 +{:.1} dB\n双击恢复 100%",
                *volume,
                20.0 * (f32::from(*volume) / 100.0).log10()
            )
        } else {
            format!("音量 {}%\n双击恢复 100%", *volume)
        };
        (response.on_hover_text(hint), audio_btn)
    })
    .inner
}

fn bitrate_editor(ui: &mut egui::Ui, value: &mut u32, multi_screen: bool, limit: u32) -> bool {
    let p = theme::live();
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(if multi_screen {
            "每屏码率"
        } else {
            "视频码率"
        });
        info_icon(
            ui,
            if multi_screen {
                "同一上限分别应用到各屏幕；实际码率随内容和带宽变化，音频与重传另计。"
            } else {
                "使用UU的自定义码率设置；实际流量随画面内容和网络变化。"
            },
        );
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(format!("{value}/{limit} Mbps"))
                    .color(p.accent)
                    .strong(),
            );
        });
    });
    ui.add_space(6.0);
    changed |= ui
        .scope(|ui| {
            ui.spacing_mut().slider_width = ui.available_width();
            ui.spacing_mut().slider_rail_height = 4.0;
            ui.spacing_mut().interact_size.y = 20.0;
            let choices = crate::features::stream_control::custom_bitrate_choices(limit);
            let mut index = choices.iter().rposition(|n| *n <= *value).unwrap_or(0);
            let response = ui.add(
                egui::Slider::new(&mut index, 0..=choices.len() - 1)
                    .show_value(false)
                    .trailing_fill(true)
                    .handle_shape(egui::style::HandleShape::Circle),
            );
            if response.changed() {
                *value = choices[index];
            }
            response.changed()
        })
        .inner;
    ui.horizontal(|ui| {
        ui.label(RichText::new("1 Mbps").size(theme::MICRO).color(p.muted));
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(format!("{limit} Mbps"))
                    .size(theme::MICRO)
                    .color(p.muted),
            );
        });
    });
    changed
}

pub(super) fn menu_style(ui: &mut egui::Ui) {
    let style = ui.style_mut();
    style.override_text_style = Some(egui::TextStyle::Body);
    style.spacing.item_spacing = vec2(6.0, ROW_GAP);
    crate::ui::controls::configure(style, ROW_HEIGHT);
    style.interaction.selectable_labels = false;
}

/// Computes the screen position for a cascading child menu placed alongside
/// `parent_rect` (preferring leftward expansion when space permits, flipping
/// rightward if near the left viewport edge), plus an animated horizontal slide.
fn cascade_position(
    ctx: &egui::Context,
    parent_rect: egui::Rect,
    anchor_y: f32,
    child_width: f32,
    opened_at: f64,
    now: f64,
) -> egui::Pos2 {
    let screen = ctx.content_rect();
    let frame_extra = 22.0;
    let total_w = child_width + frame_extra;
    let left_x = parent_rect.left() - SUB_GAP - total_w;
    let right_x = parent_rect.right() + SUB_GAP;
    let (base_x, expand_left) = if left_x >= screen.left() + 8.0 {
        (left_x, true)
    } else if right_x + total_w <= screen.right() - 8.0 {
        (right_x, false)
    } else {
        (left_x.max(screen.left() + 8.0), true)
    };
    let elapsed = ((now - opened_at) as f32).max(0.0);
    let slide = if elapsed < SLIDE_ANIM_SECS {
        let u = (elapsed / SLIDE_ANIM_SECS).clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - u).powi(3);
        ctx.request_repaint();
        let sign = if expand_left { 1.0 } else { -1.0 };
        sign * 10.0 * (1.0 - eased)
    } else {
        0.0
    };
    let y = (anchor_y - 10.0).clamp(screen.top() + 8.0, (screen.bottom() - 160.0).max(screen.top() + 8.0));
    egui::pos2(base_x + slide, y)
}

pub(super) fn show_stream_control_window(
    ctx: &egui::Context,
    handle: &StreamControlHandle,
    state: &mut StreamControlUi,
    view: &mut LocalViewSettings,
    screen_id: i32,
    local_size: Option<(u32, u32)>,
    anchor_offset: egui::Vec2,
) {
    handle.terminal().ui(ctx);
    topology_menu::show(ctx, handle, local_size);
    topology_menu::show_error(ctx, handle);
    let mic = handle.microphone().snapshot();
    crate::ui::controls::observe_notice(
        ctx,
        "microphone-error",
        "麦克风",
        crate::ui::controls::DialogIcon::Error,
        mic.error.as_deref(),
    );
    let clip_status = handle.clipboard_status();
    let clip_error = match &clip_status {
        ClipboardStatus::Error { message, .. } => Some(message.as_str()),
        _ => None,
    };
    if clip_error.is_none() {
        crate::ui::controls::clear_notice(ctx, "clipboard-error");
    }
    crate::ui::controls::observe_notice(
        ctx,
        "clipboard-error",
        "剪贴板同步失败",
        crate::ui::controls::DialogIcon::Error,
        clip_error,
    );
    crate::ui::controls::progress_notice(
        ctx,
        "clipboard-wait",
        "剪贴板同步",
        (state.open
            && state.l1 == Some(SubL1::Advanced)
            && matches!(clip_status, ClipboardStatus::WaitingForChannel))
        .then_some("等待剪贴板通道就绪"),
    );
    let audio = handle.audio();
    crate::ui::controls::progress_notice(
        ctx,
        "audio-device-query",
        "音频设备",
        (state.open && state.l1 == Some(SubL1::Audio) && !audio.output_devices().loaded)
            .then_some("正在读取输出设备…"),
    );
    let audio_error = audio.snapshot().notice_error;
    if audio_error.is_none() {
        crate::ui::controls::clear_notice(ctx, "audio-output-error");
    }
    if crate::ui::controls::observe_notice_action(
        ctx,
        "audio-output-error",
        "音频输出异常",
        crate::ui::controls::DialogIcon::Error,
        audio_error.as_deref(),
        "重试",
    ) == Some(true)
    {
        crate::ui::controls::clear_notice(ctx, "audio-output-error");
        audio.retry();
        let _ = audio.refresh_output_devices();
    }
    if !state.open || state.l1 != Some(SubL1::Audio) {
        crate::ui::controls::clear_notice(ctx, "audio-device-query-error");
        crate::ui::controls::observe_notice(
            ctx,
            "audio-output-disconnected",
            "音频设备已断开",
            crate::ui::controls::DialogIcon::Warning,
            None,
        );
    }
    if !state.open || state.l2 != Some(SubL2::Microphone) {
        crate::ui::controls::observe_notice(
            ctx,
            "microphone-device-query",
            "麦克风设备",
            crate::ui::controls::DialogIcon::Error,
            None,
        );
    }
    if crate::ui::controls::observe_notice_action(
        ctx,
        "audio-device-query-error",
        "音频设备检查失败",
        crate::ui::controls::DialogIcon::Error,
        audio
            .output_devices()
            .error
            .as_deref()
            .filter(|_| state.open && state.l1 == Some(SubL1::Audio)),
        "重新检查",
    ) == Some(true)
    {
        crate::ui::controls::clear_notice(ctx, "audio-device-query-error");
        if let Err(error) = audio.refresh_output_devices() {
            if state.open {
                state.local_error = Some(error.to_string());
            } else {
                crate::ui::controls::notice(
                    ctx,
                    "audio-device-query-error",
                    "音频设备检查失败",
                    crate::ui::controls::DialogIcon::Error,
                    error.to_string(),
                );
            }
        }
    }
    let snapshot = handle.snapshot();
    crate::ui::controls::observe_notice(
        ctx,
        "remote-input-error",
        "控制已停止",
        crate::ui::controls::DialogIcon::Error,
        snapshot.mouse_error.as_deref(),
    );
    state.display.select_screen(screen_id);
    crate::ui::controls::progress_notice(
        ctx,
        "network-switch-progress",
        "切换连接线路",
        (state.open && snapshot.network.pending).then_some("正在切换线路…"),
    );
    crate::ui::controls::observe_notice(
        ctx,
        "network-switch-result",
        "连接线路",
        crate::ui::controls::DialogIcon::Info,
        snapshot.network.notice.as_deref().filter(|_| state.open),
    );
    crate::ui::controls::observe_notice(
        ctx,
        "remote-session-notice",
        "远端提示",
        crate::ui::controls::DialogIcon::Info,
        snapshot.remote_notice.as_deref(),
    );

    let multi_screen = snapshot.screens.len() > 1;
    if !state.open {
        crate::ui::controls::observe_notice(
            ctx,
            "stream-settings-error",
            "串流设置失败",
            crate::ui::controls::DialogIcon::Error,
            None,
        );
        crate::ui::controls::observe_notice(
            ctx,
            "stream-settings-save",
            "设置未保存",
            crate::ui::controls::DialogIcon::Warning,
            None,
        );
        crate::ui::controls::observe_notice(
            ctx,
            "display-settings-local",
            "显示设置",
            crate::ui::controls::DialogIcon::Error,
            None,
        );
        state.reset_submenus();
        state.settings = None;
        state.dirty = false;
        state.local_error = None;
        state.display.reset();
        state.format_confirm = None;
        return;
    }
    if !state.dirty && state.local_error.is_none() {
        state.settings = Some(snapshot.settings);
    }
    let mut settings = state.settings.unwrap_or(snapshot.settings);
    let mut open = state.open;
    let mut action = None;
    let mut close = false;
    let now = ctx.input(|i| i.time);
    let hover_pos = ctx.input(|i| i.pointer.hover_pos());

    if ctx.input(|input| input.key_pressed(egui::Key::Escape))
        && !egui::Popup::is_any_open(ctx)
        && !ctx.any_popup_open()
        && !ctx.text_edit_focused()
        && ctx.memory(|m| m.top_modal_layer().is_none())
        && state.format_confirm.is_none()
    {
        if state.l2.is_some() {
            state.l2 = None;
            state.l2_rect = None;
        } else if state.l1.is_some() {
            state.reset_submenus();
            state.display.reset();
            state.dirty = false;
            settings = snapshot.settings;
        } else {
            open = false;
        }
    }

    let p = theme::live();
    let pointer_in_l1 = hover_pos.is_some_and(|pos| {
        state
            .l1_rect
            .is_some_and(|r| r.expand(6.0).contains(pos))
    });
    let pointer_in_l2 = hover_pos.is_some_and(|pos| {
        state
            .l2_rect
            .is_some_and(|r| r.expand(6.0).contains(pos))
    });

    // ------------------------------------------------------------------
    // Level 0: Root Stream Control Menu (anchored RIGHT_TOP)
    // ------------------------------------------------------------------
    let mut l1_trigger: Option<(SubL1, f32, bool)> = None;
    let mut root_hovered_leaf = false;
    let mut root_clicked_leaf = false;

    let root_area = egui::Area::new(egui::Id::new("runtime-stream-settings-window"))
        .order(egui::Order::Middle)
        .anchor(egui::Align2::RIGHT_TOP, anchor_offset)
        .constrain(true)
        .movable(false)
        .show(ctx, |ui| {
            menu_frame(ctx).show(ui, |ui| {
                menu_style(ui);
                ui.set_width(WIDTH);
                ui.horizontal(|ui| {
                    ui.add_space(4.0);
                    let title = if multi_screen {
                        "串流与画质 · 全部屏幕"
                    } else {
                        "串流与画质"
                    };
                    ui.label(
                        RichText::new(title)
                            .size(theme::COMPACT_TEXT)
                            .color(p.text)
                            .strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        close = crate::ui::controls::close_button(
                            ui,
                            "关闭",
                            crate::ui::controls::COMPACT_HEIGHT,
                        )
                        .clicked();
                    });
                });
                ui.add_space(SECTION_GAP);
                separator(ui);
                ui.add_space(SECTION_GAP);

                egui::ScrollArea::vertical()
                    .id_salt("stream-settings-root")
                    .max_height((ctx.content_rect().height() - 150.0).max(160.0))
                    .show(ui, |ui| {
                        let codec = handle.device_preferences().codec;
                        let codec_resp = menu_row_highlighted(
                            ui,
                            "此设备编码偏好",
                            codec.map_or("跟随全局", |value| value.label()),
                            None,
                            true,
                            true,
                            state.l1 == Some(SubL1::Codec),
                        );
                        if codec_resp.clicked() || codec_resp.hovered() {
                            l1_trigger =
                                Some((SubL1::Codec, codec_resp.rect.top(), codec_resp.clicked()));
                        }

                        section_separator(ui);

                        for (quality, label, detail) in [
                            (
                                StreamQuality::Auto,
                                snapshot.auto_quality_label.as_str(),
                                String::new(),
                            ),
                            (StreamQuality::Original, "原画", "30M".into()),
                            (StreamQuality::High, "超清", "14M".into()),
                            (StreamQuality::Clear, "高清", "8M".into()),
                            (
                                StreamQuality::Custom,
                                "自定义码率",
                                format!(
                                    "{} Mbps",
                                    settings
                                        .custom_bitrate_mbps
                                        .min(snapshot.custom_bitrate_limit)
                                ),
                            ),
                        ] {
                            let more = matches!(quality, StreamQuality::Custom);
                            let enabled =
                                snapshot.ready && (!more || snapshot.custom_bitrate_supported);
                            let response = menu_row_highlighted(
                                ui,
                                label,
                                &detail,
                                Some(settings.quality == quality),
                                enabled,
                                more,
                                more && state.l1 == Some(SubL1::Custom),
                            );
                            if more {
                                if enabled && (response.clicked() || response.hovered()) {
                                    l1_trigger = Some((
                                        SubL1::Custom,
                                        response.rect.top(),
                                        response.clicked(),
                                    ));
                                }
                                if !snapshot.ready {
                                    response.on_hover_text("正在等待连接就绪");
                                } else if !snapshot.custom_bitrate_supported {
                                    response.on_hover_text("此被控端不支持自定义码率");
                                }
                            } else {
                                if response.hovered() {
                                    root_hovered_leaf = true;
                                }
                                if response.clicked() {
                                    root_clicked_leaf = true;
                                    if settings.quality != quality
                                        || state.local_error.is_some()
                                        || snapshot.last_error.is_some()
                                    {
                                        settings.quality = quality;
                                        action = Some(Action::Apply);
                                    }
                                } else if !snapshot.ready {
                                    response.on_hover_text("正在等待连接就绪");
                                }
                            }
                        }

                        ui.add_space(theme::MENU_GROUP_GAP);
                        let disp_resp = menu_row_highlighted(
                            ui,
                            "显示器分辨率与 DPI",
                            "当前屏幕",
                            None,
                            snapshot.display_settings_supported,
                            true,
                            state.l1 == Some(SubL1::Display),
                        );
                        if snapshot.display_settings_supported
                            && (disp_resp.clicked() || disp_resp.hovered())
                        {
                            l1_trigger =
                                Some((SubL1::Display, disp_resp.rect.top(), disp_resp.clicked()));
                        } else if !snapshot.display_settings_supported {
                            disp_resp.on_hover_text(if !snapshot.ready {
                                "正在等待连接就绪"
                            } else {
                                "当前被控端不支持远程调整分辨率与 DPI"
                            });
                        }

                        ui.add_space(theme::MENU_GROUP_GAP);
                        ui.horizontal(|ui| {
                            ui.add_space(4.0);
                            ui.label(RichText::new("帧率上限").size(theme::TINY).color(p.muted))
                                .on_hover_text(
                                    snapshot
                                        .last_notice
                                        .as_deref()
                                        .unwrap_or("实际帧率受被控端刷新率和画面内容影响"),
                                );
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                ui.add_space(4.0);
                                ui.label(RichText::new("FPS").size(theme::MICRO).color(p.muted));
                            });
                        });
                        ui.add_space(ROW_GAP);
                        let choices = FrameRateChoice::available(snapshot.local_display)
                            .into_iter()
                            .filter(|choice| *choice != FrameRateChoice::Auto)
                            .collect::<Vec<_>>();
                        let gap = 4.0;
                        let seg_w = (WIDTH - gap * (choices.len().saturating_sub(1)) as f32)
                            / choices.len().max(1) as f32;
                        ui.add_enabled_ui(snapshot.ready, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = gap;
                                for choice in choices {
                                    let selected = settings
                                        .frame_rate
                                        .value(snapshot.local_display)
                                        == choice.value(snapshot.local_display);
                                    let resp = md3_segment(
                                        ui,
                                        seg_w,
                                        &choice.value(snapshot.local_display).to_string(),
                                        selected,
                                    )
                                    .on_hover_text(
                                        "帧率上限；实际帧率受双方屏幕刷新率和编解码能力限制",
                                    )
                                    .on_disabled_hover_text("正在等待连接就绪");
                                    if resp.hovered() {
                                        root_hovered_leaf = true;
                                    }
                                    if resp.clicked() {
                                        root_clicked_leaf = true;
                                        if settings.frame_rate != choice {
                                            settings.frame_rate = choice;
                                            action = Some(Action::Apply);
                                        }
                                    }
                                }
                            });
                        });

                        if snapshot.true_color_supported {
                            ui.add_space(theme::MENU_GROUP_GAP);
                            ui.horizontal(|ui| {
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new("色度采样").size(theme::TINY).color(p.muted),
                                );
                            });
                            ui.add_space(ROW_GAP);
                            let chroma_disabled_hint = if !snapshot.ready {
                                "正在等待连接就绪"
                            } else {
                                "正在应用画质设置，请稍候"
                            };
                            ui.add_enabled_ui(
                                snapshot.ready && snapshot.pending_sequence.is_none(),
                                |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        for (enabled, label, hint) in [
                                            (
                                                true,
                                                "YUV 4:4:4",
                                                "保留完整色度细节，适合文字与图形",
                                            ),
                                            (
                                                false,
                                                "YUV 4:2:0",
                                                "对色度降采样，减少传输与解码开销",
                                            ),
                                        ] {
                                            let resp = md3_segment(
                                                ui,
                                                (WIDTH - 6.0) / 2.0,
                                                label,
                                                settings.true_color == enabled,
                                            )
                                            .on_hover_text(hint)
                                            .on_disabled_hover_text(chroma_disabled_hint);
                                            if resp.hovered() {
                                                root_hovered_leaf = true;
                                            }
                                            if resp.clicked() {
                                                root_clicked_leaf = true;
                                                if settings.true_color != enabled {
                                                    action = Some(Action::Color(enabled));
                                                }
                                            }
                                        }
                                    });
                                },
                            );
                        }

                        if snapshot.hdr_supported {
                            ui.add_space(SECTION_GAP);
                            let mut hdr = settings.hdr;
                            let enabled = snapshot.ready
                                && snapshot.pending_sequence.is_none()
                                && (hdr || snapshot.hdr_unavailable.is_none());
                            let hdr_disabled_hint = if !snapshot.ready {
                                "正在等待连接就绪"
                            } else if snapshot.pending_sequence.is_some() {
                                "正在应用画质设置，请稍候"
                            } else {
                                snapshot
                                    .hdr_unavailable
                                    .as_deref()
                                    .unwrap_or("当前不支持开启 HDR")
                            };
                            let response = ui
                                .add_enabled_ui(enabled, |ui| switch_row(ui, "HDR", &mut hdr))
                                .inner;
                            if response.hovered() {
                                root_hovered_leaf = true;
                            }
                            if response.changed() {
                                root_clicked_leaf = true;
                                action = Some(Action::Hdr(hdr));
                            }
                            response
                                .on_hover_text(
                                    snapshot
                                        .hdr_unavailable
                                        .as_deref()
                                        .unwrap_or("高动态范围；需要双方屏幕已开启 HDR"),
                                )
                                .on_disabled_hover_text(hdr_disabled_hint);
                        }

                        section_separator(ui);

                        let adv_resp = menu_row_highlighted(
                            ui,
                            "高级设置",
                            "",
                            None,
                            true,
                            true,
                            state.l1 == Some(SubL1::Advanced),
                        );
                        if adv_resp.clicked() || adv_resp.hovered() {
                            l1_trigger =
                                Some((SubL1::Advanced, adv_resp.rect.top(), adv_resp.clicked()));
                        }

                        let audio = handle.audio();
                        let mut audio_settings = audio.settings();
                        let audio_status = audio.snapshot();
                        let (volume_response, audio_btn) = volume_bar(
                            ui,
                            &mut audio_settings.volume,
                            &mut audio_settings.muted,
                            &audio,
                            state.l1 == Some(SubL1::Audio),
                        );
                        if audio_btn.clicked() || audio_btn.hovered() {
                            l1_trigger =
                                Some((SubL1::Audio, audio_btn.rect.top(), audio_btn.clicked()));
                        }
                        if audio_status.device.is_empty() && !audio_status.receiving {
                            volume_response.on_hover_text("等待音频");
                        } else if !audio_status.device.is_empty() {
                            volume_response
                                .on_hover_text(format!("输出：{}", audio_status.device));
                        }
                        audio.set_settings(audio_settings);
                    });

                crate::ui::controls::observe_notice(
                    ui.ctx(),
                    "stream-settings-error",
                    "设置未生效",
                    crate::ui::controls::DialogIcon::Error,
                    state
                        .local_error
                        .as_deref()
                        .or(snapshot.cursor_error.as_deref())
                        .or(snapshot.last_error.as_deref())
                        .or(snapshot.network.error.as_deref()),
                );
                crate::ui::controls::observe_notice(
                    ui.ctx(),
                    "stream-settings-save",
                    "设置未保存",
                    crate::ui::controls::DialogIcon::Error,
                    snapshot.persistence_error.as_deref(),
                );
            });
        });

    let root_rect = root_area.response.rect;

    // Update Level-1 active submenu state (hover or click opens immediately;
    // hovering a leaf closes L1 after a short diagonal-movement grace window).
    if let Some((sub, anchor_y, _clicked)) = l1_trigger {
        let changed = state.open_l1(sub, anchor_y, now);
        if changed {
            match sub {
                SubL1::Audio => {
                    state.local_error = audio
                        .refresh_output_devices()
                        .err()
                        .map(|error| error.to_string());
                }
                SubL1::Custom => {
                    settings.custom_bitrate_mbps = settings
                        .custom_bitrate_mbps
                        .min(snapshot.custom_bitrate_limit);
                }
                _ => {}
            }
        }
    } else if root_clicked_leaf {
        state.reset_submenus();
    } else if root_hovered_leaf && state.l1.is_some() && !pointer_in_l1 && !pointer_in_l2 {
        let since = *state.hover_close_l1_since.get_or_insert(now);
        if now - since >= HOVER_CLOSE_GRACE_SECS {
            state.reset_submenus();
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(40));
        }
    } else {
        state.hover_close_l1_since = None;
    }

    // ------------------------------------------------------------------
    // Level 1: Cascading Submenu beside Root
    // ------------------------------------------------------------------
    let mut l2_trigger: Option<(SubL2, f32, bool)> = None;
    let mut l1_hovered_leaf = false;
    let mut l1_clicked_leaf = false;

    if let Some(sub_l1) = state.l1 {
        let sub_w = sub_l1.width();
        let pos = cascade_position(
            ctx,
            root_rect,
            state.l1_anchor_y,
            sub_w,
            state.l1_opened_at,
            now,
        );
        let l1_area = egui::Area::new(egui::Id::new(("stream-menu-l1", sub_l1 as u8)))
            .order(egui::Order::Middle)
            .fixed_pos(pos)
            .constrain(true)
            .movable(false)
            .show(ctx, |ui| {
                menu_frame(ctx).show(ui, |ui| {
                    menu_style(ui);
                    ui.set_width(sub_w);
                    let header = if multi_screen && sub_l1 == SubL1::Custom {
                        "自定义码率 · 全部屏幕"
                    } else {
                        sub_l1.title()
                    };
                    submenu_header(ui, header);

                    match sub_l1 {
                        SubL1::Codec => {
                            let codec = handle.device_preferences().codec;
                            for value in std::iter::once(None).chain(
                                crate::media::CodecPreference::PREFERRED
                                    .into_iter()
                                    .map(Some),
                            ) {
                                if menu_row(
                                    ui,
                                    value.map_or("跟随全局", |value| value.label()),
                                    "",
                                    Some(codec == value),
                                    true,
                                    false,
                                )
                                .clicked()
                                    && codec != value
                                {
                                    handle.set_codec_preference(value);
                                }
                            }
                            section_separator(ui);
                            ui.add(
                                egui::Label::new(
                                    RichText::new("仅为此设备保存，重连后生效。")
                                        .size(theme::TINY)
                                        .color(p.muted),
                                )
                                .wrap(),
                            );
                        }
                        SubL1::Custom => {
                            ui.add_enabled_ui(snapshot.ready, |ui| {
                                let edited = bitrate_editor(
                                    ui,
                                    &mut settings.custom_bitrate_mbps,
                                    multi_screen,
                                    snapshot.custom_bitrate_limit,
                                );
                                if edited {
                                    settings.quality = StreamQuality::Custom;
                                    state.dirty = true;
                                }
                                ui.add_space(12.0);
                                let can_apply = state.dirty
                                    || settings.quality != StreamQuality::Custom
                                    || state.local_error.is_some()
                                    || snapshot.last_error.is_some();
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(if state.dirty {
                                            "尚未应用"
                                        } else {
                                            ""
                                        })
                                        .size(theme::TINY)
                                        .color(p.muted),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(Align::Center),
                                        |ui| {
                                            let apply_btn = ui
                                                .add_enabled(
                                                    can_apply,
                                                    egui::Button::new(
                                                        RichText::new("应用").color(if can_apply {
                                                            p.on_primary
                                                        } else {
                                                            p.disabled
                                                        }),
                                                    )
                                                    .fill(if can_apply {
                                                        p.accent
                                                    } else {
                                                        p.surface
                                                    })
                                                    .corner_radius(theme::PILL_RADIUS)
                                                    .stroke(Stroke::NONE)
                                                    .min_size(vec2(76.0, 30.0)),
                                                )
                                                .on_disabled_hover_text(if !snapshot.ready {
                                                    "正在等待连接就绪"
                                                } else {
                                                    "当前码率已生效，无需重复应用"
                                                });
                                            if apply_btn.clicked() {
                                                settings.quality = StreamQuality::Custom;
                                                action = Some(Action::Apply);
                                            }
                                        },
                                    );
                                });
                            });
                        }
                        SubL1::Display => {
                            let active_disp = match state.l2 {
                                Some(SubL2::Resolution) => {
                                    Some(display_menu::DisplaySubmenu::Resolution)
                                }
                                Some(SubL2::Dpi) => Some(display_menu::DisplaySubmenu::Dpi),
                                _ => None,
                            };
                            let (disp_trigger, topo_clicked) = state.display.draw_cascading(
                                ui,
                                handle,
                                &snapshot,
                                screen_id,
                                local_size,
                                active_disp,
                            );
                            if let Some((kind, rect, clicked)) = disp_trigger {
                                let mapped = match kind {
                                    display_menu::DisplaySubmenu::Resolution => SubL2::Resolution,
                                    display_menu::DisplaySubmenu::Dpi => SubL2::Dpi,
                                };
                                l2_trigger = Some((mapped, rect.top(), clicked));
                            }
                            if topo_clicked {
                                l1_clicked_leaf = true;
                            }
                        }
                        SubL1::Audio => {
                            crate::ui::controls::remote_audio_quality(ui, handle);
                            section_separator(ui);
                            let audio = handle.audio();
                            let selected = audio.selected_output();
                            let outputs = audio.output_devices();
                            ctx.request_repaint_after(std::time::Duration::from_millis(250));
                            if menu_row(
                                ui,
                                "跟随系统默认",
                                "",
                                Some(selected.is_none()),
                                true,
                                false,
                            )
                            .clicked()
                            {
                                audio.set_output_device(None);
                            }
                            section_separator(ui);
                            egui::ScrollArea::vertical()
                                .id_salt("audio-output-devices")
                                .max_height(
                                    (ctx.content_rect().height() - 250.0).clamp(100.0, 340.0),
                                )
                                .show(ui, |ui| {
                                    for output in &outputs.devices {
                                        if menu_row(
                                            ui,
                                            &output.name,
                                            "",
                                            Some(selected.as_ref() == Some(&output.id)),
                                            true,
                                            false,
                                        )
                                        .on_hover_text(&output.name)
                                        .clicked()
                                        {
                                            audio.set_output_device(Some(output.id.clone()));
                                        }
                                    }
                                    if outputs.loaded
                                        && outputs.devices.is_empty()
                                        && outputs.error.is_none()
                                    {
                                        ui.label(
                                            RichText::new("未找到输出设备").color(p.muted),
                                        );
                                    }
                                    crate::ui::controls::observe_notice(
                                        ui.ctx(),
                                        "audio-output-disconnected",
                                        "音频设备已断开",
                                        crate::ui::controls::DialogIcon::Warning,
                                        (outputs.loaded
                                            && selected.as_ref().is_some_and(|id| {
                                                !outputs.devices.iter().any(|d| &d.id == id)
                                            }))
                                        .then_some("所选设备已断开，请选择其他输出设备"),
                                    );
                                });
                        }
                        SubL1::Advanced => {
                            egui::ScrollArea::vertical()
                                .id_salt("stream-settings-advanced")
                                .max_height((ctx.content_rect().height() - 160.0).max(160.0))
                                .show(ui, |ui| {
                                    let aspect = handle.device_preferences().display_aspect;
                                    let aspect_label = match aspect {
                                        crate::media::geometry::DisplayAspect::Video => {
                                            "保持画面比例"
                                        }
                                        crate::media::geometry::DisplayAspect::Display => {
                                            "跟随目标显示器"
                                        }
                                        crate::media::geometry::DisplayAspect::Wide => "16:9",
                                        crate::media::geometry::DisplayAspect::WideTen => "16:10",
                                        crate::media::geometry::DisplayAspect::Standard => "4:3",
                                        crate::media::geometry::DisplayAspect::UltraWide => "21:9",
                                        crate::media::geometry::DisplayAspect::Pixel => "1:1 像素",
                                    };
                                    let aspect_resp = menu_row_highlighted(
                                        ui,
                                        "本地显示比例",
                                        aspect_label,
                                        None,
                                        true,
                                        true,
                                        state.l2 == Some(SubL2::DisplayAspect),
                                    );
                                    if aspect_resp.clicked() || aspect_resp.hovered() {
                                        l2_trigger = Some((
                                            SubL2::DisplayAspect,
                                            aspect_resp.rect.top(),
                                            aspect_resp.clicked(),
                                        ));
                                    }

                                    let win_resp = menu_row_highlighted(
                                        ui,
                                        "远端窗口",
                                        "私有拓展",
                                        None,
                                        true,
                                        true,
                                        state.l2 == Some(SubL2::Windows),
                                    )
                                    .on_hover_text(
                                        "两端均需为 OpenUUYC，被控端必须本机安装并允许窗口拓展；选择窗口会将其切到前台",
                                    );
                                    if win_resp.clicked() || win_resp.hovered() {
                                        l2_trigger = Some((
                                            SubL2::Windows,
                                            win_resp.rect.top(),
                                            win_resp.clicked(),
                                        ));
                                    }

                                    let audio_only_resp = menu_row(
                                        ui,
                                        "仅音频模式",
                                        "关闭画面",
                                        None,
                                        true,
                                        false,
                                    )
                                    .on_hover_text("关闭此设备会话的所有画面，继续播放声音");
                                    if audio_only_resp.hovered() {
                                        l1_hovered_leaf = true;
                                    }
                                    if audio_only_resp.clicked() {
                                        handle.request_audio_only(true);
                                        open = false;
                                    }

                                    section_separator(ui);

                                    let mut relay = snapshot.network.relay_enabled;
                                    let relay_resp = ui
                                        .add_enabled_ui(snapshot.network.available, |ui| {
                                            switch_row(ui, "高速中转连接 Beta", &mut relay)
                                        })
                                        .inner;
                                    if relay_resp.hovered() {
                                        l1_hovered_leaf = true;
                                    }
                                    if relay_resp.changed() {
                                        l1_clicked_leaf = true;
                                        state.local_error = handle
                                            .set_relay_enabled(relay)
                                            .err()
                                            .map(|e| e.to_string());
                                    }
                                    relay_resp
                                        .on_hover_text(
                                            snapshot.network.unavailable_reason.unwrap_or(
                                                "仅本次连接生效；关闭后恢复自动选路，不保证一定直连",
                                            ),
                                        )
                                        .on_disabled_hover_text(
                                            snapshot
                                                .network
                                                .unavailable_reason
                                                .unwrap_or("当前连接暂不支持手动切换中转"),
                                        );

                                    let perf_sw = switch_row(
                                        ui,
                                        "性能监控常驻",
                                        &mut view.performance_always_visible,
                                    )
                                    .on_hover_text("关闭后仅在异常时临时显示");
                                    if perf_sw.hovered() {
                                        l1_hovered_leaf = true;
                                    }
                                    if perf_sw.changed() {
                                        l1_clicked_leaf = true;
                                    }

                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        for (mode, label) in [
                                            (super::PerformancePanelMode::Compact, "精简"),
                                            (super::PerformancePanelMode::Detailed, "详细"),
                                        ] {
                                            let resp = md3_segment(
                                                ui,
                                                (sub_w - 6.0) / 2.0,
                                                label,
                                                view.performance_mode == mode,
                                            );
                                            if resp.hovered() {
                                                l1_hovered_leaf = true;
                                            }
                                            if resp.clicked() {
                                                l1_clicked_leaf = true;
                                                view.performance_mode = mode;
                                            }
                                        }
                                    });

                                    let mode_label = match snapshot.mouse_preference {
                                        MouseMode::Smart | MouseMode::View => "智能鼠标",
                                        MouseMode::Remote => "被控端鼠标",
                                        MouseMode::Local => "主控端鼠标",
                                    };
                                    let mouse_resp = menu_row_highlighted(
                                        ui,
                                        "鼠标模式",
                                        mode_label,
                                        None,
                                        true,
                                        true,
                                        state.l2 == Some(SubL2::Mouse),
                                    );
                                    if mouse_resp.clicked() || mouse_resp.hovered() {
                                        l2_trigger = Some((
                                            SubL2::Mouse,
                                            mouse_resp.rect.top(),
                                            mouse_resp.clicked(),
                                        ));
                                    }

                                    let sc_resp = switch_row(
                                        ui,
                                        "拦截本机快捷键",
                                        &mut view.intercept_shortcuts,
                                    )
                                    .on_hover_text("为此设备保存，同一设备的播放窗口共用。开启后，控制时优先将按键交给远端；关闭后允许本机快捷键响应。播放器自身快捷键始终保留。");
                                    if sc_resp.hovered() {
                                        l1_hovered_leaf = true;
                                    }
                                    if sc_resp.changed() {
                                        l1_clicked_leaf = true;
                                    }

                                    let mut touch_passthrough =
                                        handle.mouse().touch_passthrough();
                                    let remote_touch_ok = snapshot.remote_support_touch
                                        == Some(true)
                                        && handle.supports_feature(
                                            crate::account::feature_ability::Feature::PadTouch,
                                        );
                                    let touch_hint = if !remote_touch_ok {
                                        "当前被控端不支持原生多点触控，触摸屏输入将自动回退为鼠标点击"
                                    } else {
                                        "开启后，本机触摸屏操作直接以原生多点触控事件透传至被控端；关闭后按普通鼠标点击处理"
                                    };
                                    let touch_resp = switch_row(
                                        ui,
                                        "触摸屏原生透传",
                                        &mut touch_passthrough,
                                    )
                                    .on_hover_text(touch_hint);
                                    if touch_resp.hovered() {
                                        l1_hovered_leaf = true;
                                    }
                                    if touch_resp.changed() {
                                        l1_clicked_leaf = true;
                                        handle.mouse().set_touch_passthrough(touch_passthrough);
                                    }

                                    let clipboard = handle.clipboard();
                                    let input = handle.microphone().selected_input();
                                    let devices = handle.microphone().input_devices();
                                    let mic_name = input
                                        .as_ref()
                                        .map(|id| {
                                            devices
                                                .devices
                                                .iter()
                                                .find(|d| &d.id == id)
                                                .map(|d| d.name.as_str())
                                                .unwrap_or(if devices.error.is_some() {
                                                    "所选麦克风"
                                                } else {
                                                    "所选设备已断开"
                                                })
                                        })
                                        .unwrap_or("跟随系统默认");
                                    let mic_resp = menu_row_highlighted(
                                        ui,
                                        "麦克风",
                                        mic_name,
                                        None,
                                        true,
                                        true,
                                        state.l2 == Some(SubL2::Microphone),
                                    )
                                    .on_hover_text(mic_name);
                                    if mic_resp.clicked() || mic_resp.hovered() {
                                        l2_trigger = Some((
                                            SubL2::Microphone,
                                            mic_resp.rect.top(),
                                            mic_resp.clicked(),
                                        ));
                                    }

                                    if mic.enabled {
                                        let label = if mic.pending {
                                            "等待远端确认"
                                        } else if mic.capturing {
                                            "麦克风正在发送"
                                        } else if mic.remote_active {
                                            "正在打开本机麦克风"
                                        } else {
                                            "等待远端应用使用麦克风"
                                        };
                                        ui.label(
                                            RichText::new(label)
                                                .size(theme::TINY)
                                                .color(p.muted),
                                        );
                                        if mic.capturing {
                                            ui.add(
                                                egui::ProgressBar::new(mic.level.clamp(0.0, 1.0))
                                                    .text(&mic.device),
                                            );
                                            ctx.request_repaint_after(
                                                std::time::Duration::from_millis(100),
                                            );
                                        }
                                        if mic.error.is_some()
                                            && menu_row(ui, "重试麦克风", "", None, true, false)
                                                .clicked()
                                        {
                                            crate::ui::controls::clear_notice(
                                                ui.ctx(),
                                                "microphone-error",
                                            );
                                            handle.microphone().retry();
                                        }
                                    } else if mic.error.is_some() {
                                        let can_retry = handle.microphone_available()
                                            && snapshot.ready
                                            && snapshot.mouse_mode != MouseMode::View;
                                        if menu_row(
                                            ui,
                                            "重试麦克风",
                                            "",
                                            None,
                                            can_retry,
                                            false,
                                        )
                                        .on_hover_text(if can_retry {
                                            "重新向远端请求开启麦克风"
                                        } else {
                                            "请先保持连接就绪并开启键鼠控制"
                                        })
                                        .clicked()
                                        {
                                            crate::ui::controls::clear_notice(
                                                ui.ctx(),
                                                "microphone-error",
                                            );
                                            if let Err(error) =
                                                handle.set_microphone_enabled(true)
                                            {
                                                state.local_error = Some(error.to_string());
                                            }
                                        }
                                    }

                                    let clip = clipboard.snapshot();
                                    let mut enabled = clip.enabled;
                                    let mut clip_status = clip_status.clone();
                                    let clip_resp = switch_row(ui, "剪贴板同步", &mut enabled)
                                        .on_hover_text(
                                            "为此设备记住开关；键鼠控制开启且对端允许时同步，不保存剪贴板内容",
                                        );
                                    if clip_resp.hovered() {
                                        l1_hovered_leaf = true;
                                    }
                                    if clip_resp.changed() {
                                        l1_clicked_leaf = true;
                                        crate::ui::controls::clear_notice(
                                            ui.ctx(),
                                            "clipboard-request-error",
                                        );
                                        match handle.set_clipboard_enabled(enabled) {
                                            Ok(()) => {
                                                crate::ui::controls::clear_notice(
                                                    ui.ctx(),
                                                    "clipboard-error",
                                                );
                                                clip_status = handle.clipboard_status();
                                            }
                                            Err(error) => {
                                                state.local_error = Some(error.to_string());
                                            }
                                        }
                                    }
                                    if enabled {
                                        let status_label = match &clip_status {
                                            ClipboardStatus::Active => Some("剪贴板同步中"),
                                            ClipboardStatus::WaitingForControl => {
                                                Some("已开启，开启键鼠控制后生效")
                                            }
                                            ClipboardStatus::PausedByAnnotation => {
                                                Some("批注期间已暂停，恢复键鼠控制后生效")
                                            }
                                            ClipboardStatus::RemoteUnsupported => {
                                                Some("远端未开启或不支持剪贴板同步")
                                            }
                                            ClipboardStatus::WaitingForChannel => {
                                                Some("等待剪贴板通道就绪")
                                            }
                                            ClipboardStatus::Error { .. } => Some("剪贴板同步异常"),
                                            ClipboardStatus::Disabled { .. } => None,
                                        };
                                        if let Some(label) = status_label {
                                            ui.label(
                                                RichText::new(label)
                                                    .size(theme::TINY)
                                                    .color(p.muted),
                                            );
                                        }
                                        let mut files = clip.files;
                                        let files_hint = if snapshot.pb_connected
                                            && !snapshot.clipboard_files_supported
                                        {
                                            "为此设备记住文件复制开关；当前远端未开放文件剪贴板"
                                        } else {
                                            "为此设备记住文件复制开关"
                                        };
                                        let files_resp = switch_row(ui, "文件复制", &mut files)
                                            .on_hover_text(files_hint);
                                        if files_resp.hovered() {
                                            l1_hovered_leaf = true;
                                        }
                                        if files_resp.changed() {
                                            l1_clicked_leaf = true;
                                            handle.set_clipboard_files(files);
                                        }
                                    }

                                    let term_resp =
                                        menu_row(ui, "远端终端", "", None, true, false);
                                    if term_resp.hovered() {
                                        l1_hovered_leaf = true;
                                    }
                                    if term_resp.clicked() {
                                        handle.terminal().show();
                                        open = false;
                                    }

                                    let can_send = snapshot.ready
                                        && !snapshot.mouse_pending
                                        && snapshot.mouse_mode != MouseMode::View
                                        && view.window_control_enabled
                                        && handle.mouse().supports_ctrl_alt_del()
                                        && !handle.mouse().waiting_for_neutral();
                                    let cad_resp = menu_row(
                                        ui,
                                        "发送 Ctrl+Alt+Del",
                                        "",
                                        None,
                                        can_send,
                                        false,
                                    )
                                    .on_hover_text(if can_send {
                                        "打开远端 Windows 安全选项"
                                    } else if !view.window_control_enabled {
                                        "请先开启本窗口远程输入"
                                    } else {
                                        "请先开启 Windows 设备的键鼠控制并松开按键"
                                    });
                                    if cad_resp.hovered() {
                                        l1_hovered_leaf = true;
                                    }
                                    if cad_resp.clicked() {
                                        view.send_ctrl_alt_del = true;
                                        open = false;
                                    }

                                    let annotation = handle.annotation_snapshot();
                                    let can_sys = snapshot.ready
                                        && snapshot.mouse_mode != MouseMode::View;
                                    let can_sys_reason = if !snapshot.ready {
                                        "正在等待连接就绪"
                                    } else if annotation.enabled || annotation.toggling {
                                        "批注期间已暂停键鼠控制，请先结束批注"
                                    } else {
                                        "请先开启键鼠控制"
                                    };
                                    if handle.mouse().supports_ctrl_alt_del() {
                                        section_separator(ui);
                                        ui.label(
                                            RichText::new("远端快捷操作")
                                                .size(theme::SMALL)
                                                .color(p.muted),
                                        );
                                        ui.horizontal(|ui| {
                                            let w = (ui.available_width()
                                                - ui.spacing().item_spacing.x)
                                                / 2.0;
                                            let desktop_resp = ui
                                                .add_enabled_ui(can_sys, |ui| {
                                                    md3_segment(ui, w, "显示桌面", false)
                                                })
                                                .inner
                                                .on_disabled_hover_text(can_sys_reason);
                                            if desktop_resp.hovered() {
                                                l1_hovered_leaf = true;
                                            }
                                            if desktop_resp.clicked() {
                                                if let Err(e) = handle.send_simple_action(2, None) {
                                                    state.local_error = Some(e.to_string());
                                                } else {
                                                    close = true;
                                                }
                                            }
                                            let view_resp = ui
                                                .add_enabled_ui(can_sys, |ui| {
                                                    md3_segment(ui, w, "任务视图", false)
                                                })
                                                .inner
                                                .on_disabled_hover_text(can_sys_reason);
                                            if view_resp.hovered() {
                                                l1_hovered_leaf = true;
                                            }
                                            if view_resp.clicked() {
                                                if let Err(e) = handle.send_simple_action(3, None) {
                                                    state.local_error = Some(e.to_string());
                                                } else {
                                                    close = true;
                                                }
                                            }
                                        });
                                        ui.horizontal(|ui| {
                                            let w = (ui.available_width()
                                                - ui.spacing().item_spacing.x)
                                                / 2.0;
                                            let can_lock = can_sys
                                                && handle.supports_feature(
                                                    crate::account::feature_ability::Feature::DeviceLock,
                                                );
                                            let can_tm = can_sys
                                                && handle.supports_feature(
                                                    crate::account::feature_ability::Feature::DeviceTaskManager,
                                                );
                                            let lock_resp = ui
                                                .add_enabled_ui(can_lock, |ui| {
                                                    md3_segment(ui, w, "锁定屏幕", false)
                                                })
                                                .inner
                                                .on_disabled_hover_text(if !can_sys {
                                                    can_sys_reason
                                                } else {
                                                    "当前设备或权限配置暂不支持远端锁屏"
                                                });
                                            if lock_resp.hovered() {
                                                l1_hovered_leaf = true;
                                            }
                                            if lock_resp.clicked() {
                                                if let Err(e) = handle.send_simple_action(10, None)
                                                {
                                                    state.local_error = Some(e.to_string());
                                                } else {
                                                    close = true;
                                                }
                                            }
                                            let tm_resp = ui
                                                .add_enabled_ui(can_tm, |ui| {
                                                    md3_segment(ui, w, "任务管理器", false)
                                                })
                                                .inner
                                                .on_disabled_hover_text(if !can_sys {
                                                    can_sys_reason
                                                } else {
                                                    "当前设备或权限配置暂不支持打开任务管理器"
                                                });
                                            if tm_resp.hovered() {
                                                l1_hovered_leaf = true;
                                            }
                                            if tm_resp.clicked() {
                                                if let Err(e) = handle.send_simple_action(13, None)
                                                {
                                                    state.local_error = Some(e.to_string());
                                                } else {
                                                    close = true;
                                                }
                                            }
                                        });
                                    }
                                });
                        }
                    }
                });
            });

        let l1_rect = l1_area.response.rect;
        state.l1_rect = Some(l1_rect);

        // Update Level-2 active submenu state
        if let Some((sub, anchor_y, _clicked)) = l2_trigger {
            let changed = state.open_l2(sub, anchor_y, now);
            if changed {
                match sub {
                    SubL2::Windows => {
                        state.local_error = handle
                            .request_remote_windows()
                            .err()
                            .map(|e| e.to_string());
                    }
                    SubL2::Microphone => {
                        state.local_error = handle
                            .microphone()
                            .refresh_input_devices()
                            .err()
                            .map(|e| e.to_string());
                    }
                    _ => {}
                }
            }
        } else if l1_clicked_leaf {
            state.l2 = None;
            state.l2_rect = None;
        } else if l1_hovered_leaf && state.l2.is_some() && !pointer_in_l2 {
            let since = *state.hover_close_l2_since.get_or_insert(now);
            if now - since >= HOVER_CLOSE_GRACE_SECS {
                state.l2 = None;
                state.l2_rect = None;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(40));
            }
        } else {
            state.hover_close_l2_since = None;
        }

        // ------------------------------------------------------------------
        // Level 2: Cascading Submenu beside Level 1
        // ------------------------------------------------------------------
        if let Some(sub_l2) = state.l2 {
            let sub2_w = sub_l2.width();
            let pos2 = cascade_position(
                ctx,
                l1_rect,
                state.l2_anchor_y,
                sub2_w,
                state.l2_opened_at,
                now,
            );
            let mut close_l2 = false;
            let l2_area = egui::Area::new(egui::Id::new(("stream-menu-l2", sub_l2 as u8)))
                .order(egui::Order::Middle)
                .fixed_pos(pos2)
                .constrain(true)
                .movable(false)
                .show(ctx, |ui| {
                    menu_frame(ctx).show(ui, |ui| {
                        menu_style(ui);
                        ui.set_width(sub2_w);
                        submenu_header(ui, sub_l2.title());

                        match sub_l2 {
                            SubL2::Resolution => {
                                if state.display.draw_resolution_submenu(
                                    ui,
                                    &snapshot,
                                    screen_id,
                                    local_size,
                                ) {
                                    close_l2 = true;
                                }
                            }
                            SubL2::Dpi => {
                                if state.display.draw_dpi_submenu(ui, &snapshot, screen_id) {
                                    close_l2 = true;
                                }
                            }
                            SubL2::DisplayAspect => {
                                let aspect = handle.device_preferences().display_aspect;
                                let preferred = snapshot
                                    .screens
                                    .iter()
                                    .find(|screen| screen.id == screen_id)
                                    .and_then(|screen| screen.display.preferred);
                                for value in crate::media::geometry::DisplayAspect::ALL {
                                    let available =
                                        value != crate::media::geometry::DisplayAspect::Display
                                            || preferred.is_some();
                                    if menu_row(
                                        ui,
                                        value.label(),
                                        "",
                                        Some(aspect == value),
                                        available,
                                        false,
                                    )
                                    .clicked()
                                    {
                                        handle.set_display_aspect(value);
                                    }
                                }
                                section_separator(ui);
                                let explanation = if aspect
                                    == crate::media::geometry::DisplayAspect::Pixel
                                {
                                    "按远端画面像素原尺寸显示；超出窗口的部分会裁切。仅影响本地显示，不修改远端分辨率。"
                                } else {
                                    "仅调整本地画面比例，不修改远端分辨率。"
                                };
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(explanation)
                                            .size(theme::TINY)
                                            .color(p.muted),
                                    )
                                    .wrap(),
                                );
                                let description = if let Some((width, height)) = preferred {
                                    format!("目标显示器原始尺寸：{width} × {height}")
                                } else {
                                    "对端未提供显示器原始比例，可手动选择。".to_owned()
                                };
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(description)
                                            .size(theme::TINY)
                                            .color(p.muted),
                                    )
                                    .wrap(),
                                );
                            }
                            SubL2::Windows => {
                                let windows = handle.window_snapshot();
                                ui.horizontal(|ui| {
                                    if tonal_refresh_button(
                                        ui,
                                        "刷新远端窗口",
                                        !windows.pending,
                                    )
                                    .clicked()
                                    {
                                        state.local_error = handle
                                            .request_remote_windows()
                                            .err()
                                            .map(|e| e.to_string());
                                    }
                                    if windows.pending {
                                        ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                                    }
                                });
                                ui.add_space(4.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(
                                            "点窗口切到前台；「尺寸」用被控端屏幕支持的分辨率调整窗口大小",
                                        )
                                        .size(theme::TINY)
                                        .color(p.muted),
                                    )
                                    .wrap(),
                                );
                                if let Some(error) = windows.error.as_deref() {
                                    ui.label(RichText::new(error).color(theme::RED));
                                }
                                ui.add_space(4.0);
                                egui::ScrollArea::vertical()
                                    .id_salt("private-remote-window-list")
                                    .max_height((ctx.content_rect().height() - 210.0).max(140.0))
                                    .show(ui, |ui| {
                                        for window in &windows.windows {
                                            let label = if window.application.is_empty() {
                                                window.title.clone()
                                            } else {
                                                format!(
                                                    "{} · {}",
                                                    window.application, window.title
                                                )
                                            };
                                            let label = if window.focused {
                                                format!("● {label}")
                                            } else {
                                                label
                                            };
                                            let size_text = (window.width > 0 && window.height > 0)
                                                .then(|| {
                                                    format!("{} × {}", window.width, window.height)
                                                });
                                            ui.push_id(&window.id, |ui| {
                                                ui.horizontal(|ui| {
                                                    let focus_width =
                                                        (ui.available_width() - 132.0).max(120.0);
                                                    let focus = ui
                                                        .add_enabled_ui(!windows.pending, |ui| {
                                                            ui.add_sized(
                                                                [focus_width, ROW_HEIGHT],
                                                                egui::Button::new(label)
                                                                    .corner_radius(
                                                                        theme::CONTROL_RADIUS,
                                                                    )
                                                                    .truncate(),
                                                            )
                                                        })
                                                        .inner
                                                        .on_hover_text(&window.id);
                                                    if focus.clicked() {
                                                        state.local_error = handle
                                                            .focus_remote_window(&window.id)
                                                            .err()
                                                            .map(|e| e.to_string());
                                                    }
                                                    if let Some(size_text) = size_text {
                                                        ui.label(
                                                            RichText::new(size_text)
                                                                .size(theme::TINY)
                                                                .color(p.muted),
                                                        );
                                                    }
                                                    let sizes = ui.add_enabled(
                                                        !windows.pending
                                                            && !window.sizes.is_empty(),
                                                        egui::Button::new("尺寸")
                                                            .corner_radius(theme::PILL_RADIUS),
                                                    );
                                                    if window.sizes.is_empty() {
                                                        sizes.on_disabled_hover_text(
                                                            "远端没有提供可调整的尺寸",
                                                        );
                                                    } else {
                                                        egui::Popup::menu(&sizes)
                                                            .width(WIDTH)
                                                            .show(|ui| {
                                                                menu_style(ui);
                                                                egui::ScrollArea::vertical()
                                                                    .id_salt((
                                                                        "private-remote-window-sizes",
                                                                        &window.id,
                                                                    ))
                                                                    .max_height(320.0)
                                                                    .show(ui, |ui| {
                                                                        for &(width, height) in
                                                                            &window.sizes
                                                                        {
                                                                            let selected = (
                                                                                width, height,
                                                                            ) == (
                                                                                window.width,
                                                                                window.height,
                                                                            );
                                                                            if menu_row(
                                                                                ui,
                                                                                &format!(
                                                                                    "{width} × {height}"
                                                                                ),
                                                                                "",
                                                                                Some(selected),
                                                                                true,
                                                                                false,
                                                                            )
                                                                            .clicked()
                                                                            {
                                                                                state.local_error = handle
                                                                                    .resize_remote_window(
                                                                                        &window.id,
                                                                                        width,
                                                                                        height,
                                                                                    )
                                                                                    .err()
                                                                                    .map(|e| {
                                                                                        e.to_string()
                                                                                    });
                                                                                ui.close();
                                                                            }
                                                                        }
                                                                    });
                                                            });
                                                    }
                                                });
                                            });
                                        }
                                        if windows.windows.is_empty()
                                            && !windows.pending
                                            && windows.error.is_none()
                                        {
                                            ui.label(
                                                RichText::new(
                                                    "暂无窗口。点击刷新以请求远端列表。",
                                                )
                                                .color(p.muted),
                                            );
                                        }
                                    });
                            }
                            SubL2::Mouse => {
                                switch_row(
                                    ui,
                                    "本窗口远程输入",
                                    &mut view.window_control_enabled,
                                )
                                .on_hover_text(
                                    "仅影响当前播放窗口；关闭后释放此窗口的键鼠、触摸和手柄输入（进行中的文件拖放交接除外），其他窗口不受影响。",
                                );
                                section_separator(ui);
                                let can_select_mouse_mode = (snapshot.mouse_mode == MouseMode::View
                                    || snapshot.ready)
                                    && snapshot.mouse_modes_supported
                                    && !snapshot.mouse_pending;
                                let mouse_mode_hint = if !snapshot.mouse_modes_supported {
                                    Some("当前设备或权限配置暂不支持切换鼠标模式")
                                } else if snapshot.mouse_pending {
                                    Some("键鼠控制正在切换或恢复中，请稍候")
                                } else if snapshot.mouse_mode != MouseMode::View && !snapshot.ready
                                {
                                    Some("正在等待连接就绪")
                                } else if snapshot.mouse_mode == MouseMode::View {
                                    Some("已为此设备记住偏好，开启键鼠控制后生效")
                                } else {
                                    None
                                };
                                for (mode, label, description) in [
                                    (
                                        MouseMode::Smart,
                                        "智能鼠标",
                                        "根据远端光标和软件状态切换输入方式。",
                                    ),
                                    (
                                        MouseMode::Remote,
                                        "使用被控端鼠标",
                                        "更好的兼容性，光标随视频显示，受网络延迟影响。",
                                    ),
                                    (
                                        MouseMode::Local,
                                        "使用主控端鼠标",
                                        "本地光标即时响应，部分游戏或软件可能不兼容。",
                                    ),
                                ] {
                                    let row = menu_row(
                                        ui,
                                        label,
                                        "",
                                        Some(snapshot.mouse_preference == mode),
                                        can_select_mouse_mode,
                                        false,
                                    );
                                    let row = if let Some(hint) = mouse_mode_hint {
                                        row.on_hover_text(hint)
                                    } else {
                                        row
                                    };
                                    if row.clicked() {
                                        crate::ui::controls::clear_notice(
                                            ctx,
                                            "remote-input-error",
                                        );
                                        state.local_error = handle
                                            .select_mouse_mode(mode)
                                            .err()
                                            .map(|error| error.to_string());
                                    }
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(description)
                                                .size(theme::TINY)
                                                .color(p.muted),
                                        )
                                        .wrap(),
                                    );
                                    ui.add_space(6.0);
                                }
                                separator(ui);
                                ui.add_space(4.0);
                                let preferences = handle.device_preferences();
                                let mut throttle = preferences.mouse_throttle;
                                let mut rate = preferences.mouse_throttle_rate;
                                let mut changed =
                                    switch_row(ui, "鼠标发送节流", &mut throttle).changed();
                                ui.add_enabled_ui(throttle, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        for choice in
                                            crate::features::remote_input::MouseThrottleRate::ALL
                                        {
                                            if md3_segment(
                                                ui,
                                                (sub2_w - 12.0) / 3.0,
                                                choice.label(),
                                                rate == choice,
                                            )
                                            .on_disabled_hover_text("请先开启鼠标发送节流")
                                            .clicked()
                                            {
                                                changed |= rate != choice;
                                                rate = choice;
                                            }
                                        }
                                    });
                                });
                                if changed {
                                    state.local_error = handle
                                        .set_mouse_throttle(throttle, rate)
                                        .err()
                                        .map(|e| format!("{e:#}"));
                                }
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(
                                            "降低高回报率鼠标的输入负担。开启鼠标加速度时，手感可能变化。",
                                        )
                                        .size(theme::TINY)
                                        .color(p.muted),
                                    )
                                    .wrap(),
                                );
                                section_separator(ui);
                                ui.label(
                                    RichText::new(format!(
                                        "退出控制快捷键：{}",
                                        crate::application::viewer_shortcuts::label(
                                            crate::application::viewer_shortcuts::Action::ReleaseMouse,
                                        )
                                    ))
                                    .size(theme::TINY)
                                    .color(p.muted),
                                );
                            }
                            SubL2::Microphone => {
                                let microphone = handle.microphone();
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("音质").size(theme::SMALL).color(p.muted),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(Align::Center),
                                        |ui| {
                                            ui.label(
                                                RichText::new("kbps")
                                                    .size(theme::SMALL)
                                                    .color(p.muted),
                                            );
                                        },
                                    );
                                });
                                let mut quality = microphone.quality();
                                if crate::ui::controls::audio_quality_segments(ui, &mut quality)
                                    && let Err(error) = microphone.set_quality(quality)
                                {
                                    state.local_error = Some(error.to_string());
                                }
                                if let Some(bitrate) = microphone.target_bitrate()
                                    && bitrate < quality.kbps * 1000
                                {
                                    ui.label(
                                        RichText::new(format!(
                                            "本次连接目标码率：{} kbps",
                                            bitrate / 1000
                                        ))
                                        .color(p.muted),
                                    );
                                }
                                ui.add_space(theme::MENU_GROUP_GAP);
                                ui.label(
                                    RichText::new("输入设备").size(theme::SMALL).color(p.muted),
                                );
                                let selected = microphone.selected_input();
                                let inputs = microphone.input_devices();
                                ctx.request_repaint_after(std::time::Duration::from_millis(250));
                                egui::ScrollArea::vertical()
                                    .id_salt("microphone-input-devices")
                                    .max_height(
                                        (ctx.content_rect().height() - 250.0).clamp(100.0, 340.0),
                                    )
                                    .show(ui, |ui| {
                                        if menu_row(
                                            ui,
                                            "跟随系统默认",
                                            "",
                                            Some(selected.is_none()),
                                            true,
                                            false,
                                        )
                                        .clicked()
                                        {
                                            microphone.set_input_device(None);
                                        }
                                        if inputs.updated.is_none() {
                                            ui.label(
                                                RichText::new("正在读取麦克风设备…")
                                                    .color(p.muted),
                                            );
                                        }
                                        for input in &inputs.devices {
                                            if menu_row(
                                                ui,
                                                &input.name,
                                                "",
                                                Some(selected.as_ref() == Some(&input.id)),
                                                true,
                                                false,
                                            )
                                            .on_hover_text(&input.name)
                                            .clicked()
                                            {
                                                microphone.set_input_device(Some(input.id.clone()));
                                            }
                                        }
                                        if inputs.updated.is_some()
                                            && inputs.devices.is_empty()
                                            && inputs.error.is_none()
                                        {
                                            ui.label(
                                                RichText::new("未找到麦克风设备").color(p.muted),
                                            );
                                        }
                                        if inputs.error.is_none()
                                            && selected.as_ref().is_some_and(|id| {
                                                inputs.updated.is_some()
                                                    && !inputs.devices.iter().any(|d| &d.id == id)
                                            })
                                        {
                                            ui.label(
                                                RichText::new(
                                                    "所选麦克风已断开，请重新连接或选择其他设备",
                                                )
                                                .color(p.muted),
                                            );
                                        }
                                    });
                                crate::ui::controls::observe_notice(
                                    ui.ctx(),
                                    "microphone-device-query",
                                    "麦克风设备",
                                    crate::ui::controls::DialogIcon::Error,
                                    inputs.error.as_deref(),
                                );
                            }
                        }
                    });
                });
            state.l2_rect = Some(l2_area.response.rect);
            if close_l2 {
                state.l2 = None;
                state.l2_rect = None;
            }
        } else {
            state.l2_rect = None;
        }
    } else {
        state.l1_rect = None;
        state.l2_rect = None;
    }

    // Format confirmation modal (renders on Order::Foreground above all cascading menus)
    if let Some((target, proposed)) = state.format_confirm {
        let current = handle.snapshot().settings;
        let response = egui::Modal::new(egui::Id::new("stream-format-confirmation"))
            .frame(crate::ui::controls::dialog_frame())
            .show(ctx, |ui| {
                ui.set_width(340.0);
                let close = crate::ui::controls::dialog_header(
                    ui,
                    "调整显示效果？",
                    crate::ui::controls::DialogIcon::Info,
                    true,
                );
                ui.label("双方设备需要使用以下组合：");
                ui.label(format!(
                    "{} · {} · {}",
                    proposed.quality.label(),
                    if proposed.true_color {
                        "YUV 4:4:4"
                    } else {
                        "YUV 4:2:0"
                    },
                    if proposed.hdr { "HDR" } else { "SDR" }
                ));
                if proposed.quality != current.quality {
                    ui.label("画质会一并调整。");
                }
                let (apply, cancel) = crate::ui::controls::dialog_actions(
                    ui,
                    Some(crate::ui::controls::DialogAction::new("应用")),
                    Some("取消"),
                );
                if close || cancel {
                    state.format_confirm = None;
                }
                if apply {
                    state.local_error = handle
                        .apply_format(target, proposed)
                        .err()
                        .map(|e| e.to_string());
                    state.format_confirm = None;
                    settings = handle.snapshot().settings;
                    state.dirty = false;
                }
            });
        if response.should_close() {
            state.format_confirm = None;
        }
    }

    if let Some(action) = action {
        let result = match action {
            Action::Apply if handle.frame_rate_needs_super_screen(screen_id, settings) => {
                let (width, height, dpi) = topology_menu::local_parameters(ctx, handle, local_size);
                topology_menu::request(
                    ctx,
                    handle,
                    screen_id,
                    crate::features::stream_control::DisplayTopologyAction::FrameRate {
                        settings,
                        width,
                        height,
                        dpi,
                    },
                );
                settings = snapshot.settings;
                Ok(0)
            }
            Action::Apply => handle.apply(settings),
            Action::Color(enabled) | Action::Hdr(enabled) => {
                let hdr_change = matches!(action, Action::Hdr(_));
                match handle.propose_format(
                    (!hdr_change).then_some(enabled),
                    hdr_change.then_some(enabled),
                ) {
                    Ok(proposed) => {
                        let current = handle.snapshot().settings;
                        let extra_change = proposed.quality != current.quality
                            || (hdr_change && proposed.true_color != current.true_color)
                            || (!hdr_change && proposed.hdr != current.hdr);
                        if extra_change {
                            state.format_confirm = Some((screen_id, proposed));
                            Ok(0)
                        } else {
                            let result = handle.apply_format(screen_id, proposed);
                            settings = handle.snapshot().settings;
                            result
                        }
                    }
                    Err(error) => Err(error),
                }
            }
        };
        match result {
            Ok(sequence) => {
                state.local_error = None;
                state.dirty = false;
                tracing::info!(
                    sequence,
                    ?settings,
                    "runtime stream settings requested from GUI"
                );
            }
            Err(error) => {
                state.local_error = Some(error.to_string());
                if !state.dirty {
                    settings = snapshot.settings;
                }
            }
        }
    }
    state.settings = Some(settings);
    state.open = open && !close;
}
