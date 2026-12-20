use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::Path;

use crate::uia_probe::{UiaChromeProbe, UiaLayout};
use crate::win32::{
    enable_per_monitor_dpi_v2, CloseHandle, DwmGetWindowAttribute, FindWindowExW, GetClassNameW,
    GetForegroundWindow, GetMonitorInfoW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
    IsIconic, IsWindowVisible, IsZoomed, MonitorFromWindow, OpenProcess,
    QueryFullProcessImageNameW, DWMWA_EXTENDED_FRAME_BOUNDS, HWND, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, PROCESS_QUERY_LIMITED_INFORMATION, RECT,
};

const CHROMIUM_EXECUTABLES: &[&str] = &[
    "chrome.exe",
    "msedge.exe",
    "msedge_beta.exe",
    "msedge_dev.exe",
    "msedge_canary.exe",
    "opera.exe",
    "opera_gx.exe",
    "brave.exe",
    "vivaldi.exe",
    "chromium.exe",
    "coccoc.exe",
    "browser.exe",
    "thorium.exe",
    "arc.exe",
    "whale.exe",
    "centbrowser.exe",
    "supermium.exe",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl ScreenRect {
    pub fn width(self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(self) -> i32 {
        (self.bottom - self.top).max(0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TargetChromeBars {
    pub chrome_hwnd: HWND,
    pub top_bar: ScreenRect,
    pub left_bar: Option<ScreenRect>,
    pub top_bar_height: i32,
    pub viewport_width: i32,
    pub chrome_width: i32,
    pub viewport_rect: ScreenRect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComputedBars {
    pub top_bar: ScreenRect,
    pub left_bar: Option<ScreenRect>,
    pub top_bar_height: i32,
    pub viewport_width: i32,
    pub chrome_width: i32,
    pub viewport_rect: ScreenRect,
}

/// Computes the right X-coordinate of Chrome's vertical tab bar when hovered:
/// - If collapsed (narrow rail `< 11%` of window width), Chrome auto-expands a ~5.4x flyout panel.
/// - If already pinned wide, returns `left_bar.right` directly (`is_collapsed_rail = false`).
pub fn compute_expanded_left_bar_right(left_bar: ScreenRect, chrome_width: i32) -> (i32, bool) {
    let w = left_bar.width();
    let cw = chrome_width.max(1);
    if w < (cw * 11) / 100 {
        let min_expanded = w + 200;
        let max_expanded = ((cw * 32) / 100).max(min_expanded);
        let expanded_w = ((w * 54) / 10).clamp(min_expanded, max_expanded);
        (left_bar.left + expanded_w, true)
    } else {
        (left_bar.right, false)
    }
}

pub fn enable_dpi_awareness() {
    enable_per_monitor_dpi_v2();
}

/// Pure geometry helper: computes the exact full-width top bar AND optional left vertical tab bar
/// rectangles from Chrome's visible frame + either `Chrome_RenderWidgetHostHWND` or extension hints.
pub fn compute_chrome_bars(
    frame: ScreenRect,
    viewport_opt: Option<ScreenRect>,
    top_chrome_hint_px: u16,
    left_chrome_hint_px: u16,
) -> Option<ComputedBars> {
    let (viewport, used_fallback) = match viewport_opt {
        Some(vp)
            if vp.top > frame.top + 4
                && vp.right > vp.left + 100
                && vp.left >= frame.left - 8
                && vp.right <= frame.right + 8 =>
        {
            (vp, false)
        }
        _ => {
            if top_chrome_hint_px <= 4 {
                return None;
            }
            let left_offset = if left_chrome_hint_px < 36 {
                0
            } else {
                left_chrome_hint_px as i32
            };
            let left = (frame.left + left_offset).min(frame.right - 100);
            let top = frame.top + top_chrome_hint_px as i32;
            (
                ScreenRect {
                    left: left.max(frame.left),
                    top,
                    right: frame.right,
                    bottom: frame.bottom,
                },
                true,
            )
        }
    };

    let viewport_left_offset = (viewport.left - frame.left).max(0);
    let has_left_bar = viewport_left_offset >= 36 && frame.bottom > frame.top + 64;

    // Extend fallback bottom by +2px to eliminate fractional HiDPI seam under bookmarks bar
    let top_bottom = (viewport.top + if used_fallback { 2 } else { 0 }).min(frame.bottom);

    // When vertical tabs are open: left_bar owns the ENTIRE left column from frame.top..frame.bottom
    // (including top-left corner), while top_bar owns viewport.left..frame.right (address + bookmarks).
    let top_bar = ScreenRect {
        left: if has_left_bar {
            frame.left + viewport_left_offset
        } else {
            frame.left
        },
        top: frame.top,
        right: frame.right,
        bottom: top_bottom,
    };

    if top_bar.height() <= 4 || top_bar.width() <= 32 {
        return None;
    }

    let left_bar = if has_left_bar {
        Some(ScreenRect {
            left: frame.left,
            top: frame.top,
            right: frame.left + viewport_left_offset,
            bottom: frame.bottom,
        })
    } else {
        None
    };

    let viewport_width = (viewport.right - viewport.left).max(1);
    let chrome_width = (frame.right - frame.left).max(1);
    Some(ComputedBars {
        top_bar,
        left_bar,
        top_bar_height: top_bar.height(),
        viewport_width,
        chrome_width,
        viewport_rect: viewport,
    })
}

pub fn get_window_title(hwnd: HWND) -> String {
    unsafe {
        let mut buf = [0u16; 512];
        let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if len <= 0 {
            String::new()
        } else {
            String::from_utf16_lossy(&buf[..len as usize])
        }
    }
}

/// Returns true for YouTube video watch / Music pages (`"<Title> - YouTube - Google Chrome"`),
/// while returning false for YouTube Home (`"YouTube - Google Chrome"`), `"(3) YouTube - ..."`,
/// `chrome://extensions`, and all other non-YouTube tabs.
pub fn is_youtube_watch_title(title: &str) -> bool {
    title.contains(" - YouTube")
        || title.contains(" \u{2013} YouTube")
        || title.contains(" \u{2014} YouTube")
}

/// Pure geometry helper: derives exact `top_bar` and optional `left_bar` directly from the
/// webpage viewport rectangle (from visible `Chrome_RenderWidgetHostHWND` or UIA `Document`).
/// Handles Edge's ~8px rounded bezel, Edge Horizontal/Vertical Tabs, Copilot Sidebar, and Opera GX Sidebar.
pub fn compute_bars_from_viewport(
    frame: ScreenRect,
    viewport: ScreenRect,
) -> Option<ComputedBars> {
    if viewport.width() < 200 || viewport.height() < 200 {
        return None;
    }
    // Fullscreen guard: webpage starts at or above frame top
    if viewport.top <= frame.top + 4 {
        return None;
    }

    let vp = ScreenRect {
        left: viewport.left.clamp(frame.left, frame.right),
        top: viewport.top.clamp(frame.top, frame.bottom),
        right: viewport.right.clamp(frame.left, frame.right),
        bottom: viewport.bottom.clamp(frame.top, frame.bottom),
    };
    if vp.width() < 200 || vp.height() < 200 {
        return None;
    }

    let left_offset = (vp.left - frame.left).max(0);
    let has_left_bar = left_offset >= 36 && frame.bottom > frame.top + 64;

    let top_bar = ScreenRect {
        left: if has_left_bar { vp.left } else { frame.left },
        top: frame.top,
        right: frame.right,
        bottom: vp.top,
    };
    if top_bar.height() <= 4 || top_bar.width() <= 100 {
        return None;
    }

    let left_bar = if has_left_bar {
        Some(ScreenRect {
            left: frame.left,
            top: frame.top,
            right: vp.left,
            bottom: frame.bottom,
        })
    } else {
        None
    };

    let viewport_width = vp.width().max(1);
    let chrome_width = frame.width().max(1);

    Some(ComputedBars {
        top_bar,
        left_bar,
        top_bar_height: top_bar.height(),
        viewport_width,
        chrome_width,
        viewport_rect: vp,
    })
}

/// Pure geometry helper: derives exact `top_bar` and optional `left_bar` directly from Chrome's
/// UI Automation `TopContainerView` bounding rectangle (zero extension required!).
pub fn compute_bars_from_top_container(
    frame: ScreenRect,
    top_container: ScreenRect,
) -> Option<ComputedBars> {
    if top_container.height() <= 4 || top_container.width() <= 100 {
        return None;
    }
    let tc_left = top_container.left.clamp(frame.left, frame.right);
    let tc_right = top_container.right.clamp(tc_left, frame.right);
    let tc_bottom = (top_container.bottom + 2).clamp(frame.top, frame.bottom);

    // Always start at `frame.top` so Chrome's horizontal tab strip (which sits above
    // `TopContainerView` in horizontal tab mode) is 100% covered too!
    let top_bar = ScreenRect {
        left: tc_left,
        top: frame.top,
        right: tc_right,
        bottom: tc_bottom,
    };

    if top_bar.height() <= 4 || top_bar.width() <= 100 {
        return None;
    }

    let left_offset = (top_bar.left - frame.left).max(0);
    let left_bar = if left_offset >= 36 && frame.bottom > frame.top + 64 {
        Some(ScreenRect {
            left: frame.left,
            top: frame.top,
            right: top_bar.left,
            bottom: frame.bottom,
        })
    } else {
        None
    };

    let viewport_width = (frame.right - top_bar.left).max(1);
    let chrome_width = (frame.right - frame.left).max(1);
    let viewport_rect = ScreenRect {
        left: top_bar.left,
        top: top_bar.bottom,
        right: frame.right,
        bottom: frame.bottom,
    };

    Some(ComputedBars {
        top_bar,
        left_bar,
        top_bar_height: top_bar.height(),
        viewport_width,
        chrome_width,
        viewport_rect,
    })
}

/// Zero-extension foreground Chromium detector using 3-tier viewport detection:
/// 1) 0.01ms Win32 visible `Chrome_RenderWidgetHostHWND` (Chrome, Opera GX, Brave, Cốc Cốc)
/// 2) Background UIA `ControlType.Document` (Microsoft Edge, Opera GX, Vivaldi)
/// 3) Background UIA `TopContainerView` fallback
pub fn detect_foreground_chromium_direct(
    top_overlay_hwnd: HWND,
    left_overlay_hwnd: HWND,
    require_youtube: bool,
    uia: &UiaChromeProbe,
) -> Option<TargetChromeBars> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() || hwnd == top_overlay_hwnd || hwnd == left_overlay_hwnd {
            return None;
        }
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return None;
        }
        if !is_chromium_window(hwnd) {
            return None;
        }
        if require_youtube && !is_youtube_watch_title(&get_window_title(hwnd)) {
            return None;
        }

        let mut frame = get_visible_frame_rect(hwnd)?;
        if IsZoomed(hwnd) != 0 {
            if let Some(work) = get_monitor_work_rect(hwnd) {
                frame = ScreenRect {
                    left: frame.left.max(work.left),
                    top: frame.top.max(work.top),
                    right: frame.right.min(work.right),
                    bottom: frame.bottom.min(work.bottom),
                };
            }
        }

        // Tier 1: fast Win32 visible Chrome_RenderWidgetHostHWND
        let bars = if let Some(vp) = find_render_widget_rect(hwnd, frame) {
            compute_bars_from_viewport(frame, vp)?
        } else {
            // Tier 2 & 3: background UIA Document viewport -> TopContainerView fallback
            match uia.get_layout(hwnd, frame)? {
                UiaLayout::Viewport(vp) => compute_bars_from_viewport(frame, vp)?,
                UiaLayout::TopContainer(tc) => compute_bars_from_top_container(frame, tc)?,
            }
        };

        Some(TargetChromeBars {
            chrome_hwnd: hwnd,
            top_bar: bars.top_bar,
            left_bar: bars.left_bar,
            top_bar_height: bars.top_bar_height,
            viewport_width: bars.viewport_width,
            chrome_width: bars.chrome_width,
            viewport_rect: bars.viewport_rect,
        })
    }
}

pub fn detect_foreground_chromium_bars(
    top_overlay_hwnd: HWND,
    left_overlay_hwnd: HWND,
    top_chrome_hint_px: u16,
    left_chrome_hint_px: u16,
) -> Option<TargetChromeBars> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() || hwnd == top_overlay_hwnd || hwnd == left_overlay_hwnd {
            return None;
        }
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return None;
        }
        if !is_chromium_window(hwnd) {
            return None;
        }

        let mut frame = get_visible_frame_rect(hwnd)?;
        if IsZoomed(hwnd) != 0 {
            if let Some(work) = get_monitor_work_rect(hwnd) {
                frame = ScreenRect {
                    left: frame.left.max(work.left),
                    top: frame.top.max(work.top),
                    right: frame.right.min(work.right),
                    bottom: frame.bottom.min(work.bottom),
                };
            }
        }

        let viewport_opt = find_render_widget_rect(hwnd, frame);
        let bars = compute_chrome_bars(frame, viewport_opt, top_chrome_hint_px, left_chrome_hint_px)?;

        Some(TargetChromeBars {
            chrome_hwnd: hwnd,
            top_bar: bars.top_bar,
            left_bar: bars.left_bar,
            top_bar_height: bars.top_bar_height,
            viewport_width: bars.viewport_width,
            chrome_width: bars.chrome_width,
            viewport_rect: bars.viewport_rect,
        })
    }
}

