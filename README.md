# Chrome Bar Ambilight

**A Windows Chrome-UI companion add-on for [WesselKroos/youtube-ambilight](https://github.com/WesselKroos/youtube-ambilight).**

While [WesselKroos/youtube-ambilight](https://github.com/WesselKroos/youtube-ambilight) brings rich ambient lighting inside the YouTube webpage, browser extensions cannot paint over Google Chrome's native Windows chrome. **Chrome Bar Ambilight** extends that ambient glow seamlessly beyond the webpage onto Chrome's **horizontal/vertical tab bar**, **address bar**, and **bookmarks bar** — while keeping every letter, icon, and favicon razor-sharp.

Built with a **zero-dependency pure-Rust GPU engine** (`D3D11` + `DXGI Desktop Duplication` + `DirectComposition`, ~360 KB release binary) paired with a lightweight **Manifest V3 companion extension** that touches **zero webpage DOM/CSS**, so it runs cleanly right alongside the official `YouTube Ambilight` extension.

---

## Features

- **Built to Extend [WesselKroos/youtube-ambilight](https://github.com/WesselKroos/youtube-ambilight)**:
  - Injects **zero DOM elements and zero CSS** onto YouTube — no conflicts with `YouTube Ambilight`'s WebGL shaders or settings.
  - Also works out-of-the-box on other HTML5 `<video>` sites (Twitch, Bilibili, etc.) with automatic GPU desktop-sampling fallback for CORS-restricted streams.
- **45° Radial Light Projection & 0-Lag Seam Sync**:
  - Projects light radially from the video center onto Chrome's top bar and left vertical tab bar so diagonal beams continue seamlessly from YouTube's ambient glow across Chrome's bookmarks, address, and tab bars.
- **Full Chrome UI Coverage (Horizontal & Vertical Tabs)**:
  - **Horizontal Tab Mode**: Covers the tab strip, address bar + URL pill, and bookmarks bar — including high-contrast two-tone Chrome themes on HiDPI (2K / 4K) displays.
  - **Vertical Tab Mode**: Covers both the full-height left vertical tab bar (including the top-left corner) and the top address + bookmarks bar.
- **Smart Override GPU Masking (`D3D11` HLSL Pixel Shader)**:
  - Uses `IDXGIOutputDuplication` (zero CPU frame copies) + `WDA_EXCLUDEFROMCAPTURE` to replace Chrome's toolbar/tab background with live ambient light while leaving text, icons, favicons, and tab-group badges 100% crisp (`alpha = 0`).
- **100% Click-Through & Smooth Hover Fade**:
  - Uses `WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT` + `HTTRANSPARENT` so address bar, bookmarks, and extensions stay 100% clickable with zero click flicker.
  - Smoothly fades out (~100 ms) when hovering Chrome's tab bar to switch tabs, and stays lit smoothly when you pause a video (1 Hz keep-alive heartbeat).
- **Native Windows Tray App (~360 KB, 0 external crates)**:
  - Right-click tray menu with live connection status, engine indicator (`GPU D3D11 + DXGI` or automatic GDI fallback), Pause/Resume, Hide on Tab Hover, Blend Mode override (`Follow Extension`, `Force Smart Override`, `Force Soft Tint`), and **Start with Windows**.

---

## Architecture

```
YouTube Webpage (WesselKroos/youtube-ambilight handles webpage ambient)
  │  Companion MV3 Extension (0 DOM/CSS edits) samples <video> at 60 Hz
  ▼
Binary Protocol v3 over ws://127.0.0.1:28765
  ▼
Windows Native GPU Overlay (Rust, 0 external crates)
  ├─ RFC 6455 Loopback WebSocket Server (127.0.0.1:28765)
  ├─ Per-Monitor DPI-v2 Foreground Chromium Window Tracker
  ├─ IDXGIOutputDuplication (live desktop GPU texture)
  ├─ D3D11 HLSL Pixel Shader (45° Radial Projection + Smart Override)
  └─ DirectComposition Click-Through SwapChain Overlay
```

---

## Quick Start (Windows 10 / 11)

### Download Pre-Built Release (Recommended — No Rust Required)
1. Download **`chrome-bar-ambilight-v1.0.0-windows-x64.zip`** from [**Releases**](https://github.com/KuBo1912/chrome-bar-ambilight/releases/latest) and extract it.
2. Double-click **`chrome-bar-ambilight.exe`** — a glowing icon will appear in your Windows system tray (right-click for modes and **Start with Windows**).
3. Install [WesselKroos/youtube-ambilight](https://github.com/WesselKroos/youtube-ambilight) from the Chrome Web Store for YouTube webpage ambient.
4. Open `chrome://extensions` → enable **Developer mode** → click **Load unpacked** → select the extracted **`extension/`** folder.
5. Open YouTube (or Twitch / any `<video>` site) and enjoy seamless ambient lighting across Chrome's tab bar, address bar, and bookmarks bar!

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

*(Developers maintaining a custom fork of `youtube-ambilight` can also stream directly to `ws://127.0.0.1:28765` using Protocol v3 below to sync all settings from a single extension.)*

---

## Tray Menu Modes

| Mode | Behavior |
| :--- | :--- |
| **Follow Extension** | Uses the blend mode chosen in the extension (default: Smart Override). |
| **Force Smart Override** | Per-pixel GPU background replacement — overrides Chrome's colored toolbar/tab background with ambient light while keeping all text and icons 100% sharp (`alpha = 0`). |
| **Force Soft Tint** | Simple translucent ambient tint across the entire bar — useful as a fallback on heavily patterned custom Chrome themes. |

---

## Binary Protocol v3 (`ws://127.0.0.1:28765`)

All packets start with magic bytes `"YTAL"` + version `3` + packet type:
- `1` — **FramePacket (172 bytes)**: flags (`bit 0 = active`, `bit 1 = sample_from_desktop`, `bit 2 = pre_processed`), video bounds (`f32` LE), chrome bar hints (`u16` LE), 32×3 top RGB samples, 16×3 left RGB samples.
- `2` — **ConfigPacket (54 bytes)**: feature bitflags, blend mode, brightness, contrast, saturation, vibrance, blur, spread, fade curve, frame fading, flicker reduction, bar opacity, framerate limit.
- `3` — **InactivePacket (8 bytes)**: hides overlay cleanly when tab loses focus or enters fullscreen.

`GET http://127.0.0.1:28765/ping` returns `200 OK` (with `Access-Control-Allow-Origin: *`) for silent connectivity checks.

---

## Credits & Acknowledgments

- Built as a companion extension for [WesselKroos/youtube-ambilight](https://github.com/WesselKroos/youtube-ambilight). All code in this repository (the Rust D3D11/DirectComposition GPU overlay and the companion MV3 extension) is written from scratch.

---

## License

[MIT](LICENSE) © 2026 KuBo1912
