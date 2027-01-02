// Native OS desktop window shell (`tao` + `wry` WebView) for SBTA.
// Frameless unified outer chrome shell (OpenCode-style single outer frame with
// internal workspace square), IPC-bridged drag/minimize/maximize/close and 8-way
// edge resizing, original SBTA icon assets, Wayland/X11 `app_id = "sbta-live"`
// binding for Linux dock matching, smooth mobile form-factor resizing down to
// `360px` wide, and persisted window geometry in SQLite `workspace_prefs`.
// edit: OpenCode (Gemini 4 Neon), 2027-01-02 — switch to frameless unified chrome shell with wry IPC window actions & edge resizing.

#![forbid(unsafe_code)]

use sbta_store::{
    WindowGeometry, DEFAULT_WINDOW_HEIGHT, DEFAULT_WINDOW_WIDTH, MIN_WINDOW_HEIGHT,
    MIN_WINDOW_WIDTH,
};
use std::io::Cursor;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tao::{
    dpi::{LogicalPosition, LogicalSize},
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    window::{Icon, ResizeDirection, WindowBuilder},
};
use wry::{WebContext, WebViewBuilder};

#[cfg(target_os = "linux")]
use gtk::prelude::WidgetExt;
#[cfg(target_os = "linux")]
use tao::platform::unix::WindowExtUnix;
#[cfg(target_os = "linux")]
use wry::WebViewBuilderExtUnix;

#[cfg(target_os = "windows")]
use tao::dpi::PhysicalSize;
#[cfg(target_os = "windows")]
use tao::platform::windows::{IconExtWindows, WindowBuilderExtWindows};

pub const EMBEDDED_LOGO_PNG: &[u8] = include_bytes!("../../../assets/sbta-logo.png");
const GEOMETRY_SAVE_DEBOUNCE: Duration = Duration::from_millis(400);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WindowCmd {
    Minimize,
    ToggleMaximize,
    Close,
    DragWindow,
    Resize(ResizeDirection),
}

fn parse_window_ipc_cmd(raw: &str) -> Option<WindowCmd> {
    match raw.trim() {
        "win:minimize" | "minimize" => Some(WindowCmd::Minimize),
        "win:toggle_maximize" | "toggle_maximize" => Some(WindowCmd::ToggleMaximize),
        "win:close" | "close" => Some(WindowCmd::Close),
        "win:drag" | "drag" => Some(WindowCmd::DragWindow),
        "win:resize:n" => Some(WindowCmd::Resize(ResizeDirection::North)),
        "win:resize:s" => Some(WindowCmd::Resize(ResizeDirection::South)),
        "win:resize:e" => Some(WindowCmd::Resize(ResizeDirection::East)),
        "win:resize:w" => Some(WindowCmd::Resize(ResizeDirection::West)),
        "win:resize:ne" => Some(WindowCmd::Resize(ResizeDirection::NorthEast)),
        "win:resize:nw" => Some(WindowCmd::Resize(ResizeDirection::NorthWest)),
        "win:resize:se" => Some(WindowCmd::Resize(ResizeDirection::SouthEast)),
        "win:resize:sw" => Some(WindowCmd::Resize(ResizeDirection::SouthWest)),
        _ => None,
    }
}

fn downsample_rgba_half(src: &[u8], w: u32, h: u32) -> (Vec<u8>, u32, u32) {
    let nw = (w / 2).max(1);
    let nh = (h / 2).max(1);
    let mut out = vec![0u8; (nw * nh * 4) as usize];
    for y in 0..nh {
        for x in 0..nw {
            let mut sum = [0u32; 4];
            let mut cnt = 0u32;
            for dy in 0..2 {
                for dx in 0..2 {
                    let sx = (x * 2 + dx).min(w.saturating_sub(1));
                    let sy = (y * 2 + dy).min(h.saturating_sub(1));
                    let idx = ((sy * w + sx) * 4) as usize;
                    if idx + 3 < src.len() {
                        for c in 0..4 {
                            sum[c] += src[idx + c] as u32;
                        }
                        cnt += 1;
                    }
                }
            }
            let oidx = ((y * nw + x) * 4) as usize;
            if cnt > 0 && oidx + 3 < out.len() {
                for c in 0..4 {
                    out[oidx + c] = (sum[c] / cnt) as u8;
                }
            }
        }
    }
    (out, nw, nh)
}

