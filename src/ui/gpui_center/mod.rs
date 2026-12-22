//! Linux Material Design 3 control center built on Longbridge GPUI Kit + `gpui-kit-material`.
//!
//! Runs on the main thread while `desktop-media-owner` (winit + wgpu) stays alive on a
//! background thread for system tray, single-instance socket, host service, and viewer windows.
use crate::account::power::PowerAction;
use crate::application::app::gpui_bridge::{
    self, Action, DeviceItem, Snapshot, Tone,
};
use anyhow::Result;
use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::{prelude::*, *};
use gpui_kit_material::color::themes::{Contrast, ThemeId, ThemeMode};
use gpui_kit_material::icons::{Assets, Icon, Style, Symbol};
use gpui_kit_material::{prelude::*, theme};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

mod devices;
mod easytier;
mod login;
mod os_icons;
mod pages;
mod terminal;

const TITLE_BAR_HEIGHT: f32 = 46.0;
const TOOLTIP_SHOW_DELAY: Duration = Duration::from_millis(250);

const PALETTES: [(ThemeId, &str); 6] = [
    (ThemeId::Baseline, "默认紫蓝"),
    (ThemeId::Ocean, "海洋蓝"),
    (ThemeId::Forest, "森林绿"),
    (ThemeId::Vibrant, "活力青"),
    (ThemeId::Sunset, "日落橙"),
    (ThemeId::Neutral, "中性灰"),
];

pub(super) fn sym(name: &str) -> Icon {
    Symbol::named(name)
        .or_else(|| Symbol::named("circle"))
        .expect("fallback Material Symbol exists")
        .icon()
        .style(Style::Rounded)
        .into()
}

pub(super) fn nav_sym(name: &str) -> NavIcon {
    NavIcon::symbol(
        Symbol::named(name)
            .or_else(|| Symbol::named("circle"))
            .expect("fallback Material Symbol exists"),
    )
}

pub(super) fn status_kind(tone: Tone) -> StatusKind {
    match tone {
        Tone::Green => StatusKind::Success,
        Tone::Amber => StatusKind::Warning,
        Tone::Red => StatusKind::Danger,
        Tone::Accent => StatusKind::Tonal,
        Tone::Muted => StatusKind::Neutral,
    }
}

pub(super) fn grouped_id(id: &str) -> String {
    if id.len() == 9 && id.bytes().all(|b| b.is_ascii_digit()) {
        format!("{} {} {}", &id[..3], &id[3..6], &id[6..])
    } else {
        id.to_owned()
    }
}

/// Helper to construct a Material 3 card with inner padding/layout placed INSIDE
/// `CardSurface` (since `MaterialCard`'s `Styled` refines its outer wrapper).
pub(super) fn m3_card(
    id: impl Into<ElementId>,
    variant: CardVariant,
    radius: Pixels,
    body: Div,
) -> MaterialCard {
    MaterialCard::new(id, variant)
        .w_full()
        .rounded(radius)
        .child(body.w_full())
}

/// Wrap an icon-only or compact button with a Material 3 plain hover tooltip.
pub(super) fn tip(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    trigger: impl IntoElement,
) -> MaterialTooltip {
    MaterialTooltip::plain(id, text)
        .show_delay(TOOLTIP_SHOW_DELAY)
        .trigger(trigger)
}

