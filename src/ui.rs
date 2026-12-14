//! Direct2D + DirectWrite drawing of the main window.
//!
//! `Renderer::build` lays the whole page out once (when the data, the width or a checkbox
//! changes) into a `Doc`: a list of shapes and text layouts in DIPs, plus hit boxes. `paint`
//! only draws that list at the current scroll position, so hover and scrolling are cheap.

use std::cell::RefCell;
use std::collections::HashMap;

use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::HDC;
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory, ID2D1RenderTarget, ID2D1SolidColorBrush, D2D1_DRAW_TEXT_OPTIONS_NONE,
    D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_METRICS,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows_numerics::{Matrix3x2, Vector2};

use crate::advice;
use crate::model::{Alert, AlertLevel, PowerMode, PowerSnapshot, SettingRow};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    OpenSettings,
    ShowAll,
    Remind,
    Refresh,
}

/// Tab order.
pub const FOCUS_ORDER: [Action; 4] = [Action::OpenSettings, Action::ShowAll, Action::Remind, Action::Refresh];

// ---------------------------------------------------------------------------------------------
// Colours
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Col {
    Bg,
    Card,
    Border,
    Text,
    Sub,
    Accent,
    AccentText,
    GoodBg,
    GoodFg,
    InfoBg,
    InfoFg,
    WarnBg,
    WarnFg,
    ChangeBg,
    ChangeFg,
    NowBg,
}

const fn hex(v: u32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((v >> 16) & 0xff) as f32 / 255.0,
        g: ((v >> 8) & 0xff) as f32 / 255.0,
        b: (v & 0xff) as f32 / 255.0,
        a: 1.0,
    }
}

/// Dark = the App Development tonal tokens (canvas #131417, card #1e2025, border #2b2e38, text #f0f1f5, labels #9ea3b2) with the old app's status colours.
/// Light = the old app's light theme. The app follows Windows' app light/dark setting.
pub fn color(dark: bool, c: Col) -> D2D1_COLOR_F {
    let v = if dark {
        match c {
            Col::Bg => 0x131417,
            Col::Card => 0x1e2025,
            Col::Border => 0x2b2e38,
            Col::Text => 0xf0f1f5,
            Col::Sub => 0x9ea3b2,
            Col::Accent => 0x5b9bf8,
            Col::AccentText => 0x0b1220,
            Col::GoodBg => 0x14301e,
            Col::GoodFg => 0x6ee7a0,
            Col::InfoBg => 0x172447,
            Col::InfoFg => 0x9dbbff,
            Col::WarnBg => 0x3a2a08,
            Col::WarnFg => 0xfcd34d,
            Col::ChangeBg => 0x2b2350,
            Col::ChangeFg => 0xc4b5fd,
            Col::NowBg => 0x1b2b4d,
        }
    } else {
        match c {
            Col::Bg => 0xf4f5f7,
            Col::Card => 0xffffff,
            Col::Border => 0xe2e5ea,
            Col::Text => 0x1a1d23,
            Col::Sub => 0x5d6673,
            Col::Accent => 0x2563eb,
            Col::AccentText => 0xffffff,
            Col::GoodBg => 0xe7f6ec,
            Col::GoodFg => 0x166534,
            Col::InfoBg => 0xe8f0fe,
            Col::InfoFg => 0x1e40af,
            Col::WarnBg => 0xfef3c7,
            Col::WarnFg => 0x92400e,
            Col::ChangeBg => 0xede9fe,
            Col::ChangeFg => 0x5b21b6,
            Col::NowBg => 0xdbeafe,
        }
    };
    hex(v)
}

/// The window background as a GDI COLORREF (0x00BBGGRR), for the class brush.
pub fn bg_colorref(dark: bool) -> u32 {
    let c = color(dark, Col::Bg);
    let (r, g, b) = ((c.r * 255.0) as u32, (c.g * 255.0) as u32, (c.b * 255.0) as u32);
    r | (g << 8) | (b << 16)
}

// ---------------------------------------------------------------------------------------------
// Document
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rect {
    pub l: f32,
    pub t: f32,
    pub r: f32,
    pub b: f32,
}

impl Rect {
    pub fn new(l: f32, t: f32, w: f32, h: f32) -> Self {
        Self { l, t, r: l + w, b: t + h }
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.l && x < self.r && y >= self.t && y < self.b
    }
    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.l, top: self.t, right: self.r, bottom: self.b }
    }
    fn inset(&self, d: f32) -> Self {
        Self { l: self.l + d, t: self.t + d, r: self.r - d, b: self.b - d }
    }
}

pub struct Text {
    layout: Option<IDWriteTextLayout>,
    pub w: f32,
    pub h: f32,
}

enum Item {
    Fill { r: Rect, radius: f32, col: Col, alpha: f32 },
    Stroke { r: Rect, radius: f32, col: Col },
    Line { x0: f32, x1: f32, y: f32, col: Col },
    Circle { cx: f32, cy: f32, radius: f32, col: Col },
    Text { x: f32, y: f32, text: Text, col: Col },
    Button { r: Rect, label: Text, action: Action },
    Check { r: Rect, label: Text, action: Action },
}

impl Item {
    fn span(&self) -> (f32, f32) {
        match self {
            Item::Fill { r, .. } | Item::Stroke { r, .. } | Item::Button { r, .. } | Item::Check { r, .. } => (r.t, r.b),
            Item::Line { y, .. } => (*y - 1.0, *y + 1.0),
            Item::Circle { cy, radius, .. } => (cy - radius, cy + radius),
            Item::Text { y, text, .. } => (*y, y + text.h),
        }
    }
}

