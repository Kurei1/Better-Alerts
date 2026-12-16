use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;

use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use windows::core::{w, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetTimeouts, URL_COMPONENTS, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
    WINHTTP_FLAG_SECURE, WINHTTP_QUERY_CONTENT_TYPE, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE,
};

const MAX_CONCURRENT_DOWNLOADS: usize = 4;
const MAX_CACHE_FILE_BYTES: u64 = 150 * 1024 * 1024;
const OPEN_RANGE_THRESHOLD_BYTES: u64 = 8 * 1024 * 1024;
const OPEN_RANGE_CHUNK_BYTES: u64 = 4 * 1024 * 1024;

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(1);

pub struct CachedResponse {
    pub status_code: i32,
    pub reason: &'static str,
    pub headers: String,
    pub body: Vec<u8>,
}

pub struct MediaCache {
    cache_dir: PathBuf,
    enabled: bool,
    in_flight: Mutex<HashSet<String>>,
    active_downloads: AtomicUsize,
}

impl MediaCache {
    pub fn new(cache_dir: PathBuf, enabled: bool) -> Arc<Self> {
        if enabled {
            let _ = fs::create_dir_all(&cache_dir);
        }
        Arc::new(Self {
            cache_dir,
            enabled,
            in_flight: Mutex::new(HashSet::new()),
            active_downloads: AtomicUsize::new(0),
        })
    }

    pub fn try_serve(
        &self,
        url: &str,
        range_header: Option<&str>,
        origin_header: Option<&str>,
    ) -> Option<CachedResponse> {
        if !self.enabled {
            return None;
        }
        let key = cache_key(url);
        let bin_path = self.cache_dir.join(format!("{key}.bin"));
        let meta = fs::metadata(&bin_path).ok()?;
        let total = meta.len();
        if total == 0 || total > MAX_CACHE_FILE_BYTES {
            return None;
        }

        let meta_path = self.cache_dir.join(format!("{key}.meta"));
        let mime = fs::read_to_string(&meta_path)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| guess_mime_from_url(url).to_string());

        let cors_lines = build_cors_headers(origin_header);

        if let Some(range_raw) = range_header {
            if let Some((start, end)) = parse_byte_range(range_raw, total) {
                let len = (end - start + 1) as usize;
                let mut file = File::open(&bin_path).ok()?;
                file.seek(SeekFrom::Start(start)).ok()?;
                let mut body = vec![0u8; len];
                file.read_exact(&mut body).ok()?;

                let headers = format!(
                    "Content-Type: {mime}\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{total}\r\nContent-Length: {len}\r\nCache-Control: public, max-age=31536000\r\n{cors_lines}"
                );
                return Some(CachedResponse {
                    status_code: 206,
                    reason: "Partial Content",
                    headers,
                    body,
                });
            }
        }

        let body = fs::read(&bin_path).ok()?;
        let len = body.len();
        let headers = format!(
            "Content-Type: {mime}\r\nAccept-Ranges: bytes\r\nContent-Length: {len}\r\nCache-Control: public, max-age=31536000\r\n{cors_lines}"
        );
        Some(CachedResponse {
            status_code: 200,
            reason: "OK",
            headers,
            body,
        })
    }

    pub fn enqueue_background_download(self: &Arc<Self>, url: String) {
        if !self.enabled {
            return;
        }
        let key = cache_key(&url);
        let bin_path = self.cache_dir.join(format!("{key}.bin"));
        if bin_path.is_file() {
            return;
        }

        {
            let mut guard = self.in_flight.lock();
            if guard.contains(&key) {
                return;
            }
            let cur = self.active_downloads.load(Ordering::Acquire);
            if cur >= MAX_CONCURRENT_DOWNLOADS {
                return;
            }
            guard.insert(key.clone());
            self.active_downloads.fetch_add(1, Ordering::AcqRel);
        }

        let this = Arc::clone(self);
        let _ = std::thread::Builder::new()
            .name("ba-media-dl".to_string())
            .spawn(move || {
                struct DownloadGuard {
                    cache: Arc<MediaCache>,
                    key: String,
                }
                impl Drop for DownloadGuard {
                    fn drop(&mut self) {
                        self.cache.in_flight.lock().remove(&self.key);
                        self.cache.active_downloads.fetch_sub(1, Ordering::AcqRel);
                    }
                }
                let _guard = DownloadGuard {
                    cache: Arc::clone(&this),
                    key: key.clone(),
                };
                let _ = download_to_cache(&this.cache_dir, &key, &url);
            });
    }
}

