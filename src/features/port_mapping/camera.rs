//! Explicit, window-owned Linux camera capture. Never starts with a saved rule.
use super::Protocol;
use crate::ui::theme;
use egui::{RichText, Stroke, vec2};
use std::collections::HashMap;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

fn terminate_with_parent(command: &mut Command) {
    let parent = unsafe { libc::getpid() };
    // SAFETY: only async-signal-safe libc calls run between fork and exec.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            // The parent may have died between fork and installing the signal.
            if libc::getppid() != parent {
                libc::_exit(125);
            }
            Ok(())
        });
    }
}

fn append_error(buffer: &mut Vec<u8>, bytes: &[u8]) {
    const LIMIT: usize = 8192;
    buffer.extend_from_slice(bytes);
    if buffer.len() > LIMIT {
        buffer.drain(..buffer.len() - LIMIT);
    }
}

fn eligible(rule: &super::Rule, status: &super::RuleStatus) -> bool {
    rule.protocol == Protocol::Tcp
        && rule.enabled
        && status.listening
        && rule.local_addr.is_ipv4()
        && (rule.local_addr.is_loopback() || rule.local_addr.is_unspecified())
}

#[derive(Clone)]
struct CameraDevice {
    path: String,
    label: String,
}

fn video_devices() -> Vec<CameraDevice> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir("/sys/class/video4linux") else {
        return found;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("video") {
            continue;
        }
        let dev_path = format!("/dev/{name}");
        if !std::path::Path::new(&dev_path).exists() {
            continue;
        }
        let friendly = std::fs::read_to_string(entry.path().join("name"))
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let label = match friendly {
            Some(friendly) => format!("{dev_path} · {friendly}"),
            None => dev_path.clone(),
        };
        found.push(CameraDevice {
            path: dev_path,
            label,
        });
    }
    found.sort_by(|a, b| {
        let num = |p: &str| {
            p.trim_start_matches("/dev/video")
                .parse::<u32>()
                .unwrap_or(u32::MAX)
        };
        num(&a.path).cmp(&num(&b.path)).then(a.path.cmp(&b.path))
    });
    found
}

#[derive(Clone)]
struct CameraConfig {
    device: String,
    format: String,
    profile: (u32, u32, u32),
}

impl Default for CameraConfig {
    fn default() -> Self {
        Self {
            device: "/dev/video0".into(),
            format: "auto".into(),
            profile: (1280, 720, 30),
        }
    }
}

