//! Read-only local overlay status. These are provider-reported peer paths,
//! never the route of an OpenUUYC session.
use std::{io, net::IpAddr, path::PathBuf, process::Stdio, time::Duration};

use serde::{Deserialize, Serialize};
use tokio::{io::AsyncReadExt, process::Command, sync::oneshot};

const MAX_JSON: u64 = 1 << 20;
const QUERY_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Path {
    Direct,
    Relay,
    PeerRelay,
    Idle,
    Unknown,
}
impl Path {
    pub fn label(self) -> &'static str {
        match self {
            Self::Direct => "直连",
            Self::Relay => "中继",
            Self::PeerRelay => "对等节点中继",
            Self::Idle => "未活跃",
            Self::Unknown => "未知",
        }
    }
}

#[derive(Serialize)]
pub struct Peer {
    pub name: String,
    pub ips: Vec<IpAddr>,
    pub path: Path,
}
impl Peer {
    pub fn label(&self) -> String {
        let addresses = self
            .ips
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        match (self.name.is_empty(), addresses.is_empty()) {
            (true, true) => "未命名节点".into(),
            (true, false) => addresses,
            (false, true) => self.name.clone(),
            (false, false) => format!("{} ({addresses})", self.name),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Ready,
    Unavailable,
    Inactive,
    Unreachable,
    Unknown,
}

#[derive(Serialize)]
pub struct Provider {
    pub name: &'static str,
    pub state: State,
    pub local_ips: Vec<IpAddr>,
    pub peers: Vec<Peer>,
}
impl Provider {
    fn new(name: &'static str, state: State) -> Self {
        Self {
            name,
            state,
            local_ips: vec![],
            peers: vec![],
        }
    }
    pub fn label(&self) -> String {
        match self.state {
            State::Ready => {
                let direct = self.peers.iter().filter(|p| p.path == Path::Direct).count();
                let relayed = self
                    .peers
                    .iter()
                    .filter(|p| matches!(p.path, Path::Relay | Path::PeerRelay))
                    .count();
                format!(
                    "{}：{} 节点 · {} 直连 · {} 中继",
                    self.name,
                    self.peers.len(),
                    direct,
                    relayed
                )
            }
            state => format!(
                "{}：{}",
                self.name,
                match state {
                    State::Unavailable => "未找到系统安装的 CLI",
                    State::Inactive => "网络未启用",
                    State::Unreachable => "本地服务无法查询",
                    _ => "状态未知",
                }
            ),
        }
    }
}
pub type Snapshot = [Provider; 2];

#[derive(Clone, Copy)]
enum Tool {
    EasyTier,
    Tailscale,
}
impl Tool {
    fn name(self) -> &'static str {
        match self {
            Self::EasyTier => "EasyTier",
            Self::Tailscale => "Tailscale",
        }
    }
    fn args(self) -> &'static [&'static str] {
        match self {
            // Explicit loopback portal, not a configurable remote address.
            Self::EasyTier => &[
                "--rpc-portal",
                "127.0.0.1:15888",
                "--output",
                "json",
                "peer",
                "list",
            ],
            Self::Tailscale => &["status", "--json"],
        }
    }
    fn executable(self) -> Option<PathBuf> {
        // Never run a program found in PATH, the working directory, or an
        // app-supplied setting. Restrict to system installation locations.
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::MetadataExt;
            let name = match self {
                Self::EasyTier => "easytier-cli",
                Self::Tailscale => "tailscale",
            };
            ["/usr/bin", "/usr/sbin"].into_iter().find_map(|prefix| {
                let resolved = PathBuf::from(prefix).join(name).canonicalize().ok()?;
                let metadata = resolved.metadata().ok()?;
                (resolved.parent().is_some_and(|dir| {
                    dir == std::path::Path::new("/usr/bin")
                        || dir == std::path::Path::new("/usr/sbin")
                }) && metadata.is_file()
                    && metadata.uid() == 0
                    && metadata.mode() & 0o022 == 0
                    && metadata.mode() & 0o111 != 0)
                    .then_some(resolved)
            })
        }
        #[cfg(windows)]
        {
            // Use the installer-managed Program Files tree, not PATH or
            // user-controlled portable binaries. A redirected installation
            // outside this tree is intentionally not auto-discovered.
            use windows::Win32::{
                System::Com::CoTaskMemFree,
                UI::Shell::{FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, SHGetKnownFolderPath},
            };
            // The shell API returns a CoTaskMem-allocated UTF-16 string.
            let reported = unsafe {
                let raw =
                    SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, None).ok()?;
                let text = raw.to_string();
                CoTaskMemFree(Some(raw.0.cast()));
                text.ok()?
            };
            // Do not execute a redirected UNC location.
            if reported.as_bytes().get(1) != Some(&b':') {
                return None;
            }
            let root = PathBuf::from(reported).canonicalize().ok()?;
            let suffix = match self {
                Self::EasyTier => r"EasyTier\easytier-cli.exe",
                Self::Tailscale => r"Tailscale\tailscale.exe",
            };
            let resolved = root.join(suffix).canonicalize().ok()?;
            (resolved.starts_with(&root) && resolved.is_file()).then_some(resolved)
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            None
        }
    }
}

