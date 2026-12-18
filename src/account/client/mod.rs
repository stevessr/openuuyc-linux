//! One authenticated account generation. Room owners decide when it ends;
//! a generic REST error is not a global logout notification.

use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

use anyhow::{Context, Result, bail};
use tokio_util::sync::CancellationToken;

use crate::account::api::{ApiEnvelope, ApiFailure, DeviceList, NrdApi, RoomSession};
use crate::account::auth::{KeyringIdentityStore, KeyringSessionStore, LoginSession, SessionStore};
use crate::account::session_restore::{self, RestoreTrigger};
use crate::session::device_session::{DeviceHandle, DeviceRuntime};

#[derive(Debug)]
pub(crate) struct NoSavedSession;

impl std::fmt::Display for NoSavedSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no saved login session; run `OpenUUYC login` first")
    }
}
impl std::error::Error for NoSavedSession {}

mod assist;
mod publication;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RestorationStage {
    Device,
    Account,
    Ready,
}

pub struct AuthenticatedClient {
    pub(crate) membership: crate::account::membership::Membership,
    pub(crate) host: crate::features::host::Handle,
    api: Mutex<Option<NrdApi>>,
    session: LoginSession,
    device: DeviceHandle,
    owned_device: tokio::sync::Mutex<Option<DeviceRuntime>>,
    session_store: KeyringSessionStore,
    ended: CancellationToken,
    validated: tokio::sync::Mutex<RestoreState>,
    restoration_failed: AtomicBool,
    restore_trigger: RestoreTrigger,
    restore_progress: tokio::sync::watch::Sender<RestorationStage>,
    account_name: Mutex<String>,
    publication: Mutex<publication::Sync>,
    features: crate::account::feature_ability::FeatureCatalog,
    controlling_features: crate::account::feature_ability::FeatureCatalog,
}

#[derive(Default)]
struct RestoreState {
    ready: bool,
    failure: Option<RestoreFailure>,
}

#[derive(Clone)]
enum RestoreFailure {
    Api(ApiFailure),
    Local(String),
}
impl RestoreFailure {
    fn error(&self) -> anyhow::Error {
        match self {
            Self::Api(error) => error.clone().into(),
            Self::Local(message) => anyhow::anyhow!("本机初始化失败：{message}"),
        }
    }
}

pub struct LogoutOutcome {
    pub remote_error: Option<String>,
    pub local_error: Option<String>,
}

/// Resolves once the device room that was online at approval start is gone.
async fn wait_device_room_offline(events: &mut tokio::sync::watch::Receiver<bool>) {
    while *events.borrow_and_update() {
        if events.changed().await.is_err() {
            return;
        }
    }
}

fn parse_android_share_result(
    push: &serde_json::Value,
    target_id: &str,
) -> Option<std::result::Result<(), &'static str>> {
    if push.get("type").and_then(serde_json::Value::as_str) != Some("transport_rpc")
        || push.pointer("/data/p").and_then(serde_json::Value::as_str)
            != Some("android_control_result")
        || push.pointer("/data/data/device_info/device_id")
            .and_then(serde_json::Value::as_str) != Some(target_id)
    {
        return None;
    }
    match push.pointer("/data/data/action").and_then(serde_json::Value::as_str) {
        Some("accept_control") => Some(Ok(())),
        Some("reject_request") => Some(Err("The Android user rejected screen sharing")),
        Some("switch_is_off") => Some(Err("Screen sharing is disabled on the Android device")),
        Some("not_foreground") => Some(Err("Open UU Remote on the Android device and keep it in the foreground")),
        Some("during_control") => Some(Err("The Android device is already controlling or sharing")),
        Some("during_request") => Some(Err("The Android device is handling another share request")),
        _ => None,
    }
}

#[cfg(test)]
mod android_share_tests {
    use super::parse_android_share_result;
    use serde_json::json;

    fn reply(target: &str, action: &str) -> serde_json::Value {
        json!({"type":"transport_rpc","data":{"p":"android_control_result","data":{
            "action":action,"device_info":{"device_id":target}
        }}})
    }

