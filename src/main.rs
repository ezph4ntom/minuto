#![cfg_attr(not(test), windows_subsystem = "windows")]

mod measure;
mod render;
mod settings;
mod skin;

use measure::{Forecasts, Live, Shown};
use skin::Skin;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::System::SystemServices::{MK_CONTROL, MK_SHIFT};
use windows::Win32::System::Threading::{CreateMutexW, CreateWaitableTimerW, GetCurrentThreadId, INFINITE, SetWaitableTimer};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Result, w};

struct Widget {
    name: String,          // its section in Minuto.ini, and its folder
    variants: Vec<String>, // the .ini files in its folder
    variant: usize,
    skin: Skin,
    live: Live,
    window: HWND,
    at: POINT,
    shown: Option<Vec<Shown>>,
    drawn_before: bool,
    locked: bool,
}

/// A widget being moved with the mouse.
struct Drag {
    widget: usize,
    from: POINT,
    start: POINT,
    moved: bool,
}

fn main() {
    if let Err(e) = unsafe { run() } {
        show_error(&e);
    }
}

unsafe fn run() -> std::result::Result<(), String> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let file = settings_file();
        let bytes = std::fs::read(&file).map_err(|e| format!("{file}\n\nCould not be read: {e}"))?;
        let entries = settings::read(&bytes).map_err(|e| format!("{file}\n\n{e}"))?;
        if !entries.iter().any(|e| e.on) {
            return Err(format!("{file}\n\nNo widget is on. Add a section for a widget folder."));
        }
        let mut forecasts = Forecasts::new();
        let mut widgets = Vec::new();
        for entry in entries.iter().filter(|e| e.on) {
            match open(entry, &mut forecasts) {
                Ok(widget) => widgets.push(widget),
                Err(e) => show_error(&e),
            }
        }
        if widgets.is_empty() {
            return Ok(()); // each problem was shown already
        }
        // Only one Minuto at a time. Windows frees the mutex when the process ends, however it ends.
        let _mutex = CreateMutexW(None, false, w!("Local\\Minuto")).map_err(|e| e.to_string())?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(());
        }
        for widget in &mut widgets {
            widget.window = create_window(widget.at).map_err(|e| format!("The window could not be created: {e}"))?;
        }
        let timer = CreateWaitableTimerW(None, false, None).map_err(|e| e.to_string())?;
        let thread = GetCurrentThreadId();
        let mut drag: Option<Drag> = None;
        loop {
            let windows: Vec<HWND> = widgets.iter().map(|w| w.window).collect();
            let raised = keep_on_desktop(&windows);
            let now = utc_now();
            forecasts.update(now, thread, widgets.iter().map(|w| &w.live));

            // Wake when something may change, as an absolute time. Sleep and clock changes move it too.
            let mut wake = forecasts.next_fetch();
            for widget in &mut widgets {
                let shown = widget.live.shown(&widget.skin, now, &forecasts);
                if widget.shown.as_ref() != Some(&shown) {
                    match render::draw(widget.window, widget.at, &widget.skin, &shown, 255) {
                        Ok(()) => (widget.shown, widget.drawn_before) = (Some(shown), true),
                        Err(_) if widget.drawn_before => {} // try again when it wakes next
                        Err(e) => return Err(format!("Drawing {} failed: {e}", widget.name)),
                    }
                }
                wake = wake.min(widget.live.next_change(&widget.skin, now));
            }
            let _ = SetWaitableTimer(timer, &wake, 0, None, None, false);

            // Any message also wakes this, including WM_TIMECHANGE and WM_POWERBROADCAST.
            // Nothing announces that Win+D was undone, so that is checked for, but only until then.
            let timeout = if raised { 250 } else { INFINITE };
            MsgWaitForMultipleObjectsEx(Some(&[timer]), timeout, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let index = widgets.iter().position(|w| w.window == msg.hwnd);
                match (msg.message, index) {
                    (WM_QUIT, _) => return Ok(()),
                    (WM_RBUTTONUP, Some(i)) => {
                        end_drag(&mut drag, &widgets);
                        let folders = widget_folders();
                        match menu(&widgets, i, &folders, msg.pt) {
                            LOCK => lock(&mut widgets, i),
                            QUIT => return Ok(()),
                            id if id >= CHOICES => choose(&mut widgets[i], id - CHOICES, &mut forecasts),
                            id if id >= WIDGETS => {
                                if let Err(e) = toggle(&mut widgets, &folders[id - WIDGETS], msg.pt, &mut forecasts) {
                                    show_error(&e);
                                }
                            }
                            id if id >= STYLES => restyle(&mut widgets[i], id - STYLES, &mut forecasts),
                            _ => {} // closed without choosing
                        }
                    }
                    // Ctrl + click locks every widget where it is, or unlocks them.
                    (WM_LBUTTONDOWN, Some(i)) if control(&msg) => lock(&mut widgets, i),
                    (WM_LBUTTONDOWN, Some(i)) if !widgets[i].locked => {
                        SetCapture(msg.hwnd);
                        drag = Some(Drag { widget: i, from: msg.pt, start: widgets[i].at, moved: false });
                    }
                    (WM_MOUSEMOVE, _) => {
                        if let Some(d) = &mut drag {
                            let mut at = POINT { x: d.start.x + msg.pt.x - d.from.x, y: d.start.y + msg.pt.y - d.from.y };
                            // Holding Shift moves it freely.
                            if msg.wParam.0 & MK_SHIFT.0 as usize == 0 {
                                at = snap(at, d.widget, &widgets, msg.pt);
                            }
                            let w = &mut widgets[d.widget];
                            if at != w.at {
                                let keep = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
                                let _ = SetWindowPos(w.window, None, at.x, at.y, 0, 0, keep);
                                (w.at, d.moved) = (at, true);
                            }
                        }
                    }
                    (WM_LBUTTONUP, _) => {
                        end_drag(&mut drag, &widgets);
                    }
                    (WM_LBUTTONDBLCLK, Some(i)) if !control(&msg) => {
                        let next = (widgets[i].variant + 1) % widgets[i].variants.len();
                        restyle(&mut widgets[i], next, &mut forecasts);
                    }
                    _ => {
                        DispatchMessageW(&msg);
                    }
                }
            }
        }
    }
}