#[derive(Default)]
pub struct Doc {
    items: Vec<Item>,
    pub hits: Vec<(Rect, Action)>,
    pub height: f32,
}

impl Doc {
    pub fn hit(&self, x: f32, y: f32) -> Option<Action> {
        self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, a)| *a)
    }
    pub fn rect_of(&self, a: Action) -> Option<Rect> {
        self.hits.iter().find(|(_, h)| *h == a).map(|(r, _)| *r)
    }
}

/// What the page shows.
pub struct Page<'a> {
    pub snap: Option<&'a PowerSnapshot>,
    pub alerts: &'a [Alert],
    pub show_all: bool,
    /// Text under "Read-only…" (last read time, or an error).
    pub updated: &'a str,
    /// Client width in DIPs (scroll bar excluded).
    pub client_w: f32,
    /// Outer window width in DIPs (the old app picked 3 tile columns above 780).
    pub window_w: f32,
}

/// What `paint` needs besides the doc.
pub struct PaintState {
    pub dark: bool,
    pub scroll: f32,
    pub hover: Option<Action>,
    pub focus: Option<Action>,
    pub show_all: bool,
    pub remind: bool,
}

// ---------------------------------------------------------------------------------------------
// Renderer
// ---------------------------------------------------------------------------------------------

pub struct Renderer {
    d2d: ID2D1Factory,
    dw: IDWriteFactory,
    family: HSTRING,
    rt: Option<ID2D1DCRenderTarget>,
    brush: Option<ID2D1SolidColorBrush>,
    formats: RefCell<HashMap<(u32, i32), IDWriteTextFormat>>,
}

#[derive(Clone, Copy)]
enum Weight {
    Normal,
    Semi,
    Bold,
}

impl Weight {
    fn dw(self) -> DWRITE_FONT_WEIGHT {
        match self {
            Weight::Normal => DWRITE_FONT_WEIGHT_NORMAL,
            Weight::Semi => DWRITE_FONT_WEIGHT_SEMI_BOLD,
            Weight::Bold => DWRITE_FONT_WEIGHT_BOLD,
        }
    }
}

use Weight::{Bold, Normal, Semi};

