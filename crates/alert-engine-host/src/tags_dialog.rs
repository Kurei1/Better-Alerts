use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Weak;

use alert_engine_core::alert_routing::CapturedAlertRule;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint,
    FillRect, GetStockObject, InvalidateRect, RoundRect, SelectObject, SetBkMode, SetTextColor,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, FF_DONTCARE,
    FW_BOLD, FW_NORMAL, FW_SEMIBOLD, HBRUSH, HDC, HFONT, NULL_BRUSH, OUT_TT_PRECIS, PAINTSTRUCT,
    PS_SOLID, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_SELECTED};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CallWindowProcW, CreateIconFromResourceEx, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyWindow, DispatchMessageW, GetClientRect, GetDlgItem, GetForegroundWindow,
    GetMessageW, GetSystemMetrics, GetWindowLongPtrW, GetWindowThreadProcessId, IsIconic,
    KillTimer, LoadCursorW, PostQuitMessage, RegisterClassExW, SendMessageW, SetCursor,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage,
    UnregisterClassW, BS_OWNERDRAW, CS_HREDRAW, CS_VREDRAW, DI_NORMAL, GWLP_USERDATA, GWLP_WNDPROC,
    HICON, HMENU, HWND_NOTOPMOST, HWND_TOPMOST, ICON_BIG, ICON_SMALL, IDC_ARROW, IDC_HAND,
    LR_DEFAULTCOLOR, MSG, SM_CXSCREEN, SM_CYSCREEN, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW,
    SW_RESTORE, SW_SHOW, SW_SHOWNORMAL, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COMMAND,
    WM_CREATE, WM_DESTROY, WM_DRAWITEM, WM_MOUSEMOVE, WM_NCDESTROY, WM_PAINT, WM_SETCURSOR,
    WM_SETFONT, WM_SETICON, WM_TIMER, WNDCLASSEXW, WNDPROC, WS_CAPTION, WS_CHILD,
    WS_EX_CONTROLPARENT, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

use crate::AlertSourceState;

const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
static TAG_ORIG_BTN_PROC: AtomicUsize = AtomicUsize::new(0);

const ICON_PNG_BYTES: &[u8] = include_bytes!("../../../assets/better-alerts-64.png");
const TIMER_REFRESH_ID: usize = 1;
const MAX_TAG_SLOTS: usize = 8;

const IDC_BTN_LISTEN: i32 = 101;
const IDC_BTN_CLOSE: i32 = 102;
const IDC_TAG_BASE: i32 = 300;

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

const COL_BG: COLORREF = rgb(9, 22, 29);
const COL_CARD: COLORREF = rgb(17, 32, 42);
const COL_CARD_BORDER: COLORREF = rgb(31, 52, 66);
const COL_MINT: COLORREF = rgb(128, 245, 210);
const COL_MINT_DARK: COLORREF = rgb(100, 215, 180);
const COL_MINT_TEXT: COLORREF = rgb(9, 22, 29);
const COL_AMBER: COLORREF = rgb(245, 194, 73);
const COL_BTN_BG: COLORREF = rgb(26, 45, 57);
const COL_BTN_PRESSED: COLORREF = rgb(36, 61, 77);
const COL_BTN_BORDER: COLORREF = rgb(45, 76, 94);
const COL_BTN_HOVER: COLORREF = rgb(33, 56, 71);
const COL_BTN_HOVER_BORDER: COLORREF = rgb(92, 168, 178);
const COL_TAG_BG: COLORREF = rgb(14, 38, 46);
const COL_TAG_HOVER_BG: COLORREF = rgb(44, 24, 34);
const COL_TAG_HOVER_BORDER: COLORREF = rgb(224, 96, 114);
const COL_ROSE_X: COLORREF = rgb(245, 118, 134);
const COL_TEXT: COLORREF = rgb(235, 244, 249);
const COL_MUTED: COLORREF = rgb(143, 167, 181);

static TAGS_DIALOG_OPEN: AtomicBool = AtomicBool::new(false);
static TAGS_DIALOG_HWND: AtomicUsize = AtomicUsize::new(0);

