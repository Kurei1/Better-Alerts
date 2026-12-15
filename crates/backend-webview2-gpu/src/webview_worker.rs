use crate::d3d11_surface::D3d11SharedSurface;
use parking_lot::Mutex;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2, ICoreWebView2_8,
    ICoreWebView2CompositionController, ICoreWebView2Controller, ICoreWebView2Controller2,
    ICoreWebView2Environment, ICoreWebView2Environment3, COREWEBVIEW2_COLOR,
};
use webview2_com::{
    CoreWebView2EnvironmentOptions, CreateCoreWebView2CompositionControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler,
};
use windows::core::{w, Error as WinError, HSTRING, IUnknown, Interface, PCWSTR};
use windows::Foundation::Numerics::Vector2;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::SizeInt32;
use windows::System::DispatcherQueueController;
use windows::UI::Composition::{Compositor, ContainerVisual, Visual};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetModuleHandleExW, GetModuleHandleW,
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DispatcherQueueOptions, RoInitialize, RoUninitialize,
    DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, RO_INIT_SINGLETHREADED,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, GetMessageW, PostMessageW,
    TranslateMessage, MSG, WM_APP, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

const WM_WV2_COMMAND: u32 = WM_APP + 1;

const INLINE_TEST_HTML: &str = r#"<!doctype html>
<html>
<head>
<meta charset="utf-8">
<style>
  html, body {
    margin: 0; padding: 0; width: 100%; height: 100%;
    background: transparent; overflow: hidden;
    display: flex; align-items: center; justify-content: center;
    font-family: "Segoe UI", Arial, sans-serif;
  }
  .card {
    padding: 28px 46px; border-radius: 18px;
    background: rgba(16, 20, 32, 0.88);
    border: 3px solid #00FFAA;
    box-shadow: 0 0 28px rgba(0, 255, 170, 0.55);
    text-align: center; color: #fff;
  }
  .title { font-size: 24px; font-weight: 800; color: #00FFAA; letter-spacing: 1px; }
  .user { font-size: 38px; font-weight: 900; margin-top: 6px; }
  .msg { font-size: 18px; opacity: 0.9; margin-top: 6px; }
</style>
</head>
<body>
  <div class="card">
    <div class="title">EDGE WEBVIEW2 GPU ACTIVE</div>
    <div class="user">StreamTester</div>
    <div class="msg">100% Native Web Fidelity + Transparent D3D11</div>
  </div>
</body>
</html>"#;

pub enum WorkerCommand {
    Navigate(String),
    Stop,
    SetMuted(bool),
    Shutdown,
}

pub struct WebViewWorker {
    tx: mpsc::Sender<WorkerCommand>,
    hwnd_val: Arc<Mutex<usize>>,
    playing: Arc<AtomicBool>,
    last_error: Arc<Mutex<Option<String>>>,
    thread: Option<JoinHandle<()>>,
}

impl WebViewWorker {
    pub fn start(
        surface: Arc<D3d11SharedSurface>,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel::<WorkerCommand>();
        let hwnd_val = Arc::new(Mutex::new(0usize));
        let playing = Arc::new(AtomicBool::new(false));
        let last_error = Arc::new(Mutex::new(None));

        let (ready_tx, ready_rx) = mpsc::channel::<Result<usize, String>>();

        let hwnd_clone = Arc::clone(&hwnd_val);
        let playing_clone = Arc::clone(&playing);
        let err_clone = Arc::clone(&last_error);

        let thread = std::thread::Builder::new()
            .name("wv2-gpu-worker".to_string())
            .spawn(move || {
                run_sta_thread(
                    surface,
                    width,
                    height,
                    rx,
                    hwnd_clone,
                    playing_clone,
                    err_clone,
                    ready_tx,
                );
            })
            .map_err(|e| format!("failed spawning WebView2 worker: {e}"))?;

        match ready_rx.recv() {
            Ok(Ok(_)) => Ok(Self {
                tx,
                hwnd_val,
                playing,
                last_error,
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(e) => {
                let _ = thread.join();
                Err(format!("WebView2 worker exited during startup: {e}"))
            }
        }
    }

    pub fn send(&self, cmd: WorkerCommand) {
        match &cmd {
            WorkerCommand::Navigate(_) => self.playing.store(true, Ordering::SeqCst),
            WorkerCommand::Stop | WorkerCommand::Shutdown => {
                self.playing.store(false, Ordering::SeqCst)
            }
            WorkerCommand::SetMuted(_) => {}
        }
        let _ = self.tx.send(cmd);
        let hwnd = *self.hwnd_val.lock();
        if hwnd != 0 {
            unsafe {
                let _ = PostMessageW(HWND(hwnd as *mut _), WM_WV2_COMMAND, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn is_playing(&self) -> bool {
        self.playing.load(Ordering::SeqCst)
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().clone()
    }
}

impl Drop for WebViewWorker {
    fn drop(&mut self) {
        self.send(WorkerCommand::Shutdown);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

struct StaState {
    hwnd: HWND,
    width: u32,
    height: u32,
    surface: Arc<D3d11SharedSurface>,
    _dq_controller: DispatcherQueueController,
    _compositor: Compositor,
    root_visual: ContainerVisual,
    comp_controller: Option<ICoreWebView2CompositionController>,
    controller: Option<ICoreWebView2Controller>,
    webview: Option<ICoreWebView2>,
    _frame_pool: Option<Direct3D11CaptureFramePool>,
    _capture_session: Option<GraphicsCaptureSession>,
    pending_url: Option<String>,
    pending_muted: bool,
    last_error: Arc<Mutex<Option<String>>>,
}

impl StaState {
    fn navigate_or_queue(&mut self, url: String) {
        self.pending_url = Some(url.clone());
        if let Some(ref wv) = self.webview {
            if url.trim().is_empty() {
                let html = HSTRING::from(INLINE_TEST_HTML);
                let _ = unsafe { wv.NavigateToString(&html) };
            } else {
                let wurl = HSTRING::from(url.trim());
                let _ = unsafe { wv.Navigate(&wurl) };
            }
            self.pending_url = None;
        }
    }

    fn stop_playback(&mut self) {
        self.pending_url = Some("about:blank".to_string());
        if let Some(ref wv) = self.webview {
            let blank = HSTRING::from("about:blank");
            let _ = unsafe { wv.Navigate(&blank) };
            self.pending_url = None;
        }
        self.surface.clear_transparent();
    }

    fn apply_muted(&mut self, muted: bool) {
        self.pending_muted = muted;
        if let Some(ref wv) = self.webview {
            if let Ok(wv8) = wv.cast::<ICoreWebView2_8>() {
                let _ = unsafe { wv8.SetIsMuted(muted) };
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_sta_thread(
    surface: Arc<D3d11SharedSurface>,
    width: u32,
    height: u32,
    rx: mpsc::Receiver<WorkerCommand>,
    hwnd_out: Arc<Mutex<usize>>,
    _playing: Arc<AtomicBool>,
    last_error: Arc<Mutex<Option<String>>>,
    ready_tx: mpsc::Sender<Result<usize, String>>,
) {
    unsafe {
        let _ = RoInitialize(RO_INIT_SINGLETHREADED);
    }

    let setup = unsafe { init_sta_components(&surface, width, height, Arc::clone(&last_error)) };
    let sta_rc = match setup {
        Ok(state) => {
            let raw_hwnd = state.hwnd.0 as usize;
            *hwnd_out.lock() = raw_hwnd;
            let _ = ready_tx.send(Ok(raw_hwnd));
            Rc::new(RefCell::new(state))
        }
        Err(e) => {
            *last_error.lock() = Some(e.clone());
            let _ = ready_tx.send(Err(e));
            unsafe {
                RoUninitialize();
            }
            return;
        }
    };

    if let Err(e) = unsafe { start_webview2_async(&sta_rc) } {
        *last_error.lock() = Some(e);
    }

    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.message == WM_WV2_COMMAND {
                let mut should_quit = false;
                while let Ok(cmd) = rx.try_recv() {
                    match cmd {
                        WorkerCommand::Navigate(url) => {
                            sta_rc.borrow_mut().navigate_or_queue(url);
                        }
                        WorkerCommand::Stop => {
                            sta_rc.borrow_mut().stop_playback();
                        }
                        WorkerCommand::SetMuted(muted) => {
                            sta_rc.borrow_mut().apply_muted(muted);
                        }
                        WorkerCommand::Shutdown => {
                            should_quit = true;
                        }
                    }
                }
                if should_quit {
                    let hwnd = {
                        let mut sta = sta_rc.borrow_mut();
                        sta._capture_session = None;
                        sta._frame_pool = None;
                        sta.webview = None;
                        sta.comp_controller = None;
                        if let Some(ctrl) = sta.controller.take() {
                            let _ = ctrl.Close();
                        }
                        sta.hwnd
                    };
                    let _ = DestroyWindow(hwnd);
                    break;
                }
            } else {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    *hwnd_out.lock() = 0;
    drop(sta_rc);
    unsafe {
        RoUninitialize();
    }
}

unsafe fn init_sta_components(
    surface: &Arc<D3d11SharedSurface>,
    width: u32,
    height: u32,
    last_error: Arc<Mutex<Option<String>>>,
) -> Result<StaState, String> {
    let dq_opts = DispatcherQueueOptions {
        dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
        threadType: DQTYPE_THREAD_CURRENT,
        apartmentType: DQTAT_COM_NONE,
    };
    let dq_controller = CreateDispatcherQueueController(dq_opts)
        .map_err(|e| format!("CreateDispatcherQueueController failed: {e}"))?;

    let hinst = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW failed: {e}"))?;

    // Hidden parent window using built-in "Static" class (permanent user32 wndproc, safe across DLL unloads).
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        w!("Static"),
        w!("SlobsNativeAlertWebView2"),
        WS_POPUP,
        0,
        0,
        width as i32,
        height as i32,
        None,
        None,
        hinst,
        None,
    )
    .map_err(|e| format!("CreateWindowExW failed: {e}"))?;

    let compositor =
        Compositor::new().map_err(|e| format!("Compositor::new failed: {e}"))?;
    let root_visual = compositor
        .CreateContainerVisual()
        .map_err(|e| format!("CreateContainerVisual failed: {e}"))?;
    root_visual
        .SetSize(Vector2 {
            X: width as f32,
            Y: height as f32,
        })
        .map_err(|e| format!("ContainerVisual::SetSize failed: {e}"))?;

    let dxgi_device: IDXGIDevice = surface
        .device()
        .cast()
        .map_err(|e| format!("IDXGIDevice cast failed: {e}"))?;

    let winrt_device: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device)
        .map_err(|e| format!("CreateDirect3D11DeviceFromDXGIDevice failed: {e}"))?
        .cast()
        .map_err(|e| format!("IDirect3DDevice cast failed: {e}"))?;

    let visual_base: Visual = root_visual
        .cast()
        .map_err(|e| format!("Visual cast failed: {e}"))?;
    let item = GraphicsCaptureItem::CreateFromVisual(&visual_base)
        .map_err(|e| format!("GraphicsCaptureItem::CreateFromVisual failed: {e}"))?;

    let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
        &winrt_device,
        DirectXPixelFormat::B8G8R8A8UIntNormalized,
        2,
        SizeInt32 {
            Width: (width as i32).max(1),
            Height: (height as i32).max(1),
        },
    )
    .map_err(|e| format!("CreateFreeThreaded failed: {e}"))?;

    let surf_cb = Arc::clone(surface);
    frame_pool
        .FrameArrived(&TypedEventHandler::new(
            move |sender: &Option<Direct3D11CaptureFramePool>, _| {
                let Some(pool) = sender.as_ref() else {
                    return Ok(());
                };
                if let Ok(frame) = pool.TryGetNextFrame() {
                    if let Ok(winrt_surf) = frame.Surface() {
                        if let Ok(access) = winrt_surf.cast::<IDirect3DDxgiInterfaceAccess>() {
                            if let Ok(tex) = access.GetInterface::<ID3D11Texture2D>() {
                                surf_cb.copy_from_texture(&tex);
                            }
                        }
                    }
                }
                Ok(())
            },
        ))
        .map_err(|e| format!("FrameArrived subscribe failed: {e}"))?;

    let session = frame_pool
        .CreateCaptureSession(&item)
        .map_err(|e| format!("CreateCaptureSession failed: {e}"))?;
    let _ = session.SetIsBorderRequired(false);
    let _ = session.SetIsCursorCaptureEnabled(false);
    session
        .StartCapture()
        .map_err(|e| format!("StartCapture failed: {e}"))?;

    Ok(StaState {
        hwnd,
        width,
        height,
        surface: Arc::clone(surface),
        _dq_controller: dq_controller,
        _compositor: compositor,
        root_visual,
        comp_controller: None,
        controller: None,
        webview: None,
        _frame_pool: Some(frame_pool),
        _capture_session: Some(session),
        pending_url: None,
        pending_muted: false,
        last_error,
    })
}

unsafe fn start_webview2_async(sta_rc: &Rc<RefCell<StaState>>) -> Result<(), String> {
    let user_data = user_data_dir();
    let _ = std::fs::create_dir_all(&user_data);
    let user_data_h = HSTRING::from(user_data.to_string_lossy().as_ref());

    let opts = CoreWebView2EnvironmentOptions::default();
    opts.set_additional_browser_arguments(load_browser_args_from_settings());
    let opts_iface: webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2EnvironmentOptions =
        opts.into();

    let sta_weak = Rc::downgrade(sta_rc);
    let env_handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
        move |res: Result<(), WinError>, env: Option<ICoreWebView2Environment>| {
            let Some(sta_ref) = sta_weak.upgrade() else {
                return Ok(());
            };
            if let Err(e) = res {
                *sta_ref.borrow().last_error.lock() =
                    Some(format!("WebView2 environment error: {e}"));
                return Ok(());
            }
            let Some(env) = env else {
                return Ok(());
            };
            let Ok(env3) = env.cast::<ICoreWebView2Environment3>() else {
                *sta_ref.borrow().last_error.lock() =
                    Some("ICoreWebView2Environment3 unavailable".to_string());
                return Ok(());
            };

            let hwnd = sta_ref.borrow().hwnd;
            let sta_weak2 = Rc::downgrade(&sta_ref);
            let ctrl_handler =
                CreateCoreWebView2CompositionControllerCompletedHandler::create(Box::new(
                    move |res: Result<(), WinError>,
                          comp_ctrl: Option<ICoreWebView2CompositionController>| {
                        let Some(sta_ref2) = sta_weak2.upgrade() else {
                            return Ok(());
                        };
                        if let Err(e) = res {
                            *sta_ref2.borrow().last_error.lock() =
                                Some(format!("WebView2 CompositionController error: {e}"));
                            return Ok(());
                        }
                        let Some(comp_ctrl) = comp_ctrl else {
                            return Ok(());
                        };

                        let mut sta = sta_ref2.borrow_mut();
                        if let Ok(unk) = sta.root_visual.cast::<IUnknown>() {
                            if let Err(e) = comp_ctrl.SetRootVisualTarget(&unk) {
                                *sta.last_error.lock() =
                                    Some(format!("SetRootVisualTarget failed: {e}"));
                            }
                        }

                        if let Ok(ctrl) = comp_ctrl.cast::<ICoreWebView2Controller>() {
                            if let Ok(ctrl2) = ctrl.cast::<ICoreWebView2Controller2>() {
                                let _ = ctrl2.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR {
                                    A: 0,
                                    R: 0,
                                    G: 0,
                                    B: 0,
                                });
                            }
                            let _ = ctrl.SetBounds(RECT {
                                left: 0,
                                top: 0,
                                right: sta.width as i32,
                                bottom: sta.height as i32,
                            });
                            let _ = ctrl.SetIsVisible(true);

                            if let Ok(wv) = ctrl.CoreWebView2() {
                                if let Ok(wv8) = wv.cast::<ICoreWebView2_8>() {
                                    let _ = wv8.SetIsMuted(sta.pending_muted);
                                }
                                let pending = sta.pending_url.take();
                                sta.webview = Some(wv);
                                if let Some(u) = pending {
                                    sta.navigate_or_queue(u);
                                }
                            }
                            sta.controller = Some(ctrl);
                        }
                        sta.comp_controller = Some(comp_ctrl);
                        Ok(())
                    },
                ));

            let _ = env3.CreateCoreWebView2CompositionController(hwnd, &ctrl_handler);
            Ok(())
        },
    ));

    CreateCoreWebView2EnvironmentWithOptions(
        PCWSTR::null(),
        &user_data_h,
        &opts_iface,
        &env_handler,
    )
    .map_err(|e| format!("CreateCoreWebView2EnvironmentWithOptions failed: {e}"))?;

    Ok(())
}

fn current_backend_dir() -> PathBuf {
    let mut hmodule = HMODULE::default();
    let ok = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(run_sta_thread as *const () as *const u16),
            &mut hmodule,
        )
    };
    if ok.is_ok() && !hmodule.is_invalid() {
        let mut buf = vec![0u16; 4096];
        let len = unsafe { GetModuleFileNameW(hmodule, &mut buf) } as usize;
        if len > 0 && len < buf.len() {
            let dll_path = PathBuf::from(String::from_utf16_lossy(&buf[..len]));
            if let Some(parent) = dll_path.parent() {
                return parent.to_path_buf();
            }
        }
    }

    if let Ok(appdata) = std::env::var("APPDATA") {
        PathBuf::from(appdata)
            .join("better-alerts")
            .join("streamlabs")
            .join("webview2-gpu")
    } else {
        std::env::temp_dir().join("better-alerts-webview2")
    }
}

fn user_data_dir() -> PathBuf {
    current_backend_dir().join("userdata")
}

fn load_browser_args_from_settings() -> String {
    let backend_dir = current_backend_dir();
    let parent_settings = backend_dir
        .parent()
        .map(|p| p.join("settings.json"))
        .filter(|p| p.is_file());
    let settings_path = parent_settings.unwrap_or_else(|| backend_dir.join("settings.json"));

    let mut force_gpu = true;
    let mut disable_bg = true;
    let mut allow_autoplay = true;
    let mut extra = String::new();

    if let Ok(raw) = std::fs::read_to_string(&settings_path) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(b) = val.get("force_gpu").and_then(|v| v.as_bool()) {
                force_gpu = b;
            }
            if let Some(b) = val
                .get("disable_background_throttling")
                .and_then(|v| v.as_bool())
            {
                disable_bg = b;
            }
            if let Some(b) = val.get("allow_autoplay").and_then(|v| v.as_bool()) {
                allow_autoplay = b;
            }
            if let Some(s) = val.get("extra_browser_args").and_then(|v| v.as_str()) {
                extra = s.trim().to_string();
            }
        }
    }

    let mut args: Vec<&str> = Vec::new();
    if allow_autoplay {
        args.push("--autoplay-policy=no-user-gesture-required");
    }
    if disable_bg {
        args.push("--disable-background-timer-throttling");
        args.push("--disable-renderer-backgrounding");
        args.push("--disable-backgrounding-occluded-windows");
    }
    if force_gpu {
        args.push("--ignore-gpu-blocklist");
    }
    if !extra.is_empty() {
        args.push(&extra);
    }
    args.join(" ")
}