impl Renderer {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let d2d: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).map_err(|e| format!("D2D1CreateFactory: {e}"))?;
            let dw: IDWriteFactory =
                DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).map_err(|e| format!("DWriteCreateFactory: {e}"))?;
            // Same font as the old window: Segoe UI Variable Text where Windows has it.
            let mut family = HSTRING::from("Segoe UI");
            let mut fonts: Option<IDWriteFontCollection> = None;
            if dw.GetSystemFontCollection(&mut fonts, false).is_ok() {
                if let Some(fonts) = fonts {
                    let (mut index, mut exists) = (0u32, windows::core::BOOL(0));
                    if fonts.FindFamilyName(w!("Segoe UI Variable Text"), &mut index, &mut exists).is_ok() && exists.as_bool() {
                        family = HSTRING::from("Segoe UI Variable Text");
                    }
                }
            }
            Ok(Self { d2d, dw, family, rt: None, brush: None, formats: RefCell::new(HashMap::new()) })
        }
    }

    /// Frees the render target (GPU memory) while the window is hidden.
    pub fn release_target(&mut self) {
        self.brush = None;
        self.rt = None;
    }

    fn format(&self, size: f32, weight: Weight) -> Option<IDWriteTextFormat> {
        let key = ((size * 10.0) as u32, weight.dw().0);
        if let Some(f) = self.formats.borrow().get(&key) {
            return Some(f.clone());
        }
        let f = unsafe {
            self.dw
                .CreateTextFormat(
                    &self.family,
                    None,
                    weight.dw(),
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("en-us"),
                )
                .ok()?
        };
        self.formats.borrow_mut().insert(key, f.clone());
        Some(f)
    }

    /// A text layout wrapped to `max_w` (or kept on one line).
    fn text(&self, s: &str, size: f32, weight: Weight, max_w: f32, wrap: bool) -> Text {
        self.text_inner(s, size, weight, max_w, wrap, false)
    }

    fn text_inner(&self, s: &str, size: f32, weight: Weight, max_w: f32, wrap: bool, ellipsis: bool) -> Text {
        let wide: Vec<u16> = s.encode_utf16().collect();
        let max_w = max_w.max(1.0);
        unsafe {
            let fmt = self.format(size, weight);
            let layout = fmt.as_ref().and_then(|f| self.dw.CreateTextLayout(&wide, f, max_w, 100_000.0).ok());
            let Some(layout) = layout else {
                // No font: leave this text out rather than crash.
                return Text { layout: None, w: 0.0, h: 0.0 };
            };
            if !wrap {
                let _ = layout.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            }
            if ellipsis {
                if let Some(f) = &fmt {
                    if let Ok(sign) = self.dw.CreateEllipsisTrimmingSign(f) {
                        let t = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                        let _ = layout.SetTrimming(&t, &sign);
                    }
                }
            }
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = layout.GetMetrics(&mut m);
            Text { layout: Some(layout), w: m.widthIncludingTrailingWhitespace.min(if ellipsis { max_w } else { f32::MAX }), h: m.height }
        }
    }

    // -----------------------------------------------------------------------------------------
    // Layout (mirrors the old WPF window: margins, sizes and order)
    // -----------------------------------------------------------------------------------------

    pub fn build(&self, p: &Page) -> Doc {
        let mut d = Doc::default();
        let avail = (p.client_w - 56.0).max(100.0);
        let cw = avail.min(940.0);
        let x0 = 28.0 + (avail - cw) / 2.0;
        let mut y = 24.0;
        let s = p.snap;

        // Header: headline + subline, "Open power settings" on the right.
        let (btn, bw, bh) = self.button("Open power settings");
        let left_w = cw - bw - 16.0;
        let headline = match s.map(|s| s.plugged_in) {
            None => "Reading\u{2026}",
            Some(Some(true)) => "Plugged in",
            Some(Some(false)) => "On battery",
            Some(None) => "Power source unknown",
        };
        let h1 = self.text(headline, 30.0, Semi, left_w, true);
        let mut left_h = h1.h;
        d.push_text(x0, y, h1, Col::Text);
        if let Some(s) = s {
            let sub = self.text(&subline(s), 15.0, Normal, left_w, true);
            let sh = sub.h;
            d.push_text(x0, y + left_h + 4.0, sub, Col::Sub);
            left_h += 4.0 + sh;
        }
        let br = Rect::new(x0 + cw - bw, y, bw, bh);
        d.push_button(br, btn, Action::OpenSettings);
        y += left_h.max(bh);

        // Alerts.
        y += 20.0;
        for a in p.alerts {
            let (bg, fg, mark) = match a.level {
                AlertLevel::Warning => (Col::WarnBg, Col::WarnFg, "!"),
                AlertLevel::Info => (Col::InfoBg, Col::InfoFg, "i"),
                AlertLevel::Good => (Col::GoodBg, Col::GoodFg, "\u{2713}"),
            };
            let ix = x0 + 16.0;
            let tx = ix + 30.0 + 14.0;
            let tw = cw - 32.0 - 44.0;
            let title = self.text(&a.title, 17.0, Semi, tw, true);
            let detail = self.text(&a.detail, 14.0, Normal, tw, true);
            let text_h = title.h + 3.0 + detail.h;
            let h = (31.0f32).max(text_h) + 28.0;
            d.items.push(Item::Fill { r: Rect::new(x0, y, cw, h), radius: 10.0, col: bg, alpha: 1.0 });
            d.items.push(Item::Circle { cx: ix + 15.0, cy: y + 14.0 + 1.0 + 15.0, radius: 15.0, col: fg });
            let m = self.text(mark, 16.0, Bold, 30.0, false);
            let (mw, mh) = (m.w, m.h);
            d.push_text(ix + 15.0 - mw / 2.0, y + 15.0 + 15.0 - mh / 2.0, m, Col::Card);
            let th = title.h;
            d.push_text(tx, y + 14.0, title, fg);
            d.push_text(tx, y + 14.0 + th + 3.0, detail, Col::Text);
            y += h + 10.0;
        }

        // Right now.
        y += 22.0;
        let t = self.text("Right now", 19.0, Semi, cw, true);
        let th = t.h;
        d.push_text(x0, y, t, Col::Text);
        y += th + 10.0;
        if let Some(s) = s {
            let cols = if p.window_w > 780.0 { 3 } else { 2 };
            let cell_w = cw / cols as f32;
            let inner = cell_w - 10.0 - 2.0 - 32.0;
            let tiles: Vec<_> = tiles(s)
                .into_iter()
                .map(|(label, value, detail, hl)| {
                    let l = self.text(&label, 13.0, Normal, inner, true);
                    let v = self.text_inner(&value, 22.0, Semi, inner, false, true);
                    let dt = (!detail.is_empty()).then(|| self.text(&detail, 13.0, Normal, inner, true));
                    let h = 1.0 + 12.0 + l.h + 2.0 + v.h + 2.0 + dt.as_ref().map_or(0.0, |t| t.h) + 14.0 + 1.0;
                    (l, v, dt, hl, h)
                })
                .collect();
            let cell_h = tiles.iter().map(|t| t.4).fold(0.0, f32::max) + 10.0;
            let n = tiles.len();
            for (i, (l, v, dt, hl, _)) in tiles.into_iter().enumerate() {
                let (row, col) = (i / cols, i % cols);
                let r = Rect::new(x0 + col as f32 * cell_w, y + row as f32 * cell_h, cell_w - 10.0, cell_h - 10.0);
                d.items.push(Item::Fill { r, radius: 10.0, col: if hl { Col::WarnBg } else { Col::Card }, alpha: 1.0 });
                d.items.push(Item::Stroke { r, radius: 10.0, col: Col::Border });
                let (tx, mut ty) = (r.l + 1.0 + 16.0, r.t + 1.0 + 12.0);
                let lh = l.h;
                d.push_text(tx, ty, l, Col::Sub);
                ty += lh + 2.0;
                let vh = v.h;
                d.push_text(tx, ty, v, if hl { Col::WarnFg } else { Col::Text });
                ty += vh + 2.0;
                if let Some(dt) = dt {
                    d.push_text(tx, ty, dt, Col::Sub);
                }
            }
            y += n.div_ceil(cols) as f32 * cell_h;
        }

        // What changes when you unplug.
        y += 26.0;
        let (chk, cbw, cbh) = self.check_label("Show settings that stay the same", cw);
        let t = self.text("What changes when you unplug", 19.0, Semi, (cw - cbw).max(50.0), true);
        let row_h = t.h.max(cbh);
        d.push_text(x0, y, t, Col::Text);
        d.push_check(Rect::new(x0 + cw - cbw, y + row_h - cbh, cbw, cbh), chk, Action::ShowAll);
        y += row_h + 4.0;
        if let Some(s) = s {
            let intro = self.text(&table_intro(s), 14.0, Normal, cw, true);
            let ih = intro.h;
            d.push_text(x0, y, intro, Col::Sub);
            y += ih;
        }
        y += 10.0;
        y = self.table(&mut d, s, p.show_all, x0, y, cw);

        // Energy saver explainer.
        y += 26.0;
        let t = self.text("What energy saver does when it's on", 19.0, Semi, cw, true);
        let th = t.h;
        d.push_text(x0, y, t, Col::Text);
        y += th + 8.0;
        {
            let card_top = y;
            let fill_at = d.items.len();
            let ix = x0 + 1.0 + 18.0;
            let iw = cw - 2.0 - 36.0;
            let mut cy = y + 1.0 + 14.0;
            if let Some(s) = s {
                let dot = self.text("\u{2022}", 14.0, Normal, 20.0, false);
                let dot_w = dot.w + 10.0;
                drop(dot);
                for line in explainer(s) {
                    cy += 3.0;
                    let dt = self.text("\u{2022}", 14.0, Normal, 20.0, false);
                    d.push_text(ix, cy, dt, Col::Sub);
                    let lt = self.text(&line, 14.0, Normal, iw - dot_w, true);
                    let lh = lt.h;
                    d.push_text(ix + dot_w, cy, lt, Col::Text);
                    cy += lh + 3.0;
                }
                let note = self.text(
                    "Windows doesn't publish an exact list, so this is the general picture. Laptop makers' apps (like Lenovo Vantage) can have their own battery modes, which this app can't see.",
                    12.5,
                    Normal,
                    iw,
                    true,
                );
                cy += 8.0;
                let nh = note.h;
                d.push_text(ix, cy, note, Col::Sub);
                cy += nh;
            }
            let h = cy + 14.0 + 1.0 - card_top;
            card(&mut d, fill_at, Rect::new(x0, card_top, cw, h));
            y = card_top + h;
        }

        // Footer: reminder checkbox, read-only note, Refresh now.
        y += 26.0;
        {
            let card_top = y;
            let fill_at = d.items.len();
            let ix = x0 + 1.0 + 18.0;
            let iw = cw - 2.0 - 36.0;
            let mut cy = y + 1.0 + 14.0;
            let (chk, w, h) = self.check_label(
                "Keep running in the tray and remind me when I'm plugged in with energy saver still on",
                iw,
            );
            d.push_check(Rect::new(ix, cy, w, h), chk, Action::Remind);
            cy += h + 12.0;
            let (rb, rbw, rbh) = self.button("Refresh now");
            let lw = iw - rbw;
            let note = self.text("Read-only: Battery Check only looks at your settings. It never changes them.", 14.0, Normal, lw, true);
            let upd = self.text(p.updated, 14.0, Normal, lw, true);
            let left_h = note.h + if p.updated.is_empty() { 0.0 } else { 2.0 + upd.h };
            let row_h = left_h.max(rbh);
            let ly = cy + (row_h - left_h) / 2.0;
            let nh = note.h;
            d.push_text(ix, ly, note, Col::Text);
            if !p.updated.is_empty() {
                d.push_text(ix, ly + nh + 2.0, upd, Col::Sub);
            }
            d.push_button(Rect::new(ix + iw - rbw, cy + (row_h - rbh) / 2.0, rbw, rbh), rb, Action::Refresh);
            cy += row_h;
            let h = cy + 14.0 + 1.0 - card_top;
            card(&mut d, fill_at, Rect::new(x0, card_top, cw, h));
            y = card_top + h;
        }

        d.height = y + 28.0;
        d
    }

    /// The plugged-in vs battery table. Returns the y below it.
    fn table(&self, d: &mut Doc, s: Option<&PowerSnapshot>, show_all: bool, x0: f32, y: f32, cw: f32) -> f32 {
        const VAL_W: f32 = 190.0;
        let card_top = y;
        let fill_at = d.items.len();
        let inner_l = x0 + 1.0;
        let inner_w = cw - 2.0;
        let name_w = (inner_w - 2.0 * VAL_W).max(120.0);
        let c1 = inner_l + name_w;
        let c2 = c1 + VAL_W;
        let top = y + 1.0 + 4.0;
        let mut ry = top;

        let now_col = if s.and_then(|s| s.plugged_in) == Some(false) { 2 } else { 1 };
        let band_at = d.items.len();

        // Header row.
        let h0 = self.text("Setting", 14.0, Semi, name_w - 30.0, true);
        let h1 = self.text(if now_col == 1 { "Plugged in (now)" } else { "Plugged in" }, 14.0, Semi, VAL_W - 30.0, true);
        let h2 = self.text(if now_col == 2 { "On battery (now)" } else { "On battery" }, 14.0, Semi, VAL_W - 30.0, true);
        let hh = h0.h.max(h1.h).max(h2.h) + 18.0;
        d.push_text(inner_l + 18.0, ry + 12.0, h0, Col::Text);
        d.push_text(c1 + 18.0, ry + 12.0, h1, Col::Text);
        d.push_text(c2 + 18.0, ry + 12.0, h2, Col::Text);
        ry += hh;

        let rows = s.map(|s| table_rows(s, show_all)).unwrap_or_default();
        let mut group: Option<&str> = None;
        for row in &rows {
            if group != Some(row.group) {
                group = Some(row.group);
                let g = self.text(&row.group.to_uppercase(), 12.0, Semi, name_w - 18.0, true);
                let gh = g.h;
                d.push_text(inner_l + 18.0, ry + 12.0, g, Col::Sub);
                ry += gh + 16.0;
            }
            let changes = row.changes_when_unplugged();
            // Name (+ "changes" pill) and hint.
            let nw = name_w - 30.0;
            let name = self.text(row.name, 14.0, Normal, nw, true);
            let (nx, ny) = (inner_l + 18.0, ry + 8.0);
            let mut name_h = name.h;
            let name_line_w = name.w;
            let name_lines_h = name.h;
            d.push_text(nx, ny, name, Col::Text);
            if changes {
                let pill = self.text("changes", 12.0, Semi, 200.0, false);
                let (pw, ph) = (pill.w + 16.0, pill.h + 3.0);
                let (px, py) = if name_line_w + 8.0 + pw <= nw {
                    (nx + name_line_w + 8.0, ny + (name_lines_h - ph) / 2.0)
                } else {
                    name_h += ph;
                    (nx, ny + name_lines_h)
                };
                d.items.push(Item::Fill { r: Rect::new(px, py, pw, ph), radius: 9.0, col: Col::ChangeBg, alpha: 1.0 });
                d.push_text(px + 8.0, py + 1.0, pill, Col::ChangeFg);
                name_h = name_h.max(ph);
            }
            if let Some(hint) = row.hint {
                let ht = self.text(hint, 12.5, Normal, nw, true);
                let hh = ht.h;
                d.push_text(nx, ny + name_h + 2.0, ht, Col::Sub);
                name_h += 2.0 + hh;
            }
            let (weight, col) = if changes { (Semi, Col::Text) } else { (Normal, Col::Sub) };
            let v1 = self.text(&row.plugged_in, 14.0, weight, VAL_W - 30.0, true);
            let v2 = self.text(&row.on_battery, 14.0, weight, VAL_W - 30.0, true);
            let row_h = name_h.max(v1.h).max(v2.h) + 16.0;
            d.push_text(c1 + 18.0, ry + 8.0, v1, col);
            d.push_text(c2 + 18.0, ry + 8.0, v2, col);
            d.items.push(Item::Line { x0: inner_l + 18.0, x1: inner_l + inner_w - 18.0, y: ry + 0.5, col: Col::Border });
            ry += row_h;
        }
        if rows.is_empty() && s.is_some() {
            let t = self.text("Nothing changes when you unplug.", 14.0, Normal, inner_w - 36.0, true);
            let th = t.h;
            d.push_text(inner_l + 18.0, ry + 10.0, t, Col::Sub);
            ry += th + 22.0;
        }

        // The column in use now, behind the text.
        let bx = if now_col == 1 { c1 } else { c2 };
        d.items.insert(
            band_at,
            Item::Fill { r: Rect { l: bx + 2.0, t: top, r: bx + VAL_W - 2.0, b: ry }, radius: 6.0, col: Col::NowBg, alpha: 0.55 },
        );
        let h = ry + 4.0 + 1.0 - card_top;
        card(d, fill_at, Rect::new(x0, card_top, cw, h));
        card_top + h
    }

    fn button(&self, label: &str) -> (Text, f32, f32) {
        let t = self.text(label, 14.0, Normal, 1000.0, false);
        let (w, h) = (t.w + 34.0, t.h + 20.0);
        (t, w.ceil(), h.ceil())
    }

    fn check_label(&self, label: &str, max_w: f32) -> (Text, f32, f32) {
        let t = self.text(label, 14.0, Normal, (max_w - CHECK_BOX - CHECK_GAP).max(40.0), true);
        let w = CHECK_BOX + CHECK_GAP + t.w;
        let h = t.h.max(CHECK_BOX);
        (t, w.ceil(), h.ceil())
    }

    // -----------------------------------------------------------------------------------------
    // Painting
    // -----------------------------------------------------------------------------------------

    /// A DC render target, drawn in software. A static page draws in a few ms on the CPU; this
    /// keeps the GPU driver (tens of MB, and a dGPU wake-up on some laptops) out of a battery
    /// app, and unlike a software HWND target it keeps no second full-window buffer.
    fn ensure_target(&mut self) -> Option<ID2D1DCRenderTarget> {
        if let Some(rt) = &self.rt {
            return Some(rt.clone());
        }
        unsafe {
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE },
                ..Default::default()
            };
            let rt = self.d2d.CreateDCRenderTarget(&props).ok()?;
            self.brush = None;
            self.rt = Some(rt.clone());
            Some(rt)
        }
    }

    /// Draws the page into `hdc` (from BeginPaint).
    pub fn paint(&mut self, hwnd: HWND, hdc: HDC, doc: &Doc, st: &PaintState) {
        let Some(rt) = self.ensure_target() else { return };
        unsafe {
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            if rt.BindDC(hdc, &rc).is_err() {
                return;
            }
            let dpi = GetDpiForWindow(hwnd).max(96) as f32;
            rt.SetDpi(dpi, dpi);
            if self.brush.is_none() {
                self.brush = rt.CreateSolidColorBrush(&color(st.dark, Col::Text), None).ok();
            }
            let Some(brush) = self.brush.clone() else { return };
            let set = |c: Col, a: f32| {
                let mut c = color(st.dark, c);
                c.a = a;
                brush.SetColor(&c);
            };
            let view_h = (rc.bottom - rc.top) as f32 * 96.0 / dpi;

            rt.BeginDraw();
            rt.Clear(Some(&color(st.dark, Col::Bg)));
            rt.SetTransform(&Matrix3x2::translation(0.0, -st.scroll));
            for item in &doc.items {
                let (t, b) = item.span();
                if b < st.scroll - 4.0 || t > st.scroll + view_h + 4.0 {
                    continue;
                }
                match item {
                    Item::Fill { r, radius, col, alpha } => {
                        set(*col, *alpha);
                        rt.FillRoundedRectangle(&rr(*r, *radius), &brush);
                    }
                    Item::Stroke { r, radius, col } => {
                        set(*col, 1.0);
                        rt.DrawRoundedRectangle(&rr(r.inset(0.5), *radius), &brush, 1.0, None);
                    }
                    Item::Line { x0, x1, y, col } => {
                        set(*col, 1.0);
                        rt.DrawLine(Vector2 { X: *x0, Y: *y }, Vector2 { X: *x1, Y: *y }, &brush, 1.0, None);
                    }
                    Item::Circle { cx, cy, radius, col } => {
                        set(*col, 1.0);
                        let e = D2D1_ELLIPSE { point: Vector2 { X: *cx, Y: *cy }, radiusX: *radius, radiusY: *radius };
                        rt.FillEllipse(&e, &brush);
                    }
                    Item::Text { x, y, text, col } => {
                        set(*col, 1.0);
                        draw_text(&rt, *x, *y, text, &brush);
                    }
                    Item::Button { r, label, action } => {
                        let hot = st.hover == Some(*action);
                        let focus = st.focus == Some(*action);
                        set(Col::Card, 1.0);
                        rt.FillRoundedRectangle(&rr(*r, 8.0), &brush);
                        set(if hot || focus { Col::Accent } else { Col::Border }, 1.0);
                        if focus {
                            rt.DrawRoundedRectangle(&rr(r.inset(1.0), 7.0), &brush, 2.0, None);
                        } else {
                            rt.DrawRoundedRectangle(&rr(r.inset(0.5), 8.0), &brush, 1.0, None);
                        }
                        set(Col::Text, 1.0);
                        let lx = r.l + (r.r - r.l - label.w) / 2.0;
                        let ly = r.t + (r.b - r.t - label.h) / 2.0;
                        draw_text(&rt, lx, ly, label, &brush);
                    }
                    Item::Check { r, label, action } => {
                        let checked = match action {
                            Action::ShowAll => st.show_all,
                            Action::Remind => st.remind,
                            _ => false,
                        };
                        let hot = st.hover == Some(*action);
                        let focus = st.focus == Some(*action);
                        let by = r.t + ((label.h.min(CHECK_BOX + 4.0)) - CHECK_BOX).max(0.0) / 2.0;
                        let bx = Rect::new(r.l, by, CHECK_BOX, CHECK_BOX);
                        if checked {
                            set(Col::Accent, 1.0);
                            rt.FillRoundedRectangle(&rr(bx, 4.0), &brush);
                            set(Col::AccentText, 1.0);
                            let p = |x: f32, y: f32| Vector2 { X: bx.l + x, Y: bx.t + y };
                            rt.DrawLine(p(4.5, 9.5), p(7.8, 12.8), &brush, 2.0, None);
                            rt.DrawLine(p(7.8, 12.8), p(13.8, 5.5), &brush, 2.0, None);
                        } else {
                            set(Col::Bg, 1.0);
                            rt.FillRoundedRectangle(&rr(bx, 4.0), &brush);
                            set(if hot { Col::Accent } else { Col::Sub }, 1.0);
                            rt.DrawRoundedRectangle(&rr(bx.inset(0.75), 3.5), &brush, 1.5, None);
                        }
                        if focus {
                            set(Col::Accent, 1.0);
                            let ring = Rect { l: bx.l - 3.0, t: bx.t - 3.0, r: bx.r + 3.0, b: bx.b + 3.0 };
                            rt.DrawRoundedRectangle(&rr(ring, 6.0), &brush, 2.0, None);
                        }
                        set(Col::Text, 1.0);
                        let lx = r.l + CHECK_BOX + CHECK_GAP;
                        draw_text(&rt, lx, r.t, label, &brush);
                    }
                }
            }
            rt.SetTransform(&Matrix3x2::identity());
            if rt.EndDraw(None, None).is_err() {
                // Device lost (driver update, GPU reset): recreate everything on the next paint.
                self.release_target();
            }
        }
    }
}

