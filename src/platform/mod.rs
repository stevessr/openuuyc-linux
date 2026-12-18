//! Native OS/driver implementations. Product policy belongs to sessions/features.
//! Select the real backend here; no placeholder implementations for future OSes.
#[cfg(windows)]
pub(crate) mod windows;
#[cfg(windows)]
pub(crate) use windows::{
    audio_thread, capture, cursor_shape, decoder, device_profile, display, display_hdr, drag_drop,
    encoder, file_locations, graphics, host_service, input::deadline, loopback, notifications,
    power_request, privacy_screen, surface, suspend, swapchain, system_power, terminal, transfer,
    video_shader, virtual_audio, window_mask, wol, window_control,
};
#[cfg(target_os = "linux")]
pub(crate) mod linux;
#[cfg(target_os = "linux")]
pub(crate) use linux::{
    audio_thread, capture, cursor_shape, deadline, decoder, device_profile, display, display_hdr,
    drag_drop, encoder, file_locations, graphics, host_service, loopback, notifications,
    power_request, privacy_screen, surface, suspend, system_power, terminal, transfer, virtual_audio,
    virtual_display, window_mask, wol, window_control,
};
// The pty half of the terminal is identical on both, so it lives in one place
// and each platform re-exports it. The rest of the macOS platform does not
// exist yet, which is why only `terminal` is selected here.
#[cfg(target_os = "macos")]
pub(crate) mod macos;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) mod posix;
#[cfg(target_os = "macos")]
pub(crate) use macos::terminal;
/// 终端前台正在跑的命令。
///
/// 取的是前台进程组，不是 shell：用户在 shell 里敲的 `cargo build` 会让它
/// 成为前台组，shell 自己在前台时就是空闲。管道只报最后一个进程，和
/// `ps` 的 `tpgid` 看到的一致。
#[cfg(not(windows))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Foreground {
    /// 进程名（Linux 上是 `/proc/<pgid>/comm`）。
    pub name: String,
    /// 完整命令行，按 NUL 拆开拼回，过长会截断。
    pub command: String,
}

/// A desktop output's current mode. Keep all three mode fields on the same output.
#[derive(Debug)]
pub(crate) struct DiagnosticDisplay {
    pub name: String,
    /// Position in the desktop's global layout, when the caller knows it.
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub refresh_hz: Option<u32>,
    pub primary: bool,
}

pub(crate) fn select_diagnostic_display(
    displays: impl IntoIterator<Item = DiagnosticDisplay>,
) -> Option<DiagnosticDisplay> {
    displays
        .into_iter()
        .filter(|display| display.width > 0 && display.height > 0)
        .min_by(|a, b| {
            b.primary
                .cmp(&a.primary)
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| {
                    (a.width, a.height, a.refresh_hz).cmp(&(b.width, b.height, b.refresh_hz))
                })
        })
}

impl DiagnosticDisplay {
    /// Whether a point (in the layout's global space) lands on this output.
    fn contains(&self, x: i32, y: i32) -> bool {
        i64::from(x) >= i64::from(self.left)
            && i64::from(x) < i64::from(self.left) + i64::from(self.width)
            && i64::from(y) >= i64::from(self.top)
            && i64::from(y) < i64::from(self.top) + i64::from(self.height)
    }

    /// How much area a rectangle shares with this output.
    fn overlap(&self, (left, top, width, height): (i32, i32, u32, u32)) -> u64 {
        let x0 = i64::from(left).max(i64::from(self.left));
        let y0 = i64::from(top).max(i64::from(self.top));
        let x1 = (i64::from(left) + i64::from(width))
            .min(i64::from(self.left) + i64::from(self.width));
        let y1 = (i64::from(top) + i64::from(height))
            .min(i64::from(self.top) + i64::from(self.height));
        u64::try_from((x1 - x0).max(0) * (y1 - y0).max(0)).unwrap_or(u64::MAX)
    }
}

