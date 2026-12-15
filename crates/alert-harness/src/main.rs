use alert_backend_abi::{read_c_buf, ALERT_CAP_WEB_URL_NATIVE, ALERT_ERR_RUNTIME_MISSING, ALERT_OK};
use alert_engine_core::alert_client::{mask_url_secrets, AlertClient, ConnectionState};
use alert_engine_core::asset_cache::AssetCache;
use alert_engine_core::backend_loader::LoadedBackend;
use alert_engine_core::queue::AlertQueue;
use alert_engine_core::slobs_ui_patcher::patch_asar_file;
use futures_util::{SinkExt, StreamExt};
use sha2::{Digest, Sha256};
use std::ffi::{c_void, CString};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;
use windows::core::Interface;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE,
    D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let cmd = args.get(1).map(|s| s.as_str()).unwrap_or("help");

    let res = match cmd {
        "verify-backends" => verify_backends(),
        "verify-webview2" => verify_webview2(),
        "verify-slobs-patch" => {
            let asar = args
                .get(2)
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    PathBuf::from(r"C:\Program Files\Streamlabs OBS\resources\app.asar.bak")
                });
            verify_slobs_patch(&asar)
        }
        "verify-client" => verify_client().await,
        "verify-tikfinity" => {
            let url = args
                .get(2)
                .cloned()
                .unwrap_or_else(|| "https://widgets.tikfinity.com/JGFspy36A4".to_string());
            verify_tikfinity(&url).await
        }
        "mock-server" => {
            let port = parse_port(&args).unwrap_or(8765);
            let auto = args.iter().any(|a| a == "--auto");
            run_mock_server(port, auto).await
        }
        _ => {
            println!("Usage: alert-harness <verify-backends | verify-client | mock-server [--port 8765] [--auto]>");
            Ok(())
        }
    };

    if let Err(e) = res {
        eprintln!("FAILED: {e}");
        std::process::exit(1);
    }
}

fn parse_port(args: &[String]) -> Option<u16> {
    args.windows(2)
        .find(|w| w[0] == "--port")
        .and_then(|w| w[1].parse::<u16>().ok())
}

fn verify_slobs_patch(src_asar: &PathBuf) -> Result<(), String> {
    let tmp = std::env::temp_dir().join("alert_harness_slobs_verify.asar");
    fs::copy(src_asar, &tmp)
        .map_err(|e| format!("Failed copying {} to temp: {e}", src_asar.display()))?;
    let first = patch_asar_file(&tmp, &tmp)?;
    let second = patch_asar_file(&tmp, &tmp)?;
    let _ = fs::remove_file(&tmp);
    let _ = fs::remove_file(PathBuf::from(format!("{}.bak", tmp.display())));
    if second {
        return Err("Second patch pass should be a no-op (idempotency failed)".into());
    }
    println!("SLOBS UI PATCH CHECK PASSED (src={}, modified_on_first_pass={first}, idempotent_second_pass=true)", src_asar.display());
    Ok(())
}

fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn create_host_d3d11() -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
    let levels = [D3D_FEATURE_LEVEL_11_0];
    let mut dev = None;
    let mut ctx = None;

    let hw = unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            None,
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            Some(&mut ctx),
        )
    };
    if hw.is_ok() {
        return Ok((dev.unwrap(), ctx.unwrap()));
    }

    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_WARP,
            None,
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            Some(&mut ctx),
        )
        .map_err(|e| format!("D3D11CreateDevice failed: {e}"))?;
    }
    Ok((dev.unwrap(), ctx.unwrap()))
}

fn read_shared_texture_nonzero_count(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    shared_handle: u64,
    width: u32,
    height: u32,
) -> Result<usize, String> {
    if shared_handle == 0 {
        return Err("shared_handle was 0".to_string());
    }

    unsafe {
        let mut shared_tex: Option<ID3D11Texture2D> = None;
        device
            .OpenSharedResource(HANDLE(shared_handle as *mut c_void), &mut shared_tex)
            .map_err(|e| format!("OpenSharedResource failed: {e}"))?;
        let shared_tex = shared_tex.ok_or("OpenSharedResource returned null")?;

        let staging_desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut staging: Option<ID3D11Texture2D> = None;
        device
            .CreateTexture2D(&staging_desc, None, Some(&mut staging))
            .map_err(|e| format!("CreateTexture2D(staging) failed: {e}"))?;
        let staging = staging.unwrap();

        context.CopyResource(&staging, &shared_tex);

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .map_err(|e| format!("Map staging texture failed: {e}"))?;

        let mut nonzero = 0usize;
        let row_bytes = (width as usize) * 4;
        for y in 0..(height as usize) {
            let row_ptr = (mapped.pData as *const u8).add(y * mapped.RowPitch as usize);
            let row = std::slice::from_raw_parts(row_ptr, row_bytes);
            nonzero += row.iter().filter(|&&b| b != 0).count();
        }
        context.Unmap(&staging, 0);
        Ok(nonzero)
    }
}

