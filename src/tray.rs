use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, GetDC, ReleaseDC, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    SetForegroundWindow, TrackPopupMenu, HICON, HMENU, ICONINFO, MENU_ITEM_FLAGS, MF_CHECKED,
    MF_SEPARATOR, MF_STRING, MF_UNCHECKED, TPM_BOTTOMALIGN, TPM_LEFTALIGN, WM_APP,
};

pub const WM_TRAY_ICON: u32 = WM_APP + 201;

pub const CMD_SHOW_WINDOW: usize = 2001;
pub const CMD_PRESET_DAYLIGHT: usize = 2002;
pub const CMD_PRESET_CODING: usize = 2003;
pub const CMD_PRESET_NIGHT: usize = 2004;
pub const CMD_RESET_GAMMA: usize = 2005;
pub const CMD_TOGGLE_STARTUP: usize = 2006;
pub const CMD_EXIT: usize = 2099;

const RUN_KEY_PATH: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE_NAME: &str = "LumenDeck";

pub struct TrayIcon {
    hwnd: HWND,
    hicon: HICON,
}

impl TrayIcon {
    pub fn create(hwnd: HWND) -> Result<Self, String> {
        let hicon = create_lumen_icon()?;
        let mut nid = make_nid(hwnd, hicon);
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY_ICON;
        write_wide_buf(
            &mut nid.szTip,
            "LumenDeck — Monitör Parlaklık & Gece Sıcaklığı (Ctrl+Alt+L)",
        );

        unsafe {
            if !Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
                let _ = DestroyIcon(hicon);
                return Err("Sistem tepsisi ikonu eklenemedi.".to_string());
            }
        }

        Ok(Self { hwnd, hicon })
    }

    pub fn show_balloon(&self, title: &str, message: &str) {
        let mut nid = make_nid(self.hwnd, self.hicon);
        nid.uFlags = NIF_INFO;
        nid.dwInfoFlags = NIIF_INFO;
        write_wide_buf(&mut nid.szInfoTitle, title);
        write_wide_buf(&mut nid.szInfo, message);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    pub fn show_context_menu(&self) {
        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return;
            };

            let _ = append_item(
                menu,
                MF_STRING,
                CMD_SHOW_WINDOW,
                "LumenDeck Penceresini Aç  (Ctrl+Alt+L)",
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

            let _ = append_item(
                menu,
                MF_STRING,
                CMD_PRESET_DAYLIGHT,
                "Gündüz (Daylight)",
            );
            let _ = append_item(
                menu,
                MF_STRING,
                CMD_PRESET_CODING,
                "Kodlama (Coding)",
            );
            let _ = append_item(
                menu,
                MF_STRING,
                CMD_PRESET_NIGHT,
                "Gece Sıcaklığı (Night Warmth)",
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

            let _ = append_item(
                menu,
                MF_STRING,
                CMD_RESET_GAMMA,
                "Gammayı Sıfırla (Reset Gamma)",
            );

            let startup_flags = if is_startup_enabled() {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING | MF_UNCHECKED
            };
            let _ = append_item(
                menu,
                startup_flags,
                CMD_TOGGLE_STARTUP,
                "Windows ile Başlat",
            );

            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = append_item(menu, MF_STRING, CMD_EXIT, "Çıkış");

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(self.hwnd);
            let _ = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        let nid = make_nid(self.hwnd, self.hicon);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            let _ = DestroyIcon(self.hicon);
        }
    }
}

fn make_nid(hwnd: HWND, hicon: HICON) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW::default();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid.hIcon = hicon;
    nid
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn write_wide_buf(dst: &mut [u16], text: &str) {
    dst.fill(0);
    for (i, ch) in text.encode_utf16().take(dst.len().saturating_sub(1)).enumerate() {
        dst[i] = ch;
    }
}

unsafe fn append_item(
    menu: HMENU,
    flags: MENU_ITEM_FLAGS,
    id: usize,
    text: &str,
) -> windows::core::Result<()> {
    let wide = to_wide(text);
    AppendMenuW(menu, flags, id, PCWSTR(wide.as_ptr()))
}

