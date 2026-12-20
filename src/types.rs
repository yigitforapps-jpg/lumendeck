#[derive(Clone, Debug)]
pub struct MonitorInfo {
    pub id: usize,
    pub name: String,
    pub device_name: String,
    pub brightness: u32,
    pub contrast: u32,
    pub supports_ddcci: bool,
    pub is_primary: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayPreset {
    Daylight,
    Coding,
    Cinema,
    NightWarm,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LumenConfig {
    pub sync_all: bool,
    pub kelvin: u32,
    pub master_brightness: u32,
    pub master_contrast: u32,
}