fn verify_backends() -> Result<(), String> {
    let dir = exe_dir();
    let (host_dev, host_ctx) = create_host_d3d11()?;
    let host_ptr = host_dev.as_raw();

    // 1. Verify backend_test_pattern.dll
    let tp_dll = dir.join("backend_test_pattern.dll");
    println!("Loading {}", tp_dll.display());
    let mut tp = LoadedBackend::load("test-pattern", &tp_dll)?;
    let rc = tp.init(host_ptr, 640, 360, 60);
    if rc != ALERT_OK {
        return Err(format!("test-pattern init returned {rc}"));
    }
    let caps = tp
        .capabilities()
        .ok_or("test-pattern get_capabilities failed")?;
    println!(
        "  [test-pattern] {} v{} | hw_accel={} | status={}",
        read_c_buf(&caps.display_name),
        read_c_buf(&caps.version),
        caps.hw_accel_active,
        read_c_buf(&caps.status_message)
    );

    let overlay = CString::new(
        r##"{"title":"NEW FOLLOWER","username":"HarnessUser","message":"D3D11 Zero-Copy OK!","accent_color":"#00FFAA"}"##,
    )
    .unwrap();
    let empty = CString::new("").unwrap();
    let vt = tp.vtable();
    let play_rc = (vt.play)(vt.instance, empty.as_ptr(), overlay.as_ptr(), false);
    if play_rc != ALERT_OK {
        return Err(format!("test-pattern play returned {play_rc}"));
    }

    for _ in 0..25 {
        (vt.tick)(vt.instance, 16_666_667);
    }

    let handle = (vt.get_shared_texture_handle)(vt.instance);
    let nonzero = read_shared_texture_nonzero_count(&host_dev, &host_ctx, handle, 640, 360)?;
    if nonzero == 0 {
        return Err("Expected non-zero RGBA pixels in D3D11 shared texture during playback".into());
    }
    println!("  D3D11 OpenSharedResource verified: {nonzero} non-zero RGBA bytes rendered");

    let mut pcm = vec![0.0_f32; 1024 * 2];
    let mut sr = 0u32;
    let mut ch = 0u32;
    let frames = (vt.pull_audio_pcm)(vt.instance, pcm.as_mut_ptr(), 1024, &mut sr, &mut ch);
    if frames == 0 || !pcm.iter().any(|&s| s.abs() > 0.0001) {
        return Err("Expected non-zero float32 PCM chime audio frames".into());
    }
    println!("  PCM audio pull verified: {frames} frames @ {sr} Hz ({ch} ch)");

    (vt.stop)(vt.instance);
    (vt.tick)(vt.instance, 16_666_667);
    let cleared_nonzero =
        read_shared_texture_nonzero_count(&host_dev, &host_ctx, handle, 640, 360)?;
    if cleared_nonzero != 0 {
        return Err(format!(
            "Expected transparent frame after stop(), got {cleared_nonzero} non-zero bytes"
        ));
    }
    println!("  Transparent clear after stop() verified");
    drop(tp);

    // 2. Verify backend_mpv_pro.dll
    let mpv_dll = dir.join("backend_mpv_pro.dll");
    println!("Loading {}", mpv_dll.display());
    let mut mpv = LoadedBackend::load("mpv-pro", &mpv_dll)?;
    let mpv_rc = mpv.init(host_ptr, 640, 360, 60);
    if mpv_rc != ALERT_OK {
        return Err(format!("mpv-pro init returned {mpv_rc}"));
    }
    let mpv_caps = mpv
        .capabilities()
        .ok_or("mpv-pro get_capabilities failed")?;
    println!(
        "  [mpv-pro] {} v{} | runtime_available={} | status={}",
        read_c_buf(&mpv_caps.display_name),
        read_c_buf(&mpv_caps.version),
        mpv_caps.runtime_available,
        read_c_buf(&mpv_caps.status_message)
    );
    if !mpv_caps.runtime_available {
        let mvt = mpv.vtable();
        let media = CString::new("missing.webm").unwrap();
        let prc = (mvt.play)(mvt.instance, media.as_ptr(), empty.as_ptr(), false);
        if prc != ALERT_ERR_RUNTIME_MISSING {
            return Err(format!(
                "Expected ALERT_ERR_RUNTIME_MISSING (-6) when libmpv-2.dll absent, got {prc}"
            ));
        }
        println!("  mpv-pro graceful missing-runtime check verified");
    }
    drop(mpv);

    println!("ALL BACKEND CHECKS PASSED");
    Ok(())
}

