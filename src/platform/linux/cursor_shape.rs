//! Read-only pointer shape sampling through XFixes, independent of desktop
//! pixel capture.
use anyhow::{Context, Result, ensure};
use std::sync::Mutex;
use x11rb::protocol::xfixes::{ConnectionExt as _, GetCursorImageAndNameReply};
use x11rb::rust_connection::RustConnection;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Pointer {
    /// The XFixes cursor serial: changes whenever the shape does.
    pub handle: usize,
    pub showing: bool,
    pub x: i32,
    pub y: i32,
}
pub(crate) struct Shape {
    pub width: u32,
    pub height: u32,
    pub hotspot: [u32; 2],
    pub rgba: Vec<u8>,
    pub kind: i32,
}

/// A pointer shape as the host reports it: PNG, base64-encoded.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Image {
    pub width: u32,
    pub height: u32,
    pub hotspot: [u32; 2],
    pub kind: i32,
    pub png: String,
}
/// Where the pointer is and what it looks like, sampled with each frame.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Snapshot {
    pub showing: bool,
    pub x: i32,
    pub y: i32,
    pub image: Option<Image>,
}
/// Samples the pointer for the capture, re-encoding its shape only when the
/// XFixes cursor serial changes.
#[derive(Default)]
pub(crate) struct Sampler {
    handle: usize,
    image: Option<Image>,
}
impl Sampler {
    pub fn sample(&mut self) -> Result<Snapshot> {
        use base64::Engine;
        use image::ImageEncoder;
        let pointer = pointer()?;
        if pointer.showing && (self.handle != pointer.handle || self.image.is_none()) {
            let shape = shape(pointer.handle)?;
            let mut png = Vec::new();
            image::codecs::png::PngEncoder::new(&mut png).write_image(
                &shape.rgba,
                shape.width,
                shape.height,
                image::ExtendedColorType::Rgba8,
            )?;
            ensure!(png.len() <= 4 * 1024 * 1024, "光标图片过大");
            self.image = Some(Image {
                width: shape.width,
                height: shape.height,
                hotspot: shape.hotspot,
                kind: shape.kind,
                png: base64::engine::general_purpose::STANDARD.encode(png),
            });
            self.handle = pointer.handle;
        }
        Ok(Snapshot {
            showing: pointer.showing,
            x: pointer.x,
            y: pointer.y,
            image: if pointer.showing {
                self.image.clone()
            } else {
                None
            },
        })
    }
}

struct Connection {
    connection: RustConnection,
    last: Option<GetCursorImageAndNameReply>,
}
struct SamplerState {
    connection: Option<Connection>,
    retry_after: Option<std::time::Instant>,
}
/// One connection for the session's pointer polling; reopened after a cooldown on error.
static SAMPLER: Mutex<SamplerState> = Mutex::new(SamplerState {
    connection: None,
    retry_after: None,
});

fn sample<T>(read: impl FnOnce(&GetCursorImageAndNameReply) -> T) -> Result<T> {
    let mut sampler = SAMPLER.lock().unwrap_or_else(|e| e.into_inner());
    if sampler.connection.is_none() {
        if std::env::var_os("DISPLAY").is_none()
            || sampler
                .retry_after
                .is_some_and(|at| std::time::Instant::now() < at)
        {
            return Err(anyhow::anyhow!("X11 光标采样暂不可用"));
        }
        let connected = crate::platform::linux::x11_connection::connect()
            .context("连接 X11 显示失败")
            .and_then(|(connection, _)| {
                connection
                    .xfixes_query_version(4, 0)?
                    .reply()
                    .context("X 服务器不支持 XFixes")?;
                Ok(connection)
            });
        match connected {
            Ok(connection) => {
                sampler.connection = Some(Connection {
                    connection,
                    last: None,
                });
                sampler.retry_after = None;
            }
            Err(error) => {
                sampler.retry_after =
                    Some(std::time::Instant::now() + std::time::Duration::from_secs(5));
                return Err(error);
            }
        }
    }
    let active = sampler.connection.as_mut().unwrap();
    let reply = active
        .connection
        .xfixes_get_cursor_image_and_name()
        .map_err(anyhow::Error::from)
        .and_then(|cookie| cookie.reply().map_err(anyhow::Error::from));
    match reply {
        Ok(reply) => {
            let result = read(&reply);
            active.last = Some(reply);
            Ok(result)
        }
        Err(error) => {
            sampler.connection = None;
            sampler.retry_after =
                Some(std::time::Instant::now() + std::time::Duration::from_secs(5));
            Err(error.context("读取光标失败"))
        }
    }
}

pub(crate) fn pointer() -> Result<Pointer> {
    sample(|reply| Pointer {
        handle: reply.cursor_serial as usize,
        // XFixes reports a hidden pointer as an empty image.
        showing: reply.width > 0
            && reply.height > 0
            && reply.cursor_image.iter().any(|pixel| pixel >> 24 != 0),
        x: i32::from(reply.x),
        y: i32::from(reply.y),
    })
}