fn draw_text(rt: &ID2D1RenderTarget, x: f32, y: f32, t: &Text, brush: &ID2D1SolidColorBrush) {
    if let Some(l) = &t.layout {
        unsafe { rt.DrawTextLayout(Vector2 { X: x, Y: y }, l, brush, D2D1_DRAW_TEXT_OPTIONS_NONE) };
    }
}

const CHECK_BOX: f32 = 18.0;
const CHECK_GAP: f32 = 8.0;

fn rr(r: Rect, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius }
}

/// A card (fill + 1-px border) behind everything pushed since `fill_at`.
fn card(d: &mut Doc, fill_at: usize, r: Rect) {
    d.items.insert(fill_at, Item::Stroke { r, radius: 10.0, col: Col::Border });
    d.items.insert(fill_at, Item::Fill { r, radius: 10.0, col: Col::Card, alpha: 1.0 });
}

impl Doc {
    fn push_text(&mut self, x: f32, y: f32, text: Text, col: Col) {
        self.items.push(Item::Text { x, y, text, col });
    }
    fn push_button(&mut self, r: Rect, label: Text, action: Action) {
        self.hits.push((r, action));
        self.items.push(Item::Button { r, label, action });
    }
    fn push_check(&mut self, r: Rect, label: Text, action: Action) {
        self.hits.push((r, action));
        self.items.push(Item::Check { r, label, action });
    }
}

