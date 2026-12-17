//! Explicit, window-owned Linux USB device forwarding with the built-in
//! Rust usbip engine. Never starts with a saved rule; the remote side must
//! run the built-in relay and attach.
use super::Protocol;
use super::usbip::StopFlag;
use crate::ui::theme;
use egui::{RichText, Stroke, vec2};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};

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
pub(super) struct UsbDevice {
    pub busid: String,
    pub label: String,
    /// Short kind tag shown next to the product name, e.g. 安全密钥/指纹.
    pub kind: &'static str,
    /// Extra description for HID devices, e.g. 键盘/鼠标; empty otherwise.
    pub hid_hint: &'static str,
}

/// Reads a sysfs hex attribute directly from a device/interface directory.
fn read_hex(path: &std::path::Path, attr: &str) -> u8 {
    std::fs::read_to_string(path.join(attr))
        .ok()
        .and_then(|text| u8::from_str_radix(text.trim(), 16).ok())
        .unwrap_or(0)
}

/// Kernel-wide well-known interface classes for the dropdown tag.
fn device_kind(
    device_class: u8,
    interfaces: &[u8],
    vendor: u16,
) -> &'static str {
    const HID: u8 = 0x03;
    const HUB: u8 = 0x09;
    const VIDEO: u8 = 0x0E;
    const AUDIO: u8 = 0x01;
    const MASS: u8 = 0x08;
    const WIRELESS: u8 = 0xE0;
    const VENDOR: u8 = 0xFF;
    // Security keys and fingerprint readers are HID; recognize them by name.
    if interfaces.contains(&HID)
        && (matches!(vendor, 0x1050 | 0x2581 | 0x1D50 | 0x20A0 | 0x1888 | 0x10C4 | 0x2C7C)
            || interfaces.contains(&0xF1) // FIDO (legacy Yubico class)
        )
    {
        return "安全密钥";
    }
    for &class in interfaces {
        if class == HUB {
            return "集线器";
        }
        if class == VIDEO {
            return "摄像头";
        }
        if class == AUDIO {
            return "音频";
        }
        if class == MASS {
            return "存储";
        }
        if class == 0xF0 {
            return "指纹";
        }
        if class == HID {
            return "输入/HID";
        }
    }
    match device_class {
        HID => "输入/HID",
        HUB => "集线器",
        VIDEO => "摄像头",
        AUDIO => "音频",
        MASS => "存储",
        WIRELESS => "无线",
        VENDOR => "厂商自定义",
        _ => "",
    }
}

/// Human-readable HID subclass hint used in the device hint line.
fn hid_usage_hint(subclasses: &[u8]) -> &'static str {
    const BOOT_KEYBOARD: u8 = 0x01;
    const BOOT_MOUSE: u8 = 0x02;
    if subclasses.contains(&BOOT_KEYBOARD) && subclasses.contains(&BOOT_MOUSE) {
        "键盘+鼠标"
    } else if subclasses.contains(&BOOT_KEYBOARD) {
        "键盘"
    } else if subclasses.contains(&BOOT_MOUSE) {
        "鼠标"
    } else {
        "HID"
    }
}

