//! Shared visual language for every native UI surface (Material Design 3 dark tokens).
//! Layout is page-specific; palette, typography and control density live here.
use egui::{Color32, FontId, Stroke};
use std::sync::RwLock;
use std::sync::atomic::{AtomicU64, Ordering};

/// Runtime Material Design 3 color tokens shared between the GPUI control center
/// and egui-based viewer/overlay windows so switching palettes or light/dark mode
/// updates remote-control UI live.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LivePalette {
    pub dark: bool,
    pub bg: Color32,
    pub sidebar: Color32,
    pub surface: Color32,
    pub surface_high: Color32,
    pub surface_highest: Color32,
    pub line: Color32,
    pub outline: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub disabled: Color32,
    pub accent: Color32,
    pub on_primary: Color32,
    pub hover: Color32,
    pub selected: Color32,
    pub on_selected: Color32,
    pub selection: Color32,
    pub active: Color32,
    pub danger_fill: Color32,
    pub on_danger: Color32,
    pub scrim: Color32,
}

impl Default for LivePalette {
    fn default() -> Self {
        Self {
            dark: true,
            bg: BG,
            sidebar: SIDEBAR,
            surface: SURFACE,
            surface_high: SURFACE_HIGH,
            surface_highest: SURFACE_HIGHEST,
            line: LINE,
            outline: OUTLINE,
            text: TEXT,
            muted: MUTED,
            disabled: DISABLED,
            accent: ACCENT,
            on_primary: ON_PRIMARY,
            hover: HOVER,
            selected: SELECTED,
            on_selected: ON_SELECTED,
            selection: SELECTION,
            active: ACTIVE,
            danger_fill: DANGER_FILL,
            on_danger: ON_DANGER,
            scrim: VIEWER_SCRIM,
        }
    }
}

static LIVE_PALETTE: RwLock<Option<LivePalette>> = RwLock::new(None);
static LIVE_VERSION: AtomicU64 = AtomicU64::new(1);

pub fn live() -> LivePalette {
    LIVE_PALETTE
        .read()
        .ok()
        .and_then(|g| *g)
        .unwrap_or_default()
}

#[cfg(target_os = "linux")]
pub fn set_live(palette: LivePalette) {
    if let Ok(mut guard) = LIVE_PALETTE.write() {
        if guard.as_ref() == Some(&palette) {
            return;
        }
        *guard = Some(palette);
        LIVE_VERSION.fetch_add(1, Ordering::Release);
    }
}

/// Apply the current live MD3 palette to an `egui::Context` when its version changes.
pub fn sync_egui(ctx: &egui::Context) {
    let version = LIVE_VERSION.load(Ordering::Acquire);
    let key = egui::Id::new("openuuyc-live-theme-version");
    let applied = ctx.data(|d| d.get_temp::<u64>(key)).unwrap_or(0);
    if applied == version {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(key, version));
    apply_palette_to_ctx(ctx, live());
}

// Material Design 3 dark tonal surface hierarchy
pub const BG: Color32 = Color32::from_rgb(17, 19, 24);
pub const SIDEBAR: Color32 = Color32::from_rgb(24, 27, 32);
pub const SURFACE: Color32 = Color32::from_rgb(30, 33, 39);
pub const SURFACE_HIGH: Color32 = Color32::from_rgb(40, 43, 50);
pub const SURFACE_HIGHEST: Color32 = Color32::from_rgb(51, 55, 64);

// Outline & content roles
pub const LINE: Color32 = Color32::from_rgb(60, 65, 74);
pub const OUTLINE: Color32 = Color32::from_rgb(139, 144, 154);
pub const TEXT: Color32 = Color32::from_rgb(226, 226, 233);
pub const MUTED: Color32 = Color32::from_rgb(185, 190, 201);