// ---------------------------------------------------------------------------------------------
// Page text (pure, tested)
// ---------------------------------------------------------------------------------------------

pub fn subline(s: &PowerSnapshot) -> String {
    let mut sub = Vec::new();
    if let (true, Some(pct)) = (s.has_battery, s.battery_percent) {
        let state = if s.plugged_in == Some(true) {
            if s.charging { "charging" } else { "not charging" }
        } else {
            "draining"
        };
        sub.push(format!("{pct}% \u{b7} {state}"));
        if let Some(t) = s.time_left_secs {
            sub.push(format!("about {} left", advice::time_left(t)));
        }
    }
    sub.push(format!("Energy saver {}", if s.energy_saver_on { "ON" } else { "off" }));
    sub.push(format!("Power mode: {}", advice::describe(s.mode_now)));
    sub.join("   \u{b7}   ")
}

/// (label, value, detail, highlight) for each "Right now" tile.
pub fn tiles(s: &PowerSnapshot) -> Vec<(String, String, String, bool)> {
    let mut t = Vec::new();
    let (src, src_detail) = match s.plugged_in {
        Some(true) => ("Plugged in", "Using the charger"),
        Some(false) => ("Battery", "Unplugged"),
        None => ("Unknown", "Windows didn't say"),
    };
    t.push(("Power source".into(), src.into(), src_detail.into(), false));

    if s.has_battery {
        let mut detail = match s.battery_watts {
            Some(w) if w > 0.05 => format!("Charging at {} W", advice::one_decimal(w)),
            Some(w) if w < -0.05 => format!("Using {} W", advice::one_decimal(-w)),
            None => if s.charging { "Charging" } else { "" }.to_string(),
            _ => if s.plugged_in == Some(true) && !s.charging { "Holding (not charging)" } else { "" }.to_string(),
        };
        if let Some(wh) = s.full_charge_wh {
            if !detail.is_empty() {
                detail.push_str(" \u{b7} ");
            }
            detail.push_str(&format!("{} Wh when full", advice::up_to_one_decimal(wh)));
        }
        let value = s.battery_percent.map(|p| format!("{p}%")).unwrap_or_else(|| "\u{2014}".into());
        t.push(("Battery".into(), value, detail, false));
    }

    t.push((
        "Energy saver".into(),
        if s.energy_saver_on { "On" } else { "Off" }.into(),
        s.energy_saver_auto_on_battery
            .map(|v| format!("On battery: {}", advice::energy_saver_trigger(v as u32).to_lowercase()))
            .unwrap_or_default(),
        s.energy_saver_on && s.plugged_in == Some(true),
    ));

    t.push((
        "Power mode".into(),
        advice::describe(s.mode_now).into(),
        format!(
            "Plugged in: {} \u{b7} Battery: {}",
            advice::describe(s.mode_plugged_in),
            advice::describe(s.mode_on_battery)
        ),
        s.plugged_in == Some(true) && s.mode_plugged_in == PowerMode::BestPowerEfficiency,
    ));

    let screen_detail = match (s.refresh_hz, s.max_refresh_hz) {
        (Some(hz), Some(max)) if max > hz => format!("{hz} Hz (can do {max} Hz)"),
        (Some(hz), _) => format!("{hz} Hz refresh rate"),
        _ => String::new(),
    };
    let slower = matches!((s.refresh_hz, s.max_refresh_hz), (Some(a), Some(b)) if a < b);
    t.push((
        "Screen".into(),
        s.brightness_percent.map(|b| format!("{b}% bright")).unwrap_or_else(|| "\u{2014}".into()),
        screen_detail,
        s.plugged_in == Some(true) && slower,
    ));

    t.push(("Power plan".into(), s.power_plan_name.clone(), "Control Panel > Power Options".into(), false));
    t
}

