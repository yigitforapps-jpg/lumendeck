use crate::config::{default_config, load_config, preset_values, save_config};
use crate::ddcci::MonitorManager;
use crate::gamma::{apply_monitor_gamma_full, kelvin_to_rgb_multipliers, reset_all_gamma};
use crate::tray::{is_startup_enabled, set_startup_enabled};
use crate::types::{DisplayPreset, LumenConfig};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
    D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory, ID2D1LinearGradientBrush,
    ID2D1RadialGradientBrush, ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_ROUNDED_RECT,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION,
    DIB_RGB_COLORS, HBITMAP, HDC,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, GetClientRect, GetSystemMetrics, SendMessageW, SetTimer, SetWindowPos,
    ShowWindow, UpdateLayeredWindow, HTCAPTION, SM_CXSCREEN, SM_CYSCREEN, SWP_NOZORDER,
    SWP_SHOWWINDOW, SW_HIDE, ULW_ALPHA, WM_NCLBUTTONDOWN,
};

pub const DEFAULT_WIN_W: i32 = 780;
pub const DEFAULT_WIN_H: i32 = 680;
const EXPANDED_WIN_W: i32 = 920;
const EXPANDED_WIN_H: i32 = 760;

const TOAST_TIMER_ID: usize = 21;

const KELVIN_MIN: u32 = 2700;
const KELVIN_MAX: u32 = 6500;

const HEADER_H: f32 = 64.0;
const FOOTER_H: f32 = 38.0;
const PAD_X: f32 = 24.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum SliderKind {
    Brightness(usize),
    Contrast(usize),
    Kelvin,
}

#[derive(Clone, Copy)]
struct SliderHitZone {
    track: RectF,
    hit: RectF,
    kind: SliderKind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HitAction {
    DragTitleBar,
    HideToTray,
    ToggleExpand,
    ExitApp,
    ToggleSync,
    ApplyPreset(DisplayPreset),
    RefreshMonitors,
    ResetAll,
    ToggleStartup,
}

#[derive(Clone, Copy)]
struct HitZone {
    rect: RectF,
    action: HitAction,
}

#[derive(Clone, Copy)]
struct RectF {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl RectF {
    fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    fn right(&self) -> f32 {
        self.x + self.w
    }
    fn bottom(&self) -> f32 {
        self.y + self.h
    }
    fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.right() && py >= self.y && py <= self.bottom()
    }
    fn to_d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.x,
            top: self.y,
            right: self.right(),
            bottom: self.bottom(),
        }
    }
    fn to_rounded(&self, r: f32) -> D2D1_ROUNDED_RECT {
        D2D1_ROUNDED_RECT {
            rect: self.to_d2d(),
            radiusX: r,
            radiusY: r,
        }
    }
}

pub struct LumenUi {
    hwnd: HWND,
    rt: ID2D1DCRenderTarget,
    mem_dc: HDC,
    dib_bm: HBITMAP,
    dib_w: i32,
    dib_h: i32,
    dpi_scale: f32,
    is_expanded: bool,

    fmt_title: IDWriteTextFormat,
    fmt_subtitle: IDWriteTextFormat,
    fmt_section: IDWriteTextFormat,
    fmt_body: IDWriteTextFormat,
    fmt_body_bold: IDWriteTextFormat,
    fmt_value_right: IDWriteTextFormat,
    fmt_small: IDWriteTextFormat,
    fmt_small_center: IDWriteTextFormat,
    fmt_badge_center: IDWriteTextFormat,
    fmt_preset_title: IDWriteTextFormat,
    fmt_preset_sub: IDWriteTextFormat,
    fmt_footer: IDWriteTextFormat,

    manager: MonitorManager,
    config: LumenConfig,
    active_preset: Option<DisplayPreset>,
    startup_enabled: bool,

    scroll_y: f32,
    max_scroll: f32,
    monitors_viewport: RectF,

    mouse_x: f32,
    mouse_y: f32,
    dragging: Option<SliderHitZone>,
    hit_zones: Vec<HitZone>,
    slider_zones: Vec<SliderHitZone>,
    toast: Option<String>,
}

