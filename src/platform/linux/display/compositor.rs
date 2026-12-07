//! 让合成器把刚接上的那块虚拟输出摆成我们要的样子。
//!
//! 这一步没有通用做法。VKMS 的连接器只有一份固定的无 EDID 模式表（最高 4096x2160，
//! 而且首选是 1024x768），分辨率要多少得由合成器现场定，而每个合成器定这件事的接口
//! 都不一样：命令行、IPC、配置文件，没有一层能覆盖全部的抽象。所以这里是一张后端
//! 表，谁在跑就问谁；一个都问不到就不去惊动内核，直接带着原因失败（见
//! [`ensure_available`]）——先插一块屏再拔掉，用户会看到屏幕布局跳两下。
//!
//! 目前只有 niri 一个后端，因为它就在开发机上、能实测。加别的合成器时按同样的形状
//! 加一条即可——**没有实测过的不要写进来**，那只会让人以为支持。
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

/// `niri msg` 是几毫秒的事，但它要先连上合成器的套接字。
const TIMEOUT: Duration = Duration::from_secs(5);
/// 输出刚接上时合成器可能还没处理完热插拔，给它一点时间出现。
const APPEAR: Duration = Duration::from_secs(5);

/// 当前会话里有没有我们能指挥的输出配置接口。
///
/// 只有 niri 这一个后端，所以「能不能接管新输出」就等于「在不在 niri 里」。
pub(crate) fn available() -> bool {
    std::env::var_os("NIRI_SOCKET").is_some()
}

/// 接管不了就不要去惊动内核：辅助程序接上连接器会让合成器收到一次热插拔，本机用户
/// 的屏幕布局要跳一下，发现不行再拔掉又跳一下（GNOME 的 mutter 还可能把这台新卡当成
/// 第二块 GPU 去初始化）。原因要说清楚，它会被原样转给主控。
pub(crate) fn ensure_available() -> Result<()> {
    ensure!(available(), "{}", unavailable_reason());
    Ok(())
}

/// [`ensure_available`] 里那句话，诊断页也用它。
pub(crate) fn unavailable_reason() -> String {
    format!(
        "当前桌面还不支持创建虚拟显示器（{}），现在只有 niri 能接管新输出",
        session_kind()
    )
}

/// 从环境变量里认出来的桌面名，只用来把上面的原因说得具体一点。
fn session_kind() -> String {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let kind = match std::env::var("XDG_SESSION_TYPE").as_deref() {
        Ok("wayland") => "Wayland",
        Ok("x11") => "X11",
        _ => "图形会话",
    };
    if desktop.is_empty() {
        kind.to_owned()
    } else {
        format!("{desktop} / {kind}")
    }
}

/// 把一块已经在用的显示器切到另一个分辨率。
///
/// `custom_hz` 给的是我们自己造的虚拟屏的刷新率：那种屏的模式不在 VKMS 的模式表里，
/// 只能靠 `custom-mode` 现造。物理显示器反过来——它的模式表是真的，用 `mode` 从表里
/// 挑，刷新率跟着那条模式走。
pub(crate) fn set_mode(
    connector: &str,
    width: u32,
    height: u32,
    custom_hz: Option<u32>,
) -> Result<()> {
    ensure!(
        !connector.is_empty() && connector.len() <= 64,
        "连接器名无效：{connector}"
    );
    ensure_available()?;
    match custom_hz {
        Some(hz) => niri_msg(&[
            "output",
            connector,
            "custom-mode",
            &format!("{width}x{height}@{hz}"),
        ]),
        None => niri_msg(&["output", connector, "mode", &format!("{width}x{height}")]),
    }
    .with_context(|| format!("无法把 {connector} 切到 {width}x{height}"))
}

