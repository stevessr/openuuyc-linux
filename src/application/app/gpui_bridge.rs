//! Renderer-neutral snapshot and command bridge for the Linux GPUI Material 3 control center.
//! The background `desktop-media-owner` winit thread keeps owning `DeviceCenterApp`, tray,
//! single-instance socket, and all `wgpu` viewer / file-transfer / port-mapping windows.
use super::*;
use crate::account::assist::SavedKind;
use crate::account::power::PowerAction;
use crate::platform::host_service;
use std::collections::VecDeque;
use std::sync::{
    Condvar, LazyLock, Mutex,
    atomic::{AtomicBool, Ordering},
};

static ACTIVE: AtomicBool = AtomicBool::new(false);
static TRAY_AVAILABLE: AtomicBool = AtomicBool::new(false);
static BRIDGE_NOTIFY: LazyLock<Condvar> = LazyLock::new(Condvar::new);

pub(crate) fn active() -> bool {
    ACTIVE.load(Ordering::Acquire)
}

pub(crate) fn set_tray_available(available: bool) {
    TRAY_AVAILABLE.store(available, Ordering::Release);
    if let Ok(mut bridge) = BRIDGE.lock() {
        if bridge.snapshot.tray_available != available {
            bridge.snapshot.tray_available = available;
            bridge.version = bridge.version.wrapping_add(1);
            BRIDGE_NOTIFY.notify_all();
        }
    }
}

pub(crate) fn tray_available() -> bool {
    TRAY_AVAILABLE.load(Ordering::Acquire)
}

pub(crate) fn set_qr(uri: Option<String>) {
    if let Ok(mut bridge) = BRIDGE.lock() {
        if bridge.qr_uri != uri {
            bridge.qr_uri = uri.clone();
            bridge.snapshot.qr_uri = uri;
            bridge.version = bridge.version.wrapping_add(1);
            BRIDGE_NOTIFY.notify_all();
        }
    }
}

pub(crate) fn request_show() {
    if let Ok(mut bridge) = BRIDGE.lock() {
        bridge.show_generation = bridge.show_generation.wrapping_add(1);
        bridge.snapshot.show_generation = bridge.show_generation;
        bridge.version = bridge.version.wrapping_add(1);
        BRIDGE_NOTIFY.notify_all();
    }
}

pub(crate) fn wait_for_change(last_version: u64, last_show_gen: u64) -> (Option<(u64, Snapshot)>, u64) {
    let guard = match BRIDGE.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    let guard = BRIDGE_NOTIFY
        .wait_while(guard, |b| {
            b.version == last_version
                && b.show_generation == last_show_gen
                && !b.snapshot.exit_ready
                && ACTIVE.load(Ordering::Acquire)
        })
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let changed = (guard.version != last_version || guard.snapshot.exit_ready)
        .then(|| (guard.version, guard.snapshot.clone()));
    (changed, guard.show_generation)
}

pub(crate) fn show_generation() -> u64 {
    BRIDGE
        .lock()
        .map(|b| b.show_generation)
        .unwrap_or_default()
}

pub(crate) fn snapshot() -> (u64, Snapshot) {
    BRIDGE
        .lock()
        .map(|b| (b.version, b.snapshot.clone()))
        .unwrap_or_default()
}

pub(crate) fn dispatch(action: Action) {
    if let Ok(mut bridge) = BRIDGE.lock() {
        bridge.actions.push_back(action);
    }
}

#[derive(Default)]
struct Bridge {
    version: u64,
    snapshot: Snapshot,
    actions: VecDeque<Action>,
    qr_uri: Option<String>,
    show_generation: u64,
}

static BRIDGE: LazyLock<Mutex<Bridge>> = LazyLock::new(|| Mutex::new(Bridge::default()));

/// Async startup-state cache so `systemctl` never stalls the owner tick.
struct StartupCache {
    checked: Option<Instant>,
    pending: Option<std::sync::mpsc::Receiver<(bool, bool, Option<String>)>>,
    enabled: bool,
    available: bool,
    unavailable_reason: Option<String>,
}

impl Default for StartupCache {
    fn default() -> Self {
        Self {
            checked: None,
            pending: None,
            enabled: false,
            available: false,
            unavailable_reason: None,
        }
    }
}

static STARTUP_CACHE: LazyLock<Mutex<StartupCache>> =
    LazyLock::new(|| Mutex::new(StartupCache::default()));

#[derive(Clone, Default, PartialEq)]
pub(crate) struct SteamVrExternalDriverItem {
    pub name: String,
    pub path: String,
    pub kind: String,
    pub is_openuuyc: bool,
    pub exists: bool,
    pub enabled: bool,
    pub blocked_by_safe_mode: bool,
    pub potential_conflict: bool,
}

#[derive(Clone, Default, PartialEq)]
pub(crate) struct SteamVrDriverSnapshot {
    pub steamvr_detected: bool,
    pub vrserver_running: bool,
    pub tracking_socket_live: bool,
    pub install_label: String,
    pub registered: bool,
    pub enabled: bool,
    pub blocked_by_safe_mode: bool,
    pub activate_multiple_drivers: bool,
    pub tracker_only: bool,
    pub backup_exists: bool,
    pub summary: String,
    pub external_drivers: Vec<SteamVrExternalDriverItem>,
}

struct PcvrCache {
    checked: Option<Instant>,
    preference_index: usize,
    status: String,
    steamvr_driver: SteamVrDriverSnapshot,
}

static PCVR_CACHE: LazyLock<Mutex<Option<PcvrCache>>> = LazyLock::new(|| Mutex::new(None));