/// Generates a crisp 32x32 programmatic glowing sun/moon icon in Dark Neumorphism colors.
pub fn create_lumen_icon() -> Result<HICON, String> {
    const SIZE: i32 = 32;
    unsafe {
        let screen_dc = GetDC(None);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: SIZE,
                biHeight: -SIZE,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            bmiColors: [Default::default(); 1],
        };

        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let hbm_color: HBITMAP =
            CreateDIBSection(screen_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .map_err(|e| format!("İkon DIB oluşturulamadı: {e}"))?;
        ReleaseDC(None, screen_dc);

        let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, (SIZE * SIZE) as usize);
        let cx = 15.5_f32;
        let cy = 15.5_f32;

        for y in 0..SIZE {
            for x in 0..SIZE {
                let idx = (y * SIZE + x) as usize;
                let fx = x as f32;
                let fy = y as f32;

                // Rounded-square dark neumorphic badge mask
                let rx = (fx - cx).abs();
                let ry = (fy - cy).abs();
                let qx = (rx - 9.5).max(0.0);
                let qy = (ry - 9.5).max(0.0);
                let corner_dist = (qx * qx + qy * qy).sqrt();
                if corner_dist > 5.8 {
                    pixels[idx] = 0x00000000;
                    continue;
                }

                // Base dark obsidian gradient
                let grad = ((fx + fy) / 62.0).clamp(0.0, 1.0);
                let mut r = 24.0 + (1.0 - grad) * 16.0;
                let mut g = 28.0 + (1.0 - grad) * 18.0;
                let mut b = 42.0 + (1.0 - grad) * 20.0;

                // Subtle neumorphic rim
                if corner_dist > 4.6 || x == 1 || y == 1 || x == 30 || y == 30 {
                    if x + y < 32 {
                        r += 28.0;
                        g += 32.0;
                        b += 42.0;
                    } else {
                        r = (r - 12.0).max(8.0);
                        g = (g - 12.0).max(10.0);
                        b = (b - 14.0).max(14.0);
                    }
                }

                // Glowing warm sun halo behind center
                let dx = fx - cx;
                let dy = fy - cy;
                let dist = (dx * dx + dy * dy).sqrt();
                if dist < 13.5 {
                    let glow = ((13.5 - dist) / 13.5).powf(1.8);
                    // Left half warm solar amber, right half cool moonlit indigo/cyan
                    if dx <= 0.5 {
                        r += 175.0 * glow * 0.55;
                        g += 110.0 * glow * 0.55;
                        b += 20.0 * glow * 0.45;
                    } else {
                        r += 45.0 * glow * 0.45;
                        g += 125.0 * glow * 0.45;
                        b += 195.0 * glow * 0.55;
                    }
                }

                // Left sun rays (angles roughly on the left hemisphere)
                let angle = dy.atan2(dx);
                let is_left_ray = dx < 0.0
                    && (8.6..=12.2).contains(&dist)
                    && ((angle * 4.0 / std::f32::consts::PI).fract().abs() < 0.17
                        || (angle * 4.0 / std::f32::consts::PI).fract().abs() > 0.83);
                if is_left_ray {
                    r = 255.0;
                    g = 204.0;
                    b = 77.0;
                }

                // Central Sun / Crescent Moon duality orb (radius 7.0)
                if dist <= 7.0 {
                    if dx <= 0.0 {
                        // Glowing warm golden sun half
                        let core = (1.0 - dist / 7.0).clamp(0.0, 1.0);
                        r = 250.0 + core * 5.0;
                        g = 172.0 + core * 68.0;
                        b = 38.0 + core * 82.0;
                    } else {
                        // Luminous crescent moon half on the right
                        let cut_dx = fx - (cx + 3.4);
                        let cut_dy = fy - (cy - 1.2);
                        let cut_dist = (cut_dx * cut_dx + cut_dy * cut_dy).sqrt();
                        if cut_dist > 5.0 {
                            r = 165.0;
                            g = 224.0;
                            b = 255.0;
                        } else {
                            // Deep twilight inner shadow of crescent
                            r = 28.0;
                            g = 34.0;
                            b = 52.0;
                        }
                    }
                }

                // Tiny twilight star next to the crescent moon
                let star_d = ((fx - 23.0).powi(2) + (fy - 10.0).powi(2)).sqrt();
                if star_d < 1.3 {
                    r = 230.0;
                    g = 246.0;
                    b = 255.0;
                }

                let rr = r.clamp(0.0, 255.0) as u32;
                let gg = g.clamp(0.0, 255.0) as u32;
                let bb = b.clamp(0.0, 255.0) as u32;
                pixels[idx] = 0xFF000000 | (rr << 16) | (gg << 8) | bb;
            }
        }

        let mask_bytes = vec![0u8; (SIZE * SIZE / 8) as usize];
        let hbm_mask = CreateBitmap(SIZE, SIZE, 1, 1, Some(mask_bytes.as_ptr() as *const _));

        let ii = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let hicon =
            CreateIconIndirect(&ii).map_err(|e| format!("CreateIconIndirect hatası: {e}"))?;
        let _ = DeleteObject(hbm_color);
        let _ = DeleteObject(hbm_mask);
        Ok(hicon)
    }
}

pub fn is_startup_enabled() -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        let subkey = to_wide(RUN_KEY_PATH);
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return false;
        }
        let val_name = to_wide(RUN_VALUE_NAME);
        let exists =
            RegQueryValueExW(hkey, PCWSTR(val_name.as_ptr()), None, None, None, None).is_ok();
        let _ = RegCloseKey(hkey);
        exists
    }
}

pub fn set_startup_enabled(enable: bool) -> Result<(), String> {
    unsafe {
        let mut hkey = HKEY::default();
        let subkey = to_wide(RUN_KEY_PATH);
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_WRITE,
            &mut hkey,
        )
        .ok()
        .map_err(|e| format!("Kayıt defteri açılamadı: {e}"))?;

        let val_name = to_wide(RUN_VALUE_NAME);
        let res = if enable {
            let exe = std::env::current_exe().map_err(|e| format!("Exe yolu alınamadı: {e}"))?;
            let quoted = format!("\"{}\"", exe.display());
            let wide_val = to_wide(&quoted);
            let bytes = std::slice::from_raw_parts(
                wide_val.as_ptr() as *const u8,
                wide_val.len() * 2,
            );
            RegSetValueExW(hkey, PCWSTR(val_name.as_ptr()), 0, REG_SZ, Some(bytes))
                .ok()
                .map_err(|e| format!("Başlangıç anahtarı yazılamadı: {e}"))
        } else {
            let _ = RegDeleteValueW(hkey, PCWSTR(val_name.as_ptr()));
            Ok(())
        };

        let _ = RegCloseKey(hkey);
        res
    }
}
