use crate::d3d11_surface::D3d11SharedSurface;
use crate::media_cache::{is_cacheable_media_url, MediaCache};
use parking_lot::Mutex;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, OnceLock};
use std::thread::JoinHandle;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2, ICoreWebView2_8,
    ICoreWebView2CompositionController, ICoreWebView2Controller, ICoreWebView2Controller2,
    ICoreWebView2Environment, ICoreWebView2Environment3, ICoreWebView2NavigationCompletedEventArgs,
    ICoreWebView2WebMessageReceivedEventArgs, ICoreWebView2WebResourceRequestedEventArgs,
    COREWEBVIEW2_COLOR, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST,
};
use webview2_com::{
    AddScriptToExecuteOnDocumentCreatedCompletedHandler, CoreWebView2EnvironmentOptions,
    CreateCoreWebView2CompositionControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, ExecuteScriptCompletedHandler,
    NavigationCompletedEventHandler, WebMessageReceivedEventHandler,
    WebResourceRequestedEventHandler,
};
use windows::core::{w, Error as WinError, HSTRING, IUnknown, Interface, PCWSTR, PWSTR};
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
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetModuleHandleExW, GetModuleHandleW,
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DispatcherQueueOptions, RoInitialize, RoUninitialize,
    DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, RO_INIT_SINGLETHREADED,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, GetMessageW, PostMessageW,
    TranslateMessage, MSG, WM_APP, WS_DISABLED, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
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
    SetFilterJson(String),
    Shutdown,
}