struct TagsDialogState {
    source: Weak<AlertSourceState>,
    rules: Vec<CapturedAlertRule>,
    listening: bool,
    special_mode: bool,
    hicon: HICON,
    font_title: HFONT,
    font_bold: HFONT,
    font_body: HFONT,
    font_small: HFONT,
    bg_brush: HBRUSH,
}

impl TagsDialogState {
    fn new(source: Weak<AlertSourceState>, hicon: HICON) -> Self {
        let mut s = Self {
            source,
            rules: Vec::new(),
            listening: false,
            special_mode: false,
            hicon,
            font_title: make_font(19, FW_BOLD.0 as i32),
            font_bold: make_font(14, FW_SEMIBOLD.0 as i32),
            font_body: make_font(13, FW_NORMAL.0 as i32),
            font_small: make_font(12, FW_NORMAL.0 as i32),
            bg_brush: unsafe { CreateSolidBrush(COL_BG) },
        };
        s.refresh_snapshot();
        s
    }

    fn refresh_snapshot(&mut self) -> bool {
        let Some(src) = self.source.upgrade() else {
            return false;
        };
        let (special, listening, rules) = src.snapshot_routing();
        let changed = self.special_mode != special || self.listening != listening || self.rules != rules;
        self.special_mode = special;
        self.listening = listening;
        self.rules = rules;
        changed
    }
}

impl Drop for TagsDialogState {
    fn drop(&mut self) {
        unsafe {
            for f in [self.font_title, self.font_bold, self.font_body, self.font_small] {
                if !f.is_invalid() {
                    let _ = DeleteObject(f);
                }
            }
            if !self.bg_brush.is_invalid() {
                let _ = DeleteObject(self.bg_brush);
            }
            if !self.hicon.is_invalid() {
                let _ = DestroyIcon(self.hicon);
            }
        }
    }
}

fn make_font(height_px: i32, weight: i32) -> HFONT {
    unsafe {
        CreateFontW(
            -height_px,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_TT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            DEFAULT_PITCH.0 as u32 | FF_DONTCARE.0 as u32,
            w!("Segoe UI"),
        )
    }
}

fn bring_window_to_front(hwnd: HWND) {
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
        let fg = GetForegroundWindow();
        let fg_tid = if !fg.is_invalid() {
            GetWindowThreadProcessId(fg, None)
        } else {
            0
        };
        let cur_tid = GetCurrentThreadId();
        let attached = fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(fg_tid, cur_tid, true).as_bool();
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
        let _ = SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        if attached {
            let _ = AttachThreadInput(fg_tid, cur_tid, false);
        }
    }
}

pub fn open_tags_dialog(source: Weak<AlertSourceState>) {
    if TAGS_DIALOG_OPEN
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        let existing = TAGS_DIALOG_HWND.load(Ordering::Acquire);
        if existing != 0 {
            bring_window_to_front(HWND(existing as *mut c_void));
        }
        return;
    }

    let _ = std::thread::Builder::new()
        .name("better-alerts-tags".to_string())
        .spawn(move || {
            run_tags_window(source);
            TAGS_DIALOG_HWND.store(0, Ordering::Release);
            TAGS_DIALOG_OPEN.store(false, Ordering::Release);
        });
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn set_hovered_prop(hwnd: HWND, hovered: bool) {
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::SetPropW(
            hwnd,
            w!("ba_tag_hover"),
            windows::Win32::Foundation::HANDLE(if hovered { 1usize } else { 0usize } as *mut c_void),
        );
    }
}

fn is_hovered_prop(hwnd: HWND) -> bool {
    unsafe {
        !windows::Win32::UI::WindowsAndMessaging::GetPropW(hwnd, w!("ba_tag_hover"))
            .0
            .is_null()
    }
}