fn decode_embedded_icon() -> Option<Icon> {
    let decoder = png::Decoder::new(Cursor::new(EMBEDDED_LOGO_PNG));
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let raw = &buf[..info.buffer_size()];
    let mut rgba = match info.color_type {
        png::ColorType::Rgba => raw.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for chunk in raw.chunks_exact(3) {
                out.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for chunk in raw.chunks_exact(2) {
                out.extend_from_slice(&[chunk[0], chunk[0], chunk[0], chunk[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for &g in raw {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        _ => return None,
    };
    let (mut w, mut h) = (info.width, info.height);
    while w > 256 || h > 256 {
        let (next, nw, nh) = downsample_rgba_half(&rgba, w, h);
        rgba = next;
        w = nw;
        h = nh;
    }
    Icon::from_rgba(rgba, w, h).ok()
}

fn extract_local_port(url: &str) -> Option<u16> {
    let rest = url
        .strip_prefix("http://127.0.0.1:")
        .or_else(|| url.strip_prefix("http://localhost:"))?;
    rest.split(|c| matches!(c, '/' | '?' | '#'))
        .next()?
        .parse::<u16>()
        .ok()
}

fn is_allowed_navigation(nav_url: &str, allowed_port: u16) -> bool {
    let trimmed = nav_url.trim();
    if trimmed.starts_with("blob:") {
        return true;
    }
    for prefix in [
        format!("http://127.0.0.1:{allowed_port}"),
        format!("http://localhost:{allowed_port}"),
    ] {
        if let Some(rest) = trimmed.strip_prefix(&prefix) {
            if rest.is_empty()
                || rest.starts_with('/')
                || rest.starts_with('?')
                || rest.starts_with('#')
            {
                return true;
            }
        }
    }
    false
}

/// Launches the native OS window hosting the local SBTA daemon UI with default geometry.
pub fn launch_native_window(url: &str, title: &str) -> Result<&'static str, String> {
    launch_native_window_with_geometry(url, title, None, |_| {})
}

fn resolve_webview_data_dir(custom: Option<PathBuf>) -> PathBuf {
    custom.unwrap_or_else(|| crate::updater::sbta_user_root_dir().join("webview"))
}

/// Launches the native OS window with persisted `WindowGeometry` and smooth `360px` mobile
/// resizing without clamping glitches. Must be called on the main OS thread.
pub fn launch_native_window_with_geometry<F>(
    url: &str,
    title: &str,
    initial_geometry: Option<WindowGeometry>,
    on_save_geometry: F,
) -> Result<&'static str, String>
where
    F: FnMut(WindowGeometry) + 'static,
{
    launch_native_window_with_geometry_and_data_dir(
        url,
        title,
        initial_geometry,
        Some(resolve_webview_data_dir(None)),
        on_save_geometry,
    )
}

/// Launches the frameless native OS window with unified chrome IPC controls, persisted
/// `WindowGeometry`, smooth `360px` resizing, and an explicit user-writable `WebContext`
/// data directory. Must be called on the main OS thread.
pub fn launch_native_window_with_geometry_and_data_dir<F>(
    url: &str,
    title: &str,
    initial_geometry: Option<WindowGeometry>,
    webview_data_dir: Option<PathBuf>,
    mut on_save_geometry: F,
) -> Result<&'static str, String>
where
    F: FnMut(WindowGeometry) + 'static,
{
    #[cfg(target_os = "linux")]
    {
        gtk::glib::set_prgname(Some("sbta-live"));
        gtk::glib::set_application_name("SBTA");
    }

    let start_geom = initial_geometry
        .map(|g| WindowGeometry::clamp_valid(g.width, g.height, g.x, g.y))
        .unwrap_or_else(|| WindowGeometry {
            width: DEFAULT_WINDOW_WIDTH,
            height: DEFAULT_WINDOW_HEIGHT,
            x: None,
            y: None,
        });

    let event_loop = EventLoopBuilder::<WindowCmd>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    debug_assert_eq!(MIN_WINDOW_WIDTH, 360);
    debug_assert_eq!(MIN_WINDOW_HEIGHT, 480);
    let mut wb = WindowBuilder::new()
        .with_title(title)
        .with_decorations(false)
        .with_inner_size(LogicalSize::new(
            start_geom.width as f64,
            start_geom.height as f64,
        ))
        .with_min_inner_size(LogicalSize::new(360.0, 480.0))
        .with_resizable(true);

    if let (Some(px), Some(py)) = (start_geom.x, start_geom.y) {
        wb = wb.with_position(LogicalPosition::new(px as f64, py as f64));
    }

    #[cfg(target_os = "windows")]
    {
        let window_icon = Icon::from_resource(1, Some(PhysicalSize::new(32, 32)))
            .ok()
            .or_else(decode_embedded_icon);
        let taskbar_icon = Icon::from_resource(1, None)
            .ok()
            .or_else(decode_embedded_icon);
        if let Some(icon) = window_icon {
            wb = wb.with_window_icon(Some(icon));
        }
        if let Some(icon) = taskbar_icon {
            wb = wb.with_taskbar_icon(Some(icon));
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Some(icon) = decode_embedded_icon() {
            wb = wb.with_window_icon(Some(icon));
        }
    }

    let window = wb
        .build(&event_loop)
        .map_err(|e| format!("failed creating native SBTA window: {e}"))?;

    let resolved_wv_dir = resolve_webview_data_dir(webview_data_dir);
    let _ = std::fs::create_dir_all(&resolved_wv_dir);
    let mut web_context = WebContext::new(Some(resolved_wv_dir));
    let allowed_port = extract_local_port(url).unwrap_or(8795);
    let ipc_proxy = proxy.clone();
    let builder = WebViewBuilder::with_web_context(&mut web_context)
        .with_url(url)
        .with_initialization_script(
            "window.__SBTA_NATIVE__ = true; window.__SBTA_FRAMELESS__ = true;",
        )
        .with_ipc_handler(move |req| {
            if let Some(cmd) = parse_window_ipc_cmd(req.body()) {
                let _ = ipc_proxy.send_event(cmd);
            }
        })
        .with_navigation_handler(move |nav_url| is_allowed_navigation(&nav_url, allowed_port));

    #[cfg(target_os = "linux")]
    let webview = {
        let vbox = window
            .default_vbox()
            .ok_or_else(|| "GTK default_vbox unavailable on native window".to_string())?;
        // Ensure GTK container allows shrinking smoothly down to 360px mobile width without bounce.
        vbox.set_size_request(MIN_WINDOW_WIDTH as i32, MIN_WINDOW_HEIGHT as i32);
        let wv = builder
            .build_gtk(vbox)
            .map_err(|e| format!("failed creating WebKitGTK webview: {e}"))?;
        wv
    };

    #[cfg(not(target_os = "linux"))]
    let webview = builder
        .build(&window)
        .map_err(|e| format!("failed creating native webview: {e}"))?;

    let mut tracked_geom = start_geom;
    let mut dirty = false;
    let mut last_saved_at = Instant::now();
    let mut last_maximized = window.is_maximized();

    event_loop.run(move |event, _, control_flow| {
        let _keep_web_context_alive = &web_context;
        *control_flow = ControlFlow::Wait;

        match event {
            Event::UserEvent(cmd) => match cmd {
                WindowCmd::Minimize => {
                    window.set_minimized(true);
                }
                WindowCmd::ToggleMaximize => {
                    let next_max = !window.is_maximized();
                    window.set_maximized(next_max);
                    last_maximized = next_max;
                    let js = if next_max {
                        "window.__SBTA_SET_MAXIMIZED__ && window.__SBTA_SET_MAXIMIZED__(true);"
                    } else {
                        "window.__SBTA_SET_MAXIMIZED__ && window.__SBTA_SET_MAXIMIZED__(false);"
                    };
                    let _ = webview.evaluate_script(js);
                }
                WindowCmd::DragWindow => {
                    let _ = window.drag_window();
                }
                WindowCmd::Resize(dir) => {
                    let _ = window.drag_resize_window(dir);
                }
                WindowCmd::Close => {
                    if dirty {
                        on_save_geometry(tracked_geom.clone());
                        dirty = false;
                    }
                    *control_flow = ControlFlow::Exit;
                }
            },
            Event::WindowEvent {
                event: WindowEvent::Resized(phys_size),
                ..
            } => {
                let is_max = window.is_maximized();
                if is_max != last_maximized {
                    last_maximized = is_max;
                    let js = if is_max {
                        "window.__SBTA_SET_MAXIMIZED__ && window.__SBTA_SET_MAXIMIZED__(true);"
                    } else {
                        "window.__SBTA_SET_MAXIMIZED__ && window.__SBTA_SET_MAXIMIZED__(false);"
                    };
                    let _ = webview.evaluate_script(js);
                }
                if !is_max {
                    let scale = window.scale_factor().max(0.5);
                    let logical = phys_size.to_logical::<f64>(scale);
                    let next = WindowGeometry::clamp_valid(
                        logical.width.round() as u32,
                        logical.height.round() as u32,
                        tracked_geom.x,
                        tracked_geom.y,
                    );
                    if next != tracked_geom {
                        tracked_geom = next;
                        dirty = true;
                        if last_saved_at.elapsed() >= GEOMETRY_SAVE_DEBOUNCE {
                            on_save_geometry(tracked_geom.clone());
                            last_saved_at = Instant::now();
                            dirty = false;
                        }
                    }
                }
            }
            Event::WindowEvent {
                event: WindowEvent::Moved(phys_pos),
                ..
            } => {
                if !window.is_maximized() {
                    let scale = window.scale_factor().max(0.5);
                    let logical = phys_pos.to_logical::<f64>(scale);
                    let next = WindowGeometry::clamp_valid(
                        tracked_geom.width,
                        tracked_geom.height,
                        Some(logical.x.round() as i32),
                        Some(logical.y.round() as i32),
                    );
                    if next != tracked_geom {
                        tracked_geom = next;
                        dirty = true;
                        if last_saved_at.elapsed() >= GEOMETRY_SAVE_DEBOUNCE {
                            on_save_geometry(tracked_geom.clone());
                            last_saved_at = Instant::now();
                            dirty = false;
                        }
                    }
                }
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if dirty {
                    on_save_geometry(tracked_geom.clone());
                    dirty = false;
                }
                *control_flow = ControlFlow::Exit;
            }
            Event::LoopDestroyed => {
                if dirty {
                    on_save_geometry(tracked_geom.clone());
                    dirty = false;
                }
            }
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_window_supports_360px_mobile_width_and_strict_local_navigation() {
        assert_eq!(MIN_WINDOW_WIDTH, 360);
        assert_eq!(MIN_WINDOW_HEIGHT, 480);
        let geom = WindowGeometry::clamp_valid(360, 720, Some(24), Some(48));
        assert_eq!(geom.width, 360);
        assert_eq!(geom.height, 720);

        assert_eq!(extract_local_port("http://127.0.0.1:8795/"), Some(8795));
        assert_eq!(extract_local_port("http://localhost:18791?x=1"), Some(18791));
        assert!(is_allowed_navigation("http://127.0.0.1:8795/", 8795));
        assert!(is_allowed_navigation("blob:http://127.0.0.1:8795/abc", 8795));
        assert!(!is_allowed_navigation("https://evil.example.com/", 8795));
        assert!(decode_embedded_icon().is_some());

        assert_eq!(parse_window_ipc_cmd("win:minimize"), Some(WindowCmd::Minimize));
        assert_eq!(parse_window_ipc_cmd("win:toggle_maximize"), Some(WindowCmd::ToggleMaximize));
        assert_eq!(parse_window_ipc_cmd("win:close"), Some(WindowCmd::Close));
        assert_eq!(parse_window_ipc_cmd("win:drag"), Some(WindowCmd::DragWindow));
        assert_eq!(parse_window_ipc_cmd("win:resize:se"), Some(WindowCmd::Resize(ResizeDirection::SouthEast)));
        assert_eq!(parse_window_ipc_cmd("unknown"), None);

        let default_wv = resolve_webview_data_dir(None);
        assert_eq!(
            default_wv.file_name().and_then(|s| s.to_str()),
            Some("webview")
        );
        let custom_wv = std::env::temp_dir().join("sbta_custom_webview");
        assert_eq!(resolve_webview_data_dir(Some(custom_wv.clone())), custom_wv);
    }
}
