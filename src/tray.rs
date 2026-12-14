//! The little battery in the notification area. Green = fine, amber = something to look at.

use std::sync::atomic::{AtomicU32, Ordering};

use windows::core::w;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_INFO, NIIF_WARNING, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NIM_SETVERSION, NOTIFYICONDATAW, NOTIFYICON_VERSION_4, NOTIFY_ICON_INFOTIP_FLAGS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconFromResourceEx, DestroyIcon, RegisterWindowMessageW, HICON, LR_DEFAULTCOLOR, SM_CXSMICON, WM_APP,
};

/// Tray icon callback message.
pub const WM_APP_TRAY: u32 = WM_APP + 2;
const TRAY_ID: u32 = 1;

static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

/// "TaskbarCreated" is broadcast when Explorer restarts; the tray icon must then be re-added.
pub fn register_taskbar_created() {
    let id = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    TASKBAR_CREATED.store(id, Ordering::Relaxed);
}

pub fn is_taskbar_created(msg: u32) -> bool {
    let id = TASKBAR_CREATED.load(Ordering::Relaxed);
    id != 0 && msg == id
}

const GREEN: (u8, u8, u8) = (34, 197, 94);
const AMBER: (u8, u8, u8) = (245, 158, 11);

pub struct Tray {
    hwnd: HWND,
    added: bool,
    icon: HICON,
    key: Option<(bool, Option<i32>)>,
    tooltip: String,
}

impl Tray {
    pub fn new(hwnd: HWND) -> Self {
        let mut t = Self { hwnd, added: false, icon: HICON::default(), key: None, tooltip: "Battery Check".into() };
        t.set_state(false, None, "Battery Check");
        t.add();
        t
    }

    pub fn is_added(&self) -> bool {
        self.added
    }

