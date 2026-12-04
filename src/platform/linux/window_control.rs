//! Window inventory, focus and resize for the private window extension.
//!
//! niri windows go through the compositor's own IPC. On an X11 session the
//! toplevels are the same ones the capture catalog exposes, so this module
//! reuses that enumeration and asks EWMH to focus or resize them. No shell
//! execution, no XWayland window-ID guesses, no synthetic focus hacks.
use crate::features::window_control::{
    MAX_WINDOW_EDGE, MAX_WINDOW_SIZES, MIN_WINDOW_EDGE, WindowInfo,
};
use crate::platform::linux::capture::{WINDOW_IDENTITY_PREFIX, x11_window};
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

const MAX_REPLY: usize = 256 * 1024;
const NIRI_PREFIX: &str = "niri:";
const X11_PREFIX: &str = WINDOW_IDENTITY_PREFIX;
/// How long one poll waits for the compositor to commit a window size.
const NIRI_RESIZE_SETTLE: Duration = Duration::from_millis(60);
/// A compositor may only accept sizes on its own layout grid, so the requested
/// size is a target, not a promise. Poll for it, then report the real one.
const NIRI_RESIZE_POLLS: usize = 8;
/// Fractional output scales round logical pixels, so a physical edge can land
/// one pixel away from the request even when it was accepted exactly.
const RESIZE_TOLERANCE: u32 = 2;

pub(crate) fn ipc(message: Value) -> Result<Value> {
    ipc_many(&[message])?
        .pop()
        .context("niri IPC returned no reply")
}

/// Sends several requests over one connection and returns their replies in
/// order, so a caller that needs a window plus its output pays one connect.
pub(crate) fn ipc_many(messages: &[Value]) -> Result<Vec<Value>> {
    let socket =
        std::env::var_os("NIRI_SOCKET").context("not in a niri session (NIRI_SOCKET absent)")?;
    let stream = UnixStream::connect(socket).context("connect to niri IPC")?;
    stream.set_read_timeout(Some(Duration::from_millis(750)))?;
    stream.set_write_timeout(Some(Duration::from_millis(750)))?;
    let mut reader = BufReader::new(stream);
    let mut replies = Vec::with_capacity(messages.len());
    for message in messages {
        serde_json::to_writer(reader.get_mut(), message)?;
        reader.get_mut().write_all(b"\n")?;
        replies.push(read_reply(&mut reader)?);
    }
    Ok(replies)
}

fn read_reply(reader: &mut BufReader<UnixStream>) -> Result<Value> {
    let mut line = Vec::new();
    // Read only one line and cap it *during* reading, not afterwards.
    loop {
        let available = reader.fill_buf()?;
        ensure!(!available.is_empty(), "niri IPC closed without a reply");
        let ending = available.iter().position(|b| *b == b'\n');
        let size = ending.map_or(available.len(), |i| i + 1);
        ensure!(
            line.len() + size <= MAX_REPLY,
            "niri IPC response too large"
        );
        line.extend_from_slice(&available[..size]);
        reader.consume(size);
        if ending.is_some() {
            break;
        }
    }
    let reply: Value = serde_json::from_slice(&line).context("parse niri IPC reply")?;
    reply.get("Ok").cloned().ok_or_else(|| {
        anyhow!(
            "niri IPC rejected request: {}",
            reply.get("Err").unwrap_or(&reply)
        )
    })
}