/// Wrap a top-edge control (such as a title-bar button) with a bottom-placed tooltip.
pub(super) fn tip_below(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    trigger: impl IntoElement,
) -> MaterialTooltip {
    MaterialTooltip::plain(id, text)
        .placement(gpui_kit::base::Placement::Bottom)
        .show_delay(TOOLTIP_SHOW_DELAY)
        .trigger(trigger)
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Page {
    #[default]
    Mine,
    All,
    Assist,
    Terminals,
    Mr,
    EasyTier,
    Settings,
    Detail,
}

impl Page {
    fn key(self) -> &'static str {
        match self {
            Self::Mine => "mine",
            Self::All => "all",
            Self::Assist => "assist",
            Self::Terminals => "terminals",
            Self::Mr => "mr",
            Self::EasyTier => "easytier",
            Self::Settings => "settings",
            Self::Detail => "mine",
        }
    }

    fn from_key(key: &str) -> Self {
        match key {
            "all" => Self::All,
            "assist" => Self::Assist,
            "terminals" => Self::Terminals,
            "mr" => Self::Mr,
            "easytier" => Self::EasyTier,
            "settings" => Self::Settings,
            _ => Self::Mine,
        }
    }

    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Mine => "我的设备",
            Self::All => "全部设备",
            Self::Assist => "远程协助",
            Self::Terminals => "终端会话",
            Self::Mr => "MR 设备",
            Self::EasyTier => "EasyTier Remote",
            Self::Settings => "设置与系统",
            Self::Detail => "设备详情",
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum DeviceFilter {
    #[default]
    All,
    Online,
    Offline,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum SettingsTab {
    #[default]
    General,
    Host,
    Media,
    Diagnostics,
    About,
}

impl SettingsTab {
    fn key(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Host => "host",
            Self::Media => "media",
            Self::Diagnostics => "diagnostics",
            Self::About => "about",
        }
    }

    fn from_key(key: &str) -> Self {
        match key {
            "host" => Self::Host,
            "media" => Self::Media,
            "diagnostics" => Self::Diagnostics,
            "about" => Self::About,
            _ => Self::General,
        }
    }
}

struct WindowTracker {
    handle: Option<AnyWindowHandle>,
    view: Option<WeakEntity<ControlCenter>>,
    last_show_gen: u64,
    theme_mode: ThemeMode,
    palette_idx: usize,
}

#[derive(Clone, Copy)]
struct ThemeTransitionFx {
    started: Instant,
    duration: Duration,
    origin: Point<Pixels>,
    accent: Rgba,
    tint: Rgba,
    is_mode_switch: bool,
    to_dark: bool,
}

impl ThemeTransitionFx {
    fn progress(&self) -> f32 {
        (self.started.elapsed().as_secs_f32() / self.duration.as_secs_f32()).clamp(0.0, 1.0)
    }

    fn finished(&self) -> bool {
        self.started.elapsed() >= self.duration
    }
}

pub(crate) fn run(background: bool) -> Result<()> {
    gpui_kit::application()
        .with_assets(Assets::with(os_icons::OsIconAssets))
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            gpui_kit::init(cx);
            gpui_kit_material::init(cx);

            let initial_mode = ThemeMode::Dark;
            let initial_palette = 1usize; // Ocean blue
            let scheme = PALETTES[initial_palette]
                .0
                .scheme(initial_mode, Contrast::Standard);
            theme::init_component_theme(scheme, 1.0, cx);
            publish_live_egui_palette(scheme);

            let tracker = Rc::new(RefCell::new(WindowTracker {
                handle: None,
                view: None,
                last_show_gen: gpui_bridge::show_generation(),
                theme_mode: initial_mode,
                palette_idx: initial_palette,
            }));

            if !background {
                open_center_window(tracker.clone(), cx);
            }

            // Event-driven background coordinator: blocks on the bridge condvar
            // so idle wakeups drop to zero while changes arrive immediately.
            let poll_tracker = tracker.clone();
            cx.spawn(async move |cx| {
                let mut last_version = 0u64;
                let mut last_show_gen = gpui_bridge::show_generation();
                loop {
                    let (changed, show_gen) = cx
                        .background_executor()
                        .spawn(async move {
                            gpui_bridge::wait_for_change(last_version, last_show_gen)
                        })
                        .await;
                    if changed.is_none() && show_gen == last_show_gen {
                        break;
                    }
                    last_show_gen = show_gen;
                    let exit_ready = changed
                        .as_ref()
                        .map(|(_, s)| s.exit_ready)
                        .unwrap_or(false);

                    let should_quit = cx.update(|cx| {
                        if exit_ready {
                            cx.quit();
                            return true;
                        }
                        let mut need_open = false;
                        let mut existing_handle = None;
                        {
                            let mut t = poll_tracker.borrow_mut();
                            if show_gen != t.last_show_gen {
                                t.last_show_gen = show_gen;
                                if let Some(handle) = t.handle {
                                    if cx.windows().contains(&handle) {
                                        existing_handle = Some(handle);
                                    } else {
                                        t.handle = None;
                                        t.view = None;
                                        need_open = true;
                                    }
                                } else {
                                    need_open = true;
                                }
                            }
                        }
                        if let Some(handle) = existing_handle {
                            let _ = handle.update(cx, |_, window, _| {
                                window.activate_window();
                            });
                        } else if need_open {
                            open_center_window(poll_tracker.clone(), cx);
                        }

                        if let Some((ver, snap)) = changed {
                            last_version = ver;
                            let weak = poll_tracker.borrow().view.clone();
                            if let Some(weak) = weak {
                                let _ = weak.update(cx, |center, cx| {
                                    center.apply_snapshot(ver, snap, cx);
                                });
                            }
                        }
                        false
                    });
                    if should_quit {
                        break;
                    }
                }
            })
            .detach();
        });
    Ok(())
}

fn open_center_window(tracker: Rc<RefCell<WindowTracker>>, cx: &mut App) {
    let title = format!("{} · 控制中心", crate::APP_NAME);
    let mut options = title_bar_window_options(
        title,
        px(TITLE_BAR_HEIGHT),
        size(px(1200.0), px(780.0)),
        cx,
    );
    options.app_id = Some("openuuyc".into());
    options.window_min_size = Some(size(px(940.0), px(620.0)));

    let (mode, palette_idx) = {
        let t = tracker.borrow();
        (t.theme_mode, t.palette_idx)
    };
    let tracker_inner = tracker.clone();
    let tracker_task = tracker.clone();
    let task = gpui_kit::open_window(options, cx, move |window, cx| {
        let tracker_close = tracker_inner.clone();
        window.on_window_should_close(cx, move |_, cx| {
            if gpui_bridge::tray_available() {
                let mut t = tracker_close.borrow_mut();
                t.handle = None;
                t.view = None;
                true
            } else {
                gpui_bridge::dispatch(Action::Exit);
                cx.quit();
                true
            }
        });
        cx.new(|cx| ControlCenter::new(window, cx, tracker_inner, mode, palette_idx))
    });
    cx.spawn(async move |cx| {
        if let Ok((handle, view)) = task.await {
            let _ = cx.update(|_| {
                let mut t = tracker_task.borrow_mut();
                t.handle = Some(handle);
                t.view = Some(view.downgrade());
            });
        }
    })
    .detach();
}