    #[test]
    fn approval_requires_matching_explicit_push_reply() {
        let accepted = reply("0123456789abcdef", "accept_control");
        assert_eq!(parse_android_share_result(&accepted, "0123456789abcdef"), Some(Ok(())));
        assert_eq!(parse_android_share_result(&accepted, "fedcba9876543210"), None);
        assert_eq!(parse_android_share_result(&json!({}), "0123456789abcdef"), None);
        // HTTP request acceptance is transport success, not user approval.
        assert_eq!(parse_android_share_result(&json!({"code":0}), "0123456789abcdef"), None);
        assert_eq!(parse_android_share_result(&reply("0123456789abcdef", "future_action"), "0123456789abcdef"), None);
        assert_eq!(parse_android_share_result(&reply("0123456789abcdef", "reject_request"), "0123456789abcdef"),
            Some(Err("The Android user rejected screen sharing")));
    }

    #[tokio::test]
    async fn reused_device_room_delivers_the_approval_reply() {
        // The presence room forwards transport RPC pushes to the inbox; the
        // approval subscribes there instead of opening a second device room.
        let inbox = crate::session::transport_rpc::Inbox::default();
        let mut pushes = inbox.subscribe();
        assert!(inbox.push(&reply("0123456789abcdef", "accept_control")));
        let push = pushes.recv().await.unwrap();
        assert_eq!(
            parse_android_share_result(&push, "0123456789abcdef"),
            Some(Ok(()))
        );
        assert_eq!(parse_android_share_result(&push, "fedcba9876543210"), None);
    }

    #[tokio::test]
    async fn losing_the_online_room_stops_the_wait() {
        let inbox = crate::session::transport_rpc::Inbox::default();
        inbox.set_online(true);
        let mut events = inbox.online_events();
        let wait = tokio::spawn(async move { super::wait_device_room_offline(&mut events).await });
        tokio::task::yield_now().await;
        assert!(!wait.is_finished());
        inbox.set_online(false);
        tokio::time::timeout(std::time::Duration::from_secs(1), wait)
            .await
            .expect("room loss must wake the approval wait")
            .unwrap();
    }
}

impl AuthenticatedClient {
    pub fn from_saved_session() -> Result<Self> {
        let runtime = DeviceRuntime::start()?;
        Self::load(runtime.handle(), Some(runtime))
    }

    pub(crate) fn from_saved_session_with_device(device: DeviceHandle) -> Result<Self> {
        Self::load(device, None)
    }

    fn load(device: DeviceHandle, owned_device: Option<DeviceRuntime>) -> Result<Self> {
        let session_store = KeyringSessionStore::new()?;
        let session = session_store.load()?.ok_or(NoSavedSession)?;
        let identity = device.identity().client_identity()?;
        let mut host = crate::features::host::Handle::load(session.user_id(), &identity.device_id);
        host.bind_account(session.generation());
        let mut api = NrdApi::new(identity)?;
        api.set_user_id(Some(session.user_id()))?;
        api.set_bearer_token(Some(session.token()))?;
        let ended = CancellationToken::new();

        // Both callers of `from_saved_session_with_device` restore a saved
        // session without a user waiting on a login form: the device center at
        // startup and the resident service before login. That is the device
        // startup schedule the official client uses for automatic restore; the
        // slower explicit-login schedule belongs to `account::login`. Linux has
        // no resident owner, so keying this off process ownership used to put
        // every GUI start on the explicit schedule and leave the startup screen
        // retrying in 10s steps.
        let restore_trigger = RestoreTrigger::DeviceStartup;
        let account_name = Mutex::new(session.nickname().to_owned());
        Ok(Self {
            membership: Default::default(),
            host,
            api: Mutex::new(Some(api)),
            session,
            device,
            owned_device: tokio::sync::Mutex::new(owned_device),
            session_store,
            ended,
            validated: tokio::sync::Mutex::new(RestoreState {
                ready: false,
                failure: None,
            }),
            restoration_failed: AtomicBool::new(false),
            restore_trigger,
            restore_progress: tokio::sync::watch::channel(RestorationStage::Device).0,
            account_name,
            publication: Mutex::new(publication::Sync::default()),
            features: crate::account::feature_ability::FeatureCatalog::default(),
            controlling_features: crate::account::feature_ability::FeatureCatalog::new(true),
        })
    }

    pub(crate) fn account_generation(&self) -> String {
        self.session.generation()
    }