#[derive(Clone, Copy, Debug)]
struct Output {
    /// Rectangle in the compositor layout; also the input to the preset picker,
    /// which speaks compositor coordinates.
    rect: (i32, i32, u32, u32),
    scale: f64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct NiriWindow {
    id: u64,
    title: String,
    application: String,
    focused: bool,
    workspace: Option<u64>,
    /// Client size in the compositor's logical pixels.
    logical: Option<(u32, u32)>,
}

fn text(value: &str, limit: usize) -> String {
    value
        .replace(['\n', '\r'], " ")
        .chars()
        .take(limit)
        .collect()
}

fn u32_of(value: Option<&Value>) -> Option<u32> {
    value
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(|v| v.round() as u32)
}

fn i32_of(value: Option<&Value>) -> Option<i32> {
    let value = value.and_then(Value::as_f64)?;
    i32::try_from(value.round() as i64).ok()
}

fn parse_windows(value: &Value) -> Result<Vec<NiriWindow>> {
    let windows = value
        .as_array()
        .or_else(|| value.get("Windows").and_then(Value::as_array))
        .context("niri did not return a window list")?;
    Ok(windows
        .iter()
        .filter_map(|value| {
            let id = value.get("id")?.as_u64()?;
            let title = value.get("title").and_then(Value::as_str).unwrap_or("");
            let application = value.get("app_id").and_then(Value::as_str).unwrap_or("");
            let logical = value
                .get("layout")
                .and_then(|layout| layout.get("window_size"))
                .and_then(Value::as_array)
                .and_then(|size| Some((u32_of(size.first())?, u32_of(size.get(1))?)));
            // Never transmit arbitrarily large / multiline window titles to the UI.
            Some(NiriWindow {
                id,
                title: text(
                    title,
                    crate::features::window_control::MAX_WINDOW_TITLE_CHARS,
                ),
                application: text(
                    application,
                    crate::features::window_control::MAX_APPLICATION_CHARS,
                ),
                focused: value
                    .get("is_focused")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                workspace: value.get("workspace_id").and_then(Value::as_u64),
                logical,
            })
        })
        .take(128)
        .collect())
}

fn parse_workspaces(value: &Value) -> HashMap<u64, String> {
    let value = value.get("Workspaces").unwrap_or(value);
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|workspace| {
            Some((
                workspace.get("id")?.as_u64()?,
                workspace.get("output")?.as_str()?.to_owned(),
            ))
        })
        .collect()
}

fn parse_outputs(value: &Value) -> HashMap<String, Output> {
    let value = value.get("Outputs").unwrap_or(value);
    let Some(outputs) = value.as_object() else {
        return HashMap::new();
    };
    outputs
        .iter()
        .filter_map(|(name, value)| {
            let logical = value.get("logical")?;
            let rect = (
                i32_of(logical.get("x"))?,
                i32_of(logical.get("y"))?,
                u32_of(logical.get("width"))?,
                u32_of(logical.get("height"))?,
            );
            let scale = logical
                .get("scale")
                .and_then(Value::as_f64)
                .filter(|scale| scale.is_finite() && *scale > 0.0)
                .unwrap_or(1.0);
            Some((name.clone(), Output { rect, scale }))
        })
        .collect()
}

/// The window's physical client size, which is what the capture source and the
/// controller's resolution menu talk about.
fn physical_size(logical: (u32, u32), scale: f64) -> (u32, u32) {
    let edge = |value: u32| (f64::from(value) * scale).round() as u32;
    (edge(logical.0), edge(logical.1))
}

/// A fixed-size niri change is expressed in logical pixels and is a u16.
fn logical_edge(physical: u32, scale: f64) -> u16 {
    (f64::from(physical) / scale)
        .round()
        .clamp(1.0, f64::from(u16::MAX)) as u16
}

/// Keep the sizes a controller can actually request, add the current size, and
/// make the list stable so the menu order does not jump between refreshes.
fn normalize_sizes(sizes: &mut Vec<(u32, u32)>, current: (u32, u32)) {
    let valid = |(width, height): (u32, u32)| {
        (MIN_WINDOW_EDGE..=MAX_WINDOW_EDGE).contains(&width)
            && (MIN_WINDOW_EDGE..=MAX_WINDOW_EDGE).contains(&height)
    };
    sizes.retain(|&size| valid(size));
    if valid(current) {
        sizes.push(current);
    }
    sizes.sort_unstable();
    sizes.dedup();
    sizes.truncate(MAX_WINDOW_SIZES);
}

fn parse_niri(id: &str) -> Result<u64> {
    id.strip_prefix(NIRI_PREFIX)
        .context("not a niri window ID")?
        .parse::<u64>()
        .context("invalid niri window ID")
}

fn parse_x11(id: &str) -> Result<u32> {
    id.strip_prefix(X11_PREFIX)
        .context("not an X11 window ID")?
        .parse::<u32>()
        .context("invalid X11 window ID")
}

pub(crate) fn list() -> Result<Vec<WindowInfo>> {
    if std::env::var_os("NIRI_SOCKET").is_some() {
        match niri_list() {
            Ok(windows) => return Ok(windows),
            // A broken niri IPC is the real answer on a niri session; do not
            // mask it with the generic Wayland message below.
            Err(error) if crate::platform::linux::capture::wayland_session() => {
                return Err(error);
            }
            Err(error) => tracing::debug!(%error, "niri window inventory unavailable"),
        }
    }
    // X11 only sees XWayland clients on a Wayland session. Listing those as if
    // they were the whole desktop would hide every native window, so say what
    // is actually missing instead of returning a partial inventory.
    if crate::platform::linux::capture::wayland_session() {
        bail!("当前 Wayland 合成器没有窗口枚举接口（目前支持 niri）");
    }
    x11_list()
}