const ALERT_FILTER_INIT_SCRIPT: &str = r#"(function () {
  if (window.__baInterceptorInstalled) return;
  window.__baInterceptorInstalled = true;

  var cfg = { mode: 'passthrough', listening: false, signatures: [] };
  var sigSet = new Set();
  var hasMediaRules = false;
  var hasEventRules = false;
  var lastCaptureMs = 0;
  var isSuppressed = false;
  var childDrivesSuppression = false;
  var allowWindowUntil = 0;
  var excludeGraceUntil = 0;
  var activeAllowedEls = new Set();
  var activeExcludedEls = new Set();

  function isMediaSignature(sig) {
    return typeof sig === 'string' && (sig.indexOf('media:') === 0 || sig.indexOf('media=') === 0);
  }

  function refreshSigSet() {
    var list = Array.isArray(cfg.signatures) ? cfg.signatures : [];
    sigSet = new Set(list);
    hasMediaRules = false;
    hasEventRules = false;
    for (var i = 0; i < list.length; i++) {
      if (isMediaSignature(list[i])) {
        hasMediaRules = true;
      } else if (list[i]) {
        hasEventRules = true;
      }
    }
  }

  function hasMatchingEventSig(fp) {
    if (!fp) return false;
    if (sigSet.has(fp.signature)) return true;
    return Boolean(fp.rawSignature && sigSet.has(fp.rawSignature));
  }

  function hasMatchingMediaSig(fname) {
    return sigSet.has('media:' + fname) || sigSet.has('media=' + fname);
  }

  function postAudioSuppress(suppressed) {
    try {
      var msgObj = { __ba_suppress_audio: Boolean(suppressed) };
      if (window.top === window && window.chrome && window.chrome.webview) {
        window.chrome.webview.postMessage(JSON.stringify(msgObj));
      } else if (window.top) {
        window.top.postMessage({ __ba_suppress_audio_fwd: Boolean(suppressed) }, '*');
      }
    } catch (_) {}
  }

  function setPageSuppressed(suppressed) {
    var next = Boolean(suppressed);
    try {
      var root = document.documentElement;
      if (root && root.style) {
        if (next) {
          root.style.setProperty('opacity', '0', 'important');
          root.style.setProperty('visibility', 'hidden', 'important');
        } else {
          root.style.removeProperty('opacity');
          root.style.removeProperty('visibility');
        }
      }
    } catch (_) {}
    if (isSuppressed !== next) {
      isSuppressed = next;
      postAudioSuppress(next);
    }
  }

  function refreshSuppressionState() {
    if (cfg.mode === 'passthrough' || cfg.listening || !hasMediaRules) {
      setPageSuppressed(false);
      return;
    }
    if (childDrivesSuppression) {
      return;
    }
    var now = Date.now();
    if (cfg.mode === 'allow_only') {
      var hasActive = activeAllowedEls.size > 0 || now < allowWindowUntil;
      setPageSuppressed(!hasActive);
    } else if (cfg.mode === 'exclude') {
      var blocked = activeExcludedEls.size > 0 || now < excludeGraceUntil;
      setPageSuppressed(blocked);
    }
  }

  function forwardToFrames(nextCfg) {
    try {
      var frames = document.querySelectorAll('iframe');
      for (var i = 0; i < frames.length; i++) {
        try {
          if (frames[i].contentWindow) {
            frames[i].contentWindow.postMessage({ __ba_set_filter: nextCfg }, '*');
          }
        } catch (_) {}
      }
    } catch (_) {}
  }

  window.__baSetFilter = function (next) {
    if (!next || typeof next !== 'object') return;
    cfg = {
      mode: next.mode || 'passthrough',
      listening: Boolean(next.listening),
      signatures: Array.isArray(next.signatures) ? next.signatures : []
    };
    refreshSigSet();
    if (cfg.mode === 'passthrough' || cfg.listening || !hasMediaRules) {
      childDrivesSuppression = false;
      activeAllowedEls.clear();
      activeExcludedEls.clear();
      allowWindowUntil = 0;
      excludeGraceUntil = 0;
    }
    refreshSuppressionState();
    forwardToFrames(cfg);
  };

  window.addEventListener('message', function (ev) {
    var d = ev && ev.data;
    if (!d || typeof d !== 'object') return;
    if (d.__ba_set_filter) {
      window.__baSetFilter(d.__ba_set_filter);
      return;
    }
    if (d.__ba_req_filter && window.top === window && ev.source) {
      try { ev.source.postMessage({ __ba_set_filter: cfg }, '*'); } catch (_) {}
      return;
    }
    if (typeof d.__ba_suppress_audio_fwd === 'boolean' && window.top === window) {
      childDrivesSuppression = true;
      setPageSuppressed(d.__ba_suppress_audio_fwd);
      return;
    }
    if (d.__ba_capture_fwd && window.top === window && window.chrome && window.chrome.webview) {
      cfg.listening = false;
      setPageSuppressed(false);
      try {
        window.chrome.webview.postMessage(JSON.stringify({
          __ba_captured: true,
          signature: String(d.__ba_capture_fwd.signature || ''),
          label: String(d.__ba_capture_fwd.label || '')
        }));
      } catch (_) {}
    }
  });

  var IGNORE_SOCKET_EVENTS = new Set([
    'ping', 'pong', 'heartbeat', 'hb', 'keepalive', 'status', 'connected', 'connect',
    'disconnect', 'authenticated', 'auth', 'config', 'settings', 'roomuser', 'viewercount',
    'viewer_count', 'viewers', 'chat', 'chatmessage', 'member', 'like', 'follow_count',
    'stats', 'ack', 'sync', 'pusher:ping', 'pusher:pong', 'pusher:connection_established',
    'pusher_internal:subscription_succeeded', 'macro_sync', 'mute', 'unmute', 'pause', 'unpause',
    'alertplaying', 'alertplayed', 'playing', 'played', 'done', 'finished'
  ]);

  var VOLATILE_KEYS = new Set([
    'id', '_id', 'uid', 'uuid', 'guid', 'nonce', 'seq', 'sid', 'token', 'sockettoken',
    'timestamp', 'ts', 'time', 'date', 'createdat', 'created_at', 'updatedat', 'updated_at',
    'user', 'username', 'user_name', 'displayname', 'display_name', 'nickname', 'nick',
    'sender', 'sendername', 'viewer', 'from', 'author', 'avatar', 'profilepicture',
    'profilepictureurl', 'avatarurl', 'message', 'msg', 'comment', 'text', 'body',
    'formattedamount', 'formatted_amount', 'repeatcount', 'repeat_count', 'combo', 'count',
    'execid', 'executionid', 'execution_id', 'hash', 'checksum', 'event_id', 'eventid',
    'isTest', 'istest', 'test', 'simulated'
  ]);

  var PRIORITY_KEYS = [
    'for', 'type', 'event', 'eventtype', 'event_type', 'listener', 'alert_type', 'alerttype',
    'actionname', 'action_name', 'giftname', 'gift_name', 'alertname', 'alert_name',
    'variation', 'variationname', 'variation_name', 'variationid', 'variation_id',
    'actionid', 'action_id', 'screenactionid', 'screen_action_id', 'giftid', 'gift_id',
    'alertid', 'alert_id', 'ruleid', 'rule_id', 'trigger', 'command', 'templateid',
    'template_id', 'condition', 'currency'
  ];

  var IDENTITY_PARENTS = new Set(['gift', 'variation', 'alert', 'action', 'effect', 'item', 'reward', 'sticker']);
  var MEDIA_RE = /\/([^\/?#]+\.(?:webm|mp4|mov|m4v|gif|webp|png|jpg|jpeg|mp3|wav|ogg|flac|m4a))(?:$|[?#])/i;

  function splitPackets(raw) {
    if (typeof raw !== 'string') return [];
    var trimmed = raw.trim();
    if (!trimmed) return [];
    if (trimmed.indexOf('\x1e') !== -1) {
      return trimmed.split('\x1e');
    }
    if (/^\d+:/.test(trimmed)) {
      var out = [];
      var re = /\d+:(\d*(?:42[\s\S]*?|{[\s\S]*?}|\[[\s\S]*?\]))(?=\d+:|$)/g;
      var m;
      while ((m = re.exec(trimmed)) !== null) {
        out.push(m[1]);
      }
      if (out.length > 0) return out;
    }
    return [trimmed];
  }

  function parsePayload(raw) {
    if (typeof raw !== 'string') return null;
    var s = raw.trim();
    if (!s || s === '2' || s === '3' || s === '40' || s === '41' || s.charAt(0) === '0') {
      return null;
    }
    var sockEvent = null;
    var payload = null;
    var sio = s.match(/^42\d*(?:\/[^,\[]+,)?(\[[\s\S]*\])$/);
    if (sio) {
      try {
        var arr = JSON.parse(sio[1]);
        if (!Array.isArray(arr) || arr.length === 0) return null;
        if (typeof arr[0] === 'string') sockEvent = arr[0];
        payload = arr.length > 1 ? arr[1] : {};
      } catch (_) {
        return null;
      }
    } else if (s.charAt(0) === '{' || s.charAt(0) === '[') {
      try {
        payload = JSON.parse(s);
      } catch (_) {
        return null;
      }
    } else {
      return null;
    }

    if (sockEvent && IGNORE_SOCKET_EVENTS.has(sockEvent.toLowerCase())) {
      return null;
    }
    if (!payload || typeof payload !== 'object') {
      return null;
    }
    return { sockEvent: sockEvent, payload: payload };
  }

  function extractAlertFingerprint(raw) {
    var parsed = parsePayload(raw);
    if (!parsed) return null;

    var kv = Object.create(null);
    var mediaFiles = [];

    function walk(node, parentKey, depth) {
      if (depth > 6 || node === null || node === undefined) return;
      if (typeof node === 'string') {
        var ns = node.trim();
        if (ns && (ns.charAt(0) === '{' || ns.charAt(0) === '[') && depth < 4) {
          try {
            var nested = JSON.parse(ns);
            if (nested && typeof nested === 'object') {
              walk(nested, parentKey, depth + 1);
              return;
            }
          } catch (_) {}
        }
        var mm = ns.match(MEDIA_RE);
        if (mm && mm[1]) {
          var mf = mm[1].toLowerCase();
          if (mediaFiles.indexOf(mf) === -1 && mediaFiles.length < 3) {
            mediaFiles.push(mf);
          }
        }
        return;
      }
      if (typeof node !== 'object') return;
      if (Array.isArray(node)) {
        for (var i = 0; i < node.length && i < 6; i++) {
          walk(node[i], parentKey, depth + 1);
        }
        return;
      }
      var keys = Object.keys(node);
      for (var j = 0; j < keys.length; j++) {
        var k = keys[j];
        var kl = k.toLowerCase();
        var v = node[k];
        if (kl === 'message' && Array.isArray(v)) {
          walk(v, kl, depth + 1);
          continue;
        }
        if ((kl === 'data' || kl === 'payload') && typeof v === 'string') {
          walk(v, kl, depth + 1);
          continue;
        }
        if (VOLATILE_KEYS.has(kl)) continue;

        if (typeof v === 'string') {
          var vs = v.trim();
          if (!vs) continue;
          var m = vs.match(MEDIA_RE);
          if (m && m[1]) {
            var fn = m[1].toLowerCase();
            if (mediaFiles.indexOf(fn) === -1 && mediaFiles.length < 3) {
              mediaFiles.push(fn);
            }
            continue;
          }
          if (PRIORITY_KEYS.indexOf(kl) !== -1) {
            if (!kv[kl]) kv[kl] = vs.slice(0, 64);
          } else if (kl === 'name' && IDENTITY_PARENTS.has(parentKey)) {
            if (!kv[parentKey + '_name']) kv[parentKey + '_name'] = vs.slice(0, 64);
          }
        } else if (typeof v === 'number' || typeof v === 'boolean') {
          if (PRIORITY_KEYS.indexOf(kl) !== -1) {
            if (!kv[kl]) kv[kl] = String(v);
          }
        } else if (v && typeof v === 'object') {
          walk(v, kl, depth + 1);
        }
      }
    }

    walk(parsed.payload, '', 0);

    var primaryType = kv.type || kv.event || kv.eventtype || kv.event_type || kv.listener || parsed.sockEvent || '';
    if (primaryType && IGNORE_SOCKET_EVENTS.has(String(primaryType).toLowerCase())) {
      return null;
    }

    var parts = [];
    if (parsed.sockEvent && parsed.sockEvent.toLowerCase() !== 'message' && parsed.sockEvent.toLowerCase() !== 'event') {
      parts.push('sock=' + parsed.sockEvent.slice(0, 40));
    }
    for (var pi = 0; pi < PRIORITY_KEYS.length; pi++) {
      var pk = PRIORITY_KEYS[pi];
      if (kv[pk] !== undefined) parts.push(pk + '=' + kv[pk]);
    }
    var extraKeys = Object.keys(kv).sort();
    for (var ei = 0; ei < extraKeys.length; ei++) {
      var ek = extraKeys[ei];
      if (PRIORITY_KEYS.indexOf(ek) === -1) {
        parts.push(ek + '=' + kv[ek]);
      }
    }
    if (mediaFiles.length > 0) {
      parts.push('media=' + mediaFiles.slice().sort().join(','));
    }
    if (parts.length === 0) return null;

    var signature = parts.join('|').slice(0, 320);
    var label = kv.actionname || kv.action_name || kv.giftname || kv.gift_name ||
      kv.alertname || kv.alert_name || kv.variationname || kv.variation_name ||
      kv.alert_type || kv.alerttype || '';
    if (!label) {
      var namedKey = extraKeys.find(function (k) { return /_name$/.test(k); });
      if (namedKey) label = kv[namedKey];
    }
    if (!label) {
      var typePart = kv.type || kv.event || kv.eventtype || kv.event_type || kv.listener || kv.trigger || kv.command || '';
      var varPart = kv.variation || kv.variationid || kv.variation_id || '';
      if (typePart && varPart) label = typePart + ': ' + varPart;
      else if (typePart) label = typePart;
      else if (mediaFiles.length > 0) label = mediaFiles[0];
      else if (parsed.sockEvent) label = parsed.sockEvent;
      else label = signature;
    }
    label = String(label).replace(/\s+/g, ' ').trim().slice(0, 48);
    if (!label) label = signature.slice(0, 48);
    return { signature: 'evt:' + signature, rawSignature: signature, label: label };
  }

  function emitCaptured(fp) {
    cfg.listening = false;
    lastCaptureMs = Date.now();
    if (!Array.isArray(cfg.signatures)) cfg.signatures = [];
    if (cfg.signatures.indexOf(fp.signature) === -1) cfg.signatures.push(fp.signature);
    refreshSigSet();
    activeExcludedEls.clear();
    excludeGraceUntil = 0;
    setPageSuppressed(false);
    try {
      if (window.top === window && window.chrome && window.chrome.webview) {
        window.chrome.webview.postMessage(JSON.stringify({
          __ba_captured: true,
          signature: fp.signature,
          label: fp.label
        }));
      } else if (window.top) {
        window.top.postMessage({ __ba_capture_fwd: fp }, '*');
      }
    } catch (_) {}
  }

  function evaluateFingerprint(fp) {
    if (!fp) return true;
    if (cfg.listening) {
      emitCaptured(fp);
      return true;
    }
    if (cfg.mode === 'allow_only') {
      if (!hasEventRules) {
        return true;
      }
      var ok = hasMatchingEventSig(fp);
      if (ok && hasMediaRules) {
        allowWindowUntil = Date.now() + 8000;
        refreshSuppressionState();
      }
      return ok;
    }
    if (cfg.mode === 'exclude') {
      return !hasMatchingEventSig(fp);
    }
    return true;
  }

  function handleIncomingData(rawData) {
    if (cfg.mode === 'passthrough' && !cfg.listening) {
      return true;
    }
    var textData = rawData;
    if (typeof textData !== 'string') {
      try {
        if (textData && (textData instanceof ArrayBuffer || ArrayBuffer.isView(textData))) {
          textData = new TextDecoder('utf-8').decode(textData);
        }
      } catch (_) {}
    }
    if (typeof textData !== 'string') {
      return true;
    }
    var packets = splitPackets(textData);
    for (var i = 0; i < packets.length; i++) {
      var fp = extractAlertFingerprint(packets[i]);
      if (fp && !evaluateFingerprint(fp)) {
        return false;
      }
    }
    return true;
  }

  function patchMessageTarget(TargetCtor) {
    if (!TargetCtor || !TargetCtor.prototype) return;
    var proto = TargetCtor.prototype;
    var desc = Object.getOwnPropertyDescriptor(proto, 'onmessage');
    if (desc && desc.set && !proto.__baPatchedOnMsg) {
      proto.__baPatchedOnMsg = true;
      Object.defineProperty(proto, 'onmessage', {
        configurable: true,
        enumerable: true,
        get: desc.get,
        set: function (fn) {
          if (typeof fn !== 'function') {
            return desc.set.call(this, fn);
          }
          var wrapped = function (ev) {
            if (ev && !handleIncomingData(ev.data)) return;
            return fn.call(this, ev);
          };
          return desc.set.call(this, wrapped);
        }
      });
    }
    var origAdd = proto.addEventListener;
    var origRem = proto.removeEventListener;
    if (typeof origAdd === 'function' && !proto.__baPatchedListeners) {
      proto.__baPatchedListeners = true;
      proto.addEventListener = function (type, listener, options) {
        if (type === 'message' && typeof listener === 'function') {
          if (!this.__baListenerMap) this.__baListenerMap = new WeakMap();
          var wrapped = this.__baListenerMap.get(listener);
          if (!wrapped) {
            wrapped = function (ev) {
              if (ev && !handleIncomingData(ev.data)) return;
              return listener.call(this, ev);
            };
            this.__baListenerMap.set(listener, wrapped);
          }
          return origAdd.call(this, type, wrapped, options);
        }
        return origAdd.call(this, type, listener, options);
      };
      if (typeof origRem === 'function') {
        proto.removeEventListener = function (type, listener, options) {
          if (type === 'message' && this.__baListenerMap && this.__baListenerMap.has(listener)) {
            return origRem.call(this, type, this.__baListenerMap.get(listener), options);
          }
          return origRem.call(this, type, listener, options);
        };
      }
    }
  }

  // Fallback for widgets triggering media elements directly without WS JSON.
  if (window.HTMLMediaElement && HTMLMediaElement.prototype && !HTMLMediaElement.prototype.__baPatchedPlay) {
    HTMLMediaElement.prototype.__baPatchedPlay = true;
    var origMediaPlay = HTMLMediaElement.prototype.play;
    HTMLMediaElement.prototype.play = function () {
      if (cfg.listening || hasMediaRules) {
        try { handleDomMediaNode(this); } catch (_) {}
      }
      return origMediaPlay.apply(this, arguments);
    };
  }

  function watchMediaEnd(el, isExcluded) {
    if (!el || el.__baEndWatched) return;
    el.__baEndWatched = true;
    el.addEventListener('ended', function () {
      if (isExcluded) {
        activeExcludedEls.delete(el);
        if (activeExcludedEls.size === 0) {
          excludeGraceUntil = Date.now() + 250;
        }
      } else {
        activeAllowedEls.delete(el);
        if (activeAllowedEls.size === 0) {
          allowWindowUntil = Date.now() + 250;
        }
      }
      setTimeout(refreshSuppressionState, 280);
    });
  }

  function isElementStillActive(el) {
    if (!el || !document.contains(el)) return false;
    var src = el.currentSrc || el.src || (el.getAttribute && el.getAttribute('src')) || '';
    if (!src) return false;
    if (el.ended) return false;
    try {
      var cs = window.getComputedStyle(el);
      if (cs && cs.display === 'none') return false;
    } catch (_) {}
    return true;
  }

  setInterval(function () {
    if (!hasMediaRules || cfg.listening || cfg.mode === 'passthrough') {
      if (isSuppressed) refreshSuppressionState();
      return;
    }
    var hadExcluded = activeExcludedEls.size > 0;
    var hadAllowed = activeAllowedEls.size > 0;
    if (!hadAllowed && !hadExcluded && !isSuppressed && cfg.mode !== 'allow_only') {
      return;
    }
    activeAllowedEls.forEach(function (el) {
      if (!isElementStillActive(el)) activeAllowedEls.delete(el);
    });
    activeExcludedEls.forEach(function (el) {
      if (!isElementStillActive(el)) activeExcludedEls.delete(el);
    });
    if (hadExcluded && activeExcludedEls.size === 0) {
      excludeGraceUntil = Math.min(excludeGraceUntil, Date.now() + 250);
    }
    if (hadAllowed && activeAllowedEls.size === 0) {
      allowWindowUntil = Math.min(allowWindowUntil, Date.now() + 250);
    }
    refreshSuppressionState();
  }, 350);

  // Universal DOM fallback for alerts playing <video>/<audio>/<img> animations directly.
  function handleDomMediaNode(el) {
    try {
      if (!cfg.listening && !hasMediaRules) return;
      if (!el || !el.tagName) return;
      var tag = el.tagName.toUpperCase();
      if (tag === 'SOURCE' && el.parentElement) {
        handleDomMediaNode(el.parentElement);
        return;
      }
      if (tag !== 'VIDEO' && tag !== 'AUDIO' && tag !== 'IMG') return;
      var src = el.currentSrc || el.src || (el.getAttribute && el.getAttribute('src')) || '';
      var mm = src.match(MEDIA_RE);
      if (!mm || !mm[1]) return;
      var fname = mm[1].toLowerCase();
      var mediaSig = 'media:' + fname;
      if (cfg.listening && (Date.now() - lastCaptureMs > 1500)) {
        emitCaptured({ signature: mediaSig, label: fname });
        return;
      }
      if (!hasMediaRules) return;
      if (cfg.mode === 'allow_only') {
        if (hasMatchingMediaSig(fname)) {
          activeAllowedEls.add(el);
          watchMediaEnd(el, false);
          refreshSuppressionState();
        }
        return;
      }
      if (cfg.mode === 'exclude') {
        if (hasMatchingMediaSig(fname)) {
          activeExcludedEls.add(el);
          excludeGraceUntil = Date.now() + 8000;
          watchMediaEnd(el, true);
          refreshSuppressionState();
        }
        return;
      }
    } catch (_) {}
  }

  document.addEventListener('play', function (ev) {
    if (cfg.listening || hasMediaRules) {
      handleDomMediaNode(ev && ev.target);
    }
  }, true);

  try {
    var obs = new MutationObserver(function (mutations) {
      if (!cfg.listening && !hasMediaRules) return;
      for (var mi = 0; mi < mutations.length; mi++) {
        var mut = mutations[mi];
        if (mut.type === 'attributes') {
          handleDomMediaNode(mut.target);
        } else if (mut.addedNodes) {
          for (var ai = 0; ai < mut.addedNodes.length; ai++) {
            var n = mut.addedNodes[ai];
            handleDomMediaNode(n);
            if (n && n.querySelectorAll) {
              var nested = n.querySelectorAll('video,audio,img,source');
              for (var ni = 0; ni < nested.length; ni++) {
                handleDomMediaNode(nested[ni]);
              }
            }
          }
        }
      }
    });
    if (document.documentElement) {
      obs.observe(document.documentElement, {
        childList: true,
        subtree: true,
        attributes: true,
        attributeFilter: ['src']
      });
    } else {
      window.addEventListener('DOMContentLoaded', function () {
        obs.observe(document.documentElement, {
          childList: true,
          subtree: true,
          attributes: true,
          attributeFilter: ['src']
        });
      });
    }
  } catch (_) {}

  if (window.top && window.top !== window) {
    var reqFilter = function () {
      try { window.top.postMessage({ __ba_req_filter: true }, '*'); } catch (_) {}
    };
    reqFilter();
    window.addEventListener('DOMContentLoaded', reqFilter);
    window.addEventListener('load', reqFilter);
  }

  patchMessageTarget(window.WebSocket);
  patchMessageTarget(window.EventSource);
})();"#;

pub struct WebViewWorker {
    tx: mpsc::Sender<WorkerCommand>,
    hwnd_val: Arc<Mutex<usize>>,
    playing: Arc<AtomicBool>,
    last_error: Arc<Mutex<Option<String>>>,
    captured_queue: Arc<Mutex<VecDeque<String>>>,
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
        let captured_queue = Arc::new(Mutex::new(VecDeque::new()));

        let (ready_tx, ready_rx) = mpsc::channel::<Result<usize, String>>();

        let hwnd_clone = Arc::clone(&hwnd_val);
        let playing_clone = Arc::clone(&playing);
        let err_clone = Arc::clone(&last_error);
        let cap_clone = Arc::clone(&captured_queue);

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
                    cap_clone,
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
                captured_queue,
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
            WorkerCommand::SetMuted(_) | WorkerCommand::SetFilterJson(_) => {}
        }
        let _ = self.tx.send(cmd);
        let hwnd = *self.hwnd_val.lock();
        if hwnd != 0 {
            unsafe {
                let _ = PostMessageW(HWND(hwnd as *mut _), WM_WV2_COMMAND, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn poll_captured_alert(&self) -> Option<String> {
        self.captured_queue.lock().pop_front()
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
    suppress_audio: bool,
    pending_filter_json: Option<String>,
    init_script_ready: bool,
    captured_queue: Arc<Mutex<VecDeque<String>>>,
    last_error: Arc<Mutex<Option<String>>>,
}

impl StaState {
    fn navigate_or_queue(&mut self, url: String) {
        self.pending_url = Some(url.clone());
        if self.init_script_ready {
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
    }

    fn stop_playback(&mut self) {
        self.pending_url = Some("about:blank".to_string());
        if self.init_script_ready {
            if let Some(ref wv) = self.webview {
                let blank = HSTRING::from("about:blank");
                let _ = unsafe { wv.Navigate(&blank) };
                self.pending_url = None;
            }
        }
        self.surface.clear_transparent();
    }

    fn sync_effective_mute(&self) {
        let effective = self.pending_muted || self.suppress_audio;
        if let Some(ref wv) = self.webview {
            if let Ok(wv8) = wv.cast::<ICoreWebView2_8>() {
                let _ = unsafe { wv8.SetIsMuted(effective) };
            }
        }
    }

    fn apply_muted(&mut self, muted: bool) {
        self.pending_muted = muted;
        self.sync_effective_mute();
    }

    fn apply_suppress_audio(&mut self, suppress: bool) {
        self.suppress_audio = suppress;
        self.sync_effective_mute();
    }

    fn apply_filter_json(&mut self, json: String) {
        self.pending_filter_json = Some(json.clone());
        if let Some(ref wv) = self.webview {
            let script = format!(
                "if (typeof window.__baSetFilter !== 'function') {{ {ALERT_FILTER_INIT_SCRIPT} }} window.__baSetFilter && window.__baSetFilter({json});"
            );
            let hscript = HSTRING::from(script);
            let done = ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(())));
            let _ = unsafe { wv.ExecuteScript(&hscript, &done) };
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
    captured_queue: Arc<Mutex<VecDeque<String>>>,
    ready_tx: mpsc::Sender<Result<usize, String>>,
) {
    unsafe {
        let _ = RoInitialize(RO_INIT_SINGLETHREADED);
    }

    let setup = unsafe {
        init_sta_components(
            &surface,
            width,
            height,
            Arc::clone(&captured_queue),
            Arc::clone(&last_error),
        )
    };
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
                        WorkerCommand::SetFilterJson(json) => {
                            sta_rc.borrow_mut().apply_filter_json(json);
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
    captured_queue: Arc<Mutex<VecDeque<String>>>,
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

    // Hidden off-screen, click-through parent window using built-in "Static" class
    // so WebView2's companion Chrome_WidgetWin_1 never overlaps desktop input.
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED,
        w!("Static"),
        w!("SlobsNativeAlertWebView2"),
        WS_POPUP | WS_DISABLED,
        -32000,
        -32000,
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
        suppress_audio: false,
        pending_filter_json: None,
        init_script_ready: false,
        captured_queue,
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
            let env_for_ctrl = env.clone();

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

                                let cap_q = Arc::clone(&sta.captured_queue);
                                let sta_msg_weak = Rc::downgrade(&sta_ref2);
                                let msg_handler = WebMessageReceivedEventHandler::create(Box::new(
                                    move |_sender,
                                          args: Option<ICoreWebView2WebMessageReceivedEventArgs>| {
                                        let Some(args) = args else {
                                            return Ok(());
                                        };
                                        let mut raw_pwstr = PWSTR::null();
                                        if args.TryGetWebMessageAsString(&mut raw_pwstr).is_ok()
                                            && !raw_pwstr.is_null()
                                        {
                                            let msg = raw_pwstr.to_string().unwrap_or_default();
                                            windows::Win32::System::Com::CoTaskMemFree(Some(
                                                raw_pwstr.0 as *const _,
                                            ));
                                            if msg.len() <= 1024 {
                                                if let Ok(val) =
                                                    serde_json::from_str::<serde_json::Value>(&msg)
                                                {
                                                    if let Some(sup) = val
                                                        .get("__ba_suppress_audio")
                                                        .and_then(|b| b.as_bool())
                                                    {
                                                        if let Some(sr) = sta_msg_weak.upgrade() {
                                                            sr.borrow_mut().apply_suppress_audio(sup);
                                                        }
                                                    } else if val
                                                        .get("__ba_captured")
                                                        .and_then(|b| b.as_bool())
                                                        == Some(true)
                                                    {
                                                        let sig = val
                                                            .get("signature")
                                                            .and_then(|s| s.as_str())
                                                            .unwrap_or("")
                                                            .trim()
                                                            .to_string();
                                                        let label = val
                                                            .get("label")
                                                            .and_then(|s| s.as_str())
                                                            .unwrap_or("")
                                                            .trim()
                                                            .to_string();
                                                        if !sig.is_empty() {
                                                            let clean = serde_json::json!({
                                                                "signature": sig,
                                                                "label": if label.is_empty() { sig } else { label }
                                                            })
                                                            .to_string();
                                                            let mut q = cap_q.lock();
                                                            if q.len() < 32 {
                                                                q.push_back(clean);
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        Ok(())
                                    },
                                ));
                                let mut msg_token = std::mem::zeroed();
                                let _ = wv.add_WebMessageReceived(&msg_handler, &mut msg_token);

                                let sta_nav_weak = Rc::downgrade(&sta_ref2);
                                let nav_handler = NavigationCompletedEventHandler::create(Box::new(
                                    move |_sender,
                                          _args: Option<ICoreWebView2NavigationCompletedEventArgs>| {
                                        if let Some(sr) = sta_nav_weak.upgrade() {
                                            let mut st = sr.borrow_mut();
                                            if let Some(cfg_json) = st.pending_filter_json.clone() {
                                                st.apply_filter_json(cfg_json);
                                            }
                                        }
                                        Ok(())
                                    },
                                ));
                                let mut nav_token = std::mem::zeroed();
                                let _ = wv.add_NavigationCompleted(&nav_handler, &mut nav_token);

                                let sta_fnav_weak = Rc::downgrade(&sta_ref2);
                                let fnav_handler = NavigationCompletedEventHandler::create(
                                    Box::new(
                                        move |_sender,
                                              _args: Option<
                                            ICoreWebView2NavigationCompletedEventArgs,
                                        >| {
                                            if let Some(sr) = sta_fnav_weak.upgrade() {
                                                let mut st = sr.borrow_mut();
                                                if let Some(cfg_json) =
                                                    st.pending_filter_json.clone()
                                                {
                                                    st.apply_filter_json(cfg_json);
                                                }
                                            }
                                            Ok(())
                                        },
                                    ),
                                );
                                let mut fnav_token = std::mem::zeroed();
                                let _ = wv.add_FrameNavigationCompleted(
                                    &fnav_handler,
                                    &mut fnav_token,
                                );

                                for ctx in [
                                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA,
                                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE,
                                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH,
                                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST,
                                ] {
                                    let _ = wv.AddWebResourceRequestedFilter(w!("https://*"), ctx);
                                    let _ = wv.AddWebResourceRequestedFilter(w!("http://*"), ctx);
                                }

                                let cache = Arc::clone(shared_media_cache());
                                let env_wres = env_for_ctrl.clone();
                                let wres_handler = WebResourceRequestedEventHandler::create(
                                    Box::new(
                                        move |_sender,
                                              args: Option<
                                            ICoreWebView2WebResourceRequestedEventArgs,
                                        >| {
                                            let Some(args) = args else {
                                                return Ok(());
                                            };
                                            let Ok(req) = args.Request() else {
                                                return Ok(());
                                            };
                                            let mut method_pw = PWSTR::null();
                                            if req.Method(&mut method_pw).is_err() {
                                                return Ok(());
                                            }
                                            let method = take_pwstr(method_pw);
                                            if !method.eq_ignore_ascii_case("GET") {
                                                return Ok(());
                                            }
                                            let mut uri_pw = PWSTR::null();
                                            if req.Uri(&mut uri_pw).is_err() {
                                                return Ok(());
                                            }
                                            let uri = take_pwstr(uri_pw);
                                            let mut ctx = Default::default();
                                            let _ = args.ResourceContext(&mut ctx);
                                            let is_media_ctx =
                                                ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA;
                                            if !is_cacheable_media_url(&uri, is_media_ctx) {
                                                return Ok(());
                                            }

                                            let mut range_opt: Option<String> = None;
                                            let mut origin_opt: Option<String> = None;
                                            if let Ok(headers) = req.Headers() {
                                                let mut r_pw = PWSTR::null();
                                                if headers.GetHeader(w!("Range"), &mut r_pw).is_ok()
                                                {
                                                    let r = take_pwstr(r_pw);
                                                    if !r.is_empty() {
                                                        range_opt = Some(r);
                                                    }
                                                }
                                                let mut o_pw = PWSTR::null();
                                                if headers.GetHeader(w!("Origin"), &mut o_pw).is_ok()
                                                {
                                                    let o = take_pwstr(o_pw);
                                                    if !o.is_empty() {
                                                        origin_opt = Some(o);
                                                    }
                                                }
                                            }

                                            if let Some(cached) = cache.try_serve(
                                                &uri,
                                                range_opt.as_deref(),
                                                origin_opt.as_deref(),
                                            ) {
                                                if let Some(stream) =
                                                    SHCreateMemStream(Some(&cached.body))
                                                {
                                                    let reason_h = HSTRING::from(cached.reason);
                                                    let headers_h = HSTRING::from(
                                                        cached.headers.trim_end(),
                                                    );
                                                    if let Ok(resp) = env_wres
                                                        .CreateWebResourceResponse(
                                                            &stream,
                                                            cached.status_code,
                                                            &reason_h,
                                                            &headers_h,
                                                        )
                                                    {
                                                        let _ = args.SetResponse(&resp);
                                                    }
                                                }
                                            } else {
                                                cache.enqueue_background_download(uri);
                                            }
                                            Ok(())
                                        },
                                    ),
                                );
                                let mut wres_token = std::mem::zeroed();
                                let _ = wv.add_WebResourceRequested(&wres_handler, &mut wres_token);

                                let sta_script_weak = Rc::downgrade(&sta_ref2);
                                let script_handler =
                                    AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(
                                        Box::new(move |_res, _id| {
                                            if let Some(sr) = sta_script_weak.upgrade() {
                                                let mut st = sr.borrow_mut();
                                                st.init_script_ready = true;
                                                if let Some(cfg_json) =
                                                    st.pending_filter_json.clone()
                                                {
                                                    st.apply_filter_json(cfg_json);
                                                }
                                                if let Some(u) = st.pending_url.take() {
                                                    st.navigate_or_queue(u);
                                                }
                                            }
                                            Ok(())
                                        }),
                                    );
                                let init_js = HSTRING::from(ALERT_FILTER_INIT_SCRIPT);
                                let reg_res = wv.AddScriptToExecuteOnDocumentCreated(
                                    &init_js,
                                    &script_handler,
                                );
                                sta.webview = Some(wv);
                                if reg_res.is_err() {
                                    sta.init_script_ready = true;
                                    if let Some(cfg_json) = sta.pending_filter_json.clone() {
                                        sta.apply_filter_json(cfg_json);
                                    }
                                    if let Some(u) = sta.pending_url.take() {
                                        sta.navigate_or_queue(u);
                                    }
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

unsafe fn take_pwstr(pw: PWSTR) -> String {
    if pw.is_null() {
        return String::new();
    }
    let s = pw.to_string().unwrap_or_default();
    CoTaskMemFree(Some(pw.0 as *const _));
    s
}

static SHARED_MEDIA_CACHE: OnceLock<Arc<MediaCache>> = OnceLock::new();

fn shared_media_cache() -> &'static Arc<MediaCache> {
    SHARED_MEDIA_CACHE.get_or_init(|| {
        let enabled = load_media_cache_enabled_from_settings();
        MediaCache::new(current_backend_dir().join("media-cache"), enabled)
    })
}

fn read_settings_json() -> Option<serde_json::Value> {
    let backend_dir = current_backend_dir();
    let parent_settings = backend_dir
        .parent()
        .map(|p| p.join("settings.json"))
        .filter(|p| p.is_file());
    let settings_path = parent_settings.unwrap_or_else(|| backend_dir.join("settings.json"));
    let raw = std::fs::read_to_string(&settings_path).ok()?;
    serde_json::from_str::<serde_json::Value>(&raw).ok()
}

fn load_media_cache_enabled_from_settings() -> bool {
    read_settings_json()
        .and_then(|val| val.get("enable_media_cache").and_then(|v| v.as_bool()))
        .unwrap_or(true)
}

fn load_browser_args_from_settings() -> String {
    let mut force_gpu = true;
    let mut disable_bg = true;
    let mut allow_autoplay = true;
    let mut extra = String::new();

    if let Some(val) = read_settings_json() {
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