pub(super) struct ControlCenter {
    tracker: Rc<RefCell<WindowTracker>>,
    pub(super) version: u64,
    pub(super) snap: Snapshot,
    pub(super) page: Page,
    pub(super) nav_epoch: u64,
    pub(super) detail_id: Option<String>,
    pub(super) detail_parent: Page,
    pub(super) filter: DeviceFilter,
    pub(super) settings_tab: SettingsTab,
    pub(super) theme_mode: ThemeMode,
    pub(super) palette_idx: usize,
    theme_anim_scheduled: bool,
    theme_fx: Option<ThemeTransitionFx>,
    embedded_terminal: Option<Entity<terminal::EmbeddedTerminal>>,

    // Persistent input entities (never recreated on snapshot updates)
    pub(super) search_input: Entity<InputState>,
    pub(super) sms_country_input: Entity<InputState>,
    pub(super) sms_mobile_input: Entity<InputState>,
    pub(super) sms_code_input: Entity<InputState>,
    pub(super) sms_agreed: bool,
    pub(super) assist_id_input: Entity<InputState>,
    pub(super) assist_code_input: Entity<InputState>,
    pub(super) assist_prompt_input: Entity<InputState>,
    pub(super) fav_id_input: Entity<InputState>,
    pub(super) fav_remark_input: Entity<InputState>,
    pub(super) fav_code_input: Entity<InputState>,
    pub(super) rename_input: Entity<InputState>,

    // Local UI state
    pub(super) show_host_code: bool,
    pub(super) copy_toast: Option<String>,
    pub(super) logout_dialog: bool,
    pub(super) fav_dialog: bool,
    pub(super) terminal_confirm: bool,
    pub(super) terminal_local_confirm: bool,
    pub(super) rename_target: Option<(String, String)>,
    pub(super) remove_target: Option<(String, String)>,
    pub(super) power_target: Option<(String, String, PowerAction)>,
    pub(super) qr_cache: Option<(String, Arc<gpui_kit::Image>)>,
    easytier: easytier::EasyTierPanelState,
    _subscriptions: Vec<Subscription>,
}

