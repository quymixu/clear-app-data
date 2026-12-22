use crate::{paint::*, platform};
use clear_app_data::catalog::wide;
use std::{
    cell::RefCell,
    collections::VecDeque,
    io,
    mem::size_of,
    path::PathBuf,
    ptr::{null, null_mut},
    rc::Rc,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, Shell::DragAcceptFiles,
        WindowsAndMessaging::*,
    },
};

pub const WAKE: u32 = WM_APP + 11;
const TIMER: usize = 1;
#[derive(Debug)]
pub enum Event {
    Action(u32),
    Select(usize),
    Query(String),
    Find,
    Submit,
    CancelScan,
    Toggle(usize),
    Open(usize),
    Resize,
    ThemeChanged,
    Activated,
    Refresh,
    Tick,
    Drop(PathBuf),
    Quit,
}
thread_local! {static EVENTS:RefCell<VecDeque<Event>>=const{RefCell::new(VecDeque::new())};}
pub fn next_event() -> Option<Event> {
    EVENTS.with(|events| events.borrow_mut().pop_front())
}
fn send(hwnd: HWND, ev: Event) {
    let wake = EVENTS.with(|queue| {
        let mut events = queue.borrow_mut();
        if matches!(
            (&ev, events.back()),
            (Event::Resize, Some(Event::Resize)) | (Event::Tick, Some(Event::Tick))
        ) {
            return false;
        }
        let first = events.is_empty();
        events.push_back(ev);
        first
    });
    // SAFETY: values stay in the thread-local queue. Only a notification crosses the message loop.
    if wake {
        unsafe {
            PostMessageW(hwnd, WAKE, 0, 0);
        }
    }
}
fn text(h: HWND) -> String {
    // SAFETY: h is a local control. All writes are bounded by buf.len().
    unsafe {
        let mut buf = vec![0u16; GetWindowTextLengthW(h) as usize + 1];
        let n = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: this is a registered window procedure. Pointer arguments are borrowed only
    // for the corresponding message. Long-running work is queued outside this callback.
    unsafe {
        match msg {
            WM_ERASEBKGND => return 1,
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                if let Some(f) = frame() {
                    let mut r = RECT::default();
                    GetClientRect(hwnd, &mut r);
                    f.paint(dc, r);
                }
                EndPaint(hwnd, &ps);
                return 0;
            }
            WM_DRAWITEM if l != 0 => {
                if let Some(f) = frame() {
                    f.draw(&*(l as *const DRAWITEMSTRUCT));
                }
                return 1;
            }
            WM_MEASUREITEM if l != 0 => {
                let d = &mut *(l as *mut MEASUREITEMSTRUCT);
                d.itemHeight = (if d.CtlID == APPS { 56 } else { 76 }) * GetDpiForWindow(hwnd) / 96;
                return 1;
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORSTATIC => {
                if let Some(f) = frame() {
                    return f.skin.input_color(w as HDC);
                }
            }
            WM_GETMINMAXINFO if l != 0 => {
                let dpi = GetDpiForWindow(hwnd).max(96) as i32;
                let info = &mut *(l as *mut MINMAXINFO);
                info.ptMinTrackSize = POINT {
                    x: 890 * dpi / 96,
                    y: 628 * dpi / 96,
                };
                return 0;
            }
            WM_DPICHANGED if l != 0 => {
                let r = *(l as *const RECT);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
                send(hwnd, Event::Resize);
                return 0;
            }
            WM_SIZE if w != SIZE_MINIMIZED as usize => {
                send(hwnd, Event::Resize);
                return 0;
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED => send(hwnd, Event::ThemeChanged),
            WM_ACTIVATE if w & 0xffff != 0 => send(hwnd, Event::Activated),
            WM_TIMER if w == TIMER => {
                send(hwnd, Event::Tick);
                return 0;
            }
            WM_COMMAND => {
                let id = (w & 65535) as u32;
                let code = (w >> 16) as u32;
                if id == SEARCH && code == EN_CHANGE && l != 0 {
                    send(hwnd, Event::Query(text(l as HWND)))
                }
                if id == APPS && code == LBN_SELCHANGE && l != 0 {
                    let n = SendMessageW(l as HWND, LB_GETCURSEL, 0, 0);
                    if n >= 0 {
                        send(hwnd, Event::Select(n as usize))
                    }
                }
                if BUTTONS.contains(&id)
                    && code == BN_CLICKED
                    && l != 0
                    && IsWindowEnabled(l as HWND) != 0
                    && IsWindowVisible(l as HWND) != 0
                {
                    send(hwnd, Event::Action(id))
                }
                return 0;
            }
            WM_DROPFILES => {
                if let Some(path) = platform::take_drop(w as _) {
                    send(hwnd, Event::Drop(path))
                }
                return 0;
            }
            WM_CLOSE => {
                send(hwnd, Event::Quit);
                return 0;
            }
            WM_DESTROY => {
                KillTimer(hwnd, TIMER);
                PostQuitMessage(0);
                return 0;
            }
            _ => (),
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
}
fn control(parent: HWND, module: HINSTANCE, id: u32, class: &str, style: u32) -> io::Result<HWND> {
    // SAFETY: class and caption are valid until CreateWindowExW returns; the parent owns its children.
    let child = unsafe {
        CreateWindowExW(
            0,
            wide(class).as_ptr(),
            null(),
            WS_CHILD | WS_TABSTOP | style,
            0,
            0,
            1,
            1,
            parent,
            id as usize as HMENU,
            module,
            null(),
        )
    };
    if child.is_null() {
        Err(io::Error::last_os_error())
    } else {
        Ok(child)
    }
}
fn position(h: HWND, b: Box2, dpi: i32) {
    let r = b.pixels(dpi);
    // SAFETY: h is a live child in this window, with dimensions in physical pixels.
    unsafe {
        SetWindowPos(
            h,
            null_mut(),
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}
fn show(h: HWND, visible: bool) {
    // SAFETY: no window activation when making a control visible.
    unsafe {
        if (IsWindowVisible(h) != 0) != visible {
            ShowWindow(h, if visible { SW_SHOWNA } else { SW_HIDE });
        }
    }
}
fn set_text(h: HWND, label: &str) {
    // SAFETY: Windows copies the label synchronously.
    if text(h) != label {
        unsafe {
            SetWindowTextW(h, wide(label).as_ptr());
        }
    }
}
pub struct Window {
    pub hwnd: HWND,
    handles: [HWND; 35],
    icon: HICON,
}
impl Window {
    pub fn new() -> io::Result<Self> {
        // SAFETY: this method runs on the STA that owns the class, window and all child controls.
        unsafe {
            let module = GetModuleHandleW(null());
            let class = wide("ClearAppData.Native");
            let icon = LoadImageW(module, 101usize as _, IMAGE_ICON, 96, 96, LR_SHARED);
            let count = INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_STANDARD_CLASSES | ICC_WIN95_CLASSES,
            };
            InitCommonControlsEx(&count);
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(proc),
                hInstance: module,
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                hIcon: icon,
                hIconSm: LoadIconW(module, 101usize as _),
                lpszClassName: class.as_ptr(),
                ..Default::default()
            };
            if RegisterClassExW(&wc) == 0 {
                return Err(io::Error::last_os_error());
            }
            let dpi = GetDpiForSystem() as i32;
            let mut work = RECT::default();
            if SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0) == 0 {
                work.right = GetSystemMetrics(SM_CXSCREEN);
                work.bottom = GetSystemMetrics(SM_CYSCREEN);
            }
            let width = (1110 * dpi / 96).min(work.right - work.left);
            let height = (760 * dpi / 96).min(work.bottom - work.top);
            let hwnd = CreateWindowExW(
                WS_EX_ACCEPTFILES,
                class.as_ptr(),
                wide("Clear App Data").as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                work.left + (work.right - work.left - width) / 2,
                work.top + (work.bottom - work.top - height) / 2,
                width,
                height,
                null_mut(),
                null_mut(),
                module,
                null(),
            );
            if hwnd.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut handles = [null_mut(); 35];
            for id in [
                HOME,
                HISTORY,
                LANGUAGE,
                THEME,
                SEARCH,
                APPS,
                SEARCH_BY_NAME,
                RESET,
                CACHE,
                DEEP,
                CLOSE,
                DETAILS,
                ALL,
                ITEMS,
                BACKUP,
                BASEDIR,
                SCAN_ISSUES,
                OPEN,
                FORGET,
                PRIMARY,
            ] {
                handles[id as usize] = match id {
                    SEARCH => control(hwnd, module, id, "EDIT", ES_AUTOHSCROLL as u32)?,
                    APPS | ITEMS => control(
                        hwnd,
                        module,
                        id,
                        "LISTBOX",
                        (if id == ITEMS {
                            LBS_OWNERDRAWVARIABLE
                        } else {
                            LBS_OWNERDRAWFIXED
                        } | LBS_NOINTEGRALHEIGHT
                            | LBS_HASSTRINGS
                            | LBS_NOTIFY) as u32
                            | WS_VSCROLL,
                    )?,
                    _ => control(hwnd, module, id, "BUTTON", BS_OWNERDRAW as u32)?,
                };
            }
            SendMessageW(handles[SEARCH as usize], EM_SETLIMITTEXT, 512, 0);
            DragAcceptFiles(hwnd, 1);
            SetTimer(hwnd, TIMER, 1800, None);
            Ok(Self {
                hwnd,
                handles,
                icon,
            })
        }
    }
    pub fn size(&self) -> (i32, i32, i32) {
        // SAFETY: GetClientRect writes into a live RECT, DPI is queried on the owning thread.
        unsafe {
            let mut r = RECT::default();
            GetClientRect(self.hwnd, &mut r);
            let dpi = GetDpiForWindow(self.hwnd).max(96) as i32;
            (
                (r.right * 96 + dpi / 2) / dpi,
                (r.bottom * 96 + dpi / 2) / dpi,
                dpi,
            )
        }
    }
    pub fn start(&self) {
        // SAFETY: first render was prepared before showing this window.
        unsafe {
            ShowWindow(self.hwnd, SW_SHOWNORMAL);
            UpdateWindow(self.hwnd);
            SetFocus(self.h(SEARCH));
        }
    }
    pub fn h(&self, id: u32) -> HWND {
        self.handles[id as usize]
    }
    pub fn query(&self, q: &str) {
        set_text(self.h(SEARCH), q)
    }
    pub fn focus_search(&self) {
        // SAFETY: edit control is owned by our live window.
        unsafe {
            SetFocus(self.h(SEARCH));
            SendMessageW(self.h(SEARCH), EM_SETSEL, 0, -1);
        }
    }
    pub fn close(&self) {
        // SAFETY: invoked by our event loop only after any active write finishes.
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
    pub fn visible(&self) -> bool {
        // SAFETY: querying the state of this window.
        unsafe { IsIconic(self.hwnd) == 0 }
    }
    pub fn popup(&self, title: &str, detail: &str, confirm: bool) -> bool {
        let flags = if confirm {
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2
        } else {
            MB_OK | MB_ICONINFORMATION
        };
        // SAFETY: buffers remain live through the modal call. Model mutations are queued.
        unsafe {
            MessageBoxW(
                self.hwnd,
                wide(detail).as_ptr(),
                wide(title).as_ptr(),
                flags,
            ) == IDYES
        }
    }
    pub fn render(&self, v: View, dark: bool, busy: bool) {
        let (_, _, dpi) = self.size();
        let prior = frame();
        let skin = prior
            .as_ref()
            .filter(|f| f.skin.dpi == dpi && f.skin.dark == dark)
            .map(|f| f.skin.clone())
            .unwrap_or_else(|| Rc::new(Skin::new(dpi, dark, self.icon)));
        let changed = prior.as_ref().is_none_or(|f| !Rc::ptr_eq(&f.skin, &skin));
        let f = Rc::new(Frame {
            skin: skin.clone(),
            v,
        });
        install(Some(f.clone()));
        let view = &f.v;
        let old = prior.as_ref().map(|f| &f.v);
        let lang = view.lang;
        // SAFETY: handles and GDI objects belong to this thread. Native calls only borrow the
        // published immutable frame; their callbacks never access mutable application state.
        unsafe {
            if changed {
                let mode = dark as i32;
                DwmSetWindowAttribute(
                    self.hwnd,
                    DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                    (&mode as *const i32).cast(),
                    size_of::<i32>() as u32,
                );
                let theme = wide(if dark {
                    "DarkMode_Explorer"
                } else {
                    "Explorer"
                });
                for id in [SEARCH, APPS, ITEMS] {
                    SetWindowTheme(self.h(id), theme.as_ptr(), null());
                    SendMessageW(self.h(id), WM_SETFONT, skin.font() as usize, 1);
                }
            }
            let input = self.h(SEARCH);
            position(input, view.search, dpi);
            let hint = wide(lang.tr("Tìm ứng dụng…", "Search apps…"));
            SendMessageW(input, EM_SETCUEBANNER, 1, hint.as_ptr() as isize);
            show(input, !view.backups);
            for id in [APPS, ITEMS, SEARCH] {
                EnableWindow(self.h(id), (!busy) as i32);
            }
            for &id in BUTTONS {
                let h = self.h(id);
                if let Some(cmd) = view.button(id) {
                    set_text(h, &cmd.text);
                    position(h, cmd.rect, dpi);
                    EnableWindow(h, cmd.enabled as i32);
                    show(h, true);
                    InvalidateRect(h, null(), 0);
                } else {
                    show(h, false)
                }
            }
            for (id, rows, rect) in [
                (APPS, &view.apps, view.app_list),
                (ITEMS, &view.items, view.results),
            ] {
                let h = self.h(id);
                let before = old.map(|v| if id == APPS { &v.apps } else { &v.items });
                let reload = before.is_none_or(|prev| {
                    prev.len() != rows.len()
                        || prev
                            .iter()
                            .zip(rows)
                            .any(|(a, b)| a.title != b.title || a.group != b.group)
                }) || old.is_none_or(|v| v.backups != view.backups);
                let scroll = SendMessageW(h, LB_GETTOPINDEX, 0, 0).max(0);
                if reload || changed {
                    SendMessageW(h, WM_SETREDRAW, 0, 0);
                    if reload {
                        SendMessageW(h, LB_RESETCONTENT, 0, 0);
                        for r in rows {
                            SendMessageW(h, LB_ADDSTRING, 0, wide(&r.title).as_ptr() as isize);
                        }
                    }
                    if id == APPS {
                        SendMessageW(h, LB_SETITEMHEIGHT, 0, skin.px(56) as isize);
                    } else {
                        for n in 0..rows.len() {
                            let height = 76 + view.header_height(n);
                            SendMessageW(h, LB_SETITEMHEIGHT, n, skin.px(height) as isize);
                        }
                    }
                    SendMessageW(h, WM_SETREDRAW, 1, 0);
                }
                if id == APPS && (reload || old.is_none_or(|v| v.selected != view.selected)) {
                    SendMessageW(h, LB_SETCURSEL, view.selected.unwrap_or(usize::MAX), 0);
                }
                if reload
                    && old.is_some_and(|v| v.backups == view.backups && v.title == view.title)
                    && scroll > 0
                {
                    SendMessageW(h, LB_SETTOPINDEX, scroll as usize, 0);
                }
                position(h, rect, dpi);
                show(h, !rows.is_empty());
                InvalidateRect(h, null(), 0);
            }
            InvalidateRect(self.hwnd, null(), 0);
        }
    }
    pub fn dispatch(&self, msg: &MSG) {
        // SAFETY: message is on this STA and identifies the control receiving keyboard/mouse input.
        unsafe {
            if msg.message == WM_KEYDOWN {
                let key = msg.wParam as u16;
                if key == VK_ESCAPE {
                    send(self.hwnd, Event::CancelScan);
                    return;
                }
                if key == VK_F5 {
                    send(self.hwnd, Event::Refresh);
                    return;
                }
                if key == VK_F && GetKeyState(VK_CONTROL as i32) < 0 {
                    send(self.hwnd, Event::Find);
                    return;
                }
                if key == VK_TAB {
                    let next = GetNextDlgTabItem(
                        self.hwnd,
                        GetFocus(),
                        (GetKeyState(VK_SHIFT as i32) < 0) as i32,
                    );
                    if !next.is_null() {
                        SetFocus(next);
                    }
                    return;
                }
                if msg.hwnd == self.h(SEARCH) && key == VK_RETURN {
                    send(self.hwnd, Event::Submit);
                    return;
                }
                if msg.hwnd == self.h(SEARCH) && key == VK_DOWN {
                    SetFocus(self.h(APPS));
                    return;
                }
                if msg.hwnd == self.h(ITEMS) && matches!(key, VK_SPACE | VK_RETURN) {
                    let selected = SendMessageW(msg.hwnd, LB_GETCURSEL, 0, 0);
                    if selected >= 0
                        && let Some(f) = frame()
                        && let Some(row) = f.v.items.get(selected as usize)
                    {
                        send(
                            self.hwnd,
                            if key == VK_SPACE {
                                Event::Toggle(row.source)
                            } else {
                                Event::Open(row.source)
                            },
                        );
                    }
                    return;
                }
                if key == VK_RETURN && BUTTONS.iter().any(|id| self.h(*id) == msg.hwnd) {
                    SendMessageW(msg.hwnd, BM_CLICK, 0, 0);
                    return;
                }
            }
            if msg.hwnd == self.h(ITEMS) && matches!(msg.message, WM_LBUTTONUP | WM_RBUTTONUP) {
                let index = SendMessageW(msg.hwnd, LB_ITEMFROMPOINT, 0, msg.lParam) as usize;
                if index >> 16 == 0 {
                    let id = index & 65535;
                    let mut rect = RECT::default();
                    if SendMessageW(
                        msg.hwnd,
                        LB_GETITEMRECT,
                        id,
                        (&mut rect as *mut RECT) as isize,
                    ) >= 0
                    {
                        let x = msg.lParam as i16 as i32;
                        let y = (msg.lParam >> 16) as i16 as i32;
                        if let Some(f) = frame()
                            && let Some(row) = f.v.items.get(id)
                            && y >= rect.top + f.skin.px(f.v.header_height(id))
                            && y < rect.bottom
                        {
                            let open = msg.message == WM_RBUTTONUP
                                || (row.open && x >= rect.right - f.skin.px(95));
                            send(
                                self.hwnd,
                                if open {
                                    Event::Open(row.source)
                                } else {
                                    Event::Toggle(row.source)
                                },
                            )
                        }
                    }
                }
            }
            TranslateMessage(msg);
            DispatchMessageW(msg);
        }
    }
}