    pub fn device_id(&self) -> String {
        self.device
            .identity()
            .client_identity()
            .expect("validated native identity")
            .device_id
    }
    pub(crate) fn presence_key(&self) -> String {
        self.device
            .identity()
            .client_identity()
            .expect("validated native identity")
            .client_id
    }
    pub(crate) fn viewing_settings_store(
        &self,
        publisher_id: &str,
    ) -> Result<crate::features::viewing_settings::ViewingSettingsStore> {
        crate::features::viewing_settings::ViewingSettingsStore::new(
            self.session.user_id(),
            publisher_id,
        )
    }
    pub(crate) fn port_mapping_store(
        &self,
        publisher_id: &str,
    ) -> Result<crate::features::port_mapping::store::Store> {
        crate::features::port_mapping::store::Store::new(self.session.user_id(), publisher_id)
    }
    pub(crate) fn file_transfer_store(
        &self,
        publisher_id: &str,
    ) -> Result<crate::features::file_transfer::Store> {
        crate::features::file_transfer::Store::new(self.session.user_id(), publisher_id)
    }
    pub fn ended(&self) -> CancellationToken {
        self.ended.clone()
    }
    pub fn is_active(&self) -> bool {
        !self.ended.is_cancelled()
    }

    /// Retire this generation before asynchronous room teardown. Late responses
    /// cannot restore its headers or deliver authenticated results.
    pub fn retire(&self) {
        self.host.retire();
        let mut api = self.api.lock().unwrap_or_else(|error| error.into_inner());
        self.ended.cancel();
        api.take();
    }

    pub fn clear_saved_generation(&self) -> Result<()> {
        self.session_store.clear_if_matches(&self.session)?;
        Ok(())
    }

    pub(crate) fn restoration_stage(&self) -> RestorationStage {
        *self.restore_progress.borrow()
    }

    async fn validate_saved_session(&self) -> Result<()> {
        let mut validated = tokio::select! {
            biased;
            _ = self.ended.cancelled() => bail!("account session has ended"),
            validated = self.validated.lock() => validated,
        };
        if validated.ready {
            return Ok(());
        }
        if let Some(failure) = &validated.failure {
            return Err(failure.error());
        }
        let device = &self.device;
        let identity = tokio::select! {
            biased;
            _ = self.ended.cancelled() => bail!("account session has ended"),
            result = session_restore::initialize(device, self.restore_trigger) => result,
        };
        let identity = match identity {
            Ok(identity) => identity,
            Err(error) => {
                let failure = match error.downcast::<ApiFailure>() {
                    Ok(error) => RestoreFailure::Api(error),
                    Err(error) => RestoreFailure::Local(format!("{error:#}")),
                };
                let error = failure.error();
                validated.failure = Some(failure);
                self.restoration_failed.store(true, Ordering::Release);
                return Err(error);
            }
        };
        let mut api = self
            .api
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
            .context("account session has ended")?;
        api.set_identity(identity.client_identity()?);
        self.restore_progress
            .send_replace(RestorationStage::Account);
        let observed_at = crate::account::membership::local_counter();
        let response = tokio::select! {
            biased;
            _ = self.ended.cancelled() => bail!("account session has ended"),
            response = session_restore::restore_user(&api, self.restore_trigger) => response,
        };
        match response {
            Ok(info) => {
                self.membership
                    .read_profile(&info, self.session.user_id(), observed_at);
                if let Some(name) = info.get("nickname").and_then(serde_json::Value::as_str) {
                    *self.account_name.lock().unwrap_or_else(|e| e.into_inner()) = name.to_owned();
                }
            }
            Err(failure) => {
                if failure.invalid_saved_credentials() {
                    self.retire();
                    self.clear_saved_generation()?;
                }
                validated.failure = Some(RestoreFailure::Api(failure.clone()));
                self.restoration_failed.store(true, Ordering::Release);
                return Err(failure.into());
            }
        }
        let mut active_api = self.api.lock().unwrap_or_else(|error| error.into_inner());
        if !self.is_active() {
            bail!("account session has ended");
        }
        *active_api = Some(api);
        drop(active_api);
        validated.ready = true;
        self.restore_progress.send_replace(RestorationStage::Ready);
        self.schedule_publication();
        Ok(())
    }