impl ControlCenter {
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        tracker: Rc<RefCell<WindowTracker>>,
        theme_mode: ThemeMode,
        palette_idx: usize,
    ) -> Self {
        let (version, snap) = gpui_bridge::snapshot();
        let search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("搜索设备名称、ID、系统或版本")
        });
        // TextField owns its own floating label & placeholder; do not set
        // `InputState::placeholder` or it collides with the resting label.
        let sms_country_input = cx.new(|cx| InputState::new(window, cx).default_value("+86"));
        let sms_mobile_input = cx.new(|cx| InputState::new(window, cx));
        let sms_code_input = cx.new(|cx| InputState::new(window, cx));
        let assist_id_input = cx.new(|cx| InputState::new(window, cx));
        let assist_code_input = cx.new(|cx| InputState::new(window, cx));
        let assist_prompt_input = cx.new(|cx| InputState::new(window, cx));
        let fav_id_input = cx.new(|cx| InputState::new(window, cx));
        let fav_remark_input = cx.new(|cx| InputState::new(window, cx));
        let fav_code_input = cx.new(|cx| InputState::new(window, cx));
        let rename_input = cx.new(|cx| InputState::new(window, cx));
        let easytier = easytier::EasyTierPanelState::new(window, cx);

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe(&search_input, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        }));
        subscriptions.push(cx.observe_window_activation(window, |_, window, _| {
            gpui_bridge::dispatch(Action::Focus(window.is_window_active()));
        }));

        let mut this = Self {
            tracker,
            version,
            snap,
            page: Page::Mine,
            nav_epoch: 1,
            detail_id: None,
            detail_parent: Page::Mine,
            filter: DeviceFilter::All,
            settings_tab: SettingsTab::General,
            theme_mode,
            palette_idx,
            theme_anim_scheduled: false,
            theme_fx: None,
            embedded_terminal: None,
            search_input,
            sms_country_input,
            sms_mobile_input,
            sms_code_input,
            sms_agreed: false,
            assist_id_input,
            assist_code_input,
            assist_prompt_input,
            fav_id_input,
            fav_remark_input,
            fav_code_input,
            rename_input,
            show_host_code: false,
            copy_toast: None,
            logout_dialog: false,
            fav_dialog: false,
            terminal_confirm: false,
            terminal_local_confirm: false,
            rename_target: None,
            remove_target: None,
            power_target: None,
            qr_cache: None,
            easytier,
            _subscriptions: subscriptions,
        };
        this.sync_qr_cache();
        this
    }

    fn apply_snapshot(&mut self, version: u64, snap: Snapshot, cx: &mut Context<Self>) {
        let was_signed_in = self.snap.signed_in;
        self.version = version;
        let mut snap = snap;
        // Pre-sort once per snapshot so `render_devices_page` never sorts or
        // allocates lowercase keys on every animation/hover frame.
        snap.devices.sort_by_cached_key(|d| {
            (d.group as u8, !d.online, d.name.to_lowercase(), d.id.clone())
        });
        self.snap = snap;
        self.sync_qr_cache();
        if !was_signed_in && self.snap.signed_in {
            self.nav_epoch = self.nav_epoch.wrapping_add(1);
        }
        if self.page == Page::Detail {
            let still_exists = self
                .detail_id
                .as_deref()
                .is_some_and(|id| self.snap.devices.iter().any(|d| d.id == id));
            if !still_exists {
                self.page = self.detail_parent;
                self.detail_id = None;
                self.nav_epoch = self.nav_epoch.wrapping_add(1);
            }
        }
        if !self.snap.signed_in {
            self.logout_dialog = false;
            self.rename_target = None;
            self.remove_target = None;
            self.power_target = None;
            self.fav_dialog = false;
            self.embedded_terminal = None;
        }
        cx.notify();
    }

    fn sync_qr_cache(&mut self) {
        match &self.snap.qr_uri {
            Some(uri) => {
                if self
                    .qr_cache
                    .as_ref()
                    .is_some_and(|(cached, _)| cached == uri)
                {
                    return;
                }
                if let Some(image) = encode_qr_png(uri) {
                    self.qr_cache = Some((uri.clone(), Arc::new(image)));
                }
            }
            None => {
                self.qr_cache = None;
            }
        }
    }

    pub(super) fn apply_theme(
        &mut self,
        origin: Point<Pixels>,
        is_mode_switch: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        {
            let mut t = self.tracker.borrow_mut();
            t.theme_mode = self.theme_mode;
            t.palette_idx = self.palette_idx;
        }
        let scheme = PALETTES[self.palette_idx]
            .0
            .scheme(self.theme_mode, Contrast::Standard);
        publish_live_egui_palette(scheme);
        if !cx.reduce_motion() {
            let accent = theme::rgba(scheme.get(ColorRole::PRIMARY));
            let tint = theme::rgba(scheme.get(if is_mode_switch {
                ColorRole::SURFACE_CONTAINER_HIGHEST
            } else {
                ColorRole::PRIMARY_CONTAINER
            }));
            self.theme_fx = Some(ThemeTransitionFx {
                started: Instant::now(),
                duration: Duration::from_millis(if is_mode_switch { 540 } else { 460 }),
                origin,
                accent,
                tint,
                is_mode_switch,
                to_dark: self.theme_mode == ThemeMode::Dark,
            });
        } else {
            self.theme_fx = None;
        }
        self.step_theme_transition(window, cx);
        cx.notify();
    }

    fn step_theme_transition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let scheme = PALETTES[self.palette_idx]
            .0
            .scheme(self.theme_mode, Contrast::Standard);
        let theme_running = theme::advance_component_theme(scheme, 1.0, window, cx);
        if self.theme_fx.is_some_and(|fx| fx.finished()) {
            self.theme_fx = None;
            cx.notify();
        }
        let fx_running = self.theme_fx.is_some();
        if fx_running {
            cx.notify();
        }
        if (theme_running || fx_running) && !self.theme_anim_scheduled {
            self.theme_anim_scheduled = true;
            cx.on_next_frame(window, |this, window, cx| {
                this.theme_anim_scheduled = false;
                this.step_theme_transition(window, cx);
            });
        }
    }

    pub(super) fn toggle_mode(
        &mut self,
        origin: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.theme_mode = match self.theme_mode {
            ThemeMode::Dark => ThemeMode::Light,
            ThemeMode::Light => ThemeMode::Dark,
        };
        self.apply_theme(origin, true, window, cx);
    }

    pub(super) fn next_palette(
        &mut self,
        origin: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.palette_idx = (self.palette_idx + 1) % PALETTES.len();
        self.apply_theme(origin, false, window, cx);
    }

    pub(super) fn open_detail(&mut self, id: String, cx: &mut Context<Self>) {
        if self.page != Page::Detail {
            self.detail_parent = self.page;
        }
        self.detail_id = Some(id.clone());
        self.page = Page::Detail;
        self.nav_epoch = self.nav_epoch.wrapping_add(1);
        gpui_bridge::dispatch(Action::RequestDetail(id));
        cx.notify();
    }

    pub(super) fn close_detail(&mut self, cx: &mut Context<Self>) {
        self.page = self.detail_parent;
        self.detail_id = None;
        self.nav_epoch = self.nav_epoch.wrapping_add(1);
        cx.notify();
    }

    pub(super) fn open_embedded_terminal(
        &mut self,
        handle: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(existing) = &self.embedded_terminal
            && existing.read(cx).handle() == handle
            && !existing.read(cx).exited()
        {
            let focus = existing.read(cx).focus_handle();
            window.focus(&focus, cx);
            cx.notify();
            return;
        }
        // Drop previous embedded terminal first so its consumer detaches cleanly.
        self.embedded_terminal = None;
        let term = cx.new(|cx| terminal::EmbeddedTerminal::attach(handle, window, cx));
        self.embedded_terminal = Some(term);
        cx.notify();
    }

    pub(super) fn create_and_open_embedded_terminal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match crate::features::host::terminal::create_local(None) {
            Ok(handle) => {
                self.open_embedded_terminal(handle, window, cx);
            }
            Err(error) => {
                self.copy_toast = Some(format!("新建终端会话失败：{error}"));
                cx.notify();
            }
        }
    }

    pub(super) fn close_embedded_terminal(&mut self, cx: &mut Context<Self>) {
        self.embedded_terminal = None;
        cx.notify();
    }

    pub(super) fn copy_with_toast(
        &mut self,
        text: String,
        toast: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        let toast = toast.into();
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copy_toast = Some(toast.clone());
        cx.notify();
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(2))
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.copy_toast.as_deref() == Some(toast.as_str()) {
                    this.copy_toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn current_detail_device(&self) -> Option<&DeviceItem> {
        let id = self.detail_id.as_deref()?;
        self.snap.devices.iter().find(|d| d.id == id)
    }

    fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let controlled = self.snap.controlled_alert.clone();
        let active_count = self.snap.active_viewers.len();
        let is_dark = self.theme_mode == ThemeMode::Dark;
        let palette_name = PALETTES[self.palette_idx].1;
        let tracker_close = self.tracker.clone();

        TitleBar::new(
            "main-title-bar",
            px(TITLE_BAR_HEIGHT),
            CaptionLabels {
                minimize: "最小化".into(),
                maximize: "最大化".into(),
                restore: "还原".into(),
                close: if self.snap.tray_available {
                    "收进托盘".into()
                } else {
                    "关闭".into()
                },
            },
        )
        .on_close(move |_, cx| {
            if gpui_bridge::tray_available() {
                let mut t = tracker_close.borrow_mut();
                t.handle = None;
                t.view = None;
                true
            } else {
                gpui_bridge::dispatch(Action::Exit);
                cx.quit();
                true
            }
        })
        .bg(if controlled.is_some() {
            color(ColorRole::ERROR_CONTAINER)
        } else {
            color(ColorRole::SURFACE_CONTAINER_LOW)
        })
        .border_b_1()
        .border_color(color(ColorRole::OUTLINE_VARIANT))
        .justify_between()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(26.0))
                        .rounded(RADIUS_SMALL)
                        .bg(color(ColorRole::PRIMARY_CONTAINER))
                        .child(
                            sym("devices")
                                .size(px(16.0))
                                .color(color(ColorRole::ON_PRIMARY_CONTAINER)),
                        ),
                )
                .child(
                    div()
                        .text_size(TEXT_BODY)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if controlled.is_some() {
                            color(ColorRole::ON_ERROR_CONTAINER)
                        } else {
                            color(ColorRole::ON_SURFACE)
                        })
                        .child(format!("{} · 控制中心", crate::APP_NAME)),
                )
                .when_some(controlled, |el, (source, duration)| {
                    el.child(
                        status_chip(StatusKind::Danger)
                            .child(format!("正在被控 · {source} · {duration}")),
                    )
                }),
        )
        .child(
            title_bar_control(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .mr(px(8.0))
                    .when(active_count > 0, |el| {
                        el.child(
                            status_chip(StatusKind::Tonal)
                                .child(format!("{active_count} 个观看窗口")),
                        )
                    })
                    .child({
                        let palette_angle = self
                            .theme_fx
                            .filter(|fx| !fx.is_mode_switch)
                            .map(|fx| {
                                let curve = gpui_kit_material::motion::curve(
                                    gpui_kit_material::motion::MotionToken::FastSpatial,
                                );
                                let t = (fx.started.elapsed().as_secs_f32()
                                    / curve.duration().as_secs_f32())
                                .clamp(0.0, 1.0);
                                0.72 * (1.0 - curve.ease()(t))
                            })
                            .unwrap_or(0.0);
                        tip_below(
                            "tip-theme-palette",
                            format!("切换主题色板（当前：{palette_name}）"),
                            material_button("theme-palette-btn", ButtonVariant::Text)
                                .button_size(ButtonSize::ExtraSmall)
                                .icon(sym("palette").rotate(palette_angle))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .size(px(8.0))
                                                .rounded_full()
                                                .bg(color(ColorRole::PRIMARY)),
                                        )
                                        .child(palette_name),
                                )
                                .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                                    this.next_palette(event.position(), window, cx);
                                })),
                        )
                    })
                    .child({
                        let mode_angle = self
                            .theme_fx
                            .filter(|fx| fx.is_mode_switch)
                            .map(|fx| {
                                let curve = gpui_kit_material::motion::curve(
                                    gpui_kit_material::motion::MotionToken::FastSpatial,
                                );
                                let t = (fx.started.elapsed().as_secs_f32()
                                    / curve.duration().as_secs_f32())
                                .clamp(0.0, 1.0);
                                let dir = if fx.to_dark { -1.0 } else { 1.0 };
                                dir * std::f32::consts::PI * (1.0 - curve.ease()(t))
                            })
                            .unwrap_or(0.0);
                        let mode_label = if is_dark {
                            "切换为浅色主题"
                        } else {
                            "切换为深色主题"
                        };
                        tip_below(
                            "tip-theme-mode",
                            mode_label,
                            IconButton::new(
                                "theme-mode-btn",
                                sym(if is_dark { "light_mode" } else { "dark_mode" })
                                    .rotate(mode_angle),
                                mode_label,
                            )
                            .button_size(ButtonSize::ExtraSmall)
                            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                                this.toggle_mode(event.position(), window, cx);
                            })),
                        )
                    }),
            ),
        )
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let viewing_count = self.snap.devices.iter().filter(|d| d.viewing).count();
        let total_count = self.snap.devices.len();
        let term_count = self.snap.local_terminals.len();
        let fav_count = self.snap.assist.favorites.len();
        let et_peer_count = self.easytier.snapshot.peers.len();

        let mut items = vec![
            NavItem::new("mine", "我的设备", nav_sym("computer")).badge(if viewing_count > 0 {
                NavBadge::Large(viewing_count.to_string().into())
            } else {
                NavBadge::None
            }),
            NavItem::new("all", "全部设备", nav_sym("devices")).badge(if total_count > 0 {
                NavBadge::Large(total_count.to_string().into())
            } else {
                NavBadge::None
            }),
            NavItem::new("assist", "远程协助", nav_sym("support_agent")).badge(if fav_count > 0 {
                NavBadge::Large(fav_count.to_string().into())
            } else {
                NavBadge::None
            }),
            NavItem::new("terminals", "终端会话", nav_sym("terminal")).badge(if term_count > 0 {
                NavBadge::Large(term_count.to_string().into())
            } else {
                NavBadge::None
            }),
            NavItem::new("mr", "MR 设备", nav_sym("headset")),
            NavItem::new("easytier", "EasyTier Remote", nav_sym("hub")).badge(if et_peer_count > 0 {
                NavBadge::Large(et_peer_count.to_string().into())
            } else {
                NavBadge::None
            }),
            NavItem::new("settings", "设置与系统", nav_sym("settings")),
        ];
        // Keep items mutable-clean if future badges are added
        let _ = &mut items;

        let active_key = if self.page == Page::Detail {
            self.detail_parent.key()
        } else {
            self.page.key()
        };

        let account_display = if self.snap.logout_pending {
            "正在退出账号…".to_owned()
        } else if self.snap.account_name.trim().is_empty() {
            "已登录".to_owned()
        } else if let Some(tier) = &self.snap.membership_tier {
            format!("{} · {tier}", self.snap.account_name)
        } else {
            self.snap.account_name.clone()
        };

        div()
            .flex()
            .flex_col()
            .h_full()
            .min_h_0()
            .w(px(252.0))
            .flex_shrink_0()
            .overflow_hidden()
            .bg(color(ColorRole::SURFACE_CONTAINER_LOW))
            .border_r_1()
            .border_color(color(ColorRole::OUTLINE_VARIANT))
            .child(
                // Isolate NavigationDrawer's `h_full()` inside a positioned box so
                // it never pushes the account footer below the window bottom.
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(
                        div().absolute().inset_0().child(
                            NavigationDrawer::new("center-nav-drawer", "主导航")
                                .items(items)
                                .section(2, "协作与设备")
                                .section(6, "系统")
                                .selected(active_key)
                                .dense(true)
                                .width(252.0)
                                .open(true)
                                .on_change(cx.listener(
                                    |this, value: &SharedString, _, cx| {
                                        let next = Page::from_key(value.as_ref());
                                        if next == Page::Assist && this.page != Page::Assist {
                                            gpui_bridge::dispatch(Action::RefreshAssist);
                                        }
                                        if next == Page::EasyTier {
                                            this.ensure_easytier_loaded(cx);
                                        }
                                        if this.page != next {
                                            this.nav_epoch = this.nav_epoch.wrapping_add(1);
                                        }
                                        this.page = next;
                                        if next != Page::Detail {
                                            this.detail_id = None;
                                        }
                                        cx.notify();
                                    },
                                )),
                        ),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .p(px(14.0))
                    .border_t_1()
                    .border_color(color(ColorRole::OUTLINE_VARIANT))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        div()
                                            .text_size(TEXT_BODY)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(color(ColorRole::ON_SURFACE))
                                            .truncate()
                                            .child(account_display),
                                    )
                                    .child(
                                        div()
                                            .text_size(TEXT_AUX)
                                            .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                            .child(format!(
                                                "{} · {}",
                                                self.snap.presence_label, self.snap.app_version
                                            )),
                                    ),
                            )
                            .child(tip(
                                "tip-sidebar-logout",
                                "退出账号",
                                IconButton::new("sidebar-logout-btn", sym("logout"), "退出账号")
                                    .button_size(ButtonSize::Small)
                                    .disabled(self.snap.logout_pending)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.logout_dialog = true;
                                        cx.notify();
                                    })),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                status_chip(status_kind(self.snap.presence_tone))
                                    .child(self.snap.presence_label.clone()),
                            ),
                    ),
            )
    }

    fn render_status_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(toast) = &self.copy_toast {
            return Some(
                notice_banner("copy-toast-banner", NoticeKind::Info, toast.clone())
                    .into_any_element(),
            );
        }
        let text = self.snap.status_text.trim();
        if text.is_empty()
            || matches!(
                text,
                "设备状态已刷新" | "正在读取设备并建立本机在线状态" | "正在刷新设备状态"
            )
            || !matches!(
                self.snap.status_tone,
                Tone::Amber | Tone::Red | Tone::Green | Tone::Accent
            )
        {
            return None;
        }
        let kind = match self.snap.status_tone {
            Tone::Red => NoticeKind::Danger,
            Tone::Amber => NoticeKind::Warning,
            _ => NoticeKind::Info,
        };
        Some(
            notice_banner("global-status-banner", kind, self.snap.status_text.clone())
                .child(
                    material_button("dismiss-status-btn", ButtonVariant::Text)
                        .button_size(ButtonSize::ExtraSmall)
                        .child("知道了")
                        .on_click(cx.listener(|_, _, _, _| {
                            gpui_bridge::dispatch(Action::DismissStatus);
                        })),
                )
                .into_any_element(),
        )
    }
}