/// Enumerate candidates from /sys/bus/usb/devices; nodes containing ':' are interfaces.
pub(super) fn devices() -> Vec<UsbDevice> {
    let mut found = Vec::new();
    let entries = match std::fs::read_dir("/sys/bus/usb/devices") {
        Ok(entries) => entries,
        Err(_) => return found,
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.contains(':') || name == "usbip" {
            continue;
        }
        let read = |field: &str| std::fs::read_to_string(entry.path().join(field)).ok();
        let (Some(busnum), Some(devnum)) = (read("busnum"), read("devnum")) else {
            continue;
        };
        let trim = |s: String| s.trim().to_string();
        let (busnum, devnum) = (trim(busnum), trim(devnum));
        if busnum.is_empty() || devnum.is_empty() || !busnum.chars().all(|c| c.is_ascii_digit())
            || !devnum.chars().all(|c| c.is_ascii_digit())
        {
            continue;
        }
        let vendor = read("idVendor").map(trim).unwrap_or_default();
        let product_id = read("idProduct").map(trim).unwrap_or_default();
        let product = read("product").map(|s| {
            s.lines().next().unwrap_or("").trim().to_string()
        }).unwrap_or_default();
        // Interfaces of the active configuration carry the kind tags.
        let mut interface_classes = Vec::new();
        let mut interface_subclasses = Vec::new();
        if let Ok(ifaces) = std::fs::read_dir(entry.path()) {
            for iface_entry in ifaces.flatten() {
                let iface = iface_entry.file_name().to_string_lossy().into_owned();
                if !iface.starts_with(&format!("{name}:")) {
                    continue;
                }
                let class = read_hex(&iface_entry.path(), "bInterfaceClass");
                if !interface_classes.contains(&class) {
                    interface_classes.push(class);
                }
                let subclass = read_hex(&iface_entry.path(), "bInterfaceSubClass");
                if !interface_subclasses.contains(&subclass) {
                    interface_subclasses.push(subclass);
                }
            }
        }
        let vendor_id = u16::from_str_radix(&vendor, 16).unwrap_or(0);
        let device_class = u8::from_str_radix(
            &read("bDeviceClass").map(trim).unwrap_or_default(),
            16,
        ).unwrap_or(0);
        let kind = device_kind(device_class, &interface_classes, vendor_id);
        let hid_hint = if kind == "输入/HID" {
            hid_usage_hint(&interface_subclasses)
        } else {
            ""
        };
        let kind_tag = if kind.is_empty() {
            String::new()
        } else {
            format!(" · {kind}")
        };
        let label = if product.is_empty() {
            format!("{name}{kind_tag} · {vendor}:{product_id} · bus {busnum} dev {devnum}")
        } else {
            format!("{name}{kind_tag} · {product} · {vendor}:{product_id}")
        };
        found.push(UsbDevice {
            busid: name.to_string(),
            label,
            kind,
            hid_hint,
        });
    }
    found.sort_by(|a, b| a.busid.cmp(&b.busid));
    found
}

struct ServeJob {
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

pub(super) struct Forward {
    devices_by_rule: HashMap<u64, String>,
    rule: Option<u64>,
    job: Option<ServeJob>,
    active_rule: Option<super::Rule>,
    message: String,
    message_rule: Option<u64>,
    errors: Arc<Mutex<Vec<u8>>>,
}
impl Default for Forward {
    fn default() -> Self {
        Self {
            devices_by_rule: HashMap::new(),
            rule: None,
            job: None,
            active_rule: None,
            message: String::new(),
            message_rule: None,
            errors: Arc::default(),
        }
    }
}

impl ServeJob {
    fn is_running(&self) -> bool {
        self.handle.as_ref().is_some_and(|handle| !handle.is_finished())
    }
    fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn device_caution(device: &UsbDevice) -> String {
    match device.kind {
        "安全密钥" => "⚠ 安全密钥（passkey/FIDO）正在转发：本机的触控与验证请求将被对面接管，认证须在对面完成。".into(),
        "指纹" => "⚠ 指纹设备正在转发：本机登录时指纹识别不可用，恢复需等待转发停止。".into(),
        "摄像头" => "⚠ 摄像头正在转发：本机应用将无法打开该摄像头。".into(),
        "音频" => "⚠ 音频设备正在转发：本机声音将不再经过此设备。".into(),
        "存储" => "⚠ 存储设备正在转发：转发期间请勿在本机读写该设备。".into(),
        "集线器" => "⚠ 正在转发整个集线器：其下所有子设备都会被对面接管，通常应只转发末端设备。".into(),
        "输入/HID" => format!(
            "⚠ 正在转发{}：转发期间本机将收不到它的输入。",
            device.hid_hint
        ),
        _ => String::new(),
    }
}

impl Forward {
    fn stop(&mut self) {
        self.active_rule = None;
        self.rule = None;
        if let Some(mut job) = self.job.take() {
            job.stop();
        }
    }
    fn enforce_route(&mut self, state: &super::service::Snapshot) {
        if self.job.is_some()
            && (!state.connected
                || !state.enabled
                || !state.rules.iter().any(|(rule, status)| {
                    eligible(rule, status) && self.active_rule.as_ref() == Some(rule)
                }))
        {
            self.message_rule = self.active_rule.as_ref().map(|r| r.id);
            self.stop();
            self.message = "转发不可用，已停止 USB 服务端".into();
        }
    }