/// Where the settings and the widget folders are.
fn folder() -> String {
    format!(r"{}\Documents\Minuto", std::env::var("USERPROFILE").unwrap_or_default())
}

fn settings_file() -> String {
    format!(r"{}\Minuto.ini", folder())
}

fn open(entry: &settings::Entry, forecasts: &mut Forecasts) -> std::result::Result<Widget, String> {
    let path = format!(r"{}\{}", folder(), entry.name);
    let files = std::fs::read_dir(&path).map_err(|e| format!("{path}\n\nCould not be read: {e}"))?;
    let mut variants: Vec<String> = files
        .filter_map(|f| f.ok()?.file_name().into_string().ok())
        .filter(|name| name.to_lowercase().ends_with(".ini"))
        .collect();
    variants.sort_by_key(|name| name.to_lowercase());
    let variant = match &entry.variant {
        None if variants.is_empty() => return Err(format!("{path}\n\nThere is no .ini file in this folder.")),
        None => 0,
        Some(wanted) => variants.iter().position(|v| v.eq_ignore_ascii_case(wanted)).ok_or(format!(
            "{}\n\n[{}] Variant: there is no {wanted} in {path}",
            settings_file(),
            entry.name
        ))?,
    };
    let (skin, live) = load(&entry.name, &variants[variant], forecasts)?;
    let at = POINT { x: entry.at.0, y: entry.at.1 };
    let window = HWND::default(); // made once Minuto knows it is the only one running
    let (name, shown, locked) = (entry.name.clone(), None, entry.locked);
    Ok(Widget { name, variants, variant, skin, live, window, at, shown, drawn_before: false, locked })
}

fn load(widget: &str, file: &str, forecasts: &mut Forecasts) -> std::result::Result<(Skin, Live), String> {
    let path = format!(r"{}\{widget}\{file}", folder());
    let bytes = std::fs::read(&path).map_err(|e| format!("{path}\n\nCould not be read: {e}"))?;
    let skin = Skin::parse(&bytes).map_err(|e| format!("{path}\n\n{e}"))?;
    let live = Live::new(&skin, forecasts).map_err(|e| format!("{path}\n\n{e}"))?;
    Ok((skin, live))
}