/// 让合成器以指定分辨率接管 `connector`。
pub(crate) fn adopt(connector: &str, width: u32, height: u32, hz: u32) -> Result<()> {
    ensure!(
        !connector.is_empty() && connector.len() <= 64,
        "连接器名无效：{connector}"
    );
    // 建屏之前已经确认过合成器能接管（见 [`ensure_available`]），走到这里还没有接口，
    // 只可能是它在接管之前退出了。
    ensure!(
        available(),
        "合成器在接管虚拟屏之前退出了，这块屏只能用 VKMS 自己的默认模式"
    );
    niri(connector, width, height, hz)
}

fn niri(connector: &str, width: u32, height: u32, hz: u32) -> Result<()> {
    let mode = format!("{width}x{height}@{hz}");
    let deadline = Instant::now() + APPEAR;
    loop {
        // 输出还没被合成器认领时它会报错，那只是还没到，不是失败。
        match niri_msg(&["output", connector, "custom-mode", &mode]) {
            Ok(()) => break,
            Err(error) if Instant::now() < deadline => {
                tracing::debug!(%error, connector, "虚拟输出尚未被合成器接管，重试");
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(error) => {
                return Err(error).with_context(|| format!("无法把 {connector} 设成 {mode}"));
            }
        }
    }
    // 缩放固定 1：主控按像素发绝对坐标，逻辑尺寸必须和物理尺寸一样，否则指针会偏。
    // 拿不到就算了，niri 对陌生输出本来就默认 1。
    if let Err(error) = niri_msg(&["output", connector, "scale", "1"]) {
        tracing::warn!(%error, connector, "虚拟输出的缩放没能固定成 1");
    }
    tracing::info!(connector, mode, "虚拟显示器已被合成器接管");
    Ok(())
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct OutputMode {
    pub width: u32,
    pub height: u32,
    /// niri keeps millihertz so 59.939 Hz does not collapse into 60 Hz.
    pub refresh_mhz: u32,
}

#[derive(Clone, Debug)]
pub(crate) struct OutputState {
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    pub transform: String,
    pub modes: Vec<OutputMode>,
    pub current_mode: usize,
}

/// niri's own view of the outputs, including the scale it actually applies and
/// the modes the panel advertises. Xwayland's RandR only mirrors part of this;
/// a physical mode or DPI change has to be asked of the compositor.
static OUTPUTS: LazyLock<Mutex<Option<(Instant, HashMap<String, OutputState>)>>> =
    LazyLock::new(|| Mutex::new(None));
const OUTPUTS_TTL: Duration = Duration::from_secs(1);

pub(crate) fn outputs() -> Result<HashMap<String, OutputState>> {
    let cache = OUTPUTS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, value)) = cache.as_ref()
        && at.elapsed() < OUTPUTS_TTL
    {
        return Ok(value.clone());
    }
    drop(cache);
    refresh_outputs()
}

fn refresh_outputs() -> Result<HashMap<String, OutputState>> {
    let value = query_outputs()?;
    *OUTPUTS.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), value.clone()));
    Ok(value)
}

fn query_outputs() -> Result<HashMap<String, OutputState>> {
    let text = niri_output(&["outputs"])?;
    let reply: Value = serde_json::from_str(&text).context("解析 niri 输出列表失败")?;
    let object = reply.as_object().context("niri 输出列表不是对象")?;
    let mut result = HashMap::new();
    for (name, output) in object {
        let logical = output.get("logical").context("niri 输出缺少逻辑布局")?;
        let number = |value: Option<&Value>| {
            value
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok())
        };
        let width = number(logical.get("width")).unwrap_or(0);
        let height = number(logical.get("height")).unwrap_or(0);
        if width == 0 || height == 0 {
            continue;
        }
        let scale = logical
            .get("scale")
            .and_then(Value::as_f64)
            .filter(|scale| scale.is_finite() && *scale > 0.0)
            .unwrap_or(1.0);
        let transform = logical
            .get("transform")
            .and_then(Value::as_str)
            .unwrap_or("Normal")
            .to_owned();
        let modes = output
            .get("modes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|mode| {
                Some(OutputMode {
                    width: number(mode.get("width"))?,
                    height: number(mode.get("height"))?,
                    refresh_mhz: number(mode.get("refresh_rate")).unwrap_or(0),
                })
            })
            .collect();
        let current_mode = output
            .get("current_mode")
            .and_then(Value::as_u64)
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(0);
        result.insert(
            name.clone(),
            OutputState {
                width,
                height,
                scale,
                transform,
                modes,
                current_mode,
            },
        );
    }
    Ok(result)
}

