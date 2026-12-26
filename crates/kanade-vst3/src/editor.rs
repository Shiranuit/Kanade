//! A window that holds a plugin's own interface (Windows).

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Once;

use vst3::Steinberg::*;
use vst3::{Class, ComPtr, ComWrapper};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::{Plugin, Result, fail};

/// What a plugin shows, whatever kind of plugin it is.
pub trait Face {
    fn resizable(&self) -> bool { false }
    fn size(&self) -> Option<(i32, i32)>;
    /// Draws itself into this window from now on.
    fn attach(&self, window: isize) -> Result<()>;
    fn resized(&self, _width: i32, _height: i32) {}
    /// Called often while it is open. Gives the size it wants from now on, if that is new.
    fn idle(&self) -> Option<(i32, i32)> { None }
    fn detach(&self);
}

struct View {
    view: ComPtr<IPlugView>,
    frame: ComWrapper<Frame>,
    name: String,
}

impl Face for View {
    fn resizable(&self) -> bool {
        unsafe { self.view.canResize() == kResultOk }
    }
    fn size(&self) -> Option<(i32, i32)> {
        unsafe {
            let mut size: ViewRect = std::mem::zeroed();
            (self.view.getSize(&mut size) == kResultOk && size.right > size.left).then_some((size.right - size.left, size.bottom - size.top))
        }
    }
    fn attach(&self, window: isize) -> Result<()> {
        self.frame.window.set(window as HWND);
        unsafe {
            if let Some(f) = self.frame.to_com_ptr::<IPlugFrame>() { self.view.setFrame(f.as_ptr()); }
            if self.view.attached(window as *mut _, c"HWND".as_ptr()) != kResultOk {
                self.view.setFrame(std::ptr::null_mut());
                return fail(format!("{} could not open its window", self.name));
            }
        }
        Ok(())
    }
    fn resized(&self, width: i32, height: i32) {
        let mut size = ViewRect { left: 0, top: 0, right: width, bottom: height };
        unsafe { self.view.onSize(&mut size) };
    }
    fn detach(&self) {
        unsafe {
            self.view.setFrame(std::ptr::null_mut());
            self.view.removed();
        }
    }
}

impl Plugin {
    /// Its interface, ready for a window.
    pub fn face(&self) -> Result<Box<dyn Face>> {
        let Some(view) = self.create_view() else { return fail(format!("{} has no window", self.info.name)) };
        if unsafe { view.isPlatformTypeSupported(c"HWND".as_ptr()) } != kResultOk {
            return fail(format!("{} has no Windows interface", self.info.name));
        }
        Ok(Box::new(View { view, frame: ComWrapper::new(Frame { window: Cell::new(std::ptr::null_mut()) }), name: self.info.name.clone() }))
    }
}

struct Frame {
    window: Cell<HWND>,
}

impl Class for Frame {
    type Interfaces = (IPlugFrame,);
}

impl IPlugFrameTrait for Frame {
    unsafe fn resizeView(&self, view: *mut IPlugView, size: *mut ViewRect) -> tresult {
        let Some(view) = (unsafe { vst3::ComRef::from_raw(view) }) else { return kInvalidArgument };
        if size.is_null() {
            return kInvalidArgument;
        }
        unsafe {
            let r = *size;
            fit(self.window.get(), r.right - r.left, r.bottom - r.top);
            view.onSize(size)
        }
    }
}

struct Shared {
    face: Box<dyn Face>,
    closed: Cell<bool>,
}

