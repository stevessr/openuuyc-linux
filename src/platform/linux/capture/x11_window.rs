//! Waypipe 风格的窗口级采集（X11）：一个应用窗口就是一块"屏幕"。
//!
//! Xorg 会话下用 XComposite 的 NameWindowPixmap 直接读窗口自己的缓冲区：
//! 不含窗口管理器装饰、不含遮挡在它上面的其他窗口，窗口移动时不重采桌面。
//! 窗口作为普通 `Screen` 条目进入屏幕目录，现有的按屏视频轨、切屏与输入
//! 换算原样复用，主控与 PICO 端不需要任何协议改动。
//!
//! Wayland 会话没有免授权的窗口抓取协议（wlr-screencopy 只有整屏），
//! 这里明确不支持；XDG 门户的窗口投射留作后续路径。
use super::{Screen, SourceGone, WINDOW_IDENTITY_PREFIX};
use anyhow::{Context, Result, bail, ensure};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use x11rb::connection::Connection as _;
use x11rb::protocol::composite::{self, ConnectionExt as _};
use x11rb::protocol::shm::ConnectionExt as _;
use x11rb::protocol::xfixes::ConnectionExt as _;
use x11rb::protocol::xproto::{
    self, ConfigureWindowAux, ConnectionExt as _, Pixmap, Window,
};
use x11rb::rust_connection::RustConnection;

/// 目录里最多同时列出的窗口数；输入几何整体上限是 32 块屏。
const WINDOW_LIMIT: usize = 16;

/// 一个可采集的顶层窗口。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WindowInfo {
    pub xid: u32,
    pub title: String,
    pub class: String,
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
}

pub(crate) fn identity(xid: u32) -> String {
    format!("{WINDOW_IDENTITY_PREFIX}{xid}")
}
fn parse_xid(identity: &str) -> Result<u32> {
    identity
        .strip_prefix(WINDOW_IDENTITY_PREFIX)
        .context("窗口标识缺少前缀")?
        .parse::<u32>()
        .context("窗口标识不是有效的 X 窗口 ID")
}

/// 进程内的 id ↔ xid 对照；目录刷新时登记，输入换算按 id 反查。
fn reverse() -> &'static Mutex<HashMap<i32, u32>> {
    static REVERSE: OnceLock<Mutex<HashMap<i32, u32>>> = OnceLock::new();
    REVERSE.get_or_init(Default::default)
}
/// 每个窗口最近一次看到的桌面矩形；采集循环每帧更新，输入注入据此换算，
/// 不必为一次指针移动重连 X。
fn geometry_cache() -> &'static Mutex<HashMap<u32, (i32, i32, u32, u32)>> {
    static CACHE: OnceLock<Mutex<HashMap<u32, (i32, i32, u32, u32)>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}
fn remember(info: &WindowInfo, id: i32) {
    lock(reverse()).insert(id, info.xid);
    lock(geometry_cache()).insert(info.xid, (info.left, info.top, info.width, info.height));
}

fn lock<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value.lock().unwrap_or_else(|e| e.into_inner())
}

fn connect() -> Result<(RustConnection, usize)> {
    ensure!(
        !super::wayland_session(),
        "Wayland 会话没有免授权的窗口抓取协议"
    );
    crate::platform::linux::x11_connection::connect().context("连接 X11 显示失败")
}

/// 查询一个窗口当前在桌面上的矩形（客户区内容，不含 WM 装饰）。
fn geometry(
    connection: &RustConnection,
    root: Window,
    window: Window,
) -> Result<(i32, i32, u32, u32)> {
    let reply = match connection.get_geometry(window)?.reply() {
        Ok(reply) => reply,
        // 窗口已销毁或连接失效：走"源已消失"的既有恢复路径。
        Err(_) => return Err(SourceGone.into()),
    };
    let translate = match connection.translate_coordinates(window, root, 0, 0)?.reply() {
        Ok(reply) => reply,
        Err(_) => return Err(SourceGone.into()),
    };
    Ok((
        i32::from(translate.dst_x),
        i32::from(translate.dst_y),
        u32::from(reply.width),
        u32::from(reply.height),
    ))
}