    pub(crate) async fn close_device_owner(&self) {
        if let Some(runtime) = self.owned_device.lock().await.take() {
            runtime.close().await;
        }
    }

    /// Finish process-owned initialization work without logging out the account.
    pub async fn close(&self) {
        let publication = self
            .publication
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .task
            .take();
        if let Some(task) = publication {
            task.abort();
            let _ = task.await;
        }
        self.features.close().await;
        self.controlling_features.close().await;
        self.close_device_owner().await;
    }

    pub(crate) async fn restoration_failed(&self) -> bool {
        self.restoration_failed.load(Ordering::Acquire)
    }

    pub async fn logout(&self) -> LogoutOutcome {
        if crate::platform::host_service::resident::managed() {
            let _ = crate::platform::host_service::resident::request(
                crate::platform::host_service::resident::Request::Retire {
                    account: self.account_generation(),
                },
            )
            .await;
        }
        let api = self
            .api
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        self.ended.cancel();
        self.host.retire();
        let remote_error = match api {
            Some(api) => api.logout().await.err().map(|error| format!("{error:#}")),
            None => None,
        };
        // Server 3E46B0 clears local credentials on either API outcome.
        let local_error = self
            .clear_saved_generation()
            .err()
            .map(|error| format!("{error:#}"));
        self.close_device_owner().await;
        LogoutOutcome {
            remote_error,
            local_error,
        }
    }

    pub(crate) async fn request<T, F>(&self, request: impl FnOnce(NrdApi) -> F) -> Result<T>
    where
        F: std::future::Future<Output = Result<ApiEnvelope<T>>>,
    {
        self.request_envelope(request).await?.into_data()
    }

    async fn request_envelope<T, F>(
        &self,
        request: impl FnOnce(NrdApi) -> F,
    ) -> Result<ApiEnvelope<T>>
    where
        F: std::future::Future<Output = Result<ApiEnvelope<T>>>,
    {
        self.validate_saved_session().await?;
        let api = self
            .api
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
            .context("account session has ended")?;
        let response = tokio::select! {
            biased;
            _ = self.ended.cancelled() => bail!("account session has ended"),
            response = request(api) => response?,
        };
        if !self.is_active() {
            bail!("account session has ended");
        }
        Ok(response)
    }

    pub(crate) async fn international_bitrate_limit(&self) -> Result<Option<u32>> {
        let mut configs = self
            .request(|api| async move {
                api.query_configures(&[("custom_bitrate_limit".into(), String::new())])
                    .await
            })
            .await?;
        let Some(entry) = configs
            .remove("custom_bitrate_limit")
            .filter(|v| v.status == 0)
        else {
            return Ok(None);
        };
        let Some(value) = entry.data else {
            return Ok(None);
        };
        let value = if let serde_json::Value::String(text) = value {
            serde_json::from_str(&text)?
        } else {
            value
        };
        if value.get("enable").and_then(|v| v.as_bool()) != Some(true) {
            return Ok(None);
        }
        Ok(value
            .get("bitrate_limit")
            .and_then(|v| v.as_u64())
            .filter(|v| *v > 0)
            .map(|v| {
                let n = v.min(500) as u32;
                if n <= 20 {
                    n
                } else if n <= 100 {
                    20 + (n - 20) / 5 * 5
                } else if n <= 200 {
                    100 + (n - 100) / 10 * 10
                } else {
                    200 + (n - 200) / 50 * 50
                }
            }))
    }
    pub async fn list_devices(&self) -> Result<DeviceList> {
        let list = self
            .request(|api| async move { api.list_devices().await })
            .await?;
        self.schedule_publication();
        self.schedule_feature_refresh(false);
        Ok(list)
    }

    pub async fn device_groups(&self) -> Result<crate::account::api::DeviceGroups> {
        self.management_request(|api| async move { api.device_groups().await })
            .await
    }

    pub async fn device_detail(&self, id: &str) -> Result<crate::account::api::DeviceDetail> {
        self.management_request(|api| async move { api.device_detail(id).await })
            .await
    }

    pub async fn account_info(&self) -> Result<serde_json::Value> {
        let observed_at = crate::account::membership::local_counter();
        let info = self
            .request(|api| async move { api.get_user_info().await })
            .await?;
        self.membership
            .read_profile(&info, self.session.user_id(), observed_at);
        self.schedule_feature_refresh(false);
        Ok(info)
    }

