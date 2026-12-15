use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use url::Url;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Disk cache for remote alert media assets (`%APPDATA%\slobs-client\alert-cache\`).
#[derive(Clone)]
pub struct AssetCache {
    root: PathBuf,
    http: reqwest::Client,
}

impl AssetCache {
    pub fn default_dir() -> PathBuf {
        if let Ok(appdata) = std::env::var("APPDATA") {
            PathBuf::from(appdata).join("slobs-client").join("alert-cache")
        } else {
            std::env::temp_dir().join("slobs-alert-cache")
        }
    }

    pub fn new(root: PathBuf) -> Self {
        let _ = fs::create_dir_all(&root);
        let http = reqwest::Client::builder()
            .user_agent("SlobsAlertEngine/0.1")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { root, http }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Downloads `media_url` if not already cached (verifying `expected_sha256` if provided).
    pub async fn ensure_cached(
        &self,
        media_url: &str,
        expected_sha256: Option<&str>,
    ) -> Result<PathBuf, String> {
        let _ = fs::create_dir_all(&self.root);
        let target_path = self.cache_path_for(media_url, expected_sha256);

        if target_path.exists() {
            if let Some(exp) = expected_sha256.filter(|s| !s.trim().is_empty()) {
                if verify_file_sha256(&target_path, exp).unwrap_or(false) {
                    return Ok(target_path);
                }
                let _ = fs::remove_file(&target_path);
            } else {
                return Ok(target_path);
            }
        }

        let resp = self
            .http
            .get(media_url)
            .send()
            .await
            .map_err(|e| format!("asset download error: {e}"))?;

        if !resp.status().is_success() {
            return Err(format!("asset HTTP {}", resp.status().as_u16()));
        }

        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let part_path = target_path.with_extension(format!("part.{}.{seq}", std::process::id()));
        let mut file = fs::File::create(&part_path)
            .map_err(|e| format!("failed creating cache temp file: {e}"))?;

        let mut hasher = Sha256::new();
        let mut stream = resp.bytes_stream();
        while let Some(chunk_res) = stream.next().await {
            let chunk = chunk_res.map_err(|e| format!("asset stream read error: {e}"))?;
            hasher.update(&chunk);
            file.write_all(&chunk)
                .map_err(|e| format!("asset write error: {e}"))?;
        }
        file.flush()
            .map_err(|e| format!("asset flush error: {e}"))?;
        drop(file);

        if let Some(exp) = expected_sha256.filter(|s| !s.trim().is_empty()) {
            let actual = hex::encode(hasher.finalize());
            if !actual.eq_ignore_ascii_case(exp.trim()) {
                let _ = fs::remove_file(&part_path);
                return Err(format!(
                    "SHA-256 mismatch for remote asset (expected {exp}, got {actual})"
                ));
            }
        }

        if target_path.exists() {
            let _ = fs::remove_file(&part_path);
            return Ok(target_path);
        }
        if let Err(e) = fs::rename(&part_path, &target_path) {
            if target_path.exists() {
                let _ = fs::remove_file(&part_path);
                return Ok(target_path);
            }
            let _ = fs::remove_file(&part_path);
            return Err(format!("failed committing cached asset: {e}"));
        }

        Ok(target_path)
    }

    /// Removes all cached asset files and returns how many files were deleted.
    pub fn clear_cache(&self) -> Result<usize, String> {
        if !self.root.exists() {
            return Ok(0);
        }
        let mut count = 0usize;
        let entries = fs::read_dir(&self.root).map_err(|e| format!("read_dir failed: {e}"))?;
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() && fs::remove_file(&p).is_ok() {
                count += 1;
            }
        }
        Ok(count)
    }

    fn cache_path_for(&self, media_url: &str, expected_sha256: Option<&str>) -> PathBuf {
        let key = if let Some(h) = expected_sha256.filter(|s| !s.trim().is_empty()) {
            h.trim().to_ascii_lowercase()
        } else {
            let mut hasher = Sha256::new();
            hasher.update(media_url.as_bytes());
            hex::encode(hasher.finalize())
        };
        let ext = extract_extension(media_url).unwrap_or_else(|| "bin".to_string());
        self.root.join(format!("{key}.{ext}"))
    }
}

pub fn verify_file_sha256(path: &Path, expected_hex: &str) -> Result<bool, String> {
    let bytes = fs::read(path).map_err(|e| format!("read failed: {e}"))?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let actual = hex::encode(hasher.finalize());
    Ok(actual.eq_ignore_ascii_case(expected_hex.trim()))
}

fn extract_extension(media_url: &str) -> Option<String> {
    let parsed = Url::parse(media_url).ok()?;
    let seg = parsed.path_segments()?.next_back()?;
    let (_, ext) = seg.rsplit_once('.')?;
    let clean: String = ext
        .chars()
        .take(8)
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    if clean.is_empty() {
        None
    } else {
        Some(clean.to_ascii_lowercase())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_safe_extension_and_clear_works() {
        assert_eq!(
            extract_extension("https://cdn.example.com/alerts/dragon.webm?v=2").as_deref(),
            Some("webm")
        );
        let dir = std::env::temp_dir().join(format!("slobs_cache_test_{}", std::process::id()));
        let cache = AssetCache::new(dir.clone());
        let dummy = dir.join("abc.webm");
        fs::write(&dummy, b"test").unwrap();
        let removed = cache.clear_cache().unwrap();
        assert_eq!(removed, 1);
        let _ = fs::remove_dir_all(&dir);
    }
}
