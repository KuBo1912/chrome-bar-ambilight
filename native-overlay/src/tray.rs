use std::ptr::null_mut;

use crate::win32::{
    AppendMenuW, CreateBitmap, CreateIconIndirect, CreatePopupMenu, DeleteObject, DestroyIcon,
    DestroyMenu, GetCursorPos, PostMessageW, RegCloseKey, RegDeleteValueW, RegOpenKeyExW,
    RegQueryValueExW, RegSetValueExW, SetForegroundWindow, Shell_NotifyIconW, TrackPopupMenu,
    HICON, HKEY, HKEY_CURRENT_USER, HMENU, HWND, ICONINFO, KEY_READ, KEY_WRITE, MF_CHECKED,
    MF_GRAYED, MF_SEPARATOR, MF_STRING, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
    NOTIFYICONDATAW, POINT, REG_SZ, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, WM_APP, WM_NULL,
};

use crate::renderer::TrayBlendOverride;

pub const WM_TRAYICON: u32 = WM_APP + 1;
const TRAY_ICON_ID: u32 = 1;

pub const CMD_TOGGLE_PAUSE: u32 = 1001;
pub const CMD_BLEND_FOLLOW: u32 = 1002;
pub const CMD_BLEND_ADDITIVE: u32 = 1003;
pub const CMD_BLEND_SOFTTINT: u32 = 1004;
pub const CMD_TOGGLE_AUTOSTART: u32 = 1005;
pub const CMD_TOGGLE_HIDE_ON_HOVER: u32 = 1006;
pub const CMD_TARGET_YOUTUBE: u32 = 1007;
pub const CMD_TARGET_ALL: u32 = 1008;
pub const CMD_EXIT: u32 = 1099;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetMode {
    YouTubeAuto,
    AllSites,
}

const RUN_KEY_PATH: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE_NAME: &str = "ChromeBarAmbilight";
const LEGACY_RUN_VALUE_NAME: &str = "YoutubeAmbilightOverlay";

pub struct TrayIcon {
    hwnd: HWND,
    hicon: HICON,
    added: bool,
}

impl TrayIcon {
    pub fn create(hwnd: HWND) -> Self {
        let hicon = create_ambient_glow_icon();
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = TRAY_ICON_ID;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAYICON;
        nid.hIcon = hicon;

        let tip = "Chrome Bar Ambilight";
        for (dst, src) in nid.szTip.iter_mut().zip(tip.encode_utf16()) {
            *dst = src;
        }

        let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) != 0 };
        Self { hwnd, hicon, added }
    }
}

pub fn show_context_menu(
    hwnd: HWND,
    connected: bool,
    direct_active: bool,
    gpu_active: bool,
    paused: bool,
    hide_on_hover: bool,
    target_mode: TargetMode,
    blend_override: TrayBlendOverride,
) -> u32 {
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return 0;
        }

        let status_text = if paused {
            "Status: Paused"
        } else if connected {
            "Status: Extension Connected"
        } else if direct_active {
            "Status: Active (Direct GPU)"
        } else if target_mode == TargetMode::YouTubeAuto {
            "Status: Ready (Open YouTube)"
        } else {
            "Status: Ready (All Browser Tabs)"
        };
        append_menu_item(menu, MF_STRING | MF_GRAYED, 0, status_text);
        let engine_text = if gpu_active {
            "Engine: GPU (D3D11 + DXGI)"
        } else {
            "Engine: GDI (Fallback)"
        };
        append_menu_item(menu, MF_STRING | MF_GRAYED, 0, engine_text);
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());

        let pause_text = if paused {
            "Resume Overlay"
        } else {
            "Pause Overlay"
        };
        append_menu_item(menu, MF_STRING, CMD_TOGGLE_PAUSE, pause_text);
        let check = |cond: bool| if cond { MF_STRING | MF_CHECKED } else { MF_STRING };
        append_menu_item(
            menu,
            check(hide_on_hover),
            CMD_TOGGLE_HIDE_ON_HOVER,
            "Hide Tab Bar on Hover",
        );
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        append_menu_item(
            menu,
            check(target_mode == TargetMode::YouTubeAuto),
            CMD_TARGET_YOUTUBE,
            "Target: YouTube Only (Auto)",
        );
        append_menu_item(
            menu,
            check(target_mode == TargetMode::AllSites),
            CMD_TARGET_ALL,
            "Target: All Browser Tabs",
        );
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        append_menu_item(
            menu,
            check(blend_override == TrayBlendOverride::FollowExtension),
            CMD_BLEND_FOLLOW,
            "Mode: Auto (Smart Override)",
        );
        append_menu_item(
            menu,
            check(blend_override == TrayBlendOverride::ForceSmartOverride),
            CMD_BLEND_ADDITIVE,
            "Mode: Force Smart Override",
        );
        append_menu_item(
            menu,
            check(blend_override == TrayBlendOverride::ForceSoftTint),
            CMD_BLEND_SOFTTINT,
            "Mode: Force Soft Tint",
        );
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());

        append_menu_item(
            menu,
            check(is_autostart_enabled()),
            CMD_TOGGLE_AUTOSTART,
            "Start with Windows",
        );
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        append_menu_item(menu, MF_STRING, CMD_EXIT, "Exit");

        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            hwnd,
            std::ptr::null(),
        );
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        cmd as u32
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        unsafe {
            if self.added {
                let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
                nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
                nid.hWnd = self.hwnd;
                nid.uID = TRAY_ICON_ID;
                Shell_NotifyIconW(NIM_DELETE, &nid);
            }
            if !self.hicon.is_null() {
                DestroyIcon(self.hicon);
            }
        }
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn append_menu_item(menu: HMENU, flags: u32, id: u32, text: &str) {
    let w = to_wide(text);
    AppendMenuW(menu, flags, id as usize, w.as_ptr());
}