fn intern_atom(connection: &RustConnection, name: &str) -> Option<u32> {
    connection
        .intern_atom(true, name.as_bytes())
        .ok()?
        .reply()
        .ok()
        .filter(|reply| reply.atom != x11rb::NONE)
        .map(|reply| reply.atom)
}

/// 先 EWMH 的 UTF-8 标题，再回退经典 WM_NAME；读不到就交给调用方兜底。
fn property_string(connection: &RustConnection, window: Window, atom: u32) -> Option<String> {
    let reply = connection
        .get_property(false, window, atom, xproto::AtomEnum::ANY, 0, 8192)
        .ok()?
        .reply()
        .ok()?;
    let text = String::from_utf8_lossy(&reply.value);
    let cleaned: String = text.chars().filter(|c| !c.is_control()).collect();
    let trimmed = cleaned.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn describe(connection: &RustConnection, window: Window) -> (String, String) {
    let net_name = intern_atom(connection, "_NET_WM_NAME");
    let wm_name = intern_atom(connection, "WM_NAME");
    let wm_class = intern_atom(connection, "WM_CLASS");
    let title = net_name
        .and_then(|atom| property_string(connection, window, atom))
        .or_else(|| wm_name.and_then(|atom| property_string(connection, window, atom)))
        .unwrap_or_default();
    let class = wm_class
        .and_then(|atom| property_string(connection, window, atom))
        .map(|value| {
            // WM_CLASS 是 "实例\0类别\0"；后一段更像应用名。
            value
                .split('\0')
                .last()
                .unwrap_or(&value)
                .trim()
                .to_owned()
        })
        .unwrap_or_default();
    (title, class)
}

fn own_pid(connection: &RustConnection, window: Window) -> Option<u32> {
    let atom = intern_atom(connection, "_NET_WM_PID")?;
    let reply = connection
        .get_property(false, window, atom, xproto::AtomEnum::CARDINAL, 0, 1)
        .ok()?
        .reply()
        .ok()?;
    let value = reply.value.as_slice().chunks_exact(4).next()?;
    Some(u32::from_le_bytes(value.try_into().ok()?))
}

/// EWMH marks for windows a window manager keeps floating above the tiling
/// layout. X11 has no single "floating" property, so the standard floating
/// window types plus always-on-top / modal / skip-taskbar states and transient
/// dialogs stand in for it.
struct FloatingMarkers {
    window_types: Option<u32>,
    states: Option<u32>,
    transient_for: Option<u32>,
    floating_types: Vec<u32>,
    floating_states: Vec<u32>,
}

fn floating_markers(connection: &RustConnection) -> FloatingMarkers {
    let window_types = intern_atom(connection, "_NET_WM_WINDOW_TYPE");
    let states = intern_atom(connection, "_NET_WM_STATE");
    let transient_for = intern_atom(connection, "WM_TRANSIENT_FOR");
    let mut intern = |name: &str| intern_atom(connection, name);
    let floating_types = [
        "_NET_WM_WINDOW_TYPE_DESKTOP",
        "_NET_WM_WINDOW_TYPE_DOCK",
        "_NET_WM_WINDOW_TYPE_TOOLBAR",
        "_NET_WM_WINDOW_TYPE_MENU",
        "_NET_WM_WINDOW_TYPE_UTILITY",
        "_NET_WM_WINDOW_TYPE_SPLASH",
        "_NET_WM_WINDOW_TYPE_DIALOG",
        "_NET_WM_WINDOW_TYPE_DROPDOWN_MENU",
        "_NET_WM_WINDOW_TYPE_POPUP_MENU",
        "_NET_WM_WINDOW_TYPE_TOOLTIP",
        "_NET_WM_WINDOW_TYPE_NOTIFICATION",
        "_NET_WM_WINDOW_TYPE_COMBO",
        "_NET_WM_WINDOW_TYPE_DND",
    ]
    .into_iter()
    .filter_map(&mut intern)
    .collect();
    let floating_states = [
        "_NET_WM_STATE_MODAL",
        "_NET_WM_STATE_ABOVE",
        "_NET_WM_STATE_STAYS_ON_TOP",
        "_NET_WM_STATE_SKIP_TASKBAR",
        "_NET_WM_STATE_SKIP_PAGER",
    ]
    .into_iter()
    .filter_map(&mut intern)
    .collect();
    FloatingMarkers {
        window_types,
        states,
        transient_for,
        floating_types,
        floating_states,
    }
}

fn property_u32s(connection: &RustConnection, window: Window, atom: u32, limit: u32) -> Vec<u32> {
    let Some(reply) = connection
        .get_property(false, window, atom, xproto::AtomEnum::ANY, 0, limit)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
    else {
        return Vec::new();
    };
    if reply.format != 32 {
        return Vec::new();
    }
    reply
        .value
        .chunks_exact(4)
        .filter_map(|chunk| {
            let bytes: [u8; 4] = chunk.try_into().ok()?;
            Some(u32::from_le_bytes(bytes))
        })
        .collect()
}

fn floating_from_properties(
    window_types: &[u32],
    states: &[u32],
    transient: bool,
    markers: &FloatingMarkers,
) -> bool {
    transient
        || window_types
            .iter()
            .any(|atom| markers.floating_types.contains(atom))
        || states
            .iter()
            .any(|atom| markers.floating_states.contains(atom))
}

fn is_floating(connection: &RustConnection, window: Window, markers: &FloatingMarkers) -> bool {
    let transient = markers.transient_for.is_some_and(|atom| {
        property_u32s(connection, window, atom, 1)
            .first()
            .is_some_and(|&owner| owner != 0)
    });
    if transient {
        return true;
    }
    let types = markers
        .window_types
        .map(|atom| property_u32s(connection, window, atom, 64))
        .unwrap_or_default();
    let states = markers
        .states
        .map(|atom| property_u32s(connection, window, atom, 64))
        .unwrap_or_default();
    floating_from_properties(&types, &states, false, markers)
}

/// 枚举当前可见的顶层窗口，栈顶优先。
pub(crate) fn list() -> Result<Vec<WindowInfo>> {
    let (connection, index) = connect()?;
    let setup = connection.setup();
    let root = setup.roots.get(index).context("X11 缺少根窗口")?.root;
    let tree = connection
        .query_tree(root)?
        .reply()
        .context("读取 X 窗口树失败")?;
    let self_pid = std::process::id();
    let floating_rules = crate::features::host::window_device::exclude_floating_windows()
        .then(|| floating_markers(&connection));
    let mut found = Vec::new();
    // query_tree 自底向上；反过来就是栈顶优先。
    for window in tree.children.iter().rev() {
        if found.len() >= WINDOW_LIMIT {
            break;
        }
        let attr = match connection.get_window_attributes(*window)?.reply() {
            Ok(attr) => attr,
            Err(_) => continue,
        };
        if attr.map_state != xproto::MapState::VIEWABLE || attr.override_redirect {
            continue;
        }
        if own_pid(&connection, *window) == Some(self_pid) {
            continue;
        }
        let (left, top, width, height) = match geometry(&connection, root, *window) {
            Ok(rect) => rect,
            Err(_) => continue,
        };
        // 过滤掉通知气泡之类的极小窗口；下限由被控设置「最小窗口尺寸」决定。
        if !crate::features::host::window_device::admits(width, height) {
            continue;
        }
        if let Some(markers) = &floating_rules
            && is_floating(&connection, *window, markers)
        {
            continue;
        }
        let (title, class) = describe(&connection, *window);
        if title.is_empty() && class.is_empty() {
            continue;
        }
        if class.contains("openuuyc") || class.contains("OpenUUYC") {
            continue;
        }
        found.push(WindowInfo {
            xid: *window,
            title: if title.is_empty() {
                format!("窗口 {}", *window)
            } else {
                title
            },
            class,
            left,
            top,
            width,
            height,
        });
    }
    Ok(found)
}

/// 窗口清单按协议目录的 `Screen` 形态交给上层；identity 决定协议 ID，
/// 同一窗口在本进程内保持稳定。
pub(crate) fn screens() -> Result<Vec<Screen>> {
    let mut screens = Vec::new();
    let monitors = crate::platform::linux::display::topology::Topology::query(true)
        .map(|t| {
            t.monitors()
                .into_iter()
                .map(|m| crate::platform::DiagnosticDisplay {
                    name: m.name,
                    left: m.left,
                    top: m.top,
                    width: m.width,
                    height: m.height,
                    refresh_hz: m.hz.filter(|&hz| hz > 0),
                    primary: m.primary,
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    for info in list()? {
        let id = match crate::media::capture::source_id(&identity(info.xid)) {
            Ok(id) => id,
            Err(_) => break,
        };
        remember(&info, id);
        // 帧率按窗口所在的屏幕报（把窗口中心套进输出矩形里挑一块），
        // 不是写死的 60：144Hz 屏上的窗口在目录里就是 144。挑不到输出时
        // 才退回 60。
        let fps = crate::platform::monitor_for_window(
            (info.left, info.top, info.width, info.height),
            &monitors,
        )
        .and_then(|m| m.refresh_hz)
        .unwrap_or(60)
        .max(1);
        screens.push(Screen {
            id,
            device_name: format!("win-{}", info.xid),
            display_name: info.title,
            width: info.width,
            height: info.height,
            left: info.left,
            top: info.top,
            primary: false,
            fps,
            dpi_scale: None,
            hdr: false,
            adapter: 0,
            render_adapter: None,
            identity: Some(identity(info.xid)),
        });
    }
    Ok(screens)
}

/// 重新查询一个窗口源：几何与标题可能都变了；窗口没了报 SourceGone。
pub(crate) fn refresh(selected: &Screen) -> Result<Screen> {
    let identity = selected
        .identity
        .as_deref()
        .context("窗口源缺少身份标识")?;
    let xid = parse_xid(identity)?;
    let (connection, index) = connect()?;
    let root = connection
        .setup()
        .roots
        .get(index)
        .context("X11 缺少根窗口")?
        .root;
    let window = Window::from(xid);
    let (left, top, width, height) = geometry(&connection, root, window)?;
    lock(geometry_cache()).insert(xid, (left, top, width, height));
    let title = {
        let (title, _) = describe(&connection, window);
        (!title.is_empty()).then_some(title)
    };
    Ok(Screen {
        id: selected.id,
        device_name: selected.device_name.clone(),
        display_name: title.unwrap_or_else(|| selected.display_name.clone()),
        width,
        height,
        left,
        top,
        primary: false,
        fps: selected.fps,
        dpi_scale: None,
        hdr: false,
        adapter: 0,
        render_adapter: None,
        identity: selected.identity.clone(),
    })
}

/// 输入注入按 id 找窗口时用它判断这是不是窗口源。
pub(crate) fn knows(id: i32) -> bool {
    lock(reverse()).contains_key(&id)
}

/// EWMH 的调整尺寸请求：交给窗口管理器按它自己的网格/最小尺寸约束去改，
/// 而不是直接 ConfigureWindow 把客户区和窗口管理器装饰拆对。没有 EWMH 支持
/// 的窗口管理器不认这条消息，调用方可以退回直接改。
const NET_MOVERESIZE_WINDOW: &str = "_NET_MOVERESIZE_WINDOW";
const NET_ACTIVE_WINDOW: &str = "_NET_ACTIVE_WINDOW";
/// WM_SIZE_HINTS 的 StaticGravity：客户区左上角不动，只改尺寸。
const STATIC_GRAVITY: u32 = 10;
/// EWMH 的源指示：1 = 应用发起。
const SOURCE_APPLICATION: u32 = 1;
/// _NET_MOVERESIZE_WINDOW 的 data.l[0] 标志位：第 8..11 位是 X/Y/宽/高，
/// 也就是 0x100/0x200/0x400/0x800；只请求宽高，不要顺手把窗口挪到别处。
const EWMH_WIDTH: u32 = 0x400;
const EWMH_HEIGHT: u32 = 0x800;
/// 改尺寸之后等窗口管理器/客户端提交新几何的时间。窗口管理器可能只接受
/// 自己的网格，所以要按实际结果判断，而不是假定请求成功。
const RESIZE_SETTLE: Duration = Duration::from_millis(50);
const RESIZE_POLLS: usize = 6;

fn wait_for_size(
    connection: &RustConnection,
    root: Window,
    window: Window,
    width: u32,
    height: u32,
) -> bool {
    for _ in 0..RESIZE_POLLS {
        std::thread::sleep(RESIZE_SETTLE);
        if let Ok((_, _, actual_width, actual_height)) = geometry(connection, root, window)
            && (actual_width, actual_height) == (width, height)
        {
            return true;
        }
    }
    false
}

/// 按 X 窗口 ID 改客户区尺寸。先走 EWMH，让窗口管理器应用它自己的约束；
/// 窗口管理器把 EWMH 的宽高当窗口框（含装饰）时客户区会差一圈，或者它根本
/// 不认这条消息，于是再直接 ConfigureWindow 一次。两次都按实际几何确认，
/// 最终没到目标尺寸就明确报错，不假装成功。
pub(crate) fn resize_xid(xid: u32, width: u32, height: u32) -> Result<()> {
    let (connection, index) = connect()?;
    let root = connection
        .setup()
        .roots
        .get(index)
        .context("X11 缺少根窗口")?
        .root;
    let window = Window::from(xid);
    let (_, _, before_width, before_height) = geometry(&connection, root, window)?;
    if (before_width, before_height) == (width, height) {
        return Ok(());
    }
    // 先试 EWMH 的 moveresize：标志位 0x400 = 宽、0x800 = 高、源指示 1 =
    // 程序发起；StaticGravity 让客户区左上角保持不动。
    if let Some(atom) = intern_atom(&connection, NET_MOVERESIZE_WINDOW) {
        let data: [u32; 5] = [
            STATIC_GRAVITY | EWMH_WIDTH | EWMH_HEIGHT | (SOURCE_APPLICATION << 12),
            0,
            0,
            width,
            height,
        ];
        let event = xproto::ClientMessageEvent::new(32, window, atom, data);
        connection
            .send_event(
                false,
                root,
                xproto::EventMask::SUBSTRUCTURE_REDIRECT | xproto::EventMask::SUBSTRUCTURE_NOTIFY,
                event,
            )?
            .check()?;
        connection.flush()?;
        if wait_for_size(&connection, root, window, width, height) {
            return Ok(());
        }
    }
    // 退回直接 ConfigureWindow：只改尺寸，位置不动。
    let values = ConfigureWindowAux::new()
        .width(u32::from(width))
        .height(u32::from(height));
    connection.configure_window(window, &values)?.check()?;
    connection.flush()?;
    if wait_for_size(&connection, root, window, width, height) {
        return Ok(());
    }
    let (_, _, actual_width, actual_height) = geometry(&connection, root, window)?;
    bail!("窗口管理器没有接受该尺寸（当前 {actual_width} × {actual_height}）")
}

/// 把窗口切到前台：EWMH 的 _NET_ACTIVE_WINDOW，再加一次 X 焦点兜底。窗口
/// 管理器可以拒绝激活（焦点窃取策略），这里不绕过它。
pub(crate) fn focus_xid(xid: u32) -> Result<()> {
    let (connection, index) = connect()?;
    let root = connection
        .setup()
        .roots
        .get(index)
        .context("X11 缺少根窗口")?
        .root;
    let window = Window::from(xid);
    let attributes = connection
        .get_window_attributes(window)?
        .reply()
        .map_err(|_| SourceGone)?;
    ensure!(
        attributes.map_state == xproto::MapState::VIEWABLE,
        "窗口当前不可见"
    );
    if let Some(atom) = intern_atom(&connection, NET_ACTIVE_WINDOW) {
        let data: [u32; 5] = [SOURCE_APPLICATION, x11rb::CURRENT_TIME, 0, 0, 0];
        let event = xproto::ClientMessageEvent::new(32, window, atom, data);
        connection
            .send_event(
                false,
                root,
                xproto::EventMask::SUBSTRUCTURE_REDIRECT | xproto::EventMask::SUBSTRUCTURE_NOTIFY,
                event,
            )?
            .check()?;
    }
    connection
        .set_input_focus(xproto::InputFocus::PARENT, window, x11rb::CURRENT_TIME)?
        .check()?;
    connection.flush()?;
    Ok(())
}

/// 当前有 X 焦点的窗口；枚举时用来标出 focused 行。
pub(crate) fn focused_xid() -> Option<u32> {
    let (connection, _) = connect().ok()?;
    let reply = connection.get_input_focus().ok()?.reply().ok()?;
    Some(reply.focus)
}

/// 窗口源当前在桌面上的矩形（输入注入换算用）；非窗口 ID 返回 None。
pub(crate) fn live_rect(id: i32) -> Option<(i32, i32, u32, u32)> {
    let xid = *lock(reverse()).get(&id)?;
    let rect = *lock(geometry_cache()).get(&xid)?;
    // 保证宽高加进原点不会溢出，调用方可以直接当半开矩形用。
    let (left, top, width, height) = rect;
    left.checked_add(i32::try_from(width).ok()?)?;
    top.checked_add(i32::try_from(height).ok()?)?;
    Some(rect)
}

enum Reader {
    Shm(super::x11::Segment),
    Plain,
}

/// 一个窗口的持续采集。窗口缩放后 X 会换一块 backing pixmap，
/// 旧的 Named pixmap 随之失效，因此每次抓取先对尺寸、失败后重命名一次。
pub(crate) struct Grab {
    connection: RustConnection,
    root: Window,
    window: Window,
    pixmap: Option<Pixmap>,
    named_size: (u32, u32),
    reader: Reader,
    plain: Vec<u8>,
    length: usize,
    cursor_available: bool,
    xid: u32,
    /// 上一次抓到的画面（原始尺寸 + 像素），静止窗口去重用。
    last: Option<(u32, u32, Vec<u8>)>,
}

impl Grab {
    pub(crate) fn open(screen: &Screen) -> Result<Self> {
        let identity = screen.identity.as_deref().context("窗口源缺少身份标识")?;
        let xid = parse_xid(identity)?;
        let (connection, index) = connect()?;
        let root = connection
            .setup()
            .roots
            .get(index)
            .context("X11 缺少根窗口")?
            .root;
        // NameWindowPixmap 要求先初始化 Composite 扩展版本。
        connection
            .composite_query_version(0, 4)?
            .reply()
            .context("初始化 XComposite 失败")?;
        // NameWindowPixmap 只认已被重定向的窗口（服务器端 GetCompWindow
        // 为空即报 Match）：没有合成器的 Xorg 会话里窗口默认不被重定向，
        // 所以这里自己以 Automatic 方式重定向一次；服务器按客户端引用
        // 计数，与已有合成器的 Manual 重定向不冲突，Drop 时撤销。
        connection
            .composite_redirect_window(Window::from(xid), composite::Redirect::AUTOMATIC)?
            .check()
            .context("重定向窗口失败（Composite 重定向被拒绝）")?;
        let cursor_available = connection
            .xfixes_query_version(4, 0)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some();
        let mut grab = Self {
            connection,
            root,
            window: Window::from(xid),
            pixmap: None,
            named_size: (0, 0),
            reader: Reader::Plain,
            plain: Vec::new(),
            length: 0,
            cursor_available,
            xid,
            last: None,
        };
        grab.name_pixmap().context("读取窗口缓冲失败")?;
        Ok(grab)
    }

    pub(crate) fn name(&self) -> &'static str {
        "X11 窗口"
    }

    /// 拉取式抓取：每次抓一张并与上一次比较，静止窗口等到变化或超时。
    /// 返回 Some(缓冲尺寸) 表示有新画面。
    pub(crate) fn next(&mut self, cursor: bool, timeout: Duration) -> Result<Option<(u32, u32)>> {
        let deadline = Instant::now() + timeout;
        loop {
            let (width, height) = self.grab(cursor)?;
            let image = self.pixels().to_vec();
            let changed = self
                .last
                .as_ref()
                .is_none_or(|(last_width, last_height, last)| {
                    *last_width != width
                        || *last_height != height
                        || last.as_slice() != image.as_slice()
                });
            if changed {
                self.last = Some((width, height, image));
                return Ok(Some((width, height)));
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(None);
            }
            std::thread::sleep((deadline - now).min(Duration::from_millis(8)));
        }
    }

    /// 让 `pixmap` 指向窗口当前的 backing pixmap。
    fn name_pixmap(&mut self) -> Result<()> {
        let pixmap = self.connection.generate_id()?;
        self.connection
            .composite_name_window_pixmap(self.window, pixmap)?
            .check()
            .context("命名窗口缓冲失败（窗口可能已关闭）")?;
        let (left, top, width, height) = geometry(&self.connection, self.root, self.window)?;
        lock(geometry_cache()).insert(self.xid, (left, top, width, height));
        let size = (width, height);
        let needed = width as usize * height as usize * 4;
        let enough = matches!(&self.reader, Reader::Shm(segment) if segment.capacity() >= needed);
        if !enough {
            match super::x11::Segment::new(&self.connection, needed) {
                Ok(segment) => self.reader = Reader::Shm(segment),
                // 共享内存不可用时退回普通 GetImage，路径与整屏采集一致。
                Err(error) => {
                    tracing::debug!(error = %format!("{error:#}"), "MIT-SHM 不可用，改用普通 GetImage");
                    self.reader = Reader::Plain;
                }
            }
        }
        self.pixmap = Some(pixmap);
        self.named_size = size;
        self.length = 0;
        Ok(())
    }

    /// 读取窗口当前画面。窗口在这之后关闭时，下一次调用报 SourceGone。
    pub(crate) fn grab(&mut self, cursor: bool) -> Result<(u32, u32)> {
        if let Err(error) = self.grab_once(cursor) {
            // 窗口缩放会让旧的 Named pixmap 失效；重命名一次再试。
            tracing::debug!(error = %format!("{error:#}"), "窗口抓取失败，重新命名窗口缓冲");
            self.name_pixmap()?;
            self.grab_once(cursor)?;
        }
        Ok(self.named_size)
    }

    fn grab_once(&mut self, cursor: bool) -> Result<()> {
        let Some(pixmap) = self.pixmap else {
            bail!("窗口缓冲尚未就绪");
        };
        let (width, height) = self.named_size;
        let (width, height) = (
            u16::try_from(width).context("窗口宽度超出 X11 范围")?,
            u16::try_from(height).context("窗口高度超出 X11 范围")?,
        );
        let length = usize::from(width) * usize::from(height) * 4;
        self.length = 0;
        match &self.reader {
            Reader::Shm(segment) => {
                ensure!(segment.capacity() >= length, "共享内存小于窗口尺寸");
                self.connection
                    .shm_get_image(
                        pixmap,
                        0,
                        0,
                        width,
                        height,
                        !0,
                        xproto::ImageFormat::Z_PIXMAP.into(),
                        segment.id(),
                        0,
                    )?
                    .reply()
                    .context("读取窗口画面失败")?;
            }
            Reader::Plain => {
                let reply = self
                    .connection
                    .get_image(xproto::ImageFormat::Z_PIXMAP, pixmap, 0, 0, width, height, !0)?
                    .reply()
                    .context("读取窗口画面失败")?;
                ensure!(reply.data.len() >= length, "窗口画面数据不完整");
                self.plain = reply.data;
            }
        }
        self.length = length;
        if cursor && self.cursor_available {
            let _ = self.draw_cursor();
        }
        Ok(())
    }

    pub(crate) fn pixels(&self) -> &[u8] {
        match &self.reader {
            Reader::Shm(segment) => &segment.pixels()[..self.length],
            Reader::Plain => &self.plain[..self.length],
        }
    }

    /// XFixes 光标画进画面；坐标换成窗口内偏移，与整屏采集同一套算法。
    fn draw_cursor(&mut self) -> Result<()> {
        let image = self.connection.xfixes_get_cursor_image()?.reply()?;
        let (width, height) = (i32::from(image.width), i32::from(image.height));
        ensure!(
            image.cursor_image.len() >= (width * height) as usize,
            "光标图像不完整"
        );
        let Some((left, top, screen_width, screen_height)) = lock(geometry_cache())
            .get(&self.xid)
            .map(|(left, top, width, height)| (*left, *top, *width as i32, *height as i32))
        else {
            bail!("窗口几何未知");
        };
        let origin_x = i32::from(image.x) - i32::from(image.xhot) - left;
        let origin_y = i32::from(image.y) - i32::from(image.yhot) - top;
        let pixels = self.pixels_mut();
        for row in 0..height {
            let y = origin_y + row;
            if !(0..screen_height).contains(&y) {
                continue;
            }
            for column in 0..width {
                let x = origin_x + column;
                if !(0..screen_width).contains(&x) {
                    continue;
                }
                let argb = image.cursor_image[(row * width + column) as usize];
                let alpha = argb >> 24;
                if alpha == 0 {
                    continue;
                }
                let offset = ((y * screen_width + x) * 4) as usize;
                if offset + 4 > pixels.len() {
                    continue;
                }
                let pixel = &mut pixels[offset..offset + 4];
                let inverse = 255 - alpha;
                for (channel, shift) in [(0usize, 0u32), (1, 8), (2, 16)] {
                    let over = (argb >> shift) & 0xff;
                    let under = u32::from(pixel[channel]);
                    pixel[channel] = (over + (under * inverse + 127) / 255).min(255) as u8;
                }
            }
        }
        Ok(())
    }

    fn pixels_mut(&mut self) -> &mut [u8] {
        match &mut self.reader {
            Reader::Shm(segment) => segment.pixels_mut(),
            Reader::Plain => &mut self.plain,
        }
    }
}

impl Drop for Grab {
    fn drop(&mut self) {
        // 撤销本客户端的重定向（update 必须与重定向时一致）。合成器用
        // RedirectSubwindows 整体重定向时这里会报错，忽略即可：那种场景下
        // 本来就不需要我们自己的重定向。
        let _ = self
            .connection
            .composite_unredirect_window(self.window, composite::Redirect::AUTOMATIC);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_roundtrip_and_prefix() {
        assert!(identity(0x1a2b3c).starts_with(WINDOW_IDENTITY_PREFIX));
        assert!(!identity(0x1a2b3c).starts_with("x11/"));
        assert_eq!(parse_xid(&identity(0x1a2b3c)).unwrap(), 0x1a2b3c);
        assert!(parse_xid("x11-window/not-a-number").is_err());
        assert!(parse_xid("x11/eDP-1").is_err());
    }

    #[test]
    fn window_limit_keeps_input_geometry_valid() {
        // 输入几何把目录整体限制在 32 块屏之内；窗口清单必须留出余量。
        assert!(WINDOW_LIMIT < 32);
    }

    #[test]
    fn floating_marks_come_from_types_states_or_transient_owner() {
        let markers = FloatingMarkers {
            window_types: Some(1),
            states: Some(2),
            transient_for: Some(3),
            floating_types: vec![10, 11],
            floating_states: vec![20, 21],
        };
        assert!(!floating_from_properties(&[9], &[19], false, &markers));
        assert!(floating_from_properties(&[10], &[], false, &markers));
        assert!(floating_from_properties(&[], &[21], false, &markers));
        assert!(floating_from_properties(&[9], &[19], true, &markers));
    }

    #[tokio::test]
    #[ignore = "needs a running X server with mapped windows"]
    async fn enumerates_and_grabs_a_window() {
        let screens = screens().unwrap();
        eprintln!("window screens: {screens:?}");
        assert!(!screens.is_empty());
        let mut grab = Grab::open(&screens[0]).unwrap();
        let (width, height) = grab.grab(false).unwrap();
        assert_eq!(grab.pixels().len(), (width * height * 4) as usize);
    }
}
