use alert_backend_abi::{read_c_buf, ALERT_CAP_WEB_URL_NATIVE, ALERT_OK};
use alert_engine_core::backend_loader::LoadedBackend;
use alert_engine_core::slobs_ui_patcher::patch_asar_file;
use std::ffi::{c_void, CString};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::time::Duration;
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

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let cmd = args.get(1).map(|s| s.as_str()).unwrap_or("help");

    let res = match cmd {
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
        _ => {
            println!("Usage: alert-harness <verify-webview2 | verify-slobs-patch [app.asar]>");
            Ok(())
        }
    };

    if let Err(e) = res {
        eprintln!("FAILED: {e}");
        std::process::exit(1);
    }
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
    println!(
        "SLOBS UI PATCH CHECK PASSED (src={}, modified_on_first_pass={first}, idempotent_second_pass=true)",
        src_asar.display()
    );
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

    verify_capture_e2e(&wv2_dll, host_ptr)?;
    println!("WEBVIEW2 GPU CHECK PASSED (2/2 load/unload passes + live capture)");
    Ok(())
}

fn verify_capture_e2e(wv2_dll: &PathBuf, host_ptr: *mut c_void) -> Result<(), String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("TcpListener bind failed: {e}"))?;
    let _ = listener.set_nonblocking(true);
    let addr = listener
        .local_addr()
        .map_err(|e| format!("local_addr failed: {e}"))?;

    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let done_srv = std::sync::Arc::clone(&done);
    let srv = std::thread::spawn(move || {
        while !done_srv.load(std::sync::atomic::Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut s, _)) => {
                    let _ = s.set_nonblocking(false);
                    let mut req_buf = [0u8; 1024];
                    let n = s.read(&mut req_buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&req_buf[..n]);
                    if req.starts_with("GET /sse") {
                        let pkt = r#"42["event",{"for":"streamlabs","type":"donation","message":[{"name":"Kevin","amount":92}]}]"#;
                        let body = format!("data: {pkt}\n\n");
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n{body}"
                        );
                        let _ = s.write_all(resp.as_bytes());
                        std::thread::sleep(Duration::from_millis(150));
                    } else {
                        let html = r#"<!doctype html><html><body><script>
const es = new EventSource('/sse');
es.onmessage = function(ev) { document.body.setAttribute('data-ev', ev.data); };
</script></body></html>"#;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
                            html.len()
                        );
                        let _ = s.write_all(resp.as_bytes());
                    }
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(_) => break,
            }
        }
    });

    let mut wv2 = LoadedBackend::load("webview2-gpu", wv2_dll)?;
    let rc = wv2.init(host_ptr, 320, 180, 60);
    if rc != ALERT_OK {
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = srv.join();
        return Err(format!("capture test init returned {rc}"));
    }
    let set_rc = wv2.set_filter_json(r#"{"mode":"allow_only","listening":true,"signatures":[]}"#);
    if set_rc != ALERT_OK {
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = srv.join();
        return Err(format!("set_filter_json returned {set_rc}"));
    }
    let url = CString::new(format!("http://{addr}/")).unwrap();
    let empty_json = CString::new("{}").unwrap();
    let vt = wv2.vtable();
    (vt.play)(vt.instance, url.as_ptr(), empty_json.as_ptr(), true);

    let mut captured: Option<String> = None;
    for _ in 0..80 {
        std::thread::sleep(Duration::from_millis(100));
        if let Some(msg) = wv2.poll_captured_alert() {
            captured = Some(msg);
            break;
        }
    }
    done.store(true, std::sync::atomic::Ordering::Relaxed);
    drop(wv2);
    let _ = srv.join();

    let cap = captured.ok_or("Timed out waiting for WebView2 alert capture event")?;
    if !cap.contains("donation") {
        return Err(format!("Expected captured alert to include 'donation', got: {cap}"));
    }
    println!("  Live WebView2 capture E2E verified: {cap}");
    Ok(())
}
