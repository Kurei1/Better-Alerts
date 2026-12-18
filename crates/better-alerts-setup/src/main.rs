#![windows_subsystem = "windows"]

use std::borrow::Cow;
use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use alert_engine_core::backend_loader::backends_root_dir;
use alert_engine_core::plugin_settings::{
    app_root_dir, backend_dir_path_for, check_for_updates, choose_initial_host_app,
    cleanup_old_temp_installers, download_and_verify_update_installer, load_global_settings_for,
    load_setup_state, register_install_member, save_global_settings_for, save_setup_state,
    settings_file_path_for, HostApp, SetupStatePref, UpdateCheckResult, GITHUB_REPO,
    GITHUB_REPO_URL, PLUGIN_NAME, PLUGIN_VERSION, SUPPORT_DEV_URL,
};
use alert_engine_core::slobs_ui_patcher::{
    ensure_streamlabs_ui_patched, restore_streamlabs_ui, PatchStatus,
};
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, COLORREF, ERROR_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT,
    MAX_PATH, RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, Ellipse,
    EndPaint, FillRect, GetStockObject, InvalidateRect, RoundRect, SelectObject, SetBkColor,
    SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
    DEFAULT_PITCH, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE,
    DT_VCENTER, DT_WORDBREAK, FF_DONTCARE, FW_BOLD, FW_NORMAL, FW_SEMIBOLD, HBRUSH, HDC, HFONT,
    NULL_BRUSH, OUT_TT_PRECIS, PAINTSTRUCT, PS_SOLID, TRANSPARENT,
};
use windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER,
    HKEY_LOCAL_MACHINE, KEY_READ, REG_VALUE_TYPE,
};
use windows::Win32::System::Threading::{
    CreateMutexW, OpenProcess, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
};
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_SELECTED};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::Shell::{
    SHBrowseForFolderW, SHGetPathFromIDListW, ShellExecuteW, BIF_NEWDIALOGSTYLE,
    BIF_RETURNONLYFSDIRS, BROWSEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CallWindowProcW, CreateIconFromResourceEx, CreateWindowExW,
    DefWindowProcW, DestroyIcon, DestroyWindow, DispatchMessageW, DrawIconEx, FindWindowW,
    GetClientRect, GetDlgItem, GetMessageW, GetSystemMetrics, GetWindowLongPtrW,
    GetWindowTextLengthW, GetWindowTextW, IsIconic, LoadCursorW, MessageBoxW, PostMessageW,
    PostQuitMessage, RegisterClassExW, SendMessageW, SetCursor, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowTextW, ShowWindow, TranslateMessage, UnregisterClassW, ASFW_ANY,
    BS_OWNERDRAW, CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW, DI_NORMAL, ES_AUTOHSCROLL, GWLP_USERDATA,
    GWLP_WNDPROC, HICON, HMENU, ICON_BIG, ICON_SMALL, IDC_ARROW, IDC_HAND, IDYES, LR_DEFAULTCOLOR,
    MESSAGEBOX_RESULT, MESSAGEBOX_STYLE, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION,
    MB_ICONWARNING, MB_OK, MB_YESNO, MSG, SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_RESTORE, SW_SHOW,
    SW_SHOWNORMAL, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_CLOSE, WM_COMMAND, WM_CREATE,
    WM_CTLCOLOREDIT, WM_DESTROY, WM_DRAWITEM, WM_MOUSEMOVE, WM_NCDESTROY, WM_PAINT, WM_SETFONT,
    WM_SETICON, WM_SETCURSOR, WNDCLASSEXW, WNDPROC, WS_CAPTION, WS_CHILD, WS_EX_CONTROLPARENT,
    WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

const ICON_PNG_BYTES: &[u8] = include_bytes!("../../../assets/better-alerts-64.png");
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
static ORIG_BTN_PROC: AtomicUsize = AtomicUsize::new(0);
static SETUP_MUTEX: AtomicUsize = AtomicUsize::new(0);

#[cfg(feature = "embed-payload")]
const HOST_DLL_BYTES: &[u8] = include_bytes!("../../../target/release/alert_engine_host.dll");
#[cfg(feature = "embed-payload")]
const WV2_DLL_BYTES: &[u8] = include_bytes!("../../../target/release/backend_webview2_gpu.dll");

const WEBVIEW2_RUNTIME_URL: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";
const WM_APP_UPDATE_RESULT: u32 = WM_APP + 30;
const WM_APP_DOWNLOAD_RESULT: u32 = WM_APP + 31;

const IDC_PATH_EDIT: i32 = 101;
const IDC_BTN_BROWSE: i32 = 102;
const IDC_MODE_SLOBS: i32 = 110;
const IDC_MODE_OBS: i32 = 111;
const IDC_BTN_INSTALL: i32 = 201;
const IDC_BTN_UNINSTALL: i32 = 202;
const IDC_BTN_UPDATE: i32 = 203;
const IDC_BTN_GITHUB: i32 = 204;
const IDC_BTN_SUPPORT: i32 = 205;
const IDC_CHK_LAUNCH_AFTER: i32 = 206;
const IDC_CHK_CLOSE_AFTER: i32 = 207;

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
const COL_DANGER_BG: COLORREF = rgb(62, 24, 34);
const COL_DANGER_PRESSED: COLORREF = rgb(88, 32, 47);
const COL_DANGER_BORDER: COLORREF = rgb(148, 56, 76);
const COL_DANGER_TEXT: COLORREF = rgb(255, 198, 210);
const COL_AMBER: COLORREF = rgb(250, 204, 21);
const COL_ROSE: COLORREF = rgb(251, 113, 133);
const COL_TEXT: COLORREF = rgb(235, 244, 249);
const COL_MUTED: COLORREF = rgb(143, 167, 181);

#[derive(Clone, Copy)]
enum DotColor {
    Mint,
    Amber,
    Rose,
    Muted,
}

impl DotColor {
    fn colorref(self) -> COLORREF {
        match self {
            DotColor::Mint => COL_MINT,
            DotColor::Amber => COL_AMBER,
            DotColor::Rose => COL_ROSE,
            DotColor::Muted => COL_MUTED,
        }
    }
}

struct StatusRow {
    label: &'static str,
    value: String,
    dot: DotColor,
}

struct SetupState {
    mode: HostApp,
    slobs_path: String,
    obs_path: String,
    slobs_installed: bool,
    obs_installed: bool,
    launch_after_install: bool,
    close_after_install: bool,
    member_registered: bool,
    update_available: Option<(String, String, Option<String>, Option<String>)>,
    downloading_update: bool,
    rows: Vec<StatusRow>,
    footer_text: String,
    footer_tone: DotColor,
    hicon: HICON,
    font_title: HFONT,
    font_bold: HFONT,
    font_body: HFONT,
    font_small: HFONT,
    bg_brush: HBRUSH,
    edit_brush: HBRUSH,
}

impl SetupState {
    fn new(hicon: HICON) -> Self {
        let pref = load_setup_state();

        let slobs_path = pref
            .streamlabs_dir
            .as_deref()
            .filter(|s| is_valid_app_dir(HostApp::Streamlabs, Path::new(s)))
            .map(ToOwned::to_owned)
            .or_else(|| detect_streamlabs_dir().map(|p| p.to_string_lossy().into_owned()))
            .unwrap_or_else(|| r"C:\Program Files\Streamlabs OBS".to_string());

        let obs_path = pref
            .obs_dir
            .as_deref()
            .filter(|s| is_valid_app_dir(HostApp::Obs, Path::new(s)))
            .map(ToOwned::to_owned)
            .or_else(|| detect_obs_dir().map(|p| p.to_string_lossy().into_owned()))
            .unwrap_or_else(|| r"C:\Program Files\obs-studio".to_string());

        let slobs_installed = is_app_plugin_installed(HostApp::Streamlabs, Path::new(&slobs_path));
        let obs_installed = is_app_plugin_installed(HostApp::Obs, Path::new(&obs_path));
        let mode = choose_initial_host_app(slobs_installed, obs_installed, pref.last_mode);

        let mut s = Self {
            mode,
            slobs_path,
            obs_path,
            slobs_installed,
            obs_installed,
            launch_after_install: pref.open_app_after_install,
            close_after_install: pref.close_setup_after_install,
            member_registered: pref.member_registered,
            update_available: None,
            downloading_update: false,
            rows: Vec::new(),
            footer_text: format!(
                "Target: {}  •  GitHub: {GITHUB_REPO}",
                mode.display_name()
            ),
            footer_tone: DotColor::Muted,
            hicon,
            font_title: make_font(20, FW_BOLD.0 as i32),
            font_bold: make_font(14, FW_SEMIBOLD.0 as i32),
            font_body: make_font(14, FW_NORMAL.0 as i32),
            font_small: make_font(12, FW_NORMAL.0 as i32),
            bg_brush: unsafe { CreateSolidBrush(COL_BG) },
            edit_brush: unsafe { CreateSolidBrush(COL_INPUT_BG) },
        };
        s.refresh_rows();
        s
    }

    fn active_path(&self) -> &str {
        match self.mode {
            HostApp::Streamlabs => &self.slobs_path,
            HostApp::Obs => &self.obs_path,
        }
    }

    fn set_active_path(&mut self, path: String) {
        match self.mode {
            HostApp::Streamlabs => self.slobs_path = path,
            HostApp::Obs => self.obs_path = path,
        }
    }

    fn persist_pref(&self) {
        let pref = SetupStatePref {
            last_mode: Some(self.mode),
            streamlabs_dir: Some(self.slobs_path.clone()),
            obs_dir: Some(self.obs_path.clone()),
            open_app_after_install: self.launch_after_install,
            close_setup_after_install: self.close_after_install,
            member_registered: self.member_registered,
        };
        let _ = save_setup_state(&pref);
    }

    fn refresh_rows(&mut self) {
        self.slobs_installed =
            is_app_plugin_installed(HostApp::Streamlabs, Path::new(self.slobs_path.trim()));
        self.obs_installed = is_app_plugin_installed(HostApp::Obs, Path::new(self.obs_path.trim()));

        let app = self.mode;
        let app_dir = PathBuf::from(self.active_path().trim());
        let valid_dir = is_valid_app_dir(app, &app_dir);
        let host_installed = valid_dir && host_plugin_path(app, &app_dir).is_file();

        let new_backend = backend_dir_path_for(app)
            .join("backend_webview2_gpu.dll")
            .is_file();
        let legacy_backend = app == HostApp::Streamlabs
            && backends_root_dir()
                .join("webview2-gpu")
                .join("backend_webview2_gpu.dll")
                .is_file();
        let wv2_installed = new_backend || legacy_backend;
        let wv2_runtime = detect_webview2_version();
        let running = find_running_pids_for(app).len();

        let hook_row = match app {
            HostApp::Streamlabs => {
                let force_flag = valid_dir && app_dir.join("force-local-bundles").is_file();
                let backup_exists = valid_dir && app_dir.join("resources").join("app.asar.bak").is_file();
                StatusRow {
                    label: "Streamlabs UI Hook",
                    value: if force_flag && backup_exists {
                        "Patched (clean backup saved)".into()
                    } else if force_flag {
                        "Marker present".into()
                    } else {
                        "Not patched yet".into()
                    },
                    dot: if force_flag { DotColor::Mint } else { DotColor::Muted },
                }
            }
            HostApp::Obs => StatusRow {
                label: "OBS Integration",
                value: "Native plugin (no UI patch needed)".into(),
                dot: DotColor::Mint,
            },
        };

        let settings_path_short = match app {
            HostApp::Streamlabs => r"better-alerts\streamlabs\settings.json",
            HostApp::Obs => r"better-alerts\obs\settings.json",
        };
        let _ = settings_file_path_for(app);

        self.rows = vec![
            StatusRow {
                label: match app {
                    HostApp::Streamlabs => "Streamlabs Folder",
                    HostApp::Obs => "OBS Studio Folder",
                },
                value: if valid_dir {
                    "Valid installation detected".into()
                } else {
                    "Not found — click Browse...".into()
                },
                dot: if valid_dir { DotColor::Mint } else { DotColor::Rose },
            },
            StatusRow {
                label: "Host Plugin DLL",
                value: if host_installed { "Installed" } else { "Not installed" }.into(),
                dot: if host_installed { DotColor::Mint } else { DotColor::Muted },
            },
            StatusRow {
                label: "WebView2 Backend",
                value: if wv2_installed { "Installed" } else { "Not installed" }.into(),
                dot: if wv2_installed { DotColor::Mint } else { DotColor::Muted },
            },
            hook_row,
            StatusRow {
                label: "Settings Profile",
                value: settings_path_short.into(),
                dot: DotColor::Mint,
            },
            StatusRow {
                label: "Edge WebView2 & App",
                value: match (wv2_runtime, running) {
                    (Some(v), 0) => format!("WebView2 v{v}  •  App closed"),
                    (Some(v), n) => format!("WebView2 v{v}  •  {n} running"),
                    (None, _) => "WebView2 Runtime missing".into(),
                },
                dot: if detect_webview2_version().is_none() {
                    DotColor::Rose
                } else if running > 0 {
                    DotColor::Amber
                } else {
                    DotColor::Mint
                },
            },
        ];
    }
}

impl Drop for SetupState {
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

fn release_single_instance_mutex() {
    let raw = SETUP_MUTEX.swap(0, Ordering::AcqRel);
    if raw != 0 {
        unsafe {
            let _ = CloseHandle(windows::Win32::Foundation::HANDLE(raw as *mut _));
        }
    }
}

fn launch_downloaded_installer(exe_path: &Path) {
    release_single_instance_mutex();
    let exe_w = to_wide(&exe_path.to_string_lossy());
    let args_w = w!("--from-updater");
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let _ = ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(exe_w.as_ptr()),
            args_w,
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

fn start_setup_update_download(
    hwnd: HWND,
    state: &mut SetupState,
    ver: String,
    html_url: String,
    installer_url: Option<String>,
    sha256_url: Option<String>,
) {
    if state.downloading_update {
        return;
    }
    let (Some(inst_u), Some(sha_u)) = (installer_url, sha256_url) else {
        let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
        open_url(&html_url);
        let _ = unsafe { DestroyWindow(hwnd) };
        return;
    };
    state.downloading_update = true;
    state.footer_text = format!("Downloading & verifying Better Alerts v{ver}...");
    state.footer_tone = DotColor::Amber;
    unsafe { repaint_all(hwnd, state); }
    if let Ok(btn) = unsafe { GetDlgItem(hwnd, IDC_BTN_UPDATE) } {
        let _ = unsafe { InvalidateRect(btn, None, false) };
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

fn main() {
    let from_updater = std::env::args().any(|a| a == "--from-updater");
    unsafe {
        let mut handle_opt = None;
        let max_attempts = if from_updater { 12 } else { 1 };
        for attempt in 0..max_attempts {
            let mutex_res = CreateMutexW(None, false, w!("Local\\BetterAlertsSetupSingleInstance"));
            let already_exists = GetLastError() == ERROR_ALREADY_EXISTS;
            if !already_exists {
                if let Ok(h) = mutex_res {
                    handle_opt = Some(h);
                }
                break;
            }
            if let Ok(h) = mutex_res {
                let _ = CloseHandle(h);
            }
            if attempt + 1 < max_attempts {
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        }

        let Some(handle) = handle_opt else {
            if let Ok(existing) = FindWindowW(w!("BetterAlertsSetupDarkWindow"), PCWSTR::null()) {
                if !existing.0.is_null() {
                    if IsIconic(existing).as_bool() {
                        let _ = ShowWindow(existing, SW_RESTORE);
                    } else {
                        let _ = ShowWindow(existing, SW_SHOW);
                    }
                    let _ = SetForegroundWindow(existing);
                }
            }
            return;
        };

        SETUP_MUTEX.store(handle.0 as usize, Ordering::Release);
        cleanup_old_temp_installers();

        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        run_setup_window();
        CoUninitialize();

        release_single_instance_mutex();
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wide_buf_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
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

fn open_url(url: &str) {
    let w = to_wide(url);
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let _ = ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

fn launch_target_app(app: HostApp, app_dir: &Path) {
    let (exe_path, work_dir) = match app {
        HostApp::Streamlabs => (app_dir.join("Streamlabs OBS.exe"), app_dir.to_path_buf()),
        HostApp::Obs => {
            let bin_dir = app_dir.join("bin").join("64bit");
            (bin_dir.join("obs64.exe"), bin_dir)
        }
    };
    if !exe_path.is_file() {
        return;
    }
    let w_exe = to_wide(&exe_path.to_string_lossy());
    let w_dir = to_wide(&work_dir.to_string_lossy());
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let _ = ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(w_exe.as_ptr()),
            PCWSTR::null(),
            PCWSTR(w_dir.as_ptr()),
            SW_SHOWNORMAL,
        );
    }
}

fn msg_box(hwnd: HWND, title: &str, text: &str, flags: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let w_title = to_wide(title);
    let w_text = to_wide(text);
    unsafe { MessageBoxW(hwnd, PCWSTR(w_text.as_ptr()), PCWSTR(w_title.as_ptr()), flags) }
}

fn host_plugin_path(app: HostApp, root: &Path) -> PathBuf {
    match app {
        HostApp::Streamlabs => root
            .join("resources")
            .join("app.asar.unpacked")
            .join("node_modules")
            .join("obs-studio-node")
            .join("obs-plugins")
            .join("64bit")
            .join("alert-engine-host.dll"),
        HostApp::Obs => root
            .join("obs-plugins")
            .join("64bit")
            .join("alert-engine-host.dll"),
    }
}

fn is_valid_app_dir(app: HostApp, dir: &Path) -> bool {
    match app {
        HostApp::Streamlabs => {
            dir.join("resources").join("app.asar").is_file()
                || dir.join("Streamlabs OBS.exe").is_file()
        }
        HostApp::Obs => {
            dir.join("bin").join("64bit").join("obs64.exe").is_file()
                || dir.join("obs-plugins").join("64bit").is_dir()
        }
    }
}

fn is_app_plugin_installed(app: HostApp, dir: &Path) -> bool {
    is_valid_app_dir(app, dir) && host_plugin_path(app, dir).is_file()
}

fn reg_read_sz(root: HKEY, subkey: &str, value_name: &str) -> Option<String> {
    let w_sub = to_wide(subkey);
    let mut hkey = HKEY::default();
    if unsafe { RegOpenKeyExW(root, PCWSTR(w_sub.as_ptr()), 0, KEY_READ, &mut hkey) }.is_err() {
        return None;
    }

    let w_val = to_wide(value_name);
    let mut val_type = REG_VALUE_TYPE(0);
    let mut size: u32 = 0;
    let q1 = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(w_val.as_ptr()),
            None,
            Some(&mut val_type),
            None,
            Some(&mut size),
        )
    };
    if q1.is_err() || size < 2 {
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        return None;
    }

    let mut buf = vec![0u8; size as usize];
    let q2 = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(w_val.as_ptr()),
            None,
            Some(&mut val_type),
            Some(buf.as_mut_ptr()),
            Some(&mut size),
        )
    };
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    if q2.is_err() {
        return None;
    }

    let u16s: Vec<u16> = buf[..size as usize]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let s = wide_buf_to_string(&u16s).trim().to_string();
    if s.is_empty() { None } else { Some(s) }
}

fn find_in_uninstall_reg(app: HostApp, needle: &str, root: HKEY, parent_subkey: &str) -> Option<PathBuf> {
    let w_parent = to_wide(parent_subkey);
    let mut hkey = HKEY::default();
    if unsafe { RegOpenKeyExW(root, PCWSTR(w_parent.as_ptr()), 0, KEY_READ, &mut hkey) }.is_err() {
        return None;
    }

    let mut idx = 0u32;
    let mut name_buf = vec![0u16; 256];
    let mut found: Option<PathBuf> = None;

    loop {
        let mut name_len = name_buf.len() as u32;
        let res = unsafe {
            RegEnumKeyExW(
                hkey,
                idx,
                PWSTR(name_buf.as_mut_ptr()),
                &mut name_len,
                None,
                PWSTR::null(),
                None,
                None,
            )
        };
        if res.is_err() {
            break;
        }
        idx += 1;
        let child_name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
        let full_subkey = format!("{parent_subkey}\\{child_name}");
        if let Some(disp) = reg_read_sz(root, &full_subkey, "DisplayName") {
            if disp.to_ascii_lowercase().contains(needle) {
                if let Some(loc) = reg_read_sz(root, &full_subkey, "InstallLocation") {
                    let p = PathBuf::from(loc.trim_matches('"'));
                    if is_valid_app_dir(app, &p) {
                        found = Some(p);
                        break;
                    }
                }
            }
        }
    }

    unsafe {
        let _ = RegCloseKey(hkey);
    }
    found
}

fn detect_streamlabs_dir() -> Option<PathBuf> {
    let mut candidates = vec![
        PathBuf::from(r"C:\Program Files\Streamlabs OBS"),
        PathBuf::from(r"C:\Program Files (x86)\Streamlabs OBS"),
    ];
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        candidates.push(PathBuf::from(&local).join("Programs").join("Streamlabs OBS"));
        candidates.push(PathBuf::from(&local).join("Streamlabs OBS"));
    }
    if let Ok(pf) = std::env::var("ProgramFiles") {
        candidates.push(PathBuf::from(pf).join("Streamlabs OBS"));
    }
    for cand in candidates {
        if is_valid_app_dir(HostApp::Streamlabs, &cand) {
            return Some(cand);
        }
    }

    for (root, sub) in [
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"),
        (HKEY_CURRENT_USER, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
    ] {
        if let Some(p) = find_in_uninstall_reg(HostApp::Streamlabs, "streamlabs", root, sub) {
            return Some(p);
        }
    }
    None
}

fn detect_obs_dir() -> Option<PathBuf> {
    let mut candidates = vec![
        PathBuf::from(r"C:\Program Files\obs-studio"),
        PathBuf::from(r"C:\Program Files (x86)\obs-studio"),
    ];
    if let Ok(pf) = std::env::var("ProgramFiles") {
        candidates.push(PathBuf::from(pf).join("obs-studio"));
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        candidates.push(PathBuf::from(&local).join("Programs").join("obs-studio"));
    }
    for cand in candidates {
        if is_valid_app_dir(HostApp::Obs, &cand) {
            return Some(cand);
        }
    }

    for (root, sub) in [
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"),
        (HKEY_CURRENT_USER, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
    ] {
        if let Some(p) = find_in_uninstall_reg(HostApp::Obs, "obs studio", root, sub) {
            return Some(p);
        }
    }
    None
}

fn detect_webview2_version() -> Option<String> {
    for (root, sub) in [
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
        ),
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
        ),
        (
            HKEY_CURRENT_USER,
            r"Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
        ),
    ] {
        if let Some(pv) = reg_read_sz(root, sub, "pv") {
            return Some(pv);
        }
    }
    None
}

fn query_process_image_lower(pid: u32) -> Option<String> {
    unsafe {
        let Ok(hproc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return None;
        };
        let mut pbuf = vec![0u16; 1024];
        let mut plen = pbuf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            hproc,
            PROCESS_NAME_WIN32,
            PWSTR(pbuf.as_mut_ptr()),
            &mut plen,
        )
        .is_ok();
        let _ = CloseHandle(hproc);
        if ok {
            Some(String::from_utf16_lossy(&pbuf[..plen as usize]).to_ascii_lowercase())
        } else {
            None
        }
    }
}

fn find_running_pids_for(app: HostApp) -> Vec<u32> {
    let mut pids = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return pids;
        };
        let mut pe = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut pe).is_ok() {
            loop {
                let exe = wide_buf_to_string(&pe.szExeFile).to_ascii_lowercase();
                match app {
                    HostApp::Streamlabs => {
                        if exe == "streamlabs obs.exe" || exe == "streamlabs desktop.exe" {
                            pids.push(pe.th32ProcessID);
                        } else if exe == "obs64.exe"
                            && query_process_image_lower(pe.th32ProcessID)
                                .is_some_and(|p| p.contains("streamlabs"))
                        {
                            pids.push(pe.th32ProcessID);
                        }
                    }
                    HostApp::Obs => {
                        if (exe == "obs64.exe" || exe == "obs32.exe")
                            && query_process_image_lower(pe.th32ProcessID)
                                .is_some_and(|p| !p.contains("streamlabs"))
                        {
                            pids.push(pe.th32ProcessID);
                        }
                    }
                }
                if Process32NextW(snap, &mut pe).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    pids
}

fn ensure_target_app_closed(hwnd: HWND, app: HostApp) -> Result<(), String> {
    let pids = find_running_pids_for(app);
    if pids.is_empty() {
        return Ok(());
    }

    let app_name = app.display_name();
    let choice = msg_box(
        hwnd,
        &format!("Better Alerts - Close {app_name}?"),
        &format!(
            "{app_name} is currently running and locks the plugin files.\n\nClose {app_name} now to continue?"
        ),
        MB_YESNO | MB_ICONQUESTION,
    );
    if choice != IDYES {
        return Err(format!("Cancelled while {app_name} was running."));
    }

    for pid in pids {
        unsafe {
            if let Ok(hproc) = OpenProcess(PROCESS_TERMINATE, false, pid) {
                let _ = TerminateProcess(hproc, 0);
                let _ = WaitForSingleObject(hproc, 3000);
                let _ = CloseHandle(hproc);
            }
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(400));
    Ok(())
}

fn load_payload_dlls() -> Result<(Cow<'static, [u8]>, Cow<'static, [u8]>), String> {
    #[cfg(feature = "embed-payload")]
    {
        Ok((Cow::Borrowed(HOST_DLL_BYTES), Cow::Borrowed(WV2_DLL_BYTES)))
    }
    #[cfg(not(feature = "embed-payload"))]
    {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("."));
        let host = fs::read(exe_dir.join("alert_engine_host.dll"))
            .map_err(|e| format!("Missing alert_engine_host.dll next to setup exe: {e}"))?;
        let wv2 = fs::read(exe_dir.join("backend_webview2_gpu.dll"))
            .map_err(|e| format!("Missing backend_webview2_gpu.dll next to setup exe: {e}"))?;
        Ok((Cow::Owned(host), Cow::Owned(wv2)))
    }
}

fn browse_folder(hwnd: HWND, app: HostApp) -> Option<PathBuf> {
    let title = to_wide(&format!("Select your {} installation folder", app.display_name()));
    let mut display_name = vec![0u16; MAX_PATH as usize];
    let mut bi = BROWSEINFOW {
        hwndOwner: hwnd,
        pszDisplayName: PWSTR(display_name.as_mut_ptr()),
        lpszTitle: PCWSTR(title.as_ptr()),
        ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE,
        ..Default::default()
    };

    unsafe {
        let pidl = SHBrowseForFolderW(&mut bi);
        if pidl.is_null() {
            return None;
        }
        let mut path_buf = [0u16; MAX_PATH as usize];
        let ok = SHGetPathFromIDListW(pidl, &mut path_buf).as_bool();
        CoTaskMemFree(Some(pidl as *const _));
        if ok {
            Some(PathBuf::from(wide_buf_to_string(&path_buf)))
        } else {
            None
        }
    }
}

fn perform_install(hwnd: HWND, state: &mut SetupState) -> Result<String, String> {
    let app = state.mode;
    let entered = get_ctrl_text(hwnd, IDC_PATH_EDIT).trim().to_string();
    state.set_active_path(entered.clone());
    let app_dir = PathBuf::from(&entered);
    if !is_valid_app_dir(app, &app_dir) {
        return Err(format!(
            "Please select a valid {} installation folder.",
            app.display_name()
        ));
    }

    if detect_webview2_version().is_none() {
        let open = msg_box(
            hwnd,
            "Edge WebView2 Runtime Missing",
            "Microsoft Edge WebView2 Runtime was not detected on this PC.\n\nBetter Alerts needs WebView2 Runtime to render alerts.\nOpen Microsoft's official download page now?",
            MB_YESNO | MB_ICONWARNING,
        );
        if open == IDYES {
            open_url(WEBVIEW2_RUNTIME_URL);
        }
    }

    ensure_target_app_closed(hwnd, app)?;

    let reg_handle = if !state.member_registered {
        Some(std::thread::spawn(register_install_member))
    } else {
        None
    };

    let (host_bytes, wv2_bytes) = load_payload_dlls()?;

    let host_dst = host_plugin_path(app, &app_dir);
    if let Some(parent) = host_dst.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed creating plugin directory {}: {e}", parent.display()))?;
    }
    fs::write(&host_dst, host_bytes.as_ref())
        .map_err(|e| format!("Failed writing {}: {e}", host_dst.display()))?;

    let wv2_dir = backend_dir_path_for(app);
    fs::create_dir_all(&wv2_dir)
        .map_err(|e| format!("Failed creating {}: {e}", wv2_dir.display()))?;
    let wv2_dst = wv2_dir.join("backend_webview2_gpu.dll");
    fs::write(&wv2_dst, wv2_bytes.as_ref())
        .map_err(|e| format!("Failed writing {}: {e}", wv2_dst.display()))?;

    let version_json = format!(
        r#"{{"id":"webview2-gpu","version":"{PLUGIN_VERSION}","display_name":"{PLUGIN_NAME} (WebView2 GPU)"}}"#
    );
    fs::write(wv2_dir.join("version.json"), version_json)
        .map_err(|e| format!("Failed writing version.json: {e}"))?;

    if !settings_file_path_for(app).exists() {
        let defaults = load_global_settings_for(app);
        save_global_settings_for(app, &defaults)?;
    }

    let ui_note = match app {
        HostApp::Streamlabs => match ensure_streamlabs_ui_patched(&host_dst)? {
            PatchStatus::AlreadyPatched => "Streamlabs UI hooks verified.".to_string(),
            PatchStatus::Patched => "Streamlabs UI patched cleanly (backup saved to app.asar.bak).".to_string(),
            PatchStatus::NotStreamlabs => "UI patch skipped (app.asar not found).".to_string(),
        },
        HostApp::Obs => "OBS Studio loads native sources automatically (no UI patch required).".to_string(),
    };

    if let Some(handle) = reg_handle {
        if matches!(handle.join(), Ok(true)) {
            state.member_registered = true;
        }
    }

    state.persist_pref();
    Ok(format!(
        "{PLUGIN_NAME} v{PLUGIN_VERSION} installed for {}!\n\n{ui_note}\n\nSeparate settings saved at:\n{}\n\nOpen {} -> Sources (+) -> Better Alerts.",
        app.display_name(),
        settings_file_path_for(app).display(),
        app.display_name()
    ))
}