// What the menu returns: one of these, or an index added to one of the last three. 0 is nothing.
const LOCK: usize = 1;
const QUIT: usize = 2;
const STYLES: usize = 1000;
const WIDGETS: usize = 2000;
const CHOICES: usize = 3000; // 100 for each thing that can be chosen

/// Shows the right-click menu of widget `index` and returns what was chosen.
unsafe fn menu(widgets: &[Widget], index: usize, folders: &[String], at: POINT) -> usize {
    unsafe {
        let add = |menu: HMENU, flags: MENU_ITEM_FLAGS, id: usize, text: &str| {
            let _ = AppendMenuW(menu, flags, id, &HSTRING::from(text.replace('&', "&&")));
        };
        let check = |on: bool| if on { MF_CHECKED } else { MF_UNCHECKED };
        let new = || CreatePopupMenu().unwrap_or_default();
        let (all, styles, shown) = (new(), new(), new());
        let widget = &widgets[index];
        for (i, file) in widget.variants.iter().enumerate().take(WIDGETS - STYLES) {
            add(styles, check(i == widget.variant), STYLES + i, &file[..file.len() - ".ini".len()]);
        }
        for (i, name) in folders.iter().enumerate().take(CHOICES - WIDGETS) {
            let on = find(widgets, name).is_some();
            // The last widget stays, because without one there is nothing to right-click.
            let last = if on && widgets.len() == 1 { MF_GRAYED } else { MF_ENABLED };
            add(shown, check(on) | last, WIDGETS + i, name);
        }
        add(all, check(widget.locked), LOCK, "Lock");
        add(all, MF_POPUP, styles.0 as usize, "Style");
        add(all, MF_POPUP, shown.0 as usize, "Widgets");
        add(all, MF_SEPARATOR, 0, "");
        for (i, choice) in widget.skin.menu.iter().enumerate() {
            let options = new();
            for (j, (name, _)) in choice.options.iter().enumerate().take(100) {
                add(options, check(choice.chosen == Some(j)), CHOICES + i * 100 + j, name);
            }
            add(all, MF_POPUP, options.0 as usize, &choice.name);
        }
        if !widget.skin.menu.is_empty() {
            add(all, MF_SEPARATOR, 0, "");
        }
        add(all, MF_STRING, QUIT, "Quit");

        // A menu closes on a click elsewhere only if its window is in front. A widget must not come
        // to the front, as the desktop that owns it could follow, so a hidden window does.
        let before = GetForegroundWindow();
        let (style, none) = (WS_EX_TOOLWINDOW, w!(""));
        let front = CreateWindowExW(style, w!("STATIC"), none, WS_POPUP, 0, 0, 0, 0, None, None, None, None);
        let mut chosen = 0;
        if let Ok(front) = front {
            let _ = SetForegroundWindow(front);
            let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
            chosen = TrackPopupMenuEx(all, flags.0, at.x, at.y, front, None).0 as usize;
            if GetForegroundWindow() == front {
                let _ = SetForegroundWindow(before);
            }
            let _ = DestroyWindow(front);
        }
        let _ = DestroyMenu(all); // and those inside it
        chosen
    }
}

fn find(widgets: &[Widget], name: &str) -> Option<usize> {
    widgets.iter().position(|w| w.name.eq_ignore_ascii_case(name))
}

/// The folders that can be widgets, by name.
fn widget_folders() -> Vec<String> {
    let entries = std::fs::read_dir(folder()).into_iter().flatten().flatten();
    let mut names: Vec<String> =
        entries.filter(|e| e.path().is_dir()).filter_map(|e| e.file_name().into_string().ok()).collect();
    names.sort_by_key(|name| name.to_lowercase());
    names
}

/// Locks every widget where it is, or unlocks them if widget `index` is locked.
fn lock(widgets: &mut [Widget], index: usize) {
    let locked = !widgets[index].locked;
    for w in &mut *widgets {
        w.locked = locked;
        save(&w.name, &[("Locked", if locked { "1" } else { "0" })]);
    }
    blink(widgets, if locked { 1 } else { 2 });
}