fn invalidate_pcvr_cache() {
    *PCVR_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

fn load_steamvr_driver_snapshot() -> SteamVrDriverSnapshot {
    let raw = crate::pcvr::driver_manager::inspect();
    SteamVrDriverSnapshot {
        steamvr_detected: raw.steamvr_detected,
        vrserver_running: raw.vrserver_running,
        tracking_socket_live: raw.tracking_socket_live,
        install_label: raw.install_state.label().to_owned(),
        registered: raw.registered,
        enabled: raw.enabled,
        blocked_by_safe_mode: raw.blocked_by_safe_mode,
        activate_multiple_drivers: raw.activate_multiple_drivers,
        tracker_only: raw.mode == crate::pcvr::driver_manager::DriverMode::TrackerOnly,
        backup_exists: raw.backup_exists,
        summary: crate::pcvr::driver_manager::summary(&raw),
        external_drivers: raw
            .external_drivers
            .into_iter()
            .map(|d| SteamVrExternalDriverItem {
                name: d.name,
                path: d.path,
                kind: d.kind,
                is_openuuyc: d.is_openuuyc,
                exists: d.exists,
                enabled: d.enabled,
                blocked_by_safe_mode: d.blocked_by_safe_mode,
                potential_conflict: d.potential_conflict,
            })
            .collect(),
    }
}

fn cached_pcvr() -> (usize, String, SteamVrDriverSnapshot) {
    let mut cache = PCVR_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let stale = cache
        .as_ref()
        .is_none_or(|c| c.checked.is_none_or(|at| at.elapsed() >= Duration::from_secs(30)));
    if stale {
        let pcvr_pref = crate::pcvr::runtime::preference().unwrap_or_default();
        let preference_index = crate::pcvr::runtime::Preference::ALL
            .iter()
            .position(|p| *p == pcvr_pref)
            .unwrap_or(0);
        let status = crate::pcvr::runtime::status();
        let steamvr_driver = load_steamvr_driver_snapshot();
        *cache = Some(PcvrCache {
            checked: Some(Instant::now()),
            preference_index,
            status,
            steamvr_driver,
        });
    }
    let entry = cache.as_ref().expect("pcvr cache populated");
    (
        entry.preference_index,
        entry.status.clone(),
        entry.steamvr_driver.clone(),
    )
}

fn poll_startup_cache(force: bool) -> (bool, bool, Option<String>) {
    let mut cache = STARTUP_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(rx) = &cache.pending
        && let Ok((enabled, available, reason)) = rx.try_recv()
    {
        cache.enabled = enabled;
        cache.available = available;
        cache.unavailable_reason = reason;
        cache.pending = None;
        cache.checked = Some(Instant::now());
    }
    let due = force
        || (cache.pending.is_none()
            && cache
                .checked
                .is_none_or(|at| at.elapsed() >= Duration::from_secs(60)));
    if due && cache.pending.is_none() {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let state = host_service::startup::state();
            let unavailable = host_service::startup::unavailable();
            let enabled = matches!(state, Ok(host_service::startup::State::Enabled));
            let available = state.is_ok() && (unavailable.is_none() || enabled);
            let reason = match state {
                Err(error) => Some(format!("{error:#}")),
                Ok(_) => unavailable,
            };
            let _ = tx.send((enabled, available, reason));
        });
        cache.pending = Some(rx);
    }
    (
        cache.enabled,
        cache.available,
        cache.unavailable_reason.clone(),
    )
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Tone {
    #[default]
    Muted,
    Green,
    Amber,
    Red,
    Accent,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum DeviceGroup {
    #[default]
    Desktop,
    Mobile,
    Tv,
}

impl DeviceGroup {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Desktop => "电脑",
            Self::Mobile => "手机 / 平板",
            Self::Tv => "电视",
        }
    }
}

// Intentionally no `Debug` derive on `Snapshot` or `Action`: credentials and QR URIs must never be logged.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct Snapshot {
    pub signed_in: bool,
    pub account_name: String,
    pub membership_tier: Option<String>,
    pub restoring: bool,
    pub startup_stage_index: usize,
    pub startup_stage_total: usize,
    pub startup_stage_title: String,
    pub startup_stage_detail: String,
    pub login_running: bool,
    pub qr_running: bool,
    pub qr_status: String,
    pub qr_error: Option<String>,
    pub qr_uri: Option<String>,
    pub phone_sending: bool,
    pub phone_submitting: bool,
    pub phone_status: String,
    pub phone_error: Option<String>,
    pub sms_remaining: u64,
    pub logout_pending: bool,
    pub refresh_pending: bool,
    pub mutation_pending: bool,
    pub status_text: String,
    pub status_tone: Tone,
    pub presence_label: String,
    pub presence_tone: Tone,
    pub controlled_alert: Option<(String, String)>,
    pub tray_available: bool,
    pub exit_ready: bool,
    pub show_generation: u64,
    pub devices: Vec<DeviceItem>,
    pub active_viewers: Vec<ActiveViewer>,
    pub assist: AssistSnapshot,
    pub settings: SettingsSnapshot,
    pub local_terminals: Vec<LocalTerminalItem>,
    pub terminal_local_unavailable: Option<String>,
    pub terminal_open_to_controller: bool,
    pub diagnostics: Vec<(String, String)>,
    pub log_dir: String,
    pub pcvr_preference_index: usize,
    pub pcvr_status: String,
    pub steamvr_driver: SteamVrDriverSnapshot,
    pub app_version: String,
    pub update_label: String,
    pub takeover_device_name: Option<String>,
}

#[derive(Clone, Default, PartialEq)]
pub(crate) struct DeviceItem {
    pub id: String,
    pub name: String,
    pub platform_label: String,
    pub platform_code: i32,
    pub group: DeviceGroup,
    pub online: bool,
    pub current: bool,
    pub viewing: bool,
    pub own_session: bool,
    pub takeover: bool,
    pub connect_issue: Option<String>,
    pub status_label: String,
    pub status_tone: Tone,
    pub version: String,
    pub os: String,
    pub hardware: Vec<(String, String)>,
    pub detail_loading: bool,
    pub detail_error: Option<String>,
    pub owned: bool,
    pub can_power: bool,
    pub can_ports: bool,
    pub can_files: bool,
    pub can_terminal: bool,
    pub ports_running: bool,
    pub transferring: bool,
    pub power_shutdown_issue: Option<String>,
    pub power_wake_issue: Option<String>,
    pub power_reboot_issue: Option<String>,
    pub suggested_name: Option<String>,
}

#[derive(Clone, Default, PartialEq)]
pub(crate) struct ActiveViewer {
    pub index: usize,
    pub alias: String,
    pub device_id: Option<String>,
    pub closing: bool,
}

#[derive(Clone, Default, PartialEq)]
pub(crate) struct AssistSnapshot {
    pub host_ready: bool,
    pub host_allowed: bool,
    pub host_assist_enabled: bool,
    pub host_connect_id: String,
    pub host_code: String,
    pub host_saving: bool,
    pub host_error: Option<String>,
    pub loading: bool,
    pub busy: bool,
    pub message: String,
    pub error: Option<String>,
    pub connect_error: Option<String>,
    pub needs_password_id: Option<String>,
    pub favorites: Vec<SavedAssistItem>,
    pub recent: Vec<SavedAssistItem>,
}

#[derive(Clone, Default, PartialEq)]
pub(crate) struct SavedAssistItem {
    pub publisher_device_id: String,
    pub connect_id: String,
    pub title: String,
    pub remark: String,
    pub is_favorite: bool,
    pub valid: bool,
}

