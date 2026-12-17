//! Material Design 3 device list & device detail pages.
use super::*;
use crate::application::app::gpui_bridge::DeviceGroup;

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
                                    .child(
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
                                    ),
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
                                    el.child(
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
                                    )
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
                                .child(
                                    IconButton::new(
                                        SharedString::from(format!("detail-btn-{}", device.id)),
                                        sym("chevron_right"),
                                        "查看设备详情",
                                    )
                                    .button_size(ButtonSize::Small)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_detail(id_btn_detail.clone(), cx);
                                    })),
                                ),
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

        let mut specs: Vec<ListItem> = vec![
            ListItem::new("spec-os", "操作系统")
                .supporting(device.os.clone())
                .leading(ListLeading::Icon(os_icons::os_icon(
                    device.platform_code,
                    &device.os,
                )))
                .density(ListDensity::Compact),
            ListItem::new("spec-id", "设备 ID")
                .supporting(device.id.clone())
                .leading(ListLeading::Icon(sym("fingerprint")))
                .density(ListDensity::Compact)
                .on_click({
                    let id_copy = id.clone();
                    cx.listener(move |this, _, _, cx| {
                        this.copy_with_toast(id_copy.clone(), "已复制设备 ID", cx);
                    })
                }),
            ListItem::new("spec-version", "客户端版本")
                .supporting(device.version.clone())
                .leading(ListLeading::Icon(sym("info")))
                .density(ListDensity::Compact),
        ];
        for (idx, (k, v)) in device.hardware.iter().enumerate() {
            if matches!(k.as_str(), "系统版本" | "系统") {
                continue;
            }
            let icon_name = match k.as_str() {
                "处理器" => "memory",
                "显卡" => "developer_board",
                "内存" => "storage",
                "主板" => "dns",
                _ => "info",
            };
            specs.push(
                ListItem::new(("spec-hw", idx), k.clone())
                    .supporting(if v.trim().is_empty() {
                        "未提供".to_owned()
                    } else {
                        v.clone()
                    })
                    .leading(ListLeading::Icon(sym(icon_name)))
                    .density(ListDensity::Compact),
            );
        }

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
            // Hardware specifications segmented list
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(section_title("detail-spec-heading", "硬件与系统规格（点击设备 ID 可复制）"))
                    .child(segmented_list(specs)),
            )
            .into_any_element()
    }
}
