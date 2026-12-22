//! Built-in Material Design 3 EasyTier Remote control panel.
//!
//! Provides local loopback RPC inspection, peer topology & latency overview,
//! zero-packet kernel route preflight, operator-confirmed UU-to-overlay pairing
//! management, dynamic connector management, and EasyTier port-forwarding rules.
//! Official UU signaling, tokens, and session paths remain completely separate.

use super::*;
use crate::diagnostics::easytier::{
    self, ActiveSource, ApprovedPairing, ConnectorStatus, DEFAULT_MANAGED_RPC_PORTAL,
    DEFAULT_RPC_PORTAL, EasyTierConfig, EasyTierSnapshot, EasyTierSourceMode, EasyTierState,
    ManagedLaunchConfig, OverlayPath, PairingDrift, PeerEntry, PreflightOutcome,
};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FeedbackTone {
    Info,
    Warning,
    Danger,
}

impl FeedbackTone {
    fn to_notice_kind(self) -> NoticeKind {
        match self {
            Self::Info => NoticeKind::Info,
            Self::Warning => NoticeKind::Warning,
            Self::Danger => NoticeKind::Danger,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum EasyTierTab {
    #[default]
    Peers,
    Relays,
    Managed,
    Node,
}

impl EasyTierTab {
    fn key(self) -> &'static str {
        match self {
            Self::Peers => "peers",
            Self::Relays => "relays",
            Self::Managed => "managed",
            Self::Node => "node",
        }
    }

    fn from_key(key: &str) -> Self {
        match key {
            "relays" => Self::Relays,
            "managed" => Self::Managed,
            "node" => Self::Node,
            _ => Self::Peers,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum PeerFilter {
    #[default]
    All,
    Direct,
    Relay,
}

pub(super) struct EasyTierPanelState {
    pub(super) tab: EasyTierTab,
    pub(super) peer_filter: PeerFilter,
    pub(super) loading: bool,
    pub(super) mutating: bool,
    pub(super) preflight_busy: Option<String>,
    pub(super) auto_loaded: bool,
    pub(super) config: EasyTierConfig,
    pub(super) snapshot: EasyTierSnapshot,
    pub(super) pairings: Vec<ApprovedPairing>,
    pub(super) preflight_results: HashMap<String, PreflightOutcome>,
    pub(super) feedback: Option<(FeedbackTone, String)>,
    pub(super) pf_proto: &'static str,

    // Persistent input entities: RPC & runtime mutations
    pub(super) external_rpc_input: Entity<InputState>,
    pub(super) managed_rpc_input: Entity<InputState>,
    pub(super) connector_input: Entity<InputState>,
    pub(super) pf_bind_input: Entity<InputState>,
    pub(super) pf_dst_input: Entity<InputState>,

    // Persistent input entities: built-in managed `easytier-core` launch settings
    pub(super) managed_config_file_input: Entity<InputState>,
    pub(super) managed_network_name_input: Entity<InputState>,
    pub(super) managed_network_secret_input: Entity<InputState>,
    pub(super) managed_peers_input: Entity<InputState>,
    pub(super) managed_ipv4_input: Entity<InputState>,
    pub(super) managed_hostname_input: Entity<InputState>,
    pub(super) managed_dev_name_input: Entity<InputState>,

    // Explicit operator-confirmed pairing dialog state
    pub(super) bind_dialog: Option<PeerEntry>,
    pub(super) bind_device_id_input: Entity<InputState>,
    pub(super) bind_device_label_input: Entity<InputState>,
}

impl EasyTierPanelState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<ControlCenter>) -> Self {
        let config = easytier::load_config();
        let ext_default = if config.external_rpc.trim().is_empty() {
            DEFAULT_RPC_PORTAL.to_owned()
        } else {
            config.external_rpc.clone()
        };
        let mgd_default = if config.managed_rpc.trim().is_empty() {
            DEFAULT_MANAGED_RPC_PORTAL.to_owned()
        } else {
            config.managed_rpc.clone()
        };
        let peers_joined = config.managed.peers.join(", ");

        let external_rpc_input =
            cx.new(|cx| InputState::new(window, cx).default_value(ext_default.clone()));
        let managed_rpc_input =
            cx.new(|cx| InputState::new(window, cx).default_value(mgd_default.clone()));
        let connector_input = cx.new(|cx| InputState::new(window, cx));
        let pf_bind_input = cx.new(|cx| InputState::new(window, cx));
        let pf_dst_input = cx.new(|cx| InputState::new(window, cx));

        let managed_config_file_input = cx.new(|cx| {
            InputState::new(window, cx).default_value(config.managed.config_file.clone())
        });
        let managed_network_name_input = cx.new(|cx| {
            InputState::new(window, cx).default_value(config.managed.network_name.clone())
        });
        let managed_network_secret_input = cx.new(|cx| {
            InputState::new(window, cx).default_value(config.managed.network_secret.clone())
        });
        let managed_peers_input =
            cx.new(|cx| InputState::new(window, cx).default_value(peers_joined));
        let managed_ipv4_input =
            cx.new(|cx| InputState::new(window, cx).default_value(config.managed.ipv4.clone()));
        let managed_hostname_input =
            cx.new(|cx| InputState::new(window, cx).default_value(config.managed.hostname.clone()));
        let managed_dev_name_input =
            cx.new(|cx| InputState::new(window, cx).default_value(config.managed.dev_name.clone()));

        let bind_device_id_input = cx.new(|cx| InputState::new(window, cx));
        let bind_device_label_input = cx.new(|cx| InputState::new(window, cx));

        let managed_status = easytier::current_managed_status(&config);
        Self {
            tab: EasyTierTab::Peers,
            peer_filter: PeerFilter::All,
            loading: false,
            mutating: false,
            preflight_busy: None,
            auto_loaded: false,
            snapshot: EasyTierSnapshot {
                mode: config.mode,
                external_rpc: ext_default.clone(),
                managed_rpc: mgd_default,
                managed_status,
                rpc_portal: ext_default,
                ..Default::default()
            },
            config,
            pairings: easytier::load_pairings(),
            preflight_results: HashMap::new(),
            feedback: None,
            pf_proto: "tcp",
            external_rpc_input,
            managed_rpc_input,
            connector_input,
            pf_bind_input,
            pf_dst_input,
            managed_config_file_input,
            managed_network_name_input,
            managed_network_secret_input,
            managed_peers_input,
            managed_ipv4_input,
            managed_hostname_input,
            managed_dev_name_input,
            bind_dialog: None,
            bind_device_id_input,
            bind_device_label_input,
        }
    }
}

impl ControlCenter {
    fn collect_easytier_config(&self, cx: &Context<Self>) -> EasyTierConfig {
        let et = &self.easytier;
        let ext_raw = et.external_rpc_input.read(cx).value().trim().to_owned();
        let mgd_raw = et.managed_rpc_input.read(cx).value().trim().to_owned();
        let peers_raw = et.managed_peers_input.read(cx).value().to_string();
        let peers: Vec<String> = peers_raw
            .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect();

        EasyTierConfig {
            mode: et.config.mode,
            external_rpc: if ext_raw.is_empty() {
                DEFAULT_RPC_PORTAL.to_owned()
            } else {
                ext_raw
            },
            managed_rpc: if mgd_raw.is_empty() {
                DEFAULT_MANAGED_RPC_PORTAL.to_owned()
            } else {
                mgd_raw
            },
            managed: ManagedLaunchConfig {
                config_file: et
                    .managed_config_file_input
                    .read(cx)
                    .value()
                    .trim()
                    .to_owned(),
                network_name: et
                    .managed_network_name_input
                    .read(cx)
                    .value()
                    .trim()
                    .to_owned(),
                network_secret: et
                    .managed_network_secret_input
                    .read(cx)
                    .value()
                    .trim()
                    .to_owned(),
                peers,
                ipv4: et.managed_ipv4_input.read(cx).value().trim().to_owned(),
                dhcp: et.config.managed.dhcp,
                no_tun: et.config.managed.no_tun,
                hostname: et.managed_hostname_input.read(cx).value().trim().to_owned(),
                dev_name: et.managed_dev_name_input.read(cx).value().trim().to_owned(),
                no_listener: et.config.managed.no_listener,
            },
        }
    }

    fn active_easytier_rpc(&self, cx: &Context<Self>) -> String {
        let snap = &self.easytier.snapshot;
        if snap.active_source != ActiveSource::None && !snap.rpc_portal.is_empty() {
            return snap.rpc_portal.clone();
        }
        let cfg = self.collect_easytier_config(cx);
        match cfg.mode {
            EasyTierSourceMode::ManagedOnly => cfg.managed_rpc,
            _ => cfg.external_rpc,
        }
    }

    fn persist_easytier_config(&mut self, cfg: EasyTierConfig, cx: &mut Context<Self>) -> bool {
        match easytier::save_config(&cfg) {
            Ok(()) => {
                self.easytier.config = cfg;
                true
            }
            Err(err) => {
                self.easytier.feedback = Some((
                    FeedbackTone::Warning,
                    format!("保存 EasyTier 配置失败：{err}"),
                ));
                cx.notify();
                false
            }
        }
    }

    fn set_easytier_mode(&mut self, mode: EasyTierSourceMode, cx: &mut Context<Self>) {
        let mut cfg = self.collect_easytier_config(cx);
        cfg.mode = mode;
        if self.persist_easytier_config(cfg, cx) {
            self.easytier.feedback = Some((
                FeedbackTone::Info,
                format!("已切换连接策略：{}", mode.label()),
            ));
            self.refresh_easytier(cx);
        }
    }

    pub(super) fn ensure_easytier_loaded(&mut self, cx: &mut Context<Self>) {
        if !self.easytier.auto_loaded {
            self.easytier.auto_loaded = true;
            self.refresh_easytier(cx);
        }
    }

    pub(super) fn refresh_easytier(&mut self, cx: &mut Context<Self>) {
        if self.easytier.loading {
            return;
        }
        let cfg = self.collect_easytier_config(cx);
        self.easytier.config = cfg.clone();
        match easytier::request_resolved_snapshot(cfg) {
            Ok(rx) => {
                self.easytier.loading = true;
                cx.notify();
                cx.spawn(async move |weak, cx| {
                    let result = rx.await;
                    let _ = weak.update(cx, |this, cx| {
                        this.easytier.loading = false;
                        match result {
                            Ok(snap) => {
                                this.easytier.snapshot = snap;
                            }
                            Err(_) => {
                                this.easytier.snapshot.state = EasyTierState::Unreachable;
                                this.easytier.snapshot.error =
                                    Some("EasyTier 状态查询线程异常中止".into());
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            Err(err) => {
                self.easytier.feedback = Some((
                    FeedbackTone::Danger,
                    format!("无法启动 EasyTier 查询：{err}"),
                ));
                cx.notify();
            }
        }
    }

    fn start_managed_easytier(&mut self, switch_to_managed: bool, cx: &mut Context<Self>) {
        if self.easytier.mutating || self.easytier.loading {
            return;
        }
        let mut cfg = self.collect_easytier_config(cx);
        if switch_to_managed {
            cfg.mode = EasyTierSourceMode::ManagedOnly;
        }
        if !self.persist_easytier_config(cfg.clone(), cx) {
            return;
        }
        match easytier::request_start_managed(cfg) {
            Ok(rx) => {
                self.easytier.mutating = true;
                cx.notify();
                cx.spawn(async move |weak, cx| {
                    let res = rx.await;
                    let _ = weak.update(cx, |this, cx| {
                        this.easytier.mutating = false;
                        match res {
                            Ok(Ok(snap)) => {
                                let pid = snap
                                    .managed_status
                                    .pid
                                    .map(|p| format!(" (PID {p})"))
                                    .unwrap_or_default();
                                this.easytier.snapshot = snap;
                                this.easytier.feedback = Some((
                                    FeedbackTone::Info,
                                    format!("内置 EasyTier 实例已启动{pid}"),
                                ));
                            }
                            Ok(Err(err)) => {
                                this.easytier.snapshot.managed_status =
                                    easytier::current_managed_status(&this.easytier.config);
                                this.easytier.feedback = Some((
                                    FeedbackTone::Warning,
                                    format!("启动内置实例失败：{err}"),
                                ));
                            }
                            Err(_) => {
                                this.easytier.feedback = Some((
                                    FeedbackTone::Danger,
                                    "内置实例启动线程异常中止".into(),
                                ));
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            Err(err) => {
                self.easytier.feedback = Some((
                    FeedbackTone::Danger,
                    format!("无法发起内置实例启动：{err}"),
                ));
                cx.notify();
            }
        }
    }

    fn stop_managed_easytier(&mut self, cx: &mut Context<Self>) {
        if self.easytier.mutating {
            return;
        }
        let cfg = self.collect_easytier_config(cx);
        match easytier::request_stop_managed(cfg) {
            Ok(rx) => {
                self.easytier.mutating = true;
                cx.notify();
                cx.spawn(async move |weak, cx| {
                    let res = rx.await;
                    let _ = weak.update(cx, |this, cx| {
                        this.easytier.mutating = false;
                        if let Ok(snap) = res {
                            this.easytier.snapshot = snap;
                        }
                        this.easytier.feedback =
                            Some((FeedbackTone::Info, "已停止内置 EasyTier 实例".into()));
                        cx.notify();
                    });
                })
                .detach();
            }
            Err(err) => {
                self.easytier.feedback = Some((
                    FeedbackTone::Danger,
                    format!("无法停止内置实例：{err}"),
                ));
                cx.notify();
            }
        }
    }

    fn run_easytier_preflight(
        &mut self,
        result_key: String,
        pairing: ApprovedPairing,
        cx: &mut Context<Self>,
    ) {
        if self.easytier.preflight_busy.is_some() {
            return;
        }
        let rpc = self.active_easytier_rpc(cx);
        match easytier::request_route_preflight(rpc, pairing) {
            Ok(rx) => {
                self.easytier.preflight_busy = Some(result_key.clone());
                cx.notify();
                cx.spawn(async move |weak, cx| {
                    let outcome = rx.await;
                    let _ = weak.update(cx, |this, cx| {
                        this.easytier.preflight_busy = None;
                        match outcome {
                            Ok(res) => {
                                let tone = if res.ok {
                                    FeedbackTone::Info
                                } else {
                                    FeedbackTone::Warning
                                };
                                this.easytier.feedback = Some((tone, res.message.clone()));
                                this.easytier.preflight_results.insert(result_key, res);
                            }
                            Err(_) => {
                                this.easytier.feedback = Some((
                                    FeedbackTone::Danger,
                                    "路由预检任务异常中止".into(),
                                ));
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            Err(err) => {
                self.easytier.feedback = Some((
                    FeedbackTone::Danger,
                    format!("无法启动路由预检：{err}"),
                ));
                cx.notify();
            }
        }
    }

    fn mutate_easytier_connector(&mut self, add: bool, url: String, cx: &mut Context<Self>) {
        if self.easytier.mutating {
            return;
        }
        let rpc = self.active_easytier_rpc(cx);
        match easytier::request_connector_mutation(rpc, add, url) {
            Ok(rx) => {
                self.easytier.mutating = true;
                cx.notify();
                cx.spawn(async move |weak, cx| {
                    let res = rx.await;
                    let _ = weak.update(cx, |this, cx| {
                        this.easytier.mutating = false;
                        match res {
                            Ok(Ok(msg)) => {
                                this.easytier.feedback = Some((FeedbackTone::Info, msg));
                                this.refresh_easytier(cx);
                            }
                            Ok(Err(err)) => {
                                this.easytier.feedback = Some((
                                    FeedbackTone::Warning,
                                    format!("连接器操作失败：{err}"),
                                ));
                            }
                            Err(_) => {
                                this.easytier.feedback = Some((
                                    FeedbackTone::Danger,
                                    "连接器操作线程异常中止".into(),
                                ));
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            Err(err) => {
                self.easytier.feedback = Some((
                    FeedbackTone::Danger,
                    format!("无法发起连接器操作：{err}"),
                ));
                cx.notify();
            }
        }
    }

    fn mutate_easytier_port_forward(
        &mut self,
        add: bool,
        proto: String,
        bind_addr: String,
        dst_addr: String,
        cx: &mut Context<Self>,
    ) {
        if self.easytier.mutating {
            return;
        }
        let rpc = self.active_easytier_rpc(cx);
        match easytier::request_port_forward_mutation(rpc, add, proto, bind_addr, dst_addr) {
            Ok(rx) => {
                self.easytier.mutating = true;
                cx.notify();
                cx.spawn(async move |weak, cx| {
                    let res = rx.await;
                    let _ = weak.update(cx, |this, cx| {
                        this.easytier.mutating = false;
                        match res {
                            Ok(Ok(msg)) => {
                                this.easytier.feedback = Some((FeedbackTone::Info, msg));
                                this.refresh_easytier(cx);
                            }
                            Ok(Err(err)) => {
                                this.easytier.feedback = Some((
                                    FeedbackTone::Warning,
                                    format!("端口转发操作失败：{err}"),
                                ));
                            }
                            Err(_) => {
                                this.easytier.feedback = Some((
                                    FeedbackTone::Danger,
                                    "端口转发操作线程异常中止".into(),
                                ));
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            Err(err) => {
                self.easytier.feedback = Some((
                    FeedbackTone::Danger,
                    format!("无法发起端口转发操作：{err}"),
                ));
                cx.notify();
            }
        }
    }

    fn save_easytier_pairing(&mut self, item: ApprovedPairing, cx: &mut Context<Self>) {
        let current = self.easytier.pairings.clone();
        match easytier::upsert_pairing(current, item.clone()) {
            Ok(next) => {
                self.easytier.pairings = next;
                self.easytier.feedback = Some((
                    FeedbackTone::Info,
                    format!(
                        "已保存人工确认配对：{} <-> {} ({})",
                        item.device_id, item.peer_hostname, item.remote_ip
                    ),
                ));
            }
            Err(err) => {
                self.easytier.feedback =
                    Some((FeedbackTone::Warning, format!("保存配对失败：{err}")));
            }
        }
        cx.notify();
    }

    fn delete_easytier_pairing(&mut self, device_id: &str, cx: &mut Context<Self>) {
        let current = self.easytier.pairings.clone();
        match easytier::remove_pairing(current, device_id) {
            Ok(next) => {
                self.easytier.pairings = next;
                self.easytier.preflight_results.remove(device_id);
                self.easytier.feedback = Some((
                    FeedbackTone::Info,
                    format!("已移除设备 {device_id} 的叠加网配对记录"),
                ));
            }
            Err(err) => {
                self.easytier.feedback =
                    Some((FeedbackTone::Warning, format!("移除配对失败：{err}")));
            }
        }
        cx.notify();
    }

    fn metric_tile(
        id: &'static str,
        icon: &'static str,
        tint: Tint,
        label: &'static str,
        primary: impl Into<SharedString>,
        secondary: impl Into<SharedString>,
        badge: Option<(StatusKind, String)>,
    ) -> impl IntoElement {
        m3_card(
            id,
            CardVariant::Elevated,
            RADIUS_LARGE,
            div()
                .p(px(16.0))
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
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .size(px(30.0))
                                        .rounded(RADIUS_SMALL)
                                        .bg(color(ColorRole::SURFACE_CONTAINER_HIGH))
                                        .child(sym(icon).size(px(17.0)).color(match tint {
                                            Tint::Blue => color(ColorRole::PRIMARY),
                                            Tint::Teal | Tint::Green => color(ColorRole::TERTIARY),
                                            Tint::Orange | Tint::Amber => {
                                                color(ColorRole::SECONDARY)
                                            }
                                            _ => color(ColorRole::PRIMARY),
                                        })),
                                )
                                .child(
                                    div()
                                        .text_size(TEXT_AUX)
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                        .child(label),
                                ),
                        )
                        .when_some(badge, |el, (kind, text)| {
                            el.child(status_chip(kind).child(text))
                        }),
                )
                .child(
                    div()
                        .text_size(TEXT_TITLE)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color(ColorRole::ON_SURFACE))
                        .truncate()
                        .child(primary.into()),
                )
                .child(
                    div()
                        .text_size(TEXT_AUX)
                        .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                        .truncate()
                        .child(secondary.into()),
                ),
        )
    }

    pub(super) fn render_easytier_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let et = &self.easytier;
        let snap = &et.snapshot;
        let state_kind = match snap.state {
            EasyTierState::Ready => StatusKind::Success,
            EasyTierState::Inactive | EasyTierState::Idle => StatusKind::Neutral,
            EasyTierState::Unavailable | EasyTierState::Unreachable => StatusKind::Danger,
        };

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
                format!("配置网卡 {} · 等待网卡 UP", node.dev_name)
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

        let conn_ok = snap.connected_connectors();
        let conn_total = snap.connectors.len();
        let relays_primary = format!("{conn_ok} / {conn_total} 连接器在线");
        let relays_sub = format!(
            "{} 条已批准配对 · {} 条端口转发",
            et.pairings.len(),
            snap.port_forwards.len()
        );

        let active_source_kind = match snap.active_source {
            ActiveSource::External => StatusKind::Success,
            ActiveSource::Managed => StatusKind::Tonal,
            ActiveSource::None => StatusKind::Neutral,
        };
        let managed_running = snap.managed_status.running;
        let busy = et.loading || et.mutating;

        let tab_body: AnyElement = match et.tab {
            EasyTierTab::Peers => self.render_easytier_peers_tab(cx).into_any_element(),
            EasyTierTab::Relays => self.render_easytier_relays_tab(cx).into_any_element(),
            EasyTierTab::Managed => self.render_easytier_managed_tab(cx).into_any_element(),
            EasyTierTab::Node => self.render_easytier_node_tab(cx).into_any_element(),
        };

        div()
            .flex()
            .flex_col()
            .gap(px(18.0))
            .w_full()
            // Page Header + Quick Refresh & Managed Control
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(14.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(page_heading("easytier-heading", "EasyTier Remote"))
                                    .child(status_chip(state_kind).child(snap.state.label()))
                                    .child(
                                        status_chip(active_source_kind)
                                            .child(snap.active_source.label()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(TEXT_BODY)
                                    .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                    .child(
                                        "默认优先连接本地已有 EasyTier，不可用时回退内置拉起，支持随时手动切换",
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.0))
                            .when(managed_running, |el| {
                                el.child(
                                    material_button("et-hdr-stop-managed", ButtonVariant::Outlined)
                                        .tone(ButtonTone::Danger)
                                        .button_size(ButtonSize::Medium)
                                        .icon(sym("stop"))
                                        .disabled(busy)
                                        .child("停止内置实例")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.stop_managed_easytier(cx);
                                        })),
                                )
                            })
                            .when(
                                et.config.mode.shows_managed_settings()
                                    && snap.show_header_launch_button(),
                                |el| {
                                el.child(
                                    material_button(
                                        "et-hdr-start-managed",
                                        ButtonVariant::Outlined,
                                    )
                                    .button_size(ButtonSize::Medium)
                                    .icon(sym("play_arrow"))
                                    .disabled(busy || !snap.managed_status.core_installed)
                                    .child("拉起内置实例")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let cfg = this.collect_easytier_config(cx);
                                        if !cfg.managed.is_configured() {
                                            this.easytier.tab = EasyTierTab::Managed;
                                            this.easytier.feedback = Some((
                                                FeedbackTone::Info,
                                                "请先在「内置实例」页签填写网络名称或 TOML 配置文件路径"
                                                    .into(),
                                            ));
                                            cx.notify();
                                        } else {
                                            this.start_managed_easytier(false, cx);
                                        }
                                    })),
                                )
                            })
                            .child(
                                material_button("et-refresh-btn", ButtonVariant::Tonal)
                                    .button_size(ButtonSize::Medium)
                                    .icon(sym("refresh"))
                                    .disabled(et.loading)
                                    .loading(et.loading, "查询中…")
                                    .child("刷新状态")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_easytier(cx);
                                    })),
                            ),
                    ),
            )
            // Source Priority & Manual Switcher Card
            .child(m3_card(
                "et-source-switcher-card",
                CardVariant::Outlined,
                RADIUS_LARGE,
                div()
                    .p(px(14.0))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(TEXT_AUX)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                    .child("连接来源策略"),
                            )
                            .child(
                                FilterChip::new(
                                    "et-mode-auto",
                                    EasyTierSourceMode::Auto.label(),
                                )
                                .selected(et.config.mode == EasyTierSourceMode::Auto)
                                .disabled(busy)
                                .on_toggle(cx.listener(|this, _, _, cx| {
                                    this.set_easytier_mode(EasyTierSourceMode::Auto, cx);
                                })),
                            )
                            .child(
                                FilterChip::new(
                                    "et-mode-external",
                                    EasyTierSourceMode::ExternalOnly.label(),
                                )
                                .selected(et.config.mode == EasyTierSourceMode::ExternalOnly)
                                .disabled(busy)
                                .on_toggle(cx.listener(|this, _, _, cx| {
                                    this.set_easytier_mode(EasyTierSourceMode::ExternalOnly, cx);
                                })),
                            )
                            .child(
                                FilterChip::new(
                                    "et-mode-managed",
                                    EasyTierSourceMode::ManagedOnly.label(),
                                )
                                .selected(et.config.mode == EasyTierSourceMode::ManagedOnly)
                                .disabled(busy)
                                .on_toggle(cx.listener(|this, _, _, cx| {
                                    this.set_easytier_mode(EasyTierSourceMode::ManagedOnly, cx);
                                })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                status_chip(if snap.external_reachable {
                                    StatusKind::Success
                                } else {
                                    StatusKind::Neutral
                                })
                                .child(format!(
                                    "本地 {} · {}",
                                    snap.external_rpc,
                                    if snap.external_reachable {
                                        "在线"
                                    } else {
                                        "未运行"
                                    }
                                )),
                            )
                            .when(snap.show_managed_status_chip(et.config.mode), |el| {
                                el.child(
                                    status_chip(if managed_running {
                                        StatusKind::Tonal
                                    } else {
                                        StatusKind::Neutral
                                    })
                                    .child(if let Some(pid) = snap.managed_status.pid {
                                        format!(
                                            "内置 {} · PID {pid}",
                                            snap.managed_status.rpc_portal
                                        )
                                    } else {
                                        format!("内置 {} · 未启动", snap.managed_rpc)
                                    }),
                                )
                            }),
                    ),
            ))
            // Fallback / Error / Feedback banners
            .when_some(snap.fallback_note.clone(), |el, note| {
                el.child(notice_banner("et-fallback-note", NoticeKind::Info, note))
            })
            .when_some(snap.error.clone(), |el, err| {
                el.child(notice_banner("et-snap-err", NoticeKind::Warning, err))
            })
            .when_some(
                et.feedback
                    .as_ref()
                    .map(|(tone, msg)| (tone.to_notice_kind(), msg.clone())),
                |el, (kind, msg)| {
                    el.child(
                        notice_banner("et-feedback-banner", kind, msg).child(
                            material_button("et-feedback-dismiss", ButtonVariant::Text)
                                .button_size(ButtonSize::ExtraSmall)
                                .child("关闭")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.easytier.feedback = None;
                                    cx.notify();
                                })),
                        ),
                    )
                },
            )
            // 4 Summary Metric Tiles
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(12.0))
                    .w_full()
                    .child(div().flex_1().min_w(px(220.0)).child(Self::metric_tile(
                        "et-tile-ip",
                        "router",
                        Tint::Blue,
                        "虚拟网卡与地址",
                        local_ip_primary,
                        local_iface_sub,
                        snap.interface
                            .as_ref()
                            .map(|_| (StatusKind::Success, "UP".into())),
                    )))
                    .child(div().flex_1().min_w(px(220.0)).child(Self::metric_tile(
                        "et-tile-net",
                        "hub",
                        Tint::Teal,
                        "叠加网络与 NAT",
                        network_primary,
                        network_sub,
                        None,
                    )))
                    .child(div().flex_1().min_w(px(220.0)).child(Self::metric_tile(
                        "et-tile-peers",
                        "lan",
                        Tint::Green,
                        "节点连通拓扑",
                        peers_primary,
                        peers_sub,
                        (direct > 0).then(|| (StatusKind::Tonal, format!("{direct} 直连"))),
                    )))
                    .child(div().flex_1().min_w(px(220.0)).child(Self::metric_tile(
                        "et-tile-relays",
                        "dns",
                        Tint::Orange,
                        "中继与配对",
                        relays_primary,
                        relays_sub,
                        None,
                    ))),
            )
            // MaterialTabs
            .child(
                MaterialTabs::new("et-main-tabs", "EasyTier 面板分组")
                    .items([
                        TabItem::new("peers", "节点与配对").icon(sym("lan")),
                        TabItem::new("relays", "中继与转发").icon(sym("alt_route")),
                        if et.config.mode.shows_managed_settings() {
                            TabItem::new("managed", "内置实例").icon(sym("rocket_launch"))
                        } else {
                            TabItem::new("managed", "连接配置").icon(sym("tune"))
                        },
                        TabItem::new("node", "本机与安全").icon(sym("verified_user")),
                    ])
                    .selected(et.tab.key())
                    .on_change(cx.listener(|this, value: &SharedString, _, cx| {
                        this.easytier.tab = EasyTierTab::from_key(value.as_ref());
                        cx.notify();
                    })),
            )
            .child(tab_body)
    }

    fn render_easytier_peers_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let et = &self.easytier;
        let snap = &et.snapshot;
        let filtered_peers: Vec<&PeerEntry> = snap
            .peers
            .iter()
            .filter(|p| match et.peer_filter {
                PeerFilter::All => true,
                PeerFilter::Direct => p.path == OverlayPath::Direct,
                PeerFilter::Relay => p.path == OverlayPath::Relay,
            })
            .collect();

        let mut peers_list = div().flex().flex_col().gap(px(10.0)).w_full();
        if filtered_peers.is_empty() {
            peers_list = peers_list.child(m3_card(
                "et-peers-empty",
                CardVariant::Outlined,
                RADIUS_LARGE,
                div()
                    .p(px(24.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(TEXT_READER)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(color(ColorRole::ON_SURFACE))
                            .child(if snap.state == EasyTierState::Ready {
                                "当前筛选条件下无匹配节点"
                            } else {
                                "暂无在线 EasyTier 节点"
                            }),
                    )
                    .child(
                        div()
                            .text_size(TEXT_AUX)
                            .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                            .child("确认本机 easytier-core 已启动且本地 RPC Portal 可达后点击「刷新状态」"),
                    ),
            ));
        } else {
            for (idx, peer) in filtered_peers.into_iter().enumerate() {
                peers_list = peers_list.child(self.render_peer_card(peer, idx, cx));
            }
        }

        div()
            .flex()
            .flex_col()
            .gap(px(18.0))
            .w_full()
            // Section 1: Online Peers
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(section_title("et-peers-title", "叠加网在线节点"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                FilterChip::new(
                                    "et-filter-all",
                                    format!("全部 ({})", snap.peers.len()),
                                )
                                .selected(et.peer_filter == PeerFilter::All)
                                .on_toggle(cx.listener(|this, _, _, cx| {
                                    this.easytier.peer_filter = PeerFilter::All;
                                    cx.notify();
                                })),
                            )
                            .child(
                                FilterChip::new(
                                    "et-filter-direct",
                                    format!("P2P 直连 ({})", snap.direct_count()),
                                )
                                .selected(et.peer_filter == PeerFilter::Direct)
                                .on_toggle(cx.listener(|this, _, _, cx| {
                                    this.easytier.peer_filter = PeerFilter::Direct;
                                    cx.notify();
                                })),
                            )
                            .child(
                                FilterChip::new(
                                    "et-filter-relay",
                                    format!("中继 ({})", snap.relay_count()),
                                )
                                .selected(et.peer_filter == PeerFilter::Relay)
                                .on_toggle(cx.listener(|this, _, _, cx| {
                                    this.easytier.peer_filter = PeerFilter::Relay;
                                    cx.notify();
                                })),
                            ),
                    ),
            )
            .child(peers_list)
            // Section 2: Operator-Approved Overlay Pairings
            .child(self.render_approved_pairings_section(cx))
    }

    fn render_peer_card(
        &self,
        peer: &PeerEntry,
        idx: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let path_kind = match peer.path {
            OverlayPath::Direct => StatusKind::Success,
            OverlayPath::Relay => StatusKind::Warning,
            OverlayPath::Unknown => StatusKind::Neutral,
        };
        let path_text = if peer.path == OverlayPath::Direct {
            format!("P2P 直连 · {}", peer.cost)
        } else {
            format!("{} · {}", peer.path.label(), peer.cost)
        };
        let peer_key = format!("peer:{}", peer.ipv4);
        let preflight_res = self.easytier.preflight_results.get(&peer_key).cloned();
        let preflight_running =
            self.easytier.preflight_busy.as_deref() == Some(peer_key.as_str());
        let any_preflight = self.easytier.preflight_busy.is_some();
        let is_bound = self
            .easytier
            .pairings
            .iter()
            .any(|p| p.remote_ip == peer.ipv4 || (!peer.id.is_empty() && p.remote_id == peer.id));

        let hop_info = if !peer.next_hop_hostname.is_empty() && peer.path == OverlayPath::Relay {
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

        let meta_segments = [
            format!("虚拟 IP {}", peer.ipv4),
            format!("Peer ID {}", peer.id),
            hop_info,
            format!("NAT {}", peer.nat_type),
            format!("收 {} / 发 {}", peer.rx_bytes, peer.tx_bytes),
        ];

        let ip_for_copy = peer.ipv4.clone();
        let host_for_copy = peer.hostname.clone();
        let peer_for_bind = peer.clone();
        let peer_for_probe = peer.clone();
        let local_node = self.easytier.snapshot.node.clone();

        m3_card(
            ("et-peer-card", idx),
            CardVariant::Elevated,
            RADIUS_LARGE,
            div()
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                                .flex_1()
                                .min_w(px(260.0))
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .text_size(TEXT_READER)
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(color(ColorRole::ON_SURFACE))
                                                .child(if peer.hostname.is_empty() {
                                                    peer.ipv4.clone()
                                                } else {
                                                    peer.hostname.clone()
                                                }),
                                        )
                                        .child(status_chip(path_kind).child(path_text))
                                        .when(!peer.lat_label.is_empty() && peer.lat_label != "-", |el| {
                                            el.child(
                                                status_chip(StatusKind::Tonal)
                                                    .child(peer.lat_label.clone()),
                                            )
                                        })
                                        .when(
                                            !peer.loss_rate.is_empty()
                                                && peer.loss_rate != "0.0%"
                                                && peer.loss_rate != "-",
                                            |el| {
                                                el.child(status_chip(StatusKind::Warning).child(
                                                    format!("丢包 {}", peer.loss_rate),
                                                ))
                                            },
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap_x(px(10.0))
                                        .gap_y(px(2.0))
                                        .text_size(TEXT_AUX)
                                        .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                        .children(meta_segments.into_iter().map(|seg| {
                                            div().whitespace_nowrap().child(seg)
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_shrink_0()
                                .flex_wrap()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    material_button(("et-copy-ip", idx), ButtonVariant::Text)
                                        .button_size(ButtonSize::ExtraSmall)
                                        .icon(sym("content_copy"))
                                        .child("复制 IP")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.copy_with_toast(
                                                ip_for_copy.clone(),
                                                format!("已复制 {} 的虚拟 IP", host_for_copy),
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    material_button(
                                        ("et-preflight-peer", idx),
                                        ButtonVariant::Outlined,
                                    )
                                    .button_size(ButtonSize::ExtraSmall)
                                    .icon(sym("route"))
                                    .disabled(any_preflight || local_node.is_none())
                                    .loading(preflight_running, "校验中…")
                                    .child("路由预检")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let Some(node) = this.easytier.snapshot.node.clone() else {
                                            return;
                                        };
                                        let ephemeral = ApprovedPairing {
                                            device_id: "preflight-preview".into(),
                                            provider: "easytier".into(),
                                            local_id: node.peer_id,
                                            local_ip: node.ipv4,
                                            remote_id: peer_for_probe.id.clone(),
                                            remote_ip: peer_for_probe.ipv4.clone(),
                                            device_label: String::new(),
                                            peer_hostname: peer_for_probe.hostname.clone(),
                                        };
                                        this.run_easytier_preflight(
                                            format!("peer:{}", peer_for_probe.ipv4),
                                            ephemeral,
                                            cx,
                                        );
                                    })),
                                )
                                .child(
                                    material_button(("et-bind-peer", idx), ButtonVariant::Tonal)
                                        .button_size(ButtonSize::ExtraSmall)
                                        .icon(sym(if is_bound {
                                            "check_circle"
                                        } else {
                                            "link"
                                        }))
                                        .disabled(is_bound || local_node.is_none())
                                        .child(if is_bound {
                                            "已绑定"
                                        } else {
                                            "绑定 UU 设备"
                                        })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.easytier.bind_device_id_input.update(
                                                cx,
                                                |input, cx| input.set_value("", window, cx),
                                            );
                                            this.easytier.bind_device_label_input.update(
                                                cx,
                                                |input, cx| {
                                                    input.set_value(
                                                        peer_for_bind.hostname.clone(),
                                                        window,
                                                        cx,
                                                    );
                                                },
                                            );
                                            this.easytier.bind_dialog = Some(peer_for_bind.clone());
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
                .when_some(preflight_res, |el, res| {
                    el.child(notice_banner(
                        ("et-peer-preflight-res", idx),
                        if res.ok {
                            NoticeKind::Info
                        } else {
                            NoticeKind::Warning
                        },
                        res.message,
                    ))
                }),
        )
    }

    fn render_approved_pairings_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let et = &self.easytier;
        let snap = &et.snapshot;
        let any_preflight = et.preflight_busy.is_some();

        let mut list = div().flex().flex_col().gap(px(10.0)).w_full();
        if et.pairings.is_empty() {
            list = list.child(m3_card(
                "et-pairings-empty",
                CardVariant::Outlined,
                RADIUS_LARGE,
                div()
                    .p(px(18.0))
                    .text_size(TEXT_AUX)
                    .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                    .child(
                        "尚未建立人工确认的 UU ↔ EasyTier 叠加网配对。不会按主机名自动猜测配对；请从上方在线节点点击「绑定 UU 设备」显式确认。",
                    ),
            ));
        } else {
            for (idx, pairing) in et.pairings.iter().enumerate() {
                let drift = easytier::evaluate_pairing_drift(snap, pairing);
                let (chip_kind, chip_text, can_reconfirm_peer) = match &drift {
                    PairingDrift::Ready {
                        overlay_path,
                        lat_label,
                    } => (
                        if overlay_path == "p2p" {
                            StatusKind::Success
                        } else {
                            StatusKind::Warning
                        },
                        format!("身份匹配 · {overlay_path} · {lat_label}"),
                        None,
                    ),
                    PairingDrift::Drifted(reason) => {
                        // Offer explicit operator re-confirmation if the same remote_ip is uniquely online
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
                        (StatusKind::Danger, format!("已漂移 · {reason}"), candidate)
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
                let preflight_res = et.preflight_results.get(&key).cloned();
                let preflight_running = et.preflight_busy.as_deref() == Some(key.as_str());

                let p_probe = pairing.clone();
                let p_json = pairing.clone();
                let p_del_id = pairing.device_id.clone();
                let p_reconfirm_base = pairing.clone();

                list = list.child(m3_card(
                    ("et-pairing-card", idx),
                    CardVariant::Outlined,
                    RADIUS_LARGE,
                    div()
                        .p(px(16.0))
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.0))
                                        .flex_1()
                                        .min_w(px(260.0))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .items_center()
                                                .gap(px(8.0))
                                                .child(
                                                    div()
                                                        .text_size(TEXT_READER)
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .child(title),
                                                )
                                                .child(status_chip(chip_kind).child(chip_text)),
                                        )
                                        .child(
                                            div()
                                                .text_size(TEXT_AUX)
                                                .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                                .child(subtitle),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(6.0))
                                        .when_some(can_reconfirm_peer, |el, live_peer| {
                                            el.child(
                                                material_button(
                                                    ("et-reconfirm-pair", idx),
                                                    ButtonVariant::Filled,
                                                )
                                                .button_size(ButtonSize::ExtraSmall)
                                                .icon(sym("verified"))
                                                .child("重新确认当前 ID")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let Some(node) =
                                                        this.easytier.snapshot.node.clone()
                                                    else {
                                                        return;
                                                    };
                                                    let mut updated = p_reconfirm_base.clone();
                                                    updated.local_id = node.peer_id;
                                                    updated.local_ip = node.ipv4;
                                                    updated.remote_id = live_peer.id.clone();
                                                    updated.peer_hostname =
                                                        live_peer.hostname.clone();
                                                    this.save_easytier_pairing(updated, cx);
                                                })),
                                            )
                                        })
                                        .child(
                                            material_button(
                                                ("et-preflight-pair", idx),
                                                ButtonVariant::Tonal,
                                            )
                                            .button_size(ButtonSize::ExtraSmall)
                                            .icon(sym("route"))
                                            .disabled(any_preflight)
                                            .loading(preflight_running, "校验中…")
                                            .child("预检路由")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.run_easytier_preflight(
                                                    format!("pair:{}", p_probe.device_id),
                                                    p_probe.clone(),
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            material_button(
                                                ("et-copy-probe-json", idx),
                                                ButtonVariant::Outlined,
                                            )
                                            .button_size(ButtonSize::ExtraSmall)
                                            .icon(sym("data_object"))
                                            .child("复制探针 JSON")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                match p_json.to_probe_json() {
                                                    Ok(json) => this.copy_with_toast(
                                                        json,
                                                        "已复制 overlay_pairing_probe 兼容 JSON",
                                                        cx,
                                                    ),
                                                    Err(err) => {
                                                        this.easytier.feedback = Some((
                                                            FeedbackTone::Warning,
                                                            err.to_string(),
                                                        ));
                                                        cx.notify();
                                                    }
                                                }
                                            })),
                                        )
                                        .child(
                                            material_button(
                                                ("et-del-pair", idx),
                                                ButtonVariant::Text,
                                            )
                                            .tone(ButtonTone::Danger)
                                            .button_size(ButtonSize::ExtraSmall)
                                            .icon(sym("delete"))
                                            .child("移除")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.delete_easytier_pairing(&p_del_id, cx);
                                            })),
                                        ),
                                ),
                        )
                        .when_some(preflight_res, |el, res| {
                            el.child(notice_banner(
                                ("et-pair-preflight-res", idx),
                                if res.ok {
                                    NoticeKind::Info
                                } else {
                                    NoticeKind::Warning
                                },
                                res.message,
                            ))
                        }),
                ));
            }
        }

        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .w_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(section_title(
                        "et-pairings-title",
                        "已批准的 Overlay 配对记录",
                    ))
                    .child(
                        status_chip(StatusKind::Neutral)
                            .child(format!("共 {} 条", et.pairings.len())),
                    ),
            )
            .child(list)
    }

    fn render_easytier_relays_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let et = &self.easytier;
        let snap = &et.snapshot;
        let busy = et.mutating || et.loading;

        let mut connector_rows = div().flex().flex_col().gap(px(8.0)).w_full();
        if snap.connectors.is_empty() {
            connector_rows = connector_rows.child(
                div()
                    .text_size(TEXT_AUX)
                    .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                    .child("当前实例没有配置任何连接器"),
            );
        } else {
            for (idx, conn) in snap.connectors.iter().enumerate() {
                let kind = match conn.status {
                    ConnectorStatus::Connected => StatusKind::Success,
                    ConnectorStatus::Connecting => StatusKind::Warning,
                    ConnectorStatus::Disconnected => StatusKind::Danger,
                    ConnectorStatus::Unknown => StatusKind::Neutral,
                };
                let url_copy = conn.url.clone();
                let url_remove = conn.url.clone();
                connector_rows = connector_rows.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .px(px(14.0))
                        .py(px(10.0))
                        .rounded(RADIUS_MEDIUM)
                        .bg(color(ColorRole::SURFACE_CONTAINER))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .flex_1()
                                .min_w(px(220.0))
                                .child(status_chip(kind).child(conn.status.label()))
                                .child(
                                    div()
                                        .text_size(TEXT_BODY)
                                        .text_color(color(ColorRole::ON_SURFACE))
                                        .truncate()
                                        .child(conn.url.clone()),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    material_button(("et-conn-copy", idx), ButtonVariant::Text)
                                        .button_size(ButtonSize::ExtraSmall)
                                        .icon(sym("content_copy"))
                                        .child("复制")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.copy_with_toast(
                                                url_copy.clone(),
                                                "已复制连接器地址",
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    material_button(("et-conn-del", idx), ButtonVariant::Text)
                                        .tone(ButtonTone::Danger)
                                        .button_size(ButtonSize::ExtraSmall)
                                        .icon(sym("delete"))
                                        .disabled(busy)
                                        .child("移除")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.mutate_easytier_connector(
                                                false,
                                                url_remove.clone(),
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                );
            }
        }

        let mut pf_rows = div().flex().flex_col().gap(px(8.0)).w_full();
        if snap.port_forwards.is_empty() {
            pf_rows = pf_rows.child(
                div()
                    .text_size(TEXT_AUX)
                    .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                    .child("当前未配置 EasyTier 内置端口转发规则"),
            );
        } else {
            for (idx, rule) in snap.port_forwards.iter().enumerate() {
                let p = rule.proto.clone();
                let b = rule.bind_addr.clone();
                let d = rule.dst_addr.clone();
                pf_rows = pf_rows.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .px(px(14.0))
                        .py(px(10.0))
                        .rounded(RADIUS_MEDIUM)
                        .bg(color(ColorRole::SURFACE_CONTAINER))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    status_chip(StatusKind::Tonal)
                                        .child(rule.proto.to_ascii_uppercase()),
                                )
                                .child(
                                    div()
                                        .text_size(TEXT_BODY)
                                        .child(format!("{}  →  {}", rule.bind_addr, rule.dst_addr)),
                                ),
                        )
                        .child(
                            material_button(("et-pf-del", idx), ButtonVariant::Text)
                                .tone(ButtonTone::Danger)
                                .button_size(ButtonSize::ExtraSmall)
                                .icon(sym("delete"))
                                .disabled(busy)
                                .child("移除")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.mutate_easytier_port_forward(
                                        false,
                                        p.clone(),
                                        b.clone(),
                                        d.clone(),
                                        cx,
                                    );
                                })),
                        ),
                );
            }
        }

        let route_items: Vec<ListItem> = snap
            .routes
            .iter()
            .enumerate()
            .map(|(idx, r)| {
                let is_local = r.next_hop_hostname.eq_ignore_ascii_case("local");
                let icon = if is_local {
                    "computer"
                } else if r.path_len <= 1 {
                    "bolt"
                } else {
                    "alt_route"
                };
                let tint = if is_local {
                    Tint::Blue
                } else if r.path_len <= 1 {
                    Tint::Green
                } else {
                    Tint::Amber
                };
                let supporting = if is_local {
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
                let copy_ip = r.ipv4.clone();
                ListItem::new(("et-route-row", idx), r.hostname.clone())
                    .supporting(supporting)
                    .leading(ListLeading::Tinted(sym(icon), tint, 34.0))
                    .trailing(ListTrailing::Icon(sym("content_copy")))
                    .container(ColorRole::SURFACE_CONTAINER)
                    .expressive(true)
                    .density(ListDensity::Minus3)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.copy_with_toast(copy_ip.clone(), "已复制路由目标地址", cx);
                    }))
            })
            .collect();

