//! Opt-in private window-control wire protocol for two OpenUUYC peers.
//! This is NOT part of the official UU protocol. Never interpret it on CONTROL.
//! A local per-user enable marker and an active, permitted input session are
//! both necessary before the controlled peer lists or focuses windows.
use serde::{Deserialize, Serialize};

const MAGIC: &[u8] = b"OUWC/1\0";
pub(crate) const MAX_PACKET_BYTES: usize = 128 * 1024;
pub(crate) const MAX_WINDOW_ID_BYTES: usize = 40;
pub(crate) const MAX_WINDOW_TITLE_CHARS: usize = 160;
pub(crate) const MAX_APPLICATION_CHARS: usize = 96;
pub(crate) const MAX_ERROR_CHARS: usize = 240;
const MAX_WINDOWS: usize = 64;
/// A window may advertise at most this many size presets. A monitor mode list
/// is a handful of entries; the cap keeps a hostile peer from filling packets.
pub(crate) const MAX_WINDOW_SIZES: usize = 64;
/// The catalog does not list windows smaller than this, so no preset a
/// controller can pick is below it; accepting it lets a window shrink back to
/// the size it already had. The upper edge keeps "4x a 4K screen" from
/// becoming a 16K stream even if the controller misreports its preset.
pub(crate) const MIN_WINDOW_EDGE: u32 = 32;
pub(crate) const MAX_WINDOW_EDGE: u32 = 16384;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct WindowInfo {
    pub id: String,
    pub title: String,
    pub application: String,
    pub focused: bool,
    /// Client-area size the controlled side reports for this window. Zero when
    /// an older peer does not send it; the resize menu then stays hidden.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub width: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub height: u32,
    /// Sizes the controller may request for this window: the resolutions of the
    /// monitor the window hangs on, in the same orientation as the window.
    /// Empty when the peer has no preset list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sizes: Vec<(u32, u32)>,
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Request {
    pub request_id: u64,
    pub action: String,
    #[serde(default)]
    pub window_id: Option<String>,
    /// The requested window size for "resize"; absent for every other action.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<(u32, u32)>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Response {
    pub request_id: u64,
    pub ok: bool,
    #[serde(default)]
    pub windows: Vec<WindowInfo>,
    #[serde(default)]
    pub error: Option<String>,
}

pub(crate) fn is_packet(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC)
}

fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> anyhow::Result<T> {
    anyhow::ensure!(
        is_packet(bytes) && bytes.len() <= MAX_PACKET_BYTES,
        "invalid window extension packet"
    );
    Ok(serde_json::from_slice(&bytes[MAGIC.len()..])?)
}

fn encode<T: Serialize>(message: &T) -> anyhow::Result<Vec<u8>> {
    let mut bytes = MAGIC.to_vec();
    serde_json::to_writer(&mut bytes, message)?;
    anyhow::ensure!(
        bytes.len() <= MAX_PACKET_BYTES,
        "window extension packet exceeds limit"
    );
    Ok(bytes)
}

pub(crate) fn encode_request(request: &Request) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(request.request_id != 0, "request ID must be nonzero");
    anyhow::ensure!(
        matches!(request.action.as_str(), "list" | "focus" | "resize"),
        "unsupported window action"
    );
    if request.action == "focus" || request.action == "resize" {
        anyhow::ensure!(
            request
                .window_id
                .as_deref()
                .is_some_and(|s| s.len() <= MAX_WINDOW_ID_BYTES && !s.is_empty()),
            "invalid window ID"
        );
    }
    if request.action == "resize" {
        anyhow::ensure!(
            request.size.is_some_and(|(w, h)| {
                (MIN_WINDOW_EDGE..=MAX_WINDOW_EDGE).contains(&w)
                    && (MIN_WINDOW_EDGE..=MAX_WINDOW_EDGE).contains(&h)
            }),
            "invalid window size"
        );
    } else {
        anyhow::ensure!(request.size.is_none(), "window size is only for resize");
    }
    encode(request)
}

pub(crate) fn decode_response(bytes: &[u8]) -> anyhow::Result<Response> {
    let result: Response = decode(bytes)?;
    validate_response(&result)?;
    Ok(result)
}

