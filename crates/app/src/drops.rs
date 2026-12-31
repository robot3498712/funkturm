//! Where the mouse is when files are dropped. The window system's drop event does not say, and
//! ordinary mouse events stop while Explorer and others are dragging.

use slint::winit_030::winit::window::Window;

#[cfg(windows)]
pub fn pointer_x(window: &Window) -> Option<f64> {
    use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
    let mut point = POINT { x: 0, y: 0 };
    // SAFETY: point is valid writable storage for the duration of this call.
    if unsafe { GetCursorPos(&mut point) } == 0 {
        return None;
    }
    Some(f64::from(point.x - window.inner_position().ok()?.x))
}

#[cfg(target_os = "linux")]
pub fn pointer_x(window: &Window) -> Option<f64> {
    use x11rb::{connection::Connection, protocol::xproto::ConnectionExt};
    let (conn, screen) = x11rb::connect(None).ok()?;
    let point = conn
        .query_pointer(conn.setup().roots[screen].root)
        .ok()?
        .reply()
        .ok()?;
    Some(f64::from(
        i32::from(point.root_x) - window.inner_position().ok()?.x,
    ))
}

#[cfg(target_os = "macos")]
pub fn pointer_x(window: &Window) -> Option<f64> {
    let point = objc2_app_kit::NSEvent::mouseLocation();
    // Points, while the window counts pixels.
    Some(point.x * window.scale_factor() - f64::from(window.inner_position().ok()?.x))
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn pointer_x(_: &Window) -> Option<f64> {
    None
}