// Primary, secondary container & semantic roles
pub const ACCENT: Color32 = Color32::from_rgb(168, 199, 250);
pub const ON_PRIMARY: Color32 = Color32::from_rgb(6, 46, 111);
pub const GREEN: Color32 = Color32::from_rgb(126, 217, 164);
pub const AMBER: Color32 = Color32::from_rgb(242, 201, 125);
pub const RED: Color32 = Color32::from_rgb(255, 180, 171);
pub const DANGER_FILL: Color32 = Color32::from_rgb(147, 0, 10);
pub const ON_DANGER: Color32 = Color32::from_rgb(255, 218, 214);
pub const CONTROLLED_TITLE_BG: Color32 = Color32::from_rgb(94, 27, 36);
pub const CONTROLLED_TITLE_LINE: Color32 = Color32::from_rgb(147, 45, 59);
pub const CONTROLLED_TITLE_TEXT: Color32 = Color32::from_rgb(255, 218, 214);
#[allow(dead_code)]
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(95, 152, 242);
#[allow(dead_code)]
pub const ACCENT_ACTIVE: Color32 = Color32::from_rgb(61, 118, 212);
#[allow(dead_code)]
pub const DANGER_HOVER: Color32 = Color32::from_rgb(184, 67, 79);
#[allow(dead_code)]
pub const DANGER_ACTIVE: Color32 = Color32::from_rgb(138, 46, 56);
pub const CONTROLLED_TITLE_BRAND_MAX: f32 = 210.0;
pub const CONTROLLED_TITLE_GAP: f32 = 12.0;

// Interactive state layers
pub const HOVER: Color32 = Color32::from_rgb(44, 49, 59);
#[cfg_attr(not(windows), allow(dead_code))]
pub const WINDOW_BORDER: Color32 = Color32::from_rgb(76, 86, 104);
pub const BORDER_FOCUS: Color32 = ACCENT;
pub const SELECTED: Color32 = Color32::from_rgb(43, 62, 90);
pub const ON_SELECTED: Color32 = Color32::from_rgb(211, 227, 253);
pub const SELECTION: Color32 = Color32::from_rgb(31, 63, 107);
pub const ACTIVE: Color32 = Color32::from_rgb(52, 76, 110);
pub const DISABLED: Color32 = Color32::from_rgb(110, 115, 125);
pub const VIEWER_SCRIM: Color32 = Color32::from_rgba_premultiplied(12, 14, 18, 232);
pub const CONNECTION_WALLPAPER_DIM: u8 = 178;
pub const CONNECTION_WALLPAPER_DETAIL_DIM: u8 = 218;