/// Whether this transform presents the panel with its physical width and height
/// exchanged. niri keeps the same mode list and only swaps the view.
fn transformed(transform: &str) -> bool {
    let degrees: u32 = transform
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse()
        .unwrap_or(0);
    matches!(degrees, 90 | 270)
}

/// Percent as the display-settings menus express it.
pub(crate) fn dpi_percent(scale: f64) -> u32 {
    if !scale.is_finite() {
        return 100;
    }
    (scale * 100.0).round().clamp(100.0, 400.0) as u32
}

/// Common desktop scaling steps. niri also accepts fractional values, but a
/// controller's DPI menu is a pick list and should stay short and predictable.
pub(crate) fn dpi_choices(current: u32) -> Vec<u32> {
    const COMMON: [u32; 10] = [100, 125, 150, 175, 200, 225, 250, 300, 350, 400];
    let mut result = COMMON.to_vec();
    if !result.contains(&current) {
        result.push(current);
        result.sort_unstable();
    }
    result
}

/// The panel mode that presents `width × height` once the output transform is
/// applied. niri keeps its mode list unrotated, so a quarter-turn output
/// exchanges the edges the controller picked; among several rates for one size
/// the refresh of the current mode wins.
fn mode_for(output: &OutputState, width: u32, height: u32) -> Option<&OutputMode> {
    let (physical_width, physical_height) = if transformed(&output.transform) {
        (height, width)
    } else {
        (width, height)
    };
    let current_refresh = output
        .modes
        .get(output.current_mode)
        .map(|mode| mode.refresh_mhz);
    let same = |mode: &OutputMode| mode.width == physical_width && mode.height == physical_height;
    output
        .modes
        .iter()
        .find(|mode| same(mode) && Some(mode.refresh_mhz) == current_refresh)
        .or_else(|| output.modes.iter().find(|mode| same(mode)))
}

/// Whether niri's own mode table has this size. The compositor only switches an
/// output to a mode the panel advertises, while Xwayland adds scaled modes of
/// its own that niri cannot pick, so that list must not authorize a switch.
pub(crate) fn supports_mode(output: &OutputState, width: u32, height: u32) -> bool {
    mode_for(output, width, height).is_some()
}

