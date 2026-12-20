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
const UIA_CONTROL_TYPE_PROPERTY_ID: i32 = 30003;
const UIA_CLASS_NAME_PROPERTY_ID: i32 = 30012;
const UIA_DOCUMENT_CONTROL_TYPE_ID: i32 = 50030;
const TREE_SCOPE_DESCENDANTS: i32 = 4;
const VT_I4: u16 = 3;
const VT_BSTR: u16 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiaLayout {
    /// Exact webpage viewport bounds (from UIA `ControlType.Document`).
    Viewport(ScreenRect),
    /// Fallback top container bounds (from UIA `ClassName == "TopContainerView"`).
    TopContainer(ScreenRect),
}

#[derive(Clone, Copy)]
struct UiaHandles {
    uia: ComPtr,
    doc_cond: ComPtr,
    top_cond: ComPtr,
}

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

unsafe fn uia_create() -> Option<UiaHandles> {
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

    // IUIAutomation[23] = CreatePropertyCondition
    let create_cond: unsafe extern "system" fn(ComPtr, i32, VARIANT, *mut ComPtr) -> HRESULT =
        std::mem::transmute(*vtbl(uia).add(23));

    // Condition 1: ControlType == Document (50030) for universal webpage viewport bounds
    let doc_val = VARIANT {
        vt: VT_I4,
        reserved1: 0,
        reserved2: 0,
        reserved3: 0,
        data: [UIA_DOCUMENT_CONTROL_TYPE_ID as usize, 0],
    };
    let mut doc_cond: ComPtr = null_mut();
    let hr_doc = create_cond(uia, UIA_CONTROL_TYPE_PROPERTY_ID, doc_val, &mut doc_cond);
    if hr_doc < 0 || doc_cond.is_null() {
        com_release(uia);
        return None;
    }

    // Condition 2: ClassName == "TopContainerView" fallback
    let name_w: Vec<u16> = "TopContainerView".encode_utf16().collect();
    let bstr = SysAllocStringLen(name_w.as_ptr(), name_w.len() as u32);
    if bstr.is_null() {
        com_release(doc_cond);
        com_release(uia);
        return None;
    }

    let top_val = VARIANT {
        vt: VT_BSTR,
        reserved1: 0,
        reserved2: 0,
        reserved3: 0,
        data: [bstr as usize, 0],
    };
    let mut top_cond: ComPtr = null_mut();
    let hr_top = create_cond(uia, UIA_CLASS_NAME_PROPERTY_ID, top_val, &mut top_cond);
    SysFreeString(bstr);

    if hr_top < 0 || top_cond.is_null() {
        com_release(doc_cond);
        com_release(uia);
        return None;
    }

    Some(UiaHandles {
        uia,
        doc_cond,
        top_cond,
    })
}

unsafe fn uia_release(h: UiaHandles) {
    com_release(h.top_cond);
    com_release(h.doc_cond);
    com_release(h.uia);
}

unsafe fn uia_query_document_viewport(
    root: ComPtr,
    doc_cond: ComPtr,
    frame: ScreenRect,
) -> Option<ScreenRect> {
    // IUIAutomationElement[6] = FindAll
    let find_all: unsafe extern "system" fn(ComPtr, i32, ComPtr, *mut ComPtr) -> HRESULT =
        std::mem::transmute(*vtbl(root).add(6));
    let mut arr: ComPtr = null_mut();
    let hr = find_all(root, TREE_SCOPE_DESCENDANTS, doc_cond, &mut arr);
    if hr < 0 || arr.is_null() {
        return None;
    }

    // IUIAutomationElementArray[3] = get_Length, [4] = GetElement
    let get_length: unsafe extern "system" fn(ComPtr, *mut i32) -> HRESULT =
        std::mem::transmute(*vtbl(arr).add(3));
    let get_element: unsafe extern "system" fn(ComPtr, i32, *mut ComPtr) -> HRESULT =
        std::mem::transmute(*vtbl(arr).add(4));

    let mut len: i32 = 0;
    if get_length(arr, &mut len) < 0 || len <= 0 {
        com_release(arr);
        return None;
    }

    let count = len.min(16);
    let mut best: Option<(i64, i32, ScreenRect)> = None;

    for i in 0..count {
        let mut el: ComPtr = null_mut();
        if get_element(arr, i, &mut el) < 0 || el.is_null() {
            continue;
        }
        // IUIAutomationElement[43] = get_CurrentBoundingRectangle
        let get_rect: unsafe extern "system" fn(ComPtr, *mut RECT) -> HRESULT =
            std::mem::transmute(*vtbl(el).add(43));
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let hr_rect = get_rect(el, &mut rc);
        com_release(el);
        if hr_rect < 0 {
            continue;
        }
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        if w < 200 || h < 200 {
            continue;
        }
        if rc.left < frame.left - 12
            || rc.right > frame.right + 12
            || rc.top < frame.top - 4
            || rc.bottom > frame.bottom + 12
        {
            continue;
        }
        let area = (w as i64) * (h as i64);
        let clamped = ScreenRect {
            left: rc.left.clamp(frame.left, frame.right),
            top: rc.top.clamp(frame.top, frame.bottom),
            right: rc.right.clamp(frame.left, frame.right),
            bottom: rc.bottom.clamp(frame.top, frame.bottom),
        };
        let is_better = match best {
            None => true,
            Some((best_area, best_top, _)) => {
                area > best_area || (area == best_area && clamped.top < best_top)
            }
        };
        if is_better {
            best = Some((area, clamped.top, clamped));
        }
    }

    com_release(arr);
    best.map(|(_, _, r)| r)
}

