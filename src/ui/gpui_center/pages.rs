//! Remote Assist, Local Terminals, MR/PCVR, Settings (with MaterialTabs), and MaterialDialog overlays.
use super::*;

impl ControlCenter {
    pub(super) fn render_assist_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let a = &self.snap.assist;
        let busy = a.busy || self.snap.logout_pending || self.snap.mutation_pending;
        let host_id = if a.host_connect_id.is_empty() {
            "等待获取".to_owned()
        } else {
            grouped_id(&a.host_connect_id)
        };
        let host_code_display = if !a.host_assist_enabled || a.host_code.is_empty() {
            "未开启".to_owned()
        } else if self.show_host_code {
            a.host_code.clone()
        } else {
            "••••••".to_owned()
        };

        div()
            .flex()
            .flex_col()
            .gap(px(18.0))
            .w_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(page_heading("assist-heading", "远程协助"))
                            .child(
                                div()
                                    .text_size(TEXT_BODY)
                                    .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                    .child("分享本机协助码，或输入伙伴设备 ID 发起临时远控"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(
                                material_button("assist-add-fav-btn", ButtonVariant::Tonal)
                                    .icon(sym("star"))
                                    .disabled(busy)
                                    .child("添加收藏")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.fav_id_input
                                            .update(cx, |i, cx| i.set_value("", window, cx));
                                        this.fav_remark_input
                                            .update(cx, |i, cx| i.set_value("", window, cx));
                                        this.fav_code_input
                                            .update(cx, |i, cx| i.set_value("", window, cx));
                                        this.fav_dialog = true;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                material_button("assist-refresh-btn", ButtonVariant::Outlined)
                                    .icon(sym("refresh"))
                                    .disabled(a.loading)
                                    .loading(a.loading, "刷新中…")
                                    .child("刷新记录")
                                    .on_click(cx.listener(|_, _, _, _| {
                                        gpui_bridge::dispatch(Action::RefreshAssist);
                                    })),
                            ),
                    ),
            )
            .when_some(
                a.error.clone().or_else(|| a.connect_error.clone()),
                |el, err| {
                    el.child(
                        notice_banner("assist-err-banner", NoticeKind::Warning, err).child(
                            material_button("assist-err-dismiss", ButtonVariant::Text)
                                .button_size(ButtonSize::ExtraSmall)
                                .child("关闭")
                                .on_click(cx.listener(|_, _, _, _| {
                                    gpui_bridge::dispatch(Action::AssistDismissError);
                                })),
                        ),
                    )
                },
            )
            // Host Assist Card
            .child(m3_card(
                "assist-host-card",
                CardVariant::Elevated,
                RADIUS_LARGE,
                div()
                    .p(px(22.0))
                    .flex()
                    .flex_col()
                    .gap(px(16.0))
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
                                    .gap(px(3.0))
                                    .flex_1()
                                    .min_w_0()
                                    .child(section_title("assist-host-title", "本机接受协助"))
                                    .child(
                                        div()
                                            .text_size(TEXT_AUX)
                                            .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                            .child(if a.host_ready && !a.host_allowed {
                                                "请先在「设置与系统 → 被控与权限」中开启「允许被控」"
                                            } else {
                                                "将设备 ID 与验证码发给可信伙伴"
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.0))
                                    .flex_shrink_0()
                                    .child(
                                        div()
                                            .text_size(TEXT_BODY)
                                            .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                            .child("允许他人远程协助"),
                                    )
                                    .child(
                                        MaterialSwitch::new(
                                            "assist-host-toggle",
                                            "允许他人远程协助",
                                        )
                                        .checked(a.host_assist_enabled)
                                        .disabled(
                                            !a.host_ready
                                                || a.host_saving
                                                || (!a.host_allowed && !a.host_assist_enabled),
                                        )
                                        .on_change(cx.listener(|_, enabled: &bool, _, _| {
                                            gpui_bridge::dispatch(Action::AssistToggleEnabled(
                                                *enabled,
                                            ));
                                        })),
                                    ),
                            ),
                    )
                    .child(MaterialDivider::new("pages-div-1"))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(36.0))
                            .items_center()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(TEXT_AUX)
                                            .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                            .child("本机设备 ID"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .text_size(TEXT_HEADLINE)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(host_id),
                                            )
                                            .child(tip(
                                                "tip-copy-host-id",
                                                "复制设备 ID",
                                                IconButton::new(
                                                    "copy-host-id-btn",
                                                    sym("content_copy"),
                                                    "复制设备 ID",
                                                )
                                                .button_size(ButtonSize::ExtraSmall)
                                                .disabled(a.host_connect_id.is_empty())
                                                .on_click({
                                                    let raw = a.host_connect_id.clone();
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.copy_with_toast(
                                                            raw.clone(),
                                                            "已复制本机设备 ID",
                                                            cx,
                                                        );
                                                    })
                                                }),
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(TEXT_AUX)
                                            .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                            .child("临时验证码"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .text_size(TEXT_HEADLINE)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(host_code_display),
                                            )
                                            .child({
                                                let toggle_label = if self.show_host_code {
                                                    "隐藏验证码"
                                                } else {
                                                    "显示验证码"
                                                };
                                                tip(
                                                    "tip-toggle-host-code",
                                                    toggle_label,
                                                    IconButton::new(
                                                        "toggle-host-code-btn",
                                                        sym(if self.show_host_code {
                                                            "visibility_off"
                                                        } else {
                                                            "visibility"
                                                        }),
                                                        toggle_label,
                                                    )
                                                    .button_size(ButtonSize::ExtraSmall)
                                                    .disabled(!a.host_assist_enabled)
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.show_host_code = !this.show_host_code;
                                                        cx.notify();
                                                    })),
                                                )
                                            })
                                            .child(tip(
                                                "tip-copy-host-code",
                                                "复制验证码",
                                                IconButton::new(
                                                    "copy-host-code-btn",
                                                    sym("content_copy"),
                                                    "复制验证码",
                                                )
                                                .button_size(ButtonSize::ExtraSmall)
                                                .disabled(
                                                    !a.host_assist_enabled
                                                        || a.host_code.is_empty(),
                                                )
                                                .on_click({
                                                    let code = a.host_code.clone();
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.copy_with_toast(
                                                            code.clone(),
                                                            "已复制临时验证码",
                                                            cx,
                                                        );
                                                    })
                                                }),
                                            ))
                                            .child(tip(
                                                "tip-refresh-host-code",
                                                "刷新验证码",
                                                IconButton::new(
                                                    "refresh-host-code-btn",
                                                    sym("refresh"),
                                                    "刷新验证码",
                                                )
                                                .button_size(ButtonSize::ExtraSmall)
                                                .disabled(!a.host_assist_enabled || a.host_saving)
                                                .on_click(cx.listener(|_, _, _, _| {
                                                    gpui_bridge::dispatch(
                                                        Action::AssistRefreshCode,
                                                    );
                                                })),
                                            )),
                                    ),
                            ),
                    ),
            ))
            // Connect to Partner Card
            .child(m3_card(
                "assist-connect-card",
                CardVariant::Outlined,
                RADIUS_LARGE,
                div()
                    .p(px(22.0))
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(section_title("assist-connect-title", "远控伙伴设备"))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(12.0))
                            .items_center()
                            .child(
                                div().w(px(240.0)).child(
                                    TextField::new("assist-id-field", &self.assist_id_input)
                                        .outlined()
                                        .label("伙伴设备 ID")
                                        .placeholder("输入 9 位伙伴设备 ID")
                                        .disabled(busy),
                                ),
                            )
                            .child(
                                div().w(px(260.0)).child(
                                    TextField::new("assist-code-field", &self.assist_code_input)
                                        .outlined()
                                        .label("验证码 / 密码")
                                        .placeholder("验证码或自定义密码（可选）")
                                        .disabled(busy),
                                ),
                            )
                            .child(
                                material_button("assist-connect-btn", ButtonVariant::Filled)
                                    .button_size(ButtonSize::Medium)
                                    .icon(sym("play_arrow"))
                                    .disabled(busy)
                                    .loading(a.busy, "正在连接…")
                                    .child("发起连接")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let id = this.assist_id_input.read(cx).value().to_string();
                                        let code =
                                            this.assist_code_input.read(cx).value().to_string();
                                        gpui_bridge::dispatch(Action::AssistConnect { id, code });
                                    })),
                            ),
                    ),
            ))
            // Favorites & Recent Lists
            .child(self.render_saved_assist_section(
                "收藏设备",
                "assist-fav",
                &a.favorites,
                true,
                busy,
                cx,
            ))
            .child(self.render_saved_assist_section(
                "最近连接",
                "assist-recent",
                &a.recent,
                false,
                busy,
                cx,
            ))
    }

    fn render_saved_assist_section(
        &self,
        title: &'static str,
        id_prefix: &'static str,
        items: &[crate::application::app::gpui_bridge::SavedAssistItem],
        favorite: bool,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut body = div().flex().flex_col().gap(px(8.0)).w_full();
        if items.is_empty() {
            body = body.child(
                div()
                    .text_size(TEXT_BODY)
                    .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                    .child(if favorite {
                        "暂无收藏设备"
                    } else {
                        "暂无最近协助记录"
                    }),
            );
        } else {
            for (idx, item) in items.iter().enumerate() {
                let cid = item.connect_id.clone();
                let pid = item.publisher_device_id.clone();
                body = body.child(m3_card(
                    (id_prefix, idx),
                    CardVariant::Outlined,
                    RADIUS_MEDIUM,
                    div()
                        .p(px(14.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_size(TEXT_BODY)
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(item.title.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(TEXT_AUX)
                                        .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                        .child(format!("ID {}", grouped_id(&item.connect_id))),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    material_button(
                                        SharedString::from(format!("{id_prefix}-conn-{idx}")),
                                        ButtonVariant::Tonal,
                                    )
                                    .button_size(ButtonSize::ExtraSmall)
                                    .disabled(busy || !item.valid)
                                    .child("连接")
                                    .on_click(cx.listener(move |_, _, _, _| {
                                        gpui_bridge::dispatch(Action::AssistConnect {
                                            id: cid.clone(),
                                            code: String::new(),
                                        });
                                    })),
                                )
                                .child(tip(
                                    SharedString::from(format!("tip-{id_prefix}-del-{idx}")),
                                    "移除记录",
                                    IconButton::new(
                                        SharedString::from(format!("{id_prefix}-del-{idx}")),
                                        sym("delete"),
                                        "移除记录",
                                    )
                                    .button_size(ButtonSize::ExtraSmall)
                                    .disabled(busy)
                                    .on_click(cx.listener(move |_, _, _, _| {
                                        gpui_bridge::dispatch(Action::AssistDeleteSaved {
                                            favorite,
                                            publisher_id: pid.clone(),
                                        });
                                    })),
                                )),
                        ),
                ));
            }
        }

        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(section_title(id_prefix, title))
                    .when(!favorite && !items.is_empty(), |el| {
                        el.child(
                            material_button("clear-recent-btn", ButtonVariant::Text)
                                .button_size(ButtonSize::ExtraSmall)
                                .disabled(busy)
                                .child("清空记录")
                                .on_click(cx.listener(|_, _, _, _| {
                                    gpui_bridge::dispatch(Action::AssistClearRecent);
                                })),
                        )
                    }),
            )
            .child(body)
    }

    pub(super) fn render_terminals_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let local_ok = self.snap.terminal_local_unavailable.is_none();
        let sessions = &self.snap.local_terminals;
        let attached_handle = self
            .embedded_terminal
            .as_ref()
            .map(|t| t.read(cx).handle());

        let mut list = div().flex().flex_col().gap(px(10.0)).w_full();
        if sessions.is_empty() {
            list = list.child(m3_card(
                "term-empty-card",
                CardVariant::Outlined,
                RADIUS_LARGE,
                div()
                    .p(px(32.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        sym("terminal")
                            .size(px(34.0))
                            .color(color(ColorRole::ON_SURFACE_VARIANT)),
                    )
                    .child(
                        div()
                            .text_size(TEXT_TITLE)
                            .font_weight(FontWeight::MEDIUM)
                            .child("当前没有活跃终端会话"),
                    )
                    .child(
                        div()
                            .text_size(TEXT_BODY)
                            .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                            .child("点击右上角「新建会话」直接在页面内嵌打开，或从远端设备连接本机终端"),
                    ),
            ));
        } else {
            for s in sessions {
                let handle = s.handle;
                let opened_here = s.opened_here;
                let exited = s.state == "exited";
                let is_attached = attached_handle == Some(handle);
                let (state_label, kind): (String, StatusKind) = match s.state.as_str() {
                    "running" => ("运行中".to_owned(), StatusKind::Success),
                    "detached" => ("已分离".to_owned(), StatusKind::Neutral),
                    "exited" => ("已退出".to_owned(), StatusKind::Danger),
                    other => (other.to_owned(), StatusKind::Neutral),
                };
                list = list.child(m3_card(
                    ("local-term", handle as usize),
                    if is_attached {
                        CardVariant::Filled
                    } else {
                        CardVariant::Elevated
                    },
                    RADIUS_LARGE,
                    div()
                        .p(px(16.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .text_size(TEXT_READER)
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(s.name.clone()),
                                        )
                                        .child(status_chip(kind).child(state_label))
                                        .when(s.remote, |el| {
                                            el.child(
                                                status_chip(StatusKind::Warning).child("主控已接入"),
                                            )
                                        })
                                        .when(s.local || is_attached, |el| {
                                            el.child(status_chip(StatusKind::Tonal).child(
                                                if is_attached {
                                                    "内嵌已接入"
                                                } else {
                                                    "本机已接入"
                                                },
                                            ))
                                        }),
                                )
                                .child(
                                    div()
                                        .text_size(TEXT_AUX)
                                        .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                        .child(format!(
                                            "{} · 编号 {}{}",
                                            s.shell,
                                            s.handle,
                                            s.foreground
                                                .as_deref()
                                                .map(|fg| format!(" · 运行中：{fg}"))
                                                .unwrap_or_default()
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .when(local_ok, |el| {
                                    el.child(
                                        material_button(
                                            ("term-open", handle as usize),
                                            if is_attached {
                                                ButtonVariant::Filled
                                            } else {
                                                ButtonVariant::Tonal
                                            },
                                        )
                                        .button_size(ButtonSize::Small)
                                        .icon(sym("terminal"))
                                        .disabled(exited)
                                        .child(if is_attached {
                                            "聚焦内嵌终端"
                                        } else {
                                            "内嵌打开"
                                        })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.open_embedded_terminal(handle, window, cx);
                                        })),
                                    )
                                    .child(tip(
                                        ("tip-term-ext", handle as usize),
                                        "在系统终端中弹出",
                                        IconButton::new(
                                            ("term-ext", handle as usize),
                                            sym("open_in_new"),
                                            "在系统终端中弹出",
                                        )
                                        .button_size(ButtonSize::ExtraSmall)
                                        .disabled(exited)
                                        .on_click(cx.listener(move |_, _, _, _| {
                                            gpui_bridge::dispatch(Action::LocalTerminalOpen(
                                                handle,
                                            ));
                                        })),
                                    ))
                                })
                                .child(
                                    material_button(
                                        ("term-end", handle as usize),
                                        ButtonVariant::Outlined,
                                    )
                                    .tone(ButtonTone::Danger)
                                    .button_size(ButtonSize::Small)
                                    .child("结束")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this
                                            .embedded_terminal
                                            .as_ref()
                                            .is_some_and(|t| t.read(cx).handle() == handle)
                                        {
                                            this.close_embedded_terminal(cx);
                                        }
                                        gpui_bridge::dispatch(Action::LocalTerminalEnd {
                                            handle,
                                            opened_here,
                                        });
                                    })),
                                ),
                        ),
                ));
            }
        }

        div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .w_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(page_heading("terminals-heading", "本机终端会话"))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .when(self.embedded_terminal.is_some(), |el| {
                                el.child(
                                    material_button("term-detach-panel", ButtonVariant::Text)
                                        .icon(sym("close"))
                                        .child("收起终端面板")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.close_embedded_terminal(cx);
                                        })),
                                )
                            })
                            .when(!sessions.is_empty(), |el| {
                                el.child(
                                    material_button("term-end-all", ButtonVariant::Outlined)
                                        .tone(ButtonTone::Danger)
                                        .child("结束全部")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.close_embedded_terminal(cx);
                                            gpui_bridge::dispatch(Action::LocalTerminalEndAll);
                                        })),
                                )
                            })
                            .when(local_ok, |el| {
                                el.child(
                                    material_button("term-new", ButtonVariant::Filled)
                                        .icon(sym("add"))
                                        .child("新建会话")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.create_and_open_embedded_terminal(window, cx);
                                        })),
                                )
                            }),
                    ),
            )
            .when_some(self.snap.terminal_local_unavailable.clone(), |el, reason| {
                el.child(notice_banner("term-unavail", NoticeKind::Warning, reason))
            })
            .when(local_ok, |el| {
                el.child(notice_banner(
                    "term-visibility-info",
                    if self.snap.terminal_open_to_controller {
                        NoticeKind::Warning
                    } else {
                        NoticeKind::Info
                    },
                    if self.snap.terminal_open_to_controller {
                        "已开放主控接入本机终端会话：主控可看到并操作此处新建的 shell。"
                    } else {
                        "本机新建会话默认不对主控开放，可在「设置与系统 → 被控与权限」中按需开启。"
                    },
                ))
            })
            .when_some(self.embedded_terminal.clone(), |el, term| {
                el.child(term)
            })
            .child(list)
    }

    pub(super) fn render_mr_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let prefs = crate::pcvr::runtime::Preference::ALL;
        let selected = self.snap.pcvr_preference_index;

        div()
            .flex()
            .flex_col()
            .gap(px(18.0))
            .w_full()
            .child(page_heading("mr-heading", "MR 与 PICO 头显串流"))
            .child(m3_card(
                "mr-guide-card",
                CardVariant::Elevated,
                RADIUS_LARGE,
                div()
                    .p(px(22.0))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(section_title("mr-guide-title", "PICO 原生串流 · UU 直连"))
                    .child(
                        div()
                            .text_size(TEXT_BODY)
                            .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                            .child("1. 在头显中打开 OpenUUYC PICO，登录同一 UU 账号并选择本机，点击「沉浸式连接」。"),
                    )
                    .child(
                        div()
                            .text_size(TEXT_BODY)
                            .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                            .child("2. 桌面与应用窗口：在头显屏幕菜单选择目标，画面走 UU WebRTC 视频轨传输。"),
                    )
                    .child(
                        div()
                            .text_size(TEXT_BODY)
                            .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                            .child("3. PCVR 双眼镜像：在头显沉浸菜单中选择「附加已有 VR 应用 → 附加 SteamVR 运行中场景」。"),
                    ),
            ))
            .child(m3_card(
                "mr-pcvr-card",
                CardVariant::Outlined,
                RADIUS_LARGE,
                div()
                    .p(px(22.0))
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(section_title("mr-pcvr-title", "内置 PCVR · OpenXR 运行时偏好"))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(8.0))
                            .children(prefs.iter().enumerate().map(|(i, pref)| {
                                FilterChip::new(("pcvr-pref", i), pref.label())
                                    .selected(i == selected)
                                    .on_toggle(cx.listener(move |_, _, _, _| {
                                        gpui_bridge::dispatch(Action::SetPcvrPreference(i));
                                    }))
                            })),
                    )
                    .child(
                        div()
                            .text_size(TEXT_BODY)
                            .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                            .child(self.snap.pcvr_status.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                material_button("mr-copy-steam-btn", ButtonVariant::Tonal)
                                    .icon(sym("content_copy"))
                                    .child("复制 Steam 启动选项")
                                    .on_click(cx.listener(|_, _, _, _| {
                                        gpui_bridge::dispatch(Action::CopySteamOptions);
                                    })),
                            ),
                    ),
            ))
            .child(self.render_steamvr_driver_card(cx))
    }

    fn render_steamvr_driver_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let d = &self.snap.steamvr_driver;
        let mode_labels = [
            "虚拟头显 + 双手柄（完整串流）",
            "仅追踪器（不抢占物理头显）",
        ];
        let active_mode = usize::from(d.tracker_only);

        let mut card = div()
            .p(px(22.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(section_title("mr-steamvr-drv-title", "SteamVR 驱动管理"))
            .child(
                div()
                    .text_size(TEXT_BODY)
                    .text_color(if d.blocked_by_safe_mode {
                        color(ColorRole::ERROR)
                    } else {
                        color(ColorRole::ON_SURFACE_VARIANT)
                    })
                    .child(d.summary.clone()),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.0))
                    .children(mode_labels.iter().enumerate().map(|(i, label)| {
                        FilterChip::new(("steamvr-drv-mode", i), *label)
                            .selected(i == active_mode)
                            .on_toggle(cx.listener(move |_, _, _, _| {
                                gpui_bridge::dispatch(Action::SetSteamVrDriverMode(i == 1));
                            }))
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(TEXT_BODY)
                                    .text_color(color(ColorRole::ON_SURFACE))
                                    .child("允许 SteamVR 多驱动共存"),
                            )
                            .child(
                                div()
                                    .text_size(TEXT_AUX)
                                    .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                    .child("写入 steamvr.activateMultipleDrivers，避免与其他追踪驱动冲突"),
                            ),
                    )
                    .child(
                        MaterialSwitch::new("steamvr-multi-driver", "允许 SteamVR 多驱动共存")
                            .checked(d.activate_multiple_drivers)
                            .disabled(!d.steamvr_detected)
                            .on_change(cx.listener(|_, checked: &bool, _, _| {
                                gpui_bridge::dispatch(Action::SetSteamVrMultiDriver(*checked));
                            })),
                    ),
            );

        let mut actions = div()
            .flex()
            .flex_wrap()
            .gap(px(10.0))
            .child(
                material_button("mr-install-driver-btn", ButtonVariant::Filled)
                    .icon(sym("download"))
                    .child("安装 / 更新 SteamVR 驱动")
                    .on_click(cx.listener(|_, _, _, _| {
                        gpui_bridge::dispatch(Action::InstallPcvrDriver);
                    })),
            )
            .child(
                material_button("mr-uninstall-driver-btn", ButtonVariant::Outlined)
                    .icon(sym("delete"))
                    .child("卸载并反注册")
                    .on_click(cx.listener(|_, _, _, _| {
                        gpui_bridge::dispatch(Action::UninstallPcvrDriver);
                    })),
            )
            .child(
                material_button("mr-refresh-driver-btn", ButtonVariant::Tonal)
                    .icon(sym("refresh"))
                    .child("刷新状态")
                    .on_click(cx.listener(|_, _, _, _| {
                        gpui_bridge::dispatch(Action::RefreshSteamVrDriver);
                    })),
            );
        if d.blocked_by_safe_mode {
            actions = actions.child(
                material_button("mr-unblock-driver-btn", ButtonVariant::Filled)
                    .icon(sym("check_circle"))
                    .child("解除安全模式屏蔽")
                    .on_click(cx.listener(|_, _, _, _| {
                        gpui_bridge::dispatch(Action::UnblockSteamVrDriver("openuuyc".into()));
                    })),
            );
        }
        if d.backup_exists {
            actions = actions.child(
                material_button("mr-restore-backup-btn", ButtonVariant::Outlined)
                    .icon(sym("restore"))
                    .child("恢复配置备份")
                    .on_click(cx.listener(|_, _, _, _| {
                        gpui_bridge::dispatch(Action::RestoreSteamVrBackup);
                    })),
            );
        }
        card = card.child(actions);

        if !d.external_drivers.is_empty() {
            let mut list = div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .pt(px(8.0))
                .child(
                    div()
                        .text_size(TEXT_AUX)
                        .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                        .child("已注册的外部驱动（openvrpaths.vrpath）"),
                );
            for (idx, item) in d.external_drivers.iter().enumerate() {
                let mut meta = format!("{} · {}", item.name, item.kind);
                if !item.exists {
                    meta.push_str(" · 目录缺失");
                }
                if item.blocked_by_safe_mode {
                    meta.push_str(" · 安全模式已屏蔽");
                } else if !item.enabled {
                    meta.push_str(" · 已禁用");
                }
                if item.potential_conflict && item.enabled {
                    meta.push_str(" · 可能与 OpenUUYC 冲突");
                }
                let name_toggle = item.name.clone();
                let next_enabled = !item.enabled;
                let name_unblock = item.name.clone();
                let path_remove = item.path.clone();

                let mut row_actions = div().flex().gap(px(8.0)).child(
                    material_button(("steamvr-ext-toggle", idx), ButtonVariant::Outlined)
                        .child(if item.enabled { "禁用" } else { "启用" })
                        .on_click(cx.listener(move |_, _, _, _| {
                            gpui_bridge::dispatch(Action::SetSteamVrDriverEnabled(
                                name_toggle.clone(),
                                next_enabled,
                            ));
                        })),
                );
                if item.blocked_by_safe_mode {
                    row_actions = row_actions.child(
                        material_button(("steamvr-ext-unblock", idx), ButtonVariant::Tonal)
                            .child("解除屏蔽")
                            .on_click(cx.listener(move |_, _, _, _| {
                                gpui_bridge::dispatch(Action::UnblockSteamVrDriver(
                                    name_unblock.clone(),
                                ));
                            })),
                    );
                }
                row_actions = row_actions.child(
                    material_button(("steamvr-ext-remove", idx), ButtonVariant::Outlined)
                        .child("移除")
                        .on_click(cx.listener(move |_, _, _, _| {
                            gpui_bridge::dispatch(Action::RemoveSteamVrExternalDriver(
                                path_remove.clone(),
                            ));
                        })),
                );

                list = list.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .p(px(10.0))
                        .rounded(RADIUS_MEDIUM)
                        .bg(color(ColorRole::SURFACE_CONTAINER))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_size(TEXT_BODY)
                                        .text_color(if item.potential_conflict && item.enabled {
                                            color(ColorRole::ERROR)
                                        } else {
                                            color(ColorRole::ON_SURFACE)
                                        })
                                        .child(meta),
                                )
                                .child(
                                    div()
                                        .text_size(TEXT_AUX)
                                        .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                        .child(item.path.clone()),
                                ),
                        )
                        .child(row_actions),
                );
            }
            card = card.child(list);
        }

        m3_card("mr-steamvr-drv-card", CardVariant::Outlined, RADIUS_LARGE, card)
    }

    pub(super) fn render_settings_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab_body: AnyElement = match self.settings_tab {
            SettingsTab::General => self.render_settings_general(cx).into_any_element(),
            SettingsTab::Host => self.render_settings_host(cx).into_any_element(),
            SettingsTab::Media => self.render_settings_media(cx).into_any_element(),
            SettingsTab::Diagnostics => self.render_settings_diagnostics(cx).into_any_element(),
            SettingsTab::About => self.render_settings_about(cx).into_any_element(),
        };

        div()
            .flex()
            .flex_col()
            .gap(px(18.0))
            .w_full()
            .child(page_heading("settings-heading", "设置与系统"))
            .child(
                MaterialTabs::new("settings-tabs", "设置分组")
                    .items([
                        TabItem::new("general", "常规与主控").icon(sym("tune")),
                        TabItem::new("host", "被控与权限").icon(sym("security")),
                        TabItem::new("media", "画面与声音").icon(sym("graphic_eq")),
                        TabItem::new("diagnostics", "本机诊断").icon(sym("monitor_heart")),
                        TabItem::new("about", "关于").icon(sym("info")),
                    ])
                    .selected(self.settings_tab.key())
                    .on_change(cx.listener(|this, value: &SharedString, _, cx| {
                        this.settings_tab = SettingsTab::from_key(value.as_ref());
                        cx.notify();
                    })),
            )
            .child(tab_body)
    }

    fn setting_switch_row(
        id: &'static str,
        title: &'static str,
        desc: impl Into<SharedString>,
        checked: bool,
        disabled: bool,
        on_change: impl Fn(&bool, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .py(px(8.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(TEXT_READER)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(color(ColorRole::ON_SURFACE))
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(TEXT_AUX)
                            .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                            .child(desc.into()),
                    ),
            )
            .child(
                MaterialSwitch::new(id, title)
                    .checked(checked)
                    .disabled(disabled)
                    .on_change(on_change),
            )
    }

    fn render_settings_general(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = &self.snap.settings;
        let notif_labels = ["程序浮窗", "系统通知", "两者同时"];
        let route_labels = ["自动（直连/中转）", "优先直连 P2P", "强制中转 Relay"];

        div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(m3_card(
                "set-startup-card",
                CardVariant::Elevated,
                RADIUS_LARGE,
                div()
                    .p(px(20.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(section_title("set-startup-title", "启动与通知"))
                    .child(Self::setting_switch_row(
                        "sw-startup",
                        "开机自启",
                        s.startup_unavailable_reason
                            .clone()
                            .unwrap_or_else(|| "登录桌面会话后自动在系统托盘启动".into()),
                        s.startup_enabled,
                        !s.startup_available,
                        cx.listener(|_, on: &bool, _, _| {
                            gpui_bridge::dispatch(Action::SetStartup(*on));
                        }),
                    ))
                    .child(MaterialDivider::new("pages-div-2"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(16.0))
                            .py(px(8.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(TEXT_READER)
                                            .font_weight(FontWeight::MEDIUM)
                                            .child("远程访问通知方式"),
                                    )
                                    .child(
                                        div()
                                            .text_size(TEXT_AUX)
                                            .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                            .child("连接提醒与文件传输状态展示方式"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(6.0))
                                    .children(notif_labels.iter().enumerate().map(|(i, lbl)| {
                                        FilterChip::new(("notif-mode", i), *lbl)
                                            .selected(i == s.notification_mode_index)
                                            .on_toggle(cx.listener(move |_, _, _, _| {
                                                gpui_bridge::dispatch(Action::SetNotificationMode(
                                                    i,
                                                ));
                                            }))
                                    })),
                            ),
                    ),
            ))
            .child(m3_card(
                "set-controller-card",
                CardVariant::Elevated,
                RADIUS_LARGE,
                div()
                    .p(px(20.0))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(section_title("set-controller-title", "本机作为主控"))
                    .child(Self::setting_switch_row(
                        "sw-fs-ball",
                        "全屏悬浮球",
                        "触屏全屏时点击右侧圆球展开操作栏",
                        s.fullscreen_floating_ball,
                        false,
                        cx.listener(|_, on: &bool, _, _| {
                            gpui_bridge::dispatch(Action::SetFullscreenBall(*on));
                        }),
                    ))
                    .child(MaterialDivider::new("pages-div-3"))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .py(px(6.0))
                            .child(
                                div()
                                    .text_size(TEXT_READER)
                                    .font_weight(FontWeight::MEDIUM)
                                    .child("串流帧率偏好"),
                            )
                            .child(div().flex().flex_wrap().gap(px(6.0)).children(
                                s.fps_choices.iter().enumerate().map(|(i, lbl)| {
                                    FilterChip::new(("fps-choice", i), lbl.clone())
                                        .selected(i == s.fps_selected)
                                        .on_toggle(cx.listener(move |_, _, _, _| {
                                            gpui_bridge::dispatch(Action::SetFpsIndex(i));
                                        }))
                                }),
                            )),
                    )
                    .child(MaterialDivider::new("pages-div-4"))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .py(px(6.0))
                            .child(
                                div()
                                    .text_size(TEXT_READER)
                                    .font_weight(FontWeight::MEDIUM)
                                    .child("优先视频编码"),
                            )
                            .child(div().flex().flex_wrap().gap(px(6.0)).children(
                                s.codec_choices.iter().enumerate().map(|(i, lbl)| {
                                    FilterChip::new(("codec-choice", i), lbl.clone())
                                        .selected(i == s.codec_selected)
                                        .on_toggle(cx.listener(move |_, _, _, _| {
                                            gpui_bridge::dispatch(Action::SetCodecIndex(i));
                                        }))
                                }),
                            )),
                    )
                    .child(MaterialDivider::new("pages-div-5"))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .py(px(6.0))
                            .child(
                                div()
                                    .text_size(TEXT_READER)
                                    .font_weight(FontWeight::MEDIUM)
                                    .child("连接线路策略"),
                            )
                            .child(div().flex().flex_wrap().gap(px(6.0)).children(
                                route_labels.iter().enumerate().map(|(i, lbl)| {
                                    FilterChip::new(("route-choice", i), *lbl)
                                        .selected(i == s.transport_selected)
                                        .on_toggle(cx.listener(move |_, _, _, _| {
                                            gpui_bridge::dispatch(Action::SetTransportIndex(i));
                                        }))
                                }),
                            )),
                    ),
            ))
    }

    fn render_settings_host(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = &self.snap.settings;
        let disabled = !s.host_ready;

        div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(m3_card(
                "set-host-core",
                CardVariant::Elevated,
                RADIUS_LARGE,
                div()
                    .p(px(20.0))
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(section_title("set-host-core-title", "被控与窗口源（Linux）"))
                    .child(Self::setting_switch_row(
                        "sw-host-allowed",
                        "允许被控",
                        "允许同一账号的授权设备连接本机桌面",
                        s.host_allowed,
                        disabled,
                        cx.listener(|_, on: &bool, _, _| {
                            gpui_bridge::dispatch(Action::SetHostAllowed(*on));
                        }),
                    ))
                    .child(MaterialDivider::new("pages-div-6"))
                    .child(Self::setting_switch_row(
                        "sw-win-sources",
                        "窗口级上报",
                        "将应用窗口作为额外屏幕源上报给主控；关闭后仅上报显示器",
                        s.window_sources,
                        disabled,
                        cx.listener(|_, on: &bool, _, _| {
                            gpui_bridge::dispatch(Action::SetWindowSources(*on));
                        }),
                    ))
                    .child(MaterialDivider::new("pages-div-7"))
                    .child(Self::setting_switch_row(
                        "sw-win-exclude-float",
                        "排除悬浮窗",
                        "过滤对话框、工具面板、通知、菜单与置顶小窗",
                        s.window_exclude_floating,
                        disabled,
                        cx.listener(|_, on: &bool, _, _| {
                            gpui_bridge::dispatch(Action::SetWindowExcludeFloating(*on));
                        }),
                    ))
                    .child(MaterialDivider::new("pages-div-8"))
                    .child(Self::setting_switch_row(
                        "sw-win-device",
                        "窗口独立设备",
                        "将应用窗口与显示器分离为两个模拟设备，方便主控并排查看",
                        s.window_device,
                        disabled,
                        cx.listener(|_, on: &bool, _, _| {
                            gpui_bridge::dispatch(Action::SetWindowDevice(*on));
                        }),
                    ))
                    .child(MaterialDivider::new("pages-div-9"))
                    .child(Self::setting_switch_row(
                        "sw-quick-apps",
                        "允许应用快捷启动（仅本次运行）",
                        "允许已授权的非访客连接启动主机列出的应用，不开放远程终端",
                        s.quick_apps_allowed,
                        false,
                        cx.listener(|_, on: &bool, _, _| {
                            gpui_bridge::dispatch(Action::SetQuickApps(*on));
                        }),
                    )),
            ))
            .child(m3_card(
                "set-host-perms",
                CardVariant::Elevated,
                RADIUS_LARGE,
                div()
                    .p(px(20.0))
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(section_title("set-host-perms-title", "远程访问权限"))
                    .child(Self::setting_switch_row(
                        "sw-perm-files",
                        "文件浏览与传输",
                        "允许主控浏览并收发本机文件",
                        s.file_transfer_allowed,
                        disabled,
                        cx.listener(|_, on: &bool, _, _| {
                            gpui_bridge::dispatch(Action::SetHostAccess {
                                key: "files",
                                enabled: *on,
                            });
                        }),
                    ))
                    .child(MaterialDivider::new("pages-div-10"))
                    .child(Self::setting_switch_row(
                        "sw-perm-clip",
                        "剪贴板同步",
                        "在主控与本机之间自动同步文本与图片剪贴板",
                        s.clipboard_enabled,
                        disabled,
                        {
                            let files = s.clipboard_files;
                            cx.listener(move |_, on: &bool, _, _| {
                                gpui_bridge::dispatch(Action::SetClipboard {
                                    enabled: *on,
                                    files,
                                });
                            })
                        },
                    ))
                    .child(MaterialDivider::new("pages-div-11"))
                    .child(Self::setting_switch_row(
                        "sw-perm-clip-files",
                        "剪贴板文件复制粘贴",
                        "开启剪贴板同步后，允许直接复制粘贴文件",
                        s.clipboard_files && s.clipboard_enabled,
                        disabled || !s.clipboard_enabled,
                        {
                            let enabled = s.clipboard_enabled;
                            cx.listener(move |_, on: &bool, _, _| {
                                gpui_bridge::dispatch(Action::SetClipboard {
                                    enabled,
                                    files: *on,
                                });
                            })
                        },
                    ))
                    .child(MaterialDivider::new("pages-div-12"))
                    .child(Self::setting_switch_row(
                        "sw-perm-ports",
                        "端口转发",
                        "允许主控建立到本机 TCP/UDP 服务的端口映射",
                        s.port_mapping_allowed,
                        disabled,
                        cx.listener(|_, on: &bool, _, _| {
                            gpui_bridge::dispatch(Action::SetHostAccess {
                                key: "ports",
                                enabled: *on,
                            });
                        }),
                    ))
                    .child(MaterialDivider::new("pages-div-13"))
                    .child(Self::setting_switch_row(
                        "sw-perm-power",
                        "关机和重启",
                        "允许主控向本机下发远程关机或重启指令",
                        s.power_allowed,
                        disabled,
                        cx.listener(|_, on: &bool, _, _| {
                            gpui_bridge::dispatch(Action::SetHostAccess {
                                key: "power",
                                enabled: *on,
                            });
                        }),
                    ))
                    .child(MaterialDivider::new("pages-div-14"))
                    .child(Self::setting_switch_row(
                        "sw-perm-wol",
                        "局域网唤醒协助",
                        "允许本机代发魔术包唤醒同局域网的其他关机设备",
                        s.wol_allowed,
                        disabled,
                        cx.listener(|_, on: &bool, _, _| {
                            gpui_bridge::dispatch(Action::SetHostAccess {
                                key: "wol",
                                enabled: *on,
                            });
                        }),
                    ))
                    .child(MaterialDivider::new("pages-div-15"))
                    .child(Self::setting_switch_row(
                        "sw-perm-term",
                        "远程终端",
                        s.terminal_unavailable.clone().unwrap_or_else(|| {
                            "高权限：主控设备可以当前用户身份在本机执行任意命令".into()
                        }),
                        s.terminal_allowed,
                        disabled || s.terminal_unavailable.is_some(),
                        cx.listener(|this, on: &bool, _, cx| {
                            if *on {
                                this.terminal_confirm = true;
                                cx.notify();
                            } else {
                                gpui_bridge::dispatch(Action::SetHostAccess {
                                    key: "terminal",
                                    enabled: false,
                                });
                            }
                        }),
                    ))
                    .child(MaterialDivider::new("pages-div-16"))
                    .child(Self::setting_switch_row(
                        "sw-perm-term-local",
                        "允许主控接入本机终端会话",
                        "主控可查看并接管你在「终端会话」中打开的本地 shell",
                        s.terminal_local_allowed && s.terminal_allowed,
                        disabled || !s.terminal_allowed || s.terminal_unavailable.is_some(),
                        cx.listener(|this, on: &bool, _, cx| {
                            if *on {
                                this.terminal_local_confirm = true;
                                cx.notify();
                            } else {
                                gpui_bridge::dispatch(Action::SetHostAccess {
                                    key: "terminal_local",
                                    enabled: false,
                                });
                            }
                        }),
                    )),
            ))
    }

    fn render_settings_media(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = &self.snap.settings;
        let kbps_choices: [(u32, &str); 4] = [
            (64, "省流 64 kbps"),
            (128, "标准 128 kbps"),
            (192, "高音质 192 kbps"),
            (320, "极高 320 kbps"),
        ];

        div().flex().flex_col().gap(px(16.0)).child(m3_card(
            "set-audio-card",
            CardVariant::Elevated,
            RADIUS_LARGE,
            div()
                .p(px(20.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(section_title("set-audio-title", "低延迟音频与音质"))
                .child(Self::setting_switch_row(
                    "sw-rt-audio",
                    "低延迟音频调度",
                    format!(
                        "专用音频线程实时调度（当前：{} · 队列预算 {:.2} ms）",
                        if s.audio_rt_active {
                            "实时调度已生效"
                        } else {
                            "普通调度"
                        },
                        s.audio_queue_budget_ms
                    ),
                    s.low_latency_audio,
                    false,
                    cx.listener(|_, on: &bool, _, _| {
                        gpui_bridge::dispatch(Action::SetLowLatencyAudio(*on));
                    }),
                ))
                .child(MaterialDivider::new("pages-div-17"))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .py(px(6.0))
                        .child(
                            div()
                                .text_size(TEXT_READER)
                                .font_weight(FontWeight::MEDIUM)
                                .child("桌面声音发送码率"),
                        )
                        .child(div().flex().flex_wrap().gap(px(6.0)).children(
                            kbps_choices.iter().map(|(kbps, lbl)| {
                                let val = *kbps;
                                FilterChip::new(("audio-kbps", val as usize), *lbl)
                                    .selected(s.audio_kbps == val)
                                    .disabled(!s.host_ready)
                                    .on_toggle(cx.listener(move |_, _, _, _| {
                                        gpui_bridge::dispatch(Action::SetAudioKbps(val));
                                    }))
                            }),
                        )),
                ),
        ))
    }

    fn render_settings_diagnostics(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let rows: Vec<ListItem> = self
            .snap
            .diagnostics
            .iter()
            .enumerate()
            .map(|(idx, (k, v))| {
                let (icon_name, tint) = if k.contains("设备名称") || k.contains("主机") {
                    ("computer", Tint::Teal)
                } else if k.contains("操作系统") || k.contains("系统") {
                    ("desktop_windows", Tint::Blue)
                } else if k.contains("处理器") || k.contains("CPU") {
                    ("memory", Tint::Blue)
                } else if k.contains("主板") {
                    ("dns", Tint::Orange)
                } else if k.contains("内存") {
                    ("memory_alt", Tint::Green)
                } else if k.contains("显卡") || k.contains("GPU") || k.contains("渲染") || k.contains("编码") || k.contains("解码") {
                    ("developer_board", Tint::Purple)
                } else if k.contains("显示") || k.contains("屏幕") || k.contains("会话") || k.contains("Wayland") {
                    ("monitor", Tint::Teal)
                } else if k.contains("提示") || k.contains("告警") || k.contains("错误") {
                    ("warning", Tint::Amber)
                } else {
                    ("monitor_heart", Tint::Pink)
                };
                let copy_val = v.clone();
                let copy_label = format!("已复制{k}");
                ListItem::new(("diag-row", idx), k.clone())
                    .supporting(v.clone())
                    .leading(ListLeading::Tinted(sym(icon_name), tint, 36.0))
                    .trailing(ListTrailing::Icon(sym("content_copy")))
                    .container(ColorRole::SURFACE_CONTAINER)
                    .expressive(true)
                    .density(ListDensity::Minus3)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.copy_with_toast(copy_val.clone(), copy_label.clone(), cx);
                    }))
            })
            .collect();

        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(section_title("diag-section-title", "本机硬件与渲染环境"))
                    .child(
                        material_button("open-log-dir-btn", ButtonVariant::Tonal)
                            .icon(sym("folder"))
                            .child("打开日志目录")
                            .on_click(cx.listener(|_, _, _, _| {
                                gpui_bridge::dispatch(Action::OpenLogDir);
                            })),
                    ),
            )
            .when(!self.snap.log_dir.is_empty(), |el| {
                el.child(
                    div()
                        .text_size(TEXT_AUX)
                        .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                        .child(format!("日志位置：{}", self.snap.log_dir)),
                )
            })
            .child(segmented_list(rows))
    }

    fn render_settings_about(&self, cx: &mut Context<Self>) -> impl IntoElement {
        m3_card(
            "about-card",
            CardVariant::Elevated,
            RADIUS_LARGE,
            div()
                .p(px(24.0))
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(14.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(52.0))
                                .rounded(RADIUS_LARGE)
                                .bg(color(ColorRole::PRIMARY_CONTAINER))
                                .child(
                                    sym("devices")
                                        .size(px(28.0))
                                        .color(color(ColorRole::ON_PRIMARY_CONTAINER)),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .text_size(TEXT_HEADLINE)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(format!(
                                            "{} {}",
                                            crate::APP_NAME,
                                            self.snap.app_version
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(TEXT_BODY)
                                        .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                        .child(format!(
                                            "Linux Material 3 控制中心（GPUI Kit） · {}",
                                            self.snap.update_label
                                        )),
                                ),
                        ),
                )
                .child(MaterialDivider::new("pages-div-18"))
                .child(
                    div()
                        .text_size(TEXT_BODY)
                        .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                        .child("第三方 Rust 客户端，用于与 UU 远程协议互通。串流播放窗口继续使用原 wgpu 低延迟管线；如需切回旧版 egui 控制中心，启动时设置环境变量 OPENUUYC_LEGACY_EGUI=1。"),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(10.0))
                        .child(
                            material_button("about-github-btn", ButtonVariant::Tonal)
                                .icon(sym("open_in_new"))
                                .child("GitHub 仓库")
                                .on_click(cx.listener(|_, _, _, cx| {
                                    cx.open_url("https://github.com/djkcyl/openuuyc");
                                })),
                        )
                        .child(
                            material_button("about-exit-btn", ButtonVariant::Outlined)
                                .tone(ButtonTone::Danger)
                                .icon(sym("power_settings_new"))
                                .child("完全退出 OpenUUYC")
                                .on_click(cx.listener(|_, _, _, cx| {
                                    gpui_bridge::dispatch(Action::Exit);
                                    cx.quit();
                                })),
                        ),
                ),
        )
    }

    pub(super) fn render_dialogs(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let view = cx.entity();

        // Logout confirmation
        if self.logout_dialog {
            let view = view.clone();
            out.push(
                MaterialDialog::new("dlg-logout")
                    .modal(true)
                    .icon(sym("logout"))
                    .headline("退出登录？")
                    .supporting_text("当前观看连接将结束，本机设备也会从账号列表中移除。")
                    .action(
                        material_button("dlg-logout-cancel", ButtonVariant::Text)
                            .child("取消")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.logout_dialog = false;
                                cx.notify();
                            })),
                    )
                    .action(
                        material_button("dlg-logout-ok", ButtonVariant::Filled)
                            .tone(ButtonTone::Danger)
                            .child("退出登录")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.logout_dialog = false;
                                gpui_bridge::dispatch(Action::LogoutConfirm);
                                cx.notify();
                            })),
                    )
                    .on_dismiss(move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.logout_dialog = false;
                            cx.notify();
                        });
                    })
                    .into_any_element(),
            );
        }

        // Takeover confirmation
        if let Some(dev_name) = &self.snap.takeover_device_name {
            out.push(
                MaterialDialog::new("dlg-takeover")
                    .modal(true)
                    .icon(sym("warning"))
                    .headline(format!("接管 {dev_name}？"))
                    .supporting_text("该设备当前正被其他客户端控制，继续连接将断开对方会话。")
                    .action(
                        material_button("dlg-takeover-cancel", ButtonVariant::Text)
                            .child("取消")
                            .on_click(cx.listener(|_, _, _, _| {
                                gpui_bridge::dispatch(Action::TakeoverReply(false));
                            })),
                    )
                    .action(
                        material_button("dlg-takeover-ok", ButtonVariant::Filled)
                            .child("确认接管")
                            .on_click(cx.listener(|_, _, _, _| {
                                gpui_bridge::dispatch(Action::TakeoverReply(true));
                            })),
                    )
                    .on_dismiss(|_, _| {
                        gpui_bridge::dispatch(Action::TakeoverReply(false));
                    })
                    .into_any_element(),
            );
        }

        // Assist password prompt
        if let Some(target_id) = &self.snap.assist.needs_password_id {
            out.push(
                MaterialDialog::new("dlg-assist-pwd")
                    .modal(true)
                    .icon(sym("lock"))
                    .headline(format!("输入 {} 的访问验证码", grouped_id(target_id)))
                    .content(
                        TextField::new("assist-prompt-field", &self.assist_prompt_input)
                            .outlined()
                            .label("验证码或密码")
                            .placeholder("输入对端验证码或自定义密码"),
                    )
                    .action(
                        material_button("dlg-assist-pwd-cancel", ButtonVariant::Text)
                            .child("取消")
                            .on_click(cx.listener(|_, _, _, _| {
                                gpui_bridge::dispatch(Action::AssistPasswordCancel);
                            })),
                    )
                    .action(
                        material_button("dlg-assist-pwd-ok", ButtonVariant::Filled)
                            .child("连接")
                            .on_click(cx.listener(|this, _, window, cx| {
                                let code = this.assist_prompt_input.read(cx).value().to_string();
                                this.assist_prompt_input
                                    .update(cx, |i, cx| i.set_value("", window, cx));
                                gpui_bridge::dispatch(Action::AssistPasswordSubmit(code));
                            })),
                    )
                    .on_dismiss(|_, _| {
                        gpui_bridge::dispatch(Action::AssistPasswordCancel);
                    })
                    .into_any_element(),
            );
        }

        // Add favorite dialog
        if self.fav_dialog {
            let view = view.clone();
            out.push(
                MaterialDialog::new("dlg-add-fav")
                    .modal(true)
                    .icon(sym("star"))
                    .headline("添加协助收藏")
                    .content(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(12.0))
                            .child(
                                TextField::new("fav-id-field", &self.fav_id_input)
                                    .outlined()
                                    .label("伙伴设备 ID")
                                    .placeholder("输入 9 位设备 ID"),
                            )
                            .child(
                                TextField::new("fav-remark-field", &self.fav_remark_input)
                                    .outlined()
                                    .label("备注名称")
                                    .placeholder("输入便于辨认的备注（可选）"),
                            )
                            .child(
                                TextField::new("fav-code-field", &self.fav_code_input)
                                    .outlined()
                                    .label("访问密码（可选）")
                                    .placeholder("保存的自定义访问密码"),
                            ),
                    )
                    .action(
                        material_button("dlg-fav-cancel", ButtonVariant::Text)
                            .child("取消")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.fav_dialog = false;
                                cx.notify();
                            })),
                    )
                    .action(
                        material_button("dlg-fav-ok", ButtonVariant::Filled)
                            .child("保存收藏")
                            .on_click(cx.listener(|this, _, _, cx| {
                                let id = this.fav_id_input.read(cx).value().to_string();
                                let remark = this.fav_remark_input.read(cx).value().to_string();
                                let code = this.fav_code_input.read(cx).value().to_string();
                                this.fav_dialog = false;
                                gpui_bridge::dispatch(Action::AssistSaveFavorite {
                                    id,
                                    remark,
                                    code,
                                });
                                cx.notify();
                            })),
                    )
                    .on_dismiss(move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.fav_dialog = false;
                            cx.notify();
                        });
                    })
                    .into_any_element(),
            );
        }

        // Rename device dialog
        if let Some((dev_id, dev_name)) = self.rename_target.clone() {
            let view = view.clone();
            let draft_empty = self.rename_input.read(cx).value().trim().is_empty();
            out.push(
                MaterialDialog::new("dlg-rename")
                    .modal(true)
                    .icon(sym("edit"))
                    .headline("重命名设备")
                    .supporting_text(format!("当前名称：{dev_name}"))
                    .content(
                        div()
                            .w_full()
                            .pt(px(8.0))
                            .pb(px(4.0))
                            .child(
                                TextField::new("rename-device-field", &self.rename_input)
                                    .outlined()
                                    .label("新设备名称")
                                    .placeholder("输入新的设备名称"),
                            ),
                    )
                    .action(
                        material_button("dlg-rename-cancel", ButtonVariant::Text)
                            .child("取消")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.rename_target = None;
                                cx.notify();
                            })),
                    )
                    .action(
                        material_button("dlg-rename-ok", ButtonVariant::Filled)
                            .disabled(draft_empty)
                            .child("保存名称")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let alias = this.rename_input.read(cx).value().trim().to_string();
                                if alias.is_empty() {
                                    return;
                                }
                                this.rename_target = None;
                                gpui_bridge::dispatch(Action::Rename {
                                    id: dev_id.clone(),
                                    alias,
                                });
                                cx.notify();
                            })),
                    )
                    .on_dismiss(move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.rename_target = None;
                            cx.notify();
                        });
                    })
                    .into_any_element(),
            );
        }

        // Remove device dialog
        if let Some((dev_id, dev_name)) = self.remove_target.clone() {
            let view = view.clone();
            out.push(
                MaterialDialog::new("dlg-remove")
                    .modal(true)
                    .icon(sym("delete"))
                    .headline("从账号移除设备？")
                    .supporting_text(format!("设备「{dev_name}」（{dev_id}）将被解绑，当前观看会结束。"))
                    .action(
                        material_button("dlg-remove-cancel", ButtonVariant::Text)
                            .child("取消")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.remove_target = None;
                                cx.notify();
                            })),
                    )
                    .action(
                        material_button("dlg-remove-ok", ButtonVariant::Filled)
                            .tone(ButtonTone::Danger)
                            .child("确认移除")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.remove_target = None;
                                gpui_bridge::dispatch(Action::Remove(dev_id.clone()));
                                cx.notify();
                            })),
                    )
                    .on_dismiss(move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.remove_target = None;
                            cx.notify();
                        });
                    })
                    .into_any_element(),
            );
        }

        // Power confirmation dialog
        if let Some((dev_id, dev_name, action)) = self.power_target.clone() {
            let view = view.clone();
            out.push(
                MaterialDialog::new("dlg-power")
                    .modal(true)
                    .icon(sym("power_settings_new"))
                    .headline(format!("确认对「{dev_name}」执行{}？", action.label()))
                    .supporting_text("请确保远端未保存的工作已经保存。")
                    .action(
                        material_button("dlg-power-cancel", ButtonVariant::Text)
                            .child("取消")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.power_target = None;
                                cx.notify();
                            })),
                    )
                    .action(
                        material_button("dlg-power-ok", ButtonVariant::Filled)
                            .tone(ButtonTone::Danger)
                            .child(format!("确认{}", action.label()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.power_target = None;
                                gpui_bridge::dispatch(Action::Power {
                                    id: dev_id.clone(),
                                    action,
                                });
                                cx.notify();
                            })),
                    )
                    .on_dismiss(move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.power_target = None;
                            cx.notify();
                        });
                    })
                    .into_any_element(),
            );
        }

        // Remote terminal security confirmation
        if self.terminal_confirm {
            let view = view.clone();
            out.push(
                MaterialDialog::new("dlg-term-confirm")
                    .modal(true)
                    .icon(sym("terminal"))
                    .headline("开启远程终端权限？")
                    .supporting_text(
                        "开启后，主控设备可以当前用户身份在本机执行任意命令，请确认仅限受信任设备访问。",
                    )
                    .action(
                        material_button("dlg-term-cancel", ButtonVariant::Text)
                            .child("取消")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.terminal_confirm = false;
                                cx.notify();
                            })),
                    )
                    .action(
                        material_button("dlg-term-ok", ButtonVariant::Filled)
                            .tone(ButtonTone::Danger)
                            .child("确认开启")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.terminal_confirm = false;
                                gpui_bridge::dispatch(Action::SetHostAccess {
                                    key: "terminal",
                                    enabled: true,
                                });
                                cx.notify();
                            })),
                    )
                    .on_dismiss(move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.terminal_confirm = false;
                            cx.notify();
                        });
                    })
                    .into_any_element(),
            );
        }

        // Local terminal attach security confirmation
        if self.terminal_local_confirm {
            let view = view.clone();
            out.push(
                MaterialDialog::new("dlg-term-local-confirm")
                    .modal(true)
                    .icon(sym("terminal"))
                    .headline("允许主控接入本机终端会话？")
                    .supporting_text(
                        "开启后，主控将能够看到并接管你在本机「终端会话」中打开的 shell。",
                    )
                    .action(
                        material_button("dlg-term-local-cancel", ButtonVariant::Text)
                            .child("取消")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.terminal_local_confirm = false;
                                cx.notify();
                            })),
                    )
                    .action(
                        material_button("dlg-term-local-ok", ButtonVariant::Filled)
                            .tone(ButtonTone::Danger)
                            .child("确认允许")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.terminal_local_confirm = false;
                                gpui_bridge::dispatch(Action::SetHostAccess {
                                    key: "terminal_local",
                                    enabled: true,
                                });
                                cx.notify();
                            })),
                    )
                    .on_dismiss(move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.terminal_local_confirm = false;
                            cx.notify();
                        });
                    })
                    .into_any_element(),
            );
        }

        out.extend(self.render_easytier_dialogs(cx));

        out
    }
}
