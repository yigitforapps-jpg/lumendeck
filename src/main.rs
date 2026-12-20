#![windows_subsystem = "windows"]

mod config;
mod ddcci;
mod gamma;
mod tray;
mod types;
mod ui;

use crate::tray::{
    create_lumen_icon, TrayIcon, CMD_EXIT, CMD_PRESET_CODING, CMD_PRESET_DAYLIGHT,
    CMD_PRESET_NIGHT, CMD_RESET_GAMMA, CMD_SHOW_WINDOW, CMD_TOGGLE_STARTUP, WM_TRAY_ICON,
};
use crate::types::DisplayPreset;
use crate::ui::{LumenUi, DEFAULT_WIN_H, DEFAULT_WIN_W};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    GetLastError, ERROR_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, VK_DOWN, VK_L, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW, GetMessageW,
    GetSystemMetrics, GetWindowLongPtrW, IsWindowVisible, LoadCursorW, PostQuitMessage,
    RegisterClassW, SendMessageW, SetForegroundWindow, SetWindowLongPtrW, ShowWindow,
    TranslateMessage, GWLP_USERDATA, IDC_ARROW, MSG, SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_SHOW,
    WM_APP, WM_CAPTURECHANGED, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND,
    WM_HOTKEY, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_PAINT, WM_RBUTTONUP, WM_SIZE, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_POPUP, WS_VISIBLE,
};

const WINDOW_CLASS: &str = "LumenDeckNeuWindow";
const WINDOW_TITLE: &str = "LumenDeck";
const MUTEX_NAME: &str = "Local\\LumenDeckSingleInstanceMutex";

const WM_REVEAL_WINDOW: u32 = WM_APP + 210;

const HOTKEY_BRIGHTNESS_UP: i32 = 1;
const HOTKEY_BRIGHTNESS_DOWN: i32 = 2;
const HOTKEY_TOGGLE_WINDOW: i32 = 3;

struct AppState {
    ui: LumenUi,
    tray: TrayIcon,
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let com_ok = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();

        // Single-instance guard: reveal existing LumenDeck window if already running
        let mutex_name = to_wide(MUTEX_NAME);
        let _mutex = CreateMutexW(None, true, PCWSTR(mutex_name.as_ptr()));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let cls = to_wide(WINDOW_CLASS);
            if let Ok(existing) = FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR::null()) {
                let _ = SendMessageW(existing, WM_REVEAL_WINDOW, WPARAM(1), LPARAM(0));
            }
            if com_ok {
                CoUninitialize();
            }
            return;
        }

        let Ok(hmod) = GetModuleHandleW(None) else {
            if com_ok {
                CoUninitialize();
            }
            return;
        };
        let hinst: HINSTANCE = hmod.into();
        let class_name = to_wide(WINDOW_CLASS);
        let title_name = to_wide(WINDOW_TITLE);

        let wc = WNDCLASSW {
            lpfnWndProc: Some(main_wnd_proc),
            hInstance: hinst,
            hIcon: create_lumen_icon().unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let screen_h = GetSystemMetrics(SM_CYSCREEN);
        let pos_x = ((screen_w - DEFAULT_WIN_W) / 2).max(20);
        let pos_y = ((screen_h - DEFAULT_WIN_H) / 2).max(20);

        let Ok(hwnd) = CreateWindowExW(
            WS_EX_LAYERED,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title_name.as_ptr()),
            WS_POPUP | WS_VISIBLE,
            pos_x,
            pos_y,
            DEFAULT_WIN_W,
            DEFAULT_WIN_H,
            None,
            None,
            hinst,
            None,
        ) else {
            if com_ok {
                CoUninitialize();
            }
            return;
        };

        let dpi = GetDpiForWindow(hwnd).max(96);
        let Ok(ui) = LumenUi::new(hwnd, dpi) else {
            let _ = DestroyWindow(hwnd);
            if com_ok {
                CoUninitialize();
            }
            return;
        };

        let Ok(tray) = TrayIcon::create(hwnd) else {
            let _ = DestroyWindow(hwnd);
            if com_ok {
                CoUninitialize();
            }
            return;
        };

        // Register global hotkeys:
        // Ctrl+Alt+Up (+10% brightness), Ctrl+Alt+Down (-10% brightness), Ctrl+Alt+L (show/hide)
        let mods = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
        let _ = RegisterHotKey(hwnd, HOTKEY_BRIGHTNESS_UP, mods, VK_UP.0 as u32);
        let _ = RegisterHotKey(hwnd, HOTKEY_BRIGHTNESS_DOWN, mods, VK_DOWN.0 as u32);
        let _ = RegisterHotKey(hwnd, HOTKEY_TOGGLE_WINDOW, mods, VK_L.0 as u32);

        tray.show_balloon(
            "LumenDeck Hazır",
            "Ctrl+Alt+↑/↓: Parlaklık ±10%  •  Ctrl+Alt+L: Göster/Gizle",
        );

        let mut app = Box::new(AppState { ui, tray });
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&mut *app as *mut AppState) as isize);

        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        app.ui.invalidate();

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        if com_ok {
            CoUninitialize();
        }
    }
}

