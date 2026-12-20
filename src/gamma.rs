use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::core::{w, PCWSTR};
use windows::Win32::Graphics::Gdi::{CreateDCW, DeleteDC, HDC};

use crate::types::MonitorInfo;

const MIN_KELVIN: u32 = 2700;
const MAX_KELVIN: u32 = 6500;
const GDI_SAFE_FLOOR: f32 = 0.50;

static LAST_KELVIN: AtomicU32 = AtomicU32::new(MAX_KELVIN);

#[link(name = "gdi32")]
extern "system" {
    fn GetDeviceGammaRamp(hdc: *mut c_void, lpramp: *mut c_void) -> i32;
    fn SetDeviceGammaRamp(hdc: *mut c_void, lpramp: *const c_void) -> i32;
}

pub(crate) fn current_kelvin() -> u32 {
    LAST_KELVIN.load(Ordering::Relaxed)
}

fn raw_green(temp: f64) -> f64 {
    (99.470_802_586_1 * temp.ln() - 161.119_568_166_1).clamp(0.0, 255.0)
}

fn raw_blue(temp: f64) -> f64 {
    if temp <= 19.0 {
        0.0
    } else {
        (138.517_731_223_1 * (temp - 10.0).ln() - 305.044_792_730_7).clamp(0.0, 255.0)
    }
}

/// Converts a color temperature in Kelvin (`2700..=6500`) into normalized RGB multipliers
/// in `[0.0, 1.0]`, calibrated so `6500K` (D65 daylight) is exactly `(1.0, 1.0, 1.0)`.
pub fn kelvin_to_rgb_multipliers(kelvin: u32) -> (f32, f32, f32) {
    let clamped = kelvin.clamp(MIN_KELVIN, MAX_KELVIN);
    if clamped >= MAX_KELVIN {
        return (1.0, 1.0, 1.0);
    }

    let temp = clamped as f64 / 100.0;
    let ref_temp = MAX_KELVIN as f64 / 100.0;

    let g = (raw_green(temp) / raw_green(ref_temp)).clamp(0.0, 1.0) as f32;
    let b = (raw_blue(temp) / raw_blue(ref_temp)).clamp(0.0, 1.0) as f32;
    (1.0, g, b)
}

/// Builds a 3x256 Win32 GDI gamma LUT (`[R, G, B]`) for the requested brightness (`0..=100`)
/// and Kelvin color temperature (`2700..=6500`).
///
/// At `brightness_pct == 100` and `kelvin == 6500`, this yields the exact linear identity ramp
/// `[0, 257, 514, ..., 65535]`.
pub(crate) fn build_gamma_ramp(
    brightness_pct: u32,
    kelvin: u32,
    min_channel_scale: f32,
) -> [[u16; 256]; 3] {
    let pct = brightness_pct.min(100) as f32 / 100.0;
    // Keep a safe 20% visibility floor at 0% so software dimming never blacks out a display.
    let brightness_scale = 0.20 + 0.80 * pct;
    let (r_mul, g_mul, b_mul) = kelvin_to_rgb_multipliers(kelvin);
    let floor = min_channel_scale.clamp(0.0, 1.0);

    let scales = [
        (brightness_scale * r_mul).clamp(floor, 1.0),
        (brightness_scale * g_mul).clamp(floor, 1.0),
        (brightness_scale * b_mul).clamp(floor, 1.0),
    ];

    let mut ramp = [[0u16; 256]; 3];
    for (ch, &scale) in scales.iter().enumerate() {
        let is_identity = (scale - 1.0).abs() < 1e-6;
        for i in 0..256usize {
            ramp[ch][i] = if is_identity {
                (i * 257) as u16
            } else {
                ((i as f32 * 257.0) * scale).round().clamp(0.0, 65535.0) as u16
            };
        }
    }
    ramp
}

unsafe fn open_display_dc(device_name: &str) -> HDC {
    if device_name.is_empty() {
        CreateDCW(w!("DISPLAY"), PCWSTR::null(), PCWSTR::null(), None)
    } else {
        let wide: Vec<u16> = device_name
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        CreateDCW(PCWSTR::null(), PCWSTR(wide.as_ptr()), PCWSTR::null(), None)
    }
}

