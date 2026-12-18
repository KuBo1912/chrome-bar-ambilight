use core::ffi::c_void;
use std::ptr::null_mut;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::d3d11_ffi::{com_release, ComPtr, GUID};
use crate::win32::{DWORD, HRESULT, HWND, RECT};
use crate::window_tracker::ScreenRect;

const COINIT_MULTITHREADED: DWORD = 0x0;
const CLSCTX_INPROC_SERVER: DWORD = 0x1;
const UIA_CLASS_NAME_PROPERTY_ID: i32 = 30012;
const TREE_SCOPE_DESCENDANTS: i32 = 4;
const VT_BSTR: u16 = 8;

const CLSID_CUIAUTOMATION: GUID = GUID {
    data1: 0xff48dba4,
    data2: 0x60ef,
    data3: 0x4201,
    data4: [0xaa, 0x87, 0x54, 0x10, 0x3e, 0xef, 0x59, 0x4e],
};

const IID_IUIAUTOMATION: GUID = GUID {
    data1: 0x30cbe57d,
    data2: 0xd9d0,
    data3: 0x452a,
    data4: [0xab, 0x13, 0x7a, 0xc5, 0xac, 0x48, 0x25, 0xee],
};

#[repr(C)]
#[derive(Clone, Copy)]
struct VARIANT {
    vt: u16,
    reserved1: u16,
    reserved2: u16,
    reserved3: u16,
    data: [usize; 2],
}

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(pvReserved: *mut c_void, dwCoInit: DWORD) -> HRESULT;
    fn CoUninitialize();
    fn CoCreateInstance(
        rclsid: *const GUID,
        pUnkOuter: *mut c_void,
        dwClsContext: DWORD,
        riid: *const GUID,
        ppv: *mut ComPtr,
    ) -> HRESULT;
}

#[link(name = "oleaut32")]
extern "system" {
    fn SysAllocStringLen(strIn: *const u16, ui: u32) -> *mut u16;
    fn SysFreeString(bstrString: *mut u16);
}

#[inline]
unsafe fn vtbl(obj: ComPtr) -> *const *const c_void {
    *(obj as *const *const *const c_void)
}

unsafe fn uia_create() -> Option<(ComPtr, ComPtr)> {
    let mut uia: ComPtr = null_mut();
    let hr = CoCreateInstance(
        &CLSID_CUIAUTOMATION,
        null_mut(),
        CLSCTX_INPROC_SERVER,
        &IID_IUIAUTOMATION,
        &mut uia,
    );
    if hr < 0 || uia.is_null() {
        return None;
    }

    let name_w: Vec<u16> = "TopContainerView".encode_utf16().collect();
    let bstr = SysAllocStringLen(name_w.as_ptr(), name_w.len() as u32);
    if bstr.is_null() {
        com_release(uia);
        return None;
    }

    let val = VARIANT {
        vt: VT_BSTR,
        reserved1: 0,
        reserved2: 0,
        reserved3: 0,
        data: [bstr as usize, 0],
    };

    // IUIAutomation[23] = CreatePropertyCondition
    let create_cond: unsafe extern "system" fn(ComPtr, i32, VARIANT, *mut ComPtr) -> HRESULT =
        std::mem::transmute(*vtbl(uia).add(23));
    let mut cond: ComPtr = null_mut();
    let hr_cond = create_cond(uia, UIA_CLASS_NAME_PROPERTY_ID, val, &mut cond);
    SysFreeString(bstr);

    if hr_cond < 0 || cond.is_null() {
        com_release(uia);
        return None;
    }

    Some((uia, cond))
}

unsafe fn uia_query_top_container(uia: ComPtr, cond: ComPtr, hwnd: HWND) -> Option<ScreenRect> {
    if uia.is_null() || cond.is_null() || hwnd.is_null() {
        return None;
    }

    // IUIAutomation[6] = ElementFromHandle
    let from_hwnd: unsafe extern "system" fn(ComPtr, HWND, *mut ComPtr) -> HRESULT =
        std::mem::transmute(*vtbl(uia).add(6));
    let mut root: ComPtr = null_mut();
    if from_hwnd(uia, hwnd, &mut root) < 0 || root.is_null() {
        return None;
    }

    // IUIAutomationElement[5] = FindFirst
    let find_first: unsafe extern "system" fn(ComPtr, i32, ComPtr, *mut ComPtr) -> HRESULT =
        std::mem::transmute(*vtbl(root).add(5));
    let mut top_el: ComPtr = null_mut();
    let hr_find = find_first(root, TREE_SCOPE_DESCENDANTS, cond, &mut top_el);
    com_release(root);
    if hr_find < 0 || top_el.is_null() {
        return None;
    }

    // IUIAutomationElement[43] = get_CurrentBoundingRectangle
    let get_rect: unsafe extern "system" fn(ComPtr, *mut RECT) -> HRESULT =
        std::mem::transmute(*vtbl(top_el).add(43));
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let hr_rect = get_rect(top_el, &mut rc);
    com_release(top_el);
    if hr_rect < 0 || rc.right <= rc.left || rc.bottom <= rc.top {
        return None;
    }

    Some(ScreenRect {
        left: rc.left,
        top: rc.top,
        right: rc.right,
        bottom: rc.bottom,
    })
}

