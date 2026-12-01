#![cfg_attr(not(test), windows_subsystem = "windows")]

mod render;
mod skin;

use skin::{Meter, Skin};
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTimeAsFileTime};
use windows::Win32::System::Threading::{CreateMutexW, CreateWaitableTimerW, INFINITE, SetWaitableTimer};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Result, w};

const FILES: [&str; 2] = ["Escuro.ini", "Claro.ini"];
const POSITION: POINT = POINT { x: 660, y: 175 };
const MINUTE: i64 = 60 * 10_000_000; // in FILETIME units

fn main() {
    if let Err(e) = unsafe { run() } {
        show_error(&e);
    }
}

unsafe fn run() -> std::result::Result<(), String> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mut variant = 0;
        let mut skin = load(variant)?;
        // Only one clock at a time. Windows frees the mutex when the process ends, however it ends.
        let _mutex = CreateMutexW(None, false, w!("Local\\Minuto")).map_err(|e| e.to_string())?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(());
        }
        let window = create_window().map_err(|e| format!("The window could not be created: {e}"))?;
        let timer = CreateWaitableTimerW(None, false, None).map_err(|e| e.to_string())?;
        let (mut shown, mut drawn_before) = (None, false);
        loop {
            let raised = keep_on_desktop(window);

            // Wake at the next minute, as an absolute time. Sleep and clock changes move it too.
            let _ = SetWaitableTimer(timer, &next_minute(), 0, None, None, false);

            let texts = current_texts(&skin);
            if shown.as_ref() != Some(&texts) {
                match render::draw(window, POSITION, &skin, &texts) {
                    Ok(()) => (shown, drawn_before) = (Some(texts), true),
                    Err(_) if drawn_before => {} // try again when it wakes next
                    Err(e) => return Err(format!("Drawing failed: {e}")),
                }
            }

            // Any message also wakes this, including WM_TIMECHANGE and WM_POWERBROADCAST.
            // Nothing announces that Win+D was undone, so that is checked for, but only until then.
            let timeout = if raised { 250 } else { INFINITE };
            MsgWaitForMultipleObjectsEx(Some(&[timer]), timeout, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                match msg.message {
                    WM_RBUTTONUP | WM_QUIT => return Ok(()),
                    WM_LBUTTONDBLCLK => match load(1 - variant) {
                        Ok(other) => {
                            (skin, variant) = (other, 1 - variant);
                            shown = None;
                        }
                        Err(e) => show_error(&e),
                    },
                    _ => {
                        DispatchMessageW(&msg);
                    }
                }
            }
        }
    }
}

fn skins_folder() -> String {
    format!(r"{}\Documents\Relogio", std::env::var("USERPROFILE").unwrap_or_default())
}

fn load(variant: usize) -> std::result::Result<Skin, String> {
    let path = format!(r"{}\{}", skins_folder(), FILES[variant]);
    let bytes = std::fs::read(&path).map_err(|e| format!("{path}\n\nCould not be read: {e}"))?;
    Skin::parse(&bytes).map_err(|e| format!("{path}\n\n{e}"))
}

fn current_texts(skin: &Skin) -> Vec<String> {
    let now = unsafe { GetLocalTime() };
    let text = |m: &Meter| match m {
        Meter::Text(t) => skin::format_time(&t.format, &now).ok(),
        Meter::Image { .. } => None,
    };
    skin.meters.iter().filter_map(text).collect()
}

/// Whole UTC minutes start together with whole local minutes.
fn next_minute() -> i64 {
    let now = unsafe { GetSystemTimeAsFileTime() };
    let now = ((now.dwHighDateTime as i64) << 32) | now.dwLowDateTime as i64;
    (now / MINUTE + 1) * MINUTE
}

unsafe fn create_window() -> Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("Minuto"),
            ..Default::default()
        };
        RegisterClassW(&class);
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.lpszClassName,
            w!("Minuto"),
            WS_POPUP,
            POSITION.x,
            POSITION.y,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )
    }
}

/// The desktop owns the window, and Windows keeps an owned window above its owner. So when Win+D
/// raises the desktop above everything, the clock is raised with it. When the desktop goes back
/// down the clock stays up, so it also has to be put back directly above the desktop.
/// Returns whether the desktop is raised now.
unsafe fn keep_on_desktop(window: HWND) -> bool {
    unsafe {
        let desktop = GetShellWindow();
        if GetWindow(window, GW_OWNER).unwrap_or_default() != desktop {
            SetWindowLongPtrW(window, GWLP_HWNDPARENT, desktop.0 as isize);
        }
        let above_desktop = GetWindow(desktop, GW_HWNDPREV).unwrap_or(HWND_BOTTOM);
        if above_desktop != window {
            let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
            let _ = SetWindowPos(window, Some(above_desktop), 0, 0, 0, 0, keep | SWP_SHOWWINDOW);
        }
        // Normally there is nothing visible below the desktop.
        std::iter::successors(GetWindow(desktop, GW_HWNDNEXT).ok(), |w| GetWindow(*w, GW_HWNDNEXT).ok())
            .any(|w| IsWindowVisible(w).as_bool())
    }
}

unsafe extern "system" fn window_proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(window, msg, w, l) },
    }
}

fn show_error(text: &str) {
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Minuto"), MB_OK | MB_ICONERROR | MB_SETFOREGROUND) };
}