impl LumenUi {
    pub fn new(hwnd: HWND, dpi: u32) -> Result<Self, String> {
        unsafe {
            let d2d_factory: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
                    .map_err(|e| format!("Direct2D başlatılamadı: {e}"))?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .map_err(|e| format!("DirectWrite başlatılamadı: {e}"))?;

            let fmt_title = make_format(
                &dwrite,
                "Segoe UI",
                19.0,
                DWRITE_FONT_WEIGHT_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let fmt_subtitle = make_format(
                &dwrite,
                "Segoe UI",
                11.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let fmt_section = make_format(
                &dwrite,
                "Segoe UI",
                12.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let fmt_body = make_format(
                &dwrite,
                "Segoe UI",
                12.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let fmt_body_bold = make_format(
                &dwrite,
                "Segoe UI",
                13.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let fmt_value_right = make_format(
                &dwrite,
                "Consolas",
                13.0,
                DWRITE_FONT_WEIGHT_BOLD,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
            )?;
            let fmt_small = make_format(
                &dwrite,
                "Segoe UI",
                11.0,
                DWRITE_FONT_WEIGHT_MEDIUM,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let fmt_small_center = make_format(
                &dwrite,
                "Segoe UI",
                11.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?;
            let fmt_badge_center = make_format(
                &dwrite,
                "Segoe UI",
                10.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?;
            let fmt_preset_title = make_format(
                &dwrite,
                "Segoe UI",
                13.0,
                DWRITE_FONT_WEIGHT_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?;
            let fmt_preset_sub = make_format(
                &dwrite,
                "Consolas",
                10.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?;
            let fmt_footer = make_format(
                &dwrite,
                "Segoe UI",
                11.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?;

            let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: dpi as f32,
                dpiY: dpi as f32,
                usage: Default::default(),
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let rt: ID2D1DCRenderTarget = d2d_factory
                .CreateDCRenderTarget(&rt_props)
                .map_err(|e| format!("DCRenderTarget oluşturulamadı: {e}"))?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

            let manager = MonitorManager::discover();
            let mut config = load_config();
            config.kelvin = config.kelvin.clamp(KELVIN_MIN, KELVIN_MAX);
            config.master_brightness = config.master_brightness.min(100);
            config.master_contrast = config.master_contrast.min(100);

            if let Some(first) = manager.monitors().first() {
                if config.master_brightness == 0 {
                    config.master_brightness = first.brightness.min(100);
                }
                if config.master_contrast == 0 {
                    config.master_contrast = first.contrast.min(100);
                }
            }

            let mut ui = Self {
                hwnd,
                rt,
                mem_dc: HDC::default(),
                dib_bm: HBITMAP::default(),
                dib_w: 0,
                dib_h: 0,
                dpi_scale: (dpi as f32 / 96.0).max(1.0),
                is_expanded: false,
                fmt_title,
                fmt_subtitle,
                fmt_section,
                fmt_body,
                fmt_body_bold,
                fmt_value_right,
                fmt_small,
                fmt_small_center,
                fmt_badge_center,
                fmt_preset_title,
                fmt_preset_sub,
                fmt_footer,
                manager,
                config,
                active_preset: None,
                startup_enabled: is_startup_enabled(),
                scroll_y: 0.0,
                max_scroll: 0.0,
                monitors_viewport: RectF::new(0.0, 0.0, 0.0, 0.0),
                mouse_x: -100.0,
                mouse_y: -100.0,
                dragging: None,
                hit_zones: Vec::new(),
                slider_zones: Vec::new(),
                toast: None,
            };

            ui.detect_matching_preset();
            // Apply saved warm color temperature if non-6500K
            if ui.config.kelvin < KELVIN_MAX {
                ui.reapply_all_gamma();
            }

            Ok(ui)
        }
    }

    pub fn set_dpi(&mut self, dpi: u32) {
        self.dpi_scale = (dpi as f32 / 96.0).max(1.0);
        unsafe {
            self.rt.SetDpi(dpi as f32, dpi as f32);
        }
        self.invalidate();
    }

    pub fn resize(&mut self, _phys_w: u32, _phys_h: u32) {
        self.invalidate();
    }

    pub fn invalidate(&mut self) {
        self.render();
    }

    pub fn show_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some(msg.into());
        unsafe {
            let _ = SetTimer(self.hwnd, TOAST_TIMER_ID, 2200, None);
        }
        self.invalidate();
    }

    pub fn on_timer(&mut self, id: usize) {
        if id == TOAST_TIMER_ID {
            self.toast = None;
            self.invalidate();
        }
    }

    pub fn on_exit_cleanup(&mut self) {
        // Restore clean linear 6500K gamma on exit while preserving hardware DDC/CI values
        reset_all_gamma(self.manager.monitors());
        save_config(&self.config);
    }

    pub fn step_brightness(&mut self, delta: i32) {
        let current = if self.config.sync_all {
            self.config.master_brightness as i32
        } else {
            self.manager
                .monitors()
                .first()
                .map(|m| m.brightness as i32)
                .unwrap_or(self.config.master_brightness as i32)
        };
        let next = (current + delta).clamp(0, 100) as u32;
        self.config.master_brightness = next;
        self.manager.set_all_brightness(next);
        self.reapply_all_gamma();
        self.active_preset = None;
        save_config(&self.config);
        self.show_toast(format!("Parlaklık: %{next}"));
    }

    pub fn apply_preset(&mut self, preset: DisplayPreset) {
        let (brightness, contrast, kelvin) = preset_values(preset);
        let b = brightness.min(100);
        let c = contrast.min(100);
        let k = kelvin.clamp(KELVIN_MIN, KELVIN_MAX);

        self.config.master_brightness = b;
        self.config.master_contrast = c;
        self.config.kelvin = k;
        self.active_preset = Some(preset);

        self.manager.set_all_brightness(b);
        let ids: Vec<usize> = self.manager.monitors().iter().map(|m| m.id).collect();
        for id in ids {
            let _ = self.manager.set_contrast(id, c);
        }
        self.reapply_all_gamma();
        save_config(&self.config);

        let name = match preset {
            DisplayPreset::Daylight => "Gündüz",
            DisplayPreset::Coding => "Kodlama",
            DisplayPreset::Cinema => "Sinema",
            DisplayPreset::NightWarm => "Gece",
        };
        self.show_toast(format!("{name} modu uygulandı (%{b} · {k}K)"));
    }

    pub fn reset_gamma_only(&mut self) {
        self.config.kelvin = KELVIN_MAX;
        reset_all_gamma(self.manager.monitors());
        self.reapply_software_only_gamma();
        self.detect_matching_preset();
        save_config(&self.config);
        self.show_toast("Renk sıcaklığı 6500K olarak sıfırlandı");
    }

    pub fn toggle_startup(&mut self) {
        let next = !self.startup_enabled;
        match set_startup_enabled(next) {
            Ok(()) => {
                self.startup_enabled = next;
                self.show_toast(if next {
                    "Windows başlangıcına eklendi"
                } else {
                    "Windows başlangıcından kaldırıldı"
                });
            }
            Err(e) => self.show_toast(e),
        }
    }

    fn refresh_monitors(&mut self) {
        self.manager = MonitorManager::discover();
        self.scroll_y = 0.0;
        if self.config.kelvin < KELVIN_MAX {
            self.reapply_all_gamma();
        }
        let count = self.manager.monitors().len();
        self.show_toast(format!("{count} monitör algılandı ve güncellendi"));
    }

    fn reset_all(&mut self) {
        let def = default_config();
        self.config = def;
        let b = self.config.master_brightness.min(100);
        let c = self.config.master_contrast.min(100);
        let mon_info: Vec<(usize, bool)> = self
            .manager
            .monitors()
            .iter()
            .map(|m| (m.id, m.supports_ddcci))
            .collect();
        for (id, ddcci) in mon_info {
            let target_b = if ddcci { b } else { 100 };
            let _ = self.manager.set_brightness(id, target_b);
            let _ = self.manager.set_contrast(id, c);
        }
        reset_all_gamma(self.manager.monitors());
        self.active_preset = None;
        save_config(&self.config);
        self.show_toast("Tüm ekranlar varsayılana sıfırlandı (6500K)");
    }

    fn toggle_expand_window(&mut self) {
        self.is_expanded = !self.is_expanded;
        let (target_w, target_h) = if self.is_expanded {
            (EXPANDED_WIN_W, EXPANDED_WIN_H)
        } else {
            (DEFAULT_WIN_W, DEFAULT_WIN_H)
        };
        unsafe {
            let screen_w = GetSystemMetrics(SM_CXSCREEN);
            let screen_h = GetSystemMetrics(SM_CYSCREEN);
            let x = ((screen_w - target_w) / 2).max(16);
            let y = ((screen_h - target_h) / 2).max(16);
            let _ = SetWindowPos(
                self.hwnd,
                None,
                x,
                y,
                target_w,
                target_h,
                SWP_NOZORDER | SWP_SHOWWINDOW,
            );
        }
        self.scroll_y = 0.0;
        self.invalidate();
    }

    fn reapply_all_gamma(&self) {
        let k = self.config.kelvin.clamp(KELVIN_MIN, KELVIN_MAX);
        for m in self.manager.monitors() {
            if m.supports_ddcci {
                // Hardware DDC/CI controls backlight brightness/contrast; gamma only applies Kelvin tint
                let _ = apply_monitor_gamma_full(&m.device_name, 100, 50, k);
            } else {
                // Software gamma handles brightness, contrast AND Kelvin warmth together!
                let _ = apply_monitor_gamma_full(
                    &m.device_name,
                    m.brightness.min(100),
                    m.contrast.min(100),
                    k,
                );
            }
        }
    }

    fn reapply_software_only_gamma(&self) {
        for m in self.manager.monitors() {
            if !m.supports_ddcci && (m.brightness < 100 || m.contrast != 50) {
                let _ = apply_monitor_gamma_full(
                    &m.device_name,
                    m.brightness.min(100),
                    m.contrast.min(100),
                    KELVIN_MAX,
                );
            }
        }
    }

    fn detect_matching_preset(&mut self) {
        let presets = [
            DisplayPreset::Daylight,
            DisplayPreset::Coding,
            DisplayPreset::Cinema,
            DisplayPreset::NightWarm,
        ];
        let cur_b = self
            .manager
            .monitors()
            .first()
            .map(|m| m.brightness)
            .unwrap_or(self.config.master_brightness);
        for p in presets {
            let (b, _c, k) = preset_values(p);
            if cur_b.abs_diff(b) <= 2 && self.config.kelvin.abs_diff(k) <= 60 {
                self.active_preset = Some(p);
                return;
            }
        }
        self.active_preset = None;
    }

    fn apply_slider_at(&mut self, zone: SliderHitZone, dip_x: f32) {
        let t = ((dip_x - zone.track.x) / zone.track.w.max(1.0)).clamp(0.0, 1.0);
        match zone.kind {
            SliderKind::Brightness(id) => {
                let pct = (t * 100.0).round() as u32;
                let prev = self
                    .manager
                    .monitors()
                    .iter()
                    .find(|m| m.id == id)
                    .map(|m| m.brightness)
                    .unwrap_or(self.config.master_brightness);
                if pct == prev && !self.config.sync_all {
                    return;
                }
                if self.config.sync_all && pct == self.config.master_brightness && pct == prev {
                    return;
                }
                self.config.master_brightness = pct;
                if self.config.sync_all {
                    self.manager.set_all_brightness(pct);
                    self.reapply_all_gamma();
                } else {
                    let _ = self.manager.set_brightness(id, pct);
                    if let Some(m) = self.manager.monitors().iter().find(|m| m.id == id) {
                        let k = self.config.kelvin.clamp(KELVIN_MIN, KELVIN_MAX);
                        let gamma_b = if m.supports_ddcci { 100 } else { pct };
                        let gamma_c = if m.supports_ddcci { 50 } else { m.contrast };
                        let _ = apply_monitor_gamma_full(&m.device_name, gamma_b, gamma_c, k);
                    }
                }
                self.active_preset = None;
                self.invalidate();
            }
            SliderKind::Contrast(id) => {
                let pct = (t * 100.0).round() as u32;
                let prev = self
                    .manager
                    .monitors()
                    .iter()
                    .find(|m| m.id == id)
                    .map(|m| m.contrast)
                    .unwrap_or(self.config.master_contrast);
                if pct == prev && !self.config.sync_all {
                    return;
                }
                if self.config.sync_all && pct == self.config.master_contrast && pct == prev {
                    return;
                }
                self.config.master_contrast = pct;
                if self.config.sync_all {
                    let ids: Vec<usize> = self.manager.monitors().iter().map(|m| m.id).collect();
                    for mid in ids {
                        let _ = self.manager.set_contrast(mid, pct);
                    }
                } else {
                    let _ = self.manager.set_contrast(id, pct);
                }
                self.active_preset = None;
                self.invalidate();
            }
            SliderKind::Kelvin => {
                let raw = KELVIN_MIN as f32 + t * (KELVIN_MAX - KELVIN_MIN) as f32;
                let snapped = (((raw / 50.0).round() as u32) * 50).clamp(KELVIN_MIN, KELVIN_MAX);
                if snapped == self.config.kelvin {
                    return;
                }
                self.config.kelvin = snapped;
                if snapped >= KELVIN_MAX {
                    reset_all_gamma(self.manager.monitors());
                    self.reapply_software_only_gamma();
                } else {
                    self.reapply_all_gamma();
                }
                self.active_preset = None;
                self.invalidate();
            }
        }
    }

    pub fn on_mouse_move(&mut self, phys_x: i32, phys_y: i32) {
        self.mouse_x = phys_x as f32 / self.dpi_scale;
        self.mouse_y = phys_y as f32 / self.dpi_scale;
        if let Some(zone) = self.dragging {
            self.apply_slider_at(zone, self.mouse_x);
        } else {
            self.invalidate();
        }
    }

    pub fn on_lbutton_down(&mut self, phys_x: i32, phys_y: i32) {
        let x = phys_x as f32 / self.dpi_scale;
        let y = phys_y as f32 / self.dpi_scale;
        self.mouse_x = x;
        self.mouse_y = y;

        // 1. Check sliders first for immediate drag capture
        for zone in self.slider_zones.iter().rev().copied() {
            if zone.hit.contains(x, y) {
                self.dragging = Some(zone);
                unsafe {
                    SetCapture(self.hwnd);
                }
                self.apply_slider_at(zone, x);
                return;
            }
        }

        // 2. Check interactive hit zones (top-most first)
        let action = self
            .hit_zones
            .iter()
            .rev()
            .find(|hz| hz.rect.contains(x, y))
            .map(|hz| hz.action);

        let Some(action) = action else {
            return;
        };

        match action {
            HitAction::DragTitleBar => unsafe {
                let _ = ReleaseCapture();
                let _ = SendMessageW(
                    self.hwnd,
                    WM_NCLBUTTONDOWN,
                    windows::Win32::Foundation::WPARAM(HTCAPTION as usize),
                    windows::Win32::Foundation::LPARAM(0),
                );
            },
            HitAction::HideToTray => unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            },
            HitAction::ToggleExpand => self.toggle_expand_window(),
            HitAction::ExitApp => unsafe {
                let _ = DestroyWindow(self.hwnd);
            },
            HitAction::ToggleSync => {
                self.config.sync_all = !self.config.sync_all;
                save_config(&self.config);
                self.show_toast(if self.config.sync_all {
                    "Çoklu monitör senkronizasyonu AÇIK"
                } else {
                    "Çoklu monitör senkronizasyonu KAPALI (Bağımsız)"
                });
            }
            HitAction::ApplyPreset(p) => self.apply_preset(p),
            HitAction::RefreshMonitors => self.refresh_monitors(),
            HitAction::ResetAll => self.reset_all(),
            HitAction::ToggleStartup => self.toggle_startup(),
        }
    }

    pub fn on_lbutton_up(&mut self, phys_x: i32, phys_y: i32) {
        self.mouse_x = phys_x as f32 / self.dpi_scale;
        self.mouse_y = phys_y as f32 / self.dpi_scale;
        if self.dragging.take().is_some() {
            unsafe {
                let _ = ReleaseCapture();
            }
            save_config(&self.config);
            self.invalidate();
        }
    }

    pub fn on_capture_lost(&mut self) {
        self.dragging = None;
    }

    pub fn on_mouse_wheel(&mut self, delta: i16) {
        if self.max_scroll <= 0.0 {
            return;
        }
        if self.monitors_viewport.contains(self.mouse_x, self.mouse_y) {
            let step = -(delta as f32 / 120.0) * 44.0;
            self.scroll_y = (self.scroll_y + step).clamp(0.0, self.max_scroll);
            self.invalidate();
        }
    }

    fn ensure_backbuffer(&mut self, w: i32, h: i32) -> bool {
        if w <= 0 || h <= 0 {
            return false;
        }
        if !self.mem_dc.is_invalid() && self.dib_w == w && self.dib_h == h {
            return true;
        }
        unsafe {
            if !self.dib_bm.is_invalid() {
                let _ = DeleteObject(self.dib_bm);
                self.dib_bm = HBITMAP::default();
            }
            if !self.mem_dc.is_invalid() {
                let _ = DeleteDC(self.mem_dc);
                self.mem_dc = HDC::default();
            }

            let screen_dc = GetDC(None);
            let mem_dc = CreateCompatibleDC(screen_dc);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                bmiColors: [Default::default(); 1],
            };
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let Ok(dib_bm) = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                let _ = DeleteDC(mem_dc);
                ReleaseDC(None, screen_dc);
                return false;
            };
            ReleaseDC(None, screen_dc);
            SelectObject(mem_dc, dib_bm);
            self.mem_dc = mem_dc;
            self.dib_bm = dib_bm;
            self.dib_w = w;
            self.dib_h = h;
            true
        }
    }

    pub fn render(&mut self) {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        let phys_w = (rc.right - rc.left).max(1);
        let phys_h = (rc.bottom - rc.top).max(1);
        if !self.ensure_backbuffer(phys_w, phys_h) {
            return;
        }

        self.hit_zones.clear();
        self.slider_zones.clear();

        let rt = self.rt.clone();
        let w = phys_w as f32 / self.dpi_scale;
        let h = phys_h as f32 / self.dpi_scale;

        unsafe {
            let bind_rc = RECT {
                left: 0,
                top: 0,
                right: phys_w,
                bottom: phys_h,
            };
            if rt.BindDC(self.mem_dc, &bind_rc).is_err() {
                return;
            }
            rt.SetDpi(self.dpi_scale * 96.0, self.dpi_scale * 96.0);
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

            rt.BeginDraw();

            // Transparent outer canvas for crisp rounded corners
            rt.Clear(Some(&color(0.0, 0.0, 0.0, 0.0)));

            // 1) Main Dark Neumorphism window chassis
            let win_rect = RectF::new(1.0, 1.0, w - 2.0, h - 2.0);
            draw_linear_rounded(
                &rt,
                win_rect,
                18.0,
                color(0.112, 0.125, 0.162, 0.99),
                color(0.078, 0.088, 0.118, 0.99),
            );
            // Soft warm & cool ambient glows tucked neatly inside the dark surface
            draw_ambient_glow(
                &rt,
                w * 0.18,
                80.0,
                190.0,
                color(0.98, 0.68, 0.18, 0.065),
            );
            draw_ambient_glow(
                &rt,
                w * 0.84,
                100.0,
                180.0,
                color(0.16, 0.65, 0.98, 0.055),
            );
            // Crisp dark-neumorphic bevel border
            if let Ok(rim) = solid(&rt, color(1.0, 1.0, 1.0, 0.085)) {
                rt.DrawRoundedRectangle(&win_rect.to_rounded(18.0), &rim, 1.2, None);
            }

            // 2) Header (brand + monitor count + macOS buttons)
            self.draw_header(&rt, w);

            // Layout vertical budget
            let content_w = w - PAD_X * 2.0;
            let mut y = HEADER_H + 10.0;

            // 3) Sync Toolbar Strip
            self.draw_sync_bar(&rt, PAD_X, y, content_w);
            y += 46.0;

            // Compute fixed heights for bottom sections so monitor list adapts cleanly on resize/expand
            let footer_y = h - FOOTER_H;
            let actions_h = 44.0;
            let actions_y = footer_y - actions_h - 10.0;
            let presets_h = 84.0;
            let presets_y = actions_y - presets_h - 14.0;
            let kelvin_h = 104.0;
            let kelvin_y = presets_y - kelvin_h - 14.0;

            let monitors_h = (kelvin_y - y - 14.0).max(120.0);
            self.monitors_viewport = RectF::new(PAD_X, y, content_w, monitors_h);

            // 4) Monitor Sliders Section (clipped scrollable viewport)
            self.draw_monitors_section(&rt, self.monitors_viewport);

            // 5) Night Warmth (2700K-6500K) Card
            self.draw_kelvin_card(&rt, RectF::new(PAD_X, kelvin_y, content_w, kelvin_h));

            // 6) 4 Tactile Preset Cards (Gündüz / Kodlama / Sinema / Gece)
            self.draw_presets_row(&rt, RectF::new(PAD_X, presets_y, content_w, presets_h));

            // 7) Action Buttons Row (Monitörleri Yenile / Sıfırla / Windows ile Başlat)
            self.draw_actions_row(&rt, RectF::new(PAD_X, actions_y, content_w, actions_h));

            // 8) Footer Hotkey Hints
            self.draw_footer(&rt, w, footer_y);

            // 9) Toast Overlay
            if let Some(ref msg) = self.toast.clone() {
                let tw = (msg.chars().count() as f32 * 7.4 + 42.0).clamp(190.0, 460.0);
                let th = 34.0;
                let tr = RectF::new((w - tw) * 0.5, footer_y - th - 14.0, tw, th);
                draw_neu_card(&rt, tr, 12.0, Some(color(0.96, 0.72, 0.24, 0.55)), true);
                draw_text(
                    &rt,
                    &self.fmt_small_center,
                    msg,
                    tr,
                    color(0.98, 0.96, 0.90, 1.0),
                );
            }

            if rt.EndDraw(None, None).is_ok() {
                let pt_src = POINT { x: 0, y: 0 };
                let size = SIZE {
                    cx: phys_w,
                    cy: phys_h,
                };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                let _ = UpdateLayeredWindow(
                    self.hwnd,
                    None,
                    None,
                    Some(&size),
                    self.mem_dc,
                    Some(&pt_src),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                );
            }
        }
    }

    unsafe fn draw_header(&mut self, rt: &ID2D1DCRenderTarget, w: f32) {
        let hdr = RectF::new(0.0, 0.0, w, HEADER_H);
        self.hit_zones.push(HitZone {
            rect: hdr,
            action: HitAction::DragTitleBar,
        });

        // Subtle recessed divider below header
        if let Ok(sep_dark) = solid(rt, color(0.03, 0.04, 0.06, 0.85)) {
            rt.DrawLine(
                D2D_POINT_2F {
                    x: PAD_X,
                    y: HEADER_H,
                },
                D2D_POINT_2F {
                    x: w - PAD_X,
                    y: HEADER_H,
                },
                &sep_dark,
                1.0,
                None,
            );
        }
        if let Ok(sep_light) = solid(rt, color(1.0, 1.0, 1.0, 0.05)) {
            rt.DrawLine(
                D2D_POINT_2F {
                    x: PAD_X,
                    y: HEADER_H + 1.0,
                },
                D2D_POINT_2F {
                    x: w - PAD_X,
                    y: HEADER_H + 1.0,
                },
                &sep_light,
                1.0,
                None,
            );
        }

        // Brand Sun/Moon Neumorphic Emblem
        let badge = RectF::new(PAD_X, 14.0, 36.0, 36.0);
        draw_neu_card(rt, badge, 11.0, Some(color(0.98, 0.72, 0.22, 0.40)), false);
        // Inner warm sun orb + cool crescent accent
        let cx = badge.x + 18.0;
        let cy = badge.y + 18.0;
        draw_ambient_glow(rt, cx, cy, 15.0, color(0.98, 0.72, 0.22, 0.35));
        if let Ok(sun_b) = solid(rt, color(0.99, 0.76, 0.24, 1.0)) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: cx - 1.5, y: cy },
                    radiusX: 7.5,
                    radiusY: 7.5,
                },
                &sun_b,
            );
        }
        if let Ok(moon_cut) = solid(rt, color(0.11, 0.13, 0.18, 1.0)) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: cx + 3.5,
                        y: cy - 1.5,
                    },
                    radiusX: 5.4,
                    radiusY: 5.4,
                },
                &moon_cut,
            );
        }