fn read_shared_texture_alpha_stats(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    shared_handle: u64,
    width: u32,
    height: u32,
) -> Result<(usize, usize), String> {
    if shared_handle == 0 {
        return Err("shared_handle was 0".to_string());
    }
    unsafe {
        let mut shared_tex: Option<ID3D11Texture2D> = None;
        device
            .OpenSharedResource(HANDLE(shared_handle as *mut c_void), &mut shared_tex)
            .map_err(|e| format!("OpenSharedResource failed: {e}"))?;
        let shared_tex = shared_tex.ok_or("OpenSharedResource returned null")?;

        let mut shared_desc = D3D11_TEXTURE2D_DESC::default();
        shared_tex.GetDesc(&mut shared_desc);
        shared_desc.Usage = D3D11_USAGE_STAGING;
        shared_desc.BindFlags = 0;
        shared_desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        shared_desc.MiscFlags = 0;

        let mut staging: Option<ID3D11Texture2D> = None;
        device
            .CreateTexture2D(&shared_desc, None, Some(&mut staging))
            .map_err(|e| format!("CreateTexture2D(staging) failed: {e}"))?;
        let staging = staging.unwrap();

        context.CopyResource(&staging, &shared_tex);

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .map_err(|e| format!("Map staging texture failed: {e}"))?;

        let mut opaque_pixels = 0usize;
        let mut transparent_pixels = 0usize;
        let row_bytes = (width as usize) * 4;
        for y in 0..(height as usize) {
            let row_ptr = (mapped.pData as *const u8).add(y * mapped.RowPitch as usize);
            let row = std::slice::from_raw_parts(row_ptr, row_bytes);
            for px in row.chunks_exact(4) {
                if px[3] == 0 {
                    transparent_pixels += 1;
                } else {
                    opaque_pixels += 1;
                }
            }
        }
        context.Unmap(&staging, 0);
        Ok((opaque_pixels, transparent_pixels))
    }
}

fn verify_webview2() -> Result<(), String> {
    let dir = exe_dir();
    let (host_dev, host_ctx) = create_host_d3d11()?;
    let host_ptr = host_dev.as_raw();

    let wv2_dll = dir.join("backend_webview2_gpu.dll");
    let empty = CString::new("").unwrap();
    let empty_json = CString::new("{}").unwrap();

    for pass in 1..=2 {
        println!("Pass {pass}/2: Loading {}", wv2_dll.display());
        let mut wv2 = LoadedBackend::load("webview2-gpu", &wv2_dll)?;
        let rc = wv2.init(host_ptr, 640, 360, 60);
        let caps = wv2
            .capabilities()
            .ok_or("webview2-gpu get_capabilities failed")?;
        println!(
            "  [webview2-gpu] {} v{} | hw_accel={} | web_native={} | status={}",
            read_c_buf(&caps.display_name),
            read_c_buf(&caps.version),
            caps.hw_accel_active,
            (caps.flags & ALERT_CAP_WEB_URL_NATIVE) != 0,
            read_c_buf(&caps.status_message)
        );
        if rc != ALERT_OK {
            return Err(format!(
                "webview2-gpu init returned {rc}: {}",
                read_c_buf(&caps.status_message)
            ));
        }
        if (caps.flags & ALERT_CAP_WEB_URL_NATIVE) == 0 {
            return Err("Expected ALERT_CAP_WEB_URL_NATIVE flag".into());
        }

        let vt = wv2.vtable();
        let play_rc = (vt.play)(vt.instance, empty.as_ptr(), empty_json.as_ptr(), false);
        if play_rc != ALERT_OK {
            return Err(format!("webview2-gpu play returned {play_rc}"));
        }

        let handle = (vt.get_shared_texture_handle)(vt.instance);
        let mut got_frame = false;
        for _ in 0..60 {
            std::thread::sleep(Duration::from_millis(100));
            let (opaque, transparent) =
                read_shared_texture_alpha_stats(&host_dev, &host_ctx, handle, 640, 360)?;
            if opaque > 0 && transparent > 0 {
                println!(
                    "  Pass {pass} WGC D3D11 capture verified: opaque_pixels={opaque}, transparent_pixels={transparent}"
                );
                got_frame = true;
                break;
            }
        }
        if !got_frame {
            let caps_now = wv2.capabilities().unwrap_or_default();
            return Err(format!(
                "Pass {pass} timed out waiting for WebView2 WGC frames (status: {})",
                read_c_buf(&caps_now.status_message)
            ));
        }

        (vt.stop)(vt.instance);
        std::thread::sleep(Duration::from_millis(100));
        let (opaque_after, transparent_after) =
            read_shared_texture_alpha_stats(&host_dev, &host_ctx, handle, 640, 360)?;
        if opaque_after != 0 {
            return Err(format!(
                "Pass {pass} expected 0 opaque pixels after stop(), got {opaque_after}"
            ));
        }
        println!(
            "  Pass {pass} transparent clear after stop() verified (transparent_pixels={transparent_after})"
        );
        drop(wv2);
    }

    println!("WEBVIEW2 GPU CHECK PASSED (2/2 load/unload passes)");
    Ok(())
}