impl Render for ControlCenter {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body: AnyElement = if !self.snap.signed_in {
            if self.snap.restoring {
                self.render_loading_page(window, cx).into_any_element()
            } else {
                self.render_login_page(window, cx).into_any_element()
            }
        } else {
            let main_content: AnyElement = match self.page {
                Page::Mine => self.render_devices_page(false, cx).into_any_element(),
                Page::All => self.render_devices_page(true, cx).into_any_element(),
                Page::Detail => self.render_device_detail_page(cx).into_any_element(),
                Page::Assist => self.render_assist_page(cx).into_any_element(),
                Page::Terminals => self.render_terminals_page(cx).into_any_element(),
                Page::Mr => self.render_mr_page(cx).into_any_element(),
                Page::EasyTier => self.render_easytier_page(cx).into_any_element(),
                Page::Settings => self.render_settings_page(cx).into_any_element(),
            };

            let enter_curve = gpui_kit_material::motion::curve(
                gpui_kit_material::motion::MotionToken::DefaultSpatial,
            );
            let animated_content = div()
                .w_full()
                .child(main_content)
                .with_animation(
                    ("page-enter-right", self.nav_epoch),
                    Animation::new(enter_curve.duration()).with_easing(enter_curve.ease()),
                    |el, t| {
                        let offset = -24.0 * (1.0 - t);
                        el.ml(px(offset)).opacity(t.clamp(0.0, 1.0))
                    },
                );

            div()
                .flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .child(self.render_sidebar(cx))
                .child(
                    div()
                        .id("main-content-scroll")
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .overflow_y_scroll()
                        .bg(color(ColorRole::SURFACE))
                        .p(px(28.0))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(20.0))
                                .max_w(px(1080.0))
                                .w_full()
                                .pb(px(28.0))
                                .children(self.render_status_banner(cx))
                                .child(animated_content),
                        ),
                )
                .into_any_element()
        };

        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .bg(color(ColorRole::SURFACE))
            .text_color(color(ColorRole::ON_SURFACE))
            .child(self.render_title_bar(cx))
            .child(body)
            .children(self.theme_fx.map(render_theme_transition_overlay))
            .children(self.render_dialogs(cx))
    }
}

