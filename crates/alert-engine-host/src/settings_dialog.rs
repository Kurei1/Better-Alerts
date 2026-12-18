use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use alert_engine_core::plugin_settings::{
    app_root_dir, check_for_updates, clear_media_cache_at, clear_webview2_cache_for,
    download_and_verify_update_installer, load_global_settings_for, media_cache_dir_path_for,
    media_cache_stats_for, reset_global_settings_for, save_global_settings_for,
    GlobalPluginSettings, HostApp, UpdateCheckResult, GITHUB_REPO, GITHUB_REPO_URL, PLUGIN_NAME,
    PLUGIN_VERSION, SUPPORT_DEV_URL,
};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint,
    FillRect, GetStockObject, InvalidateRect, RoundRect, SelectObject, SetBkColor, SetBkMode,
    SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH,
    DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK,
    FF_DONTCARE, FW_BOLD, FW_NORMAL, FW_SEMIBOLD, HBRUSH, HDC, HFONT, NULL_BRUSH, OUT_TT_PRECIS,
    PAINTSTRUCT, PS_SOLID, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_SELECTED};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CallWindowProcW, CreateIconFromResourceEx, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyWindow, DispatchMessageW, GetClientRect, GetDlgItem, GetForegroundWindow,
    GetMessageW, GetSystemMetrics, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, LoadCursorW, MessageBoxW, PostMessageW, PostQuitMessage,
    RegisterClassExW, SendMessageW, SetCursor, SetForegroundWindow, SetWindowLongPtrW,
    SetWindowPos, SetWindowTextW, ShowWindow, TranslateMessage, UnregisterClassW, BS_OWNERDRAW,
    CS_HREDRAW, CS_VREDRAW, DI_NORMAL, ES_AUTOHSCROLL, GWLP_USERDATA, GWLP_WNDPROC, HICON, HMENU,
    HWND_NOTOPMOST, HWND_TOPMOST, ICON_BIG, ICON_SMALL, IDC_ARROW, IDC_HAND, IDYES,
    LR_DEFAULTCOLOR, MB_ICONINFORMATION, MB_YESNO, MSG, SM_CXSCREEN, SM_CYSCREEN, SWP_NOMOVE,
    SWP_NOSIZE, SWP_SHOWWINDOW, SW_RESTORE, SW_SHOW, SW_SHOWNORMAL, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_APP, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLOREDIT, WM_DESTROY, WM_DRAWITEM,
    WM_MOUSEMOVE, WM_NCDESTROY, WM_PAINT, WM_SETFONT, WM_SETICON, WM_SETCURSOR, WNDCLASSEXW,
    WNDPROC, WS_CAPTION, WS_CHILD, WS_EX_CONTROLPARENT, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP,
    WS_VISIBLE,
};

const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
static ORIG_BTN_PROC: AtomicUsize = AtomicUsize::new(0);

const ICON_PNG_BYTES: &[u8] = include_bytes!("../../../assets/better-alerts-64.png");
const WM_APP_UPDATE_RESULT: u32 = WM_APP + 20;
const WM_APP_DOWNLOAD_RESULT: u32 = WM_APP + 21;

const IDC_FORCE_GPU: i32 = 101;
const IDC_DISABLE_BG: i32 = 102;
const IDC_AUTOPLAY: i32 = 103;
const IDC_EXTRA_ARGS: i32 = 104;
const IDC_BTN_SAVE: i32 = 201;
const IDC_BTN_RESET: i32 = 202;
const IDC_BTN_CLEAR_CACHE: i32 = 203;
const IDC_BTN_CHECK_UPDATE: i32 = 204;
const IDC_BTN_OPEN_DIR: i32 = 205;
const IDC_BTN_OPEN_GITHUB: i32 = 206;
const IDC_BTN_SUPPORT: i32 = 207;

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

const COL_BG: COLORREF = rgb(9, 22, 29);
const COL_CARD: COLORREF = rgb(17, 32, 42);
const COL_CARD_BORDER: COLORREF = rgb(31, 52, 66);
const COL_INPUT_BG: COLORREF = rgb(11, 23, 32);
const COL_INPUT_BORDER: COLORREF = rgb(41, 72, 90);
const COL_MINT: COLORREF = rgb(128, 245, 210);
const COL_MINT_DARK: COLORREF = rgb(100, 215, 180);
const COL_MINT_TEXT: COLORREF = rgb(9, 22, 29);
const COL_BTN_BG: COLORREF = rgb(26, 45, 57);
const COL_BTN_PRESSED: COLORREF = rgb(36, 61, 77);
const COL_BTN_BORDER: COLORREF = rgb(45, 76, 94);
const COL_SWITCH_OFF: COLORREF = rgb(38, 58, 72);
const COL_TEXT: COLORREF = rgb(235, 244, 249);
const COL_MUTED: COLORREF = rgb(143, 167, 181);

static DIALOG_OPEN: AtomicBool = AtomicBool::new(false);
static DIALOG_HWND: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, PartialEq, Eq)]
enum StatusTone {
    Info,
    Success,
    Error,
}