async fn verify_client() -> Result<(), String> {
    let masked = mask_url_secrets("ws://127.0.0.1:9000/events?token=secret123&channel=live");
    if masked.contains("secret123") || !masked.contains("token=***") {
        return Err(format!("URL secret masking failed: {masked}"));
    }
    println!("URL masking verified: {masked}");

    let asset_bytes = b"WEBM_MOCK_BINARY_PAYLOAD_1234567890".to_vec();
    let mut hasher = Sha256::new();
    hasher.update(&asset_bytes);
    let asset_sha = hex::encode(hasher.finalize());

    // Start local HTTP server (serves /alerts/test.webm and /sse)
    let http_listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| e.to_string())?;
    let http_addr = http_listener.local_addr().map_err(|e| e.to_string())?;
    let asset_clone = asset_bytes.clone();
    let http_task = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = http_listener.accept().await else {
                break;
            };
            let asset_data = asset_clone.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 2048];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.starts_with("GET /alerts/test.webm") {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        asset_data.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(&asset_data).await;
                } else if req.starts_with("GET /sse") {
                    let hdr = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let ev = "event: alert\ndata: {\"event\":\"sse_sub\",\"overlay\":{\"username\":\"SseUser\"}}\n\n";
                    let _ = sock.write_all(ev.as_bytes()).await;
                    tokio::time::sleep(Duration::from_secs(2)).await;
                } else {
                    let _ = sock
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                        .await;
                }
            });
        }
    });

    // Start local WebSocket server
    let ws_listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| e.to_string())?;
    let ws_addr = ws_listener.local_addr().map_err(|e| e.to_string())?;
    let asset_url = format!("http://{http_addr}/alerts/test.webm");
    let ws_payload = format!(
        r#"{{"event":"follow","media_url":"{asset_url}","sha256":"{asset_sha}","volume":0.9,"overlay":{{"username":"WsViewer","text":"followed!"}}}}"#
    );
    let ws_task = tokio::spawn(async move {
        if let Ok((stream, _)) = ws_listener.accept().await {
            if let Ok(mut ws) = accept_async(stream).await {
                let _ = ws.send(Message::Text(ws_payload)).await;
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        }
    });

    let cache_dir =
        std::env::temp_dir().join(format!("slobs_harness_cache_{}", std::process::id()));
    let queue = AlertQueue::new();
    let cache = AssetCache::new(cache_dir.clone());
    let mut client = AlertClient::new(queue.clone(), cache, Arc::new(|| {}));

    let ws_url = format!("ws://{ws_addr}/events?token=secret123");
    client.update_endpoint(&ws_url, "");

    let mut received_ws = None;
    for _ in 0..50 {
        if let Some(p) = queue.pop() {
            received_ws = Some(p);
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let ws_alert = received_ws.ok_or("Timed out waiting for WebSocket alert in queue")?;
    let cached_path = ws_alert
        .media_path
        .as_deref()
        .ok_or("Expected cached local media_path for remote media_url")?;
    let disk_bytes = fs::read(cached_path).map_err(|e| format!("Failed reading cached file: {e}"))?;
    if disk_bytes != asset_bytes {
        return Err("Cached asset bytes did not match HTTP server payload".into());
    }
    if ws_alert.overlay.username.as_deref() != Some("WsViewer") {
        return Err("Unexpected overlay username".into());
    }
    println!("WebSocket + AssetCache verified (cached at {cached_path})");

    // Verify SSE ingestion
    let sse_url = format!("http://{http_addr}/sse?token=topsecret");
    client.update_endpoint(&sse_url, "");

    let mut received_sse = None;
    for _ in 0..50 {
        if let Some(p) = queue.pop() {
            received_sse = Some(p);
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let sse_alert = received_sse.ok_or("Timed out waiting for SSE alert in queue")?;
    if sse_alert.overlay.username.as_deref() != Some("SseUser") {
        return Err("Unexpected SSE overlay username".into());
    }
    if client.status() != ConnectionState::Connected {
        println!("  Note: SSE state after stream read: {:?}", client.status());
    }
    println!("SSE ingestion verified");

    client.disconnect();
    drop(client);
    ws_task.abort();
    http_task.abort();
    let _ = fs::remove_dir_all(&cache_dir);

    println!("ALL CLIENT CHECKS PASSED");
    Ok(())
}

async fn verify_tikfinity(url: &str) -> Result<(), String> {
    let cache_dir =
        std::env::temp_dir().join(format!("slobs_tf_cache_{}", std::process::id()));
    let queue = AlertQueue::new();
    let cache = AssetCache::new(cache_dir.clone());
    let mut client = AlertClient::new(queue, cache, Arc::new(|| {}));
    client.update_endpoint(url, "");

    for _ in 0..80 {
        let st = client.status();
        match st {
            ConnectionState::Connected => {
                println!("TikFinity Socket.IO Connected: {}", client.status_text());
                client.disconnect();
                drop(client);
                let _ = fs::remove_dir_all(&cache_dir);
                return Ok(());
            }
            ConnectionState::AuthError(msg) => {
                client.disconnect();
                drop(client);
                let _ = fs::remove_dir_all(&cache_dir);
                return Err(format!("TikFinity AuthError: {msg}"));
            }
            _ => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }

    let last = client.status_text();
    client.disconnect();
    drop(client);
    let _ = fs::remove_dir_all(&cache_dir);
    Err(format!("Timed out waiting for TikFinity Connected state (last: {last})"))
}

async fn run_mock_server(port: u16, auto: bool) -> Result<(), String> {
    let addr = format!("127.0.0.1:{port}");
    let listener = TcpListener::bind(&addr).await.map_err(|e| e.to_string())?;
    println!("Mock Alert WebSocket listening at ws://{addr}/events");
    println!("Paste ws://{addr}/events into Native Alert Player -> Alert Endpoint URL");

    let (tx, _rx) = tokio::sync::broadcast::channel::<String>(16);
    let tx_input = tx.clone();

    if auto {
        tokio::spawn(async move {
            let mut n = 1u64;
            loop {
                tokio::time::sleep(Duration::from_secs(7)).await;
                let msg = format!(
                    r##"{{"action":"play","alert_id":"auto_{n}","volume":0.85,"overlay":{{"title":"NEW SUBSCRIBER!","username":"Viewer_{n}","message":"Auto test alert #{n}","accent_color":"#00FFAA"}}}}"##
                );
                let _ = tx_input.send(msg);
                n += 1;
            }
        });
    } else {
        println!("Press ENTER in this terminal anytime to trigger an alert (Ctrl+C to quit)...");
        std::thread::spawn(move || {
            let mut line = String::new();
            let mut n = 1u64;
            while std::io::stdin().read_line(&mut line).is_ok() {
                line.clear();
                let msg = format!(
                    r##"{{"action":"play","alert_id":"manual_{n}","volume":0.85,"overlay":{{"title":"NEW FOLLOWER!","username":"TestViewer_{n}","message":"Thanks for streaming!","accent_color":"#FF33AA"}}}}"##
                );
                let _ = tx_input.send(msg);
                n += 1;
            }
        });
    }

    loop {
        let (stream, peer) = listener.accept().await.map_err(|e| e.to_string())?;
        let mut rx = tx.subscribe();
        tokio::spawn(async move {
            println!("Client connected: {peer}");
            let Ok(mut ws) = accept_async(stream).await else {
                return;
            };
            let welcome = r##"{"action":"play","alert_id":"welcome","volume":0.7,"overlay":{"title":"CONNECTED!","username":"MockServer","message":"WebSocket link established","accent_color":"#00FFAA"}}"##;
            let _ = ws.send(Message::Text(welcome.to_string())).await;

            loop {
                tokio::select! {
                    Ok(payload) = rx.recv() => {
                        if ws.send(Message::Text(payload)).await.is_err() {
                            break;
                        }
                    }
                    incoming = ws.next() => {
                        if matches!(incoming, None | Some(Err(_)) | Some(Ok(Message::Close(_)))) {
                            break;
                        }
                    }
                }
            }
            println!("Client disconnected: {peer}");
        });
    }
}
