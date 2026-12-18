# Chrome Bar Ambilight

**A Zero-Extension Windows GPU companion app for [WesselKroos/youtube-ambilight](https://github.com/WesselKroos/youtube-ambilight).**

While [WesselKroos/youtube-ambilight](https://github.com/WesselKroos/youtube-ambilight) brings rich ambient lighting inside the YouTube webpage, browser extensions cannot paint over Google Chrome's native Windows UI. **Chrome Bar Ambilight v2.0** is a single **~375 KB zero-dependency Rust `.exe`** (`D3D11` + `DXGI Desktop Duplication` + `DirectComposition` + Windows UI Automation) that automatically reads the live ambient light rendered at the top and left edges of YouTube directly on your GPU and extends it seamlessly onto Chrome's **horizontal/vertical tab bar**, **address bar**, and **bookmarks bar** — **with NO custom Chrome extension required!**

---

## Features

- **100% App-Only — Zero Custom Extension Needed (v2.0)**:
  - Works out-of-the-box with the **official Chrome Web Store** [WesselKroos/youtube-ambilight](https://github.com/WesselKroos/youtube-ambilight) extension.
  - Automatically works across **all Google accounts, Chrome Profiles, Incognito windows, Microsoft Edge, Brave, Vivaldi, and Cốc Cốc** — never needs per-profile extension installation.
  - Every slider you adjust in WesselKroos's official extension (Brightness, Contrast, Saturation, Blur, Spread, Vibrance, HDR, Frame Fading, Pause) automatically reflects on Chrome's bars in real time on the GPU!
- **45° Radial Light Projection & 0-Lag GPU Seam Sync**:
  - Samples `DesktopTex` directly on the GPU 4–8 px inside YouTube's edge (0 CPU frame copies) and projects radially from the video center onto Chrome's bookmarks, address, and tab bars.
- **Full Horizontal & Vertical Tab Support**:
  - Automatically locates Chrome's exact `TopContainerView` via background Windows UI Automation — supports horizontal tabs (including high-contrast two-tone themes on 2K/4K HiDPI) and vertical tabs (collapsed auto-expand or pinned).
- **Smart Override GPU Masking (`D3D11` HLSL Pixel Shader)**:
  - Replaces Chrome's toolbar/tab background with live ambient light while keeping every letter, favicon, and icon 100% razor-sharp (`alpha = 0`).
- **100% Click-Through, Smooth Hover Fade & Instant Tab-Switch Hide**:
  - Uses `WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT` + `HTTRANSPARENT` so address bar, bookmarks, and extensions stay 100% clickable with zero click flicker.
  - Fades out smoothly (~100 ms) when hovering Chrome's tab bar to switch tabs, and hides in **0 ms** the instant you switch away from YouTube or enter fullscreen.
- **Tiny Native Windows Tray App (~375 KB, 0 external crates)**:
  - Right-click tray menu: **Target: YouTube Only (Auto)** or **Target: All Browser Tabs**, Pause/Resume, Hide Tab Bar on Hover, Blend Mode (`Auto / Smart Override` or `Soft Tint`), and **Start with Windows**.

---

## Quick Start (Windows 10 / 11)

### Download Pre-Built Release (Recommended — 2 Steps, No Rust Required)
1. Install [WesselKroos/youtube-ambilight](https://github.com/WesselKroos/youtube-ambilight) from the Chrome Web Store.
2. Download **`chrome-bar-ambilight-windows-x64.exe`** (or the `.zip`) from [**Releases**](https://github.com/KuBo1912/chrome-bar-ambilight/releases/latest) and double-click it!
   - A glowing icon appears in your Windows system tray (right-click for **Start with Windows** and modes).
   - Open any YouTube video in **any Chrome Profile / Google account** and enjoy seamless ambient lighting across Chrome's tab bar, address bar, and bookmarks bar!

---

### Build from Source (Optional)
Requires the [Rust toolchain](https://www.rust-lang.org/tools/install) (MSVC or GNU):

```powershell
cd native-overlay
cargo test
cargo build --release
.\target\release\chrome-bar-ambilight.exe
```

> **Note:** On Windows with non-ASCII folder paths using the GNU toolchain, set `$env:CARGO_TARGET_DIR = "$env:TEMP\chrome-bar-ambilight-target"` before running `cargo`.

*(The optional `extension/` folder and local Protocol v3 WebSocket server on `127.0.0.1:28765` remain available if you want custom WebSocket overrides.)*

---

## Tray Menu Controls

| Option | Behavior |
| :--- | :--- |
| **Target: YouTube Only (Auto)** | Activates automatically on YouTube watch pages (`- YouTube`) and hides in 0 ms on Home / other tabs. |
| **Target: All Browser Tabs** | Extends the top & left edge colors of any active browser tab onto Chrome's bars. |
| **Mode: Auto / Force Smart Override** | Per-pixel GPU background replacement — overrides Chrome's toolbar/tab background while keeping all text and icons 100% sharp. |
| **Mode: Force Soft Tint** | Simple translucent ambient tint across the bar — useful on heavily patterned custom Chrome themes. |
| **Hide Tab Bar on Hover** | Smoothly fades out ambient (~100 ms) while hovering Chrome's tab bar to pick a tab. |

---

## Credits & Acknowledgments

- Built as a Windows GPU companion app for [WesselKroos/youtube-ambilight](https://github.com/WesselKroos/youtube-ambilight). All code in this repository is written from scratch in pure-std Rust (0 external crates).

---

## License

[MIT](LICENSE) © 2026 KuBo1912