        div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .w_full()
            // Connectors Card
            .child(m3_card(
                "et-connectors-card",
                CardVariant::Elevated,
                RADIUS_LARGE,
                div()
                    .p(px(20.0))
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(section_title("et-conn-title", "中继与对等连接器（Connectors）"))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                div().flex_1().min_w(px(280.0)).child(
                                    TextField::new("et-conn-input", &et.connector_input)
                                        .w_full()
                                        .outlined()
                                        .label("新增连接器 URI")
                                        .placeholder("例如 tcp://198.51.100.1:11010 或 quic://...")
                                        .disabled(busy),
                                ),
                            )
                            .child(
                                material_button("et-conn-add-btn", ButtonVariant::Filled)
                                    .button_size(ButtonSize::Medium)
                                    .icon(sym("add"))
                                    .disabled(busy)
                                    .loading(et.mutating, "提交中…")
                                    .child("添加连接器")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let url =
                                            this.easytier.connector_input.read(cx).value().to_string();
                                        this.easytier.connector_input.update(cx, |i, cx| {
                                            i.set_value("", window, cx);
                                        });
                                        this.mutate_easytier_connector(true, url, cx);
                                    })),
                            ),
                    )
                    .child(MaterialDivider::new("et-conn-div"))
                    .child(connector_rows),
            ))
            // Port Forward Card
            .child(m3_card(
                "et-pf-card",
                CardVariant::Elevated,
                RADIUS_LARGE,
                div()
                    .p(px(20.0))
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(section_title("et-pf-title", "EasyTier 端口转发"))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        FilterChip::new("et-pf-tcp", "TCP")
                                            .selected(et.pf_proto == "tcp")
                                            .disabled(busy)
                                            .on_toggle(cx.listener(|this, _, _, cx| {
                                                this.easytier.pf_proto = "tcp";
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        FilterChip::new("et-pf-udp", "UDP")
                                            .selected(et.pf_proto == "udp")
                                            .disabled(busy)
                                            .on_toggle(cx.listener(|this, _, _, cx| {
                                                this.easytier.pf_proto = "udp";
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(
                                div().flex_1().min_w(px(190.0)).child(
                                    TextField::new("et-pf-bind", &et.pf_bind_input)
                                        .w_full()
                                        .outlined()
                                        .label("本地监听地址")
                                        .placeholder("127.0.0.1:8080")
                                        .disabled(busy),
                                ),
                            )
                            .child(
                                div().flex_1().min_w(px(190.0)).child(
                                    TextField::new("et-pf-dst", &et.pf_dst_input)
                                        .w_full()
                                        .outlined()
                                        .label("叠加网目标地址")
                                        .placeholder("10.144.144.254:22")
                                        .disabled(busy),
                                ),
                            )
                            .child(
                                material_button("et-pf-add-btn", ButtonVariant::Tonal)
                                    .button_size(ButtonSize::Medium)
                                    .icon(sym("add"))
                                    .disabled(busy)
                                    .child("添加转发")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let proto = this.easytier.pf_proto.to_owned();
                                        let bind =
                                            this.easytier.pf_bind_input.read(cx).value().to_string();
                                        let dst =
                                            this.easytier.pf_dst_input.read(cx).value().to_string();
                                        this.easytier.pf_bind_input.update(cx, |i, cx| {
                                            i.set_value("", window, cx);
                                        });
                                        this.easytier.pf_dst_input.update(cx, |i, cx| {
                                            i.set_value("", window, cx);
                                        });
                                        this.mutate_easytier_port_forward(
                                            true, proto, bind, dst, cx,
                                        );
                                    })),
                            ),
                    )
                    .child(MaterialDivider::new("et-pf-div"))
                    .child(pf_rows),
            ))
            // Routes Card
            .when(!route_items.is_empty(), |el| {
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .child(section_title("et-routes-title", "Mesh 路由表"))
                        .child(segmented_list(route_items)),
                )
            })
    }

    fn render_easytier_managed_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let et = &self.easytier;
        let snap = &et.snapshot;
        let st = &snap.managed_status;
        let busy = et.loading || et.mutating;
        let show_managed = et.config.mode.shows_managed_settings();

        let (status_chip_kind, status_label) = if show_managed {
            let kind = if st.running {
                StatusKind::Success
            } else if !st.core_installed {
                StatusKind::Danger
            } else {
                StatusKind::Neutral
            };
            let label = if let Some(pid) = st.pid {
                format!("运行中 · PID {pid} · RPC {}", st.rpc_portal)
            } else if !st.core_installed {
                "系统未安装 /usr/bin/easytier-core".to_owned()
            } else {
                format!("未启动 · 预留 RPC {}", snap.managed_rpc)
            };
            (kind, label)
        } else if snap.external_reachable {
            (
                StatusKind::Success,
                format!("本地实例在线 · {}", snap.external_rpc),
            )
        } else {
            (
                StatusKind::Neutral,
                format!("本地实例未运行 · {}", snap.external_rpc),
            )
        };

        div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .w_full()
            // Card 1: RPC Portal Configuration
            .child(m3_card(
                "et-mgd-rpc-card",
                CardVariant::Elevated,
                RADIUS_LARGE,
                div()
                    .p(px(20.0))
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(section_title(
                                "et-mgd-rpc-title",
                                if show_managed {
                                    "实例来源与独立回环 RPC"
                                } else {
                                    "本地已有实例 RPC"
                                },
                            ))
                            .child(status_chip(status_chip_kind).child(status_label)),
                    )
                    .child(
                        div()
                            .text_size(TEXT_AUX)
                            .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                            .child(if show_managed {
                                "外部本地实例与内置托管实例使用不同回环端口，互不干扰。自动模式下优先探测本地已有实例，仅在不可达时才回退内置实例。"
                            } else {
                                "当前为「仅本地已有」模式，仅通过本机回环 RPC 连接已运行的 EasyTier 守护进程，不会自动或手动拉起内置实例。"
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .w_full()
                            .gap(px(12.0))
                            .child(
                                div().flex_1().min_w(px(240.0)).child(
                                    TextField::new("et-ext-rpc-input", &et.external_rpc_input)
                                        .w_full()
                                        .outlined()
                                        .label(if show_managed {
                                            "本地已有实例 RPC（优先）"
                                        } else {
                                            "本地已有实例 RPC"
                                        })
                                        .placeholder(DEFAULT_RPC_PORTAL)
                                        .disabled(busy),
                                ),
                            )
                            .when(show_managed, |el| {
                                el.child(
                                    div().flex_1().min_w(px(240.0)).child(
                                        TextField::new("et-mgd-rpc-input", &et.managed_rpc_input)
                                            .w_full()
                                            .outlined()
                                            .label("内置拉起实例 RPC（独立回环）")
                                            .placeholder(DEFAULT_MANAGED_RPC_PORTAL)
                                            .disabled(busy),
                                    ),
                                )
                            }),
                    )
                    .when(!show_managed, |el| {
                        el.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(10.0))
                                .pt(px(2.0))
                                .child(
                                    material_button("et-ext-rpc-save-btn", ButtonVariant::Tonal)
                                        .button_size(ButtonSize::Medium)
                                        .icon(sym("save"))
                                        .disabled(busy)
                                        .child("保存 RPC 并刷新")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let cfg = this.collect_easytier_config(cx);
                                            if this.persist_easytier_config(cfg, cx) {
                                                this.easytier.feedback = Some((
                                                    FeedbackTone::Info,
                                                    "已保存本地 EasyTier RPC 配置".into(),
                                                ));
                                                this.refresh_easytier(cx);
                                            }
                                        })),
                                )
                                .when(st.running, |el| {
                                    el.child(
                                        material_button(
                                            "et-ext-stop-leftover-btn",
                                            ButtonVariant::Outlined,
                                        )
                                        .tone(ButtonTone::Danger)
                                        .button_size(ButtonSize::Medium)
                                        .icon(sym("stop"))
                                        .disabled(busy)
                                        .child("停止残留内置实例")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.stop_managed_easytier(cx);
                                        })),
                                    )
                                }),
                        )
                    }),
            ))
            // Card 2: Managed Launch Parameters (hidden in ExternalOnly mode)
            .when(show_managed, |el| {
                el.child(m3_card(
                "et-mgd-launch-card",
                CardVariant::Elevated,
                RADIUS_LARGE,
                div()
                    .p(px(20.0))
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(section_title("et-mgd-launch-title", "内置 easytier-core 启动参数"))
                    .child(
                        div()
                            .text_size(TEXT_AUX)
                            .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                            .child(
                                "可二选一：填写已有 TOML 配置文件路径（优先），或直接填写网络名称/密钥与对等节点。网络密钥仅通过 ET_NETWORK_SECRET 环境变量注入，不出现在命令行参数中；配置以 0600 权限保存。",
                            ),
                    )
                    .child(
                        TextField::new("et-mgd-cfg-file", &et.managed_config_file_input)
                            .w_full()
                            .outlined()
                            .label("TOML 配置文件路径（可选）")
                            .placeholder("例如 /etc/easytier/client.toml")
                            .supporting_text("填写后将优先按该文件启动，忽略下方表单项")
                            .disabled(busy),
                    )
                    .child(MaterialDivider::new("et-mgd-div-1"))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .w_full()
                            .gap(px(12.0))
                            .child(
                                div().flex_1().min_w(px(240.0)).child(
                                    TextField::new("et-mgd-net-name", &et.managed_network_name_input)
                                        .w_full()
                                        .outlined()
                                        .label("网络名称 (--network-name)")
                                        .placeholder("例如 my-overlay-mesh")
                                        .disabled(busy),
                                ),
                            )
                            .child(
                                div().flex_1().min_w(px(240.0)).child(
                                    TextField::new(
                                        "et-mgd-net-secret",
                                        &et.managed_network_secret_input,
                                    )
                                    .w_full()
                                    .outlined()
                                    .input_type(TextFieldInputType::Password)
                                    .label("网络密钥")
                                    .placeholder("输入网络密钥（可选）")
                                    .supporting_text("经 ET_NETWORK_SECRET 环境变量注入，不暴露到进程参数")
                                    .disabled(busy),
                                ),
                            ),
                    )
                    .child(
                        TextField::new("et-mgd-peers", &et.managed_peers_input)
                            .w_full()
                            .outlined()
                            .label("初始对等 / 中继节点 URI")
                            .placeholder("例如 tcp://198.51.100.1:11010, quic://198.51.100.2:11012")
                            .supporting_text("多个地址用逗号或空格分隔")
                            .disabled(busy),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .w_full()
                            .gap(px(12.0))
                            .child(
                                div().flex_1().min_w(px(200.0)).child(
                                    TextField::new("et-mgd-ipv4", &et.managed_ipv4_input)
                                        .w_full()
                                        .outlined()
                                        .label("静态虚拟 IPv4（可选）")
                                        .placeholder("例如 10.144.144.208/24")
                                        .supporting_text("留空且未开启无 TUN 时走 DHCP")
                                        .disabled(busy || et.config.managed.no_tun),
                                ),
                            )
                            .child(
                                div().flex_1().min_w(px(180.0)).child(
                                    TextField::new("et-mgd-hostname", &et.managed_hostname_input)
                                        .w_full()
                                        .outlined()
                                        .label("节点主机名（可选）")
                                        .placeholder("默认跟随系统主机名")
                                        .disabled(busy),
                                ),
                            )
                            .child(
                                div().flex_1().min_w(px(180.0)).child(
                                    TextField::new("et-mgd-dev", &et.managed_dev_name_input)
                                        .w_full()
                                        .outlined()
                                        .label("TUN 网卡名（可选）")
                                        .placeholder("例如 etuuyc0")
                                        .disabled(busy || et.config.managed.no_tun),
                                ),
                            ),
                    )
                    .child(MaterialDivider::new("et-mgd-div-2"))
                    .child(Self::easytier_switch_row(
                        "et-sw-dhcp",
                        "自动分配虚拟 IP（--dhcp）",
                        "未指定静态 IPv4 且未开启无 TUN 模式时，由 EasyTier 自动分配虚拟地址",
                        et.config.managed.dhcp,
                        busy || et.config.managed.no_tun,
                        cx.listener(|this, on: &bool, _, cx| {
                            this.easytier.config.managed.dhcp = *on;
                            cx.notify();
                        }),
                    ))
                    .child(Self::easytier_switch_row(
                        "et-sw-notun",
                        "无 TUN 模式（--no-tun，免 root / CAP_NET_ADMIN）",
                        "普通用户权限下无需创建系统虚拟网卡即可拉起，可配合端口转发访问叠加网节点",
                        et.config.managed.no_tun,
                        busy,
                        cx.listener(|this, on: &bool, _, cx| {
                            this.easytier.config.managed.no_tun = *on;
                            cx.notify();
                        }),
                    ))
                    .child(Self::easytier_switch_row(
                        "et-sw-nolistener",
                        "仅主动出站，不监听本地端口（--no-listener）",
                        "避免在宿主机开放额外监听端口，仅连接上方配置的 Peer / 中继节点",
                        et.config.managed.no_listener,
                        busy,
                        cx.listener(|this, on: &bool, _, cx| {
                            this.easytier.config.managed.no_listener = *on;
                            cx.notify();
                        }),
                    ))
                    .when(
                        !st.running
                            && snap.external_reachable
                            && et.config.mode != EasyTierSourceMode::ManagedOnly,
                        |el| {
                            el.child(notice_banner(
                                "et-mgd-ext-running-note",
                                NoticeKind::Info,
                                format!(
                                    "检测到本地已有 EasyTier 正在运行（{}），已优先使用本地实例，无需重复拉起内置实例；如需强制改用内置实例，请先在顶部手动切换为「内置拉起」。",
                                    snap.external_rpc
                                ),
                            ))
                        },
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(10.0))
                            .pt(px(4.0))
                            .child(
                                material_button("et-mgd-save-btn", ButtonVariant::Outlined)
                                    .button_size(ButtonSize::Medium)
                                    .icon(sym("save"))
                                    .disabled(busy)
                                    .child("仅保存配置")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let cfg = this.collect_easytier_config(cx);
                                        if this.persist_easytier_config(cfg, cx) {
                                            this.easytier.feedback = Some((
                                                FeedbackTone::Info,
                                                "已保存 EasyTier 托管实例配置".into(),
                                            ));
                                            this.refresh_easytier(cx);
                                        }
                                    })),
                            )
                            .when(snap.show_managed_tab_launch_button(), |el| {
                                el.child(
                                    material_button("et-mgd-start-btn", ButtonVariant::Filled)
                                        .button_size(ButtonSize::Medium)
                                        .icon(sym("rocket_launch"))
                                        .disabled(busy || !st.core_installed)
                                        .loading(et.mutating, "启动中…")
                                        .child(if st.running {
                                            "按当前配置重启并切至内置"
                                        } else {
                                            "保存并启动内置实例"
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.start_managed_easytier(true, cx);
                                        })),
                                )
                            })
                            .when(st.running, |el| {
                                el.child(
                                    material_button("et-mgd-stop-btn", ButtonVariant::Outlined)
                                        .tone(ButtonTone::Danger)
                                        .button_size(ButtonSize::Medium)
                                        .icon(sym("stop"))
                                        .disabled(busy)
                                        .child("停止内置实例")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.stop_managed_easytier(cx);
                                        })),
                                )
                            }),
                    ),
                ))
            })
            // Card 3: Last error & sanitized output logs
            .when_some(
                (show_managed || st.running)
                    .then(|| st.last_error.clone())
                    .flatten(),
                |el, err| el.child(notice_banner("et-mgd-last-err", NoticeKind::Warning, err)),
            )
            .when((show_managed || st.running) && !st.recent_logs.is_empty(), |el| {
                el.child(m3_card(
                    "et-mgd-logs-card",
                    CardVariant::Outlined,
                    RADIUS_LARGE,
                    div()
                        .p(px(16.0))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(section_title("et-mgd-logs-title", "内置实例最近日志（密钥已脱敏）"))
                        .children(st.recent_logs.iter().cloned().map(|line| {
                            div()
                                .text_size(TEXT_AUX)
                                .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                .child(line)
                        })),
                ))
            })
    }

    fn easytier_switch_row(
        id: &'static str,
        title: &'static str,
        desc: &'static str,
        checked: bool,
        disabled: bool,
        on_change: impl Fn(&bool, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .py(px(4.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(TEXT_READER)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(color(ColorRole::ON_SURFACE))
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(TEXT_AUX)
                            .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                            .child(desc),
                    ),
            )
            .child(
                MaterialSwitch::new(id, title)
                    .checked(checked)
                    .disabled(disabled)
                    .on_change(on_change),
            )
    }

    fn render_easytier_node_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let snap = &self.easytier.snapshot;
        let mut pairs: Vec<(&'static str, String, &'static str, Tint)> = Vec::new();
        if let Some(node) = &snap.node {
            pairs.push(("主机名", node.hostname.clone(), "computer", Tint::Teal));
            pairs.push((
                "虚拟地址",
                node.ipv4_cidr.clone(),
                "router",
                Tint::Blue,
            ));
            pairs.push((
                "运行期 Peer ID（重启会变化）",
                node.peer_id.clone(),
                "badge",
                Tint::Amber,
            ));
            if !node.network_name.is_empty() {
                pairs.push((
                    "叠加网络名（密钥已脱敏忽略）",
                    node.network_name.clone(),
                    "hub",
                    Tint::Purple,
                ));
            }
            if !node.instance_name.is_empty() {
                pairs.push((
                    "实例名称",
                    node.instance_name.clone(),
                    "dns",
                    Tint::Orange,
                ));
            }
            if !node.inst_id.is_empty() {
                pairs.push(("实例 UUID", node.inst_id.clone(), "fingerprint", Tint::Blue));
            }
            pairs.push((
                "NAT 类型（UDP / TCP）",
                format!("{} / {}", node.udp_nat_type, node.tcp_nat_type),
                "public",
                Tint::Teal,
            ));
            pairs.push(("EasyTier 版本", node.version.clone(), "info", Tint::Green));
            if !node.listeners.is_empty() {
                pairs.push((
                    "本地监听器",
                    node.listeners.join(", "),
                    "hearing",
                    Tint::Pink,
                ));
            }
            if !node.proxy_cidrs.is_empty() {
                pairs.push((
                    "代理子网 (Proxy CIDRs)",
                    node.proxy_cidrs.join(", "),
                    "lan",
                    Tint::Orange,
                ));
            }
        }
        if let Some(iface) = &snap.interface {
            pairs.push((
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
                "settings_ethernet",
                Tint::Green,
            ));
        }

        let rows: Vec<ListItem> = pairs
            .into_iter()
            .enumerate()
            .map(|(idx, (k, v, icon, tint))| {
                let copy_val = v.clone();
                let toast = format!("已复制{k}");
                ListItem::new(("et-node-row", idx), k)
                    .supporting(v)
                    .leading(ListLeading::Tinted(sym(icon), tint, 34.0))
                    .trailing(ListTrailing::Icon(sym("content_copy")))
                    .container(ColorRole::SURFACE_CONTAINER)
                    .expressive(true)
                    .density(ListDensity::Minus3)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.copy_with_toast(copy_val.clone(), toast.clone(), cx);
                    }))
            })
            .collect();

        div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .w_full()
            .when(!rows.is_empty(), |el| {
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .child(section_title("et-node-title", "本机 EasyTier 实例详情"))
                        .child(segmented_list(rows)),
                )
            })
            .child(m3_card(
                "et-security-card",
                CardVariant::Outlined,
                RADIUS_LARGE,
                div()
                    .p(px(18.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(section_title("et-sec-title", "安全隔离边界说明"))
                    .child(
                        div()
                            .text_size(TEXT_AUX)
                            .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                            .child(
                                "• 仅调用受信任系统目录（/usr/bin、/usr/sbin）下 root 属主的 easytier-cli 与 ip，不信任 PATH 或临时二进制。",
                            ),
                    )
                    .child(
                        div()
                            .text_size(TEXT_AUX)
                            .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                            .child(
                                "• RPC Portal 仅限本机回环地址；解析节点配置时强制忽略 network_secret，绝不落盘或显示网络密钥。",
                            ),
                    )
                    .child(
                        div()
                            .text_size(TEXT_AUX)
                            .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                            .child(
                                "• 路由预检通过本地 `ip -j -4 route get` 完成，零发包且同时汇报下层 P2P/中继状态，不影响任何 UU 官方信令与连接。",
                            ),
                    ),
            ))
    }

    pub(super) fn render_easytier_dialogs(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        if let Some(peer) = self.easytier.bind_dialog.clone() {
            let view = cx.entity();
            let node = self.easytier.snapshot.node.clone();
            let peer_for_save = peer.clone();

            // Quick-select chips from currently known UU devices (operator still clicks confirm)
            let device_chips = div().flex().flex_wrap().gap(px(6.0)).w_full().children(
                self.snap.devices.iter().take(8).enumerate().map(|(i, dev)| {
                    let dev_id = dev.id.clone();
                    let dev_name = dev.name.clone();
                    let already_bound = self
                        .easytier
                        .pairings
                        .iter()
                        .any(|p| p.device_id == dev.id);
                    let selected = !already_bound
                        && self.easytier.bind_device_id_input.read(cx).value().trim() == dev.id;
                    let chip_label = if already_bound {
                        format!("{} (已绑定)", dev.name)
                    } else {
                        dev.name.clone()
                    };
                    FilterChip::new(("et-bind-dev-chip", i), chip_label)
                        .selected(selected)
                        .disabled(already_bound)
                        .on_toggle(cx.listener(move |this, _, window, cx| {
                            this.easytier.bind_device_id_input.update(cx, |input, cx| {
                                input.set_value(dev_id.clone(), window, cx);
                            });
                            this.easytier
                                .bind_device_label_input
                                .update(cx, |input, cx| {
                                    input.set_value(dev_name.clone(), window, cx);
                                });
                            cx.notify();
                        }))
                }),
            );

            let local_desc = node
                .as_ref()
                .map(|n| format!("{} (id={})", n.ipv4, n.peer_id))
                .unwrap_or_else(|| "未知本机节点".into());

            out.push(
                MaterialDialog::new("dlg-et-bind-peer")
                    .modal(true)
                    .icon(sym("link"))
                    .headline("人工确认绑定 UU 设备与 EasyTier 节点")
                    .supporting_text(format!(
                        "本机 {} → 对端 {} ({} · id={})。EasyTier Peer ID 重启后可能变化，仅用于显式本地预检，不替代端到端认证。",
                        local_desc, peer.hostname, peer.ipv4, peer.id
                    ))
                    .content(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap(px(12.0))
                            .when(!self.snap.devices.is_empty(), |el| {
                                el.child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .flex_col()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(TEXT_AUX)
                                                .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                                .child("快速选择账号下已有 UU 设备："),
                                        )
                                        .child(device_chips),
                                )
                            })
                            .child(
                                TextField::new(
                                    "et-bind-dev-id",
                                    &self.easytier.bind_device_id_input,
                                )
                                .w_full()
                                .outlined()
                                .label("目标 UU 设备 ID")
                                .placeholder("输入或从上方选择目标 UU 设备 ID"),
                            )
                            .child(
                                TextField::new(
                                    "et-bind-dev-label",
                                    &self.easytier.bind_device_label_input,
                                )
                                .w_full()
                                .outlined()
                                .label("设备备注名称（可选）")
                                .placeholder("便于辨认的展示名称"),
                            ),
                    )
                    .action(
                        material_button("dlg-et-bind-cancel", ButtonVariant::Text)
                            .child("取消")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.easytier.bind_dialog = None;
                                cx.notify();
                            })),
                    )
                    .action(
                        material_button("dlg-et-bind-ok", ButtonVariant::Filled)
                            .child("确认保存配对")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let Some(local) = this.easytier.snapshot.node.clone() else {
                                    this.easytier.feedback = Some((
                                        FeedbackTone::Warning,
                                        "缺少本机 EasyTier 节点信息，请先刷新".into(),
                                    ));
                                    this.easytier.bind_dialog = None;
                                    cx.notify();
                                    return;
                                };
                                let device_id = this
                                    .easytier
                                    .bind_device_id_input
                                    .read(cx)
                                    .value()
                                    .trim()
                                    .to_owned();
                                let device_label = this
                                    .easytier
                                    .bind_device_label_input
                                    .read(cx)
                                    .value()
                                    .trim()
                                    .to_owned();
                                this.easytier.bind_dialog = None;
                                this.save_easytier_pairing(
                                    ApprovedPairing {
                                        device_id,
                                        provider: "easytier".into(),
                                        local_id: local.peer_id,
                                        local_ip: local.ipv4,
                                        remote_id: peer_for_save.id.clone(),
                                        remote_ip: peer_for_save.ipv4.clone(),
                                        device_label,
                                        peer_hostname: peer_for_save.hostname.clone(),
                                    },
                                    cx,
                                );
                            })),
                    )
                    .on_dismiss(move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.easytier.bind_dialog = None;
                            cx.notify();
                        });
                    })
                    .into_any_element(),
            );
        }
        out
    }
}