struct DialogState {
    host_app: HostApp,
    settings: GlobalPluginSettings,
    status_text: String,
    status_tone: StatusTone,
    update_available: Option<(String, String, Option<String>, Option<String>)>,
    downloading_update: bool,
    hicon: HICON,
    font_title: HFONT,
    font_bold: HFONT,
    font_body: HFONT,
    font_small: HFONT,
    bg_brush: HBRUSH,
    edit_brush: HBRUSH,
}

impl DialogState {
    fn new(host_app: HostApp, hicon: HICON) -> Self {
        let (count, bytes) = media_cache_stats_for(host_app);
        let status_text = if count > 0 {
            let mb = (bytes as f64) / (1024.0 * 1024.0);
            format!(
                "Ready — {} settings loaded ({count} cached media files, {mb:.1} MB).",
                host_app.display_name()
            )
        } else {
            format!("Ready — {} settings loaded cleanly.", host_app.display_name())
        };
        Self {
            host_app,
            settings: load_global_settings_for(host_app),
            status_text,
            status_tone: StatusTone::Info,
            update_available: None,
            downloading_update: false,
            hicon,
            font_title: make_font(20, FW_BOLD.0 as i32),
            font_bold: make_font(14, FW_SEMIBOLD.0 as i32),
            font_body: make_font(14, FW_NORMAL.0 as i32),
            font_small: make_font(12, FW_NORMAL.0 as i32),
            bg_brush: unsafe { CreateSolidBrush(COL_BG) },
            edit_brush: unsafe { CreateSolidBrush(COL_INPUT_BG) },
        }
    }
}

impl Drop for DialogState {
    fn drop(&mut self) {
        unsafe {
            for f in [self.font_title, self.font_bold, self.font_body, self.font_small] {
                if !f.is_invalid() {
                    let _ = DeleteObject(f);
                }
            }
            for b in [self.bg_brush, self.edit_brush] {
                if !b.is_invalid() {
                    let _ = DeleteObject(b);
                }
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
        let fg_tid = if !fg.0.is_null() {
            GetWindowThreadProcessId(fg, None)
        } else {
            0
        };
        let cur_tid = GetCurrentThreadId();
        let attached = fg_tid != 0 && fg_tid != cur_tid
            && AttachThreadInput(cur_tid, fg_tid, true).as_bool();

        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW;
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags);
        let _ = SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, flags);
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);

        if attached {
            let _ = AttachThreadInput(cur_tid, fg_tid, false);
        }
    }
}

pub fn open_settings_dialog(host_app: HostApp) {
    if DIALOG_OPEN.swap(true, Ordering::AcqRel) {
        let existing = DIALOG_HWND.load(Ordering::Acquire);
        if existing != 0 {
            bring_window_to_front(HWND(existing as *mut _));
        }
        return;
    }

    std::thread::spawn(move || {
        run_dialog_loop(host_app);
        DIALOG_HWND.store(0, Ordering::Release);
        DIALOG_OPEN.store(false, Ordering::Release);
    });
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn set_ctrl_text(hwnd: HWND, id: i32, text: &str) {
    unsafe {
        if let Ok(ctrl) = GetDlgItem(hwnd, id) {
            let wide = to_wide(text);
            let _ = SetWindowTextW(ctrl, PCWSTR(wide.as_ptr()));
        }
    }
}

fn get_ctrl_text(hwnd: HWND, id: i32) -> String {
    unsafe {
        let Ok(ctrl) = GetDlgItem(hwnd, id) else {
            return String::new();
        };
        let len = GetWindowTextLengthW(ctrl);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        let read = GetWindowTextW(ctrl, &mut buf);
        String::from_utf16_lossy(&buf[..read as usize])
    }
}

fn open_url_or_path(target: &str) {
    let wide = to_wide(target);
    unsafe {
        let _ = ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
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

fn run_dialog_loop(host_app: HostApp) {
    let class_name = w!("BetterAlertsPluginSettingsDarkWnd");
    unsafe {
        let Ok(hmod) = GetModuleHandleW(None) else {
            return;
        };
        let hinst: HINSTANCE = hmod.into();
        let state = Box::new(DialogState::new(host_app, create_embedded_icon()));
        let bg_brush = state.bg_brush;
        let state_ptr = Box::into_raw(state);

        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(dialog_wnd_proc),
            hInstance: hinst,
            hIcon: (*state_ptr).hicon,
            hIconSm: (*state_ptr).hicon,
            hCursor: cursor,
            hbrBackground: bg_brush,
            lpszClassName: class_name,
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            drop(Box::from_raw(state_ptr));
            return;
        }

        let w = 540;
        let h = 492;
        let sx = GetSystemMetrics(SM_CXSCREEN);
        let sy = GetSystemMetrics(SM_CYSCREEN);
        let x = ((sx - w) / 2).max(0);
        let y = ((sy - h) / 2).max(0);
        let title = to_wide(&format!(
            "{PLUGIN_NAME} v{PLUGIN_VERSION} — {} Settings",
            host_app.display_name()
        ));

        let Ok(hwnd) = CreateWindowExW(
            WS_EX_CONTROLPARENT,
            class_name,
            PCWSTR(title.as_ptr()),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
            x,
            y,
            w,
            h,
            None,
            None,
            hinst,
            Some(state_ptr.cast()),
        ) else {
            drop(Box::from_raw(state_ptr));
            let _ = UnregisterClassW(class_name, hinst);
            return;
        };

        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const _ as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );
        let corner = DWMWCP_ROUND.0;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );
        if !(*state_ptr).hicon.is_invalid() {
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                WPARAM(ICON_BIG as usize),
                LPARAM((*state_ptr).hicon.0 as isize),
            );
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                WPARAM(ICON_SMALL as usize),
                LPARAM((*state_ptr).hicon.0 as isize),
            );
        }

        DIALOG_HWND.store(hwnd.0 as usize, Ordering::Release);
        bring_window_to_front(hwnd);
        spawn_update_check(hwnd, true);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = UnregisterClassW(class_name, hinst);
    }
}