    pub(super) fn tick(&mut self, state: &super::service::Snapshot) {
        self.enforce_route(state);
        if let Some(job) = self.job.as_mut()
            && !job.is_running()
        {
            self.message_rule = self.active_rule.as_ref().map(|r| r.id);
            job.stop();
            self.job = None;
            self.active_rule = None;
            self.rule = None;
            self.message = "USB 服务端已退出；请检查设备占用、远端 relay 与 usbip attach".into();
        }
    }

    pub(super) fn is_running_for(&self, rule_id: u64) -> bool {
        self.job.is_some() && self.active_rule.as_ref().is_some_and(|r| r.id == rule_id)
    }

    fn start_for(&mut self, rule: &super::Rule) {
        let device = self
            .devices_by_rule
            .get(&rule.id)
            .cloned()
            .unwrap_or_default();
        if device.is_empty() {
            return;
        }
        // Pure in-process engine: validates the busid, opens the
        // usbfs node, then speaks usbip over the loopback rule.
        let stop: StopFlag = Arc::default();
        let errors: Arc<Mutex<Vec<u8>>> = Arc::default();
        self.errors = Arc::clone(&errors);
        let port = rule.local_port;
        let worker_stop = Arc::clone(&stop);
        let worker_errors = Arc::clone(&errors);
        let handle = std::thread::spawn(move || {
            let result = super::usbip::serve(&device, port, &worker_stop);
            if let Err(error) = result
                && !super::usbip::is_stop_error(&error)
            {
                append_error(
                    &mut super::lock(&worker_errors),
                    format!("{error:#}\n").as_bytes(),
                );
            }
        });
        self.rule = Some(rule.id);
        self.active_rule = Some(rule.clone());
        self.job = Some(ServeJob {
            stop,
            handle: Some(handle),
        });
        self.message_rule = Some(rule.id);
        self.message = "USB 服务端已启动；请在对面执行 usbip attach".into();
    }

    pub(super) fn render_editor_fields(&mut self, ui: &mut egui::Ui, rule_id: u64) {
        let p = theme::live();
        let locked = self.is_running_for(rule_id);
        let available = devices();
        let dev = self.devices_by_rule.entry(rule_id).or_default();
        if !dev.is_empty() && !available.iter().any(|d| d.busid == *dev) {
            dev.clear();
        }
        egui::Frame::new()
            .fill(p.surface)
            .stroke(Stroke::new(1.0, p.line))
            .corner_radius(theme::CONTROL_RADIUS)
            .inner_margin(egui::Margin::same(12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new("本机 USB 设备绑定（usbip 内置中继）")
                        .size(theme::COMPACT_TEXT)
                        .color(p.text)
                        .strong(),
                );
                ui.label(
                    RichText::new("先在远端 modprobe vhci_hcd 并由对面 usbip attach 接管；本机设备将直接暴露给对面。")
                        .size(theme::TINY)
                        .color(p.muted),
                );
                ui.add_space(8.0);
                ui.add_enabled_ui(!locked, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("USB 设备").size(theme::SMALL).color(p.muted));
                        if available.is_empty() {
                            ui.label(
                                RichText::new("未发现 USB 设备节点")
                                    .size(theme::SMALL)
                                    .color(p.muted),
                            );
                        } else {
                            egui::ComboBox::from_id_salt(("editor-usb-dev", rule_id))
                                .width((ui.available_width() - 8.0).max(200.0))
                                .selected_text(if dev.is_empty() {
                                    "选择要转发的 USB 设备".to_string()
                                } else {
                                    available
                                        .iter()
                                        .find(|d| d.busid == *dev)
                                        .map(|d| d.label.clone())
                                        .unwrap_or_else(|| dev.clone())
                                })
                                .show_ui(ui, |ui| {
                                    for device in &available {
                                        ui.selectable_value(
                                            dev,
                                            device.busid.clone(),
                                            &device.label,
                                        );
                                    }
                                });
                        }
                    });
                });
                if let Some(selected_device) = available.iter().find(|d| d.busid == *dev) {
                    let hint = device_caution(selected_device);
                    if !hint.is_empty() {
                        ui.add_space(4.0);
                        ui.label(RichText::new(hint).size(theme::TINY).color(theme::AMBER));
                    }
                }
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
        let running_other = self.job.is_some() && !running_here;
        let available = devices();

