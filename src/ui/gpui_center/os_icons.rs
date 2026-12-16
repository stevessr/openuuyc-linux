//! Monochrome brand OS SVG assets for device cards and detail headers.
//! Served through `gpui_kit_material::icons::Assets::with(OsIconAssets)` so
//! `Icon::new("os-icons/...")` inherits Material 3 semantic foreground colors.
use gpui_kit::{AssetSource, Result, SharedString};
use gpui_kit_material::icons::Icon;
use std::borrow::Cow;

const WINDOWS_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <path d="M3 5.55 10.35 4.5v7.05H3V5.55zm8.4-1.2L21 3v8.55h-9.6V4.35zM3 12.6h7.35v7.05L3 18.6V12.6zm8.4 0H21V21l-9.6-1.35V12.6z"/>
</svg>"#;

const MACOS_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <path d="M16.37 12.63c-.02-2.11 1.73-3.13 1.81-3.18-.99-1.45-2.53-1.64-3.07-1.66-1.3-.13-2.55.77-3.21.77-.67 0-1.69-.75-2.79-.73-1.43.02-2.76.83-3.5 2.11-1.5 2.6-.38 6.45 1.07 8.55.71 1.03 1.56 2.18 2.67 2.14 1.08-.04 1.49-.69 2.79-.69 1.3 0 1.67.69 2.8.67 1.16-.02 1.89-1.05 2.59-2.08.82-1.19 1.15-2.35 1.17-2.41-.03-.01-2.25-.86-2.33-3.49zM14.27 6.37c.59-.72.99-1.71.88-2.71-.85.03-1.89.57-2.5 1.28-.54.63-1.02 1.65-.89 2.62.95.07 1.92-.48 2.51-1.19z"/>
</svg>"#;

const IOS_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <path d="M16.5 2h-9A2.5 2.5 0 0 0 5 4.5v15A2.5 2.5 0 0 0 7.5 22h9a2.5 2.5 0 0 0 2.5-2.5v-15A2.5 2.5 0 0 0 16.5 2zm-6.25 1.8h3.5a.7.7 0 1 1 0 1.4h-3.5a.7.7 0 1 1 0-1.4zm1.75 16.45a1.1 1.1 0 1 1 0-2.2 1.1 1.1 0 0 1 0 2.2zm5-3.25H7V6.2h10V17z"/>
  <path d="M13.86 11.72c-.01-.85.7-1.26.73-1.28-.4-.58-1.02-.66-1.24-.67-.52-.05-1.03.31-1.3.31-.27 0-.68-.3-1.12-.29-.58.01-1.11.34-1.41.85-.6 1.05-.15 2.6.43 3.45.29.41.63.88 1.08.86.43-.02.6-.28 1.12-.28.53 0 .67.28 1.13.27.47-.01.76-.42 1.05-.84.33-.48.46-.95.47-.97-.01-.01-.91-.35-.94-1.41zM13.02 9.19c.24-.29.4-.69.36-1.09-.34.01-.76.23-1.01.52-.22.25-.41.66-.36 1.06.38.03.77-.19 1.01-.49z"/>
</svg>"#;

const ANDROID_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <path d="M17.523 15.341a.999.999 0 0 1-.999-1 .999.999 0 0 1 1-1 .999.999 0 0 1 .999 1 .999.999 0 0 1-1 1zm-11.046 0a.999.999 0 0 1-.999-1 .999.999 0 0 1 1-1 .999.999 0 0 1 .999 1 .999.999 0 0 1-1 1zm11.405-6.02 1.997-3.46a.416.416 0 0 0-.152-.567.416.416 0 0 0-.568.152L17.137 8.95C15.612 8.255 13.86 7.868 12 7.868s-3.612.387-5.137 1.082L4.841 5.446a.416.416 0 0 0-.568-.152.416.416 0 0 0-.152.567l1.997 3.46C2.688 11.186.343 14.658 0 18.761h24c-.343-4.103-2.688-7.575-6.118-9.44z"/>
</svg>"#;

