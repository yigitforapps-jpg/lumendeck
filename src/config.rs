use std::fs;
use std::path::{Path, PathBuf};

use windows::core::w;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
};

use crate::types::{DisplayPreset, LumenConfig};

const MIN_KELVIN: u32 = 2700;
const MAX_KELVIN: u32 = 6500;

pub fn default_config() -> LumenConfig {
    LumenConfig {
        sync_all: true,
        kelvin: 6500,
        master_brightness: 80,
        master_contrast: 70,
    }
}

/// Returns `(brightness, contrast, kelvin)` for the given display preset.
pub fn preset_values(p: DisplayPreset) -> (u32, u32, u32) {
    match p {
        DisplayPreset::Daylight => (95, 75, 6500),
        DisplayPreset::Coding => (70, 65, 5000),
        DisplayPreset::Cinema => (55, 85, 4200),
        DisplayPreset::NightWarm => (35, 55, 2900),
    }
}

fn config_file_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(appdata).join("LumenDeck").join("config.json"))
}

fn sanitize_config(cfg: &LumenConfig) -> LumenConfig {
    LumenConfig {
        sync_all: cfg.sync_all,
        kelvin: cfg.kelvin.clamp(MIN_KELVIN, MAX_KELVIN),
        master_brightness: cfg.master_brightness.min(100),
        master_contrast: cfg.master_contrast.min(100),
    }
}

pub(crate) fn serialize_config_json(cfg: &LumenConfig) -> String {
    let clean = sanitize_config(cfg);
    format!(
        "{{\n  \"sync_all\": {},\n  \"kelvin\": {},\n  \"master_brightness\": {},\n  \"master_contrast\": {}\n}}\n",
        clean.sync_all, clean.kelvin, clean.master_brightness, clean.master_contrast
    )
}

pub(crate) fn parse_config_json(input: &str) -> LumenConfig {
    let mut cfg = default_config();
    let bytes = input.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'"' {
            if let Some((key, after_key)) = parse_json_string(bytes, i) {
                let mut j = skip_ws(bytes, after_key);
                if j < bytes.len() && bytes[j] == b':' {
                    j = skip_ws(bytes, j + 1);
                    match key.as_str() {
                        "sync_all" => {
                            if let Some((val, next)) = parse_json_bool(bytes, j) {
                                cfg.sync_all = val;
                                i = next;
                                continue;
                            }
                        }
                        "kelvin" => {
                            if let Some((val, next)) = parse_json_u32(bytes, j) {
                                cfg.kelvin = val.clamp(MIN_KELVIN, MAX_KELVIN);
                                i = next;
                                continue;
                            }
                        }
                        "master_brightness" => {
                            if let Some((val, next)) = parse_json_u32(bytes, j) {
                                cfg.master_brightness = val.min(100);
                                i = next;
                                continue;
                            }
                        }
                        "master_contrast" => {
                            if let Some((val, next)) = parse_json_u32(bytes, j) {
                                cfg.master_contrast = val.min(100);
                                i = next;
                                continue;
                            }
                        }
                        _ => {
                            // Skip string values of unknown keys so embedded colons don't confuse scanning.
                            if j < bytes.len() && bytes[j] == b'"' {
                                if let Some((_, next)) = parse_json_string(bytes, j) {
                                    i = next;
                                    continue;
                                }
                            }
                        }
                    }
                    i = j;
                    continue;
                }
                i = after_key;
                continue;
            }
        }
        i += 1;
    }

    sanitize_config(&cfg)
}

fn skip_ws(bytes: &[u8], mut idx: usize) -> usize {
    while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
        idx += 1;
    }
    idx
}

fn parse_json_string(bytes: &[u8], start: usize) -> Option<(String, usize)> {
    if start >= bytes.len() || bytes[start] != b'"' {
        return None;
    }
    let mut idx = start + 1;
    let mut out = String::new();
    while idx < bytes.len() {
        match bytes[idx] {
            b'\\' => {
                idx += 1;
                if idx < bytes.len() {
                    out.push(bytes[idx] as char);
                    idx += 1;
                }
            }
            b'"' => return Some((out, idx + 1)),
            c => {
                out.push(c as char);
                idx += 1;
            }
        }
    }
    None
}

fn parse_json_bool(bytes: &[u8], start: usize) -> Option<(bool, usize)> {
    if bytes[start..].starts_with(b"true") {
        Some((true, start + 4))
    } else if bytes[start..].starts_with(b"false") {
        Some((false, start + 5))
    } else {
        None
    }
}

fn parse_json_u32(bytes: &[u8], start: usize) -> Option<(u32, usize)> {
    let mut idx = start;
    if idx >= bytes.len() || !bytes[idx].is_ascii_digit() {
        return None;
    }
    let mut val: u64 = 0;
    while idx < bytes.len() && bytes[idx].is_ascii_digit() {
        val = val.saturating_mul(10).saturating_add((bytes[idx] - b'0') as u64);
        idx += 1;
    }
    Some((val.min(u32::MAX as u64) as u32, idx))
}