    pub(crate) async fn account_entitlements(&self) -> Result<crate::account::api::Entitlements> {
        let mut stored = self.membership.rights.lock().await;
        anyhow::ensure!(self.is_active(), "账号会话已结束");
        let revision = self.membership.rights_revision();
        if let Some((_, table)) = stored
            .as_ref()
            .filter(|(seen, table)| *seen == revision && !table.refresh_after().is_zero())
        {
            return Ok(table.clone());
        }
        let result = self
            .request(|api| async move {
                Ok(ApiEnvelope {
                    code: 0,
                    msg: String::new(),
                    data: Some(api.query_entitlements().await?),
                })
            })
            .await;
        let table = match result {
            Ok(table) => table,
            Err(error) => {
                // Preserve the last verified entitlement table on transient
                // query failures so active sessions are not downgraded to free.
                tracing::warn!(%error, "entitlements query failed; preserving cached rights");
                return Err(error);
            }
        };
        anyhow::ensure!(
            revision == self.membership.rights_revision(),
            "权益查询期间账号权益已变化"
        );
        anyhow::ensure!(
            table.version >= self.membership.minimum_version(),
            "服务端权益版本尚未更新"
        );
        *stored = Some((revision, table.clone()));
        self.membership
            .rights_updates
            .send_replace(Some(std::sync::Arc::new(table.clone())));
        Ok(table)
    }

    pub(crate) fn feature_catalog(&self) -> crate::account::feature_ability::FeatureCatalog {
        self.features.clone()
    }
    pub(crate) fn controlling_features(&self) -> crate::account::feature_ability::FeatureCatalog {
        self.schedule_feature_refresh(true);
        self.controlling_features.clone()
    }

    pub(crate) fn schedule_feature_refresh(&self, session_create: bool) {
        if let Some(api) = self.api.lock().unwrap_or_else(|e| e.into_inner()).clone() {
            self.features
                .refresh(api.clone(), self.ended.clone(), session_create);
            self.controlling_features
                .refresh(api, self.ended.clone(), session_create);
        }
    }

