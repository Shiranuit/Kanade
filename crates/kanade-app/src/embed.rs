//! Keeps a plugin's interface where the window has room for it. The interface belongs to the plugin's
//! own process; here it is only told where to be.

use std::sync::Arc;

use eframe::egui::ViewportId;
use kanade_plugins::Remote;

pub struct Target {
    pub remote: Arc<Remote>,
    pub window: ViewportId,
    /// Left, top, width and height in pixels of that window.
    pub area: [i32; 4],
    pub scroll: [i32; 2],
}

#[derive(Default)]
pub struct Placed {
    now: Option<(Arc<Remote>, isize, [i32; 4], [i32; 2])>,
}

impl Placed {
    /// `press`: the window a mouse button went down in. The keyboard then belongs to Kanade again.
    pub fn follow(&mut self, wanted: Option<Target>, press: Option<ViewportId>) {
        let next = wanted.and_then(|w| Some((w.window, handle(w.window)?, w))).map(|(v, h, w)| (v, (w.remote, h, w.area, w.scroll)));
        if let Some(old) = &self.now
            && next.as_ref().is_none_or(|n| !Arc::ptr_eq(&n.1.0, &old.0)) { old.0.place(0, [0; 4], [0; 2]) }
        if let Some((window, n)) = &next {
            let same = self.now.as_ref().is_some_and(|o| Arc::ptr_eq(&o.0, &n.0) && (o.1, o.2, o.3) == (n.1, n.2, n.3));
            if !same { n.0.place(n.1, n.2, n.3) }
            if press == Some(*window) { focus(n.1) }
        }
        self.now = next.map(|n| n.1);
    }
}

/// Windows made here carry their viewport's mark, so that each can be found again.
#[cfg(windows)]
fn handle(v: ViewportId) -> Option<isize> {
    HANDLES.with_borrow(|h| h.iter().find(|x| x.0 == v).map(|x| x.1))
}
#[cfg(windows)]
thread_local! {
    static HANDLES: std::cell::RefCell<Vec<(ViewportId, isize)>> = const { std::cell::RefCell::new(vec![]) };
}

/// Learns which window of Windows belongs to a viewport, by its title.
#[cfg(windows)]
pub fn learn(v: ViewportId, title: &str) {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumThreadWindows, GetWindowTextW, IsWindow};
    if handle(v).is_some_and(|h| unsafe { IsWindow(h as HWND) } != 0) { return }
    unsafe extern "system" fn each(w: HWND, out: LPARAM) -> i32 {
        let out = unsafe { &mut *(out as *mut (Vec<u16>, isize)) };
        let mut text = [0u16; 512];
        let n = unsafe { GetWindowTextW(w, text.as_mut_ptr(), text.len() as i32) }.max(0) as usize;
        if text[..n] == out.0[..] { out.1 = w as isize; return 0 }
        1
    }
    let mut find = (title.encode_utf16().take(511).collect::<Vec<u16>>(), 0isize);
    unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(each), &mut find as *mut _ as LPARAM) };
    HANDLES.with_borrow_mut(|h| {
        h.retain(|x| x.0 != v);
        if find.1 != 0 { h.push((v, find.1)) }
    });
}
#[cfg(windows)]
fn focus(window: isize) {
    unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(window as _) };
}

#[cfg(not(windows))]
fn handle(_: ViewportId) -> Option<isize> {
    None
}
#[cfg(not(windows))]
pub fn learn(_: ViewportId, _: &str) {}
#[cfg(not(windows))]
fn focus(_: isize) {}