pub fn cache_key(url: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(url.as_bytes());
    hex::encode(hasher.finalize())
}

pub fn is_cacheable_media_url(url: &str, is_media_context: bool) -> bool {
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    let after_scheme = if let Some(rest) = lower.strip_prefix("https://") {
        rest
    } else if let Some(rest) = lower.strip_prefix("http://") {
        rest
    } else {
        return false;
    };

    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    let host = if authority.starts_with('[') {
        authority
            .split(']')
            .next()
            .unwrap_or("")
            .trim_start_matches('[')
    } else {
        authority.split(':').next().unwrap_or("")
    };
    if host.is_empty() || host == "localhost" || host == "127.0.0.1" || host == "::1" {
        return false;
    }

    if is_media_context {
        return true;
    }

    let path_only = after_scheme.split(['?', '#']).next().unwrap_or("");
    has_supported_media_extension(path_only)
}

fn has_supported_media_extension(path_lower: &str) -> bool {
    const EXTS: &[&str] = &[
        ".mp4", ".webm", ".mov", ".m4v", ".gif", ".webp", ".mp3", ".wav", ".ogg", ".flac",
        ".m4a", ".aac",
    ];
    EXTS.iter().any(|ext| path_lower.ends_with(ext))
}

pub fn guess_mime_from_url(url: &str) -> &'static str {
    let lower = url.trim().to_ascii_lowercase();
    let path_only = lower.split(['?', '#']).next().unwrap_or("");
    if path_only.ends_with(".mp4") || path_only.ends_with(".m4v") {
        "video/mp4"
    } else if path_only.ends_with(".webm") {
        "video/webm"
    } else if path_only.ends_with(".mov") {
        "video/quicktime"
    } else if path_only.ends_with(".gif") {
        "image/gif"
    } else if path_only.ends_with(".webp") {
        "image/webp"
    } else if path_only.ends_with(".mp3") {
        "audio/mpeg"
    } else if path_only.ends_with(".wav") {
        "audio/wav"
    } else if path_only.ends_with(".ogg") {
        "audio/ogg"
    } else if path_only.ends_with(".flac") {
        "audio/flac"
    } else if path_only.ends_with(".m4a") {
        "audio/mp4"
    } else if path_only.ends_with(".aac") {
        "audio/aac"
    } else {
        "application/octet-stream"
    }
}

fn build_cors_headers(origin_header: Option<&str>) -> String {
    if let Some(origin) = origin_header.map(str::trim).filter(|o| !o.is_empty()) {
        format!(
            "Access-Control-Allow-Origin: {origin}\r\nAccess-Control-Allow-Credentials: true\r\nVary: Origin\r\n"
        )
    } else {
        "Access-Control-Allow-Origin: *\r\n".to_string()
    }
}

fn parse_byte_range(range_header: &str, total: u64) -> Option<(u64, u64)> {
    if total == 0 {
        return None;
    }
    let spec = range_header.trim().strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None;
    }
    let (start_s, end_s) = spec.split_once('-')?;
    let start_s = start_s.trim();
    let end_s = end_s.trim();

    if start_s.is_empty() {
        let suffix = end_s.parse::<u64>().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = total.saturating_sub(suffix);
        return Some((start, total - 1));
    }

    let start = start_s.parse::<u64>().ok()?;
    if start >= total {
        return None;
    }

    let end = if end_s.is_empty() {
        if total > OPEN_RANGE_THRESHOLD_BYTES {
            (start + OPEN_RANGE_CHUNK_BYTES - 1).min(total - 1)
        } else {
            total - 1
        }
    } else {
        let parsed_end = end_s.parse::<u64>().ok()?;
        if parsed_end < start {
            return None;
        }
        parsed_end.min(total - 1)
    };

    Some((start, end))
}

struct WinHttpHandle(*mut core::ffi::c_void);

