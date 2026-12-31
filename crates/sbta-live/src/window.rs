// Native OS desktop window shell (`tao` + `wry` WebView) for SBTA.
// Keeps full standard OS window decorations, original SBTA icon assets, and
// Wayland/X11 `app_id = "sbta-live"` binding for Linux dock matching.

#![forbid(unsafe_code)]

use std::io::Cursor;
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    window::{Icon, WindowBuilder},
};
use wry::WebViewBuilder;

#[cfg(target_os = "linux")]
use tao::platform::unix::WindowExtUnix;
#[cfg(target_os = "linux")]
use wry::WebViewBuilderExtUnix;

#[cfg(target_os = "windows")]
use tao::dpi::PhysicalSize;
#[cfg(target_os = "windows")]
use tao::platform::windows::{IconExtWindows, WindowBuilderExtWindows};

pub const EMBEDDED_LOGO_PNG: &[u8] = include_bytes!("../../../assets/sbta-logo.png");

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

/// Launches the native OS window hosting the local SBTA daemon UI.
/// Must be called on the main OS thread.
pub fn launch_native_window(url: &str, title: &str) -> Result<&'static str, String> {
    #[cfg(target_os = "linux")]
    {
        gtk::glib::set_prgname(Some("sbta-live"));
        gtk::glib::set_application_name("SBTA");
    }

    let event_loop = EventLoopBuilder::<()>::with_user_event().build();
    let mut wb = WindowBuilder::new()
        .with_title(title)
        .with_decorations(true)
        .with_inner_size(LogicalSize::new(1420.0, 900.0))
        .with_min_inner_size(LogicalSize::new(920.0, 620.0))
        .with_resizable(true);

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

    let allowed_port = extract_local_port(url).unwrap_or(8795);
    let builder = WebViewBuilder::new()
        .with_url(url)
        .with_initialization_script("window.__SBTA_NATIVE__ = true;")
        .with_navigation_handler(move |nav_url| is_allowed_navigation(&nav_url, allowed_port));

    #[cfg(target_os = "linux")]
    let _webview = {
        let vbox = window
            .default_vbox()
            .ok_or_else(|| "GTK default_vbox unavailable on native window".to_string())?;
        builder
            .build_gtk(vbox)
            .map_err(|e| format!("failed creating WebKitGTK webview: {e}"))?
    };

    #[cfg(not(target_os = "linux"))]
    let _webview = builder
        .build(&window)
        .map_err(|e| format!("failed creating native webview: {e}"))?;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        if let Event::WindowEvent {
            event: WindowEvent::CloseRequested,
            ..
        } = event
        {
            *control_flow = ControlFlow::Exit;
        }
    });
}