        // Title + Subtitle
        draw_text(
            rt,
            &self.fmt_title,
            "LumenDeck",
            RectF::new(PAD_X + 46.0, 11.0, 140.0, 24.0),
            color(0.96, 0.97, 1.0, 1.0),
        );
        draw_text(
            rt,
            &self.fmt_subtitle,
            "Çoklu Monitör Donanım Parlaklık & Gece Sıcaklığı",
            RectF::new(PAD_X + 46.0, 36.0, 340.0, 18.0),
            color(0.58, 0.64, 0.76, 1.0),
        );

        // Detected monitor count pill
        let mon_count = self.manager.monitors().len();
        let pill_txt = format!("{mon_count} Ekran");
        let pill = RectF::new(PAD_X + 162.0, 15.0, 74.0, 20.0);
        draw_neu_well(rt, pill, 10.0);
        draw_text(
            rt,
            &self.fmt_badge_center,
            &pill_txt,
            pill,
            color(0.45, 0.82, 0.98, 1.0),
        );

        // Top-right macOS-colored window buttons: Yellow (−), Green (□), Red (×)
        let btn_y = 22.0;
        let btn_d = 18.0;
        let gap = 12.0;
        let red_x = w - PAD_X - btn_d;
        let green_x = red_x - btn_d - gap;
        let yellow_x = green_x - btn_d - gap;

