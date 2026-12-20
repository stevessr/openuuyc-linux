//! Built-in EasyTier Remote control panel for the egui control center (Windows & Linux).
//!
//! Shares `crate::diagnostics::easytier` with the Linux GPUI control center:
//! - External-first priority resolution (`Auto`, `ExternalOnly`, `ManagedOnly`)
//! - Live peer topology, latency, loss rate, and route inspection
//! - Zero-packet route/identity preflight & operator-confirmed UU-to-overlay pairings
//! - Dynamic connector and EasyTier port-forward management
//! - Supervised built-in `easytier-core` launch settings (hidden in `ExternalOnly` mode)

use super::*;
use crate::diagnostics::easytier::{
    self, ActiveSource, ApprovedPairing, ConnectorStatus, DEFAULT_MANAGED_RPC_PORTAL,
    DEFAULT_RPC_PORTAL, EasyTierConfig, EasyTierSnapshot, EasyTierSourceMode, EasyTierState,
    ManagedLaunchConfig, OverlayPath, PairingDrift, PeerEntry, PreflightOutcome,
};
use std::collections::HashMap;
use tokio::sync::oneshot;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Peers,
    Relays,
    Managed,
    Node,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum PeerFilter {
    #[default]
    All,
    Direct,
    Relay,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FeedbackTone {
    Info,
    Warning,
    Danger,
}

struct BindDialogState {
    peer: PeerEntry,
    device_id: String,
    device_label: String,
}

pub(super) struct Panel {
    initialized: bool,
    auto_loaded: bool,
    tab: Tab,
    peer_filter: PeerFilter,
    config: EasyTierConfig,
    snapshot: EasyTierSnapshot,
    pairings: Vec<ApprovedPairing>,
    preflight_results: HashMap<String, PreflightOutcome>,
    feedback: Option<(FeedbackTone, String)>,

    // Async task receivers (polled per frame without blocking egui)
    pending_snapshot: Option<oneshot::Receiver<EasyTierSnapshot>>,
    pending_start: Option<oneshot::Receiver<anyhow::Result<EasyTierSnapshot>>>,
    pending_preflight: Option<(String, oneshot::Receiver<PreflightOutcome>)>,
    pending_mutation: Option<oneshot::Receiver<anyhow::Result<String>>>,

    // Form buffers
    external_rpc_input: String,
    managed_rpc_input: String,
    managed_config_file_input: String,
    managed_network_name_input: String,
    managed_network_secret_input: String,
    show_secret: bool,
    managed_peers_input: String,
    managed_ipv4_input: String,
    managed_hostname_input: String,
    managed_dev_name_input: String,

    connector_input: String,
    pf_proto: &'static str,
    pf_bind_input: String,
    pf_dst_input: String,

    bind_dialog: Option<BindDialogState>,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            initialized: false,
            auto_loaded: false,
            tab: Tab::Peers,
            peer_filter: PeerFilter::All,
            config: EasyTierConfig::default(),
            snapshot: EasyTierSnapshot {
                rpc_portal: DEFAULT_RPC_PORTAL.into(),
                external_rpc: DEFAULT_RPC_PORTAL.into(),
                managed_rpc: DEFAULT_MANAGED_RPC_PORTAL.into(),
                ..Default::default()
            },
            pairings: Vec::new(),
            preflight_results: HashMap::new(),
            feedback: None,
            pending_snapshot: None,
            pending_start: None,
            pending_preflight: None,
            pending_mutation: None,
            external_rpc_input: DEFAULT_RPC_PORTAL.into(),
            managed_rpc_input: DEFAULT_MANAGED_RPC_PORTAL.into(),
            managed_config_file_input: String::new(),
            managed_network_name_input: String::new(),
            managed_network_secret_input: String::new(),
            show_secret: false,
            managed_peers_input: String::new(),
            managed_ipv4_input: String::new(),
            managed_hostname_input: String::new(),
            managed_dev_name_input: String::new(),
            connector_input: String::new(),
            pf_proto: "tcp",
            pf_bind_input: String::new(),
            pf_dst_input: String::new(),
            bind_dialog: None,
        }
    }
}

impl Panel {
    pub(super) fn peer_count(&self) -> usize {
        self.snapshot.peers.len()
    }

    pub(super) fn has_dialog(&self) -> bool {
        self.bind_dialog.is_some()
    }

    pub(super) fn close_dialog(&mut self) {
        self.bind_dialog = None;
    }

    fn ensure_initialized(&mut self) {
        if self.initialized {
            return;
        }
        self.initialized = true;
        let config = easytier::load_config();
        self.external_rpc_input = if config.external_rpc.trim().is_empty() {
            DEFAULT_RPC_PORTAL.to_owned()
        } else {
            config.external_rpc.clone()
        };
        self.managed_rpc_input = if config.managed_rpc.trim().is_empty() {
            DEFAULT_MANAGED_RPC_PORTAL.to_owned()
        } else {
            config.managed_rpc.clone()
        };
        self.managed_config_file_input = config.managed.config_file.clone();
        self.managed_network_name_input = config.managed.network_name.clone();
        self.managed_network_secret_input = config.managed.network_secret.clone();
        self.managed_peers_input = config.managed.peers.join(", ");
        self.managed_ipv4_input = config.managed.ipv4.clone();
        self.managed_hostname_input = config.managed.hostname.clone();
        self.managed_dev_name_input = config.managed.dev_name.clone();

        let managed_status = easytier::current_managed_status(&config);
        self.snapshot = EasyTierSnapshot {
            mode: config.mode,
            external_rpc: self.external_rpc_input.clone(),
            managed_rpc: self.managed_rpc_input.clone(),
            managed_status,
            rpc_portal: self.external_rpc_input.clone(),
            ..Default::default()
        };
        self.config = config;
        self.pairings = easytier::load_pairings();
    }

    pub(super) fn ensure_loaded(&mut self, ctx: &egui::Context) {
        self.ensure_initialized();
        if !self.auto_loaded {
            self.auto_loaded = true;
            self.refresh(ctx);
        }
    }

    fn loading(&self) -> bool {
        self.pending_snapshot.is_some()
    }

    fn mutating(&self) -> bool {
        self.pending_start.is_some() || self.pending_mutation.is_some()
    }

    fn collect_config(&self) -> EasyTierConfig {
        let ext_raw = self.external_rpc_input.trim();
        let mgd_raw = self.managed_rpc_input.trim();
        let peers: Vec<String> = self
            .managed_peers_input
            .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect();
        EasyTierConfig {
            mode: self.config.mode,
            external_rpc: if ext_raw.is_empty() {
                DEFAULT_RPC_PORTAL.to_owned()
            } else {
                ext_raw.to_owned()
            },
            managed_rpc: if mgd_raw.is_empty() {
                DEFAULT_MANAGED_RPC_PORTAL.to_owned()
            } else {
                mgd_raw.to_owned()
            },
            managed: ManagedLaunchConfig {
                config_file: self.managed_config_file_input.trim().to_owned(),
                network_name: self.managed_network_name_input.trim().to_owned(),
                network_secret: self.managed_network_secret_input.trim().to_owned(),
                peers,
                ipv4: self.managed_ipv4_input.trim().to_owned(),
                dhcp: self.config.managed.dhcp,
                no_tun: self.config.managed.no_tun,
                hostname: self.managed_hostname_input.trim().to_owned(),
                dev_name: self.managed_dev_name_input.trim().to_owned(),
                no_listener: self.config.managed.no_listener,
            },
        }
    }

    fn active_rpc(&self) -> String {
        if self.snapshot.active_source != ActiveSource::None && !self.snapshot.rpc_portal.is_empty()
        {
            return self.snapshot.rpc_portal.clone();
        }
        let cfg = self.collect_config();
        match cfg.mode {
            EasyTierSourceMode::ManagedOnly => cfg.managed_rpc,
            _ => cfg.external_rpc,
        }
    }

    fn persist_config(&mut self, cfg: EasyTierConfig) -> bool {
        match easytier::save_config(&cfg) {
            Ok(()) => {
                self.config = cfg;
                true
            }
            Err(err) => {
                self.feedback = Some((
                    FeedbackTone::Warning,
                    format!("保存 EasyTier 配置失败：{err}"),
                ));
                false
            }
        }
    }