pub const BODY: f32 = 14.0;
// The file send target window exists on Windows only.
#[cfg_attr(not(windows), allow(dead_code))]
pub const FILE_SEND_WIDTH: f32 = 380.0;
#[cfg_attr(not(windows), allow(dead_code))]
pub const FILE_SEND_HEIGHT: f32 = 78.0;
#[cfg_attr(not(windows), allow(dead_code))]
pub const FILE_SEND_ROW_HEIGHT: f32 = 26.0;
#[cfg_attr(not(windows), allow(dead_code))]
pub const FILE_SEND_VISIBLE_ROWS: usize = 5;
pub const COMPACT_TEXT: f32 = 13.0;
pub const DIAGNOSTIC_POPUP_WIDTH: f32 = 320.0;
pub const TASK_PROGRESS_HEIGHT: f32 = 3.0;
pub const SMALL: f32 = 12.0;
pub const TINY: f32 = 11.0;
pub const ICON_STROKE: f32 = 1.35;
pub const VIEWER_CAPTION_BUTTON: f32 = 30.0;
/// 标题栏右侧动作区的固定宽度：每个按钮 VIEWER_CAPTION_BUTTON 再加 4px 间距，
/// 全屏按钮宽 VIEWER_FULLSCREEN_BUTTON_WIDTH，两头各留 4px。这是抢标题和屏标签
/// 地方换来的，加减按钮时要跟着改，不然排在最左边（最后添加）的按钮会被裁掉。
#[cfg_attr(not(windows), allow(dead_code))]
pub const VIEWER_ACTIONS_WIDTH: f32 = 282.0 + VIEWER_FULLSCREEN_BUTTON_WIDTH + 4.0;
/// 全屏按钮比其他按钮宽，触屏上好点。
pub const VIEWER_FULLSCREEN_BUTTON_WIDTH: f32 = 44.0;
pub const VIEWER_FLOATING_WIDTH: f32 = 1100.0;
/// The collapsed fullscreen control is deliberately small. It is click-to-open
/// so moving the remote pointer across the top edge does not steal the input.
pub const VIEWER_FULLSCREEN_HANDLE_HIT_SIZE: egui::Vec2 = egui::vec2(96.0, 12.0);
pub const VIEWER_FULLSCREEN_HANDLE_SIZE: egui::Vec2 = egui::vec2(64.0, 3.0);
pub const VIEWER_FULLSCREEN_HANDLE_CENTER_Y: f32 = 8.0;
/// A finger cannot hit the small pointer strip, so a tap on the collapsed
/// handle keeps the original, wider top-edge target.
pub const VIEWER_FULLSCREEN_HANDLE_TOUCH_SIZE: egui::Vec2 = egui::vec2(340.0, 14.0);
pub const SESSION_STATUS_WIDTH: f32 = 280.0;
pub const INPUT_WARNING_WIDTH: f32 = 360.0;
pub const INPUT_WARNING_MARGIN: f32 = 12.0;
pub const NOTIFICATION_WIDTH: f32 = 380.0;
pub const NOTIFICATION_MARGIN: f32 = 16.0;
pub const NOTIFICATION_PADDING: egui::Margin = egui::Margin::symmetric(12, 10);
pub const NOTIFICATION_GAP: f32 = 4.0;
pub const NOTIFICATION_HEADER_HEIGHT: f32 = 24.0;
pub const NOTIFICATION_ACTION_HEIGHT: f32 = 26.0;
pub const NOTIFICATION_ACTION_GAP: f32 = 8.0;
pub const NOTIFICATION_PROGRESS_HEIGHT: f32 = 4.0;
pub const NOTIFICATION_MIN_HEIGHT: f32 = 80.0;
pub const NOTIFICATION_MAX_HEIGHT: f32 = 520.0;
pub const MICRO: f32 = 10.0;
pub const SECTION: f32 = 16.0;
pub const DIALOG_TITLE: f32 = 21.0;
pub const UPDATE_DIALOG_WIDTH: f32 = 520.0;
pub const MAINTENANCE_WINDOW_SIZE: [f32; 2] = [580.0, 420.0];
pub const TAKEOVER_DIALOG_WIDTH: f32 = 440.0;
pub const DEVICE_STATUS_SIZE: [f32; 2] = [106.0, 26.0];
pub const REMOTE_UPGRADE_WIDTH: f32 = 408.0;
pub const DIALOG_MARGIN: i8 = 20;
pub const MESSAGE_DIALOG_WIDTH: f32 = 440.0;
pub const DIALOG_HEADER_HEIGHT: f32 = 32.0;
pub const DIALOG_HEADING: f32 = 18.0;
pub const DIALOG_HEADER_GAP: f32 = 16.0;
pub const DIALOG_ACTION_GAP: f32 = 20.0;
pub const DIALOG_ACTION_WIDTH: f32 = 104.0;
pub const UPDATE_MESSAGE_HEIGHT: f32 = 132.0;
pub const RELEASE_NOTES_HEIGHT: f32 = 300.0;
pub const TITLE: f32 = 25.0;
pub const BRAND: f32 = 17.0;
pub const CONTROL_HEIGHT: f32 = 36.0;
pub const INPUT_MARGIN: egui::Margin = egui::Margin::symmetric(14, 7);
pub const INPUT_COMPACT_MARGIN: egui::Margin = egui::Margin::symmetric(10, 4);
pub const MAPPING_WINDOW_SIZE: [f32; 2] = [920.0, 520.0];
pub const FILES_WINDOW_SIZE: [f32; 2] = [1280.0, 820.0];
pub const FILES_WINDOW_MIN: [f32; 2] = [940.0, 640.0];
pub const FILES_MARGIN: i8 = 12;
pub const FILES_TASK_HEIGHT: f32 = 210.0;
pub const FILES_ROW_HEIGHT: f32 = 30.0;
pub const FILES_DIALOG_WIDTH: f32 = 480.0;
pub const FILES_PANE_MIN: f32 = 420.0;
pub const FILES_PANE_MIN_HEIGHT: f32 = 300.0;
pub const FILES_SPLITTER: f32 = 8.0;
pub const FILES_QUEUE_ROW: f32 = 50.0;
pub const FILES_DATE_WIDTH: f32 = 118.0;
pub const FILES_SIZE_WIDTH: f32 = 78.0;
pub const FILES_NAV_HEIGHT: f32 = 30.0;
pub const FILES_NAV_GAP: f32 = 4.0;
pub const FILES_PATH_INSET: f32 = 4.0;
pub const FILES_BROWSER_HEADER: f32 = 144.0;
pub const MAPPING_WINDOW_MIN: [f32; 2] = [880.0, 480.0];
pub const MAPPING_MARGIN: i8 = 20;
pub const MAPPING_ROW_HEIGHT: f32 = 72.0;
pub const MAPPING_LINE_HEIGHT: f32 = 20.0;
pub const MAPPING_TABLE_HEADER: f32 = 34.0;
pub const MAPPING_DIALOG_WIDTH: f32 = 560.0;
pub const MAPPING_EMPTY_HEIGHT: f32 = 202.0;
pub const MAPPING_ENDPOINT_HEIGHT: f32 = 192.0;
pub const SWITCH_SIZE: egui::Vec2 = egui::vec2(52.0, 30.0);
pub const COMPACT_SWITCH_SIZE: egui::Vec2 = egui::vec2(38.0, 22.0);
pub const COMPACT_HEIGHT: f32 = 26.0;
pub const DIAGNOSTICS_BODY_MIN_HEIGHT: f32 = 350.0;
pub const DIAGNOSTICS_LABEL_WIDTH: f32 = 106.0;
pub const DIAGNOSTICS_ROW_HEIGHT: f32 = 28.0;
pub const DIAGNOSTICS_GAP: f32 = 10.0;
#[cfg_attr(not(windows), allow(dead_code))]
pub const DIAGNOSTICS_ACTION_WIDTH: f32 = 112.0;
pub const MENU_HEIGHT: f32 = 28.0;
pub const MENU_GROUP_GAP: f32 = 8.0;
pub const AUDIO_WINDOW_SIZE: [f32; 2] = [480.0, 464.0];
pub const AUDIO_COMPACT_SIZE: [f32; 2] = [420.0, 140.0];
pub const SHORTCUT_ROW_HEIGHT: f32 = 56.0;
pub const SHORTCUT_LABEL_WIDTH: f32 = 184.0;
pub const PERFORMANCE_WIDTH: f32 = 540.0;
pub const PERFORMANCE_LABEL_WIDTH: f32 = 102.0;
pub const PERFORMANCE_ROW_HEIGHT: f32 = 44.0;
pub const PERFORMANCE_ALERT_SIZE: f32 = 48.0;
pub const PERFORMANCE_ALERT_GAP: f32 = 16.0;
pub const PERFORMANCE_ALERT_MARGIN: f32 = 20.0;
pub const SCREEN_TAB_HEIGHT: f32 = 30.0;
pub const WINDOW_TITLE_CONTENT_HEIGHT: f32 = 36.0;
// The controls add 4 px at the right; together with the frame stroke this
// matches the 7 px above/below a 30 px button in the 36 px caption content.
pub const WINDOW_TITLE_MARGIN: egui::Margin = egui::Margin {
    left: 10,
    right: 2,
    top: 3,
    bottom: 3,
};
pub const WINDOW_TITLE_STROKE: f32 = 1.0;
pub const WINDOW_CONTROLS_WIDTH: f32 = 106.0;
pub const CONNECTION_CONTENT_WIDTH: f32 = 440.0;
pub const CONNECTION_STAGE_WIDTH: f32 = 224.0;
pub const CONNECTION_DETAIL_TIME_WIDTH: f32 = 64.0;
pub const CONNECTION_DETAIL_TITLE_WIDTH: f32 = 160.0;
pub const VIEWER_IDENTITY_MAX_WIDTH: f32 = 200.0;
pub const WINDOW_LOGO_SIZE: f32 = 24.0;
#[cfg_attr(not(windows), allow(dead_code))]
pub const VIEWER_IDENTITY_GAP: f32 = 16.0;
pub const DEVICE_MENU_WIDTH: f32 = 248.0;
pub const DEVICE_MENU_ROW_HEIGHT: f32 = 40.0;
pub const DEVICE_MENU_ROW_GAP: f32 = 2.0;
pub const SCREEN_TAB_MIN_WIDTH: f32 = 108.0;
pub const SCREEN_TAB_MAX_WIDTH: f32 = 184.0;
pub const CONTEXT_MENU_WIDTH: f32 = 248.0;
pub const NAV_HEIGHT: f32 = 40.0;
pub const SIDEBAR_WIDTH: f32 = 212.0;
pub const AUTH_QR_SIZE: f32 = 216.0;
pub const AUTH_COUNTRY_WIDTH: f32 = 64.0;
pub const AUTH_CODE_ACTION_WIDTH: f32 = 128.0;
pub const ASSIST_ID_WIDTH: f32 = 216.0;
pub const ASSIST_COLUMN_GAP: f32 = 24.0;
pub const ASSIST_INPUT_WIDTH: f32 = 232.0;
pub const ASSIST_SHARE_WIDTH: f32 = 112.0;
pub const ASSIST_RECENT_SIZE: egui::Vec2 = egui::vec2(216.0, 56.0);
pub const ASSIST_CARD_MARGIN: i8 = 20;
pub const ASSIST_HEADER_MARGIN: egui::Margin = egui::Margin::symmetric(20, 14);
pub const CONTROL_RADIUS: u8 = 10;
pub const CHIP_RADIUS: u8 = 8;
pub const PANEL_RADIUS: u8 = 16;
pub const DIALOG_RADIUS: u8 = 22;
pub const PILL_RADIUS: u8 = 20;

