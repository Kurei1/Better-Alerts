use crate::asset_cache::AssetCache;
use crate::queue::{AdapterMapping, AlertPayload, AlertQueue};
use crate::{log_msg, LOG_INFO, LOG_WARNING};
use futures_util::{SinkExt, StreamExt};
use once_cell::sync::Lazy;
use parking_lot::RwLock;
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use tokio::runtime::Runtime;
use tokio::sync::watch;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;
use url::Url;

const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/127.0.0.0 Safari/537.36";
const TIKFINITY_ORIGIN: &str = "https://widgets.tikfinity.com";

pub static SHARED_RUNTIME: Lazy<Runtime> = Lazy::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .thread_name("slobs-alert-io")
        .build()
        .expect("failed to build Tokio runtime")
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionState {
    Disconnected,
    Connecting(String),
    Connected,
    AuthError(String),
    Error(String),
}

impl ConnectionState {
    pub fn as_display_string(&self) -> String {
        match self {
            Self::Disconnected => "Disconnected (Enter an Alert URL)".to_string(),
            Self::Connecting(masked) => format!("Connecting to {masked}"),
            Self::Connected => "Connected — Listening for events".to_string(),
            Self::AuthError(msg) => format!("Auth Error / Invalid URL ({msg})"),
            Self::Error(msg) => format!("Disconnected — {msg}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ClientConfig {
    generation: u64,
    url: String,
    adapter_json: String,
}

/// Outbound WebSocket / SSE client that ingests alert events and caches remote assets.
pub struct AlertClient {
    tx: watch::Sender<ClientConfig>,
    state: Arc<RwLock<ConnectionState>>,
    generation: u64,
    cache: AssetCache,
    queue: AlertQueue,
}

impl AlertClient {
    pub fn new(
        queue: AlertQueue,
        cache: AssetCache,
        on_status_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let initial = ClientConfig {
            generation: 0,
            url: String::new(),
            adapter_json: String::new(),
        };
        let (tx, rx) = watch::channel(initial);
        let state = Arc::new(RwLock::new(ConnectionState::Disconnected));

        let worker_state = Arc::clone(&state);
        let worker_queue = queue.clone();
        let worker_cache = cache.clone();

        SHARED_RUNTIME.spawn(async move {
            run_client_loop(rx, worker_state, worker_queue, worker_cache, on_status_change).await;
        });

        Self {
            tx,
            state,
            generation: 0,
            cache,
            queue,
        }
    }

    pub fn update_endpoint(&mut self, url: &str, adapter_json: &str) {
        let trimmed = url.trim().to_string();
        let adapter = adapter_json.trim().to_string();
        let current = self.tx.borrow().clone();
        if current.url == trimmed && current.adapter_json == adapter && current.generation > 0 {
            return;
        }
        self.force_reconnect(&trimmed, &adapter);
    }

    pub fn force_reconnect(&mut self, url: &str, adapter_json: &str) {
        self.generation = self.generation.wrapping_add(1).max(1);
        let cfg = ClientConfig {
            generation: self.generation,
            url: url.trim().to_string(),
            adapter_json: adapter_json.trim().to_string(),
        };
        let _ = self.tx.send(cfg);
    }

    pub fn disconnect(&mut self) {
        self.force_reconnect("", "");
    }

    pub fn status(&self) -> ConnectionState {
        self.state.read().clone()
    }

    pub fn status_text(&self) -> String {
        self.state.read().as_display_string()
    }

    pub fn clear_asset_cache(&self) -> Result<usize, String> {
        self.cache.clear_cache()
    }

    pub fn queue(&self) -> &AlertQueue {
        &self.queue
    }
}

impl Drop for AlertClient {
    fn drop(&mut self) {
        let _ = self.tx.send(ClientConfig {
            generation: u64::MAX,
            url: String::new(),
            adapter_json: String::new(),
        });
    }
}

/// Masks sensitive query parameters (`token`, `key`, `secret`, `auth`, `cid`, `password`, `sig`, `jwt`)
/// and TikFinity screen tokens in path (`/JGFspy36A4`).
pub fn mask_url_secrets(raw_url: &str) -> String {
    let Ok(mut parsed) = Url::parse(raw_url.trim()) else {
        return "<invalid-url>".to_string();
    };
    if extract_tikfinity_screen_token(&parsed).is_some() {
        parsed.set_path("/***");
    }
    let pairs: Vec<(String, String)> = parsed
        .query_pairs()
        .map(|(k, v)| {
            let lower = k.to_ascii_lowercase();
            let sensitive = matches!(
                lower.as_str(),
                "token" | "key" | "api_key" | "apikey" | "secret" | "auth" | "cid" | "password" | "sig" | "jwt"
            ) || lower.contains("token")
                || lower.contains("secret");
            if sensitive {
                (k.into_owned(), "***".to_string())
            } else {
                (k.into_owned(), v.into_owned())
            }
        })
        .collect();

    if !pairs.is_empty() {
        let mut ser = parsed.query_pairs_mut();
        ser.clear();
        for (k, v) in pairs {
            ser.append_pair(&k, &v);
        }
    }
    parsed.to_string()
}

fn set_state(
    state_lock: &Arc<RwLock<ConnectionState>>,
    on_status_change: &Arc<dyn Fn() + Send + Sync>,
    next: ConnectionState,
) {
    let mut guard = state_lock.write();
    if *guard != next {
        *guard = next;
        drop(guard);
        on_status_change();
    }
}

async fn run_client_loop(
    mut rx: watch::Receiver<ClientConfig>,
    state: Arc<RwLock<ConnectionState>>,
    queue: AlertQueue,
    cache: AssetCache,
    on_status_change: Arc<dyn Fn() + Send + Sync>,
) {
    let http = reqwest::Client::builder()
        .user_agent("SlobsAlertEngine/0.1")
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());

    loop {
        let cfg = rx.borrow_and_update().clone();
        if cfg.generation == u64::MAX {
            break;
        }
        if cfg.url.is_empty() {
            set_state(&state, &on_status_change, ConnectionState::Disconnected);
            if rx.changed().await.is_err() {
                break;
            }
            continue;
        }

        let adapter = match AdapterMapping::from_json_str(&cfg.adapter_json) {
            Ok(a) => a,
            Err(e) => {
                set_state(
                    &state,
                    &on_status_change,
                    ConnectionState::Error(format!("Adapter error: {e}")),
                );
                if rx.changed().await.is_err() {
                    break;
                }
                continue;
            }
        };

        let parsed = match Url::parse(&cfg.url) {
            Ok(u) if matches!(u.scheme(), "ws" | "wss" | "http" | "https") => u,
            _ => {
                set_state(
                    &state,
                    &on_status_change,
                    ConnectionState::AuthError("Unsupported URL scheme".to_string()),
                );
                if rx.changed().await.is_err() {
                    break;
                }
                continue;
            }
        };

        let masked = mask_url_secrets(&cfg.url);
        let mut backoff_secs = 1u64;

        'reconnect: loop {
            if rx.has_changed().unwrap_or(false) {
                break 'reconnect;
            }

            set_state(
                &state,
                &on_status_change,
                ConnectionState::Connecting(masked.clone()),
            );

            let outcome = if let Some(token) = extract_tikfinity_screen_token(&parsed) {
                run_tikfinity_screen(
                    &http,
                    &token,
                    &masked,
                    &mut rx,
                    &state,
                    &queue,
                    &cache,
                    adapter.as_ref(),
                    &on_status_change,
                )
                .await
            } else {
                match parsed.scheme() {
                    "ws" | "wss" => {
                        run_websocket(
                            &cfg.url,
                            &masked,
                            &mut rx,
                            &state,
                            &queue,
                            &cache,
                            adapter.as_ref(),
                            &on_status_change,
                        )
                        .await
                    }
                    _ => {
                        run_http_sse(
                            &http,
                            &cfg.url,
                            &masked,
                            &mut rx,
                            &state,
                            &queue,
                            &cache,
                            adapter.as_ref(),
                            &on_status_change,
                        )
                        .await
                    }
                }
            };

            match outcome {
                SessionOutcome::ConfigChanged => break 'reconnect,
                SessionOutcome::AuthFailure(msg) => {
                    set_state(&state, &on_status_change, ConnectionState::AuthError(msg));
                    if rx.changed().await.is_err() {
                        return;
                    }
                    break 'reconnect;
                }
                SessionOutcome::Disconnected(msg) => {
                    set_state(&state, &on_status_change, ConnectionState::Error(msg));
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
                        changed = rx.changed() => {
                            if changed.is_err() { return; }
                            break 'reconnect;
                        }
                    }
                    backoff_secs = match backoff_secs {
                        1 => 2,
                        2 => 4,
                        4 => 8,
                        _ => 15,
                    };
                }
            }
        }
    }
}

