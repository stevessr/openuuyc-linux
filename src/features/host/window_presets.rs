//! Resolution presets for window sources.
//!
//! A window source is a Screen for capture but it is not a monitor: it has no
//! Target, so the controller's display menu would otherwise only offer the size
//! the window happens to be. The presets are the modes of the monitor the window
//! hangs on (windows on the same panel share the list), clipped to no more than
//! four times that monitor's current edge.

/// A preset may not exceed this multiple of the window's monitor edge.
const MAX_SCALE: u32 = 4;

/// The mode list offered to a window at (left, top, width, height): the modes of
/// its monitor, clipped to four times that monitor's current size.
pub(crate) fn for_window(window: (i32, i32, u32, u32)) -> Vec<(u32, u32)> {
    for_window_in(window, &monitors())
}

/// The same list for several windows, reading the topology once. A window
/// inventory can hold sixteen rows; asking the compositor once per row is
/// needless round trips.
pub(crate) fn for_windows(windows: &[(i32, i32, u32, u32)]) -> Vec<Vec<(u32, u32)>> {
    let monitors = monitors();
    windows
        .iter()
        .map(|&window| for_window_in(window, &monitors))
        .collect()
}

fn for_window_in(window: (i32, i32, u32, u32), monitors: &[MonitorModes]) -> Vec<(u32, u32)> {
    let Some(monitor) = pick(window, monitors) else {
        return Vec::new();
    };
    let max_w = monitor.width.saturating_mul(MAX_SCALE);
    let max_h = monitor.height.saturating_mul(MAX_SCALE);
    monitor
        .modes
        .iter()
        .copied()
        .filter(|&(width, height)| width > 0 && height > 0 && width <= max_w && height <= max_h)
        .collect()
}

/// The monitor a window belongs to: the one containing its centre, then its
/// top-left corner, then the largest overlap, and finally the first monitor so
/// an off-layout window still gets a list rather than an empty menu.
fn pick(window: (i32, i32, u32, u32), monitors: &[MonitorModes]) -> Option<&MonitorModes> {
    let (left, top, width, height) = window;
    let center_x = left.saturating_add(i32::try_from(width / 2).unwrap_or(0));
    let center_y = top.saturating_add(i32::try_from(height / 2).unwrap_or(0));
    monitors
        .iter()
        .find(|m| m.contains(center_x, center_y))
        .or_else(|| monitors.iter().find(|m| m.contains(left, top)))
        .or_else(|| {
            monitors
                .iter()
                .max_by_key(|m| m.overlap(window))
                .filter(|m| m.overlap(window) > 0)
        })
        .or_else(|| monitors.first())
}

fn monitors() -> Vec<MonitorModes> {
    #[cfg(target_os = "linux")]
    {
        use crate::platform::linux::display::topology::Topology;
        let Ok(topology) = Topology::query(true) else {
            return Vec::new();
        };
        let targets = topology.targets().unwrap_or_default();
        topology
            .monitors()
            .into_iter()
            .map(|monitor| {
                let target = targets
                    .iter()
                    .find(|t| t.identity == monitor.identity || t.name == monitor.name);
                let mut modes = target
                    .map(|t| {
                        t.modes
                            .iter()
                            .filter(|m| m.width > 0 && m.height > 0)
                            .map(|m| (m.width, m.height))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                if !modes.contains(&(monitor.width, monitor.height)) {
                    modes.push((monitor.width, monitor.height));
                }
                MonitorModes {
                    left: monitor.left,
                    top: monitor.top,
                    width: monitor.width,
                    height: monitor.height,
                    modes,
                }
            })
            .collect()
    }
    #[cfg(not(target_os = "linux"))]
    Vec::new()
}

struct MonitorModes {
    left: i32,
    top: i32,
    width: u32,
    height: u32,
    modes: Vec<(u32, u32)>,
}

impl MonitorModes {
    fn contains(&self, x: i32, y: i32) -> bool {
        i64::from(x) >= i64::from(self.left)
            && i64::from(x) < i64::from(self.left) + i64::from(self.width)
            && i64::from(y) >= i64::from(self.top)
            && i64::from(y) < i64::from(self.top) + i64::from(self.height)
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(left: i32, top: i32, width: u32, height: u32, modes: &[(u32, u32)]) -> MonitorModes {
        MonitorModes {
            left,
            top,
            width,
            height,
            modes: modes.to_vec(),
        }
    }

    #[test]
    fn presets_are_the_monitor_modes_inside_the_scale_limit() {
        let monitors = vec![monitor(
            0,
            0,
            1920,
            1080,
            &[(640, 480), (1920, 1080), (3840, 2160), (7681, 4320), (0, 55)],
        )];
        assert_eq!(
            for_window_in((10, 10, 800, 600), &monitors),
            vec![(640, 480), (1920, 1080), (3840, 2160)]
        );
    }

    #[test]
    fn a_window_on_the_second_panel_gets_that_panel_s_modes() {
        let monitors = vec![
            monitor(0, 0, 1920, 1080, &[(1920, 1080)]),
            monitor(1920, 0, 2560, 1440, &[(2560, 1440), (1280, 720), (5120, 2880)]),
        ];
        assert_eq!(
            for_window_in((2000, 100, 800, 600), &monitors),
            vec![(2560, 1440), (1280, 720), (5120, 2880)]
        );
    }

    #[test]
    fn a_window_off_every_panel_falls_back_to_the_first_monitor() {
        let monitors = vec![monitor(0, 0, 1920, 1080, &[(1920, 1080)])];
        assert_eq!(
            for_window_in((-9999, -9999, 100, 100), &monitors),
            vec![(1920, 1080)]
        );
    }

    #[test]
    fn no_monitors_means_no_presets() {
        assert!(for_window_in((0, 0, 100, 100), &[]).is_empty());
    }

    #[test]
    fn clipping_never_rounds_a_preset_up() {
        // 3840 = 4 * 960 exactly: allowed. One pixel more is not.
        let monitors = vec![monitor(0, 0, 960, 480, &[(3840, 1920), (3841, 1920), (7681, 3840)])];
        assert_eq!(
            for_window_in((0, 0, 500, 500), &monitors),
            vec![(3840, 1920)]
        );
    }
}
