#![windows_subsystem = "windows"]

use std::borrow::Cow;
use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use alert_engine_core::backend_loader::backends_root_dir;
use alert_engine_core::plugin_settings::{
    check_for_updates, load_global_settings, save_global_settings, settings_file_path,
    UpdateCheckResult, GITHUB_REPO, GITHUB_REPO_URL, PLUGIN_NAME, PLUGIN_VERSION, SUPPORT_DEV_URL,
};
use alert_engine_core::slobs_ui_patcher::{
    ensure_streamlabs_ui_patched, restore_streamlabs_ui, PatchStatus,
};
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, MAX_PATH, RECT, WPARAM,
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
    OpenProcess, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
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
    CallWindowProcW, CreateIconFromResourceEx, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyWindow, DispatchMessageW, DrawIconEx, GetClientRect, GetDlgItem, GetMessageW,
    GetSystemMetrics, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW, LoadCursorW,
    MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassExW, SendMessageW, SetCursor,
    SetWindowLongPtrW, SetWindowTextW, ShowWindow, TranslateMessage, UnregisterClassW,
    BS_OWNERDRAW, CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW, DI_NORMAL, ES_AUTOHSCROLL,
    GWLP_USERDATA, GWLP_WNDPROC, HICON, HMENU, ICON_BIG, ICON_SMALL, IDC_ARROW, IDC_HAND, IDYES,
    LR_DEFAULTCOLOR, MESSAGEBOX_RESULT, MESSAGEBOX_STYLE, MB_ICONERROR, MB_ICONINFORMATION,
    MB_ICONQUESTION, MB_ICONWARNING, MB_OK, MB_YESNO, MSG, SM_CXSCREEN, SM_CYSCREEN, SW_SHOW,
    SW_SHOWNORMAL, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_CLOSE, WM_COMMAND, WM_CREATE,
    WM_CTLCOLOREDIT, WM_DESTROY, WM_DRAWITEM, WM_MOUSEMOVE, WM_NCDESTROY, WM_PAINT, WM_SETFONT,
    WM_SETICON, WM_SETCURSOR, WNDCLASSEXW, WNDPROC, WS_CAPTION, WS_CHILD, WS_EX_CONTROLPARENT,
    WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
static ORIG_BTN_PROC: AtomicUsize = AtomicUsize::new(0);

const ICON_PNG_BYTES: &[u8] = include_bytes!("../../../assets/better-alerts-64.png");

#[cfg(feature = "embed-payload")]
const HOST_DLL_BYTES: &[u8] = include_bytes!("../../../target/release/alert_engine_host.dll");
#[cfg(feature = "embed-payload")]
const WV2_DLL_BYTES: &[u8] = include_bytes!("../../../target/release/backend_webview2_gpu.dll");

const WEBVIEW2_RUNTIME_URL: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";
const WM_APP_UPDATE_RESULT: u32 = WM_APP + 30;

