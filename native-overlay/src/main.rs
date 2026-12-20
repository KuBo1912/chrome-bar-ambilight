#![windows_subsystem = "windows"]

mod d3d11_ffi;
mod gpu_overlay;
mod overlay_window;
mod protocol;
mod renderer;
mod tray;
mod uia_probe;
mod win32;
mod window_tracker;
mod ws_server;

use std::cell::{Cell, RefCell};
use std::ptr::null_mut;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::win32::{
    timeBeginPeriod, timeEndPeriod, CloseHandle, CreateMutexW, CreateWindowExW, DefWindowProcW,
    DestroyWindow, DispatchMessageW, GetCursorPos, GetLastError, GetMessageW, GetModuleHandleW,
    KillTimer, PostQuitMessage, RegisterClassW, SetTimer, TranslateMessage, ERROR_ALREADY_EXISTS,
    HWND, LPARAM, LRESULT, MSG, POINT, WM_DESTROY, WM_LBUTTONUP, WM_RBUTTONUP, WM_TIMER,
    WNDCLASSW, WPARAM,
};

use crate::gpu_overlay::GpuOverlayEngine;
use crate::overlay_window::OverlayWindow;
use crate::protocol::SyncedConfig;
use crate::renderer::{resolve_blend_mode, EffectiveBlendMode, GlowRenderer, TrayBlendOverride};
use crate::tray::{
    show_context_menu, toggle_autostart, TargetMode, TrayIcon, CMD_BLEND_ADDITIVE,
    CMD_BLEND_FOLLOW, CMD_BLEND_SOFTTINT, CMD_EXIT, CMD_TARGET_ALL, CMD_TARGET_YOUTUBE,
    CMD_TOGGLE_AUTOSTART, CMD_TOGGLE_HIDE_ON_HOVER, CMD_TOGGLE_PAUSE, WM_TRAYICON,
};
use crate::uia_probe::UiaChromeProbe;
use crate::window_tracker::{
    compute_expanded_left_bar_right, detect_foreground_chromium_bars,
    detect_foreground_chromium_direct, enable_dpi_awareness,
};
use crate::ws_server::{spawn_ws_server, SharedState};

const TIMER_ID: usize = 1;
const ACTIVE_INTERVAL_MS: u32 = 8; // 120Hz non-blocking GPU check (with 1ms timer resolution)
const HOVER_POLL_INTERVAL_MS: u32 = 24; // snappy cursor-exit detection while bars are hidden on hover
const IDLE_INTERVAL_MS: u32 = 140; // near 0% CPU when hidden
const HEARTBEAT_TIMEOUT: Duration = Duration::from_millis(3500);

struct AppContext {
    state: Arc<Mutex<SharedState>>,
    uia: UiaChromeProbe,
    gpu: Option<GpuOverlayEngine>,
    top_overlay: OverlayWindow,
    top_renderer: GlowRenderer,
    left_overlay: OverlayWindow,
    left_renderer: GlowRenderer,
    _tray: TrayIcon,
    paused: bool,
    target_mode: TargetMode,
    direct_active_now: bool,
    hide_on_hover_override: Option<bool>,
    left_bar_hover_latched: bool,
    blend_override: TrayBlendOverride,
    last_tick: Instant,
    current_timer_ms: u32,
    high_res_timer_active: bool,
}

impl Drop for AppContext {
    fn drop(&mut self) {
        if self.high_res_timer_active {
            unsafe {
                timeEndPeriod(1);
            }
            self.high_res_timer_active = false;
        }
    }
}

thread_local! {
    static APP_CTX: RefCell<Option<AppContext>> = const { RefCell::new(None) };
    static MENU_OPEN: Cell<bool> = const { Cell::new(false) };
}