        self.draw_mac_button(
            rt,
            RectF::new(yellow_x, btn_y, btn_d, btn_d),
            color(0.99, 0.74, 0.18, 1.0),
            MacSymbol::Minus,
            HitAction::HideToTray,
        );
        self.draw_mac_button(
            rt,
            RectF::new(green_x, btn_y, btn_d, btn_d),
            color(0.16, 0.78, 0.25, 1.0),
            MacSymbol::Square,
            HitAction::ToggleExpand,
        );
        self.draw_mac_button(
            rt,
            RectF::new(red_x, btn_y, btn_d, btn_d),
            color(1.0, 0.37, 0.34, 1.0),
            MacSymbol::Cross,
            HitAction::ExitApp,
        );
    }

    unsafe fn draw_mac_button(
        &mut self,
        rt: &ID2D1DCRenderTarget,
        r: RectF,
        fill: D2D1_COLOR_F,
        sym: MacSymbol,
        action: HitAction,
    ) {
        let hit = RectF::new(r.x - 4.0, r.y - 4.0, r.w + 8.0, r.h + 8.0);
        let hovered = hit.contains(self.mouse_x, self.mouse_y);
        self.hit_zones.push(HitZone { rect: hit, action });

        let cx = r.x + r.w * 0.5;
        let cy = r.y + r.h * 0.5;
        let rad = r.w * 0.5;

        if hovered {
            draw_ambient_glow(rt, cx, cy, rad + 7.0, color(fill.r, fill.g, fill.b, 0.45));
        }

        // Subtle neumorphic shadow under circular button
        if let Ok(sh) = solid(rt, color(0.02, 0.03, 0.05, 0.75)) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: cx + 1.5,
                        y: cy + 2.0,
                    },
                    radiusX: rad,
                    radiusY: rad,
                },
                &sh,
            );
        }

        if let Ok(b) = solid(rt, fill) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: cx, y: cy },
                    radiusX: rad,
                    radiusY: rad,
                },
                &b,
            );
        }

        // Crisp dark glyph inside the macOS pill (always legible, slightly brighter on hover)
        let glyph_alpha = if hovered { 0.92 } else { 0.65 };
        if let Ok(gb) = solid(rt, color(0.12, 0.08, 0.04, glyph_alpha)) {
            match sym {
                MacSymbol::Minus => {
                    rt.DrawLine(
                        D2D_POINT_2F { x: cx - 4.2, y: cy },
                        D2D_POINT_2F { x: cx + 4.2, y: cy },
                        &gb,
                        1.8,
                        None,
                    );
                }
                MacSymbol::Square => {
                    let sq = RectF::new(cx - 3.6, cy - 3.6, 7.2, 7.2);
                    rt.DrawRectangle(&sq.to_d2d(), &gb, 1.6, None);
                }
                MacSymbol::Cross => {
                    rt.DrawLine(
                        D2D_POINT_2F {
                            x: cx - 3.6,
                            y: cy - 3.6,
                        },
                        D2D_POINT_2F {
                            x: cx + 3.6,
                            y: cy + 3.6,
                        },
                        &gb,
                        1.8,
                        None,
                    );
                    rt.DrawLine(
                        D2D_POINT_2F {
                            x: cx + 3.6,
                            y: cy - 3.6,
                        },
                        D2D_POINT_2F {
                            x: cx - 3.6,
                            y: cy + 3.6,
                        },
                        &gb,
                        1.8,
                        None,
                    );
                }
            }
        }
    }

    unsafe fn draw_sync_bar(&mut self, rt: &ID2D1DCRenderTarget, x: f32, y: f32, w: f32) {
        let bar = RectF::new(x, y, w, 38.0);
        let hovered = bar.contains(self.mouse_x, self.mouse_y);
        let active = self.config.sync_all;
        let accent = if active {
            Some(color(0.98, 0.72, 0.22, if hovered { 0.55 } else { 0.35 }))
        } else if hovered {
            Some(color(1.0, 1.0, 1.0, 0.16))
        } else {
            None
        };
        draw_neu_card(rt, bar, 12.0, accent, false);
        self.hit_zones.push(HitZone {
            rect: bar,
            action: HitAction::ToggleSync,
        });

        // Status dot
        let dot_color = if active {
            color(0.99, 0.75, 0.24, 1.0)
        } else {
            color(0.42, 0.47, 0.58, 1.0)
        };
        if active {
            draw_ambient_glow(
                rt,
                bar.x + 20.0,
                bar.y + 19.0,
                10.0,
                color(0.99, 0.75, 0.24, 0.45),
            );
        }
        if let Ok(db) = solid(rt, dot_color) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: bar.x + 20.0,
                        y: bar.y + 19.0,
                    },
                    radiusX: 4.5,
                    radiusY: 4.5,
                },
                &db,
            );
        }

        draw_text(
            rt,
            &self.fmt_section,
            "Bağlı Çoklu Monitör Senkronizasyonu",
            RectF::new(bar.x + 34.0, bar.y + 9.0, 290.0, 20.0),
            color(0.92, 0.94, 0.98, 1.0),
        );

        let desc = if active {
            "Tüm ekranlar birlikte ayarlanır"
        } else {
            "Her ekran bağımsız kontrol edilir"
        };
        draw_text(
            rt,
            &self.fmt_small,
            desc,
            RectF::new(bar.x + 318.0, bar.y + 10.0, 250.0, 18.0),
            color(0.56, 0.62, 0.74, 1.0),
        );

        // Tactile neumorphic toggle pill on the right
        let sw_w = 48.0;
        let sw_h = 22.0;
        let sw = RectF::new(bar.right() - sw_w - 14.0, bar.y + 8.0, sw_w, sw_h);
        draw_neu_well(rt, sw, 11.0);
        if active {
            draw_linear_rounded(
                rt,
                RectF::new(sw.x + 1.5, sw.y + 1.5, sw.w - 3.0, sw.h - 3.0),
                9.5,
                color(0.95, 0.62, 0.12, 0.85),
                color(0.99, 0.80, 0.28, 0.90),
            );
        }
        let knob_cx = if active {
            sw.right() - 11.0
        } else {
            sw.x + 11.0
        };
        let knob_cy = sw.y + sw.h * 0.5;
        if let Ok(kb) = solid(rt, color(0.96, 0.97, 1.0, 1.0)) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: knob_cx,
                        y: knob_cy,
                    },
                    radiusX: 7.5,
                    radiusY: 7.5,
                },
                &kb,
            );
        }
    }

    unsafe fn draw_monitors_section(&mut self, rt: &ID2D1DCRenderTarget, vp: RectF) {
        let monitors = self.manager.monitors().to_vec();
        if monitors.is_empty() {
            draw_neu_card(rt, vp, 14.0, None, false);
            draw_text(
                rt,
                &self.fmt_body_bold,
                "Ekran algılanamadı — \"Monitörleri Yenile\" düğmesine tıklayın.",
                vp,
                color(0.66, 0.72, 0.84, 1.0),
            );
            self.max_scroll = 0.0;
            return;
        }

        let card_h = 122.0;
        let card_gap = 12.0;
        let total_h =
            monitors.len() as f32 * card_h + (monitors.len().saturating_sub(1) as f32) * card_gap;
        self.max_scroll = (total_h - vp.h).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll);

        rt.PushAxisAlignedClip(&vp.to_d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

        let card_w = if self.max_scroll > 0.0 {
            vp.w - 10.0
        } else {
            vp.w
        };

        for (idx, m) in monitors.iter().enumerate() {
            let cy = vp.y + idx as f32 * (card_h + card_gap) - self.scroll_y;
            let card = RectF::new(vp.x, cy, card_w, card_h);
            if card.bottom() < vp.y - 4.0 || card.y > vp.bottom() + 4.0 {
                continue;
            }

            let is_dragging_this = matches!(
                self.dragging.map(|d| d.kind),
                Some(SliderKind::Brightness(id) | SliderKind::Contrast(id)) if id == m.id
            );
            let card_accent = if is_dragging_this {
                Some(color(0.98, 0.74, 0.22, 0.45))
            } else {
                None
            };
            draw_neu_card(rt, card, 14.0, card_accent, false);

            // Monitor index badge (#1, #2...)
            let idx_pill = RectF::new(card.x + 14.0, card.y + 12.0, 28.0, 22.0);
            draw_neu_well(rt, idx_pill, 7.0);
            draw_text(
                rt,
                &self.fmt_badge_center,
                &format!("#{}", idx + 1),
                idx_pill,
                color(0.98, 0.78, 0.30, 1.0),
            );

            // Monitor name
            let title_x = card.x + 50.0;
            let badges_w = if m.is_primary { 215.0 } else { 135.0 };
            let title_w = (card.w - 64.0 - badges_w).max(120.0);
            draw_text(
                rt,
                &self.fmt_body_bold,
                &m.name,
                RectF::new(title_x, card.y + 12.0, title_w, 22.0),
                color(0.95, 0.97, 1.0, 1.0),
            );

            // Primary badge
            let mut badge_right = card.right() - 14.0;

            // DDC/CI vs Software Gamma badge
            let mode_w = 122.0;
            let mode_rect = RectF::new(badge_right - mode_w, card.y + 12.0, mode_w, 22.0);
            let (mode_txt, mode_bg, mode_fg, mode_border) = if m.supports_ddcci {
                (
                    "● DDC/CI Donanım",
                    color(0.06, 0.26, 0.22, 0.90),
                    color(0.32, 0.94, 0.72, 1.0),
                    color(0.20, 0.85, 0.62, 0.45),
                )
            } else {
                (
                    "● Yazılım Gamma",
                    color(0.24, 0.16, 0.30, 0.90),
                    color(0.84, 0.66, 0.99, 1.0),
                    color(0.72, 0.48, 0.96, 0.45),
                )
            };
            if let Ok(bg) = solid(rt, mode_bg) {
                rt.FillRoundedRectangle(&mode_rect.to_rounded(11.0), &bg);
            }
            if let Ok(bd) = solid(rt, mode_border) {
                rt.DrawRoundedRectangle(&mode_rect.to_rounded(11.0), &bd, 1.0, None);
            }
            draw_text(rt, &self.fmt_badge_center, mode_txt, mode_rect, mode_fg);
            badge_right = mode_rect.x - 8.0;

            if m.is_primary {
                let prim_w = 76.0;
                let prim_rect = RectF::new(badge_right - prim_w, card.y + 12.0, prim_w, 22.0);
                if let Ok(bg) = solid(rt, color(0.10, 0.20, 0.32, 0.90)) {
                    rt.FillRoundedRectangle(&prim_rect.to_rounded(11.0), &bg);
                }
                if let Ok(bd) = solid(rt, color(0.26, 0.64, 0.98, 0.45)) {
                    rt.DrawRoundedRectangle(&prim_rect.to_rounded(11.0), &bd, 1.0, None);
                }
                draw_text(
                    rt,
                    &self.fmt_badge_center,
                    "Ana Ekran",
                    prim_rect,
                    color(0.56, 0.84, 1.0, 1.0),
                );
            }

            // Brightness slider row
            let label_x = card.x + 16.0;
            let track_x = card.x + 114.0;
            let val_w = 50.0;
            let track_w = (card.right() - 16.0 - val_w - 14.0 - track_x).max(120.0);

            let br_y = card.y + 52.0;
            draw_text(
                rt,
                &self.fmt_body,
                "Parlaklık",
                RectF::new(label_x, br_y - 4.0, 92.0, 22.0),
                color(0.84, 0.87, 0.94, 1.0),
            );
            let br_track = RectF::new(track_x, br_y + 2.0, track_w, 10.0);
            let br_t = (m.brightness.min(100) as f32) / 100.0;
            self.draw_glowing_slider(
                rt,
                br_track,
                br_t,
                SliderKind::Brightness(m.id),
                color(0.95, 0.56, 0.08, 1.0),
                color(0.99, 0.88, 0.30, 1.0),
                color(0.99, 0.78, 0.24, 1.0),
                vp,
            );
            draw_text(
                rt,
                &self.fmt_value_right,
                &format!("{}%", m.brightness.min(100)),
                RectF::new(card.right() - 16.0 - val_w, br_y - 4.0, val_w, 22.0),
                color(0.99, 0.84, 0.42, 1.0),
            );

            // Contrast slider row
            let ct_y = card.y + 88.0;
            draw_text(
                rt,
                &self.fmt_body,
                "Kontrast",
                RectF::new(label_x, ct_y - 4.0, 92.0, 22.0),
                color(0.76, 0.82, 0.90, 1.0),
            );
            let ct_track = RectF::new(track_x, ct_y + 2.0, track_w, 10.0);
            let ct_t = (m.contrast.min(100) as f32) / 100.0;
            self.draw_glowing_slider(
                rt,
                ct_track,
                ct_t,
                SliderKind::Contrast(m.id),
                color(0.06, 0.52, 0.88, 1.0),
                color(0.40, 0.90, 0.99, 1.0),
                color(0.30, 0.82, 0.98, 1.0),
                vp,
            );
            draw_text(
                rt,
                &self.fmt_value_right,
                &format!("{}%", m.contrast.min(100)),
                RectF::new(card.right() - 16.0 - val_w, ct_y - 4.0, val_w, 22.0),
                color(0.56, 0.88, 1.0, 1.0),
            );
        }

        // Scrollbar indicator if overflowing
        if self.max_scroll > 0.0 {
            let sb_track = RectF::new(vp.right() - 5.0, vp.y + 4.0, 4.0, vp.h - 8.0);
            if let Ok(tb) = solid(rt, color(1.0, 1.0, 1.0, 0.06)) {
                rt.FillRoundedRectangle(&sb_track.to_rounded(2.0), &tb);
            }
            let ratio = (vp.h / (vp.h + self.max_scroll)).clamp(0.18, 1.0);
            let thumb_h = sb_track.h * ratio;
            let thumb_y = sb_track.y + (sb_track.h - thumb_h) * (self.scroll_y / self.max_scroll);
            let sb_thumb = RectF::new(sb_track.x, thumb_y, 4.0, thumb_h);
            if let Ok(hb) = solid(rt, color(0.98, 0.74, 0.24, 0.55)) {
                rt.FillRoundedRectangle(&sb_thumb.to_rounded(2.0), &hb);
            }
        }

        rt.PopAxisAlignedClip();
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_glowing_slider(
        &mut self,
        rt: &ID2D1DCRenderTarget,
        track: RectF,
        t: f32,
        kind: SliderKind,
        grad_start: D2D1_COLOR_F,
        grad_end: D2D1_COLOR_F,
        glow_col: D2D1_COLOR_F,
        clip_bounds: RectF,
    ) {
        let hit = RectF::new(
            track.x - 8.0,
            (track.y - 10.0).max(clip_bounds.y),
            track.w + 16.0,
            (track.h + 20.0).min(clip_bounds.bottom() - (track.y - 10.0).max(clip_bounds.y)),
        );
        let hovered = hit.contains(self.mouse_x, self.mouse_y)
            || self.dragging.map(|d| d.kind) == Some(kind);
        self.slider_zones.push(SliderHitZone { track, hit, kind });

        // Recessed neumorphic groove
        draw_neu_well(rt, track, 5.0);

        // Glowing active fill
        let fill_w = (track.w * t.clamp(0.0, 1.0)).max(0.0);
        if fill_w > 2.0 {
            let fill_rect = RectF::new(track.x, track.y, fill_w, track.h);
            draw_horizontal_gradient_rounded(rt, fill_rect, 5.0, grad_start, grad_end);
        }

        // Thumb with ambient glow + tactile raised cap
        let thumb_x = track.x + fill_w;
        let thumb_y = track.y + track.h * 0.5;
        let glow_r = if hovered { 18.0 } else { 13.0 };
        draw_ambient_glow(
            rt,
            thumb_x,
            thumb_y,
            glow_r,
            color(glow_col.r, glow_col.g, glow_col.b, if hovered { 0.55 } else { 0.34 }),
        );

        let thumb_r = if hovered { 9.5 } else { 8.5 };
        if let Ok(sh) = solid(rt, color(0.02, 0.03, 0.05, 0.80)) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: thumb_x + 1.5,
                        y: thumb_y + 2.0,
                    },
                    radiusX: thumb_r,
                    radiusY: thumb_r,
                },
                &sh,
            );
        }
        if let Ok(outer) = solid(rt, color(0.95, 0.97, 1.0, 1.0)) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: thumb_x,
                        y: thumb_y,
                    },
                    radiusX: thumb_r,
                    radiusY: thumb_r,
                },
                &outer,
            );
        }
        if let Ok(core) = solid(rt, glow_col) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: thumb_x,
                        y: thumb_y,
                    },
                    radiusX: 4.0,
                    radiusY: 4.0,
                },
                &core,
            );
        }
    }

    unsafe fn draw_kelvin_card(&mut self, rt: &ID2D1DCRenderTarget, card: RectF) {
        let is_drag = self.dragging.map(|d| d.kind) == Some(SliderKind::Kelvin);
        let k = self.config.kelvin.clamp(KELVIN_MIN, KELVIN_MAX);
        let (kr, kg, kb) = kelvin_to_rgb_multipliers(k);
        let k_col = color(kr.clamp(0.3, 1.0), kg.clamp(0.3, 1.0), kb.clamp(0.3, 1.0), 1.0);

        let accent = if is_drag || k < KELVIN_MAX {
            Some(color(k_col.r, k_col.g, k_col.b, if is_drag { 0.55 } else { 0.30 }))
        } else {
            None
        };
        draw_neu_card(rt, card, 14.0, accent, false);

        // Header row inside Kelvin card
        draw_text(
            rt,
            &self.fmt_section,
            "Gece Sıcaklığı (Renk Sıcaklığı)",
            RectF::new(card.x + 16.0, card.y + 12.0, 260.0, 22.0),
            color(0.94, 0.95, 0.99, 1.0),
        );

        let desc = match k {
            ..=3000 => "Mum Işığı",
            3001..=3800 => "Gece Sıcaklığı",
            3801..=4800 => "Ilık Beyaz",
            4801..=5800 => "Dengeli",
            _ => "Gün Işığı",
        };
        let badge_txt = format!("{k}K  ·  {desc}");
        let badge_w = 170.0;
        let badge = RectF::new(card.right() - badge_w - 16.0, card.y + 11.0, badge_w, 24.0);
        draw_neu_well(rt, badge, 12.0);
        draw_text(rt, &self.fmt_badge_center, &badge_txt, badge, k_col);

        // Amber-to-daylight gradient slider track
        let track = RectF::new(card.x + 18.0, card.y + 52.0, card.w - 36.0, 12.0);
        let hit = RectF::new(track.x - 8.0, track.y - 12.0, track.w + 16.0, track.h + 24.0);
        let hovered = hit.contains(self.mouse_x, self.mouse_y) || is_drag;
        self.slider_zones.push(SliderHitZone {
            track,
            hit,
            kind: SliderKind::Kelvin,
        });

        draw_neu_well(rt, track, 6.0);
        draw_kelvin_spectrum_bar(
            rt,
            RectF::new(track.x + 1.0, track.y + 1.0, track.w - 2.0, track.h - 2.0),
            5.0,
        );

        let t = (k - KELVIN_MIN) as f32 / (KELVIN_MAX - KELVIN_MIN) as f32;
        let thumb_x = track.x + track.w * t.clamp(0.0, 1.0);
        let thumb_y = track.y + track.h * 0.5;

        draw_ambient_glow(
            rt,
            thumb_x,
            thumb_y,
            if hovered { 20.0 } else { 15.0 },
            color(k_col.r, k_col.g, k_col.b, if hovered { 0.60 } else { 0.38 }),
        );
        let tr = if hovered { 10.5 } else { 9.5 };
        if let Ok(sh) = solid(rt, color(0.02, 0.03, 0.05, 0.85)) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: thumb_x + 1.5,
                        y: thumb_y + 2.0,
                    },
                    radiusX: tr,
                    radiusY: tr,
                },
                &sh,
            );
        }
        if let Ok(outer) = solid(rt, color(0.97, 0.98, 1.0, 1.0)) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: thumb_x,
                        y: thumb_y,
                    },
                    radiusX: tr,
                    radiusY: tr,
                },
                &outer,
            );
        }
        if let Ok(inner) = solid(rt, k_col) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: thumb_x,
                        y: thumb_y,
                    },
                    radiusX: 5.0,
                    radiusY: 5.0,
                },
                &inner,
            );
        }

        // Kelvin scale labels
        let tick_y = card.y + 74.0;
        let ticks = [
            (0.0_f32, "2700K Gece", DWRITE_TEXT_ALIGNMENT_LEADING),
            (0.34, "4000K Ilık", DWRITE_TEXT_ALIGNMENT_CENTER),
            (0.67, "5200K Nötr", DWRITE_TEXT_ALIGNMENT_CENTER),
            (1.0, "6500K Gün Işığı", DWRITE_TEXT_ALIGNMENT_TRAILING),
        ];
        for (pos, label, align) in ticks {
            let tx = match align {
                x if x == DWRITE_TEXT_ALIGNMENT_LEADING => track.x,
                x if x == DWRITE_TEXT_ALIGNMENT_TRAILING => track.right() - 105.0,
                _ => track.x + track.w * pos - 50.0,
            };
            let fmt = if align == DWRITE_TEXT_ALIGNMENT_LEADING {
                &self.fmt_small
            } else {
                &self.fmt_small_center
            };
            draw_text(
                rt,
                fmt,
                label,
                RectF::new(tx, tick_y, 105.0, 18.0),
                color(0.54, 0.60, 0.72, 1.0),
            );
        }
    }

    unsafe fn draw_presets_row(&mut self, rt: &ID2D1DCRenderTarget, row: RectF) {
        let presets = [
            (
                DisplayPreset::Daylight,
                "Gündüz",
                color(0.99, 0.80, 0.28, 1.0),
                PresetGlyph::Sun,
            ),
            (
                DisplayPreset::Coding,
                "Kodlama",
                color(0.34, 0.82, 0.99, 1.0),
                PresetGlyph::Code,
            ),
            (
                DisplayPreset::Cinema,
                "Sinema",
                color(0.68, 0.52, 0.99, 1.0),
                PresetGlyph::Cinema,
            ),
            (
                DisplayPreset::NightWarm,
                "Gece",
                color(0.99, 0.54, 0.22, 1.0),
                PresetGlyph::Moon,
            ),
        ];

        let gap = 12.0;
        let card_w = (row.w - gap * 3.0) / 4.0;

        for (i, (preset, label, col, glyph)) in presets.iter().enumerate() {
            let cx = row.x + i as f32 * (card_w + gap);
            let card = RectF::new(cx, row.y, card_w, row.h);
            let hovered = card.contains(self.mouse_x, self.mouse_y);
            let selected = self.active_preset == Some(*preset);

            let accent = if selected {
                Some(color(col.r, col.g, col.b, 0.72))
            } else if hovered {
                Some(color(col.r, col.g, col.b, 0.35))
            } else {
                None
            };
            draw_neu_card(rt, card, 14.0, accent, selected);
            self.hit_zones.push(HitZone {
                rect: card,
                action: HitAction::ApplyPreset(*preset),
            });

            // Subtle top glow inside card
            let icon_cx = card.x + card.w * 0.5;
            let icon_cy = card.y + 24.0;
            draw_ambient_glow(
                rt,
                icon_cx,
                icon_cy,
                if selected || hovered { 22.0 } else { 16.0 },
                color(col.r, col.g, col.b, if selected { 0.30 } else { 0.16 }),
            );

            // Draw minimalist vector glyph for each preset
            if let Ok(gb) = solid(rt, *col) {
                match glyph {
                    PresetGlyph::Sun => {
                        rt.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: D2D_POINT_2F {
                                    x: icon_cx,
                                    y: icon_cy,
                                },
                                radiusX: 5.5,
                                radiusY: 5.5,
                            },
                            &gb,
                        );
                        for k in 0..8 {
                            let a = k as f32 * std::f32::consts::FRAC_PI_4;
                            rt.DrawLine(
                                D2D_POINT_2F {
                                    x: icon_cx + a.cos() * 8.0,
                                    y: icon_cy + a.sin() * 8.0,
                                },
                                D2D_POINT_2F {
                                    x: icon_cx + a.cos() * 10.5,
                                    y: icon_cy + a.sin() * 10.5,
                                },
                                &gb,
                                1.6,
                                None,
                            );
                        }
                    }
                    PresetGlyph::Code => {
                        // Crisp </> symbol drawn with geometric lines
                        rt.DrawLine(
                            D2D_POINT_2F {
                                x: icon_cx - 5.0,
                                y: icon_cy - 5.0,
                            },
                            D2D_POINT_2F {
                                x: icon_cx - 10.0,
                                y: icon_cy,
                            },
                            &gb,
                            1.8,
                            None,
                        );
                        rt.DrawLine(
                            D2D_POINT_2F {
                                x: icon_cx - 10.0,
                                y: icon_cy,
                            },
                            D2D_POINT_2F {
                                x: icon_cx - 5.0,
                                y: icon_cy + 5.0,
                            },
                            &gb,
                            1.8,
                            None,
                        );
                        rt.DrawLine(
                            D2D_POINT_2F {
                                x: icon_cx + 5.0,
                                y: icon_cy - 5.0,
                            },
                            D2D_POINT_2F {
                                x: icon_cx + 10.0,
                                y: icon_cy,
                            },
                            &gb,
                            1.8,
                            None,
                        );
                        rt.DrawLine(
                            D2D_POINT_2F {
                                x: icon_cx + 10.0,
                                y: icon_cy,
                            },
                            D2D_POINT_2F {
                                x: icon_cx + 5.0,
                                y: icon_cy + 5.0,
                            },
                            &gb,
                            1.8,
                            None,
                        );
                        rt.DrawLine(
                            D2D_POINT_2F {
                                x: icon_cx + 2.0,
                                y: icon_cy - 6.0,
                            },
                            D2D_POINT_2F {
                                x: icon_cx - 2.0,
                                y: icon_cy + 6.0,
                            },
                            &gb,
                            1.6,
                            None,
                        );
                    }
                    PresetGlyph::Cinema => {
                        let fr = RectF::new(icon_cx - 9.0, icon_cy - 6.0, 18.0, 12.0);
                        rt.DrawRoundedRectangle(&fr.to_rounded(2.5), &gb, 1.7, None);
                        rt.DrawLine(
                            D2D_POINT_2F {
                                x: icon_cx - 2.0,
                                y: icon_cy - 3.0,
                            },
                            D2D_POINT_2F {
                                x: icon_cx + 3.5,
                                y: icon_cy,
                            },
                            &gb,
                            1.8,
                            None,
                        );
                        rt.DrawLine(
                            D2D_POINT_2F {
                                x: icon_cx + 3.5,
                                y: icon_cy,
                            },
                            D2D_POINT_2F {
                                x: icon_cx - 2.0,
                                y: icon_cy + 3.0,
                            },
                            &gb,
                            1.8,
                            None,
                        );
                    }
                    PresetGlyph::Moon => {
                        rt.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: D2D_POINT_2F {
                                    x: icon_cx - 1.0,
                                    y: icon_cy,
                                },
                                radiusX: 7.2,
                                radiusY: 7.2,
                            },
                            &gb,
                        );
                        if let Ok(cut) = solid(
                            rt,
                            if selected {
                                color(0.10, 0.12, 0.16, 1.0)
                            } else {
                                color(0.13, 0.15, 0.20, 1.0)
                            },
                        ) {
                            rt.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: D2D_POINT_2F {
                                        x: icon_cx + 3.0,
                                        y: icon_cy - 2.0,
                                    },
                                    radiusX: 5.8,
                                    radiusY: 5.8,
                                },
                                &cut,
                            );
                        }
                    }
                }
            }

            draw_text(
                rt,
                &self.fmt_preset_title,
                label,
                RectF::new(card.x + 4.0, card.y + 42.0, card.w - 8.0, 20.0),
                if selected {
                    color(1.0, 1.0, 1.0, 1.0)
                } else {
                    color(0.90, 0.92, 0.97, 1.0)
                },
            );

            let (pb, _pc, pk) = preset_values(*preset);
            draw_text(
                rt,
                &self.fmt_preset_sub,
                &format!("%{pb} · {pk}K"),
                RectF::new(card.x + 4.0, card.y + 62.0, card.w - 8.0, 16.0),
                color(0.58, 0.64, 0.76, 1.0),
            );
        }
    }

    unsafe fn draw_actions_row(&mut self, rt: &ID2D1DCRenderTarget, row: RectF) {
        let gap = 12.0;
        let startup_w = 185.0;
        let btn_w = (row.w - startup_w - gap * 2.0) * 0.5;

        // 1) Monitörleri Yenile button
        let ref_rect = RectF::new(row.x, row.y, btn_w, row.h);
        let ref_hov = ref_rect.contains(self.mouse_x, self.mouse_y);
        draw_neu_card(
            rt,
            ref_rect,
            12.0,
            if ref_hov {
                Some(color(0.32, 0.80, 0.98, 0.55))
            } else {
                Some(color(0.32, 0.80, 0.98, 0.22))
            },
            false,
        );
        self.hit_zones.push(HitZone {
            rect: ref_rect,
            action: HitAction::RefreshMonitors,
        });
        draw_text(
            rt,
            &self.fmt_small_center,
            "↻  Monitörleri Yenile",
            ref_rect,
            color(0.76, 0.92, 1.0, 1.0),
        );

        // 2) Sıfırla button
        let rst_rect = RectF::new(ref_rect.right() + gap, row.y, btn_w, row.h);
        let rst_hov = rst_rect.contains(self.mouse_x, self.mouse_y);
        draw_neu_card(
            rt,
            rst_rect,
            12.0,
            if rst_hov {
                Some(color(0.98, 0.54, 0.36, 0.55))
            } else {
                Some(color(0.98, 0.54, 0.36, 0.20))
            },
            false,
        );
        self.hit_zones.push(HitZone {
            rect: rst_rect,
            action: HitAction::ResetAll,
        });
        draw_text(
            rt,
            &self.fmt_small_center,
            "⟲  Sıfırla (6500K)",
            rst_rect,
            color(0.98, 0.82, 0.74, 1.0),
        );

        // 3) Windows ile Başlat toggle pill
        let st_rect = RectF::new(rst_rect.right() + gap, row.y, startup_w, row.h);
        let st_hov = st_rect.contains(self.mouse_x, self.mouse_y);
        let st_accent = if self.startup_enabled {
            Some(color(0.24, 0.85, 0.58, if st_hov { 0.60 } else { 0.38 }))
        } else if st_hov {
            Some(color(1.0, 1.0, 1.0, 0.20))
        } else {
            None
        };
        draw_neu_card(rt, st_rect, 12.0, st_accent, false);
        self.hit_zones.push(HitZone {
            rect: st_rect,
            action: HitAction::ToggleStartup,
        });
        let st_txt = if self.startup_enabled {
            "● Windows Başlangıç: Açık"
        } else {
            "○ Windows Başlangıç: Kapalı"
        };
        draw_text(
            rt,
            &self.fmt_small_center,
            st_txt,
            st_rect,
            if self.startup_enabled {
                color(0.42, 0.94, 0.72, 1.0)
            } else {
                color(0.62, 0.68, 0.78, 1.0)
            },
        );
    }

    unsafe fn draw_footer(&self, rt: &ID2D1DCRenderTarget, w: f32, y: f32) {
        if let Ok(sep) = solid(rt, color(1.0, 1.0, 1.0, 0.055)) {
            rt.DrawLine(
                D2D_POINT_2F { x: PAD_X, y },
                D2D_POINT_2F { x: w - PAD_X, y },
                &sep,
                1.0,
                None,
            );
        }
        draw_text(
            rt,
            &self.fmt_footer,
            "Kısayollar:   Ctrl+Alt+↑ Parlaklık +10%    •    Ctrl+Alt+↓ Parlaklık -10%    •    Ctrl+Alt+L Göster / Gizle",
            RectF::new(PAD_X, y + 4.0, w - PAD_X * 2.0, FOOTER_H - 6.0),
            color(0.54, 0.60, 0.72, 1.0),
        );
    }
}

