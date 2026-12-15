//! Host settings for how application window sources are reported: whether
//! windows are reported at all, whether they form an independent simulated
//! device, and how small a window may be before it is left out of the screen
//! catalog.
use anyhow::{Result, ensure};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

pub(crate) const DEVICE_NAME: &str = "应用窗口";
pub(crate) const KIND_WINDOW: i32 = 1;
/// 默认的最小窗口边长：过滤通知气泡、提示框之类的极小悬浮窗。
pub(crate) const DEFAULT_MIN_EDGE: u32 = 32;
/// 设置里允许填写的最小边上限；足够覆盖 8K 输出上的大窗口。
pub(crate) const MAX_MIN_EDGE: u32 = 8192;

static ENABLED: AtomicBool = AtomicBool::new(true);
static SOURCES: AtomicBool = AtomicBool::new(true);
static EXCLUDE_FLOATING: AtomicBool = AtomicBool::new(true);
static MIN_WIDTH: AtomicU32 = AtomicU32::new(DEFAULT_MIN_EDGE);
static MIN_HEIGHT: AtomicU32 = AtomicU32::new(DEFAULT_MIN_EDGE);

/// 是否把应用窗口作为额外的屏幕源上报给主控。关闭后窗口枚举被完全跳过，
/// 主控只看到显示器；已经在观看的窗口源按「源已消失」停止。
pub(crate) fn sources_enabled() -> bool {
    SOURCES.load(Ordering::Acquire)
}

pub(crate) fn set_sources_enabled(value: bool) {
    SOURCES.store(value, Ordering::Release);
}

/// 对话框、工具面板、通知、菜单等悬浮窗是否排除在窗口源目录之外。
pub(crate) fn exclude_floating_windows() -> bool {
    EXCLUDE_FLOATING.load(Ordering::Acquire)
}

pub(crate) fn set_exclude_floating_windows(value: bool) {
    EXCLUDE_FLOATING.store(value, Ordering::Release);
}

pub(crate) fn enabled() -> bool {
    ENABLED.load(Ordering::Acquire)
}

pub(crate) fn set_enabled(value: bool) {
    ENABLED.store(value, Ordering::Release);
}

pub(crate) fn minimum_size() -> (u32, u32) {
    (
        MIN_WIDTH.load(Ordering::Acquire),
        MIN_HEIGHT.load(Ordering::Acquire),
    )
}

pub(crate) fn set_minimum_size(width: u32, height: u32) {
    MIN_WIDTH.store(width, Ordering::Release);
    MIN_HEIGHT.store(height, Ordering::Release);
}

pub(crate) fn validate_minimum_size(width: u32, height: u32) -> Result<()> {
    ensure!(
        width <= MAX_MIN_EDGE && height <= MAX_MIN_EDGE,
        "窗口最小尺寸超出范围"
    );
    Ok(())
}

/// 宽和高都达到当前设置的下限，窗口源才会进入屏幕目录。0 表示该边不限制。
pub(crate) fn admits(width: u32, height: u32) -> bool {
    admits_with(width, height, minimum_size())
}

fn admits_with(width: u32, height: u32, (min_width, min_height): (u32, u32)) -> bool {
    width >= min_width && height >= min_height
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_edges_must_reach_the_minimum() {
        assert!(admits_with(200, 150, (200, 150)));
        assert!(!admits_with(199, 400, (200, 150)));
        assert!(!admits_with(400, 149, (200, 150)));
        assert!(!admits_with(32, 10, (DEFAULT_MIN_EDGE, DEFAULT_MIN_EDGE)));
    }

    #[test]
    fn zero_disables_that_edge_limit() {
        assert!(admits_with(1, 1, (0, 0)));
        assert!(admits_with(1, 150, (0, 150)));
        assert!(!admits_with(1, 149, (0, 150)));
    }

    #[test]
    fn each_edge_is_capped_at_the_supported_maximum() {
        assert!(validate_minimum_size(0, 0).is_ok());
        assert!(validate_minimum_size(MAX_MIN_EDGE, MAX_MIN_EDGE).is_ok());
        assert!(validate_minimum_size(MAX_MIN_EDGE + 1, 32).is_err());
        assert!(validate_minimum_size(32, MAX_MIN_EDGE + 1).is_err());
    }
}