/// Programmatically builds a clean 16x16 glowing prism icon (zero external assets).
fn create_ambient_glow_icon() -> HICON {
    const W: i32 = 16;
    const H: i32 = 16;
    let mut color_pixels = vec![0u8; (W * H * 4) as usize];
    let mask_bytes = vec![0u8; ((W * H) / 8) as usize];

    for y in 0..H {
        for x in 0..W {
            let dx = (x as f32 - 7.5) / 7.5;
            let dy = (y as f32 - 7.5) / 7.5;
            let dist = (dx * dx + dy * dy).sqrt();
            let idx = ((y * W + x) * 4) as usize;
            if dist <= 1.0 {
                let glow = (1.0 - dist * 0.65).clamp(0.0, 1.0);
                // Warm-to-violet gradient matching ambient light
                let t = x as f32 / (W - 1) as f32;
                let r = ((1.0 - t) * 255.0 + t * 130.0) * glow;
                let g = ((1.0 - t) * 90.0 + t * 190.0) * glow;
                let b = ((1.0 - t) * 60.0 + t * 255.0) * glow;
                let a = if dist < 0.85 { 255.0 } else { (1.0 - (dist - 0.85) / 0.15) * 255.0 };
                color_pixels[idx] = b.clamp(0.0, 255.0) as u8;
                color_pixels[idx + 1] = g.clamp(0.0, 255.0) as u8;
                color_pixels[idx + 2] = r.clamp(0.0, 255.0) as u8;
                color_pixels[idx + 3] = a.clamp(0.0, 255.0) as u8;
            }
        }
    }

    unsafe {
        let hbm_color = CreateBitmap(W, H, 1, 32, color_pixels.as_ptr().cast());
        let hbm_mask = CreateBitmap(W, H, 1, 1, mask_bytes.as_ptr().cast());
        let icon_info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let hicon = CreateIconIndirect(&icon_info);
        if !hbm_color.is_null() {
            DeleteObject(hbm_color);
        }
        if !hbm_mask.is_null() {
            DeleteObject(hbm_mask);
        }
        hicon
    }
}

pub fn is_autostart_enabled() -> bool {
    unsafe {
        let key_path = to_wide(RUN_KEY_PATH);
        let value_name = to_wide(RUN_VALUE_NAME);
        let mut hkey: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, key_path.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return false;
        }
        let mut size: u32 = 0;
        let exists = RegQueryValueExW(
            hkey,
            value_name.as_ptr(),
            null_mut(),
            null_mut(),
            null_mut(),
            &mut size,
        ) == 0;
        RegCloseKey(hkey);
        exists
    }
}

pub fn toggle_autostart() {
    let currently_enabled = is_autostart_enabled();
    unsafe {
        let key_path = to_wide(RUN_KEY_PATH);
        let value_name = to_wide(RUN_VALUE_NAME);
        let mut hkey: HKEY = null_mut();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            key_path.as_ptr(),
            0,
            KEY_WRITE,
            &mut hkey,
        ) != 0
        {
            return;
        }

        if currently_enabled {
            let _ = RegDeleteValueW(hkey, value_name.as_ptr());
        } else if let Ok(exe_path) = std::env::current_exe() {
            let legacy_name = to_wide(LEGACY_RUN_VALUE_NAME);
            let _ = RegDeleteValueW(hkey, legacy_name.as_ptr());
            let quoted = format!("\"{}\"", exe_path.to_string_lossy());
            let data = to_wide(&quoted);
            let byte_len = (data.len() * std::mem::size_of::<u16>()) as u32;
            let _ = RegSetValueExW(
                hkey,
                value_name.as_ptr(),
                0,
                REG_SZ,
                data.as_ptr().cast(),
                byte_len,
            );
        }
        RegCloseKey(hkey);
    }
}
