//! Battery Check: shows what the power and battery settings are doing right now, and reminds
//! you when the PC is stuck in power saving while plugged in. It only ever reads.
//!
//! Win32 window + tray, Direct2D/DirectWrite drawing (ui.rs), reads on a worker thread (reader.rs).

#![windows_subsystem = "windows"]

mod advice;
mod model;
mod reader;
mod reminder;
mod tray;
mod ui;

use std::cell::RefCell;
use std::time::Instant;

use windows::core::{w, PCSTR, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, COLORREF, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WAIT_OBJECT_0, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, EndPaint, GetMonitorInfoW, InvalidateRect, MonitorFromPoint, UpdateWindow, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, PAINTSTRUCT,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::System::Threading::{CreateEventW, CreateMutexW, SetEvent, WaitForSingleObject, INFINITE};
use windows::Win32::UI::Controls::{
    InitCommonControlsEx, LoadIconMetric, SetScrollInfo, SetWindowTheme, ICC_STANDARD_CLASSES, ICC_WIN95_CLASSES, INITCOMMONCONTROLSEX,
    LIM_LARGE, LIM_SMALL, TOOLTIPS_CLASSW, TTF_SUBCLASS, TTM_ADDTOOLW, TTM_NEWTOOLRECTW, TTM_SETMAXTIPWIDTH, TTS_ALWAYSTIP,
    TTS_NOPREFIX, TTTOOLINFOW,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_DOWN, VK_END, VK_HOME, VK_NEXT, VK_PRIOR, VK_RETURN, VK_SHIFT,
    VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use model::{AlertLevel, PowerSnapshot};
use ui::{Action, Doc, Page, PaintState, Renderer};

const CLASS: PCWSTR = w!("TimWJT.BatteryCheck.Main");
/// Same names as the old .NET build, so an old and a new copy never both run.
const INSTANCE: PCWSTR = w!("BatteryCheck.TimWJT.SingleInstance");
const SHOW_EVENT: PCWSTR = w!("BatteryCheck.TimWJT.SingleInstance.Show");

const WM_APP_READ: u32 = WM_APP + 1;
const WM_APP_SHOW: u32 = WM_APP + 3;
const TIMER_READ: usize = 1;
const TIMER_TRAY: usize = 2;
/// Every 5 seconds while the window is open; every 30 while it's only in the tray, where a
/// plug/unplug still triggers an instant re-read.
const VISIBLE_MS: u32 = 5_000;
const HIDDEN_MS: u32 = 30_000;

const WINDOW_W: f32 = 860.0;
const WINDOW_H: f32 = 900.0;
const MIN_W: f32 = 520.0;
const MIN_H: f32 = 480.0;
const WHEEL_STEP: f32 = 48.0;

struct App {
    hwnd: HWND,
    renderer: Option<Renderer>,
    doc: Option<Doc>,
    tray: tray::Tray,
    tray_tries: u32,
    tooltip: HWND,
    last: Option<PowerSnapshot>,
    alerts: Vec<model::Alert>,
    updated: String,
    reminder: reminder::Reminder,
    show_all: bool,
    remind: bool,
    told_about_tray: bool,
    quitting: bool,
    reading: bool,
    dark: bool,
    scroll: f32,
    hover: Option<Action>,
    focus: Option<Action>,
    tracking_mouse: bool,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` on the app state. Returns `None` if the state is already borrowed (a modal loop or
/// a message sent while handling another), so callers must not hold it across window calls.
fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

fn main() {
    let start_hidden = std::env::args().skip(1).any(|a| a.eq_ignore_ascii_case("--tray"));

    unsafe {
        // Only one copy runs. A second launch just brings the first window forward (unless it
        // was a --tray start, such as a second startup shortcut: then it stays quiet).
        let mutex = CreateMutexW(None, true, INSTANCE);
        let first = mutex.is_ok() && GetLastError() != ERROR_ALREADY_EXISTS;
        let Ok(show_event) = CreateEventW(None, false, false, SHOW_EVENT) else { return };
        if !first {
            if !start_hidden {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                let _ = SetEvent(show_event);
            }
            let _ = CloseHandle(show_event);
            return;
        }

        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES | ICC_WIN95_CLASSES,
        };
        let _ = InitCommonControlsEx(&icc);

        let dark = windows_uses_dark();
        use_dark_menus(dark);
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: LoadIconMetric(Some(hinst.into()), PCWSTR(1 as _), LIM_LARGE).unwrap_or_default(),
            hIconSm: LoadIconMetric(Some(hinst.into()), PCWSTR(1 as _), LIM_SMALL).unwrap_or_default(),
            hbrBackground: CreateSolidBrush(COLORREF(ui::bg_colorref(dark))),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        tray::register_taskbar_created();

        let (x, y, cw, ch) = initial_rect();
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            CLASS,
            w!("Battery Check"),
            WS_OVERLAPPEDWINDOW | WS_VSCROLL,
            x,
            y,
            cw,
            ch,
            None,
            None,
            Some(hinst.into()),
            None,
        ) else {
            return;
        };

        let tooltip = make_tooltip(hwnd);
        let tray = tray::Tray::new(hwnd);
        let tray_ok = tray.is_added();
        APP.with(|a| {
            *a.borrow_mut() = Some(App {
                hwnd,
                renderer: None,
                doc: None,
                tray,
                tray_tries: 0,
                tooltip,
                last: None,
                alerts: Vec::new(),
                updated: String::new(),
                reminder: reminder::Reminder::default(),
                show_all: false,
                // Closing the window quits, unless it was started in the tray (--tray) for reminders.
                remind: start_hidden,
                told_about_tray: start_hidden,
                quitting: false,
                reading: false,
                dark,
                scroll: 0.0,
                hover: None,
                focus: None,
                tracking_mouse: false,
            })
        });
        if !tray_ok {
            // Explorer isn't up yet (signing in): keep trying for a minute.
            SetTimer(Some(hwnd), TIMER_TRAY, 2_000, None);
        }
        apply_theme(hwnd, dark);

        // Wait for "show yourself" from a second launch.
        let raw_hwnd = hwnd.0 as isize;
        let raw_event = show_event.0 as isize;
        std::thread::spawn(move || loop {
            if WaitForSingleObject(HANDLE(raw_event as _), INFINITE) != WAIT_OBJECT_0 {
                break;
            }
            let _ = PostMessageW(Some(HWND(raw_hwnd as _)), WM_APP_SHOW, WPARAM(0), LPARAM(0));
        });

        // Hidden-to-tray with no tray icon would leave no way back in, so show the window then.
        let hidden = start_hidden && tray_ok;
        SetTimer(Some(hwnd), TIMER_READ, if hidden { HIDDEN_MS } else { VISIBLE_MS }, None);
        if !hidden {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = UpdateWindow(hwnd);
        }
        refresh();

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        APP.with(|a| a.borrow_mut().take());
        let _ = mutex;
    }
}

/// 860x900 DIPs centred on the screen with the mouse, shrunk to fit small or zoomed screens.
fn initial_rect() -> (i32, i32, i32, i32) {
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let scale = dx.max(96) as f32 / 96.0;
        let wa = mi.rcWork;
        let (aw, ah) = ((wa.right - wa.left) as f32 / scale, (wa.bottom - wa.top) as f32 / scale);
        let w = if aw > 0.0 { WINDOW_W.min(aw - 20.0).max(MIN_W) } else { WINDOW_W };
        let h = if ah > 0.0 { WINDOW_H.min(ah - 20.0).max(MIN_H) } else { WINDOW_H };
        let (pw, ph) = ((w * scale) as i32, (h * scale) as i32);
        let x = wa.left + ((wa.right - wa.left) - pw) / 2;
        let y = wa.top + ((wa.bottom - wa.top) - ph) / 2;
        (x, y.max(wa.top), pw, ph)
    }
}

fn make_tooltip(hwnd: HWND) -> HWND {
    unsafe {
        let Ok(tip) = CreateWindowExW(
            WS_EX_TOPMOST,
            TOOLTIPS_CLASSW,
            PCWSTR::null(),
            WINDOW_STYLE(WS_POPUP.0 | TTS_ALWAYSTIP | TTS_NOPREFIX),
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            Some(hwnd),
            None,
            None,
            None,
        ) else {
            return HWND::default();
        };
        let text: Vec<u16> = "Opens Settings > System > Power & battery. Battery Check itself never changes anything.\0"
            .encode_utf16()
            .collect();
        let ti = TTTOOLINFOW {
            cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
            uFlags: TTF_SUBCLASS,
            hwnd,
            uId: 1,
            lpszText: windows::core::PWSTR(text.as_ptr() as *mut u16),
            ..Default::default()
        };
        // The tooltip copies the text.
        SendMessageW(tip, TTM_ADDTOOLW, Some(WPARAM(0)), Some(LPARAM(&ti as *const _ as isize)));
        SendMessageW(tip, TTM_SETMAXTIPWIDTH, Some(WPARAM(0)), Some(LPARAM(420)));
        tip
    }
}

// ---------------------------------------------------------------------------------------------
// Theme (follows Windows' app light/dark setting; read only)
// ---------------------------------------------------------------------------------------------

fn windows_uses_dark() -> bool {
    unsafe {
        let mut v = 1u32;
        let mut size = 4u32;
        let r = RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as *mut _),
            Some(&mut size),
        );
        r.is_ok() && v == 0
    }
}

/// Dark context menus and scroll bars (uxtheme ordinals 135 SetPreferredAppMode, 136
/// FlushMenuThemes). These only affect this process's own windows.
fn use_dark_menus(dark: bool) {
    unsafe {
        let Ok(m) = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else { return };
        if let Some(f) = GetProcAddress(m, PCSTR(135 as *const u8)) {
            let set: extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            set(if dark { 2 } else { 3 });
        }
        if let Some(f) = GetProcAddress(m, PCSTR(136 as *const u8)) {
            let flush: extern "system" fn() = std::mem::transmute(f);
            flush();
        }
    }
}

fn apply_theme(hwnd: HWND, dark: bool) {
    unsafe {
        let on: i32 = dark as i32;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &on as *const _ as *const _, 4);
        // Caption = the App Development chrome colour (#17181d) in dark; Windows' default in light.
        let caption: u32 = if dark { 0x001d1817 } else { 0xFFFF_FFFF };
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR, &caption as *const _ as *const _, 4);
        if let Ok(m) = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) {
            // Ordinal 133 AllowDarkModeForWindow: lets the window's scroll bar go dark.
            if let Some(f) = GetProcAddress(m, PCSTR(133 as *const u8)) {
                let allow: extern "system" fn(HWND, i32) -> i32 = std::mem::transmute(f);
                allow(hwnd, dark as i32);
            }
        }
        let _ = SetWindowTheme(hwnd, if dark { w!("DarkMode_Explorer") } else { w!("Explorer") }, PCWSTR::null());
        let tip = with(|a| a.tooltip).unwrap_or_default();
        if !tip.is_invalid() {
            let _ = SetWindowTheme(tip, if dark { w!("DarkMode_Explorer") } else { w!("Explorer") }, PCWSTR::null());
        }
        let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

// ---------------------------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------------------------

fn is_visible(hwnd: HWND) -> bool {
    unsafe { IsWindowVisible(hwnd).as_bool() }
}

/// Reads on a worker thread and posts the result back (WM_APP_READ). Only the window shows the
/// screen and capacity tiles, so those reads are skipped while hidden.
fn refresh() {
    let Some((hwnd, full)) = with(|a| {
        if a.reading || a.quitting {
            return None;
        }
        a.reading = true;
        Some((a.hwnd, is_visible(a.hwnd)))
    })
    .flatten() else {
        return;
    };
    let _ = reader_thread().send((full, hwnd.0 as isize));
}

/// One long-lived reader thread with COM set up once. Starting a thread (and COM + WMI) per read
/// left one kernel handle behind each time (+1 per window open in a 20x open/close loop).
fn reader_thread() -> &'static std::sync::mpsc::Sender<(bool, isize)> {
    static TX: std::sync::OnceLock<std::sync::mpsc::Sender<(bool, isize)>> = std::sync::OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<(bool, isize)>();
        std::thread::spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            for (full, raw) in rx {
                let snap = reader::read(full);
                let boxed = Box::into_raw(Box::new((full, snap)));
                if PostMessageW(Some(HWND(raw as _)), WM_APP_READ, WPARAM(0), LPARAM(boxed as isize)).is_err() {
                    drop(Box::from_raw(boxed));
                }
            }
            CoUninitialize();
        });
        tx
    })
}

fn on_read(full: bool, snap: PowerSnapshot) {
    let again = with(|a| {
        a.reading = false;
        if a.quitting {
            return false;
        }
        let alerts = advice::evaluate(&snap);
        let warn = alerts.iter().any(|x| x.level == AlertLevel::Warning);
        a.tray.set_state(warn, snap.battery_percent, &ui::tray_text(&snap, &alerts));
        if a.remind {
            for due in a.reminder.update(&alerts, Instant::now()) {
                a.tray.notify(&due.title, &due.detail);
            }
        }
        if full {
            a.updated = ui::updated_text(&snap);
            a.alerts = alerts;
            a.last = Some(snap);
            false
        } else {
            // The window opened while a tray-only read was running: read again in full.
            is_visible(a.hwnd)
        }
    })
    .unwrap_or(false);
    if full {
        relayout();
    }
    if again {
        refresh();
    }
}

// ---------------------------------------------------------------------------------------------
// Layout, scrolling, painting
// ---------------------------------------------------------------------------------------------

fn dpi_of(hwnd: HWND) -> f32 {
    unsafe { GetDpiForWindow(hwnd).max(96) as f32 }
}

fn client_dip(hwnd: HWND) -> (f32, f32) {
    unsafe {
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let s = 96.0 / dpi_of(hwnd);
        ((rc.right - rc.left) as f32 * s, (rc.bottom - rc.top) as f32 * s)
    }
}

thread_local! {
    static LAYOUT_DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Rebuilds the page for the current data and width, then fixes up the scroll bar.
fn relayout() {
    let Some(hwnd) = with(|a| a.hwnd) else { return };
    if !is_visible(hwnd) {
        return;
    }
    // Showing/hiding the scroll bar resizes the client area, which lays out again; stop there.
    let depth = LAYOUT_DEPTH.with(|d| d.get());
    if depth > 2 {
        return;
    }
    LAYOUT_DEPTH.with(|d| d.set(depth + 1));
    let (cw, _) = client_dip(hwnd);
    let window_w = unsafe {
        let mut rc = RECT::default();
        let _ = GetWindowRect(hwnd, &mut rc);
        (rc.right - rc.left) as f32 * 96.0 / dpi_of(hwnd)
    };
    with(|a| {
        if a.renderer.is_none() {
            a.renderer = Renderer::new().ok();
        }
        let Some(r) = &a.renderer else { return };
        let page = Page {
            snap: a.last.as_ref(),
            alerts: &a.alerts,
            show_all: a.show_all,
            updated: &a.updated,
            client_w: cw,
            window_w,
        };
        a.doc = Some(r.build(&page));
    });
    sync_scrollbar(hwnd);
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
    LAYOUT_DEPTH.with(|d| d.set(depth));
}

fn sync_scrollbar(hwnd: HWND) {
    let (_, view_h) = client_dip(hwnd);
    let Some((content_h, scroll)) = with(|a| {
        let h = a.doc.as_ref().map_or(0.0, |d| d.height);
        a.scroll = a.scroll.min((h - view_h).max(0.0)).max(0.0);
        (h, a.scroll)
    }) else {
        return;
    };
    unsafe {
        let si = SCROLLINFO {
            cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
            fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
            nMin: 0,
            nMax: content_h.ceil() as i32 - 1,
            nPage: view_h.max(0.0) as u32 + 1,
            nPos: scroll as i32,
            nTrackPos: 0,
        };
        SetScrollInfo(hwnd, SB_VERT, &si, true);
    }
    update_tooltip_rect(hwnd);
}

fn scroll_to(hwnd: HWND, y: f32) {
    let (_, view_h) = client_dip(hwnd);
    let changed = with(|a| {
        let h = a.doc.as_ref().map_or(0.0, |d| d.height);
        let y = y.min((h - view_h).max(0.0)).max(0.0);
        let changed = (y - a.scroll).abs() > 0.01;
        a.scroll = y;
        changed
    })
    .unwrap_or(false);
    if changed {
        sync_scrollbar(hwnd);
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

fn scroll_by(hwnd: HWND, dy: f32) {
    let cur = with(|a| a.scroll).unwrap_or(0.0);
    scroll_to(hwnd, cur + dy);
}

fn update_tooltip_rect(hwnd: HWND) {
    let Some((tip, r, scroll)) = with(|a| (a.tooltip, a.doc.as_ref().and_then(|d| d.rect_of(Action::OpenSettings)), a.scroll)) else {
        return;
    };
    if tip.is_invalid() {
        return;
    }
    let s = dpi_of(hwnd) / 96.0;
    let r = r.unwrap_or_default();
    let ti = TTTOOLINFOW {
        cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
        hwnd,
        uId: 1,
        rect: RECT {
            left: (r.l * s) as i32,
            top: ((r.t - scroll) * s) as i32,
            right: (r.r * s) as i32,
            bottom: ((r.b - scroll) * s) as i32,
        },
        ..Default::default()
    };
    unsafe {
        SendMessageW(tip, TTM_NEWTOOLRECTW, Some(WPARAM(0)), Some(LPARAM(&ti as *const _ as isize)));
    }
}

fn paint(hwnd: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        let need_layout = with(|a| a.doc.is_none()).unwrap_or(false);
        if need_layout {
            let _ = EndPaint(hwnd, &ps);
            relayout();
            return;
        }
        with(|a| {
            let st = PaintState {
                dark: a.dark,
                scroll: a.scroll,
                hover: a.hover,
                focus: a.focus,
                show_all: a.show_all,
                remind: a.remind,
            };
            if let (Some(r), Some(doc)) = (a.renderer.as_mut(), a.doc.as_ref()) {
                r.paint(hwnd, hdc, doc, &st);
            }
        });
        let _ = EndPaint(hwnd, &ps);
    }
}

fn hit_at(hwnd: HWND, lparam: LPARAM) -> Option<Action> {
    let s = 96.0 / dpi_of(hwnd);
    let x = (lparam.0 & 0xffff) as i16 as f32 * s;
    let y = ((lparam.0 >> 16) & 0xffff) as i16 as f32 * s;
    with(|a| a.doc.as_ref().and_then(|d| d.hit(x, y + a.scroll))).flatten()
}

// ---------------------------------------------------------------------------------------------
// Actions
// ---------------------------------------------------------------------------------------------

fn do_action(hwnd: HWND, action: Action) {
    match action {
        Action::OpenSettings => open_power_settings(hwnd),
        Action::ShowAll => {
            with(|a| a.show_all = !a.show_all);
            relayout();
        }
        Action::Remind => {
            // Turning reminders back on starts the grace period over instead of popping up at once.
            with(|a| {
                a.remind = !a.remind;
                a.reminder.reset();
            });
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
        Action::Refresh => refresh(),
    }
}

/// Only opens the Settings page; the user makes any change themselves.
fn open_power_settings(hwnd: HWND) {
    let r = unsafe { windows::Win32::UI::Shell::ShellExecuteW(Some(hwnd), w!("open"), w!("ms-settings:powersleep"), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
    if (r.0 as isize) <= 32 {
        unsafe {
            MessageBoxW(
                Some(hwnd),
                w!("Couldn't open Settings.\n\nOpen it yourself: Settings > System > Power & battery."),
                w!("Battery Check"),
                MB_OK | MB_ICONINFORMATION,
            );
        }
    }
}

fn show_from_tray(hwnd: HWND) {
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
    refresh();
}

/// Removes the tray icon and exits. Also used when Windows signs out or shuts down.
fn quit(hwnd: HWND) {
    let first = with(|a| {
        if a.quitting {
            return false;
        }
        a.quitting = true;
        a.tray.remove();
        true
    })
    .unwrap_or(false);
    if first {
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_READ);
            let _ = DestroyWindow(hwnd);
        }
    }
}

fn tray_menu(hwnd: HWND) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(menu, MF_STRING, 1, w!("Open Battery Check"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, 2, w!("Quit Battery Check"));
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, pt.x, pt.y, None, hwnd, None);
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        match cmd.0 {
            1 => show_from_tray(hwnd),
            2 => quit(hwnd),
            _ => {}
        }
    }
}

fn on_close(hwnd: HWND) {
    let hide = with(|a| {
        if !a.quitting && a.remind {
            if !a.told_about_tray {
                a.told_about_tray = true;
                a.tray.notify_info(
                    "Battery Check is still running",
                    "It's in the tray (by the clock) and will remind you if energy saver stays on when you plug in. Right-click the battery icon to quit.",
                );
            }
            true
        } else {
            false
        }
    })
    .unwrap_or(false);
    if hide {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    } else {
        quit(hwnd);
    }
}

fn on_key(hwnd: HWND, vk: u16) -> bool {
    let (_, view_h) = client_dip(hwnd);
    match vk {
        k if k == VK_TAB.0 => {
            let back = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
            let target = with(|a| {
                let order = ui::FOCUS_ORDER;
                let i = a.focus.and_then(|f| order.iter().position(|&x| x == f));
                let next = match (i, back) {
                    (None, false) => 0,
                    (None, true) => order.len() - 1,
                    (Some(i), false) => (i + 1) % order.len(),
                    (Some(i), true) => (i + order.len() - 1) % order.len(),
                };
                a.focus = Some(order[next]);
                let r = a.doc.as_ref().and_then(|d| d.rect_of(order[next]));
                (r, a.scroll)
            });
            if let Some((Some(r), scroll)) = target {
                if r.t < scroll + 8.0 {
                    scroll_to(hwnd, r.t - 24.0);
                } else if r.b > scroll + view_h - 8.0 {
                    scroll_to(hwnd, r.b - view_h + 24.0);
                }
            }
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
        k if k == VK_SPACE.0 || k == VK_RETURN.0 => {
            if let Some(Some(f)) = with(|a| a.focus) {
                do_action(hwnd, f);
            }
        }
        k if k == VK_UP.0 => scroll_by(hwnd, -WHEEL_STEP),
        k if k == VK_DOWN.0 => scroll_by(hwnd, WHEEL_STEP),
        k if k == VK_PRIOR.0 => scroll_by(hwnd, -view_h * 0.9),
        k if k == VK_NEXT.0 => scroll_by(hwnd, view_h * 0.9),
        k if k == VK_HOME.0 => scroll_to(hwnd, 0.0),
        k if k == VK_END.0 => scroll_to(hwnd, f32::MAX),
        _ => return false,
    }
    true
}

// ---------------------------------------------------------------------------------------------
// Window procedure
// ---------------------------------------------------------------------------------------------

const PBT_APMSUSPEND: usize = 0x4;
const PBT_APMRESUMESUSPEND: usize = 0x7;
const PBT_APMPOWERSTATUSCHANGE: usize = 0xA;
const PBT_APMRESUMEAUTOMATIC: usize = 0x12;
const NIN_SELECT: u32 = WM_USER;
const NIN_KEYSELECT: u32 = WM_USER + 1;
const NIN_BALLOONUSERCLICK: u32 = WM_USER + 5;

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                paint(hwnd);
                return LRESULT(0);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => {
                if wparam.0 as u32 != SIZE_MINIMIZED {
                    relayout();
                }
                return LRESULT(0);
            }
            WM_DPICHANGED => {
                let r = &*(lparam.0 as *const RECT);
                let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                relayout();
                return LRESULT(0);
            }
            WM_GETMINMAXINFO => {
                let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
                let s = dpi_of(hwnd) / 96.0;
                mmi.ptMinTrackSize.x = (MIN_W * s) as i32;
                mmi.ptMinTrackSize.y = (MIN_H * s) as i32;
                return LRESULT(0);
            }
            WM_SHOWWINDOW => {
                let shown = wparam.0 != 0;
                let _ = SetTimer(Some(hwnd), TIMER_READ, if shown { VISIBLE_MS } else { HIDDEN_MS }, None);
                if !shown {
                    // Nothing to draw while hidden: free the render target and the laid-out page.
                    // The factories stay: making them again on every show crept up ~0.1 MB per
                    // open/close; keeping them holds ~9 MB once and stays flat (2026-12-14).
                    with(|a| {
                        if let Some(r) = a.renderer.as_mut() {
                            r.release_target();
                        }
                        a.doc = None;
                        a.hover = None;
                    });
                }
            }
            WM_MOUSEMOVE => {
                let hit = hit_at(hwnd, lparam);
                let (changed, track) = with(|a| {
                    let changed = a.hover != hit;
                    a.hover = hit;
                    let track = !a.tracking_mouse;
                    a.tracking_mouse = true;
                    (changed, track)
                })
                .unwrap_or((false, false));
                if track {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                }
                if changed {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                return LRESULT(0);
            }
            0x02A3 => {
                // WM_MOUSELEAVE
                with(|a| {
                    a.tracking_mouse = false;
                    a.hover = None;
                });
                let _ = InvalidateRect(Some(hwnd), None, false);
                return LRESULT(0);
            }
            WM_SETCURSOR => {
                if (lparam.0 & 0xffff) as u32 == HTCLIENT && with(|a| a.hover.is_some()).unwrap_or(false) {
                    SetCursor(LoadCursorW(None, IDC_HAND).ok());
                    return LRESULT(1);
                }
            }
            WM_LBUTTONDOWN => {
                with(|a| a.focus = None);
                if let Some(action) = hit_at(hwnd, lparam) {
                    do_action(hwnd, action);
                } else {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xffff) as i16 as f32;
                scroll_by(hwnd, -delta / 120.0 * WHEEL_STEP);
                return LRESULT(0);
            }
            WM_VSCROLL => {
                let (_, view_h) = client_dip(hwnd);
                let cur = with(|a| a.scroll).unwrap_or(0.0);
                let code = (wparam.0 & 0xffff) as i32;
                let target = match SCROLLBAR_COMMAND(code) {
                    SB_LINEUP => cur - 16.0,
                    SB_LINEDOWN => cur + 16.0,
                    SB_PAGEUP => cur - view_h * 0.9,
                    SB_PAGEDOWN => cur + view_h * 0.9,
                    SB_TOP => 0.0,
                    SB_BOTTOM => f32::MAX,
                    SB_THUMBTRACK | SB_THUMBPOSITION => {
                        let mut si = SCROLLINFO { cbSize: std::mem::size_of::<SCROLLINFO>() as u32, fMask: SIF_TRACKPOS, ..Default::default() };
                        let _ = GetScrollInfo(hwnd, SB_VERT, &mut si);
                        si.nTrackPos as f32
                    }
                    _ => cur,
                };
                scroll_to(hwnd, target);
                return LRESULT(0);
            }
            WM_KEYDOWN => {
                if on_key(hwnd, wparam.0 as u16) {
                    return LRESULT(0);
                }
            }
            WM_TIMER => {
                match wparam.0 {
                    TIMER_READ => refresh(),
                    TIMER_TRAY => {
                        let done = with(|a| {
                            a.tray_tries += 1;
                            a.tray.add() || a.tray_tries >= 30
                        })
                        .unwrap_or(true);
                        if done {
                            let _ = KillTimer(Some(hwnd), TIMER_TRAY);
                        }
                    }
                    _ => {}
                }
                return LRESULT(0);
            }
            WM_POWERBROADCAST => {
                match wparam.0 {
                    // Going to sleep: nothing to read.
                    PBT_APMSUSPEND => {}
                    PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => {
                        // After waking, give Windows the same grace period as after plugging in.
                        with(|a| a.reminder.reset());
                        refresh();
                    }
                    // Plugging in / unplugging: re-read straight away instead of waiting for the timer.
                    PBT_APMPOWERSTATUSCHANGE => refresh(),
                    _ => {}
                }
                return LRESULT(1);
            }
            WM_SETTINGCHANGE => {
                let dark = windows_uses_dark();
                if with(|a| std::mem::replace(&mut a.dark, dark) != dark).unwrap_or(false) {
                    use_dark_menus(dark);
                    apply_theme(hwnd, dark);
                }
            }
            tray::WM_APP_TRAY => {
                match (lparam.0 & 0xffff) as u32 {
                    NIN_SELECT | NIN_KEYSELECT | NIN_BALLOONUSERCLICK => show_from_tray(hwnd),
                    WM_CONTEXTMENU => tray_menu(hwnd),
                    _ => {}
                }
                return LRESULT(0);
            }
            WM_APP_SHOW => {
                show_from_tray(hwnd);
                return LRESULT(0);
            }
            WM_APP_READ => {
                let boxed = Box::from_raw(lparam.0 as *mut (bool, PowerSnapshot));
                let (full, snap) = *boxed;
                on_read(full, snap);
                return LRESULT(0);
            }
            WM_CLOSE => {
                on_close(hwnd);
                return LRESULT(0);
            }
            WM_QUERYENDSESSION => return LRESULT(1),
            WM_ENDSESSION => {
                // Sign-out or shutdown: remove the tray icon and exit instead of hiding to the tray.
                if wparam.0 != 0 {
                    quit(hwnd);
                }
                return LRESULT(0);
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                return LRESULT(0);
            }
            _ => {
                if tray::is_taskbar_created(msg) {
                    with(|a| a.tray.add());
                    return LRESULT(0);
                }
            }
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}
