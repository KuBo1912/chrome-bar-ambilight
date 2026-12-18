use std::ptr::null_mut;
use std::time::{Duration, Instant};

use crate::protocol::{BlendModePref, FramePacket, SyncedConfig, LEFT_SAMPLE_COUNT, SAMPLE_COUNT};
use crate::win32::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetCursorPos, GetDC,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC,
    HGDIOBJ, POINT, SRCCOPY,
};
use crate::window_tracker::ScreenRect;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectiveBlendMode {
    SmartOverride,
    SoftTint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayBlendOverride {
    FollowExtension,
    ForceSmartOverride,
    ForceSoftTint,
}

struct DibSurface {
    hdc: HDC,
    hbmp: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut u8,
    width: i32,
    height: i32,
}

impl DibSurface {
    fn new() -> Self {
        Self {
            hdc: null_mut(),
            hbmp: null_mut(),
            old_obj: null_mut(),
            bits: null_mut(),
            width: 0,
            height: 0,
        }
    }

    fn ensure_size(&mut self, width: i32, height: i32) -> bool {
        if width <= 0 || height <= 0 {
            return false;
        }
        if self.width == width && self.height == height && !self.bits.is_null() {
            return true;
        }
        self.release();

        unsafe {
            let hdc = CreateCompatibleDC(null_mut());
            if hdc.is_null() {
                return false;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height, // top-down BGRA
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                },
                bmiColors: [std::mem::zeroed(); 1],
            };
            let mut bits_ptr: *mut core::ffi::c_void = null_mut();
            let hbmp = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, null_mut(), 0);
            if hbmp.is_null() || bits_ptr.is_null() {
                DeleteDC(hdc);
                return false;
            }
            let old_obj = SelectObject(hdc, hbmp);
            self.hdc = hdc;
            self.hbmp = hbmp;
            self.old_obj = old_obj;
            self.bits = bits_ptr.cast::<u8>();
            self.width = width;
            self.height = height;
            true
        }
    }

    fn as_slice(&self) -> &[u8] {
        if self.bits.is_null() || self.width <= 0 || self.height <= 0 {
            return &[];
        }
        let len = (self.width as usize) * (self.height as usize) * 4;
        unsafe { std::slice::from_raw_parts(self.bits, len) }
    }

    fn as_mut_slice(&mut self) -> &mut [u8] {
        if self.bits.is_null() || self.width <= 0 || self.height <= 0 {
            return &mut [];
        }
        let len = (self.width as usize) * (self.height as usize) * 4;
        unsafe { std::slice::from_raw_parts_mut(self.bits, len) }
    }

    fn release(&mut self) {
        unsafe {
            if !self.hdc.is_null() {
                if !self.old_obj.is_null() {
                    SelectObject(self.hdc, self.old_obj);
                    self.old_obj = null_mut();
                }
                if !self.hbmp.is_null() {
                    DeleteObject(self.hbmp);
                    self.hbmp = null_mut();
                }
                DeleteDC(self.hdc);
                self.hdc = null_mut();
            }
        }
        self.bits = null_mut();
        self.width = 0;
        self.height = 0;
    }
}

impl Drop for DibSurface {
    fn drop(&mut self) {
        self.release();
    }
}

pub struct GlowRenderer {
    out_surface: DibSurface,
    cap_surface: DibSurface,
    ui_mask: Vec<u8>,
    bg_is_light: bool,
    last_capture: Instant,
    last_capture_rect: Option<ScreenRect>,
    smoothed_rgb: [[f32; 3]; SAMPLE_COUNT],
    smoothed_left_rgb: [[f32; 3]; LEFT_SAMPLE_COUNT],
    master_opacity: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetectedThemeColors {
    pub bg: [u8; 3],
    pub pill: [u8; 3],
    pub has_pill: bool,
    pub shade: [u8; 3],
    pub has_shade: bool,
    pub is_light: bool,
}

impl Default for DetectedThemeColors {
    fn default() -> Self {
        Self {
            bg: [32, 33, 36],
            pill: [32, 33, 36],
            has_pill: false,
            shade: [32, 33, 36],
            has_shade: false,
            is_light: false,
        }
    }
}

impl GlowRenderer {
    pub fn new() -> Self {
        Self {
            out_surface: DibSurface::new(),
            cap_surface: DibSurface::new(),
            ui_mask: Vec::new(),
            bg_is_light: false,
            last_capture: Instant::now() - Duration::from_secs(10),
            last_capture_rect: None,
            smoothed_rgb: [[0.0; 3]; SAMPLE_COUNT],
            smoothed_left_rgb: [[0.0; 3]; LEFT_SAMPLE_COUNT],
            master_opacity: 0.0,
        }
    }

    pub fn opacity(&self) -> f32 {
        self.master_opacity
    }

    pub fn force_hide(&mut self) {
        self.master_opacity = 0.0;
    }

    pub fn hdc(&self) -> HDC {
        self.out_surface.hdc
    }

    pub fn ensure_size(&mut self, width: i32, height: i32) -> bool {
        self.out_surface.ensure_size(width, height)
    }

    /// Captures Chrome's underlying top-bar or left-bar pixels (our overlay is excluded via WDA_EXCLUDEFROMCAPTURE)
    /// and updates the per-pixel background mask so text, bookmarks, and icons stay 100% razor-sharp.
    pub fn refresh_ui_mask_if_needed(
        &mut self,
        rect: ScreenRect,
        force: bool,
        override_bottom_rows: usize,
        override_right_cols: usize,
    ) {
        let w = rect.width();
        let h = rect.height();
        if w <= 0 || h <= 0 {
            return;
        }

        let now = Instant::now();
        let rect_changed = self.last_capture_rect != Some(rect);
        let size_changed = self.ui_mask.len() != (w as usize) * (h as usize);

        let mut pt = POINT { x: 0, y: 0 };
        unsafe { GetCursorPos(&mut pt) };
        let cursor_in_bar = pt.y >= rect.top
            && pt.y <= rect.bottom + 8
            && pt.x >= rect.left
            && pt.x <= rect.right;
        let min_interval = if cursor_in_bar {
            Duration::from_millis(55)
        } else {
            Duration::from_millis(120)
        };

        if !force && !rect_changed && !size_changed && now.duration_since(self.last_capture) < min_interval {
            return;
        }

        if !self.cap_surface.ensure_size(w, h) {
            return;
        }

        let captured = unsafe {
            let screen_dc = GetDC(null_mut());
            if screen_dc.is_null() {
                false
            } else {
                let ok = BitBlt(
                    self.cap_surface.hdc,
                    0,
                    0,
                    w,
                    h,
                    screen_dc,
                    rect.left,
                    rect.top,
                    SRCCOPY,
                ) != 0;
                ReleaseDC(null_mut(), screen_dc);
                ok
            }
        };

        if !captured {
            return;
        }

        let expected = (w as usize) * (h as usize);
        if self.ui_mask.len() != expected {
            self.ui_mask.resize(expected, 127);
        }

        self.bg_is_light = build_ui_mask_from_bgra(
            self.cap_surface.as_slice(),
            w as usize,
            h as usize,
            &mut self.ui_mask,
            override_bottom_rows,
            override_right_cols,
        );
        self.last_capture = now;
        self.last_capture_rect = Some(rect);
    }

