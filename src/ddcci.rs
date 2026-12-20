use std::mem::size_of;

use windows::core::PCWSTR;
use windows::Win32::Devices::Display::{
    DestroyPhysicalMonitors, GetMonitorBrightness, GetMonitorContrast,
    GetNumberOfPhysicalMonitorsFromHMONITOR, GetPhysicalMonitorsFromHMONITOR, SetMonitorBrightness,
    SetMonitorContrast, PHYSICAL_MONITOR,
};
use windows::Win32::Foundation::{BOOL, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, DISPLAY_DEVICEW, HDC, HMONITOR,
    MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;

use crate::gamma;
use crate::types::MonitorInfo;

struct PhysicalMonitorHandle {
    physical: Option<PHYSICAL_MONITOR>,
    min_brightness: u32,
    max_brightness: u32,
    min_contrast: u32,
    max_contrast: u32,
}

struct EnumEntry {
    hmonitor: HMONITOR,
    device_name: String,
    is_primary: bool,
}

pub struct MonitorManager {
    monitors: Vec<MonitorInfo>,
    handles: Vec<PhysicalMonitorHandle>,
}

impl Drop for MonitorManager {
    fn drop(&mut self) {
        for handle in &mut self.handles {
            if let Some(pm) = handle.physical.take() {
                unsafe {
                    let _ = DestroyPhysicalMonitors(&[pm]);
                }
            }
        }
    }
}

fn decode_utf16_z(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len]).trim().to_string()
}

pub(crate) fn raw_to_pct(cur: u32, min: u32, max: u32) -> u32 {
    if max <= min {
        return cur.min(100);
    }
    let clamped = cur.clamp(min, max);
    (((clamped - min) as f64 / (max - min) as f64) * 100.0).round() as u32
}

pub(crate) fn pct_to_raw(pct: u32, min: u32, max: u32) -> u32 {
    if max <= min {
        return min;
    }
    let scaled = ((pct.min(100) as f64 / 100.0) * (max - min) as f64).round() as u32;
    min.saturating_add(scaled).min(max)
}

unsafe extern "system" fn enum_monitor_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let entries = &mut *(lparam.0 as *mut Vec<EnumEntry>);
    let mut info = MONITORINFOEXW {
        monitorInfo: MONITORINFO {
            cbSize: size_of::<MONITORINFOEXW>() as u32,
            ..Default::default()
        },
        szDevice: [0u16; 32],
    };

    let ok = GetMonitorInfoW(hmonitor, (&mut info as *mut MONITORINFOEXW).cast::<MONITORINFO>()).as_bool();
    if ok {
        let device_name = decode_utf16_z(&info.szDevice);
        let is_primary = (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0;
        entries.push(EnumEntry {
            hmonitor,
            device_name,
            is_primary,
        });
    }
    BOOL(1)
}

fn friendly_display_device_name(device_name: &str) -> String {
    if device_name.is_empty() {
        return String::new();
    }
    let wide: Vec<u16> = device_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut dd = DISPLAY_DEVICEW {
        cb: size_of::<DISPLAY_DEVICEW>() as u32,
        ..Default::default()
    };
    unsafe {
        if EnumDisplayDevicesW(PCWSTR(wide.as_ptr()), 0, &mut dd, 0).as_bool() {
            let name = decode_utf16_z(&dd.DeviceString);
            if !name.is_empty() {
                return name;
            }
        }
    }
    String::new()
}

fn pick_monitor_name(phys_desc: &str, gdi_desc: &str, fallback_index: usize) -> String {
    let phys = phys_desc.trim();
    let gdi = gdi_desc.trim();
    if !phys.is_empty() && !phys.eq_ignore_ascii_case("Generic PnP Monitor") {
        return phys.to_string();
    }
    if !gdi.is_empty() && !gdi.eq_ignore_ascii_case("Generic PnP Monitor") {
        return gdi.to_string();
    }
    if !phys.is_empty() {
        return phys.to_string();
    }
    if !gdi.is_empty() {
        return gdi.to_string();
    }
    format!("Display {}", fallback_index + 1)
}