fn spawn_update_check(hwnd: HWND, silent_if_current: bool) {
    let hwnd_raw = hwnd.0 as usize;
    let wp = if silent_if_current { 1usize } else { 0usize };
    std::thread::spawn(move || {
        let res = check_for_updates();
        let boxed = Box::into_raw(Box::new(res));
        if unsafe {
            PostMessageW(
                HWND(hwnd_raw as *mut _),
                WM_APP_UPDATE_RESULT,
                WPARAM(wp),
                LPARAM(boxed as isize),
            )
        }
        .is_err()
        {
            unsafe { drop(Box::from_raw(boxed)) };
        }
    });
}

fn start_verified_update_download(
    hwnd: HWND,
    state: &mut DialogState,
    ver: String,
    html_url: String,
    installer_url: Option<String>,
    sha256_url: Option<String>,
) {
    if state.downloading_update {
        return;
    }
    let (Some(inst_u), Some(sha_u)) = (installer_url, sha256_url) else {
        open_url_or_path(&html_url);
        return;
    };
    state.downloading_update = true;
    if let Ok(btn) = unsafe { GetDlgItem(hwnd, IDC_BTN_CHECK_UPDATE) } {
        let _ = unsafe { InvalidateRect(btn, None, false) };
    }
    unsafe {
        set_status(
            hwnd,
            state,
            format!("Downloading & verifying Better Alerts v{ver}..."),
            StatusTone::Info,
        );
    }
    let hwnd_raw = hwnd.0 as usize;
    std::thread::spawn(move || {
        let res = download_and_verify_update_installer(&ver, &inst_u, &sha_u);
        let boxed = Box::into_raw(Box::new(res));
        if unsafe {
            PostMessageW(
                HWND(hwnd_raw as *mut _),
                WM_APP_DOWNLOAD_RESULT,
                WPARAM(0),
                LPARAM(boxed as isize),
            )
        }
        .is_err()
        {
            unsafe { drop(Box::from_raw(boxed)) };
        }
    });
}