fn niri_list() -> Result<Vec<WindowInfo>> {
    let replies = ipc_many(&[json!("Windows"), json!("Workspaces"), json!("Outputs")])?;
    let windows = parse_windows(replies.first().context("niri Windows reply missing")?)?;
    let workspaces = parse_workspaces(replies.get(1).context("niri Workspaces reply missing")?);
    let outputs = parse_outputs(replies.get(2).context("niri Outputs reply missing")?);
    // One topology read for the whole inventory: the preset list is the mode
    // list of the monitor each window hangs on.
    let rects: Vec<_> = windows
        .iter()
        .map(|window| {
            window
                .workspace
                .and_then(|id| workspaces.get(&id))
                .and_then(|output| outputs.get(output))
                .map_or((0, 0, 0, 0), |output| output.rect)
        })
        .collect();
    let presets = crate::features::host::window_presets::for_windows(&rects);
    let mut rows: Vec<_> = windows
        .into_iter()
        .zip(presets)
        .map(|(window, mut sizes)| {
            let scale = output_scale(window.workspace, &workspaces, &outputs);
            let (width, height) = window
                .logical
                .map_or((0, 0), |logical| physical_size(logical, scale));
            // niri only accepts integer logical pixels. At a fractional scale a
            // monitor mode can round to a physical edge one pixel away, so list
            // the size the window can actually take, not the raw mode.
            sizes = sizes
                .into_iter()
                .map(|(mode_width, mode_height)| {
                    physical_size(
                        (
                            u32::from(logical_edge(mode_width, scale)),
                            u32::from(logical_edge(mode_height, scale)),
                        ),
                        scale,
                    )
                })
                .collect();
            normalize_sizes(&mut sizes, (width, height));
            WindowInfo {
                id: format!("{NIRI_PREFIX}{}", window.id),
                title: window.title,
                application: window.application,
                focused: window.focused,
                width,
                height,
                sizes,
            }
        })
        .collect();
    rows.sort_by_key(|window| !window.focused);
    Ok(rows)
}

fn niri_has_window(window: u64) -> Result<bool> {
    Ok(parse_windows(&ipc(json!("Windows"))?)?
        .iter()
        .any(|entry| entry.id == window))
}

fn output_scale(
    workspace: Option<u64>,
    workspaces: &HashMap<u64, String>,
    outputs: &HashMap<String, Output>,
) -> f64 {
    workspace
        .and_then(|id| workspaces.get(&id))
        .and_then(|output| outputs.get(output))
        .map_or(1.0, |output| output.scale)
}

fn niri_window_size(window: u64) -> Result<Option<(u32, u32)>> {
    let replies = ipc_many(&[json!("Windows"), json!("Workspaces"), json!("Outputs")])?;
    let windows = parse_windows(replies.first().context("niri Windows reply missing")?)?;
    let Some(entry) = windows.iter().find(|entry| entry.id == window) else {
        return Ok(None);
    };
    let workspaces = parse_workspaces(replies.get(1).context("niri Workspaces reply missing")?);
    let outputs = parse_outputs(replies.get(2).context("niri Outputs reply missing")?);
    let scale = output_scale(entry.workspace, &workspaces, &outputs);
    Ok(entry.logical.map(|logical| physical_size(logical, scale)))
}

fn accepted(actual: (u32, u32), width: u32, height: u32) -> bool {
    actual.0.abs_diff(width) <= RESIZE_TOLERANCE && actual.1.abs_diff(height) <= RESIZE_TOLERANCE
}

fn niri_focus(id: &str) -> Result<()> {
    let window = parse_niri(id)?;
    // Recheck the live inventory, so the caller cannot focus a stale or
    // arbitrary window that was not included in the current session.
    ensure!(niri_has_window(window)?, "window is no longer available");
    ipc(json!({"Action": {"FocusWindow": {"id": window}}}))?;
    Ok(())
}

