//! Direct Niri screen capture through its Mutter ScreenCast D-Bus service.
//!
//! Niri implements `org.gnome.Mutter.ScreenCast` for xdg-desktop-portal-gnome.
//! Talking to it directly (without the portal or `wlr-screencopy`) gives a
//! push-based PipeWire stream of the monitor: Niri renders each damaged frame
//! into its own screencasting buffer and wakes this process, instead of this
//! process polling the compositor with a request/copy/ready round trip per
//! frame. PipeWire buffers can be DMA-BUF when the VA-API encoder is used.
//!
//! This is still a copy performed by the compositor into a shared buffer; a
//! regular client cannot read the compositor's scanout memory directly.
use super::Picture;
use super::Screen;
use super::pipewire::Stream;
use anyhow::{Context, Result, anyhow, bail};
use futures_util::StreamExt;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use zbus::zvariant::{OwnedObjectPath, Value};

const BUS_NAME: &str = "org.gnome.Mutter.ScreenCast";
const OBJECT_PATH: &str = "/org/gnome/Mutter/ScreenCast";
const SESSION_INTERFACE: &str = "org.gnome.Mutter.ScreenCast.Session";
const STREAM_INTERFACE: &str = "org.gnome.Mutter.ScreenCast.Stream";

/// Whether this session is Niri and exposes its ScreenCast service.
pub(super) fn available() -> bool {
    if std::env::var_os("NIRI_SOCKET").is_none() {
        return false;
    }
    let Ok(connection) = zbus::blocking::Connection::session() else {
        return false;
    };
    let Ok(proxy) = zbus::blocking::Proxy::new(
        &connection,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
    ) else {
        return false;
    };
    let has_service = proxy
        .call::<_, _, bool>("NameHasOwner", &(BUS_NAME,))
        .unwrap_or(false);
    if !has_service {
        return false;
    }
    // Niri's PipeWire producer only hands out DMA-BUF frames, which this
    // backend imports through VA-API. Without a VA-API driver the shared
    // memory wlr-screencopy path is the working fallback.
    let Ok(display) = crate::platform::linux::decoder::shared_display() else {
        return false;
    };
    let vendor = display.query_vendor_string().unwrap_or_default();
    ["Intel", "AMD", "Radeon", "radeonsi"]
        .iter()
        .any(|name| vendor.contains(name))
}

fn on_runtime<T: Send>(
    runtime: &tokio::runtime::Runtime,
    work: impl std::future::Future<Output = T> + Send,
) -> T {
    std::thread::scope(|scope| {
        scope
            .spawn(|| runtime.block_on(work))
            .join()
            .expect("niri screencast thread panicked")
    })
}

async fn stop_cast(connection: &zbus::Connection, session: &OwnedObjectPath) {
    if let Ok(proxy) =
        zbus::Proxy::new(connection, BUS_NAME, session.as_str(), SESSION_INTERFACE).await
    {
        let _ = proxy.call::<_, _, ()>("Stop", &()).await;
    }
}

async fn start_cast(
    connection: &zbus::Connection,
    session: &OwnedObjectPath,
    screen: &Screen,
    cursor: bool,
) -> Result<u32> {
    let session_proxy = zbus::Proxy::new(connection, BUS_NAME, session.as_str(), SESSION_INTERFACE)
        .await
        .context("无法创建 Niri ScreenCast 会话代理")?;
    let mut properties: HashMap<String, Value<'static>> = HashMap::new();
    // Mutter ScreenCast cursor modes: 0 hidden, 1 embedded, 2 metadata.
    properties.insert("cursor-mode".into(), Value::U32(u32::from(cursor)));
    let stream: OwnedObjectPath = session_proxy
        .call("RecordMonitor", &(screen.device_name.as_str(), properties))
        .await
        .with_context(|| format!("Niri 无法录制显示器 {}", screen.device_name))?;
    let stream_proxy = zbus::Proxy::new(connection, BUS_NAME, stream.as_str(), STREAM_INTERFACE)
        .await
        .context("无法创建 Niri ScreenCast 流代理")?;
    // Subscribe before Start: Niri emits the node from inside Start.
    let mut added = stream_proxy
        .receive_signal("PipeWireStreamAdded")
        .await
        .context("无法监听 Niri PipeWire 节点")?;
    session_proxy
        .call::<_, _, ()>("Start", &())
        .await
        .context("Niri ScreenCast 启动失败")?;
    let message = tokio::time::timeout(Duration::from_secs(2), added.next())
        .await
        .map_err(|_| anyhow!("等待 Niri ScreenCast 的 PipeWire 节点超时"))?
        .context("Niri ScreenCast 在给出 PipeWire 节点前结束")?;
    message
        .body()
        .deserialize::<u32>()
        .context("Niri ScreenCast 的 PipeWire 节点编号格式错误")
}