    pub(crate) fn account_name(&self) -> String {
        self.account_name
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    async fn management_request<T, F>(&self, request: impl FnOnce(NrdApi) -> F) -> Result<T>
    where
        F: std::future::Future<Output = Result<ApiEnvelope<T>>>,
    {
        let result = self.request(request).await;
        // These specific official management callbacks route 1120 to account
        // invalidation. Do not broaden every room/API failure into a logout.
        if result
            .as_ref()
            .err()
            .and_then(|e| e.downcast_ref::<ApiFailure>())
            .is_some_and(|f| f.code == 1120)
        {
            self.retire();
        }
        result
    }

    pub(crate) fn suggested_device_name(&self) -> String {
        self.device.identity().suggested_name()
    }

    pub(crate) async fn rename_owned_device(
        &self,
        id: &str,
        alias: &str,
    ) -> Result<(String, String)> {
        let groups = self.device_groups().await?;
        if !groups.entries().any(|(_, d)| d.device_id == id) {
            bail!("设备已不在本账号绑定列表中，未发送改名请求");
        }
        let result = self
            .management_request(|api| async move { api.rename_device(id, alias).await })
            .await;
        let actual = match result {
            Ok(response)
                if response.device_id == id
                    && !response.alias.trim().is_empty()
                    && !response.alias.chars().any(char::is_control) =>
            {
                response.alias
            }
            Err(error) if error.downcast_ref::<ApiFailure>().is_some() => {
                return Err(error.context("设备改名被服务端拒绝"));
            }
            result => {
                // A timeout/response mismatch is not evidence that a write did
                // not happen. Read back; never replay a management mutation.
                let query = self.device_groups().await;
                if query.as_ref().is_ok_and(|g| {
                    g.entries()
                        .any(|(_, d)| d.device_id == id && d.alias == alias)
                }) {
                    alias.to_owned()
                } else {
                    let error = result
                        .err()
                        .map(|e| format!("{e:#}"))
                        .unwrap_or_else(|| "返回的设备 ID 不匹配".into());
                    bail!("改名结果未确认，未自动重试：{error}。请刷新检查当前名称");
                }
            }
        };
        if id == self.device_id()
            && let Err(error) = self.device.set_name(id.into(), actual.clone()).await
        {
            return Ok((
                actual,
                format!("服务端已改名，但本地注册名称保存失败：{error:#}"),
            ));
        }
        Ok((actual, "设备名称已更新".into()))
    }

    pub(crate) async fn remove_account_device(&self, id: &str) -> Result<String> {
        if id == self.device_id() {
            bail!("移除本机设备请使用退出登录，以完成本地会话清理");
        }
        let present = self
            .device_groups()
            .await?
            .entries()
            .any(|(_, d)| d.device_id == id);
        if !present {
            bail!("设备或所有权已变化，未发送移除请求，请刷新列表");
        }
        let result = self
            .management_request(|api| async move { api.unbind_device(id).await })
            .await;
        if let Err(error) = result {
            if error.downcast_ref::<ApiFailure>().is_some() {
                return Err(error.context("设备移除被服务端拒绝"));
            }
            let absent = self
                .device_groups()
                .await
                .map(|g| !g.entries().any(|(_, d)| d.device_id == id));
            if !matches!(absent, Ok(true)) {
                bail!("移除结果未确认，未自动重试：{error:#}。请刷新列表检查");
            }
        }
        Ok("设备已移除".into())
    }

    pub(crate) async fn power_owned_device(
        &self,
        expected: &crate::account::api::DeviceInfo,
        action: crate::account::power::PowerAction,
        on_send: impl FnOnce(),
    ) -> Result<crate::account::power::PowerReceipt> {
        let id = expected.validated_device_id()?;
        let groups = self.device_groups().await?;
        if id == self.device_id() || id == groups.current_device_id {
            bail!("本机设备不支持电源操作，未发送请求");
        }
        let device = groups
            .desktop_devices
            .iter()
            .find(|d| d.device_id == id)
            .context("设备或所有权已变化，未发送电源请求，请刷新列表")?;
        if device.alias != expected.alias || device.platform != expected.platform {
            bail!("设备名称或平台已变化，请刷新后重新确认目标");
        }
        // Compare only participants held by other devices: this controller's
        // own terminal/file-transfer sessions are not a new remote controller.
        let own = self.device_id();
        if device.other_participant_count(&own) > expected.other_participant_count(&own) {
            bail!("该设备新增了远控连接，请刷新后重新确认影响");
        }
        action.check(device, &self.features)?;
        // The envelope, unlike request(), distinguishes a preflight error from
        // a power request whose acknowledgement may have been lost. Never replay.
        on_send();
        let result = self
            .request_envelope(|api| async move { api.device_power(id, action).await })
            .await;
        match result {
            Ok(response) => response
                .into_data()
                .with_context(|| format!("{}请求被服务端拒绝", action.label())),
            Err(error) => bail!(
                "{}结果未确认，未自动重试；请先检查设备状态：{error:#}",
                action.label()
            ),
        }
    }

    /// Ask an Android device for one screen-share approval over the official account push room.
    /// The device room is account-only: no media negotiation or input channel is started.
    ///
    /// The phone answers asynchronously with an `android_control_result` push that the
    /// server delivers to this device's online room. A device owns exactly one online
    /// room: creating another one releases the first (signaling 2005), which leaves the
    /// device unreachable and the phone's reply undeliverable. So when this process
    /// already keeps a room online (the GUI presence room) we subscribe to it; only a
    /// process without an online room (CLI) opens the account-only room itself.
    pub async fn approve_android_share(
        &self,
        target_id: &str,
        cancel: &CancellationToken,
        mut progress: impl FnMut(String),
    ) -> Result<()> {
        crate::account::api::validate_device_id(target_id)?;
        let local_id = self.device_id();
        let alias = "OpenUUYC Desktop".to_owned();
        const PUSH_QUEUE_CAPACITY: usize = 32;
        let (push_tx, mut push_rx) = tokio::sync::mpsc::channel::<serde_json::Value>(PUSH_QUEUE_CAPACITY);
        // Resident (Windows service) ownership keeps the room in another process;
        // this process then has no online room and opens its own, exactly as a CLI
        // caller does.
        let reuse_online_room = self.host.transport_rpc.online();
        let mut online_events = self.host.transport_rpc.online_events();
        let mut forwarding = None;
        let mut signal = None;
        if reuse_online_room {
            // The presence room stays online; closing it is not ours to do.
            tracing::info!("reusing the device online room for Android share approval");
            let mut pushes = self.host.transport_rpc.subscribe();
            let push_target = target_id.to_owned();
            let sender = push_tx.clone();
            forwarding = Some(tokio::spawn(async move {
                while let Ok(push) = pushes.recv().await {
                    if parse_android_share_result(&push, &push_target).is_none() { continue; }
                    if sender.send(push).await.is_err() { break; }
                }
            }));
        } else {
            tracing::info!("opening an account-only room for Android share approval");
            let room = self.request(|api| async move { api.create_room(0).await }).await?;
            let room = room.validate().map(|_| room)?;
            let push_target = target_id.to_owned();
            let sender = push_tx.clone();
            let handler: crate::transport::signal::SignalPushHandler = std::sync::Arc::new(move |value| {
                if parse_android_share_result(value, &push_target).is_none() { return; }
                // Never block the signal worker. Only matching approval outcomes
                // enter the bounded queue, so unrelated account pushes cannot starve it.
                let _ = sender.try_send(value.clone());
            });
            signal = Some(crate::transport::signal::SignalSession::connect_observed(
                room, crate::transport::signal::SignalRole::Host, cancel, Some(handler),
            ).await?);
        }
        // The forwarding task and the signal handler own the only senders left;
        // the queue closes when neither can produce an approval anymore.
        drop(push_tx);
        let send = |action: &'static str| {
            let target_id = target_id.to_owned();
            let local_id = local_id.clone();
            let alias = alias.clone();
            self.request_envelope(move |api| async move { api.android_control_rpc(&target_id, action, &local_id, &alias).await })
        };
        let sent = match send("request_control").await {
            Ok(sent) => sent,
            Err(error) => {
                if let Some(task) = forwarding.take() { task.abort(); }
                if let Some(signal) = signal.take() { let _ = signal.close().await; }
                return Err(error);
            }
        };
        if sent.code != 0 {
            if let Some(task) = forwarding.take() { task.abort(); }
            if let Some(signal) = signal.take() { let _ = signal.close().await; }
            return Err(crate::account::api::ApiFailure { code: sent.code, message: sent.msg }.into());
        }
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(60);
        let result = loop {
            progress("Waiting for Android share approval".to_owned());
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() { break Err(anyhow::anyhow!("Android screen share approval timed out after 60 seconds")); }
            let push = tokio::select! {
                biased;
                _ = cancel.cancelled() => break Err(anyhow::anyhow!("Android share request cancelled")),
                _ = self.ended.cancelled() => break Err(anyhow::anyhow!("account session ended")),
                // A released device room cannot deliver the phone's reply, so stop
                // waiting instead of reporting a misleading 60 s timeout.
                _ = wait_device_room_offline(&mut online_events), if reuse_online_room => {
                    break Err(anyhow::anyhow!("本机在线房间已断开，手机的共享结果无法送达，请稍后重试"));
                }
                value = tokio::time::timeout(remaining, push_rx.recv()) => match value {
                    Ok(Some(value)) => value,
                    Ok(None) => break Err(anyhow::anyhow!("Android share approval push ended")),
                    Err(_) => break Err(anyhow::anyhow!("Android screen share approval timed out after 60 seconds")),
                }
            };
            match parse_android_share_result(&push, target_id) {
                None => continue,
                Some(Ok(())) => break Ok(()),
                Some(Err(message)) => break Err(anyhow::anyhow!(message)),
            }
        };
        if result.is_err() {
            // The approval protocol has no request identifier; cancellation only stops this pending request.
            let _ = send("cancel_request").await;
        }
        if let Some(task) = forwarding.take() { task.abort(); }
        let closed = match signal.take() {
            Some(signal) => signal.close().await,
            None => Ok(()),
        };
        result.and(closed)
    }