const IDC_PATH_EDIT: i32 = 101;
const IDC_BTN_BROWSE: i32 = 102;
const IDC_BTN_INSTALL: i32 = 201;
const IDC_BTN_UNINSTALL: i32 = 202;
const IDC_BTN_UPDATE: i32 = 203;
const IDC_BTN_GITHUB: i32 = 204;
const IDC_BTN_SUPPORT: i32 = 205;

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
    initial_path: String,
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
    fn new(hicon: HICON, initial_path: String) -> Self {
        let mut s = Self {
            initial_path,
            rows: Vec::new(),
            footer_text: format!("Ready  •  GitHub: {GITHUB_REPO}"),
            footer_tone: DotColor::Muted,
            hicon,
            font_title: make_font(20, FW_BOLD.0 as i32),
            font_bold: make_font(14, FW_SEMIBOLD.0 as i32),
            font_body: make_font(14, FW_NORMAL.0 as i32),
            font_small: make_font(12, FW_NORMAL.0 as i32),
            bg_brush: unsafe { CreateSolidBrush(COL_BG) },
            edit_brush: unsafe { CreateSolidBrush(COL_INPUT_BG) },
        };
        s.refresh_rows(&s.initial_path.clone());
        s
    }

    fn refresh_rows(&mut self, slobs_str: &str) {
        let slobs_path = PathBuf::from(slobs_str.trim());
        let valid_slobs = is_valid_slobs_dir(&slobs_path);
        let host_installed = valid_slobs && host_plugin_path(&slobs_path).is_file();
        let force_flag = valid_slobs && slobs_path.join("force-local-bundles").is_file();
        let backup_exists = valid_slobs
            && slobs_path
                .join("resources")
                .join("app.asar.bak")
                .is_file();

        let wv2_dir = backends_root_dir().join("webview2-gpu");
        let wv2_installed = wv2_dir.join("backend_webview2_gpu.dll").is_file();
        let wv2_runtime = detect_webview2_version();
        let running = find_running_streamlabs_pids().len();

        self.rows = vec![
            StatusRow {
                label: "Streamlabs Folder",
                value: if valid_slobs {
                    "Valid installation detected".into()
                } else {
                    "Not found — click Browse...".into()
                },
                dot: if valid_slobs { DotColor::Mint } else { DotColor::Rose },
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
            },
            StatusRow {
                label: "Edge WebView2 Runtime",
                value: match wv2_runtime {
                    Some(ref v) => format!("Installed (v{v})"),
                    None => "Missing (required)".into(),
                },
                dot: if wv2_runtime.is_some() { DotColor::Mint } else { DotColor::Rose },
            },
            StatusRow {
                label: "Streamlabs Processes",
                value: if running == 0 {
                    "Closed — ready to modify".into()
                } else {
                    format!("{running} process(es) running")
                },
                dot: if running == 0 { DotColor::Mint } else { DotColor::Amber },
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

fn main() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    run_setup_window();
    unsafe {
        CoUninitialize();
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

fn msg_box(hwnd: HWND, title: &str, text: &str, flags: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let w_title = to_wide(title);
    let w_text = to_wide(text);
    unsafe { MessageBoxW(hwnd, PCWSTR(w_text.as_ptr()), PCWSTR(w_title.as_ptr()), flags) }
}

fn host_plugin_path(slobs_root: &Path) -> PathBuf {
    slobs_root
        .join("resources")
        .join("app.asar.unpacked")
        .join("node_modules")
        .join("obs-studio-node")
        .join("obs-plugins")
        .join("64bit")
        .join("alert-engine-host.dll")
}

fn is_valid_slobs_dir(dir: &Path) -> bool {
    dir.join("resources").join("app.asar").is_file() || dir.join("Streamlabs OBS.exe").is_file()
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

fn find_slobs_in_uninstall_reg(root: HKEY, parent_subkey: &str) -> Option<PathBuf> {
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
            if disp.to_ascii_lowercase().contains("streamlabs") {
                if let Some(loc) = reg_read_sz(root, &full_subkey, "InstallLocation") {
                    let p = PathBuf::from(loc.trim_matches('"'));
                    if is_valid_slobs_dir(&p) {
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
        if is_valid_slobs_dir(&cand) {
            return Some(cand);
        }
    }

    for (root, sub) in [
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            HKEY_CURRENT_USER,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
    ] {
        if let Some(p) = find_slobs_in_uninstall_reg(root, sub) {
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

fn find_running_streamlabs_pids() -> Vec<u32> {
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
                if exe == "streamlabs obs.exe" || exe == "streamlabs desktop.exe" {
                    pids.push(pe.th32ProcessID);
                } else if exe == "obs64.exe" {
                    if let Ok(hproc) =
                        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pe.th32ProcessID)
                    {
                        let mut pbuf = vec![0u16; 1024];
                        let mut plen = pbuf.len() as u32;
                        if QueryFullProcessImageNameW(
                            hproc,
                            PROCESS_NAME_WIN32,
                            PWSTR(pbuf.as_mut_ptr()),
                            &mut plen,
                        )
                        .is_ok()
                        {
                            let path_str = String::from_utf16_lossy(&pbuf[..plen as usize])
                                .to_ascii_lowercase();
                            if path_str.contains("streamlabs") {
                                pids.push(pe.th32ProcessID);
                            }
                        }
                        let _ = CloseHandle(hproc);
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

fn ensure_streamlabs_closed(hwnd: HWND) -> Result<(), String> {
    let pids = find_running_streamlabs_pids();
    if pids.is_empty() {
        return Ok(());
    }

    let choice = msg_box(
        hwnd,
        "Better Alerts - Close Streamlabs Desktop?",
        "Streamlabs Desktop is currently running and locks the plugin/UI files.\n\nClose Streamlabs Desktop now to continue?",
        MB_YESNO | MB_ICONQUESTION,
    );
    if choice != IDYES {
        return Err("Cancelled while Streamlabs Desktop was running.".into());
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

fn browse_folder(hwnd: HWND) -> Option<PathBuf> {
    let title = to_wide("Select your Streamlabs OBS installation folder");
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

fn perform_install(hwnd: HWND) -> Result<String, String> {
    let slobs_dir = PathBuf::from(get_ctrl_text(hwnd, IDC_PATH_EDIT).trim());
    if !is_valid_slobs_dir(&slobs_dir) {
        return Err("Please select a valid Streamlabs OBS installation folder.".into());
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

    ensure_streamlabs_closed(hwnd)?;

    let (host_bytes, wv2_bytes) = load_payload_dlls()?;

    let host_dst = host_plugin_path(&slobs_dir);
    if let Some(parent) = host_dst.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed creating plugin directory {}: {e}", parent.display()))?;
    }
    fs::write(&host_dst, host_bytes.as_ref())
        .map_err(|e| format!("Failed writing {}: {e}", host_dst.display()))?;

    let wv2_dir = backends_root_dir().join("webview2-gpu");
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

    if !settings_file_path().exists() {
        let defaults = load_global_settings();
        save_global_settings(&defaults)?;
    }

    let patch_status = ensure_streamlabs_ui_patched(&host_dst)?;
    let patch_note = match patch_status {
        PatchStatus::AlreadyPatched => "Streamlabs UI hooks verified.",
        PatchStatus::Patched => "Streamlabs UI patched cleanly (backup saved to app.asar.bak).",
        PatchStatus::NotStreamlabs => "UI patch skipped (app.asar not found).",
    };

    Ok(format!(
        "{PLUGIN_NAME} v{PLUGIN_VERSION} installed successfully!\n\n{patch_note}\n\nOpen Streamlabs Desktop -> Add Source -> Better Alerts."
    ))
}

fn perform_uninstall(hwnd: HWND) -> Result<String, String> {
    let slobs_dir = PathBuf::from(get_ctrl_text(hwnd, IDC_PATH_EDIT).trim());
    ensure_streamlabs_closed(hwnd)?;

    if is_valid_slobs_dir(&slobs_dir) {
        let asar_path = slobs_dir.join("resources").join("app.asar");
        let bak_path = slobs_dir.join("resources").join("app.asar.bak");
        let _ = restore_streamlabs_ui(&asar_path)?;
        if bak_path.is_file() {
            let _ = fs::remove_file(&bak_path);
        }

        let host_dst = host_plugin_path(&slobs_dir);
        if host_dst.is_file() {
            fs::remove_file(&host_dst)
                .map_err(|e| format!("Failed removing {}: {e}", host_dst.display()))?;
        }
    }

    let wv2_dir = backends_root_dir().join("webview2-gpu");
    if wv2_dir.exists() {
        fs::remove_dir_all(&wv2_dir)
            .map_err(|e| format!("Failed removing {}: {e}", wv2_dir.display()))?;
    }

    Ok(format!(
        "{PLUGIN_NAME} has been cleanly uninstalled and Streamlabs Desktop UI was restored."
    ))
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
        let initial_path = detect_streamlabs_dir()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| r"C:\Program Files\Streamlabs OBS".to_string());
        let state = Box::new(SetupState::new(create_embedded_icon(), initial_path));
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
        let h = 472;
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

unsafe fn state_from_hwnd<'a>(hwnd: HWND) -> Option<&'a mut SetupState> {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SetupState;
    if ptr.is_null() { None } else { Some(&mut *ptr) }
}

unsafe fn repaint_status_and_footer(hwnd: HWND, state: &mut SetupState) {
    let path = get_ctrl_text(hwnd, IDC_PATH_EDIT);
    state.refresh_rows(&path);
    let area = RECT {
        left: 20,
        top: 152,
        right: 544,
        bottom: 430,
    };
    let _ = InvalidateRect(hwnd, Some(&area), true);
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

            add_ctrl(
                hwnd,
                hinst,
                w!("Edit"),
                &state.initial_path,
                WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                44,
                110,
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
                104,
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
                350,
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
                350,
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
                350,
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
                350,
                90,
                38,
                IDC_BTN_GITHUB,
                state.font_bold,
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
                    "WebView2 GPU Alert Source for Streamlabs",
                    RECT { left: 66, top: 41, right: 406, bottom: 60 },
                    state.font_small,
                    COL_MUTED,
                    DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
                );

                // Streamlabs Location Card
                draw_round_box(
                    hdc,
                    RECT { left: 20, top: 72, right: 544, bottom: 146 },
                    14,
                    COL_CARD,
                    COL_CARD_BORDER,
                );
                draw_text_rect(
                    hdc,
                    "STREAMLABS DESKTOP INSTALLATION FOLDER",
                    RECT { left: 36, top: 80, right: 520, bottom: 96 },
                    state.font_small,
                    COL_MINT,
                    DT_LEFT | DT_SINGLELINE,
                );
                draw_round_box(
                    hdc,
                    RECT { left: 36, top: 104, right: 440, bottom: 134 },
                    8,
                    COL_INPUT_BG,
                    COL_INPUT_BORDER,
                );

                // Status Card
                draw_round_box(
                    hdc,
                    RECT { left: 20, top: 158, right: 544, bottom: 336 },
                    14,
                    COL_CARD,
                    COL_CARD_BORDER,
                );
                draw_text_rect(
                    hdc,
                    "ENVIRONMENT STATUS",
                    RECT { left: 36, top: 168, right: 520, bottom: 185 },
                    state.font_small,
                    COL_MINT,
                    DT_LEFT | DT_SINGLELINE,
                );

                let mut y = 192;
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
                        RECT { left: 54, top: y, right: 235, bottom: y + 22 },
                        state.font_body,
                        COL_MUTED,
                        DT_LEFT | DT_SINGLELINE,
                    );
                    draw_text_rect(
                        hdc,
                        &row.value,
                        RECT { left: 235, top: y, right: 526, bottom: y + 22 },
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
                    RECT { left: 22, top: 398, right: 544, bottom: 426 },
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
                IDC_BTN_BROWSE => draw_pill_button(dis.hDC, dis.rcItem, pressed, hovered, BtnTone::Secondary, "Browse...", state.font_bold, COL_CARD),
                IDC_BTN_INSTALL => draw_pill_button(dis.hDC, dis.rcItem, pressed, hovered, BtnTone::Primary, "Install / Repair", state.font_bold, COL_BG),
                IDC_BTN_UNINSTALL => draw_pill_button(dis.hDC, dis.rcItem, pressed, hovered, BtnTone::Danger, "Uninstall", state.font_bold, COL_BG),
                IDC_BTN_UPDATE => draw_pill_button(dis.hDC, dis.rcItem, pressed, hovered, BtnTone::Secondary, "Check for Updates", state.font_bold, COL_BG),
                IDC_BTN_GITHUB => draw_pill_button(dis.hDC, dis.rcItem, pressed, hovered, BtnTone::Secondary, "GitHub", state.font_bold, COL_BG),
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
                IDC_BTN_BROWSE => {
                    if let Some(chosen) = browse_folder(hwnd) {
                        set_ctrl_text(hwnd, IDC_PATH_EDIT, &chosen.to_string_lossy());
                        repaint_status_and_footer(hwnd, state);
                    }
                }
                IDC_BTN_INSTALL => {
                    state.footer_text = "Installing Better Alerts...".into();
                    state.footer_tone = DotColor::Amber;
                    repaint_status_and_footer(hwnd, state);
                    match perform_install(hwnd) {
                        Ok(msg) => {
                            state.footer_text = "Installation complete.".into();
                            state.footer_tone = DotColor::Mint;
                            repaint_status_and_footer(hwnd, state);
                            msg_box(hwnd, "Better Alerts Setup", &msg, MB_OK | MB_ICONINFORMATION);
                        }
                        Err(err) => {
                            state.footer_text = err.clone();
                            state.footer_tone = DotColor::Rose;
                            repaint_status_and_footer(hwnd, state);
                            msg_box(hwnd, "Better Alerts Setup - Error", &err, MB_OK | MB_ICONERROR);
                        }
                    }
                }
                IDC_BTN_UNINSTALL => {
                    let confirm = msg_box(
                        hwnd,
                        "Better Alerts - Confirm Uninstall",
                        "Remove Better Alerts plugin files and restore the original Streamlabs Desktop UI?",
                        MB_YESNO | MB_ICONQUESTION,
                    );
                    if confirm == IDYES {
                        state.footer_text = "Uninstalling Better Alerts...".into();
                        state.footer_tone = DotColor::Amber;
                        repaint_status_and_footer(hwnd, state);
                        match perform_uninstall(hwnd) {
                            Ok(msg) => {
                                state.footer_text = "Uninstall complete.".into();
                                state.footer_tone = DotColor::Mint;
                                repaint_status_and_footer(hwnd, state);
                                msg_box(hwnd, "Better Alerts Setup", &msg, MB_OK | MB_ICONINFORMATION);
                            }
                            Err(err) => {
                                state.footer_text = err.clone();
                                state.footer_tone = DotColor::Rose;
                                repaint_status_and_footer(hwnd, state);
                                msg_box(hwnd, "Better Alerts Setup - Error", &err, MB_OK | MB_ICONERROR);
                            }
                        }
                    }
                }
                IDC_BTN_UPDATE => {
                    state.footer_text = "Checking GitHub Releases for updates...".into();
                    state.footer_tone = DotColor::Muted;
                    repaint_status_and_footer(hwnd, state);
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
                IDC_BTN_GITHUB => open_url(GITHUB_REPO_URL),
                IDC_BTN_SUPPORT => open_url(SUPPORT_DEV_URL),
                _ => {}
            }
            LRESULT(0)
        }
        WM_APP_UPDATE_RESULT => {
            if lparam.0 != 0 {
                let res = Box::from_raw(lparam.0 as *mut UpdateCheckResult);
                if let Some(state) = state_from_hwnd(hwnd) {
                    match *res {
                        UpdateCheckResult::UpToDate {
                            current_version,
                            latest_version,
                        } => {
                            state.footer_text = format!(
                                "Up to date (v{current_version}, latest v{latest_version})."
                            );
                            state.footer_tone = DotColor::Mint;
                            repaint_status_and_footer(hwnd, state);
                        }
                        UpdateCheckResult::UpdateAvailable {
                            current_version,
                            latest_version,
                            url,
                        } => {
                            state.footer_text =
                                format!("Update available: v{current_version} -> v{latest_version}");
                            state.footer_tone = DotColor::Amber;
                            repaint_status_and_footer(hwnd, state);
                            let choice = msg_box(
                                hwnd,
                                "Better Alerts - Update Available",
                                &format!(
                                    "A newer version of {PLUGIN_NAME} is available!\n\nCurrent: v{current_version}\nLatest: v{latest_version}\n\nOpen GitHub Releases now?"
                                ),
                                MB_YESNO | MB_ICONINFORMATION,
                            );
                            if choice == IDYES {
                                open_url(&url);
                            }
                        }
                        UpdateCheckResult::Error(e) => {
                            state.footer_text = format!("Update check failed: {e}");
                            state.footer_tone = DotColor::Rose;
                            repaint_status_and_footer(hwnd, state);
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