fn render_theme_transition_overlay(fx: ThemeTransitionFx) -> AnyElement {
    div()
        .absolute()
        .inset_0()
        .overflow_hidden()
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let p = fx.progress();
                    if p >= 1.0 {
                        return;
                    }
                    let origin = if f32::from(fx.origin.x) <= 1.0 && f32::from(fx.origin.y) <= 1.0
                    {
                        point(
                            bounds.origin.x + bounds.size.width - px(140.0),
                            bounds.origin.y + px(TITLE_BAR_HEIGHT * 0.5),
                        )
                    } else {
                        fx.origin
                    };

                    let ox = f32::from(origin.x);
                    let oy = f32::from(origin.y);
                    let left = f32::from(bounds.origin.x);
                    let top = f32::from(bounds.origin.y);
                    let right = left + f32::from(bounds.size.width);
                    let bottom = top + f32::from(bounds.size.height);
                    let dx = (ox - left).abs().max((right - ox).abs());
                    let dy = (oy - top).abs().max((bottom - oy).abs());
                    let max_r = (dx * dx + dy * dy).sqrt() + 48.0;

                    let ease_out = |t: f32| 1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3);
                    let r1 = 18.0 + (max_r - 18.0) * ease_out(p);
                    let p2 = ((p - 0.07) / 0.93).clamp(0.0, 1.0);
                    let r2 = 12.0 + (max_r * 0.92 - 12.0) * ease_out(p2);

                    let fade_in = (p / 0.09).min(1.0);
                    let fill_alpha =
                        fade_in * (1.0 - p).powf(1.65) * if fx.is_mode_switch { 0.22 } else { 0.14 };
                    let ring1_alpha =
                        fade_in * (1.0 - p).powf(1.25) * if fx.is_mode_switch { 0.62 } else { 0.54 };
                    let ring2_alpha = fade_in * (1.0 - p2).powf(1.45) * 0.30;

                    // Origin accent spark halo during initial expansion
                    if p < 0.42 {
                        let bp = p / 0.42;
                        let rb = 10.0 + 64.0 * ease_out(bp);
                        let burst_alpha = (1.0 - bp).powi(2) * 0.34;
                        let mut burst = fill(
                            Bounds::new(
                                point(px(ox - rb), px(oy - rb)),
                                size(px(rb * 2.0), px(rb * 2.0)),
                            ),
                            fx.accent.opacity(burst_alpha),
                        );
                        burst.corner_radii = Corners::all(px(rb));
                        window.paint_quad(burst);
                    }

                    // Primary expanding radial wash + luminous rim
                    let mut wave1 = fill(
                        Bounds::new(
                            point(px(ox - r1), px(oy - r1)),
                            size(px(r1 * 2.0), px(r1 * 2.0)),
                        ),
                        fx.tint.opacity(fill_alpha),
                    );
                    wave1.corner_radii = Corners::all(px(r1));
                    wave1.border_widths = Edges::all(px(2.5));
                    wave1.border_color = fx.accent.opacity(ring1_alpha).into();
                    window.paint_quad(wave1);

                    // Secondary trailing harmonic ring
                    if p2 > 0.0 && ring2_alpha > 0.01 {
                        let mut wave2 = fill(
                            Bounds::new(
                                point(px(ox - r2), px(oy - r2)),
                                size(px(r2 * 2.0), px(r2 * 2.0)),
                            ),
                            transparent_black(),
                        );
                        wave2.corner_radii = Corners::all(px(r2));
                        wave2.border_widths = Edges::all(px(1.5));
                        wave2.border_color = fx.accent.opacity(ring2_alpha).into();
                        window.paint_quad(wave2);
                    }
                },
            )
            .size_full(),
        )
        .into_any_element()
}