pub fn table_intro(s: &PowerSnapshot) -> String {
    let changing = s.settings.iter().filter(|r| r.changes_when_unplugged()).count();
    let mode_changes = s.mode_plugged_in != s.mode_on_battery;
    if changing == 0 {
        if mode_changes {
            "Only the power mode changes when you unplug. The highlighted column is the one in use now.".into()
        } else {
            "Nothing below differs between plugged in and battery.".into()
        }
    } else {
        format!(
            "{changing} power plan setting{} switch{} when you unplug{}. The highlighted column is the one in use now.",
            if changing == 1 { "" } else { "s" },
            if changing == 1 { "es" } else { "" },
            if mode_changes { ", plus the power mode" } else { "" }
        )
    }
}

/// Power mode first (it isn't part of the plan, but it's the main thing that switches),
/// then the plan settings; only the ones that change unless `show_all`.
pub fn table_rows(s: &PowerSnapshot, show_all: bool) -> Vec<SettingRow> {
    let mode = SettingRow {
        group: "Power mode",
        name: "Power mode",
        plugged_in: advice::describe(s.mode_plugged_in).into(),
        on_battery: advice::describe(s.mode_on_battery).into(),
        hint: Some("The slider in Settings > Power & battery. Best power efficiency slows the PC to save battery."),
    };
    let mut all = Vec::new();
    if show_all || mode.changes_when_unplugged() {
        all.push(mode);
    }
    all.extend(s.settings.iter().filter(|r| show_all || r.changes_when_unplugged()).cloned());
    all
}

