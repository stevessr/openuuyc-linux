//! Startup restoration progress & Material 3 dual-column login view.
use super::*;

impl ControlCenter {
    pub(super) fn render_loading_page(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let total = self.snap.startup_stage_total.max(1);
        let idx = self.snap.startup_stage_index.min(total.saturating_sub(1));
        // Keep the fraction strictly inside (0.10, 0.95) across all startup steps
        // so Material 3 Expressive's wavy progress indicator stays actively animated.
        let fraction = ((idx + 1) as f32 / (total + 1) as f32).clamp(0.14, 0.92);

        div()
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .p(px(32.0))
            .bg(color(ColorRole::SURFACE))
            .child(
                MaterialCard::new("startup-restore-card", CardVariant::Elevated)
                    .w(px(460.0))
                    .rounded(RADIUS_EXTRA_LARGE)
                    .child(
                        div()
                            .w_full()
                            .p(px(28.0))
                            .flex()
                            .flex_col()
                            .gap(px(16.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(12.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .size(px(44.0))
                                            .rounded(RADIUS_MEDIUM)
                                            .bg(color(ColorRole::PRIMARY_CONTAINER))
                                            .child(
                                                sym("devices")
                                                    .size(px(24.0))
                                                    .color(color(ColorRole::ON_PRIMARY_CONTAINER)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(TEXT_TITLE)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(color(ColorRole::ON_SURFACE))
                                                    .child(crate::APP_NAME),
                                            )
                                            .child(
                                                div()
                                                    .text_size(TEXT_AUX)
                                                    .text_color(color(
                                                        ColorRole::ON_SURFACE_VARIANT,
                                                    ))
                                                    .child(format!("步骤 {} / {total}", idx + 1)),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(TEXT_READER)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(color(ColorRole::ON_SURFACE))
                                            .child(self.snap.startup_stage_title.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(TEXT_BODY)
                                            .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                            .child(self.snap.startup_stage_detail.clone()),
                                    ),
                            )
                            .child(
                                div().w_full().py(px(4.0)).child(
                                    LinearProgress::new("startup-progress", "正在恢复登录")
                                        .value(Some(fraction))
                                        .wavy(),
                                ),
                            )
                            .child(
                                div().flex().justify_end().child(
                                    material_button("switch-to-qr-btn", ButtonVariant::Text)
                                        .child("改用扫码登录")
                                        .on_click(cx.listener(|_, _, _, _| {
                                            gpui_bridge::dispatch(Action::LoginQr);
                                        })),
                                ),
                            ),
                    ),
            )
    }

    pub(super) fn render_login_page(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let locked = self.snap.restoring
            || self.snap.logout_pending
            || self.snap.mutation_pending
            || !self.snap.active_viewers.is_empty();
        let phone_busy = self.snap.phone_sending || self.snap.phone_submitting;
        let qr_image = self.qr_cache.as_ref().map(|(_, img)| img.clone());
        let qr_message = self
            .snap
            .qr_error
            .clone()
            .unwrap_or_else(|| {
                if self.snap.qr_status.is_empty() {
                    "使用 UU 远程手机端扫码登录".to_owned()
                } else {
                    self.snap.qr_status.clone()
                }
            });

        let sms_btn_label = if self.snap.phone_sending {
            "发送中…".to_owned()
        } else if self.snap.sms_remaining > 0 {
            format!("{}s 后重发", self.snap.sms_remaining)
        } else {
            "获取验证码".to_owned()
        };

        div()
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .p(px(28.0))
            .bg(color(ColorRole::SURFACE))
            .child(
                MaterialCard::new("login-surface-card", CardVariant::Elevated)
                    .w(px(860.0))
                    .rounded(RADIUS_EXTRA_LARGE)
                    .child(
                        div()
                            .w_full()
                            .p(px(32.0))
                            .flex()
                            .flex_col()
                            .gap(px(24.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(12.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .size(px(40.0))
                                            .rounded(RADIUS_MEDIUM)
                                            .bg(color(ColorRole::PRIMARY_CONTAINER))
                                            .child(
                                                sym("devices")
                                                    .size(px(22.0))
                                                    .color(color(ColorRole::ON_PRIMARY_CONTAINER)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .text_size(TEXT_HEADLINE)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(color(ColorRole::ON_SURFACE))
                                                    .child(crate::APP_NAME),
                                            )
                                            .child(
                                                div()
                                                    .text_size(TEXT_AUX)
                                                    .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                                    .child("登录现有 UU 远程账号以管理与串流设备"),
                                            ),
                                    ),
                            )
                            .child(
                                status_chip(StatusKind::Tonal).child(self.snap.app_version.clone()),
                            ),
                    )
                    .child(MaterialDivider::new("login-header-div"))
                    .child(
                        div()
                            .flex()
                            .gap(px(28.0))
                            .items_start()
                            // Left column: QR login
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap(px(14.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(
                                                sym("qr_code_2")
                                                    .size(px(20.0))
                                                    .color(color(ColorRole::PRIMARY)),
                                            )
                                            .child(
                                                div()
                                                    .text_size(TEXT_READER)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child("扫码登录"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .size(px(220.0))
                                            .rounded(RADIUS_LARGE)
                                            .bg(if qr_image.is_some() {
                                                rgb(0xffffff)
                                            } else {
                                                color(ColorRole::SURFACE_CONTAINER_HIGH)
                                            })
                                            .border_1()
                                            .border_color(color(ColorRole::OUTLINE_VARIANT))
                                            .p(px(10.0))
                                            .child(if let Some(image) = qr_image {
                                                img(image)
                                                    .size(px(200.0))
                                                    .rounded(RADIUS_SMALL)
                                                    .into_any_element()
                                            } else if self.snap.qr_running {
                                                CircularProgress::new(
                                                    "qr-loading-spinner",
                                                    "加载二维码",
                                                )
                                                .wavy()
                                                .into_any_element()
                                            } else {
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .items_center()
                                                    .gap(px(8.0))
                                                    .child(
                                                        sym("qr_code_2")
                                                            .size(px(40.0))
                                                            .color(color(
                                                                ColorRole::ON_SURFACE_VARIANT,
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(TEXT_AUX)
                                                            .text_color(color(
                                                                ColorRole::ON_SURFACE_VARIANT,
                                                            ))
                                                            .child("点击下方按钮获取二维码"),
                                                    )
                                                    .into_any_element()
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(TEXT_BODY)
                                            .text_color(if self.snap.qr_error.is_some() {
                                                color(ColorRole::ERROR)
                                            } else {
                                                color(ColorRole::ON_SURFACE_VARIANT)
                                            })
                                            .child(qr_message),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(8.0))
                                            .child(
                                                material_button(
                                                    "qr-refresh-btn",
                                                    ButtonVariant::Tonal,
                                                )
                                                .icon(sym("refresh"))
                                                .disabled(locked)
                                                .child(if self.snap.qr_running {
                                                    "刷新二维码"
                                                } else {
                                                    "获取二维码"
                                                })
                                                .on_click(cx.listener(|_, _, _, _| {
                                                    gpui_bridge::dispatch(Action::LoginQr);
                                                })),
                                            )
                                            .when(self.snap.qr_running, |el| {
                                                el.child(
                                                    material_button(
                                                        "qr-cancel-btn",
                                                        ButtonVariant::Text,
                                                    )
                                                    .child("取消")
                                                    .on_click(cx.listener(|_, _, _, _| {
                                                        gpui_bridge::dispatch(Action::CancelQr);
                                                    })),
                                                )
                                            }),
                                    ),
                            )
                            // Vertical divider
                            .child(
                                div()
                                    .w(px(1.0))
                                    .h(px(300.0))
                                    .bg(color(ColorRole::OUTLINE_VARIANT)),
                            )
                            // Right column: SMS login
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(14.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(
                                                sym("sms")
                                                    .size(px(20.0))
                                                    .color(color(ColorRole::PRIMARY)),
                                            )
                                            .child(
                                                div()
                                                    .text_size(TEXT_READER)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child("短信登录"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(10.0))
                                            .items_center()
                                            .child(
                                                div().w(px(92.0)).child(
                                                    TextField::new(
                                                        "sms-country",
                                                        &self.sms_country_input,
                                                    )
                                                    .outlined()
                                                    .label("区号")
                                                    .placeholder("+86")
                                                    .disabled(locked || phone_busy),
                                                ),
                                            )
                                            .child(
                                                div().flex_1().child(
                                                    TextField::new(
                                                        "sms-mobile",
                                                        &self.sms_mobile_input,
                                                    )
                                                    .outlined()
                                                    .label("手机号")
                                                    .placeholder("输入手机号")
                                                    .disabled(locked || phone_busy),
                                                ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(10.0))
                                            .items_center()
                                            .child(
                                                div().flex_1().child(
                                                    TextField::new(
                                                        "sms-code",
                                                        &self.sms_code_input,
                                                    )
                                                    .outlined()
                                                    .label("验证码")
                                                    .placeholder("输入 6 位短信验证码")
                                                    .disabled(locked || phone_busy),
                                                ),
                                            )
                                            .child(
                                                material_button(
                                                    "sms-send-btn",
                                                    ButtonVariant::Tonal,
                                                )
                                                .disabled(
                                                    locked
                                                        || phone_busy
                                                        || self.snap.sms_remaining > 0,
                                                )
                                                .child(sms_btn_label)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    let country =
                                                        this.sms_country_input.read(cx).value().to_string();
                                                    let mobile =
                                                        this.sms_mobile_input.read(cx).value().to_string();
                                                    gpui_bridge::dispatch(Action::SendSms {
                                                        country,
                                                        mobile,
                                                        agreed: this.sms_agreed,
                                                    });
                                                })),
                                            ),
                                    )
                                    .child(
                                        MaterialCheckbox::new(
                                            "sms-agree-checkbox",
                                            "我已阅读并同意 UU 远程用户协议与隐私政策",
                                        )
                                        .show_label(true)
                                        .checked(self.sms_agreed)
                                        .disabled(locked || phone_busy)
                                        .on_change(cx.listener(|this, state: &CheckboxState, _, cx| {
                                            this.sms_agreed = matches!(state, CheckboxState::Checked);
                                            cx.notify();
                                        })),
                                    )
                                    .when(
                                        !self.snap.phone_status.is_empty()
                                            || self.snap.phone_error.is_some(),
                                        |el| {
                                            let msg = self
                                                .snap
                                                .phone_error
                                                .clone()
                                                .unwrap_or_else(|| self.snap.phone_status.clone());
                                            let is_err = self.snap.phone_error.is_some();
                                            el.child(
                                                div()
                                                    .text_size(TEXT_AUX)
                                                    .text_color(if is_err {
                                                        color(ColorRole::ERROR)
                                                    } else {
                                                        color(ColorRole::ON_SURFACE_VARIANT)
                                                    })
                                                    .child(msg),
                                            )
                                        },
                                    )
                                    .child(
                                        material_button("sms-login-btn", ButtonVariant::Filled)
                                            .button_size(ButtonSize::Medium)
                                            .disabled(locked || phone_busy)
                                            .loading(self.snap.phone_submitting, "正在登录…")
                                            .child("短信登录")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let country =
                                                    this.sms_country_input.read(cx).value().to_string();
                                                let mobile =
                                                    this.sms_mobile_input.read(cx).value().to_string();
                                                let code =
                                                    this.sms_code_input.read(cx).value().to_string();
                                                gpui_bridge::dispatch(Action::LoginSms {
                                                    country,
                                                    mobile,
                                                    code,
                                                    agreed: this.sms_agreed,
                                                });
                                            })),
                                    ),
                            ),
                    ),
                    ),
            )
    }
}
