//! Persistent controlled-device settings, isolated by account and registered device.
// Enrollment/settings transfer is driven by the Windows host service.
#![cfg_attr(not(windows), allow(dead_code))]
use crate::account::auth::SecretEntry as Entry;
use anyhow::{Result, bail, ensure};
use keyring::Error;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::time::Duration;

/// Retries for a settings write that the keyring refused for the moment (locked
/// or not yet started) rather than for good. The first attempt is immediate so
/// a healthy store adds no delay; 1 + 2 + 4 s covers a session that unlocks a
/// moment late.
const SAVE_RETRY_DELAYS: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];

fn keyring_unavailable(error: &Error) -> bool {
    matches!(error, Error::PlatformFailure(_) | Error::NoStorageAccess(_))
}

#[derive(Clone)]
pub(super) struct Store(Arc<Entry>);
#[derive(Serialize, Deserialize)]
struct Record {
    schema: u8,
    allow_control: bool,
    #[serde(default)]
    encoding: super::EncodingSettings,
    #[serde(default)]
    audio_device: Option<super::audio::Device>,
    #[serde(default)]
    audio_defaults: super::audio::DefaultDevices,
    #[serde(default)]
    audio_quality: crate::media::audio::encoder::Quality,
    #[serde(default)]
    assistance: super::assist::Settings,
    #[serde(default)]
    clipboard: super::clipboard::Settings,
    #[serde(default = "file_transfer_default")]
    file_transfer: bool,
    #[serde(default)]
    port_mapping: bool,
    #[serde(default)]
    terminal: bool,
    /// Whether a controller with the terminal grant may also see and attach
    /// to the shells opened on this machine (the sessions page, the command
    /// line). Off by default and meaningless while `terminal` is off.
    #[serde(default)]
    terminal_local: bool,
    #[serde(default)]
    remote_power: bool,
    #[serde(default)]
    wol: bool,
    #[serde(default = "window_device_default")]
    window_device: bool,
    /// Whether application windows are reported as extra screen sources at
    /// all. Off means the controller sees displays only.
    #[serde(default = "window_sources_default")]
    window_sources: bool,
    /// Whether floating windows (dialogs, utilities, notifications, menus and
    /// always-on-top helpers) stay out of the window source catalog.
    #[serde(default = "window_exclude_floating_default")]
    window_exclude_floating: bool,
    /// Minimum client width/height for an application window to be mapped as a
    /// screen source. Smaller floating windows (tooltips, notifications) stay
    /// out of the controller's screen catalog; 0 disables that edge's limit.
    #[serde(default = "window_min_edge_default")]
    window_min_width: u32,
    #[serde(default = "window_min_edge_default")]
    window_min_height: u32,
}
fn file_transfer_default() -> bool {
    true
}
fn window_device_default() -> bool {
    true
}
fn window_sources_default() -> bool {
    true
}
fn window_exclude_floating_default() -> bool {
    true
}
fn window_min_edge_default() -> u32 {
    super::window_device::DEFAULT_MIN_EDGE
}

/// The credential-store `(service, account)` of one account's settings for one device.
pub(super) fn entry_name(account: &str, device: &str) -> Result<(String, String)> {
    ensure!(!account.is_empty(), "无法确定被控设置所属账号");
    crate::account::api::validate_device_id(device)?;
    Ok((
        format!("com.openuuyc.host.{:x}", Sha256::digest(account.as_bytes())),
        device.to_owned(),
    ))
}

/// What the login screen offers: the owner's control grant and encoding, and
/// nothing that acts as a user. The Linux login-screen service runs as its own
/// system user, so a terminal would be that user's shell and a received file
/// would land in its state directory; nobody is signed in to own a clipboard,
/// an assistance code would let others reach the login screen, and remote
/// power and wake belong to the signed-in desktop.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(super) fn login_screen(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut record: Record =
        serde_json::from_slice(bytes).map_err(|_| anyhow::anyhow!("已保存的被控设置无效"))?;
    ensure!(record.schema == 1, "不支持的被控设置格式");
    record.audio_device = None;
    record.assistance.enabled = false;
    record.clipboard = super::clipboard::Settings {
        enabled: false,
        files: false,
    };
    record.file_transfer = false;
    record.port_mapping = false;
    record.terminal = false;
    record.terminal_local = false;
    record.remote_power = false;
    record.wol = false;
    Ok(serde_json::to_vec(&record)?)
}