impl WinHttpHandle {
    fn new(raw: *mut core::ffi::c_void) -> Option<Self> {
        if raw.is_null() {
            None
        } else {
            Some(Self(raw))
        }
    }
}

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn download_to_cache(cache_dir: &std::path::Path, key: &str, url: &str) -> Result<(), String> {
    fs::create_dir_all(cache_dir).map_err(|e| format!("create cache dir: {e}"))?;
    let bin_path = cache_dir.join(format!("{key}.bin"));
    if bin_path.is_file() {
        return Ok(());
    }

    let tid = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
    let tmp_path = cache_dir.join(format!("{key}.tmp.{tid}"));
    let meta_path = cache_dir.join(format!("{key}.meta"));

    let res = (|| -> Result<String, String> {
        let session = WinHttpHandle::new(unsafe {
            WinHttpOpen(
                w!("BetterAlerts-MediaCache/1.0"),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            )
        })
        .ok_or_else(|| "WinHttpOpen failed".to_string())?;

        unsafe {
            let _ = WinHttpSetTimeouts(session.0, 10_000, 15_000, 15_000, 60_000);
        }

        let wide_url: Vec<u16> = url.encode_utf16().collect();
        let mut host_buf = vec![0u16; 512];
        let mut path_buf = vec![0u16; 4096];
        let mut extra_buf = vec![0u16; 4096];
        let mut uc = URL_COMPONENTS {
            dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32,
            lpszHostName: windows::core::PWSTR(host_buf.as_mut_ptr()),
            dwHostNameLength: host_buf.len() as u32,
            lpszUrlPath: windows::core::PWSTR(path_buf.as_mut_ptr()),
            dwUrlPathLength: path_buf.len() as u32,
            lpszExtraInfo: windows::core::PWSTR(extra_buf.as_mut_ptr()),
            dwExtraInfoLength: extra_buf.len() as u32,
            ..Default::default()
        };

        unsafe {
            WinHttpCrackUrl(&wide_url, 0, &mut uc)
                .map_err(|e| format!("WinHttpCrackUrl failed: {e}"))?;
        }

        let host = String::from_utf16_lossy(&host_buf[..uc.dwHostNameLength as usize]);
        let path_part = String::from_utf16_lossy(&path_buf[..uc.dwUrlPathLength as usize]);
        let extra_part = String::from_utf16_lossy(&extra_buf[..uc.dwExtraInfoLength as usize]);
        let full_object = if path_part.is_empty() {
            format!("/{extra_part}")
        } else {
            format!("{path_part}{extra_part}")
        };

        let host_w = to_wide_null(&host);
        let obj_w = to_wide_null(&full_object);
        let conn = WinHttpHandle::new(unsafe {
            WinHttpConnect(session.0, PCWSTR(host_w.as_ptr()), uc.nPort, 0)
        })
        .ok_or_else(|| "WinHttpConnect failed".to_string())?;

        let is_https = url
            .trim_start()
            .get(..8)
            .is_some_and(|s| s.eq_ignore_ascii_case("https://"));
        let flags = if is_https {
            WINHTTP_FLAG_SECURE
        } else {
            Default::default()
        };
        let req = WinHttpHandle::new(unsafe {
            WinHttpOpenRequest(
                conn.0,
                w!("GET"),
                PCWSTR(obj_w.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                flags,
            )
        })
        .ok_or_else(|| "WinHttpOpenRequest failed".to_string())?;

        unsafe {
            WinHttpSendRequest(req.0, None, None, 0, 0, 0)
                .map_err(|e| format!("WinHttpSendRequest failed: {e}"))?;
            WinHttpReceiveResponse(req.0, std::ptr::null_mut())
                .map_err(|e| format!("WinHttpReceiveResponse failed: {e}"))?;
        }

        let mut status: u32 = 0;
        let mut status_size = std::mem::size_of::<u32>() as u32;
        let mut index: u32 = 0;
        unsafe {
            WinHttpQueryHeaders(
                req.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some((&mut status as *mut u32).cast()),
                &mut status_size,
                &mut index,
            )
            .map_err(|e| format!("WinHttpQueryHeaders(status) failed: {e}"))?;
        }
        if status != 200 {
            return Err(format!("HTTP {status}"));
        }

        let mut ct_buf = vec![0u16; 256];
        let mut ct_bytes = (ct_buf.len() * 2) as u32;
        let mut ct_idx: u32 = 0;
        let content_type = unsafe {
            if WinHttpQueryHeaders(
                req.0,
                WINHTTP_QUERY_CONTENT_TYPE,
                PCWSTR::null(),
                Some(ct_buf.as_mut_ptr().cast()),
                &mut ct_bytes,
                &mut ct_idx,
            )
            .is_ok()
            {
                let u16_len = (ct_bytes as usize / 2).min(ct_buf.len());
                let raw_ct = String::from_utf16_lossy(&ct_buf[..u16_len]);
                raw_ct
                    .trim_matches('\0')
                    .split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_string()
            } else {
                String::new()
            }
        };

        let mime = if content_type.is_empty() || content_type == "application/octet-stream" {
            guess_mime_from_url(url).to_string()
        } else {
            content_type
        };

        let mut file = File::create(&tmp_path).map_err(|e| format!("create tmp: {e}"))?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut total_written: u64 = 0;
        loop {
            let mut bytes_read: u32 = 0;
            unsafe {
                WinHttpReadData(
                    req.0,
                    buf.as_mut_ptr().cast(),
                    buf.len() as u32,
                    &mut bytes_read,
                )
                .map_err(|e| format!("WinHttpReadData failed: {e}"))?;
            }
            if bytes_read == 0 {
                break;
            }
            total_written = total_written.saturating_add(bytes_read as u64);
            if total_written > MAX_CACHE_FILE_BYTES {
                return Err("media exceeds 150 MB cache cap".to_string());
            }
            file.write_all(&buf[..bytes_read as usize])
                .map_err(|e| format!("write tmp: {e}"))?;
        }
        file.flush().map_err(|e| format!("flush tmp: {e}"))?;

        if total_written == 0 {
            return Err("empty media response".to_string());
        }
        Ok(mime)
    })();

    match res {
        Ok(mime) => {
            let _ = fs::write(&meta_path, mime.as_bytes());
            if let Err(e) = fs::rename(&tmp_path, &bin_path) {
                let _ = fs::remove_file(&tmp_path);
                return Err(format!("rename tmp: {e}"));
            }
            Ok(())
        }
        Err(e) => {
            let _ = fs::remove_file(&tmp_path);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn url_cacheability_matches_media_and_rejects_local() {
        assert!(is_cacheable_media_url(
            "https://cdn.example.com/alerts/dragon.mp4?token=abc",
            false
        ));
        assert!(is_cacheable_media_url(
            "https://cdn.example.com/assets/signed_blob_no_ext",
            true
        ));
        assert!(!is_cacheable_media_url(
            "https://cdn.example.com/widget/index.html",
            false
        ));
        assert!(!is_cacheable_media_url(
            "http://127.0.0.1:8080/test.mp4",
            true
        ));
        assert!(!is_cacheable_media_url(
            "https://localhost:3000/test.webm",
            false
        ));
        assert!(!is_cacheable_media_url("file:///C:/alerts/foo.mp4", true));
    }

    #[test]
    fn try_serve_handles_full_and_partial_ranges_with_cors() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ba_mcache_srv_{nanos}"));
        let cache = MediaCache::new(dir.clone(), true);

        let url = "https://cdn.example.com/video/clip.mp4?v=1";
        let key = cache_key(url);
        let payload = b"0123456789ABCDEF".to_vec();
        fs::write(dir.join(format!("{key}.bin")), &payload).unwrap();
        fs::write(dir.join(format!("{key}.meta")), b"video/mp4").unwrap();

        let full = cache
            .try_serve(url, None, Some("https://widgets.example.com"))
            .unwrap();
        assert_eq!(full.status_code, 200);
        assert_eq!(full.body, payload);
        assert!(full
            .headers
            .contains("Access-Control-Allow-Origin: https://widgets.example.com"));
        assert!(full
            .headers
            .contains("Access-Control-Allow-Credentials: true"));

        let bounded = cache
            .try_serve(url, Some("bytes=2-5"), None)
            .unwrap();
        assert_eq!(bounded.status_code, 206);
        assert_eq!(bounded.body, b"2345");
        assert!(bounded.headers.contains("Content-Range: bytes 2-5/16"));
        assert!(bounded.headers.contains("Access-Control-Allow-Origin: *"));

        let open_end = cache
            .try_serve(url, Some("bytes=10-"), None)
            .unwrap();
        assert_eq!(open_end.status_code, 206);
        assert_eq!(open_end.body, b"ABCDEF");
        assert!(open_end.headers.contains("Content-Range: bytes 10-15/16"));

        let _ = fs::remove_dir_all(&dir);
    }
}
