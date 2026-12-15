use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use alert_engine_core::plugin_settings::{
    check_for_updates, clear_webview2_cache, data_dir_path, load_global_settings,
    reset_global_settings, save_global_settings, GlobalPluginSettings, UpdateCheckResult,
    GITHUB_REPO, GITHUB_REPO_URL, PLUGIN_NAME, PLUGIN_VERSION,
};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetStockObject, COLOR_WINDOW, DEFAULT_GUI_FONT, HBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WC_STATICW;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetDlgItem, GetMessageW,
    GetSystemMetrics, GetWindowTextLengthW, GetWindowTextW, LoadCursorW, MessageBoxW,
    PostMessageW, PostQuitMessage, RegisterClassExW, SendMessageW, SetForegroundWindow,
    SetWindowTextW, ShowWindow, TranslateMessage, UnregisterClassW, BM_GETCHECK, BM_SETCHECK,
    BS_AUTOCHECKBOX, BS_PUSHBUTTON, CS_HREDRAW, CS_VREDRAW, ES_AUTOHSCROLL,
    IDC_ARROW, IDYES, MB_ICONINFORMATION, MB_YESNO, MSG, SM_CXSCREEN, SM_CYSCREEN, SW_SHOW,
    SW_SHOWNORMAL, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_CLOSE, WM_COMMAND, WM_CREATE,
    WM_DESTROY, WM_SETFONT, WNDCLASSEXW, WS_BORDER, WS_CAPTION, WS_CHILD, WS_EX_CONTROLPARENT,
    WS_GROUP, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

const WM_APP_UPDATE_RESULT: u32 = WM_APP + 20;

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
const IDC_STATUS_LABEL: i32 = 301;

const BST_UNCHECKED: usize = 0;
const BST_CHECKED: usize = 1;

static DIALOG_OPEN: AtomicBool = AtomicBool::new(false);
static DIALOG_HWND: AtomicUsize = AtomicUsize::new(0);

