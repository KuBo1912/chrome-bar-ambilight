# Chrome Bar Ambilight

**A zero-extension Windows GPU companion app for [WesselKroos/youtube-ambilight](https://github.com/WesselKroos/youtube-ambilight).**

Extends YouTube's real-time ambient lighting seamlessly beyond the webpage onto Google Chrome's native **tab bar (horizontal & vertical)**, **address bar**, and **bookmarks bar** — powered by a single **~378 KB zero-dependency Rust `.exe`** (`D3D11` + `DXGI Desktop Duplication` + `DirectComposition` + Windows UI Automation).

![Chrome Bar Ambilight Demo](assets/demo.jpg)

---

## Highlights

- **Zero Custom Extension Needed** — Works out-of-the-box with the official Chrome Web Store [WesselKroos/youtube-ambilight](https://github.com/WesselKroos/youtube-ambilight) across **all Google accounts, Chrome Profiles, Incognito, Edge, Brave, Vivaldi, and Cốc Cốc**.
- **GPU Smart Override (`D3D11` HLSL)** — Replaces Chrome's toolbar/tab background with live 45° radial-projected ambient light while keeping every letter, favicon, and icon 100% razor-sharp.
- **100% Click-Through & Zero Lag** — `WS_EX_LAYERED | WS_EX_TRANSPARENT` click-through, smooth ~100 ms hover fade on tab bars, and instant 0 ms hide on tab switch or fullscreen.

---

## Quick Start (Windows 10 / 11)

### Download Pre-Built Release (Recommended)
1. Install [WesselKroos/youtube-ambilight](https://github.com/WesselKroos/youtube-ambilight) from the Chrome Web Store.
2. Download **`chrome-bar-ambilight-windows-x64.exe`** (or `.zip`) from [**Releases**](https://github.com/KuBo1912/chrome-bar-ambilight/releases/latest) and double-click it.
3. Open YouTube in **any Chrome Profile / Google account** — right-click the tray icon to enable **Start with Windows** or switch modes.

### Build from Source (Optional)
```powershell
cd native-overlay
cargo test
cargo build --release
.\target\release\chrome-bar-ambilight.exe
```

> **Note:** On Windows with non-ASCII folder paths using the GNU toolchain, set `$env:CARGO_TARGET_DIR = "$env:TEMP\chrome-bar-ambilight-target"` before running `cargo`.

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

## Credits & License

- Built as a Windows GPU companion app for [WesselKroos/youtube-ambilight](https://github.com/WesselKroos/youtube-ambilight). All code in this repository is written from scratch in pure-std Rust (0 external crates).
- [MIT License](LICENSE) © 2026 KuBo1912
