//! Native owner-drawn popup menu for the quality selector.
//!
//! The video is a native child HWND, and child HWNDs always paint above the
//! egui canvas, so an in-window egui popup would be hidden behind the video.
//! A Win32 popup menu is a top-level window: it opens above the video, takes
//! its own input, renders with the pixel font and dark palette, and returns
//! the chosen item. Non-Windows builds fall back to the egui `ComboBox`.

#[cfg(target_os = "windows")]
mod imp {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::sync::Once;
    use std::os::windows::ffi::OsStrExt;

    type Hwnd = *mut c_void;
    type Hinstance = *mut c_void;
    type Hmenu = *mut c_void;
    type Hbrush = *mut c_void;
    type Hfont = *mut c_void;
    type Hdc = *mut c_void;

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    struct WndClassExW {
        cb_size: u32,
        style: u32,
        lpfn_wnd_proc: Option<unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize>,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: Hinstance,
        h_icon: *mut c_void,
        h_cursor: *mut c_void,
        hbr_background: Hbrush,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
        h_icon_sm: *mut c_void,
    }

    #[repr(C)]
    struct MenuInfo {
        cb_size: u32,
        f_mask: u32,
        dw_style: u32,
        cy_max: u32,
        h_br_back: Hbrush,
        dw_context_help_id: u32,
        dw_menu_data: usize,
    }

    #[repr(C)]
    struct MeasureItemStruct {
        ctl_type: u32,
        ctl_id: u32,
        item_id: u32,
        item_width: u32,
        item_height: u32,
        item_data: usize,
    }

    #[repr(C)]
    struct DrawItemStruct {
        ctl_type: u32,
        ctl_id: u32,
        item_id: u32,
        item_action: u32,
        item_state: u32,
        hwnd_item: Hwnd,
        hdc: Hdc,
        rc_item: Rect,
        item_data: usize,
    }

    const WM_DRAWITEM: u32 = 0x002B;
    const WM_MEASUREITEM: u32 = 0x002C;
    const WM_NULL: u32 = 0x0000;
    const WS_POPUP: u32 = 0x8000_0000;
    const SW_SHOWNOACTIVATE: i32 = 4;
    const ODT_MENU: u32 = 1;
    const ODS_SELECTED: u32 = 0x0001;
    const MF_OWNERDRAW: u32 = 0x0100;
    const MIM_BACKGROUND: u32 = 0x0002;
    const MIM_APPLYTOSUBMENUS: u32 = 0x8000_0000;
    const MNS_NOCHECK: u32 = 0x8000_0000;
    const TPM_LEFTALIGN: u32 = 0x0000;
    const TPM_RIGHTBUTTON: u32 = 0x0002;
    const TPM_NONOTIFY: u32 = 0x0080;
    const TPM_RETURNCMD: u32 = 0x0100;
    const TRANSPARENT: i32 = 1;
    const DT_LEFT: u32 = 0x0000;
    const DT_RIGHT: u32 = 0x0002;
    const DT_VCENTER: u32 = 0x0004;
    const DT_SINGLELINE: u32 = 0x0020;
    const DT_NOPREFIX: u32 = 0x0800;
    const DT_END_ELLIPSIS: u32 = 0x8000;
    const FR_PRIVATE: u32 = 0x0010;
    const FW_BOLD: i32 = 700;
    const DEFAULT_CHARSET: u32 = 1;
    const OUT_TT_PRECIS: u32 = 4;
    const CLIP_DEFAULT_PRECIS: u32 = 0;
    const ANTIALIASED_QUALITY: u32 = 4;
    const DEFAULT_PITCH: u32 = 0;
    const FF_DONTCARE: u32 = 0;

    // MIDNIGHT MASTER CONTROL menu palette (surface-2 menu, purple-soft
    // current row, violet check mark, surface-3 hover).
    const COL_BG: u32 = rgb(0x1b, 0x17, 0x28);
    const COL_ITEM: u32 = rgb(0x1b, 0x17, 0x28);
    const COL_CURRENT: u32 = rgb(0x2a, 0x1b, 0x47);
    const COL_HOVER: u32 = rgb(0x27, 0x21, 0x38);
    const COL_TEXT: u32 = rgb(0xf4, 0xf0, 0xfa);
    const COL_GLOW: u32 = rgb(0xc6, 0xbe, 0xd9);
    const COL_VIOLET: u32 = rgb(0x91, 0x46, 0xff);
    const COL_WHITE: u32 = rgb(0xff, 0xff, 0xff);
    const PS_SOLID: i32 = 0;