fn main() {
    enable_dpi_awareness();

    // Single-instance guard
    let mutex_name: Vec<u16> = "Local\\ChromeBarAmbilightMutex"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mutex_handle = unsafe { CreateMutexW(null_mut(), 1, mutex_name.as_ptr()) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        if !mutex_handle.is_null() {
            unsafe { CloseHandle(mutex_handle) };
        }
        return;
    }

    let state = Arc::new(Mutex::new(SharedState::default()));
    spawn_ws_server(Arc::clone(&state));

    let controller_hwnd = match create_controller_window() {
        Some(h) => h,
        None => {
            if !mutex_handle.is_null() {
                unsafe { CloseHandle(mutex_handle) };
            }
            return;
        }
    };

    let top_overlay = match OverlayWindow::create() {
        Some(o) => o,
        None => {
            unsafe {
                DestroyWindow(controller_hwnd);
                if !mutex_handle.is_null() {
                    CloseHandle(mutex_handle);
                }
            }
            return;
        }
    };

    let left_overlay = match OverlayWindow::create() {
        Some(o) => o,
        None => {
            unsafe {
                DestroyWindow(controller_hwnd);
                if !mutex_handle.is_null() {
                    CloseHandle(mutex_handle);
                }
            }
            return;
        }
    };

    let uia = UiaChromeProbe::spawn();
    let gpu = GpuOverlayEngine::try_new();
    let tray = TrayIcon::create(controller_hwnd);

    APP_CTX.with(|cell| {
        *cell.borrow_mut() = Some(AppContext {
            state,
            uia,
            gpu,
            top_overlay,
            top_renderer: GlowRenderer::new(),
            left_overlay,
            left_renderer: GlowRenderer::new(),
            _tray: tray,
            paused: false,
            target_mode: TargetMode::YouTubeAuto,
            direct_active_now: false,
            hide_on_hover_override: None,
            left_bar_hover_latched: false,
            blend_override: TrayBlendOverride::FollowExtension,
            last_tick: Instant::now(),
            current_timer_ms: IDLE_INTERVAL_MS,
            high_res_timer_active: false,
        });
    });

    unsafe {
        SetTimer(controller_hwnd, TIMER_ID, IDLE_INTERVAL_MS, None);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        KillTimer(controller_hwnd, TIMER_ID);
    }

    APP_CTX.with(|cell| {
        *cell.borrow_mut() = None;
    });

    if !mutex_handle.is_null() {
        unsafe { CloseHandle(mutex_handle) };
    }
}

fn create_controller_window() -> Option<HWND> {
    unsafe {
        let hinstance = GetModuleHandleW(std::ptr::null());
        let class_name: Vec<u16> = "YoutubeAmbilightOverlayController"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(controller_wnd_proc),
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

        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            class_name.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            hinstance,
            null_mut(),
        );
        if hwnd.is_null() {
            None
        } else {
            Some(hwnd)
        }
    }
}