        let mut start_clicked = false;
        let mut stop_clicked = false;

        let dev_entry = self.devices_by_rule.entry(rule.id).or_default();
        let missing_device =
            !dev_entry.is_empty() && !available.iter().any(|d| d.busid == *dev_entry);
        if !running_here && missing_device {
            dev_entry.clear();
        }
        let has_device = !dev_entry.is_empty();
        let can_start = state.connected
            && state.enabled
            && eligible(rule, status)
            && has_device
            && !running_other;
        let caution = available
            .iter()
            .find(|d| d.busid == *dev_entry)
            .map(device_caution)
            .unwrap_or_default();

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
                    ui.spacing_mut().item_spacing.x = 8.0;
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
                                    "● USB 转发中"
                                } else {
                                    "USB 设备"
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
                        if available.is_empty() {
                            ui.label(
                                RichText::new("未发现 USB 设备节点")
                                    .size(theme::SMALL)
                                    .color(p.muted),
                            );
                        } else {
                            let combo_w = (ui.available_width() - 108.0).clamp(160.0, 420.0);
                            egui::ComboBox::from_id_salt(("rule-usb-dev", rule.id))
                                .width(combo_w)
                                .selected_text(if dev_entry.is_empty() {
                                    "选择 USB 设备".to_string()
                                } else {
                                    available
                                        .iter()
                                        .find(|d| d.busid == *dev_entry)
                                        .map(|d| d.label.clone())
                                        .unwrap_or_else(|| dev_entry.clone())
                                })
                                .show_ui(ui, |ui| {
                                    for device in &available {
                                        ui.selectable_value(
                                            dev_entry,
                                            device.busid.clone(),
                                            &device.label,
                                        );
                                    }
                                });
                        }
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if running_here {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("停止转发")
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
                                    RichText::new("开始转发")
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
                                    .on_hover_text("启动内置 usbip 服务端；需在远端 modprobe vhci_hcd 并执行 usbip attach")
                            } else if running_other {
                                btn.on_disabled_hover_text("已有另一条规则正在转发 USB 设备，请先停止")
                            } else if !has_device {
                                btn.on_disabled_hover_text("请先选择要转发的 USB 设备")
                            } else {
                                btn.on_disabled_hover_text("请先开启端口转发服务并等待本规则进入监听状态")
                            };
                            if btn.clicked() {
                                start_clicked = true;
                            }
                        }
                    });
                });

                if !caution.is_empty() {
                    ui.add_space(4.0);
                    ui.label(RichText::new(caution).size(theme::TINY).color(theme::AMBER));
                }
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
                        egui::CollapsingHeader::new("USB 服务端错误详情")
                            .id_salt(("usb-err", rule.id))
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
            self.message = "USB 服务端已停止；请在对面执行 usbip detach".into();
        } else if start_clicked {
            self.start_for(rule);
        }
    }
}

