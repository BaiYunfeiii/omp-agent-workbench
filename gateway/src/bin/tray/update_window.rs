//! Non-modal, tray-owned update window. The controls live on the Shell thread.
//! Native buttons keep keyboard navigation and expose their labels to Windows.
use super::{Window, wide, *};
use std::cell::Cell;
use std::time::Instant;
use windows_sys::Win32::{
    Foundation::RECT,
    Graphics::Gdi::*,
    UI::{
        Controls::{
            DRAWITEMSTRUCT, ICC_PROGRESS_CLASS, INITCOMMONCONTROLSEX, InitCommonControlsEx,
            ODS_DISABLED, ODS_FOCUS, ODS_SELECTED, PBM_SETPOS,
        },
        Input::KeyboardAndMouse::*,
    },
};

const TITLE: i32 = 201;
const BODY: i32 = 202;
const TRACK: i32 = 203;
const DETAIL: i32 = 204;
const MARK: i32 = 205;
const SS_NOPREFIX: u32 = 128;
const GREEN: u32 = 0x697908;
const INK: u32 = 0x3b2f12;
const MUTED: u32 = 0x786b52;
const WHITE: u32 = 0xffffff;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(i32)]
pub enum Button {
    Later = 310,
    Release,
    Details,
    Auto,
    Check,
    Download,
    Install,
    Occupied,
    Board,
    Start,
}
const PRIMARY: [Button; 6] = [
    Button::Check,
    Button::Download,
    Button::Install,
    Button::Occupied,
    Button::Board,
    Button::Start,
];
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Page {
    pub title: String,
    pub text: String,
    pub mark: &'static str,
    pub primary: Option<(Button, &'static str)>,
    pub more: Option<String>,
    pub detail_label: &'static str,
    pub progress: Option<u8>,
    pub later: &'static str,
    pub auto: Option<bool>,
    pub release: bool,
    pub locked: bool,
}
thread_local! {
    // The window procedure only queues an intent; nested native message loops
    // never call the updater or the supervisor.
    static PRESS: Cell<Option<(HWND, Button)>> = const {Cell::new(None)};
}
fn post_press(hwnd: HWND, button: Button) {
    PRESS.set(Some((hwnd, button)));
    unsafe {
        PostMessageW(hwnd, WM_NULL, 0, 0);
    }
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_CLOSE => {
                post_press(hwnd, Button::Later);
                0
            }
            WM_COMMAND => {
                let id = (w & 0xffff) as i32;
                let control = l as HWND;
                if !control.is_null()
                    && w >> 16 == BN_CLICKED as usize
                    && InSendMessage() == 0
                    && GetDlgItem(hwnd, id) == control
                    && IsWindowVisible(control) != 0
                    && IsWindowEnabled(control) != 0
                    && let Some(button) = PRIMARY
                        .into_iter()
                        .chain([
                            Button::Later,
                            Button::Auto,
                            Button::Release,
                            Button::Details,
                        ])
                        .find(|b| *b as i32 == id)
                {
                    post_press(hwnd, button);
                }
                0
            }
            WM_CTLCOLORSTATIC => {
                let dc = w as HDC;
                let id = GetDlgCtrlID(l as HWND);
                SetTextColor(
                    dc,
                    match id {
                        TITLE => INK,
                        MARK => GREEN,
                        _ => MUTED,
                    },
                );
                SetBkColor(dc, WHITE);
                GetStockObject(WHITE_BRUSH) as LRESULT
            }
            WM_DRAWITEM if l != 0 => {
                // Windows supplies DRAWITEMSTRUCT synchronously for each owner-drawn button.
                let item = &*(l as *const DRAWITEMSTRUCT);
                let dc = item.hDC;
                let primary = PRIMARY.iter().any(|b| *b as u32 == item.CtlID);
                let link = matches!(item.CtlID,id if id==Button::Details as u32 || id==Button::Release as u32 || id==Button::Auto as u32);
                let down = item.itemState & ODS_SELECTED != 0;
                let disabled = item.itemState & ODS_DISABLED != 0;
                let (bg, fg, stroke) = if disabled {
                    (WHITE, 0x94867d, WHITE)
                } else if primary {
                    (if down { 0x505e06 } else { GREEN }, WHITE, GREEN)
                } else {
                    (
                        if down { 0xeff6eb } else { WHITE },
                        if link { GREEN } else { INK },
                        if link { WHITE } else { 0xe2dace },
                    )
                };
                let mut r = item.rcItem;
                let saved = SaveDC(dc);
                FillRect(dc, &r, GetStockObject(WHITE_BRUSH));
                SelectObject(dc, GetStockObject(DC_BRUSH));
                SelectObject(dc, GetStockObject(DC_PEN));
                SetDCBrushColor(dc, bg);
                SetDCPenColor(dc, stroke);
                RoundRect(dc, r.left, r.top, r.right, r.bottom, 12, 12);
                SetTextColor(dc, fg);
                SetBkMode(dc, TRANSPARENT as i32);
                SelectObject(dc, SendMessageW(item.hwndItem, WM_GETFONT, 0, 0) as _);
                let mut buf = [0; 96];
                let n = GetWindowTextW(item.hwndItem, buf.as_mut_ptr(), 96);
                DrawTextW(
                    dc,
                    buf.as_ptr(),
                    n,
                    &mut r,
                    DT_NOPREFIX
                        | DT_SINGLELINE
                        | DT_VCENTER
                        | if link { DT_LEFT } else { DT_CENTER },
                );
                if item.itemState & ODS_FOCUS != 0 {
                    InflateRect(&mut r, -3, -3);
                    DrawFocusRect(dc, &r);
                }
                RestoreDC(dc, saved);
                1
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

struct Font(HFONT);
impl Drop for Font {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.0);
        }
    }
}