fn niri_resize(id: &str, width: u32, height: u32) -> Result<()> {
    let window = parse_niri(id)?;
    let replies = ipc_many(&[json!("Windows"), json!("Workspaces"), json!("Outputs")])?;
    let windows = parse_windows(replies.first().context("niri Windows reply missing")?)?;
    let entry = windows
        .iter()
        .find(|entry| entry.id == window)
        .context("window is no longer available")?;
    let workspaces = parse_workspaces(replies.get(1).context("niri Workspaces reply missing")?);
    let outputs = parse_outputs(replies.get(2).context("niri Outputs reply missing")?);
    let scale = output_scale(entry.workspace, &workspaces, &outputs);
    // niri works in logical pixels; the controller's presets are physical
    // (the monitor's mode list), so convert at the window's output scale.
    let logical_width = logical_edge(width, scale);
    let logical_height = logical_edge(height, scale);
    ipc(json!({
        "Action": {
            "SetWindowWidth": {"id": window, "change": {"SetFixed": logical_width}}
        }
    }))?;
    ipc(json!({
        "Action": {
            "SetWindowHeight": {"id": window, "change": {"SetFixed": logical_height}}
        }
    }))?;
    // The layout may only offer its own grid (a column width, a full-height
    // tile). Wait for the committed size and report that size, never the
    // requested one when they differ.
    let mut actual = None;
    for _ in 0..NIRI_RESIZE_POLLS {
        std::thread::sleep(NIRI_RESIZE_SETTLE);
        actual = niri_window_size(window)?;
        if actual.is_some_and(|size| accepted(size, width, height)) {
            return Ok(());
        }
    }
    match actual {
        Some((actual_width, actual_height)) => {
            bail!("窗口管理器没有接受该尺寸（当前 {actual_width} × {actual_height}）")
        }
        None => bail!("窗口在调整尺寸时关闭了"),
    }
}

fn x11_list() -> Result<Vec<WindowInfo>> {
    let windows = x11_window::list()?;
    let rects: Vec<_> = windows
        .iter()
        .map(|window| (window.left, window.top, window.width, window.height))
        .collect();
    let presets = crate::features::host::window_presets::for_windows(&rects);
    let focused = x11_window::focused_xid();
    Ok(windows
        .into_iter()
        .zip(presets)
        .map(|(window, mut sizes)| {
            let current = (window.width, window.height);
            normalize_sizes(&mut sizes, current);
            WindowInfo {
                id: x11_window::identity(window.xid),
                title: window.title,
                application: window.class,
                focused: focused == Some(window.xid),
                width: current.0,
                height: current.1,
                sizes,
            }
        })
        .collect())
}

fn x11_focus(id: &str) -> Result<()> {
    let xid = parse_x11(id)?;
    ensure!(
        x11_window::list()?.iter().any(|window| window.xid == xid),
        "window is no longer available"
    );
    x11_window::focus_xid(xid)
}

fn x11_resize(id: &str, width: u32, height: u32) -> Result<()> {
    let xid = parse_x11(id)?;
    ensure!(
        x11_window::list()?.iter().any(|window| window.xid == xid),
        "window is no longer available"
    );
    x11_window::resize_xid(xid, width, height)
}

pub(crate) fn focus(id: &str) -> Result<()> {
    if id.starts_with(NIRI_PREFIX) {
        niri_focus(id)
    } else if id.starts_with(X11_PREFIX) {
        x11_focus(id)
    } else {
        bail!("unknown window ID")
    }
}

pub(crate) fn resize(id: &str, width: u32, height: u32) -> Result<()> {
    if id.starts_with(NIRI_PREFIX) {
        niri_resize(id, width, height)
    } else if id.starts_with(X11_PREFIX) {
        x11_resize(id, width, height)
    } else {
        bail!("unknown window ID")
    }
}

