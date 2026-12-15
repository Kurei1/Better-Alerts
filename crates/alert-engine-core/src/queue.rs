use alert_backend_abi::OverlaySpec;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AlertPayload {
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub event: Option<String>,
    #[serde(default)]
    pub alert_id: Option<String>,
    #[serde(default)]
    pub media_path: Option<String>,
    #[serde(default)]
    pub media_url: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub preferred_backend: Option<String>,
    #[serde(default = "default_volume")]
    pub volume: f32,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub loop_playback: bool,
    #[serde(default)]
    pub overlay: OverlaySpec,
}

fn default_volume() -> f32 {
    0.85
}

impl AlertPayload {
    /// Parses either native schema, client-side alert schema, or custom adapter-mapped JSON.
    pub fn parse_with_adapter(
        raw_json: &str,
        adapter: Option<&AdapterMapping>,
    ) -> Result<Self, String> {
        let mut value: Value =
            serde_json::from_str(raw_json).map_err(|e| format!("invalid JSON: {e}"))?;

        if let Some(map) = adapter {
            value = map.apply(&value);
        }

        serde_json::from_value::<AlertPayload>(value)
            .map_err(|e| format!("payload schema mismatch: {e}"))
    }

    pub fn is_stop_action(&self) -> bool {
        matches!(
            self.action.as_deref(),
            Some("stop") | Some("clear") | Some("skip")
        )
    }
}

/// Optional compatibility adapter mapping third-party dot-paths to native fields.
/// Example: `{ "data.senderName": "overlay.username", "data.videoUrl": "media_url" }`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AdapterMapping {
    pub rules: HashMap<String, String>,
}

impl AdapterMapping {
    pub fn from_json_str(json: &str) -> Result<Option<Self>, String> {
        let trimmed = json.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let rules: HashMap<String, String> =
            serde_json::from_str(trimmed).map_err(|e| format!("invalid adapter JSON: {e}"))?;
        if rules.is_empty() {
            return Ok(None);
        }
        Ok(Some(Self { rules }))
    }

    pub fn apply(&self, source: &Value) -> Value {
        let mut out = if source.is_object() {
            source.clone()
        } else {
            Value::Object(serde_json::Map::new())
        };

        for (src_path, dst_path) in &self.rules {
            if let Some(val) = get_dot_path(source, src_path) {
                set_dot_path(&mut out, dst_path, val.clone());
            }
        }
        out
    }
}

fn get_dot_path<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = root;
    for part in path.split('.') {
        cur = cur.get(part)?;
    }
    Some(cur)
}

fn set_dot_path(root: &mut Value, path: &str, val: Value) {
    let parts: Vec<&str> = path.split('.').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return;
    }
    let mut cur = root;
    for &part in &parts[..parts.len() - 1] {
        if !cur.is_object() {
            *cur = Value::Object(serde_json::Map::new());
        }
        let obj = cur.as_object_mut().unwrap();
        cur = obj
            .entry(part.to_string())
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
    }
    if !cur.is_object() {
        *cur = Value::Object(serde_json::Map::new());
    }
    if let Some(obj) = cur.as_object_mut() {
        obj.insert(parts[parts.len() - 1].to_string(), val);
    }
}

#[derive(Clone, Default)]
pub struct AlertQueue {
    inner: Arc<Mutex<VecDeque<AlertPayload>>>,
}

impl AlertQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&self, item: AlertPayload) {
        self.inner.lock().push_back(item);
    }

    pub fn pop(&self) -> Option<AlertPayload> {
        self.inner.lock().pop_front()
    }

    pub fn clear(&self) {
        self.inner.lock().clear();
    }

    pub fn len(&self) -> usize {
        self.inner.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.lock().is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_native_and_adapted_payloads() {
        let native = r##"{
            "action": "play",
            "alert_id": "sub_1",
            "media_path": "C:/Alerts/sub.webm",
            "preferred_backend": "mpv-pro",
            "volume": 0.9,
            "overlay": { "title": "New Sub", "username": "Viewer", "accent_color": "#00FFAA" }
        }"##;
        let parsed = AlertPayload::parse_with_adapter(native, None).unwrap();
        assert_eq!(parsed.preferred_backend.as_deref(), Some("mpv-pro"));
        assert_eq!(parsed.overlay.username.as_deref(), Some("Viewer"));

        let third_party = r#"{
            "event": "gift",
            "data": { "senderName": "TikViewer", "videoUrl": "https://cdn.example.com/a.webm", "comment": "GG!" }
        }"#;
        let map = AdapterMapping::from_json_str(
            r#"{"data.senderName":"overlay.username","data.videoUrl":"media_url","data.comment":"overlay.text"}"#,
        )
        .unwrap()
        .unwrap();
        let adapted = AlertPayload::parse_with_adapter(third_party, Some(&map)).unwrap();
        assert_eq!(adapted.media_url.as_deref(), Some("https://cdn.example.com/a.webm"));
        assert_eq!(adapted.overlay.username.as_deref(), Some("TikViewer"));
        assert_eq!(adapted.overlay.effective_message(), Some("GG!"));
    }

    #[test]
    fn fifo_queue_preserves_order() {
        let q = AlertQueue::new();
        q.push(AlertPayload {
            alert_id: Some("1".into()),
            ..Default::default()
        });
        q.push(AlertPayload {
            alert_id: Some("2".into()),
            ..Default::default()
        });
        assert_eq!(q.len(), 2);
        assert_eq!(q.pop().unwrap().alert_id.as_deref(), Some("1"));
        assert_eq!(q.pop().unwrap().alert_id.as_deref(), Some("2"));
        assert!(q.pop().is_none());
    }
}