/// Ask niri to flip an output's logical scale. The caller verifies the result;
/// niri can clamp a fractional value.
pub(crate) fn set_scale(connector: &str, scale: f64) -> Result<()> {
    ensure!(
        !connector.is_empty() && connector.len() <= 64,
        "连接器名无效：{connector}"
    );
    ensure!(
        scale.is_finite() && (1.0..=4.0).contains(&scale),
        "缩放比例超出范围"
    );
    let text = format!("{scale:.4}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned();
    niri_msg(&["output", connector, "scale", &text])
        .with_context(|| format!("无法把 {connector} 的缩放设为 {scale}"))?;
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if refresh_outputs()?
            .get(connector)
            .is_some_and(|state| (state.scale - scale).abs() < 0.005)
        {
            return Ok(());
        }
        ensure!(Instant::now() < deadline, "合成器没有把缩放切到 {scale}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Change one physical output to the mode that presents this logical size.
/// Rotation is preserved, so a 90° panel is asked for height × width.
pub(crate) fn set_logical_mode(connector: &str, width: u32, height: u32) -> Result<()> {
    ensure!(
        !connector.is_empty() && connector.len() <= 64,
        "连接器名无效：{connector}"
    );
    ensure!(width > 0 && height > 0, "无效显示尺寸");
    let outputs = outputs()?;
    let output = outputs
        .get(connector)
        .with_context(|| format!("合成器没有输出 {connector}"))?;
    let scale = output.scale;
    // width/height are the mode's dimensions after the output transform, which
    // is what a controller picks. niri reports the compositor's logical size, so
    // the scale divides those oriented edges, not the pre-transform mode.
    let expected_width = (f64::from(width) / scale).floor().max(1.0) as u32;
    let expected_height = (f64::from(height) / scale).floor().max(1.0) as u32;
    if (output.width, output.height) == (expected_width, expected_height) {
        return Ok(());
    }
    let mode = mode_for(output, width, height)
        .with_context(|| format!("显示器不支持 {width} × {height}"))?;
    let spec = if mode.refresh_mhz > 0 {
        let hz = format!("{:.3}", f64::from(mode.refresh_mhz) / 1000.0);
        let hz = hz.trim_end_matches('0').trim_end_matches('.');
        format!("{}x{}@{hz}", mode.width, mode.height)
    } else {
        format!("{}x{}", mode.width, mode.height)
    };
    niri_msg(&["output", connector, "mode", &spec])
        .with_context(|| format!("无法把 {connector} 切到 {width} × {height}"))?;
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if refresh_outputs()?
            .get(connector)
            .is_some_and(|state| (state.width, state.height) == (expected_width, expected_height))
        {
            return Ok(());
        }
        ensure!(Instant::now() < deadline, "合成器没有切到 {width} × {height}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Runs a JSON query and returns its stdout; separate from [`niri_msg`]
/// because a query has a useful reply.
fn niri_output(args: &[&str]) -> Result<String> {
    let program = niri_binary();
    let mut child = Command::new(&program)
        .args(["msg", "--json"])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("无法运行 {program}"))?;
    let deadline = Instant::now() + TIMEOUT;
    loop {
        match child.try_wait()? {
            Some(_) => {
                let output = child.wait_with_output()?;
                ensure!(
                    output.status.success(),
                    "{program} msg --json {} 失败：{}",
                    args.join(" "),
                    String::from_utf8_lossy(&output.stderr).trim()
                );
                return String::from_utf8(output.stdout).context("niri 输出不是 UTF-8");
            }
            None if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            None => {
                let _ = child.kill();
                let _ = child.wait();
                bail!("{program} msg --json {} 超时", args.join(" "));
            }
        }
    }
}

fn niri_msg(args: &[&str]) -> Result<()> {
    let program = niri_binary();
    let mut child = Command::new(&program)
        .arg("msg")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("无法运行 {program}"))?;
    let deadline = Instant::now() + TIMEOUT;
    loop {
        match child.try_wait()? {
            Some(status) => {
                let mut stderr = String::new();
                if let Some(mut pipe) = child.stderr.take() {
                    use std::io::Read;
                    let _ = pipe.read_to_string(&mut stderr);
                }
                ensure!(
                    status.success(),
                    "{program} msg {} 失败：{}",
                    args.join(" "),
                    stderr.trim()
                );
                return Ok(());
            }
            None if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            None => {
                let _ = child.kill();
                let _ = child.wait();
                bail!("{program} msg {} 超时", args.join(" "));
            }
        }
    }
}

/// `niri` 未必在服务进程的 PATH 里，而 `$NIRI_SOCKET` 里就写着正在跑的那个合成器的
/// pid（`niri.wayland-1.<pid>.sock`），顺着它取出可执行文件最保险：拿到的必定是
/// 当前这个合成器自己的命令行工具。
fn niri_binary() -> String {
    let pid = std::env::var("NIRI_SOCKET")
        .ok()
        .and_then(|path| niri_pid(&path));
    if let Some(pid) = pid
        && let Ok(image) = std::fs::read_link(format!("/proc/{pid}/exe"))
        && image.is_file()
    {
        return image.to_string_lossy().into_owned();
    }
    "niri".to_owned()
}

/// `$NIRI_SOCKET` 形如 `/run/user/1000/niri.wayland-1.<pid>.sock`，pid 就在文件名里。
fn niri_pid(socket: &str) -> Option<u32> {
    socket
        .rsplit('/')
        .next()?
        .strip_suffix(".sock")?
        .rsplit('.')
        .next()?
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_compositor_pid_out_of_the_socket_path() {
        assert_eq!(
            niri_pid("/run/user/1000/niri.wayland-1.14261.sock"),
            Some(14261)
        );
        // 没有 pid 的文件名不是我们能认的形式。
        assert_eq!(niri_pid("/run/user/1000/niri.sock"), None);
        assert_eq!(niri_pid(""), None);
    }

    #[test]
    fn quarter_turns_exchange_the_mode_edges() {
        assert!(transformed("90"));
        assert!(transformed("Rotate270"));
        assert!(transformed("Flipped90"));
        assert!(!transformed("Normal"));
        assert!(!transformed("180"));
        assert!(!transformed("Flipped"));
    }

    fn state(transform: &str, scale: f64, modes: &[(u32, u32)]) -> OutputState {
        let modes: Vec<_> = modes
            .iter()
            .map(|&(width, height)| OutputMode {
                width,
                height,
                refresh_mhz: 60_000,
            })
            .collect();
        let first = modes.first().copied().unwrap_or(OutputMode {
            width: 0,
            height: 0,
            refresh_mhz: 0,
        });
        OutputState {
            width: (f64::from(first.width) / scale).floor().max(1.0) as u32,
            height: (f64::from(first.height) / scale).floor().max(1.0) as u32,
            scale,
            transform: transform.into(),
            modes,
            current_mode: 0,
        }
    }

    #[test]
    fn a_quarter_turn_output_is_matched_in_the_controller_edges() {
        let output = state("90", 1.0, &[(1920, 1200), (1152, 864)]);
        // The controller sees the panel rotated, so it picks 864 × 1152.
        assert!(supports_mode(&output, 864, 1152));
        assert!(supports_mode(&output, 1200, 1920));
        // The unrotated size is a real panel mode but not one the controller can
        // pick; a switch to it would move the desktop, not present this size.
        assert!(!supports_mode(&output, 1152, 864));
    }

    #[test]
    fn only_modes_niri_lists_count_as_supported() {
        // A 2560 × 1600 panel at 150 %: Xwayland advertises 1152 × 864 and
        // friends, niri's own table only has the two panel rates.
        let output = state("Normal", 1.5, &[(2560, 1600)]);
        assert!(supports_mode(&output, 2560, 1600));
        assert!(!supports_mode(&output, 1152, 864));
        assert!(!supports_mode(&output, 1920, 1080));
    }

    #[test]
    fn dpi_choices_keep_the_active_scale() {
        assert!(dpi_choices(150).contains(&150));
        let unusual = dpi_choices(133);
        assert!(unusual.contains(&133));
        assert!(unusual.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(dpi_percent(1.5), 150);
    }

    /// Needs a running niri session with at least one output:
    /// cargo test --lib platform::linux::display::compositor::tests::niri_reports_real_output -- --ignored
    #[test]
    #[ignore]
    fn niri_reports_real_output() {
        let all = outputs().unwrap();
        let (name, output) = all
            .iter()
            .find(|(_, output)| !output.modes.is_empty())
            .expect("no niri output with modes");
        assert!(output.width > 0 && output.height > 0);
        assert!(output.scale > 0.0);
        set_scale(name, output.scale).unwrap();
        let current = output.modes[output.current_mode];
        let (width, height) = if transformed(&output.transform) {
            (current.height, current.width)
        } else {
            (current.width, current.height)
        };
        set_logical_mode(name, width, height).unwrap();
    }
}
