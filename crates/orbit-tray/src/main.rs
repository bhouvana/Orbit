//! `orbit-tray`: a small, always-on tray icon showing Core's live status
//! (GEN 19, directive §32's "system tray"). Polls `Status` over the same
//! IPC path every other client uses (`orbit-ipc`, unchanged) — no new
//! protocol, no new Core-side code. Quit from the tray menu exits cleanly.

use interprocess::local_socket::{traits::Stream as _, GenericNamespaced, Stream, ToNsName};
use orbit_ipc::{read_message, write_message, Request, RequestBody, Response, ResponseBody};
use std::io::BufReader;
use std::time::Duration;
use tray_icon::{
    menu::{Menu, MenuEvent, MenuItem},
    Icon, TrayIconBuilder,
};

/// One real `Status` round trip, same as every other client — `None` on
/// any failure (Core not running, pipe busy, malformed response), which
/// the caller renders as "not running" rather than propagating an error
/// from a background polling loop.
fn query_status() -> Option<String> {
    let name = orbit_ipc::PIPE_NAME
        .to_string()
        .to_ns_name::<GenericNamespaced>()
        .ok()?;
    let mut conn = Stream::connect(name).ok()?;
    write_message(&mut conn, &Request::new(RequestBody::Status)).ok()?;
    let mut reader = BufReader::new(conn);
    let resp: Response = read_message(&mut reader).ok()??;
    match resp.body {
        ResponseBody::Status { pid, uptime_secs, version, etw_process_active, etw_file_active, etw_network_active, .. } => Some(format!(
            "Orbit Core v{version}\npid={pid} uptime={uptime_secs}s\netw: process={etw_process_active} file={etw_file_active} net={etw_network_active}"
        )),
        _ => None,
    }
}

/// A plain solid-color square, not a bundled asset — this generation has
/// no real icon file to source or verify licensing for; a real designed
/// icon is a small, separate, future addition.
fn placeholder_icon() -> Icon {
    let size = 16u32;
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for _ in 0..(size * size) {
        rgba.extend_from_slice(&[0x2b, 0x7a, 0xe4, 0xff]);
    }
    Icon::from_rgba(rgba, size, size)
        .expect("a fixed, valid 16x16 RGBA buffer must build a valid icon")
}

fn main() {
    let quit_item = MenuItem::new("Quit", true, None);
    let menu = Menu::new();
    menu.append(&quit_item)
        .expect("append to a freshly built menu cannot fail");

    let tray = TrayIconBuilder::new()
        .with_icon(placeholder_icon())
        .with_tooltip(query_status().unwrap_or_else(|| "Orbit: not running".to_string()))
        .with_menu(Box::new(menu))
        .build()
        .expect("build a real tray icon");

    let menu_rx = MenuEvent::receiver();
    let mut last_poll = std::time::Instant::now() - Duration::from_secs(10);

    // Real Win32 message pump: on Windows, tray-icon's hidden window needs
    // real messages pumped on this thread to process menu clicks / icon
    // callbacks — a bare sleep-polling loop with no message pump isn't
    // documented as sufficient (verified against the crate's own docs
    // before writing this, not assumed).
    loop {
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{
                DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
            };
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        if let Ok(event) = menu_rx.try_recv() {
            if event.id == quit_item.id() {
                break;
            }
        }

        if last_poll.elapsed() >= Duration::from_secs(3) {
            let status = query_status().unwrap_or_else(|| "Orbit: not running".to_string());
            let _ = tray.set_tooltip(Some(status));
            last_poll = std::time::Instant::now();
        }

        std::thread::sleep(Duration::from_millis(50));
    }
}