    pub fn step_smoothing(
        &mut self,
        frame: &FramePacket,
        config: &SyncedConfig,
        should_show: bool,
        fast_fade_out: bool,
        dt_sec: f32,
    ) {
        let dt = dt_sec.clamp(0.001, 0.25);

        let target_opacity = if should_show
            && config.enabled
            && (config.direction_top || config.direction_left)
            && (config.spread > 0.0 || config.blur2 > 0.0)
            && config.bar_opacity > 0.0
        {
            1.0
        } else {
            0.0
        };

        let opacity_tau = if target_opacity > self.master_opacity {
            0.14
        } else if fast_fade_out {
            0.042 // ~100ms silky smooth fade-out on tab-bar hover
        } else {
            0.18
        };
        let opacity_alpha = 1.0 - (-dt / opacity_tau).exp();
        self.master_opacity += (target_opacity - self.master_opacity) * opacity_alpha;
        if self.master_opacity < 0.002 && target_opacity == 0.0 {
            self.master_opacity = 0.0;
        }

        if frame.pre_processed {
            for (cur, raw) in self.smoothed_rgb.iter_mut().zip(frame.samples.iter()) {
                cur[0] = raw[0] as f32 / 255.0;
                cur[1] = raw[1] as f32 / 255.0;
                cur[2] = raw[2] as f32 / 255.0;
            }
            for (cur, raw) in self
                .smoothed_left_rgb
                .iter_mut()
                .zip(frame.left_samples.iter())
            {
                cur[0] = raw[0] as f32 / 255.0;
                cur[1] = raw[1] as f32 / 255.0;
                cur[2] = raw[2] as f32 / 255.0;
            }
            return;
        }

        let base_tau = if config.frame_fading > 0.01 {
            (config.frame_fading * 0.22).max(0.11)
        } else {
            0.11
        };
        let color_alpha = 1.0 - (-dt / base_tau).exp();

        let flicker = config.flicker_reduction.clamp(0.0, 100.0);
        let max_luma_step = if flicker > 0.0 {
            ((1.0 - flicker / 106.0) * 5.5 * dt).max(0.003)
        } else {
            10.0
        };

        for (cur, raw) in self.smoothed_rgb.iter_mut().zip(frame.samples.iter()) {
            let mut tr = raw[0] as f32 / 255.0;
            let mut tg = raw[1] as f32 / 255.0;
            let mut tb = raw[2] as f32 / 255.0;

            if flicker > 0.0 {
                let cur_luma = 0.2126 * cur[0] + 0.7152 * cur[1] + 0.0722 * cur[2];
                let tgt_luma = 0.2126 * tr + 0.7152 * tg + 0.0722 * tb;
                let diff = tgt_luma - cur_luma;
                if diff.abs() > max_luma_step && tgt_luma > 1e-4 {
                    let clamped_luma = cur_luma + diff.signum() * max_luma_step;
                    let scale = (clamped_luma / tgt_luma).clamp(0.0, 4.0);
                    tr = (tr * scale).clamp(0.0, 1.0);
                    tg = (tg * scale).clamp(0.0, 1.0);
                    tb = (tb * scale).clamp(0.0, 1.0);
                }
            }

            cur[0] += (tr - cur[0]) * color_alpha;
            cur[1] += (tg - cur[1]) * color_alpha;
            cur[2] += (tb - cur[2]) * color_alpha;
        }

        for (cur, raw) in self
            .smoothed_left_rgb
            .iter_mut()
            .zip(frame.left_samples.iter())
        {
            let mut tr = raw[0] as f32 / 255.0;
            let mut tg = raw[1] as f32 / 255.0;
            let mut tb = raw[2] as f32 / 255.0;

            if flicker > 0.0 {
                let cur_luma = 0.2126 * cur[0] + 0.7152 * cur[1] + 0.0722 * cur[2];
                let tgt_luma = 0.2126 * tr + 0.7152 * tg + 0.0722 * tb;
                let diff = tgt_luma - cur_luma;
                if diff.abs() > max_luma_step && tgt_luma > 1e-4 {
                    let clamped_luma = cur_luma + diff.signum() * max_luma_step;
                    let scale = (clamped_luma / tgt_luma).clamp(0.0, 4.0);
                    tr = (tr * scale).clamp(0.0, 1.0);
                    tg = (tg * scale).clamp(0.0, 1.0);
                    tb = (tb * scale).clamp(0.0, 1.0);
                }
            }

            cur[0] += (tr - cur[0]) * color_alpha;
            cur[1] += (tg - cur[1]) * color_alpha;
            cur[2] += (tb - cur[2]) * color_alpha;
        }
    }

    pub fn processed_top_samples(
        &self,
        config: &SyncedConfig,
        pre_processed: bool,
    ) -> [[f32; 3]; SAMPLE_COUNT] {
        if pre_processed {
            return self.smoothed_rgb;
        }
        let blurred = blur_samples_slice(&self.smoothed_rgb, config.blur2);
        let mut out = [[0.0f32; 3]; SAMPLE_COUNT];
        for i in 0..SAMPLE_COUNT {
            out[i] = apply_extension_color_filters(blurred[i], config);
        }
        out
    }

    pub fn processed_left_samples(
        &self,
        config: &SyncedConfig,
        pre_processed: bool,
    ) -> [[f32; 3]; LEFT_SAMPLE_COUNT] {
        if pre_processed {
            return self.smoothed_left_rgb;
        }
        let blurred = blur_samples_slice(&self.smoothed_left_rgb, config.blur2);
        let mut out = [[0.0f32; 3]; LEFT_SAMPLE_COUNT];
        for i in 0..LEFT_SAMPLE_COUNT {
            out[i] = apply_extension_color_filters(blurred[i], config);
        }
        out
    }

    pub fn render(
        &mut self,
        frame: &FramePacket,
        config: &SyncedConfig,
        viewport_width: i32,
        skip_left_px: usize,
        blend: EffectiveBlendMode,
    ) -> bool {
        let w = self.out_surface.width as usize;
        let h = self.out_surface.height as usize;
        if w == 0 || h == 0 {
            return false;
        }
        let has_valid_mask = self.ui_mask.len() == w * h;
        let mask_opt = if has_valid_mask {
            Some(self.ui_mask.as_slice())
        } else {
            None
        };
        let bg_is_light = self.bg_is_light;
        let smoothed = self.smoothed_rgb;
        let opacity = self.master_opacity;
        let pixels = self.out_surface.as_mut_slice();

        render_glow_into_bgra(
            pixels,
            w,
            h,
            viewport_width.max(1) as f32,
            skip_left_px,
            &smoothed,
            frame,
            config,
            opacity,
            blend,
            mask_opt,
            bg_is_light,
        );
        true
    }