pub fn explainer(s: &PowerSnapshot) -> Vec<String> {
    let dim = s
        .settings
        .iter()
        .find(|r| r.name == "Screen brightness while it's on")
        .map(|r| r.on_battery.clone())
        .unwrap_or_else(|| "a lower level".into());
    let trigger = s
        .energy_saver_auto_on_battery
        .map(|t| advice::energy_saver_trigger(t as u32))
        .unwrap_or_else(|| "unknown".into());
    vec![
        format!("Dims the screen to {dim} brightness."),
        "Limits apps working in the background, and some syncing and notifications.".into(),
        "Switches the power mode to save power, which makes the PC feel slower.".into(),
        "Turns off some visual effects like transparency.".into(),
        if trigger == "Always" {
            "Your setting: it comes on every time you unplug, and should go off by itself when you plug back in. If you turned it on yourself (Win + A), you have to turn it off yourself too.".into()
        } else {
            format!(
                "Your setting on battery: {}. If you turn it on yourself (Win + A), it stays on until you turn it off.",
                trigger.to_lowercase()
            )
        },
    ]
}

pub fn tray_text(s: &PowerSnapshot, alerts: &[Alert]) -> String {
    if let Some(w) = alerts.iter().find(|a| a.level == AlertLevel::Warning) {
        return w.title.clone();
    }
    let place = match s.plugged_in {
        Some(true) => "Plugged in",
        Some(false) => "On battery",
        None => "Power source unknown",
    };
    let saver = if s.energy_saver_on { "saver on" } else { "saver off" };
    match s.battery_percent {
        Some(p) => format!("{place} \u{b7} {p}% \u{b7} {saver}"),
        None => format!("{place} \u{b7} {saver}"),
    }
}