enum SessionOutcome {
    ConfigChanged,
    AuthFailure(String),
    Disconnected(String),
}

#[allow(clippy::too_many_arguments)]
async fn run_websocket(
    raw_url: &str,
    masked_url: &str,
    rx: &mut watch::Receiver<ClientConfig>,
    state: &Arc<RwLock<ConnectionState>>,
    queue: &AlertQueue,
    cache: &AssetCache,
    adapter: Option<&AdapterMapping>,
    on_status_change: &Arc<dyn Fn() + Send + Sync>,
) -> SessionOutcome {
    let connect_fut = connect_async(raw_url);
    let conn = tokio::select! {
        res = connect_fut => res,
        changed = rx.changed() => {
            let _ = changed;
            return SessionOutcome::ConfigChanged;
        }
    };

    let (mut ws_stream, _) = match conn {
        Ok(pair) => pair,
        Err(err) => {
            let msg = err.to_string();
            log_msg(LOG_WARNING, &format!("WS connect failed ({masked_url}): {msg}"));
            if msg.contains("401") || msg.contains("403") {
                return SessionOutcome::AuthFailure("HTTP 401/403".to_string());
            }
            return SessionOutcome::Disconnected(format!("Retrying ({msg})"));
        }
    };

    log_msg(LOG_INFO, &format!("Connected to alert WebSocket: {masked_url}"));
    set_state(state, on_status_change, ConnectionState::Connected);

    loop {
        tokio::select! {
            changed = rx.changed() => {
                let _ = changed;
                return SessionOutcome::ConfigChanged;
            }
            msg = ws_stream.next() => {
                match msg {
                    Some(Ok(Message::Text(txt))) => {
                        handle_incoming_json(&txt, queue, cache, adapter).await;
                    }
                    Some(Ok(Message::Binary(bin))) => {
                        if let Ok(txt) = String::from_utf8(bin.to_vec()) {
                            handle_incoming_json(&txt, queue, cache, adapter).await;
                        }
                    }
                    Some(Ok(Message::Close(_))) => {
                        return SessionOutcome::Disconnected("Server closed connection".to_string());
                    }
                    Some(Ok(_)) => {}
                    Some(Err(e)) => {
                        return SessionOutcome::Disconnected(format!("WS error: {e}"));
                    }
                    None => {
                        return SessionOutcome::Disconnected("Stream ended".to_string());
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_http_sse(
    http: &reqwest::Client,
    raw_url: &str,
    masked_url: &str,
    rx: &mut watch::Receiver<ClientConfig>,
    state: &Arc<RwLock<ConnectionState>>,
    queue: &AlertQueue,
    cache: &AssetCache,
    adapter: Option<&AdapterMapping>,
    on_status_change: &Arc<dyn Fn() + Send + Sync>,
) -> SessionOutcome {
    let req_fut = http
        .get(raw_url)
        .header("Accept", "text/event-stream, application/json")
        .send();

    let resp = tokio::select! {
        res = req_fut => res,
        changed = rx.changed() => {
            let _ = changed;
            return SessionOutcome::ConfigChanged;
        }
    };

    let resp = match resp {
        Ok(r) => r,
        Err(e) => return SessionOutcome::Disconnected(format!("HTTP error: {e}")),
    };

    let status = resp.status().as_u16();
    if status == 401 || status == 403 {
        return SessionOutcome::AuthFailure(format!("HTTP {status}"));
    }
    if !resp.status().is_success() {
        return SessionOutcome::Disconnected(format!("HTTP {status}"));
    }

    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();

    set_state(state, on_status_change, ConnectionState::Connected);
    log_msg(LOG_INFO, &format!("Connected to alert HTTP feed: {masked_url}"));

    if !content_type.contains("text/event-stream") {
        // One-shot JSON feed or array fallback, then wait before next poll
        if let Ok(body) = resp.text().await {
            if let Ok(serde_json::Value::Array(arr)) = serde_json::from_str(&body) {
                for item in arr {
                    if let Ok(txt) = serde_json::to_string(&item) {
                        handle_incoming_json(&txt, queue, cache, adapter).await;
                    }
                }
            } else {
                handle_incoming_json(&body, queue, cache, adapter).await;
            }
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(3)) => {
                return SessionOutcome::Disconnected("Polling feed".to_string());
            }
            changed = rx.changed() => {
                let _ = changed;
                return SessionOutcome::ConfigChanged;
            }
        }
    }

    let mut buffer = String::new();
    let mut stream = resp.bytes_stream();
    loop {
        tokio::select! {
            changed = rx.changed() => {
                let _ = changed;
                return SessionOutcome::ConfigChanged;
            }
            chunk = stream.next() => {
                match chunk {
                    Some(Ok(bytes)) => {
                        let s = String::from_utf8_lossy(&bytes);
                        buffer.push_str(&s.replace("\r\n", "\n"));
                        while let Some(idx) = buffer.find("\n\n") {
                            let frame = buffer[..idx].to_string();
                            buffer.drain(..idx + 2);
                            if let Some(payload) = extract_sse_data(&frame) {
                                handle_incoming_json(&payload, queue, cache, adapter).await;
                            }
                        }
                    }
                    Some(Err(e)) => {
                        return SessionOutcome::Disconnected(format!("SSE read error: {e}"));
                    }
                    None => {
                        return SessionOutcome::Disconnected("SSE stream closed".to_string());
                    }
                }
            }
        }
    }
}

fn extract_sse_data(frame: &str) -> Option<String> {
    let mut data_lines = Vec::new();
    for line in frame.lines() {
        if let Some(rest) = line.strip_prefix("data:") {
            data_lines.push(rest.trim_start());
        }
    }
    if data_lines.is_empty() {
        None
    } else {
        Some(data_lines.join("\n"))
    }
}

async fn handle_incoming_json(
    raw_json: &str,
    queue: &AlertQueue,
    cache: &AssetCache,
    adapter: Option<&AdapterMapping>,
) {
    let mut payload = match AlertPayload::parse_with_adapter(raw_json, adapter) {
        Ok(p) => p,
        Err(e) => {
            log_msg(LOG_WARNING, &format!("Ignoring alert JSON: {e}"));
            return;
        }
    };

    if payload.media_path.is_none() {
        if let Some(ref url) = payload.media_url {
            match cache
                .ensure_cached(url, payload.sha256.as_deref())
                .await
            {
                Ok(local_path) => {
                    payload.media_path = Some(local_path.to_string_lossy().into_owned());
                }
                Err(e) => {
                    log_msg(LOG_WARNING, &format!("Remote alert asset cache failed: {e}"));
                }
            }
        }
    }

    queue.push(payload);
}

#[derive(Debug, Clone, Default)]
pub struct TikFinityScreenConfig {
    pub font: Option<String>,
    pub custom_color: Option<String>,
    pub enable_custom_color: bool,
}

#[derive(Debug, Deserialize)]
struct TikFinityBootstrap {
    #[serde(rename = "socketToken")]
    socket_token: Option<String>,
    #[serde(rename = "userRegion")]
    user_region: Option<String>,
    #[serde(rename = "resourceType")]
    resource_type: Option<String>,
    #[serde(default)]
    resource: Option<Value>,
}

impl TikFinityBootstrap {
    fn screen_config(&self) -> TikFinityScreenConfig {
        let cfg = self
            .resource
            .as_ref()
            .and_then(|r| r.get("configuration"));
        let Some(cfg) = cfg else {
            return TikFinityScreenConfig::default();
        };
        TikFinityScreenConfig {
            font: cfg
                .get("font")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            custom_color: cfg
                .get("custom-color")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            enable_custom_color: cfg
                .get("enable-custom-color")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
        }
    }
}

/// Detects TikFinity screen/widget token URLs such as `https://widgets.tikfinity.com/JGFspy36A4`.
pub fn extract_tikfinity_screen_token(url: &Url) -> Option<String> {
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?.to_ascii_lowercase();
    if host != "widgets.tikfinity.com" && host != "widget.tikfinity.com" {
        return None;
    }
    let segments: Vec<&str> = url
        .path_segments()?
        .filter(|s| !s.is_empty())
        .collect();
    if segments.len() != 1 || segments[0].contains('.') {
        return None;
    }
    Some(segments[0].to_string())
}

#[allow(clippy::too_many_arguments)]
async fn run_tikfinity_screen(
    http: &reqwest::Client,
    token: &str,
    masked_url: &str,
    rx: &mut watch::Receiver<ClientConfig>,
    state: &Arc<RwLock<ConnectionState>>,
    queue: &AlertQueue,
    cache: &AssetCache,
    adapter: Option<&AdapterMapping>,
    on_status_change: &Arc<dyn Fn() + Send + Sync>,
) -> SessionOutcome {
    let bootstrap_url = format!("https://api.tikfinity.com/v1/resource-token/{token}");
    let req_fut = http
        .get(&bootstrap_url)
        .header("Origin", TIKFINITY_ORIGIN)
        .header("Referer", format!("{TIKFINITY_ORIGIN}/"))
        .header("User-Agent", BROWSER_USER_AGENT)
        .send();

    let resp = tokio::select! {
        res = req_fut => res,
        changed = rx.changed() => {
            let _ = changed;
            return SessionOutcome::ConfigChanged;
        }
    };

    let resp = match resp {
        Ok(r) => r,
        Err(e) => return SessionOutcome::Disconnected(format!("TikFinity bootstrap failed: {e}")),
    };

    let status = resp.status().as_u16();
    if status == 401 || status == 403 || status == 404 {
        return SessionOutcome::AuthFailure(format!("TikFinity HTTP {status}"));
    }
    if !resp.status().is_success() {
        return SessionOutcome::Disconnected(format!("TikFinity HTTP {status}"));
    }

    let info: TikFinityBootstrap = match resp.json().await {
        Ok(v) => v,
        Err(e) => return SessionOutcome::Disconnected(format!("Invalid TikFinity metadata: {e}")),
    };

    let screen_cfg = info.screen_config();
    let Some(socket_token) = info.socket_token.filter(|s| !s.is_empty()) else {
        return SessionOutcome::AuthFailure("Missing TikFinity socketToken".to_string());
    };

    let ws_host = match info.user_region.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(region) => format!("{region}-api.tikfinity.com"),
        None => "api.tikfinity.com".to_string(),
    };
    let ws_url = format!("wss://{ws_host}/socket.io/?EIO=4&transport=websocket");

    let mut ws_req = match ws_url.clone().into_client_request() {
        Ok(r) => r,
        Err(e) => return SessionOutcome::Disconnected(format!("Invalid WS request: {e}")),
    };
    ws_req
        .headers_mut()
        .insert("Origin", TIKFINITY_ORIGIN.parse().unwrap());
    ws_req
        .headers_mut()
        .insert("User-Agent", BROWSER_USER_AGENT.parse().unwrap());

    let conn = tokio::select! {
        res = connect_async(ws_req) => res,
        changed = rx.changed() => {
            let _ = changed;
            return SessionOutcome::ConfigChanged;
        }
    };

    let (mut ws_stream, _) = match conn {
        Ok(pair) => pair,
        Err(e) => {
            log_msg(LOG_WARNING, &format!("TikFinity WS connect failed ({masked_url}): {e}"));
            return SessionOutcome::Disconnected(format!("TikFinity WS retry ({e})"));
        }
    };

    let res_type = info.resource_type.as_deref().unwrap_or("screen");
    log_msg(
        LOG_INFO,
        &format!("TikFinity Socket.IO handshake started ({res_type} @ {ws_host})"),
    );

    let mut auth_sent = false;
    loop {
        tokio::select! {
            changed = rx.changed() => {
                let _ = changed;
                return SessionOutcome::ConfigChanged;
            }
            msg = ws_stream.next() => {
                match msg {
                    Some(Ok(Message::Text(txt))) => {
                        if txt.starts_with('0') && !auth_sent {
                            let connect_pkt = format!(
                                "40{}",
                                serde_json::json!({
                                    "token": socket_token,
                                    "embedded": false,
                                })
                            );
                            if ws_stream.send(Message::Text(connect_pkt)).await.is_err() {
                                return SessionOutcome::Disconnected("Failed sending Socket.IO auth".to_string());
                            }
                            auth_sent = true;
                        } else if txt == "2" || txt.starts_with("2") {
                            let pong = if txt.len() > 1 {
                                format!("3{}", &txt[1..])
                            } else {
                                "3".to_string()
                            };
                            if ws_stream.send(Message::Text(pong)).await.is_err() {
                                return SessionOutcome::Disconnected("Failed sending Socket.IO pong".to_string());
                            }
                        } else if txt.starts_with("40") {
                            set_state(state, on_status_change, ConnectionState::Connected);
                            log_msg(LOG_INFO, &format!("TikFinity Screen Online ({masked_url} via {ws_host})"));
                        } else if txt.starts_with("44") {
                            return SessionOutcome::AuthFailure(format!("TikFinity Socket.IO auth error: {txt}"));
                        } else if txt.starts_with("41") {
                            return SessionOutcome::Disconnected("TikFinity Socket.IO disconnected".to_string());
                        } else if txt.starts_with("42") {
                            if let Some(mut payload) =
                                parse_tikfinity_event_packet_with_config(&txt, adapter, Some(&screen_cfg))
                            {
                                if payload.media_path.is_none() {
                                    if let Some(ref url) = payload.media_url {
                                        match cache.ensure_cached(url, payload.sha256.as_deref()).await {
                                            Ok(local_path) => {
                                                payload.media_path = Some(local_path.to_string_lossy().into_owned());
                                            }
                                            Err(e) => {
                                                log_msg(LOG_WARNING, &format!("TikFinity media cache failed: {e}"));
                                            }
                                        }
                                    }
                                }
                                queue.push(payload);
                            }
                        }
                    }
                    Some(Ok(Message::Close(_))) => {
                        return SessionOutcome::Disconnected("TikFinity WS closed".to_string());
                    }
                    Some(Ok(_)) => {}
                    Some(Err(e)) => {
                        return SessionOutcome::Disconnected(format!("TikFinity WS error: {e}"));
                    }
                    None => {
                        return SessionOutcome::Disconnected("TikFinity WS ended".to_string());
                    }
                }
            }
        }
    }
}

/// Parses a Socket.IO `42["event", {...}]` packet into an `AlertPayload` if it carries an alert or screen execution.
pub fn parse_tikfinity_event_packet(
    raw_packet: &str,
    adapter: Option<&AdapterMapping>,
) -> Option<AlertPayload> {
    parse_tikfinity_event_packet_with_config(raw_packet, adapter, None)
}

pub fn parse_tikfinity_event_packet_with_config(
    raw_packet: &str,
    adapter: Option<&AdapterMapping>,
    screen_cfg: Option<&TikFinityScreenConfig>,
) -> Option<AlertPayload> {
    let rest = raw_packet.strip_prefix("42")?;
    let json_start = rest.find('[')?;
    let arr: Vec<Value> = serde_json::from_str(&rest[json_start..]).ok()?;
    let event_name = arr.first()?.as_str()?;
    let body = arr.get(1).cloned().unwrap_or(Value::Null);

    if let Some(map) = adapter {
        let adapted = map.apply(&body);
        if let Ok(p) = serde_json::from_value::<AlertPayload>(adapted) {
            if p.media_url.is_some() || p.media_path.is_some() || p.overlay.username.is_some() {
                return Some(p);
            }
        }
    }

    let inner = body.get("payload").unwrap_or(&body);

    // Handle structured TikFinity `action_screen_execution` schema (`context` + `screenEffectExecutions`)
    if let Some(effects) = inner
        .get("screenEffectExecutions")
        .and_then(|v| v.as_array())
    {
        let context = inner.get("context");
        let duration_ms = context
            .and_then(|c| c.get("durationMs"))
            .and_then(|v| v.as_u64());

        let mut picked_media: Option<(u8, String, Option<f64>)> = None;
        let mut alert_title: Option<String> = None;
        let mut alert_color: Option<String> = None;

        for eff in effects {
            let etype = eff.get("type").and_then(|v| v.as_str()).unwrap_or("");
            let data = eff.get("data").unwrap_or(&Value::Null);
            let prio = match etype {
                "video" => Some(0),
                "animation" => Some(1),
                "picture" => Some(2),
                "audio" => Some(3),
                _ => None,
            };
            if let Some(p) = prio {
                if let Some(url) = find_first_string(data, &["url", "mediaUrl", "media_url"]) {
                    let vol = data.get("volume").and_then(|v| v.as_f64());
                    let replace = match &picked_media {
                        None => true,
                        Some((best_p, _, _)) => p < *best_p,
                    };
                    if replace {
                        picked_media = Some((p, url, vol));
                    }
                }
            } else if etype == "alert" {
                if alert_title.is_none() {
                    alert_title = find_first_string(data, &["message", "text", "title"]);
                }
                if alert_color.is_none() {
                    alert_color = find_first_string(data, &["textColor", "accent_color"]);
                }
            }
        }

        let raw_vol = picked_media
            .as_ref()
            .and_then(|(_, _, v)| *v)
            .or_else(|| context.and_then(|c| c.get("mediaVolume")).and_then(|v| v.as_f64()))
            .unwrap_or(85.0);
        let volume = if raw_vol > 1.0 {
            (raw_vol as f32 / 100.0).clamp(0.0, 1.0)
        } else {
            (raw_vol as f32).clamp(0.0, 1.0)
        };

        let media_url = picked_media.map(|(_, url, _)| url);
        if media_url.is_none() && alert_title.is_none() {
            return None;
        }

        let mut payload = AlertPayload {
            action: Some("play".to_string()),
            event: Some(event_name.to_string()),
            alert_id: find_first_string(inner, &["id", "executionId", "alert_id"])
                .or_else(|| find_first_string(&body, &["id", "executionId", "alert_id"])),
            media_url,
            volume,
            duration_ms,
            ..Default::default()
        };
        payload.overlay.title = alert_title;
        payload.overlay.accent_color = alert_color.or_else(|| {
            screen_cfg.and_then(|cfg| {
                if cfg.enable_custom_color {
                    cfg.custom_color.clone()
                } else {
                    None
                }
            })
        });
        payload.overlay.font = screen_cfg.and_then(|cfg| cfg.font.clone());
        return Some(payload);
    }

    let media_url = find_first_string(
        inner,
        &[
            "media_url",
            "mediaUrl",
            "videoUrl",
            "video_url",
            "soundUrl",
            "sound_url",
            "imageUrl",
            "image_url",
            "url",
        ],
    );
    let username = find_first_string(
        inner,
        &["username", "nickname", "uniqueId", "senderName", "user"],
    );
    let title = find_first_string(inner, &["title", "actionName", "name", "event"])
        .or_else(|| {
            if event_name == "action_screen_execution" {
                Some("TIKFINITY ALERT".to_string())
            } else {
                None
            }
        });
    let message = find_first_string(inner, &["message", "text", "comment", "description"]);

    let is_alert_event = event_name == "action_screen_execution"
        || media_url.is_some()
        || (username.is_some() && message.is_some());
    if !is_alert_event {
        return None;
    }

    let raw_vol = inner
        .get("volume")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.85);
    let volume = if raw_vol > 1.0 {
        (raw_vol as f32 / 100.0).clamp(0.0, 1.0)
    } else {
        (raw_vol as f32).clamp(0.0, 1.0)
    };

    let mut payload = AlertPayload {
        action: Some("play".to_string()),
        event: Some(event_name.to_string()),
        alert_id: find_first_string(inner, &["id", "executionId", "alert_id"])
            .or_else(|| find_first_string(&body, &["id", "executionId", "alert_id"])),
        media_url,
        volume,
        duration_ms: inner
            .get("durationMs")
            .or_else(|| inner.get("duration_ms"))
            .and_then(|v| v.as_u64()),
        ..Default::default()
    };
    payload.overlay.title = title;
    payload.overlay.username = username;
    payload.overlay.message = message;
    Some(payload)
}

fn find_first_string(val: &Value, keys: &[&str]) -> Option<String> {
    match val {
        Value::Object(map) => {
            for &k in keys {
                if let Some(s) = map.get(k).and_then(|v| v.as_str()) {
                    if !s.trim().is_empty() {
                        return Some(s.to_string());
                    }
                }
            }
            for child in map.values() {
                if child.is_object() || child.is_array() {
                    if let Some(found) = find_first_string(child, keys) {
                        return Some(found);
                    }
                }
            }
            None
        }
        Value::Array(items) => {
            for item in items {
                if let Some(found) = find_first_string(item, keys) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_sensitive_query_params() {
        let masked = mask_url_secrets("wss://alerts.example.com/ws?token=supersecret&room=main&cid=991");
        assert!(masked.contains("token=***"));
        assert!(masked.contains("cid=***"));
        assert!(masked.contains("room=main"));
        assert!(!masked.contains("supersecret"));
        assert!(!masked.contains("991"));

        let tf_masked = mask_url_secrets("https://widgets.tikfinity.com/JGFspy36A4");
        assert_eq!(tf_masked, "https://widgets.tikfinity.com/***");
    }

    #[test]
    fn extracts_tikfinity_token() {
        let u = Url::parse("https://widgets.tikfinity.com/JGFspy36A4").unwrap();
        assert_eq!(extract_tikfinity_screen_token(&u).as_deref(), Some("JGFspy36A4"));

        let other = Url::parse("https://example.com/events").unwrap();
        assert!(extract_tikfinity_screen_token(&other).is_none());
    }

    #[test]
    fn parses_tikfinity_socket_io_event_packet() {
        let pkt = r#"42["action_screen_execution",{"id":"exec_1","payload":{"viewer":{"nickname":"GiftKing"},"actionName":"Galaxy Gift","videoUrl":"https://cdn.tikfinity.com/galaxy.webm","volume":0.9}}]"#;
        let parsed = parse_tikfinity_event_packet(pkt, None).unwrap();
        assert_eq!(parsed.alert_id.as_deref(), Some("exec_1"));
        assert_eq!(parsed.media_url.as_deref(), Some("https://cdn.tikfinity.com/galaxy.webm"));
        assert_eq!(parsed.overlay.username.as_deref(), Some("GiftKing"));
        assert_eq!(parsed.overlay.title.as_deref(), Some("Galaxy Gift"));
    }

    #[test]
    fn parses_tikfinity_structured_screen_effect_execution() {
        let pkt = r##"42["action_screen_execution",{"id":"exec_2","context":{"durationMs":4000,"mediaVolume":60,"fadeEffect":true},"screenEffectExecutions":[{"type":"video","data":{"media":{"url":"https://cdn.tikfinity.com/clip.mp4"},"volume":75}},{"type":"alert","data":{"message":"Testuser Followed","textColor":"#000000","username":"testuser","nickname":"Testuser"}}]}]"##;
        let cfg = TikFinityScreenConfig {
            font: Some("Roboto".into()),
            custom_color: Some("#32c3a6".into()),
            enable_custom_color: true,
        };
        let parsed = parse_tikfinity_event_packet_with_config(pkt, None, Some(&cfg)).unwrap();
        assert_eq!(parsed.alert_id.as_deref(), Some("exec_2"));
        assert_eq!(parsed.duration_ms, Some(4000));
        assert!((parsed.volume - 0.75).abs() < 0.001);
        assert_eq!(parsed.media_url.as_deref(), Some("https://cdn.tikfinity.com/clip.mp4"));
        assert_eq!(parsed.overlay.title.as_deref(), Some("Testuser Followed"));
        assert_eq!(parsed.overlay.accent_color.as_deref(), Some("#000000"));
        assert_eq!(parsed.overlay.font.as_deref(), Some("Roboto"));
    }

    #[test]
    fn extracts_multiline_sse_data() {
        let frame = "event: alert\ndata: {\"event\":\"follow\"}\n";
        assert_eq!(
            extract_sse_data(frame).as_deref(),
            Some("{\"event\":\"follow\"}")
        );
    }
}