unsafe fn is_chromium_window(hwnd: HWND) -> bool {
    let mut class_buf = [0u16; 128];
    let len = GetClassNameW(hwnd, class_buf.as_mut_ptr(), class_buf.len() as i32);
    if len <= 0 {
        return false;
    }
    let class_name = String::from_utf16_lossy(&class_buf[..len as usize]);
    if class_name != "Chrome_WidgetWin_1" {
        return false;
    }

    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == 0 {
        return false;
    }

    let proc_handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if proc_handle.is_null() {
        return false;
    }

    let mut path_buf = [0u16; 512];
    let mut path_len = path_buf.len() as u32;
    let ok = QueryFullProcessImageNameW(proc_handle, 0, path_buf.as_mut_ptr(), &mut path_len);
    CloseHandle(proc_handle);
    if ok == 0 || path_len == 0 {
        return false;
    }

    let os_path = OsString::from_wide(&path_buf[..path_len as usize]);
    let exe_name = Path::new(&os_path)
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_ascii_lowercase());

    match exe_name {
        Some(name) => CHROMIUM_EXECUTABLES.iter().any(|allowed| *allowed == name),
        None => false,
    }
}

unsafe fn get_visible_frame_rect(hwnd: HWND) -> Option<ScreenRect> {
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let hr = DwmGetWindowAttribute(
        hwnd,
        DWMWA_EXTENDED_FRAME_BOUNDS as u32,
        (&mut rect as *mut RECT).cast(),
        std::mem::size_of::<RECT>() as u32,
    );
    if hr != 0 && GetWindowRect(hwnd, &mut rect) == 0 {
        return None;
    }
    Some(ScreenRect {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    })
}