    pub async fn join_device(&self, device_id: &str, force_join: bool) -> Result<RoomSession> {
        let room: RoomSession = self
            .request(|api| async move { api.join_by_device(device_id, force_join).await })
            .await?;
        room.validate()?;
        Ok(room)
    }

    pub(crate) async fn update_owned_device(&self, device_id: &str, immediate: bool) -> Result<()> {
        crate::account::api::validate_device_id(device_id)?;
        let devices = self.list_devices().await?;
        if device_id == devices.current_device.device_id {
            bail!("不能通过远端更新入口更新本机设备");
        }
        let device = devices
            .my_binded_devices
            .iter()
            .find(|device| device.device_id == device_id)
            .context("设备已不在当前账号中，未发送更新请求")?;
        if !matches!(device.platform, 1 | 4 | 8)
            || !device.is_connected()
            || !device.controlled_support
            || !device.controllable
            || !self
                .features
                .policy(device.platform, &device.version_name)
                .supports(crate::account::feature_ability::Feature::ControlledUpdate)
        {
            bail!("当前设备不支持远端更新，未发送请求");
        }
        // One user choice produces one request. Do not retry an unknown result.
        let response = self
            .request_envelope(|api| async move {
                api.trigger_controlled_update(device_id, immediate).await
            })
            .await
            .context("更新请求结果未确认，请先检查被控端状态")?;
        if response.code != 0 {
            return Err(crate::account::api::ApiFailure {
                code: response.code,
                message: response.msg,
            }
            .into());
        }
        Ok(())
    }