impl MonitorManager {
    /// Enumerates all attached Win32 display monitors and probes DDC/CI physical monitor
    /// capabilities (`dxva2.dll`). Displays without DDC/CI support gracefully fall back to
    /// software gamma brightness control.
    pub fn discover() -> Self {
        let mut raw_entries: Vec<EnumEntry> = Vec::new();
        unsafe {
            let _ = EnumDisplayMonitors(
                HDC::default(),
                None,
                Some(enum_monitor_proc),
                LPARAM((&mut raw_entries as *mut Vec<EnumEntry>) as isize),
            );
        }

        // Order primary monitor first while preserving enumeration order for secondaries.
        raw_entries.sort_by_key(|e| !e.is_primary);

        let mut monitors = Vec::new();
        let mut handles = Vec::new();

        for entry in raw_entries {
            let gdi_name = friendly_display_device_name(&entry.device_name);
            let mut phys_count: u32 = 0;
            let got_count = unsafe {
                GetNumberOfPhysicalMonitorsFromHMONITOR(entry.hmonitor, &mut phys_count).is_ok()
            };

            if got_count && phys_count > 0 {
                let mut phys_list = vec![PHYSICAL_MONITOR::default(); phys_count as usize];
                let got_phys = unsafe {
                    GetPhysicalMonitorsFromHMONITOR(entry.hmonitor, &mut phys_list).is_ok()
                };

                if got_phys {
                    for pm in phys_list {
                        let id = monitors.len();
                        let desc_buf = pm.szPhysicalMonitorDescription;
                        let phys_desc = decode_utf16_z(&desc_buf);
                        let name = pick_monitor_name(&phys_desc, &gdi_name, id);

                        let mut min_b = 0u32;
                        let mut cur_b = 0u32;
                        let mut max_b = 100u32;
                        let has_brightness = unsafe {
                            GetMonitorBrightness(
                                pm.hPhysicalMonitor,
                                &mut min_b,
                                &mut cur_b,
                                &mut max_b,
                            ) != 0
                        };

                        if has_brightness {
                            let mut min_c = 0u32;
                            let mut cur_c = 50u32;
                            let mut max_c = 100u32;
                            let has_contrast = unsafe {
                                GetMonitorContrast(
                                    pm.hPhysicalMonitor,
                                    &mut min_c,
                                    &mut cur_c,
                                    &mut max_c,
                                ) != 0
                            };

                            let brightness = raw_to_pct(cur_b, min_b, max_b);
                            let contrast = if has_contrast {
                                raw_to_pct(cur_c, min_c, max_c)
                            } else {
                                min_c = 0;
                                max_c = 100;
                                50
                            };

                            monitors.push(MonitorInfo {
                                id,
                                name,
                                device_name: entry.device_name.clone(),
                                brightness,
                                contrast,
                                supports_ddcci: true,
                                is_primary: entry.is_primary,
                            });
                            handles.push(PhysicalMonitorHandle {
                                physical: Some(pm),
                                min_brightness: min_b,
                                max_brightness: max_b,
                                min_contrast: min_c,
                                max_contrast: max_c,
                            });
                        } else {
                            // DDC/CI unsupported on this panel — release handle and use software gamma.
                            unsafe {
                                let _ = DestroyPhysicalMonitors(&[pm]);
                            }
                            monitors.push(MonitorInfo {
                                id,
                                name,
                                device_name: entry.device_name.clone(),
                                brightness: 100,
                                contrast: 50,
                                supports_ddcci: false,
                                is_primary: entry.is_primary,
                            });
                            handles.push(PhysicalMonitorHandle {
                                physical: None,
                                min_brightness: 0,
                                max_brightness: 100,
                                min_contrast: 0,
                                max_contrast: 100,
                            });
                        }
                    }
                    continue;
                }
            }

            // Fallback when dxva2 physical enumeration fails (virtual, RDP, or headless monitor).
            let id = monitors.len();
            let name = pick_monitor_name("", &gdi_name, id);
            monitors.push(MonitorInfo {
                id,
                name,
                device_name: entry.device_name,
                brightness: 100,
                contrast: 50,
                supports_ddcci: false,
                is_primary: entry.is_primary,
            });
            handles.push(PhysicalMonitorHandle {
                physical: None,
                min_brightness: 0,
                max_brightness: 100,
                min_contrast: 0,
                max_contrast: 100,
            });
        }

        Self { monitors, handles }
    }

    pub fn monitors(&self) -> &[MonitorInfo] {
        &self.monitors
    }

    pub fn set_brightness(&mut self, id: usize, pct: u32) -> Result<(), String> {
        if id >= self.monitors.len() {
            return Err(format!("Invalid monitor id: {}", id));
        }
        let clamped = pct.min(100);

        if self.monitors[id].supports_ddcci {
            if let Some(pm) = self.handles[id].physical {
                let raw = pct_to_raw(
                    clamped,
                    self.handles[id].min_brightness,
                    self.handles[id].max_brightness,
                );
                let ok = unsafe { SetMonitorBrightness(pm.hPhysicalMonitor, raw) != 0 };
                if ok {
                    self.monitors[id].brightness = clamped;
                    return Ok(());
                }
            }
        }

        // Software gamma dimming fallback (preserves active contrast & Kelvin temperature).
        self.monitors[id].brightness = clamped;
        let ok = gamma::apply_monitor_gamma_full(
            &self.monitors[id].device_name,
            clamped,
            self.monitors[id].contrast,
            gamma::current_kelvin(),
        );
        if ok {
            Ok(())
        } else {
            Err(format!(
                "Software gamma brightness not supported for {}",
                self.monitors[id].device_name
            ))
        }
    }