    fn set_mode(&mut self, mode: EasyTierSourceMode, ctx: &egui::Context) {
        let mut cfg = self.collect_config();
        cfg.mode = mode;
        if self.persist_config(cfg) {
            self.feedback = Some((
                FeedbackTone::Info,
                format!("已切换连接策略：{}", mode.label()),
            ));
            self.refresh(ctx);
        }
    }

    fn refresh(&mut self, ctx: &egui::Context) {
        if self.pending_snapshot.is_some() {
            return;
        }
        let cfg = self.collect_config();
        self.config = cfg.clone();
        match easytier::request_resolved_snapshot(cfg) {
            Ok(rx) => {
                self.pending_snapshot = Some(rx);
                ctx.request_repaint();
            }
            Err(err) => {
                self.feedback = Some((
                    FeedbackTone::Danger,
                    format!("无法启动 EasyTier 查询：{err}"),
                ));
            }
        }
    }

    fn start_managed(&mut self, switch_to_managed: bool, ctx: &egui::Context) {
        if self.mutating() || self.loading() {
            return;
        }
        let mut cfg = self.collect_config();
        if switch_to_managed {
            cfg.mode = EasyTierSourceMode::ManagedOnly;
        }
        if !self.persist_config(cfg.clone()) {
            return;
        }
        match easytier::request_start_managed(cfg) {
            Ok(rx) => {
                self.pending_start = Some(rx);
                ctx.request_repaint();
            }
            Err(err) => {
                self.feedback = Some((
                    FeedbackTone::Danger,
                    format!("无法发起内置实例启动：{err}"),
                ));
            }
        }
    }

    fn stop_managed(&mut self, ctx: &egui::Context) {
        if self.mutating() {
            return;
        }
        let cfg = self.collect_config();
        match easytier::request_stop_managed(cfg) {
            Ok(rx) => {
                self.pending_snapshot = Some(rx);
                self.feedback = Some((FeedbackTone::Info, "已停止内置 EasyTier 实例".into()));
                ctx.request_repaint();
            }
            Err(err) => {
                self.feedback = Some((
                    FeedbackTone::Danger,
                    format!("无法停止内置实例：{err}"),
                ));
            }
        }
    }

    fn run_preflight(&mut self, key: String, pairing: ApprovedPairing, ctx: &egui::Context) {
        if self.pending_preflight.is_some() {
            return;
        }
        let rpc = self.active_rpc();
        match easytier::request_route_preflight(rpc, pairing) {
            Ok(rx) => {
                self.pending_preflight = Some((key, rx));
                ctx.request_repaint();
            }
            Err(err) => {
                self.feedback = Some((FeedbackTone::Danger, format!("无法启动路由预检：{err}")));
            }
        }
    }

    fn mutate_connector(&mut self, add: bool, url: String, ctx: &egui::Context) {
        if self.mutating() {
            return;
        }
        let rpc = self.active_rpc();
        match easytier::request_connector_mutation(rpc, add, url) {
            Ok(rx) => {
                self.pending_mutation = Some(rx);
                ctx.request_repaint();
            }
            Err(err) => {
                self.feedback = Some((
                    FeedbackTone::Danger,
                    format!("无法发起连接器操作：{err}"),
                ));
            }
        }
    }

    fn mutate_port_forward(
        &mut self,
        add: bool,
        proto: String,
        bind_addr: String,
        dst_addr: String,
        ctx: &egui::Context,
    ) {
        if self.mutating() {
            return;
        }
        let rpc = self.active_rpc();
        match easytier::request_port_forward_mutation(rpc, add, proto, bind_addr, dst_addr) {
            Ok(rx) => {
                self.pending_mutation = Some(rx);
                ctx.request_repaint();
            }
            Err(err) => {
                self.feedback = Some((
                    FeedbackTone::Danger,
                    format!("无法发起端口转发操作：{err}"),
                ));
            }
        }
    }

    fn save_pairing(&mut self, item: ApprovedPairing) {
        let current = self.pairings.clone();
        match easytier::upsert_pairing(current, item.clone()) {
            Ok(next) => {
                self.pairings = next;
                self.feedback = Some((
                    FeedbackTone::Info,
                    format!(
                        "已保存人工确认配对：{} <-> {} ({})",
                        item.device_id, item.peer_hostname, item.remote_ip
                    ),
                ));
            }
            Err(err) => {
                self.feedback = Some((FeedbackTone::Warning, format!("保存配对失败：{err}")));
            }
        }
    }

    fn delete_pairing(&mut self, device_id: &str) {
        let current = self.pairings.clone();
        match easytier::remove_pairing(current, device_id) {
            Ok(next) => {
                self.pairings = next;
                self.preflight_results.remove(&format!("pair:{device_id}"));
                self.feedback = Some((
                    FeedbackTone::Info,
                    format!("已移除设备 {device_id} 的叠加网配对记录"),
                ));
            }
            Err(err) => {
                self.feedback = Some((FeedbackTone::Warning, format!("移除配对失败：{err}")));
            }
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        use oneshot::error::TryRecvError;

        let mut any_pending = false;

        if let Some(rx) = self.pending_snapshot.as_mut() {
            match rx.try_recv() {
                Ok(snap) => {
                    self.snapshot = snap;
                    self.pending_snapshot = None;
                }
                Err(TryRecvError::Closed) => {
                    self.snapshot.state = EasyTierState::Unreachable;
                    self.snapshot.error = Some("EasyTier 状态查询线程异常中止".into());
                    self.pending_snapshot = None;
                }
                Err(TryRecvError::Empty) => any_pending = true,
            }
        }

        if let Some(rx) = self.pending_start.as_mut() {
            match rx.try_recv() {
                Ok(Ok(snap)) => {
                    let pid = snap
                        .managed_status
                        .pid
                        .map(|p| format!(" (PID {p})"))
                        .unwrap_or_default();
                    self.snapshot = snap;
                    self.feedback = Some((
                        FeedbackTone::Info,
                        format!("内置 EasyTier 实例已启动{pid}"),
                    ));
                    self.pending_start = None;
                }
                Ok(Err(err)) => {
                    self.snapshot.managed_status = easytier::current_managed_status(&self.config);
                    self.feedback =
                        Some((FeedbackTone::Warning, format!("启动内置实例失败：{err}")));
                    self.pending_start = None;
                }
                Err(TryRecvError::Closed) => {
                    self.feedback = Some((FeedbackTone::Danger, "内置实例启动线程异常中止".into()));
                    self.pending_start = None;
                }
                Err(TryRecvError::Empty) => any_pending = true,
            }
        }

        if let Some((key, rx)) = self.pending_preflight.as_mut() {
            match rx.try_recv() {
                Ok(outcome) => {
                    let tone = if outcome.ok {
                        FeedbackTone::Info
                    } else {
                        FeedbackTone::Warning
                    };
                    self.feedback = Some((tone, outcome.message.clone()));
                    let finished_key = key.clone();
                    self.preflight_results.insert(finished_key, outcome);
                    self.pending_preflight = None;
                }
                Err(TryRecvError::Closed) => {
                    self.feedback = Some((FeedbackTone::Danger, "路由预检任务异常中止".into()));
                    self.pending_preflight = None;
                }
                Err(TryRecvError::Empty) => any_pending = true,
            }
        }

        let mut refresh_after_mutation = false;
        if let Some(rx) = self.pending_mutation.as_mut() {
            match rx.try_recv() {
                Ok(Ok(msg)) => {
                    self.feedback = Some((FeedbackTone::Info, msg));
                    self.pending_mutation = None;
                    refresh_after_mutation = true;
                }
                Ok(Err(err)) => {
                    self.feedback = Some((FeedbackTone::Warning, format!("操作失败：{err}")));
                    self.pending_mutation = None;
                }
                Err(TryRecvError::Closed) => {
                    self.feedback = Some((FeedbackTone::Danger, "后台操作线程异常中止".into()));
                    self.pending_mutation = None;
                }
                Err(TryRecvError::Empty) => any_pending = true,
            }
        }
        if refresh_after_mutation {
            self.refresh(ctx);
        }

        if any_pending {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }
}

fn status_pill(ui: &mut egui::Ui, label: &str, color: Color32) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.14))
        .stroke(Stroke::new(0.75, color.gamma_multiply(0.35)))
        .corner_radius(theme::PILL_RADIUS)
        .inner_margin(egui::Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.label(RichText::new(label).size(theme::SMALL).color(color));
        });
}

