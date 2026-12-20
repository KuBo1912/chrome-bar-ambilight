use std::ptr::null_mut;
use std::time::{Duration, Instant};

use crate::d3d11_ffi::*;
use crate::protocol::{FramePacket, SyncedConfig, LEFT_SAMPLE_COUNT, SAMPLE_COUNT};
use crate::renderer::{detect_theme_colors_from_bgra, DetectedThemeColors, EffectiveBlendMode};
use crate::win32::{
    exclude_window_from_capture, CreateWindowExW, DefWindowProcW, DestroyWindow, GetModuleHandleW,
    RegisterClassW, SetWindowPos, ShowWindow, HTTRANSPARENT, HWND, HWND_TOP, HWND_TOPMOST, LPARAM,
    LRESULT, SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, WM_NCHITTEST, WNDCLASSW,
    WPARAM, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use crate::window_tracker::ScreenRect;

const VS_SRC: &str = r#"
struct VSOut {
    float4 pos : SV_Position;
};
VSOut main(uint id : SV_VertexID) {
    VSOut o;
    float2 uv = float2((id << 1) & 2, id & 2);
    o.pos = float4(uv * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
    return o;
}
"#;

const PS_SRC: &str = r#"
Texture2D<float4> DesktopTex : register(t0);

cbuffer OverlayCB : register(b0) {
    float4 rect_info;    // x=src_x, y=src_y, z=bar_w, w=bar_h
    float4 tex_info;     // x=desktop_w, y=desktop_h, z=mode(0=top,1=left), w=blend(0=SmartOverride,1=SoftTint)
    float4 video_bounds; // x=video_left_px, y=video_right_px, z=video_top_px, w=video_height_px
    float4 glow_params;  // x=spread, y=blur2, z=fade_start, w=easing
    float4 mix_params;   // x=master_opacity, y=bar_gain, z=override_alpha, w=bg_is_light
    float4 dir_params;   // x=dir_left, y=dir_right, z=viewport_w, w=top_bar_h
    float4 bg_color;     // rgb=primary bg (0..1), w=has_pill
    float4 pill_color;   // rgb=pill bg (0..1), w=has_shade
    float4 shade_color;  // rgb=tertiary shade (0..1), w=divider_override_px
    float4 samples[32];  // 32 top samples or first 16 left samples
};

float max3(float3 v) {
    return max(v.x, max(v.y, v.z));
}

float3 sample_top_color(float xf, out float col_h) {
    float v_left = video_bounds.x;
    float v_right = max(video_bounds.y, v_left + 16.0);
    float v_w = max(v_right - v_left, 16.0);
    float horiz_spread = max(v_w * max(glow_params.x / 100.0, 0.04) + glow_params.y * 2.2, 18.0);

    if (xf >= v_left && xf <= v_right) {
        float u = saturate((xf - v_left) / v_w) * 31.0;
        uint i0 = (uint)floor(u);
        uint i1 = min(i0 + 1, 31);
        float frac = u - (float)i0;
        col_h = 1.0;
        return lerp(samples[i0].rgb, samples[i1].rgb, frac);
    } else if (xf < v_left) {
        float dist = v_left - xf;
        if (dir_params.x > 0.5) {
            float t = saturate(dist / horiz_spread);
            col_h = (1.0 - t) * (1.0 - t);
        } else {
            col_h = 1.0 - saturate(dist / 12.0);
        }
        return samples[0].rgb;
    } else {
        float dist = xf - v_right;
        if (dir_params.y > 0.5) {
            float t = saturate(dist / horiz_spread);
            col_h = (1.0 - t) * (1.0 - t);
        } else {
            col_h = 1.0 - saturate(dist / 12.0);
        }
        return samples[31].rgb;
    }
}

float3 sample_left_color(float yf, out float row_v) {
    float v_top = dir_params.w + video_bounds.z;
    float v_h = max(video_bounds.w, 120.0);
    float v_bottom = v_top + v_h;
    float vert_spread = max(max(v_h * (0.28 + glow_params.x / 100.0) + glow_params.y * 3.0, dir_params.w * 1.6), 64.0);

    if (yf >= v_top && yf <= v_bottom) {
        float u = saturate((yf - v_top) / v_h) * 15.0;
        uint i0 = (uint)floor(u);
        uint i1 = min(i0 + 1, 15);
        float frac = u - (float)i0;
        row_v = 1.0;
        return lerp(samples[i0].rgb, samples[i1].rgb, frac);
    } else if (yf < v_top) {
        float t = saturate((v_top - yf) / vert_spread);
        row_v = (1.0 - t) * (1.0 - t);
        return samples[0].rgb;
    } else {
        float t = saturate((yf - v_bottom) / vert_spread);
        row_v = (1.0 - t) * (1.0 - t);
        return samples[15].rgb;
    }
}

float4 main(float4 pos : SV_Position) : SV_Target {
    float master_opacity = mix_params.x;
    if (master_opacity <= 0.001) {
        return float4(0.0, 0.0, 0.0, 0.0);
    }

    float px = floor(pos.x);
    float py = floor(pos.y);
    float bar_w = rect_info.z;
    float bar_h = rect_info.w;
    int mode = (int)round(tex_info.z);
    bool is_left = (mode == 1 || mode == 3 || mode == 5);
    bool is_pre = (mode == 2 || mode == 3);
    bool is_direct = (mode == 4 || mode == 5);
    bool is_soft_tint = tex_info.w > 0.5;
    bool bg_is_light = mix_params.w > 0.5;

    // 1. Spatial ambient glow calculation
    float3 vid_rgb;
    float glow;
    float fade_start = clamp(glow_params.z / 100.0, -0.5, 0.92);
    float easing = clamp(glow_params.w, 0.25, 25.0);
    float bar_gain = mix_params.y;

    if (is_direct && !is_left) {
        // Zero-Extension Direct GPU Top Bar: sample WesselKroos's rendered YouTube ambient
        // directly from DesktopTex 6..12px inside viewport top with 45° radial projection.
        // Uses viewport bounds in video_bounds (vp_l, vp_r, vp_t, vp_b) to skip Edge's rounded bezel & Copilot sidebar.
        float vp_l = (video_bounds.y > video_bounds.x + 16.0) ? video_bounds.x : rect_info.x;
        float vp_r = (video_bounds.y > video_bounds.x + 16.0) ? video_bounds.y : (rect_info.x + bar_w);
        float vp_t = (video_bounds.z > 0.5) ? video_bounds.z : (rect_info.y + bar_h);
        float cx = 0.5 * (vp_l + vp_r);
        float cy = vp_t + max(dir_params.w * 2.2, 320.0);
        float denom = max(cy - (rect_info.y + py), 1.0);
        float ray_scale = (cy - vp_t) / denom;
        float x_seam = cx + ((rect_info.x + px) - cx) * ray_scale;
        int sy0 = clamp((int)(vp_t + 6.0), 0, (int)tex_info.y - 1);
        int sy1 = clamp((int)(vp_t + 12.0), 0, (int)tex_info.y - 1);
        int min_sx = clamp((int)(vp_l + 14.0), 0, (int)tex_info.x - 1);
        int max_sx = clamp((int)(vp_r - 14.0), min_sx, (int)tex_info.x - 1);
        float3 acc = float3(0.0, 0.0, 0.0);
        float wsum = 0.0;
        float3 fallback_acc = float3(0.0, 0.0, 0.0);
        float fallback_w = 0.0;
        [unroll]
        for (int ti = -3; ti <= 3; ti++) {
            float wt = 1.0 / (1.0 + 0.22 * (float)(ti * ti));
            int sx_t = clamp((int)(x_seam + (float)ti * 14.0), min_sx, max_sx);
            float3 c0 = DesktopTex.Load(int3(sx_t, sy0, 0)).rgb;
            float3 c1 = DesktopTex.Load(int3(sx_t, sy1, 0)).rgb;
            float3 c = 0.5 * (c0 + c1);
            fallback_acc += c * wt;
            fallback_w += wt;
            if (bg_is_light || max3(c) < 0.88) {
                acc += c * wt;
                wsum += wt;
            }
        }
        vid_rgb = (wsum > 0.01) ? (acc / wsum) : (fallback_acc / max(fallback_w, 0.001));
        float dist = bar_h - 1.0 - py;
        float max_reach = max(bar_h * 2.3, 240.0);
        float t = saturate(dist / max_reach);
        glow = pow(1.0 - t, 1.15);
    } else if (is_direct && is_left) {
        // Zero-Extension Direct GPU Left Bar (Chrome/Edge Vertical Tabs & Opera GX Sidebar):
        // sample 6..12px inside viewport left edge to avoid rounded bezels.
        float vp_l = (video_bounds.y > video_bounds.x + 16.0) ? video_bounds.x : (rect_info.x + bar_w);
        float vp_r = (video_bounds.y > video_bounds.x + 16.0) ? video_bounds.y : (rect_info.x + bar_w + max(dir_params.z, 600.0));
        float vp_t = (video_bounds.z > 0.5) ? video_bounds.z : (rect_info.y + dir_params.w);
        float vp_b = (video_bounds.w > vp_t + 32.0) ? video_bounds.w : (rect_info.y + bar_h);
        float cx = 0.5 * (vp_l + vp_r);
        float cy = vp_t + max((vp_b - vp_t) * 0.36, 260.0);
        float denom = max(cx - (rect_info.x + px), 1.0);
        float ray_scale = (cx - vp_l) / denom;
        float y_seam = cy + ((rect_info.y + py) - cy) * ray_scale;
        float y_min = vp_t + 14.0;
        float y_max = max(y_min + 1.0, vp_b - 14.0);
        y_seam = clamp(y_seam, y_min, y_max);
        int sx0 = clamp((int)(vp_l + 6.0), 0, (int)tex_info.x - 1);
        int sx1 = clamp((int)(vp_l + 12.0), 0, (int)tex_info.x - 1);
        int min_sy = clamp((int)y_min, 0, (int)tex_info.y - 1);
        int max_sy = clamp((int)y_max, min_sy, (int)tex_info.y - 1);
        float3 acc = float3(0.0, 0.0, 0.0);
        float wsum = 0.0;
        float3 fallback_acc = float3(0.0, 0.0, 0.0);
        float fallback_w = 0.0;
        [unroll]
        for (int ti = -3; ti <= 3; ti++) {
            float wt = 1.0 / (1.0 + 0.22 * (float)(ti * ti));
            int sy_t = clamp((int)(y_seam + (float)ti * 14.0), min_sy, max_sy);
            float3 c0 = DesktopTex.Load(int3(sx0, sy_t, 0)).rgb;
            float3 c1 = DesktopTex.Load(int3(sx1, sy_t, 0)).rgb;
            float3 c = 0.5 * (c0 + c1);
            fallback_acc += c * wt;
            fallback_w += wt;
            if (bg_is_light || max3(c) < 0.88) {
                acc += c * wt;
                wsum += wt;
            }
        }
        vid_rgb = (wsum > 0.01) ? (acc / wsum) : (fallback_acc / max(fallback_w, 0.001));
        float dist = bar_w - 1.0 - px;
        float max_reach = max(bar_w * 2.6, 200.0);
        float t = saturate(dist / max_reach);
        glow = pow(1.0 - t, 1.15);
    } else if (is_pre && !is_left) {
        // Unified 0-lag radial projection from video center C onto viewport top seam (y = 0)
        float cx = 0.5 * (video_bounds.x + video_bounds.y);
        float cy = bar_h + max(video_bounds.z, 0.0) + 0.5 * max(video_bounds.w, 120.0);
        float denom = max(cy - py, 1.0);
        float ray_scale = (cy - bar_h) / denom;
        float x_seam = cx + (px - cx) * ray_scale;
        float u = saturate(x_seam / max(dir_params.z, 1.0)) * 31.0;
        uint i0 = (uint)floor(u);
        uint i1 = min(i0 + 1, 31);
        vid_rgb = lerp(samples[i0].rgb, samples[i1].rgb, u - (float)i0);
        float dist = bar_h - 1.0 - py;
        float max_reach = max(bar_h * (1.8 + glow_params.x / 50.0) + glow_params.y * 2.0, bar_h * 1.9);
        float t = saturate(dist / max_reach);
        glow = pow(1.0 - t, 1.15) * bar_gain;
    } else if (is_pre && is_left) {
        // Unified 0-lag radial projection from video center C onto viewport left seam (x = 0)
        float cx = bar_w + 0.5 * (video_bounds.x + video_bounds.y);
        float cy = dir_params.w + max(video_bounds.z, 0.0) + 0.5 * max(video_bounds.w, 120.0);
        float denom = max(cx - px, 1.0);
        float ray_scale = (cx - bar_w) / denom;
        float y_seam = cy + (py - cy) * ray_scale;
        float vp_h = max(bar_h - dir_params.w, 120.0);
        float u = saturate((y_seam - dir_params.w) / vp_h) * 15.0;
        uint i0 = (uint)floor(u);
        uint i1 = min(i0 + 1, 15);
        vid_rgb = lerp(samples[i0].rgb, samples[i1].rgb, u - (float)i0);
        float dist = bar_w - 1.0 - px;
        float max_reach = max(bar_w * (2.2 + glow_params.x / 40.0) + glow_params.y * 2.0, bar_w * 2.0);
        float t = saturate(dist / max_reach);
        glow = pow(1.0 - t, 1.15) * bar_gain;
    } else if (!is_left) {
        float col_h;
        float v_top_clamped = max(video_bounds.z, 0.0);
        float v_h = max(video_bounds.w, 300.0);
        float cx = 0.5 * (video_bounds.x + max(video_bounds.y, video_bounds.x + 16.0));
        float cy = bar_h + v_top_clamped + 0.5 * v_h;
        float x_proj = cx + (px - cx) * ((cy - bar_h) / max(cy - py, 1.0));
        vid_rgb = sample_top_color(x_proj, col_h);
        float max_reach = max(v_h * (0.28 + glow_params.x / 100.0) + glow_params.y * 3.0, bar_h * 1.4);
        float dist_above = (bar_h - 1.0 - py) + v_top_clamped * 0.45;
        float t = saturate(dist_above / max_reach);
        float norm_t = saturate((t - fade_start) / max(1.0 - fade_start, 0.05));
        float v_falloff = clamp(pow(1.0 - norm_t, easing) * bar_gain * 0.95, 0.0, 1.5);
        glow = v_falloff * col_h;
    } else {
        float row_v;
        float cx = bar_w + 0.5 * (video_bounds.x + max(video_bounds.y, video_bounds.x + 16.0));
        float cy = dir_params.w + max(video_bounds.z, 0.0) + 0.5 * max(video_bounds.w, 120.0);
        float y_proj = cy + (py - cy) * ((cx - bar_w) / max(cx - px, 1.0));
        vid_rgb = sample_left_color(y_proj, row_v);
        float v_left_gap = max(video_bounds.x, 0.0);
        float max_reach = max(dir_params.z * (0.18 + glow_params.x / 100.0) + glow_params.y * 2.5, bar_w * 1.4);
        float dist_left = (bar_w - 1.0 - px) + v_left_gap;
        float t = saturate(dist_left / max_reach);
        float norm_t = saturate((t - fade_start) / max(1.0 - fade_start, 0.05));
        float h_falloff = clamp(pow(1.0 - norm_t, easing) * bar_gain * 0.95, 0.0, 1.5);
        glow = row_v * h_falloff;
    }

    // 2. SoftTint mode (no live desktop texture classification)
    if (is_soft_tint) {
        float3 base_c = bg_is_light ? float3(0.90, 0.90, 0.92) : float3(0.035, 0.035, 0.045);
        float a = clamp(clamp(0.35 + glow * 0.43, 0.0, 0.78) * master_opacity, 0.0, 0.82);
        float3 final_rgb = is_direct ? lerp(base_c, vid_rgb, glow) : saturate(base_c + vid_rgb * glow);
        return float4(final_rgb * a, a);
    }

    // 3. SmartOverride per-pixel live GPU desktop classification (0ms lag!)
    int sx = clamp((int)(rect_info.x + px), 0, (int)tex_info.x - 1);
    int sy = clamp((int)(rect_info.y + py), 0, (int)tex_info.y - 1);
    float3 dst = DesktopTex.Load(int3(sx, sy, 0)).rgb;

    float d_bg = max3(abs(dst - bg_color.rgb));
    float d_pill = (bg_color.w > 0.5) ? max3(abs(dst - pill_color.rgb)) : 10.0;
    float d_sh = (pill_color.w > 0.5) ? max3(abs(dst - shade_color.rgb)) : 10.0;

    bool is_pill = (!is_left) && (bg_color.w > 0.5) && (d_pill < d_bg) && (d_pill <= d_sh);
    float d = min(d_bg, min(d_pill, d_sh));

    float w_bg = saturate((44.0 / 255.0 - d) / (22.0 / 255.0));

    // Erase thin Chrome colored separator border between toolbar/bookmarks and webpage
    float div_px = shade_color.w;
    if (!is_left && div_px > 0.5 && py >= (bar_h - div_px)) {
        if (is_direct || min(d_bg, d_sh) < 0.55) {
            w_bg = 1.0;
            is_pill = false;
        }
    } else if (is_left && div_px > 0.5 && px >= (bar_w - div_px)) {
        w_bg = 1.0;
        is_pill = false;
    }

    float a = saturate(w_bg * mix_params.z * master_opacity);
    if (a < 0.002) {
        return float4(0.0, 0.0, 0.0, 0.0);
    }

    float3 base_c = bg_is_light ? float3(0.88, 0.88, 0.90) : float3(0.035, 0.035, 0.045);
    float3 final_rgb;
    if (is_direct) {
        final_rgb = lerp(base_c, vid_rgb, glow);
        if (is_pill) {
            final_rgb = bg_is_light
                ? (final_rgb * 0.92)
                : saturate(final_rgb * 0.80 + float3(0.035, 0.035, 0.045));
        }
    } else if (!bg_is_light) {
        final_rgb = saturate(base_c + vid_rgb * glow);
        if (is_pill) {
            final_rgb = saturate(final_rgb * 0.76 + float3(0.045, 0.045, 0.055));
        }
    } else {
        float mix_amt = clamp(glow * 0.65, 0.0, 0.75);
        final_rgb = lerp(base_c, vid_rgb, mix_amt);
        if (is_pill) {
            final_rgb *= 0.92;
        }
    }

    return float4(final_rgb * a, a);
}
"#;

#[repr(C)]
#[derive(Clone, Copy)]
struct OverlayCB {
    rect_info: [f32; 4],
    tex_info: [f32; 4],
    video_bounds: [f32; 4],
    glow_params: [f32; 4],
    mix_params: [f32; 4],
    dir_params: [f32; 4],
    bg_color: [f32; 4],
    pill_color: [f32; 4],
    shade_color: [f32; 4],
    samples: [[f32; 4]; 32],
}

pub fn compile_hlsl_shaders() -> Option<(Vec<u8>, Vec<u8>)> {
    let compile = load_d3d_compile()?;
    let vs = compile_shader(compile, VS_SRC, b"main\0", b"vs_4_0\0")?;
    let ps = compile_shader(compile, PS_SRC, b"main\0", b"ps_4_0\0")?;
    Some((vs, ps))
}

fn compile_shader(
    compile: FnD3DCompile,
    src: &str,
    entry: &[u8],
    target: &[u8],
) -> Option<Vec<u8>> {
    unsafe {
        let mut code_blob: ComPtr = null_mut();
        let mut err_blob: ComPtr = null_mut();
        let hr = compile(
            src.as_ptr().cast(),
            src.len(),
            null_mut(),
            null_mut(),
            null_mut(),
            entry.as_ptr(),
            target.as_ptr(),
            1 << 15, // D3DCOMPILE_OPTIMIZATION_LEVEL3
            0,
            &mut code_blob,
            &mut err_blob,
        );
        if !err_blob.is_null() {
            com_release(err_blob);
        }
        if hr < 0 || code_blob.is_null() {
            if !code_blob.is_null() {
                com_release(code_blob);
            }
            return None;
        }
        let bytes = blob_as_slice(code_blob).to_vec();
        com_release(code_blob);
        if bytes.is_empty() {
            None
        } else {
            Some(bytes)
        }
    }
}

struct GpuSurface {
    hwnd: HWND,
    target: ComPtr,
    visual: ComPtr,
    swapchain: ComPtr,
    rtv: ComPtr,
    width: i32,
    height: i32,
    visible: bool,
    capture_excluded: bool,
    last_rect: Option<ScreenRect>,
}

impl GpuSurface {
    fn create(dcomp_device: ComPtr) -> Option<Self> {
        unsafe {
            let hinstance = GetModuleHandleW(std::ptr::null());
            let class_name: Vec<u16> = "YoutubeAmbilightGpuOverlay"
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();

            let wc = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(gpu_overlay_wnd_proc),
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

            let ex_style = WS_EX_NOREDIRECTIONBITMAP
                | WS_EX_LAYERED
                | WS_EX_TRANSPARENT
                | WS_EX_NOACTIVATE
                | WS_EX_TOOLWINDOW;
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
            let target = dcomp_create_target_for_hwnd(dcomp_device, hwnd, 1)?;
            let visual = match dcomp_create_visual(dcomp_device) {
                Some(v) => v,
                None => {
                    com_release(target);
                    DestroyWindow(hwnd);
                    return None;
                }
            };
            dcomp_target_set_root(target, visual);
            dcomp_commit(dcomp_device);

            Some(Self {
                hwnd,
                target,
                visual,
                swapchain: null_mut(),
                rtv: null_mut(),
                width: 0,
                height: 0,
                visible: false,
                capture_excluded,
                last_rect: None,
            })
        }
    }

    fn ensure_size(
        &mut self,
        factory2: ComPtr,
        device: ComPtr,
        dcomp_device: ComPtr,
        width: i32,
        height: i32,
    ) -> bool {
        if width <= 0 || height <= 0 {
            return false;
        }
        if self.width == width && self.height == height && !self.rtv.is_null() {
            return true;
        }

        unsafe {
            if !self.rtv.is_null() {
                com_release(self.rtv);
                self.rtv = null_mut();
            }

            if self.swapchain.is_null() {
                let desc = DXGI_SWAP_CHAIN_DESC1 {
                    Width: width as u32,
                    Height: height as u32,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    Stereo: 0,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                    BufferCount: 2,
                    Scaling: DXGI_SCALING_STRETCH,
                    SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                    AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                    Flags: 0,
                };
                let sc = match factory2_create_swap_chain_for_composition(factory2, device, &desc) {
                    Some(s) => s,
                    None => return false,
                };
                self.swapchain = sc;
                dcomp_visual_set_content(self.visual, self.swapchain);
                dcomp_commit(dcomp_device);
            } else {
                let hr = swapchain_resize_buffers(
                    self.swapchain,
                    2,
                    width as u32,
                    height as u32,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    0,
                );
                if hr < 0 {
                    return false;
                }
            }

            let backbuf = match swapchain_get_buffer(self.swapchain, 0, &IID_ID3D11Texture2D) {
                Some(b) => b,
                None => return false,
            };
            let rtv = device_create_rtv(device, backbuf);
            com_release(backbuf);
            match rtv {
                Some(r) => {
                    self.rtv = r;
                    self.width = width;
                    self.height = height;
                    true
                }
                None => false,
            }
        }
    }

    fn show_or_move(&mut self, rect: ScreenRect) {
        let width = rect.width();
        let height = rect.height();
        if width <= 0 || height <= 0 {
            self.hide();
            return;
        }
        unsafe {
            if !self.visible {
                self.capture_excluded = exclude_window_from_capture(self.hwnd);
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
        }
    }

    fn hide(&mut self) {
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

impl Drop for GpuSurface {
    fn drop(&mut self) {
        unsafe {
            com_release(self.rtv);
            com_release(self.swapchain);
            com_release(self.visual);
            com_release(self.target);
            if !self.hwnd.is_null() {
                DestroyWindow(self.hwnd);
            }
        }
    }
}

pub struct GpuOverlayEngine {
    factory2: ComPtr,
    output1: ComPtr,
    device: ComPtr,
    context: ComPtr,
    dcomp_device: ComPtr,
    duplication: ComPtr,
    vs: ComPtr,
    ps: ComPtr,
    cb: ComPtr,
    desktop_tex: ComPtr,
    desktop_srv: ComPtr,
    desktop_w: i32,
    desktop_h: i32,
    monitor_origin_x: i32,
    monitor_origin_y: i32,
    has_desktop_frame: bool,
    staging_tex: ComPtr,
    staging_w: u32,
    staging_h: u32,
    top_surface: GpuSurface,
    left_surface: GpuSurface,
    top_theme: DetectedThemeColors,
    left_theme: DetectedThemeColors,
    last_top_cal: Instant,
    last_left_cal: Instant,
    last_top_cal_rect: Option<ScreenRect>,
    last_left_cal_rect: Option<ScreenRect>,
    last_top_cal_hwnd: usize,
    last_left_cal_hwnd: usize,
    last_dupl_retry: Instant,
    learned_flyout_width: Option<i32>,
    learned_rail_width: i32,
}

impl GpuOverlayEngine {
    pub fn try_new() -> Option<Self> {
        let dlls = load_gpu_dlls()?;
        let (vs_bytes, ps_bytes) = compile_hlsl_shaders()?;

        unsafe {
            let mut factory1: ComPtr = null_mut();
            if (dlls.create_dxgi_factory1)(&IID_IDXGIFactory1, &mut factory1) < 0
                || factory1.is_null()
            {
                return None;
            }
            let factory2 = match com_query_interface(factory1, &IID_IDXGIFactory2) {
                Some(f) => f,
                None => {
                    com_release(factory1);
                    return None;
                }
            };

            // Find the adapter + output attached to the primary desktop (origin 0,0 preferred)
            let mut chosen_adapter: ComPtr = null_mut();
            let mut chosen_output: ComPtr = null_mut();
            let mut chosen_desc: Option<DXGI_OUTPUT_DESC> = None;

            let mut a_idx = 0u32;
            while let Some(adapter) = factory1_enum_adapters1(factory1, a_idx) {
                let mut o_idx = 0u32;
                while let Some(output) = adapter_enum_outputs(adapter, o_idx) {
                    if let Some(desc) = output_get_desc(output) {
                        if desc.AttachedToDesktop != 0 {
                            let is_primary =
                                desc.DesktopCoordinates.left == 0 && desc.DesktopCoordinates.top == 0;
                            if chosen_output.is_null() || is_primary {
                                com_release(chosen_output);
                                com_release(chosen_adapter);
                                chosen_adapter = adapter;
                                chosen_output = output;
                                chosen_desc = Some(desc);
                                if is_primary {
                                    break;
                                }
                                o_idx += 1;
                                continue;
                            }
                        }
                    }
                    com_release(output);
                    o_idx += 1;
                }
                if chosen_adapter != adapter {
                    com_release(adapter);
                } else if let Some(d) = chosen_desc {
                    if d.DesktopCoordinates.left == 0 && d.DesktopCoordinates.top == 0 {
                        break;
                    }
                }
                a_idx += 1;
            }
            com_release(factory1);

            let out_desc = match chosen_desc {
                Some(d) if !chosen_adapter.is_null() && !chosen_output.is_null() => d,
                _ => {
                    com_release(chosen_output);
                    com_release(chosen_adapter);
                    com_release(factory2);
                    return None;
                }
            };

            let desktop_w = (out_desc.DesktopCoordinates.right - out_desc.DesktopCoordinates.left).max(1);
            let desktop_h = (out_desc.DesktopCoordinates.bottom - out_desc.DesktopCoordinates.top).max(1);

            let mut device: ComPtr = null_mut();
            let mut context: ComPtr = null_mut();
            let mut fl: u32 = 0;
            let hr = (dlls.d3d11_create_device)(
                chosen_adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                null_mut(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                std::ptr::null(),
                0,
                D3D11_SDK_VERSION,
                &mut device,
                &mut fl,
                &mut context,
            );
            com_release(chosen_adapter);
            if hr < 0 || device.is_null() || context.is_null() {
                com_release(chosen_output);
                com_release(factory2);
                return None;
            }

            let output1 = match com_query_interface(chosen_output, &IID_IDXGIOutput1) {
                Some(o1) => o1,
                None => {
                    com_release(chosen_output);
                    com_release(context);
                    com_release(device);
                    com_release(factory2);
                    return None;
                }
            };
            com_release(chosen_output);

            let dxgi_device = match com_query_interface(device, &IID_IDXGIDevice) {
                Some(d) => d,
                None => {
                    com_release(output1);
                    com_release(context);
                    com_release(device);
                    com_release(factory2);
                    return None;
                }
            };

            let mut dcomp_device: ComPtr = null_mut();
            let dcomp_hr =
                (dlls.dcomp_create_device)(dxgi_device, &IID_IDCompositionDevice, &mut dcomp_device);
            com_release(dxgi_device);
            if dcomp_hr < 0 || dcomp_device.is_null() {
                com_release(output1);
                com_release(context);
                com_release(device);
                com_release(factory2);
                return None;
            }

            let duplication = match output1_duplicate_output(output1, device) {
                Some(d) => d,
                None => {
                    com_release(dcomp_device);
                    com_release(output1);
                    com_release(context);
                    com_release(device);
                    com_release(factory2);
                    return None;
                }
            };

            let vs = match device_create_vertex_shader(device, &vs_bytes) {
                Some(s) => s,
                None => {
                    com_release(duplication);
                    com_release(dcomp_device);
                    com_release(output1);
                    com_release(context);
                    com_release(device);
                    com_release(factory2);
                    return None;
                }
            };
            let ps = match device_create_pixel_shader(device, &ps_bytes) {
                Some(s) => s,
                None => {
                    com_release(vs);
                    com_release(duplication);
                    com_release(dcomp_device);
                    com_release(output1);
                    com_release(context);
                    com_release(device);
                    com_release(factory2);
                    return None;
                }
            };

            let cb_desc = D3D11_BUFFER_DESC {
                ByteWidth: std::mem::size_of::<OverlayCB>() as u32,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER,
                CPUAccessFlags: 0,
                MiscFlags: 0,
                StructureByteStride: 0,
            };
            let cb = match device_create_buffer(device, &cb_desc) {
                Some(b) => b,
                None => {
                    com_release(ps);
                    com_release(vs);
                    com_release(duplication);
                    com_release(dcomp_device);
                    com_release(output1);
                    com_release(context);
                    com_release(device);
                    com_release(factory2);
                    return None;
                }
            };

            let tex_desc = D3D11_TEXTURE2D_DESC {
                Width: desktop_w as u32,
                Height: desktop_h as u32,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let desktop_tex = match device_create_texture2d(device, &tex_desc) {
                Some(t) => t,
                None => {
                    com_release(cb);
                    com_release(ps);
                    com_release(vs);
                    com_release(duplication);
                    com_release(dcomp_device);
                    com_release(output1);
                    com_release(context);
                    com_release(device);
                    com_release(factory2);
                    return None;
                }
            };
            let desktop_srv = match device_create_srv(device, desktop_tex) {
                Some(s) => s,
                None => {
                    com_release(desktop_tex);
                    com_release(cb);
                    com_release(ps);
                    com_release(vs);
                    com_release(duplication);
                    com_release(dcomp_device);
                    com_release(output1);
                    com_release(context);
                    com_release(device);
                    com_release(factory2);
                    return None;
                }
            };

            let top_surface = match GpuSurface::create(dcomp_device) {
                Some(s) => s,
                None => {
                    com_release(desktop_srv);
                    com_release(desktop_tex);
                    com_release(cb);
                    com_release(ps);
                    com_release(vs);
                    com_release(duplication);
                    com_release(dcomp_device);
                    com_release(output1);
                    com_release(context);
                    com_release(device);
                    com_release(factory2);
                    return None;
                }
            };
            let left_surface = match GpuSurface::create(dcomp_device) {
                Some(s) => s,
                None => {
                    drop(top_surface);
                    com_release(desktop_srv);
                    com_release(desktop_tex);
                    com_release(cb);
                    com_release(ps);
                    com_release(vs);
                    com_release(duplication);
                    com_release(dcomp_device);
                    com_release(output1);
                    com_release(context);
                    com_release(device);
                    com_release(factory2);
                    return None;
                }
            };

            Some(Self {
                factory2,
                output1,
                device,
                context,
                dcomp_device,
                duplication,
                vs,
                ps,
                cb,
                desktop_tex,
                desktop_srv,
                desktop_w,
                desktop_h,
                monitor_origin_x: out_desc.DesktopCoordinates.left,
                monitor_origin_y: out_desc.DesktopCoordinates.top,
                has_desktop_frame: false,
                staging_tex: null_mut(),
                staging_w: 0,
                staging_h: 0,
                top_surface,
                left_surface,
                top_theme: DetectedThemeColors::default(),
                left_theme: DetectedThemeColors::default(),
                last_top_cal: Instant::now() - Duration::from_secs(10),
                last_left_cal: Instant::now() - Duration::from_secs(10),
                last_top_cal_rect: None,
                last_left_cal_rect: None,
                last_top_cal_hwnd: 0,
                last_left_cal_hwnd: 0,
                last_dupl_retry: Instant::now() - Duration::from_secs(10),
                learned_flyout_width: None,
                learned_rail_width: 0,
            })
        }
    }

    pub fn top_hwnd(&self) -> HWND {
        self.top_surface.hwnd
    }

    pub fn left_hwnd(&self) -> HWND {
        self.left_surface.hwnd
    }

    pub fn is_top_capture_excluded(&self) -> bool {
        self.top_surface.capture_excluded
    }

    pub fn is_left_capture_excluded(&self) -> bool {
        self.left_surface.capture_excluded
    }

    pub fn hide_top(&mut self) {
        self.top_surface.hide();
    }

    pub fn hide_left(&mut self) {
        self.left_surface.hide();
    }

    pub fn hide_all(&mut self) {
        self.top_surface.hide();
        self.left_surface.hide();
    }

    /// Acquires the latest desktop frame directly on GPU (0 CPU copy, non-blocking).
    pub fn acquire_desktop_frame(&mut self) {
        unsafe {
            if self.duplication.is_null() {
                if self.last_dupl_retry.elapsed() < Duration::from_millis(500) {
                    return;
                }
                self.last_dupl_retry = Instant::now();
                if let Some(d) = output1_duplicate_output(self.output1, self.device) {
                    self.duplication = d;
                } else {
                    return;
                }
            }

            let mut info: DXGI_OUTDUPL_FRAME_INFO = std::mem::zeroed();
            let mut res: ComPtr = null_mut();
            let hr = dupl_acquire_next_frame(self.duplication, 0, &mut info, &mut res);
            if hr == DXGI_ERROR_WAIT_TIMEOUT {
                return;
            }
            if hr == DXGI_ERROR_ACCESS_LOST || hr < 0 {
                com_release(self.duplication);
                self.duplication = null_mut();
                self.last_dupl_retry = Instant::now();
                return;
            }

            if let Some(src_tex) = com_query_interface(res, &IID_ID3D11Texture2D) {
                let desc = tex2d_get_desc(src_tex);
                if desc.Width as i32 == self.desktop_w && desc.Height as i32 == self.desktop_h {
                    ctx_copy_resource(self.context, self.desktop_tex, src_tex);
                    self.has_desktop_frame = true;
                }
                com_release(src_tex);
            }
            com_release(res);
            dupl_release_frame(self.duplication);
        }
    }

    fn ensure_staging(&mut self, w: u32, h: u32) -> bool {
        if w == 0 || h == 0 {
            return false;
        }
        if !self.staging_tex.is_null() && self.staging_w >= w && self.staging_h >= h {
            return true;
        }
        unsafe {
            com_release(self.staging_tex);
            self.staging_tex = null_mut();
            let desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ,
                MiscFlags: 0,
            };
            if let Some(tex) = device_create_texture2d(self.device, &desc) {
                self.staging_tex = tex;
                self.staging_w = w;
                self.staging_h = h;
                true
            } else {
                false
            }
        }
    }

    /// Reads a small rectangular region from `desktop_tex` into a tightly packed BGRA Vec
    /// (used only every ~250ms for theme calibration and 1-row live flyout edge detection).
    fn read_desktop_region(&mut self, rect: ScreenRect, max_w: i32, max_h: i32) -> Option<(Vec<u8>, usize, usize)> {
        if !self.has_desktop_frame {
            return None;
        }
        let sx = (rect.left - self.monitor_origin_x).clamp(0, self.desktop_w - 1);
        let sy = (rect.top - self.monitor_origin_y).clamp(0, self.desktop_h - 1);
        let sw = rect.width().min(self.desktop_w - sx).min(max_w);
        let sh = rect.height().min(self.desktop_h - sy).min(max_h);
        if sw <= 0 || sh <= 0 {
            return None;
        }
        if !self.ensure_staging(sw as u32, sh as u32) {
            return None;
        }
        unsafe {
            let src_box = D3D11_BOX {
                left: sx as u32,
                top: sy as u32,
                front: 0,
                right: (sx + sw) as u32,
                bottom: (sy + sh) as u32,
                back: 1,
            };
            ctx_copy_subresource_region(self.context, self.staging_tex, 0, 0, self.desktop_tex, &src_box);
            let mapped = ctx_map(self.context, self.staging_tex, 0, D3D11_MAP_READ, 0)?;
            let mut out = vec![0u8; (sw as usize) * (sh as usize) * 4];
            let pitch = mapped.RowPitch as usize;
            let row_bytes = (sw as usize) * 4;
            let base = mapped.pData as *const u8;
            for row in 0..(sh as usize) {
                let src_row = std::slice::from_raw_parts(base.add(row * pitch), row_bytes);
                out[row * row_bytes..(row + 1) * row_bytes].copy_from_slice(src_row);
            }
            ctx_unmap(self.context, self.staging_tex, 0);
            Some((out, sw as usize, sh as usize))
        }
    }

    pub fn calibrate_top_theme_if_needed(&mut self, rect: ScreenRect, chrome_hwnd: HWND) {
        if !self.has_desktop_frame {
            return;
        }
        let hwnd_val = chrome_hwnd as usize;
        let need = self.last_top_cal_hwnd != hwnd_val
            || self.last_top_cal_rect != Some(rect)
            || self.last_top_cal.elapsed() >= Duration::from_millis(280);
        if !need {
            return;
        }
        // Sample the right half of top_bar so an expanded left flyout never biases the toolbar histogram!
        let sample_left = rect.left + (rect.width() * 35) / 100;
        let sample_rect = ScreenRect {
            left: sample_left.min(rect.right - 32).max(rect.left),
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        };
        if let Some((buf, w, h)) = self.read_desktop_region(sample_rect, 1600, 360) {
            self.top_theme = detect_theme_colors_from_bgra(&buf, w, h);
            self.last_top_cal = Instant::now();
            self.last_top_cal_rect = Some(rect);
            self.last_top_cal_hwnd = hwnd_val;
        }
    }

    pub fn calibrate_left_theme_if_needed(&mut self, rect: ScreenRect, chrome_hwnd: HWND) {
        if !self.has_desktop_frame {
            return;
        }
        let hwnd_val = chrome_hwnd as usize;
        let need = self.last_left_cal_hwnd != hwnd_val
            || self.last_left_cal_rect != Some(rect)
            || self.last_left_cal.elapsed() >= Duration::from_millis(280);
        if !need {
            return;
        }
        if let Some((buf, w, h)) = self.read_desktop_region(rect, 320, 600) {
            self.left_theme = detect_theme_colors_from_bgra(&buf, w, h);
            self.last_left_cal = Instant::now();
            self.last_left_cal_rect = Some(rect);
            self.last_left_cal_hwnd = hwnd_val;
        }
    }

    /// Scans a single 1px horizontal line across `top_bar` starting at `left_bar.right`
    /// to find the EXACT live pixel right edge of Chrome's auto-expanded dark-purple flyout.
    pub fn detect_live_flyout_right(&mut self, top_bar: ScreenRect, left_bar: ScreenRect) -> Option<i32> {
        let rail_w = left_bar.width();
        if self.learned_rail_width != rail_w {
            self.learned_rail_width = rail_w;
            self.learned_flyout_width = None;
        }
        if !self.has_desktop_frame {
            return None;
        }
        // Scan at top_bar.top + 6 (pure solid top margin, zero URL pill / text noise)
        let scan_y = (top_bar.top + 6).min(top_bar.bottom - 1);
        let scan_rect = ScreenRect {
            left: left_bar.right,
            top: scan_y,
            right: (left_bar.right + 700).min(top_bar.right),
            bottom: scan_y + 1,
        };
        let (buf, w, _) = self.read_desktop_region(scan_rect, 700, 1)?;
        let lb = self.left_theme.bg;
        let tb = self.top_theme.bg;

        // Walk rightward while pixels remain closer to left_bar theme than top_bar theme
        let mut furthest_flyout = 0usize;
        let mut consecutive_top = 0usize;
        for x in 0..w {
            let p = x * 4;
            let b = buf[p] as i32;
            let g = buf[p + 1] as i32;
            let r = buf[p + 2] as i32;
            let d_left = (r - lb[0] as i32)
                .abs()
                .max((g - lb[1] as i32).abs())
                .max((b - lb[2] as i32).abs());
            let d_top = (r - tb[0] as i32)
                .abs()
                .max((g - tb[1] as i32).abs())
                .max((b - tb[2] as i32).abs());

            if d_left < 38 && d_left + 12 < d_top {
                furthest_flyout = x + 1;
                consecutive_top = 0;
            } else if d_top < 32 {
                consecutive_top += 1;
                if consecutive_top >= 12 {
                    break;
                }
            }
        }

        if furthest_flyout >= 80 {
            let w_i32 = furthest_flyout as i32;
            self.learned_flyout_width = Some(self.learned_flyout_width.unwrap_or(0).max(w_i32));
        }

        if furthest_flyout >= 24 {
            Some(left_bar.right + furthest_flyout as i32)
        } else {
            None
        }
    }

    pub fn learned_flyout_right(&self, left_bar: ScreenRect) -> Option<i32> {
        if self.learned_rail_width == left_bar.width() {
            self.learned_flyout_width.map(|w| left_bar.right + w)
        } else {
            None
        }
    }

    /// Fallback sampler for CORS/DRM-restricted `<video>` elements (e.g. Twitch pre-roll ads or
    /// cross-origin players): samples the live video's top 25% and left 22% directly from `DesktopTex`.
    pub fn fill_samples_from_desktop(
        &mut self,
        top_bar: ScreenRect,
        viewport_width: i32,
        frame: &mut FramePacket,
    ) {
        if !self.has_desktop_frame {
            return;
        }
        let vw = viewport_width.max(1) as f32;
        let v_left = top_bar.left + (frame.video_left_ratio.clamp(0.0, 1.0) * vw) as i32;
        let v_right = top_bar.left + (frame.video_right_ratio.clamp(0.0, 1.0) * vw) as i32;
        let v_w = (v_right - v_left).max(16);
        let v_top = top_bar.bottom + frame.video_top_px.max(0.0) as i32;
        let v_h = (frame.video_height_px.max(64.0)) as i32;

        // Top 25% strip -> 32 horizontal samples
        let top_h = (v_h / 4).clamp(8, 220);
        let top_rect = ScreenRect {
            left: v_left,
            top: v_top,
            right: v_left + v_w,
            bottom: v_top + top_h,
        };
        if let Some((buf, w, h)) = self.read_desktop_region(top_rect, 1920, 220) {
            if w > 0 && h > 0 {
                let row_step = (h / 8).max(1);
                for i in 0..SAMPLE_COUNT {
                    let x0 = (i * w) / SAMPLE_COUNT;
                    let x1 = (((i + 1) * w) / SAMPLE_COUNT).max(x0 + 1).min(w);
                    let x_step = ((x1 - x0) / 4).max(1);
                    let (mut sr, mut sg, mut sb, mut cnt) = (0u64, 0u64, 0u64, 0u64);
                    let mut y = 0;
                    while y < h {
                        let row = y * w * 4;
                        let mut x = x0;
                        while x < x1 {
                            let p = row + x * 4;
                            sb += buf[p] as u64;
                            sg += buf[p + 1] as u64;
                            sr += buf[p + 2] as u64;
                            cnt += 1;
                            x += x_step;
                        }
                        y += row_step;
                    }
                    if cnt > 0 {
                        frame.samples[i] = [
                            (sr / cnt) as u8,
                            (sg / cnt) as u8,
                            (sb / cnt) as u8,
                        ];
                    }
                }
            }
        }

        // Left 22% strip -> 16 vertical samples
        let left_w = ((v_w * 22) / 100).clamp(8, 260);
        let left_rect = ScreenRect {
            left: v_left,
            top: v_top,
            right: v_left + left_w,
            bottom: v_top + v_h,
        };
        if let Some((buf, w, h)) = self.read_desktop_region(left_rect, 260, 1200) {
            if w > 0 && h > 0 {
                let col_step = (w / 6).max(1);
                for i in 0..LEFT_SAMPLE_COUNT {
                    let y0 = (i * h) / LEFT_SAMPLE_COUNT;
                    let y1 = (((i + 1) * h) / LEFT_SAMPLE_COUNT).max(y0 + 1).min(h);
                    let y_step = ((y1 - y0) / 4).max(1);
                    let (mut sr, mut sg, mut sb, mut cnt) = (0u64, 0u64, 0u64, 0u64);
                    let mut y = y0;
                    while y < y1 {
                        let row = y * w * 4;
                        let mut x = 0;
                        while x < w {
                            let p = row + x * 4;
                            sb += buf[p] as u64;
                            sg += buf[p + 1] as u64;
                            sr += buf[p + 2] as u64;
                            cnt += 1;
                            x += col_step;
                        }
                        y += y_step;
                    }
                    if cnt > 0 {
                        frame.left_samples[i] = [
                            (sr / cnt) as u8,
                            (sg / cnt) as u8,
                            (sb / cnt) as u8,
                        ];
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_top(
        &mut self,
        rect: ScreenRect,
        viewport_width: i32,
        samples: &[[f32; 3]; SAMPLE_COUNT],
        frame: &FramePacket,
        config: &SyncedConfig,
        master_opacity: f32,
        blend: EffectiveBlendMode,
    ) {
        if !self.top_surface.ensure_size(
            self.factory2,
            self.device,
            self.dcomp_device,
            rect.width(),
            rect.height(),
        ) {
            return;
        }

        let effective_blend = if self.has_desktop_frame {
            blend
        } else {
            EffectiveBlendMode::SoftTint
        };
        let theme = self.top_theme;
        let override_alpha = if theme.is_light { 0.78 } else { 0.97 };
        let easing = (16.0 / (config.spread_fade_curve.max(1.0) * 0.64)).clamp(0.25, 25.0);
        let v_left = frame.video_left_ratio * viewport_width.max(1) as f32;
        let v_right = (frame.video_right_ratio * viewport_width.max(1) as f32).max(v_left + 16.0);
        let v_top = if config.fixed_position {
            0.0
        } else {
            frame.video_top_px
        };

        let mut cb_samples = [[0.0f32; 4]; 32];
        for i in 0..SAMPLE_COUNT {
            cb_samples[i] = [samples[i][0], samples[i][1], samples[i][2], 0.0];
        }

        let cb_data = OverlayCB {
            rect_info: [
                (rect.left - self.monitor_origin_x) as f32,
                (rect.top - self.monitor_origin_y) as f32,
                rect.width() as f32,
                rect.height() as f32,
            ],
            tex_info: [
                self.desktop_w as f32,
                self.desktop_h as f32,
                if frame.pre_processed { 2.0 } else { 0.0 }, // top bar (2.0 = unified radial seam)
                if effective_blend == EffectiveBlendMode::SoftTint {
                    1.0
                } else {
                    0.0
                },
            ],
            video_bounds: [v_left, v_right, v_top, frame.video_height_px.max(120.0)],
            glow_params: [config.spread, config.blur2, config.spread_fade_start, easing],
            mix_params: [
                master_opacity,
                (config.bar_opacity / 100.0).clamp(0.0, 2.0),
                override_alpha,
                if theme.is_light { 1.0 } else { 0.0 },
            ],
            dir_params: [
                if config.direction_left { 1.0 } else { 0.0 },
                if config.direction_right { 1.0 } else { 0.0 },
                viewport_width.max(1) as f32,
                rect.height() as f32,
            ],
            bg_color: [
                theme.bg[0] as f32 / 255.0,
                theme.bg[1] as f32 / 255.0,
                theme.bg[2] as f32 / 255.0,
                if theme.has_pill { 1.0 } else { 0.0 },
            ],
            pill_color: [
                theme.pill[0] as f32 / 255.0,
                theme.pill[1] as f32 / 255.0,
                theme.pill[2] as f32 / 255.0,
                if theme.has_shade { 1.0 } else { 0.0 },
            ],
            shade_color: [
                theme.shade[0] as f32 / 255.0,
                theme.shade[1] as f32 / 255.0,
                theme.shade[2] as f32 / 255.0,
                5.0, // bottom 5px divider override
            ],
            samples: cb_samples,
        };

        self.draw_and_present_top(&cb_data, rect);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_left(
        &mut self,
        rect: ScreenRect,
        top_bar_height: i32,
        viewport_width: i32,
        left_samples: &[[f32; 3]; LEFT_SAMPLE_COUNT],
        frame: &FramePacket,
        config: &SyncedConfig,
        master_opacity: f32,
        blend: EffectiveBlendMode,
    ) {
        if !self.left_surface.ensure_size(
            self.factory2,
            self.device,
            self.dcomp_device,
            rect.width(),
            rect.height(),
        ) {
            return;
        }

        let effective_blend = if self.has_desktop_frame {
            blend
        } else {
            EffectiveBlendMode::SoftTint
        };
        let theme = self.left_theme;
        let override_alpha = if theme.is_light { 0.78 } else { 0.97 };
        let easing = (16.0 / (config.spread_fade_curve.max(1.0) * 0.64)).clamp(0.25, 25.0);
        let v_left = frame.video_left_ratio * viewport_width.max(1) as f32;
        let v_right = (frame.video_right_ratio * viewport_width.max(1) as f32).max(v_left + 16.0);
        let v_top = if config.fixed_position {
            0.0
        } else {
            frame.video_top_px
        };

        let mut cb_samples = [[0.0f32; 4]; 32];
        for i in 0..LEFT_SAMPLE_COUNT {
            cb_samples[i] = [left_samples[i][0], left_samples[i][1], left_samples[i][2], 0.0];
        }

        let cb_data = OverlayCB {
            rect_info: [
                (rect.left - self.monitor_origin_x) as f32,
                (rect.top - self.monitor_origin_y) as f32,
                rect.width() as f32,
                rect.height() as f32,
            ],
            tex_info: [
                self.desktop_w as f32,
                self.desktop_h as f32,
                if frame.pre_processed { 3.0 } else { 1.0 }, // left bar (3.0 = unified radial seam)
                if effective_blend == EffectiveBlendMode::SoftTint {
                    1.0
                } else {
                    0.0
                },
            ],
            video_bounds: [v_left, v_right, v_top, frame.video_height_px.max(120.0)],
            glow_params: [config.spread, config.blur2, config.spread_fade_start, easing],
            mix_params: [
                master_opacity,
                (config.bar_opacity / 100.0).clamp(0.0, 2.0),
                override_alpha,
                if theme.is_light { 1.0 } else { 0.0 },
            ],
            dir_params: [
                if config.direction_left { 1.0 } else { 0.0 },
                if config.direction_right { 1.0 } else { 0.0 },
                viewport_width.max(1) as f32,
                top_bar_height.max(0) as f32,
            ],
            bg_color: [
                theme.bg[0] as f32 / 255.0,
                theme.bg[1] as f32 / 255.0,
                theme.bg[2] as f32 / 255.0,
                if theme.has_pill { 1.0 } else { 0.0 },
            ],
            pill_color: [
                theme.pill[0] as f32 / 255.0,
                theme.pill[1] as f32 / 255.0,
                theme.pill[2] as f32 / 255.0,
                if theme.has_shade { 1.0 } else { 0.0 },
            ],
            shade_color: [
                theme.shade[0] as f32 / 255.0,
                theme.shade[1] as f32 / 255.0,
                theme.shade[2] as f32 / 255.0,
                3.0, // right 3px divider override
            ],
            samples: cb_samples,
        };

        self.draw_and_present_left(&cb_data, rect);
    }

    /// Zero-Extension Direct GPU Top Bar render: samples live ambient light directly from `DesktopTex`.
    pub fn render_top_direct(
        &mut self,
        rect: ScreenRect,
        viewport: ScreenRect,
        viewport_width: i32,
        master_opacity: f32,
        blend: EffectiveBlendMode,
    ) {
        if !self.has_desktop_frame {
            return;
        }
        if !self.top_surface.ensure_size(
            self.factory2,
            self.device,
            self.dcomp_device,
            rect.width(),
            rect.height(),
        ) {
            return;
        }

        let theme = self.top_theme;
        let override_alpha = if theme.is_light { 0.78 } else { 0.97 };
        let cb_data = OverlayCB {
            rect_info: [
                (rect.left - self.monitor_origin_x) as f32,
                (rect.top - self.monitor_origin_y) as f32,
                rect.width() as f32,
                rect.height() as f32,
            ],
            tex_info: [
                self.desktop_w as f32,
                self.desktop_h as f32,
                4.0, // Direct GPU Top Bar seam sampling
                if blend == EffectiveBlendMode::SoftTint { 1.0 } else { 0.0 },
            ],
            video_bounds: [
                (viewport.left - self.monitor_origin_x) as f32,
                (viewport.right - self.monitor_origin_x) as f32,
                (viewport.top - self.monitor_origin_y) as f32,
                (viewport.bottom - self.monitor_origin_y) as f32,
            ],
            glow_params: [17.0, 30.0, 15.0, 1.0],
            mix_params: [
                master_opacity,
                1.0,
                override_alpha,
                if theme.is_light { 1.0 } else { 0.0 },
            ],
            dir_params: [
                1.0,
                1.0,
                viewport_width.max(1) as f32,
                rect.height() as f32,
            ],
            bg_color: [
                theme.bg[0] as f32 / 255.0,
                theme.bg[1] as f32 / 255.0,
                theme.bg[2] as f32 / 255.0,
                if theme.has_pill { 1.0 } else { 0.0 },
            ],
            pill_color: [
                theme.pill[0] as f32 / 255.0,
                theme.pill[1] as f32 / 255.0,
                theme.pill[2] as f32 / 255.0,
                if theme.has_shade { 1.0 } else { 0.0 },
            ],
            shade_color: [
                theme.shade[0] as f32 / 255.0,
                theme.shade[1] as f32 / 255.0,
                theme.shade[2] as f32 / 255.0,
                5.0,
            ],
            samples: [[0.0; 4]; 32],
        };

        self.draw_and_present_top(&cb_data, rect);
    }

    /// Zero-Extension Direct GPU Left Vertical Tab Bar render: samples live ambient directly from `DesktopTex`.
    pub fn render_left_direct(
        &mut self,
        rect: ScreenRect,
        viewport: ScreenRect,
        top_bar_height: i32,
        viewport_width: i32,
        master_opacity: f32,
        blend: EffectiveBlendMode,
    ) {
        if !self.has_desktop_frame {
            return;
        }
        if !self.left_surface.ensure_size(
            self.factory2,
            self.device,
            self.dcomp_device,
            rect.width(),
            rect.height(),
        ) {
            return;
        }

        let theme = self.left_theme;
        let override_alpha = if theme.is_light { 0.78 } else { 0.97 };
        let cb_data = OverlayCB {
            rect_info: [
                (rect.left - self.monitor_origin_x) as f32,
                (rect.top - self.monitor_origin_y) as f32,
                rect.width() as f32,
                rect.height() as f32,
            ],
            tex_info: [
                self.desktop_w as f32,
                self.desktop_h as f32,
                5.0, // Direct GPU Left Bar seam sampling
                if blend == EffectiveBlendMode::SoftTint { 1.0 } else { 0.0 },
            ],
            video_bounds: [
                (viewport.left - self.monitor_origin_x) as f32,
                (viewport.right - self.monitor_origin_x) as f32,
                (viewport.top - self.monitor_origin_y) as f32,
                (viewport.bottom - self.monitor_origin_y) as f32,
            ],
            glow_params: [17.0, 30.0, 15.0, 1.0],
            mix_params: [
                master_opacity,
                1.0,
                override_alpha,
                if theme.is_light { 1.0 } else { 0.0 },
            ],
            dir_params: [
                1.0,
                1.0,
                viewport_width.max(1) as f32,
                top_bar_height.max(0) as f32,
            ],
            bg_color: [
                theme.bg[0] as f32 / 255.0,
                theme.bg[1] as f32 / 255.0,
                theme.bg[2] as f32 / 255.0,
                if theme.has_pill { 1.0 } else { 0.0 },
            ],
            pill_color: [
                theme.pill[0] as f32 / 255.0,
                theme.pill[1] as f32 / 255.0,
                theme.pill[2] as f32 / 255.0,
                if theme.has_shade { 1.0 } else { 0.0 },
            ],
            shade_color: [
                theme.shade[0] as f32 / 255.0,
                theme.shade[1] as f32 / 255.0,
                theme.shade[2] as f32 / 255.0,
                3.0,
            ],
            samples: [[0.0; 4]; 32],
        };

        self.draw_and_present_left(&cb_data, rect);
    }

    fn draw_and_present_top(&mut self, cb_data: &OverlayCB, rect: ScreenRect) {
        self.top_surface.show_or_move(rect);
        let rtv = self.top_surface.rtv;
        let sc = self.top_surface.swapchain;
        let w = self.top_surface.width as f32;
        let h = self.top_surface.height as f32;
        self.execute_quad_pass(rtv, sc, w, h, cb_data);
    }

    fn draw_and_present_left(&mut self, cb_data: &OverlayCB, rect: ScreenRect) {
        self.left_surface.show_or_move(rect);
        let rtv = self.left_surface.rtv;
        let sc = self.left_surface.swapchain;
        let w = self.left_surface.width as f32;
        let h = self.left_surface.height as f32;
        self.execute_quad_pass(rtv, sc, w, h, cb_data);
    }

    fn execute_quad_pass(
        &self,
        rtv: ComPtr,
        swapchain: ComPtr,
        width: f32,
        height: f32,
        cb_data: &OverlayCB,
    ) {
        unsafe {
            ctx_update_subresource(self.context, self.cb, (cb_data as *const OverlayCB).cast());
            let vp = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: width,
                Height: height,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            ctx_om_set_render_targets(self.context, &[rtv]);
            ctx_clear_rtv(self.context, rtv, &[0.0, 0.0, 0.0, 0.0]);
            ctx_rs_set_viewports(self.context, &vp);
            ctx_ia_set_primitive_topology(self.context, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx_vs_set_shader(self.context, self.vs);
            ctx_ps_set_shader(self.context, self.ps);
            ctx_ps_set_constant_buffers(self.context, 0, &[self.cb]);
            ctx_ps_set_shader_resources(self.context, 0, &[self.desktop_srv]);
            ctx_draw(self.context, 3, 0);
            ctx_ps_set_shader_resources(self.context, 0, &[null_mut()]);
            swapchain_present(swapchain, 0, 0);
        }
    }
}

impl Drop for GpuOverlayEngine {
    fn drop(&mut self) {
        unsafe {
            com_release(self.staging_tex);
            com_release(self.desktop_srv);
            com_release(self.desktop_tex);
            com_release(self.cb);
            com_release(self.ps);
            com_release(self.vs);
            com_release(self.duplication);
            com_release(self.dcomp_device);
            com_release(self.context);
            com_release(self.device);
            com_release(self.output1);
            com_release(self.factory2);
        }
    }
}

unsafe extern "system" fn gpu_overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCHITTEST {
        return HTTRANSPARENT;
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_cb_is_16_byte_aligned() {
        assert_eq!(std::mem::size_of::<OverlayCB>() % 16, 0);
        assert_eq!(std::mem::size_of::<OverlayCB>(), (9 + 32) * 16);
    }

    #[test]
    fn hlsl_shaders_compile_cleanly() {
        let (vs, ps) = compile_hlsl_shaders().expect("HLSL shaders must compile via d3dcompiler_47");
        assert!(vs.len() > 32);
        assert!(ps.len() > 64);
    }

    #[test]
    fn gpu_engine_initializes_on_this_machine() {
        let engine = GpuOverlayEngine::try_new();
        assert!(engine.is_some(), "GpuOverlayEngine should initialize on D3D11 hardware");
    }
}