    const fn rgb(r: u8, g: u8, b: u8) -> u32 {
        r as u32 | (g as u32) << 8 | (b as u32) << 16
    }

    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> Hinstance;
        fn RegisterClassExW(class: *const WndClassExW) -> u16;
        fn CreateWindowExW(
            ex_style: u32,
            class_name: *const u16,
            window_name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: Hwnd,
            menu: Hmenu,
            instance: Hinstance,
            param: *mut c_void,
        ) -> Hwnd;
        fn DestroyWindow(hwnd: Hwnd) -> i32;
        fn ShowWindow(hwnd: Hwnd, cmd: i32) -> i32;
        fn DefWindowProcW(hwnd: Hwnd, msg: u32, wp: usize, lp: isize) -> isize;
        fn GetDpiForWindow(hwnd: Hwnd) -> u32;
        fn ClientToScreen(hwnd: Hwnd, point: *mut Point) -> i32;
        fn SetForegroundWindow(hwnd: Hwnd) -> i32;
        fn GetForegroundWindow() -> Hwnd;
        fn PostMessageW(hwnd: Hwnd, msg: u32, wp: usize, lp: isize) -> i32;

        fn CreatePopupMenu() -> Hmenu;
        fn AppendMenuW(menu: Hmenu, flags: u32, id: usize, item: *const u16) -> i32;
        fn SetMenuInfo(menu: Hmenu, info: *const MenuInfo) -> i32;
        fn DestroyMenu(menu: Hmenu) -> i32;
        fn TrackPopupMenuEx(
            menu: Hmenu,
            flags: u32,
            x: i32,
            y: i32,
            hwnd: Hwnd,
            params: *const c_void,
        ) -> i32;