unsafe extern "system" fn tag_hover_btn_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            if !is_hovered_prop(hwnd) {
                set_hovered_prop(hwnd, true);
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
                let _ = InvalidateRect(hwnd, None, false);
            }
        }
        WM_MOUSELEAVE_MSG => {
            if is_hovered_prop(hwnd) {
                set_hovered_prop(hwnd, false);
                let _ = InvalidateRect(hwnd, None, false);
            }
        }
        WM_SETCURSOR => {
            if let Ok(hand) = LoadCursorW(None, IDC_HAND) {
                SetCursor(hand);
            }
            return LRESULT(1);
        }
        _ => {}
    }

    let orig = TAG_ORIG_BTN_PROC.load(Ordering::Relaxed);
    if orig != 0 {
        let proc_fn: WNDPROC = Some(std::mem::transmute(orig));
        CallWindowProcW(proc_fn, hwnd, msg, wparam, lparam)
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

fn create_embedded_icon() -> HICON {
    unsafe {
        CreateIconFromResourceEx(
            ICON_PNG_BYTES,
            true,
            0x0003_0000,
            64,
            64,
            LR_DEFAULTCOLOR,
        )
        .unwrap_or_default()
    }
}

fn run_tags_window(source: Weak<AlertSourceState>) {
    let class_name = w!("BetterAlertsTagsDarkWindow");
    unsafe {
        let Ok(hmod) = GetModuleHandleW(None) else {
            return;
        };
        let hinst: HINSTANCE = hmod.into();
        let state = Box::new(TagsDialogState::new(source, create_embedded_icon()));
        let bg_brush = state.bg_brush;
        let state_ptr = Box::into_raw(state);

        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(tags_wnd_proc),
            hInstance: hinst,
            hCursor: cursor,
            hbrBackground: bg_brush,
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let win_w = 500;
        let win_h = 468;
        let sx = GetSystemMetrics(SM_CXSCREEN);
        let sy = GetSystemMetrics(SM_CYSCREEN);
        let x = ((sx - win_w) / 2).max(40);
        let y = ((sy - win_h) / 2).max(40);

        let title_w = to_wide("Special Alert Layer — Captured Tags");
        let hwnd = CreateWindowExW(
            WS_EX_CONTROLPARENT,
            class_name,
            PCWSTR(title_w.as_ptr()),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
            x,
            y,
            win_w,
            win_h,
            None,
            None,
            hinst,
            Some(state_ptr as *const c_void),
        );

        let Ok(hwnd) = hwnd else {
            drop(Box::from_raw(state_ptr));
            let _ = UnregisterClassW(class_name, hinst);
            return;
        };

        TAGS_DIALOG_HWND.store(hwnd.0 as usize, Ordering::Release);
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const i32 as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const c_void,
            std::mem::size_of_val(&corner) as u32,
        );

        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        bring_window_to_front(hwnd);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = UnregisterClassW(class_name, hinst);
    }
}

unsafe fn state_from_hwnd(hwnd: HWND) -> Option<&'static mut TagsDialogState> {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TagsDialogState;
    if ptr.is_null() {
        None
    } else {
        Some(&mut *ptr)
    }
}

unsafe fn create_btn(
    parent: HWND,
    hinst: HINSTANCE,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: i32,
    font: HFONT,
    visible: bool,
) -> HWND {
    let vis_flag = if visible { WS_VISIBLE } else { WINDOW_STYLE(0) };
    let ctrl = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        w!("Button"),
        w!(""),
        WS_CHILD | vis_flag | WINDOW_STYLE(BS_OWNERDRAW as u32) | WS_TABSTOP,
        x,
        y,
        w,
        h,
        parent,
        HMENU(id as isize as *mut c_void),
        hinst,
        None,
    )
    .unwrap_or_default();
    if !ctrl.is_invalid() {
        SendMessageW(ctrl, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
        let prev = SetWindowLongPtrW(ctrl, GWLP_WNDPROC, tag_hover_btn_proc as *const () as isize);
        if prev != 0 {
            let _ = TAG_ORIG_BTN_PROC.compare_exchange(
                0,
                prev as usize,
                Ordering::Relaxed,
                Ordering::Relaxed,
            );
        }
    }
    ctrl
}

unsafe fn sync_tag_buttons(hwnd: HWND, state: &TagsDialogState) {
    let count = state.rules.len().min(MAX_TAG_SLOTS);
    for idx in 0..MAX_TAG_SLOTS {
        if let Ok(btn) = GetDlgItem(hwnd, IDC_TAG_BASE + idx as i32) {
            if idx < count {
                let col = (idx % 2) as i32;
                let row = (idx / 2) as i32;
                let bx = 34 + col * 212;
                let by = 166 + row * 44;
                let _ = SetWindowPos(btn, None, bx, by, 202, 34, windows::Win32::UI::WindowsAndMessaging::SWP_NOZORDER);
                let _ = ShowWindow(btn, SW_SHOW);
                let _ = InvalidateRect(btn, None, false);
            } else {
                let _ = ShowWindow(btn, windows::Win32::UI::WindowsAndMessaging::SW_HIDE);
            }
        }
    }
    if let Ok(listen_btn) = GetDlgItem(hwnd, IDC_BTN_LISTEN) {
        let _ = InvalidateRect(listen_btn, None, false);
    }
    let _ = InvalidateRect(hwnd, None, false);
}

