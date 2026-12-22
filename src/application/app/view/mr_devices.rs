//! Native PICO streaming guidance and PCVR runtime preferences.
use super::*;

fn connection_section(ui: &mut egui::Ui) {
    section(ui, "PICO 原生串流 · UU 直连");
    ui.label("在头显中打开 OpenUUYC PICO，登录 UU 账号并选择这台电脑，然后点击「沉浸式连接」。");
    ui.label("桌面与应用窗口：连接后在头显的屏幕菜单中选择目标，画面通过 UU WebRTC 视频轨传输。");
    ui.label("PCVR 双眼画面：在头显沉浸菜单中选择「附加已有 VR 应用 → 附加 SteamVR 运行中场景」。电脑上需已有正在渲染的 SteamVR 场景。");
    ui.label(RichText::new("双眼串流与追踪仍需真实游戏和头显联测；下方运行时与驱动设置用于准备电脑端环境。").small().color(MUTED));
}

fn pcvr_section(app: &mut DeviceCenterApp, ui: &mut egui::Ui) {
    section(ui, "内置 PCVR · OpenXR 优先");
    use crate::pcvr::runtime::{self, Preference};
    let current = runtime::preference();
    if let Err(error) = &current {
        ui.label(egui::RichText::new(error.to_string()).color(theme::AMBER));
    }
    let old = current.unwrap_or_default();
    let mut selected = old;
    form_row(ui, "运行时偏好", "仅为游戏进程选择运行时，不改全局 OpenXR", |ui| {
        egui::ComboBox::from_id_salt("pcvr-runtime-preference")
            .width(238.0)
            .selected_text(selected.label())
            .show_ui(ui, |ui| {
                for preference in Preference::ALL {
                    ui.selectable_value(&mut selected, preference, preference.label());
                }
            });
    });
    if selected != old {
        if let Err(error) = runtime::set_preference(selected) {
            app.status = StatusMessage::error(error.to_string());
        }
    }
    ui.label(runtime::status());
    ui.add_space(4.0);
    if ui
        .add(crate::ui::controls::secondary(
            "复制 VRChat / OpenVR 的 Steam 启动选项",
        ))
        .clicked()
    {
        match runtime::plan().and_then(|plan| plan.steam_options(runtime::Api::OpenVr)) {
            Ok(options) => {
                ui.ctx().copy_text(options);
                app.status = StatusMessage::success(
                    "已复制；粘贴到该游戏的 Steam 启动选项，不会修改全局运行时",
                );
            }
            Err(error) => app.status = StatusMessage::error(error.to_string()),
        }
    }
    ui.small("Steam 已运行时需使用该游戏的启动选项，不能只给 steam -applaunch 设置环境。");
    ui.label("双眼链路已有代码与本地测试：内置 OpenXR 走受管设备与合成器导出，SteamVR 路线支持虚拟头显+双手柄驱动（含触觉回传）与连续跟随场景镜像（不会自动启动 SteamVR/游戏）。真实游戏/头显验收仍未完成。");
    ui.small("命令行诊断：OpenUUYC pico-vr driver-status / steamvr-mirror-probe / steamvr-mirror-attach。");

    ui.add_space(12.0);
    section(ui, "SteamVR 驱动管理");
    use crate::pcvr::driver_manager::{self, DriverMode};
    let drv = driver_manager::inspect();
    ui.label(driver_manager::summary(&drv));
    let mut mode = drv.mode;
    form_row(ui, "驱动模式", "切换后需重启 SteamVR 生效", |ui| {
        egui::ComboBox::from_id_salt("steamvr-driver-mode")
            .width(238.0)
            .selected_text(mode.label())
            .show_ui(ui, |ui| {
                for candidate in [DriverMode::Hmd, DriverMode::TrackerOnly] {
                    ui.selectable_value(&mut mode, candidate, candidate.label());
                }
            });
    });
    if mode != drv.mode {
        app.status = match driver_manager::set_driver_mode(mode) {
            Ok(()) => StatusMessage::success(format!("已切换为：{}", mode.label())),
            Err(e) => StatusMessage::error(e.to_string()),
        };
    }
    let mut multi = drv.activate_multiple_drivers;
    if ui
        .add_enabled(
            drv.steamvr_detected,
            egui::Checkbox::new(&mut multi, "允许 SteamVR 多驱动共存 (activateMultipleDrivers)"),
        )
        .changed()
    {
        app.status = match driver_manager::set_activate_multiple_drivers(multi) {
            Ok(()) => StatusMessage::success("已更新多驱动共存设置，重启 SteamVR 后生效"),
            Err(e) => StatusMessage::error(e.to_string()),
        };
    }
    ui.horizontal_wrapped(|ui| {
        if ui
            .add(crate::ui::controls::secondary("安装 / 更新 SteamVR 驱动"))
            .clicked()
        {
            app.status = match crate::pcvr::install_driver() {
                Ok(()) => StatusMessage::success(
                    "SteamVR 驱动已安装/更新（含虚拟头显与双手柄配置），重启 SteamVR 后生效",
                ),
                Err(e) => StatusMessage::error(e.to_string()),
            };
        }
        if ui
            .add(crate::ui::controls::secondary("卸载并反注册"))
            .clicked()
        {
            app.status = match driver_manager::uninstall(true) {
                Ok(_) => StatusMessage::success("已卸载并反注册 OpenUUYC SteamVR 驱动"),
                Err(e) => StatusMessage::error(e.to_string()),
            };
        }
        if drv.blocked_by_safe_mode
            && ui
                .add(crate::ui::controls::secondary("解除安全模式屏蔽"))
                .clicked()
        {
            app.status = match driver_manager::unblock_driver("openuuyc") {
                Ok(()) => StatusMessage::success("已解除安全模式屏蔽并启用 openuuyc"),
                Err(e) => StatusMessage::error(e.to_string()),
            };
        }
        if drv.backup_exists
            && ui
                .add(crate::ui::controls::secondary("恢复配置备份"))
                .clicked()
        {
            app.status = match driver_manager::restore_backup() {
                Ok(()) => StatusMessage::success("已恢复 openvrpaths.vrpath 备份"),
                Err(e) => StatusMessage::error(e.to_string()),
            };
        }
    });
    if !drv.external_drivers.is_empty() {
        ui.add_space(6.0);
        ui.small("已注册的外部驱动（openvrpaths.vrpath）：");
        for item in &drv.external_drivers {
            ui.horizontal(|ui| {
                let state = if item.blocked_by_safe_mode {
                    "已屏蔽"
                } else if item.enabled {
                    "启用"
                } else {
                    "禁用"
                };
                let label = format!("{} [{} · {}]", item.name, item.kind, state);
                if item.potential_conflict && item.enabled {
                    ui.colored_label(theme::AMBER, label);
                } else {
                    ui.label(label);
                }
                if ui
                    .small_button(if item.enabled { "禁用" } else { "启用" })
                    .clicked()
                {
                    app.status = match driver_manager::set_driver_enabled(&item.name, !item.enabled)
                    {
                        Ok(()) => StatusMessage::success("已更新驱动启用状态，重启 SteamVR 后生效"),
                        Err(e) => StatusMessage::error(e.to_string()),
                    };
                }
                if ui.small_button("移除").clicked() {
                    app.status = match driver_manager::remove_external_driver(&item.path) {
                        Ok(()) => StatusMessage::success("已从 external_drivers 移除"),
                        Err(e) => StatusMessage::error(e.to_string()),
                    };
                }
            });
            ui.small(&item.path);
        }
    }
}

impl DeviceCenterApp {
    pub(super) fn mr_devices_page(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("MR 与头显").size(theme::TITLE).strong());
        ui.add_space(18.0);
        self.alert(ui);
        crate::ui::controls::page_scroll("center-mr-scroll").show(ui, |ui| {
            connection_section(ui);
            pcvr_section(self, ui);
        });
    }
}