unsafe extern "system" fn hover_btn_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            if GetWindowLongPtrW(hwnd, GWLP_USERDATA) == 0 {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 1);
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
            if GetWindowLongPtrW(hwnd, GWLP_USERDATA) != 0 {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let _ = InvalidateRect(hwnd, None, false);
            }
        }
        WM_SETCURSOR => {
            if let Ok(hand) = LoadCursorW(None, IDC_HAND) {
                let _ = SetCursor(hand);
                return LRESULT(1);
            }
        }
        _ => {}
    }
    let orig = ORIG_BTN_PROC.load(Ordering::Acquire) as isize;
    if orig != 0 {
        let orig_fn: WNDPROC = std::mem::transmute(orig);
        CallWindowProcW(orig_fn, hwnd, msg, wparam, lparam)
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

unsafe fn add_ctrl(
    parent: HWND,
    hinst: HINSTANCE,
    class: PCWSTR,
    text: &str,
    style: WINDOW_STYLE,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: i32,
    font: HFONT,
) {
    let wtext = to_wide(text);
    if let Ok(ctrl) = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        class,
        PCWSTR(wtext.as_ptr()),
        WS_CHILD | WS_VISIBLE | style,
        x,
        y,
        w,
        h,
        parent,
        HMENU(id as isize as *mut _),
        hinst,
        None,
    ) {
        let _ = SendMessageW(ctrl, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
        if (style.0 & (BS_OWNERDRAW as u32)) != 0 {
            let prev = SetWindowLongPtrW(ctrl, GWLP_WNDPROC, hover_btn_proc as *const () as usize as isize);
            let _ = ORIG_BTN_PROC.compare_exchange(
                0,
                prev as usize,
                Ordering::AcqRel,
                Ordering::Acquire,
            );
        }
    }
}

unsafe fn draw_round_box_ex(
    hdc: HDC,
    rect: RECT,
    radius: i32,
    fill: COLORREF,
    border: COLORREF,
    border_width: i32,
) {
    let r = if border_width > 1 {
        RECT {
            left: rect.left + 1,
            top: rect.top + 1,
            right: rect.right - 1,
            bottom: rect.bottom - 1,
        }
    } else {
        rect
    };
    let brush = CreateSolidBrush(fill);
    let pen = CreatePen(PS_SOLID, border_width, border);
    let old_b = SelectObject(hdc, brush);
    let old_p = SelectObject(hdc, pen);
    let _ = RoundRect(hdc, r.left, r.top, r.right, r.bottom, radius, radius);
    SelectObject(hdc, old_b);
    SelectObject(hdc, old_p);
    let _ = DeleteObject(brush);
    let _ = DeleteObject(pen);
}

unsafe fn draw_round_box(
    hdc: HDC,
    rect: RECT,
    radius: i32,
    fill: COLORREF,
    border: COLORREF,
) {
    draw_round_box_ex(hdc, rect, radius, fill, border, 1);
}

unsafe fn draw_text_rect(
    hdc: HDC,
    text: &str,
    mut rect: RECT,
    font: HFONT,
    color: COLORREF,
    flags: windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT,
) {
    let old_font = SelectObject(hdc, font);
    SetBkMode(hdc, TRANSPARENT);
    SetTextColor(hdc, color);
    let mut w = to_wide(text);
    if w.ends_with(&[0]) {
        w.pop();
    }
    let _ = DrawTextW(hdc, &mut w, &mut rect, flags | DT_NOPREFIX);
    SelectObject(hdc, old_font);
}

unsafe fn draw_toggle_row(
    hdc: HDC,
    rect: RECT,
    hovered: bool,
    checked: bool,
    title: &str,
    subtitle: &str,
    state: &DialogState,
) {
    let fill = CreateSolidBrush(COL_CARD);
    let _ = FillRect(hdc, &rect, fill);
    let _ = DeleteObject(fill);

    if hovered {
        draw_round_box(hdc, rect, 10, rgb(24, 44, 56), rgb(56, 94, 116));
    }

    let title_rect = RECT {
        left: rect.left + 8,
        top: rect.top + 3,
        right: rect.right - 58,
        bottom: rect.top + 22,
    };
    let sub_rect = RECT {
        left: rect.left + 8,
        top: rect.top + 21,
        right: rect.right - 58,
        bottom: rect.bottom - 2,
    };
    draw_text_rect(hdc, title, title_rect, state.font_bold, COL_TEXT, DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS);
    draw_text_rect(hdc, subtitle, sub_rect, state.font_small, COL_MUTED, DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS);

    // Pill switch on the right
    let sw_w = 42;
    let sw_h = 22;
    let sw_left = rect.right - sw_w - 6;
    let sw_top = rect.top + ((rect.bottom - rect.top - sw_h) / 2);
    let sw_rect = RECT {
        left: sw_left,
        top: sw_top,
        right: sw_left + sw_w,
        bottom: sw_top + sw_h,
    };
    let track_col = if checked {
        if hovered { rgb(156, 255, 224) } else { COL_MINT }
    } else if hovered {
        rgb(52, 76, 92)
    } else {
        COL_SWITCH_OFF
    };
    draw_round_box(hdc, sw_rect, 22, track_col, track_col);

    let knob_size = 16;
    let knob_x = if checked {
        sw_rect.right - knob_size - 3
    } else {
        sw_rect.left + 3
    };
    let knob_y = sw_rect.top + 3;
    let knob_col = if checked { COL_MINT_TEXT } else { COL_TEXT };
    let knob_brush = CreateSolidBrush(knob_col);
    let knob_pen = CreatePen(PS_SOLID, 1, knob_col);
    let old_b = SelectObject(hdc, knob_brush);
    let old_p = SelectObject(hdc, knob_pen);
    let _ = windows::Win32::Graphics::Gdi::Ellipse(hdc, knob_x, knob_y, knob_x + knob_size, knob_y + knob_size);
    SelectObject(hdc, old_b);
    SelectObject(hdc, old_p);
    let _ = DeleteObject(knob_brush);
    let _ = DeleteObject(knob_pen);
}

unsafe fn draw_pill_button(
    hdc: HDC,
    rect: RECT,
    pressed: bool,
    hovered: bool,
    primary: bool,
    label: &str,
    font: HFONT,
) {
    let parent_fill = CreateSolidBrush(COL_BG);
    let _ = FillRect(hdc, &rect, parent_fill);
    let _ = DeleteObject(parent_fill);

    let (fill, border, border_w, text_col) = if primary {
        if pressed {
            (COL_MINT_DARK, COL_MINT, 2, COL_MINT_TEXT)
        } else if hovered {
            (rgb(168, 255, 229), rgb(218, 255, 244), 2, COL_MINT_TEXT)
        } else {
            (COL_MINT, COL_MINT, 1, COL_MINT_TEXT)
        }
    } else if pressed {
        (COL_BTN_PRESSED, COL_MINT, 2, COL_TEXT)
    } else if hovered {
        (rgb(33, 58, 74), COL_MINT, 2, COL_TEXT)
    } else {
        (COL_BTN_BG, COL_BTN_BORDER, 1, COL_TEXT)
    };

    draw_round_box_ex(hdc, rect, 10, fill, border, border_w);
    draw_text_rect(
        hdc,
        label,
        rect,
        font,
        text_col,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
}

unsafe fn draw_support_button(hdc: HDC, rect: RECT, pressed: bool, hovered: bool, font: HFONT) {
    let parent_fill = CreateSolidBrush(COL_BG);
    let _ = FillRect(hdc, &rect, parent_fill);
    let _ = DeleteObject(parent_fill);

    let (fill, border, border_w) = if pressed {
        (rgb(96, 32, 62), rgb(253, 186, 222), 2)
    } else if hovered {
        (rgb(84, 28, 56), rgb(253, 164, 212), 2)
    } else {
        (rgb(54, 21, 38), rgb(244, 114, 182), 1)
    };
    draw_round_box_ex(hdc, rect, 18, fill, border, border_w);

    let heart_rect = RECT {
        left: rect.left + 12,
        top: rect.top,
        right: rect.left + 32,
        bottom: rect.bottom,
    };
    draw_text_rect(hdc, "♥", heart_rect, font, rgb(251, 113, 133), DT_CENTER | DT_VCENTER | DT_SINGLELINE);

    let text_rect = RECT {
        left: rect.left + 26,
        top: rect.top,
        right: rect.right - 8,
        bottom: rect.bottom,
    };
    draw_text_rect(hdc, "Support Dev", text_rect, font, rgb(255, 241, 246), DT_CENTER | DT_VCENTER | DT_SINGLELINE);
}

unsafe fn set_status(hwnd: HWND, state: &mut DialogState, text: String, tone: StatusTone) {
    state.status_text = text;
    state.status_tone = tone;
    let status_rect = RECT {
        left: 20,
        top: 416,
        right: 510,
        bottom: 452,
    };
    let _ = InvalidateRect(hwnd, Some(&status_rect), true);
}

unsafe fn state_from_hwnd<'a>(hwnd: HWND) -> Option<&'a mut DialogState> {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut DialogState;
    if ptr.is_null() { None } else { Some(&mut *ptr) }
}

unsafe extern "system" fn dialog_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let cs = &*(lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            let state = &*(cs.lpCreateParams as *const DialogState);
            let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();

            // Support Dev capsule button in header
            add_ctrl(hwnd, hinst, w!("Button"), "Support Dev", WINDOW_STYLE(BS_OWNERDRAW as u32) | WS_TABSTOP, 374, 18, 130, 32, IDC_BTN_SUPPORT, state.font_bold);

            // Owner-drawn pill toggle rows inside the WebView2 Flags card
            add_ctrl(hwnd, hinst, w!("Button"), "", WINDOW_STYLE(BS_OWNERDRAW as u32) | WS_TABSTOP, 36, 98, 452, 42, IDC_FORCE_GPU, state.font_bold);
            add_ctrl(hwnd, hinst, w!("Button"), "", WINDOW_STYLE(BS_OWNERDRAW as u32) | WS_TABSTOP, 36, 146, 452, 42, IDC_DISABLE_BG, state.font_bold);
            add_ctrl(hwnd, hinst, w!("Button"), "", WINDOW_STYLE(BS_OWNERDRAW as u32) | WS_TABSTOP, 36, 194, 452, 42, IDC_AUTOPLAY, state.font_bold);

            // Dark-styled Edit input inside rounded border painted in WM_PAINT
            add_ctrl(hwnd, hinst, w!("Edit"), &state.settings.extra_browser_args, WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32), 44, 274, 436, 20, IDC_EXTRA_ARGS, state.font_body);

            // Owner-drawn rounded action buttons
            add_ctrl(hwnd, hinst, w!("Button"), "Save Settings", WINDOW_STYLE(BS_OWNERDRAW as u32) | WS_TABSTOP, 20, 330, 154, 36, IDC_BTN_SAVE, state.font_bold);
            add_ctrl(hwnd, hinst, w!("Button"), "Reset to Defaults", WINDOW_STYLE(BS_OWNERDRAW as u32) | WS_TABSTOP, 185, 330, 154, 36, IDC_BTN_RESET, state.font_bold);
            add_ctrl(hwnd, hinst, w!("Button"), "Clear Cache", WINDOW_STYLE(BS_OWNERDRAW as u32) | WS_TABSTOP, 350, 330, 154, 36, IDC_BTN_CLEAR_CACHE, state.font_bold);

            add_ctrl(hwnd, hinst, w!("Button"), "Check for Updates", WINDOW_STYLE(BS_OWNERDRAW as u32) | WS_TABSTOP, 20, 374, 154, 34, IDC_BTN_CHECK_UPDATE, state.font_bold);
            add_ctrl(hwnd, hinst, w!("Button"), "Open Data Folder", WINDOW_STYLE(BS_OWNERDRAW as u32) | WS_TABSTOP, 185, 374, 154, 34, IDC_BTN_OPEN_DIR, state.font_bold);
            add_ctrl(hwnd, hinst, w!("Button"), "Open GitHub", WINDOW_STYLE(BS_OWNERDRAW as u32) | WS_TABSTOP, 350, 374, 154, 34, IDC_BTN_OPEN_GITHUB, state.font_bold);

            LRESULT(0)
        }
        WM_CTLCOLOREDIT => {
            if let Some(state) = state_from_hwnd(hwnd) {
                let hdc = HDC(wparam.0 as *mut _);
                SetTextColor(hdc, COL_TEXT);
                SetBkColor(hdc, COL_INPUT_BG);
                return LRESULT(state.edit_brush.0 as isize);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            if let Some(state) = state_from_hwnd(hwnd) {
                let mut client = RECT::default();
                let _ = GetClientRect(hwnd, &mut client);
                let _ = FillRect(hdc, &client, state.bg_brush);

                // Header icon + title + version badge
                if !state.hicon.is_invalid() {
                    let _ = windows::Win32::UI::WindowsAndMessaging::DrawIconEx(
                        hdc, 20, 18, state.hicon, 36, 36, 0, None, DI_NORMAL,
                    );
                }
                draw_text_rect(
                    hdc,
                    PLUGIN_NAME,
                    RECT { left: 66, top: 16, right: 260, bottom: 42 },
                    state.font_title,
                    COL_TEXT,
                    DT_LEFT | DT_SINGLELINE,
                );
                draw_round_box(
                    hdc,
                    RECT { left: 202, top: 19, right: 264, bottom: 39 },
                    10,
                    COL_CARD,
                    COL_MINT_DARK,
                );
                draw_text_rect(
                    hdc,
                    &format!("v{PLUGIN_VERSION}"),
                    RECT { left: 202, top: 19, right: 264, bottom: 39 },
                    state.font_small,
                    COL_MINT,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
                draw_text_rect(
                    hdc,
                    &format!("{}  •  {GITHUB_REPO}", state.host_app.display_name()),
                    RECT { left: 66, top: 41, right: 366, bottom: 60 },
                    state.font_small,
                    COL_MUTED,
                    DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
                );

                // Main Settings Card
                draw_round_box(
                    hdc,
                    RECT { left: 20, top: 72, right: 504, bottom: 316 },
                    14,
                    COL_CARD,
                    COL_CARD_BORDER,
                );
                draw_text_rect(
                    hdc,
                    "CHROMIUM & PERFORMANCE FLAGS",
                    RECT { left: 36, top: 79, right: 488, bottom: 96 },
                    state.font_small,
                    COL_MINT,
                    DT_LEFT | DT_SINGLELINE,
                );

                // Extra Flags Label & Dark Input Frame
                draw_text_rect(
                    hdc,
                    "Extra Chromium / WebView2 Flags (optional):",
                    RECT { left: 36, top: 245, right: 488, bottom: 264 },
                    state.font_small,
                    COL_MUTED,
                    DT_LEFT | DT_SINGLELINE,
                );
                draw_round_box(
                    hdc,
                    RECT { left: 36, top: 268, right: 488, bottom: 300 },
                    8,
                    COL_INPUT_BG,
                    COL_INPUT_BORDER,
                );

                // Status & Restart Note Footer
                draw_text_rect(
                    hdc,
                    &format!(
                        "Flag changes apply after restarting {}.",
                        state.host_app.display_name()
                    ),
                    RECT { left: 22, top: 414, right: 504, bottom: 430 },
                    state.font_small,
                    COL_MUTED,
                    DT_LEFT | DT_SINGLELINE,
                );
                let status_col = match state.status_tone {
                    StatusTone::Info => COL_TEXT,
                    StatusTone::Success => COL_MINT,
                    StatusTone::Error => rgb(251, 113, 133),
                };
                draw_text_rect(
                    hdc,
                    &state.status_text,
                    RECT { left: 22, top: 432, right: 504, bottom: 454 },
                    state.font_small,
                    status_col,
                    DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS,
                );

                let _ = SelectObject(hdc, GetStockObject(NULL_BRUSH));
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
            let hovered = GetWindowLongPtrW(dis.hwndItem, GWLP_USERDATA) != 0;
            match dis.CtlID as i32 {
                IDC_FORCE_GPU => draw_toggle_row(
                    dis.hDC,
                    dis.rcItem,
                    hovered,
                    state.settings.force_gpu,
                    "Force GPU Hardware Acceleration",
                    "Passes --ignore-gpu-blocklist for 60/120+ FPS hardware compositing",
                    state,
                ),
                IDC_DISABLE_BG => draw_toggle_row(
                    dis.hDC,
                    dis.rcItem,
                    hovered,
                    state.settings.disable_background_throttling,
                    "Disable Background Throttling & Occlusion Sleep",
                    "Keeps off-screen WebView2 alerts animating without timer slowdown",
                    state,
                ),
                IDC_AUTOPLAY => draw_toggle_row(
                    dis.hDC,
                    dis.rcItem,
                    hovered,
                    state.settings.allow_autoplay,
                    "Allow Media & Audio Autoplay Without Click",
                    "Plays browser alert videos & sound effects automatically on load",
                    state,
                ),
                IDC_BTN_SAVE => draw_pill_button(dis.hDC, dis.rcItem, pressed, hovered, true, "Save Settings", state.font_bold),
                IDC_BTN_RESET => draw_pill_button(dis.hDC, dis.rcItem, pressed, hovered, false, "Reset to Defaults", state.font_bold),
                IDC_BTN_CLEAR_CACHE => draw_pill_button(dis.hDC, dis.rcItem, pressed, hovered, false, "Clear Cache", state.font_bold),
                IDC_BTN_CHECK_UPDATE => {
                    if state.downloading_update {
                        draw_pill_button(
                            dis.hDC,
                            dis.rcItem,
                            pressed,
                            hovered,
                            false,
                            "Downloading...",
                            state.font_bold,
                        );
                    } else if let Some((ref ver, _, _, _)) = state.update_available {
                        draw_pill_button(
                            dis.hDC,
                            dis.rcItem,
                            pressed,
                            hovered,
                            true,
                            &format!("Update (v{ver})"),
                            state.font_bold,
                        );
                    } else {
                        draw_pill_button(
                            dis.hDC,
                            dis.rcItem,
                            pressed,
                            hovered,
                            false,
                            "Check for Updates",
                            state.font_bold,
                        );
                    }
                }
                IDC_BTN_OPEN_DIR => draw_pill_button(dis.hDC, dis.rcItem, pressed, hovered, false, "Open Data Folder", state.font_bold),
                IDC_BTN_OPEN_GITHUB => draw_pill_button(dis.hDC, dis.rcItem, pressed, hovered, false, "Open GitHub", state.font_bold),
                IDC_BTN_SUPPORT => draw_support_button(dis.hDC, dis.rcItem, pressed, hovered, state.font_bold),
                _ => {}
            }
            LRESULT(1)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as i32;
            let Some(state) = state_from_hwnd(hwnd) else {
                return LRESULT(0);
            };
            match id {
                IDC_FORCE_GPU => {
                    state.settings.force_gpu = !state.settings.force_gpu;
                    if let Ok(ctrl) = GetDlgItem(hwnd, IDC_FORCE_GPU) {
                        let _ = InvalidateRect(ctrl, None, false);
                    }
                }
                IDC_DISABLE_BG => {
                    state.settings.disable_background_throttling =
                        !state.settings.disable_background_throttling;
                    if let Ok(ctrl) = GetDlgItem(hwnd, IDC_DISABLE_BG) {
                        let _ = InvalidateRect(ctrl, None, false);
                    }
                }
                IDC_AUTOPLAY => {
                    state.settings.allow_autoplay = !state.settings.allow_autoplay;
                    if let Ok(ctrl) = GetDlgItem(hwnd, IDC_AUTOPLAY) {
                        let _ = InvalidateRect(ctrl, None, false);
                    }
                }
                IDC_BTN_SAVE => {
                    state.settings.extra_browser_args =
                        get_ctrl_text(hwnd, IDC_EXTRA_ARGS).trim().to_string();
                    match save_global_settings_for(state.host_app, &state.settings) {
                        Ok(()) => set_status(
                            hwnd,
                            state,
                            format!("{} settings saved cleanly.", state.host_app.display_name()),
                            StatusTone::Success,
                        ),
                        Err(e) => set_status(hwnd, state, e, StatusTone::Error),
                    }
                }
                IDC_BTN_RESET => match reset_global_settings_for(state.host_app) {
                    Ok(defaults) => {
                        state.settings = defaults;
                        set_ctrl_text(hwnd, IDC_EXTRA_ARGS, &state.settings.extra_browser_args);
                        for cid in [IDC_FORCE_GPU, IDC_DISABLE_BG, IDC_AUTOPLAY] {
                            if let Ok(ctrl) = GetDlgItem(hwnd, cid) {
                                let _ = InvalidateRect(ctrl, None, false);
                            }
                        }
                        set_status(
                            hwnd,
                            state,
                            format!(
                                "{} settings reset to recommended defaults.",
                                state.host_app.display_name()
                            ),
                            StatusTone::Success,
                        );
                    }
                    Err(e) => set_status(hwnd, state, e, StatusTone::Error),
                },
                IDC_BTN_CLEAR_CACHE => {
                    let (media_files, media_bytes) = media_cache_stats_for(state.host_app);
                    let _ = clear_media_cache_at(&media_cache_dir_path_for(state.host_app));
                    match clear_webview2_cache_for(state.host_app) {
                        Ok(count) => {
                            let mb = (media_bytes as f64) / (1024.0 * 1024.0);
                            if media_files > 0 {
                                set_status(
                                    hwnd,
                                    state,
                                    format!(
                                        "Cleared {media_files} cached media file(s) ({mb:.1} MB) and browser cache."
                                    ),
                                    StatusTone::Success,
                                );
                            } else {
                                set_status(
                                    hwnd,
                                    state,
                                    format!(
                                        "Cleared {count} {} cache entries.",
                                        state.host_app.display_name()
                                    ),
                                    StatusTone::Success,
                                );
                            }
                        }
                        Err(e) => {
                            if media_files > 0 {
                                let mb = (media_bytes as f64) / (1024.0 * 1024.0);
                                set_status(
                                    hwnd,
                                    state,
                                    format!(
                                        "Cleared {media_files} cached media file(s) ({mb:.1} MB). (WebView2 cache in use.)"
                                    ),
                                    StatusTone::Success,
                                );
                            } else {
                                set_status(hwnd, state, e, StatusTone::Error);
                            }
                        }
                    }
                }
                IDC_BTN_CHECK_UPDATE => {
                    if let Some((ver, html_url, inst_u, sha_u)) = state.update_available.clone() {
                        start_verified_update_download(hwnd, state, ver, html_url, inst_u, sha_u);
                    } else if !state.downloading_update {
                        set_status(
                            hwnd,
                            state,
                            "Checking GitHub Releases for updates...".into(),
                            StatusTone::Info,
                        );
                        spawn_update_check(hwnd, false);
                    }
                }
                IDC_BTN_OPEN_DIR => {
                    let dir = app_root_dir(state.host_app);
                    let _ = std::fs::create_dir_all(&dir);
                    open_url_or_path(&dir.to_string_lossy());
                }
                IDC_BTN_OPEN_GITHUB => open_url_or_path(GITHUB_REPO_URL),
                IDC_BTN_SUPPORT => open_url_or_path(SUPPORT_DEV_URL),
                _ => {}
            }
            LRESULT(0)
        }
        WM_APP_UPDATE_RESULT => {
            if lparam.0 != 0 {
                let is_auto = wparam.0 != 0;
                let res = Box::from_raw(lparam.0 as *mut UpdateCheckResult);
                if let Some(state) = state_from_hwnd(hwnd) {
                    match *res {
                        UpdateCheckResult::UpToDate {
                            current_version,
                            latest_version,
                        } => {
                            if !is_auto {
                                set_status(
                                    hwnd,
                                    state,
                                    format!("Up to date (installed v{current_version}, latest v{latest_version})."),
                                    StatusTone::Success,
                                );
                            }
                        }
                        UpdateCheckResult::UpdateAvailable {
                            current_version,
                            latest_version,
                            url,
                            installer_url,
                            sha256_url,
                        } => {
                            state.update_available = Some((
                                latest_version.clone(),
                                url.clone(),
                                installer_url.clone(),
                                sha256_url.clone(),
                            ));
                            if let Ok(btn) = GetDlgItem(hwnd, IDC_BTN_CHECK_UPDATE) {
                                let _ = InvalidateRect(btn, None, false);
                            }
                            set_status(
                                hwnd,
                                state,
                                format!("Update available: v{current_version} -> v{latest_version} — click 'Update' to install."),
                                StatusTone::Success,
                            );
                            if !is_auto {
                                let can_auto_dl = installer_url.is_some() && sha256_url.is_some();
                                let prompt = if can_auto_dl {
                                    format!(
                                        "A new version of {PLUGIN_NAME} is available!\n\nInstalled: v{current_version}\nLatest: v{latest_version}\n\nDownload, verify SHA-256, and launch the updater now?"
                                    )
                                } else {
                                    format!(
                                        "A new version of {PLUGIN_NAME} is available!\n\nInstalled: v{current_version}\nLatest: v{latest_version}\n\nOpen the GitHub download page now?"
                                    )
                                };
                                let msg_w = to_wide(&prompt);
                                let cap_w = to_wide("Better Alerts - Update Available");
                                let choice = MessageBoxW(
                                    hwnd,
                                    PCWSTR(msg_w.as_ptr()),
                                    PCWSTR(cap_w.as_ptr()),
                                    MB_YESNO | MB_ICONINFORMATION,
                                );
                                if choice == IDYES {
                                    start_verified_update_download(
                                        hwnd,
                                        state,
                                        latest_version,
                                        url,
                                        installer_url,
                                        sha256_url,
                                    );
                                }
                            }
                        }
                        UpdateCheckResult::Error(err) => {
                            if !is_auto {
                                set_status(
                                    hwnd,
                                    state,
                                    format!("Update check failed: {err}"),
                                    StatusTone::Error,
                                );
                            }
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_APP_DOWNLOAD_RESULT => {
            if lparam.0 != 0 {
                let res = Box::from_raw(lparam.0 as *mut Result<std::path::PathBuf, String>);
                if let Some(state) = state_from_hwnd(hwnd) {
                    state.downloading_update = false;
                    if let Ok(btn) = GetDlgItem(hwnd, IDC_BTN_CHECK_UPDATE) {
                        let _ = InvalidateRect(btn, None, false);
                    }
                    match *res {
                        Ok(exe_path) => {
                            set_status(
                                hwnd,
                                state,
                                "SHA-256 verified — launching Better Alerts installer...".into(),
                                StatusTone::Success,
                            );
                            open_url_or_path(&exe_path.to_string_lossy());
                            let _ = DestroyWindow(hwnd);
                        }
                        Err(err) => {
                            set_status(
                                hwnd,
                                state,
                                format!("Update download failed: {err}"),
                                StatusTone::Error,
                            );
                            if let Some((_, ref html_url, _, _)) = state.update_available {
                                let msg_w = to_wide(&format!(
                                    "Automatic update verification failed:\n{err}\n\nOpen the GitHub Releases page in your browser instead?"
                                ));
                                let cap_w = to_wide("Better Alerts - Update Error");
                                let choice = MessageBoxW(
                                    hwnd,
                                    PCWSTR(msg_w.as_ptr()),
                                    PCWSTR(cap_w.as_ptr()),
                                    MB_YESNO | MB_ICONINFORMATION,
                                );
                                if choice == IDYES {
                                    open_url_or_path(html_url);
                                }
                            }
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_NCDESTROY => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut DialogState;
            if !ptr.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ptr));
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