unsafe fn uia_query_top_container_from_root(root: ComPtr, top_cond: ComPtr) -> Option<ScreenRect> {
    // IUIAutomationElement[5] = FindFirst
    let find_first: unsafe extern "system" fn(ComPtr, i32, ComPtr, *mut ComPtr) -> HRESULT =
        std::mem::transmute(*vtbl(root).add(5));
    let mut top_el: ComPtr = null_mut();
    let hr_find = find_first(root, TREE_SCOPE_DESCENDANTS, top_cond, &mut top_el);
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

unsafe fn uia_query_layout(h: UiaHandles, hwnd: HWND, frame: ScreenRect) -> Option<UiaLayout> {
    if h.uia.is_null() || hwnd.is_null() {
        return None;
    }

    // IUIAutomation[6] = ElementFromHandle
    let from_hwnd: unsafe extern "system" fn(ComPtr, HWND, *mut ComPtr) -> HRESULT =
        std::mem::transmute(*vtbl(h.uia).add(6));
    let mut root: ComPtr = null_mut();
    if from_hwnd(h.uia, hwnd, &mut root) < 0 || root.is_null() {
        return None;
    }

    let result = if let Some(vp) = uia_query_document_viewport(root, h.doc_cond, frame) {
        Some(UiaLayout::Viewport(vp))
    } else {
        uia_query_top_container_from_root(root, h.top_cond).map(UiaLayout::TopContainer)
    };
    com_release(root);
    result
}

struct ProbeShared {
    req_hwnd: usize,
    req_frame: ScreenRect,
    req_seq: u64,
    cached_hwnd: usize,
    cached_frame: ScreenRect,
    cached_layout: Option<UiaLayout>,
    last_req_time: Instant,
    shutdown: bool,
}

/// Non-blocking background UI Automation worker that queries Chromium browsers' exact
/// webpage `Document` viewport (with `TopContainerView` fallback) without stalling the 120Hz render thread.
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
                cached_layout: None,
                last_req_time: Instant::now() - Duration::from_secs(10),
                shutdown: false,
            }),
            Condvar::new(),
        ));

        let worker_shared = Arc::clone(&shared);
        thread::spawn(move || unsafe {
            let com_hr = CoInitializeEx(null_mut(), COINIT_MULTITHREADED);
            let com_ok = com_hr >= 0;
            let uia_handles = uia_create();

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

                let result = if let Some(h) = uia_handles {
                    uia_query_layout(h, hwnd_val as HWND, frame)
                } else {
                    None
                };

                let mut guard = lock.lock().unwrap();
                if guard.req_hwnd == hwnd_val {
                    guard.cached_hwnd = hwnd_val;
                    guard.cached_frame = frame;
                    guard.cached_layout = result;
                }
            }

            if let Some(h) = uia_handles {
                uia_release(h);
            }
            if com_ok {
                CoUninitialize();
            }
        });

        Self { shared }
    }

    /// Returns the latest cached layout (`Document` viewport or `TopContainerView` fallback)
    /// for `(hwnd, frame)` immediately (0.00ms on render thread) and triggers a background refresh
    /// when `hwnd`/`frame` changes or every 350ms so layout toggles stay live.
    pub fn get_layout(&self, hwnd: HWND, frame: ScreenRect) -> Option<UiaLayout> {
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
            guard.cached_layout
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
            let handles = uia_create();
            assert!(
                handles.is_some(),
                "IUIAutomation COM + Document & TopContainerView conditions must initialize"
            );
            if let Some(h) = handles {
                uia_release(h);
            }
            if hr >= 0 {
                CoUninitialize();
            }
        }
    }
}