/// "Updated 3:04:05 PM. Checks again every 5 seconds…" plus any read errors.
pub fn updated_text(s: &PowerSnapshot) -> String {
    let (h, m, sec) = s.read_at;
    let (h12, ampm) = match h {
        0 => (12, "AM"),
        1..=11 => (h, "AM"),
        12 => (12, "PM"),
        _ => (h - 12, "PM"),
    };
    let mut t = format!(
        "Updated {h12}:{m:02}:{sec:02} {ampm}. Checks again every 5 seconds (30 in the tray) and the moment you plug in or unplug."
    );
    if !s.read_errors.is_empty() {
        t.push_str("  ");
        t.push_str(&s.read_errors.join(" "));
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap() -> PowerSnapshot {
        PowerSnapshot {
            plugged_in: Some(true),
            battery_percent: Some(80),
            charging: true,
            mode_plugged_in: PowerMode::BestPerformance,
            mode_on_battery: PowerMode::BestPowerEfficiency,
            mode_now: PowerMode::BestPerformance,
            energy_saver_auto_on_battery: Some(20),
            battery_watts: Some(12.34),
            full_charge_wh: Some(57.0),
            refresh_hz: Some(60),
            max_refresh_hz: Some(120),
            brightness_percent: Some(70),
            power_plan_name: "Balanced".into(),
            read_at: (15, 4, 5),
            settings: vec![
                SettingRow { group: "Speed", name: "A", plugged_in: "1".into(), on_battery: "1".into(), hint: None },
                SettingRow { group: "Speed", name: "B", plugged_in: "1".into(), on_battery: "2".into(), hint: None },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn subline_reads_like_before() {
        assert_eq!(
            subline(&snap()),
            "80% \u{b7} charging   \u{b7}   Energy saver off   \u{b7}   Power mode: Best performance"
        );
        let s = PowerSnapshot { plugged_in: Some(false), time_left_secs: Some(5400), ..snap() };
        assert!(subline(&s).starts_with("80% \u{b7} draining   \u{b7}   about 1 hr 30 min left"));
    }

    #[test]
    fn tiles_read_like_before() {
        let t = tiles(&snap());
        assert_eq!(t.len(), 6);
        assert_eq!(t[1].2, "Charging at 12.3 W \u{b7} 57 Wh when full");
        assert_eq!(t[2].2, "On battery: below 20% battery");
        assert_eq!(t[4], ("Screen".into(), "70% bright".into(), "60 Hz (can do 120 Hz)".into(), true));
        let no_battery = PowerSnapshot { has_battery: false, ..snap() };
        assert_eq!(tiles(&no_battery).len(), 5);
    }

    #[test]
    fn table_shows_changes_unless_show_all() {
        let s = snap();
        let rows = table_rows(&s, false);
        assert_eq!(rows.iter().map(|r| r.name).collect::<Vec<_>>(), ["Power mode", "B"]);
        assert_eq!(table_rows(&s, true).len(), 3);
        assert_eq!(
            table_intro(&s),
            "1 power plan setting switches when you unplug, plus the power mode. The highlighted column is the one in use now."
        );
    }

    #[test]
    fn explainer_and_footer_text() {
        let e = explainer(&snap());
        assert_eq!(e[0], "Dims the screen to a lower level brightness.");
        assert!(e[4].starts_with("Your setting on battery: below 20% battery."));
        assert!(updated_text(&snap()).starts_with("Updated 3:04:05 PM. Checks again"));
        let midnight = PowerSnapshot { read_at: (0, 0, 9), ..snap() };
        assert!(updated_text(&midnight).starts_with("Updated 12:00:09 AM."));
    }

    #[test]
    fn tray_text_prefers_the_warning() {
        let s = snap();
        assert_eq!(tray_text(&s, &[]), "Plugged in \u{b7} 80% \u{b7} saver off");
        let w = [Alert::new(AlertLevel::Warning, "Fix me", "")];
        assert_eq!(tray_text(&s, &w), "Fix me");
    }
}
