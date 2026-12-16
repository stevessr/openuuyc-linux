//! Explicit opt-in temporary Niri configuration. Original files are never edited.
//!
//! Niri has no per-device touch configuration and `input.touch.map-to-output` /
//! `input.tablet.map-to-output` apply to every device of that class at once.
//! Native touch and pen therefore only reach the configured output. When the
//! controller watches another screen, this lease writes a temporary config that
//! includes the user's real one and overrides just the two mappings, loads it,
//! and restores the real config on release. Everything else in the user's config
//! (touch `off`, tablet `off`, `left-handed`, `calibration-matrix`) is copied over
//! so the physical devices keep their own behaviour apart from the output they
//! are pointed at.
use anyhow::{Context, Result, ensure};
use std::{
    path::PathBuf,
    process::{Command, Stdio},
    sync::Mutex,
};
static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static OWNER: Mutex<Option<PathBuf>> = Mutex::new(None);

/// 原配置里一类输入设备（touch 或 tablet）与映射有关的设置。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct DeviceSettings {
    pub off: bool,
    pub left_handed: bool,
    pub calibration: Option<Vec<String>>,
    pub map_to_output: Option<String>,
}

pub(super) struct Lease {
    original: PathBuf,
    temporary: PathBuf,
    output: Option<String>,
    touch: DeviceSettings,
    tablet: DeviceSettings,
}
impl Lease {
    pub(super) fn new(
        original: PathBuf,
        touch: DeviceSettings,
        tablet: DeviceSettings,
    ) -> Result<Self> {
        let mut owner = OWNER
            .lock()
            .map_err(|_| anyhow::anyhow!("触摸映射锁不可用"))?;
        ensure!(owner.is_none(), "另一会话正在使用临时触摸映射");
        let root = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .context("缺少 XDG_RUNTIME_DIR")?;
        let temporary = root.join(format!(
            "openuuyc-touch-{}-{}.kdl",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        *owner = Some(temporary.clone());
        Ok(Self {
            original,
            temporary,
            output: None,
            touch,
            tablet,
        })
    }
    pub(super) fn maps_to(&self, output: &str) -> bool {
        self.output.as_deref() == Some(output)
    }
    pub(super) fn map_to(&mut self, output: &str) -> Result<()> {
        if self.maps_to(output) {
            return Ok(());
        }
        ensure!(
            output
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_. ".contains(c)),
            "输出名称无效"
        );
        let source = input_config(&self.original, output, &self.touch, &self.tablet)?;
        std::fs::write(&self.temporary, source)?;
        ensure!(
            Command::new("niri")
                .args(["validate", "-c"])
                .arg(&self.temporary)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()?
                .success(),
            "临时触摸配置校验失败"
        );
        ensure!(
            Command::new("niri")
                .args(["msg", "action", "load-config-file", "--path"])
                .arg(&self.temporary)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()?
                .success(),
            "临时触摸映射加载失败"
        );
        let first = self.output.is_none();
        self.output = Some(output.to_owned());
        if first {
            // A process crash must not leave physical touch remapped indefinitely.
            Command::new("sh").args(["-c","while kill -0 \"$1\" 2>/dev/null && test -f \"$2\"; do sleep 1; done; kill -0 \"$1\" 2>/dev/null && exit 0; if test -f \"$2\"; then niri msg action load-config-file --path \"$3\" >/dev/null 2>&1; rm -f -- \"$2\"; fi","openuuyc-touch-watchdog"])
                .arg(std::process::id().to_string()).arg(&self.temporary).arg(&self.original)
                .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
        }
        tracing::info!(%output,"会话临时启用 Niri 原生触摸/手写笔映射；断开后恢复原配置");
        std::thread::sleep(std::time::Duration::from_millis(80));
        Ok(())
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        if let Ok(mut owner) = OWNER.lock() {
            if owner.as_ref() == Some(&self.temporary) {
                if self.output.is_some() {
                    let restored = Command::new("niri")
                        .args(["msg", "action", "load-config-file", "--path"])
                        .arg(&self.original)
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                    if !restored.is_ok_and(|s| s.success()) {
                        tracing::warn!("恢复 Niri 触摸配置失败，可手动重新加载原配置");
                        return;
                    }
                }
                let _ = std::fs::remove_file(&self.temporary);
                *owner = None;
            }
        }
    }
}

/// 临时配置：包含用户原配置，只把触摸和数位板的目标输出换掉；原配置里与这两类
/// 设备有关的其他设置原样带过去（niri 合并时整个 `touch`/`tablet` 段被替换，不会
/// 自动保留）。
fn input_config(
    original: &std::path::Path,
    output: &str,
    touch: &DeviceSettings,
    tablet: &DeviceSettings,
) -> Result<String> {
    let original = original.to_str().context("配置路径无效")?;
    let touch = section(output, touch, false)?;
    let tablet = section(output, tablet, true)?;
    Ok(format!(
        "include {}\ninput {{\n{}{}}}\n",
        serde_json::to_string(original)?,
        touch,
        tablet
    ))
}

fn section(output: &str, settings: &DeviceSettings, tablet: bool) -> Result<String> {
    let mut body = String::new();
    if settings.off {
        body.push_str("off\n");
    }
    if tablet && settings.left_handed {
        body.push_str("left-handed\n");
    }
    if let Some(calibration) = &settings.calibration {
        ensure!(
            calibration
                .iter()
                .all(|value| value.parse::<f64>().is_ok_and(f64::is_finite)),
            "触摸校准参数无效"
        );
        body.push_str("calibration-matrix ");
        body.push_str(&calibration.join(" "));
        body.push('\n');
    }
    body.push_str(&format!(
        "map-to-output {}\n",
        serde_json::to_string(output)?
    ));
    let name = if tablet { "tablet" } else { "touch" };
    let mut section = format!("    {name} {{\n");
    for line in body.lines() {
        section.push_str(&format!("        {line}\n"));
    }
    section.push_str("    }\n");
    Ok(section)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_temporary_config_keeps_the_other_touch_settings() {
        let config = input_config(
            std::path::Path::new("/home/example/.config/niri/config.kdl"),
            "eDP-1",
            &DeviceSettings {
                off: false,
                left_handed: false,
                calibration: Some(vec![
                    "1".into(),
                    "0".into(),
                    "0".into(),
                    "0".into(),
                    "1".into(),
                    "0".into(),
                ]),
                map_to_output: None,
            },
            &DeviceSettings::default(),
        )
        .unwrap();
        assert!(config.contains("include \"/home/example/.config/niri/config.kdl\""));
        assert!(config.contains("calibration-matrix 1 0 0 0 1 0"));
        assert!(config.contains("map-to-output \"eDP-1\""));
        assert!(!config.contains("off"));
        assert!(config.contains("tablet {\n        map-to-output \"eDP-1\""));
    }
    #[test]
    fn a_disabled_or_malformed_touch_section_is_carried_over_or_refused() {
        let config = input_config(
            std::path::Path::new("/etc/niri.kdl"),
            "HDMI-A-1",
            &DeviceSettings {
                off: true,
                left_handed: false,
                calibration: None,
                map_to_output: None,
            },
            &DeviceSettings {
                off: false,
                left_handed: true,
                calibration: None,
                map_to_output: None,
            },
        )
        .unwrap();
        assert!(config.contains("off"));
        assert!(config.contains("left-handed"));
        assert!(config.contains("map-to-output \"HDMI-A-1\""));
        assert!(
            input_config(
                std::path::Path::new("/etc/niri.kdl"),
                "DP-1",
                &DeviceSettings {
                    off: false,
                    left_handed: false,
                    calibration: Some(vec!["1".into(), "x".into()]),
                    map_to_output: None,
                },
                &DeviceSettings::default(),
            )
            .is_err()
        );
    }
}