impl Store {
    pub fn guest(installation: &str) -> Result<Self> {
        uuid::Uuid::parse_str(installation).map_err(|_| anyhow::anyhow!("本机安装身份无效"))?;
        Ok(Self(Arc::new(
            Entry::new("com.openuuyc.host.guest", installation)
                .map_err(|_| anyhow::anyhow!("游客协助设置存储不可用"))?,
        )))
    }
    pub(super) fn enroll(&self) -> Result<()> {
        self.0.enroll()
    }
    pub(super) fn restore_portable(&self) -> Result<()> {
        self.0.restore_portable()
    }
    pub fn new(account: &str, device: &str) -> Result<Self> {
        let (service, device) = entry_name(account, device)?;
        Ok(Self(Arc::new(
            Entry::new(&service, &device).map_err(|_| anyhow::anyhow!("被控设置存储不可用"))?,
        )))
    }
    pub fn load(
        &self,
    ) -> Result<(
        bool,
        super::EncodingSettings,
        Option<super::audio::Device>,
        super::audio::DefaultDevices,
        crate::media::audio::encoder::Quality,
        super::assist::Settings,
        super::clipboard::Settings,
        bool,
        bool,
        bool,
        bool,
        bool,
        bool,
        bool,
        bool,
        bool,
        u32,
        u32,
    )> {
        let bytes = match self.0.get_secret() {
            Ok(bytes) => bytes,
            Err(Error::NoEntry) => {
                return Ok((
                    false,
                    Default::default(),
                    None,
                    Default::default(),
                    Default::default(),
                    Default::default(),
                    Default::default(),
                    true,
                    false,
                    false,
                    false,
                    false,
                    false,
                    true,
                    true,
                    true,
                    super::window_device::DEFAULT_MIN_EDGE,
                    super::window_device::DEFAULT_MIN_EDGE,
                ));
            }
            Err(_) => bail!("无法读取被控设置"),
        };
        let record: Record =
            serde_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!("已保存的被控设置无效"))?;
        ensure!(record.schema == 1, "不支持的被控设置格式");
        let audio_quality = record.audio_quality.restore()?;
        record.assistance.validate()?;
        super::window_device::validate_minimum_size(
            record.window_min_width,
            record.window_min_height,
        )?;
        if let Some(device) = &record.audio_device {
            device.validate()?;
        }
        Ok((
            record.allow_control,
            record.encoding,
            record.audio_device,
            record.audio_defaults,
            audio_quality,
            record.assistance,
            record.clipboard,
            record.file_transfer,
            record.port_mapping,
            record.terminal,
            record.remote_power,
            record.wol,
            record.terminal_local,
            record.window_device,
            record.window_sources,
            record.window_exclude_floating,
            record.window_min_width,
            record.window_min_height,
        ))
    }
    pub fn save(
        &self,
        allowed: bool,
        encoding: super::EncodingSettings,
        audio_device: Option<super::audio::Device>,
        audio_defaults: super::audio::DefaultDevices,
        audio_quality: crate::media::audio::encoder::Quality,
        assistance: super::assist::Settings,
        clipboard: super::clipboard::Settings,
        file_transfer: bool,
        port_mapping: bool,
        terminal: bool,
        remote_power: bool,
        wol: bool,
        terminal_local: bool,
        window_device: bool,
        window_sources: bool,
        window_exclude_floating: bool,
        window_min_width: u32,
        window_min_height: u32,
    ) -> Result<()> {
        let record = Record {
            schema: 1,
            allow_control: allowed,
            encoding,
            audio_device,
            audio_defaults,
            audio_quality,
            assistance,
            clipboard,
            file_transfer,
            port_mapping,
            terminal,
            terminal_local,
            remote_power,
            wol,
            window_device,
            window_sources,
            window_exclude_floating,
            window_min_width,
            window_min_height,
        };
        // Validate the exact record about to be written. Only the boolean
        // switches are normalised: they are coupled, and writing the pair the
        // writer actually reads back keeps load idempotent.
        record.encoding.validate()?;
        record.audio_quality.validate()?;
        record.assistance.validate()?;
        super::window_device::validate_minimum_size(window_min_width, window_min_height)?;
        if let Some(device) = &record.audio_device {
            device.validate()?;
        }
        let bytes = serde_json::to_vec(&record)?;
        // Losing this write silently would leave the device unable to accept
        // control after a restart, with the switch still showing "on". A
        // keyring that is locked or has not started yet answers a moment later.
        for delay in std::iter::once(None).chain(SAVE_RETRY_DELAYS.map(Some)) {
            if let Some(delay) = delay {
                std::thread::sleep(delay);
            }
            match self.0.set_secret(&bytes) {
                Ok(()) => return Ok(()),
                Err(error) if keyring_unavailable(&error) => continue,
                Err(error) => {
                    bail!("无法保存被控设置：{error}");
                }
            }
        }
        bail!("无法保存被控设置：系统密钥环不可用，请解锁密钥环后重试")
    }
}

