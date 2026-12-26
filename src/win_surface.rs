//! Native child window (HWND) for zero-copy hardware-accelerated video.
//!
//! Embedding a Win32 child window directly inside the eframe parent window
//! lets libmpv / libVLC present decoded D3D11VA frames straight to a GPU
//! swapchain with zero CPU readback and zero egui texture uploads.

use std::ffi::c_void;

#[cfg(target_os = "windows")]
mod imp {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};

    type Hwnd = *mut c_void;
    type Hinstance = *mut c_void;
    type Hmenu = *mut c_void;
    type Hbrush = *mut c_void;
    type Hcursor = *mut c_void;
    type Hicon = *mut c_void;
    type Atom = u16;
    type Bool = i32;
    type Lresult = isize;
    type Wparam = usize;
    type Lparam = isize;

    const WS_CHILD: u32 = 0x4000_0000;
    const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
    const WS_CLIPCHILDREN: u32 = 0x0200_0000;
    const WS_DISABLED: u32 = 0x0800_0000;
    const GWL_STYLE: i32 = -16;
    const SW_HIDE: i32 = 0;
    const SW_SHOWNA: i32 = 8;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_FRAMECHANGED: u32 = 0x0020;
    const SWP_NOOWNERZORDER: u32 = 0x0200;
    const WM_ERASEBKGND: u32 = 0x0014;
    const WM_NCHITTEST: u32 = 0x0084;
    const HTTRANSPARENT: isize = -1;

    #[repr(C)]
    struct WndClassExW {
        cb_size: u32,
        style: u32,
        lpfn_wnd_proc: Option<unsafe extern "system" fn(Hwnd, u32, Wparam, Lparam) -> Lresult>,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: Hinstance,
        h_icon: Hicon,
        h_cursor: Hcursor,
        hbr_background: Hbrush,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
        h_icon_sm: Hicon,
    }

    unsafe extern "system" {
        fn GetModuleHandleW(lp_module_name: *const u16) -> Hinstance;
        fn RegisterClassExW(lpwcx: *const WndClassExW) -> Atom;
        fn CreateWindowExW(
            dw_ex_style: u32,
            lp_class_name: *const u16,
            lp_window_name: *const u16,
            dw_style: u32,
            x: i32,
            y: i32,
            n_width: i32,
            n_height: i32,
            h_wnd_parent: Hwnd,
            h_menu: Hmenu,
            h_instance: Hinstance,
            lp_param: *mut c_void,
        ) -> Hwnd;
        fn DestroyWindow(h_wnd: Hwnd) -> Bool;
        fn ShowWindow(h_wnd: Hwnd, n_cmd_show: i32) -> Bool;
        fn SetWindowPos(
            h_wnd: Hwnd,
            h_wnd_insert_after: Hwnd,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            u_flags: u32,
        ) -> Bool;
        fn DefWindowProcW(h_wnd: Hwnd, msg: u32, w_param: Wparam, l_param: Lparam) -> Lresult;
        fn GetWindowLongW(h_wnd: Hwnd, n_index: i32) -> i32;
        fn SetWindowLongW(h_wnd: Hwnd, n_index: i32, dw_new_long: i32) -> i32;
    }

    unsafe extern "system" fn video_wnd_proc(
        hwnd: Hwnd,
        msg: u32,
        wparam: Wparam,
        lparam: Lparam,
    ) -> Lresult {
        match msg {
            WM_NCHITTEST => HTTRANSPARENT,
            WM_ERASEBKGND => 1,
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    fn class_name_utf16() -> Vec<u16> {
        "TwitchyVideoSurface\0".encode_utf16().collect()
    }

    pub struct VideoSurface {
        hwnd: Hwnd,
        visible: bool,
        last_bounds: (i32, i32, i32, i32),
    }

    // SAFETY: Win32 HWND operations used here (SetWindowPos with SWP_ASYNCWINDOWPOS,
    // ShowWindow, DestroyWindow) are thread-safe or only called from the UI thread.
    unsafe impl Send for VideoSurface {}

    impl VideoSurface {
        pub fn new(parent_hwnd: *mut c_void) -> Option<Self> {
            if parent_hwnd.is_null() {
                return None;
            }
            unsafe {
                let h_instance = GetModuleHandleW(null());
                let class_name = class_name_utf16();
                let wc = WndClassExW {
                    cb_size: std::mem::size_of::<WndClassExW>() as u32,
                    style: 0,
                    lpfn_wnd_proc: Some(video_wnd_proc),
                    cb_cls_extra: 0,
                    cb_wnd_extra: 0,
                    h_instance,
                    h_icon: null_mut(),
                    h_cursor: null_mut(),
                    hbr_background: null_mut(),
                    lpsz_menu_name: null(),
                    lpsz_class_name: class_name.as_ptr(),
                    h_icon_sm: null_mut(),
                };
                // RegisterClassExW returns 0 if already registered, which is fine.
                let _ = RegisterClassExW(&wc);

                // Ensure the parent window clips child windows so its wgpu/DX12
                // swapchain never overdraws or glitches against the video HWND.
                // SWP_FRAMECHANGED makes Windows refresh cached window style flags.
                let parent_style = GetWindowLongW(parent_hwnd, GWL_STYLE) as u32;
                if (parent_style & WS_CLIPCHILDREN) == 0 {
                    SetWindowLongW(
                        parent_hwnd,
                        GWL_STYLE,
                        (parent_style | WS_CLIPCHILDREN) as i32,
                    );
                    SetWindowPos(
                        parent_hwnd,
                        null_mut(),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE
                            | SWP_NOSIZE
                            | SWP_NOZORDER
                            | SWP_NOACTIVATE
                            | SWP_FRAMECHANGED,
                    );
                }

                let hwnd = CreateWindowExW(
                    0,
                    class_name.as_ptr(),
                    class_name.as_ptr(),
                    WS_CHILD | WS_CLIPSIBLINGS | WS_CLIPCHILDREN | WS_DISABLED,
                    0,
                    0,
                    1,
                    1,
                    parent_hwnd,
                    null_mut(),
                    h_instance,
                    null_mut(),
                );
                if hwnd.is_null() {
                    return None;
                }
                ShowWindow(hwnd, SW_HIDE);
                Some(Self {
                    hwnd,
                    visible: false,
                    last_bounds: (0, 0, 1, 1),
                })
            }
        }

        pub fn hwnd(&self) -> *mut c_void {
            self.hwnd
        }

        pub fn bounds(&self) -> (i32, i32, i32, i32) {
            self.last_bounds
        }

        pub fn is_visible(&self) -> bool {
            self.visible
        }

        pub fn set_bounds(&mut self, x: i32, y: i32, w: i32, h: i32) {
            let w = w.max(1);
            let h = h.max(1);
            let bounds = (x, y, w, h);
            if self.last_bounds != bounds {
                self.last_bounds = bounds;
                unsafe {
                    SetWindowPos(
                        self.hwnd,
                        null_mut(),
                        x,
                        y,
                        w,
                        h,
                        SWP_NOZORDER
                            | SWP_NOACTIVATE
                            | SWP_NOOWNERZORDER,
                    );
                }
            }
        }

        pub fn set_visible(&mut self, visible: bool) {
            if self.visible != visible {
                self.visible = visible;
                unsafe {
                    ShowWindow(self.hwnd, if visible { SW_SHOWNA } else { SW_HIDE });
                }
            }
        }
    }

    impl Drop for VideoSurface {
        fn drop(&mut self) {
            if !self.hwnd.is_null() {
                unsafe {
                    DestroyWindow(self.hwnd);
                }
                self.hwnd = null_mut();
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use std::ffi::c_void;

    pub struct VideoSurface;

    impl VideoSurface {
        pub fn new(_parent_hwnd: *mut c_void) -> Option<Self> {
            None
        }

        pub fn hwnd(&self) -> *mut c_void {
            std::ptr::null_mut()
        }

        pub fn bounds(&self) -> (i32, i32, i32, i32) {
            (0, 0, 1, 1)
        }

        pub fn is_visible(&self) -> bool {
            false
        }

        pub fn set_bounds(&mut self, _x: i32, _y: i32, _w: i32, _h: i32) {}

        pub fn set_visible(&mut self, _visible: bool) {}
    }
}

pub use imp::VideoSurface;

pub fn extract_hwnd(cc: &eframe::CreationContext<'_>) -> Option<*mut c_void> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = cc.window_handle().ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(win32) => Some(win32.hwnd.get() as *mut c_void),
        _ => None,
    }
}