fn validate_response(response: &Response) -> anyhow::Result<()> {
    anyhow::ensure!(
        response.request_id != 0 && response.windows.len() <= MAX_WINDOWS,
        "invalid window response"
    );
    anyhow::ensure!(
        response.ok || response.windows.is_empty(),
        "denied window response contains windows"
    );
    anyhow::ensure!(
        !response.ok || response.error.is_none(),
        "successful window response contains an error"
    );
    if let Some(error) = &response.error {
        anyhow::ensure!(
            error.chars().count() <= MAX_ERROR_CHARS,
            "window response error exceeds limit"
        );
    }
    for window in &response.windows {
        anyhow::ensure!(
            !window.id.is_empty() && window.id.len() <= MAX_WINDOW_ID_BYTES,
            "invalid window ID"
        );
        anyhow::ensure!(
            window.title.chars().count() <= MAX_WINDOW_TITLE_CHARS,
            "window title exceeds limit"
        );
        anyhow::ensure!(
            window.application.chars().count() <= MAX_APPLICATION_CHARS,
            "window application exceeds limit"
        );
        // The current size may be smaller than the minimum a controller can
        // request (a small dialog is still a listed window), so only the hard
        // edge cap applies to it. Presets below are request targets and use
        // the full range.
        anyhow::ensure!(window.width <= MAX_WINDOW_EDGE, "invalid window width");
        anyhow::ensure!(window.height <= MAX_WINDOW_EDGE, "invalid window height");
        anyhow::ensure!(
            window.sizes.len() <= MAX_WINDOW_SIZES,
            "too many window sizes"
        );
        for (width, height) in &window.sizes {
            anyhow::ensure!(
                (MIN_WINDOW_EDGE..=MAX_WINDOW_EDGE).contains(width)
                    && (MIN_WINDOW_EDGE..=MAX_WINDOW_EDGE).contains(height),
                "invalid window size preset"
            );
        }
    }
    Ok(())
}

/// An explicit *per-user* opt-in. This marker is not authentication:
/// authorization still belongs to the active host session.
pub fn enabled() -> bool {
    crate::platform::paths::require_local_app_data()
        .ok()
        .is_some_and(|root| {
            root.join("OpenUUYC/private-window-control.enabled")
                .is_file()
        })
}

/// Install or revoke the per-user extension permission. Never requires UAC,
/// sudo, a persistent service, or a native driver.
pub fn set_enabled(value: bool) -> anyhow::Result<()> {
    let path = crate::platform::paths::require_local_app_data()?
        .join("OpenUUYC/private-window-control.enabled");
    if value {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, "enabled")?;
    } else if let Err(error) = std::fs::remove_file(&path) {
        if error.kind() != std::io::ErrorKind::NotFound {
            return Err(error.into());
        }
    }
    Ok(())
}