fn publish_live_egui_palette(scheme: gpui_kit_material::color::Scheme) {
    let to_c32 = |role: ColorRole| -> egui::Color32 {
        let c = scheme.get(role);
        egui::Color32::from_rgba_unmultiplied(
            (c.r.clamp(0.0, 1.0) * 255.0).round() as u8,
            (c.g.clamp(0.0, 1.0) * 255.0).round() as u8,
            (c.b.clamp(0.0, 1.0) * 255.0).round() as u8,
            (c.a.clamp(0.0, 1.0) * 255.0).round() as u8,
        )
    };
    let dark = scheme.is_dark();
    let surface_high = to_c32(ColorRole::SURFACE_CONTAINER_HIGH);
    let surface_highest = to_c32(ColorRole::SURFACE_CONTAINER_HIGHEST);
    let text = to_c32(ColorRole::ON_SURFACE);
    let muted = to_c32(ColorRole::ON_SURFACE_VARIANT);
    let primary = to_c32(ColorRole::PRIMARY);
    let selected = to_c32(ColorRole::SECONDARY_CONTAINER);
    let blend = |a: egui::Color32, b: egui::Color32, t: f32| -> egui::Color32 {
        let m = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
        egui::Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
    };
    crate::ui::theme::set_live(crate::ui::theme::LivePalette {
        dark,
        bg: to_c32(ColorRole::SURFACE),
        sidebar: to_c32(ColorRole::SURFACE_CONTAINER_LOW),
        surface: to_c32(ColorRole::SURFACE_CONTAINER),
        surface_high,
        surface_highest,
        line: to_c32(ColorRole::OUTLINE_VARIANT),
        outline: to_c32(ColorRole::OUTLINE),
        text,
        muted,
        disabled: blend(muted, surface_high, 0.52),
        accent: primary,
        on_primary: to_c32(ColorRole::ON_PRIMARY),
        hover: blend(surface_highest, text, if dark { 0.08 } else { 0.06 }),
        selected,
        on_selected: to_c32(ColorRole::ON_SECONDARY_CONTAINER),
        selection: blend(surface_high, primary, 0.28),
        active: blend(selected, text, if dark { 0.10 } else { 0.08 }),
        danger_fill: to_c32(ColorRole::ERROR_CONTAINER),
        on_danger: to_c32(ColorRole::ON_ERROR_CONTAINER),
        scrim: if dark {
            egui::Color32::from_rgba_premultiplied(12, 14, 18, 232)
        } else {
            egui::Color32::from_rgba_premultiplied(242, 244, 248, 236)
        },
    });
}