    pub fn render_left(
        &mut self,
        frame: &FramePacket,
        config: &SyncedConfig,
        top_bar_height: i32,
        viewport_width: i32,
        blend: EffectiveBlendMode,
    ) -> bool {
        let w = self.out_surface.width as usize;
        let h = self.out_surface.height as usize;
        if w == 0 || h == 0 {
            return false;
        }
        let has_valid_mask = self.ui_mask.len() == w * h;
        let mask_opt = if has_valid_mask {
            Some(self.ui_mask.as_slice())
        } else {
            None
        };
        let bg_is_light = self.bg_is_light;
        let smoothed_left = self.smoothed_left_rgb;
        let opacity = self.master_opacity;
        let pixels = self.out_surface.as_mut_slice();

        render_left_glow_into_bgra(
            pixels,
            w,
            h,
            top_bar_height.max(0) as f32,
            viewport_width.max(1) as f32,
            &smoothed_left,
            frame,
            config,
            opacity,
            blend,
            mask_opt,
            bg_is_light,
        );
        true
    }
}

pub fn resolve_blend_mode(
    config: &SyncedConfig,
    tray_override: TrayBlendOverride,
    capture_excluded: bool,
) -> EffectiveBlendMode {
    let desired = match tray_override {
        TrayBlendOverride::ForceSmartOverride => EffectiveBlendMode::SmartOverride,
        TrayBlendOverride::ForceSoftTint => EffectiveBlendMode::SoftTint,
        TrayBlendOverride::FollowExtension => match config.blend_mode {
            BlendModePref::SoftTint => EffectiveBlendMode::SoftTint,
            BlendModePref::Auto | BlendModePref::Additive => EffectiveBlendMode::SmartOverride,
        },
    };
    if desired == EffectiveBlendMode::SmartOverride && !capture_excluded {
        EffectiveBlendMode::SoftTint
    } else {
        desired
    }
}

/// Detects up to 3 dominant Chrome background shades (primary toolbar bg, secondary omnibox pill,
/// tertiary gradient/panel shade) from a BGRA image buffer using a coarse 16x16x16 histogram.
pub fn detect_theme_colors_from_bgra(
    captured_bgra: &[u8],
    width: usize,
    height: usize,
) -> DetectedThemeColors {
    let total = width * height;
    if total == 0 || captured_bgra.len() < total * 4 {
        return DetectedThemeColors::default();
    }

    let mut hist = vec![0u32; 4096];
    let mut sum_r = vec![0u64; 4096];
    let mut sum_g = vec![0u64; 4096];
    let mut sum_b = vec![0u64; 4096];

    let step = if total > 40000 { 2 } else { 1 };
    let mut y = 0;
    while y < height {
        let row = y * width * 4;
        let mut x = 0;
        while x < width {
            let p = row + x * 4;
            let b = captured_bgra[p];
            let g = captured_bgra[p + 1];
            let r = captured_bgra[p + 2];
            let bin = (((r >> 4) as usize) << 8) | (((g >> 4) as usize) << 4) | ((b >> 4) as usize);
            hist[bin] += 1;
            sum_r[bin] += r as u64;
            sum_g[bin] += g as u64;
            sum_b[bin] += b as u64;
            x += step;
        }
        y += step;
    }

    let mut primary_bin = 0usize;
    let mut primary_count = 0u32;
    for (bin, &cnt) in hist.iter().enumerate() {
        if cnt > primary_count {
            primary_count = cnt;
            primary_bin = bin;
        }
    }

    let (bg_r, bg_g, bg_b) = if primary_count > 0 {
        (
            (sum_r[primary_bin] / primary_count as u64) as i32,
            (sum_g[primary_bin] / primary_count as u64) as i32,
            (sum_b[primary_bin] / primary_count as u64) as i32,
        )
    } else {
        (32, 33, 36)
    };

    let bg_luma = 0.2126 * bg_r as f32 + 0.7152 * bg_g as f32 + 0.0722 * bg_b as f32;
    let is_light = bg_luma > 145.0;

    let min_secondary_count = (primary_count / 45).max(8);
    let min_wide_band_count = (primary_count / 12).max(32);
    let is_valid_theme_candidate = |cr: i32, cg: i32, cb: i32, cnt: u32, dist: i32| -> bool {
        if dist < 14 {
            return false;
        }
        let cand_luma = 0.2126 * cr as f32 + 0.7152 * cg as f32 + 0.0722 * cb as f32;
        // Never classify high-contrast text or bright tab-group badges as background
        if !is_light && cand_luma > 145.0 {
            return false;
        }
        if is_light && cand_luma < 95.0 {
            return false;
        }
        if dist <= 95 {
            cnt >= min_secondary_count
        } else if dist <= 170 {
            cnt >= min_wide_band_count
        } else {
            false
        }
    };

    let mut pill_bin = 0usize;
    let mut pill_count = 0u32;
    for (bin, &cnt) in hist.iter().enumerate() {
        if cnt < min_secondary_count || bin == primary_bin {
            continue;
        }
        let cr = (sum_r[bin] / cnt as u64) as i32;
        let cg = (sum_g[bin] / cnt as u64) as i32;
        let cb = (sum_b[bin] / cnt as u64) as i32;
        let dist = (cr - bg_r).abs().max((cg - bg_g).abs()).max((cb - bg_b).abs());
        if is_valid_theme_candidate(cr, cg, cb, cnt, dist) && cnt > pill_count {
            pill_count = cnt;
            pill_bin = bin;
        }
    }

    let has_pill = pill_count > 0;
    let (mut pill_r, mut pill_g, mut pill_b) = if has_pill {
        (
            (sum_r[pill_bin] / pill_count as u64) as i32,
            (sum_g[pill_bin] / pill_count as u64) as i32,
            (sum_b[pill_bin] / pill_count as u64) as i32,
        )
    } else {
        (bg_r, bg_g, bg_b)
    };

    let mut shade_bin = 0usize;
    let mut shade_count = 0u32;
    for (bin, &cnt) in hist.iter().enumerate() {
        if cnt < min_secondary_count || bin == primary_bin || bin == pill_bin {
            continue;
        }
        let cr = (sum_r[bin] / cnt as u64) as i32;
        let cg = (sum_g[bin] / cnt as u64) as i32;
        let cb = (sum_b[bin] / cnt as u64) as i32;
        let d_bg = (cr - bg_r).abs().max((cg - bg_g).abs()).max((cb - bg_b).abs());
        let d_pill = (cr - pill_r).abs().max((cg - pill_g).abs()).max((cb - pill_b).abs());
        if is_valid_theme_candidate(cr, cg, cb, cnt, d_bg) && d_pill >= 12 && cnt > shade_count {
            shade_count = cnt;
            shade_bin = bin;
        }
    }
    let has_shade = shade_count > 0;
    let (mut sh_r, mut sh_g, mut sh_b) = if has_shade {
        (
            (sum_r[shade_bin] / shade_count as u64) as i32,
            (sum_g[shade_bin] / shade_count as u64) as i32,
            (sum_b[shade_bin] / shade_count as u64) as i32,
        )
    } else {
        (bg_r, bg_g, bg_b)
    };

    // In 3-row horizontal tab mode (toolbar + tab strip + URL pill), the 2nd largest bucket is
    // typically the full-width tab strip while the 3rd is the narrower URL pill; swap so the
    // tab strip gets full ambient glow (`shade`) and the URL box keeps subtle pill contrast (`pill`).
    if has_pill
        && has_shade
        && pill_count * 5 >= primary_count * 2
        && shade_count >= primary_count / 8
        && pill_count * 2 > shade_count * 3
    {
        std::mem::swap(&mut pill_r, &mut sh_r);
        std::mem::swap(&mut pill_g, &mut sh_g);
        std::mem::swap(&mut pill_b, &mut sh_b);
    }

    DetectedThemeColors {
        bg: [bg_r as u8, bg_g as u8, bg_b as u8],
        pill: [pill_r as u8, pill_g as u8, pill_b as u8],
        has_pill,
        shade: [sh_r as u8, sh_g as u8, sh_b as u8],
        has_shade,
        is_light,
    }
}

/// Analyzes captured Chrome bar BGRA pixels to separate flat/gradient toolbar & omnibox-pill
/// background pixels (`w_bg = 127`) from foreground text, favicons, badges, and icons (`w_bg = 0`).
/// Unconditionally overrides `override_bottom_rows` / `override_right_cols` to erase Chrome's
/// 1-2px colored separator lines seamlessly. Returns `true` if the underlying Chrome bar is Light.
pub fn build_ui_mask_from_bgra(
    captured_bgra: &[u8],
    width: usize,
    height: usize,
    mask_out: &mut [u8],
    override_bottom_rows: usize,
    override_right_cols: usize,
) -> bool {
    let total = width * height;
    if total == 0 || captured_bgra.len() < total * 4 || mask_out.len() < total {
        return false;
    }

    let theme = detect_theme_colors_from_bgra(captured_bgra, width, height);
    let (bg_r, bg_g, bg_b) = (theme.bg[0] as i32, theme.bg[1] as i32, theme.bg[2] as i32);
    let (pill_r, pill_g, pill_b) = (
        theme.pill[0] as i32,
        theme.pill[1] as i32,
        theme.pill[2] as i32,
    );
    let (sh_r, sh_g, sh_b) = (
        theme.shade[0] as i32,
        theme.shade[1] as i32,
        theme.shade[2] as i32,
    );
    let has_pill = theme.has_pill;
    let has_shade = theme.has_shade;

    // 2. Classify every pixel: distance <= 22 => full background (127), 23..=44 => smooth ramp, >44 => text/icon (0)
    for py in 0..height {
        let force_row = override_bottom_rows > 0 && py >= height.saturating_sub(override_bottom_rows);
        let row_base = py * width;
        for px in 0..width {
            let i = row_base + px;
            if force_row
                || (override_right_cols > 0 && px >= width.saturating_sub(override_right_cols))
            {
                mask_out[i] = 127;
                continue;
            }
            let p = i * 4;
            let b = captured_bgra[p] as i32;
            let g = captured_bgra[p + 1] as i32;
            let r = captured_bgra[p + 2] as i32;

            let d_bg = (r - bg_r).abs().max((g - bg_g).abs()).max((b - bg_b).abs());
            let d_pill = if has_pill {
                (r - pill_r).abs().max((g - pill_g).abs()).max((b - pill_b).abs())
            } else {
                255
            };
            let d_sh = if has_shade {
                (r - sh_r).abs().max((g - sh_g).abs()).max((b - sh_b).abs())
            } else {
                255
            };

            let is_pill = has_pill && d_pill < d_bg && d_pill <= d_sh;
            let d = d_bg.min(d_pill).min(d_sh);

            let w_bg: u8 = if d <= 22 {
                127
            } else if d >= 44 {
                0
            } else {
                (((44 - d) * 127) / 22) as u8
            };

            mask_out[i] = (w_bg & 0x7F) | if is_pill { 0x80 } else { 0 };
        }
    }

    theme.is_light
}

/// Applies `youtube-ambilight`'s exact color filters (`vibrance`, `contrast`, `brightness`, `saturation`)
/// to a single normalized RGB color `[0.0..=1.0]`.
pub fn apply_extension_color_filters(rgb: [f32; 3], config: &SyncedConfig) -> [f32; 3] {
    let mut r = rgb[0].clamp(0.0, 1.0);
    let mut g = rgb[1].clamp(0.0, 1.0);
    let mut b = rgb[2].clamp(0.0, 1.0);

    // 1. Vibrance (matching projector-webgl.js:1406-1408)
    if (config.vibrance - 100.0).abs() > 0.05 {
        let v = config.vibrance / 100.0 - 1.0;
        let fv = v.signum() * (1.0 - (1.0 - v.abs()).powi(3));
        let (h, s, val) = rgb_to_hsv(r, g, b);
        let new_s = if fv >= 0.0 {
            (s + fv * s * (1.0 - s) * 1.6 + fv * 0.25 * s).clamp(0.0, 1.0)
        } else {
            (s * (1.0 + fv)).clamp(0.0, 1.0)
        };
        let (nr, ng, nb) = hsv_to_rgb(h, new_s, val);
        r = nr;
        g = ng;
        b = nb;
    }

    // 2. Contrast
    let contrast = config.contrast / 100.0;
    if (contrast - 1.0).abs() > 0.001 {
        r = ((r - 0.5) * contrast + 0.5).clamp(0.0, 1.0);
        g = ((g - 0.5) * contrast + 0.5).clamp(0.0, 1.0);
        b = ((b - 0.5) * contrast + 0.5).clamp(0.0, 1.0);
    }

    // 3. Brightness
    let brightness = config.brightness / 100.0;
    if (brightness - 1.0).abs() > 0.001 {
        r = (r * brightness).clamp(0.0, 1.0);
        g = (g * brightness).clamp(0.0, 1.0);
        b = (b * brightness).clamp(0.0, 1.0);
    }

    // 4. Saturation
    let saturation = config.saturation / 100.0;
    if (saturation - 1.0).abs() > 0.001 {
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        r = (luma + (r - luma) * saturation).clamp(0.0, 1.0);
        g = (luma + (g - luma) * saturation).clamp(0.0, 1.0);
        b = (luma + (b - luma) * saturation).clamp(0.0, 1.0);
    }

    [r, g, b]
}

fn blur_samples_slice(samples: &[[f32; 3]], blur2: f32) -> Vec<[f32; 3]> {
    let n = samples.len();
    let sigma = (blur2 / 100.0) * 4.2;
    if sigma < 0.25 || n == 0 {
        return samples.to_vec();
    }
    let radius = (sigma * 2.5).ceil().min(10.0) as isize;
    let two_sigma_sq = 2.0 * sigma * sigma;
    let mut out = vec![[0.0f32; 3]; n];

    for i in 0..n {
        let mut acc = [0.0f32; 3];
        let mut w_sum = 0.0f32;
        for d in -radius..=radius {
            let idx = (i as isize + d).clamp(0, (n - 1) as isize) as usize;
            let w = (-((d * d) as f32) / two_sigma_sq).exp();
            acc[0] += samples[idx][0] * w;
            acc[1] += samples[idx][1] * w;
            acc[2] += samples[idx][2] * w;
            w_sum += w;
        }
        let inv = 1.0 / w_sum;
        out[i] = [acc[0] * inv, acc[1] * inv, acc[2] * inv];
    }
    out
}

#[allow(clippy::too_many_arguments)]
pub fn render_glow_into_bgra(
    pixels: &mut [u8],
    width: usize,
    height: usize,
    viewport_width: f32,
    skip_left_px: usize,
    smoothed_rgb: &[[f32; 3]; SAMPLE_COUNT],
    frame: &FramePacket,
    config: &SyncedConfig,
    master_opacity: f32,
    blend: EffectiveBlendMode,
    ui_mask: Option<&[u8]>,
    bg_is_light: bool,
) {
    if master_opacity <= 0.001 || width == 0 || height == 0 {
        pixels.fill(0);
        return;
    }

    // 1. Apply horizontal blur + extension color filters to the 32 samples
    let blurred = blur_samples_slice(smoothed_rgb, config.blur2);
    let mut processed = [[0.0f32; 3]; SAMPLE_COUNT];
    for i in 0..SAMPLE_COUNT {
        processed[i] = apply_extension_color_filters(blurred[i], config);
    }

    // 2. Precompute horizontal color & spread falloff per column x in 0..width
    let video_left = frame.video_left_ratio * viewport_width;
    let video_right = (frame.video_right_ratio * viewport_width).max(video_left + 16.0);
    let video_width = (video_right - video_left).max(16.0);
    let horiz_spread_px =
        (video_width * (config.spread / 100.0).max(0.04) + config.blur2 * 2.2).max(18.0);

    let mut col_rgb = vec![[0.0f32; 3]; width];
    let mut col_h = vec![0.0f32; width];

    let max_idx = (SAMPLE_COUNT - 1) as f32;
    for x in 0..width {
        let xf = x as f32;
        if xf >= video_left && xf <= video_right {
            let u = ((xf - video_left) / video_width).clamp(0.0, 1.0) * max_idx;
            let idx0 = u.floor() as usize;
            let idx1 = (idx0 + 1).min(SAMPLE_COUNT - 1);
            let frac = u - idx0 as f32;
            col_rgb[x] = [
                processed[idx0][0] + (processed[idx1][0] - processed[idx0][0]) * frac,
                processed[idx0][1] + (processed[idx1][1] - processed[idx0][1]) * frac,
                processed[idx0][2] + (processed[idx1][2] - processed[idx0][2]) * frac,
            ];
            col_h[x] = 1.0;
        } else if xf < video_left {
            col_rgb[x] = processed[0];
            let dist = video_left - xf;
            if config.direction_left {
                let t = (dist / horiz_spread_px).clamp(0.0, 1.0);
                col_h[x] = (1.0 - t) * (1.0 - t);
            } else {
                let t = (dist / 12.0).clamp(0.0, 1.0);
                col_h[x] = 1.0 - t;
            }
        } else {
            col_rgb[x] = processed[SAMPLE_COUNT - 1];
            let dist = xf - video_right;
            if config.direction_right {
                let t = (dist / horiz_spread_px).clamp(0.0, 1.0);
                col_h[x] = (1.0 - t) * (1.0 - t);
            } else {
                let t = (dist / 12.0).clamp(0.0, 1.0);
                col_h[x] = 1.0 - t;
            }
        }
    }

    // 3. Precompute vertical falloff per row y in 0..height matching ProjectorShadow
    let video_top = if config.fixed_position {
        0.0
    } else {
        frame.video_top_px.max(0.0)
    };
    let video_height = frame.video_height_px.max(300.0);
    let max_reach = (video_height * (0.28 + config.spread / 100.0) + config.blur2 * 3.0)
        .max(height as f32 * 1.4);
    let fade_start = (config.spread_fade_start / 100.0).clamp(-0.5, 0.92);
    let easing = (16.0 / (config.spread_fade_curve.max(1.0) * 0.64)).clamp(0.25, 25.0);
    let bar_gain = (config.bar_opacity / 100.0).clamp(0.0, 2.0);

    let mut row_v = vec![0.0f32; height];
    for y in 0..height {
        let dist_above_video = (height - 1 - y) as f32 + video_top;
        let t = (dist_above_video / max_reach).clamp(0.0, 1.0);
        let norm_t = ((t - fade_start) / (1.0 - fade_start).max(0.05)).clamp(0.0, 1.0);
        let falloff = (1.0 - norm_t).powf(easing);
        row_v[y] = (falloff * bar_gain * 0.95).clamp(0.0, 1.5);
    }

    // 4. Write premultiplied BGRA pixels (ALWAYS non-zero alpha where visible — 100% Win11 DWM safe!)
    match blend {
        EffectiveBlendMode::SmartOverride => {
            let base = if bg_is_light {
                [0.88f32, 0.88, 0.90]
            } else {
                [0.035f32, 0.035, 0.045] // Deep YouTube ambient dark (#09090C)
            };
            let override_alpha = if bg_is_light { 0.78f32 } else { 0.97f32 };

            for y in 0..height {
                let v = row_v[y];
                let row_px = y * width;
                for x in 0..width {
                    let idx = row_px + x;
                    let p = idx * 4;
                    if x < skip_left_px {
                        pixels[p] = 0;
                        pixels[p + 1] = 0;
                        pixels[p + 2] = 0;
                        pixels[p + 3] = 0;
                        continue;
                    }

                    let (w_bg, is_pill) = match ui_mask {
                        Some(m) => {
                            let entry = m[idx];
                            ((entry & 0x7F) as f32 / 127.0, (entry & 0x80) != 0)
                        }
                        None => (1.0, false),
                    };

                    let a_f = (w_bg * override_alpha * master_opacity * 255.0).clamp(0.0, 255.0);
                    let a = a_f as u8;
                    if a == 0 {
                        pixels[p] = 0;
                        pixels[p + 1] = 0;
                        pixels[p + 2] = 0;
                        pixels[p + 3] = 0;
                        continue;
                    }

                    let glow = v * col_h[x];
                    let c = col_rgb[x];

                    let (mut fr, mut fg, mut fb) = if !bg_is_light {
                        (
                            (base[0] + c[0] * glow).clamp(0.0, 1.0),
                            (base[1] + c[1] * glow).clamp(0.0, 1.0),
                            (base[2] + c[2] * glow).clamp(0.0, 1.0),
                        )
                    } else {
                        let mix = (glow * 0.65).clamp(0.0, 0.75);
                        (
                            base[0] + (c[0] - base[0]) * mix,
                            base[1] + (c[1] - base[1]) * mix,
                            base[2] + (c[2] - base[2]) * mix,
                        )
                    };

                    if is_pill {
                        if !bg_is_light {
                            // Keep subtle recessed contrast for the rounded URL/search pill
                            fr = (fr * 0.76 + 0.045).clamp(0.0, 1.0);
                            fg = (fg * 0.76 + 0.045).clamp(0.0, 1.0);
                            fb = (fb * 0.76 + 0.055).clamp(0.0, 1.0);
                        } else {
                            fr = (fr * 0.92).clamp(0.0, 1.0);
                            fg = (fg * 0.92).clamp(0.0, 1.0);
                            fb = (fb * 0.92).clamp(0.0, 1.0);
                        }
                    }

                    pixels[p] = (fb * a_f).clamp(0.0, a_f) as u8; // B
                    pixels[p + 1] = (fg * a_f).clamp(0.0, a_f) as u8; // G
                    pixels[p + 2] = (fr * a_f).clamp(0.0, a_f) as u8; // R
                    pixels[p + 3] = a;
                }
            }
        }
        EffectiveBlendMode::SoftTint => {
            let base = if config.is_dark_theme {
                [0.035f32, 0.035, 0.045]
            } else {
                [0.90f32, 0.90, 0.92]
            };

            for y in 0..height {
                let v = row_v[y];
                let row_offset = y * width * 4;
                for x in 0..width {
                    let p = row_offset + x * 4;
                    if x < skip_left_px {
                        pixels[p] = 0;
                        pixels[p + 1] = 0;
                        pixels[p + 2] = 0;
                        pixels[p + 3] = 0;
                        continue;
                    }
                    let glow = v * col_h[x];
                    let a_f = ((0.35 + glow * 0.43).clamp(0.0, 0.78) * master_opacity * 255.0)
                        .clamp(0.0, 210.0);
                    let a = a_f as u8;
                    if a == 0 {
                        pixels[p] = 0;
                        pixels[p + 1] = 0;
                        pixels[p + 2] = 0;
                        pixels[p + 3] = 0;
                        continue;
                    }
                    let c = col_rgb[x];
                    let fr = (base[0] + c[0] * glow).clamp(0.0, 1.0);
                    let fg = (base[1] + c[1] * glow).clamp(0.0, 1.0);
                    let fb = (base[2] + c[2] * glow).clamp(0.0, 1.0);
                    pixels[p] = (fb * a_f).clamp(0.0, a_f) as u8; // B
                    pixels[p + 1] = (fg * a_f).clamp(0.0, a_f) as u8; // G
                    pixels[p + 2] = (fr * a_f).clamp(0.0, a_f) as u8; // R
                    pixels[p + 3] = a;
                }
            }
        }
    }
}

/// Renders real-time ambient light onto Chrome's full-height left vertical tab strip
/// (`x = 0..width`, `y = 0..height` anchored at `frame.top`, covering the top-left corner too),
/// aligned vertically with the YouTube video starting at `top_bar_height + video_top_px`.
#[allow(clippy::too_many_arguments)]
pub fn render_left_glow_into_bgra(
    pixels: &mut [u8],
    width: usize,
    height: usize,
    top_bar_height: f32,
    viewport_width: f32,
    smoothed_left_rgb: &[[f32; 3]; LEFT_SAMPLE_COUNT],
    frame: &FramePacket,
    config: &SyncedConfig,
    master_opacity: f32,
    blend: EffectiveBlendMode,
    ui_mask: Option<&[u8]>,
    bg_is_light: bool,
) {
    if master_opacity <= 0.001 || width == 0 || height == 0 {
        pixels.fill(0);
        return;
    }

    let blurred = blur_samples_slice(smoothed_left_rgb, config.blur2);
    let mut processed = [[0.0f32; 3]; LEFT_SAMPLE_COUNT];
    for i in 0..LEFT_SAMPLE_COUNT {
        processed[i] = apply_extension_color_filters(blurred[i], config);
    }

    let video_top = top_bar_height
        + if config.fixed_position {
            0.0
        } else {
            frame.video_top_px
        };
    let video_height = frame.video_height_px.max(120.0);
    let video_bottom = video_top + video_height;
    let vert_spread_px = (video_height * (0.28 + config.spread / 100.0) + config.blur2 * 3.0)
        .max(top_bar_height * 1.6)
        .max(64.0);

    let mut row_rgb = vec![[0.0f32; 3]; height];
    let mut row_v = vec![0.0f32; height];
    let max_idx = (LEFT_SAMPLE_COUNT - 1) as f32;

    for y in 0..height {
        let yf = y as f32;
        if yf >= video_top && yf <= video_bottom {
            let u = ((yf - video_top) / video_height).clamp(0.0, 1.0) * max_idx;
            let idx0 = u.floor() as usize;
            let idx1 = (idx0 + 1).min(LEFT_SAMPLE_COUNT - 1);
            let frac = u - idx0 as f32;
            row_rgb[y] = [
                processed[idx0][0] + (processed[idx1][0] - processed[idx0][0]) * frac,
                processed[idx0][1] + (processed[idx1][1] - processed[idx0][1]) * frac,
                processed[idx0][2] + (processed[idx1][2] - processed[idx0][2]) * frac,
            ];
            row_v[y] = 1.0;
        } else if yf < video_top {
            row_rgb[y] = processed[0];
            let t = ((video_top - yf) / vert_spread_px).clamp(0.0, 1.0);
            row_v[y] = (1.0 - t) * (1.0 - t);
        } else {
            row_rgb[y] = processed[LEFT_SAMPLE_COUNT - 1];
            let t = ((yf - video_bottom) / vert_spread_px).clamp(0.0, 1.0);
            row_v[y] = (1.0 - t) * (1.0 - t);
        }
    }

    // Horizontal falloff strongest on right edge (x = width - 1, bordering the video) fading left
    let video_left_gap = (frame.video_left_ratio * viewport_width).max(0.0);
    let max_reach = (viewport_width * (0.18 + config.spread / 100.0) + config.blur2 * 2.5)
        .max(width as f32 * 1.4);
    let fade_start = (config.spread_fade_start / 100.0).clamp(-0.5, 0.92);
    let easing = (16.0 / (config.spread_fade_curve.max(1.0) * 0.64)).clamp(0.25, 25.0);
    let bar_gain = (config.bar_opacity / 100.0).clamp(0.0, 2.0);

    let mut col_h = vec![0.0f32; width];
    for x in 0..width {
        let dist_left_of_video = (width - 1 - x) as f32 + video_left_gap;
        let t = (dist_left_of_video / max_reach).clamp(0.0, 1.0);
        let norm_t = ((t - fade_start) / (1.0 - fade_start).max(0.05)).clamp(0.0, 1.0);
        let falloff = (1.0 - norm_t).powf(easing);
        col_h[x] = (falloff * bar_gain * 0.95).clamp(0.0, 1.5);
    }

    match blend {
        EffectiveBlendMode::SmartOverride => {
            let base = if bg_is_light {
                [0.88f32, 0.88, 0.90]
            } else {
                [0.035f32, 0.035, 0.045]
            };
            let override_alpha = if bg_is_light { 0.78f32 } else { 0.97f32 };

            for y in 0..height {
                let rv = row_v[y];
                let c = row_rgb[y];
                let row_px = y * width;
                for x in 0..width {
                    let idx = row_px + x;
                    let p = idx * 4;

                    let w_bg = match ui_mask {
                        Some(m) => (m[idx] & 0x7F) as f32 / 127.0,
                        None => 1.0,
                    };
                    let a_f = (w_bg * override_alpha * master_opacity * 255.0).clamp(0.0, 255.0);
                    let a = a_f as u8;
                    if a == 0 {
                        pixels[p] = 0;
                        pixels[p + 1] = 0;
                        pixels[p + 2] = 0;
                        pixels[p + 3] = 0;
                        continue;
                    }

                    let glow = rv * col_h[x];
                    let (fr, fg, fb) = if !bg_is_light {
                        (
                            (base[0] + c[0] * glow).clamp(0.0, 1.0),
                            (base[1] + c[1] * glow).clamp(0.0, 1.0),
                            (base[2] + c[2] * glow).clamp(0.0, 1.0),
                        )
                    } else {
                        let mix = (glow * 0.65).clamp(0.0, 0.75);
                        (
                            base[0] + (c[0] - base[0]) * mix,
                            base[1] + (c[1] - base[1]) * mix,
                            base[2] + (c[2] - base[2]) * mix,
                        )
                    };

                    pixels[p] = (fb * a_f).clamp(0.0, a_f) as u8;
                    pixels[p + 1] = (fg * a_f).clamp(0.0, a_f) as u8;
                    pixels[p + 2] = (fr * a_f).clamp(0.0, a_f) as u8;
                    pixels[p + 3] = a;
                }
            }
        }
        EffectiveBlendMode::SoftTint => {
            let base = if config.is_dark_theme {
                [0.035f32, 0.035, 0.045]
            } else {
                [0.90f32, 0.90, 0.92]
            };

            for y in 0..height {
                let rv = row_v[y];
                let c = row_rgb[y];
                let row_offset = y * width * 4;
                for x in 0..width {
                    let glow = rv * col_h[x];
                    let p = row_offset + x * 4;
                    let a_f = ((0.35 + glow * 0.43).clamp(0.0, 0.78) * master_opacity * 255.0)
                        .clamp(0.0, 210.0);
                    let a = a_f as u8;
                    if a == 0 {
                        pixels[p] = 0;
                        pixels[p + 1] = 0;
                        pixels[p + 2] = 0;
                        pixels[p + 3] = 0;
                        continue;
                    }
                    let fr = (base[0] + c[0] * glow).clamp(0.0, 1.0);
                    let fg = (base[1] + c[1] * glow).clamp(0.0, 1.0);
                    let fb = (base[2] + c[2] * glow).clamp(0.0, 1.0);
                    pixels[p] = (fb * a_f).clamp(0.0, a_f) as u8;
                    pixels[p + 1] = (fg * a_f).clamp(0.0, a_f) as u8;
                    pixels[p + 2] = (fr * a_f).clamp(0.0, a_f) as u8;
                    pixels[p + 3] = a;
                }
            }
        }
    }
}

fn rgb_to_hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;