fn banner(ui: &mut egui::Ui, text: &str, accent: Color32, dismissible: bool) -> bool {
    let mut dismissed = false;
    egui::Frame::new()
        .fill(accent.gamma_multiply(0.10))
        .stroke(Stroke::new(1.0, accent.gamma_multiply(0.35)))
        .corner_radius(theme::PANEL_RADIUS)
        .inner_margin(egui::Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.add(
                    egui::Label::new(RichText::new(text).size(theme::SMALL).color(TEXT)).wrap(),
                );
                if dismissible {
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(crate::ui::controls::quiet_button("关闭")).clicked() {
                            dismissed = true;
                        }
                    });
                }
            });
        });
    dismissed
}

fn metric_card(ui: &mut egui::Ui, title: &str, primary_val: &str, sub: &str, accent: Color32) {
    crate::ui::controls::section_frame()
        .inner_margin(egui::Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).size(theme::SMALL).color(MUTED));
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    RichText::new(primary_val)
                        .size(theme::SECTION)
                        .color(accent)
                        .strong(),
                )
                .truncate(),
            );
            ui.add_space(2.0);
            ui.add(
                egui::Label::new(RichText::new(sub).size(theme::SMALL).color(MUTED)).truncate(),
            );
        });
}

impl DeviceCenterApp {
    fn known_uu_devices(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        if let Some(list) = &self.devices {
            for (_, dev) in all_devices(list) {
                if seen.insert(dev.device_id.clone()) {
                    out.push((dev.device_id.clone(), display_alias(dev).to_owned()));
                }
            }
        }
        if let Some(catalog) = &self.catalog {
            for (_, dev) in catalog.groups.entries() {
                if seen.insert(dev.device_id.clone()) {
                    out.push((dev.device_id.clone(), display_alias(dev).to_owned()));
                }
            }
        }
        out
    }

