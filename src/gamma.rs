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

/// Applies a smooth, strictly-monotonic contrast transfer curve on normalized `t in [0, 1]`.
/// `contrast_pct == 50` is exact linear identity (`y = t`).
/// - `> 50`: S-curve contrast boost (deeper darks, punchier highlights).
/// - `< 50`: gentle lift/compression toward mid-gray (softer, lower contrast).
/// `strength_scale` (`1.0` normal, `< 1.0` GDI-safe retry) scales deviation smoothly.
#[inline]
fn apply_contrast_curve(t: f32, contrast_pct: u32, strength_scale: f32) -> f32 {
    let c = contrast_pct.min(100);
    if c == 50 {
        return t;
    }
    if c > 50 {
        let delta = ((c - 50) as f32 / 50.0) * strength_scale;
        let power = 1.0 + delta * 1.25; // 1.0..=2.25 S-curve
        if t < 0.5 {
            0.5 * (2.0 * t).powf(power)
        } else {
            1.0 - 0.5 * (2.0 * (1.0 - t)).powf(power)
        }
    } else {
        let delta = ((50 - c) as f32 / 50.0) * strength_scale;
        let k = delta * 0.44; // lift shadows & compress highlights toward 0.5
        t * (1.0 - k) + 0.5 * k
    }
}