unsafe fn get_monitor_work_rect(hwnd: HWND) -> Option<ScreenRect> {
    let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    if hmon.is_null() {
        return None;
    }
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        rcMonitor: RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        rcWork: RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        dwFlags: 0,
    };
    if GetMonitorInfoW(hmon, &mut info) == 0 {
        return None;
    }
    Some(ScreenRect {
        left: info.rcWork.left,
        top: info.rcWork.top,
        right: info.rcWork.right,
        bottom: info.rcWork.bottom,
    })
}

unsafe fn find_render_widget_rect(hwnd: HWND, frame: ScreenRect) -> Option<ScreenRect> {
    let class_name: Vec<u16> = "Chrome_RenderWidgetHostHWND"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut prev: HWND = std::ptr::null_mut();
    let mut best: Option<(i64, ScreenRect)> = None;

    for _ in 0..64 {
        let child = FindWindowExW(hwnd, prev, class_name.as_ptr(), std::ptr::null());
        if child.is_null() {
            break;
        }
        prev = child;
        if IsWindowVisible(child) == 0 {
            continue;
        }
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetWindowRect(child, &mut rect) == 0 {
            continue;
        }
        let w = rect.right - rect.left;
        let h = rect.bottom - rect.top;
        if w < 200 || h < 200 {
            continue;
        }
        if rect.left < frame.left - 12
            || rect.right > frame.right + 12
            || rect.top < frame.top - 4
            || rect.bottom > frame.bottom + 12
        {
            continue;
        }
        let area = (w as i64) * (h as i64);
        let candidate = ScreenRect {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        };
        if best.map_or(true, |(best_area, _)| area > best_area) {
            best = Some((area, candidate));
        }
    }

    best.map(|(_, r)| r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertical_tabs_covers_full_top_bar_and_left_tab_bar() {
        let frame = ScreenRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };
        let viewport = ScreenRect {
            left: 260,
            top: 90,
            right: 1920,
            bottom: 1032,
        };
        let bars = compute_chrome_bars(frame, Some(viewport), 90, 260).unwrap();
        assert_eq!(
            bars.top_bar,
            ScreenRect {
                left: 260,
                top: 0,
                right: 1920,
                bottom: 90
            }
        );
        assert_eq!(
            bars.left_bar,
            Some(ScreenRect {
                left: 0,
                top: 0,
                right: 260,
                bottom: 1032
            })
        );
        assert_eq!(bars.top_bar_height, 90);
        assert_eq!(bars.viewport_width, 1660);
    }

    #[test]
    fn horizontal_tabs_covers_entire_top_frame_with_no_left_bar() {
        let frame = ScreenRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };
        let viewport = ScreenRect {
            left: 0,
            top: 120,
            right: 1920,
            bottom: 1032,
        };
        let bars = compute_chrome_bars(frame, Some(viewport), 120, 0).unwrap();
        assert_eq!(
            bars.top_bar,
            ScreenRect {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 120
            }
        );
        assert_eq!(bars.left_bar, None);
        assert_eq!(bars.viewport_width, 1920);
    }

    #[test]
    fn fullscreen_hides_overlay() {
        let frame = ScreenRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let viewport = ScreenRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        assert_eq!(compute_chrome_bars(frame, Some(viewport), 0, 0), None);
    }

    #[test]
    fn fallback_hints_work_for_collapsed_vertical_tabs_and_horizontal_tabs() {
        let frame = ScreenRect {
            left: 100,
            top: 50,
            right: 1500,
            bottom: 950,
        };
        // Collapsed vertical tab bar (~56px) covers full height including top-left corner
        let bars = compute_chrome_bars(frame, None, 86, 56).unwrap();
        assert_eq!(bars.top_bar.left, 156);
        assert_eq!(bars.top_bar.bottom, 138); // +2px HiDPI seam cover
        assert_eq!(
            bars.left_bar,
            Some(ScreenRect {
                left: 100,
                top: 50,
                right: 156,
                bottom: 950
            })
        );

        // Small border-only hint (<36px) snaps to 0 (no left bar)
        let bars2 = compute_chrome_bars(frame, None, 110, 16).unwrap();
        assert_eq!(bars2.top_bar.left, 100);
        assert_eq!(bars2.left_bar, None);
        assert_eq!(bars2.viewport_width, 1400);
    }

    #[test]
    fn expanded_left_bar_hysteresis_handles_collapsed_and_pinned_rails() {
        // HiDPI 2880px collapsed rail (~96px) expands ~5.4x -> ~518px
        let collapsed_hidpi = ScreenRect {
            left: 0,
            top: 0,
            right: 96,
            bottom: 1800,
        };
        let (exp_r, is_collapsed) = compute_expanded_left_bar_right(collapsed_hidpi, 2880);
        assert!(is_collapsed);
        assert_eq!(exp_r, 518);

        // 1920px 100% DPI collapsed rail (~50px) -> ~270px
        let collapsed_fhd = ScreenRect {
            left: 0,
            top: 0,
            right: 50,
            bottom: 1080,
        };
        let (exp_fhd, is_collapsed_fhd) = compute_expanded_left_bar_right(collapsed_fhd, 1920);
        assert!(is_collapsed_fhd);
        assert_eq!(exp_fhd, 270);

        // Already pinned wide sidebar (~260px on 1920px) stays 260px
        let pinned = ScreenRect {
            left: 0,
            top: 0,
            right: 260,
            bottom: 1080,
        };
        let (pinned_r, is_collapsed_pinned) = compute_expanded_left_bar_right(pinned, 1920);
        assert!(!is_collapsed_pinned);
        assert_eq!(pinned_r, 260);
    }

    #[test]
    fn youtube_watch_title_distinguishes_watch_pages_from_home_and_other_tabs() {
        assert!(is_youtube_watch_title("Tokyo Night Drive - YouTube - Google Chrome"));
        assert!(is_youtube_watch_title("(3) Lo-Fi Beats - YouTube - Microsoft Edge"));
        assert!(is_youtube_watch_title("Song Name - YouTube Music - Brave"));
        assert!(!is_youtube_watch_title("YouTube - Google Chrome"));
        assert!(!is_youtube_watch_title("(5) YouTube - Google Chrome"));
        assert!(!is_youtube_watch_title("Tiện ích - Google Chrome"));
        assert!(!is_youtube_watch_title("Facebook - Google Chrome"));
    }

    #[test]
    fn compute_bars_from_top_container_handles_vertical_horizontal_and_fullscreen() {
        let frame = ScreenRect {
            left: 0,
            top: 0,
            right: 2880,
            bottom: 1798,
        };
        // Vertical tabs: TopContainerView starts at x=112, bottom=164
        let vert = compute_bars_from_top_container(
            frame,
            ScreenRect {
                left: 112,
                top: 0,
                right: 2880,
                bottom: 164,
            },
        )
        .unwrap();
        assert_eq!(vert.top_bar.left, 112);
        assert_eq!(vert.top_bar.top, 0);
        assert_eq!(vert.top_bar.bottom, 166);
        assert_eq!(vert.left_bar.unwrap().right, 112);
        assert_eq!(vert.viewport_width, 2768);

        // Horizontal tabs: TopContainerView starts below tab strip at y=84, bottom=244
        // -> top_bar must still start at frame.top (0) and extend +2px to erase bottom hairline
        let horiz = compute_bars_from_top_container(
            frame,
            ScreenRect {
                left: 0,
                top: 84,
                right: 2880,
                bottom: 244,
            },
        )
        .unwrap();
        assert!(horiz.left_bar.is_none());
        assert_eq!(horiz.top_bar.top, 0);
        assert_eq!(horiz.top_bar.bottom, 246);

        // Fullscreen: TopContainerView height == 0 -> None
        assert!(compute_bars_from_top_container(
            frame,
            ScreenRect {
                left: 0,
                top: 0,
                right: 2880,
                bottom: 0,
            },
        )
        .is_none());
    }

    #[test]
    fn youtube_watch_title_handles_edge_opera_gx_and_unicode_dashes() {
        assert!(is_youtube_watch_title(
            "100 DAYS BEATING STEAL AN EGG IN ROBLOX - YouTube and 3 more pages - Personal - Microsoft\u{200b} Edge"
        ));
        assert!(is_youtube_watch_title("Lo-Fi Hip Hop - YouTube - Opera GX"));
        assert!(is_youtube_watch_title("Song Name \u{2013} YouTube - Opera"));
        assert!(is_youtube_watch_title("Song Name \u{2014} YouTube - Opera GX"));
        assert!(!is_youtube_watch_title("YouTube - Opera GX"));
    }

    #[test]
    fn compute_bars_from_viewport_handles_edge_rounded_bezel_and_copilot_sidebar() {
        let frame = ScreenRect {
            left: 0,
            top: 0,
            right: 2880,
            bottom: 1798,
        };
        let viewport = ScreenRect {
            left: 8,
            top: 156,
            right: 2480,
            bottom: 1790,
        };
        let bars = compute_bars_from_viewport(frame, viewport).unwrap();
        assert!(bars.left_bar.is_none());
        assert_eq!(
            bars.top_bar,
            ScreenRect {
                left: 0,
                top: 0,
                right: 2880,
                bottom: 156
            }
        );
        assert_eq!(bars.viewport_rect, viewport);
        assert_eq!(bars.viewport_width, 2472);
    }

    #[test]
    fn compute_bars_from_viewport_handles_edge_vertical_tabs_and_opera_gx_sidebar() {
        // Opera GX left sidebar (44px) + horizontal tabs (82px)
        let gx_frame = ScreenRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };
        let gx_vp = ScreenRect {
            left: 44,
            top: 82,
            right: 1920,
            bottom: 1032,
        };
        let gx = compute_bars_from_viewport(gx_frame, gx_vp).unwrap();
        assert_eq!(
            gx.left_bar,
            Some(ScreenRect {
                left: 0,
                top: 0,
                right: 44,
                bottom: 1032
            })
        );
        assert_eq!(
            gx.top_bar,
            ScreenRect {
                left: 44,
                top: 0,
                right: 1920,
                bottom: 82
            }
        );

        // Edge vertical tabs (240px) + 8px right/bottom rounded bezel
        let edge_frame = ScreenRect {
            left: 0,
            top: 0,
            right: 2880,
            bottom: 1798,
        };
        let edge_vp = ScreenRect {
            left: 240,
            top: 112,
            right: 2872,
            bottom: 1790,
        };
        let edge = compute_bars_from_viewport(edge_frame, edge_vp).unwrap();
        assert_eq!(
            edge.left_bar,
            Some(ScreenRect {
                left: 0,
                top: 0,
                right: 240,
                bottom: 1798
            })
        );
        assert_eq!(
            edge.top_bar,
            ScreenRect {
                left: 240,
                top: 0,
                right: 2880,
                bottom: 112
            }
        );
        assert_eq!(edge.viewport_rect, edge_vp);
    }

    #[test]
    fn compute_bars_from_viewport_fullscreen_hides_overlay() {
        let frame = ScreenRect {
            left: 0,
            top: 0,
            right: 2880,
            bottom: 1800,
        };
        assert!(compute_bars_from_viewport(frame, frame).is_none());
    }
}