    pub fn set_contrast(&mut self, id: usize, pct: u32) -> Result<(), String> {
        if id >= self.monitors.len() {
            return Err(format!("Invalid monitor id: {}", id));
        }
        let clamped = pct.min(100);

        if self.monitors[id].supports_ddcci {
            if let Some(pm) = self.handles[id].physical {
                let raw = pct_to_raw(
                    clamped,
                    self.handles[id].min_contrast,
                    self.handles[id].max_contrast,
                );
                let ok = unsafe { SetMonitorContrast(pm.hPhysicalMonitor, raw) != 0 };
                if ok {
                    self.monitors[id].contrast = clamped;
                    return Ok(());
                }
            }
        }

        // Software gamma contrast fallback — works live on laptop panels & non-DDC/CI monitors!
        self.monitors[id].contrast = clamped;
        let gamma_b = if self.monitors[id].supports_ddcci {
            100
        } else {
            self.monitors[id].brightness
        };
        let ok = gamma::apply_monitor_gamma_full(
            &self.monitors[id].device_name,
            gamma_b,
            clamped,
            gamma::current_kelvin(),
        );
        if ok {
            Ok(())
        } else {
            Err(format!(
                "Software gamma contrast not supported for {}",
                self.monitors[id].device_name
            ))
        }
    }

    pub fn set_all_brightness(&mut self, pct: u32) {
        let clamped = pct.min(100);
        for id in 0..self.monitors.len() {
            let _ = self.set_brightness(id, clamped);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_and_pct_conversions_roundtrip_and_clamp() {
        assert_eq!(raw_to_pct(0, 0, 100), 0);
        assert_eq!(raw_to_pct(50, 0, 100), 50);
        assert_eq!(raw_to_pct(100, 0, 100), 100);
        assert_eq!(pct_to_raw(75, 0, 100), 75);
        assert_eq!(pct_to_raw(150, 0, 100), 100);

        // Non-standard hardware range [10..=210]
        assert_eq!(pct_to_raw(0, 10, 210), 10);
        assert_eq!(pct_to_raw(50, 10, 210), 110);
        assert_eq!(pct_to_raw(100, 10, 210), 210);
        assert_eq!(raw_to_pct(110, 10, 210), 50);

        // Degenerate min == max
        assert_eq!(raw_to_pct(42, 50, 50), 42);
        assert_eq!(pct_to_raw(80, 50, 50), 50);
    }

    #[test]
    fn utf16_decoding_and_name_selection() {
        let buf: Vec<u16> = "  DELL U2723QE \0garbage".encode_utf16().collect();
        assert_eq!(decode_utf16_z(&buf), "DELL U2723QE");

        assert_eq!(
            pick_monitor_name("Generic PnP Monitor", "LG UltraGear", 0),
            "LG UltraGear"
        );
        assert_eq!(
            pick_monitor_name("ASUS ProArt", "Generic PnP Monitor", 0),
            "ASUS ProArt"
        );
        assert_eq!(pick_monitor_name("", "", 1), "Display 2");
    }

    #[test]
    fn discover_enumerates_safely_with_sequential_ids() {
        let mgr = MonitorManager::discover();
        for (idx, m) in mgr.monitors().iter().enumerate() {
            assert_eq!(m.id, idx);
            assert!(!m.name.is_empty());
            assert!(m.brightness <= 100);
            assert!(m.contrast <= 100);
        }
    }

    #[test]
    fn out_of_bounds_and_software_fallback_behave_safely() {
        let mut mgr = MonitorManager {
            monitors: vec![MonitorInfo {
                id: 0,
                name: "Virtual Test Display".to_string(),
                device_name: r"\\.\LUMENDECK_NONEXISTENT_TEST_DISPLAY".to_string(),
                brightness: 100,
                contrast: 50,
                supports_ddcci: false,
                is_primary: true,
            }],
            handles: vec![PhysicalMonitorHandle {
                physical: None,
                min_brightness: 0,
                max_brightness: 100,
                min_contrast: 0,
                max_contrast: 100,
            }],
        };

        assert!(mgr.set_brightness(99, 50).is_err());
        assert!(mgr.set_contrast(99, 50).is_err());

        // Dummy nonexistent display fails CreateDCW cleanly while clamping & updating target value.
        assert!(mgr.set_brightness(0, 120).is_err());
        assert_eq!(mgr.monitors()[0].brightness, 100);

        mgr.set_all_brightness(60);
        assert_eq!(mgr.monitors()[0].brightness, 60);

        assert!(mgr.set_contrast(0, 80).is_err());
        assert_eq!(mgr.monitors()[0].contrast, 80);
    }
}