    fn base(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ID,
            ..Default::default()
        }
    }

    /// Add the icon (again after an Explorer restart). Returns whether it worked.
    pub fn add(&mut self) -> bool {
        let mut nid = self.base();
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        nid.uCallbackMessage = WM_APP_TRAY;
        nid.hIcon = self.icon;
        copy_wide(&mut nid.szTip, &self.tooltip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.base());
            // An add that timed out may still have worked, so a MODIFY that succeeds counts too.
            self.added = Shell_NotifyIconW(NIM_ADD, &nid).as_bool() || Shell_NotifyIconW(NIM_MODIFY, &nid).as_bool();
            if self.added {
                nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                let _ = Shell_NotifyIconW(NIM_SETVERSION, &nid);
            }
        }
        self.added
    }

    /// Colour, fill level and tooltip. The icon is only redrawn when the state or the battery
    /// level's tens digit changes.
    pub fn set_state(&mut self, warning: bool, percent: Option<i32>, tooltip: &str) {
        let tip: String = tooltip.chars().take(63).collect();
        let mut flags = Default::default();
        if tip != self.tooltip {
            self.tooltip = tip;
            flags |= NIF_TIP | NIF_SHOWTIP;
        }
        let key = (warning, percent.map(|p| p / 10));
        if self.key != Some(key) {
            self.key = Some(key);
            let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()) }.clamp(16, 64);
            let icon = make_icon(size as u32, if warning { AMBER } else { GREEN }, percent.unwrap_or(100));
            if !icon.is_invalid() {
                let old = std::mem::replace(&mut self.icon, icon);
                flags |= NIF_ICON;
                self.modify(flags);
                if !old.is_invalid() {
                    unsafe {
                        let _ = DestroyIcon(old);
                    }
                }
                return;
            }
        }
        if flags != Default::default() {
            self.modify(flags);
        }
    }

    fn modify(&self, flags: windows::Win32::UI::Shell::NOTIFY_ICON_DATA_FLAGS) {
        if !self.added {
            return;
        }
        let mut nid = self.base();
        nid.uFlags = flags;
        nid.hIcon = self.icon;
        copy_wide(&mut nid.szTip, &self.tooltip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    /// A warning notification (the reminder).
    pub fn notify(&self, title: &str, text: &str) {
        self.balloon(title, text, NIIF_WARNING, 10_000);
    }

    pub fn notify_info(&self, title: &str, text: &str) {
        self.balloon(title, text, NIIF_INFO, 5_000);
    }

    fn balloon(&self, title: &str, text: &str, kind: NOTIFY_ICON_INFOTIP_FLAGS, timeout: u32) {
        if !self.added {
            return;
        }
        let mut nid = self.base();
        nid.uFlags = NIF_INFO;
        nid.dwInfoFlags = kind;
        nid.Anonymous.uTimeout = timeout;
        copy_wide(&mut nid.szInfoTitle, title);
        copy_wide(&mut nid.szInfo, text);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    pub fn remove(&mut self) {
        if self.added {
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &self.base());
            }
            self.added = false;
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.remove();
        if !self.icon.is_invalid() {
            unsafe {
                let _ = DestroyIcon(self.icon);
            }
        }
    }
}

fn copy_wide(dst: &mut [u16], s: &str) {
    let n = dst.len() - 1;
    let mut i = 0;
    for c in s.encode_utf16().take(n) {
        dst[i] = c;
        i += 1;
    }
    dst[i] = 0;
}

// ---------------------------------------------------------------------------------------------
// Drawing: a battery outline filled to the battery level, on a 32-unit grid scaled to `size`.
// ---------------------------------------------------------------------------------------------

/// Top-down BGRA pixels (straight alpha), 4x4 supersampled.
pub fn draw_bgra(size: u32, fill: (u8, u8, u8), percent: i32) -> Vec<u8> {
    const SS: u32 = 4;
    let s = size as f32 / 32.0;
    let (bx0, by0, bx1, by1) = (2.0 * s, 8.0 * s, 27.0 * s, 24.0 * s);
    let inner = (25.0 * s - 5.0 * s) * percent.clamp(8, 100) as f32 / 100.0;
    let fill_r = (bx0 + 2.5 * s, by0 + 2.5 * s, bx0 + 2.5 * s + inner, by1 - 2.5 * s);
    let nub = (bx1 + s, 12.0 * s, bx1 + 4.0 * s, 20.0 * s);
    let inside = |r: (f32, f32, f32, f32), x: f32, y: f32| x >= r.0 && x < r.2 && y >= r.1 && y < r.3;
    // A pen of width `pw` centred on the body's edge, with square corners.
    let on_edge = |pw: f32, x: f32, y: f32| {
        let h = pw / 2.0;
        inside((bx0 - h, by0 - h, bx1 + h, by1 + h), x, y) && !inside((bx0 + h, by0 + h, bx1 - h, by1 - h), x, y)
    };
    let white = (255u8, 255u8, 255u8);

    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for py in 0..size {
        for px in 0..size {
            // Premultiplied sums.
            let (mut r, mut g, mut b, mut a) = (0f32, 0f32, 0f32, 0f32);
            for sy in 0..SS {
                for sx in 0..SS {
                    let x = px as f32 + (sx as f32 + 0.5) / SS as f32;
                    let y = py as f32 + (sy as f32 + 0.5) / SS as f32;
                    let (mut cr, mut cg, mut cb, mut ca) = (0f32, 0f32, 0f32, 0f32);
                    let mut over = |c: (u8, u8, u8), alpha: f32| {
                        cr = c.0 as f32 * alpha + cr * (1.0 - alpha);
                        cg = c.1 as f32 * alpha + cg * (1.0 - alpha);
                        cb = c.2 as f32 * alpha + cb * (1.0 - alpha);
                        ca = alpha + ca * (1.0 - alpha);
                    };
                    if on_edge(4.4 * s, x, y) {
                        over((0, 0, 0), 160.0 / 255.0);
                    }
                    if inside(fill_r, x, y) {
                        over(fill, 1.0);
                    }
                    if on_edge(2.4 * s, x, y) {
                        over(white, 1.0);
                    }
                    if inside(nub, x, y) {
                        over(white, 1.0);
                    }
                    r += cr;
                    g += cg;
                    b += cb;
                    a += ca;
                }
            }
            let n = (SS * SS) as f32;
            let (r, g, b, a) = (r / n, g / n, b / n, a / n);
            if a <= 0.0 {
                out.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                out.extend_from_slice(&[
                    (b / a).round().min(255.0) as u8,
                    (g / a).round().min(255.0) as u8,
                    (r / a).round().min(255.0) as u8,
                    (a * 255.0).round() as u8,
                ]);
            }
        }
    }
    out
}

fn make_icon(size: u32, fill: (u8, u8, u8), percent: i32) -> HICON {
    let pixels = draw_bgra(size, fill, percent);
    let row = (size * 4) as usize;
    let mask_row = size.div_ceil(32) as usize * 4;
    let mut bits = Vec::with_capacity(40 + pixels.len() + mask_row * size as usize);
    bits.extend_from_slice(&40u32.to_le_bytes());
    bits.extend_from_slice(&(size as i32).to_le_bytes());
    bits.extend_from_slice(&(size as i32 * 2).to_le_bytes());
    bits.extend_from_slice(&1u16.to_le_bytes());
    bits.extend_from_slice(&32u16.to_le_bytes());
    bits.extend_from_slice(&[0u8; 24]);
    for y in (0..size as usize).rev() {
        bits.extend_from_slice(&pixels[y * row..(y + 1) * row]);
    }
    bits.resize(bits.len() + mask_row * size as usize, 0);
    unsafe {
        CreateIconFromResourceEx(&bits, true, 0x0003_0000, size as i32, size as i32, LR_DEFAULTCOLOR).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(p: &[u8], size: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * size + x) * 4) as usize;
        [p[i], p[i + 1], p[i + 2], p[i + 3]]
    }

    #[test]
    fn battery_icon_has_outline_fill_and_clear_corners() {
        let p = draw_bgra(32, GREEN, 100);
        assert_eq!(p.len(), 32 * 32 * 4);
        assert_eq!(px(&p, 32, 0, 0)[3], 0); // corner is transparent
        assert_eq!(px(&p, 32, 14, 16), [GREEN.2, GREEN.1, GREEN.0, 255]); // middle is filled
        assert_eq!(px(&p, 32, 2, 16), [255, 255, 255, 255]); // left edge is white outline
        assert_eq!(px(&p, 32, 29, 16), [255, 255, 255, 255]); // the nub
    }

    #[test]
    fn low_battery_fills_less() {
        let full = draw_bgra(32, AMBER, 100);
        let low = draw_bgra(32, AMBER, 10);
        assert_eq!(px(&full, 32, 20, 16)[2], AMBER.0);
        assert_ne!(px(&low, 32, 20, 16)[2], AMBER.0);
    }
}
