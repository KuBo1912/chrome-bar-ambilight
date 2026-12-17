# Chrome Bar Ambilight

Real-time GPU ambient lighting that extends video colors directly onto **Google Chrome's native UI on Windows** — covering the **horizontal tab bar**, **vertical tab bar**, **address bar**, and **bookmarks bar** while keeping every letter, favicon, and icon razor-sharp.

Built with a **zero-dependency pure-Rust GPU engine** (`D3D11` + `DXGI Desktop Duplication` + `DirectComposition`, ~360 KB release binary) paired with a lightweight **Manifest V3 Chrome Extension** that works on any website with HTML5 `<video>` (YouTube, Twitch, Bilibili, etc.).

---

## Features

- **Zero Webpage Interference — Pairs Seamlessly with `youtube-ambilight`**:
  - Does not inject any DOM elements or CSS onto YouTube or other websites, so you can run it right alongside [WesselKroos/youtube-ambilight](https://github.com/WesselKroos/youtube-ambilight) for webpage ambient lighting while this project extends the ambient glow smoothly onto Chrome's native UI bars.
- **Full Chrome UI Coverage**:
  - **Horizontal Tab Mode**: Covers the tab strip, address bar + URL pill, and bookmarks bar — including high-contrast two-tone Chrome themes on HiDPI (2K / 4K) displays.
  - **Vertical Tab Mode**: Covers both the full-height left vertical tab bar (including the top-left corner) and the top address + bookmarks bar.
- **Smart Override GPU Masking (`D3D11` HLSL Pixel Shader)**:
  - Samples the underlying desktop texture on GPU via `IDXGIOutputDuplication` (zero CPU frame copies) with `WDA_EXCLUDEFROMCAPTURE` so the overlay never captures itself and stays invisible to screenshots.
  - Replaces Chrome's theme background colors with live ambient light while leaving text, icons, favicons, and tab-group badges 100% untouched and crisp.
- **Smooth Hover Fade**:
  - Automatically fades out smoothly (~100 ms) when hovering Chrome's tab bar to switch tabs, and fades back in smoothly when returning to the video.
- **Zero-Flicker DirectComposition Surface**:
  - Uses `CreateSwapChainForComposition` (`DXGI_ALPHA_MODE_PREMULTIPLIED`, `WS_EX_NOREDIRECTIONBITMAP | WS_EX_TRANSPARENT`) — 100% click-through with zero click flicker.
- **Native Windows Tray App (~360 KB, 0 external crates)**:
  - Right-click tray menu with live connection status, engine indicator (`GPU D3D11 + DXGI` or automatic GDI fallback), Pause/Resume, Hide on Tab Hover toggle, Blend Mode override (`Follow Extension`, `Force Smart Override`, `Force Soft Tint`), and **Start with Windows**.
- **Works on Any `<video>` Site**:
  - Standalone MV3 extension with a dark Popup UI for real-time tuning (Opacity, Brightness, Vibrance, Spread, Blur, Smoothness, Blend Mode).

---

## Architecture

```
Chrome Tab (<video>)
  │  32 top + 16 left edge RGB samples (rAF)
  ▼
MV3 Extension (content.js → background.js)
  │  Binary Protocol v3 over ws://127.0.0.1:28766
  ▼
Windows Native Overlay (Rust, 0 crates)
  ├─ RFC 6455 Loopback WebSocket Server (127.0.0.1:28766)
  ├─ Per-Monitor DPI-v2 Foreground Chromium Window Tracker
  ├─ IDXGIOutputDuplication (live desktop GPU texture)
  ├─ D3D11 HLSL Pixel Shader (Smart Override / Soft Tint)
  └─ DirectComposition Click-Through SwapChain Overlay
```

---

## Quick Start (Windows 10 / 11)

### 1. Build & Run the Native GPU Overlay
Requires the [Rust toolchain](https://www.rust-lang.org/tools/install) (MSVC or GNU):

```powershell
cd native-overlay
cargo test
cargo build --release
.\target\release\chrome-bar-ambilight.exe
```

> **Note:** On Windows with non-ASCII folder names using the GNU toolchain, set `$env:CARGO_TARGET_DIR = "$env:TEMP\chrome-bar-ambilight-target"` before running `cargo`.

Once launched, a small glowing icon appears in the Windows system tray (right-click for options and **Start with Windows**).

### 2. Load the Chrome Extension
1. Open `chrome://extensions` in Google Chrome.
2. Enable **Developer mode** (top right).
3. Click **Load unpacked** and select the `extension/` folder from this repository.
4. Open any video (e.g. YouTube) and click the **Chrome Bar Ambilight** toolbar icon to customize settings.

---

## Tray Menu Modes

| Mode | Behavior |
| :--- | :--- |
| **Follow Extension** | Uses the blend mode chosen in the Chrome extension popup (default: Smart Override). |
| **Force Smart Override** | Per-pixel GPU background replacement — overrides Chrome's colored toolbar/tab background with ambient light while keeping all text and icons 100% sharp (`alpha = 0`). |
| **Force Soft Tint** | Simple translucent ambient tint across the entire bar — useful as a fallback on heavily patterned custom Chrome themes. |

---

## Binary Protocol v3 (`ws://127.0.0.1:28766`)

All packets start with magic bytes `"YTAL"` + version `3` + packet type:
- `1` — **FramePacket (172 bytes)**: active flag, video bounds (`f32` LE), chrome bar hints (`u16` LE), 32×3 top RGB samples, 16×3 left RGB samples.
- `2` — **ConfigPacket (54 bytes)**: feature bitflags, blend mode, brightness, contrast, saturation, vibrance, blur, spread, fade curve, frame fading, flicker reduction, bar opacity, framerate limit.
- `3` — **InactivePacket (8 bytes)**: hides overlay cleanly when video pauses, tab loses focus, or enters fullscreen.

`GET http://127.0.0.1:28766/ping` returns `200 OK` (with `Access-Control-Allow-Origin: *`) for silent connectivity checks.

---

## Inspired by

- [WesselKroos/youtube-ambilight](https://github.com/WesselKroos/youtube-ambilight)

---

## License

[MIT](LICENSE) © 2026 KuBo1912