impl Drop for LumenUi {
    fn drop(&mut self) {
        unsafe {
            if !self.dib_bm.is_invalid() {
                let _ = DeleteObject(self.dib_bm);
            }
            if !self.mem_dc.is_invalid() {
                let _ = DeleteDC(self.mem_dc);
            }
        }
    }
}

#[derive(Clone, Copy)]
enum MacSymbol {
    Minus,
    Square,
    Cross,
}

#[derive(Clone, Copy)]
enum PresetGlyph {
    Sun,
    Code,
    Cinema,
    Moon,
}

fn color(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

unsafe fn make_format(
    dwrite: &IDWriteFactory,
    font: &str,
    size: f32,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
    align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
) -> Result<IDWriteTextFormat, String> {
    let font_w = to_wide(font);
    let locale_w = to_wide("tr-TR");
    let fmt = dwrite
        .CreateTextFormat(
            PCWSTR(font_w.as_ptr()),
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            PCWSTR(locale_w.as_ptr()),
        )
        .map_err(|e| format!("TextFormat oluşturulamadı: {e}"))?;
    let _ = fmt.SetTextAlignment(align);
    let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    Ok(fmt)
}

unsafe fn solid(
    rt: &ID2D1DCRenderTarget,
    c: D2D1_COLOR_F,
) -> windows::core::Result<ID2D1SolidColorBrush> {
    rt.CreateSolidColorBrush(&c, None)
}

unsafe fn draw_text(
    rt: &ID2D1DCRenderTarget,
    fmt: &IDWriteTextFormat,
    text: &str,
    rect: RectF,
    c: D2D1_COLOR_F,
) {
    let wide: Vec<u16> = text.encode_utf16().collect();
    if let Ok(brush) = solid(rt, c) {
        rt.DrawText(
            &wide,
            fmt,
            &rect.to_d2d(),
            &brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

unsafe fn draw_linear_rounded(
    rt: &ID2D1DCRenderTarget,
    rect: RectF,
    radius: f32,
    top: D2D1_COLOR_F,
    bottom: D2D1_COLOR_F,
) {
    let stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: top,
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: bottom,
        },
    ];
    let Ok(stop_col) = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
    else {
        return;
    };
    let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
        startPoint: D2D_POINT_2F {
            x: rect.x,
            y: rect.y,
        },
        endPoint: D2D_POINT_2F {
            x: rect.x,
            y: rect.bottom(),
        },
    };
    if let Ok(brush) = rt.CreateLinearGradientBrush(&props, None, &stop_col) {
        rt.FillRoundedRectangle(&rect.to_rounded(radius), &brush);
    }
}

unsafe fn draw_horizontal_gradient_rounded(
    rt: &ID2D1DCRenderTarget,
    rect: RectF,
    radius: f32,
    left_c: D2D1_COLOR_F,
    right_c: D2D1_COLOR_F,
) {
    let stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: left_c,
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: right_c,
        },
    ];
    let Ok(stop_col) = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
    else {
        return;
    };
    let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
        startPoint: D2D_POINT_2F {
            x: rect.x,
            y: rect.y,
        },
        endPoint: D2D_POINT_2F {
            x: rect.right(),
            y: rect.y,
        },
    };
    if let Ok(brush) = rt.CreateLinearGradientBrush(&props, None, &stop_col) {
        rt.FillRoundedRectangle(&rect.to_rounded(radius), &brush);
    }
}