const LINUX_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <path d="M12 2c-2.6 0-4.3 1.95-4.3 4.85 0 1.25.25 2.4.55 3.35-1.55 1.3-2.85 3.45-2.85 5.8 0 1.5.5 2.75 1.4 3.5-.3.35-.6.85-.4 1.4.25.7 1.15 1.1 2.45 1.1 1.05 0 1.95-.35 2.55-.85.38.07.78.1 1.2.1s.82-.03 1.2-.1c.6.5 1.5.85 2.55.85 1.3 0 2.2-.4 2.45-1.1.2-.55-.1-1.05-.4-1.4.9-.75 1.4-2 1.4-3.5 0-2.35-1.3-4.5-2.85-5.8.3-.95.55-2.1.55-3.35C16.3 3.95 14.6 2 12 2zm-1.6 4.2a.85.85 0 1 1 0 1.7.85.85 0 0 1 0-1.7zm3.2 0a.85.85 0 1 1 0 1.7.85.85 0 0 1 0-1.7zM12 8.2c1.1 0 2 .52 2 1.05S13.1 10.4 12 10.4s-2-.62-2-1.15S10.9 8.2 12 8.2zm0 3.3c2.15 0 3.7 2.05 3.7 4.45 0 1.85-1.2 3.15-3.7 3.15s-3.7-1.3-3.7-3.15c0-2.4 1.55-4.45 3.7-4.45z"/>
</svg>"#;

const HARMONY_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <path d="M12 3.5a8.5 8.5 0 1 0 0 17 8.5 8.5 0 0 0 0-17zm0 2.7a5.8 5.8 0 0 1 5.65 4.5H6.35A5.8 5.8 0 0 1 12 6.2zm0 11.6a5.8 5.8 0 0 1-5.65-4.5h11.3A5.8 5.8 0 0 1 12 17.8z"/>
</svg>"#;

const TV_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <path d="M21 4H3a2 2 0 0 0-2 2v11a2 2 0 0 0 2 2h6v2h6v-2h6a2 2 0 0 0 2-2V6a2 2 0 0 0-2-2zm0 13H3V6h18v11z"/>
</svg>"#;

pub(super) struct OsIconAssets;

impl AssetSource for OsIconAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let bytes = match path {
            "os-icons/windows.svg" => Some(WINDOWS_SVG),
            "os-icons/macos.svg" => Some(MACOS_SVG),
            "os-icons/ios.svg" => Some(IOS_SVG),
            "os-icons/android.svg" => Some(ANDROID_SVG),
            "os-icons/linux.svg" => Some(LINUX_SVG),
            "os-icons/harmony.svg" => Some(HARMONY_SVG),
            "os-icons/tv.svg" => Some(TV_SVG),
            _ => None,
        };
        Ok(bytes.map(Cow::Borrowed))
    }

    fn list(&self, prefix: &str) -> Result<Vec<SharedString>> {
        let all = [
            "os-icons/windows.svg",
            "os-icons/macos.svg",
            "os-icons/ios.svg",
            "os-icons/android.svg",
            "os-icons/linux.svg",
            "os-icons/harmony.svg",
            "os-icons/tv.svg",
        ];
        Ok(all
            .into_iter()
            .filter(|p| p.starts_with(prefix))
            .map(SharedString::new_static)
            .collect())
    }
}

/// Resolve the OS brand SVG icon for a device based on its account platform code
/// and OS detail text (so Linux hosts reporting under desktop slots still show Tux).
pub(super) fn os_icon(platform_code: i32, os_hint: &str) -> Icon {
    let lower = os_hint.to_ascii_lowercase();
    let path = if platform_code == 8
        || lower.contains("linux")
        || lower.contains("ubuntu")
        || lower.contains("arch")
        || lower.contains("cachy")
        || lower.contains("debian")
        || lower.contains("fedora")
        || lower.contains("nixos")
    {
        "os-icons/linux.svg"
    } else {
        match platform_code {
            1 => "os-icons/windows.svg",
            2 => "os-icons/android.svg",
            3 => "os-icons/ios.svg",
            4 => "os-icons/macos.svg",
            5 => "os-icons/tv.svg",
            9 => "os-icons/harmony.svg",
            _ => "os-icons/windows.svg",
        }
    };
    Icon::new(path)
}