#[cfg(test)]
mod login_screen_tests {
    #[test]
    fn the_login_screen_keeps_control_and_drops_user_features() {
        let record = serde_json::json!({
            "schema": 1,
            "allow_control": true,
            "assistance": {"enabled": true, "mode": "Password", "code": "abc"},
            "clipboard": {"enabled": true, "files": true},
            "file_transfer": true,
            "port_mapping": true,
            "terminal": true,
            "terminal_local": true,
            "remote_power": true,
            "wol": true
        });
        let narrowed: serde_json::Value = serde_json::from_slice(
            &super::login_screen(&serde_json::to_vec(&record).unwrap()).unwrap(),
        )
        .unwrap();
        assert_eq!(narrowed["allow_control"], true);
        for key in [
            "file_transfer",
            "port_mapping",
            "terminal",
            "terminal_local",
            "remote_power",
            "wol",
        ] {
            assert_eq!(narrowed[key], false, "{key}");
        }
        assert_eq!(narrowed["clipboard"]["enabled"], false);
        assert_eq!(narrowed["clipboard"]["files"], false);
        assert_eq!(narrowed["assistance"]["enabled"], false);
        assert!(super::login_screen(b"{\"schema\":2,\"allow_control\":true}").is_err());
    }

    #[test]
    fn older_settings_get_the_default_window_minimum() {
        let record: super::Record =
            serde_json::from_slice(br#"{"schema":1,"allow_control":true}"#).unwrap();
        assert_eq!(
            record.window_min_width,
            super::super::window_device::DEFAULT_MIN_EDGE
        );
        assert_eq!(
            record.window_min_height,
            super::super::window_device::DEFAULT_MIN_EDGE
        );
        assert!(record.window_sources);
        assert!(record.window_exclude_floating);
    }

    #[test]
    fn the_login_screen_keeps_the_window_minimum_setting() {
        let record = serde_json::json!({
            "schema": 1,
            "allow_control": true,
            "window_sources": false,
            "window_exclude_floating": false,
            "window_min_width": 200,
            "window_min_height": 120
        });
        let narrowed: serde_json::Value = serde_json::from_slice(
            &super::login_screen(&serde_json::to_vec(&record).unwrap()).unwrap(),
        )
        .unwrap();
        assert_eq!(narrowed["window_min_width"], 200);
        assert_eq!(narrowed["window_min_height"], 120);
        assert_eq!(narrowed["window_sources"], false);
        assert_eq!(narrowed["window_exclude_floating"], false);
    }
}