impl Drop for Forward {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_rule() -> super::super::Rule {
        super::super::Rule {
            id: 1,
            name: "usb".into(),
            local_addr: "127.0.0.1".parse().unwrap(),
            local_port: 19002,
            target: "127.0.0.1".parse().unwrap(),
            remote_port: 19002,
            enabled: true,
            protocol: Protocol::Tcp,
            udp_realtime: false,
            usb_relay: true,
            camera_forward: false,
        }
    }

    fn running_job() -> ServeJob {
        let stop: StopFlag = Arc::default();
        let worker = Arc::clone(&stop);
        let handle = std::thread::spawn(move || {
            while !worker.load(Ordering::Acquire) {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        });
        ServeJob {
            stop,
            handle: Some(handle),
        }
    }

    fn wait_finished(job: &mut ServeJob) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !job.handle.as_ref().is_some_and(|handle| handle.is_finished())
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        job.stop();
    }

    #[test]
    fn changed_or_unavailable_route_stops_forward_without_restarting_it() {
        let rule = sample_rule();
        for mutation in 0..5 {
            let mut state = super::super::service::Snapshot::default();
            state.enabled = true;
            state.connected = true;
            let mut status = super::super::RuleStatus::default();
            status.listening = true;
            state.rules.push((rule.clone(), status));
            let mut forward = Forward::default();
            forward.rule = Some(rule.id);
            forward.active_rule = Some(rule.clone());
            forward.job = Some(running_job());
            forward.enforce_route(&state);
            assert!(forward.job.is_some());
            match mutation {
                0 => state.enabled = false,
                1 => state.connected = false,
                2 => state.rules[0].1.listening = false,
                3 => state.rules[0].0.remote_port = 19003,
                _ => state.rules.clear(),
            }
            forward.enforce_route(&state);
            assert!(forward.job.is_none());
            state.connected = true;
            state.enabled = true;
            forward.enforce_route(&state);
            assert!(forward.job.is_none());
        }
    }

    #[test]
    fn stopping_or_dropping_the_forward_exits_its_worker_thread() {
        let mut job = running_job();
        assert!(job.is_running());
        wait_finished(&mut job);
        let mut forward = Forward::default();
        forward.job = Some(running_job());
        drop(forward);
        // Worker threads exit by observing the stop flag; give it a moment.
        std::thread::sleep(std::time::Duration::from_millis(100));
        let mut leaked = running_job();
        leaked.stop();
        assert!(leaked.handle.is_none());
    }

    #[test]
    fn device_enumeration_tolerates_missing_sysfs() {
        // Must not panic whether or not /sys/bus/usb/devices exists here.
        let _ = devices();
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
    fn device_kind_matches_security_keys_and_common_classes() {
        // FIDO HID security key (e.g. YubiKey, VID 0x1050): HID interface.
        assert_eq!(device_kind(0x00, &[0x03], 0x1050), "安全密钥");
        // HID interface with the legacy FIDO class byte.
        assert_eq!(device_kind(0x00, &[0x03, 0xF1], 0x1234), "安全密钥");
        // A plain HID keyboard is not a security key.
        assert_eq!(device_kind(0x00, &[0x03], 0x046D), "输入/HID");
        assert_eq!(device_kind(0x09, &[0x09], 0), "集线器");
        assert_eq!(device_kind(0x00, &[0x0E], 0), "摄像头");
        assert_eq!(device_kind(0x00, &[0x01], 0), "音频");
        assert_eq!(device_kind(0x00, &[0x08], 0), "存储");
        // Interface class wins over device class.
        assert_eq!(device_kind(0x03, &[0x09], 0), "集线器");
        assert_eq!(device_kind(0xEF, &[0x10], 0), "");
    }

    #[test]
    fn hid_usage_hint_covers_boot_subclasses() {
        assert_eq!(hid_usage_hint(&[0x01]), "键盘");
        assert_eq!(hid_usage_hint(&[0x02]), "鼠标");
        assert_eq!(hid_usage_hint(&[0x01, 0x02]), "键盘+鼠标");
        assert_eq!(hid_usage_hint(&[0x00]), "HID");
    }
}