/// Writes a choice from the menu in the widget's file, and shows it.
fn choose(w: &mut Widget, id: usize, forecasts: &mut Forecasts) {
    let choice = &w.skin.menu[id / 100];
    let path = format!(r"{}\{}\{}", folder(), w.name, w.variants[w.variant]);
    let result = std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|text| {
        let text = settings::set(&text, "Variables", &choice.name, &choice.options[id % 100].1);
        Skin::parse(text.as_bytes())?; // a bad choice must not reach the file
        std::fs::write(&path, text).map_err(|e| e.to_string())
    });
    match result {
        Ok(()) => restyle(w, w.variant, forecasts),
        Err(e) => show_error(&format!("{path}\n\n{e}")),
    }
}

/// Shows another of the widget's variants, with its centre where it was.
fn restyle(w: &mut Widget, variant: usize, forecasts: &mut Forecasts) {
    match load(&w.name, &w.variants[variant], forecasts) {
        Ok((skin, live)) => {
            w.at.x += w.skin.width / 2 - skin.width / 2;
            (w.skin, w.live, w.variant, w.shown) = (skin, live, variant, None);
            save(&w.name, &[("Variant", &w.variants[variant]), ("X", &w.at.x.to_string())]);
        }
        Err(e) => show_error(&e),
    }
}

/// Turns a widget off, or on. One that was never on appears at `at`.
fn toggle(
    widgets: &mut Vec<Widget>,
    name: &str,
    at: POINT,
    forecasts: &mut Forecasts,
) -> std::result::Result<(), String> {
    if let Some(i) = find(widgets, name) {
        let window = widgets.remove(i).window;
        unsafe {
            let _ = DestroyWindow(window);
            // window_proc asks to quit when a window is destroyed. Not this time.
            let _ = PeekMessageW(&mut MSG::default(), None, WM_QUIT, WM_QUIT, PM_REMOVE);
        }
        save(name, &[("Active", "0")]);
        return Ok(());
    }
    let file = settings_file();
    let bytes = std::fs::read(&file).map_err(|e| format!("{file}\n\nCould not be read: {e}"))?;
    let entries = settings::read(&bytes).map_err(|e| format!("{file}\n\n{e}"))?;
    let known = entries.into_iter().find(|e| e.name.eq_ignore_ascii_case(name));
    let new = settings::Entry { name: name.into(), at: (at.x, at.y), variant: None, locked: false, on: true };
    let mut widget = open(&known.unwrap_or(new), forecasts)?;
    widget.locked = widgets.first().is_some_and(|w| w.locked);
    widget.window = unsafe { create_window(widget.at) }.map_err(|e| format!("The window could not be created: {e}"))?;
    let (x, y, locked) = (widget.at.x.to_string(), widget.at.y.to_string(), if widget.locked { "1" } else { "0" });
    save(name, &[("Active", "1"), ("X", &x), ("Y", &y), ("Locked", locked)]);
    widgets.push(widget);
    Ok(())
}

/// Whether Ctrl was held during a mouse message.
fn control(msg: &MSG) -> bool {
    msg.wParam.0 & MK_CONTROL.0 as usize != 0
}