    pub async fn set_controllable(&self, controllable: bool) -> Result<()> {
        let device = &self.device;
        self.request(|api| async move { api.set_controllable(controllable).await })
            .await?;
        device.set_controllable(controllable).await?;
        Ok(())
    }

    pub(crate) async fn own_screensaver_detail(
        &self,
    ) -> Result<crate::account::api::screensaver::ScreensaverDetail> {
        self.validate_saved_session().await?;
        let device_id = self.device_id();
        self.screensaver_detail(&device_id).await
    }

    pub(crate) async fn screensaver_detail(
        &self,
        device_id: &str,
    ) -> Result<crate::account::api::screensaver::ScreensaverDetail> {
        self.validate_saved_session().await?;
        let api = self
            .api
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
            .context("account session has ended")?;
        let detail = tokio::select! {
            biased;
            _ = self.ended.cancelled() => bail!("account session has ended"),
            result = api.screensaver_detail(device_id) => result?,
        };
        if !self.is_active() {
            bail!("account session has ended");
        }
        Ok(detail)
    }

    pub(crate) async fn save_screensaver_selection(
        &self,
        device_id: &str,
        selected_type: &str,
        selected_preset_id: Option<&str>,
    ) -> Result<()> {
        self.validate_saved_session().await?;
        let api = self
            .api
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
            .context("account session has ended")?;
        tokio::select! {
            biased;
            _ = self.ended.cancelled() => bail!("account session has ended"),
            result = api.save_screensaver_selection(device_id, selected_type, selected_preset_id) => result?,
        }
        if !self.is_active() {
            bail!("account session has ended");
        }
        Ok(())
    }

    pub(crate) async fn upload_custom_screensaver(
        &self,
        device_id: &str,
        image: bytes::Bytes,
    ) -> Result<String> {
        crate::account::api::validate_device_id(device_id)?;
        self.validate_saved_session().await?;
        let api = self
            .api
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
            .context("account session has ended")?;
        let grant = tokio::select! {
            biased;
            _ = self.ended.cancelled() => bail!("account session has ended"),
            result = api.wallpaper_grant() => result?,
        };
        if !self.is_active() {
            bail!("account session has ended");
        }
        let uploaded = tokio::select! {
            biased;
            _ = self.ended.cancelled() => bail!("account session has ended"),
            result = crate::account::api::screensaver::upload_screensaver_image(grant, image) => result?,
        };
        if !self.is_active() {
            bail!("account session has ended");
        }
        tokio::select! {
            biased;
            _ = self.ended.cancelled() => bail!("account session has ended"),
            result = api.bind_custom_screensaver(device_id, &uploaded.url) => result?,
        }
        if !self.is_active() {
            bail!("account session has ended");
        }
        Ok(uploaded.url)
    }
}

impl Drop for AuthenticatedClient {
    fn drop(&mut self) {
        self.host.retire();
        self.ended.cancel();
    }
}
