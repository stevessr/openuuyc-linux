use super::{
    Rule,
    service::{Command, Handle, new_id},
};
use crate::ui::{controls, theme, window_manager};
use anyhow::{Context, Result};
use egui::{RichText, vec2};
use std::sync::Arc;

pub(crate) fn open(
    client: Arc<crate::account::client::AuthenticatedClient>,
    device: crate::account::api::DeviceInfo,
    options: crate::media::ConnectionMediaOptions,
) -> Result<()> {
    crate::account::api::validate_device_id(&device.device_id)?;
    let runtime = tokio::runtime::Handle::current();
    let key = format!("ports:{}:{}", client.device_id(), device.device_id);
    let viewport = egui::ViewportBuilder::default()
        .with_title(format!("OpenUUYC · {} · 端口转发", device.alias))
        .with_icon(crate::ui::branding::icon(false))
        .with_inner_size(theme::MAPPING_WINDOW_SIZE)
        .with_min_inner_size(theme::MAPPING_WINDOW_MIN);
    window_manager::send(window_manager::Request::Open {
        key,
        config: crate::ui::WindowConfig {
            viewport,
            centered: true,
            notification: false,
            floating: false,
            tray_on_start: false,
        },
        factory: Box::new(move |ctx, _| {
            theme::configure(ctx);
            let _enter = runtime.enter();
            let handle = super::service::start(Arc::clone(&client), device.clone(), options);
            Box::new(PortWindow {
                client,
                alias: device.alias,
                handle,
                editor: Editor::default(),
                #[cfg(target_os = "linux")]
                camera: super::camera::Capture::default(),
                #[cfg(target_os = "linux")]
                usb: super::usb::Forward::default(),
            })
        }),
    })
}
struct PortWindow {
    client: Arc<crate::account::client::AuthenticatedClient>,
    alias: String,
    handle: Handle,
    editor: Editor,
    #[cfg(target_os = "linux")]
    camera: super::camera::Capture,
    #[cfg(target_os = "linux")]
    usb: super::usb::Forward,
}
impl Drop for PortWindow {
    fn drop(&mut self) {
        // Closing a confirmation is cancellation, not takeover consent.
        // An already running service still outlives its management window.
        if self.handle.snapshot().takeover.is_some() {
            self.handle.set_enabled(false);
        }
    }
}
impl crate::ui::App for PortWindow {
    fn ui(&mut self, ui: &mut egui::Ui) {
        if !self.client.is_active() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        theme::sync_egui(ui.ctx());
        let p = theme::live();
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(p.bg)
                    .inner_margin(theme::MAPPING_MARGIN),
            )
            .show(ui, |ui| {
                self.editor.show(
                    ui,
                    &self.alias,
                    &self.handle,
                    #[cfg(target_os = "linux")]
                    &mut self.camera,
                    #[cfg(target_os = "linux")]
                    &mut self.usb,
                );
            });
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(200));
    }
}
#[derive(Default)]
struct Editor {
    form: Option<Form>,
    error: Option<String>,
    delete: Option<Rule>,
}
struct Form {
    id: u64,
    name: String,
    local_addr: String,
    local: String,
    target: String,
    remote: String,
    enabled: bool,
    protocol: super::Protocol,
    udp_realtime: bool,
    usb_relay: bool,
    camera_forward: bool,
    new: bool,
    focus: bool,
}
impl From<&Rule> for Form {
    fn from(r: &Rule) -> Self {
        Self {
            id: r.id,
            name: r.name.clone(),
            local_addr: r.local_addr.to_string(),
            local: r.local_port.to_string(),
            target: r.target.to_string(),
            remote: r.remote_port.to_string(),
            enabled: r.enabled,
            protocol: r.protocol,
            udp_realtime: r.udp_realtime,
            usb_relay: r.usb_relay,
            camera_forward: r.camera_forward,
            new: false,
            focus: true,
        }
    }
}
impl Form {
    fn rule(&self) -> Result<Rule> {
        let rule = Rule {
            id: self.id,
            name: self.name.trim().into(),
            local_addr: self
                .local_addr
                .trim()
                .parse()
                .context("请输入有效的本机监听地址（IPv4 或 IPv6）")?,
            local_port: self.local.trim().parse().context("本地端口应为 1–65535")?,
            target: self
                .target
                .trim()
                .parse()
                .context("请输入有效的 IPv4 或 IPv6 地址")?,
            remote_port: self.remote.trim().parse().context("目标端口应为 1–65535")?,
            enabled: self.enabled,
            protocol: self.protocol,
            udp_realtime: self.udp_realtime,
            usb_relay: self.usb_relay,
            camera_forward: self.camera_forward,
        };
        rule.validate()?;
        Ok(rule)
    }
}
impl Editor {
    fn begin_camera(&mut self) {
        self.begin_add();
        let form = self.form.as_mut().unwrap();
        form.name = "Linux 摄像头".into();
        form.local = "19001".into();
        form.remote = "19001".into();
        form.camera_forward = true;
    }
    fn begin_usb(&mut self) {
        self.begin_add();
        let form = self.form.as_mut().unwrap();
        form.name = "Linux USB 设备".into();
        form.local = "19002".into();
        form.remote = "19002".into();
        form.usb_relay = true;
    }
    fn begin_osc(&mut self) {
        self.begin_add();
        let form = self.form.as_mut().unwrap();
        form.name = "VRChat OSC 追踪".into();
        form.protocol = super::Protocol::Udp;
        form.udp_realtime = true;
        form.local = "9000".into();
        form.remote = "9000".into();
    }
    fn submit(&mut self, handle: &Handle, command: Command) -> bool {
        match handle.send(command) {
            Ok(()) => {
                self.error = None;
                true
            }
            Err(error) => {
                self.error = Some(error.to_string());
                false
            }
        }
    }
    fn begin_add(&mut self) {
        self.form = Some(Form {
            id: new_id(),
            name: String::new(),
            local_addr: "127.0.0.1".into(),
            local: String::new(),
            target: "127.0.0.1".into(),
            remote: String::new(),
            enabled: true,
            protocol: super::Protocol::Tcp,
            udp_realtime: false,
            usb_relay: false,
            camera_forward: false,
            new: true,
            focus: true,
        });
        self.error = None;
    }
    fn show(
        &mut self,
        ui: &mut egui::Ui,
        alias: &str,
        handle: &Handle,
        #[cfg(target_os = "linux")] camera: &mut super::camera::Capture,
        #[cfg(target_os = "linux")] usb: &mut super::usb::Forward,
    ) {
        let p = theme::live();
        let snapshot = handle.snapshot();
        #[cfg(target_os = "linux")]
        {
            camera.tick(&snapshot);
            usb.tick(&snapshot);
        }
        ui.horizontal(|ui| {
            let left = (ui.available_width() - 210.0).max(200.0);
            ui.allocate_ui_with_layout(
                vec2(left, 32.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.label(
                        RichText::new("端口转发")
                            .size(theme::DIALOG_TITLE)
                            .color(p.text)
                            .strong(),
                    );
                    ui.add_space(8.0);
                    ui.add(egui::Label::new(RichText::new(alias).color(p.muted)).truncate())
                        .on_hover_text(alias);
                },
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut enabled = snapshot.enabled;
                if controls::switch(ui, &mut enabled)
                    .on_hover_text("启停此设备的全部端口转发")
                    .changed()
                {
                    handle.set_enabled(enabled);
                }
                ui.add_space(4.0);
                let (label, color) = if !snapshot.enabled {
                    ("服务已关闭", p.muted)
                } else if snapshot.busy {
                    ("连接中…", p.muted)
                } else if snapshot.takeover.is_some() {
                    ("等待确认", p.muted)
                } else if snapshot.connected {
                    ("服务运行中", theme::GREEN)
                } else {
                    ("连接失败", theme::RED)
                };
                ui.label(RichText::new(label).size(theme::COMPACT_TEXT).color(color));
            });
        });
        ui.label(
            RichText::new(if snapshot.enabled {
                "关闭此窗口后，端口转发服务仍保持运行（本机摄像头 / USB 采集随窗口关闭停止）"
            } else {
                "开启服务后使用下方规则；摄像头与 USB 设备选择及启停直接内嵌在对应规则中"
            })
            .size(theme::SMALL)
            .color(p.muted),
        );
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("转发规则").color(p.text).strong());
            ui.label(RichText::new(snapshot.rules.len().to_string()).color(p.muted));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if snapshot.enabled
                    && !snapshot.busy
                    && !snapshot.connected
                    && ui.add(controls::quiet_button("重新连接")).clicked()
                {
                    self.submit(handle, Command::Retry);
                }
                if !snapshot.rules.is_empty() && ui.add(controls::primary("添加规则")).clicked()
                {
                    self.begin_add();
                }
                if ui.add(controls::quiet_button("VRChat OSC"))
                    .on_hover_text("创建 UDP 9000 转发草稿：将本机 OSC 追踪数据送到远端 VRChat。需在游戏内开启 OSC；不包含 OSCQuery 自动发现或 9001 回传。")
                    .clicked()
                {
                    self.begin_osc();
                }
                if ui.add(controls::quiet_button("USB 设备"))
                    .on_hover_text("创建 USB 设备转发规则：可在规则中直接选择本机 USB 设备并启停内置 usbip 中继。")
                    .clicked()
                {
                    self.begin_usb();
                }
                if ui.add(controls::quiet_button("摄像头"))
                    .on_hover_text("创建摄像头发射规则：可在规则中直接选择本机 V4L2 摄像头、格式与分辨率并启停发送。")
                    .clicked()
                {
                    self.begin_camera();
                }
            });
        });
        crate::ui::controls::observe_notice(
            ui.ctx(),
            "mapping-service",
            "端口转发",
            crate::ui::controls::DialogIcon::Error,
            snapshot.error.as_deref(),
        );
        if self.form.is_none()
            && let Some(error) = self.error.take()
        {
            crate::ui::controls::notice(
                ui.ctx(),
                "mapping-operation",
                "端口转发",
                crate::ui::controls::DialogIcon::Error,
                error,
            );
        }
        ui.add_space(10.0);
        let body_height = (ui.available_height() - 32.0).max(180.0);
        egui::Frame::new()
            .fill(p.sidebar)
            .stroke(egui::Stroke::new(1.0, p.line))
            .corner_radius(theme::PANEL_RADIUS)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if snapshot.rules.is_empty() {
                    if controls::mapping_empty(ui, alias, body_height) {
                        self.begin_add();
                    }
                } else {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    controls::mapping_table_header(ui);
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .max_height(body_height - theme::MAPPING_TABLE_HEADER)
                        .show(ui, |ui| {
                            for (index, (rule, status)) in snapshot.rules.iter().enumerate() {
                                ui.push_id(rule.id, |ui| {
                                    let local =
                                        std::net::SocketAddr::new(rule.local_addr, rule.local_port)
                                            .to_string();
                                    let target = format!(
                                        "{} · {}",
                                        rule.protocol.label(),
                                        std::net::SocketAddr::new(rule.target, rule.remote_port)
                                    );
                                    let (label, color) = if !snapshot.enabled {
                                        ("服务关闭".into(), p.muted)
                                    } else if !rule.enabled {
                                        ("已停用".into(), p.muted)
                                    } else if status.error.is_some() && !status.listening {
                                        ("监听异常".into(), theme::RED)
                                    } else if !status.listening {
                                        ("等待连接".into(), p.muted)
                                    } else if rule.protocol == super::Protocol::Udp {
                                        (
                                            if status.error.is_some() {
                                                "UDP 转发异常"
                                            } else {
                                                "UDP 监听中"
                                            }
                                            .into(),
                                            if status.error.is_some() {
                                                theme::RED
                                            } else {
                                                theme::GREEN
                                            },
                                        )
                                    } else {
                                        match &status.probe {
                                            super::ProbeStatus::Unknown => {
                                                ("等待探测".into(), p.muted)
                                            }
                                            super::ProbeStatus::Reachable { millis, .. } => {
                                                (format!("TCP {:.0} ms", millis), theme::GREEN)
                                            }
                                            super::ProbeStatus::Unreachable(_) => {
                                                ("TCP 不可达".into(), theme::RED)
                                            }
                                        }
                                    };
                                    let reachable = if !snapshot.enabled || !status.listening {
                                        None
                                    } else {
                                        match status.probe {
                                            super::ProbeStatus::Reachable { .. } => Some(true),
                                            super::ProbeStatus::Unreachable(_) => Some(false),
                                            _ => None,
                                        }
                                    };
                                    let http = snapshot.enabled
                                        && status.listening
                                        && matches!(
                                            status.probe,
                                            super::ProbeStatus::Reachable { http: true, .. }
                                        );
                                    let url = http.then(|| {
                                        let address = if rule.local_addr.is_unspecified() {
                                            if rule.local_addr.is_ipv4() {
                                                std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
                                            } else {
                                                std::net::IpAddr::V6(std::net::Ipv6Addr::LOCALHOST)
                                            }
                                        } else {
                                            rule.local_addr
                                        };
                                        format!(
                                            "http://{}/",
                                            std::net::SocketAddr::new(address, rule.local_port)
                                        )
                                    });
                                    let detail = if status.listening {
                                        format!("{} 个连接", status.connections)
                                    } else {
                                        String::new()
                                    };
                                    let hint = if rule.protocol == super::Protocol::Udp {
                                        status.error.as_deref().unwrap_or(
                                            "UDP 仅在本地收到数据报后连接目标，不进行 TCP 探测",
                                        )
                                    } else {
                                        match &status.probe {
                                            super::ProbeStatus::Unreachable(error) => {
                                                error.as_str()
                                            }
                                            _ => "经 UU 链路确认远端 TCP 建连；每 30 秒探测一次",
                                        }
                                    };
                                    let speed = if !snapshot.enabled || !rule.enabled {
                                        "—".into()
                                    } else {
                                        format!(
                                            "↑ {}/s\n↓ {}/s",
                                            bytes(status.send_rate.max(0.0) as u64),
                                            bytes(status.receive_rate.max(0.0) as u64)
                                        )
                                    };
                                    let mut traffic = format!(
                                        "↑ {}\n↓ {}",
                                        bytes(status.total_sent),
                                        bytes(status.total_received)
                                    );
                                    if rule.protocol == super::Protocol::Udp {
                                        traffic.push_str(&format!(
                                            " · 本地丢弃 {} 包",
                                            status.udp_dropped
                                        ));
                                    }
                                    #[cfg(target_os = "linux")]
                                    let has_inline_camera =
                                        rule.camera_forward || camera.is_running_for(rule.id);
                                    #[cfg(not(target_os = "linux"))]
                                    let has_inline_camera = false;
                                    #[cfg(target_os = "linux")]
                                    let has_inline_usb =
                                        rule.usb_relay || usb.is_running_for(rule.id);
                                    #[cfg(not(target_os = "linux"))]
                                    let has_inline_usb = false;
                                    let has_inline = has_inline_camera || has_inline_usb;
                                    let is_last = index + 1 == snapshot.rules.len();
                                    match controls::mapping_row(
                                        ui,
                                        controls::MappingRow {
                                            name: &rule.name,
                                            local: &local,
                                            target: &target,
                                            status: &label,
                                            detail: &detail,
                                            hint,
                                            speed: &speed,
                                            traffic: &traffic,
                                            reachable,
                                            url: url.as_deref(),
                                            probing: status.probing,
                                            can_probe: rule.protocol == super::Protocol::Tcp
                                                && snapshot.enabled
                                                && rule.enabled
                                                && status.listening,
                                            enabled: rule.enabled,
                                            color,
                                        },
                                        is_last || has_inline,
                                    ) {
                                        controls::MappingRowAction::None => {}
                                        controls::MappingRowAction::Probe => {
                                            self.submit(handle, Command::Probe(rule.id));
                                        }
                                        controls::MappingRowAction::Enable(value) => {
                                            self.submit(handle, Command::Enable(rule.id, value));
                                        }
                                        controls::MappingRowAction::Edit => {
                                            self.form = Some(Form::from(rule));
                                            self.error = None;
                                        }
                                        controls::MappingRowAction::Delete => {
                                            self.delete = Some(rule.clone());
                                        }
                                    }
                                    #[cfg(target_os = "linux")]
                                    if has_inline {
                                        egui::Frame::new()
                                            .inner_margin(egui::Margin {
                                                left: 12,
                                                right: 12,
                                                top: 0,
                                                bottom: 10,
                                            })
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                if has_inline_camera {
                                                    camera.render_rule_controls(
                                                        ui,
                                                        rule,
                                                        status,
                                                        &snapshot,
                                                    );
                                                }
                                                if has_inline_camera && has_inline_usb {
                                                    ui.add_space(6.0);
                                                }
                                                if has_inline_usb {
                                                    usb.render_rule_controls(
                                                        ui,
                                                        rule,
                                                        status,
                                                        &snapshot,
                                                    );
                                                }
                                            });
                                        if !is_last {
                                            let (sep, _) = ui.allocate_exact_size(
                                                vec2(ui.available_width(), 1.0),
                                                egui::Sense::hover(),
                                            );
                                            ui.painter().hline(
                                                (sep.left() + 12.0)..=(sep.right() - 12.0),
                                                sep.center().y,
                                                egui::Stroke::new(1.0, p.line),
                                            );
                                        }
                                    }
                                    crate::ui::controls::observe_notice(
                                        ui.ctx(),
                                        ("mapping-rule", rule.id),
                                        "转发规则异常",
                                        crate::ui::controls::DialogIcon::Error,
                                        status.error.as_deref(),
                                    );
                                });
                            }
                        });
                }
            });
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("端口转发")
                    .size(theme::SMALL)
                    .color(p.muted),
            );
        });
        if snapshot.enabled
            && let Some(request) = &snapshot.takeover
        {
            match crate::session::controller::takeover::confirmation(ui.ctx(), &request.device) {
                Some(true) => {
                    self.submit(
                        handle,
                        Command::Takeover(
                            request.id,
                            crate::session::controller::takeover::Approval::confirmed(
                                &request.device,
                            ),
                        ),
                    );
                }
                Some(false) => handle.set_enabled(false),
                None => {}
            }
        } else {
            self.dialogs(
                ui.ctx(),
                handle,
                #[cfg(target_os = "linux")]
                camera,
                #[cfg(target_os = "linux")]
                usb,
            );
        }
    }
    fn dialogs(
        &mut self,
        ctx: &egui::Context,
        handle: &Handle,
        #[cfg(target_os = "linux")] camera: &mut super::camera::Capture,
        #[cfg(target_os = "linux")] usb: &mut super::usb::Forward,
    ) {
        let p = theme::live();
        if let Some(form) = &mut self.form {
            let mut save = false;
            let mut cancel = false;
            let modal = egui::Modal::new(egui::Id::new("port-rule-editor"))
                .frame(controls::dialog_frame())
                .show(ctx, |ui| {
                    ui.set_width(theme::MAPPING_DIALOG_WIDTH);
                    cancel = crate::ui::controls::dialog_header(
                        ui,
                        if form.new {
                            "添加规则"
                        } else {
                            "编辑规则"
                        },
                        crate::ui::controls::DialogIcon::Edit,
                        true,
                    );
                    let mut enter_submit = false;
                    // Rule mode segmented pills so camera / USB forwarding live directly inside rules
                    ui.label(
                        RichText::new("规则类型")
                            .size(theme::COMPACT_TEXT)
                            .color(p.muted),
                    );
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let mode_pill =
                            |ui: &mut egui::Ui, label: &str, selected: bool| -> egui::Response {
                                ui.add(
                                    egui::Button::new(
                                        RichText::new(label)
                                            .size(theme::SMALL)
                                            .color(if selected { p.on_selected } else { p.text }),
                                    )
                                    .fill(if selected { p.selected } else { p.surface })
                                    .stroke(egui::Stroke::new(
                                        1.0,
                                        if selected {
                                            p.accent.gamma_multiply(0.55)
                                        } else {
                                            p.line
                                        },
                                    ))
                                    .corner_radius(theme::PILL_RADIUS)
                                    .min_size(vec2(0.0, 28.0)),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                            };
                        let is_general = !form.camera_forward && !form.usb_relay;
                        if mode_pill(ui, "通用端口", is_general).clicked() {
                            form.camera_forward = false;
                            form.usb_relay = false;
                        }
                        #[cfg(target_os = "linux")]
                        {
                            if mode_pill(ui, "摄像头发射", form.camera_forward).clicked() {
                                form.camera_forward = true;
                                form.usb_relay = false;
                                form.protocol = super::Protocol::Tcp;
                                form.udp_realtime = false;
                                if form.name.trim().is_empty() {
                                    form.name = "Linux 摄像头".into();
                                }
                                if form.local.trim().is_empty() {
                                    form.local = "19001".into();
                                }
                                if form.remote.trim().is_empty() {
                                    form.remote = "19001".into();
                                }
                            }
                            if mode_pill(ui, "USB 设备转发", form.usb_relay).clicked() {
                                form.usb_relay = true;
                                form.camera_forward = false;
                                form.protocol = super::Protocol::Tcp;
                                form.udp_realtime = false;
                                if form.name.trim().is_empty() {
                                    form.name = "Linux USB 设备".into();
                                }
                                if form.local.trim().is_empty() {
                                    form.local = "19002".into();
                                }
                                if form.remote.trim().is_empty() {
                                    form.remote = "19002".into();
                                }
                            }
                        }
                    });
                    ui.add_space(10.0);

                    let name_resp = field(ui, "规则名称", &mut form.name, "例如：开发服务");
                    if form.focus {
                        name_resp.request_focus();
                        form.focus = false;
                    }
                    enter_submit |=
                        name_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    ui.add_space(6.0);
                    let protocol_locked = form.camera_forward || form.usb_relay;
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("协议").size(theme::COMPACT_TEXT).color(p.muted));
                        ui.add_enabled_ui(!protocol_locked, |ui| {
                            egui::ComboBox::from_id_salt("mapping-protocol")
                                .selected_text(form.protocol.label())
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut form.protocol,
                                        super::Protocol::Tcp,
                                        "TCP",
                                    );
                                    ui.selectable_value(
                                        &mut form.protocol,
                                        super::Protocol::Udp,
                                        "UDP",
                                    );
                                });
                        });
                        if protocol_locked {
                            ui.label(
                                RichText::new("此规则类型固定使用 TCP")
                                    .size(theme::TINY)
                                    .color(p.muted),
                            );
                        }
                    });
                    if form.protocol == super::Protocol::Udp {
                        ui.checkbox(&mut form.udp_realtime, "丢弃本地排队超过 100 ms 的 UDP 数据")
                            .on_hover_text("适用于 OSC 追踪；不影响已经进入可靠传输通道的数据。普通 UDP 请求建议关闭。");
                        ui.label(
                            RichText::new("UDP 需要两端 OpenUUYC；弱网下可靠传输可能增加等待。")
                                .size(theme::TINY)
                                .color(p.muted),
                        );
                    }
                    #[cfg(target_os = "linux")]
                    if form.camera_forward {
                        ui.add_space(8.0);
                        camera.render_editor_fields(ui, form.id);
                    }
                    #[cfg(target_os = "linux")]
                    if form.usb_relay {
                        ui.add_space(8.0);
                        usb.render_editor_fields(ui, form.id);
                    }
                    ui.add_space(14.0);
                    ui.columns(2, |columns| {
                        egui::Frame::new()
                            .fill(p.surface)
                            .stroke(egui::Stroke::new(1.0, p.line))
                            .corner_radius(theme::PANEL_RADIUS)
                            .inner_margin(14)
                            .show(&mut columns[0], |ui| {
                                ui.set_width(ui.available_width());
                                ui.set_min_height(theme::MAPPING_ENDPOINT_HEIGHT);
                                ui.label(RichText::new("本机").color(p.text).strong());
                                ui.label(
                                    RichText::new("提供访问入口")
                                        .size(theme::COMPACT_TEXT)
                                        .color(p.muted),
                                );
                                ui.add_space(12.0);
                                let r1 = field(ui, "监听地址", &mut form.local_addr, "127.0.0.1");
                                ui.add_space(10.0);
                                let r2 = field(ui, "本地端口", &mut form.local, "例如：8080");
                                enter_submit |= (r1.lost_focus() || r2.lost_focus())
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            });
                        egui::Frame::new()
                            .fill(p.surface)
                            .stroke(egui::Stroke::new(1.0, p.line))
                            .corner_radius(theme::PANEL_RADIUS)
                            .inner_margin(14)
                            .show(&mut columns[1], |ui| {
                                ui.set_width(ui.available_width());
                                ui.set_min_height(theme::MAPPING_ENDPOINT_HEIGHT);
                                ui.label(RichText::new("目标服务").color(p.text).strong());
                                ui.label(
                                    RichText::new("由被控设备访问")
                                        .size(theme::COMPACT_TEXT)
                                        .color(p.muted),
                                );
                                ui.add_space(12.0);
                                let r3 = field(ui, "目标 IP", &mut form.target, "127.0.0.1");
                                ui.add_space(10.0);
                                let r4 = field(ui, "目标端口", &mut form.remote, "例如：8000");
                                enter_submit |= (r3.lost_focus() || r4.lost_focus())
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            });
                    });
                    ui.add_space(12.0);
                    if let Some(error) = &self.error {
                        ui.add(
                            egui::Label::new(
                                RichText::new(error).size(theme::SMALL).color(theme::RED),
                            )
                            .wrap(),
                        );
                    }
                    let (accept, dismiss) = crate::ui::controls::dialog_actions(
                        ui,
                        Some(crate::ui::controls::DialogAction::new(if form.new {
                            "添加规则"
                        } else {
                            "保存更改"
                        })),
                        Some("取消"),
                    );
                    save = accept || enter_submit;
                    cancel |= dismiss;
                });
            if save {
                match form.rule() {
                    Ok(rule) => {
                        if self.submit(handle, Command::Save(rule)) {
                            self.form = None;
                        }
                    }
                    Err(error) => self.error = Some(error.to_string()),
                }
            } else if cancel || modal.should_close() {
                self.form = None;
                self.error = None;
            }
        }
        if let Some(rule) = self.delete.clone() {
            let mut confirm = false;
            let mut cancel = false;
            let modal = egui::Modal::new(egui::Id::new("port-rule-delete"))
                .frame(controls::dialog_frame())
                .show(ctx, |ui| {
                    ui.set_width(theme::MAPPING_DIALOG_WIDTH);
                    cancel = crate::ui::controls::dialog_header(
                        ui,
                        "删除转发规则？",
                        crate::ui::controls::DialogIcon::Warning,
                        true,
                    );
                    ui.label(format!("将删除“{}”，并关闭它的现有连接。", rule.name));
                    let (accept, dismiss) = crate::ui::controls::dialog_actions(
                        ui,
                        Some(crate::ui::controls::DialogAction::new("删除").danger(true)),
                        Some("取消"),
                    );
                    confirm = accept;
                    cancel |= dismiss;
                });
            if confirm {
                self.submit(handle, Command::Delete(rule.id));
                self.delete = None;
            } else if cancel || modal.should_close() {
                self.delete = None;
            }
        }
    }
}
fn bytes(n: u64) -> String {
    if n >= 1024 * 1024 {
        format!("{:.1} MiB", n as f64 / 1048576.0)
    } else {
        format!("{:.1} KiB", n as f64 / 1024.0)
    }
}