pub(crate) fn serve(bytes: &[u8], session_authorized: bool) -> Option<Vec<u8>> {
    if !is_packet(bytes) {
        return None;
    }
    // Even malformed packets receive at most a short denial, with no action.
    let request: Request = match decode::<Request>(bytes) {
        Ok(req) if req.request_id != 0 => req,
        _ => return Some(Vec::new()),
    };
    let mut response = Response {
        request_id: request.request_id,
        ..Default::default()
    };
    let result = (|| -> anyhow::Result<()> {
        anyhow::ensure!(
            session_authorized && enabled(),
            "window extension is disabled or remote input is not authorized"
        );
        match request.action.as_str() {
            "list" => {
                #[cfg(any(windows, target_os = "linux"))]
                {
                    response.windows = crate::platform::window_control::list()?
                        .into_iter()
                        .take(MAX_WINDOWS)
                        .collect();
                }
                #[cfg(not(any(windows, target_os = "linux")))]
                anyhow::bail!("window control is not supported on this platform");
                response.ok = true;
            }
            "focus" => {
                let id = request
                    .window_id
                    .as_deref()
                    .ok_or_else(|| anyhow::anyhow!("missing window ID"))?;
                anyhow::ensure!(
                    !id.is_empty() && id.len() <= MAX_WINDOW_ID_BYTES,
                    "invalid window ID"
                );
                #[cfg(any(windows, target_os = "linux"))]
                crate::platform::window_control::focus(id)?;
                #[cfg(not(any(windows, target_os = "linux")))]
                anyhow::bail!("window control is not supported on this platform");
                response.ok = true;
            }
            "resize" => {
                let id = request
                    .window_id
                    .as_deref()
                    .ok_or_else(|| anyhow::anyhow!("missing window ID"))?;
                let (width, height) = request
                    .size
                    .ok_or_else(|| anyhow::anyhow!("missing window size"))?;
                #[cfg(any(windows, target_os = "linux"))]
                {
                    crate::platform::window_control::resize(id, width, height)?;
                    // Reply with the window inventory the controlled side sees
                    // now, so the controller shows the size the window manager
                    // actually accepted instead of the size that was requested.
                    // A transient inventory failure must not turn a completed
                    // resize into an error.
                    match crate::platform::window_control::list() {
                        Ok(windows) => {
                            response.windows = windows.into_iter().take(MAX_WINDOWS).collect();
                        }
                        Err(error) => {
                            tracing::debug!(%error, "window inventory unavailable after resize");
                        }
                    }
                    response.ok = true;
                }
                #[cfg(not(any(windows, target_os = "linux")))]
                anyhow::bail!("window resize is not supported on this platform");
            }
            _ => anyhow::bail!("unsupported window action"),
        }
        Ok(())
    })();
    if let Err(error) = result {
        response.error = Some(format!("{error:#}").chars().take(MAX_ERROR_CHARS).collect());
    }
    Some(encode(&response).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wire_round_trip() {
        let request = Request {
            request_id: 7,
            action: "list".into(),
            window_id: None,
            ..Default::default()
        };
        let payload = encode_request(&request).unwrap();
        assert!(is_packet(&payload));
        let round: Request = decode(&payload).unwrap();
        assert_eq!(round.request_id, 7);
        let reply = encode(&Response {
            request_id: 7,
            ok: true,
            ..Default::default()
        })
        .unwrap();
        assert!(decode_response(&reply).unwrap().ok);
    }
    #[test]
    fn malformed_and_excessively_large_packets_do_not_execute() {
        assert!(serve(b"OUWC/1\0not json", true).unwrap().is_empty());
        let oversized = [MAGIC, &vec![b'x'; MAX_PACKET_BYTES]].concat();
        assert!(serve(&oversized, true).unwrap().is_empty());
    }
    #[test]
    fn requests_do_not_accept_unknown_actions_or_empty_targets() {
        let bad = Request {
            request_id: 1,
            action: "exec".into(),
            window_id: None,
            ..Default::default()
        };
        assert!(encode_request(&bad).is_err());
        let bad = Request {
            request_id: 1,
            action: "focus".into(),
            window_id: Some(String::new()),
            ..Default::default()
        };
        assert!(encode_request(&bad).is_err());
    }
    #[test]
    fn resize_needs_an_id_and_an_in_range_size_on_both_axes() {
        let request = |action: &str, id: Option<&str>, size: Option<(u32, u32)>| Request {
            request_id: 2,
            action: action.into(),
            window_id: id.map(str::to_owned),
            size,
            ..Default::default()
        };
        let id = Some("x11-window/42");
        assert!(encode_request(&request("resize", id, None)).is_err());
        assert!(encode_request(&request("resize", id, Some((MIN_WINDOW_EDGE - 1, 600)))).is_err());
        assert!(encode_request(&request("resize", id, Some((MAX_WINDOW_EDGE + 1, 600)))).is_err());
        assert!(encode_request(&request("resize", None, Some((800, 600)))).is_err());
        assert!(encode_request(&request("resize", id, Some((800, 600)))).is_ok());
        assert!(encode_request(&request("list", None, Some((800, 600)))).is_err());
        assert!(encode_request(&request("focus", id, Some((800, 600)))).is_err());
    }
    #[test]
    fn denied_session_returns_no_window_data() {
        let payload = encode_request(&Request {
            request_id: 4,
            action: "list".into(),
            window_id: None,
            ..Default::default()
        })
        .unwrap();
        let reply = decode_response(&serve(&payload, false).unwrap()).unwrap();
        assert!(!reply.ok);
        assert!(reply.windows.is_empty());
    }

    fn info(id: &str, title: &str, application: &str) -> WindowInfo {
        WindowInfo {
            id: id.into(),
            title: title.into(),
            application: application.into(),
            focused: false,
            ..Default::default()
        }
    }

    #[test]
    fn responses_enforce_metadata_limits_and_failure_shape() {
        let valid = Response {
            request_id: 1,
            ok: true,
            windows: vec![info(
                &"w".repeat(MAX_WINDOW_ID_BYTES),
                &"界".repeat(MAX_WINDOW_TITLE_CHARS),
                &"应".repeat(MAX_APPLICATION_CHARS),
            )],
            ..Default::default()
        };
        assert!(decode_response(&encode(&valid).unwrap()).is_ok());

        let invalid = vec![
            Response {
                windows: vec![info(&"w".repeat(MAX_WINDOW_ID_BYTES + 1), "title", "app")],
                ..valid.clone()
            },
            Response {
                windows: vec![info("id", &"界".repeat(MAX_WINDOW_TITLE_CHARS + 1), "app")],
                ..valid.clone()
            },
            Response {
                windows: vec![info(
                    "id",
                    "title",
                    &"应用".repeat(MAX_APPLICATION_CHARS + 1),
                )],
                ..valid.clone()
            },
            Response {
                ok: false,
                error: Some("拒绝".repeat(MAX_ERROR_CHARS + 1)),
                ..Default::default()
            },
            Response {
                ok: false,
                windows: vec![info("id", "title", "app")],
                ..Default::default()
            },
            Response {
                ok: true,
                error: Some("inconsistent".into()),
                ..Default::default()
            },
        ];
        for response in invalid {
            assert!(decode_response(&encode(&response).unwrap()).is_err());
        }
    }

    #[test]
    fn window_sizes_round_trip_and_legacy_peers_stay_readable() {
        let mut window = info("x11-window/1", "Editor", "foot");
        window.width = 800;
        window.height = 600;
        window.sizes = vec![(800, 600), (1920, 1080)];
        let response = Response {
            request_id: 1,
            ok: true,
            windows: vec![window],
            ..Default::default()
        };
        let decoded = decode_response(&encode(&response).unwrap()).unwrap();
        assert_eq!(decoded.windows[0].width, 800);
        assert_eq!(decoded.windows[0].height, 600);
        assert_eq!(decoded.windows[0].sizes, vec![(800, 600), (1920, 1080)]);

        // An older peer sends no size fields at all; that must still decode.
        let legacy = [
            MAGIC,
            br#"{"request_id":1,"ok":true,"windows":[{"id":"w","title":"t","application":"a","focused":false}]}"#,
        ]
        .concat();
        let decoded = decode_response(&legacy).unwrap();
        assert_eq!(decoded.windows[0].width, 0);
        assert_eq!(decoded.windows[0].height, 0);
        assert!(decoded.windows[0].sizes.is_empty());
    }

    #[test]
    fn out_of_range_window_sizes_are_rejected() {
        let sized = |width: u32, height: u32, sizes: Vec<(u32, u32)>| {
            let mut window = info("id", "title", "app");
            window.width = width;
            window.height = height;
            window.sizes = sizes;
            Response {
                request_id: 1,
                ok: true,
                windows: vec![window],
                ..Default::default()
            }
        };
        for response in [
            sized(MAX_WINDOW_EDGE + 1, 600, Vec::new()),
            sized(800, MAX_WINDOW_EDGE + 1, Vec::new()),
            sized(800, 600, vec![(MIN_WINDOW_EDGE - 1, 600)]),
            sized(800, 600, vec![(800, MAX_WINDOW_EDGE + 1)]),
            sized(
                800,
                600,
                (0..=MAX_WINDOW_SIZES)
                    .map(|_| (800, 600))
                    .collect::<Vec<_>>(),
            ),
        ] {
            assert!(decode_response(&encode(&response).unwrap()).is_err());
        }
        assert!(decode_response(&encode(&sized(0, 0, Vec::new())).unwrap()).is_ok());
    }
}