fn display_name(raw: &str) -> String {
    raw.chars()
        .filter(|&ch| {
            !ch.is_control() && !matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(96)
        .collect()
}

#[derive(Deserialize)]
struct EasyPeer {
    hostname: String,
    ipv4: String,
    cost: String,
}

#[derive(Deserialize)]
struct EasyInstance {
    result: Vec<EasyPeer>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum EasyJson {
    One(Vec<EasyPeer>),
    Multiple(Vec<EasyInstance>),
}

fn parse_easytier(body: &[u8]) -> serde_json::Result<Provider> {
    let mut report = Provider::new("EasyTier", State::Inactive);
    let rows: Vec<_> = match serde_json::from_slice(body)? {
        EasyJson::One(rows) => rows,
        EasyJson::Multiple(instances) => instances.into_iter().flat_map(|i| i.result).collect(),
    };
    if !rows.is_empty() {
        report.state = State::Ready;
    }
    for row in rows {
        let ips: Vec<IpAddr> = row.ipv4.parse().ok().into_iter().collect();
        if row.cost.eq_ignore_ascii_case("local") {
            report.local_ips.extend(ips);
            continue;
        }
        let path = match row.cost.to_ascii_lowercase().as_str() {
            "p2p" | "direct" => Path::Direct,
            "relay" => Path::Relay,
            cost if cost
                .strip_prefix("relay(")
                .and_then(|hops| hops.strip_suffix(')'))
                .and_then(|hops| hops.parse::<u32>().ok())
                .is_some_and(|hops| hops > 1) =>
            {
                Path::Relay
            }
            _ => Path::Unknown,
        };
        report.peers.push(Peer {
            name: display_name(&row.hostname),
            ips,
            path,
        });
    }
    Ok(report)
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct TsJson {
    backend_state: String,
    #[serde(rename = "TailscaleIPs")]
    tailscale_ips: Option<Vec<IpAddr>>,
    peer: Option<std::collections::BTreeMap<String, TsPeer>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct TsPeer {
    host_name: String,
    #[serde(rename = "TailscaleIPs")]
    tailscale_ips: Option<Vec<IpAddr>>,
    #[serde(default)]
    active: bool,
    #[serde(default)]
    online: bool,
    #[serde(default)]
    cur_addr: String,
    #[serde(default)]
    relay: String,
    #[serde(default)]
    peer_relay: String,
}

fn parse_tailscale(body: &[u8]) -> serde_json::Result<Provider> {
    let input: TsJson = serde_json::from_slice(body)?;
    let state = match input.backend_state.as_str() {
        "Running" => State::Ready,
        "NoState" | "NeedsLogin" | "NeedsMachineAuth" | "Stopped" | "Starting" => State::Inactive,
        _ => State::Unknown,
    };
    let mut report = Provider::new("Tailscale", state);
    if state != State::Ready {
        return Ok(report);
    }
    report.local_ips = input.tailscale_ips.unwrap_or_default();
    for p in input.peer.unwrap_or_default().into_values() {
        // Relay is also populated for idle peers as the preferred DERP
        // region. Only an active peer path is a current provider reading.
        let path = if !p.active || !p.online {
            Path::Idle
        } else if !p.cur_addr.is_empty() {
            Path::Direct
        } else if !p.peer_relay.is_empty() {
            Path::PeerRelay
        } else if !p.relay.is_empty() {
            Path::Relay
        } else {
            Path::Unknown
        };
        report.peers.push(Peer {
            name: display_name(&p.host_name),
            ips: p.tailscale_ips.unwrap_or_default(),
            path,
        });
    }
    Ok(report)
}

async fn bounded_stdout(exe: PathBuf, args: &[&str]) -> io::Result<Vec<u8>> {
    let working_dir = exe
        .parent()
        .ok_or_else(|| io::Error::other("expected an absolute CLI path"))?;
    let mut cmd = Command::new(&exe);
    cmd.current_dir(working_dir)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    let mut child = cmd.spawn()?;
    let mut stdout = child
        .stdout
        .take()
        .expect("piped stdout")
        .take(MAX_JSON + 1);
    tokio::time::timeout(QUERY_TIMEOUT, async {
        let mut body = vec![];
        stdout.read_to_end(&mut body).await?;
        if body.len() as u64 > MAX_JSON {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "overlay status too large",
            ));
        }
        if child.wait().await?.success() {
            Ok(body)
        } else {
            Err(io::Error::other("overlay CLI failed"))
        }
    })
    .await
    .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "overlay status timed out"))?
}

async fn probe(tool: Tool) -> Provider {
    let Some(path) = tool.executable() else {
        return Provider::new(tool.name(), State::Unavailable);
    };
    let body = match bounded_stdout(path, tool.args()).await {
        Ok(body) => body,
        Err(error) if error.kind() == io::ErrorKind::InvalidData => {
            return Provider::new(tool.name(), State::Unknown);
        }
        Err(_) => return Provider::new(tool.name(), State::Unreachable),
    };
    match tool {
        Tool::EasyTier => parse_easytier(&body),
        Tool::Tailscale => parse_tailscale(&body),
    }
    .unwrap_or_else(|_| Provider::new(tool.name(), State::Unknown))
}

pub async fn snapshot() -> Snapshot {
    let (a, b) = tokio::join!(probe(Tool::EasyTier), probe(Tool::Tailscale));
    [a, b]
}

pub(crate) fn view_lines(snapshot: &Snapshot) -> Vec<String> {
    const PEERS_PER_PROVIDER: usize = 20;
    let mut lines = vec![];
    for provider in snapshot {
        lines.push(provider.label());
        lines.extend(
            provider
                .peers
                .iter()
                .take(PEERS_PER_PROVIDER)
                .map(|p| format!("　{} · {}", p.label(), p.path.label())),
        );
        let more = provider.peers.len().saturating_sub(PEERS_PER_PROVIDER);
        if more > 0 {
            lines.push(format!(
                "　另有 {more} 个节点，可用 OpenUUYC overlay-status 查看"
            ));
        }
    }
    lines
}

/// Run a bounded query on a dedicated thread, not the UI scheduler. The
/// caller keeps one receiver at a time so fast clicks cannot spawn more probes.
pub(crate) fn request() -> io::Result<oneshot::Receiver<Snapshot>> {
    let (tx, rx) = oneshot::channel();
    std::thread::Builder::new()
        .name("overlay-status".into())
        .spawn(move || {
            if let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                let _ = tx.send(runtime.block_on(snapshot()));
            }
        })?;
    Ok(rx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tailscale_classifies_only_active_online_peers() {
        let r = parse_tailscale(br#"{"BackendState":"Running","TailscaleIPs":["100.64.0.1"],"Peer":{
          "a":{"HostName":"a","Online":true,"Active":true,"CurAddr":"203.0.113.2:41641","Relay":"ord"},
          "b":{"HostName":"b","Online":true,"Active":false,"Relay":"sea"},
          "c":{"HostName":"c","Online":true,"Active":true,"PeerRelay":"100.64.0.3:4000:vni:1","Relay":"nyc"},
          "d":{"HostName":"d","Online":true,"Active":true,"Relay":"iad"},
          "e":{"HostName":"e","Online":false,"Active":true,"Relay":"nyc"},
          "f":{"HostName":"f","Online":true,"Active":true}
        }}"#).unwrap();
        assert!(r.state == State::Ready);
        assert_eq!(r.local_ips[0].to_string(), "100.64.0.1");
        assert!(r.peers.iter().map(|p| p.path).eq([
            Path::Direct,
            Path::Idle,
            Path::PeerRelay,
            Path::Relay,
            Path::Idle,
            Path::Unknown
        ]));
    }

    #[test]
    fn easytier_handles_single_and_multiple_instances_without_counting_self() {
        let input = r#"[{"hostname":"self","ipv4":"10.1.0.1","cost":"Local"},{"hostname":"peer","ipv4":"10.1.0.2","cost":"p2p"},
            {"hostname":"other","ipv4":"10.1.0.4","cost":"relay(2)"},{"hostname":"unrouted","ipv4":"10.1.0.5","cost":"relay(0)"}]"#;
        let r = parse_easytier(input.as_bytes()).unwrap();
        assert!(
            r.peers
                .iter()
                .map(|p| p.path)
                .eq([Path::Direct, Path::Relay, Path::Unknown])
        );
        assert_eq!(r.local_ips[0].to_string(), "10.1.0.1");
        let wrapped = format!(
            r#"[{{"instance_id":"abc","instance_name":"one","result":{input}}},{{"instance_id":"xyz","instance_name":"two","result":[]}}]"#
        );
        assert_eq!(parse_easytier(wrapped.as_bytes()).unwrap().peers.len(), 3);
    }

    #[test]
    fn malformed_and_inactive_are_not_reported_as_active() {
        assert!(parse_easytier(br#"[{"unexpected":1}]"#).is_err());
        assert!(parse_easytier(b"[]").unwrap().state == State::Inactive);
        assert!(
            parse_tailscale(br#"{"BackendState":"Stopped","AuthURL":"private"}"#)
                .unwrap()
                .state
                == State::Inactive
        );
        assert!(parse_tailscale(b"{}").is_err());
        assert_eq!(display_name("n\u{1b}\u{202e}ame"), "name");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn child_wait_is_bounded() {
        let err = bounded_stdout(PathBuf::from("/usr/bin/sleep"), &["30"])
            .await
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn child_stdout_is_capped() {
        let err = bounded_stdout(PathBuf::from("/usr/bin/yes"), &[])
            .await
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }
}