    let h = if delta < 1e-6 {
        0.0
    } else if (max - r).abs() < 1e-6 {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if (max - g).abs() < 1e-6 {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };

    let s = if max < 1e-6 { 0.0 } else { delta / max };
    (h, s, max)
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (f32, f32, f32) {
    let c = v * s;
    let x = c * (1.0 - (((h / 60.0) % 2.0) - 1.0).abs());
    let m = v - c;
    let (r1, g1, b1) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    (
        (r1 + m).clamp(0.0, 1.0),
        (g1 + m).clamp(0.0, 1.0),
        (b1 + m).clamp(0.0, 1.0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_mask_separates_blue_toolbar_and_pill_from_white_text_and_icons() {
        let w = 64usize;
        let h = 20usize;
        let mut cap = vec![0u8; w * h * 4];
        // Fill with Chrome blue toolbar (#2D258F => B=143, G=37, R=45)
        for p in cap.chunks_exact_mut(4) {
            p[0] = 143;
            p[1] = 37;
            p[2] = 45;
            p[3] = 255;
        }
        // Draw darker URL pill (#1F1A63 => B=99, G=26, R=31) in rows 2..10, cols 4..44
        for y in 2..10 {
            for x in 4..44 {
                let idx = (y * w + x) * 4;
                cap[idx] = 99;
                cap[idx + 1] = 26;
                cap[idx + 2] = 31;
            }
        }
        // Draw white URL text pixel at (10, 6) and red YouTube icon at (50, 14)
        let text_idx = (6 * w + 10) * 4;
        cap[text_idx..text_idx + 3].copy_from_slice(&[255, 255, 255]);
        let icon_idx = (14 * w + 50) * 4;
        cap[icon_idx..icon_idx + 3].copy_from_slice(&[0, 0, 255]); // red in BGRA

        // Draw bright lighter-blue bottom separator line on row 19 (#534BC2 => B=194, G=75, R=83)
        for x in 0..w {
            let idx = (19 * w + x) * 4;
            cap[idx] = 194;
            cap[idx + 1] = 75;
            cap[idx + 2] = 83;
        }

        let mut mask = vec![0u8; w * h];
        let is_light = build_ui_mask_from_bgra(&cap, w, h, &mut mask, 2, 0);
        assert!(!is_light);
        // Toolbar background pixel -> weight 127, not pill
        assert_eq!(mask[0] & 0x7F, 127);
        assert_eq!(mask[0] & 0x80, 0);
        // URL pill pixel -> weight 127, pill flag set
        assert_eq!(mask[6 * w + 15] & 0x7F, 127);
        assert_ne!(mask[6 * w + 15] & 0x80, 0);
        // White text pixel -> weight 0 (100% preserved!)
        assert_eq!(mask[6 * w + 10] & 0x7F, 0);
        // Red icon pixel -> weight 0 (100% preserved!)
        assert_eq!(mask[14 * w + 50] & 0x7F, 0);
        // Bright blue bottom divider line -> forced to 127 so no blue seam remains!
        assert_eq!(mask[19 * w + 20] & 0x7F, 127);
    }

    #[test]
    fn smart_override_writes_high_alpha_on_bg_and_zero_on_text() {
        let w = 64usize;
        let h = 20usize;
        let mut pixels = vec![0u8; w * h * 4];
        let mut mask = vec![127u8; w * h];
        mask[10 * w + 10] = 0; // foreground text pixel

        let samples = [[1.0, 0.3, 0.1]; SAMPLE_COUNT];
        let frame = FramePacket {
            active: true,
            video_left_ratio: 0.0,
            video_right_ratio: 1.0,
            video_top_px: 0.0,
            video_height_px: 600.0,
            ..Default::default()
        };
        let config = SyncedConfig::default();

        render_glow_into_bgra(
            &mut pixels,
            w,
            h,
            w as f32,
            8,
            &samples,
            &frame,
            &config,
            1.0,
            EffectiveBlendMode::SmartOverride,
            Some(&mask),
            false,
        );

        // Pixels inside skip_left_px (0..8) are fully transparent so expanded flyout stays clean
        let skipped_px = (19 * w + 4) * 4;
        assert_eq!(pixels[skipped_px + 3], 0);
        let bg_px = (19 * w + 32) * 4;
        assert!(pixels[bg_px + 3] > 220); // Strong override alpha on background
        assert!(pixels[bg_px + 2] > 120); // Strong red ambient glow
        // Premultiplied invariant RGB <= A
        for chunk in pixels.chunks_exact(4) {
            let a = chunk[3];
            assert!(chunk[0] <= a && chunk[1] <= a && chunk[2] <= a);
        }
        // Foreground text pixel is 100% transparent (untouched)
        let text_px = (10 * w + 10) * 4;
        assert_eq!(pixels[text_px + 3], 0);
    }

    #[test]
    fn soft_tint_mode_keeps_premultiplied_rgb_le_alpha() {
        let mut pixels = vec![0u8; 64 * 20 * 4];
        let samples = [[0.9, 0.5, 0.2]; SAMPLE_COUNT];
        let frame = FramePacket {
            active: true,
            video_left_ratio: 0.0,
            video_right_ratio: 1.0,
            video_top_px: 0.0,
            video_height_px: 600.0,
            ..Default::default()
        };
        let config = SyncedConfig::default();

        render_glow_into_bgra(
            &mut pixels,
            64,
            20,
            64.0,
            0,
            &samples,
            &frame,
            &config,
            1.0,
            EffectiveBlendMode::SoftTint,
            None,
            false,
        );

        for chunk in pixels.chunks_exact(4) {
            let a = chunk[3];
            assert!(chunk[0] <= a && chunk[1] <= a && chunk[2] <= a);
        }
        let bottom_mid = (19 * 64 + 32) * 4;
        assert!(pixels[bottom_mid + 3] > 100);
    }

    #[test]
    fn brightness_and_vibrance_filters_increase_output() {
        let base_cfg = SyncedConfig::default();
        let bright_cfg = SyncedConfig {
            brightness: 150.0,
            vibrance: 160.0,
            ..Default::default()
        };
        let base = apply_extension_color_filters([0.5, 0.3, 0.2], &base_cfg);
        let boosted = apply_extension_color_filters([0.5, 0.3, 0.2], &bright_cfg);
        assert!(boosted[0] > base[0]);
    }

    #[test]
    fn left_bar_smart_override_preserves_icons_and_overrides_bg() {
        let w = 24usize;
        let h = 64usize;
        let mut pixels = vec![0u8; w * h * 4];
        let mut mask = vec![127u8; w * h];
        mask[32 * w + 12] = 0; // tab icon pixel

        let left_samples = [[0.2, 0.8, 1.0]; LEFT_SAMPLE_COUNT];
        let frame = FramePacket {
            active: true,
            video_left_ratio: 0.0,
            video_right_ratio: 1.0,
            video_top_px: 0.0,
            video_height_px: 64.0,
            ..Default::default()
        };
        let config = SyncedConfig::default();

        render_left_glow_into_bgra(
            &mut pixels,
            w,
            h,
            12.0,
            800.0,
            &left_samples,
            &frame,
            &config,
            1.0,
            EffectiveBlendMode::SmartOverride,
            Some(&mask),
            false,
        );

        let right_edge_px = (32 * w + (w - 1)) * 4;
        assert!(pixels[right_edge_px + 3] > 220);
        assert!(pixels[right_edge_px] > 120); // Strong blue/cyan glow
        let icon_px = (32 * w + 12) * 4;
        assert_eq!(pixels[icon_px + 3], 0);
    }

    #[test]
    fn horizontal_two_tone_theme_covers_tab_strip_toolbar_and_pill() {
        let w = 100usize;
        let h = 60usize;
        let mut cap = vec![0u8; w * h * 4];

        // Rows 0..20: dark purple horizontal tab strip RGB(24, 14, 38)
        for y in 0..20 {
            for x in 0..w {
                let idx = (y * w + x) * 4;
                cap[idx] = 38;
                cap[idx + 1] = 14;
                cap[idx + 2] = 24;
                cap[idx + 3] = 255;
            }
        }
        // Rows 20..60: bright blue toolbar + bookmarks bar RGB(55, 55, 165) (ΔB=127 from tab strip!)
        for y in 20..60 {
            for x in 0..w {
                let idx = (y * w + x) * 4;
                cap[idx] = 165;
                cap[idx + 1] = 55;
                cap[idx + 2] = 55;
                cap[idx + 3] = 255;
            }
        }
        // Rows 25..37, cols 15..85: dark indigo URL pill RGB(48, 42, 102)
        for y in 25..37 {
            for x in 15..85 {
                let idx = (y * w + x) * 4;
                cap[idx] = 102;
                cap[idx + 1] = 42;
                cap[idx + 2] = 48;
                cap[idx + 3] = 255;
            }
        }
        // Bright cyan tab-group badge RGB(100, 230, 240)
        for y in 4..14 {
            for x in 5..20 {
                let idx = (y * w + x) * 4;
                cap[idx] = 240;
                cap[idx + 1] = 230;
                cap[idx + 2] = 100;
                cap[idx + 3] = 255;
            }
        }
        // White text pixel inside URL pill RGB(255, 255, 255)
        let text_idx = (30 * w + 30) * 4;
        cap[text_idx] = 255;
        cap[text_idx + 1] = 255;
        cap[text_idx + 2] = 255;

        let mut mask = vec![0u8; w * h];
        let is_light = build_ui_mask_from_bgra(&cap, w, h, &mut mask, 2, 0);
        assert!(!is_light);
        // Dark purple tab strip -> full ambient (127, not pill)
        assert_eq!(mask[10 * w + 50] & 0x7F, 127);
        assert_eq!(mask[10 * w + 50] & 0x80, 0);
        // Bright blue toolbar / bookmarks bar -> full ambient (127, not pill)
        assert_eq!(mask[50 * w + 50] & 0x7F, 127);
        assert_eq!(mask[50 * w + 50] & 0x80, 0);
        // Dark indigo URL pill -> full ambient + pill flag (0x80)
        assert_eq!(mask[30 * w + 50] & 0x7F, 127);
        assert_ne!(mask[30 * w + 50] & 0x80, 0);
        // Bright cyan tab-group badge -> untouched (0)
        assert_eq!(mask[8 * w + 10] & 0x7F, 0);
        // White text -> untouched (0)
        assert_eq!(mask[30 * w + 30] & 0x7F, 0);
    }
}