pub(crate) fn shape(handle: usize) -> Result<Shape> {
    let cached = {
        let sampler = SAMPLER.lock().unwrap_or_else(|e| e.into_inner());
        sampler
            .connection
            .as_ref()
            .and_then(|s| s.last.as_ref())
            .filter(|last| last.cursor_serial as usize == handle)
            .map(convert)
    };
    match cached {
        Some(shape) => shape,
        None => sample(convert)?,
    }
}

fn convert(reply: &GetCursorImageAndNameReply) -> Result<Shape> {
    let (width, height) = (u32::from(reply.width), u32::from(reply.height));
    ensure!(width > 0 && height > 0, "光标不可见");
    ensure!(
        reply.cursor_image.len() >= (width * height) as usize,
        "光标图像不完整"
    );
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for &argb in &reply.cursor_image[..(width * height) as usize] {
        // XFixes hands out premultiplied ARGB; PNG wants straight alpha.
        let alpha = argb >> 24;
        let straight = |shift: u32| {
            let channel = (argb >> shift) & 0xff;
            if alpha == 0 {
                0
            } else {
                ((channel * 255 + alpha / 2) / alpha).min(255) as u8
            }
        };
        rgba.extend_from_slice(&[straight(16), straight(8), straight(0), alpha as u8]);
    }
    Ok(Shape {
        width,
        height,
        hotspot: [u32::from(reply.xhot), u32::from(reply.yhot)],
        rgba,
        kind: system_kind(&String::from_utf8_lossy(&reply.name)),
    })
}

/// The Windows system cursor a themed X cursor stands for, by its name in the
/// cursor theme (both the X11 core and the CSS names are in use), so the
/// controller can show its own native pointer for common shapes.
///
/// Themes spell the same shape in different ways and with different casing
/// (`text`, `xterm`, `IBeam`, `vertical-text`, `wayland-text`, `text_cursor`),
/// so the name is folded to lowercase before it is matched. A name this table
/// does not know still reports 0: the controller then shows the sampled image.
fn system_kind(name: &str) -> i32 {
    let name = name.trim().to_ascii_lowercase();
    match name.as_str() {
        "left_ptr" | "default" | "arrow" | "top_left_arrow" => 32512,
        // Text cursors. Themes name the I-beam after the X11 core cursor
        // (`xterm`), the CSS property (`text`, `vertical-text`), the shape
        // itself (`ibeam`, `i-beam`), or the protocol (`wayland-text`);
        // KDE/GNOME ship the last one for Wayland surfaces.
        "xterm" | "text" | "ibeam" | "i-beam" | "text_cursor" | "text-cursor" | "wayland-text"
        | "vertical-text" | "vertical_text" => 32513,
        "watch" | "wait" => 32514,
        "crosshair" | "cross" | "tcross" => 32515,
        "sb_up_arrow" | "up-arrow" => 32516,
        "top_left_corner"
        | "bottom_right_corner"
        | "nwse-resize"
        | "nw-resize"
        | "se-resize"
        | "size_fdiag" => 32642,
        "top_right_corner" | "bottom_left_corner" | "nesw-resize" | "ne-resize" | "sw-resize"
        | "size_bdiag" => 32643,
        "sb_h_double_arrow" | "ew-resize" | "col-resize" | "left_side" | "right_side"
        | "e-resize" | "w-resize" | "size_hor" => 32644,
        "sb_v_double_arrow" | "ns-resize" | "row-resize" | "top_side" | "bottom_side"
        | "n-resize" | "s-resize" | "size_ver" => 32645,
        "fleur" | "move" | "all-scroll" | "size_all" => 32646,
        "not-allowed" | "crossed_circle" | "no-drop" | "forbidden" => 32648,
        "hand1" | "hand2" | "pointer" | "pointing_hand" => 32649,
        "left_ptr_watch" | "progress" => 32650,
        "question_arrow" | "help" | "whats_this" => 32651,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::system_kind;

    #[test]
    fn text_cursors_are_named_differently_by_theme() {
        for name in [
            "xterm",
            "text",
            "ibeam",
            "IBeam",
            "text_cursor",
            "text-cursor",
            "wayland-text",
            "vertical-text",
            "  XTerm  ",
        ] {
            assert_eq!(system_kind(name), 32513, "cursor name {name:?}");
        }
    }

    #[test]
    fn other_shapes_keep_their_own_type() {
        assert_eq!(system_kind("left_ptr"), 32512);
        assert_eq!(system_kind("default"), 32512);
        assert_eq!(system_kind("watch"), 32514);
        assert_eq!(system_kind("nwse-resize"), 32642);
        assert_eq!(system_kind("pointer"), 32649);
    }

    #[test]
    fn unknown_cursor_names_report_nothing() {
        assert_eq!(system_kind(""), 0);
        assert_eq!(system_kind("openuuyc-unknown-shape"), 0);
        // A theme's placeholder arrow must not be mistaken for a text cursor.
        assert_eq!(system_kind("left_ptr_watch"), 32650);
    }
}