pub fn typography(style: &mut egui::Style, height: f32) {
    let size = if height < CONTROL_HEIGHT {
        COMPACT_TEXT
    } else {
        BODY
    };
    style
        .text_styles
        .insert(egui::TextStyle::Body, FontId::proportional(size));
    style
        .text_styles
        .insert(egui::TextStyle::Button, FontId::proportional(size));
    style
        .text_styles
        .insert(egui::TextStyle::Small, FontId::proportional(SMALL));
    style
        .text_styles
        .insert(egui::TextStyle::Heading, FontId::proportional(TITLE));
}

pub fn configure(ctx: &egui::Context) {
    let version = LIVE_VERSION.load(Ordering::Acquire);
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("openuuyc-live-theme-version"), version));
    apply_palette_to_ctx(ctx, live());
}

fn apply_palette_to_ctx(ctx: &egui::Context, p: LivePalette) {
    let (pref, theme_key, base_visuals) = if p.dark {
        (egui::ThemePreference::Dark, egui::Theme::Dark, egui::Visuals::dark())
    } else {
        (egui::ThemePreference::Light, egui::Theme::Light, egui::Visuals::light())
    };
    ctx.set_theme(pref);
    let mut style = (*ctx.style_of(theme_key)).clone();
    style.visuals = base_visuals;
    style.visuals.panel_fill = p.bg;
    style.visuals.window_fill = p.surface_high;
    style.visuals.window_stroke = Stroke::new(1.0, p.line);
    style.visuals.extreme_bg_color = p.surface_high;
    style.visuals.override_text_color = Some(p.text);
    style.visuals.weak_text_color = Some(p.muted);
    style.visuals.error_fg_color = RED;
    style.visuals.warn_fg_color = AMBER;
    style.visuals.selection.bg_fill = p.selection;
    style.visuals.selection.stroke = Stroke::new(1.5, p.accent);
    style.visuals.window_corner_radius = PANEL_RADIUS.into();
    style.visuals.menu_corner_radius = CONTROL_RADIUS.into();
    let shadow_alpha = if p.dark { 96 } else { 36 };
    style.visuals.popup_shadow = egui::epaint::Shadow {
        offset: [0, 6],
        blur: 18,
        spread: 0,
        color: Color32::from_black_alpha(shadow_alpha),
    };
    style.visuals.window_shadow = egui::epaint::Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(if p.dark { 110 } else { 42 }),
    };
    style.visuals.interact_cursor = Some(egui::CursorIcon::PointingHand);
    super::controls::configure(&mut style, CONTROL_HEIGHT);
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.interaction.selectable_labels = false;
    ctx.set_style_of(theme_key, style);
}