fn tick(controller_hwnd: HWND) {
    APP_CTX.with(|cell| {
        let Ok(mut borrow) = cell.try_borrow_mut() else {
            return;
        };
        let ctx = match borrow.as_mut() {
            Some(c) => c,
            None => return,
        };

        let now = Instant::now();
        let dt = now.duration_since(ctx.last_tick).as_secs_f32();
        ctx.last_tick = now;

        let (connected, mut frame, config, fresh) = {
            let s = ctx.state.lock().unwrap();
            let fresh = now.duration_since(s.last_activity) <= HEARTBEAT_TIMEOUT;
            (s.connected, s.frame, s.config, fresh)
        };

        let (top_hwnd_guard, left_hwnd_guard) = match ctx.gpu.as_ref() {
            Some(g) => (g.top_hwnd(), g.left_hwnd()),
            None => (ctx.top_overlay.hwnd(), ctx.left_overlay.hwnd()),
        };

        let use_ws = !ctx.paused && connected && frame.active && fresh;
        let direct_mode = !use_ws && !ctx.paused && ctx.gpu.is_some();
        let config = if use_ws {
            config
        } else {
            SyncedConfig::default()
        };

        let target = if use_ws {
            detect_foreground_chromium_bars(
                top_hwnd_guard,
                left_hwnd_guard,
                frame.top_chrome_hint_px,
                frame.left_chrome_hint_px,
            )
        } else if direct_mode {
            detect_foreground_chromium_direct(
                top_hwnd_guard,
                left_hwnd_guard,
                ctx.target_mode == TargetMode::YouTubeAuto,
                &ctx.uia,
            )
        } else {
            None
        };
        ctx.direct_active_now = direct_mode && target.is_some();

        // Acquire latest desktop frame on GPU (0 CPU copy, 60 FPS) when active
        if let Some(t) = target {
            if let Some(gpu) = ctx.gpu.as_mut() {
                gpu.acquire_desktop_frame();
                if use_ws && frame.sample_from_desktop {
                    gpu.fill_samples_from_desktop(t.top_bar, t.viewport_width, &mut frame);
                }
            }
        }

        let mut pt = POINT { x: 0, y: 0 };
        unsafe { GetCursorPos(&mut pt) };
        let hide_on_hover = ctx
            .hide_on_hover_override
            .unwrap_or(config.hide_tab_on_hover);

        let skip_top_left_px: usize = 0;
        let mut left_bar_is_collapsed = false;
        if hide_on_hover {
            if let Some(t) = target {
                if let Some(lb) = t.left_bar {
                    let (fallback_expanded_right, is_collapsed_rail) =
                        compute_expanded_left_bar_right(lb, t.chrome_width);
                    left_bar_is_collapsed = is_collapsed_rail;
                    let expanded_right = if ctx.left_bar_hover_latched && is_collapsed_rail {
                        ctx.gpu
                            .as_mut()
                            .and_then(|g| {
                                g.detect_live_flyout_right(t.top_bar, lb)
                                    .or_else(|| g.learned_flyout_right(lb))
                            })
                            .unwrap_or(fallback_expanded_right)
                    } else {
                        fallback_expanded_right
                    };
                    let in_vertical_span = pt.y >= lb.top && pt.y < lb.bottom;
                    if ctx.left_bar_hover_latched {
                        ctx.left_bar_hover_latched =
                            in_vertical_span && pt.x >= lb.left && pt.x < expanded_right;
                    } else if in_vertical_span && pt.x >= lb.left && pt.x < lb.right {
                        ctx.left_bar_hover_latched = true;
                    }
                } else {
                    ctx.left_bar_hover_latched = false;
                }
            } else {
                ctx.left_bar_hover_latched = false;
            }
        } else {
            ctx.left_bar_hover_latched = false;
        }

        let cursor_in_horiz_tab_strip = target.as_ref().is_some_and(|t| {
            t.left_bar.is_none()
                && pt.x >= t.top_bar.left
                && pt.x < t.top_bar.right
                && pt.y >= t.top_bar.top
                && pt.y < t.top_bar.top + (t.top_bar.height() * 36) / 100
        });

        let hover_hides_top = hide_on_hover
            && (cursor_in_horiz_tab_strip
                || (ctx.left_bar_hover_latched && left_bar_is_collapsed));
        let hover_hides_left = hide_on_hover && ctx.left_bar_hover_latched;

        let should_show_top = target.is_some() && config.direction_top && !hover_hides_top;
        let should_show_left = target.as_ref().and_then(|t| t.left_bar).is_some()
            && config.direction_left
            && !hover_hides_left;

        if target.is_none() {
            // Instant 0ms hide on tab switch, window blur, minimize, or fullscreen
            ctx.top_renderer.force_hide();
            ctx.left_renderer.force_hide();
        } else {
            ctx.top_renderer
                .step_smoothing(&frame, &config, should_show_top, hover_hides_top, dt);
            ctx.left_renderer
                .step_smoothing(&frame, &config, should_show_left, hover_hides_left, dt);
        }

        let top_visible_now = ctx.top_renderer.opacity() > 0.002;
        let left_visible_now = ctx.left_renderer.opacity() > 0.002;

        if let Some(gpu) = ctx.gpu.as_mut() {
            if top_visible_now {
                if let Some(t) = target {
                    gpu.calibrate_top_theme_if_needed(t.top_bar, t.chrome_hwnd);
                    let blend = resolve_blend_mode(
                        &config,
                        ctx.blend_override,
                        gpu.is_top_capture_excluded(),
                    );
                    if direct_mode {
                        gpu.render_top_direct(
                            t.top_bar,
                            t.viewport_rect,
                            t.viewport_width,
                            ctx.top_renderer.opacity(),
                            blend,
                        );
                    } else {
                        let samples = ctx
                            .top_renderer
                            .processed_top_samples(&config, frame.pre_processed);
                        gpu.render_top(
                            t.top_bar,
                            t.viewport_width,
                            &samples,
                            &frame,
                            &config,
                            ctx.top_renderer.opacity(),
                            blend,
                        );
                    }
                } else {
                    gpu.hide_top();
                }
            } else {
                gpu.hide_top();
            }

            if left_visible_now {
                if let Some(t) = target {
                    if let Some(lb) = t.left_bar {
                        gpu.calibrate_left_theme_if_needed(lb, t.chrome_hwnd);
                        let blend = resolve_blend_mode(
                            &config,
                            ctx.blend_override,
                            gpu.is_left_capture_excluded(),
                        );
                        if direct_mode {
                            gpu.render_left_direct(
                                lb,
                                t.viewport_rect,
                                t.top_bar_height,
                                t.viewport_width,
                                ctx.left_renderer.opacity(),
                                blend,
                            );
                        } else {
                            let left_samples = ctx
                                .left_renderer
                                .processed_left_samples(&config, frame.pre_processed);
                            gpu.render_left(
                                lb,
                                t.top_bar_height,
                                t.viewport_width,
                                &left_samples,
                                &frame,
                                &config,
                                ctx.left_renderer.opacity(),
                                blend,
                            );
                        }
                    } else {
                        gpu.hide_left();
                    }
                } else {
                    gpu.hide_left();
                }
            } else {
                gpu.hide_left();
            }
        } else {
            // Automatic GDI fallback
            if top_visible_now {
                if let Some(t) = target {
                    if ctx
                        .top_renderer
                        .ensure_size(t.top_bar.width(), t.top_bar.height())
                    {
                        let blend = resolve_blend_mode(
                            &config,
                            ctx.blend_override,
                            ctx.top_overlay.is_capture_excluded(),
                        );
                        if blend == EffectiveBlendMode::SmartOverride {
                            ctx.top_renderer.refresh_ui_mask_if_needed(
                                t.top_bar,
                                !ctx.top_overlay.is_visible(),
                                4,
                                0,
                            );
                        }
                        ctx.top_renderer.render(
                            &frame,
                            &config,
                            t.viewport_width,
                            skip_top_left_px,
                            blend,
                        );
                        ctx.top_overlay
                            .present(t.chrome_hwnd, t.top_bar, ctx.top_renderer.hdc());
                    }
                } else {
                    ctx.top_overlay.hide();
                }
            } else if ctx.top_overlay.is_visible() {
                ctx.top_overlay.hide();
            }

            if left_visible_now {
                if let Some(t) = target {
                    if let Some(lb) = t.left_bar {
                        if ctx.left_renderer.ensure_size(lb.width(), lb.height()) {
                            let blend = resolve_blend_mode(
                                &config,
                                ctx.blend_override,
                                ctx.left_overlay.is_capture_excluded(),
                            );
                            if blend == EffectiveBlendMode::SmartOverride {
                                ctx.left_renderer.refresh_ui_mask_if_needed(
                                    lb,
                                    !ctx.left_overlay.is_visible(),
                                    0,
                                    3,
                                );
                            }
                            ctx.left_renderer.render_left(
                                &frame,
                                &config,
                                t.top_bar_height,
                                t.viewport_width,
                                blend,
                            );
                            ctx.left_overlay
                                .present(t.chrome_hwnd, lb, ctx.left_renderer.hdc());
                        }
                    } else {
                        ctx.left_overlay.hide();
                    }
                } else {
                    ctx.left_overlay.hide();
                }
            } else if ctx.left_overlay.is_visible() {
                ctx.left_overlay.hide();
            }
        }

        // Adaptive timer cadence based on activity & extension framerateLimit
        let any_active =
            top_visible_now || left_visible_now || should_show_top || should_show_left;
        let hover_waiting = target.is_some() && (hover_hides_top || hover_hides_left);
        let desired_ms = if any_active {
            if config.framerate_limit > 0 && config.framerate_limit < 60 {
                (1000 / config.framerate_limit as u32).clamp(ACTIVE_INTERVAL_MS, 50)
            } else {
                ACTIVE_INTERVAL_MS
            }
        } else if hover_waiting {
            HOVER_POLL_INTERVAL_MS
        } else {
            IDLE_INTERVAL_MS
        };

        if any_active && !ctx.high_res_timer_active {
            unsafe {
                timeBeginPeriod(1);
            }
            ctx.high_res_timer_active = true;
        } else if !any_active && ctx.high_res_timer_active {
            unsafe {
                timeEndPeriod(1);
            }
            ctx.high_res_timer_active = false;
        }

        if desired_ms != ctx.current_timer_ms {
            ctx.current_timer_ms = desired_ms;
            unsafe {
                SetTimer(controller_hwnd, TIMER_ID, desired_ms, None);
            }
        }
    });
}