#[derive(Clone, Default, PartialEq)]
pub(crate) struct SettingsSnapshot {
    pub startup_enabled: bool,
    pub startup_available: bool,
    pub startup_unavailable_reason: Option<String>,
    pub host_ready: bool,
    pub host_allowed: bool,
    pub window_sources: bool,
    pub window_exclude_floating: bool,
    pub window_device: bool,
    pub quick_apps_allowed: bool,
    pub file_transfer_allowed: bool,
    pub port_mapping_allowed: bool,
    pub power_allowed: bool,
    pub wol_allowed: bool,
    pub terminal_allowed: bool,
    pub terminal_local_allowed: bool,
    pub terminal_unavailable: Option<String>,
    pub clipboard_enabled: bool,
    pub clipboard_files: bool,
    pub low_latency_audio: bool,
    pub audio_rt_active: bool,
    pub audio_queue_budget_ms: f64,
    pub audio_kbps: u32,
    pub notification_mode_index: usize,
    pub fps_choices: Vec<String>,
    pub fps_selected: usize,
    pub codec_choices: Vec<String>,
    pub codec_selected: usize,
    pub transport_selected: usize,
    pub fullscreen_floating_ball: bool,
}

#[derive(Clone, Default, PartialEq)]
pub(crate) struct LocalTerminalItem {
    pub handle: u32,
    pub name: String,
    pub state: String,
    pub shell: String,
    pub opened_here: bool,
    pub remote: bool,
    pub local: bool,
    pub foreground: Option<String>,
}

pub(crate) enum Action {
    Refresh,
    RefreshAssist,
    LoginQr,
    CancelQr,
    SendSms {
        country: String,
        mobile: String,
        agreed: bool,
    },
    LoginSms {
        country: String,
        mobile: String,
        code: String,
        agreed: bool,
    },
    LogoutConfirm,
    Exit,
    Focus(bool),
    Connect {
        id: String,
        audio_only: bool,
    },
    RequestDetail(String),
    RefreshDetail(String),
    OpenFiles(String),
    OpenPorts(String),
    OpenTerminal(String),
    Power {
        id: String,
        action: PowerAction,
    },
    Rename {
        id: String,
        alias: String,
    },
    Remove(String),
    FocusViewer(usize),
    CloseViewer(usize),
    StopAllViewers,
    TakeoverReply(bool),
    AssistConnect {
        id: String,
        code: String,
    },
    AssistPasswordSubmit(String),
    AssistPasswordCancel,
    AssistToggleEnabled(bool),
    AssistRefreshCode,
    AssistSaveFavorite {
        id: String,
        remark: String,
        code: String,
    },
    AssistDeleteSaved {
        favorite: bool,
        publisher_id: String,
    },
    AssistClearRecent,
    AssistDismissError,
    SetStartup(bool),
    SetHostAllowed(bool),
    SetWindowSources(bool),
    SetWindowExcludeFloating(bool),
    SetWindowDevice(bool),
    SetQuickApps(bool),
    SetHostAccess {
        key: &'static str,
        enabled: bool,
    },
    SetClipboard {
        enabled: bool,
        files: bool,
    },
    SetLowLatencyAudio(bool),
    SetAudioKbps(u32),
    SetNotificationMode(usize),
    SetFpsIndex(usize),
    SetCodecIndex(usize),
    SetTransportIndex(usize),
    SetFullscreenBall(bool),
    LocalTerminalOpen(u32),
    LocalTerminalEnd {
        handle: u32,
        opened_here: bool,
    },
    LocalTerminalEndAll,
    OpenLogDir,
    SetPcvrPreference(usize),
    CopySteamOptions,
    InstallPcvrDriver,
    UninstallPcvrDriver,
    RefreshSteamVrDriver,
    SetSteamVrDriverMode(bool),
    SetSteamVrDriverEnabled(String, bool),
    UnblockSteamVrDriver(String),
    SetSteamVrMultiDriver(bool),
    RemoveSteamVrExternalDriver(String),
    RestoreSteamVrBackup,
    DismissStatus,
}

/// Start the GPUI Material 3 control center on the main thread while keeping the
/// existing `winit` media/window owner alive on a background thread.
pub(crate) fn run(
    background: bool,
    launch_owner: impl FnOnce() -> Result<()> + Send + 'static,
) -> Result<()> {
    ACTIVE.store(true, Ordering::Release);
    let owner = std::thread::Builder::new()
        .name("desktop-media-owner".into())
        .spawn(launch_owner)
        .context("spawn desktop-media-owner thread")?;

    let ui_result = crate::ui::gpui_center::run(background);

    let _ = crate::ui::window_manager::send(crate::ui::window_manager::Request::Exit);
    let owner_result = match owner.join() {
        Ok(result) => result,
        Err(_) => Err(anyhow::anyhow!("desktop-media-owner thread panicked")),
    };
    ACTIVE.store(false, Ordering::Release);
    BRIDGE_NOTIFY.notify_all();
    ui_result?;
    owner_result
}

impl DeviceCenterApp {
    pub(super) fn gpui_tick(&mut self, ctx: &egui::Context) -> bool {
        let had_events = self.drain_events(ctx);
        self.tick_assist_link();
        self.tick_notifications();
        self.tick_power();
        self.prepare_exit();

        let actions: Vec<Action> = BRIDGE
            .lock()
            .map(|mut b| b.actions.drain(..).collect())
            .unwrap_or_default();
        let had_actions = !actions.is_empty();
        for action in actions {
            self.apply_gpui_action(action, ctx);
        }

        // Auto-start QR login on first idle login screen, matching egui behavior.
        let locked = self.login_restoring
            || self.logout_pending
            || self.has_viewers()
            || self.mutation_pending;
        if self.devices.is_none()
            && self.catalog.is_none()
            && !locked
            && !self.qr_running
            && self.login_qr.is_none()
            && self.login_error.is_none()
        {
            self.begin_login(ctx);
        }

        let need_snapshot = had_actions
            || had_events
            || self.exit_ready
            || self.last_snapshot_at.is_none()
            || self.controlled_caption().is_some()
            || self.phone.remaining() > 0
            || self.login_running
            || self.refresh_pending
            || self.mutation_pending
            || self
                .last_snapshot_at
                .is_some_and(|at| at.elapsed() >= Duration::from_secs(1));
        if need_snapshot {
            self.last_snapshot_at = Some(Instant::now());
            let next = self.build_gpui_snapshot();
            if let Ok(mut bridge) = BRIDGE.lock() {
                if bridge.snapshot != next {
                    bridge.snapshot = next;
                    bridge.version = bridge.version.wrapping_add(1);
                    BRIDGE_NOTIFY.notify_all();
                }
            }
        }
        had_actions
    }