pub fn open_settings_dialog() {
    if DIALOG_OPEN.swap(true, Ordering::AcqRel) {
        let existing = DIALOG_HWND.load(Ordering::Acquire);
        if existing != 0 {
            unsafe {
                let _ = SetForegroundWindow(HWND(existing as *mut _));
            }
        }
        return;
    }

    std::thread::spawn(|| {
        run_dialog_loop();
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

fn set_checked(hwnd: HWND, id: i32, checked: bool) {
    unsafe {
        if let Ok(ctrl) = GetDlgItem(hwnd, id) {
            let state = if checked { BST_CHECKED } else { BST_UNCHECKED };
            let _ = SendMessageW(ctrl, BM_SETCHECK, WPARAM(state), LPARAM(0));
        }
    }
}

fn is_checked(hwnd: HWND, id: i32) -> bool {
    unsafe {
        let Ok(ctrl) = GetDlgItem(hwnd, id) else {
            return false;
        };
        SendMessageW(ctrl, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 as usize == BST_CHECKED
    }
}

fn apply_settings_to_controls(hwnd: HWND, s: &GlobalPluginSettings) {
    set_checked(hwnd, IDC_FORCE_GPU, s.force_gpu);
    set_checked(hwnd, IDC_DISABLE_BG, s.disable_background_throttling);
    set_checked(hwnd, IDC_AUTOPLAY, s.allow_autoplay);
    set_ctrl_text(hwnd, IDC_EXTRA_ARGS, &s.extra_browser_args);
}

fn read_settings_from_controls(hwnd: HWND) -> GlobalPluginSettings {
    GlobalPluginSettings {
        force_gpu: is_checked(hwnd, IDC_FORCE_GPU),
        disable_background_throttling: is_checked(hwnd, IDC_DISABLE_BG),
        allow_autoplay: is_checked(hwnd, IDC_AUTOPLAY),
        extra_browser_args: get_ctrl_text(hwnd, IDC_EXTRA_ARGS).trim().to_string(),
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

fn run_dialog_loop() {
    let class_name = w!("BetterAlertsPluginSettingsWnd");
    unsafe {
        let Ok(hmod) = GetModuleHandleW(None) else {
            return;
        };
        let hinst: HINSTANCE = hmod.into();
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(dialog_wnd_proc),
            hInstance: hinst,
            hCursor: cursor,
            hbrBackground: HBRUSH((COLOR_WINDOW.0 as usize + 1) as *mut _),
            lpszClassName: class_name,
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            return;
        }

        let w = 500;
        let h = 415;
        let sx = GetSystemMetrics(SM_CXSCREEN);
        let sy = GetSystemMetrics(SM_CYSCREEN);
        let x = ((sx - w) / 2).max(0);
        let y = ((sy - h) / 2).max(0);
        let title = to_wide(&format!("{PLUGIN_NAME} v{PLUGIN_VERSION} - Plugin Settings"));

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
            None,
        ) else {
            let _ = UnregisterClassW(class_name, hinst);
            return;
        };

        DIALOG_HWND.store(hwnd.0 as usize, Ordering::Release);
        let _ = ShowWindow(hwnd, SW_SHOW);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = UnregisterClassW(class_name, hinst);
    }
}

unsafe fn add_child(
    parent: HWND,
    hinst: HINSTANCE,
    class: PCWSTR,
    text: &str,
    style: WINDOW_STYLE,
    ex_style: WINDOW_EX_STYLE,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: i32,
    font_lparam: LPARAM,
) {
    let wtext = to_wide(text);
    if let Ok(ctrl) = CreateWindowExW(
        ex_style,
        class,
        PCWSTR(wtext.as_ptr()),
        WS_CHILD | WS_VISIBLE | style,
        x,
        y,
        w,
        h,
        parent,
        windows::Win32::UI::WindowsAndMessaging::HMENU(id as isize as *mut _),
        hinst,
        None,
    ) {
        let _ = SendMessageW(ctrl, WM_SETFONT, WPARAM(font_lparam.0 as usize), LPARAM(1));
    }
}

unsafe extern "system" fn dialog_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
            let font = GetStockObject(DEFAULT_GUI_FONT);
            let font_lp = LPARAM(font.0 as isize);

            add_child(
                hwnd,
                hinst,
                WC_STATICW,
                &format!("{PLUGIN_NAME} v{PLUGIN_VERSION}   |   GitHub: {GITHUB_REPO}"),
                WINDOW_STYLE(0),
                WINDOW_EX_STYLE(0),
                20,
                16,
                445,
                22,
                0,
                font_lp,
            );
            add_child(
                hwnd,
                hinst,
                w!("Button"),
                "Force GPU Hardware Acceleration (--ignore-gpu-blocklist)",
                WINDOW_STYLE(BS_AUTOCHECKBOX as u32) | WS_TABSTOP | WS_GROUP,
                WINDOW_EX_STYLE(0),
                20,
                50,
                445,
                24,
                IDC_FORCE_GPU,
                font_lp,
            );
            add_child(
                hwnd,
                hinst,
                w!("Button"),
                "Disable Background Throttling & Occlusion Sleep",
                WINDOW_STYLE(BS_AUTOCHECKBOX as u32) | WS_TABSTOP,
                WINDOW_EX_STYLE(0),
                20,
                82,
                445,
                24,
                IDC_DISABLE_BG,
                font_lp,
            );
            add_child(
                hwnd,
                hinst,
                w!("Button"),
                "Allow Media & Audio Autoplay Without Click",
                WINDOW_STYLE(BS_AUTOCHECKBOX as u32) | WS_TABSTOP,
                WINDOW_EX_STYLE(0),
                20,
                114,
                445,
                24,
                IDC_AUTOPLAY,
                font_lp,
            );
            add_child(
                hwnd,
                hinst,
                WC_STATICW,
                "Extra Chromium / WebView2 Flags (optional):",
                WINDOW_STYLE(0),
                WINDOW_EX_STYLE(0),
                20,
                150,
                445,
                20,
                0,
                font_lp,
            );
            add_child(
                hwnd,
                hinst,
                w!("Edit"),
                "",
                WS_BORDER | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                WINDOW_EX_STYLE(0),
                20,
                174,
                445,
                26,
                IDC_EXTRA_ARGS,
                font_lp,
            );
            add_child(
                hwnd,
                hinst,
                WC_STATICW,
                "Note: WebView2 flag changes take effect after restarting Streamlabs Desktop.",
                WINDOW_STYLE(0),
                WINDOW_EX_STYLE(0),
                20,
                210,
                445,
                20,
                0,
                font_lp,
            );

            add_child(
                hwnd,
                hinst,
                w!("Button"),
                "Save Settings",
                WINDOW_STYLE(BS_PUSHBUTTON as u32) | WS_TABSTOP,
                WINDOW_EX_STYLE(0),
                20,
                244,
                138,
                32,
                IDC_BTN_SAVE,
                font_lp,
            );
            add_child(
                hwnd,
                hinst,
                w!("Button"),
                "Reset to Defaults",
                WINDOW_STYLE(BS_PUSHBUTTON as u32) | WS_TABSTOP,
                WINDOW_EX_STYLE(0),
                172,
                244,
                138,
                32,
                IDC_BTN_RESET,
                font_lp,
            );
            add_child(
                hwnd,
                hinst,
                w!("Button"),
                "Clear Browser Cache",
                WINDOW_STYLE(BS_PUSHBUTTON as u32) | WS_TABSTOP,
                WINDOW_EX_STYLE(0),
                324,
                244,
                141,
                32,
                IDC_BTN_CLEAR_CACHE,
                font_lp,
            );

            add_child(
                hwnd,
                hinst,
                w!("Button"),
                "Check for Updates",
                WINDOW_STYLE(BS_PUSHBUTTON as u32) | WS_TABSTOP,
                WINDOW_EX_STYLE(0),
                20,
                288,
                138,
                32,
                IDC_BTN_CHECK_UPDATE,
                font_lp,
            );
            add_child(
                hwnd,
                hinst,
                w!("Button"),
                "Open Data Folder",
                WINDOW_STYLE(BS_PUSHBUTTON as u32) | WS_TABSTOP,
                WINDOW_EX_STYLE(0),
                172,
                288,
                138,
                32,
                IDC_BTN_OPEN_DIR,
                font_lp,
            );
            add_child(
                hwnd,
                hinst,
                w!("Button"),
                "Open GitHub",
                WINDOW_STYLE(BS_PUSHBUTTON as u32) | WS_TABSTOP,
                WINDOW_EX_STYLE(0),
                324,
                288,
                141,
                32,
                IDC_BTN_OPEN_GITHUB,
                font_lp,
            );

            add_child(
                hwnd,
                hinst,
                WC_STATICW,
                "Ready.",
                WINDOW_STYLE(0),
                WINDOW_EX_STYLE(0),
                20,
                336,
                445,
                32,
                IDC_STATUS_LABEL,
                font_lp,
            );

            let current = load_global_settings();
            apply_settings_to_controls(hwnd, &current);
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as i32;
            match id {
                IDC_BTN_SAVE => {
                    let s = read_settings_from_controls(hwnd);
                    match save_global_settings(&s) {
                        Ok(()) => set_ctrl_text(
                            hwnd,
                            IDC_STATUS_LABEL,
                            "Settings saved. Restart Streamlabs Desktop to apply flag changes.",
                        ),
                        Err(e) => set_ctrl_text(hwnd, IDC_STATUS_LABEL, &e),
                    }
                }
                IDC_BTN_RESET => match reset_global_settings() {
                    Ok(defaults) => {
                        apply_settings_to_controls(hwnd, &defaults);
                        set_ctrl_text(
                            hwnd,
                            IDC_STATUS_LABEL,
                            "All settings reset to recommended defaults.",
                        );
                    }
                    Err(e) => set_ctrl_text(hwnd, IDC_STATUS_LABEL, &e),
                },
                IDC_BTN_CLEAR_CACHE => match clear_webview2_cache() {
                    Ok(count) => set_ctrl_text(
                        hwnd,
                        IDC_STATUS_LABEL,
                        &format!("Cleared {count} cache entries. Restart Streamlabs if any were locked."),
                    ),
                    Err(e) => set_ctrl_text(hwnd, IDC_STATUS_LABEL, &e),
                },
                IDC_BTN_CHECK_UPDATE => {
                    set_ctrl_text(hwnd, IDC_STATUS_LABEL, "Checking GitHub for updates...");
                    let hwnd_raw = hwnd.0 as usize;
                    std::thread::spawn(move || {
                        let res = check_for_updates();
                        let boxed = Box::into_raw(Box::new(res));
                        if PostMessageW(
                            HWND(hwnd_raw as *mut _),
                            WM_APP_UPDATE_RESULT,
                            WPARAM(0),
                            LPARAM(boxed as isize),
                        )
                        .is_err()
                        {
                            drop(Box::from_raw(boxed));
                        }
                    });
                }
                IDC_BTN_OPEN_DIR => {
                    let dir = data_dir_path();
                    let _ = std::fs::create_dir_all(&dir);
                    open_url_or_path(&dir.to_string_lossy());
                }
                IDC_BTN_OPEN_GITHUB => open_url_or_path(GITHUB_REPO_URL),
                _ => {}
            }
            LRESULT(0)
        }
        WM_APP_UPDATE_RESULT => {
            if lparam.0 != 0 {
                let res = Box::from_raw(lparam.0 as *mut UpdateCheckResult);
                match *res {
                    UpdateCheckResult::UpToDate {
                        current_version,
                        latest_version,
                    } => {
                        set_ctrl_text(
                            hwnd,
                            IDC_STATUS_LABEL,
                            &format!(
                                "You are up to date (installed v{current_version}, latest v{latest_version})."
                            ),
                        );
                    }
                    UpdateCheckResult::UpdateAvailable {
                        current_version,
                        latest_version,
                        url,
                    } => {
                        set_ctrl_text(
                            hwnd,
                            IDC_STATUS_LABEL,
                            &format!("Update available: v{current_version} -> v{latest_version}"),
                        );
                        let msg_w = to_wide(&format!(
                            "A new version of {PLUGIN_NAME} is available!\n\nInstalled: v{current_version}\nLatest: v{latest_version}\n\nOpen the GitHub download page now?"
                        ));
                        let cap_w = to_wide("Better Alerts - Update Available");
                        let choice = MessageBoxW(
                            hwnd,
                            PCWSTR(msg_w.as_ptr()),
                            PCWSTR(cap_w.as_ptr()),
                            MB_YESNO | MB_ICONINFORMATION,
                        );
                        if choice == IDYES {
                            open_url_or_path(&url);
                        }
                    }
                    UpdateCheckResult::Error(err) => {
                        set_ctrl_text(
                            hwnd,
                            IDC_STATUS_LABEL,
                            &format!("Update check failed: {err}"),
                        );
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
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