fn load_config_from(path: &Path) -> LumenConfig {
    match fs::read_to_string(path) {
        Ok(content) => parse_config_json(&content),
        Err(_) => default_config(),
    }
}

fn save_config_to(path: &Path, cfg: &LumenConfig) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let json = serialize_config_json(cfg);
    fs::write(path, json)
}

pub fn load_config() -> LumenConfig {
    match config_file_path() {
        Some(path) => load_config_from(&path),
        None => default_config(),
    }
}

pub fn save_config(cfg: &LumenConfig) {
    if let Some(path) = config_file_path() {
        let _ = save_config_to(&path, cfg);
    }
}

#[allow(dead_code)]
pub fn is_startup_enabled() -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        let status = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
            0,
            KEY_QUERY_VALUE,
            &mut hkey,
        );
        if status != ERROR_SUCCESS {
            return false;
        }
        let exists = RegQueryValueExW(hkey, w!("LumenDeck"), None, None, None, None) == ERROR_SUCCESS;
        let _ = RegCloseKey(hkey);
        exists
    }
}

#[allow(dead_code)]
pub fn set_startup_enabled(enable: bool) -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        let status = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        );
        if status != ERROR_SUCCESS {
            return false;
        }

        let ok = if enable {
            match std::env::current_exe() {
                Ok(exe_path) => {
                    let quoted = format!("\"{}\"", exe_path.display());
                    let wide: Vec<u16> = quoted.encode_utf16().chain(std::iter::once(0)).collect();
                    let byte_slice = std::slice::from_raw_parts(
                        wide.as_ptr().cast::<u8>(),
                        wide.len() * std::mem::size_of::<u16>(),
                    );
                    RegSetValueExW(hkey, w!("LumenDeck"), 0, REG_SZ, Some(byte_slice))
                        == ERROR_SUCCESS
                }
                Err(_) => false,
            }
        } else {
            let del = RegDeleteValueW(hkey, w!("LumenDeck"));
            del == ERROR_SUCCESS || del.0 == 2 // ERROR_FILE_NOT_FOUND means already removed
        };

        let _ = RegCloseKey(hkey);
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_is_within_valid_bounds() {
        let cfg = default_config();
        assert!(cfg.sync_all);
        assert!((MIN_KELVIN..=MAX_KELVIN).contains(&cfg.kelvin));
        assert!(cfg.master_brightness <= 100);
        assert!(cfg.master_contrast <= 100);
    }

    #[test]
    fn preset_values_are_well_formed_and_distinct() {
        let presets = [
            DisplayPreset::Daylight,
            DisplayPreset::Coding,
            DisplayPreset::Cinema,
            DisplayPreset::NightWarm,
        ];
        for p in presets {
            let (br, ct, k) = preset_values(p);
            assert!(br <= 100, "preset {p:?} brightness {br}");
            assert!(ct <= 100, "preset {p:?} contrast {ct}");
            assert!((MIN_KELVIN..=MAX_KELVIN).contains(&k), "preset {p:?} kelvin {k}");
        }
        assert!(preset_values(DisplayPreset::Daylight).2 > preset_values(DisplayPreset::Coding).2);
        assert!(preset_values(DisplayPreset::Coding).2 > preset_values(DisplayPreset::Cinema).2);
        assert!(preset_values(DisplayPreset::Cinema).2 > preset_values(DisplayPreset::NightWarm).2);
    }

    #[test]
    fn json_serialize_and_parse_roundtrip() {
        let original = LumenConfig {
            sync_all: false,
            kelvin: 3800,
            master_brightness: 62,
            master_contrast: 78,
        };
        let json = serialize_config_json(&original);
        let parsed = parse_config_json(&json);
        assert_eq!(parsed, original);
    }

    #[test]
    fn json_parser_clamps_and_handles_missing_or_extra_fields() {
        let raw = r#"{
            "unknown_str": "hello: 123",
            "kelvin": 99999,
            "master_brightness": 150,
            "sync_all": false
        }"#;
        let parsed = parse_config_json(raw);
        assert!(!parsed.sync_all);
        assert_eq!(parsed.kelvin, 6500);
        assert_eq!(parsed.master_brightness, 100);
        assert_eq!(parsed.master_contrast, default_config().master_contrast);

        let low = parse_config_json(r#"{"kelvin": 500}"#);
        assert_eq!(low.kelvin, 2700);
    }

    #[test]
    fn json_parser_handles_corrupt_input_gracefully() {
        assert_eq!(parse_config_json(""), default_config());
        assert_eq!(parse_config_json("not valid json {{{{"), default_config());
    }

    #[test]
    fn save_and_load_roundtrip_on_disk() {
        let temp_path = std::env::temp_dir()
            .join(format!("lumendeck_cfg_test_{}.json", std::process::id()));
        let cfg = LumenConfig {
            sync_all: false,
            kelvin: 4100,
            master_brightness: 45,
            master_contrast: 82,
        };
        save_config_to(&temp_path, &cfg).expect("write config");
        let loaded = load_config_from(&temp_path);
        let _ = fs::remove_file(&temp_path);
        assert_eq!(loaded, cfg);
    }
}