struct ProbeShared {
    req_hwnd: usize,
    req_frame: ScreenRect,
    req_seq: u64,
    cached_hwnd: usize,
    cached_frame: ScreenRect,
    cached_rect: Option<ScreenRect>,
    last_req_time: Instant,
    shutdown: bool,
}

/// Non-blocking background UI Automation worker that queries Chrome/Edge/Brave's exact
/// `TopContainerView` bounding rectangle without ever stalling the 120Hz render thread.
pub struct UiaChromeProbe {
    shared: Arc<(Mutex<ProbeShared>, Condvar)>,
}

impl UiaChromeProbe {
    pub fn spawn() -> Self {
        let zero = ScreenRect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let shared = Arc::new((
            Mutex::new(ProbeShared {
                req_hwnd: 0,
                req_frame: zero,
                req_seq: 0,
                cached_hwnd: 0,
                cached_frame: zero,
                cached_rect: None,
                last_req_time: Instant::now() - Duration::from_secs(10),
                shutdown: false,
            }),
            Condvar::new(),
        ));

        let worker_shared = Arc::clone(&shared);
        thread::spawn(move || unsafe {
            let com_hr = CoInitializeEx(null_mut(), COINIT_MULTITHREADED);
            let com_ok = com_hr >= 0;
            let uia_pair = uia_create();

            let (lock, cvar) = &*worker_shared;
            let mut processed_seq = 0u64;

            loop {
                let (hwnd_val, frame, seq) = {
                    let mut guard = lock.lock().unwrap();
                    while !guard.shutdown && guard.req_seq == processed_seq {
                        guard = cvar.wait(guard).unwrap();
                    }
                    if guard.shutdown {
                        break;
                    }
                    (guard.req_hwnd, guard.req_frame, guard.req_seq)
                };
                processed_seq = seq;

                let result = if let Some((uia, cond)) = uia_pair {
                    uia_query_top_container(uia, cond, hwnd_val as HWND)
                } else {
                    None
                };

                let mut guard = lock.lock().unwrap();
                if guard.req_hwnd == hwnd_val {
                    guard.cached_hwnd = hwnd_val;
                    guard.cached_frame = frame;
                    guard.cached_rect = result;
                }
            }

            if let Some((uia, cond)) = uia_pair {
                com_release(cond);
                com_release(uia);
            }
            if com_ok {
                CoUninitialize();
            }
        });

        Self { shared }
    }

    /// Returns the latest cached `TopContainerView` screen rect for `(hwnd, frame)` immediately
    /// (0.00ms on render thread) and triggers a background refresh when `hwnd`/`frame` changes
    /// or every 350ms so layout toggles (bookmarks bar / vertical ↔ horizontal tabs) stay live.
    pub fn get_top_container(&self, hwnd: HWND, frame: ScreenRect) -> Option<ScreenRect> {
        let hwnd_val = hwnd as usize;
        let (lock, cvar) = &*self.shared;
        let mut guard = lock.lock().unwrap();

        let need_refresh = guard.req_hwnd != hwnd_val
            || guard.req_frame != frame
            || guard.last_req_time.elapsed() >= Duration::from_millis(350);

        if need_refresh {
            guard.req_hwnd = hwnd_val;
            guard.req_frame = frame;
            guard.req_seq = guard.req_seq.wrapping_add(1);
            guard.last_req_time = Instant::now();
            cvar.notify_one();
        }

        if guard.cached_hwnd == hwnd_val {
            guard.cached_rect
        } else {
            None
        }
    }
}

impl Drop for UiaChromeProbe {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut guard) = lock.lock() {
            guard.shutdown = true;
            cvar.notify_one();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variant_size_matches_windows_x64_abi() {
        assert_eq!(std::mem::size_of::<VARIANT>(), 24);
    }

    #[test]
    fn uia_probe_initializes_cleanly() {
        unsafe {
            let hr = CoInitializeEx(null_mut(), COINIT_MULTITHREADED);
            let pair = uia_create();
            assert!(pair.is_some(), "IUIAutomation COM + TopContainerView condition must initialize");
            if let Some((uia, cond)) = pair {
                com_release(cond);
                com_release(uia);
            }
            if hr >= 0 {
                CoUninitialize();
            }
        }
    }
}