fn field(ui: &mut egui::Ui, label: &str, value: &mut String, hint: &str) -> egui::Response {
    ui.label(
        RichText::new(label)
            .size(theme::COMPACT_TEXT)
            .color(theme::live().muted),
    );
    ui.add_sized(
        vec2(ui.available_width(), controls::HEIGHT),
        controls::singleline(value, controls::HEIGHT).hint_text(hint),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usb_preset_enables_the_relay_without_touching_devices() {
        let mut editor = Editor::default();
        editor.begin_usb();
        let form = editor.form.as_ref().unwrap();
        assert!(form.new);
        let rule = form.rule().unwrap();
        assert_eq!(rule.protocol, super::super::Protocol::Tcp);
        assert!(rule.usb_relay);
        assert!(!rule.udp_realtime);
        assert!(rule.local_addr.is_loopback());
        assert!(rule.target.is_loopback());
        assert_eq!((rule.local_port, rule.remote_port), (19002, 19002));
        // Editing the draft keeps the relay pairing enabled.
        assert!(Form::from(&rule).rule().unwrap().usb_relay);
    }

    #[test]
    fn camera_preset_does_not_start_capture() {
        let mut editor = Editor::default();
        editor.begin_camera();
        let form = editor.form.as_ref().unwrap();
        assert!(form.new);
        let rule = form.rule().unwrap();
        assert_eq!(rule.protocol, super::super::Protocol::Tcp);
        assert!(!rule.udp_realtime);
        assert!(rule.local_addr.is_loopback());
        assert!(rule.target.is_loopback());
        assert_eq!((rule.local_port, rule.remote_port), (19001, 19001));
    }

    #[test]
    fn osc_preset_is_an_editable_loopback_udp_draft() {
        let mut editor = Editor::default();
        editor.begin_osc();
        let form = editor.form.as_mut().unwrap();
        assert!(form.new);
        let rule = form.rule().unwrap();
        assert_eq!(rule.protocol, super::super::Protocol::Udp);
        assert!(rule.udp_realtime);
        assert!(Form::from(&rule).rule().unwrap().udp_realtime);
        assert!(rule.local_addr.is_loopback());
        assert!(rule.target.is_loopback());
        assert_eq!((rule.local_port, rule.remote_port), (9000, 9000));
        form.local = "19000".into();
        assert_eq!(form.rule().unwrap().local_port, 19000);
    }
}