unsafe fn draw_kelvin_spectrum_bar(rt: &ID2D1DCRenderTarget, rect: RectF, radius: f32) {
    let stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: color(1.0, 0.44, 0.12, 1.0), // 2700K warm amber
        },
        D2D1_GRADIENT_STOP {
            position: 0.36,
            color: color(1.0, 0.72, 0.30, 1.0), // 4000K golden sunset
        },
        D2D1_GRADIENT_STOP {
            position: 0.72,
            color: color(1.0, 0.91, 0.72, 1.0), // 5300K warm white
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: color(0.80, 0.92, 1.0, 1.0), // 6500K crisp daylight
        },
    ];
    let Ok(stop_col) = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
    else {
        return;
    };
    let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
        startPoint: D2D_POINT_2F {
            x: rect.x,
            y: rect.y,
        },
        endPoint: D2D_POINT_2F {
            x: rect.right(),
            y: rect.y,
        },
    };
    let Ok(brush): windows::core::Result<ID2D1LinearGradientBrush> =
        rt.CreateLinearGradientBrush(&props, None, &stop_col)
    else {
        return;
    };
    rt.FillRoundedRectangle(&rect.to_rounded(radius), &brush);
}

unsafe fn draw_ambient_glow(
    rt: &ID2D1DCRenderTarget,
    cx: f32,
    cy: f32,
    radius: f32,
    center_col: D2D1_COLOR_F,
) {
    let stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: center_col,
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: color(center_col.r, center_col.g, center_col.b, 0.0),
        },
    ];
    let Ok(stop_col) = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
    else {
        return;
    };
    let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
        center: D2D_POINT_2F { x: cx, y: cy },
        gradientOriginOffset: D2D_POINT_2F { x: 0.0, y: 0.0 },
        radiusX: radius,
        radiusY: radius,
    };
    let Ok(brush): windows::core::Result<ID2D1RadialGradientBrush> =
        rt.CreateRadialGradientBrush(&props, None, &stop_col)
    else {
        return;
    };
    rt.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: cx, y: cy },
            radiusX: radius,
            radiusY: radius,
        },
        &brush,
    );
}