/// niri 的浮动窗口尺寸由客户端给（映射时发 0×0 configure），但客户端自己
/// 没有协议请求"把我在合成器里改成多大"——只能在映射后走 niri 的 IPC。
/// 控制中心用它把记住的页面大小收回来（`height` 已含自绘标题栏）。
///
/// 平铺的窗口不动：那一列多宽、多高归布局管，客户端去抢只会让分栏乱掉。
pub(crate) fn resize_own_window(pid: u32, title: &str, width: u32, height: u32) -> Result<()> {
    ensure!(
        width <= u32::from(u16::MAX) && height <= u32::from(u16::MAX),
        "窗口尺寸超出范围"
    );
    // 窗口建出来到 niri 列出来之间有一小段路；值得等，但不值得等到卡住启动。
    let deadline = Instant::now() + Duration::from_millis(800);
    let id = loop {
        if let Some(id) = own_floating_window(&ipc(json!("Windows"))?, pid, title) {
            break id;
        }
        ensure!(Instant::now() < deadline, "窗口还没有出现在 niri 里");
        std::thread::sleep(Duration::from_millis(50));
    };
    ipc_many(&[
        json!({"Action": {"SetWindowWidth": {"id": id, "change": {"SetFixed": width as u16}}}}),
        json!({"Action": {"SetWindowHeight": {"id": id, "change": {"SetFixed": height as u16}}}}),
    ])?;
    Ok(())
}