fn encode_qr_png(content: &str) -> Option<gpui_kit::Image> {
    let code = qrcode::QrCode::new(content.as_bytes()).ok()?;
    let width = code.width();
    let quiet = 4usize;
    let scale = 6usize;
    let side = ((width + quiet * 2) * scale) as u32;
    let mut img = image::RgbaImage::from_pixel(side, side, image::Rgba([255, 255, 255, 255]));
    for y in 0..width {
        for x in 0..width {
            if code[(x, y)] == qrcode::Color::Dark {
                let px0 = ((x + quiet) * scale) as u32;
                let py0 = ((y + quiet) * scale) as u32;
                for dy in 0..scale as u32 {
                    for dx in 0..scale as u32 {
                        img.put_pixel(px0 + dx, py0 + dy, image::Rgba([17, 19, 24, 255]));
                    }
                }
            }
        }
    }
    let mut png = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut png);
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut cursor, image::ImageFormat::Png)
        .ok()?;
    Some(gpui_kit::Image::from_bytes(ImageFormat::Png, png))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn rounded_material_symbols_are_available_and_render() {
        assert!(gpui_kit_material::icons::Asset::Font(Style::Rounded).is_available());
        for name in [
            "devices",
            "computer",
            "terminal",
            "settings",
            "palette",
            "monitor_heart",
            "circle",
        ] {
            let symbol = Symbol::named(name).expect("symbol exists in catalog");
            assert!(
                symbol.icon().style(Style::Rounded).to_svg().is_ok(),
                "symbol {name} failed to render with Style::Rounded"
            );
        }
    }
}