pub(super) struct Capture {
    configs: HashMap<u64, CameraConfig>,
    rule: Option<u64>,
    child: Option<Child>,
    active_rule: Option<super::Rule>,
    message: String,
    message_rule: Option<u64>,
    errors: Arc<Mutex<Vec<u8>>>,
}
impl Default for Capture {
    fn default() -> Self {
        Self {
            configs: HashMap::new(),
            rule: None,
            child: None,
            active_rule: None,
            message: String::new(),
            message_rule: None,
            errors: Arc::default(),
        }
    }
}
impl Capture {
    fn stop(&mut self) {
        self.active_rule = None;
        self.rule = None;
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    fn enforce_route(&mut self, state: &super::service::Snapshot) {
        if self.child.is_some()
            && (!state.connected
                || !state.enabled
                || !state.rules.iter().any(|(rule, status)| {
                    eligible(rule, status) && self.active_rule.as_ref() == Some(rule)
                }))
        {
            self.message_rule = self.active_rule.as_ref().map(|r| r.id);
            self.stop();
            self.message = "转发不可用，已停止摄像头".into();
        }
    }

    pub(super) fn tick(&mut self, state: &super::service::Snapshot) {
        self.enforce_route(state);
        if let Some(child) = self.child.as_mut() {
            match child.try_wait() {
                Ok(Some(status)) => {
                    self.message_rule = self.active_rule.as_ref().map(|r| r.id);
                    self.message =
                        format!("采集进程已退出：{status}；请检查设备、格式及远端接收器");
                    self.child = None;
                    self.active_rule = None;
                    self.rule = None;
                }
                Err(error) => {
                    self.message_rule = self.active_rule.as_ref().map(|r| r.id);
                    self.message = format!("无法查询采集进程：{error}");
                    self.stop();
                }
                Ok(None) => {}
            }
        }
    }

    pub(super) fn is_running_for(&self, rule_id: u64) -> bool {
        self.child.is_some() && self.active_rule.as_ref().is_some_and(|r| r.id == rule_id)
    }

    fn start_for(&mut self, rule: &super::Rule) {
        let cfg = self.configs.entry(rule.id).or_default().clone();
        // No shell interpolation. The bundled script validates the device,
        // queries V4L2 capabilities, then execs FFmpeg in the same process.
        let mut command = Command::new("python3");
        terminate_with_parent(&mut command);
        self.errors = Arc::default();
        self.message_rule = Some(rule.id);
        match command
            .args([
                "-c",
                include_str!("../../../devtools/camera-bridge.py"),
                "send",
                "--device",
            ])
            .arg(&cfg.device)
            .arg("--input-format")
            .arg(&cfg.format)
            .arg("--port")
            .arg(rule.local_port.to_string())
            .arg("--width")
            .arg(cfg.profile.0.to_string())
            .arg("--height")
            .arg(cfg.profile.1.to_string())
            .arg("--fps")
            .arg(cfg.profile.2.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
        {
            Ok(mut child) => {
                let errors = self.errors.clone();
                if let Some(mut stderr) = child.stderr.take() {
                    std::thread::spawn(move || {
                        let mut chunk = [0u8; 1024];
                        loop {
                            match stderr.read(&mut chunk) {
                                Ok(0) | Err(_) => break,
                                Ok(count) => {
                                    append_error(&mut super::lock(&errors), &chunk[..count])
                                }
                            }
                        }
                    });
                }
                self.rule = Some(rule.id);
                self.active_rule = Some(rule.clone());
                self.child = Some(child);
                self.message = "采集进程已启动；远端是否出图需另行确认".into();
            }
            Err(error) => {
                self.message = format!("无法启动摄像头工具（需 Python 3 与 FFmpeg）：{error}");
            }
        }
    }

    pub(super) fn render_editor_fields(&mut self, ui: &mut egui::Ui, rule_id: u64) {
        let p = theme::live();
        let locked = self.is_running_for(rule_id);
        let devices = video_devices();
        let cfg = self.configs.entry(rule_id).or_default();
        if cfg.device == "/dev/video0"
            && !devices.is_empty()
            && !devices.iter().any(|d| d.path == cfg.device)
        {
            cfg.device = devices[0].path.clone();
        }
        egui::Frame::new()
            .fill(p.surface)
            .stroke(Stroke::new(1.0, p.line))
            .corner_radius(theme::CONTROL_RADIUS)
            .inner_margin(egui::Margin::same(12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new("本机摄像头发射配置（V4L2 → TCP）")
                        .size(theme::COMPACT_TEXT)
                        .color(p.text)
                        .strong(),
                );
                ui.label(
                    RichText::new("先在远端启动虚拟摄像头接收器；仅转发视频，不录制文件，关闭窗口即停止采集。")
                        .size(theme::TINY)
                        .color(p.muted),
                );
                ui.add_space(8.0);
                ui.add_enabled_ui(!locked, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("摄像头").size(theme::SMALL).color(p.muted));
                        if devices.is_empty() {
                            ui.add(
                                crate::ui::controls::singleline(&mut cfg.device, 28.0)
                                    .desired_width(150.0),
                            );
                        } else {
                            let selected_label = devices
                                .iter()
                                .find(|d| d.path == cfg.device)
                                .map(|d| d.label.as_str())
                                .unwrap_or(cfg.device.as_str());
                            egui::ComboBox::from_id_salt(("editor-cam-dev", rule_id))
                                .width((ui.available_width() - 8.0).clamp(160.0, 320.0))
                                .selected_text(selected_label)
                                .show_ui(ui, |ui| {
                                    for dev in &devices {
                                        ui.selectable_value(
                                            &mut cfg.device,
                                            dev.path.clone(),
                                            &dev.label,
                                        );
                                    }
                                });
                        }
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("输入格式").size(theme::SMALL).color(p.muted));
                        egui::ComboBox::from_id_salt(("editor-cam-fmt", rule_id))
                            .width(96.0)
                            .selected_text(&cfg.format)
                            .show_ui(ui, |ui| {
                                for format in ["auto", "mjpeg", "yuyv422", "nv12"] {
                                    ui.selectable_value(
                                        &mut cfg.format,
                                        format.to_owned(),
                                        format,
                                    );
                                }
                            });
                        ui.add_space(8.0);
                        ui.label(RichText::new("规格").size(theme::SMALL).color(p.muted));
                        egui::ComboBox::from_id_salt(("editor-cam-prof", rule_id))
                            .width(150.0)
                            .selected_text(format!(
                                "{}×{} / {} FPS",
                                cfg.profile.0, cfg.profile.1, cfg.profile.2
                            ))
                            .show_ui(ui, |ui| {
                                for profile in [
                                    (640, 480, 30),
                                    (1280, 720, 30),
                                    (1920, 1080, 30),
                                    (1280, 720, 60),
                                ] {
                                    ui.selectable_value(
                                        &mut cfg.profile,
                                        profile,
                                        format!("{}×{} / {} FPS", profile.0, profile.1, profile.2),
                                    );
                                }
                            });
                    });
                });
            });
    }

    pub(super) fn render_rule_controls(
        &mut self,
        ui: &mut egui::Ui,
        rule: &super::Rule,
        status: &super::RuleStatus,
        state: &super::service::Snapshot,
    ) {
        let p = theme::live();
        let running_here = self.is_running_for(rule.id);
        let running_other = self.child.is_some() && !running_here;
        let devices = video_devices();

        let mut start_clicked = false;
        let mut stop_clicked = false;

        let cfg = self.configs.entry(rule.id).or_default();
        if !running_here
            && cfg.device == "/dev/video0"
            && !devices.is_empty()
            && !devices.iter().any(|d| d.path == cfg.device)
        {
            cfg.device = devices[0].path.clone();
        }
        let can_start = state.connected
            && state.enabled
            && eligible(rule, status)
            && !cfg.device.trim().is_empty()
            && !running_other;

        egui::Frame::new()
            .fill(if running_here {
                p.selected.gamma_multiply(0.55)
            } else {
                p.surface
            })
            .stroke(Stroke::new(
                1.0,
                if running_here {
                    p.accent.gamma_multiply(0.45)
                } else {
                    p.line.gamma_multiply(0.75)
                },
            ))
            .corner_radius(theme::CONTROL_RADIUS)
            .inner_margin(egui::Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    egui::Frame::new()
                        .fill(if running_here {
                            theme::GREEN.gamma_multiply(0.18)
                        } else {
                            p.selected
                        })
                        .corner_radius(theme::PILL_RADIUS)
                        .inner_margin(egui::Margin::symmetric(8, 3))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(if running_here {
                                    "● 摄像头发射中"
                                } else {
                                    "摄像头发射"
                                })
                                .size(theme::TINY)
                                .color(if running_here {
                                    theme::GREEN
                                } else {
                                    p.on_selected
                                }),
                            );
                        });

                    ui.add_enabled_ui(!running_here, |ui| {
                        if devices.is_empty() {
                            ui.add(
                                crate::ui::controls::singleline(&mut cfg.device, 26.0)
                                    .desired_width(120.0),
                            );
                        } else {
                            let selected_label = devices
                                .iter()
                                .find(|d| d.path == cfg.device)
                                .map(|d| d.label.as_str())
                                .unwrap_or(cfg.device.as_str());
                            egui::ComboBox::from_id_salt(("rule-cam-dev", rule.id))
                                .width(190.0)
                                .selected_text(selected_label)
                                .show_ui(ui, |ui| {
                                    for dev in &devices {
                                        ui.selectable_value(
                                            &mut cfg.device,
                                            dev.path.clone(),
                                            &dev.label,
                                        );
                                    }
                                });
                        }
                        egui::ComboBox::from_id_salt(("rule-cam-fmt", rule.id))
                            .width(74.0)
                            .selected_text(&cfg.format)
                            .show_ui(ui, |ui| {
                                for format in ["auto", "mjpeg", "yuyv422", "nv12"] {
                                    ui.selectable_value(
                                        &mut cfg.format,
                                        format.to_owned(),
                                        format,
                                    );
                                }
                            });
                        egui::ComboBox::from_id_salt(("rule-cam-prof", rule.id))
                            .width(128.0)
                            .selected_text(format!(
                                "{}×{} · {}fps",
                                cfg.profile.0, cfg.profile.1, cfg.profile.2
                            ))
                            .show_ui(ui, |ui| {
                                for profile in [
                                    (640, 480, 30),
                                    (1280, 720, 30),
                                    (1920, 1080, 30),
                                    (1280, 720, 60),
                                ] {
                                    ui.selectable_value(
                                        &mut cfg.profile,
                                        profile,
                                        format!("{}×{} / {} FPS", profile.0, profile.1, profile.2),
                                    );
                                }
                            });
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if running_here {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("停止发射")
                                            .size(theme::SMALL)
                                            .color(p.on_danger),
                                    )
                                    .fill(p.danger_fill)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(theme::PILL_RADIUS)
                                    .min_size(vec2(88.0, 26.0)),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                stop_clicked = true;
                            }
                        } else {
                            let btn = ui.add_enabled(
                                can_start,
                                egui::Button::new(
                                    RichText::new("启动摄像头")
                                        .size(theme::SMALL)
                                        .color(if can_start {
                                            p.on_primary
                                        } else {
                                            p.disabled
                                        }),
                                )
                                .fill(if can_start { p.accent } else { p.surface_high })
                                .stroke(Stroke::NONE)
                                .corner_radius(theme::PILL_RADIUS)
                                .min_size(vec2(88.0, 26.0)),
                            );
                            let btn = if can_start {
                                btn.on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text("启动本机 V4L2 采集并通过本规则 TCP 端口发送；需在远端启动虚拟摄像头接收器")
                            } else if running_other {
                                btn.on_disabled_hover_text("已有另一条规则正在发射摄像头，请先停止")
                            } else {
                                btn.on_disabled_hover_text("请先开启端口转发服务并等待本规则进入监听状态")
                            };
                            if btn.clicked() {
                                start_clicked = true;
                            }
                        }
                    });
                });

                if self.message_rule == Some(rule.id) && !self.message.is_empty() {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(&self.message)
                            .size(theme::TINY)
                            .color(p.muted),
                    );
                }
                if self.message_rule == Some(rule.id) {
                    let errors = super::lock(&self.errors);
                    if !errors.is_empty() {
                        ui.add_space(4.0);
                        egui::CollapsingHeader::new("采集错误详情")
                            .id_salt(("cam-err", rule.id))
                            .show(ui, |ui| {
                                egui::ScrollArea::vertical()
                                    .max_height(88.0)
                                    .show(ui, |ui| {
                                        ui.monospace(String::from_utf8_lossy(&errors));
                                    });
                            });
                    }
                }
            });

        if stop_clicked {
            self.message_rule = Some(rule.id);
            self.stop();
            self.message = "摄像头已停止".into();
        } else if start_clicked {
            self.start_for(rule);
        }
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changed_or_unavailable_route_stops_capture_without_restarting_it() {
        let rule = super::super::Rule {
            id: 1,
            name: "camera".into(),
            local_addr: "127.0.0.1".parse().unwrap(),
            local_port: 19001,
            target: "127.0.0.1".parse().unwrap(),
            remote_port: 19001,
            enabled: true,
            protocol: Protocol::Tcp,
            udp_realtime: false,
            usb_relay: false,
            camera_forward: true,
        };
        for mutation in 0..5 {
            let mut state = super::super::service::Snapshot::default();
            state.enabled = true;
            state.connected = true;
            let mut status = super::super::RuleStatus::default();
            status.listening = true;
            state.rules.push((rule.clone(), status));
            let mut capture = Capture::default();
            capture.rule = Some(rule.id);
            capture.active_rule = Some(rule.clone());
            capture.child = Some(Command::new("sleep").arg("30").spawn().unwrap());
            capture.enforce_route(&state);
            assert!(capture.child.is_some());
            match mutation {
                0 => state.enabled = false,
                1 => state.connected = false,
                2 => state.rules[0].1.listening = false,
                3 => state.rules[0].0.remote_port = 19002,
                _ => state.rules.clear(),
            }
            capture.enforce_route(&state);
            assert!(capture.child.is_none());
            state.connected = true;
            state.enabled = true;
            capture.enforce_route(&state);
            assert!(capture.child.is_none());
        }
    }

    #[test]
    fn error_tail_is_bounded() {
        let mut buffer = Vec::new();
        append_error(&mut buffer, &vec![b'a'; 8192]);
        append_error(&mut buffer, b"last error");
        assert_eq!(buffer.len(), 8192);
        assert!(buffer.ends_with(b"last error"));
    }

    #[test]
    fn child_inherits_parent_death_protection() {
        let mut command = Command::new("python3");
        command.args(["-c", "import ctypes; c=ctypes.CDLL(None); v=ctypes.c_int(); assert c.prctl(2,ctypes.byref(v),0,0,0)==0; assert v.value==9"]);
        terminate_with_parent(&mut command);
        assert!(command.status().unwrap().success());
    }

    #[test]
    fn closing_capture_terminates_and_reaps_its_process() {
        let child = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id();
        let mut capture = Capture::default();
        capture.child = Some(child);
        drop(capture);
        assert_eq!(unsafe { libc::kill(pid as i32, 0) }, -1);
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ESRCH)
        );
    }
}
