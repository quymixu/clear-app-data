use crate::platform::Lang;
use clear_app_data::{catalog::wide, names::clean_local};
use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    ptr::null_mut,
    rc::Rc,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{
        Controls::{DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED},
        WindowsAndMessaging::*,
    },
};

pub const HOME: u32 = 10;
pub const HISTORY: u32 = 11;
pub const LANGUAGE: u32 = 12;
pub const THEME: u32 = 13;
pub const RESET: u32 = 15;
pub const CACHE: u32 = 16;
pub const DEEP: u32 = 17;
pub const ALL: u32 = 18;
pub const BACKUP: u32 = 19;
pub const PRIMARY: u32 = 20;
pub const CLOSE: u32 = 21;
pub const OPEN: u32 = 22;
pub const FORGET: u32 = 23;
pub const BASEDIR: u32 = 24;
pub const SCAN_ISSUES: u32 = 25;
pub const SEARCH: u32 = 30;
pub const APPS: u32 = 31;
pub const ITEMS: u32 = 32;
pub const SEARCH_BY_NAME: u32 = 33;
pub const DETAILS: u32 = 34;
pub const BUTTONS: &[u32] = &[
    HOME,
    HISTORY,
    LANGUAGE,
    THEME,
    RESET,
    CACHE,
    DEEP,
    ALL,
    BACKUP,
    PRIMARY,
    CLOSE,
    OPEN,
    FORGET,
    BASEDIR,
    SCAN_ISSUES,
    SEARCH_BY_NAME,
    DETAILS,
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Box2 {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
pub fn area(x: i32, y: i32, w: i32, h: i32) -> Box2 {
    Box2 {
        x,
        y,
        w: w.max(0),
        h: h.max(0),
    }
}
impl Box2 {
    fn inset(self, x: i32, y: i32) -> Self {
        area(self.x + x, self.y + y, self.w - 2 * x, self.h - 2 * y)
    }
    pub fn pixels(self, dpi: i32) -> RECT {
        let s = |a: i32| (a * dpi + 48) / 96;
        RECT {
            left: s(self.x),
            top: s(self.y),
            right: s(self.x + self.w),
            bottom: s(self.y + self.h),
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Nav(bool),
    Weak,
    Accent,
    Delete,
    Choice(bool),
    Check(bool, bool),
    Link,
}
pub struct Button {
    pub id: u32,
    pub rect: Box2,
    pub text: String,
    pub kind: Kind,
    pub enabled: bool,
}
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Location {
    Drive(char),
    Registry,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Confirmed,
    Workspace,
    NameOnly,
}
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Group {
    pub tier: Tier,
    pub location: Location,
}
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Row {
    pub source: usize,
    pub group: Option<Group>,
    pub title: String,
    pub sub: String,
    pub size: String,
    pub icon: Option<PathBuf>,
    pub checked: bool,
    pub view_only: bool,
    pub warn: bool,
    pub open: bool,
}
pub struct View {
    pub w: i32,
    pub h: i32,
    pub left: i32,
    pub lang: Lang,
    pub backups: bool,
    pub buttons: Vec<Button>,
    pub apps: Vec<Row>,
    pub items: Vec<Row>,
    pub selected: Option<usize>,
    pub search: Box2,
    pub app_list: Box2,
    pub results: Box2,
    pub title: String,
    pub subtitle: String,
    pub large_icon: Option<PathBuf>,
    pub empty: String,
    pub help: String,
    pub total: String,
    pub footer: String,
    pub notice: String,
    pub warn: bool,
    pub working: Option<(usize, usize)>,
}
impl View {
    pub fn header_height(&self, index: usize) -> i32 {
        let group = self.items[index].group;
        if group.is_some() && (index == 0 || group != self.items[index - 1].group) {
            32
        } else {
            0
        }
    }
    pub fn active(&self) -> bool {
        !self.title.is_empty()
    }
    pub fn right(&self) -> Box2 {
        area(self.left + 32, 76, self.w - self.left - 52, self.h - 96)
    }
    pub fn button(&self, id: u32) -> Option<&Button> {
        self.buttons.iter().find(|b| b.id == id)
    }
}
#[derive(Clone, Copy)]
struct Palette {
    bg: u32,
    card: u32,
    ink: u32,
    sub: u32,
    border: u32,
    blue: u32,
    soft: u32,
    light: u32,
    muted: u32,
    warn: u32,
    warning: u32,
    red: u32,
    red_bg: u32,
}
fn rgb(hex: u32) -> u32 {
    (hex & 0xff) << 16 | (hex & 0xff00) | (hex >> 16)
}
impl Palette {
    fn new(dark: bool) -> Self {
        let ar = if dark {
            [
                0x121821, 0x1c2430, 0xf0f5fc, 0xa7b6ca, 0x334155, 0x86baff, 0x233e62, 0x263241,
                0x7a8ca4, 0xffce81, 0x463822, 0xff958b, 0x4b2a31,
            ]
        } else {
            [
                0xf3f6fa, 0xffffff, 0x182539, 0x5c6b80, 0xdce3ed, 0x155fc6, 0xe8f2ff, 0xf0f4f9,
                0x8997aa, 0x865305, 0xfff5df, 0xb02d37, 0xffe9e7,
            ]
        };
        let [
            bg,
            card,
            ink,
            sub,
            border,
            blue,
            soft,
            light,
            muted,
            warn,
            warning,
            red,
            red_bg,
        ] = ar.map(rgb);
        Self {
            bg,
            card,
            ink,
            sub,
            border,
            blue,
            soft,
            light,
            muted,
            warn,
            warning,
            red,
            red_bg,
        }
    }
    fn group(self, tier: Tier) -> (u32, u32) {
        match tier {
            Tier::Confirmed => (self.blue, self.soft),
            Tier::Workspace => (self.warn, self.warning),
            Tier::NameOnly => (self.red, self.red_bg),
        }
    }
}
struct OwnedIcon(HICON);
impl Drop for OwnedIcon {
    fn drop(&mut self) {
        // SAFETY: only icons returned by PrivateExtractIconsW are owned here.
        unsafe {
            if !self.0.is_null() {
                DestroyIcon(self.0);
            }
        }
    }
}
pub struct Skin {
    pub dpi: i32,
    pub dark: bool,
    pub brush: HBRUSH,
    fonts: [HFONT; 7],
    pal: Palette,
    icon: HICON,
    icons: RefCell<HashMap<(PathBuf, i32), OwnedIcon>>,
}
impl Skin {
    pub fn new(dpi: i32, dark: bool, icon: HICON) -> Self {
        let pal = Palette::new(dark);
        // SAFETY: CreateFontW copies a null-terminated family name; the lifetime is managed by Skin.
        let fonts = [
            (13, 400),
            (14, 400),
            (14, 600),
            (16, 600),
            (20, 600),
            (23, 600),
            (16, 400),
        ]
        .map(|(size, weight)| unsafe {
            CreateFontW(
                -(size * dpi + 48) / 96,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                CLEARTYPE_QUALITY as u32,
                0,
                wide("Segoe UI").as_ptr(),
            )
        });
        // SAFETY: solid brushes are owned by the UI thread and released in Drop.
        Self {
            dpi,
            dark,
            brush: unsafe { CreateSolidBrush(pal.card) },
            fonts,
            pal,
            icon,
            icons: RefCell::new(HashMap::new()),
        }
    }
    pub fn px(&self, v: i32) -> i32 {
        (v * self.dpi + 48) / 96
    }
    pub fn font(&self) -> HFONT {
        self.fonts[1]
    }
    pub fn input_color(&self, dc: HDC) -> isize {
        // SAFETY: dc comes from WM_CTLCOLOR and is only used during the callback.
        unsafe {
            SetBkColor(dc, self.pal.card);
            SetTextColor(dc, self.pal.ink);
        }
        self.brush as isize
    }
    fn app_icon(&self, path: &Path, px: i32) -> HICON {
        if !clean_local(path)
            || !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
        {
            return null_mut();
        }
        let key = (path.to_path_buf(), px);
        if let Some(icon) = self.icons.borrow().get(&key) {
            return icon.0;
        }
        let mut icon = null_mut();
        // SAFETY: extract one icon resource from a local file. No application is launched.
        unsafe {
            PrivateExtractIconsW(
                wide(&path.to_string_lossy()).as_ptr(),
                0,
                px,
                px,
                &mut icon,
                null_mut(),
                1,
                0,
            );
        }
        self.icons.borrow_mut().insert(key, OwnedIcon(icon));
        icon
    }
}
impl Drop for Skin {
    fn drop(&mut self) {
        // SAFETY: fonts and brush belong to this Skin. Drawing has restored every selected object.
        unsafe {
            for font in self.fonts {
                DeleteObject(font);
            }
            DeleteObject(self.brush);
        }
    }
}
pub struct Frame {
    pub skin: Rc<Skin>,
    pub v: View,
}
thread_local! {static CURRENT:RefCell<Option<Rc<Frame>>>=const{RefCell::new(None)};}
pub fn frame() -> Option<Rc<Frame>> {
    CURRENT.with(|slot| slot.borrow().clone())
}
pub fn install(view: Option<Rc<Frame>>) {
    CURRENT.with(|slot| *slot.borrow_mut() = view)
}

struct Canvas<'a> {
    dc: HDC,
    skin: &'a Skin,
}
impl Canvas<'_> {
    fn fill(&self, b: Box2, color: u32) {
        // SAFETY: dc is a current paint DC; FillRect borrows the brush only during this call.
        unsafe {
            let brush = CreateSolidBrush(color);
            FillRect(self.dc, &b.pixels(self.skin.dpi), brush);
            DeleteObject(brush);
        }
    }
    fn rect(&self, b: Box2, rad: i32, fill: u32, border: u32) {
        let r = b.pixels(self.skin.dpi);
        // SAFETY: selected objects are restored before their handles are released.
        unsafe {
            let brush = CreateSolidBrush(fill);
            let pen = CreatePen(PS_SOLID, 1, border);
            let old_b = SelectObject(self.dc, brush);
            let old_p = SelectObject(self.dc, pen);
            let d = self.skin.px(2 * rad);
            RoundRect(self.dc, r.left, r.top, r.right, r.bottom, d, d);
            SelectObject(self.dc, old_b);
            SelectObject(self.dc, old_p);
            DeleteObject(brush);
            DeleteObject(pen);
        }
    }
    fn line(&self, points: &[(i32, i32)], width: i32, color: u32) {
        let pts = points
            .iter()
            .map(|(x, y)| POINT {
                x: self.skin.px(*x),
                y: self.skin.px(*y),
            })
            .collect::<Vec<_>>();
        // SAFETY: points is stable and the selected pen is restored after the polyline.
        unsafe {
            let pen = CreatePen(PS_SOLID, self.skin.px(width).max(1), color);
            let old = SelectObject(self.dc, pen);
            Polyline(self.dc, pts.as_ptr(), pts.len() as i32);
            SelectObject(self.dc, old);
            DeleteObject(pen);
        }
    }
    fn text(&self, s: &str, b: Box2, font: usize, color: u32, align: u32) {
        if s.is_empty() || b.w <= 0 || b.h <= 0 {
            return;
        }
        let value = wide(s);
        let mut r = b.pixels(self.skin.dpi);
        let flags = if align & DT_WORDBREAK != 0 {
            DT_WORDBREAK
        } else {
            DT_VCENTER | DT_SINGLELINE
        };
        // SAFETY: immutable text has no DT_MODIFYSTRING flag and is valid through DrawTextW.
        unsafe {
            let old = SelectObject(self.dc, self.skin.fonts[font]);
            SetBkMode(self.dc, TRANSPARENT as i32);
            SetTextColor(self.dc, color);
            DrawTextW(
                self.dc,
                value.as_ptr(),
                -1,
                &mut r,
                DT_NOPREFIX | DT_END_ELLIPSIS | flags | align,
            );
            SelectObject(self.dc, old);
        }
    }
    fn path(&self, label: &str, area: Box2, color: u32) {
        let text = wide(label);
        let n = (text.len() - 1) as i32;
        let mut fit = 0;
        // SAFETY: measure the path with the same font and DC used for drawing.
        // The input is UTF-16 and the measured prefix is bounded by its length.
        unsafe {
            let old = SelectObject(self.dc, self.skin.fonts[1]);
            GetTextExtentExPointW(
                self.dc,
                text.as_ptr(),
                n,
                self.skin.px(area.w),
                &mut fit,
                null_mut(),
                &mut SIZE::default(),
            );
            SelectObject(self.dc, old);
        }
        if fit <= 0 || fit >= n {
            self.text(
                label,
                Box2 {
                    y: area.y + 5,
                    h: 24,
                    ..area
                },
                1,
                color,
                DT_LEFT,
            );
            return;
        }
        let mut end = fit as usize;
        if let Some(pos) = text[..end].iter().rposition(|&ch| ch == b'\\' as u16)
            && pos >= end / 2
        {
            end = pos + 1
        }
        if end > 0 && (0xd800..=0xdbff).contains(&text[end - 1]) {
            end -= 1
        }
        self.text(
            &String::from_utf16_lossy(&text[..end]),
            Box2 { h: 19, ..area },
            1,
            color,
            DT_LEFT,
        );
        self.text(
            &String::from_utf16_lossy(&text[end..n as usize]),
            Box2 {
                y: area.y + 19,
                h: 19,
                ..area
            },
            1,
            color,
            DT_PATH_ELLIPSIS,
        )
    }
    fn icon(&self, h: HICON, x: i32, y: i32, side: i32) {
        let s = self.skin;
        // SAFETY: shared application icon or a cached owned resource; draw synchronously.
        unsafe {
            DrawIconEx(
                self.dc,
                s.px(x),
                s.px(y),
                h,
                s.px(side),
                s.px(side),
                0,
                null_mut(),
                DI_NORMAL,
            );
        }
    }
    fn tile(&self, r: &str, path: Option<&Path>, x: i32, y: i32, n: i32) {
        let p = self.skin.pal;
        let handle = path
            .map(|path| self.skin.app_icon(path, self.skin.px(n - 4)))
            .unwrap_or(null_mut());
        if handle.is_null() {
            let shade = if self.skin.dark {
                p.soft
            } else {
                rgb([0xeaf2ff, 0xe3f6f0, 0xf2eeff, 0xfff0e9, 0xfbeef7]
                    [r.bytes().fold(0usize, |a, x| (a + x as usize) % 5)])
            };
            self.rect(area(x, y, n, n), 8, shade, shade);
            self.text(
                &r.chars().take(1).collect::<String>().to_uppercase(),
                area(x, y, n, n),
                3,
                p.blue,
                DT_CENTER,
            )
        } else {
            self.icon(handle, x + 2, y + 2, n - 4)
        }
    }
    fn tick(&self, x: i32, y: i32, checked: bool, mixed: bool, enabled: bool) {
        let p = self.skin.pal;
        let fill = if !enabled {
            p.light
        } else if checked || mixed {
            rgb(0x1769d6)
        } else {
            p.card
        };
        self.rect(
            area(x, y, 17, 17),
            4,
            fill,
            if !enabled {
                p.border
            } else if checked || mixed {
                fill
            } else {
                p.muted
            },
        );
        if mixed {
            self.fill(area(x + 4, y + 7, 9, 3), rgb(0xffffff))
        } else if checked {
            self.line(
                &[(x + 4, y + 8), (x + 7, y + 11), (x + 13, y + 5)],
                2,
                rgb(0xffffff),
            )
        }
    }
    fn group_header(&self, group: Group, l: Lang, w: i32, h: i32) {
        let p = self.skin.pal;
        let (ink, fill) = p.group(group.tier);
        let title = match group.tier {
            Tier::Confirmed => l.tr("Đã xác nhận", "Confirmed"),
            Tier::Workspace => l.tr("Làm việc và chia sẻ", "Workspaces and shared folders"),
            Tier::NameOnly => l.tr("Chỉ trùng tên", "Name matches only"),
        };
        self.rect(area(2, 2, w - 4, h - 3), 6, fill, fill);
        let icon = area(12, 8, 17, 17);
        self.rect(icon, 9, ink, ink);
        match group.tier {
            Tier::Confirmed => self.line(&[(16, 16), (19, 19), (25, 13)], 2, fill),
            Tier::Workspace => self.text("i", icon, 2, fill, DT_CENTER),
            Tier::NameOnly => self.text("!", icon, 2, fill, DT_CENTER),
        }
        self.text(title, area(39, 0, w - 142, h), 2, ink, DT_LEFT);
        let (label, width) = match group.location {
            Location::Drive(letter) => (format!("{letter}:"), 42),
            Location::Registry => ("Registry".into(), 82),
        };
        let badge = area(w - width - 10, 6, width, h - 11);
        self.rect(badge, 5, p.card, p.card);
        self.text(&label, badge, 2, ink, DT_CENTER);
    }
}
fn buffer(dc: HDC, r: RECT, skin: &Skin, render: impl FnOnce(&Canvas<'_>)) {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if w <= 0 || h <= 0 {
        return;
    }
    // SAFETY: draw into a private bitmap of the destination size and restore the DC before cleanup.
    unsafe {
        let mem = CreateCompatibleDC(dc);
        let bitmap = CreateCompatibleBitmap(dc, w, h);
        if mem.is_null() || bitmap.is_null() {
            if !bitmap.is_null() {
                DeleteObject(bitmap);
            }
            if !mem.is_null() {
                DeleteDC(mem);
            }
            return;
        }
        let prev = SelectObject(mem, bitmap);
        render(&Canvas { dc: mem, skin });
        BitBlt(dc, r.left, r.top, w, h, mem, 0, 0, SRCCOPY);
        SelectObject(mem, prev);
        DeleteObject(bitmap);
        DeleteDC(mem);
    }
}
impl Frame {
    pub fn paint(&self, dc: HDC, r: RECT) {
        let v = &self.v;
        let p = self.skin.pal;
        let l = v.lang;
        let w = v.w;
        let h = v.h;
        buffer(dc, r, &self.skin, |c| {
            c.fill(area(0, 0, w + 2, h + 2), p.bg);
            c.fill(area(0, 0, w + 2, 58), p.card);
            c.fill(area(0, 57, w + 2, 1), p.border);
            c.icon(self.skin.icon, 20, 12, 34);
            c.text("Clear App Data", area(65, 6, 167, 44), 4, p.ink, DT_LEFT);
            let sidebar = area(20, 76, v.left - 4, h - 96);
            c.rect(sidebar, 13, p.card, p.border);
            c.text(
                if v.backups {
                    l.tr("Bản sao lưu", "Backups")
                } else {
                    l.tr("Ứng dụng đã cài", "Installed apps")
                },
                area(38, 90, v.left - 90, 28),
                3,
                p.ink,
                DT_LEFT,
            );
            let badge = area(v.left - 47, 92, 45, 24);
            c.rect(badge, 11, p.light, p.light);
            c.text(&v.apps.len().to_string(), badge, 0, p.sub, DT_CENTER);
            if !v.backups {
                let input = area(36, 128, v.left - 36, 38);
                c.rect(input, 8, p.card, p.border);
                c.rect(area(49, 139, 13, 13), 7, p.card, p.sub);
                c.line(&[(60, 150), (65, 155)], 2, p.sub);
            }
            if v.apps.is_empty() {
                let y = if v.backups { 170 } else { 204 };
                c.text(
                    if v.backups {
                        l.tr("Chưa có bản sao lưu", "No backups yet")
                    } else if v.active() {
                        l.tr(
                            "Không có trong danh sách đã cài",
                            "Not in the installed list",
                        )
                    } else {
                        l.tr("Không tìm thấy ứng dụng", "No installed app found")
                    },
                    area(29, y, v.left - 22, 25),
                    1,
                    p.sub,
                    DT_CENTER,
                );
            }
            let b = v.right();
            let x = b.x;
            let width = b.w;
            c.rect(b, 13, p.card, p.border);
            if !v.active() {
                let y = (h / 2 - 48).max(110);
                c.icon(self.skin.icon, x + (width - 72) / 2, y - 18, 72);
                c.text(
                    &v.empty,
                    area(x + 12, y + 70, width - 24, 36),
                    4,
                    p.ink,
                    DT_CENTER,
                );
                c.text(
                    &v.help,
                    area(x + 36, y + 116, width - 72, 64),
                    1,
                    p.sub,
                    DT_CENTER | DT_WORDBREAK,
                );
                return;
            }
            c.tile(&v.title, v.large_icon.as_deref(), x + 21, 94, 44);
            c.text(
                &v.title,
                area(x + 78, 90, width - 99, 28),
                4,
                p.ink,
                DT_LEFT,
            );
            c.text(
                &v.subtitle,
                area(x + 78, 119, width - 99, 21),
                0,
                p.sub,
                DT_LEFT,
            );
            if !v.backups {
                c.rect(area(x + 20, 155, width - 40, 42), 9, p.light, p.light);
            }
            if !v.notice.is_empty() {
                let boxy = if v.backups { 153 } else { 208 };
                let bar = area(x + 20, boxy, width - 40, 43);
                let color = if v.warn { p.warning } else { p.soft };
                c.rect(bar, 7, color, color);
                let pad = if v.button(CLOSE).is_some()
                    || v.button(DETAILS).is_some()
                    || v.button(OPEN).is_some() && !v.backups
                {
                    161
                } else {
                    20
                };
                c.text(
                    &v.notice,
                    area(bar.x + 12, bar.y, bar.w - pad, 43),
                    1,
                    if v.warn { p.warn } else { p.blue },
                    DT_LEFT,
                )
            }
            let y = v.results.y;
            c.text(
                &v.total,
                area(
                    x + if v.backups { 22 } else { 188 },
                    y - 42,
                    width - if v.backups { 44 } else { 211 },
                    38,
                ),
                2,
                p.sub,
                if v.backups { DT_LEFT } else { DT_RIGHT },
            );
            c.fill(area(x + 19, y - 2, width - 38, 1), p.border);
            if v.items.is_empty() {
                let top = y + (v.results.h - 70).max(0) / 2;
                c.text(
                    &v.empty,
                    area(x + 20, top, width - 40, 30),
                    3,
                    p.ink,
                    DT_CENTER,
                );
                c.text(
                    &v.help,
                    area(x + 30, top + 35, width - 60, 44),
                    1,
                    p.sub,
                    DT_CENTER | DT_WORDBREAK,
                );
            }
            c.fill(area(x + 1, h - 108, width - 2, 1), p.border);
            if v.backups {
                c.text(
                    &v.footer,
                    area(x + 20, h - 101, width - 40, 23),
                    0,
                    p.sub,
                    DT_LEFT,
                );
            } else {
                c.text(
                    &v.footer,
                    area(x + 22, h - 62, width - 220, 27),
                    1,
                    p.sub,
                    DT_LEFT,
                );
            }
            if let Some((n, max)) = v.working {
                let progress = ((width - 2) as usize * n.min(max))
                    .checked_div(max)
                    .unwrap_or_default() as i32;
                c.fill(area(x + 1, h - 109, progress, 3), p.blue);
            }
        });
    }
    pub fn draw(&self, d: &DRAWITEMSTRUCT) {
        let v = &self.v;
        let p = self.skin.pal;
        let w = (d.rcItem.right - d.rcItem.left) * 96 / self.skin.dpi;
        let h = (d.rcItem.bottom - d.rcItem.top) * 96 / self.skin.dpi;
        let b = area(0, 0, w, h);
        let selected = d.itemState & ODS_SELECTED != 0;
        let disabled = d.itemState & ODS_DISABLED != 0;
        buffer(d.hDC, d.rcItem, &self.skin, |c| {
            c.fill(area(0, 0, w + 3, h + 3), p.card);
            if d.CtlID == APPS {
                if let Some(row) = v.apps.get(d.itemID as usize) {
                    let is_sel = v.selected == Some(d.itemID as usize);
                    if is_sel {
                        c.rect(b.inset(3, 2), 8, p.soft, p.soft);
                        c.rect(area(4, 12, 3, h - 24), 2, p.blue, p.blue)
                    }
                    c.tile(&row.title, row.icon.as_deref(), 14, (h - 34) / 2, 34);
                    let text_x = 59;
                    c.text(
                        &row.title,
                        area(
                            text_x,
                            if row.sub.is_empty() { 0 } else { 7 },
                            w - text_x - 14,
                            if row.sub.is_empty() { h } else { 22 },
                        ),
                        2,
                        if is_sel { p.blue } else { p.ink },
                        DT_LEFT,
                    );
                    if !row.sub.is_empty() {
                        c.text(
                            &row.sub,
                            area(text_x, 29, w - text_x - 14, 19),
                            0,
                            p.sub,
                            DT_LEFT,
                        )
                    }
                }
            } else if d.CtlID == ITEMS {
                if let Some(row) = v.items.get(d.itemID as usize) {
                    let y = v.header_height(d.itemID as usize);
                    let tier = row.group.map_or(Tier::Confirmed, |group| group.tier);
                    let (accent, fill) = p.group(tier);
                    if let Some(group) = row.group {
                        if y > 0 {
                            c.group_header(group, v.lang, w, y);
                        }
                        c.fill(area(2, y, 3, h - y - 1), accent);
                    }
                    if row.checked {
                        let left = if row.group.is_some() { 7 } else { 2 };
                        c.rect(area(left, y + 2, w - left - 2, h - y - 4), 7, fill, fill)
                    }
                    if !v.backups && !row.view_only {
                        c.tick(12, y + (h - y - 17) / 2, row.checked, false, true)
                    }
                    let x = if v.backups || row.view_only { 12 } else { 42 };
                    let pad = if row.size.is_empty() { 12 } else { 98 };
                    let top = area(x, y + 7, w - x - pad, 37);
                    c.path(&row.title, top, p.ink);
                    c.text(&row.size, area(w - 97, y + 10, 85, 23), 2, p.ink, DT_RIGHT);
                    c.text(
                        &row.sub,
                        area(x, h - 29, w - x - if row.open { 94 } else { 10 }, 20),
                        0,
                        if tier != Tier::Confirmed {
                            accent
                        } else if row.warn {
                            p.warn
                        } else {
                            p.sub
                        },
                        DT_LEFT,
                    );
                    if row.open {
                        c.text(
                            v.lang.tr("Mở ↗", "Open ↗"),
                            area(w - 95, h - 31, 83, 24),
                            2,
                            p.blue,
                            DT_RIGHT,
                        )
                    }
                    c.fill(area(8, h - 1, w - 16, 1), p.border);
                }
            } else if let Some(cmd) = v.button(d.CtlID) {
                let mut ink = p.ink;
                let mut font = 2;
                let mut box_text = b;
                match cmd.kind {
                    Kind::Nav(active) => {
                        if active {
                            ink = p.blue;
                            c.fill(area(6, h - 3, w - 12, 3), p.blue)
                        }
                    }
                    Kind::Choice(active) => {
                        c.fill(area(0, 0, w + 2, h + 2), p.light);
                        if active {
                            ink = p.blue;
                            c.rect(b, 7, p.card, p.border)
                        } else {
                            ink = p.sub;
                            font = 1
                        }
                    }
                    Kind::Check(on, mixed) => {
                        c.tick(2, (h - 17) / 2, on, mixed, !disabled);
                        box_text = area(27, 0, w - 27, h);
                        font = 1;
                    }
                    Kind::Link => {
                        ink = p.blue;
                        if cmd.id == SCAN_ISSUES {
                            font = 1;
                        }
                    }
                    Kind::Accent | Kind::Delete => {
                        let fill = if disabled {
                            p.light
                        } else if cmd.kind == Kind::Delete {
                            rgb(if selected { 0x9f222c } else { 0xc3323e })
                        } else {
                            rgb(if selected { 0x0c4bad } else { 0x1765cc })
                        };
                        c.rect(b, 8, fill, fill);
                        ink = if disabled { p.muted } else { rgb(0xffffff) };
                    }
                    Kind::Weak => {
                        if d.CtlID == CLOSE || d.CtlID == DETAILS || d.CtlID == OPEN && !v.backups {
                            c.fill(
                                area(0, 0, w + 2, h + 2),
                                if v.warn { p.warning } else { p.soft },
                            )
                        }
                        c.rect(b, 7, if selected { p.light } else { p.card }, p.border);
                        if d.CtlID == FORGET {
                            ink = p.red
                        } else if d.CtlID == CLOSE || d.CtlID == DETAILS {
                            ink = p.blue
                        }
                        font = 1;
                    }
                }
                if selected {
                    box_text.y += 1
                }
                if disabled {
                    ink = p.muted
                }
                c.text(
                    &cmd.text,
                    box_text,
                    font,
                    ink,
                    if matches!(cmd.kind, Kind::Check(..)) || cmd.id == SCAN_ISSUES {
                        DT_LEFT
                    } else {
                        DT_CENTER
                    },
                );
            }
            if d.itemState & ODS_FOCUS != 0 {
                // SAFETY: focus is drawn inside this item's paint buffer.
                unsafe {
                    DrawFocusRect(c.dc, &b.inset(4, 4).pixels(c.skin.dpi));
                }
            }
        })
    }
}