fn handle_tray_click(controller_hwnd: HWND) {
    let already_open = MENU_OPEN.with(|flag| {
        if flag.get() {
            true
        } else {
            flag.set(true);
            false
        }
    });
    if already_open {
        return;
    }

    // Snapshot state with a short borrow that is dropped BEFORE entering TrackPopupMenu's modal loop
    let snapshot = APP_CTX.with(|cell| {
        let Ok(borrow) = cell.try_borrow() else {
            return None;
        };
        let ctx = borrow.as_ref()?;
        let (connected, hide_ext) = ctx
            .state
            .lock()
            .map(|s| (s.connected, s.config.hide_tab_on_hover))
            .unwrap_or((false, true));
        let hide_on_hover = ctx.hide_on_hover_override.unwrap_or(hide_ext);
        let gpu_active = ctx.gpu.is_some();
        Some((
            connected,
            ctx.direct_active_now,
            gpu_active,
            ctx.paused,
            hide_on_hover,
            ctx.target_mode,
            ctx.blend_override,
        ))
    });

    let Some((connected, direct_active, gpu_active, paused, hide_on_hover, target_mode, blend_override)) = snapshot else {
        MENU_OPEN.with(|flag| flag.set(false));
        return;
    };

    let cmd = show_context_menu(
        controller_hwnd,
        connected,
        direct_active,
        gpu_active,
        paused,
        hide_on_hover,
        target_mode,
        blend_override,
    );
    MENU_OPEN.with(|flag| flag.set(false));

    if cmd == CMD_EXIT {
        unsafe {
            DestroyWindow(controller_hwnd);
        }
        return;
    }

    APP_CTX.with(|cell| {
        let Ok(mut borrow) = cell.try_borrow_mut() else {
            return;
        };
        let Some(ctx) = borrow.as_mut() else {
            return;
        };
        match cmd {
            CMD_TOGGLE_PAUSE => {
                ctx.paused = !ctx.paused;
                if ctx.paused {
                    if let Some(gpu) = ctx.gpu.as_mut() {
                        gpu.hide_all();
                    }
                    ctx.top_overlay.hide();
                    ctx.left_overlay.hide();
                }
            }
            CMD_TOGGLE_HIDE_ON_HOVER => {
                let ext_val = ctx
                    .state
                    .lock()
                    .map(|s| s.config.hide_tab_on_hover)
                    .unwrap_or(true);
                let cur = ctx.hide_on_hover_override.unwrap_or(ext_val);
                ctx.hide_on_hover_override = Some(!cur);
            }
            CMD_TARGET_YOUTUBE => ctx.target_mode = TargetMode::YouTubeAuto,
            CMD_TARGET_ALL => ctx.target_mode = TargetMode::AllSites,
            CMD_BLEND_FOLLOW => ctx.blend_override = TrayBlendOverride::FollowExtension,
            CMD_BLEND_ADDITIVE => ctx.blend_override = TrayBlendOverride::ForceSmartOverride,
            CMD_BLEND_SOFTTINT => ctx.blend_override = TrayBlendOverride::ForceSoftTint,
            CMD_TOGGLE_AUTOSTART => toggle_autostart(),
            _ => {}
        }
    });
}

unsafe extern "system" fn controller_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TIMER => {
            if wparam == TIMER_ID {
                tick(hwnd);
            }
            0
        }
        WM_TRAYICON => {
            let mouse_msg = (lparam as u32) & 0xFFFF;
            if mouse_msg == WM_RBUTTONUP || mouse_msg == WM_LBUTTONUP {
                handle_tray_click(hwnd);
            }
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
