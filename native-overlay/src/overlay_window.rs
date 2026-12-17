use std::ptr::null_mut;

use crate::win32::{
    exclude_window_from_capture, CreateWindowExW, DefWindowProcW, DestroyWindow, GetModuleHandleW,
    RegisterClassW, SetWindowPos, ShowWindow, UpdateLayeredWindow, AC_SRC_ALPHA, AC_SRC_OVER,
    BLENDFUNCTION, HDC, HWND, HWND_TOP, HWND_TOPMOST, LPARAM, LRESULT, POINT, SIZE, SWP_NOACTIVATE,
    SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, ULW_ALPHA, WNDCLASSW, WPARAM, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::window_tracker::ScreenRect;

pub struct OverlayWindow {
    hwnd: HWND,
    visible: bool,
    capture_excluded: bool,
    last_rect: Option<ScreenRect>,
}

impl OverlayWindow {
    pub fn create() -> Option<Self> {
        unsafe {
            let hinstance = GetModuleHandleW(std::ptr::null());
            let class_name: Vec<u16> = "YoutubeAmbilightTopBarOverlay"
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();

            let wc = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(overlay_wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinstance,
                hIcon: null_mut(),
                hCursor: null_mut(),
                hbrBackground: null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class_name.as_ptr(),
            };
            RegisterClassW(&wc);

            // Frameless, transparent, click-through, non-activating, hidden from taskbar & Alt-Tab.
            // Explicitly NOT WS_EX_TOPMOST so Chrome popups/omnibox/menus and other apps stay above it.
            let ex_style =
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
            let hwnd = CreateWindowExW(
                ex_style,
                class_name.as_ptr(),
                class_name.as_ptr(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                hinstance,
                null_mut(),
            );
            if hwnd.is_null() {
                return None;
            }
            let capture_excluded = exclude_window_from_capture(hwnd);
            Some(Self {
                hwnd,
                visible: false,
                capture_excluded,
                last_rect: None,
            })
        }
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn is_capture_excluded(&self) -> bool {
        self.capture_excluded
    }

    pub fn present(&mut self, _chrome_hwnd: HWND, rect: ScreenRect, dib_dc: HDC) {
        let width = rect.width();
        let height = rect.height();
        if width <= 0 || height <= 0 || dib_dc.is_null() {
            self.hide();
            return;
        }

        unsafe {
            if !self.visible {
                // Re-apply WDA_EXCLUDEFROMCAPTURE after SW_HIDE (Windows 11 DWM gotcha)
                self.capture_excluded = exclude_window_from_capture(self.hwnd);
                // Set HWND_TOPMOST ONCE on show so clicking inside Chrome never pushes the overlay behind Chrome
                // and newer Chrome popup menus/tooltips created afterward still render above it.
                SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    rect.left,
                    rect.top,
                    width,
                    height,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                self.last_rect = Some(rect);
                self.visible = true;
            } else if self.last_rect != Some(rect) {
                // Only call SetWindowPos when bounds actually change — never on steady 60 FPS frames
                SetWindowPos(
                    self.hwnd,
                    HWND_TOP,
                    rect.left,
                    rect.top,
                    width,
                    height,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
                self.last_rect = Some(rect);
            }

            let pt_dst = POINT {
                x: rect.left,
                y: rect.top,
            };
            let pt_src = POINT { x: 0, y: 0 };
            let size = SIZE {
                cx: width,
                cy: height,
            };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA,
            };

            UpdateLayeredWindow(
                self.hwnd,
                null_mut(),
                &pt_dst,
                &size,
                dib_dc,
                &pt_src,
                0,
                &blend,
                ULW_ALPHA,
            );
        }
    }

    pub fn hide(&mut self) {
        if !self.visible {
            return;
        }
        unsafe {
            ShowWindow(self.hwnd, SW_HIDE);
        }
        self.visible = false;
        self.last_rect = None;
    }
}

impl Drop for OverlayWindow {
    fn drop(&mut self) {
        unsafe {
            if !self.hwnd.is_null() {
                DestroyWindow(self.hwnd);
                self.hwnd = null_mut();
            }
        }
    }
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
