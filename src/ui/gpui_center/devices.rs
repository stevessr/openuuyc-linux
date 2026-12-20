//! Material Design 3 device list & device detail pages.
use super::*;
use crate::application::app::gpui_bridge::DeviceGroup;

struct HwTile {
    label: String,
    primary: String,
    subtitle: Option<String>,
    badge: Option<String>,
    chips: Vec<String>,
    icon: &'static str,
    tint: Tint,
    copy_value: String,
}

fn is_oem_placeholder(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    lower.is_empty()
        || lower.contains("to be filled")
        || matches!(
            lower.as_str(),
            "default string"
                | "not specified"
                | "none"
                | "n/a"
                | "unknown"
                | "system product name"
                | "system manufacturer"
                | "o.e.m."
                | "oem"
        )
}

fn format_cpu_spec(raw: &str) -> (String, Option<String>) {
    let trimmed = raw.trim();
    if let Some((model, freq)) = trimmed.split_once(" @ ") {
        let model = model.trim();
        let freq = freq.trim();
        if !model.is_empty() && !freq.is_empty() {
            return (model.to_owned(), Some(freq.to_owned()));
        }
    }
    (trimmed.to_owned(), None)
}

fn format_memory_spec(raw: &str) -> (String, Option<String>) {
    let trimmed = raw.trim();
    let mut parts = trimmed.split_whitespace();
    if let (Some(num_str), Some(unit)) = (parts.next(), parts.next())
        && parts.next().is_none()
        && let Ok(val) = num_str.parse::<f64>()
    {
        let unit_upper = unit.to_ascii_uppercase();
        if matches!(unit_upper.as_str(), "MB" | "MIB") && val >= 1024.0 {
            let gb = val / 1024.0;
            let primary = if (gb - gb.round()).abs() < 0.05 {
                format!("{:.0} GB", gb.round())
            } else {
                format!("{gb:.1} GB")
            };
            return (primary, Some(trimmed.to_owned()));
        }
    }
    (trimmed.to_owned(), None)
}

fn format_motherboard_spec(raw: &str) -> (String, Option<String>, Option<String>) {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    let m_key = "manufacturer:";
    let p_key = "product:";
    if let Some(m_pos) = lower.find(m_key) {
        let after_m = &trimmed[m_pos + m_key.len()..];
        let (vendor, product) = if let Some(rel_p) = lower[m_pos + m_key.len()..].find(p_key) {
            let v = after_m[..rel_p].trim();
            let p = after_m[rel_p + p_key.len()..].trim();
            (v, p)
        } else {
            (after_m.trim(), "")
        };
        let vendor_clean = (!is_oem_placeholder(vendor)).then_some(vendor);
        let product_clean = (!is_oem_placeholder(product)).then_some(product);
        return match (vendor_clean, product_clean) {
            (Some(v), Some(p)) => (p.to_owned(), Some(v.to_owned()), None),
            (Some(v), None) => (v.to_owned(), None, Some("主板厂商".to_owned())),
            (None, Some(p)) => (p.to_owned(), None, None),
            (None, None) => (trimmed.to_owned(), None, None),
        };
    }
    (trimmed.to_owned(), None, None)
}

fn split_gpu_spec(raw: &str) -> (String, Option<String>, Vec<String>) {
    let mut gpus: Vec<String> = raw
        .split('|')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    if gpus.is_empty() {
        return ("未提供".to_owned(), None, Vec::new());
    }
    let primary = gpus.remove(0);
    let badge = (!gpus.is_empty()).then(|| format!("{} 项", gpus.len() + 1));
    (primary, badge, gpus)
}

fn extra_hw_icon_and_tint(key: &str) -> (&'static str, Tint) {
    if key.contains("屏幕") || key.contains("显示") || key.contains("分辨率") {
        ("monitor", Tint::Teal)
    } else if key.contains("磁盘") || key.contains("硬盘") || key.contains("存储") {
        ("hard_drive", Tint::Amber)
    } else if key.contains("网卡") || key.contains("MAC") || key.contains("网络") {
        ("settings_ethernet", Tint::Orange)
    } else if key.contains("IP") || key.contains("地址") {
        ("router", Tint::Blue)
    } else if key.contains("名称") || key.contains("主机") {
        ("computer", Tint::Teal)
    } else if key.contains("内存") {
        ("memory_alt", Tint::Green)
    } else if key.contains("处理器") || key.contains("CPU") {
        ("memory", Tint::Blue)
    } else if key.contains("显卡") || key.contains("GPU") {
        ("developer_board", Tint::Purple)
    } else if key.contains("主板") {
        ("dns", Tint::Orange)
    } else {
        ("tune", Tint::Pink)
    }
}