pub struct Panel {
    window: Window,
    normal: Font,
    heading: Font,
    dpi: i32,
    page: Option<Page>,
    expanded: bool,
    last_action: Option<Instant>,
}
impl Panel {
    pub fn new(icon: HICON) -> io::Result<Self> {
        unsafe {
            let instance = GetModuleHandleW(null());
            let class = wide("OMPWorkbench.Update");
            let init = INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_PROGRESS_CLASS,
            };
            InitCommonControlsEx(&init);
            if RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: instance,
                hIcon: icon,
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                hbrBackground: GetStockObject(WHITE_BRUSH),
                lpszClassName: class.as_ptr(),
                ..Default::default()
            }) == 0
                && GetLastError() != 1410
            {
                return Err(io::Error::last_os_error());
            }
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                wide("工作台更新").as_ptr(),
                WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            if hwnd.is_null() {
                return Err(io::Error::last_os_error());
            }
            let window = Window(hwnd);
            let dc = GetDC(hwnd);
            let dpi = GetDeviceCaps(dc, LOGPIXELSY as i32).max(96);
            ReleaseDC(hwnd, dc);
            let font = |size: i32, weight| -> io::Result<Font> {
                let h = CreateFontW(
                    -size * dpi / 96,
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
                    wide("Microsoft YaHei UI").as_ptr(),
                );
                if h.is_null() {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(Font(h))
                }
            };
            let panel = Self {
                window,
                normal: font(14, 400)?,
                heading: font(20, 600)?,
                dpi,
                page: None,
                expanded: false,
                last_action: None,
            };
            let child = |id: i32,
                         class: &str,
                         style: u32,
                         x: i32,
                         y: i32,
                         width: i32,
                         height: i32|
             -> io::Result<()> {
                let px = |n| n * dpi / 96;
                let h = CreateWindowExW(
                    0,
                    wide(class).as_ptr(),
                    null(),
                    WS_CHILD | style,
                    px(x),
                    px(y),
                    px(width),
                    px(height),
                    hwnd,
                    id as usize as _,
                    instance,
                    null(),
                );
                if h.is_null() {
                    return Err(io::Error::last_os_error());
                }
                let f = if id == TITLE || id == MARK {
                    panel.heading.0
                } else {
                    panel.normal.0
                };
                SendMessageW(h, WM_SETFONT, f as usize, 0);
                Ok(())
            };
            child(MARK, "STATIC", SS_NOPREFIX, 22, 21, 29, 35)?;
            child(TITLE, "STATIC", SS_NOPREFIX, 53, 21, 424, 36)?;
            child(BODY, "STATIC", SS_NOPREFIX, 25, 62, 434, 68)?;
            child(TRACK, "msctls_progress32", 0, 25, 116, 432, 8)?;
            child(
                DETAIL,
                "EDIT",
                (ES_READONLY | ES_MULTILINE | ES_AUTOVSCROLL) as u32 | WS_VSCROLL | WS_TABSTOP,
                25,
                232,
                435,
                104,
            )?;
            let button = |id: Button, x, y, b| {
                child(
                    id as i32,
                    "BUTTON",
                    WS_TABSTOP | BS_OWNERDRAW as u32,
                    x,
                    y,
                    b,
                    36,
                )
            };
            button(Button::Later, 238, 174, 89)?;
            button(Button::Release, 25, 128, 139)?;
            button(Button::Details, 171, 128, 190)?;
            button(Button::Auto, 25, 174, 188)?;
            for id in PRIMARY {
                button(id, 337, 174, 122)?;
            }
            panel.resize(false, true);
            Ok(panel)
        }
    }
    fn resize(&self, expanded: bool, center: bool) {
        unsafe {
            let hwnd = self.window.0;
            let mut rect = RECT {
                right: 484 * self.dpi / 96,
                bottom: if expanded { 355 } else { 231 } * self.dpi / 96,
                ..Default::default()
            };
            AdjustWindowRect(&mut rect, GetWindowLongW(hwnd, GWL_STYLE) as u32, 0);
            let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
            let mut origin = RECT::default();
            GetWindowRect(hwnd, &mut origin);
            let mut point = POINT {
                x: origin.left,
                y: origin.top,
            };
            if center {
                GetCursorPos(&mut point);
            }
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            GetMonitorInfoW(MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST), &mut info);
            let bounds = info.rcWork;
            let x = if center {
                (bounds.right + bounds.left - width) / 2
            } else {
                origin.left
            };
            let y = if center {
                (bounds.bottom + bounds.top - height) / 2
            } else {
                origin.top
            };
            SetWindowPos(
                hwnd,
                null_mut(),
                x.min(bounds.right - width).max(bounds.left),
                y.min(bounds.bottom - height).max(bounds.top),
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
    pub fn visible(&self) -> bool {
        unsafe { IsWindowVisible(self.window.0) != 0 }
    }
    fn control(&self, id: i32) -> HWND {
        unsafe { GetDlgItem(self.window.0, id) }
    }
    fn show_text(&self, id: i32, text: Option<&str>) {
        unsafe {
            let control = self.control(id);
            if let Some(text) = text {
                SetWindowTextW(control, wide(text).as_ptr());
                ShowWindow(control, SW_SHOWNA);
                InvalidateRect(control, null(), 1);
            } else {
                ShowWindow(control, SW_HIDE);
            }
        }
    }
    pub fn render(&mut self, page: Page) {
        if self.page.as_ref() == Some(&page) {
            return;
        }
        let old = self.page.take();
        let changed = old
            .as_ref()
            .is_none_or(|old| old.primary != page.primary || old.more != page.more);
        if changed
            && PRESS
                .get()
                .is_some_and(|(h, b)| h == self.window.0 && PRIMARY.contains(&b))
        {
            PRESS.set(None);
        }
        if changed && self.expanded && page.more.is_none() {
            self.expanded = false;
            self.resize(false, false);
        }
        self.show_text(TITLE, Some(&page.title));
        self.show_text(BODY, Some(&page.text));
        self.show_text(MARK, Some(page.mark));
        self.show_text(
            Button::Release as i32,
            page.release.then_some("查看发布页 ↗"),
        );
        self.show_text(
            Button::Auto as i32,
            page.auto.map(|auto| {
                if auto {
                    "☑ 每天自动检查"
                } else {
                    "☐ 每天自动检查"
                }
            }),
        );
        self.show_text(Button::Later as i32, (!page.locked).then_some(page.later));
        for b in PRIMARY {
            self.show_text(
                b as i32,
                page.primary
                    .filter(|(key, _)| *key == b)
                    .map(|(_, label)| label),
            );
        }
        self.show_text(
            Button::Details as i32,
            page.more.as_ref().map(|_| {
                if self.expanded {
                    "收起详情"
                } else if !page.detail_label.is_empty() {
                    page.detail_label
                } else {
                    "查看详情"
                }
            }),
        );
        self.show_text(
            DETAIL,
            if self.expanded {
                page.more.as_deref()
            } else {
                None
            },
        );
        unsafe {
            let bar = self.control(TRACK);
            if let Some(n) = page.progress {
                SendMessageW(bar, PBM_SETPOS, n.into(), 0);
                ShowWindow(bar, SW_SHOWNA);
            } else {
                ShowWindow(bar, SW_HIDE);
            }
            if changed && !page.locked && self.visible() && GetActiveWindow() == self.window.0 {
                SetFocus(self.control(Button::Later as i32));
            }
        }
        self.page = Some(page)
    }
    pub fn activate(&self) {
        unsafe {
            let h = self.window.0;
            let reopen = !self.visible() || IsIconic(h) != 0;
            ShowWindow(
                h,
                if IsIconic(h) != 0 {
                    SW_RESTORE
                } else {
                    SW_SHOW
                },
            );
            SetForegroundWindow(h);
            if reopen {
                SetFocus(self.control(Button::Later as i32));
            }
        }
    }
    pub fn hide(&self) {
        if self.page.as_ref().is_some_and(|p| p.locked) {
            return;
        }
        unsafe {
            ShowWindow(self.window.0, SW_HIDE);
        }
    }
    pub fn take(&mut self) -> Option<Button> {
        let (h, b) = PRESS.take()?;
        if self.window.0 != h || !self.visible() || self.page.as_ref()?.locked {
            return None;
        }
        if b == Button::Later {
            self.hide();
            return None;
        }
        if unsafe { IsWindowVisible(self.control(b as i32)) } == 0 {
            return None;
        }
        if PRIMARY.contains(&b) {
            // An impatient double click on Download or Start must never also
            // authorize a restart if the button changes beneath the pointer.
            if b == Button::Install
                && self.last_action.is_some_and(|t| {
                    t.elapsed().as_millis() < unsafe { GetDoubleClickTime() } as u128
                })
            {
                return None;
            }
            self.last_action = Some(Instant::now());
        }
        if b == Button::Details {
            self.expanded = !self.expanded;
            self.resize(self.expanded, false);
            let page = self.page.take()?;
            self.render(page);
            return None;
        }
        Some(b)
    }
    pub fn handles(&self, msg: &MSG) -> bool {
        if msg.hwnd != self.window.0 && unsafe { IsChild(self.window.0, msg.hwnd) } == 0 {
            return false;
        }
        // Only synchronous notifications from a child control reach the procedure.
        if msg.message == WM_COMMAND {
            return true;
        }
        if msg.message == WM_KEYDOWN && self.visible() {
            match msg.wParam as u16 {
                VK_ESCAPE => {
                    self.hide();
                    return true;
                }
                VK_TAB => unsafe {
                    let next = GetNextDlgTabItem(
                        self.window.0,
                        GetFocus(),
                        (GetKeyState(VK_SHIFT as i32) < 0) as i32,
                    );
                    if !next.is_null() {
                        SetFocus(next);
                    }
                    return true;
                },
                VK_RETURN => unsafe {
                    let focus = GetFocus();
                    if msg.lParam & (1 << 30) == 0
                        && !focus.is_null()
                        && GetParent(focus) == self.window.0
                        && GetDlgCtrlID(focus) >= Button::Later as i32
                    {
                        SendMessageW(focus, BM_CLICK, 0, 0);
                    }
                    return true;
                },
                _ => {}
            }
        }
        false
    }
}
