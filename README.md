<div align="center">

# ☀️ LumenDeck

**Ultra-fast ~342 KB pure-Rust Multi-Monitor Hardware Brightness, Contrast & Night Warmth Controller for Windows.**

<p>
  <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Language-Rust-orange?style=for-the-badge&logo=rust&logoColor=white" alt="Rust" /></a>
  <img src="https://img.shields.io/badge/Platform-Windows%2010%2F11-0078D6?style=for-the-badge&logo=windows&logoColor=white" alt="Windows" />
  <a href="https://github.com/yigitforapps-jpg/lumendeck/releases"><img src="https://img.shields.io/badge/Portable%20EXE-~342%20KB-10B981?style=for-the-badge" alt="Size" /></a>
  <a href="https://github.com/yigitforapps-jpg/lumendeck/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/yigitforapps-jpg/lumendeck/ci.yml?style=for-the-badge&label=CI" alt="CI" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-blue?style=for-the-badge" alt="MIT License" /></a>
  <a href="https://buymeacoffee.com/yegwt"><img src="https://img.shields.io/badge/Buy%20Me%20a%20Coffee-yegwt-FFDD00?style=for-the-badge&logo=buy-me-a-coffee&logoColor=black" alt="Buy Me a Coffee" /></a>
</p>

*No Electron · No WebView · No external runtime · Single portable `.exe` · Direct hardware DDC/CI + Software Gamma Contrast + Kelvin Night Warmth*

<br />

<img src="docs/screenshot.png" alt="LumenDeck Dark Neumorphism UI" width="760" />

</div>

---

## ✨ Why LumenDeck?

External desktop monitors force you to reach behind the bezel and fumble through sluggish OSD menus just to dim your screen at night. **LumenDeck** puts hardware-level brightness, contrast, and warm Kelvin color temperature control for every connected display directly into a sleek, GPU-accelerated **Dark Neumorphism** control deck and system tray utility.

- ⚡ **~342 KB Single Binary:** Written in 100% pure Rust using only the official Microsoft `windows` crate — zero bloat, instant startup, tiny memory footprint.
- 🖥️ **True Hardware DDC/CI Control:** Speaks directly to external monitors over DisplayPort/HDMI/USB-C using Win32 `dxva2.dll` Physical Monitor Configuration APIs to adjust the actual backlight and contrast hardware registers.
- 🌙 **Seamless Software Gamma Fallback & Kelvin Night Warmth:** Automatically falls back to smooth GDI gamma-ramp dimming (`SetDeviceGammaRamp`) on monitors or virtual/laptop displays that do not expose DDC/CI, and blends eye-friendly warm color temperatures from **2700K** (candlelight amber) to **6500K** (crisp daylight).
- 🎨 **GPU-Accelerated Dark Neumorphism UI:** Custom Direct2D + DirectWrite interface with Per-Monitor V2 DPI scaling, glowing tactile sliders, linked multi-monitor sync, and 1-click display presets.

---

## 🚀 Features

### 1. Hardware DDC/CI Brightness & Contrast (`dxva2.dll`)
- Discovers all active displays via `EnumDisplayMonitors`, `GetNumberOfPhysicalMonitorsFromHMONITOR`, and `GetPhysicalMonitorsFromHMONITOR`.
- Reads and writes real monitor hardware brightness (`GetMonitorBrightness` / `SetMonitorBrightness`) and contrast (`GetMonitorContrast` / `SetMonitorContrast`) over the Display Data Channel Command Interface (DDC/CI).
- Displays a clear **DDC/CI** vs. **Software Gamma** capability badge on each monitor card.
- **Graceful Fallback:** If a display does not support DDC/CI (e.g., certain laptop panels, RDP/virtual adapters, or monitors with DDC/CI disabled in OSD), LumenDeck seamlessly applies software gamma dimming (with a safe 20% visibility floor so 0% never blacks out the screen) without errors or crashes.

### 2. Kelvin Night Warmth (`2700K – 6500K`)
- Smooth amber-to-daylight gradient slider adjusting RGB channel multipliers via Win32 `SetDeviceGammaRamp` / `GetDeviceGammaRamp`.
- Uses calibrated color temperature curves from **2700K** (warm late-night amber reducing blue light) up to **6500K** (neutral D65 daylight linear ramp).
- **Safe Clean Restore:** Clicking **Reset (Sıfırla)**, selecting **Reset Gamma** from the tray menu, or exiting cleanly restores the linear 6500K gamma ramp so your display is never left stuck in an altered tint.

### 3. Linked Multi-Monitor Sync & Per-Monitor Control
- Toggle **Linked Multi-Monitor Sync** to adjust brightness across every connected monitor simultaneously in lockstep, or disable sync to dial in each display individually.
- Instant **Refresh Monitors (Monitörleri Yenile)** button to re-enumerate newly plugged or woken displays.

### 4. One-Click Display Presets