fn own_floating_window(reply: &Value, pid: u32, title: &str) -> Option<u64> {
    let windows = reply
        .get("Windows")
        .and_then(Value::as_array)
        .or_else(|| reply.as_array())?;
    windows
        .iter()
        .find(|window| {
            window.get("pid").and_then(Value::as_u64) == Some(u64::from(pid))
                && window.get("title").and_then(Value::as_str) == Some(title)
                && window.get("is_floating").and_then(Value::as_bool) == Some(true)
        })
        .and_then(|window| window.get("id").and_then(Value::as_u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn niri_window_inventory_parses_optional_titles_and_ids() {
        let items = parse_windows(&json!({"Windows": [
            {"id": 42, "app_id": "foot", "title": "Terminal", "is_focused": true,
             "workspace_id": 7, "layout": {"window_size": [800, 600]}},
            {"id": 43, "app_id": null, "title": null, "is_focused": false}
        ]}))
        .unwrap();
        assert_eq!(items[0].id, 42);
        assert_eq!(items[0].title, "Terminal");
        assert_eq!(items[0].logical, Some((800, 600)));
        assert_eq!(items[0].workspace, Some(7));
        assert!(items[0].focused);
        assert_eq!(items[1].title, "");
        assert_eq!(items[1].logical, None);
    }

    #[test]
    fn rejects_unknown_window_shapes() {
        assert!(parse_windows(&json!({"Outputs": []})).is_err());
    }

    #[test]
    fn workspaces_map_windows_to_their_output_and_scale() {
        // niri wraps the reply data in the variant name, as it does for
        // Windows; the parser has to accept that shape.
        let outputs = parse_outputs(&json!({"Outputs": {
            "eDP-1": {"logical": {"x": 0, "y": 1920, "width": 1706, "height": 1066,
                                  "scale": 1.5, "transform": "Normal"}},
            "DP-1": {"logical": {"x": 209, "y": 0, "width": 1200, "height": 1920,
                                 "scale": 1.0, "transform": "90"}}
        }}));
        let workspaces = parse_workspaces(&json!({"Workspaces": [
            {"id": 7, "output": "eDP-1"},
            {"id": 8, "output": "DP-1"}
        ]}));
        assert_eq!(workspaces.get(&7).map(String::as_str), Some("eDP-1"));
        assert_eq!(outputs["eDP-1"].scale, 1.5);
        assert_eq!(outputs["eDP-1"].rect, (0, 1920, 1706, 1066));
        assert_eq!(outputs["DP-1"].rect, (209, 0, 1200, 1920));
    }

    #[test]
    fn logical_and_physical_sizes_convert_at_the_output_scale() {
        assert_eq!(physical_size((1365, 1027), 1.5), (2048, 1541));
        assert_eq!(logical_edge(1920, 1.5), 1280);
        assert_eq!(logical_edge(1080, 1.5), 720);
        assert_eq!(logical_edge(1920, 1.0), 1920);
    }

    #[test]
    fn sizes_keep_the_requestable_range_and_include_the_current_one() {
        let mut sizes = vec![
            (10, 10),
            (MAX_WINDOW_EDGE + 1, 600),
            (1920, 1080),
            (1920, 1080),
        ];
        normalize_sizes(&mut sizes, (800, 600));
        assert_eq!(sizes, vec![(800, 600), (1920, 1080)]);
        // A current size outside the request range is still not a preset.
        let mut sizes = Vec::new();
        normalize_sizes(&mut sizes, (10, 10));
        assert!(sizes.is_empty());
    }

    #[test]
    fn ids_must_name_their_backend() {
        assert_eq!(parse_niri("niri:42").unwrap(), 42);
        assert!(parse_niri("x11-window/42").is_err());
        assert_eq!(parse_x11("x11-window/42").unwrap(), 42);
        assert!(parse_x11("niri:42").is_err());
        assert!(resize("win:1", 800, 600).is_err());
        assert!(focus("win:1").is_err());
    }

    /// Needs a running niri session with kitty on PATH:
    /// cargo test --lib platform::linux::window_control::tests::niri_resize
    /// -- --ignored --nocapture
    #[test]
    #[ignore = "needs a niri session and kitty on PATH"]
    fn niri_resize_actually_changes_a_real_window() {
        use std::process::Command;
        use std::time::Instant;

        const TITLE: &str = "OUUYC-RESIZE-SELFTEST";
        struct Close(u64);
        impl Drop for Close {
            fn drop(&mut self) {
                let _ = Command::new("niri")
                    .args(["msg", "action", "close-window", "--id", &self.0.to_string()])
                    .status();
            }
        }

        let status = Command::new("niri")
            .args([
                "msg", "action", "spawn", "--", "kitty", "--hold", "--title", TITLE,
            ])
            .status()
            .expect("run niri msg");
        assert!(status.success(), "niri refused to spawn the scratch window");
        let deadline = Instant::now() + Duration::from_secs(5);
        let window = loop {
            if let Ok(rows) = list()
                && let Some(row) = rows.into_iter().find(|row| row.title == TITLE)
            {
                break row;
            }
            assert!(Instant::now() < deadline, "scratch window did not appear");
            std::thread::sleep(Duration::from_millis(100));
        };
        let id = window.id.clone();
        let raw = parse_niri(&id).unwrap();
        let _close = Close(raw);
        let target = window
            .sizes
            .iter()
            .copied()
            .find(|&(width, height)| {
                width >= 640 && (width, height) != (window.width, window.height)
            })
            .expect("the scratch window advertises no usable preset");
        resize(&id, target.0, target.1).expect("resize was rejected");
        let after = list()
            .unwrap()
            .into_iter()
            .find(|row| row.id == id)
            .expect("scratch window vanished");
        assert!(
            accepted((after.width, after.height), target.0, target.1),
            "expected {target:?}, got {}x{}",
            after.width,
            after.height
        );
    }

    /// Needs an X11 display with a mapped test window, for example:
    /// Xvfb :99 & DISPLAY=:99 xmessage -title OUUYC-X11-TEST hi &
    /// DISPLAY=:99 WAYLAND_DISPLAY= NIRI_SOCKET= cargo test --lib
    /// platform::linux::window_control::tests::x11_resize -- --ignored --nocapture
    #[test]
    #[ignore = "needs an X11 display and a mapped test window"]
    fn x11_resize_changes_a_real_window() {
        let windows = list().unwrap();
        let window = windows
            .iter()
            .find(|window| window.title.contains("OUUYC-X11-TEST"))
            .expect("no OUUYC-X11-TEST window in the inventory");
        let id = window.id.clone();
        let target = (640, 480);
        resize(&id, target.0, target.1).expect("resize was rejected");
        let after = list()
            .unwrap()
            .into_iter()
            .find(|row| row.id == id)
            .expect("test window vanished");
        assert_eq!((after.width, after.height), target);
        focus(&id).expect("focus was rejected");
    }

    /// Needs a running niri session with windows:
    /// cargo test --lib platform::linux::window_control::tests::niri_inventory
    /// -- --ignored --nocapture
    #[test]
    #[ignore = "needs a niri session with at least one mapped window"]
    fn niri_inventory_reports_physical_sizes_and_presets() {
        let windows = list().unwrap();
        assert!(!windows.is_empty(), "the niri session has no windows");
        for window in &windows {
            assert!(window.id.starts_with(NIRI_PREFIX));
            assert!(window.width <= MAX_WINDOW_EDGE);
            assert!(window.height <= MAX_WINDOW_EDGE);
            assert!(window.sizes.iter().all(|(width, height)| {
                (MIN_WINDOW_EDGE..=MAX_WINDOW_EDGE).contains(width)
                    && (MIN_WINDOW_EDGE..=MAX_WINDOW_EDGE).contains(height)
            }));
        }
        for window in &windows {
            println!(
                "{} {}x{} sizes={:?}",
                window.id, window.width, window.height, window.sizes
            );
        }
    }
}