        fn CreateSolidBrush(color: u32) -> Hbrush;
        fn CreatePen(style: i32, width: i32, color: u32) -> *mut c_void;
        fn DeleteObject(object: *mut c_void) -> i32;
        fn FillRect(hdc: Hdc, rect: *const Rect, brush: Hbrush) -> i32;
        fn FrameRect(hdc: Hdc, rect: *const Rect, brush: Hbrush) -> i32;
        fn SelectObject(hdc: Hdc, object: *mut c_void) -> *mut c_void;
        fn MoveToEx(hdc: Hdc, x: i32, y: i32, previous: *mut Point) -> i32;
        fn LineTo(hdc: Hdc, x: i32, y: i32) -> i32;
        fn SetBkMode(hdc: Hdc, mode: i32) -> i32;
        fn SetTextColor(hdc: Hdc, color: u32) -> u32;
        fn DrawTextW(hdc: Hdc, text: *const u16, len: i32, rect: *mut Rect, format: u32) -> i32;
        fn CreateFontW(
            height: i32,
            width: i32,
            escapement: i32,
            orientation: i32,
            weight: i32,
            italic: u32,
            underline: u32,
            strike_out: u32,
            char_set: u32,
            out_precision: u32,
            clip_precision: u32,
            quality: u32,
            pitch_and_family: u32,
            face: *const u16,
        ) -> Hfont;
        fn AddFontResourceExW(path: *const u16, flags: u32, reserved: *mut c_void) -> i32;
    }

    struct MenuModel {
        items: Vec<Vec<u16>>,
        selected: usize,
        width: i32,
        height: i32,
        font: Hfont,
        pad_x: i32,
    }

    thread_local! {
        static MODEL: RefCell<Option<MenuModel>> = const { RefCell::new(None) };
    }

    static REGISTER: Once = Once::new();
    static FONT: Once = Once::new();

    fn font_face() -> &'static [u16] {
        static CELL: std::sync::OnceLock<Vec<u16>> = std::sync::OnceLock::new();
        CELL.get_or_init(|| "Silkscreen\0".encode_utf16().collect())
    }

    fn class_name() -> &'static [u16] {
        static CELL: std::sync::OnceLock<Vec<u16>> = std::sync::OnceLock::new();
        CELL.get_or_init(|| "TwitchyQualityMenu\0".encode_utf16().collect())
    }

    /// Registers the embedded pixel font privately for this process. GDI needs
    /// a font file, so the bundled TTF is dropped in the temp folder once.
    unsafe fn ensure_pixel_font() {
        FONT.call_once(|| unsafe {
            let bytes = include_bytes!("../assets/fonts/Silkscreen-Bold.ttf");
            let path = std::env::temp_dir().join("lurkr-silkscreen-bold.ttf");
            if !path.exists() {
                let _ = std::fs::write(&path, bytes);
            }
            let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
            AddFontResourceExW(wide.as_ptr(), FR_PRIVATE, std::ptr::null_mut());
        });
    }

    unsafe extern "system" fn host_wnd_proc(hwnd: Hwnd, msg: u32, wp: usize, lp: isize) -> isize {
        match msg {
            WM_MEASUREITEM => {
                // SAFETY: Windows passes a valid MEASUREITEMSTRUCT pointer.
                let measure = unsafe { &mut *(lp as *mut MeasureItemStruct) };
                if measure.ctl_type == ODT_MENU {
                    MODEL.with(|cell| {
                        if let Some(model) = cell.borrow().as_ref() {
                            measure.item_width = model.width as u32;
                            measure.item_height = model.height as u32;
                        }
                    });
                    return 1;
                }
                unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
            }
            WM_DRAWITEM => {
                // SAFETY: Windows passes a valid DRAWITEMSTRUCT pointer.
                let draw = unsafe { &mut *(lp as *mut DrawItemStruct) };
                // SAFETY: `draw` is the valid DRAWITEMSTRUCT Windows passed in;
                // drawing uses only its GDI handles, which stay live for the call.
                if draw.ctl_type == ODT_MENU {
                    unsafe { draw_item(draw) };
                    return 1;
                }
                unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        }
    }

    unsafe fn draw_item(draw: &mut DrawItemStruct) {
        MODEL.with(|cell| {
            let cell = cell.borrow();
            let Some(model) = cell.as_ref() else {
                return;
            };
            let Some(index) = (draw.item_id as usize).checked_sub(1) else {
                return;
            };
            let Some(text) = model.items.get(index) else {
                return;
            };
            // SAFETY: all handles in DRAWITEMSTRUCT are valid for the draw call.
            unsafe {
                let hovered = (draw.item_state & ODS_SELECTED) != 0;
                let current = index == model.selected;
                let (fill, fg, border) = if current && hovered {
                    (COL_CURRENT, COL_WHITE, Some(COL_VIOLET))
                } else if hovered {
                    (COL_HOVER, COL_WHITE, None)
                } else if current {
                    (COL_CURRENT, COL_WHITE, Some(COL_VIOLET))
                } else {
                    (COL_ITEM, COL_TEXT, None)
                };
                let brush = CreateSolidBrush(fill);
                FillRect(draw.hdc, &draw.rc_item, brush);
                DeleteObject(brush);
                if let Some(color) = border {
                    let brush = CreateSolidBrush(color);
                    FrameRect(draw.hdc, &draw.rc_item, brush);
                    DeleteObject(brush);
                }
                let old = SelectObject(draw.hdc, model.font);
                SetBkMode(draw.hdc, TRANSPARENT);
                SetTextColor(draw.hdc, fg);
                let mut rect = draw.rc_item;
                rect.left += model.pad_x;
                rect.right -= model.pad_x + (draw.rc_item.bottom - draw.rc_item.top) / 2 + model.pad_x / 2;
                DrawTextW(
                    draw.hdc,
                    text.as_ptr(),
                    -1,
                    &mut rect,
                    DT_SINGLELINE | DT_VCENTER | DT_LEFT | DT_NOPREFIX | DT_END_ELLIPSIS,
                );
                if current {
                    // 14 px measured check mark drawn with a GDI pen at the
                    // right edge of the current quality row.
                    let h = draw.rc_item.bottom - draw.rc_item.top;
                    let size = (h * 2 / 5).max(10);
                    let (x0, cy) = (draw.rc_item.right - model.pad_x - size, draw.rc_item.top + h / 2);
                    let pen_w = (h / 14).max(2);
                    let pen = CreatePen(PS_SOLID, pen_w, COL_VIOLET);
                    let old_pen = SelectObject(draw.hdc, pen);
                    MoveToEx(draw.hdc, x0, cy, std::ptr::null_mut());
                    LineTo(draw.hdc, x0 + size / 3, cy + size / 3);
                    LineTo(draw.hdc, x0 + size, cy - size / 3);
                    SelectObject(draw.hdc, old_pen);
                    DeleteObject(pen);
                }
                SelectObject(draw.hdc, old);
            }
        });
    }

    /// Opens a pixel-styled popup list at a point in the parent's client area.
    /// Returns the chosen item index, or `None` if dismissed.
    pub fn show_at_client(
        parent_hwnd: usize,
        client_x: i32,
        client_y: i32,
        items: &[String],
        selected: usize,
    ) -> Option<usize> {
        if items.is_empty() || parent_hwnd == 0 {
            return None;
        }
        // SAFETY: the parent HWND comes from the live eframe window; the Win32
        // calls below are paired and only touch our own helper window/menu.
        unsafe {
            ensure_pixel_font();
            let hinstance = GetModuleHandleW(std::ptr::null());
            let class = class_name();
            REGISTER.call_once(|| {
                let wc = WndClassExW {
                    cb_size: std::mem::size_of::<WndClassExW>() as u32,
                    style: 0,
                    lpfn_wnd_proc: Some(host_wnd_proc),
                    cb_cls_extra: 0,
                    cb_wnd_extra: 0,
                    h_instance: hinstance,
                    h_icon: std::ptr::null_mut(),
                    h_cursor: std::ptr::null_mut(),
                    hbr_background: std::ptr::null_mut(),
                    lpsz_menu_name: std::ptr::null(),
                    lpsz_class_name: class.as_ptr(),
                    h_icon_sm: std::ptr::null_mut(),
                };
                RegisterClassExW(&wc);
            });

            let parent = parent_hwnd as Hwnd;
            let mut point = Point {
                x: client_x,
                y: client_y,
            };
            if ClientToScreen(parent, &mut point) == 0 {
                return None;
            }
            let mut dpi = GetDpiForWindow(parent);
            if dpi == 0 {
                dpi = 96;
            }
            let scale = |value: i32| -> i32 { (value as i64 * dpi as i64 / 96) as i32 };
            let font_px = scale(12).max(11);
            let pad_x = scale(10).max(8);
            let item_height = scale(30).max(26);
            let max_chars = items.iter().map(|item| item.chars().count()).max().unwrap_or(8);
            let char_width = (font_px as f32 * 0.86).ceil() as i32;
            let width = (max_chars as i32 * char_width + pad_x * 2 + item_height + scale(16)).max(scale(164));

            let host = CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                WS_POPUP,
                -32000,
                -32000,
                1,
                1,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinstance,
                std::ptr::null_mut(),
            );
            if host.is_null() {
                return None;
            }
            ShowWindow(host, SW_SHOWNOACTIVATE);

            let font = CreateFontW(
                -font_px,
                0,
                0,
                0,
                FW_BOLD,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_TT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                DEFAULT_PITCH | FF_DONTCARE,
                font_face().as_ptr(),
            );

            let menu = CreatePopupMenu();
            if menu.is_null() {
                if !font.is_null() {
                    DeleteObject(font);
                }
                DestroyWindow(host);
                return None;
            }
            for index in 0..items.len() {
                AppendMenuW(menu, MF_OWNERDRAW, index + 1, std::ptr::null());
            }
            // Dark borders/gutters instead of the default light system menu
            // chrome; there is no check-mark gutter.
            let back = CreateSolidBrush(COL_BG);
            let info = MenuInfo {
                cb_size: std::mem::size_of::<MenuInfo>() as u32,
                f_mask: MIM_BACKGROUND | MIM_APPLYTOSUBMENUS,
                dw_style: MNS_NOCHECK,
                cy_max: 0,
                h_br_back: back,
                dw_context_help_id: 0,
                dw_menu_data: 0,
            };
            SetMenuInfo(menu, &info);

            MODEL.with(|cell| {
                *cell.borrow_mut() = Some(MenuModel {
                    items: items
                        .iter()
                        .map(|item| item.encode_utf16().chain(std::iter::once(0)).collect())
                        .collect(),
                    // usize::MAX means "no item preselected" (plain menu).
                    selected: if selected < items.len() {
                        selected
                    } else {
                        usize::MAX
                    },
                    width,
                    height: item_height,
                    font,
                    pad_x,
                });
            });

            SetForegroundWindow(host);
            let command = TrackPopupMenuEx(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_LEFTALIGN | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                host,
                std::ptr::null(),
            );
            // Standard menu workaround: the menu can stay until the next
            // message arrives, so make sure the owner wakes up and closes it.
            PostMessageW(host, WM_NULL, 0, 0);

            MODEL.with(|cell| {
                if let Some(model) = cell.borrow_mut().take()
                    && !model.font.is_null()
                {
                    DeleteObject(model.font);
                }
            });
            DestroyMenu(menu);
            DeleteObject(back);
            if GetForegroundWindow() == host {
                SetForegroundWindow(parent);
            }
            DestroyWindow(host);

            if command > 0 && (command as usize) <= items.len() {
                Some(command as usize - 1)
            } else {
                None
            }
        }
    }

    pub fn available() -> bool {
        true
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    pub fn show_at_client(
        _parent_hwnd: usize,
        _client_x: i32,
        _client_y: i32,
        _items: &[String],
        _selected: usize,
    ) -> Option<usize> {
        None
    }

    pub fn available() -> bool {
        false
    }
}

pub use imp::{available, show_at_client};