/// An open plugin window. Closing it (by the user or by dropping this) detaches the plugin.
pub struct Editor {
    window: HWND,
    /// Shows part of `window` inside another program's window. Null when it stands on its own.
    holder: HWND,
    parent: HWND,
    shared: Rc<Shared>,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

unsafe fn fit(window: HWND, width: i32, height: i32) {
    unsafe {
        let mut r = RECT { left: 0, top: 0, right: width, bottom: height };
        AdjustWindowRectEx(&mut r, GetWindowLongW(window, GWL_STYLE) as u32, 0, GetWindowLongW(window, GWL_EXSTYLE) as u32);
        SetWindowPos(window, std::ptr::null_mut(), 0, 0, r.right - r.left, r.bottom - r.top, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let shared = GetWindowLongPtrW(window, GWLP_USERDATA) as *const Shared;
        match message {
            // The window around it went away.
            WM_DESTROY if !shared.is_null() => {
                (*shared).closed.set(true);
                0
            }
            WM_CLOSE if !shared.is_null() => {
                (*shared).closed.set(true);
                ShowWindow(window, SW_HIDE);
                0
            }
            WM_SIZE if !shared.is_null() && w != SIZE_MINIMIZED as usize => {
                let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
                GetClientRect(window, &mut r);
                if (*shared).face.resizable() { (*shared).face.resized(r.right, r.bottom) }
                0
            }
            _ => DefWindowProcW(window, message, w, l),
        }
    }
}

impl Editor {
    /// In a window of its own, or inside `parent` when that is not 0. Then it stays hidden until `place`.
    pub fn open(face: Box<dyn Face>, title: &str, parent: isize) -> Result<Self> {
        let parent = parent as HWND;
        static REGISTER: Once = Once::new();
        let class = wide("KanadePluginWindow");
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            REGISTER.call_once(|| {
                let c = WNDCLASSW {
                    style: CS_DBLCLKS,
                    lpfnWndProc: Some(window_proc),
                    cbClsExtra: 0,
                    cbWndExtra: 0,
                    hInstance: instance,
                    hIcon: std::ptr::null_mut(),
                    hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                    hbrBackground: std::ptr::null_mut(),
                    lpszMenuName: std::ptr::null(),
                    lpszClassName: class.as_ptr(),
                };
                RegisterClassW(&c);
            });
            let resizable = face.resizable();
            let holder = if parent.is_null() { std::ptr::null_mut() } else {
                CreateWindowExW(0, class.as_ptr(), std::ptr::null(), WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS, 0, 0, 10, 10, parent, std::ptr::null_mut(), instance, std::ptr::null())
            };
            if !parent.is_null() && holder.is_null() {
                return fail("Windows could not put the plugin's interface into Kanade");
            }
            let style = if !holder.is_null() { WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN } else { WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN | if resizable { WS_THICKFRAME | WS_MAXIMIZEBOX } else { 0 } };
            let at = if holder.is_null() { CW_USEDEFAULT } else { 0 };
            let name = wide(title);
            let window = CreateWindowExW(0, class.as_ptr(), name.as_ptr(), style, at, at, 800, 600, holder, std::ptr::null_mut(), instance, std::ptr::null());
            if window.is_null() {
                DestroyWindow(holder);
                return fail("Windows could not create the plugin's window");
            }
            if let Some((w, h)) = face.size() { fit(window, w, h) }
            if let Err(e) = face.attach(window as isize) {
                DestroyWindow(window);
                DestroyWindow(holder);
                return Err(e);
            }
            // Some only know it once they are there.
            if let Some((w, h)) = face.size() { fit(window, w, h) }
            let shared = Rc::new(Shared { face, closed: Cell::new(false) });
            SetWindowLongPtrW(window, GWLP_USERDATA, Rc::as_ptr(&shared) as isize);
            if holder.is_null() { ShowWindow(window, SW_SHOWNORMAL); }
            Ok(Self { window, holder, parent, shared })
        }
    }

    /// To be called often.
    pub fn idle(&self) {
        if let Some((w, h)) = self.shared.face.idle() { unsafe { fit(self.window, w, h) } }
    }

    pub fn is_closed(&self) -> bool {
        self.shared.closed.get()
    }

    /// The window it was put into, or 0.
    pub fn parent(&self) -> isize {
        self.parent as isize
    }

    /// Shows the part of it that starts at `scroll` in an area of the window around it.
    pub fn place(&self, [x, y, w, h]: [i32; 4], scroll: [i32; 2]) {
        unsafe {
            SetWindowPos(self.window, std::ptr::null_mut(), -scroll[0], -scroll[1], 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            SetWindowPos(self.holder, HWND_TOP, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
    }
    /// Hides it, ready to come back at once.
    pub fn park(&self) {
        unsafe { ShowWindow(self.holder, SW_HIDE) };
    }

    pub fn focus(&self) {
        unsafe { SetForegroundWindow(self.window) };
    }

    pub fn window(&self) -> isize {
        self.window as isize
    }

    pub fn size(&self) -> (i32, i32) {
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        unsafe { GetClientRect(self.window, &mut r) };
        (r.right, r.bottom)
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        unsafe {
            SetWindowLongPtrW(self.window, GWLP_USERDATA, 0);
            self.shared.face.detach();
            DestroyWindow(self.window);
            if !self.holder.is_null() { DestroyWindow(self.holder); }
        }
    }
}

/// Prepares this thread for plugin windows. Call once at start.
pub fn prepare_thread() {
    use windows_sys::Win32::System::Ole::OleInitialize;
    use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        OleInitialize(std::ptr::null());
    }
}

/// Handles waiting window messages. Returns false when the program was asked to quit.
pub fn pump() -> bool {
    unsafe {
        let mut m: MSG = std::mem::zeroed();
        while PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            if m.message == WM_QUIT {
                return false;
            }
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
    true
}