unsafe fn draw_pill_button(
    hdc: HDC,
    rc: RECT,
    pressed: bool,
    hovered: bool,
    primary: bool,
    listening_active: bool,
    text: &str,
    font: HFONT,
) {
    let bg_fill = CreateSolidBrush(COL_BG);
    let _ = FillRect(hdc, &rc, bg_fill);
    let _ = DeleteObject(bg_fill);

    let (fill, border, fg) = if listening_active {
        (COL_AMBER, COL_AMBER, COL_MINT_TEXT)
    } else if primary {
        if pressed {
            (COL_MINT_DARK, COL_MINT_DARK, COL_MINT_TEXT)
        } else if hovered {
            (rgb(156, 252, 224), COL_MINT, COL_MINT_TEXT)
        } else {
            (COL_MINT, COL_MINT, COL_MINT_TEXT)
        }
    } else if pressed {
        (COL_BTN_PRESSED, COL_MINT, COL_TEXT)
    } else if hovered {
        (COL_BTN_HOVER, COL_BTN_HOVER_BORDER, COL_TEXT)
    } else {
        (COL_BTN_BG, COL_BTN_BORDER, COL_TEXT)
    };

    let pen = CreatePen(PS_SOLID, 1, border);
    let brush = CreateSolidBrush(fill);
    let old_pen = SelectObject(hdc, pen);
    let old_brush = SelectObject(hdc, brush);
    let _ = RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, 10, 10);
    SelectObject(hdc, old_pen);
    SelectObject(hdc, old_brush);
    let _ = DeleteObject(pen);
    let _ = DeleteObject(brush);

    let old_font = SelectObject(hdc, font);
    SetBkMode(hdc, TRANSPARENT);
    SetTextColor(hdc, fg);
    let mut wide = to_wide(text);
    let mut text_rc = rc;
    DrawTextW(
        hdc,
        &mut wide,
        &mut text_rc,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    SelectObject(hdc, old_font);
}

unsafe fn draw_tag_pill(
    hdc: HDC,
    rc: RECT,
    pressed: bool,
    hovered: bool,
    label: &str,
    font_body: HFONT,
    font_bold: HFONT,
) {
    let card_fill = CreateSolidBrush(COL_CARD);
    let _ = FillRect(hdc, &rc, card_fill);
    let _ = DeleteObject(card_fill);

    let (bg, border) = if pressed || hovered {
        (COL_TAG_HOVER_BG, COL_TAG_HOVER_BORDER)
    } else {
        (COL_TAG_BG, COL_MINT_DARK)
    };

    let pen = CreatePen(PS_SOLID, 1, border);
    let brush = CreateSolidBrush(bg);
    let old_pen = SelectObject(hdc, pen);
    let old_brush = SelectObject(hdc, brush);
    let _ = RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, 16, 16);
    SelectObject(hdc, old_pen);
    SelectObject(hdc, old_brush);
    let _ = DeleteObject(pen);
    let _ = DeleteObject(brush);

    SetBkMode(hdc, TRANSPARENT);
    let old_font = SelectObject(hdc, font_body);
    SetTextColor(hdc, COL_TEXT);
    let mut label_w = to_wide(label);
    let mut label_rc = RECT {
        left: rc.left + 12,
        top: rc.top,
        right: rc.right - 28,
        bottom: rc.bottom,
    };
    DrawTextW(
        hdc,
        &mut label_w,
        &mut label_rc,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
    );

    SelectObject(hdc, font_bold);
    SetTextColor(hdc, COL_ROSE_X);
    let mut x_w = to_wide("×");
    let mut x_rc = RECT {
        left: rc.right - 28,
        top: rc.top,
        right: rc.right - 6,
        bottom: rc.bottom,
    };
    DrawTextW(
        hdc,
        &mut x_w,
        &mut x_rc,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    SelectObject(hdc, old_font);
}