/// Graph colors communicate different node/port meanings within the same theme.
pub mod graph {
    use egui::Color32;
    pub const SOURCE: Color32 = Color32::from_rgb(77, 190, 178);
    pub const VIDEO: Color32 = Color32::from_rgb(101, 161, 240);
    pub const OVERLAY: Color32 = Color32::from_rgb(183, 136, 235);
    pub const INPUT: Color32 = Color32::from_rgb(232, 128, 137);
    pub const ANALYSIS: Color32 = Color32::from_rgb(225, 180, 91);
    pub const PORT_FRAME: Color32 = Color32::from_rgb(90, 160, 255);
    pub const PORT_DRAW: Color32 = Color32::from_rgb(100, 215, 150);
    pub const PORT_LAYER: Color32 = Color32::from_rgb(205, 145, 255);
    pub const PORT_DETECTIONS: Color32 = Color32::from_rgb(240, 185, 80);
    pub const PORT_INPUT: Color32 = Color32::from_rgb(240, 110, 110);
    pub const PORT_ACTIVATION: Color32 = Color32::from_rgb(240, 210, 110);
}
pub const ANNOTATION_BUTTON: f32 = 30.0;
pub const ANNOTATION_PANEL_MARGIN: i8 = 8;
pub const ANNOTATION_HEADER_HEIGHT: f32 = 22.0;
#[cfg_attr(not(windows), allow(dead_code))]
pub const ANNOTATION_ROW_GAP: f32 = 6.0;
pub const ANNOTATION_CLEAR_WIDTH: f32 = 360.0;
#[cfg_attr(not(windows), allow(dead_code))]
pub const ANNOTATION_WIDTH: f32 = 300.0;
pub const ANNOTATION_TOOL_SIZE: f32 = 32.0;
#[cfg_attr(not(windows), allow(dead_code))]
pub const ANNOTATION_TOOL_GAP: f32 = 4.0;
pub const ANNOTATION_PICKER_WIDTH: f32 = 256.0;
pub const ANNOTATION_COLOR_WIDTH: f32 = 100.0;
pub const ANNOTATION_SIZE_WIDTH: f32 = 96.0;
pub const ANNOTATION_BOARD_PICKER_WIDTH: f32 = 220.0;
pub const ANNOTATION_BOARD_SWATCH: egui::Vec2 = egui::vec2(68.0, 54.0);
pub const ANNOTATION_BRAND_TILE: [u8; 3] = [16, 20, 26];
pub const ANNOTATION_BRAND_PADDING: f32 = 24.0;
pub const ANNOTATION_BRAND_LOGO_SIZE: f32 = 56.0;
pub const ANNOTATION_BRAND_TITLE_SIZE: f32 = 26.0;
pub const ANNOTATION_BRAND_INFO_SIZE: f32 = 13.0;
pub const ANNOTATION_BRAND_GAP: f32 = 16.0;
pub const ANNOTATION_BRAND_BLUE: [u8; 3] = [67, 145, 255];
pub const ANNOTATION_BRAND_WHITE: [u8; 3] = [231, 235, 242];
pub const ANNOTATION_BRAND_ON_LIGHT: [[u8; 3]; 2] = [[45, 58, 76], [104, 119, 137]];
pub const ANNOTATION_BRAND_ON_DARK: [[u8; 3]; 2] = [[223, 231, 241], [153, 174, 191]];
pub const ANNOTATION_COLOR_PLANE_HEIGHT: f32 = 148.0;
pub const ANNOTATION_COLOR_BAR_HEIGHT: f32 = 14.0;
pub const ANNOTATION_BOARD_COLORS: [(&str, [u8; 3]); 3] = [
    ("白色", [255, 255, 255]),
    ("深色", [24, 28, 32]),
    ("绿色", [20, 74, 58]),
];
pub const ANNOTATION_COLORS: [[u8; 3]; 6] = [
    [255, 68, 68],
    [255, 190, 64],
    [83, 211, 159],
    [67, 145, 255],
    [198, 115, 255],
    [255, 255, 255],
];

#[cfg_attr(not(windows), allow(dead_code))]
pub const POINTER_DEFAULT_SIZE: f32 = 20.0;
#[cfg_attr(not(windows), allow(dead_code))]
pub const POINTER_LEFT_CLICK: Color32 = ACCENT;
#[cfg_attr(not(windows), allow(dead_code))]
pub const POINTER_RIGHT_CLICK: Color32 = AMBER;
