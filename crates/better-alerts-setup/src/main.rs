#![windows_subsystem = "windows"]

use std::borrow::Cow;
use std::fs;
use std::path::{Path, PathBuf};

use alert_engine_core::backend_loader::backends_root_dir;
use alert_engine_core::plugin_settings::{
    check_for_updates, load_global_settings, save_global_settings, settings_file_path,
    UpdateCheckResult, GITHUB_REPO, GITHUB_REPO_URL, PLUGIN_NAME, PLUGIN_VERSION,
};
use alert_engine_core::slobs_ui_patcher::{
    ensure_streamlabs_ui_patched, restore_streamlabs_ui, PatchStatus,
};
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HINSTANCE, HWND, LPARAM, LRESULT, MAX_PATH, WPARAM};
use windows::Win32::Graphics::Gdi::{GetStockObject, COLOR_WINDOW, DEFAULT_GUI_FONT, HBRUSH};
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
use windows::Win32::UI::Controls::WC_STATICW;
use windows::Win32::UI::Shell::{
    SHBrowseForFolderW, SHGetPathFromIDListW, ShellExecuteW, BIF_NEWDIALOGSTYLE,
    BIF_RETURNONLYFSDIRS, BROWSEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetDlgItem, GetMessageW,
    GetSystemMetrics, GetWindowTextLengthW, GetWindowTextW, LoadCursorW, MessageBoxW,
    PostMessageW, PostQuitMessage, RegisterClassExW, SendMessageW, SetWindowTextW, ShowWindow,
    TranslateMessage, UnregisterClassW, BS_PUSHBUTTON, CS_HREDRAW, CS_VREDRAW, ES_AUTOHSCROLL,
    ES_AUTOVSCROLL, ES_MULTILINE, ES_READONLY, HMENU, IDC_ARROW, IDYES, MESSAGEBOX_RESULT,
    MB_ICONERROR,
    MB_ICONINFORMATION, MB_ICONQUESTION, MB_ICONWARNING, MB_OK, MB_YESNO, MSG, SM_CXSCREEN,
    SM_CYSCREEN, SW_SHOW, SW_SHOWNORMAL, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_CLOSE,
    WM_COMMAND, WM_CREATE, WM_DESTROY, WM_SETFONT, WNDCLASSEXW, WS_BORDER, WS_CAPTION, WS_CHILD,
    WS_EX_CONTROLPARENT, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

#[cfg(feature = "embed-payload")]
const HOST_DLL_BYTES: &[u8] = include_bytes!("../../../target/release/alert_engine_host.dll");
#[cfg(feature = "embed-payload")]
const WV2_DLL_BYTES: &[u8] = include_bytes!("../../../target/release/backend_webview2_gpu.dll");

const WEBVIEW2_RUNTIME_URL: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";
const WM_APP_UPDATE_RESULT: u32 = WM_APP + 30;

const IDC_PATH_EDIT: i32 = 101;
const IDC_BTN_BROWSE: i32 = 102;
const IDC_INFO_BOX: i32 = 103;
const IDC_BTN_INSTALL: i32 = 201;
const IDC_BTN_UNINSTALL: i32 = 202;
const IDC_BTN_UPDATE: i32 = 203;
const IDC_BTN_GITHUB: i32 = 204;
const IDC_STATUS_LABEL: i32 = 301;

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

fn msg_box(hwnd: HWND, title: &str, text: &str, flags: windows::Win32::UI::WindowsAndMessaging::MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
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
    dir.join("resources").join("app.asar").is_file()
        || dir.join("Streamlabs OBS.exe").is_file()
}

fn reg_read_sz(root: HKEY, subkey: &str, value_name: &str) -> Option<String> {
    let w_sub = to_wide(subkey);
    let mut hkey = HKEY::default();
    let status = unsafe {
        RegOpenKeyExW(
            root,
            PCWSTR(w_sub.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
    };
    if status.is_err() {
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
        unsafe { let _ = RegCloseKey(hkey); }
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
    unsafe { let _ = RegCloseKey(hkey); }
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

    unsafe { let _ = RegCloseKey(hkey); }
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
                            let path_str =
                                String::from_utf16_lossy(&pbuf[..plen as usize]).to_ascii_lowercase();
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

fn refresh_status_box(hwnd: HWND) {
    let slobs_text = get_ctrl_text(hwnd, IDC_PATH_EDIT);
    let slobs_path = PathBuf::from(slobs_text.trim());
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
    let wv2_runtime = detect_webview2_version()
        .map(|v| format!("Installed (v{v})"))
        .unwrap_or_else(|| "NOT FOUND (WebView2 Runtime required)".into());

    let running_count = find_running_streamlabs_pids().len();

    let summary = format!(
        "Streamlabs Folder: {}\r\n\
         Host Plugin DLL:   {}\r\n\
         WebView2 Backend:  {}\r\n\
         UI Hook Marker:    {}\r\n\
         Edge WebView2:     {}\r\n\
         Running Processes: {}",
        if valid_slobs {
            "Detected & valid"
        } else {
            "Not found (use Browse... to select Streamlabs OBS)"
        },
        if host_installed { "Installed" } else { "Not installed" },
        if wv2_installed { "Installed" } else { "Not installed" },
        if force_flag && backup_exists {
            "Patched (backup preserved)"
        } else if force_flag {
            "Marker present"
        } else {
            "Not patched"
        },
        wv2_runtime,
        if running_count == 0 {
            "Streamlabs closed".into()
        } else {
            format!("{running_count} Streamlabs process(es) active")
        },
    );
    set_ctrl_text(hwnd, IDC_INFO_BOX, &summary);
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

fn run_setup_window() {
    let class_name = w!("BetterAlertsSetupWindow");
    unsafe {
        let Ok(hmod) = GetModuleHandleW(None) else {
            return;
        };
        let hinst: HINSTANCE = hmod.into();
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(setup_wnd_proc),
            hInstance: hinst,
            hCursor: cursor,
            hbrBackground: HBRUSH((COLOR_WINDOW.0 as usize + 1) as *mut _),
            lpszClassName: class_name,
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            return;
        }

        let w = 560;
        let h = 415;
        let sx = GetSystemMetrics(SM_CXSCREEN);
        let sy = GetSystemMetrics(SM_CYSCREEN);
        let x = ((sx - w) / 2).max(0);
        let y = ((sy - h) / 2).max(0);
        let title = to_wide(&format!("{PLUGIN_NAME} v{PLUGIN_VERSION} - Setup"));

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

        let _ = ShowWindow(hwnd, SW_SHOW);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = UnregisterClassW(class_name, hinst);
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
    font_lp: LPARAM,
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
        let _ = SendMessageW(ctrl, WM_SETFONT, WPARAM(font_lp.0 as usize), LPARAM(1));
    }
}

unsafe extern "system" fn setup_wnd_proc(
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

            add_ctrl(
                hwnd,
                hinst,
                WC_STATICW,
                &format!("{PLUGIN_NAME} v{PLUGIN_VERSION} - Hardware WebView2 Alert Source for Streamlabs Desktop"),
                WINDOW_STYLE(0),
                20,
                16,
                505,
                22,
                0,
                font_lp,
            );
            add_ctrl(
                hwnd,
                hinst,
                WC_STATICW,
                "Streamlabs Desktop Installation Folder:",
                WINDOW_STYLE(0),
                20,
                48,
                505,
                18,
                0,
                font_lp,
            );

            let detected = detect_streamlabs_dir()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| r"C:\Program Files\Streamlabs OBS".to_string());

            add_ctrl(
                hwnd,
                hinst,
                w!("Edit"),
                &detected,
                WS_BORDER | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                20,
                70,
                405,
                26,
                IDC_PATH_EDIT,
                font_lp,
            );
            add_ctrl(
                hwnd,
                hinst,
                w!("Button"),
                "Browse...",
                WINDOW_STYLE(BS_PUSHBUTTON as u32) | WS_TABSTOP,
                435,
                69,
                90,
                28,
                IDC_BTN_BROWSE,
                font_lp,
            );

            add_ctrl(
                hwnd,
                hinst,
                w!("Edit"),
                "",
                WS_BORDER
                    | WS_VSCROLL
                    | WINDOW_STYLE(ES_MULTILINE as u32)
                    | WINDOW_STYLE(ES_AUTOVSCROLL as u32)
                    | WINDOW_STYLE(ES_READONLY as u32),
                20,
                112,
                505,
                148,
                IDC_INFO_BOX,
                font_lp,
            );

            add_ctrl(
                hwnd,
                hinst,
                w!("Button"),
                "Install / Repair",
                WINDOW_STYLE(BS_PUSHBUTTON as u32) | WS_TABSTOP,
                20,
                278,
                122,
                34,
                IDC_BTN_INSTALL,
                font_lp,
            );
            add_ctrl(
                hwnd,
                hinst,
                w!("Button"),
                "Uninstall",
                WINDOW_STYLE(BS_PUSHBUTTON as u32) | WS_TABSTOP,
                152,
                278,
                112,
                34,
                IDC_BTN_UNINSTALL,
                font_lp,
            );
            add_ctrl(
                hwnd,
                hinst,
                w!("Button"),
                "Check for Updates",
                WINDOW_STYLE(BS_PUSHBUTTON as u32) | WS_TABSTOP,
                274,
                278,
                130,
                34,
                IDC_BTN_UPDATE,
                font_lp,
            );
            add_ctrl(
                hwnd,
                hinst,
                w!("Button"),
                "GitHub",
                WINDOW_STYLE(BS_PUSHBUTTON as u32) | WS_TABSTOP,
                414,
                278,
                111,
                34,
                IDC_BTN_GITHUB,
                font_lp,
            );

            add_ctrl(
                hwnd,
                hinst,
                WC_STATICW,
                &format!("Repository: {GITHUB_REPO}"),
                WINDOW_STYLE(0),
                20,
                330,
                505,
                36,
                IDC_STATUS_LABEL,
                font_lp,
            );

            refresh_status_box(hwnd);
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as i32;
            match id {
                IDC_BTN_BROWSE => {
                    if let Some(chosen) = browse_folder(hwnd) {
                        set_ctrl_text(hwnd, IDC_PATH_EDIT, &chosen.to_string_lossy());
                        refresh_status_box(hwnd);
                    }
                }
                IDC_BTN_INSTALL => {
                    set_ctrl_text(hwnd, IDC_STATUS_LABEL, "Installing Better Alerts...");
                    match perform_install(hwnd) {
                        Ok(msg) => {
                            refresh_status_box(hwnd);
                            set_ctrl_text(hwnd, IDC_STATUS_LABEL, "Installation complete.");
                            msg_box(hwnd, "Better Alerts Setup", &msg, MB_OK | MB_ICONINFORMATION);
                        }
                        Err(err) => {
                            refresh_status_box(hwnd);
                            set_ctrl_text(hwnd, IDC_STATUS_LABEL, &err);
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
                        set_ctrl_text(hwnd, IDC_STATUS_LABEL, "Uninstalling Better Alerts...");
                        match perform_uninstall(hwnd) {
                            Ok(msg) => {
                                refresh_status_box(hwnd);
                                set_ctrl_text(hwnd, IDC_STATUS_LABEL, "Uninstall complete.");
                                msg_box(hwnd, "Better Alerts Setup", &msg, MB_OK | MB_ICONINFORMATION);
                            }
                            Err(err) => {
                                refresh_status_box(hwnd);
                                set_ctrl_text(hwnd, IDC_STATUS_LABEL, &err);
                                msg_box(hwnd, "Better Alerts Setup - Error", &err, MB_OK | MB_ICONERROR);
                            }
                        }
                    }
                }
                IDC_BTN_UPDATE => {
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
                IDC_BTN_GITHUB => open_url(GITHUB_REPO_URL),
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
                                "Up to date (v{current_version}, latest v{latest_version})."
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
                        set_ctrl_text(
                            hwnd,
                            IDC_STATUS_LABEL,
                            &format!("Update check failed: {e}"),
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
