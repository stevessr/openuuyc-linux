//! 控制中心记住自己上次的窗口大小。
//!
//! Wayland 下窗口大小归合成器管：浮动窗口交给应用的是「建议尺寸」，平铺窗口
//! 更是完全由布局分配。客户端没法像 Windows 那样把窗口框按像素画死，但可以把
//! 自己最近一次拿到的尺寸记下来，下次新建窗口时用它作为请求的初始大小；合成器
//! 愿意就给，不愿意（平铺满列、超出屏幕）就照旧。
//!
//! 存的是页面内容大小，和 `WindowConfig.viewport` 里的 `inner_size` 一个口径；
//! 自绘标题栏的高度由 `windows` 在请求时另加。
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    width: f32,
    height: f32,
}

fn path() -> Option<PathBuf> {
    crate::platform::paths::local_app_data()
        .map(|base| base.join("OpenUUYC").join("window-size.json"))
}

/// 上次记下的页面大小；没记过、读不出来、或者值是离谱的，都当作没有。
pub(crate) fn load() -> Option<egui::Vec2> {
    load_from(&path()?)
}

fn load_from(path: &Path) -> Option<egui::Vec2> {
    let bytes = std::fs::read(path).ok()?;
    let saved: Saved = serde_json::from_slice(&bytes).ok()?;
    (saved.width.is_finite()
        && saved.height.is_finite()
        && (320.0..=16_384.0).contains(&saved.width)
        && (200.0..=16_384.0).contains(&saved.height))
        .then_some(egui::vec2(saved.width, saved.height))
}

/// 记下这一窗的页面大小。写失败只当没记住，下次还是默认大小。
pub(crate) fn save(page: egui::Vec2) {
    let result = path()
        .with_context(|| "无法确定窗口设置目录")
        .and_then(|path| save_to(&path, page));
    if let Err(error) = result {
        tracing::debug!(error = %format!("{error:#}"), "窗口大小没有保存");
    }
}

fn save_to(path: &Path, page: egui::Vec2) -> Result<()> {
    if !page.x.is_finite() || !page.y.is_finite() || page.x < 1.0 || page.y < 1.0 {
        return Ok(());
    }
    std::fs::create_dir_all(path.parent().context("窗口设置目录无效")?)?;
    let bytes = serde_json::to_vec_pretty(&Saved {
        width: page.x,
        height: page.y,
    })?;
    // 先写同目录的临时文件再改名：写一半掉电也不会留下半截 JSON。
    let tmp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let written = std::fs::File::create(&tmp).and_then(|mut file| {
        file.write_all(&bytes)?;
        file.sync_all()
    });
    if let Err(error) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(error.into());
    }
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    Ok(())
}

/// niri 的浮动窗口在映射时只按最小尺寸摆出来，之后才认客户端给的尺寸；而
/// Wayland 没有「客户端改自己窗口大小」的协议，只能请 niri 通过它的 IPC 收回来。
/// 放后台线程做：不是 niri 会话、或者窗口是平铺的，就当没这回事。
#[cfg(target_os = "linux")]
pub(crate) fn restore_in_niri(title: String, page: egui::Vec2) {
    let width = page.x.round();
    let height = (page.y + super::chrome::title_bar_height()).round();
    let max = f32::from(u16::MAX);
    if !(1.0..=max).contains(&width) || !(1.0..=max).contains(&height) {
        return;
    }
    let (width, height) = (width as u32, height as u32);
    let pid = std::process::id();
    let _ = std::thread::Builder::new()
        .name("niri-window-size".into())
        .spawn(move || {
            if let Err(error) =
                crate::platform::linux::window_control::resize_own_window(pid, &title, width, height)
            {
                tracing::debug!(error = %format!("{error:#}"), "niri 没有接受记住的窗口大小");
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> PathBuf {
        let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("temp")
            .join(format!("window-size-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        directory
    }

    #[test]
    fn round_trips_the_page_size() {
        let directory = scratch();
        let path = directory.join("window-size.json");
        assert_eq!(load_from(&path), None);
        save_to(&path, egui::vec2(1180.0, 760.0)).unwrap();
        assert_eq!(load_from(&path), Some(egui::vec2(1180.0, 760.0)));
        save_to(&path, egui::vec2(940.0, 600.0)).unwrap();
        assert_eq!(load_from(&path), Some(egui::vec2(940.0, 600.0)));
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn ignores_impossible_or_corrupt_sizes() {
        let directory = scratch();
        let path = directory.join("window-size.json");
        for broken in [
            "{}",
            "{\"width\":0,\"height\":760}",
            "{\"width\":1180,\"height\":-1}",
            "{\"width\":0.5,\"height\":760}",
            "{\"width\":1e9,\"height\":760}",
            "not json",
        ] {
            std::fs::write(&path, broken).unwrap();
            assert_eq!(load_from(&path), None, "{broken}");
        }
        // 写一个不成立的尺寸不会把原来好的值覆盖掉。
        save_to(&path, egui::vec2(940.0, 600.0)).unwrap();
        save_to(&path, egui::vec2(f32::NAN, 600.0)).unwrap();
        assert_eq!(load_from(&path), Some(egui::vec2(940.0, 600.0)));
        std::fs::remove_dir_all(directory).unwrap();
    }
}