    fn apply_gpui_action(&mut self, action: Action, ctx: &egui::Context) {
        match action {
            Action::Refresh => {
                if !self.refresh_pending && !self.logout_pending {
                    self.request_refresh();
                }
            }
            Action::RefreshAssist => {
                self.request_assist_refresh();
            }
            Action::LoginQr => {
                self.begin_login(ctx);
            }
            Action::CancelQr => {
                self.cancel_qr_login();
            }
            Action::SendSms {
                country,
                mobile,
                agreed,
            } => {
                self.phone.country = country;
                self.phone.mobile = mobile;
                self.phone.agreed = agreed;
                self.request_sms_code();
            }
            Action::LoginSms {
                country,
                mobile,
                code,
                agreed,
            } => {
                self.phone.country = country;
                self.phone.mobile = mobile;
                self.phone.code = code;
                self.phone.agreed = agreed;
                self.submit_sms_login();
            }
            Action::LogoutConfirm => {
                if !self.maintenance_busy()
                    && !self.mutation_pending
                    && !(self.assist.busy && !self.assist.querying)
                {
                    self.logout_confirmation = false;
                    self.logout_pending = true;
                    self.cancel_login();
                    self.stop_viewer();
                    self.status = StatusMessage::info("正在结束观看并退出账号…");
                }
            }
            Action::Exit => {
                self.exit_requested = true;
                self.prepare_exit();
            }
            Action::Focus(focused) => {
                self.worker.focus.send_if_modified(|current| {
                    if *current == focused {
                        return false;
                    }
                    *current = focused;
                    true
                });
            }
            Action::Connect { id, audio_only } => {
                self.selected_device_id = Some(id);
                self.start_viewer_mode(audio_only);
            }
            Action::RequestDetail(id) => {
                self.open_details(id);
            }
            Action::RefreshDetail(id) => {
                self.extra_details.remove(&id);
                self.detail_pending = Some(id.clone());
                if self
                    .worker
                    .commands
                    .send(GuiCommand::Detail(id))
                    .is_err()
                {
                    self.detail_pending = None;
                }
            }
            Action::OpenFiles(id) => {
                self.open_file_transfer(id);
            }
            Action::OpenPorts(id) => {
                self.open_port_mapping(id);
            }
            Action::OpenTerminal(id) => {
                if let Some(device) = self.find_device_by_id(&id).cloned() {
                    self.start_terminal_service(device);
                    self.launch_terminal_window(&id, None);
                }
            }
            Action::Power { id, action } => {
                if let Some(device) = self.find_device_by_id(&id).cloned() {
                    self.queue_mutation(DeviceMutation::Power { device, action });
                }
            }
            Action::Rename { id, alias } => {
                let alias = alias.trim().to_owned();
                if !alias.is_empty() && !alias.chars().any(char::is_control) {
                    self.queue_mutation(DeviceMutation::Rename { id, alias });
                }
            }
            Action::Remove(id) => {
                self.queue_mutation(DeviceMutation::Remove { id });
            }
            Action::FocusViewer(index) => {
                if let Some(session) = self.viewers.active.get(index)
                    && !session.closing
                {
                    session.handle.focus();
                }
            }
            Action::CloseViewer(index) => {
                if let Some(session) = self.viewers.active.get_mut(index)
                    && !session.closing
                {
                    session.handle.request_close();
                    session.closing = true;
                }
            }
            Action::StopAllViewers => {
                self.stop_viewer();
            }
            Action::TakeoverReply(accepted) => {
                if let Some((generation, device, audio_only)) = self.takeover_confirmation.take()
                    && accepted
                    && generation == self.login_generation
                    && !self.logout_pending
                    && !self.mutation_pending
                {
                    if !self.is_viewing_target(&device.device_id) {
                        self.status = StatusMessage::warning("设备已不在可观看清单中，请刷新后重试");
                    } else if let Some(issue) = self.viewer_action_issue(&device) {
                        self.status = StatusMessage::warning(issue);
                    } else {
                        let approval =
                            crate::session::controller::takeover::Approval::confirmed(&device);
                        self.spawn_viewer_with_takeover(
                            display_alias(&device).to_owned(),
                            Some(device.device_id),
                            None,
                            Some(approval),
                            audio_only,
                        );
                    }
                }
            }
            Action::AssistConnect { id, code } => {
                self.request_assist_connect(id, code);
            }
            Action::AssistPasswordSubmit(code) => {
                if let Some(pending) = self.assist.password_prompt.take() {
                    self.launch_assist(pending, code);
                }
            }
            Action::AssistPasswordCancel => {
                self.assist.password_prompt = None;
                self.assist.code.clear();
            }
            Action::AssistToggleEnabled(enabled) => {
                if let Some(host) = self.host.clone() {
                    let snapshot = host.assistance.snapshot();
                    let mut settings = snapshot.settings.clone();
                    settings.enabled = enabled;
                    if settings.enabled && settings.code.is_empty() {
                        settings.refresh_code();
                    }
                    if host.is_guest() {
                        host.set_allowed(settings.enabled);
                    }
                    match host.set_assistance(settings) {
                        Ok(()) => self.save_host_settings(),
                        Err(error) => self.status = StatusMessage::error(error.to_string()),
                    }
                }
            }
            Action::AssistRefreshCode => {
                if let Some(host) = self.host.clone() {
                    let snapshot = host.assistance.snapshot();
                    let mut settings = snapshot.settings.clone();
                    settings.refresh_code();
                    match host.set_assistance(settings) {
                        Ok(()) => self.save_host_settings(),
                        Err(error) => self.status = StatusMessage::error(error.to_string()),
                    }
                }
            }
            Action::AssistSaveFavorite { id, remark, code } => {
                self.request_assist_operation(AssistOperation::Save {
                    id,
                    remark,
                    code: (!code.trim().is_empty()).then_some(code),
                });
            }
            Action::AssistDeleteSaved {
                favorite,
                publisher_id,
            } => {
                self.request_assist_operation(AssistOperation::Delete {
                    kind: if favorite {
                        SavedKind::Favorites
                    } else {
                        SavedKind::Recent
                    },
                    publisher_id,
                });
            }
            Action::AssistClearRecent => {
                self.request_assist_operation(AssistOperation::ClearRecent);
            }
            Action::AssistDismissError => {
                self.assist.error_dialog = None;
                self.assist.connect_error = None;
            }
            Action::SetStartup(enabled) => {
                if let Err(error) = host_service::startup::configure(enabled) {
                    self.status = StatusMessage::error(format!("开机自启设置失败：{error:#}"));
                }
                let _ = poll_startup_cache(true);
            }
            Action::SetHostAllowed(allowed) => {
                if let Some(host) = self.host.clone() {
                    host.set_allowed(allowed);
                    self.save_host_settings();
                }
            }
            Action::SetWindowSources(enabled) => {
                if let Some(host) = self.host.clone() {
                    match host.set_window_sources_enabled(enabled) {
                        Ok(()) => self.save_host_settings(),
                        Err(error) => self.status = StatusMessage::error(error.to_string()),
                    }
                }
            }
            Action::SetWindowExcludeFloating(enabled) => {
                if let Some(host) = self.host.clone() {
                    match host.set_window_exclude_floating(enabled) {
                        Ok(()) => self.save_host_settings(),
                        Err(error) => self.status = StatusMessage::error(error.to_string()),
                    }
                }
            }
            Action::SetWindowDevice(enabled) => {
                if let Some(host) = self.host.clone() {
                    match host.set_window_device_enabled(enabled) {
                        Ok(()) => self.save_host_settings(),
                        Err(error) => self.status = StatusMessage::error(error.to_string()),
                    }
                }
            }
            Action::SetQuickApps(enabled) => {
                crate::features::host::quick_apps::set_launch_allowed(enabled);
            }
            Action::SetHostAccess { key, enabled } => {
                if let Some(host) = self.host.clone() {
                    let result = match key {
                        "files" => host.set_file_transfer_allowed(enabled),
                        "ports" => host.set_port_mapping_allowed(enabled),
                        "power" => host.set_power_allowed(enabled),
                        "wol" => host.set_wol_allowed(enabled),
                        "terminal" => {
                            let r = host.set_terminal_allowed(enabled);
                            if !enabled {
                                let _ = host.set_terminal_local_allowed(false);
                            }
                            r
                        }
                        "terminal_local" => host.set_terminal_local_allowed(enabled),
                        _ => Ok(()),
                    };
                    match result {
                        Ok(()) => self.save_host_settings(),
                        Err(error) => self.status = StatusMessage::error(error.to_string()),
                    }
                }
            }
            Action::SetClipboard { enabled, files } => {
                if let Some(host) = self.host.clone() {
                    let mut clip = host.clipboard_settings();
                    clip.enabled = enabled;
                    clip.files = files;
                    match host.set_clipboard_settings(clip) {
                        Ok(()) => self.save_host_settings(),
                        Err(error) => self.status = StatusMessage::error(error.to_string()),
                    }
                }
            }
            Action::SetLowLatencyAudio(enabled) => {
                crate::platform::audio_thread::set_rt_requested(enabled);
            }
            Action::SetAudioKbps(kbps) => {
                if let Some(host) = self.host.clone() {
                    match host.set_audio_quality(crate::media::audio::encoder::Quality { kbps }) {
                        Ok(()) => self.save_host_settings(),
                        Err(error) => self.status = StatusMessage::error(error.to_string()),
                    }
                }
            }
            Action::SetNotificationMode(index) => {
                if let Some(&mode) = notifications::Mode::ALL.get(index) {
                    self.notifications.set_mode(mode);
                }
            }
            Action::SetFpsIndex(index) => {
                let choices = FrameRateChoice::available(self.local_display);
                if let Some(&choice) = choices.get(index) {
                    let prev = self.media;
                    self.media.frame_rate = choice;
                    if let Err(error) = crate::media::preferences::save(self.media) {
                        self.media = prev;
                        self.status = StatusMessage::error(format!("保存连接设置失败：{error:#}"));
                    }
                }
            }
            Action::SetCodecIndex(index) => {
                if let Some(&choice) = CodecPreference::PREFERRED.get(index) {
                    let prev = self.media;
                    self.media.codec = choice;
                    if let Err(error) = crate::media::preferences::save(self.media) {
                        self.media = prev;
                        self.status = StatusMessage::error(format!("保存连接设置失败：{error:#}"));
                    }
                }
            }
            Action::SetTransportIndex(index) => {
                let all = [
                    TransportChoice::Auto,
                    TransportChoice::P2p,
                    TransportChoice::Relay,
                ];
                if let Some(&choice) = all.get(index) {
                    let prev = self.media;
                    self.media.transport = choice;
                    if let Err(error) = crate::media::preferences::save(self.media) {
                        self.media = prev;
                        self.status = StatusMessage::error(format!("保存连接设置失败：{error:#}"));
                    }
                }
            }
            Action::SetFullscreenBall(enabled) => {
                let prev = self.media;
                self.media.fullscreen_floating_ball = enabled;
                if let Err(error) = crate::media::preferences::save(self.media) {
                    self.media = prev;
                    self.status = StatusMessage::error(format!("保存连接设置失败：{error:#}"));
                }
            }
            Action::LocalTerminalOpen(handle) => {
                if let Err(error) = crate::features::host::terminal::open_local_terminal(handle) {
                    self.status = StatusMessage::error(format!("{error:#}"));
                }
            }
            Action::LocalTerminalEnd {
                handle,
                opened_here,
            } => {
                if !crate::features::host::terminal::kill_local(handle, opened_here) {
                    self.status = StatusMessage::error("会话已经不存在");
                }
            }
            Action::LocalTerminalEndAll => {
                crate::features::host::terminal::end_all();
            }
            Action::OpenLogDir => {
                if let Err(error) = crate::diagnostics::logging::open_directory() {
                    self.status = StatusMessage::error(format!("{error:#}"));
                }
            }
            Action::SetPcvrPreference(index) => {
                if let Some(&pref) = crate::pcvr::runtime::Preference::ALL.get(index) {
                    if let Err(error) = crate::pcvr::runtime::set_preference(pref) {
                        self.status = StatusMessage::error(error.to_string());
                    }
                    invalidate_pcvr_cache();
                }
            }
            Action::CopySteamOptions => {
                match crate::pcvr::runtime::plan()
                    .and_then(|plan| plan.steam_options(crate::pcvr::runtime::Api::OpenVr))
                {
                    Ok(options) => {
                        if let Ok(mut cb) = arboard::Clipboard::new() {
                            let _ = cb.set_text(options);
                            self.status = StatusMessage::success(
                                "已复制 Steam 启动选项，粘贴到游戏启动参数即可",
                            );
                        }
                    }
                    Err(error) => self.status = StatusMessage::error(error.to_string()),
                }
            }
            Action::InstallPcvrDriver => {
                self.status = match crate::pcvr::install_driver() {
                    Ok(()) => StatusMessage::success(
                        "SteamVR 驱动已安装/更新（含虚拟头显与双手柄配置），重启 SteamVR 后生效",
                    ),
                    Err(error) => StatusMessage::error(error.to_string()),
                };
                invalidate_pcvr_cache();
            }
            Action::UninstallPcvrDriver => {
                self.status = match crate::pcvr::driver_manager::uninstall(true) {
                    Ok(_) => StatusMessage::success(
                        "已卸载并反注册 OpenUUYC SteamVR 驱动，重启 SteamVR 后生效",
                    ),
                    Err(error) => StatusMessage::error(error.to_string()),
                };
                invalidate_pcvr_cache();
            }
            Action::RefreshSteamVrDriver => {
                invalidate_pcvr_cache();
                self.status = StatusMessage::info("已刷新 SteamVR 驱动状态");
            }
            Action::SetSteamVrDriverMode(tracker_only) => {
                let mode = if tracker_only {
                    crate::pcvr::driver_manager::DriverMode::TrackerOnly
                } else {
                    crate::pcvr::driver_manager::DriverMode::Hmd
                };
                self.status = match crate::pcvr::driver_manager::set_driver_mode(mode) {
                    Ok(()) => StatusMessage::success(format!(
                        "已切换 SteamVR 驱动模式：{}（重启 SteamVR 后生效）",
                        mode.label()
                    )),
                    Err(error) => StatusMessage::error(error.to_string()),
                };
                invalidate_pcvr_cache();
            }
            Action::SetSteamVrDriverEnabled(name, enabled) => {
                self.status =
                    match crate::pcvr::driver_manager::set_driver_enabled(&name, enabled) {
                        Ok(()) => StatusMessage::success(format!(
                            "已{}驱动 {name}（重启 SteamVR 后生效）",
                            if enabled { "启用" } else { "禁用" }
                        )),
                        Err(error) => StatusMessage::error(error.to_string()),
                    };
                invalidate_pcvr_cache();
            }
            Action::UnblockSteamVrDriver(name) => {
                self.status = match crate::pcvr::driver_manager::unblock_driver(&name) {
                    Ok(()) => StatusMessage::success(format!(
                        "已解除安全模式屏蔽并启用驱动 {name}（重启 SteamVR 后生效）"
                    )),
                    Err(error) => StatusMessage::error(error.to_string()),
                };
                invalidate_pcvr_cache();
            }
            Action::SetSteamVrMultiDriver(enabled) => {
                self.status =
                    match crate::pcvr::driver_manager::set_activate_multiple_drivers(enabled) {
                        Ok(()) => StatusMessage::success(format!(
                            "已{} SteamVR 多驱动共存（重启 SteamVR 后生效）",
                            if enabled { "开启" } else { "关闭" }
                        )),
                        Err(error) => StatusMessage::error(error.to_string()),
                    };
                invalidate_pcvr_cache();
            }
            Action::RemoveSteamVrExternalDriver(path) => {
                self.status = match crate::pcvr::driver_manager::remove_external_driver(&path) {
                    Ok(()) => StatusMessage::success(format!("已从 external_drivers 移除：{path}")),
                    Err(error) => StatusMessage::error(error.to_string()),
                };
                invalidate_pcvr_cache();
            }
            Action::RestoreSteamVrBackup => {
                self.status = match crate::pcvr::driver_manager::restore_backup() {
                    Ok(()) => StatusMessage::success(
                        "已恢复 openvrpaths.vrpath 备份，重启 SteamVR 后生效",
                    ),
                    Err(error) => StatusMessage::error(error.to_string()),
                };
                invalidate_pcvr_cache();
            }
            Action::DismissStatus => {
                self.status = StatusMessage::info("");
            }
        }
    }