/// Builds a 3x256 Win32 GDI gamma LUT (`[R, G, B]`) for brightness (`0..=100`),
/// contrast (`0..=100`, 50 = neutral), and Kelvin color temperature (`2700..=6500`).
pub(crate) fn build_gamma_ramp_full(
    brightness_pct: u32,
    contrast_pct: u32,
    kelvin: u32,
    min_channel_scale: f32,
    contrast_strength_scale: f32,
) -> [[u16; 256]; 3] {
    let pct = brightness_pct.min(100) as f32 / 100.0;
    let brightness_scale = 0.20 + 0.80 * pct;
    let (r_mul, g_mul, b_mul) = kelvin_to_rgb_multipliers(kelvin);
    let floor = min_channel_scale.clamp(0.0, 1.0);

    let scales = [
        (brightness_scale * r_mul).clamp(floor, 1.0),
        (brightness_scale * g_mul).clamp(floor, 1.0),
        (brightness_scale * b_mul).clamp(floor, 1.0),
    ];

    let neutral_contrast = contrast_pct.min(100) == 50;
    let mut ramp = [[0u16; 256]; 3];
    for (ch, &scale) in scales.iter().enumerate() {
        let is_identity = neutral_contrast && (scale - 1.0).abs() < 1e-6;
        for i in 0..256usize {
            ramp[ch][i] = if is_identity {
                (i * 257) as u16
            } else {
                let t = i as f32 / 255.0;
                let shaped = apply_contrast_curve(t, contrast_pct, contrast_strength_scale);
                (shaped * 65535.0 * scale).round().clamp(0.0, 65535.0) as u16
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

/// Applies software brightness (`0..=100`), contrast (`0..=100`, 50 = neutral), and Kelvin
/// warmth (`2700..=6500`) to a display device (e.g. `\\.\DISPLAY1`) via Win32 `SetDeviceGammaRamp`.
pub fn apply_monitor_gamma_full(
    device_name: &str,
    brightness_pct: u32,
    contrast_pct: u32,
    kelvin: u32,
) -> bool {
    let clamped_kelvin = kelvin.clamp(MIN_KELVIN, MAX_KELVIN);
    let clamped_contrast = contrast_pct.min(100);
    LAST_KELVIN.store(clamped_kelvin, Ordering::Relaxed);

    let target_ramp = build_gamma_ramp_full(brightness_pct, clamped_contrast, clamped_kelvin, 0.0, 1.0);

    unsafe {
        let hdc = open_display_dc(device_name);
        if hdc.is_invalid() {
            return false;
        }

        let mut current_ramp = [[0u16; 256]; 3];
        let got_current = GetDeviceGammaRamp(hdc.0, current_ramp.as_mut_ptr().cast()) != 0;
        if got_current && current_ramp == target_ramp {
            let _ = DeleteDC(hdc);
            return true;
        }

        let mut ok = SetDeviceGammaRamp(hdc.0, target_ramp.as_ptr().cast()) != 0;
        if !ok {
            // Retry with GDI-safe channel floor and moderated contrast curve so stock Windows
            // GDI gamma validation never silently rejects extreme combinations.
            let safe_ramp = build_gamma_ramp_full(
                brightness_pct,
                clamped_contrast,
                clamped_kelvin,
                GDI_SAFE_FLOOR,
                0.70,
            );
            ok = SetDeviceGammaRamp(hdc.0, safe_ramp.as_ptr().cast()) != 0;
        }

        let _ = DeleteDC(hdc);
        ok
    }
}

/// Backward-compatible helper applying neutral contrast (`50`).
#[allow(dead_code)]
pub fn apply_monitor_gamma(device_name: &str, brightness_pct: u32, kelvin: u32) -> bool {
    apply_monitor_gamma_full(device_name, brightness_pct, 50, kelvin)
}

/// Restores a clean linear 6500K identity gamma ramp (100% brightness, 50% neutral contrast).
pub fn reset_all_gamma(monitors: &[MonitorInfo]) {
    LAST_KELVIN.store(MAX_KELVIN, Ordering::Relaxed);
    if monitors.is_empty() {
        let _ = apply_monitor_gamma_full("", 100, 50, MAX_KELVIN);
        return;
    }

    for monitor in monitors {
        let _ = apply_monitor_gamma_full(&monitor.device_name, 100, 50, MAX_KELVIN);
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

        assert!(g27 > 0.55 && g27 < 0.75, "g27={g27}");
        assert!(b27 > 0.25 && b27 < 0.45, "b27={b27}");
        assert!(g27 < g45 && g45 < g65, "g: {g27} < {g45} < {g65}");
        assert!(b27 < b45 && b45 < b65, "b: {b27} < {b45} < {b65}");
    }

    #[test]
    fn kelvin_clamps_below_and_above_supported_range() {
        assert_eq!(kelvin_to_rgb_multipliers(1000), kelvin_to_rgb_multipliers(2700));
        assert_eq!(kelvin_to_rgb_multipliers(9000), kelvin_to_rgb_multipliers(6500));
    }

    #[test]
    fn gamma_ramp_is_exact_linear_identity_at_full_daylight_neutral_contrast() {
        let ramp = build_gamma_ramp_full(100, 50, 6500, 0.0, 1.0);
        for ch in 0..3 {
            assert_eq!(ramp[ch][0], 0);
            assert_eq!(ramp[ch][255], 65535);
            for i in 0..256 {
                assert_eq!(ramp[ch][i], (i * 257) as u16);
            }
        }
    }

    #[test]
    fn software_contrast_curves_behave_monotonically_and_visibly() {
        let linear = build_gamma_ramp_full(100, 50, 6500, 0.0, 1.0);
        let high = build_gamma_ramp_full(100, 100, 6500, 0.0, 1.0);
        let low = build_gamma_ramp_full(100, 0, 6500, 0.0, 1.0);

        // High contrast deepens darks (i=64) and boosts highlights (i=192)
        assert!(high[0][64] < linear[0][64]);
        assert!(high[0][192] > linear[0][192]);
        assert_eq!(high[0][0], 0);
        assert_eq!(high[0][255], 65535);

        // Low contrast lifts shadows (i=64) and softens highlights (i=192)
        assert!(low[0][64] > linear[0][64]);
        assert!(low[0][192] < linear[0][192]);

        // Both stay strictly non-decreasing
        for ramp in [high, low] {
            for ch in 0..3 {
                for i in 0..255 {
                    assert!(ramp[ch][i] <= ramp[ch][i + 1]);
                }
            }
        }
    }

    #[test]
    fn gamma_ramp_is_strictly_monotonic_for_all_brightness_and_kelvin() {
        for &brightness in &[0u32, 25, 50, 75, 100] {
            for &kelvin in &[2700u32, 3500, 4500, 5500, 6500] {
                let ramp = build_gamma_ramp_full(brightness, 50, kelvin, 0.0, 1.0);
                for ch in 0..3 {
                    assert_eq!(ramp[ch][0], 0);
                    for i in 0..255 {
                        assert!(ramp[ch][i] < ramp[ch][i + 1]);
                    }
                }
                assert!(ramp[0][255] >= ramp[1][255]);
                assert!(ramp[1][255] >= ramp[2][255]);
            }
        }
    }
}