struct Session {
    runtime: tokio::runtime::Runtime,
    connection: zbus::Connection,
    session: OwnedObjectPath,
}

impl Session {
    fn start(screen: &Screen, cursor: bool) -> Result<(Self, u32)> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("niri-screencast")
            .enable_all()
            .build()
            .context("创建 Niri ScreenCast 运行时失败")?;
        let started = on_runtime(&runtime, async {
            let connection = zbus::Connection::session()
                .await
                .context("连接桌面会话总线失败")?;
            let session: OwnedObjectPath = {
                let cast = zbus::Proxy::new(&connection, BUS_NAME, OBJECT_PATH, BUS_NAME)
                    .await
                    .context("Niri 没有提供 ScreenCast 服务")?;
                let properties: HashMap<String, Value<'static>> = HashMap::new();
                cast.call("CreateSession", &(properties,))
                    .await
                    .context("创建 Niri ScreenCast 会话失败")?
            };
            match start_cast(&connection, &session, screen, cursor).await {
                Ok(node) => Ok((connection, session, node)),
                Err(error) => {
                    stop_cast(&connection, &session).await;
                    Err(error)
                }
            }
        })?;
        let (connection, session, node) = started;
        tracing::info!(
            connector = %screen.device_name,
            cursor,
            node,
            "Niri ScreenCast session started"
        );
        Ok((
            Self {
                runtime,
                connection,
                session,
            },
            node,
        ))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let connection = self.connection.clone();
        let session = self.session.clone();
        let _ = on_runtime(&self.runtime, async move {
            stop_cast(&connection, &session).await;
        });
    }
}

pub(super) struct Grab {
    stream: Stream,
    _session: Session,
    cursor: bool,
    /// The first frame is taken while opening so an unreadable Niri stream
    /// fails the backend selection and falls back to wlr-screencopy instead of
    /// leaving the host connected to a stream that never yields a picture.
    first: Option<Picture>,
}

impl Grab {
    pub fn open(screen: &Screen, cursor: bool) -> Result<Self> {
        if !available() {
            bail!("当前桌面不是 Niri 或未提供 ScreenCast 服务");
        }
        let (session, node) = Session::start(screen, cursor)?;
        let mut stream = Stream::connect_default(node, screen.fps)?;
        let deadline = Instant::now() + Duration::from_secs(2);
        let first = loop {
            let now = Instant::now();
            if now >= deadline {
                bail!("Niri ScreenCast 没有送来可读画面（{}）", stream.stage());
            }
            if let Some(picture) = stream.next(deadline - now)? {
                break picture;
            }
        };
        Ok(Self {
            stream,
            _session: session,
            cursor,
            first: Some(first),
        })
    }

    pub fn name(&self) -> &'static str {
        "Niri ScreenCast · PipeWire"
    }

    pub fn cursor(&self) -> bool {
        self.cursor
    }

    pub fn set_target(&self, target: Option<(i32, (u32, u32))>) {
        self.stream.set_target(target);
    }

    pub fn next(&mut self, timeout: Duration) -> Result<Option<Picture>> {
        if let Some(picture) = self.first.take() {
            return Ok(Some(picture));
        }
        self.stream.next(timeout)
    }

    pub fn stage(&self) -> String {
        self.stream.stage()
    }

    pub fn delivered(&self) -> u64 {
        self.stream.delivered()
    }

    pub fn drained(&self) -> u64 {
        self.stream.drained()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// Needs a Niri session:
    /// `cargo test --release --lib niri_screencast_streams_frames -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn niri_screencast_streams_frames() {
        let screens = super::super::screens().unwrap();
        let screen = screens
            .iter()
            .find(|screen| screen.device_name == "eDP-1")
            .unwrap_or(&screens[0]);
        let mut grab = Grab::open(screen, false).unwrap();
        let started = Instant::now();
        let mut frames = 0;
        while started.elapsed() < Duration::from_secs(2) {
            if grab.next(Duration::from_millis(200)).unwrap().is_some() {
                frames += 1;
            }
        }
        println!(
            "niri screencast: {frames} frames, delivered={}, drained={}, stage={}",
            grab.delivered(),
            grab.drained(),
            grab.stage()
        );
        assert!(frames > 0, "no frames from Niri ScreenCast");
    }
}
