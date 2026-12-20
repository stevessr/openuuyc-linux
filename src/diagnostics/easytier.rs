//! EasyTier local RPC inspection, zero-packet kernel route preflight,
//! approved overlay pairing storage, and bounded connector/port-forward control.
//!
//! Security boundary:
//! - Only executes system-installed `easytier-cli` and `ip` binaries.
//! - Restricts `--rpc-portal` strictly to loopback addresses.
//! - Strips `network_secret` when parsing `node` configuration.
//! - Never auto-pairs UU devices or modifies official UU signaling/transport.

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::io::{self, BufRead, BufReader};
#[cfg(target_os = "linux")]
use std::net::IpAddr;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::oneshot;

pub const DEFAULT_RPC_PORTAL: &str = "127.0.0.1:15888";
pub const DEFAULT_MANAGED_RPC_PORTAL: &str = "127.0.0.1:15898";
const MAX_JSON: u64 = 1 << 20;
const QUERY_TIMEOUT: Duration = Duration::from_secs(3);
const MANAGED_LOG_CAPACITY: usize = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EasyTierSourceMode {
    /// Prefer an existing local EasyTier daemon; fall back to spawning a
    /// built-in managed `easytier-core` instance when configured.
    #[default]
    Auto,
    /// Only connect to an already-running local EasyTier daemon (never spawn).
    ExternalOnly,
    /// Always use the built-in managed `easytier-core` instance.
    ManagedOnly,
}