| Preset | UI Label | Brightness | Contrast | Color Temperature | Ideal Use Case |
| :--- | :--- | :---: | :---: | :---: | :--- |
| **Daylight** | *Gündüz* | `95%` | `75%` | `6500K` | Bright daytime rooms and color-accurate work |
| **Coding** | *Kodlama* | `70%` | `65%` | `5000K` | Balanced contrast for long coding & reading sessions |
| **Cinema** | *Sinema* | `55%` | `85%` | `4200K` | Deeper perceived contrast for movies and media |
| **Night Warm** | *Gece* | `35%` | `55%` | `2900K` | Low-glare amber warmth for late-night eye comfort |

### 5. Global Hotkeys & Tray-First Workflow
Control your monitors from inside any full-screen game, IDE, or browser without opening the window:

| Hotkey | Action |
| :--- | :--- |
| `Ctrl + Alt + Up` | Increase brightness by **+10%** |
| `Ctrl + Alt + Down` | Decrease brightness by **-10%** |
| `Ctrl + Alt + L` | Show or hide the LumenDeck window |

- **System Tray Integration:** Programmatically rendered glowing sun/moon tray icon with quick menu access to **Open**, presets (**Daylight**, **Coding**, **Night Warmth**), **Reset Gamma**, **Start with Windows** (`HKCU\...\Run`), and **Exit**.
- **Zero-Dependency Persistence:** Saves sync mode, Kelvin warmth, and master brightness/contrast targets to `%APPDATA%\LumenDeck\config.json`.

---

## 🏗️ Architecture

```mermaid
flowchart LR
    Hotkeys["main.rs\nSingle-Instance Guard\nGlobal Hotkeys & Event Loop"] --> UI["ui.rs\nDirect2D + DirectWrite\nDark Neumorphism UI"]
    Tray["tray.rs\nTray Icon, Quick Presets\n& Startup Registry"] --> Hotkeys
    UI <--> Config["config.rs\nZero-Dep JSON\n%APPDATA%\\LumenDeck\\config.json"]
    UI --> DDC["ddcci.rs\nMonitorManager\nEnumDisplayMonitors + dxva2.dll"]
    UI --> Gamma["gamma.rs\nKelvin 2700K–6500K\nSetDeviceGammaRamp"]
    DDC -->|Hardware DDC/CI| HW["Physical Monitor\nBacklight & Contrast"]
    DDC -->|Fallback when unsupported| Gamma
    Gamma -->|RGB Gamma LUT| GDI["Win32 GDI Display DC"]
```

| Module | Responsibility |
| :--- | :--- |
| `src/main.rs` | Single-instance mutex guard, Per-Monitor V2 DPI setup, global `RegisterHotKey` loop, clean gamma restoration on exit |
| `src/ui.rs` | GPU-accelerated Direct2D + DirectWrite Dark Neumorphism window, custom draggable sliders, preset cards, monitor refresh & reset controls |
| `src/tray.rs` | Programmatically generated 32×32 glowing sun/moon tray icon, Win32 context menu, and Windows startup toggle |
| `src/ddcci.rs` | Multi-monitor discovery via `EnumDisplayMonitors` and `dxva2.dll` DDC/CI hardware brightness & contrast control with software fallback |
| `src/gamma.rs` | Kelvin-to-RGB color temperature math (`2700K–6500K`), monotonic 256-entry 16-bit gamma LUT generation, and `SetDeviceGammaRamp` / reset helpers |
| `src/config.rs` | Zero-dependency JSON config loader/saver (`%APPDATA%\LumenDeck\config.json`) and preset definitions |
| `src/types.rs` | Shared domain models (`MonitorInfo`, `DisplayPreset`, `LumenConfig`) |

---

## 📦 Installation & Usage

### Pre-Built Portable Binary (Recommended)
1. Download `lumendeck.exe` from the [Releases](https://github.com/yigitforapps-jpg/lumendeck/releases) page.
2. Run `lumendeck.exe` — no installer or runtime required.
3. Adjust per-monitor sliders, switch presets, or use `Ctrl + Alt + Up` / `Ctrl + Alt + Down` from anywhere.

> **Tip:** To enable hardware brightness & contrast on external monitors, ensure **DDC/CI** is enabled in your monitor's on-screen settings menu (enabled by default on most modern displays).

### Build From Source
Requirements: **Windows 10/11** and **Rust** (`rustup` / `cargo`).

```powershell
git clone https://github.com/yigitforapps-jpg/lumendeck.git
cd lumendeck
cargo test
cargo build --release
```

The standalone portable binary is built at `target\release\lumendeck.exe`.

---

## ☕ Support

If LumenDeck keeps your eyes comfortable day and night, consider supporting further native Windows utility development:

<a href="https://buymeacoffee.com/yegwt">
  <img src="https://img.shields.io/badge/Buy%20Me%20a%20Coffee-yegwt-FFDD00?style=for-the-badge&logo=buy-me-a-coffee&logoColor=black" alt="Buy Me a Coffee" />
</a>

---

## 📄 License

Licensed under the [MIT License](LICENSE).