    pub(super) fn easytier_page(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.center_ui.easytier.ensure_loaded(&ctx);
        self.center_ui.easytier.poll(&ctx);

        let busy = self.center_ui.easytier.loading() || self.center_ui.easytier.mutating();
        let loading = self.center_ui.easytier.loading();
        let snap = self.center_ui.easytier.snapshot.clone();
        let mode = self.center_ui.easytier.config.mode;
        let managed_running = snap.managed_status.running;

        let state_color = match snap.state {
            EasyTierState::Ready => GREEN,
            EasyTierState::Inactive | EasyTierState::Idle => MUTED,
            EasyTierState::Unavailable | EasyTierState::Unreachable => RED,
        };
        let source_color = match snap.active_source {
            ActiveSource::External => GREEN,
            ActiveSource::Managed => BLUE,
            ActiveSource::None => MUTED,
        };

        // Header
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("EasyTier Remote").size(theme::TITLE).strong());
            status_pill(ui, snap.state.label(), state_color);
            status_pill(ui, snap.active_source.label(), source_color);

            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled(
                        !loading,
                        primary(if loading { "查询中…" } else { "刷新状态" }),
                    )
                    .clicked()
                {
                    self.center_ui.easytier.refresh(&ctx);
                }
                if managed_running
                    && ui
                        .add_enabled(!busy, crate::ui::controls::danger("停止内置实例"))
                        .clicked()
                {
                    self.center_ui.easytier.stop_managed(&ctx);
                }
                if mode.shows_managed_settings()
                    && snap.show_header_launch_button()
                    && ui
                        .add_enabled(
                            !busy && snap.managed_status.core_installed,
                            crate::ui::controls::secondary("拉起内置实例"),
                        )
                        .clicked()
                {
                    let cfg = self.center_ui.easytier.collect_config();
                    if !cfg.managed.is_configured() {
                        self.center_ui.easytier.tab = Tab::Managed;
                        self.center_ui.easytier.feedback = Some((
                            FeedbackTone::Info,
                            "请先在「内置实例」页签填写网络名称或 TOML 配置文件路径".into(),
                        ));
                    } else {
                        self.center_ui.easytier.start_managed(false, &ctx);
                    }
                }
            });
        });
        ui.add_space(4.0);
        ui.label(
            RichText::new("默认优先连接本地已有 EasyTier，不可用时回退内置拉起，支持随时手动切换。")
                .size(theme::SMALL)
                .color(MUTED),
        );
        ui.add_space(12.0);

        // Source priority & manual switcher card
        crate::ui::controls::section_frame()
            .inner_margin(egui::Margin::symmetric(16, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("连接来源策略").size(theme::SMALL).color(MUTED));
                    ui.add_enabled_ui(!busy, |ui| {
                        for candidate in [
                            EasyTierSourceMode::Auto,
                            EasyTierSourceMode::ExternalOnly,
                            EasyTierSourceMode::ManagedOnly,
                        ] {
                            if crate::ui::controls::filter_chip(
                                ui,
                                mode == candidate,
                                candidate.label(),
                            )
                            .clicked()
                                && mode != candidate
                            {
                                self.center_ui.easytier.set_mode(candidate, &ctx);
                            }
                        }
                    });

                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if snap.show_managed_status_chip(mode) {
                            let label = if let Some(pid) = snap.managed_status.pid {
                                format!("内置 {} · PID {pid}", snap.managed_status.rpc_portal)
                            } else {
                                format!("内置 {} · 未启动", snap.managed_rpc)
                            };
                            status_pill(ui, &label, if managed_running { BLUE } else { MUTED });
                        }
                        let ext_label = format!(
                            "本地 {} · {}",
                            snap.external_rpc,
                            if snap.external_reachable {
                                "在线"
                            } else {
                                "未运行"
                            }
                        );
                        status_pill(
                            ui,
                            &ext_label,
                            if snap.external_reachable { GREEN } else { MUTED },
                        );
                    });
                });
            });
        ui.add_space(10.0);

        // Banners
        if let Some(note) = &snap.fallback_note {
            banner(ui, note, BLUE, false);
            ui.add_space(8.0);
        }
        if let Some(err) = &snap.error {
            banner(ui, err, AMBER, false);
            ui.add_space(8.0);
        }
        if let Some((tone, msg)) = self.center_ui.easytier.feedback.clone() {
            let color = match tone {
                FeedbackTone::Info => BLUE,
                FeedbackTone::Warning => AMBER,
                FeedbackTone::Danger => RED,
            };
            if banner(ui, &msg, color, true) {
                self.center_ui.easytier.feedback = None;
            }
            ui.add_space(8.0);
        }

        // Scrollable page body
        crate::ui::controls::page_scroll("easytier-page-scroll").show(ui, |ui| {
            // 4 Summary metric tiles
            let local_ip_primary = snap
                .node
                .as_ref()
                .filter(|n| !n.ipv4_cidr.is_empty())
                .map(|n| n.ipv4_cidr.clone())
                .unwrap_or_else(|| snap.state.label().to_owned());
            let local_iface_sub = match (&snap.interface, &snap.node) {
                (Some(iface), _) => {
                    let mtu_part = iface
                        .mtu
                        .map(|m| format!(" · MTU {m}"))
                        .unwrap_or_default();
                    format!("{} (ifindex {}){mtu_part}", iface.ifname, iface.ifindex)
                }
                (None, Some(node)) if !node.dev_name.is_empty() => {
                    format!("网卡 {} · RPC {}", node.dev_name, snap.rpc_portal)
                }
                _ => format!("RPC {}", snap.rpc_portal),
            };
            let network_primary = snap
                .node
                .as_ref()
                .map(|n| {
                    if !n.network_name.is_empty() {
                        n.network_name.clone()
                    } else if !n.hostname.is_empty() {
                        n.hostname.clone()
                    } else {
                        "未命名网络".into()
                    }
                })
                .unwrap_or_else(|| "未连接实例".into());
            let network_sub = snap
                .node
                .as_ref()
                .map(|n| format!("UDP NAT: {} · v{}", n.udp_nat_type, n.version))
                .unwrap_or_else(|| "需本机运行 easytier-core".into());

            let direct = snap.direct_count();
            let relay = snap.relay_count();
            let peers_primary = format!("{} 台在线节点", snap.peers.len());
            let peers_sub = format!("{direct} P2P 直连 · {relay} 中继转发");

            let relays_primary = format!(
                "{} / {} 连接器在线",
                snap.connected_connectors(),
                snap.connectors.len()
            );
            let relays_sub = format!(
                "{} 条已批准配对 · {} 条端口转发",
                self.center_ui.easytier.pairings.len(),
                snap.port_forwards.len()
            );

            ui.columns(4, |cols| {
                metric_card(
                    &mut cols[0],
                    "虚拟网卡与地址",
                    &local_ip_primary,
                    &local_iface_sub,
                    TEXT,
                );
                metric_card(
                    &mut cols[1],
                    "叠加网络与 NAT",
                    &network_primary,
                    &network_sub,
                    TEXT,
                );
                metric_card(
                    &mut cols[2],
                    "节点连通拓扑",
                    &peers_primary,
                    &peers_sub,
                    if direct > 0 { GREEN } else { TEXT },
                );
                metric_card(
                    &mut cols[3],
                    "中继与配对",
                    &relays_primary,
                    &relays_sub,
                    TEXT,
                );
            });

            ui.add_space(14.0);

            // Sub-tabs
            let managed_tab_label = if mode.shows_managed_settings() {
                "内置实例"
            } else {
                "连接配置"
            };
            ui.horizontal_wrapped(|ui| {
                for (tab, label) in [
                    (Tab::Peers, "节点与配对"),
                    (Tab::Relays, "中继与转发"),
                    (Tab::Managed, managed_tab_label),
                    (Tab::Node, "本机与安全"),
                ] {
                    if crate::ui::controls::filter_chip(
                        ui,
                        self.center_ui.easytier.tab == tab,
                        label,
                    )
                    .clicked()
                    {
                        self.center_ui.easytier.tab = tab;
                    }
                }
            });
            ui.add_space(12.0);

            match self.center_ui.easytier.tab {
                Tab::Peers => self.draw_easytier_peers_tab(ui, &snap, &ctx),
                Tab::Relays => self.draw_easytier_relays_tab(ui, &snap, &ctx),
                Tab::Managed => self.draw_easytier_managed_tab(ui, &snap, &ctx),
                Tab::Node => self.draw_easytier_node_tab(ui, &snap),
            }
            ui.add_space(16.0);
        });
    }

    fn draw_easytier_peers_tab(
        &mut self,
        ui: &mut egui::Ui,
        snap: &EasyTierSnapshot,
        ctx: &egui::Context,
    ) {
        let filter = self.center_ui.easytier.peer_filter;
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("叠加网在线节点")
                    .size(theme::SECTION)
                    .color(BLUE)
                    .strong(),
            );
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                for (candidate, label) in [
                    (PeerFilter::Relay, format!("中继 ({})", snap.relay_count())),
                    (
                        PeerFilter::Direct,
                        format!("P2P 直连 ({})", snap.direct_count()),
                    ),
                    (PeerFilter::All, format!("全部 ({})", snap.peers.len())),
                ] {
                    if crate::ui::controls::filter_chip(ui, filter == candidate, &label).clicked() {
                        self.center_ui.easytier.peer_filter = candidate;
                    }
                }
            });
        });
        ui.add_space(8.0);

        let filtered: Vec<&PeerEntry> = snap
            .peers
            .iter()
            .filter(|p| match self.center_ui.easytier.peer_filter {
                PeerFilter::All => true,
                PeerFilter::Direct => p.path == OverlayPath::Direct,
                PeerFilter::Relay => p.path == OverlayPath::Relay,
            })
            .collect();

        if filtered.is_empty() {
            crate::ui::controls::section_frame()
                .inner_margin(egui::Margin::symmetric(18, 20))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new(if snap.state == EasyTierState::Ready {
                                "当前筛选条件下无匹配节点"
                            } else {
                                "暂无在线 EasyTier 节点"
                            })
                            .strong(),
                        );
                        ui.label(
                            RichText::new("确认本机 easytier-core 已启动且本地 RPC Portal 可达后点击「刷新状态」")
                                .size(theme::SMALL)
                                .color(MUTED),
                        );
                    });
                });
        } else {
            let any_preflight = self.center_ui.easytier.pending_preflight.is_some();
            for peer in filtered {
                let path_color = match peer.path {
                    OverlayPath::Direct => GREEN,
                    OverlayPath::Relay => AMBER,
                    OverlayPath::Unknown => MUTED,
                };
                let path_text = if peer.path == OverlayPath::Direct {
                    format!("P2P 直连 · {}", peer.cost)
                } else {
                    format!("{} · {}", peer.path.label(), peer.cost)
                };
                let peer_key = format!("peer:{}", peer.ipv4);
                let preflight_res = self
                    .center_ui
                    .easytier
                    .preflight_results
                    .get(&peer_key)
                    .cloned();
                let preflight_running = self
                    .center_ui
                    .easytier
                    .pending_preflight
                    .as_ref()
                    .is_some_and(|(k, _)| k == &peer_key);
                let is_bound = self
                    .center_ui
                    .easytier
                    .pairings
                    .iter()
                    .any(|p| p.remote_ip == peer.ipv4 || (!peer.id.is_empty() && p.remote_id == peer.id));
                let hop_info = if !peer.next_hop_hostname.is_empty() && peer.path == OverlayPath::Relay
                {
                    format!(
                        "经 {} ({} 跳)",
                        peer.next_hop_hostname,
                        peer.path_len.unwrap_or(2)
                    )
                } else if !peer.tunnel_proto.is_empty() {
                    format!("隧道 {}", peer.tunnel_proto)
                } else {
                    "默认隧道".into()
                };

                crate::ui::controls::section_frame()
                    .inner_margin(egui::Margin::symmetric(16, 12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.horizontal_wrapped(|ui| {
                                    let title = if peer.hostname.is_empty() {
                                        &peer.ipv4
                                    } else {
                                        &peer.hostname
                                    };
                                    ui.label(RichText::new(title).size(theme::BODY).strong());
                                    status_pill(ui, &path_text, path_color);
                                    if !peer.lat_label.is_empty() && peer.lat_label != "-" {
                                        status_pill(ui, &peer.lat_label, BLUE);
                                    }
                                    if !peer.loss_rate.is_empty()
                                        && peer.loss_rate != "0.0%"
                                        && peer.loss_rate != "-"
                                    {
                                        status_pill(
                                            ui,
                                            &format!("丢包 {}", peer.loss_rate),
                                            AMBER,
                                        );
                                    }
                                });
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    for seg in [
                                        format!("虚拟 IP {}", peer.ipv4),
                                        format!("Peer ID {}", peer.id),
                                        hop_info,
                                        format!("NAT {}", peer.nat_type),
                                        format!("收 {} / 发 {}", peer.rx_bytes, peer.tx_bytes),
                                    ] {
                                        ui.label(
                                            RichText::new(seg).size(theme::SMALL).color(MUTED),
                                        );
                                    }
                                });
                            });

                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                let bind_label = if is_bound { "已绑定" } else { "绑定 UU 设备" };
                                if ui
                                    .add_enabled(
                                        !is_bound && snap.node.is_some(),
                                        crate::ui::controls::secondary(bind_label),
                                    )
                                    .clicked()
                                {
                                    self.center_ui.easytier.bind_dialog = Some(BindDialogState {
                                        peer: peer.clone(),
                                        device_id: String::new(),
                                        device_label: peer.hostname.clone(),
                                    });
                                }
                                if ui
                                    .add_enabled(
                                        !any_preflight && snap.node.is_some(),
                                        crate::ui::controls::secondary(if preflight_running {
                                            "校验中…"
                                        } else {
                                            "路由预检"
                                        }),
                                    )
                                    .clicked()
                                    && let Some(node) = snap.node.clone()
                                {
                                    let ephemeral = ApprovedPairing {
                                        device_id: "preflight-preview".into(),
                                        provider: "easytier".into(),
                                        local_id: node.peer_id,
                                        local_ip: node.ipv4,
                                        remote_id: peer.id.clone(),
                                        remote_ip: peer.ipv4.clone(),
                                        device_label: String::new(),
                                        peer_hostname: peer.hostname.clone(),
                                    };
                                    self.center_ui.easytier.run_preflight(
                                        peer_key.clone(),
                                        ephemeral,
                                        ctx,
                                    );
                                }
                                if ui.add(crate::ui::controls::quiet_button("复制 IP")).clicked() {
                                    ui.ctx().copy_text(peer.ipv4.clone());
                                    self.center_ui.easytier.feedback = Some((
                                        FeedbackTone::Info,
                                        format!("已复制 {} 的虚拟 IP", peer.hostname),
                                    ));
                                }
                            });
                        });

                        if let Some(res) = preflight_res {
                            ui.add_space(6.0);
                            banner(ui, &res.message, if res.ok { BLUE } else { AMBER }, false);
                        }
                    });
                ui.add_space(8.0);
            }
        }

        // Approved pairings section
        ui.add_space(10.0);
        let pairings = self.center_ui.easytier.pairings.clone();
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("已批准的 Overlay 配对记录")
                    .size(theme::SECTION)
                    .color(BLUE)
                    .strong(),
            );
            status_pill(ui, &format!("共 {} 条", pairings.len()), MUTED);
        });
        ui.add_space(8.0);

        if pairings.is_empty() {
            crate::ui::controls::section_frame()
                .inner_margin(egui::Margin::symmetric(16, 14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(
                            "尚未建立人工确认的 UU ↔ EasyTier 叠加网配对。不会按主机名自动猜测配对；请从上方在线节点点击「绑定 UU 设备」显式确认。",
                        )
                        .size(theme::SMALL)
                        .color(MUTED),
                    );
                });
        } else {
            let any_preflight = self.center_ui.easytier.pending_preflight.is_some();
            for pairing in pairings {
                let drift = easytier::evaluate_pairing_drift(snap, &pairing);
                let (chip_color, chip_text, can_reconfirm_peer) = match &drift {
                    PairingDrift::Ready {
                        overlay_path,
                        lat_label,
                    } => (
                        if overlay_path == "p2p" { GREEN } else { AMBER },
                        format!("身份匹配 · {overlay_path} · {lat_label}"),
                        None,
                    ),
                    PairingDrift::Drifted(reason) => {
                        let ip_matches: Vec<&PeerEntry> = snap
                            .peers
                            .iter()
                            .filter(|p| p.ipv4 == pairing.remote_ip)
                            .collect();
                        let candidate = if ip_matches.len() == 1 && snap.node.is_some() {
                            Some(ip_matches[0].clone())
                        } else {
                            None
                        };
                        (RED, format!("已漂移 · {reason}"), candidate)
                    }
                };
                let title = if pairing.device_label.is_empty() {
                    format!("UU 设备 {}", pairing.device_id)
                } else {
                    format!("{} ({})", pairing.device_label, pairing.device_id)
                };
                let subtitle = format!(
                    "本机 {} ({}) → 对端 {} ({} · id={})",
                    pairing.local_ip,
                    pairing.local_id,
                    pairing.remote_ip,
                    if pairing.peer_hostname.is_empty() {
                        "未命名"
                    } else {
                        &pairing.peer_hostname
                    },
                    pairing.remote_id
                );
                let key = format!("pair:{}", pairing.device_id);
                let preflight_res = self.center_ui.easytier.preflight_results.get(&key).cloned();
                let preflight_running = self
                    .center_ui
                    .easytier
                    .pending_preflight
                    .as_ref()
                    .is_some_and(|(k, _)| k == &key);

                crate::ui::controls::section_frame()
                    .inner_margin(egui::Margin::symmetric(16, 12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(RichText::new(&title).size(theme::BODY).strong());
                                    status_pill(ui, &chip_text, chip_color);
                                });
                                ui.add_space(3.0);
                                ui.label(RichText::new(&subtitle).size(theme::SMALL).color(MUTED));
                            });
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add(crate::ui::controls::danger("移除"))
                                    .clicked()
                                {
                                    self.center_ui.easytier.delete_pairing(&pairing.device_id);
                                }
                                if ui
                                    .add(crate::ui::controls::secondary("复制探针 JSON"))
                                    .clicked()
                                {
                                    match pairing.to_probe_json() {
                                        Ok(json) => {
                                            ui.ctx().copy_text(json);
                                            self.center_ui.easytier.feedback = Some((
                                                FeedbackTone::Info,
                                                "已复制 overlay_pairing_probe 兼容 JSON".into(),
                                            ));
                                        }
                                        Err(err) => {
                                            self.center_ui.easytier.feedback =
                                                Some((FeedbackTone::Warning, err.to_string()));
                                        }
                                    }
                                }
                                if ui
                                    .add_enabled(
                                        !any_preflight,
                                        crate::ui::controls::secondary(if preflight_running {
                                            "校验中…"
                                        } else {
                                            "预检路由"
                                        }),
                                    )
                                    .clicked()
                                {
                                    self.center_ui.easytier.run_preflight(
                                        key.clone(),
                                        pairing.clone(),
                                        ctx,
                                    );
                                }
                                if let Some(live_peer) = can_reconfirm_peer
                                    && ui.add(primary("重新确认当前 ID")).clicked()
                                    && let Some(node) = snap.node.clone()
                                {
                                    let mut updated = pairing.clone();
                                    updated.local_id = node.peer_id;
                                    updated.local_ip = node.ipv4;
                                    updated.remote_id = live_peer.id;
                                    updated.peer_hostname = live_peer.hostname;
                                    self.center_ui.easytier.save_pairing(updated);
                                }
                            });
                        });
                        if let Some(res) = preflight_res {
                            ui.add_space(6.0);
                            banner(ui, &res.message, if res.ok { BLUE } else { AMBER }, false);
                        }
                    });
                ui.add_space(8.0);
            }
        }
    }

    fn draw_easytier_relays_tab(
        &mut self,
        ui: &mut egui::Ui,
        snap: &EasyTierSnapshot,
        ctx: &egui::Context,
    ) {
        let busy = self.center_ui.easytier.loading() || self.center_ui.easytier.mutating();

        // Card 1: Connectors
        crate::ui::controls::section_frame()
            .inner_margin(egui::Margin::symmetric(18, 14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new("中继与对等连接器（Connectors）")
                        .size(theme::SECTION)
                        .color(BLUE)
                        .strong(),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let input_w = (ui.available_width() - 120.0).max(180.0);
                    ui.add_enabled(
                        !busy,
                        singleline_input(&mut self.center_ui.easytier.connector_input)
                            .desired_width(input_w)
                            .hint_text("例如 tcp://198.51.100.1:11010 或 quic://..."),
                    );
                    if ui
                        .add_enabled(!busy, primary("添加连接器"))
                        .clicked()
                    {
                        let url = std::mem::take(&mut self.center_ui.easytier.connector_input);
                        self.center_ui.easytier.mutate_connector(true, url, ctx);
                    }
                });
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(6.0);

                if snap.connectors.is_empty() {
                    ui.label(
                        RichText::new("当前实例没有配置任何连接器")
                            .size(theme::SMALL)
                            .color(MUTED),
                    );
                } else {
                    for conn in &snap.connectors {
                        let c = match conn.status {
                            ConnectorStatus::Connected => GREEN,
                            ConnectorStatus::Connecting => AMBER,
                            ConnectorStatus::Disconnected => RED,
                            ConnectorStatus::Unknown => MUTED,
                        };
                        ui.horizontal(|ui| {
                            status_pill(ui, conn.status.label(), c);
                            ui.add(egui::Label::new(RichText::new(&conn.url).monospace()).truncate());
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add_enabled(!busy, crate::ui::controls::danger("移除"))
                                    .clicked()
                                {
                                    self.center_ui.easytier.mutate_connector(
                                        false,
                                        conn.url.clone(),
                                        ctx,
                                    );
                                }
                                if ui.add(crate::ui::controls::quiet_button("复制")).clicked() {
                                    ui.ctx().copy_text(conn.url.clone());
                                    self.center_ui.easytier.feedback =
                                        Some((FeedbackTone::Info, "已复制连接器地址".into()));
                                }
                            });
                        });
                        ui.add_space(4.0);
                    }
                }
            });

        ui.add_space(12.0);

        // Card 2: Port Forwarding
        crate::ui::controls::section_frame()
            .inner_margin(egui::Margin::symmetric(18, 14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new("EasyTier 端口转发")
                        .size(theme::SECTION)
                        .color(BLUE)
                        .strong(),
                );
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    ui.add_enabled_ui(!busy, |ui| {
                        if crate::ui::controls::filter_chip(
                            ui,
                            self.center_ui.easytier.pf_proto == "tcp",
                            "TCP",
                        )
                        .clicked()
                        {
                            self.center_ui.easytier.pf_proto = "tcp";
                        }
                        if crate::ui::controls::filter_chip(
                            ui,
                            self.center_ui.easytier.pf_proto == "udp",
                            "UDP",
                        )
                        .clicked()
                        {
                            self.center_ui.easytier.pf_proto = "udp";
                        }
                    });
                    ui.add_enabled(
                        !busy,
                        singleline_input(&mut self.center_ui.easytier.pf_bind_input)
                            .desired_width(180.0)
                            .hint_text("本地监听 127.0.0.1:8080"),
                    );
                    ui.add_enabled(
                        !busy,
                        singleline_input(&mut self.center_ui.easytier.pf_dst_input)
                            .desired_width(190.0)
                            .hint_text("目标 10.144.144.254:22"),
                    );
                    if ui
                        .add_enabled(!busy, crate::ui::controls::secondary("添加转发"))
                        .clicked()
                    {
                        let proto = self.center_ui.easytier.pf_proto.to_owned();
                        let bind = std::mem::take(&mut self.center_ui.easytier.pf_bind_input);
                        let dst = std::mem::take(&mut self.center_ui.easytier.pf_dst_input);
                        self.center_ui
                            .easytier
                            .mutate_port_forward(true, proto, bind, dst, ctx);
                    }
                });
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(6.0);

                if snap.port_forwards.is_empty() {
                    ui.label(
                        RichText::new("当前未配置 EasyTier 内置端口转发规则")
                            .size(theme::SMALL)
                            .color(MUTED),
                    );
                } else {
                    for rule in &snap.port_forwards {
                        ui.horizontal(|ui| {
                            status_pill(ui, &rule.proto.to_ascii_uppercase(), BLUE);
                            ui.label(
                                RichText::new(format!("{}  ->  {}", rule.bind_addr, rule.dst_addr))
                                    .monospace(),
                            );
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add_enabled(!busy, crate::ui::controls::danger("移除"))
                                    .clicked()
                                {
                                    self.center_ui.easytier.mutate_port_forward(
                                        false,
                                        rule.proto.clone(),
                                        rule.bind_addr.clone(),
                                        rule.dst_addr.clone(),
                                        ctx,
                                    );
                                }
                            });
                        });
                        ui.add_space(4.0);
                    }
                }
            });

        // Card 3: Mesh Route Table
        if !snap.routes.is_empty() {
            ui.add_space(12.0);
            crate::ui::controls::section_frame()
                .inner_margin(egui::Margin::symmetric(18, 14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("Mesh 路由表")
                            .size(theme::SECTION)
                            .color(BLUE)
                            .strong(),
                    );
                    ui.add_space(8.0);
                    for r in &snap.routes {
                        let is_local = r.next_hop_hostname.eq_ignore_ascii_case("local");
                        let detail = if is_local {
                            format!("本机虚拟网段 {} · 版本 {}", r.ipv4, r.version)
                        } else {
                            format!(
                                "{} · 下一跳 {} ({} 跳 / {} ms) · 延迟优先 {} ({} ms)",
                                r.ipv4,
                                r.next_hop_hostname,
                                r.path_len,
                                r.path_latency,
                                r.next_hop_hostname_lat_first,
                                r.path_latency_lat_first
                            )
                        };
                        if crate::ui::controls::diagnostics_row(ui, &r.hostname, &detail)
                            .on_hover_text("点击复制路由目标地址")
                            .clicked()
                        {
                            ui.ctx().copy_text(r.ipv4.clone());
                            self.center_ui.easytier.feedback =
                                Some((FeedbackTone::Info, "已复制路由目标地址".into()));
                        }
                    }
                });
        }
    }

    fn draw_easytier_managed_tab(
        &mut self,
        ui: &mut egui::Ui,
        snap: &EasyTierSnapshot,
        ctx: &egui::Context,
    ) {
        let busy = self.center_ui.easytier.loading() || self.center_ui.easytier.mutating();
        let mode = self.center_ui.easytier.config.mode;
        let show_managed = mode.shows_managed_settings();
        let st = &snap.managed_status;

        let (chip_color, chip_label) = if show_managed {
            if let Some(pid) = st.pid {
                (GREEN, format!("运行中 · PID {pid} · RPC {}", st.rpc_portal))
            } else if !st.core_installed {
                (
                    RED,
                    format!(
                        "未找到 easytier-core（{}）",
                        easytier::trusted_binary_location_hint()
                    ),
                )
            } else {
                (MUTED, format!("未启动 · 预留 RPC {}", snap.managed_rpc))
            }
        } else if snap.external_reachable {
            (GREEN, format!("本地实例在线 · {}", snap.external_rpc))
        } else {
            (MUTED, format!("本地实例未运行 · {}", snap.external_rpc))
        };

        // Card 1: RPC Portal Settings
        crate::ui::controls::section_frame()
            .inner_margin(egui::Margin::symmetric(18, 14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(if show_managed {
                            "实例来源与独立回环 RPC"
                        } else {
                            "本地已有实例 RPC"
                        })
                        .size(theme::SECTION)
                        .color(BLUE)
                        .strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        status_pill(ui, &chip_label, chip_color);
                    });
                });
                ui.add_space(4.0);
                ui.label(
                    RichText::new(if show_managed {
                        "外部本地实例与内置托管实例使用不同回环端口，互不干扰。自动模式下优先探测本地已有实例，仅在不可达时才回退内置实例。"
                    } else {
                        "当前为「仅本地已有」模式，仅通过本机回环 RPC 连接已运行的 EasyTier 守护进程，不会自动或手动拉起内置实例。"
                    })
                    .size(theme::SMALL)
                    .color(MUTED),
                );
                ui.add_space(10.0);

                if show_managed {
                    ui.columns(2, |cols| {
                        cols[0].label(
                            RichText::new("本地已有实例 RPC（优先）")
                                .size(theme::SMALL)
                                .color(MUTED),
                        );
                        cols[0].add_space(4.0);
                        cols[0].add_enabled(
                            !busy,
                            singleline_input(&mut self.center_ui.easytier.external_rpc_input)
                                .desired_width(cols[0].available_width())
                                .hint_text(DEFAULT_RPC_PORTAL),
                        );

                        cols[1].label(
                            RichText::new("内置拉起实例 RPC（独立回环）")
                                .size(theme::SMALL)
                                .color(MUTED),
                        );
                        cols[1].add_space(4.0);
                        cols[1].add_enabled(
                            !busy,
                            singleline_input(&mut self.center_ui.easytier.managed_rpc_input)
                                .desired_width(cols[1].available_width())
                                .hint_text(DEFAULT_MANAGED_RPC_PORTAL),
                        );
                    });
                } else {
                    ui.label(
                        RichText::new("本地已有实例 RPC")
                            .size(theme::SMALL)
                            .color(MUTED),
                    );
                    ui.add_space(4.0);
                    ui.add_enabled(
                        !busy,
                        singleline_input(&mut self.center_ui.easytier.external_rpc_input)
                            .desired_width(ui.available_width().min(360.0))
                            .hint_text(DEFAULT_RPC_PORTAL),
                    );
                    ui.add_space(10.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(!busy, primary("保存 RPC 并刷新"))
                            .clicked()
                        {
                            let cfg = self.center_ui.easytier.collect_config();
                            if self.center_ui.easytier.persist_config(cfg) {
                                self.center_ui.easytier.feedback = Some((
                                    FeedbackTone::Info,
                                    "已保存本地 EasyTier RPC 配置".into(),
                                ));
                                self.center_ui.easytier.refresh(ctx);
                            }
                        }
                        if st.running
                            && ui
                                .add_enabled(!busy, crate::ui::controls::danger("停止残留内置实例"))
                                .clicked()
                        {
                            self.center_ui.easytier.stop_managed(ctx);
                        }
                    });
                }
            });

        // Card 2: Managed Launch Parameters (hidden in ExternalOnly mode)
        if show_managed {
            ui.add_space(12.0);
            crate::ui::controls::section_frame()
                .inner_margin(egui::Margin::symmetric(18, 14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("内置 easytier-core 启动参数")
                            .size(theme::SECTION)
                            .color(BLUE)
                            .strong(),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "可二选一：填写已有 TOML 配置文件路径（优先），或直接填写网络名称/密钥与对等节点。网络密钥仅通过 ET_NETWORK_SECRET 环境变量注入，不出现在命令行参数中。",
                        )
                        .size(theme::SMALL)
                        .color(MUTED),
                    );
                    ui.add_space(10.0);

                    ui.label(
                        RichText::new("TOML 配置文件路径（可选，填写后忽略下方表单）")
                            .size(theme::SMALL)
                            .color(MUTED),
                    );
                    ui.add_space(4.0);
                    ui.add_enabled(
                        !busy,
                        singleline_input(&mut self.center_ui.easytier.managed_config_file_input)
                            .desired_width(ui.available_width())
                            .hint_text(if cfg!(windows) {
                                r"例如 C:\ProgramData\EasyTier\client.toml"
                            } else {
                                "例如 /etc/easytier/client.toml"
                            }),
                    );
                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(8.0);

                    ui.columns(2, |cols| {
                        cols[0].label(
                            RichText::new("网络名称 (--network-name)")
                                .size(theme::SMALL)
                                .color(MUTED),
                        );
                        cols[0].add_space(4.0);
                        cols[0].add_enabled(
                            !busy,
                            singleline_input(
                                &mut self.center_ui.easytier.managed_network_name_input,
                            )
                            .desired_width(cols[0].available_width())
                            .hint_text("例如 my-overlay-mesh"),
                        );

                        cols[1].label(
                            RichText::new("网络密钥 (ET_NETWORK_SECRET)")
                                .size(theme::SMALL)
                                .color(MUTED),
                        );
                        cols[1].add_space(4.0);
                        cols[1].horizontal(|ui| {
                            let w = (ui.available_width() - theme::CONTROL_HEIGHT - 6.0).max(120.0);
                            ui.add_enabled(
                                !busy,
                                singleline_input(
                                    &mut self.center_ui.easytier.managed_network_secret_input,
                                )
                                .password(!self.center_ui.easytier.show_secret)
                                .desired_width(w)
                                .hint_text("输入网络密钥（可选）"),
                            );
                            crate::ui::controls::visibility_button(
                                ui,
                                &mut self.center_ui.easytier.show_secret,
                            );
                        });
                    });
                    ui.add_space(8.0);

                    ui.label(
                        RichText::new("初始对等 / 中继节点 URI（逗号或空格分隔）")
                            .size(theme::SMALL)
                            .color(MUTED),
                    );
                    ui.add_space(4.0);
                    ui.add_enabled(
                        !busy,
                        singleline_input(&mut self.center_ui.easytier.managed_peers_input)
                            .desired_width(ui.available_width())
                            .hint_text("例如 tcp://198.51.100.1:11010, quic://198.51.100.2:11012"),
                    );
                    ui.add_space(8.0);

                    let no_tun = self.center_ui.easytier.config.managed.no_tun;
                    ui.columns(3, |cols| {
                        cols[0].label(
                            RichText::new("静态虚拟 IPv4（留空走 DHCP）")
                                .size(theme::SMALL)
                                .color(MUTED),
                        );
                        cols[0].add_space(4.0);
                        cols[0].add_enabled(
                            !busy && !no_tun,
                            singleline_input(&mut self.center_ui.easytier.managed_ipv4_input)
                                .desired_width(cols[0].available_width())
                                .hint_text("例如 10.144.144.208/24"),
                        );

                        cols[1].label(
                            RichText::new("节点主机名（可选）")
                                .size(theme::SMALL)
                                .color(MUTED),
                        );
                        cols[1].add_space(4.0);
                        cols[1].add_enabled(
                            !busy,
                            singleline_input(&mut self.center_ui.easytier.managed_hostname_input)
                                .desired_width(cols[1].available_width())
                                .hint_text("默认跟随系统主机名"),
                        );

                        cols[2].label(
                            RichText::new("TUN 网卡名（可选）")
                                .size(theme::SMALL)
                                .color(MUTED),
                        );
                        cols[2].add_space(4.0);
                        cols[2].add_enabled(
                            !busy && !no_tun,
                            singleline_input(&mut self.center_ui.easytier.managed_dev_name_input)
                                .desired_width(cols[2].available_width())
                                .hint_text("例如 etuuyc0"),
                        );
                    });

                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(4.0);

                    form_row(
                        ui,
                        "自动分配虚拟 IP（--dhcp）",
                        "未指定静态 IPv4 且未开启无 TUN 模式时，由 EasyTier 自动分配虚拟地址",
                        |ui| {
                            ui.add_enabled_ui(!busy && !no_tun, |ui| {
                                crate::ui::controls::switch(
                                    ui,
                                    &mut self.center_ui.easytier.config.managed.dhcp,
                                );
                            });
                        },
                    );
                    form_row(
                        ui,
                        "无 TUN 模式（--no-tun，免管理员权限）",
                        "无需创建系统虚拟网卡即可拉起，可配合端口转发访问叠加网节点",
                        |ui| {
                            ui.add_enabled_ui(!busy, |ui| {
                                crate::ui::controls::switch(
                                    ui,
                                    &mut self.center_ui.easytier.config.managed.no_tun,
                                );
                            });
                        },
                    );
                    form_row_content(
                        ui,
                        "仅主动出站，不监听本地端口（--no-listener）",
                        "避免在宿主机开放额外监听端口，仅连接上方配置的 Peer / 中继节点",
                        |ui| {
                            ui.add_enabled_ui(!busy, |ui| {
                                crate::ui::controls::switch(
                                    ui,
                                    &mut self.center_ui.easytier.config.managed.no_listener,
                                );
                            });
                        },
                    );

                    if !st.running
                        && snap.external_reachable
                        && mode != EasyTierSourceMode::ManagedOnly
                    {
                        ui.add_space(10.0);
                        banner(
                            ui,
                            &format!(
                                "检测到本地已有 EasyTier 正在运行（{}），已优先使用本地实例，无需重复拉起内置实例；如需强制改用内置实例，请先在顶部手动切换为「内置拉起」。",
                                snap.external_rpc
                            ),
                            BLUE,
                            false,
                        );
                    }

                    ui.add_space(12.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(!busy, crate::ui::controls::secondary("仅保存配置"))
                            .clicked()
                        {
                            let cfg = self.center_ui.easytier.collect_config();
                            if self.center_ui.easytier.persist_config(cfg) {
                                self.center_ui.easytier.feedback = Some((
                                    FeedbackTone::Info,
                                    "已保存 EasyTier 托管实例配置".into(),
                                ));
                                self.center_ui.easytier.refresh(ctx);
                            }
                        }
                        if snap.show_managed_tab_launch_button() {
                            let label = if self.center_ui.easytier.pending_start.is_some() {
                                "启动中…"
                            } else if st.running {
                                "按当前配置重启并切至内置"
                            } else {
                                "保存并启动内置实例"
                            };
                            if ui
                                .add_enabled(!busy && st.core_installed, primary(label))
                                .clicked()
                            {
                                self.center_ui.easytier.start_managed(true, ctx);
                            }
                        }
                        if st.running
                            && ui
                                .add_enabled(!busy, crate::ui::controls::danger("停止内置实例"))
                                .clicked()
                        {
                            self.center_ui.easytier.stop_managed(ctx);
                        }
                    });
                });
        }

        // Card 3: Last error & sanitized logs
        if (show_managed || st.running)
            && let Some(err) = &st.last_error
        {
            ui.add_space(10.0);
            banner(ui, err, AMBER, false);
        }
        if (show_managed || st.running) && !st.recent_logs.is_empty() {
            ui.add_space(10.0);
            crate::ui::controls::section_frame()
                .inner_margin(egui::Margin::symmetric(16, 12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("内置实例最近日志（密钥已脱敏）")
                            .size(theme::BODY)
                            .strong(),
                    );
                    ui.add_space(6.0);
                    for line in &st.recent_logs {
                        ui.label(
                            RichText::new(line)
                                .monospace()
                                .size(theme::SMALL)
                                .color(MUTED),
                        );
                    }
                });
        }
    }

    fn draw_easytier_node_tab(&mut self, ui: &mut egui::Ui, snap: &EasyTierSnapshot) {
        let mut rows: Vec<(&'static str, String)> = Vec::new();
        if let Some(node) = &snap.node {
            rows.push(("主机名", node.hostname.clone()));
            rows.push(("虚拟地址", node.ipv4_cidr.clone()));
            rows.push(("运行期 Peer ID（重启会变化）", node.peer_id.clone()));
            if !node.network_name.is_empty() {
                rows.push(("叠加网络名（密钥已脱敏忽略）", node.network_name.clone()));
            }
            if !node.instance_name.is_empty() {
                rows.push(("实例名称", node.instance_name.clone()));
            }
            if !node.inst_id.is_empty() {
                rows.push(("实例 UUID", node.inst_id.clone()));
            }
            rows.push((
                "NAT 类型（UDP / TCP）",
                format!("{} / {}", node.udp_nat_type, node.tcp_nat_type),
            ));
            rows.push(("EasyTier 版本", node.version.clone()));
            if !node.listeners.is_empty() {
                rows.push(("本地监听器", node.listeners.join(", ")));
            }
            if !node.proxy_cidrs.is_empty() {
                rows.push(("代理子网 (Proxy CIDRs)", node.proxy_cidrs.join(", ")));
            }
        }
        if let Some(iface) = &snap.interface {
            rows.push((
                "内核活跃 TUN 网卡",
                format!(
                    "{} · ifindex {} · MTU {}",
                    iface.ifname,
                    iface.ifindex,
                    iface
                        .mtu
                        .map(|m| m.to_string())
                        .unwrap_or_else(|| "-".into())
                ),
            ));
        }

        if !rows.is_empty() {
            crate::ui::controls::section_frame()
                .inner_margin(egui::Margin::symmetric(18, 14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("本机 EasyTier 实例详情")
                            .size(theme::SECTION)
                            .color(BLUE)
                            .strong(),
                    );
                    ui.add_space(6.0);
                    for (k, v) in rows {
                        if crate::ui::controls::diagnostics_row(ui, k, &v)
                            .on_hover_text("点击复制")
                            .clicked()
                        {
                            ui.ctx().copy_text(v);
                            self.center_ui.easytier.feedback =
                                Some((FeedbackTone::Info, format!("已复制{k}")));
                        }
                    }
                });
            ui.add_space(12.0);
        }

        crate::ui::controls::section_frame()
            .inner_margin(egui::Margin::symmetric(18, 14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new("安全隔离边界说明")
                        .size(theme::SECTION)
                        .color(BLUE)
                        .strong(),
                );
                ui.add_space(6.0);
                for line in [
                    format!(
                        "• 仅调用受信任系统目录（{}）下的 EasyTier 可执行文件，不信任 PATH 或临时二进制。",
                        easytier::trusted_binary_location_hint()
                    ),
                    "• RPC Portal 仅限本机回环地址；解析节点配置时强制忽略 network_secret，绝不落盘或显示网络密钥。".to_owned(),
                    "• 预检校验在线身份、虚拟地址与下层 P2P/中继状态，不干扰任何 UU 官方信令与连接。".to_owned(),
                ] {
                    ui.label(RichText::new(line).size(theme::SMALL).color(MUTED));
                }
            });
    }

    pub(super) fn easytier_dialogs(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.center_ui.easytier.bind_dialog.take() else {
            return;
        };
        let known_devices = self.known_uu_devices();
        let pairings = self.center_ui.easytier.pairings.clone();
        let local_node = self.center_ui.easytier.snapshot.node.clone();
        let local_desc = local_node
            .as_ref()
            .map(|n| format!("{} (id={})", n.ipv4, n.peer_id))
            .unwrap_or_else(|| "未知本机节点".into());

        let mut commit = false;
        let mut cancel = false;
        let response = egui::Modal::new(egui::Id::new("easytier-bind-peer-dialog"))
            .frame(dialog_frame())
            .show(ctx, |ui| {
                ui.set_width(480.0_f32.min(ctx.content_rect().width() - 60.0));
                cancel = crate::ui::controls::dialog_header(
                    ui,
                    "人工确认绑定 UU 设备与 EasyTier 节点",
                    crate::ui::controls::DialogIcon::Info,
                    true,
                );
                ui.add(
                    egui::Label::new(
                        RichText::new(format!(
                            "本机 {local_desc} → 对端 {} ({} · id={})。EasyTier Peer ID 重启后可能变化，仅用于显式本地预检，不替代端到端认证。",
                            dialog.peer.hostname, dialog.peer.ipv4, dialog.peer.id
                        ))
                        .size(theme::SMALL)
                        .color(MUTED),
                    )
                    .wrap(),
                );
                ui.add_space(10.0);

                if !known_devices.is_empty() {
                    ui.label(
                        RichText::new("快速选择账号下已有 UU 设备：")
                            .size(theme::SMALL)
                            .color(MUTED),
                    );
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        for (dev_id, dev_name) in known_devices.iter().take(12) {
                            let already_bound = pairings.iter().any(|p| p.device_id == *dev_id);
                            let selected = !already_bound && dialog.device_id.trim() == dev_id;
                            let label = if already_bound {
                                format!("{dev_name} (已绑定)")
                            } else {
                                dev_name.clone()
                            };
                            ui.add_enabled_ui(!already_bound, |ui| {
                                if crate::ui::controls::filter_chip(ui, selected, &label).clicked()
                                {
                                    dialog.device_id = dev_id.clone();
                                    dialog.device_label = dev_name.clone();
                                }
                            });
                        }
                    });
                    ui.add_space(10.0);
                }

                ui.label(RichText::new("目标 UU 设备 ID").size(theme::SMALL).color(MUTED));
                ui.add_space(4.0);
                ui.add(
                    singleline_input(&mut dialog.device_id)
                        .desired_width(ui.available_width())
                        .hint_text("输入或从上方选择目标 UU 设备 ID"),
                );
                ui.add_space(8.0);

                ui.label(
                    RichText::new("设备备注名称（可选）")
                        .size(theme::SMALL)
                        .color(MUTED),
                );
                ui.add_space(4.0);
                ui.add(
                    singleline_input(&mut dialog.device_label)
                        .desired_width(ui.available_width())
                        .hint_text("便于辨认的展示名称"),
                );

                let can_save = !dialog.device_id.trim().is_empty() && local_node.is_some();
                let (accept, dismiss) = crate::ui::controls::dialog_actions(
                    ui,
                    Some(
                        crate::ui::controls::DialogAction::new("确认保存配对")
                            .enabled(can_save)
                            .disabled_hint((!can_save).then_some("请填写目标 UU 设备 ID")),
                    ),
                    Some("取消"),
                );
                commit = accept;
                cancel |= dismiss;
            });

        if commit {
            if let Some(local) = local_node {
                self.center_ui.easytier.save_pairing(ApprovedPairing {
                    device_id: dialog.device_id.trim().to_owned(),
                    provider: "easytier".into(),
                    local_id: local.peer_id,
                    local_ip: local.ipv4,
                    remote_id: dialog.peer.id,
                    remote_ip: dialog.peer.ipv4,
                    device_label: dialog.device_label.trim().to_owned(),
                    peer_hostname: dialog.peer.hostname,
                });
            } else {
                self.center_ui.easytier.feedback = Some((
                    FeedbackTone::Warning,
                    "缺少本机 EasyTier 节点信息，请先刷新".into(),
                ));
            }
        } else if !cancel && !response.should_close() {
            self.center_ui.easytier.bind_dialog = Some(dialog);
        }
    }
}