/// The monitor a window belongs to: the one that contains the window centre.
/// Containment is tried first, so a window that overhangs its own panel is
/// not given to a neighbour just because it covers more of it; a window
/// entirely off the layout falls back to the largest overlap, then to the
/// primary output.
pub(crate) fn monitor_for_window(
    (left, top, width, height): (i32, i32, u32, u32),
    monitors: &[DiagnosticDisplay],
) -> Option<&DiagnosticDisplay> {
    let center_x = left + i32::try_from(width / 2).ok()?;
    let center_y = top + i32::try_from(height / 2).ok()?;
    monitors
        .iter()
        .find(|m| m.contains(center_x, center_y))
        .or_else(|| monitors.iter().find(|m| m.contains(left, top)))
        .or_else(|| {
            monitors.iter().max_by_key(|m| m.overlap((left, top, width, height)))
        })
}

pub(crate) fn diagnostic_refresh_hz(frequency: f64) -> Option<u32> {
    let rounded = frequency.round();
    (frequency.is_finite() && rounded >= 1.0).then_some(rounded as u32)
}

#[cfg(test)]
mod diagnostic_display_tests {
    use super::*;

    fn monitor(name: &str, width: u32, height: u32, hz: u32, primary: bool) -> DiagnosticDisplay {
        DiagnosticDisplay {
            name: name.into(),
            left: 0,
            top: 0,
            width,
            height,
            refresh_hz: Some(hz),
            primary,
        }
    }

    #[test]
    fn primary_mode_does_not_borrow_a_secondary_refresh_rate() {
        let selected = select_diagnostic_display([
            monitor("DP-1", 3840, 2160, 165, false),
            monitor("eDP-1", 1920, 1200, 60, true),
        ])
        .unwrap();
        assert!(selected.primary);
        assert_eq!(
            (selected.width, selected.height, selected.refresh_hz),
            (1920, 1200, Some(60))
        );
    }

    #[test]
    fn missing_primary_uses_a_stable_reference_connector() {
        for reversed in [false, true] {
            let mut displays = [
                monitor("eDP-1", 2560, 1600, 165, false),
                monitor("DP-1", 1200, 1920, 60, false),
                monitor("DP-0", 0, 0, 60, true),
            ];
            if reversed {
                displays.reverse();
            }
            let selected = select_diagnostic_display(displays).unwrap();
            assert_eq!(selected.name, "DP-1");
            assert!(!selected.primary);
            assert_eq!(
                (selected.width, selected.height, selected.refresh_hz),
                (1200, 1920, Some(60))
            );
        }
    }

    #[test]
    fn invalid_refresh_is_unknown_not_a_fabricated_rate() {
        assert_eq!(diagnostic_refresh_hz(f64::NAN), None);
        assert_eq!(diagnostic_refresh_hz(0.0), None);
        assert_eq!(diagnostic_refresh_hz(59.94), Some(60));
    }
}

/// One output as the compositor lays it out, in the global space it resolves
/// an absolute pointer position in. X11 and Windows have no such thing: their
/// display rectangles are already the space a pointer is named in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CompositorOutput {
    /// The connector name (`DP-1`), which is also the name XWayland gives the
    /// output. Missing where the compositor states none.
    pub name: Option<String>,
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub rotation: Rotation,
}

/// How far the compositor has turned the panel, as `wl_output.transform`
/// states it. Only the touch path needs it: a touchscreen reports a position
/// on its own panel, which some compositors turn with the output and others
/// do not, while every other device names a position that is already a screen
/// position.
///
/// Only the Wayland layout reader builds one; Windows has no compositor
/// layout, so there the variants are never constructed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(windows, allow(dead_code))]
pub(crate) enum Rotation {
    #[default]
    Normal,
    Rotate90,
    Rotate180,
    Rotate270,
    Flipped,
    Flipped90,
    Flipped180,
    Flipped270,
}

/// Every output the compositor lays out, named or not.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CompositorLayout {
    pub outputs: Vec<CompositorOutput>,
}
impl CompositorLayout {
    /// The output a screen of this name is, in the compositor's space.
    pub fn output(&self, name: &str) -> Option<&CompositorOutput> {
        self.outputs
            .iter()
            .find(|output| output.name.as_deref() == Some(name))
    }
}

pub(crate) mod paths;
pub(crate) mod wallpaper;
