//! Full Linux SteamVR driver lifecycle & configuration manager.
//! Manages embedded OpenUUYC OpenVR driver files, `openvrpaths.vrpath`
//! registration/backup/restore, `steamvr.vrsettings` toggles (enable, mode,
//! Safe Mode unblock, `activateMultipleDrivers`), and external driver listing.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

const DRIVER_SO: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/driver_openuuyc.so"));
const DRIVER_MANIFEST: &[u8] = include_bytes!("../../drivers/pcvr/driver.vrdrivermanifest");
const CONTROLLER_PROFILE: &[u8] =
    include_bytes!("../../drivers/pcvr/resources/input/openuuyc_controller_profile.json");
const DEFAULT_SETTINGS: &[u8] =
    include_bytes!("../../drivers/pcvr/resources/settings/default.vrsettings");
const OPENVR_LICENSE: &[u8] = include_bytes!("../../drivers/pcvr/vendor/LICENSE.openvr");

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriverMode {
    #[default]
    Hmd,
    TrackerOnly,
}

impl DriverMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hmd => "hmd",
            Self::TrackerOnly => "tracker_only",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "hmd" | "virtual-hmd" | "virtual_hmd" | "full" => Some(Self::Hmd),
            "tracker-only" | "tracker_only" | "tracker" => Some(Self::TrackerOnly),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Hmd => "虚拟头显 + 双手柄（完整串流）",
            Self::TrackerOnly => "仅追踪器（不抢占物理头显）",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallState {
    NotInstalled,
    InstalledUpToDate,
    UpdateAvailable,
    RegisteredMissingFiles,
}