    fn find_device_by_id(&self, id: &str) -> Option<&DeviceInfo> {
        self.devices
            .as_ref()
            .and_then(|list| {
                all_devices(list)
                    .find(|(_, d)| d.device_id == id)
                    .map(|(_, d)| d)
            })
            .or_else(|| {
                self.catalog.as_ref().and_then(|c| {
                    c.groups
                        .entries()
                        .find(|(_, d)| d.device_id == id)
                        .map(|(_, d)| d)
                })
            })
    }

    fn build_gpui_snapshot(&self) -> Snapshot {
        let signed_in = self.devices.is_some() || self.catalog.is_some();
        let (presence_label, presence_tone) =
            if self.host.as_ref().is_some_and(|h| h.status().connected) {
                ("正在被控".into(), Tone::Green)
            } else {
                match self.presence {
                    PresenceState::Connecting => ("本机正在上线".into(), Tone::Muted),
                    PresenceState::Online => ("本机在线".into(), Tone::Green),
                    PresenceState::Reconnecting => ("本机正在重连".into(), Tone::Amber),
                    PresenceState::Offline => ("本机离线".into(), Tone::Muted),
                }
            };
        let status_tone = match self.status.kind {
            StatusKind::Info => Tone::Muted,
            StatusKind::Notice => Tone::Accent,
            StatusKind::Success => Tone::Green,
            StatusKind::Warning => Tone::Amber,
            StatusKind::Error => Tone::Red,
        };
        let controlled_alert = self
            .controlled_caption()
            .map(|alert| (alert.source, alert.duration));
        let membership_tier = self
            .membership_profile
            .as_ref()
            .filter(|_| !self.logout_pending)
            .and_then(|rx| rx.borrow().and_then(|p| p.tier))
            .map(|t| t.label().to_owned());

        let mut devices = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut push_device = |device: &DeviceInfo, group: DeviceGroup| {
            if !seen.insert(device.device_id.clone()) {
                return;
            }
            let id = device.device_id.as_str();
            let current = self
                .catalog
                .as_ref()
                .is_some_and(|c| c.groups.current_device_id == id)
                || self
                    .devices
                    .as_ref()
                    .is_some_and(|l| l.current_device.device_id == id);
            let owned = self
                .catalog
                .as_ref()
                .is_some_and(|c| c.groups.entries().any(|(_, d)| d.device_id == id));
            let viewing = self.is_viewing_target(id);
            let own_session = self.viewer_for_device(id).is_some();
            let status = self.device_status(device);
            let status_tone = match status.label() {
                "在线" => Tone::Green,
                "其他设备使用" | "未开放连接" | "等待电源操作" => Tone::Amber,
                "离线" | "状态未知" => Tone::Muted,
                _ => Tone::Accent,
            };
            let detail = self.extra_details.get(id).or_else(|| {
                self.catalog
                    .as_ref()
                    .and_then(|c| c.details.get(id))
                    .map(|d| &d.value)
            });
            let (hardware, os, detail_error) = match detail {
                Some(Ok(d)) => {
                    let os = d
                        .details
                        .iter()
                        .find(|(k, _)| matches!(k.as_str(), "系统版本" | "系统"))
                        .map(|(_, v)| v.clone())
                        .filter(|v| !v.is_empty())
                        .unwrap_or_else(|| device.platform_label());
                    (d.details.clone(), os, None)
                }
                Some(Err(err)) => (Vec::new(), device.platform_label(), Some(err.clone())),
                None => (Vec::new(), device.platform_label(), None),
            };
            let has_ports = self.devices.as_ref().is_some_and(|list| {
                list.my_binded_devices.iter().any(|d| {
                    d.device_id == id
                        && d.device_id != list.current_device.device_id
                        && matches!(d.platform, 1 | 2 | 4)
                })
            });
            let ports_running = self.devices.as_ref().is_some_and(|list| {
                crate::features::port_mapping::service::status(&list.current_device.device_id, id)
                    .is_some_and(|s| s.enabled)
            });
            let transferring = self.devices.as_ref().is_some_and(|list| {
                crate::features::file_transfer::service::is_transferring(
                    &list.current_device.device_id,
                    id,
                )
            });
            let can_power = owned && !current && matches!(device.platform, 1 | 4);
            let remote_ready = !self.logout_pending
                && device.is_connected()
                && device.controllable
                && device.controlled_support;
            let suggested_name = self.catalog.as_ref().and_then(|c| {
                (c.groups.current_device_id == id && !c.suggested_name.is_empty())
                    .then(|| c.suggested_name.clone())
            });
            devices.push(DeviceItem {
                id: device.device_id.clone(),
                name: display_alias(device).to_owned(),
                platform_label: device.platform_label(),
                platform_code: device.platform,
                group,
                online: device.is_connected(),
                current,
                viewing,
                own_session,
                takeover: self.needs_takeover(device),
                connect_issue: self.viewer_action_issue(device),
                status_label: status.label().to_owned(),
                status_tone,
                version: if device.version_name.is_empty() {
                    "版本未知".into()
                } else {
                    device.version_name.clone()
                },
                os,
                hardware,
                detail_loading: self.detail_pending.as_deref() == Some(id),
                detail_error,
                owned,
                can_power,
                can_ports: has_ports && remote_ready,
                can_files: has_ports && remote_ready,
                can_terminal: has_ports && remote_ready && !own_session,
                ports_running,
                transferring,
                power_shutdown_issue: self
                    .power_available(device, PowerAction::Shutdown)
                    .err()
                    .map(|e| e.to_string()),
                power_wake_issue: self
                    .power_available(device, PowerAction::Wake)
                    .err()
                    .map(|e| e.to_string()),
                power_reboot_issue: self
                    .power_available(device, PowerAction::Reboot)
                    .err()
                    .map(|e| e.to_string()),
                suggested_name,
            });
        };

        if let Some(list) = &self.devices {
            for (_, d) in all_devices(list) {
                let g = match d.platform {
                    2 | 3 | 9 => DeviceGroup::Mobile,
                    5 => DeviceGroup::Tv,
                    _ => DeviceGroup::Desktop,
                };
                push_device(d, g);
            }
        }
        if let Some(catalog) = &self.catalog {
            for d in &catalog.groups.desktop_devices {
                push_device(d, DeviceGroup::Desktop);
            }
            for d in &catalog.groups.mobile_devices {
                push_device(d, DeviceGroup::Mobile);
            }
            for d in &catalog.groups.tv_devices {
                push_device(d, DeviceGroup::Tv);
            }
        }

        let active_viewers = self
            .viewers
            .active
            .iter()
            .enumerate()
            .map(|(index, s)| ActiveViewer {
                index,
                alias: s.alias.clone(),
                device_id: s.device_id.clone(),
                closing: s.closing,
            })
            .collect();

        // Assist snapshot
        let assist_host = self.host.as_ref().map(|h| {
            let snap = h.assistance.snapshot();
            let status = h.status();
            (
                h.allowed() || h.is_guest(),
                snap.settings.enabled,
                snap.connect_id,
                snap.settings.code,
                status.saving,
                snap.error.or(status.settings_error),
            )
        });
        let map_saved = |d: &crate::account::assist::SavedDevice| SavedAssistItem {
            publisher_device_id: d.publisher_device_id.clone(),
            connect_id: d.connect_id.clone(),
            title: d.title().to_owned(),
            remark: d.remark.clone(),
            is_favorite: d.is_favorite,
            valid: d.validate().is_ok(),
        };
        let favorites = self
            .assist
            .lists
            .as_ref()
            .map(|l| l.favorites.iter().map(map_saved).collect())
            .unwrap_or_default();
        let recent = self
            .assist
            .lists
            .as_ref()
            .map(|l| l.recent.iter().map(map_saved).collect())
            .unwrap_or_default();
        let assist = AssistSnapshot {
            host_ready: assist_host.is_some(),
            host_allowed: assist_host.as_ref().is_some_and(|h| h.0),
            host_assist_enabled: assist_host.as_ref().is_some_and(|h| h.1),
            host_connect_id: assist_host
                .as_ref()
                .map(|h| h.2.clone())
                .unwrap_or_default(),
            host_code: assist_host
                .as_ref()
                .map(|h| h.3.clone())
                .unwrap_or_default(),
            host_saving: assist_host.as_ref().is_some_and(|h| h.4),
            host_error: assist_host.and_then(|h| h.5),
            loading: self.assist.loading,
            busy: self.assist.busy,
            message: self.assist.message.clone(),
            error: self.assist.error_dialog.clone(),
            connect_error: self
                .assist
                .connect_error
                .as_ref()
                .filter(|(_, until)| Instant::now() < *until)
                .map(|(m, _)| m.clone()),
            needs_password_id: self.assist.password_prompt.as_ref().map(|p| p.id.clone()),
            favorites,
            recent,
        };

        // Settings snapshot
        let (startup_enabled, startup_available, startup_unavailable_reason) =
            poll_startup_cache(false);
        let fps_all = FrameRateChoice::available(self.local_display);
        let fps_selected = fps_all
            .iter()
            .position(|c| *c == self.media.frame_rate)
            .unwrap_or(0);
        let fps_choices = fps_all
            .iter()
            .map(|c| c.label(self.local_display))
            .collect();
        let codec_choices = CodecPreference::PREFERRED
            .iter()
            .map(|c| c.label().to_owned())
            .collect();
        let codec_selected = CodecPreference::PREFERRED
            .iter()
            .position(|c| *c == self.media.codec)
            .unwrap_or(0);
        let transport_selected = match self.media.transport {
            TransportChoice::Auto => 0,
            TransportChoice::P2p => 1,
            TransportChoice::Relay => 2,
        };
        let notification_mode_index = notifications::Mode::ALL
            .iter()
            .position(|m| *m == self.notifications.mode)
            .unwrap_or(0);
        let host = self.host.as_ref();
        let clip = host
            .map(|h| h.clipboard_settings())
            .unwrap_or_default();
        let audio_status = host.map(|h| h.status().audio);
        let settings = SettingsSnapshot {
            startup_enabled,
            startup_available,
            startup_unavailable_reason,
            host_ready: host.is_some(),
            host_allowed: host.is_some_and(|h| h.allowed()),
            window_sources: host.is_some_and(|h| h.window_sources_enabled()),
            window_exclude_floating: host.is_some_and(|h| h.window_exclude_floating()),
            window_device: host.is_some_and(|h| h.window_device_enabled()),
            quick_apps_allowed: crate::features::host::quick_apps::launch_allowed(),
            file_transfer_allowed: host.is_some_and(|h| h.file_transfer_allowed()),
            port_mapping_allowed: host.is_some_and(|h| h.port_mapping_allowed()),
            power_allowed: host.is_some_and(|h| h.power_allowed()),
            wol_allowed: host.is_some_and(|h| h.wol_allowed()),
            terminal_allowed: host.is_some_and(|h| h.terminal_allowed()),
            terminal_local_allowed: host.is_some_and(|h| h.terminal_local_allowed()),
            terminal_unavailable: crate::features::host::terminal::unavailable()
                .map(str::to_owned),
            clipboard_enabled: clip.enabled,
            clipboard_files: clip.files,
            low_latency_audio: crate::platform::audio_thread::rt_requested(),
            audio_rt_active: audio_status.as_ref().is_some_and(|a| a.rt_active),
            audio_queue_budget_ms: audio_status
                .as_ref()
                .map(|a| a.queue_budget_us as f64 / 1000.0)
                .unwrap_or(0.0),
            audio_kbps: host.map(|h| h.audio_quality().kbps).unwrap_or(128),
            notification_mode_index,
            fps_choices,
            fps_selected,
            codec_choices,
            codec_selected,
            transport_selected,
            fullscreen_floating_ball: self.media.fullscreen_floating_ball,
        };

        let local_terminals = crate::features::host::terminal::local_sessions()
            .into_iter()
            .map(|s| LocalTerminalItem {
                handle: s.handle,
                name: s.name,
                state: s.state.to_owned(),
                shell: s.shell,
                opened_here: s.opened_here,
                remote: s.remote,
                local: s.local,
                foreground: s.foreground.map(|f| f.name),
            })
            .collect();

        let mut diagnostics = Vec::new();
        let (dl, dv) = self.diagnostics.display_row();
        diagnostics.push((dl.to_owned(), dv));
        for (k, v) in &self.diagnostics.rows {
            diagnostics.push((k.clone(), v.clone()));
        }
        for g in &self.diagnostics.graphics {
            diagnostics.push(("渲染设备".into(), g.clone()));
        }
        let log_dir = crate::diagnostics::logging::snapshot()
            .map(|s| s.directory.display().to_string())
            .unwrap_or_default();

        let (pcvr_preference_index, pcvr_status, steamvr_driver) = cached_pcvr();

        let (qr_uri, show_generation) = BRIDGE
            .lock()
            .map(|b| (b.qr_uri.clone(), b.show_generation))
            .unwrap_or_default();

        let update_label = match &self.updates.state {
            updates::State::Checking => "正在检查更新…".into(),
            updates::State::Current => "已是最新版本".into(),
            updates::State::Ahead => "当前为开发/测试领先版本".into(),
            updates::State::NoRelease => "暂无公开版本".into(),
            updates::State::Failed(_) => "更新检查失败".into(),
            updates::State::Available { info, .. } => format!("发现新版本 v{}", info.version),
            updates::State::Downloading { .. } => "正在下载更新…".into(),
            updates::State::ReadyToInstall { .. } => "更新已下载".into(),
            updates::State::Applying { .. } => "正在安装更新…".into(),
        };

        Snapshot {
            signed_in,
            account_name: self.account_name.clone(),
            membership_tier,
            restoring: self.login_restoring,
            startup_stage_index: self.startup_stage.index(),
            startup_stage_total: StartupStage::ALL.len(),
            startup_stage_title: self.startup_stage.title().to_owned(),
            startup_stage_detail: self.startup_stage.detail().to_owned(),
            login_running: self.login_running,
            qr_running: self.qr_running,
            qr_status: self.login_status.clone(),
            qr_error: self.login_error.clone(),
            qr_uri,
            phone_sending: self.phone.sending,
            phone_submitting: self.phone.submitting,
            phone_status: self.phone.status.clone(),
            phone_error: self.phone.error.clone(),
            sms_remaining: self.phone.remaining(),
            logout_pending: self.logout_pending,
            refresh_pending: self.refresh_pending,
            mutation_pending: self.mutation_pending,
            status_text: self.status.text.clone(),
            status_tone,
            presence_label,
            presence_tone,
            controlled_alert,
            tray_available: tray_available(),
            exit_ready: self.exit_ready,
            show_generation,
            devices,
            active_viewers,
            assist,
            settings,
            local_terminals,
            terminal_local_unavailable: crate::features::host::terminal::local_unavailable()
                .map(str::to_owned),
            terminal_open_to_controller: self
                .host
                .as_ref()
                .is_some_and(|h| h.terminal_local_allowed()),
            diagnostics,
            log_dir,
            pcvr_preference_index,
            pcvr_status,
            steamvr_driver,
            app_version: format!("v{}", env!("CARGO_PKG_VERSION")),
            update_label,
            takeover_device_name: self
                .takeover_confirmation
                .as_ref()
                .map(|(_, d, _)| display_alias(d).to_owned()),
        }
    }
}