unsafe fn toggle_window_visibility(hwnd: HWND, app: &mut AppState, force_show: bool) {
    if force_show || !IsWindowVisible(hwnd).as_bool() {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        app.ui.invalidate();
    } else {
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
}

unsafe extern "system" fn main_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let app = &mut *ptr;

    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            app.ui.render();
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as u32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
            app.ui.resize(w, h);
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as u32;
            app.ui.set_dpi(new_dpi);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            app.ui.on_mouse_move(x, y);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            app.ui.on_lbutton_down(x, y);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            app.ui.on_lbutton_up(x, y);
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            app.ui.on_capture_lost();
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            app.ui.on_mouse_wheel(delta);
            LRESULT(0)
        }
        WM_TIMER => {
            app.ui.on_timer(wparam.0);
            LRESULT(0)
        }
        WM_HOTKEY => {
            match wparam.0 as i32 {
                HOTKEY_BRIGHTNESS_UP => app.ui.step_brightness(10),
                HOTKEY_BRIGHTNESS_DOWN => app.ui.step_brightness(-10),
                HOTKEY_TOGGLE_WINDOW => toggle_window_visibility(hwnd, app, false),
                _ => {}
            }
            LRESULT(0)
        }
        WM_REVEAL_WINDOW => {
            toggle_window_visibility(hwnd, app, wparam.0 == 1);
            LRESULT(0)
        }
        WM_TRAY_ICON => {
            let event = (lparam.0 & 0xFFFF) as u32;
            if event == WM_RBUTTONUP {
                app.tray.show_context_menu();
            } else if event == WM_LBUTTONDBLCLK {
                toggle_window_visibility(hwnd, app, true);
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let cmd = wparam.0 & 0xFFFF;
            match cmd {
                CMD_SHOW_WINDOW => toggle_window_visibility(hwnd, app, true),
                CMD_PRESET_DAYLIGHT => app.ui.apply_preset(DisplayPreset::Daylight),
                CMD_PRESET_CODING => app.ui.apply_preset(DisplayPreset::Coding),
                CMD_PRESET_NIGHT => app.ui.apply_preset(DisplayPreset::NightWarm),
                CMD_RESET_GAMMA => app.ui.reset_gamma_only(),
                CMD_TOGGLE_STARTUP => app.ui.toggle_startup(),
                CMD_EXIT => {
                    let _ = DestroyWindow(hwnd);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = UnregisterHotKey(hwnd, HOTKEY_BRIGHTNESS_UP);
            let _ = UnregisterHotKey(hwnd, HOTKEY_BRIGHTNESS_DOWN);
            let _ = UnregisterHotKey(hwnd, HOTKEY_TOGGLE_WINDOW);
            app.ui.on_exit_cleanup();
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