/// Applies software brightness (`0..=100`) and Kelvin warmth (`2700..=6500`) to a display
/// device (e.g. `\\.\DISPLAY1`) via Win32 `SetDeviceGammaRamp`.
pub fn apply_monitor_gamma(device_name: &str, brightness_pct: u32, kelvin: u32) -> bool {
    let clamped_kelvin = kelvin.clamp(MIN_KELVIN, MAX_KELVIN);
    LAST_KELVIN.store(clamped_kelvin, Ordering::Relaxed);

    let target_ramp = build_gamma_ramp(brightness_pct, clamped_kelvin, 0.0);

    unsafe {
        let hdc = open_display_dc(device_name);
        if hdc.is_invalid() {
            return false;
        }

        // Skip redundant driver writes when the current LUT already matches the target ramp.
        let mut current_ramp = [[0u16; 256]; 3];
        let got_current = GetDeviceGammaRamp(hdc.0, current_ramp.as_mut_ptr().cast()) != 0;
        if got_current && current_ramp == target_ramp {
            let _ = DeleteDC(hdc);
            return true;
        }

        let mut ok = SetDeviceGammaRamp(hdc.0, target_ramp.as_ptr().cast()) != 0;
        if !ok && (brightness_pct < 100 || clamped_kelvin < MAX_KELVIN) {
            // Stock Windows GDI validates gamma curves against an internal ~50% range limit
            // unless GdiIcmGammaRange is unlocked; retry with a GDI-safe channel floor.
            let safe_ramp = build_gamma_ramp(brightness_pct, clamped_kelvin, GDI_SAFE_FLOOR);
            ok = SetDeviceGammaRamp(hdc.0, safe_ramp.as_ptr().cast()) != 0;
        }

        let _ = DeleteDC(hdc);
        ok
    }
}

/// Restores a clean linear 6500K identity gamma ramp on every monitor (or the primary display
/// if `monitors` is empty).
pub fn reset_all_gamma(monitors: &[MonitorInfo]) {
    LAST_KELVIN.store(MAX_KELVIN, Ordering::Relaxed);
    if monitors.is_empty() {
        let _ = apply_monitor_gamma("", 100, MAX_KELVIN);
        return;
    }

    for monitor in monitors {
        let _ = apply_monitor_gamma(&monitor.device_name, 100, MAX_KELVIN);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kelvin_6500_is_exact_neutral_white() {
        let (r, g, b) = kelvin_to_rgb_multipliers(6500);
        assert_eq!((r, g, b), (1.0, 1.0, 1.0));
    }

    #[test]
    fn kelvin_2700_4500_6500_warmth_math_and_ordering() {
        let (r27, g27, b27) = kelvin_to_rgb_multipliers(2700);
        let (r45, g45, b45) = kelvin_to_rgb_multipliers(4500);
        let (r65, g65, b65) = kelvin_to_rgb_multipliers(6500);

        assert!((r27 - 1.0).abs() < 1e-6);
        assert!((r45 - 1.0).abs() < 1e-6);
        assert!((r65 - 1.0).abs() < 1e-6);

        // Warm 2700K reduces blue strongly and green moderately.
        assert!(g27 > 0.55 && g27 < 0.75, "g27={g27}");
        assert!(b27 > 0.25 && b27 < 0.45, "b27={b27}");

        // Neutral-warm 4500K sits strictly between 2700K and 6500K.
        assert!(g27 < g45 && g45 < g65, "g: {g27} < {g45} < {g65}");
        assert!(b27 < b45 && b45 < b65, "b: {b27} < {b45} < {b65}");
        assert!(b27 < g27 && g27 < r27);
        assert!(b45 < g45 && g45 < r45);
    }

    #[test]
    fn kelvin_clamps_below_and_above_supported_range() {
        assert_eq!(kelvin_to_rgb_multipliers(1000), kelvin_to_rgb_multipliers(2700));
        assert_eq!(kelvin_to_rgb_multipliers(9000), kelvin_to_rgb_multipliers(6500));
    }

    #[test]
    fn gamma_ramp_is_exact_linear_identity_at_full_daylight() {
        let ramp = build_gamma_ramp(100, 6500, 0.0);
        for ch in 0..3 {
            assert_eq!(ramp[ch][0], 0);
            assert_eq!(ramp[ch][255], 65535);
            for i in 0..256 {
                assert_eq!(ramp[ch][i], (i * 257) as u16);
            }
        }
    }

    #[test]
    fn gamma_ramp_is_strictly_monotonic_for_all_brightness_and_kelvin() {
        for &brightness in &[0u32, 25, 50, 75, 100] {
            for &kelvin in &[2700u32, 3500, 4500, 5500, 6500] {
                let ramp = build_gamma_ramp(brightness, kelvin, 0.0);
                for ch in 0..3 {
                    assert_eq!(ramp[ch][0], 0);
                    for i in 0..255 {
                        assert!(
                            ramp[ch][i] < ramp[ch][i + 1],
                            "non-monotonic at br={brightness} K={kelvin} ch={ch} i={i}: {} >= {}",
                            ramp[ch][i],
                            ramp[ch][i + 1]
                        );
                    }
                }
                // Warm temperatures must keep R >= G >= B at peak white.
                assert!(ramp[0][255] >= ramp[1][255]);
                assert!(ramp[1][255] >= ramp[2][255]);
            }
        }
    }
}
