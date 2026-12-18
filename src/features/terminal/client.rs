//! 主控端到对端终端通道的连接。
//!
//! 一条 `kind = 8` 的会话只承载终端。被控端把 `BINARY_DATA_CHANNEL` 交给
//! TERM 帧处理器，所以这里也直接接管同一条数据通道：会话列表、开 shell、
//! 标准输入输出都在这条通道上排队。

use super::legacy_protocol::{Frame, FrameType};
use crate::account::api::DeviceInfo;
use crate::account::client::AuthenticatedClient;
use crate::media::ConnectionMediaOptions;
use crate::session::controller::ControllerConnection;
use anyhow::{Context, Result, bail, ensure};
use bytes::Bytes;
use std::sync::Arc;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

pub(crate) struct Connection {
    inner: ControllerConnection,
    transport: Arc<super::Transport>,
    frames: broadcast::Receiver<Vec<u8>>,
}

impl Connection {
    pub(crate) async fn connect(
        client: &AuthenticatedClient,
        device: &DeviceInfo,
        options: ConnectionMediaOptions,
        cancel: &CancellationToken,
        takeover: Option<crate::session::controller::takeover::Approval>,
    ) -> Result<Self> {
        let current = validate_target(client, device).await?;
        let policy = client
            .feature_catalog()
            .policy(current.platform, &current.version_name);
        let inner = ControllerConnection::connect_terminal(
            client, &current, policy, options, cancel, takeover,
        )
        .await?;
        let transport = inner.terminal_transport();
        let (_, frames) = inner.binary_terminal_transport()?;
        tokio::select! {
            _ = cancel.cancelled() => bail!("终端连接已取消"),
            result = transport.wait_ready() => result?,
        };
        Ok(Self {
            inner,
            transport,
            frames,
        })
    }

    pub(crate) async fn send(&self, kind: FrameType, session: u32, payload: &[u8]) -> Result<()> {
        self.transport.send_raw(Bytes::from(Frame::encode(kind, session, payload))).await
    }

    pub(crate) async fn next_frame(&mut self) -> Option<Frame> {
        loop {
            let bytes = self.frames.recv().await.ok()?;
            if let Some(frame) = Frame::parse(&bytes) { return Some(frame); }
        }
    }

    pub(crate) async fn close(self) -> Result<()> {
        self.inner.close().await
    }
}

/// 从账号里取一台可连接的设备。`device_id` 与别名二选一；别名必须唯一，
/// 免得两台同名设备里选错。
pub(crate) async fn resolve_device(
    client: &AuthenticatedClient,
    device: Option<&str>,
    device_id: Option<&str>,
) -> Result<DeviceInfo> {
    ensure!(
        device.is_some() != device_id.is_some(),
        "请用设备名称或 --device-id 指定一台设备"
    );
    let list = client.list_devices().await?;
    if let Some(id) = device_id {
        ensure!(list.current_device.device_id != id, "不能连接本机虚拟设备");
    }
    let mut matches = list.my_binded_devices.iter().filter(|candidate| {
        device_id.map_or(candidate.alias == device.unwrap_or_default(), |id| {
            candidate.device_id == id
        })
    });
    let first = matches.next().context("账号里没有这台设备")?;
    ensure!(
        matches.next().is_none(),
        "设备名称不唯一，请改用 --device-id"
    );
    first.validated_device_id()?;
    ensure!(
        matches!(first.platform, 1 | 4)
            && first.is_connected()
            && first.controllable
            && first.controlled_support,
        "设备当前不可连接"
    );
    Ok(first.clone())
}

async fn validate_target(client: &AuthenticatedClient, device: &DeviceInfo) -> Result<DeviceInfo> {
    let list = client.list_devices().await?;
    let current = list
        .my_binded_devices
        .iter()
        .find(|candidate| candidate.device_id == device.device_id)
        .context("设备已不在当前账号中")?;
    current.validated_device_id()?;
    ensure!(
        matches!(current.platform, 1 | 4)
            && current.device_id != client.device_id()
            && current.is_connected()
            && current.controllable
            && current.controlled_support,
        "设备当前不可连接"
    );
    Ok(current.clone())
}