impl ControlCenter {
    pub(super) fn render_devices_page(
        &self,
        management: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let query = self.search_input.read(cx).value().trim().to_lowercase();
        let base_devices: Vec<&DeviceItem> = self
            .snap
            .devices
            .iter()
            .filter(|d| management || d.viewing)
            .collect();
        let total = base_devices.len();
        let online_count = base_devices.iter().filter(|d| d.online).count();
        let offline_count = total.saturating_sub(online_count);

        let mut filtered: Vec<&DeviceItem> = base_devices
            .into_iter()
            .filter(|d| {
                let pass_filter = match self.filter {
                    DeviceFilter::All => true,
                    DeviceFilter::Online => d.online,
                    DeviceFilter::Offline => !d.online,
                };
                pass_filter
                    && (query.is_empty()
                        || d.name.to_lowercase().contains(&query)
                        || d.id.to_lowercase().contains(&query)
                        || d.platform_label.to_lowercase().contains(&query)
                        || d.version.to_lowercase().contains(&query))
            })
            .collect();

        filtered.sort_by(|a, b| {
            (a.group as u8)
                .cmp(&(b.group as u8))
                .then_with(|| b.online.cmp(&a.online))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.id.cmp(&b.id))
        });

        let mut groups_container = div().flex().flex_col().gap(px(16.0)).w_full();
        if filtered.is_empty() {
            groups_container = groups_container.child(m3_card(
                "devices-empty-card",
                CardVariant::Outlined,
                RADIUS_LARGE,
                div()
                    .p(px(36.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        sym("devices")
                            .size(px(36.0))
                            .color(color(ColorRole::ON_SURFACE_VARIANT)),
                    )
                    .child(
                        div()
                            .text_size(TEXT_TITLE)
                            .font_weight(FontWeight::MEDIUM)
                            .child(if total == 0 {
                                "暂无设备"
                            } else {
                                "没有符合条件的设备"
                            }),
                    )
                    .child(
                        div()
                            .text_size(TEXT_BODY)
                            .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                            .child(if total == 0 {
                                "正在等待设备列表同步，或点击右上角刷新"
                            } else {
                                "尝试清空搜索关键字或切换在线筛选"
                            }),
                    )
                    .when(total > 0, |el| {
                        el.child(
                            material_button("reset-device-filter", ButtonVariant::Tonal)
                                .child("清除搜索与筛选")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.filter = DeviceFilter::All;
                                    this.search_input.update(cx, |input, cx| {
                                        input.set_value("", window, cx);
                                    });
                                    cx.notify();
                                })),
                        )
                    }),
            ));
        } else if management {
            for group in [DeviceGroup::Desktop, DeviceGroup::Mobile, DeviceGroup::Tv] {
                let items: Vec<&DeviceItem> = filtered
                    .iter()
                    .copied()
                    .filter(|d| d.group == group)
                    .collect();
                if items.is_empty() {
                    continue;
                }
                let mut list = div().flex().flex_col().gap(px(10.0)).w_full();
                for (idx, device) in items.into_iter().enumerate() {
                    list = list.child(self.render_device_card(device, idx, cx));
                }
                groups_container = groups_container.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .text_size(TEXT_BODY)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(color(ColorRole::PRIMARY))
                                        .child(group.label()),
                                )
                                .child(
                                    status_chip(StatusKind::Neutral)
                                        .child(format!("{} 台", filtered.iter().filter(|d| d.group == group).count())),
                                ),
                        )
                        .child(list),
                );
            }
        } else {
            let mut list = div().flex().flex_col().gap(px(10.0)).w_full();
            for (idx, device) in filtered.into_iter().enumerate() {
                list = list.child(self.render_device_card(device, idx, cx));
            }
            groups_container = groups_container.child(list);
        }

        div()
            .flex()
            .flex_col()
            .gap(px(18.0))
            .w_full()
            // Page Header
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(16.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(page_heading(
                                "devices-heading",
                                if management { "全部设备" } else { "我的设备" },
                            ))
                            .child(
                                div()
                                    .text_size(TEXT_BODY)
                                    .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                    .child(if management {
                                        "账号中的电脑、手机、平板与电视"
                                    } else {
                                        "选择在线设备，一键开始低延迟远程串流"
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .when(!self.snap.active_viewers.is_empty(), |el| {
                                el.child(
                                    material_button("stop-all-viewers-btn", ButtonVariant::Outlined)
                                        .tone(ButtonTone::Danger)
                                        .icon(sym("stop"))
                                        .child(format!(
                                            "结束观看 ({})",
                                            self.snap.active_viewers.len()
                                        ))
                                        .on_click(cx.listener(|_, _, _, _| {
                                            gpui_bridge::dispatch(Action::StopAllViewers);
                                        })),
                                )
                            })
                            .child(
                                material_button("refresh-devices-btn", ButtonVariant::Tonal)
                                    .icon(sym("refresh"))
                                    .disabled(
                                        self.snap.refresh_pending || self.snap.logout_pending,
                                    )
                                    .loading(self.snap.refresh_pending, "刷新中…")
                                    .child("刷新设备")
                                    .on_click(cx.listener(|_, _, _, _| {
                                        gpui_bridge::dispatch(Action::Refresh);
                                    })),
                            ),
                    ),
            )
            // Active viewers quick bar
            .when(!self.snap.active_viewers.is_empty(), |el| {
                let mut bar = div().flex().flex_wrap().gap(px(8.0)).items_center();
                for viewer in &self.snap.active_viewers {
                    let idx = viewer.index;
                    bar = bar.child(
                        MaterialCard::new(("active-viewer", idx), CardVariant::Filled)
                            .rounded(RADIUS_PILL)
                            .child(
                                div()
                                    .px(px(14.0))
                                    .py(px(6.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        sym("cast_connected")
                                            .size(px(16.0))
                                            .color(color(ColorRole::PRIMARY)),
                                    )
                                    .child(
                                        div()
                                            .text_size(TEXT_AUX)
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(if viewer.closing {
                                                format!("正在关闭 · {}", viewer.alias)
                                            } else {
                                                viewer.alias.clone()
                                            }),
                                    )
                                    .child(
                                        material_button(("focus-viewer", idx), ButtonVariant::Text)
                                            .button_size(ButtonSize::ExtraSmall)
                                            .disabled(viewer.closing)
                                            .child("切换")
                                            .on_click(cx.listener(move |_, _, _, _| {
                                                gpui_bridge::dispatch(Action::FocusViewer(idx));
                                            })),
                                    )
                                    .child(tip(
                                        ("tip-close-viewer", idx),
                                        "断开此窗口",
                                        IconButton::new(
                                            ("close-viewer", idx),
                                            sym("close"),
                                            "断开此窗口",
                                        )
                                        .button_size(ButtonSize::ExtraSmall)
                                        .disabled(viewer.closing)
                                        .on_click(cx.listener(move |_, _, _, _| {
                                            gpui_bridge::dispatch(Action::CloseViewer(idx));
                                        })),
                                    )),
                            ),
                    );
                }
                el.child(bar)
            })
            // Search & MD3 Filter Chips
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div().w(px(360.0)).child(
                            SearchField::new(&self.search_input)
                                .id("device-search-bar")
                                .field_style(SearchFieldStyle::Standard)
                                .leading(
                                    sym("search")
                                        .size(px(18.0))
                                        .color(color(ColorRole::ON_SURFACE_VARIANT)),
                                ),
                        ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                FilterChip::new("filter-all", format!("全部 {total}"))
                                    .selected(self.filter == DeviceFilter::All)
                                    .on_toggle(cx.listener(|this, _, _, cx| {
                                        this.filter = DeviceFilter::All;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                FilterChip::new("filter-online", format!("在线 {online_count}"))
                                    .selected(self.filter == DeviceFilter::Online)
                                    .on_toggle(cx.listener(|this, _, _, cx| {
                                        this.filter = DeviceFilter::Online;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                FilterChip::new("filter-offline", format!("离线 {offline_count}"))
                                    .selected(self.filter == DeviceFilter::Offline)
                                    .on_toggle(cx.listener(|this, _, _, cx| {
                                        this.filter = DeviceFilter::Offline;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(groups_container)
    }

    fn render_device_card(
        &self,
        device: &DeviceItem,
        index: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id_detail = device.id.clone();
        let id_connect = device.id.clone();
        let id_audio = device.id.clone();
        let id_btn_detail = device.id.clone();
        let online = device.online;
        let can_connect = device.connect_issue.is_none();
        let connect_label = if device.own_session {
            "已打开"
        } else if device.takeover {
            "接管"
        } else if device.platform_code == 2 {
            "查看屏幕"
        } else {
            "连接"
        };
        let curve = gpui_kit_material::motion::curve(
            gpui_kit_material::motion::MotionToken::DefaultSpatial,
        );
        let stagger_px = 14.0 + (index.min(7) as f32) * 8.0;

        div()
            .w_full()
            .child(
                MaterialCard::new(
                    SharedString::from(format!("device-card-{}", device.id)),
                    if online {
                        CardVariant::Elevated
                    } else {
                        CardVariant::Outlined
                    },
                )
                .w_full()
                .rounded(RADIUS_LARGE)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_detail(id_detail.clone(), cx);
                }))
                .child(
                    div()
                        .p(px(16.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(16.0))
                        .w_full()
                        // Left identity block
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(14.0))
                                .min_w_0()
                                .flex_1()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .size(px(48.0))
                                        .flex_shrink_0()
                                        .rounded(RADIUS_MEDIUM)
                                        .bg(if online {
                                            color(ColorRole::PRIMARY_CONTAINER)
                                        } else {
                                            color(ColorRole::SURFACE_CONTAINER_HIGHEST)
                                        })
                                        .child(
                                            os_icons::os_icon(device.platform_code, &device.os)
                                                .size(px(24.0))
                                                .color(if online {
                                                    color(ColorRole::ON_PRIMARY_CONTAINER)
                                                } else {
                                                    color(ColorRole::ON_SURFACE_VARIANT)
                                                }),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.0))
                                        .min_w_0()
                                        .flex_1()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(8.0))
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .text_size(TEXT_READER)
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(if online {
                                                            color(ColorRole::ON_SURFACE)
                                                        } else {
                                                            color(ColorRole::ON_SURFACE_VARIANT)
                                                        })
                                                        .truncate()
                                                        .child(device.name.clone()),
                                                )
                                                .when(device.current, |el| {
                                                    el.child(
                                                        status_chip(StatusKind::Tonal)
                                                            .child("本机"),
                                                    )
                                                })
                                                .child(
                                                    status_chip(status_kind(device.status_tone))
                                                        .child(device.status_label.clone()),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(TEXT_AUX)
                                                .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                                .truncate()
                                                .child(format!(
                                                    "{} · {} · ID {}",
                                                    device.platform_label,
                                                    device.version,
                                                    device.id
                                                )),
                                        ),
                                ),
                        )
                        // Right action cluster
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .flex_shrink_0()
                                .when(device.viewing, |el| {
                                    el.child(tip(
                                        SharedString::from(format!(
                                            "tip-audio-btn-{}",
                                            device.id
                                        )),
                                        "仅音频连接",
                                        IconButton::new(
                                            SharedString::from(format!(
                                                "audio-btn-{}",
                                                device.id
                                            )),
                                            sym("headphones"),
                                            "仅音频连接",
                                        )
                                        .variant(IconButtonVariant::Tonal)
                                        .button_size(ButtonSize::Small)
                                        .disabled(!can_connect)
                                        .on_click(cx.listener(move |_, _, _, _| {
                                            gpui_bridge::dispatch(Action::Connect {
                                                id: id_audio.clone(),
                                                audio_only: true,
                                            });
                                        })),
                                    ))
                                    .child(
                                        material_button(
                                            SharedString::from(format!(
                                                "connect-btn-{}",
                                                device.id
                                            )),
                                            if device.own_session {
                                                ButtonVariant::Tonal
                                            } else {
                                                ButtonVariant::Filled
                                            },
                                        )
                                        .button_size(ButtonSize::Small)
                                        .w(px(124.0))
                                        .icon(sym("play_arrow"))
                                        .disabled(!can_connect)
                                        .child(connect_label)
                                        .on_click(cx.listener(move |_, _, _, _| {
                                            gpui_bridge::dispatch(Action::Connect {
                                                id: id_connect.clone(),
                                                audio_only: false,
                                            });
                                        })),
                                    )
                                })
                                .child(tip(
                                    SharedString::from(format!("tip-detail-btn-{}", device.id)),
                                    "查看设备详情",
                                    IconButton::new(
                                        SharedString::from(format!("detail-btn-{}", device.id)),
                                        sym("chevron_right"),
                                        "查看设备详情",
                                    )
                                    .button_size(ButtonSize::Small)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_detail(id_btn_detail.clone(), cx);
                                    })),
                                )),
                        ),
                ),
            )
            .with_animation(
                SharedString::from(format!("dev-enter-{}-{}", self.nav_epoch, device.id)),
                Animation::new(curve.duration()).with_easing(curve.ease()),
                move |el, t| el.ml(px(-stagger_px * (1.0 - t))).opacity(t.clamp(0.0, 1.0)),
            )
    }

    pub(super) fn render_device_detail_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(device) = self.current_detail_device().cloned() else {
            return div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(
                    material_button("detail-back-missing", ButtonVariant::Text)
                        .icon(sym("arrow_back"))
                        .child("返回设备列表")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.close_detail(cx);
                        })),
                )
                .child("设备已不在列表中")
                .into_any_element();
        };

        let id = device.id.clone();
        let name = device.name.clone();
        let can_connect = device.connect_issue.is_none();
        let primary_power = if device.online {
            PowerAction::Shutdown
        } else {
            PowerAction::Wake
        };
        let primary_power_issue = if device.online {
            device.power_shutdown_issue.clone()
        } else {
            device.power_wake_issue.clone()
        };

        let mut core_tiles: Vec<(u8, HwTile)> = Vec::new();
        let mut hostname_val: Option<String> = None;
        let mut nic_val: Option<String> = None;
        let mut extra_rows: Vec<(String, String)> = Vec::new();

        for (k, raw_v) in &device.hardware {
            let key = k.trim();
            if matches!(key, "系统版本" | "系统") {
                continue;
            }
            let val = raw_v.trim();
            let display_val = if val.is_empty() { "未提供" } else { val };
            match key {
                "处理器" | "CPU" => {
                    let (primary, freq) = format_cpu_spec(display_val);
                    core_tiles.push((
                        0,
                        HwTile {
                            label: "处理器".to_owned(),
                            primary,
                            subtitle: None,
                            badge: freq,
                            chips: Vec::new(),
                            icon: "memory",
                            tint: Tint::Blue,
                            copy_value: display_val.to_owned(),
                        },
                    ));
                }
                "总内存" | "内存" | "物理内存" => {
                    let (primary, raw_mb) = format_memory_spec(display_val);
                    core_tiles.push((
                        1,
                        HwTile {
                            label: "内存".to_owned(),
                            primary,
                            subtitle: None,
                            badge: raw_mb,
                            chips: Vec::new(),
                            icon: "memory_alt",
                            tint: Tint::Green,
                            copy_value: display_val.to_owned(),
                        },
                    ));
                }
                "显卡" | "GPU" => {
                    let (primary, badge, chips) = split_gpu_spec(display_val);
                    core_tiles.push((
                        2,
                        HwTile {
                            label: "显卡".to_owned(),
                            primary,
                            subtitle: None,
                            badge,
                            chips,
                            icon: "developer_board",
                            tint: Tint::Purple,
                            copy_value: display_val.to_owned(),
                        },
                    ));
                }
                "主板" => {
                    let (primary, subtitle, badge) = format_motherboard_spec(display_val);
                    core_tiles.push((
                        3,
                        HwTile {
                            label: "主板".to_owned(),
                            primary,
                            subtitle,
                            badge,
                            chips: Vec::new(),
                            icon: "dns",
                            tint: Tint::Orange,
                            copy_value: display_val.to_owned(),
                        },
                    ));
                }
                "名称" | "主机名" | "主机名称" => {
                    hostname_val = Some(display_val.to_owned());
                }
                "网卡" | "MAC" => {
                    nic_val = Some(display_val.to_owned());
                }
                _ => {
                    extra_rows.push((key.to_owned(), display_val.to_owned()));
                }
            }
        }
        core_tiles.sort_by_key(|(order, _)| *order);
        let core_tiles: Vec<HwTile> = core_tiles.into_iter().map(|(_, t)| t).collect();

        let mut sys_specs: Vec<ListItem> = vec![
            ListItem::new("spec-os", "操作系统")
                .supporting(device.os.clone())
                .leading(ListLeading::Tinted(
                    os_icons::os_icon(device.platform_code, &device.os),
                    Tint::Blue,
                    36.0,
                ))
                .container(ColorRole::SURFACE_CONTAINER)
                .expressive(true)
                .density(ListDensity::Minus3),
            ListItem::new("spec-id", "设备 ID")
                .supporting(device.id.clone())
                .leading(ListLeading::Tinted(sym("fingerprint"), Tint::Purple, 36.0))
                .trailing(ListTrailing::Icon(sym("content_copy")))
                .container(ColorRole::SURFACE_CONTAINER)
                .expressive(true)
                .density(ListDensity::Minus3)
                .on_click({
                    let id_copy = id.clone();
                    cx.listener(move |this, _, _, cx| {
                        this.copy_with_toast(id_copy.clone(), "已复制设备 ID", cx);
                    })
                }),
        ];

        if let Some(host_name) = hostname_val {
            let copy_host = host_name.clone();
            sys_specs.push(
                ListItem::new("spec-hostname", "主机名称")
                    .supporting(host_name)
                    .leading(ListLeading::Tinted(sym("computer"), Tint::Teal, 36.0))
                    .trailing(ListTrailing::Icon(sym("content_copy")))
                    .container(ColorRole::SURFACE_CONTAINER)
                    .expressive(true)
                    .density(ListDensity::Minus3)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.copy_with_toast(copy_host.clone(), "已复制主机名称", cx);
                    })),
            );
        }

        sys_specs.push(
            ListItem::new("spec-version", "客户端版本")
                .supporting(device.version.clone())
                .leading(ListLeading::Tinted(sym("deployed_code"), Tint::Green, 36.0))
                .container(ColorRole::SURFACE_CONTAINER)
                .expressive(true)
                .density(ListDensity::Minus3),
        );

        if let Some(nic) = nic_val {
            let copy_nic = nic.clone();
            sys_specs.push(
                ListItem::new("spec-nic", "网卡 MAC")
                    .supporting(nic)
                    .leading(ListLeading::Tinted(
                        sym("settings_ethernet"),
                        Tint::Orange,
                        36.0,
                    ))
                    .trailing(ListTrailing::Icon(sym("content_copy")))
                    .container(ColorRole::SURFACE_CONTAINER)
                    .expressive(true)
                    .density(ListDensity::Minus3)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.copy_with_toast(copy_nic.clone(), "已复制网卡地址", cx);
                    })),
            );
        }

        for (idx, (k, v)) in extra_rows.into_iter().enumerate() {
            let (icon_name, tint) = extra_hw_icon_and_tint(&k);
            sys_specs.push(
                ListItem::new(("spec-hw-extra", idx), k)
                    .supporting(v)
                    .leading(ListLeading::Tinted(sym(icon_name), tint, 36.0))
                    .container(ColorRole::SURFACE_CONTAINER)
                    .expressive(true)
                    .density(ListDensity::Minus3),
            );
        }

        let core_bento = if core_tiles.is_empty() {
            None
        } else {
            let rows: Vec<&[HwTile]> = core_tiles.chunks(2).collect();
            let row_count = rows.len();
            let mut grid = div().flex().flex_col().gap(px(4.0)).w_full();
            for (r_idx, chunk) in rows.into_iter().enumerate() {
                let col_count = chunk.len();
                let mut row_el = div().flex().gap(px(4.0)).w_full();
                for (c_idx, tile) in chunk.iter().enumerate() {
                    let corners: OuterCorners = [
                        r_idx == 0 && c_idx == 0,
                        r_idx == 0 && c_idx + 1 == col_count,
                        r_idx + 1 == row_count && c_idx + 1 == col_count,
                        r_idx + 1 == row_count && c_idx == 0,
                    ];
                    let copy_val = tile.copy_value.clone();
                    let toast_msg = format!("已复制{}", tile.label);
                    let card_el = tile_corners(
                        div()
                            .id(("hw-bento-tile", r_idx * 2 + c_idx))
                            .flex_1()
                            .min_w_0()
                            .bg(color(ColorRole::SURFACE_CONTAINER))
                            .hover(|s| s.bg(color(ColorRole::SURFACE_CONTAINER_HIGH)))
                            .cursor_pointer()
                            .px(px(18.0))
                            .py(px(16.0))
                            .flex()
                            .flex_col()
                            .gap(px(12.0))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.copy_with_toast(copy_val.clone(), toast_msg.clone(), cx);
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(10.0))
                                            .child(tinted_icon(sym(tile.icon), tile.tint, px(36.0)))
                                            .child(
                                                div()
                                                    .text_size(TEXT_BODY)
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(color(
                                                        ColorRole::ON_SURFACE_VARIANT,
                                                    ))
                                                    .child(tile.label.clone()),
                                            ),
                                    )
                                    .when_some(tile.badge.clone(), |el, badge| {
                                        el.child(
                                            div()
                                                .px(px(9.0))
                                                .py(px(3.0))
                                                .rounded(RADIUS_PILL)
                                                .bg(color(ColorRole::SURFACE_CONTAINER_HIGHEST))
                                                .text_size(TEXT_AUX)
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                                .child(badge),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_size(rem(15.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(color(ColorRole::ON_SURFACE))
                                            .child(tile.primary.clone()),
                                    )
                                    .when_some(tile.subtitle.clone(), |el, sub| {
                                        el.child(
                                            div()
                                                .text_size(TEXT_AUX)
                                                .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                                .child(sub),
                                        )
                                    })
                                    .when(!tile.chips.is_empty(), |el| {
                                        el.child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .gap(px(6.0))
                                                .pt(px(2.0))
                                                .children(tile.chips.iter().map(|chip| {
                                                    div()
                                                        .px(px(8.0))
                                                        .py(px(3.0))
                                                        .rounded(RADIUS_SMALL)
                                                        .bg(color(
                                                            ColorRole::SURFACE_CONTAINER_HIGHEST,
                                                        ))
                                                        .text_size(TEXT_AUX)
                                                        .text_color(color(
                                                            ColorRole::ON_SURFACE_VARIANT,
                                                        ))
                                                        .child(chip.clone())
                                                })),
                                        )
                                    }),
                            ),
                        corners,
                    );
                    row_el = row_el.child(card_el);
                }
                grid = grid.child(row_el);
            }
            Some(grid)
        };

        div()
            .flex()
            .flex_col()
            .gap(px(18.0))
            .w_full()
            // Top bar
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        material_button("detail-back-btn", ButtonVariant::Text)
                            .icon(sym("arrow_back"))
                            .child(format!("返回{}", self.detail_parent.title()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_detail(cx);
                            })),
                    )
                    .child(
                        material_button("detail-refresh-btn", ButtonVariant::Tonal)
                            .icon(sym("refresh"))
                            .disabled(device.detail_loading)
                            .loading(device.detail_loading, "刷新中…")
                            .child("刷新详情")
                            .on_click({
                                let id_ref = id.clone();
                                cx.listener(move |_, _, _, _| {
                                    gpui_bridge::dispatch(Action::RefreshDetail(id_ref.clone()));
                                })
                            }),
                    ),
            )
            // Hero Card
            .child(m3_card(
                "detail-hero-card",
                CardVariant::Elevated,
                RADIUS_EXTRA_LARGE,
                div()
                    .p(px(24.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(20.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(18.0))
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(64.0))
                                    .flex_shrink_0()
                                    .rounded(RADIUS_LARGE)
                                    .bg(color(ColorRole::PRIMARY_CONTAINER))
                                    .child(
                                        os_icons::os_icon(device.platform_code, &device.os)
                                            .size(px(32.0))
                                            .color(color(ColorRole::ON_PRIMARY_CONTAINER)),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .min_w_0()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(10.0))
                                            .child(
                                                div()
                                                    .text_size(TEXT_HEADLINE)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .truncate()
                                                    .child(device.name.clone()),
                                            )
                                            .child(
                                                status_chip(status_kind(device.status_tone))
                                                    .child(device.status_label.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(TEXT_BODY)
                                            .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                            .child(format!(
                                                "{} · ID {} · {}",
                                                device.os, device.id, device.version
                                            )),
                                    ),
                            ),
                    )
                    .when(device.viewing, |el| {
                        let id_c = id.clone();
                        let id_a = id.clone();
                        el.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(
                                    material_button("detail-audio-btn", ButtonVariant::Tonal)
                                        .icon(sym("headphones"))
                                        .disabled(!can_connect)
                                        .child("仅音频")
                                        .on_click(cx.listener(move |_, _, _, _| {
                                            gpui_bridge::dispatch(Action::Connect {
                                                id: id_a.clone(),
                                                audio_only: true,
                                            });
                                        })),
                                )
                                .child(
                                    material_button("detail-connect-btn", ButtonVariant::Filled)
                                        .button_size(ButtonSize::Medium)
                                        .icon(sym("play_arrow"))
                                        .disabled(!can_connect)
                                        .child(if device.own_session {
                                            "打开观看窗口"
                                        } else if device.takeover {
                                            "接管设备"
                                        } else if device.platform_code == 2 {
                                            "查看屏幕"
                                        } else {
                                            "连接设备"
                                        })
                                        .on_click(cx.listener(move |_, _, _, _| {
                                            gpui_bridge::dispatch(Action::Connect {
                                                id: id_c.clone(),
                                                audio_only: false,
                                            });
                                        })),
                                ),
                        )
                    }),
            ))
            // Quick tools & power actions
            .child(m3_card(
                "detail-actions-card",
                CardVariant::Outlined,
                RADIUS_LARGE,
                div()
                    .p(px(18.0))
                    .flex()
                    .flex_wrap()
                    .gap(px(10.0))
                    .items_center()
                    .when(device.can_files, |el| {
                        let id_f = id.clone();
                        el.child(
                            material_button(
                                "detail-files-btn",
                                if device.transferring {
                                    ButtonVariant::Filled
                                } else {
                                    ButtonVariant::Tonal
                                },
                            )
                            .icon(sym("folder"))
                            .child("文件传输")
                            .on_click(cx.listener(move |_, _, _, _| {
                                gpui_bridge::dispatch(Action::OpenFiles(id_f.clone()));
                            })),
                        )
                    })
                    .when(device.can_ports, |el| {
                        let id_p = id.clone();
                        el.child(
                            material_button(
                                "detail-ports-btn",
                                if device.ports_running {
                                    ButtonVariant::Filled
                                } else {
                                    ButtonVariant::Tonal
                                },
                            )
                            .icon(sym("lan"))
                            .child(if device.ports_running {
                                "端口转发（运行中）"
                            } else {
                                "端口转发"
                            })
                            .on_click(cx.listener(move |_, _, _, _| {
                                gpui_bridge::dispatch(Action::OpenPorts(id_p.clone()));
                            })),
                        )
                    })
                    .when(device.can_terminal, |el| {
                        let id_t = id.clone();
                        el.child(
                            material_button("detail-term-btn", ButtonVariant::Tonal)
                                .icon(sym("terminal"))
                                .child("远程终端")
                                .on_click(cx.listener(move |_, _, _, _| {
                                    gpui_bridge::dispatch(Action::OpenTerminal(id_t.clone()));
                                })),
                        )
                    })
                    .when(device.can_power, |el| {
                        let id_p1 = id.clone();
                        let name_p1 = name.clone();
                        let id_p2 = id.clone();
                        let name_p2 = name.clone();
                        el.child(
                            material_button("detail-power-btn", ButtonVariant::Outlined)
                                .icon(sym("power_settings_new"))
                                .disabled(primary_power_issue.is_some())
                                .child(primary_power.label())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.power_target =
                                        Some((id_p1.clone(), name_p1.clone(), primary_power));
                                    cx.notify();
                                })),
                        )
                        .child(
                            material_button("detail-reboot-btn", ButtonVariant::Outlined)
                                .icon(sym("restart_alt"))
                                .disabled(device.power_reboot_issue.is_some())
                                .child("重启")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.power_target = Some((
                                        id_p2.clone(),
                                        name_p2.clone(),
                                        PowerAction::Reboot,
                                    ));
                                    cx.notify();
                                })),
                        )
                    })
                    .when(device.owned, |el| {
                        let id_r = id.clone();
                        let name_r = name.clone();
                        let id_rm = id.clone();
                        let name_rm = name.clone();
                        el.child(
                            material_button("detail-rename-btn", ButtonVariant::Outlined)
                                .icon(sym("edit"))
                                .child("重命名")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.rename_input.update(cx, |input, cx| {
                                        input.set_value(name_r.clone(), window, cx);
                                    });
                                    this.rename_target = Some((id_r.clone(), name_r.clone()));
                                    cx.notify();
                                })),
                        )
                        .child(
                            material_button("detail-remove-btn", ButtonVariant::Outlined)
                                .tone(ButtonTone::Danger)
                                .icon(sym("delete"))
                                .child("移除设备")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.remove_target = Some((id_rm.clone(), name_rm.clone()));
                                    cx.notify();
                                })),
                        )
                    }),
            ))
            // Error notice if hardware detail failed
            .when_some(device.detail_error.clone(), |el, err| {
                el.child(notice_banner(
                    "detail-hw-err",
                    NoticeKind::Warning,
                    format!("硬件信息读取失败：{err}"),
                ))
            })
            // Core hardware Expressive Bento grid
            .when_some(core_bento, |el, grid| {
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(section_title("detail-hw-heading", "核心硬件规格"))
                                .child(
                                    div()
                                        .text_size(TEXT_AUX)
                                        .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                        .child("点击卡片可复制规格"),
                                ),
                        )
                        .child(grid),
                )
            })
            // System & network Expressive segmented list
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(section_title("detail-spec-heading", "系统与网络信息"))
                    .child(segmented_list(sys_specs)),
            )
            .into_any_element()
    }
}