fn perform_uninstall(hwnd: HWND, state: &mut SetupState) -> Result<String, String> {
    let app = state.mode;
    let entered = get_ctrl_text(hwnd, IDC_PATH_EDIT).trim().to_string();
    state.set_active_path(entered.clone());
    let app_dir = PathBuf::from(&entered);
    ensure_target_app_closed(hwnd, app)?;

    if is_valid_app_dir(app, &app_dir) {
        if app == HostApp::Streamlabs {
            let asar_path = app_dir.join("resources").join("app.asar");
            let bak_path = app_dir.join("resources").join("app.asar.bak");
            let _ = restore_streamlabs_ui(&asar_path)?;
            if bak_path.is_file() {
                let _ = fs::remove_file(&bak_path);
            }
        }

        let host_dst = host_plugin_path(app, &app_dir);
        if host_dst.is_file() {
            fs::remove_file(&host_dst)
                .map_err(|e| format!("Failed removing {}: {e}", host_dst.display()))?;
        }
    }

    let app_data_dir = app_root_dir(app);
    if app_data_dir.exists() {
        fs::remove_dir_all(&app_data_dir)
            .map_err(|e| format!("Failed removing {}: {e}", app_data_dir.display()))?;
    }

    // Also clean legacy single-target folder if uninstalling Streamlabs.
    if app == HostApp::Streamlabs {
        let legacy_dir = backends_root_dir().join("webview2-gpu");
        if legacy_dir.exists() {
            let _ = fs::remove_dir_all(&legacy_dir);
        }
    }

    state.persist_pref();
    Ok(match app {
        HostApp::Streamlabs => {
            format!("{PLUGIN_NAME} uninstalled from Streamlabs Desktop and original UI restored.")
        }
        HostApp::Obs => format!("{PLUGIN_NAME} uninstalled cleanly from OBS Studio."),
    })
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

fn run_setup_window() {
    let class_name = w!("BetterAlertsSetupDarkWindow");
    unsafe {
        let Ok(hmod) = GetModuleHandleW(None) else {
            return;
        };
        let hinst: HINSTANCE = hmod.into();
        let state = Box::new(SetupState::new(create_embedded_icon()));
        let bg_brush = state.bg_brush;
        let state_ptr = Box::into_raw(state);

        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(setup_wnd_proc),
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

        let w = 580;
        let h = 556;
        let sx = GetSystemMetrics(SM_CXSCREEN);
        let sy = GetSystemMetrics(SM_CYSCREEN);
        let x = ((sx - w) / 2).max(0);
        let y = ((sy - h) / 2).max(0);
        let title = to_wide(&format!("{PLUGIN_NAME} v{PLUGIN_VERSION} — Setup"));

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

        let _ = ShowWindow(hwnd, SW_SHOW);
        spawn_update_check(hwnd, true);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = UnregisterClassW(class_name, hinst);
    }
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
            let prev =
                SetWindowLongPtrW(ctrl, GWLP_WNDPROC, hover_btn_proc as *const () as usize as isize);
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

unsafe fn draw_round_box(hdc: HDC, rect: RECT, radius: i32, fill: COLORREF, border: COLORREF) {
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

#[derive(Clone, Copy)]
enum BtnTone {
    Primary,
    Secondary,
    Danger,
}

unsafe fn draw_mode_tab(
    hdc: HDC,
    rect: RECT,
    active: bool,
    pressed: bool,
    hovered: bool,
    label: &str,
    installed: bool,
    font: HFONT,
    small_font: HFONT,
) {
    let parent_fill = CreateSolidBrush(COL_BG);
    let _ = FillRect(hdc, &rect, parent_fill);
    let _ = DeleteObject(parent_fill);

    let (fill, border, border_w, text_col) = if active {
        (
            if pressed { rgb(24, 48, 60) } else { rgb(20, 40, 52) },
            if hovered { rgb(172, 255, 232) } else { COL_MINT },
            2,
            COL_TEXT,
        )
    } else if hovered {
        (rgb(24, 42, 54), COL_BTN_BORDER, 2, COL_TEXT)
    } else {
        (rgb(13, 25, 34), COL_CARD_BORDER, 1, COL_MUTED)
    };

    draw_round_box_ex(hdc, rect, 12, fill, border, border_w);

    if installed {
        let dot_col = COL_MINT;
        let b = CreateSolidBrush(dot_col);
        let p = CreatePen(PS_SOLID, 1, dot_col);
        let ob = SelectObject(hdc, b);
        let op = SelectObject(hdc, p);
        let cy = (rect.top + rect.bottom) / 2;
        let _ = Ellipse(hdc, rect.left + 14, cy - 4, rect.left + 22, cy + 4);
        SelectObject(hdc, ob);
        SelectObject(hdc, op);
        let _ = DeleteObject(b);
        let _ = DeleteObject(p);

        draw_text_rect(
            hdc,
            label,
            RECT { left: rect.left + 28, top: rect.top, right: rect.right - 72, bottom: rect.bottom },
            font,
            text_col,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        let badge = RECT {
            left: rect.right - 70,
            top: rect.top + 9,
            right: rect.right - 10,
            bottom: rect.bottom - 9,
        };
        draw_round_box(hdc, badge, 9, rgb(16, 52, 46), COL_MINT_DARK);
        draw_text_rect(
            hdc,
            "Installed",
            badge,
            small_font,
            COL_MINT,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
    } else {
        draw_text_rect(
            hdc,
            label,
            rect,
            font,
            text_col,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
    }
}

unsafe fn draw_pill_button(
    hdc: HDC,
    rect: RECT,
    pressed: bool,
    hovered: bool,
    tone: BtnTone,
    label: &str,
    font: HFONT,
    clear_bg: COLORREF,
) {
    let parent_fill = CreateSolidBrush(clear_bg);
    let _ = FillRect(hdc, &rect, parent_fill);
    let _ = DeleteObject(parent_fill);

    let (fill, border, border_w, text_col) = match tone {
        BtnTone::Primary => {
            if pressed {
                (COL_MINT_DARK, COL_MINT, 2, COL_MINT_TEXT)
            } else if hovered {
                (rgb(168, 255, 229), rgb(218, 255, 244), 2, COL_MINT_TEXT)
            } else {
                (COL_MINT, COL_MINT, 1, COL_MINT_TEXT)
            }
        }
        BtnTone::Secondary => {
            if pressed {
                (COL_BTN_PRESSED, COL_MINT, 2, COL_TEXT)
            } else if hovered {
                (rgb(33, 58, 74), COL_MINT, 2, COL_TEXT)
            } else {
                (COL_BTN_BG, COL_BTN_BORDER, 1, COL_TEXT)
            }
        }
        BtnTone::Danger => {
            if pressed {
                (COL_DANGER_PRESSED, COL_ROSE, 2, COL_DANGER_TEXT)
            } else if hovered {
                (rgb(90, 32, 48), COL_ROSE, 2, COL_DANGER_TEXT)
            } else {
                (COL_DANGER_BG, COL_DANGER_BORDER, 1, COL_DANGER_TEXT)
            }
        }
    };

    draw_round_box_ex(hdc, rect, 10, fill, border, border_w);
    draw_text_rect(hdc, label, rect, font, text_col, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
}

unsafe fn draw_support_button(hdc: HDC, rect: RECT, pressed: bool, hovered: bool, font: HFONT) {
    let clear = CreateSolidBrush(COL_BG);
    let _ = FillRect(hdc, &rect, clear);
    let _ = DeleteObject(clear);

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

unsafe fn draw_checkbox_row(
    hdc: HDC,
    rect: RECT,
    hovered: bool,
    checked: bool,
    label: &str,
    font: HFONT,
) {
    let clear = CreateSolidBrush(COL_BG);
    let _ = FillRect(hdc, &rect, clear);
    let _ = DeleteObject(clear);

    let box_rect = RECT {
        left: rect.left + 2,
        top: rect.top + 4,
        right: rect.left + 20,
        bottom: rect.top + 22,
    };
    let (box_fill, box_border, border_w) = if checked {
        (
            if hovered { rgb(168, 255, 229) } else { COL_MINT },
            COL_MINT,
            if hovered { 2 } else { 1 },
        )
    } else if hovered {
        (rgb(20, 38, 50), COL_MINT, 2)
    } else {
        (COL_INPUT_BG, COL_INPUT_BORDER, 1)
    };
    draw_round_box_ex(hdc, box_rect, 5, box_fill, box_border, border_w);

    if checked {
        draw_text_rect(
            hdc,
            "✓",
            box_rect,
            font,
            COL_MINT_TEXT,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
    }

    let text_rect = RECT {
        left: rect.left + 28,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    };
    draw_text_rect(
        hdc,
        label,
        text_rect,
        font,
        if hovered { COL_TEXT } else { COL_MUTED },
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
}

unsafe fn state_from_hwnd<'a>(hwnd: HWND) -> Option<&'a mut SetupState> {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SetupState;
    if ptr.is_null() { None } else { Some(&mut *ptr) }
}

unsafe fn repaint_all(hwnd: HWND, state: &mut SetupState) {
    let path = get_ctrl_text(hwnd, IDC_PATH_EDIT).trim().to_string();
    state.set_active_path(path);
    state.refresh_rows();
    for cid in [
        IDC_MODE_SLOBS,
        IDC_MODE_OBS,
        IDC_CHK_LAUNCH_AFTER,
        IDC_CHK_CLOSE_AFTER,
    ] {
        if let Ok(ctrl) = GetDlgItem(hwnd, cid) {
            let _ = InvalidateRect(ctrl, None, false);
        }
    }
    let area = RECT {
        left: 20,
        top: 118,
        right: 546,
        bottom: 514,
    };
    let _ = InvalidateRect(hwnd, Some(&area), true);
}

unsafe fn switch_mode(hwnd: HWND, state: &mut SetupState, next_mode: HostApp) {
    if state.mode == next_mode {
        return;
    }
    let cur_text = get_ctrl_text(hwnd, IDC_PATH_EDIT).trim().to_string();
    state.set_active_path(cur_text);
    state.mode = next_mode;
    set_ctrl_text(hwnd, IDC_PATH_EDIT, state.active_path());
    state.footer_text = format!(
        "Target: {}  •  GitHub: {GITHUB_REPO}",
        next_mode.display_name()
    );
    state.footer_tone = DotColor::Muted;
    state.persist_pref();
    repaint_all(hwnd, state);
}

unsafe extern "system" fn setup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let cs = &*(lparam.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            let state = &*(cs.lpCreateParams as *const SetupState);
            let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();

            add_ctrl(
                hwnd,
                hinst,
                w!("Button"),
                "Support Dev",
                WINDOW_STYLE(BS_OWNERDRAW as u32) | WS_TABSTOP,
                414,
                18,
                130,
                32,
                IDC_BTN_SUPPORT,
                state.font_bold,
            );

            // Smart Installation Target Selector tabs
            add_ctrl(
                hwnd,
                hinst,
                w!("Button"),
                "Streamlabs Desktop",
                WINDOW_STYLE(BS_OWNERDRAW as u32) | WS_TABSTOP,
                20,
                70,
                258,
                38,
                IDC_MODE_SLOBS,
                state.font_bold,
            );
            add_ctrl(
                hwnd,
                hinst,
                w!("Button"),
                "OBS Studio",
                WINDOW_STYLE(BS_OWNERDRAW as u32) | WS_TABSTOP,
                286,
                70,
                258,
                38,
                IDC_MODE_OBS,
                state.font_bold,
            );

            add_ctrl(
                hwnd,
                hinst,
                w!("Edit"),
                state.active_path(),
                WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                44,
                158,
                390,
                20,
                IDC_PATH_EDIT,
                state.font_body,
            );
            add_ctrl(
                hwnd,
                hinst,
                w!("Button"),
                "Browse...",
                WINDOW_STYLE(BS_OWNERDRAW as u32) | WS_TABSTOP,
                446,
                152,
                84,
                30,
                IDC_BTN_BROWSE,
                state.font_bold,
            );

            add_ctrl(
                hwnd,
                hinst,
                w!("Button"),
                "Install / Repair",
                WINDOW_STYLE(BS_OWNERDRAW as u32) | WS_TABSTOP,
                20,
                398,
                156,
                38,
                IDC_BTN_INSTALL,
                state.font_bold,
            );
            add_ctrl(
                hwnd,
                hinst,
                w!("Button"),
                "Uninstall",
                WINDOW_STYLE(BS_OWNERDRAW as u32) | WS_TABSTOP,
                186,
                398,
                110,
                38,
                IDC_BTN_UNINSTALL,
                state.font_bold,
            );
            add_ctrl(
                hwnd,
                hinst,
                w!("Button"),
                "Check for Updates",
                WINDOW_STYLE(BS_OWNERDRAW as u32) | WS_TABSTOP,
                306,
                398,
                138,
                38,
                IDC_BTN_UPDATE,
                state.font_bold,
            );
            add_ctrl(
                hwnd,
                hinst,
                w!("Button"),
                "GitHub",
                WINDOW_STYLE(BS_OWNERDRAW as u32) | WS_TABSTOP,
                454,
                398,
                90,
                38,
                IDC_BTN_GITHUB,
                state.font_bold,
            );
            add_ctrl(
                hwnd,
                hinst,
                w!("Button"),
                "",
                WINDOW_STYLE(BS_OWNERDRAW as u32) | WS_TABSTOP,
                20,
                446,
                296,
                26,
                IDC_CHK_LAUNCH_AFTER,
                state.font_body,
            );
            add_ctrl(
                hwnd,
                hinst,
                w!("Button"),
                "",
                WINDOW_STYLE(BS_OWNERDRAW as u32) | WS_TABSTOP,
                324,
                446,
                220,
                26,
                IDC_CHK_CLOSE_AFTER,
                state.font_body,
            );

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

                // Header
                if !state.hicon.is_invalid() {
                    let _ = DrawIconEx(hdc, 20, 18, state.hicon, 36, 36, 0, None, DI_NORMAL);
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
                    "Edge WebView2 GPU Alert Source Installer",
                    RECT { left: 66, top: 41, right: 406, bottom: 60 },
                    state.font_small,
                    COL_MUTED,
                    DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
                );

                // Folder Card
                draw_round_box(
                    hdc,
                    RECT { left: 20, top: 120, right: 544, bottom: 194 },
                    14,
                    COL_CARD,
                    COL_CARD_BORDER,
                );
                let folder_heading = match state.mode {
                    HostApp::Streamlabs => "STREAMLABS DESKTOP INSTALLATION FOLDER",
                    HostApp::Obs => "OBS STUDIO INSTALLATION FOLDER",
                };
                draw_text_rect(
                    hdc,
                    folder_heading,
                    RECT { left: 36, top: 128, right: 520, bottom: 144 },
                    state.font_small,
                    COL_MINT,
                    DT_LEFT | DT_SINGLELINE,
                );
                draw_round_box(
                    hdc,
                    RECT { left: 36, top: 152, right: 440, bottom: 182 },
                    8,
                    COL_INPUT_BG,
                    COL_INPUT_BORDER,
                );

                // Status Card
                draw_round_box(
                    hdc,
                    RECT { left: 20, top: 206, right: 544, bottom: 384 },
                    14,
                    COL_CARD,
                    COL_CARD_BORDER,
                );
                draw_text_rect(
                    hdc,
                    "ENVIRONMENT STATUS",
                    RECT { left: 36, top: 216, right: 520, bottom: 233 },
                    state.font_small,
                    COL_MINT,
                    DT_LEFT | DT_SINGLELINE,
                );

                let mut y = 240;
                for row in &state.rows {
                    let col = row.dot.colorref();
                    let b = CreateSolidBrush(col);
                    let p = CreatePen(PS_SOLID, 1, col);
                    let ob = SelectObject(hdc, b);
                    let op = SelectObject(hdc, p);
                    let _ = Ellipse(hdc, 38, y + 6, 46, y + 14);
                    SelectObject(hdc, ob);
                    SelectObject(hdc, op);
                    let _ = DeleteObject(b);
                    let _ = DeleteObject(p);

                    draw_text_rect(
                        hdc,
                        row.label,
                        RECT { left: 54, top: y, right: 230, bottom: y + 22 },
                        state.font_body,
                        COL_MUTED,
                        DT_LEFT | DT_SINGLELINE,
                    );
                    draw_text_rect(
                        hdc,
                        &row.value,
                        RECT { left: 230, top: y, right: 526, bottom: y + 22 },
                        state.font_bold,
                        COL_TEXT,
                        DT_RIGHT | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                    y += 23;
                }

                // Footer Status
                draw_text_rect(
                    hdc,
                    &state.footer_text,
                    RECT { left: 22, top: 478, right: 544, bottom: 506 },
                    state.font_small,
                    state.footer_tone.colorref(),
                    DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS,
                );

                let _ = SelectObject(hdc, GetStockObject(NULL_BRUSH));
            }
            let _ = EndPaint(hwnd, &mut ps);
            LRESULT(0)
        }
        WM_DRAWITEM => {
            let dis = &*(lparam.0 as *const DRAWITEMSTRUCT);
            let pressed = (dis.itemState.0 & ODS_SELECTED.0) != 0;
            let hovered = GetWindowLongPtrW(dis.hwndItem, GWLP_USERDATA) != 0;
            let Some(state) = state_from_hwnd(hwnd) else {
                return LRESULT(0);
            };
            match dis.CtlID as i32 {
                IDC_MODE_SLOBS => draw_mode_tab(
                    dis.hDC,
                    dis.rcItem,
                    state.mode == HostApp::Streamlabs,
                    pressed,
                    hovered,
                    "Streamlabs Desktop",
                    state.slobs_installed,
                    state.font_bold,
                    state.font_small,
                ),
                IDC_MODE_OBS => draw_mode_tab(
                    dis.hDC,
                    dis.rcItem,
                    state.mode == HostApp::Obs,
                    pressed,
                    hovered,
                    "OBS Studio",
                    state.obs_installed,
                    state.font_bold,
                    state.font_small,
                ),
                IDC_BTN_BROWSE => draw_pill_button(dis.hDC, dis.rcItem, pressed, hovered, BtnTone::Secondary, "Browse...", state.font_bold, COL_CARD),
                IDC_BTN_INSTALL => draw_pill_button(dis.hDC, dis.rcItem, pressed, hovered, BtnTone::Primary, "Install / Repair", state.font_bold, COL_BG),
                IDC_BTN_UNINSTALL => draw_pill_button(dis.hDC, dis.rcItem, pressed, hovered, BtnTone::Danger, "Uninstall", state.font_bold, COL_BG),
                IDC_BTN_UPDATE => {
                    if state.downloading_update {
                        draw_pill_button(
                            dis.hDC,
                            dis.rcItem,
                            pressed,
                            hovered,
                            BtnTone::Secondary,
                            "Downloading...",
                            state.font_bold,
                            COL_BG,
                        );
                    } else if let Some((ref ver, _, _, _)) = state.update_available {
                        draw_pill_button(
                            dis.hDC,
                            dis.rcItem,
                            pressed,
                            hovered,
                            BtnTone::Primary,
                            &format!("Update (v{ver})"),
                            state.font_bold,
                            COL_BG,
                        );
                    } else {
                        draw_pill_button(
                            dis.hDC,
                            dis.rcItem,
                            pressed,
                            hovered,
                            BtnTone::Secondary,
                            "Check for Updates",
                            state.font_bold,
                            COL_BG,
                        );
                    }
                }
                IDC_BTN_GITHUB => draw_pill_button(dis.hDC, dis.rcItem, pressed, hovered, BtnTone::Secondary, "GitHub", state.font_bold, COL_BG),
                IDC_BTN_SUPPORT => draw_support_button(dis.hDC, dis.rcItem, pressed, hovered, state.font_bold),
                IDC_CHK_LAUNCH_AFTER => draw_checkbox_row(
                    dis.hDC,
                    dis.rcItem,
                    hovered,
                    state.launch_after_install,
                    &format!("Open {} after installing", state.mode.display_name()),
                    state.font_body,
                ),
                IDC_CHK_CLOSE_AFTER => draw_checkbox_row(
                    dis.hDC,
                    dis.rcItem,
                    hovered,
                    state.close_after_install,
                    "Close installer after installing",
                    state.font_body,
                ),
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
                IDC_MODE_SLOBS => switch_mode(hwnd, state, HostApp::Streamlabs),
                IDC_MODE_OBS => switch_mode(hwnd, state, HostApp::Obs),
                IDC_BTN_BROWSE => {
                    if let Some(chosen) = browse_folder(hwnd, state.mode) {
                        set_ctrl_text(hwnd, IDC_PATH_EDIT, &chosen.to_string_lossy());
                        repaint_all(hwnd, state);
                        state.persist_pref();
                    }
                }
                IDC_BTN_INSTALL => {
                    state.footer_text =
                        format!("Installing Better Alerts for {}...", state.mode.display_name());
                    state.footer_tone = DotColor::Amber;
                    repaint_all(hwnd, state);
                    match perform_install(hwnd, state) {
                        Ok(msg) => {
                            state.footer_text =
                                format!("Installed for {} cleanly.", state.mode.display_name());
                            state.footer_tone = DotColor::Mint;
                            repaint_all(hwnd, state);
                            msg_box(hwnd, "Better Alerts Setup", &msg, MB_OK | MB_ICONINFORMATION);
                            if state.launch_after_install {
                                let _ = AllowSetForegroundWindow(ASFW_ANY);
                                if state.close_after_install {
                                    let _ = ShowWindow(hwnd, SW_HIDE);
                                }
                                launch_target_app(state.mode, Path::new(state.active_path()));
                            }
                            if state.close_after_install {
                                let _ = DestroyWindow(hwnd);
                            }
                        }
                        Err(err) => {
                            state.footer_text = err.clone();
                            state.footer_tone = DotColor::Rose;
                            repaint_all(hwnd, state);
                            msg_box(hwnd, "Better Alerts Setup - Error", &err, MB_OK | MB_ICONERROR);
                        }
                    }
                }
                IDC_CHK_LAUNCH_AFTER => {
                    state.launch_after_install = !state.launch_after_install;
                    state.persist_pref();
                    if let Ok(ctrl) = GetDlgItem(hwnd, IDC_CHK_LAUNCH_AFTER) {
                        let _ = InvalidateRect(ctrl, None, false);
                    }
                }
                IDC_CHK_CLOSE_AFTER => {
                    state.close_after_install = !state.close_after_install;
                    state.persist_pref();
                    if let Ok(ctrl) = GetDlgItem(hwnd, IDC_CHK_CLOSE_AFTER) {
                        let _ = InvalidateRect(ctrl, None, false);
                    }
                }
                IDC_BTN_UNINSTALL => {
                    let confirm = msg_box(
                        hwnd,
                        "Better Alerts - Confirm Uninstall",
                        &format!(
                            "Remove Better Alerts from {} cleanly?",
                            state.mode.display_name()
                        ),
                        MB_YESNO | MB_ICONQUESTION,
                    );
                    if confirm == IDYES {
                        state.footer_text = format!(
                            "Uninstalling Better Alerts from {}...",
                            state.mode.display_name()
                        );
                        state.footer_tone = DotColor::Amber;
                        repaint_all(hwnd, state);
                        match perform_uninstall(hwnd, state) {
                            Ok(msg) => {
                                state.footer_text = format!(
                                    "Uninstalled cleanly from {}.",
                                    state.mode.display_name()
                                );
                                state.footer_tone = DotColor::Mint;
                                repaint_all(hwnd, state);
                                msg_box(hwnd, "Better Alerts Setup", &msg, MB_OK | MB_ICONINFORMATION);
                            }
                            Err(err) => {
                                state.footer_text = err.clone();
                                state.footer_tone = DotColor::Rose;
                                repaint_all(hwnd, state);
                                msg_box(hwnd, "Better Alerts Setup - Error", &err, MB_OK | MB_ICONERROR);
                            }
                        }
                    }
                }
                IDC_BTN_UPDATE => {
                    if let Some((ver, html_url, inst_u, sha_u)) = state.update_available.clone() {
                        start_setup_update_download(hwnd, state, ver, html_url, inst_u, sha_u);
                    } else if !state.downloading_update {
                        state.footer_text = "Checking GitHub Releases for updates...".into();
                        state.footer_tone = DotColor::Muted;
                        repaint_all(hwnd, state);
                        spawn_update_check(hwnd, false);
                    }
                }
                IDC_BTN_GITHUB => open_url(GITHUB_REPO_URL),
                IDC_BTN_SUPPORT => open_url(SUPPORT_DEV_URL),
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
                                state.footer_text = format!(
                                    "Up to date (v{current_version}, latest v{latest_version})."
                                );
                                state.footer_tone = DotColor::Mint;
                                repaint_all(hwnd, state);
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
                            state.footer_text = format!(
                                "Update available: v{current_version} -> v{latest_version} — click 'Update' to install."
                            );
                            state.footer_tone = DotColor::Amber;
                            repaint_all(hwnd, state);
                            if let Ok(btn) = GetDlgItem(hwnd, IDC_BTN_UPDATE) {
                                let _ = InvalidateRect(btn, None, false);
                            }
                            if !is_auto {
                                let can_auto = installer_url.is_some() && sha256_url.is_some();
                                let body = if can_auto {
                                    format!(
                                        "A newer version of {PLUGIN_NAME} is available!\n\nCurrent: v{current_version}\nLatest: v{latest_version}\n\nDownload, verify SHA-256, and install now?"
                                    )
                                } else {
                                    format!(
                                        "A newer version of {PLUGIN_NAME} is available!\n\nCurrent: v{current_version}\nLatest: v{latest_version}\n\nOpen GitHub Releases now?"
                                    )
                                };
                                let choice = msg_box(
                                    hwnd,
                                    "Better Alerts - Update Available",
                                    &body,
                                    MB_YESNO | MB_ICONINFORMATION,
                                );
                                if choice == IDYES {
                                    start_setup_update_download(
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
                        UpdateCheckResult::Error(e) => {
                            if !is_auto {
                                state.footer_text = format!("Update check failed: {e}");
                                state.footer_tone = DotColor::Rose;
                                repaint_all(hwnd, state);
                            }
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_APP_DOWNLOAD_RESULT => {
            if lparam.0 != 0 {
                let res = Box::from_raw(lparam.0 as *mut Result<PathBuf, String>);
                if let Some(state) = state_from_hwnd(hwnd) {
                    state.downloading_update = false;
                    if let Ok(btn) = GetDlgItem(hwnd, IDC_BTN_UPDATE) {
                        let _ = InvalidateRect(btn, None, false);
                    }
                    match *res {
                        Ok(exe_path) => {
                            state.footer_text =
                                "SHA-256 verified — launching new Better Alerts installer...".into();
                            state.footer_tone = DotColor::Mint;
                            repaint_all(hwnd, state);
                            launch_downloaded_installer(&exe_path);
                            let _ = DestroyWindow(hwnd);
                        }
                        Err(e) => {
                            state.footer_text = format!("Update download failed: {e}");
                            state.footer_tone = DotColor::Rose;
                            repaint_all(hwnd, state);
                            if let Some((_, ref html_url, _, _)) = state.update_available {
                                let choice = msg_box(
                                    hwnd,
                                    "Better Alerts - Update Error",
                                    &format!(
                                        "Automatic update verification failed:\n{e}\n\nOpen GitHub Releases in your browser instead?"
                                    ),
                                    MB_YESNO | MB_ICONERROR,
                                );
                                if choice == IDYES {
                                    let _ = AllowSetForegroundWindow(ASFW_ANY);
                                    open_url(html_url);
                                    let _ = DestroyWindow(hwnd);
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
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SetupState;
            if !ptr.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ptr));
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