/// Fades the widgets out and back in, `times` times, to show that the lock changed.
fn blink(widgets: &[Widget], times: usize) {
    for _ in 0..times {
        for opacity in [60, 255] {
            for w in widgets {
                if let Some(shown) = &w.shown {
                    let _ = render::draw(w.window, w.at, &w.skin, shown, opacity);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(140));
        }
    }
}

/// Remembers a change in Minuto.ini, so it is still there next time.
fn save(widget: &str, changes: &[(&str, &str)]) {
    let file = settings_file();
    let result = std::fs::read_to_string(&file).and_then(|mut text| {
        for (key, value) in changes {
            text = settings::set(&text, widget, key, value);
        }
        std::fs::write(&file, text)
    });
    if let Err(e) = result {
        show_error(&format!("{file}\n\nCould not be saved: {e}"));
    }
}

/// Ends a drag, and remembers where the widget was left.
fn end_drag(drag: &mut Option<Drag>, widgets: &[Widget]) {
    let _ = unsafe { ReleaseCapture() };
    if let Some(d) = drag.take().filter(|d| d.moved) {
        let w = &widgets[d.widget];
        save(&w.name, &[("X", &w.at.x.to_string()), ("Y", &w.at.y.to_string())]);
    }
}

/// How close, in pixels, an edge or centre must come to a guide to jump onto it.
const SNAP: i32 = 10;

/// Moves a dragged widget onto the nearest guide: the edges and centre of the screen it is on,
/// without the taskbar, and the edges and centres of the other widgets.
fn snap(at: POINT, index: usize, widgets: &[Widget], cursor: POINT) -> POINT {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = unsafe { GetMonitorInfoW(MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST), &mut info) };
    let work = info.rcWork;
    let screen = (work.left, work.top, work.right - work.left, work.bottom - work.top);
    let others = widgets.iter().enumerate().filter(|(i, _)| *i != index);
    let boxes = others.map(|(_, w)| (w.at.x, w.at.y, w.skin.width, w.skin.height));
    let (mut xs, mut ys) = (Vec::new(), Vec::new());
    for (x, y, width, height) in boxes.chain([screen]) {
        xs.extend([x, x + width / 2, x + width]);
        ys.extend([y, y + height / 2, y + height]);
    }
    let me = &widgets[index].skin;
    POINT { x: snap_axis(at.x, me.width, &xs), y: snap_axis(at.y, me.height, &ys) }
}

/// The start of a span of `length` moved so that its start, middle or end is on the closest guide.
fn snap_axis(start: i32, length: i32, guides: &[i32]) -> i32 {
    let moves = guides.iter().flat_map(|g| [0, length / 2, length].map(|offset| g - (start + offset)));
    moves.filter(|m| m.abs() <= SNAP).min_by_key(|m| m.abs()).map_or(start, |m| start + m)
}

fn utc_now() -> i64 {
    let now = unsafe { GetSystemTimeAsFileTime() };
    ((now.dwHighDateTime as i64) << 32) | now.dwLowDateTime as i64
}

unsafe fn create_window(at: POINT) -> Result<HWND> {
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
        RegisterClassW(&class); // fails harmlessly for the second widget, as the class is there
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.lpszClassName,
            w!("Minuto"),
            WS_POPUP,
            at.x,
            at.y,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )
    }
}

/// The desktop owns the widgets, and Windows keeps owned windows above their owner. So when Win+D
/// raises the desktop above everything, the widgets are raised with it. When the desktop goes back
/// down they stay up, so they also have to be put back directly above the desktop.
/// Returns whether the desktop is raised now.
unsafe fn keep_on_desktop(windows: &[HWND]) -> bool {
    unsafe {
        let desktop = GetShellWindow();
        let below = |w: HWND| GetWindow(w, GW_HWNDNEXT).ok();
        for &window in windows {
            if GetWindow(window, GW_OWNER).unwrap_or_default() != desktop {
                SetWindowLongPtrW(window, GWLP_HWNDPARENT, desktop.0 as isize);
            }
            // In place if there are only widgets between it and the desktop.
            let mut under = std::iter::successors(below(window), |w| below(*w));
            if under.find(|w| !windows.contains(w)) != Some(desktop) || !IsWindowVisible(window).as_bool() {
                let above_desktop = GetWindow(desktop, GW_HWNDPREV).unwrap_or(HWND_BOTTOM);
                let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
                let _ = SetWindowPos(window, Some(above_desktop), 0, 0, 0, 0, keep | SWP_SHOWWINDOW);
            }
        }
        // Normally there is nothing visible below the desktop.
        std::iter::successors(below(desktop), |w| below(*w)).any(|w| IsWindowVisible(w).as_bool())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapping() {
        let guides = [0, 960, 1920];
        assert_eq!(snap_axis(655, 600, &guides), 660); // the middle goes to 960
        assert_eq!(snap_axis(640, 600, &guides), 640); // 20 px away: left alone
        assert_eq!(snap_axis(-8, 600, &guides), 0); // the left edge
        assert_eq!(snap_axis(1325, 600, &guides), 1320); // the right edge
        assert_eq!(snap_axis(100, 600, &[]), 100);
        assert_eq!(snap_axis(357, 600, &[660, 655]), 355); // the closest guide wins
    }
}