impl EasyTierSourceMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "自动（优先本地）",
            Self::ExternalOnly => "仅本地已有",
            Self::ManagedOnly => "内置拉起",
        }
    }
    /// Whether managed-instance settings (managed RPC, launch parameters,
    /// switches) should be shown for this source mode.
    pub fn shows_managed_settings(self) -> bool {
        self != Self::ExternalOnly
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActiveSource {
    #[default]
    None,
    External,
    Managed,
}

impl ActiveSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "未连接",
            Self::External => "本地已有实例",
            Self::Managed => "内置拉起实例",
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_external_rpc() -> String {
    DEFAULT_RPC_PORTAL.to_owned()
}

fn default_managed_rpc() -> String {
    DEFAULT_MANAGED_RPC_PORTAL.to_owned()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedLaunchConfig {
    #[serde(default)]
    pub config_file: String,
    #[serde(default)]
    pub network_name: String,
    #[serde(default)]
    pub network_secret: String,
    #[serde(default)]
    pub peers: Vec<String>,
    #[serde(default)]
    pub ipv4: String,
    #[serde(default = "default_true")]
    pub dhcp: bool,
    #[serde(default)]
    pub no_tun: bool,
    #[serde(default)]
    pub hostname: String,
    #[serde(default)]
    pub dev_name: String,
    #[serde(default = "default_true")]
    pub no_listener: bool,
}

impl Default for ManagedLaunchConfig {
    fn default() -> Self {
        Self {
            config_file: String::new(),
            network_name: String::new(),
            network_secret: String::new(),
            peers: Vec::new(),
            ipv4: String::new(),
            dhcp: true,
            no_tun: false,
            hostname: String::new(),
            dev_name: String::new(),
            no_listener: true,
        }
    }
}

impl ManagedLaunchConfig {
    pub fn is_configured(&self) -> bool {
        !self.config_file.trim().is_empty() || !self.network_name.trim().is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EasyTierConfig {
    #[serde(default)]
    pub mode: EasyTierSourceMode,
    #[serde(default = "default_external_rpc")]
    pub external_rpc: String,
    #[serde(default = "default_managed_rpc")]
    pub managed_rpc: String,
    #[serde(default)]
    pub managed: ManagedLaunchConfig,
}

impl Default for EasyTierConfig {
    fn default() -> Self {
        Self {
            mode: EasyTierSourceMode::Auto,
            external_rpc: default_external_rpc(),
            managed_rpc: default_managed_rpc(),
            managed: ManagedLaunchConfig::default(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ManagedStatus {
    pub running: bool,
    pub pid: Option<u32>,
    pub core_installed: bool,
    pub configured: bool,
    pub rpc_portal: String,
    pub last_error: Option<String>,
    pub recent_logs: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EasyTierState {
    Ready,
    Unavailable,
    Inactive,
    Unreachable,
    #[default]
    Idle,
}

impl EasyTierState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ready => "已连接",
            Self::Unavailable => "未安装系统 CLI",
            Self::Inactive => "实例未激活",
            Self::Unreachable => "本地 RPC 不可达",
            Self::Idle => "未查询",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayPath {
    Direct,
    Relay,
    Unknown,
}

impl OverlayPath {
    pub fn label(self) -> &'static str {
        match self {
            Self::Direct => "P2P 直连",
            Self::Relay => "中继转发",
            Self::Unknown => "未知路径",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectorStatus {
    Connected,
    Connecting,
    Disconnected,
    Unknown,
}

impl ConnectorStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Connected => "已连接",
            Self::Connecting => "连接中",
            Self::Disconnected => "未连接",
            Self::Unknown => "未知",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalInterface {
    pub ifindex: u32,
    pub ifname: String,
    pub mtu: Option<u32>,
    pub ipv4: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalNodeInfo {
    pub peer_id: String,
    pub hostname: String,
    pub ipv4_cidr: String,
    pub ipv4: String,
    pub version: String,
    pub inst_id: String,
    pub instance_name: String,
    pub network_name: String,
    pub dev_name: String,
    pub udp_nat_type: String,
    pub tcp_nat_type: String,
    pub listeners: Vec<String>,
    pub proxy_cidrs: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PeerEntry {
    pub id: String,
    pub hostname: String,
    pub ipv4: String,
    pub cidr: String,
    pub cost: String,
    pub path: OverlayPath,
    pub lat_ms: Option<f64>,
    pub lat_label: String,
    pub loss_rate: String,
    pub rx_bytes: String,
    pub tx_bytes: String,
    pub tunnel_proto: String,
    pub nat_type: String,
    pub version: String,
    pub next_hop_hostname: String,
    pub next_hop_ipv4: String,
    pub path_len: Option<u32>,
    pub path_latency: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RouteEntry {
    pub ipv4: String,
    pub hostname: String,
    pub proxy_cidrs: String,
    pub next_hop_ipv4: String,
    pub next_hop_hostname: String,
    pub next_hop_lat: f64,
    pub path_len: u32,
    pub path_latency: u32,
    pub next_hop_hostname_lat_first: String,
    pub path_latency_lat_first: u32,
    pub version: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectorEntry {
    pub url: String,
    pub status: ConnectorStatus,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortForwardRule {
    pub proto: String,
    pub bind_addr: String,
    pub dst_addr: String,
}

#[derive(Clone, Debug, Default)]
pub struct EasyTierSnapshot {
    pub mode: EasyTierSourceMode,
    pub active_source: ActiveSource,
    pub external_rpc: String,
    pub external_reachable: bool,
    pub managed_rpc: String,
    pub managed_status: ManagedStatus,
    pub fallback_note: Option<String>,
    pub rpc_portal: String,
    pub state: EasyTierState,
    pub error: Option<String>,
    pub node: Option<LocalNodeInfo>,
    pub interface: Option<LocalInterface>,
    pub peers: Vec<PeerEntry>,
    pub routes: Vec<RouteEntry>,
    pub connectors: Vec<ConnectorEntry>,
    pub port_forwards: Vec<PortForwardRule>,
    #[allow(dead_code)]
    pub fetched_epoch_secs: u64,
}

impl EasyTierSnapshot {
    pub fn direct_count(&self) -> usize {
        self.peers
            .iter()
            .filter(|p| p.path == OverlayPath::Direct)
            .count()
    }

    pub fn relay_count(&self) -> usize {
        self.peers
            .iter()
            .filter(|p| p.path == OverlayPath::Relay)
            .count()
    }

    pub fn connected_connectors(&self) -> usize {
        self.connectors
            .iter()
            .filter(|c| c.status == ConnectorStatus::Connected)
            .count()
    }

    /// Hide the top-bar launch button whenever a local external EasyTier
    /// instance is detected as running, while the initial probe is still idle,
    /// when a managed instance is already running, or in `ExternalOnly` mode.
    pub fn show_header_launch_button(&self) -> bool {
        !self.managed_status.running
            && !self.external_reachable
            && self.state != EasyTierState::Idle
            && self.mode != EasyTierSourceMode::ExternalOnly
    }

    /// In the Managed tab, hide the launch button while a local external
    /// instance is running unless the operator explicitly switched to
    /// `ManagedOnly` (or the managed instance is already running and can be restarted).
    pub fn show_managed_tab_launch_button(&self) -> bool {
        if self.managed_status.running {
            return true;
        }
        if self.state == EasyTierState::Idle || self.mode == EasyTierSourceMode::ExternalOnly {
            return false;
        }
        !self.external_reachable || self.mode == EasyTierSourceMode::ManagedOnly
    }

    /// Show the managed-instance status chip in the top switcher bar only when
    /// managed mode is enabled/possible or a managed process is currently running.
    pub fn show_managed_status_chip(&self, mode: EasyTierSourceMode) -> bool {
        mode.shows_managed_settings() || self.managed_status.running
    }
}

/// Operator-confirmed local pairing record, schema-compatible with
/// `devtools/overlay_pairing_probe.py --pairing`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovedPairing {
    pub device_id: String,
    pub provider: String,
    pub local_id: String,
    pub local_ip: String,
    pub remote_id: String,
    pub remote_ip: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub device_label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub peer_hostname: String,
}

impl ApprovedPairing {
    /// Export the strict 6-field JSON consumed by `devtools/overlay_pairing_probe.py`.
    pub fn to_probe_json(&self) -> Result<String> {
        #[derive(Serialize)]
        struct ProbeRecord<'a> {
            device_id: &'a str,
            provider: &'a str,
            local_id: &'a str,
            local_ip: &'a str,
            remote_id: &'a str,
            remote_ip: &'a str,
        }
        let rec = ProbeRecord {
            device_id: &self.device_id,
            provider: &self.provider,
            local_id: &self.local_id,
            local_ip: &self.local_ip,
            remote_id: &self.remote_id,
            remote_ip: &self.remote_ip,
        };
        serde_json::to_string_pretty(&rec).context("序列化探针 JSON 失败")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PairingDrift {
    Ready {
        overlay_path: String,
        lat_label: String,
    },
    Drifted(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreflightOutcome {
    pub ok: bool,
    pub remote_ip: String,
    pub interface: Option<String>,
    pub ifindex: Option<u32>,
    pub overlay_path: Option<String>,
    pub message: String,
}

fn sanitize_text(raw: &str, max_chars: usize) -> String {
    raw.chars()
        .filter(|&ch| {
            !ch.is_control() && !matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(max_chars)
        .collect()
}

pub fn validate_rpc_portal(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    let candidate = if trimmed.is_empty() {
        DEFAULT_RPC_PORTAL
    } else {
        trimmed
    };
    ensure!(
        !candidate.starts_with('-') && !candidate.chars().any(char::is_whitespace),
        "RPC 地址格式非法"
    );
    if let Ok(addr) = candidate.parse::<SocketAddr>() {
        ensure!(
            addr.ip().is_loopback() && addr.port() > 0,
            "出于安全隔离要求，RPC Portal 仅允许本机回环地址（127.0.0.1 或 [::1]）"
        );
        return Ok(addr.to_string());
    }
    if let Some(port_str) = candidate.strip_prefix("localhost:") {
        let port: u16 = port_str.parse().context("RPC 端口必须为 1..=65535")?;
        ensure!(port > 0, "RPC 端口不能为 0");
        return Ok(format!("127.0.0.1:{port}"));
    }
    bail!("RPC Portal 必须为本机回环 host:port（例如 127.0.0.1:15888）")
}

pub fn validate_connector_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    ensure!(
        !trimmed.is_empty() && trimmed.len() <= 256,
        "连接器地址不能为空且长度不能超过 256 字符"
    );
    ensure!(
        !trimmed.starts_with('-')
            && !trimmed
                .chars()
                .any(|c| c.is_whitespace() || c.is_control()),
        "连接器地址不能包含空白或控制字符"
    );
    const SCHEMES: [&str; 8] = [
        "tcp://",
        "udp://",
        "wg://",
        "ws://",
        "wss://",
        "quic://",
        "faketcp://",
        "ring://",
    ];
    ensure!(
        SCHEMES.iter().any(|s| trimmed.starts_with(s)),
        "仅支持 tcp/udp/wg/ws/wss/quic/faketcp/ring 协议前缀"
    );
    Ok(trimmed.to_owned())
}

pub fn validate_port_forward_args(
    proto: &str,
    bind_addr: &str,
    dst_addr: &str,
) -> Result<(String, String, String)> {
    let proto_norm = proto.trim().to_ascii_lowercase();
    ensure!(
        matches!(proto_norm.as_str(), "tcp" | "udp"),
        "转发协议仅支持 tcp 或 udp"
    );
    let bind: SocketAddr = bind_addr
        .trim()
        .parse()
        .context("本地监听地址必须为 IP:Port（例如 127.0.0.1:8080）")?;
    ensure!(bind.port() > 0, "本地监听端口不能为 0");
    let dst: SocketAddr = dst_addr
        .trim()
        .parse()
        .context("目标地址必须为 IP:Port（例如 10.144.144.254:22）")?;
    ensure!(dst.port() > 0, "目标端口不能为 0");
    Ok((proto_norm, bind.to_string(), dst.to_string()))
}

fn validate_token(raw: &str) -> Result<&str> {
    let trimmed = raw.trim();
    ensure!(
        !trimmed.is_empty()
            && trimmed.len() <= 128
            && trimmed
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-')),
        "标识仅允许 1..128 位字母、数字及 _ . : -"
    );
    Ok(trimmed)
}

pub fn trusted_binary_location_hint() -> &'static str {
    #[cfg(windows)]
    {
        r"Program Files\EasyTier"
    }
    #[cfg(not(windows))]
    {
        "/usr/bin 或 /usr/sbin"
    }
}

fn missing_binary_message(name: &str) -> String {
    #[cfg(windows)]
    {
        format!(
            "系统受信任目录（{}）未找到 {name}.exe",
            trusted_binary_location_hint()
        )
    }
    #[cfg(not(windows))]
    {
        format!(
            "系统受信任目录（{}）未找到 {name}",
            trusted_binary_location_hint()
        )
    }
}

fn trusted_system_binary(name: &str) -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        ["/usr/bin", "/usr/sbin"].into_iter().find_map(|prefix| {
            let resolved = PathBuf::from(prefix).join(name).canonicalize().ok()?;
            let metadata = resolved.metadata().ok()?;
            let in_trusted_root = resolved.parent().is_some_and(|dir| {
                dir == std::path::Path::new("/usr/bin") || dir == std::path::Path::new("/usr/sbin")
            });
            (in_trusted_root
                && metadata.is_file()
                && metadata.uid() == 0
                && metadata.mode() & 0o022 == 0
                && metadata.mode() & 0o111 != 0)
                .then_some(resolved)
        })
    }
    #[cfg(windows)]
    {
        let suffix = match name {
            "easytier-cli" => r"EasyTier\easytier-cli.exe",
            "easytier-core" => r"EasyTier\easytier-core.exe",
            _ => return None,
        };
        use windows::Win32::{
            System::Com::CoTaskMemFree,
            UI::Shell::{FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, SHGetKnownFolderPath},
        };
        let reported = unsafe {
            let raw = SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, None).ok()?;
            let text = raw.to_string();
            CoTaskMemFree(Some(raw.0.cast()));
            text.ok()?
        };
        if reported.as_bytes().get(1) != Some(&b':') {
            return None;
        }
        let root = PathBuf::from(reported).canonicalize().ok()?;
        let resolved = root.join(suffix).canonicalize().ok()?;
        (resolved.starts_with(&root) && resolved.is_file()).then_some(resolved)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = name;
        None
    }
}

async fn run_bounded(exe: &PathBuf, args: &[&str]) -> Result<Vec<u8>> {
    let working_dir = exe
        .parent()
        .context("expected an absolute system binary path")?;
    let mut cmd = Command::new(exe);
    cmd.current_dir(working_dir)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(target_os = "linux")]
    {
        cmd.env_clear()
            .env("LANG", "C")
            .env("LC_ALL", "C")
            .env("PATH", "/usr/bin:/usr/sbin");
    }
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);

    let mut child = cmd.spawn().context("启动本地 CLI 失败")?;
    let mut stdout = child
        .stdout
        .take()
        .context("missing piped stdout")?
        .take(MAX_JSON + 1);
    let mut stderr = child
        .stderr
        .take()
        .context("missing piped stderr")?
        .take(4096);

    tokio::time::timeout(QUERY_TIMEOUT, async {
        let mut body = Vec::new();
        let mut err_buf = Vec::new();
        let (r1, r2) = tokio::join!(
            stdout.read_to_end(&mut body),
            stderr.read_to_end(&mut err_buf)
        );
        r1?;
        let _ = r2;
        if body.len() as u64 > MAX_JSON {
            bail!("CLI 输出超过安全大小上限");
        }
        let status = child.wait().await?;
        if status.success() {
            Ok(body)
        } else {
            let msg = sanitize_text(&String::from_utf8_lossy(&err_buf), 160);
            if msg.is_empty() {
                bail!("CLI 返回非零退出码 ({status})")
            } else {
                bail!("{msg}")
            }
        }
    })
    .await
    .context("查询本地服务超时")?
}

fn nat_type_label(code: i64) -> String {
    match code {
        0 => "Unknown",
        1 => "OpenInternet",
        2 => "NoPat",
        3 => "FullCone",
        4 => "Restricted",
        5 => "PortRestricted",
        6 => "Symmetric",
        7 => "SymUdpFirewall",
        8 => "SymmetricEasyInc",
        9 => "SymmetricEasyDec",
        _ => "Unknown",
    }
    .to_owned()
}

fn classify_cost(cost: &str) -> OverlayPath {
    let lower = cost.trim().to_ascii_lowercase();
    if matches!(lower.as_str(), "p2p" | "direct") {
        OverlayPath::Direct
    } else if lower == "relay" {
        OverlayPath::Relay
    } else if let Some(hops) = lower
        .strip_prefix("relay(")
        .and_then(|s| s.strip_suffix(')'))
        .and_then(|s| s.parse::<u32>().ok())
        && hops > 1
    {
        OverlayPath::Relay
    } else {
        OverlayPath::Unknown
    }
}

fn parse_config_non_secret_fields(config_toml: &str) -> (String, String, String) {
    let mut network_name = String::new();
    let mut instance_name = String::new();
    let mut dev_name = String::new();
    for line in config_toml.lines() {
        let trimmed = line.trim();
        // Explicitly never inspect or extract `network_secret`.
        if trimmed.starts_with("network_secret") {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim();
            let val = v.trim().trim_matches('"');
            match key {
                "network_name" => network_name = sanitize_text(val, 64),
                "instance_name" => instance_name = sanitize_text(val, 64),
                "dev_name" => dev_name = sanitize_text(val, 32),
                _ => {}
            }
        }
    }
    (network_name, instance_name, dev_name)
}

#[derive(Deserialize)]
struct RawPeerRow {
    #[serde(default)]
    cidr: String,
    #[serde(default)]
    ipv4: String,
    #[serde(default)]
    hostname: String,
    #[serde(default)]
    cost: String,
    #[serde(default)]
    lat_ms: String,
    #[serde(default)]
    loss_rate: String,
    #[serde(default)]
    rx_bytes: String,
    #[serde(default)]
    tx_bytes: String,
    #[serde(default)]
    tunnel_proto: String,
    #[serde(default)]
    nat_type: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    version: String,
}

#[derive(Deserialize)]
struct RawPeerInstance {
    result: Vec<RawPeerRow>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawPeerJson {
    One(Vec<RawPeerRow>),
    Multiple(Vec<RawPeerInstance>),
}

#[derive(Deserialize)]
struct RawRouteRow {
    #[serde(default)]
    ipv4: String,
    #[serde(default)]
    hostname: String,
    #[serde(default)]
    proxy_cidrs: String,
    #[serde(default)]
    next_hop_ipv4: String,
    #[serde(default)]
    next_hop_hostname: String,
    #[serde(default)]
    next_hop_lat: f64,
    #[serde(default)]
    path_len: u32,
    #[serde(default)]
    path_latency: u32,
    #[serde(default)]
    next_hop_hostname_lat_first: String,
    #[serde(default)]
    path_latency_lat_first: u32,
    #[serde(default)]
    version: String,
}

#[derive(Deserialize)]
struct RawRouteInstance {
    result: Vec<RawRouteRow>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawRouteJson {
    One(Vec<RawRouteRow>),
    Multiple(Vec<RawRouteInstance>),
}

#[derive(Deserialize)]
struct RawNodeStun {
    #[serde(default)]
    udp_nat_type: i64,
    #[serde(default)]
    tcp_nat_type: i64,
}

#[derive(Deserialize)]
struct RawNodeInfo {
    #[serde(default)]
    peer_id: u64,
    #[serde(default)]
    ipv4_addr: String,
    #[serde(default)]
    proxy_cidrs: Vec<String>,
    #[serde(default)]
    hostname: String,
    #[serde(default)]
    stun_info: Option<RawNodeStun>,
    #[serde(default)]
    inst_id: String,
    #[serde(default)]
    listeners: Vec<String>,
    #[serde(default)]
    config: String,
    #[serde(default)]
    version: String,
}

#[derive(Deserialize)]
struct RawConnectorUrl {
    #[serde(default)]
    url: String,
}

#[derive(Deserialize)]
struct RawConnectorRow {
    #[serde(default)]
    url: Option<RawConnectorUrl>,
    #[serde(default)]
    status: i32,
}

#[derive(Deserialize)]
struct RawPortForwardCfg {
    #[serde(default)]
    proto: String,
    #[serde(default)]
    bind_addr: Option<serde_json::Value>,
    #[serde(default)]
    dst_addr: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct RawPortForwardList {
    #[serde(default)]
    cfgs: Vec<RawPortForwardCfg>,
}

fn format_socket_value(val: Option<&serde_json::Value>) -> String {
    match val {
        Some(serde_json::Value::String(s)) => sanitize_text(s, 64),
        Some(serde_json::Value::Object(map)) => {
            if let (Some(addr), Some(port)) = (map.get("addr"), map.get("port")) {
                return sanitize_text(&format!("{addr}:{port}"), 64);
            }
            sanitize_text(&serde_json::Value::Object(map.clone()).to_string(), 64)
        }
        Some(other) => sanitize_text(&other.to_string(), 64),
        None => "-".into(),
    }
}

fn strip_cidr(addr: &str) -> String {
    addr.split('/').next().unwrap_or(addr).trim().to_owned()
}

fn parse_peers(body: &[u8]) -> Result<(Option<RawPeerRow>, Vec<RawPeerRow>)> {
    let rows = match serde_json::from_slice::<RawPeerJson>(body)? {
        RawPeerJson::One(rows) => rows,
        RawPeerJson::Multiple(instances) => instances.into_iter().flat_map(|i| i.result).collect(),
    };
    let mut local = None;
    let mut peers = Vec::new();
    for row in rows {
        if row.cost.eq_ignore_ascii_case("local") {
            if local.is_none() {
                local = Some(row);
            }
        } else {
            peers.push(row);
        }
    }
    Ok((local, peers))
}

fn parse_routes(body: &[u8]) -> Result<Vec<RouteEntry>> {
    let rows = match serde_json::from_slice::<RawRouteJson>(body)? {
        RawRouteJson::One(rows) => rows,
        RawRouteJson::Multiple(instances) => instances.into_iter().flat_map(|i| i.result).collect(),
    };
    Ok(rows
        .into_iter()
        .map(|r| RouteEntry {
            ipv4: sanitize_text(&r.ipv4, 32),
            hostname: sanitize_text(&r.hostname, 96),
            proxy_cidrs: sanitize_text(&r.proxy_cidrs, 128),
            next_hop_ipv4: sanitize_text(&r.next_hop_ipv4, 32),
            next_hop_hostname: sanitize_text(&r.next_hop_hostname, 96),
            next_hop_lat: r.next_hop_lat,
            path_len: r.path_len,
            path_latency: r.path_latency,
            next_hop_hostname_lat_first: sanitize_text(&r.next_hop_hostname_lat_first, 96),
            path_latency_lat_first: r.path_latency_lat_first,
            version: sanitize_text(&r.version, 48),
        })
        .collect())
}

fn parse_node_info(body: &[u8]) -> Result<LocalNodeInfo> {
    let raw: RawNodeInfo = serde_json::from_slice(body)?;
    let (network_name, instance_name, dev_name) = parse_config_non_secret_fields(&raw.config);
    let (udp_nat, tcp_nat) = raw
        .stun_info
        .as_ref()
        .map(|s| (nat_type_label(s.udp_nat_type), nat_type_label(s.tcp_nat_type)))
        .unwrap_or_else(|| ("Unknown".into(), "Unknown".into()));
    let ipv4_cidr = sanitize_text(&raw.ipv4_addr, 32);
    let ipv4 = strip_cidr(&ipv4_cidr);
    Ok(LocalNodeInfo {
        peer_id: raw.peer_id.to_string(),
        hostname: sanitize_text(&raw.hostname, 96),
        ipv4_cidr,
        ipv4,
        version: sanitize_text(&raw.version, 48),
        inst_id: sanitize_text(&raw.inst_id, 64),
        instance_name,
        network_name,
        dev_name,
        udp_nat_type: udp_nat,
        tcp_nat_type: tcp_nat,
        listeners: raw
            .listeners
            .into_iter()
            .map(|l| sanitize_text(&l, 128))
            .collect(),
        proxy_cidrs: raw
            .proxy_cidrs
            .into_iter()
            .map(|c| sanitize_text(&c, 64))
            .collect(),
    })
}

fn parse_connectors(body: &[u8]) -> Result<Vec<ConnectorEntry>> {
    let rows: Vec<RawConnectorRow> = serde_json::from_slice(body)?;
    let mut out: Vec<ConnectorEntry> = rows
        .into_iter()
        .filter_map(|r| {
            let url = r.url.map(|u| sanitize_text(&u.url, 256))?;
            if url.is_empty() {
                return None;
            }
            let status = match r.status {
                0 => ConnectorStatus::Connected,
                1 => ConnectorStatus::Connecting,
                2 => ConnectorStatus::Disconnected,
                _ => ConnectorStatus::Unknown,
            };
            Some(ConnectorEntry { url, status })
        })
        .collect();
    out.sort_by(|a, b| {
        let rank = |s: ConnectorStatus| match s {
            ConnectorStatus::Connected => 0u8,
            ConnectorStatus::Connecting => 1,
            ConnectorStatus::Disconnected => 2,
            ConnectorStatus::Unknown => 3,
        };
        rank(a.status)
            .cmp(&rank(b.status))
            .then_with(|| a.url.cmp(&b.url))
    });
    Ok(out)
}

fn parse_port_forwards(body: &[u8]) -> Result<Vec<PortForwardRule>> {
    let raw: RawPortForwardList = serde_json::from_slice(body)?;
    Ok(raw
        .cfgs
        .into_iter()
        .map(|c| PortForwardRule {
            proto: sanitize_text(&c.proto, 16),
            bind_addr: format_socket_value(c.bind_addr.as_ref()),
            dst_addr: format_socket_value(c.dst_addr.as_ref()),
        })
        .collect())
}

#[cfg(target_os = "linux")]
#[derive(Deserialize)]
struct IpAddrEntry {
    #[serde(default)]
    local: String,
    #[serde(default)]
    tentative: bool,
    #[serde(default)]
    dadfailed: bool,
    #[serde(default)]
    deprecated: bool,
    #[serde(default)]
    flags: Vec<String>,
    #[serde(default)]
    preferred_life_time: Option<serde_json::Value>,
}

#[cfg(target_os = "linux")]
#[derive(Deserialize)]
struct IpLinkEntry {
    #[serde(default)]
    ifindex: u32,
    #[serde(default)]
    ifname: String,
    #[serde(default)]
    mtu: Option<u32>,
    #[serde(default)]
    flags: Vec<String>,
    #[serde(default)]
    addr_info: Vec<IpAddrEntry>,
}

#[cfg(target_os = "linux")]
fn find_unique_active_interface(local_ip: Ipv4Addr, body: &[u8]) -> Result<LocalInterface> {
    let links: Vec<IpLinkEntry> = serde_json::from_slice(body)?;
    let matches: Vec<LocalInterface> = links
        .into_iter()
        .filter(|link| link.flags.iter().any(|f| f == "UP"))
        .filter_map(|link| {
            let has_addr = link.addr_info.iter().any(|a| {
                let ip_match = a.local.parse::<IpAddr>().ok() == Some(IpAddr::V4(local_ip));
                let bad_flag = a.tentative
                    || a.dadfailed
                    || a.deprecated
                    || a.flags
                        .iter()
                        .any(|f| matches!(f.as_str(), "tentative" | "dadfailed" | "deprecated"));
                let zero_life = matches!(
                    a.preferred_life_time.as_ref(),
                    Some(serde_json::Value::Number(n)) if n.as_u64() == Some(0)
                ) || matches!(
                    a.preferred_life_time.as_ref(),
                    Some(serde_json::Value::String(s)) if s == "0"
                );
                ip_match && !bad_flag && !zero_life
            });
            if has_addr && link.ifindex > 0 && !link.ifname.is_empty() {
                Some(LocalInterface {
                    ifindex: link.ifindex,
                    ifname: sanitize_text(&link.ifname, 32),
                    mtu: link.mtu,
                    ipv4: local_ip.to_string(),
                })
            } else {
                None
            }
        })
        .collect();
    ensure!(
        matches.len() == 1,
        "叠加网本地 IP 未绑定到唯一活跃网卡（匹配到 {} 个接口）",
        matches.len()
    );
    Ok(matches.into_iter().next().unwrap())
}

#[cfg(target_os = "linux")]
#[derive(Deserialize)]
struct IpRouteEntry {
    #[serde(default)]
    dst: String,
    #[serde(default)]
    dev: String,
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    prefsrc: Option<String>,
    #[serde(rename = "type", default)]
    route_type: Option<String>,
}

#[cfg(target_os = "linux")]
fn verify_kernel_route_json(
    local_ip: Ipv4Addr,
    remote_ip: Ipv4Addr,
    expected_ifname: &str,
    body: &[u8],
) -> Result<()> {
    let routes: Vec<IpRouteEntry> = serde_json::from_slice(body)?;
    ensure!(routes.len() == 1, "未找到唯一的内核单播路由");
    let route = &routes[0];
    let dst_ok = route.dst.parse::<IpAddr>().ok() == Some(IpAddr::V4(remote_ip));
    let src_raw = route.from.as_deref().or(route.prefsrc.as_deref());
    let src_ok = src_raw.and_then(|s| s.parse::<IpAddr>().ok()) == Some(IpAddr::V4(local_ip));
    let type_ok = route.route_type.as_deref().unwrap_or("unicast") == "unicast";
    ensure!(
        dst_ok && src_ok && type_ok && route.dev == expected_ifname,
        "内核路由未指向目标叠加网网卡 {expected_ifname}（实际 dev={}）",
        route.dev
    );
    Ok(())
}

pub async fn fetch_snapshot(rpc_portal_raw: &str) -> EasyTierSnapshot {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let rpc_portal = match validate_rpc_portal(rpc_portal_raw) {
        Ok(p) => p,
        Err(err) => {
            return EasyTierSnapshot {
                rpc_portal: rpc_portal_raw.trim().to_owned(),
                state: EasyTierState::Unreachable,
                error: Some(err.to_string()),
                fetched_epoch_secs: now,
                ..Default::default()
            };
        }
    };
    let Some(cli) = trusted_system_binary("easytier-cli") else {
        return EasyTierSnapshot {
            rpc_portal,
            state: EasyTierState::Unavailable,
            error: Some(missing_binary_message("easytier-cli")),
            fetched_epoch_secs: now,
            ..Default::default()
        };
    };

    let peers_args = ["--rpc-portal", &rpc_portal, "--output", "json", "peer", "list"];
    let node_args = ["--rpc-portal", &rpc_portal, "--output", "json", "node", "info"];
    let route_args = ["--rpc-portal", &rpc_portal, "--output", "json", "route", "list"];
    let conn_args = ["--rpc-portal", &rpc_portal, "--output", "json", "connector", "list"];
    let pf_args = [
        "--rpc-portal",
        &rpc_portal,
        "--output",
        "json",
        "port-forward",
        "list",
    ];
    let (peers_res, node_res, route_res, conn_res, pf_res) = tokio::join!(
        run_bounded(&cli, &peers_args),
        run_bounded(&cli, &node_args),
        run_bounded(&cli, &route_args),
        run_bounded(&cli, &conn_args),
        run_bounded(&cli, &pf_args),
    );

    let peers_body = match peers_res {
        Ok(b) => b,
        Err(err) => {
            return EasyTierSnapshot {
                rpc_portal,
                state: EasyTierState::Unreachable,
                error: Some(format!("无法连接 EasyTier 本地 RPC：{err}")),
                fetched_epoch_secs: now,
                ..Default::default()
            };
        }
    };

    let (local_row, raw_peers) = match parse_peers(&peers_body) {
        Ok(parsed) => parsed,
        Err(err) => {
            return EasyTierSnapshot {
                rpc_portal,
                state: EasyTierState::Unreachable,
                error: Some(format!("解析 peer list 失败：{err}")),
                fetched_epoch_secs: now,
                ..Default::default()
            };
        }
    };

    let mut node = node_res.ok().and_then(|b| parse_node_info(&b).ok());
    if node.is_none()
        && let Some(local) = &local_row
    {
        node = Some(LocalNodeInfo {
            peer_id: sanitize_text(&local.id, 64),
            hostname: sanitize_text(&local.hostname, 96),
            ipv4_cidr: sanitize_text(&local.cidr, 32),
            ipv4: sanitize_text(&local.ipv4, 32),
            version: sanitize_text(&local.version, 48),
            udp_nat_type: sanitize_text(&local.nat_type, 32),
            ..Default::default()
        });
    } else if let (Some(n), Some(local)) = (&mut node, &local_row) {
        if n.ipv4.is_empty() {
            n.ipv4 = sanitize_text(&local.ipv4, 32);
        }
        if n.peer_id.is_empty() || n.peer_id == "0" {
            n.peer_id = sanitize_text(&local.id, 64);
        }
        if n.udp_nat_type == "Unknown" && !local.nat_type.is_empty() {
            n.udp_nat_type = sanitize_text(&local.nat_type, 32);
        }
    }

    let routes = route_res
        .ok()
        .and_then(|b| parse_routes(&b).ok())
        .unwrap_or_default();
    let route_by_ip: HashMap<String, &RouteEntry> = routes
        .iter()
        .map(|r| (strip_cidr(&r.ipv4), r))
        .collect();

    let mut peers: Vec<PeerEntry> = raw_peers
        .into_iter()
        .map(|row| {
            let ip = sanitize_text(&row.ipv4, 32);
            let route = route_by_ip.get(&ip).copied();
            let lat_ms = row.lat_ms.trim().parse::<f64>().ok();
            let lat_label = match lat_ms {
                Some(ms) => format!("{ms:.1} ms"),
                None => sanitize_text(&row.lat_ms, 16),
            };
            PeerEntry {
                id: sanitize_text(&row.id, 64),
                hostname: sanitize_text(&row.hostname, 96),
                ipv4: ip,
                cidr: sanitize_text(&row.cidr, 32),
                path: classify_cost(&row.cost),
                cost: sanitize_text(&row.cost, 32),
                lat_ms,
                lat_label,
                loss_rate: sanitize_text(&row.loss_rate, 16),
                rx_bytes: sanitize_text(&row.rx_bytes, 24),
                tx_bytes: sanitize_text(&row.tx_bytes, 24),
                tunnel_proto: sanitize_text(&row.tunnel_proto, 32),
                nat_type: sanitize_text(&row.nat_type, 32),
                version: sanitize_text(&row.version, 48),
                next_hop_hostname: route
                    .map(|r| r.next_hop_hostname.clone())
                    .unwrap_or_default(),
                next_hop_ipv4: route.map(|r| r.next_hop_ipv4.clone()).unwrap_or_default(),
                path_len: route.map(|r| r.path_len),
                path_latency: route.map(|r| r.path_latency),
            }
        })
        .collect();

    peers.sort_by(|a, b| {
        let rank = |p: OverlayPath| match p {
            OverlayPath::Direct => 0u8,
            OverlayPath::Relay => 1,
            OverlayPath::Unknown => 2,
        };
        rank(a.path)
            .cmp(&rank(b.path))
            .then_with(|| {
                a.lat_ms
                    .unwrap_or(f64::INFINITY)
                    .total_cmp(&b.lat_ms.unwrap_or(f64::INFINITY))
            })
            .then_with(|| a.hostname.cmp(&b.hostname))
    });

    let connectors = conn_res
        .ok()
        .and_then(|b| parse_connectors(&b).ok())
        .unwrap_or_default();
    let port_forwards = pf_res
        .ok()
        .and_then(|b| parse_port_forwards(&b).ok())
        .unwrap_or_default();

    let interface = {
        #[cfg(target_os = "linux")]
        {
            if let Some(local_ip) = node
                .as_ref()
                .and_then(|n| n.ipv4.parse::<Ipv4Addr>().ok())
                && let Some(ip_bin) = trusted_system_binary("ip")
                && let Ok(addr_body) = run_bounded(&ip_bin, &["-j", "address", "show", "up"]).await
            {
                find_unique_active_interface(local_ip, &addr_body).ok()
            } else {
                None
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    };

    let state = if node.is_some() || !peers.is_empty() {
        EasyTierState::Ready
    } else {
        EasyTierState::Inactive
    };

    EasyTierSnapshot {
        rpc_portal,
        state,
        error: None,
        node,
        interface,
        peers,
        routes,
        connectors,
        port_forwards,
        fetched_epoch_secs: now,
        ..Default::default()
    }
}

pub fn evaluate_pairing_drift(
    snapshot: &EasyTierSnapshot,
    pairing: &ApprovedPairing,
) -> PairingDrift {
    if snapshot.state != EasyTierState::Ready {
        return PairingDrift::Drifted("EasyTier 本地实例未就绪".into());
    }
    let Some(node) = &snapshot.node else {
        return PairingDrift::Drifted("缺少本机 EasyTier 节点信息".into());
    };
    if node.peer_id != pairing.local_id || node.ipv4 != pairing.local_ip {
        return PairingDrift::Drifted(format!(
            "本机身份或 IP 已漂移（当前 {} / {}）",
            node.peer_id, node.ipv4
        ));
    }
    let matches: Vec<&PeerEntry> = snapshot
        .peers
        .iter()
        .filter(|p| p.id == pairing.remote_id || p.ipv4 == pairing.remote_ip)
        .collect();
    if matches.is_empty() {
        return PairingDrift::Drifted("目标节点当前不在线或不在本网络中".into());
    }
    if matches.len() > 1 {
        return PairingDrift::Drifted("检测到重复的对端 ID 或虚拟 IP（存在歧义）".into());
    }
    let peer = matches[0];
    if peer.id != pairing.remote_id || peer.ipv4 != pairing.remote_ip {
        return PairingDrift::Drifted(format!(
            "对端 ID/IP 已变更（当前 id={} ip={}，需重新人工确认）",
            peer.id, peer.ipv4
        ));
    }
    if peer.path == OverlayPath::Unknown {
        return PairingDrift::Drifted(format!("对端无可用叠加网路由（cost={}）", peer.cost));
    }
    PairingDrift::Ready {
        overlay_path: peer.cost.clone(),
        lat_label: peer.lat_label.clone(),
    }
}

pub async fn run_route_preflight(
    rpc_portal_raw: &str,
    pairing: &ApprovedPairing,
) -> PreflightOutcome {
    let fail = |msg: String| PreflightOutcome {
        ok: false,
        remote_ip: pairing.remote_ip.clone(),
        interface: None,
        ifindex: None,
        overlay_path: None,
        message: msg,
    };

    if pairing.provider != "easytier" {
        return fail("当前面板仅支持 EasyTier 叠加网预检".into());
    }
    if let Err(err) = validate_token(&pairing.device_id)
        .and_then(|_| validate_token(&pairing.local_id))
        .and_then(|_| validate_token(&pairing.remote_id))
    {
        return fail(format!("配对记录字段非法：{err}"));
    }
    if pairing.local_id == pairing.remote_id {
        return fail("本机与远端节点 ID 不能相同".into());
    }
    let (Ok(local_ip), Ok(remote_ip)) = (
        pairing.local_ip.parse::<Ipv4Addr>(),
        pairing.remote_ip.parse::<Ipv4Addr>(),
    ) else {
        return fail("EasyTier 配对预检仅支持有效 IPv4 地址".into());
    };
    if local_ip == remote_ip
        || local_ip.is_loopback()
        || remote_ip.is_loopback()
        || local_ip.is_unspecified()
        || remote_ip.is_unspecified()
    {
        return fail("本地/远端虚拟 IP 必须不同且为有效单播地址".into());
    }

    let snap = fetch_snapshot(rpc_portal_raw).await;
    let overlay_path = match evaluate_pairing_drift(&snap, pairing) {
        PairingDrift::Ready { overlay_path, .. } => overlay_path,
        PairingDrift::Drifted(reason) => return fail(reason),
    };

    #[cfg(target_os = "linux")]
    {
        let Some(ip_bin) = trusted_system_binary("ip") else {
            return fail("系统缺少 /usr/bin/ip（iproute2），无法执行内核路由预检".into());
        };
        let addr_body = match run_bounded(&ip_bin, &["-j", "address", "show", "up"]).await {
            Ok(b) => b,
            Err(err) => return fail(format!("查询本机网卡失败：{err}")),
        };
        let iface = match find_unique_active_interface(local_ip, &addr_body) {
            Ok(i) => i,
            Err(err) => return fail(err.to_string()),
        };
        let local_s = local_ip.to_string();
        let remote_s = remote_ip.to_string();
        let route_body = match run_bounded(
            &ip_bin,
            &["-j", "-4", "route", "get", &remote_s, "from", &local_s],
        )
        .await
        {
            Ok(b) => b,
            Err(err) => return fail(format!("内核路由查询失败：{err}")),
        };
        if let Err(err) = verify_kernel_route_json(local_ip, remote_ip, &iface.ifname, &route_body) {
            return fail(err.to_string());
        }
        let path_hint = if overlay_path == "p2p" {
            "下层路径为 P2P 直连"
        } else {
            "注意：下层路径为中继转发，非直连"
        };
        PreflightOutcome {
            ok: true,
            remote_ip: remote_s,
            interface: Some(iface.ifname.clone()),
            ifindex: Some(iface.ifindex),
            overlay_path: Some(overlay_path.clone()),
            message: format!(
                "零发包内核路由预检通过：经 {} (ifindex {}) 命中单播路由 · {} ({overlay_path})",
                iface.ifname, iface.ifindex, path_hint
            ),
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        PreflightOutcome {
            ok: true,
            remote_ip: remote_ip.to_string(),
            interface: None,
            ifindex: None,
            overlay_path: Some(overlay_path.clone()),
            message: format!(
                "EasyTier 在线身份与虚拟地址校验通过（下层路径：{overlay_path}）；非 Linux 平台已跳过 iproute2 内核查表"
            ),
        }
    }
}

fn pairings_store_path() -> Result<PathBuf> {
    Ok(crate::platform::paths::require_local_app_data()?
        .join(crate::APP_NAME)
        .join("easytier_pairings.json"))
}

pub fn load_pairings() -> Vec<ApprovedPairing> {
    let Ok(path) = pairings_store_path() else {
        return Vec::new();
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return Vec::new();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

pub fn save_pairings(pairings: &[ApprovedPairing]) -> Result<()> {
    let path = pairings_store_path()?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).context("创建配对存储目录失败")?;
    }
    let tmp = path.with_extension("json.tmp");
    let body = serde_json::to_vec_pretty(pairings).context("序列化配对记录失败")?;
    std::fs::write(&tmp, body).context("写入临时配对文件失败")?;
    std::fs::rename(&tmp, &path).context("原子替换配对文件失败")?;
    Ok(())
}

pub fn upsert_pairing(mut list: Vec<ApprovedPairing>, item: ApprovedPairing) -> Result<Vec<ApprovedPairing>> {
    validate_token(&item.device_id)?;
    validate_token(&item.local_id)?;
    validate_token(&item.remote_id)?;
    ensure!(item.provider == "easytier", "仅支持 easytier 配对记录");
    let local_ip: Ipv4Addr = item.local_ip.parse().context("本地 IPv4 非法")?;
    let remote_ip: Ipv4Addr = item.remote_ip.parse().context("远端 IPv4 非法")?;
    ensure!(local_ip != remote_ip, "本地与远端 IP 不能相同");

    if let Some(existing) = list.iter_mut().find(|p| p.device_id == item.device_id) {
        *existing = item;
    } else {
        list.push(item);
    }
    save_pairings(&list)?;
    Ok(list)
}

pub fn remove_pairing(mut list: Vec<ApprovedPairing>, device_id: &str) -> Result<Vec<ApprovedPairing>> {
    list.retain(|p| p.device_id != device_id);
    save_pairings(&list)?;
    Ok(list)
}

fn spawn_oneshot<T, F>(name: &str, fut: F) -> io::Result<oneshot::Receiver<T>>
where
    T: Send + 'static,
    F: std::future::Future<Output = T> + Send + 'static,
{
    let (tx, rx) = oneshot::channel();
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                let _ = tx.send(rt.block_on(fut));
            }
        })?;
    Ok(rx)
}

fn config_store_path() -> Result<PathBuf> {
    Ok(crate::platform::paths::require_local_app_data()?
        .join(crate::APP_NAME)
        .join("easytier_manager.json"))
}

pub fn load_config() -> EasyTierConfig {
    let Ok(path) = config_store_path() else {
        return EasyTierConfig::default();
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return EasyTierConfig::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

pub fn save_config(config: &EasyTierConfig) -> Result<()> {
    // Validate RPC portals before persisting so broken addresses never lock the panel.
    let ext = validate_rpc_portal(&config.external_rpc)?;
    let mgd = validate_rpc_portal_with_default(&config.managed_rpc, DEFAULT_MANAGED_RPC_PORTAL)?;
    ensure!(
        ext != mgd,
        "内置实例 RPC 地址不能与本地已有实例 RPC 地址相同（{ext}）"
    );
    let path = config_store_path()?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).context("创建 EasyTier 配置目录失败")?;
    }
    let tmp = path.with_extension("json.tmp");
    let body = serde_json::to_vec_pretty(config).context("序列化 EasyTier 配置失败")?;
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
            .context("创建临时配置文件失败")?;
        file.write_all(&body).context("写入临时配置文件失败")?;
    }
    #[cfg(not(unix))]
    {
        std::fs::write(&tmp, &body).context("写入临时配置文件失败")?;
    }
    std::fs::rename(&tmp, &path).context("原子替换 EasyTier 配置文件失败")?;
    Ok(())
}

fn validate_rpc_portal_with_default(raw: &str, default_portal: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        validate_rpc_portal(default_portal)
    } else {
        validate_rpc_portal(trimmed)
    }
}

fn validate_ipv4_or_cidr(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    ensure!(
        !trimmed.starts_with('-') && !trimmed.chars().any(char::is_whitespace),
        "虚拟 IPv4 格式非法"
    );
    if let Some((ip_part, prefix_part)) = trimmed.split_once('/') {
        let ip: Ipv4Addr = ip_part.parse().context("虚拟 IPv4 地址格式无效")?;
        let prefix: u8 = prefix_part
            .parse()
            .context("CIDR 前缀长度必须为 8..=32")?;
        ensure!(
            (8..=32).contains(&prefix) && !ip.is_loopback() && !ip.is_unspecified(),
            "虚拟 IPv4/CIDR 必须为有效单播网段（前缀 8..=32）"
        );
        Ok(format!("{ip}/{prefix}"))
    } else {
        let ip: Ipv4Addr = trimmed.parse().context("虚拟 IPv4 地址格式无效")?;
        ensure!(
            !ip.is_loopback() && !ip.is_unspecified(),
            "虚拟 IPv4 必须为有效单播地址"
        );
        Ok(ip.to_string())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ManagedLaunchSpec {
    rpc_portal: String,
    args: Vec<String>,
    secret_env: Option<String>,
}

fn build_managed_launch_spec(config: &EasyTierConfig) -> Result<ManagedLaunchSpec> {
    let external_rpc = validate_rpc_portal(&config.external_rpc)?;
    let managed_rpc =
        validate_rpc_portal_with_default(&config.managed_rpc, DEFAULT_MANAGED_RPC_PORTAL)?;
    ensure!(
        external_rpc != managed_rpc,
        "内置实例 RPC（{managed_rpc}）不能与本地已有实例 RPC 相同"
    );

    let m = &config.managed;
    let mut args = vec![
        "--rpc-portal".to_owned(),
        managed_rpc.clone(),
        "--rpc-portal-whitelist".to_owned(),
        "127.0.0.1/32,::1/128".to_owned(),
    ];
    let mut secret_env = None;

    let cfg_path = m.config_file.trim();
    if !cfg_path.is_empty() {
        ensure!(
            !cfg_path.starts_with('-') && !cfg_path.chars().any(char::is_control),
            "配置文件路径非法"
        );
        let path = Path::new(cfg_path);
        ensure!(
            path.is_file(),
            "指定的 EasyTier 配置文件不存在或不是常规文件：{cfg_path}"
        );
        args.push("-c".to_owned());
        args.push(cfg_path.to_owned());
        if m.no_tun {
            args.push("--no-tun".to_owned());
        }
        return Ok(ManagedLaunchSpec {
            rpc_portal: managed_rpc,
            args,
            secret_env,
        });
    }

    let net_name = m.network_name.trim();
    ensure!(
        !net_name.is_empty()
            && net_name.len() <= 128
            && !net_name.starts_with('-')
            && !net_name
                .chars()
                .any(|c| c.is_whitespace() || c.is_control()),
        "内置实例需填写网络名称（或提供 TOML 配置文件路径）"
    );
    args.push("--network-name".to_owned());
    args.push(net_name.to_owned());

    let secret = m.network_secret.trim();
    if !secret.is_empty() {
        ensure!(
            secret.len() <= 256 && !secret.chars().any(char::is_control),
            "网络密钥包含非法控制字符或超过 256 字符"
        );
        secret_env = Some(secret.to_owned());
    }

    for peer in &m.peers {
        let trimmed = peer.trim();
        if trimmed.is_empty() {
            continue;
        }
        let valid = validate_connector_url(trimmed)?;
        args.push("-p".to_owned());
        args.push(valid);
    }

    if m.no_tun {
        args.push("--no-tun".to_owned());
    } else {
        let ip_raw = m.ipv4.trim();
        if !ip_raw.is_empty() {
            let valid_ip = validate_ipv4_or_cidr(ip_raw)?;
            args.push("-i".to_owned());
            args.push(valid_ip);
        } else if m.dhcp {
            args.push("-d".to_owned());
        }
    }

    if m.no_listener {
        args.push("--no-listener".to_owned());
    }

    let host = m.hostname.trim();
    if !host.is_empty() {
        ensure!(
            host.len() <= 64
                && !host.starts_with('-')
                && !host.chars().any(|c| c.is_whitespace() || c.is_control()),
            "自定义主机名格式非法"
        );
        args.push("--hostname".to_owned());
        args.push(host.to_owned());
    }

    let dev = m.dev_name.trim();
    if !dev.is_empty() && !m.no_tun {
        ensure!(
            dev.len() <= 15
                && !dev.starts_with('-')
                && dev
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')),
            "自定义网卡名仅允许 1..15 位字母、数字、_ 或 -"
        );
        args.push("--dev-name".to_owned());
        args.push(dev.to_owned());
    }

    Ok(ManagedLaunchSpec {
        rpc_portal: managed_rpc,
        args,
        secret_env,
    })
}

struct ManagedSupervisor {
    child: Option<std::process::Child>,
    rpc_portal: String,
    launch_spec: Option<ManagedLaunchSpec>,
    last_error: Option<String>,
    logs: Arc<Mutex<VecDeque<String>>>,
}

impl Default for ManagedSupervisor {
    fn default() -> Self {
        Self {
            child: None,
            rpc_portal: DEFAULT_MANAGED_RPC_PORTAL.to_owned(),
            launch_spec: None,
            last_error: None,
            logs: Arc::new(Mutex::new(VecDeque::with_capacity(MANAGED_LOG_CAPACITY))),
        }
    }
}

impl ManagedSupervisor {
    fn refresh_exit_state(&mut self) {
        if let Some(child) = self.child.as_mut() {
            match child.try_wait() {
                Ok(Some(status)) => {
                    self.child = None;
                    let hint = self
                        .logs
                        .lock()
                        .ok()
                        .and_then(|q| q.back().cloned())
                        .unwrap_or_default();
                    self.last_error = Some(if hint.is_empty() {
                        format!("内置 easytier-core 已退出（{status}）")
                    } else {
                        format!("内置 easytier-core 已退出（{status}）：{hint}")
                    });
                }
                Ok(None) => {}
                Err(err) => {
                    self.child = None;
                    self.last_error = Some(format!("检查内置进程状态失败：{err}"));
                }
            }
        }
    }

    fn status(&mut self, config: &EasyTierConfig) -> ManagedStatus {
        self.refresh_exit_state();
        let pid = self.child.as_ref().map(std::process::Child::id);
        let rpc_portal = if self.child.is_some() {
            self.rpc_portal.clone()
        } else {
            validate_rpc_portal_with_default(&config.managed_rpc, DEFAULT_MANAGED_RPC_PORTAL)
                .unwrap_or_else(|_| DEFAULT_MANAGED_RPC_PORTAL.to_owned())
        };
        let recent_logs = self
            .logs
            .lock()
            .map(|q| q.iter().cloned().collect())
            .unwrap_or_default();
        ManagedStatus {
            running: pid.is_some(),
            pid,
            core_installed: trusted_system_binary("easytier-core").is_some(),
            configured: config.managed.is_configured(),
            rpc_portal,
            last_error: self.last_error.clone(),
            recent_logs,
        }
    }

    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.launch_spec = None;
    }
}

static SUPERVISOR: OnceLock<Mutex<ManagedSupervisor>> = OnceLock::new();

fn supervisor() -> &'static Mutex<ManagedSupervisor> {
    SUPERVISOR.get_or_init(|| Mutex::new(ManagedSupervisor::default()))
}

fn push_managed_log(logs: &Arc<Mutex<VecDeque<String>>>, line: String, secret: Option<&str>) {
    let mut clean = sanitize_text(&line, 240);
    if let Some(sec) = secret
        && !sec.is_empty()
    {
        clean = clean.replace(sec, "***");
    }
    if clean.is_empty() {
        return;
    }
    if let Ok(mut guard) = logs.lock() {
        while guard.len() >= MANAGED_LOG_CAPACITY {
            guard.pop_front();
        }
        guard.push_back(clean);
    }
}

fn spawn_log_drain<R: io::Read + Send + 'static>(
    reader: R,
    prefix: &'static str,
    logs: Arc<Mutex<VecDeque<String>>>,
    secret: Option<String>,
) {
    let _ = std::thread::Builder::new()
        .name(format!("easytier-core-{prefix}"))
        .spawn(move || {
            let buf = BufReader::new(reader);
            for line in buf.lines().map_while(Result::ok) {
                push_managed_log(&logs, format!("[{prefix}] {line}"), secret.as_deref());
            }
        });
}

fn loopback_port_listening(rpc_portal: &str) -> bool {
    let Ok(addr) = rpc_portal.parse::<SocketAddr>() else {
        return false;
    };
    if !addr.ip().is_loopback() {
        return false;
    }
    std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(80)).is_ok()
}

pub fn current_managed_status(config: &EasyTierConfig) -> ManagedStatus {
    let mut guard = supervisor()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.status(config)
}

pub fn start_managed(config: &EasyTierConfig) -> Result<ManagedStatus> {
    let spec = build_managed_launch_spec(config)?;
    let core_bin = trusted_system_binary("easytier-core")
        .with_context(|| missing_binary_message("easytier-core"))?;

    {
        let mut guard = supervisor()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.refresh_exit_state();
        if guard.child.is_some() && guard.launch_spec.as_ref() == Some(&spec) {
            return Ok(guard.status(config));
        }
        guard.stop();
        guard.last_error = None;
        if let Ok(mut q) = guard.logs.lock() {
            q.clear();
        }
    }

    let working_dir = core_bin
        .parent()
        .context("expected an absolute easytier-core binary path")?;
    let mut cmd = std::process::Command::new(&core_bin);
    cmd.current_dir(working_dir)
        .args(&spec.args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(target_os = "linux")]
    {
        cmd.env_clear()
            .env("LANG", "C")
            .env("LC_ALL", "C")
            .env("PATH", "/usr/bin:/usr/sbin");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    if let Some(secret) = &spec.secret_env {
        cmd.env("ET_NETWORK_SECRET", secret);
    }

    let mut child = cmd.spawn().context("启动内置 easytier-core 失败")?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let logs = {
        let mut guard = supervisor()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.rpc_portal = spec.rpc_portal.clone();
        guard.launch_spec = Some(spec.clone());
        guard.child = Some(child);
        guard.logs.clone()
    };

    if let Some(out) = stdout {
        spawn_log_drain(out, "out", logs.clone(), spec.secret_env.clone());
    }
    if let Some(err) = stderr {
        spawn_log_drain(err, "err", logs.clone(), spec.secret_env.clone());
    }

    // Brief bounded readiness poll: detect immediate startup crashes (e.g. missing CAP_NET_ADMIN for TUN)
    // or wait until the loopback RPC portal begins listening.
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(100));
        {
            let mut guard = supervisor()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.refresh_exit_state();
            if guard.child.is_none() {
                let err_msg = guard
                    .last_error
                    .clone()
                    .unwrap_or_else(|| "内置 easytier-core 启动后立即退出".into());
                bail!("{err_msg}");
            }
        }
        if loopback_port_listening(&spec.rpc_portal) {
            break;
        }
    }

    Ok(current_managed_status(config))
}

pub fn stop_managed() {
    let mut guard = supervisor()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.stop();
    guard.last_error = None;
}

/// Priority-aware snapshot resolution:
/// - `Auto`: prefer an already-running local EasyTier daemon first; only if
///   unreachable/inactive, use or spawn the built-in managed instance.
/// - `ExternalOnly`: strictly inspect the local external daemon, never spawn.
/// - `ManagedOnly`: strictly use the built-in managed instance (auto-start if configured).
pub async fn resolve_and_fetch_snapshot(config: &EasyTierConfig) -> EasyTierSnapshot {
    let external_rpc = validate_rpc_portal(&config.external_rpc)
        .unwrap_or_else(|_| DEFAULT_RPC_PORTAL.to_owned());
    let managed_rpc =
        validate_rpc_portal_with_default(&config.managed_rpc, DEFAULT_MANAGED_RPC_PORTAL)
            .unwrap_or_else(|_| DEFAULT_MANAGED_RPC_PORTAL.to_owned());

    match config.mode {
        EasyTierSourceMode::ExternalOnly => {
            let mut snap = fetch_snapshot(&external_rpc).await;
            snap.mode = config.mode;
            snap.external_rpc = external_rpc;
            snap.managed_rpc = managed_rpc;
            snap.external_reachable = snap.state == EasyTierState::Ready;
            snap.active_source = if snap.external_reachable {
                ActiveSource::External
            } else {
                ActiveSource::None
            };
            snap.managed_status = current_managed_status(config);
            snap
        }
        EasyTierSourceMode::ManagedOnly => {
            let external_reachable = loopback_port_listening(&external_rpc);
            let mut managed_status = current_managed_status(config);
            let mut start_err = None;
            if !managed_status.running && config.managed.is_configured() {
                match start_managed(config) {
                    Ok(st) => managed_status = st,
                    Err(err) => {
                        start_err = Some(err.to_string());
                        managed_status = current_managed_status(config);
                    }
                }
            }
            if managed_status.running {
                let mut snap = fetch_snapshot(&managed_status.rpc_portal).await;
                snap.mode = config.mode;
                snap.external_rpc = external_rpc;
                snap.managed_rpc = managed_rpc;
                snap.external_reachable = external_reachable;
                snap.managed_status = current_managed_status(config);
                snap.active_source = if snap.state == EasyTierState::Ready {
                    ActiveSource::Managed
                } else {
                    ActiveSource::None
                };
                if external_reachable {
                    snap.fallback_note = Some(
                        "检测到本地已有 EasyTier 正在运行，当前按手动设置固定使用「内置拉起实例」"
                            .into(),
                    );
                }
                snap
            } else {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                EasyTierSnapshot {
                    mode: config.mode,
                    active_source: ActiveSource::None,
                    external_rpc,
                    external_reachable,
                    managed_rpc: managed_rpc.clone(),
                    managed_status,
                    rpc_portal: managed_rpc,
                    state: if start_err.is_some() {
                        EasyTierState::Unreachable
                    } else {
                        EasyTierState::Inactive
                    },
                    error: start_err.or_else(|| {
                        Some("当前处于「内置拉起」模式，请先在「内置实例」页签配置网络参数或点击启动".into())
                    }),
                    fetched_epoch_secs: now,
                    ..Default::default()
                }
            }
        }
        EasyTierSourceMode::Auto => {
            // Step 1: Always prefer an existing local EasyTier daemon.
            let mut ext_snap = fetch_snapshot(&external_rpc).await;
            if ext_snap.state == EasyTierState::Ready {
                ext_snap.mode = config.mode;
                ext_snap.active_source = ActiveSource::External;
                ext_snap.external_rpc = external_rpc;
                ext_snap.external_reachable = true;
                ext_snap.managed_rpc = managed_rpc;
                ext_snap.managed_status = current_managed_status(config);
                return ext_snap;
            }

            // Step 2: Existing local daemon unavailable -> fall back to managed instance.
            let mut managed_status = current_managed_status(config);
            let mut auto_started = false;
            if !managed_status.running && config.managed.is_configured() && managed_status.core_installed
            {
                match start_managed(config) {
                    Ok(st) => {
                        managed_status = st;
                        auto_started = true;
                    }
                    Err(err) => {
                        ext_snap.mode = config.mode;
                        ext_snap.active_source = ActiveSource::None;
                        ext_snap.external_rpc = external_rpc;
                        ext_snap.external_reachable = false;
                        ext_snap.managed_rpc = managed_rpc;
                        ext_snap.managed_status = current_managed_status(config);
                        ext_snap.fallback_note = Some(format!(
                            "本地已有 EasyTier 不可达，尝试自动拉起内置实例失败：{err}"
                        ));
                        return ext_snap;
                    }
                }
            }

            if managed_status.running {
                let mut mgd_snap = fetch_snapshot(&managed_status.rpc_portal).await;
                mgd_snap.mode = config.mode;
                mgd_snap.external_rpc = external_rpc;
                mgd_snap.external_reachable = false;
                mgd_snap.managed_rpc = managed_rpc;
                mgd_snap.managed_status = current_managed_status(config);
                mgd_snap.active_source = if mgd_snap.state == EasyTierState::Ready {
                    ActiveSource::Managed
                } else {
                    ActiveSource::None
                };
                mgd_snap.fallback_note = Some(if auto_started {
                    "本地已有 EasyTier 未运行，已自动拉起并切换至内置实例".into()
                } else {
                    "本地已有 EasyTier 未运行，已自动回退到正在运行的内置实例".into()
                });
                return mgd_snap;
            }

            ext_snap.mode = config.mode;
            ext_snap.active_source = ActiveSource::None;
            ext_snap.external_rpc = external_rpc;
            ext_snap.external_reachable = false;
            ext_snap.managed_rpc = managed_rpc;
            ext_snap.managed_status = managed_status;
            ext_snap.fallback_note = Some(
                "未检测到运行中的本地 EasyTier；可在「内置实例」页签配置参数以启用自动回退拉起"
                    .into(),
            );
            ext_snap
        }
    }
}

pub fn request_resolved_snapshot(
    config: EasyTierConfig,
) -> io::Result<oneshot::Receiver<EasyTierSnapshot>> {
    spawn_oneshot("easytier-resolve-snapshot", async move {
        resolve_and_fetch_snapshot(&config).await
    })
}

pub fn request_start_managed(
    config: EasyTierConfig,
) -> io::Result<oneshot::Receiver<Result<EasyTierSnapshot>>> {
    spawn_oneshot("easytier-start-managed", async move {
        start_managed(&config)?;
        Ok(resolve_and_fetch_snapshot(&config).await)
    })
}

pub fn request_stop_managed(
    config: EasyTierConfig,
) -> io::Result<oneshot::Receiver<EasyTierSnapshot>> {
    spawn_oneshot("easytier-stop-managed", async move {
        stop_managed();
        resolve_and_fetch_snapshot(&config).await
    })
}

pub fn request_route_preflight(
    rpc_portal: String,
    pairing: ApprovedPairing,
) -> io::Result<oneshot::Receiver<PreflightOutcome>> {
    spawn_oneshot("easytier-preflight", async move {
        run_route_preflight(&rpc_portal, &pairing).await
    })
}

pub fn request_connector_mutation(
    rpc_portal: String,
    add: bool,
    url: String,
) -> io::Result<oneshot::Receiver<Result<String>>> {
    spawn_oneshot("easytier-connector", async move {
        let rpc = validate_rpc_portal(&rpc_portal)?;
        let clean_url = validate_connector_url(&url)?;
        let cli = trusted_system_binary("easytier-cli")
            .with_context(|| missing_binary_message("easytier-cli"))?;
        let verb = if add { "add" } else { "remove" };
        run_bounded(&cli, &["--rpc-portal", &rpc, "connector", verb, &clean_url]).await?;
        Ok(if add {
            format!("已添加连接器：{clean_url}")
        } else {
            format!("已移除连接器：{clean_url}")
        })
    })
}

pub fn request_port_forward_mutation(
    rpc_portal: String,
    add: bool,
    proto: String,
    bind_addr: String,
    dst_addr: String,
) -> io::Result<oneshot::Receiver<Result<String>>> {
    spawn_oneshot("easytier-port-forward", async move {
        let rpc = validate_rpc_portal(&rpc_portal)?;
        let (p, bind, dst) = validate_port_forward_args(&proto, &bind_addr, &dst_addr)?;
        let cli = trusted_system_binary("easytier-cli")
            .with_context(|| missing_binary_message("easytier-cli"))?;
        if add {
            run_bounded(
                &cli,
                &["--rpc-portal", &rpc, "port-forward", "add", &p, &bind, &dst],
            )
            .await?;
            Ok(format!("已添加端口转发：{p} {bind} -> {dst}"))
        } else {
            run_bounded(
                &cli,
                &[
                    "--rpc-portal",
                    &rpc,
                    "port-forward",
                    "remove",
                    &p,
                    &bind,
                    &dst,
                ],
            )
            .await?;
            Ok(format!("已移除端口转发：{p} {bind} -> {dst}"))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rpc_portal_rejects_non_loopback_and_flags() {
        assert_eq!(validate_rpc_portal("").unwrap(), "127.0.0.1:15888");
        assert_eq!(
            validate_rpc_portal("127.0.0.1:15889").unwrap(),
            "127.0.0.1:15889"
        );
        assert_eq!(
            validate_rpc_portal("localhost:15888").unwrap(),
            "127.0.0.1:15888"
        );
        assert!(validate_rpc_portal("[::1]:15888").is_ok());
        assert!(validate_rpc_portal("10.144.144.254:15888").is_err());
        assert!(validate_rpc_portal("0.0.0.0:15888").is_err());
        assert!(validate_rpc_portal("--help").is_err());
    }

    #[test]
    fn connector_url_validation_blocks_injection() {
        assert!(validate_connector_url("tcp://192.0.2.10:11010").is_ok());
        assert!(validate_connector_url("quic://198.51.100.4:11012").is_ok());
        assert!(validate_connector_url("--rpc-portal").is_err());
        assert!(validate_connector_url("ftp://192.0.2.10").is_err());
        assert!(validate_connector_url("tcp://192.0.2.10 11010").is_err());
    }

    #[test]
    fn managed_launch_spec_isolates_rpc_and_secret() {
        let mut cfg = EasyTierConfig::default();
        cfg.managed.network_name = "team-mesh".into();
        cfg.managed.network_secret = "TOP_SECRET_VALUE".into();
        cfg.managed.peers = vec!["tcp://192.0.2.10:11010".into()];
        cfg.managed.no_tun = true;
        cfg.managed.hostname = "steve-managed".into();

        let spec = build_managed_launch_spec(&cfg).unwrap();
        assert_eq!(spec.rpc_portal, DEFAULT_MANAGED_RPC_PORTAL);
        assert_eq!(spec.secret_env.as_deref(), Some("TOP_SECRET_VALUE"));
        assert!(!spec.args.iter().any(|a| a.contains("TOP_SECRET_VALUE")));
        assert!(spec.args.contains(&"--no-tun".to_owned()));
        assert!(spec.args.contains(&"--network-name".to_owned()));
        assert!(spec.args.contains(&"127.0.0.1/32,::1/128".to_owned()));

        // Colliding RPC with external instance must be refused.
        let mut collide = cfg.clone();
        collide.managed_rpc = collide.external_rpc.clone();
        assert!(build_managed_launch_spec(&collide).is_err());

        // Invalid IPv4 CIDR must be refused when TUN is enabled.
        let mut bad_ip = cfg;
        bad_ip.managed.no_tun = false;
        bad_ip.managed.ipv4 = "127.0.0.1/24".into();
        assert!(build_managed_launch_spec(&bad_ip).is_err());
    }

    #[test]
    fn managed_log_redacts_network_secret() {
        let logs = Arc::new(Mutex::new(VecDeque::new()));
        push_managed_log(
            &logs,
            "connected using secret MY_SECRET_123 ok".into(),
            Some("MY_SECRET_123"),
        );
        let stored = logs.lock().unwrap();
        assert_eq!(stored.len(), 1);
        assert!(!stored[0].contains("MY_SECRET_123"));
        assert!(stored[0].contains("***"));
    }

    #[test]
    fn launch_button_hidden_when_local_external_instance_is_running() {
        // Initial idle state before first probe finishes: never flash launch button.
        let idle = EasyTierSnapshot {
            mode: EasyTierSourceMode::Auto,
            state: EasyTierState::Idle,
            external_reachable: false,
            ..Default::default()
        };
        assert!(!idle.show_header_launch_button());
        assert!(!idle.show_managed_tab_launch_button());

        // Local external daemon running in Auto mode: hide both header and tab launch buttons.
        let ext_running_auto = EasyTierSnapshot {
            mode: EasyTierSourceMode::Auto,
            active_source: ActiveSource::External,
            state: EasyTierState::Ready,
            external_reachable: true,
            ..Default::default()
        };
        assert!(!ext_running_auto.show_header_launch_button());
        assert!(!ext_running_auto.show_managed_tab_launch_button());

        // Local external daemon NOT running in Auto mode: show launch buttons.
        let ext_down_auto = EasyTierSnapshot {
            mode: EasyTierSourceMode::Auto,
            active_source: ActiveSource::None,
            state: EasyTierState::Unreachable,
            external_reachable: false,
            ..Default::default()
        };
        assert!(ext_down_auto.show_header_launch_button());
        assert!(ext_down_auto.show_managed_tab_launch_button());

        // ExternalOnly mode never shows launch buttons or managed settings,
        // and hides the managed status chip unless a managed process is still running.
        let ext_down_only = EasyTierSnapshot {
            mode: EasyTierSourceMode::ExternalOnly,
            state: EasyTierState::Unreachable,
            external_reachable: false,
            ..Default::default()
        };
        assert!(!ext_down_only.show_header_launch_button());
        assert!(!ext_down_only.show_managed_tab_launch_button());
        assert!(!EasyTierSourceMode::ExternalOnly.shows_managed_settings());
        assert!(EasyTierSourceMode::Auto.shows_managed_settings());
        assert!(EasyTierSourceMode::ManagedOnly.shows_managed_settings());
        assert!(!ext_down_only.show_managed_status_chip(EasyTierSourceMode::ExternalOnly));
        assert!(ext_down_only.show_managed_status_chip(EasyTierSourceMode::Auto));

        let mut ext_only_with_leftover = ext_down_only;
        ext_only_with_leftover.managed_status.running = true;
        assert!(ext_only_with_leftover.show_managed_status_chip(EasyTierSourceMode::ExternalOnly));

        // ManagedOnly manual override while local daemon is running: header stays clean,
        // while Managed tab still permits explicit start.
        let manual_managed = EasyTierSnapshot {
            mode: EasyTierSourceMode::ManagedOnly,
            state: EasyTierState::Inactive,
            external_reachable: true,
            ..Default::default()
        };
        assert!(!manual_managed.show_header_launch_button());
        assert!(manual_managed.show_managed_tab_launch_button());
    }

    #[test]
    fn node_info_strips_network_secret() {
        let sample = br#"{
            "peer_id": 516926941,
            "ipv4_addr": "10.144.144.206/24",
            "hostname": "steve2go",
            "inst_id": "abc-123",
            "version": "2.6.4",
            "stun_info": { "udp_nat_type": 6, "tcp_nat_type": 5 },
            "listeners": ["ring://abc-123"],
            "config": "instance_name = \"gcloud-relay-client\"\n[network_identity]\nnetwork_name = \"gcloud-relay\"\nnetwork_secret = \"SUPER_SECRET_DO_NOT_EXPOSE\"\n[flags]\ndev_name = \"etgcloud0\"\n"
        }"#;
        let info = parse_node_info(sample).unwrap();
        assert_eq!(info.network_name, "gcloud-relay");
        assert_eq!(info.instance_name, "gcloud-relay-client");
        assert_eq!(info.dev_name, "etgcloud0");
        assert_eq!(info.udp_nat_type, "Symmetric");
        assert_eq!(info.tcp_nat_type, "PortRestricted");
        assert_eq!(info.ipv4, "10.144.144.206");
        let debug_repr = format!("{info:?}");
        assert!(!debug_repr.contains("SUPER_SECRET_DO_NOT_EXPOSE"));
    }

    #[test]
    fn pairing_drift_detects_peer_id_rotation_and_ambiguity() {
        let mut snap = EasyTierSnapshot {
            rpc_portal: DEFAULT_RPC_PORTAL.into(),
            state: EasyTierState::Ready,
            node: Some(LocalNodeInfo {
                peer_id: "100".into(),
                ipv4: "10.144.144.206".into(),
                ..Default::default()
            }),
            peers: vec![PeerEntry {
                id: "200".into(),
                hostname: "sakura".into(),
                ipv4: "10.144.144.254".into(),
                cidr: "10.144.144.254/24".into(),
                cost: "p2p".into(),
                path: OverlayPath::Direct,
                lat_ms: Some(0.64),
                lat_label: "0.6 ms".into(),
                loss_rate: "0.0%".into(),
                rx_bytes: "1 MB".into(),
                tx_bytes: "2 MB".into(),
                tunnel_proto: "tcp".into(),
                nat_type: "Symmetric".into(),
                version: "2.7.1".into(),
                next_hop_hostname: "sakura".into(),
                next_hop_ipv4: "10.144.144.254/24".into(),
                path_len: Some(1),
                path_latency: Some(1),
            }],
            ..Default::default()
        };
        let pairing = ApprovedPairing {
            device_id: "UU-1".into(),
            provider: "easytier".into(),
            local_id: "100".into(),
            local_ip: "10.144.144.206".into(),
            remote_id: "200".into(),
            remote_ip: "10.144.144.254".into(),
            device_label: "sakura".into(),
            peer_hostname: "sakura".into(),
        };
        assert!(matches!(
            evaluate_pairing_drift(&snap, &pairing),
            PairingDrift::Ready { .. }
        ));

        snap.peers[0].id = "201".into();
        assert!(matches!(
            evaluate_pairing_drift(&snap, &pairing),
            PairingDrift::Drifted(_)
        ));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn kernel_interface_and_route_matching_is_strict() {
        let links = br#"[{"ifindex":5,"ifname":"etgcloud0","mtu":1360,"flags":["UP"],"addr_info":[{"local":"10.144.144.206"}]}]"#;
        let iface = find_unique_active_interface(Ipv4Addr::new(10, 144, 144, 206), links).unwrap();
        assert_eq!(iface.ifname, "etgcloud0");
        assert_eq!(iface.ifindex, 5);

        let route_ok = br#"[{"dst":"10.144.144.254","dev":"etgcloud0","from":"10.144.144.206"}]"#;
        assert!(
            verify_kernel_route_json(
                Ipv4Addr::new(10, 144, 144, 206),
                Ipv4Addr::new(10, 144, 144, 254),
                "etgcloud0",
                route_ok
            )
            .is_ok()
        );
        let route_wrong_dev = br#"[{"dst":"10.144.144.254","dev":"wlan0","from":"10.144.144.206"}]"#;
        assert!(
            verify_kernel_route_json(
                Ipv4Addr::new(10, 144, 144, 206),
                Ipv4Addr::new(10, 144, 144, 254),
                "etgcloud0",
                route_wrong_dev
            )
            .is_err()
        );
    }
}