impl InstallState {
    pub fn label(self) -> &'static str {
        match self {
            Self::NotInstalled => "未安装",
            Self::InstalledUpToDate => "已安装（最新）",
            Self::UpdateAvailable => "已安装（有更新）",
            Self::RegisteredMissingFiles => "已注册但文件缺失",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalDriverInfo {
    pub name: String,
    pub path: String,
    pub kind: String,
    pub is_openuuyc: bool,
    pub exists: bool,
    pub enabled: bool,
    pub blocked_by_safe_mode: bool,
    pub potential_conflict: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteamVrDriverStatus {
    pub steamvr_detected: bool,
    pub vrserver_running: bool,
    pub tracking_socket_live: bool,
    pub install_state: InstallState,
    pub registered: bool,
    pub enabled: bool,
    pub blocked_by_safe_mode: bool,
    pub activate_multiple_drivers: bool,
    pub mode: DriverMode,
    pub backup_exists: bool,
    pub install_dir: String,
    pub openvr_paths_file: String,
    pub settings_file: Option<String>,
    pub external_drivers: Vec<ExternalDriverInfo>,
}

#[derive(Default, Serialize, Deserialize)]
struct DriverPref {
    #[serde(default)]
    mode: DriverMode,
}

struct Paths {
    install_dir: PathBuf,
    openvr_paths: PathBuf,
    pref_file: PathBuf,
    runtime_dir: Option<PathBuf>,
}

impl Paths {
    fn system() -> Result<Self> {
        let data = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .context("缺少用户数据目录")?;
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .context("缺少用户配置目录")?;
        Ok(Self {
            install_dir: data.join("openuuyc/pcvr/openuuyc"),
            openvr_paths: config.join("openvr/openvrpaths.vrpath"),
            pref_file: config.join("openuuyc/steamvr_driver.json"),
            runtime_dir: std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from),
        })
    }
}

fn asset_entries() -> [(&'static str, &'static [u8]); 5] {
    [
        ("bin/linux64/driver_openuuyc.so", DRIVER_SO),
        ("driver.vrdrivermanifest", DRIVER_MANIFEST),
        (
            "resources/input/openuuyc_controller_profile.json",
            CONTROLLER_PROFILE,
        ),
        ("resources/settings/default.vrsettings", DEFAULT_SETTINGS),
        ("LICENSE.openvr", OPENVR_LICENSE),
    ]
}

fn sha256_matches(path: &Path, expected: &[u8]) -> bool {
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    Sha256::digest(&bytes) == Sha256::digest(expected)
}

fn backup_path(openvr_paths: &Path) -> PathBuf {
    openvr_paths.with_extension("vrpath.openuuyc-backup")
}

fn ensure_backup(openvr_paths: &Path, original: &[u8]) -> Result<()> {
    use std::io::Write;
    let backup = backup_path(openvr_paths);
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&backup)
    {
        Ok(mut file) => {
            file.write_all(original)?;
            file.sync_all()?;
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn read_openvr_paths(openvr_paths: &Path) -> Result<(Vec<u8>, serde_json::Value)> {
    let original = std::fs::read(openvr_paths)
        .context("请先安装并运行一次 SteamVR；找不到 openvrpaths.vrpath")?;
    let value: serde_json::Value = serde_json::from_slice(&original)
        .context("openvrpaths.vrpath JSON 格式无效")?;
    ensure!(value.is_object(), "OpenVR 路径配置格式无效");
    Ok((original, value))
}

fn resolve_settings_file(openvr_paths: &Path) -> Option<PathBuf> {
    if let Ok((_, value)) = read_openvr_paths(openvr_paths) {
        if let Some(dir) = value["config"]
            .as_array()
            .and_then(|arr| arr.first())
            .and_then(|v| v.as_str())
        {
            let candidate = Path::new(dir).join("steamvr.vrsettings");
            if candidate.exists() || Path::new(dir).is_dir() {
                return Some(candidate);
            }
        }
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        for rel in [
            ".steam/steam/config/steamvr.vrsettings",
            ".local/share/Steam/config/steamvr.vrsettings",
        ] {
            let candidate = home.join(rel);
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    None
}

fn read_settings(path: &Path) -> Result<serde_json::Value> {
    match std::fs::read(path) {
        Ok(bytes) => {
            let value: serde_json::Value = serde_json::from_slice(&bytes)
                .with_context(|| format!("steamvr.vrsettings 解析失败：{}", path.display()))?;
            ensure!(value.is_object(), "steamvr.vrsettings 根对象无效");
            Ok(value)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(serde_json::json!({})),
        Err(e) => Err(e.into()),
    }
}

fn write_settings(path: &Path, value: &serde_json::Value) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    super::atomic_write(path, &serde_json::to_vec_pretty(value)?)
}

fn read_pref_mode(pref_file: &Path) -> DriverMode {
    std::fs::read(pref_file)
        .ok()
        .and_then(|b| serde_json::from_slice::<DriverPref>(&b).ok())
        .map(|p| p.mode)
        .unwrap_or_default()
}

fn write_pref_mode(pref_file: &Path, mode: DriverMode) -> Result<()> {
    if let Some(parent) = pref_file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    super::atomic_write(pref_file, &serde_json::to_vec_pretty(&DriverPref { mode })?)
}

fn driver_section_key(name: &str) -> Result<String> {
    let trimmed = name.trim();
    ensure!(
        !trimmed.is_empty()
            && trimmed.len() <= 64
            && trimmed
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
        "驱动名称无效：{trimmed:?}"
    );
    Ok(format!("driver_{trimmed}"))
}

fn classify_driver(name: &str, path: &str) -> (&'static str, bool) {
    let n = name.to_ascii_lowercase();
    let p = path.to_ascii_lowercase();
    if n == "openuuyc" || p.contains("openuuyc") {
        ("OpenUUYC", false)
    } else if n.contains("alvr") || p.contains("alvr") {
        ("ALVR", true)
    } else if n.contains("wivrn") || p.contains("wivrn") {
        ("WiVRn", true)
    } else if n.contains("slime") || p.contains("slime") {
        ("SlimeVR", false)
    } else if n.contains("vridge") || p.contains("vridge") {
        ("VRidge", true)
    } else if n.contains("driver4vr") || p.contains("driver4vr") {
        ("Driver4VR", true)
    } else {
        ("外部驱动", false)
    }
}

fn read_manifest_name(driver_dir: &Path) -> String {
    let manifest = driver_dir.join("driver.vrdrivermanifest");
    if let Ok(bytes) = std::fs::read(&manifest) {
        if let Ok(json) = serde_json::from_slice::<serde_json::Value>(&bytes) {
            if let Some(name) = json["name"].as_str().filter(|s| !s.is_empty()) {
                return name.to_owned();
            }
        }
    }
    driver_dir
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("unknown")
        .to_owned()
}

fn is_vrserver_running() -> bool {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if !name.as_encoded_bytes().iter().all(u8::is_ascii_digit) {
            continue;
        }
        let comm = std::fs::read_to_string(entry.path().join("comm")).unwrap_or_default();
        if comm.trim() == "vrserver" {
            return true;
        }
    }
    false
}

fn is_tracking_socket_live(runtime_dir: Option<&Path>) -> bool {
    let Some(runtime) = runtime_dir else {
        return false;
    };
    let dir = runtime.join("openuuyc-pcvr");
    let sock = dir.join("tracking.sock");
    let lock_path = dir.join("provider.lock");
    if !sock.exists() {
        return false;
    }
    let Ok(file) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(&lock_path)
    else {
        return false;
    };
    use std::os::unix::io::AsRawFd;
    let res = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if res == 0 {
        let _ = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_UN) };
        false
    } else {
        std::io::Error::last_os_error().raw_os_error() == Some(libc::EWOULDBLOCK)
    }
}

fn canonical_or_raw(path: &Path) -> String {
    path.canonicalize()
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

fn inspect_at(paths: &Paths, settings_override: Option<&Path>) -> SteamVrDriverStatus {
    let openvr = read_openvr_paths(&paths.openvr_paths).ok().map(|(_, v)| v);
    let steamvr_detected = openvr.is_some();
    let settings_file = settings_override
        .map(PathBuf::from)
        .or_else(|| resolve_settings_file(&paths.openvr_paths));
    let settings = settings_file
        .as_deref()
        .and_then(|p| read_settings(p).ok())
        .unwrap_or_else(|| serde_json::json!({}));

    let install_key = canonical_or_raw(&paths.install_dir);
    let raw_list = openvr
        .as_ref()
        .and_then(|v| v["external_drivers"].as_array())
        .cloned()
        .unwrap_or_default();

    let mut registered = false;
    let mut external_drivers = Vec::with_capacity(raw_list.len());
    for item in raw_list {
        let Some(p_str) = item.as_str() else {
            continue;
        };
        let p = Path::new(p_str);
        let p_norm = canonical_or_raw(p);
        let is_openuuyc = p_norm == install_key || p_str == install_key;
        if is_openuuyc {
            registered = true;
        }
        let exists = p.is_dir();
        let name = read_manifest_name(p);
        let (kind, potential_conflict) = classify_driver(&name, p_str);
        let section = format!("driver_{name}");
        let enabled = settings[&section]["enable"].as_bool().unwrap_or(true);
        let blocked_by_safe_mode = settings[&section]["blocked_by_safe_mode"]
            .as_bool()
            .unwrap_or(false);
        external_drivers.push(ExternalDriverInfo {
            name,
            path: p_str.to_owned(),
            kind: kind.to_owned(),
            is_openuuyc,
            exists,
            enabled,
            blocked_by_safe_mode,
            potential_conflict,
        });
    }

    let files_exist = asset_entries()
        .iter()
        .all(|(rel, _)| paths.install_dir.join(rel).is_file());
    let files_match = files_exist
        && asset_entries()
            .iter()
            .all(|(rel, expected)| sha256_matches(&paths.install_dir.join(rel), expected));
    let install_state = if files_match {
        InstallState::InstalledUpToDate
    } else if files_exist {
        InstallState::UpdateAvailable
    } else if registered {
        InstallState::RegisteredMissingFiles
    } else {
        InstallState::NotInstalled
    };

    let mode = settings["driver_openuuyc"]["mode"]
        .as_str()
        .and_then(DriverMode::parse)
        .unwrap_or_else(|| read_pref_mode(&paths.pref_file));
    let enabled = settings["driver_openuuyc"]["enable"]
        .as_bool()
        .unwrap_or(true);
    let blocked_by_safe_mode = settings["driver_openuuyc"]["blocked_by_safe_mode"]
        .as_bool()
        .unwrap_or(false);
    let activate_multiple_drivers = settings["steamvr"]["activateMultipleDrivers"]
        .as_bool()
        .unwrap_or(false);

    SteamVrDriverStatus {
        steamvr_detected,
        vrserver_running: is_vrserver_running(),
        tracking_socket_live: is_tracking_socket_live(paths.runtime_dir.as_deref()),
        install_state,
        registered,
        enabled,
        blocked_by_safe_mode,
        activate_multiple_drivers,
        mode,
        backup_exists: backup_path(&paths.openvr_paths).is_file(),
        install_dir: paths.install_dir.to_string_lossy().into_owned(),
        openvr_paths_file: paths.openvr_paths.to_string_lossy().into_owned(),
        settings_file: settings_file.map(|p| p.to_string_lossy().into_owned()),
        external_drivers,
    }
}

fn install_or_update_at(
    paths: &Paths,
    settings_override: Option<&Path>,
) -> Result<SteamVrDriverStatus> {
    for (rel, bytes) in asset_entries() {
        let dest = paths.install_dir.join(rel);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        super::atomic_write(&dest, bytes)?;
    }

    let (original, mut value) = read_openvr_paths(&paths.openvr_paths)?;
    let entry = value
        .as_object_mut()
        .unwrap()
        .entry("external_drivers")
        .or_insert_with(|| serde_json::json!([]));
    if entry.is_null() {
        *entry = serde_json::json!([]);
    }
    let list = entry
        .as_array_mut()
        .context("external_drivers 必须为数组")?;
    let canonical = paths.install_dir.canonicalize()?.to_string_lossy().into_owned();
    if !list.iter().any(|v| v.as_str() == Some(&canonical)) {
        list.push(serde_json::json!(canonical));
        ensure_backup(&paths.openvr_paths, &original)?;
        ensure!(
            std::fs::read(&paths.openvr_paths)? == original,
            "OpenVR 配置已被其他进程修改，请重试"
        );
        super::atomic_write(&paths.openvr_paths, &serde_json::to_vec_pretty(&value)?)?;
    }

    let mode = read_pref_mode(&paths.pref_file);
    let target_settings = settings_override
        .map(PathBuf::from)
        .or_else(|| resolve_settings_file(&paths.openvr_paths));
    if let Some(settings_path) = target_settings {
        let mut settings = read_settings(&settings_path)?;
        let section = settings
            .as_object_mut()
            .unwrap()
            .entry("driver_openuuyc")
            .or_insert_with(|| serde_json::json!({}));
        if !section.is_object() {
            *section = serde_json::json!({});
        }
        let obj = section.as_object_mut().unwrap();
        obj.insert("enable".into(), serde_json::json!(true));
        obj.insert("blocked_by_safe_mode".into(), serde_json::json!(false));
        obj.entry("mode")
            .or_insert_with(|| serde_json::json!(mode.as_str()));
        write_settings(&settings_path, &settings)?;
    }

    Ok(inspect_at(paths, settings_override))
}

fn uninstall_at(
    paths: &Paths,
    settings_override: Option<&Path>,
    remove_files: bool,
) -> Result<SteamVrDriverStatus> {
    if paths.openvr_paths.is_file() {
        let (original, mut value) = read_openvr_paths(&paths.openvr_paths)?;
        let canonical = canonical_or_raw(&paths.install_dir);
        let raw_dir = paths.install_dir.to_string_lossy().into_owned();
        if let Some(list) = value
            .as_object_mut()
            .and_then(|o| o.get_mut("external_drivers"))
            .and_then(|v| v.as_array_mut())
        {
            let before = list.len();
            list.retain(|entry| {
                let Some(s) = entry.as_str() else { return true };
                s != canonical && s != raw_dir && canonical_or_raw(Path::new(s)) != canonical
            });
            if list.len() != before {
                ensure_backup(&paths.openvr_paths, &original)?;
                ensure!(
                    std::fs::read(&paths.openvr_paths)? == original,
                    "OpenVR 配置已被其他进程修改，请重试"
                );
                super::atomic_write(&paths.openvr_paths, &serde_json::to_vec_pretty(&value)?)?;
            }
        }
    }
    if remove_files && paths.install_dir.exists() {
        std::fs::remove_dir_all(&paths.install_dir)?;
    }
    Ok(inspect_at(paths, settings_override))
}

fn remove_external_driver_at(openvr_paths: &Path, target: &str) -> Result<()> {
    let (original, mut value) = read_openvr_paths(openvr_paths)?;
    let list = value
        .as_object_mut()
        .and_then(|o| o.get_mut("external_drivers"))
        .and_then(|v| v.as_array_mut())
        .context("external_drivers 列表不存在")?;
    let before = list.len();
    list.retain(|v| v.as_str() != Some(target));
    ensure!(list.len() < before, "未在 external_drivers 中找到：{target}");
    ensure_backup(openvr_paths, &original)?;
    ensure!(
        std::fs::read(openvr_paths)? == original,
        "OpenVR 配置已被其他进程修改，请重试"
    );
    super::atomic_write(openvr_paths, &serde_json::to_vec_pretty(&value)?)
}

fn restore_backup_at(openvr_paths: &Path) -> Result<()> {
    let backup = backup_path(openvr_paths);
    let bytes = std::fs::read(&backup)
        .with_context(|| format!("找不到 OpenVR 配置备份：{}", backup.display()))?;
    let value: serde_json::Value =
        serde_json::from_slice(&bytes).context("OpenVR 配置备份 JSON 格式无效")?;
    ensure!(value.is_object(), "OpenVR 配置备份格式无效");
    super::atomic_write(openvr_paths, &bytes)
}

fn set_driver_enabled_at(settings_path: &Path, name: &str, enabled: bool) -> Result<()> {
    let key = driver_section_key(name)?;
    let mut settings = read_settings(settings_path)?;
    let section = settings
        .as_object_mut()
        .unwrap()
        .entry(key)
        .or_insert_with(|| serde_json::json!({}));
    if !section.is_object() {
        *section = serde_json::json!({});
    }
    section
        .as_object_mut()
        .unwrap()
        .insert("enable".into(), serde_json::json!(enabled));
    write_settings(settings_path, &settings)
}

fn unblock_driver_at(settings_path: &Path, name: &str) -> Result<()> {
    let key = driver_section_key(name)?;
    let mut settings = read_settings(settings_path)?;
    let section = settings
        .as_object_mut()
        .unwrap()
        .entry(key)
        .or_insert_with(|| serde_json::json!({}));
    if !section.is_object() {
        *section = serde_json::json!({});
    }
    let obj = section.as_object_mut().unwrap();
    obj.insert("blocked_by_safe_mode".into(), serde_json::json!(false));
    obj.insert("enable".into(), serde_json::json!(true));
    write_settings(settings_path, &settings)
}

fn set_activate_multiple_drivers_at(settings_path: &Path, enabled: bool) -> Result<()> {
    let mut settings = read_settings(settings_path)?;
    let section = settings
        .as_object_mut()
        .unwrap()
        .entry("steamvr")
        .or_insert_with(|| serde_json::json!({}));
    if !section.is_object() {
        *section = serde_json::json!({});
    }
    section
        .as_object_mut()
        .unwrap()
        .insert("activateMultipleDrivers".into(), serde_json::json!(enabled));
    write_settings(settings_path, &settings)
}

fn set_driver_mode_at(paths: &Paths, settings_override: Option<&Path>, mode: DriverMode) -> Result<()> {
    write_pref_mode(&paths.pref_file, mode)?;
    let target_settings = settings_override
        .map(PathBuf::from)
        .or_else(|| resolve_settings_file(&paths.openvr_paths));
    if let Some(settings_path) = target_settings {
        let mut settings = read_settings(&settings_path)?;
        let section = settings
            .as_object_mut()
            .unwrap()
            .entry("driver_openuuyc")
            .or_insert_with(|| serde_json::json!({}));
        if !section.is_object() {
            *section = serde_json::json!({});
        }
        section
            .as_object_mut()
            .unwrap()
            .insert("mode".into(), serde_json::json!(mode.as_str()));
        write_settings(&settings_path, &settings)?;
    }
    Ok(())
}

// --- Public API ---

pub fn inspect() -> SteamVrDriverStatus {
    match Paths::system() {
        Ok(paths) => inspect_at(&paths, None),
        Err(_) => SteamVrDriverStatus {
            steamvr_detected: false,
            vrserver_running: false,
            tracking_socket_live: false,
            install_state: InstallState::NotInstalled,
            registered: false,
            enabled: true,
            blocked_by_safe_mode: false,
            activate_multiple_drivers: false,
            mode: DriverMode::default(),
            backup_exists: false,
            install_dir: String::new(),
            openvr_paths_file: String::new(),
            settings_file: None,
            external_drivers: Vec::new(),
        },
    }
}

pub fn install_or_update() -> Result<SteamVrDriverStatus> {
    let paths = Paths::system()?;
    install_or_update_at(&paths, None)
}

pub fn uninstall(remove_files: bool) -> Result<SteamVrDriverStatus> {
    let paths = Paths::system()?;
    uninstall_at(&paths, None, remove_files)
}

pub fn set_driver_enabled(name: &str, enabled: bool) -> Result<()> {
    let paths = Paths::system()?;
    let settings = resolve_settings_file(&paths.openvr_paths)
        .context("找不到 SteamVR 配置文件 steamvr.vrsettings")?;
    set_driver_enabled_at(&settings, name, enabled)
}

pub fn unblock_driver(name: &str) -> Result<()> {
    let paths = Paths::system()?;
    let settings = resolve_settings_file(&paths.openvr_paths)
        .context("找不到 SteamVR 配置文件 steamvr.vrsettings")?;
    unblock_driver_at(&settings, name)
}

pub fn set_activate_multiple_drivers(enabled: bool) -> Result<()> {
    let paths = Paths::system()?;
    let settings = resolve_settings_file(&paths.openvr_paths)
        .context("找不到 SteamVR 配置文件 steamvr.vrsettings")?;
    set_activate_multiple_drivers_at(&settings, enabled)
}

pub fn set_driver_mode(mode: DriverMode) -> Result<()> {
    let paths = Paths::system()?;
    set_driver_mode_at(&paths, None, mode)
}

pub fn remove_external_driver(path: &str) -> Result<()> {
    let paths = Paths::system()?;
    remove_external_driver_at(&paths.openvr_paths, path)
}

pub fn restore_backup() -> Result<()> {
    let paths = Paths::system()?;
    restore_backup_at(&paths.openvr_paths)
}

pub fn summary(status: &SteamVrDriverStatus) -> String {
    if !status.steamvr_detected {
        return "未检测到 SteamVR 配置（请先安装并运行一次 SteamVR）".into();
    }
    let mut parts = vec![format!("驱动：{}", status.install_state.label())];
    parts.push(if status.registered {
        "已注册".into()
    } else {
        "未注册".into()
    });
    if status.blocked_by_safe_mode {
        parts.push("已被安全模式屏蔽".into());
    } else if !status.enabled {
        parts.push("已禁用".into());
    }
    parts.push(format!("模式：{}", status.mode.label()));
    if status.vrserver_running {
        parts.push(if status.tracking_socket_live {
            "vrserver 运行中（驱动已就绪）".into()
        } else {
            "vrserver 运行中（重启 SteamVR 加载更新）".into()
        });
    }
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (PathBuf, Paths, PathBuf) {
        let root = std::env::temp_dir().join(format!("openuuyc-mgr-test-{}", uuid::Uuid::new_v4()));
        let cfg_dir = root.join("steam-config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        let openvr = root.join("openvrpaths.vrpath");
        let settings = cfg_dir.join("steamvr.vrsettings");
        let vrpath = serde_json::json!({
            "runtime": ["/my/SteamVR"],
            "config": [cfg_dir.to_string_lossy()],
            "external_drivers": ["/existing/alvr_driver"],
            "version": 1
        });
        std::fs::write(&openvr, serde_json::to_vec_pretty(&vrpath).unwrap()).unwrap();
        let paths = Paths {
            install_dir: root.join("openuuyc"),
            openvr_paths: openvr,
            pref_file: root.join("steamvr_driver.json"),
            runtime_dir: None,
        };
        (root, paths, settings)
    }

    #[test]
    fn full_lifecycle_install_detect_update_toggle_uninstall_restore() {
        let (root, paths, settings) = fixture();
        let original = std::fs::read(&paths.openvr_paths).unwrap();

        let st = inspect_at(&paths, Some(&settings));
        assert!(st.steamvr_detected);
        assert_eq!(st.install_state, InstallState::NotInstalled);
        assert!(!st.registered);
        assert_eq!(st.external_drivers.len(), 1);
        assert!(st.external_drivers[0].potential_conflict);

        // Install & verify idempotency + SHA-256 up-to-date.
        let st = install_or_update_at(&paths, Some(&settings)).unwrap();
        assert_eq!(st.install_state, InstallState::InstalledUpToDate);
        assert!(st.registered);
        assert!(st.enabled);
        assert!(st.backup_exists);
        assert_eq!(st.external_drivers.len(), 2);
        assert!(paths.install_dir.join("resources/input/openuuyc_controller_profile.json").is_file());
        assert!(paths.install_dir.join("resources/settings/default.vrsettings").is_file());

        // Re-install is idempotent.
        let st2 = install_or_update_at(&paths, Some(&settings)).unwrap();
        assert_eq!(st2.external_drivers.len(), 2);

        // Mutating an embedded asset triggers UpdateAvailable.
        std::fs::write(paths.install_dir.join("driver.vrdrivermanifest"), b"{}").unwrap();
        assert_eq!(
            inspect_at(&paths, Some(&settings)).install_state,
            InstallState::UpdateAvailable
        );

        // Settings toggles preserve unrelated keys.
        set_driver_mode_at(&paths, Some(&settings), DriverMode::TrackerOnly).unwrap();
        set_activate_multiple_drivers_at(&settings, true).unwrap();
        set_driver_enabled_at(&settings, "openuuyc", false).unwrap();
        let st = inspect_at(&paths, Some(&settings));
        assert_eq!(st.mode, DriverMode::TrackerOnly);
        assert!(st.activate_multiple_drivers);
        assert!(!st.enabled);

        // Safe mode unblock re-enables.
        let mut s = read_settings(&settings).unwrap();
        s["driver_openuuyc"]["blocked_by_safe_mode"] = serde_json::json!(true);
        write_settings(&settings, &s).unwrap();
        assert!(inspect_at(&paths, Some(&settings)).blocked_by_safe_mode);
        unblock_driver_at(&settings, "openuuyc").unwrap();
        let st = inspect_at(&paths, Some(&settings));
        assert!(!st.blocked_by_safe_mode && st.enabled);

        // Remove external driver entry & uninstall.
        remove_external_driver_at(&paths.openvr_paths, "/existing/alvr_driver").unwrap();
        let st = uninstall_at(&paths, Some(&settings), true).unwrap();
        assert!(!st.registered);
        assert_eq!(st.install_state, InstallState::NotInstalled);
        assert!(!paths.install_dir.exists());

        // Backup restore brings back the exact original openvrpaths.vrpath.
        restore_backup_at(&paths.openvr_paths).unwrap();
        assert_eq!(std::fs::read(&paths.openvr_paths).unwrap(), original);

        std::fs::remove_dir_all(root).unwrap();
    }
}