unsafe fn draw_card_box(hdc: HDC, l: i32, t: i32, r: i32, b: i32) {
    let pen = CreatePen(PS_SOLID, 1, COL_CARD_BORDER);
    let brush = CreateSolidBrush(COL_CARD);
    let op = SelectObject(hdc, pen);
    let ob = SelectObject(hdc, brush);
    let _ = RoundRect(hdc, l, t, r, b, 12, 12);
    SelectObject(hdc, op);
    SelectObject(hdc, ob);
    let _ = DeleteObject(pen);
    let _ = DeleteObject(brush);
}

unsafe extern "system" fn tags_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let cs = &*(lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW);
            let state_ptr = cs.lpCreateParams as *mut TagsDialogState;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
            let state = &*state_ptr;
            let hinst = cs.hInstance;

            if !state.hicon.is_invalid() {
                SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(state.hicon.0 as isize));
                SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_SMALL as usize), LPARAM(state.hicon.0 as isize));
            }

            let _ = create_btn(hwnd, hinst, 20, 366, 268, 38, IDC_BTN_LISTEN, state.font_bold, true);
            let _ = create_btn(hwnd, hinst, 298, 366, 166, 38, IDC_BTN_CLOSE, state.font_bold, true);
            for idx in 0..MAX_TAG_SLOTS {
                let _ = create_btn(
                    hwnd,
                    hinst,
                    34,
                    166,
                    202,
                    34,
                    IDC_TAG_BASE + idx as i32,
                    state.font_body,
                    false,
                );
            }
            sync_tag_buttons(hwnd, state);
            let _ = SetTimer(hwnd, TIMER_REFRESH_ID, 250, None);
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_REFRESH_ID {
                if let Some(state) = state_from_hwnd(hwnd) {
                    if state.source.upgrade().is_none() {
                        let _ = DestroyWindow(hwnd);
                    } else if state.refresh_snapshot() {
                        sync_tag_buttons(hwnd, state);
                    }
                }
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            if let Some(state) = state_from_hwnd(hwnd) {
                let mut client = RECT::default();
                let _ = GetClientRect(hwnd, &mut client);
                let _ = FillRect(hdc, &client, state.bg_brush);
                SetBkMode(hdc, TRANSPARENT);

                if !state.hicon.is_invalid() {
                    let _ = windows::Win32::UI::WindowsAndMessaging::DrawIconEx(
                        hdc,
                        20,
                        16,
                        state.hicon,
                        40,
                        40,
                        0,
                        None,
                        DI_NORMAL,
                    );
                }

                SelectObject(hdc, state.font_title);
                SetTextColor(hdc, COL_TEXT);
                let mut t = to_wide("Special Alert Layer");
                let mut tr = RECT {
                    left: 72,
                    top: 16,
                    right: 464,
                    bottom: 40,
                };
                DrawTextW(hdc, &mut t, &mut tr, DT_LEFT | DT_SINGLELINE | DT_NOPREFIX);

                SelectObject(hdc, state.font_small);
                SetTextColor(hdc, COL_MUTED);
                let mut sub = to_wide("Alerts captured here play ONLY on this layer and are hidden on normal layers.");
                let mut sr = RECT {
                    left: 72,
                    top: 40,
                    right: 468,
                    bottom: 60,
                };
                DrawTextW(hdc, &mut sub, &mut sr, DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);

                // Status banner card
                draw_card_box(hdc, 20, 72, 464, 120);
                SelectObject(hdc, state.font_bold);
                let (status_str, status_col) = if !state.special_mode {
                    ("Special Alert Layer is currently turned OFF on this source.", COL_MUTED)
                } else if state.listening {
                    ("LISTENING — Trigger any alert on your dashboard now...", COL_AMBER)
                } else if state.rules.is_empty() {
                    ("Ready — Click 'Listen for Alert' below, then send a test alert.", COL_MINT)
                } else {
                    ("Active — Only the captured tags below play on this layer.", COL_MINT)
                };
                SetTextColor(hdc, status_col);
                let mut st_w = to_wide(status_str);
                let mut st_r = RECT {
                    left: 34,
                    top: 84,
                    right: 452,
                    bottom: 110,
                };
                DrawTextW(hdc, &mut st_w, &mut st_r, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);

                // Tags card
                draw_card_box(hdc, 20, 132, 464, 350);
                SelectObject(hdc, state.font_small);
                SetTextColor(hdc, COL_MUTED);
                let header_lbl = if state.rules.len() > MAX_TAG_SLOTS {
                    format!("CAPTURED ALERT TAGS ({}, showing first {MAX_TAG_SLOTS}) — CLICK × TO REMOVE", state.rules.len())
                } else {
                    format!("CAPTURED ALERT TAGS ({}) — CLICK × TO REMOVE", state.rules.len())
                };
                let mut hdr_w = to_wide(&header_lbl);
                let mut hdr_r = RECT {
                    left: 34,
                    top: 142,
                    right: 452,
                    bottom: 160,
                };
                DrawTextW(hdc, &mut hdr_w, &mut hdr_r, DT_LEFT | DT_SINGLELINE | DT_NOPREFIX);

                if state.rules.is_empty() {
                    SelectObject(hdc, state.font_body);
                    SetTextColor(hdc, COL_MUTED);
                    let mut emp = to_wide("No captured alert tags yet.\n\nClick 'Listen for Alert' and send the exact alert you want to isolate onto this special layer.");
                    let mut er = RECT {
                        left: 44,
                        top: 210,
                        right: 440,
                        bottom: 300,
                    };
                    DrawTextW(hdc, &mut emp, &mut er, DT_CENTER | DT_WORDBREAK | DT_NOPREFIX);
                }

                SelectObject(hdc, GetStockObject(NULL_BRUSH));
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_DRAWITEM => {
            let dis = &*(lparam.0 as *const DRAWITEMSTRUCT);
            let Some(state) = state_from_hwnd(hwnd) else {
                return LRESULT(0);
            };
            let pressed = (dis.itemState.0 & ODS_SELECTED.0) != 0;
            let hovered = is_hovered_prop(dis.hwndItem);
            let id = dis.CtlID as i32;
            match id {
                IDC_BTN_LISTEN => {
                    let text = if state.listening {
                        "Listening... (Click to Cancel)"
                    } else {
                        "Listen for Alert"
                    };
                    draw_pill_button(
                        dis.hDC,
                        dis.rcItem,
                        pressed,
                        hovered,
                        true,
                        state.listening,
                        text,
                        state.font_bold,
                    );
                }
                IDC_BTN_CLOSE => {
                    draw_pill_button(
                        dis.hDC,
                        dis.rcItem,
                        pressed,
                        hovered,
                        false,
                        false,
                        "Done",
                        state.font_bold,
                    );
                }
                idx if (IDC_TAG_BASE..IDC_TAG_BASE + MAX_TAG_SLOTS as i32).contains(&idx) => {
                    let rule_idx = (idx - IDC_TAG_BASE) as usize;
                    if let Some(rule) = state.rules.get(rule_idx) {
                        draw_tag_pill(
                            dis.hDC,
                            dis.rcItem,
                            pressed,
                            hovered,
                            &rule.label,
                            state.font_body,
                            state.font_bold,
                        );
                    }
                }
                _ => {}
            }
            LRESULT(1)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xffff) as i32;
            let Some(state) = state_from_hwnd(hwnd) else {
                return LRESULT(0);
            };
            match id {
                IDC_BTN_LISTEN => {
                    if let Some(src) = state.source.upgrade() {
                        src.toggle_listen();
                        state.refresh_snapshot();
                        sync_tag_buttons(hwnd, state);
                    }
                }
                IDC_BTN_CLOSE => {
                    let _ = DestroyWindow(hwnd);
                }
                idx if (IDC_TAG_BASE..IDC_TAG_BASE + MAX_TAG_SLOTS as i32).contains(&idx) => {
                    let rule_idx = (idx - IDC_TAG_BASE) as usize;
                    if let Some(src) = state.source.upgrade() {
                        src.remove_tag_at(rule_idx);
                        state.refresh_snapshot();
                        sync_tag_buttons(hwnd, state);
                    }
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
            let _ = KillTimer(hwnd, TIMER_REFRESH_ID);
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_NCDESTROY => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TagsDialogState;
            if !ptr.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ptr));
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