/// Draws a tactile Dark Neumorphism raised card (or pressed/selected inset card).
unsafe fn draw_neu_card(
    rt: &ID2D1DCRenderTarget,
    rect: RectF,
    radius: f32,
    accent_border: Option<D2D1_COLOR_F>,
    pressed: bool,
) {
    if !pressed {
        // Soft bottom-right dark drop shadow
        let shadow = RectF::new(rect.x + 3.0, rect.y + 4.0, rect.w, rect.h);
        if let Ok(sh) = solid(rt, color(0.02, 0.03, 0.05, 0.58)) {
            rt.FillRoundedRectangle(&shadow.to_rounded(radius), &sh);
        }
        // Subtle top-left soft light rim
        let hi = RectF::new(rect.x - 1.5, rect.y - 1.5, rect.w, rect.h);
        if let Ok(hb) = solid(rt, color(1.0, 1.0, 1.0, 0.038)) {
            rt.FillRoundedRectangle(&hi.to_rounded(radius), &hb);
        }
        // Raised surface gradient
        draw_linear_rounded(
            rt,
            rect,
            radius,
            color(0.145, 0.162, 0.212, 1.0),
            color(0.114, 0.128, 0.172, 1.0),
        );
    } else {
        // Pressed / selected slightly recessed surface
        draw_linear_rounded(
            rt,
            rect,
            radius,
            color(0.098, 0.112, 0.152, 1.0),
            color(0.128, 0.145, 0.194, 1.0),
        );
    }

    let border_col = accent_border.unwrap_or(color(1.0, 1.0, 1.0, 0.065));
    let stroke_w = if accent_border.is_some() { 1.3 } else { 1.0 };
    if let Ok(bd) = solid(rt, border_col) {
        rt.DrawRoundedRectangle(&rect.to_rounded(radius), &bd, stroke_w, None);
    }
}

/// Draws a recessed Dark Neumorphism groove/well for slider tracks and pills.
unsafe fn draw_neu_well(rt: &ID2D1DCRenderTarget, rect: RectF, radius: f32) {
    draw_linear_rounded(
        rt,
        rect,
        radius,
        color(0.055, 0.064, 0.090, 1.0),
        color(0.082, 0.094, 0.128, 1.0),
    );
    if let Ok(lip) = solid(rt, color(1.0, 1.0, 1.0, 0.055)) {
        rt.DrawRoundedRectangle(&rect.to_rounded(radius), &lip, 0.9, None);
    }
}
