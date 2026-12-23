#![forbid(unsafe_code)]
//! Chrome DevTools Protocol (CDP) browser automation adapter for Seadive.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use seadive_core::FailureClass;
use seadive_runtime::CancelToken;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;
use tokio::net::TcpStream;
use tokio::sync::Mutex as AsyncMutex;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async_with_config};

/// Errors produced by browser CDP discovery, connection, and DOM operations.
#[derive(Debug, Error)]
pub enum BrowserError {
    /// Browser debugging endpoint was not reachable or closed.
    #[error("browser CDP endpoint unavailable: {detail}")]
    CdpUnavailable { detail: String },

    /// Debugging endpoint failed loopback security validation.
    #[error("untrusted browser debugging endpoint `{url}`: {reason}")]
    UntrustedEndpoint { url: String, reason: String },

    /// Requested browser page target was not found.
    #[error("browser target not found: {detail}")]
    TargetNotFound { detail: String },

    /// Target page URL or selector failed validation.
    #[error("invalid browser argument: {reason}")]
    InvalidArgument { reason: String },

    /// CDP command timed out.
    #[error("browser CDP operation timed out after {timeout_ms} ms")]
    Timeout { timeout_ms: u64 },

    /// Operation was cancelled.
    #[error("browser operation cancelled")]
    Cancelled,

    /// CDP protocol or DOM query error.
    #[error("browser CDP error: {detail}")]
    ProtocolError { detail: String },
}

impl BrowserError {
    /// Maps browser error to a [`FailureClass`].
    #[must_use]
    pub const fn failure_class(&self) -> FailureClass {
        match self {
            Self::Cancelled => FailureClass::Cancelled,
            Self::Timeout { .. } => FailureClass::Timeout,
            Self::UntrustedEndpoint { .. } | Self::InvalidArgument { .. } => {
                FailureClass::ValidationFailed
            }
            Self::CdpUnavailable { .. } | Self::TargetNotFound { .. } => FailureClass::Transient,
            Self::ProtocolError { .. } => FailureClass::Fatal,
        }
    }
}

/// Returns `true` when failure indicates CDP is unavailable and Seadive should fall back to UIA/vision (`M4.11`).
#[must_use]
pub const fn is_cdp_fallback_eligible(err: &BrowserError) -> bool {
    matches!(
        err,
        BrowserError::CdpUnavailable { .. }
            | BrowserError::TargetNotFound { .. }
            | BrowserError::Timeout { .. }
    )
}

/// Target descriptor returned by Chromium `/json/list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserTarget {
    pub id: String,
    #[serde(rename = "type")]
    pub target_type: String,
    pub title: String,
    pub url: String,
    #[serde(rename = "webSocketDebuggerUrl", default)]
    pub web_socket_debugger_url: String,
}

/// Compact interactive DOM control metadata extracted via CDP (`Runtime.evaluate`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DomElementInfo {
    pub selector: String,
    pub tag: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub input_type: String,
    #[serde(default)]
    pub visible: bool,
    /// Native CDP backend node identifier for Shadow DOM / cross-origin iframe actuation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend_dom_node_id: Option<i64>,
}

/// Active browser tab metadata, compact page/media summary, and visible interactive DOM controls.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserDomSnapshot {
    pub port: u16,
    pub target_id: String,
    pub title: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_state: Option<String>,
    pub elements: Vec<DomElementInfo>,
}

/// Validates that a CDP WebSocket URL binds strictly to a loopback host (`SPEC.md` §9.1).
pub fn validate_loopback_ws_url(ws_url: &str) -> Result<(), BrowserError> {
    let trimmed = ws_url.trim();
    let Some(parsed) = seadive_core::parse_url_authority(trimmed) else {
        return Err(BrowserError::UntrustedEndpoint {
            url: trimmed.to_string(),
            reason: "invalid CDP WebSocket URL".to_string(),
        });
    };
    if !parsed.scheme.eq_ignore_ascii_case("ws") {
        return Err(BrowserError::UntrustedEndpoint {
            url: trimmed.to_string(),
            reason: "only local ws:// CDP endpoints are allowed".to_string(),
        });
    }
    if seadive_core::is_loopback_host(parsed.host) {
        Ok(())
    } else {
        Err(BrowserError::UntrustedEndpoint {
            url: trimmed.to_string(),
            reason: format!("host `{}` is not a loopback address", parsed.host),
        })
    }
}

fn validate_navigation_url(url: &str) -> Result<(), BrowserError> {
    let trimmed = url.trim();
    if seadive_core::is_valid_http_url(trimmed) {
        Ok(())
    } else {
        Err(BrowserError::InvalidArgument {
            reason: format!(
                "only valid http:// or https:// navigation URLs are allowed, got `{trimmed}`"
            ),
        })
    }
}

fn check_eval_exception(eval: &Value, context: &str) -> Result<(), BrowserError> {
    if let Some(exc) = eval.get("exceptionDetails") {
        let desc = exc
            .pointer("/exception/description")
            .or_else(|| exc.get("text"))
            .and_then(Value::as_str)
            .unwrap_or("JavaScript evaluation error");
        return Err(BrowserError::ProtocolError {
            detail: format!("{context}: {desc}"),
        });
    }
    Ok(())
}

fn loopback_http_client() -> reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .no_proxy()
                .tcp_nodelay(true)
                .pool_max_idle_per_host(4)
                .build()
                .unwrap_or_else(|_| reqwest::Client::new())
        })
        .clone()
}

/// Discovers inspectable page targets from a local loopback CDP debugging port.
pub async fn discover_targets(
    port: u16,
    timeout: Duration,
    cancel: &CancelToken,
) -> Result<Vec<BrowserTarget>, BrowserError> {
    if port == 0 {
        return Err(BrowserError::InvalidArgument {
            reason: "CDP port must be non-zero".to_string(),
        });
    }
    if cancel.is_cancelled() {
        return Err(BrowserError::Cancelled);
    }

    let url = format!("http://127.0.0.1:{port}/json/list");
    let client = loopback_http_client();
    let deadline = tokio::time::Instant::now() + timeout;
    let resp = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(BrowserError::Cancelled),
        res = tokio::time::timeout_at(deadline, client.get(&url).send()) => match res {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => return Err(BrowserError::CdpUnavailable { detail: e.to_string() }),
            Err(_) => return Err(BrowserError::Timeout { timeout_ms: timeout.as_millis() as u64 }),
        }
    };
    if !resp.status().is_success() {
        return Err(BrowserError::CdpUnavailable {
            detail: format!("CDP /json/list returned HTTP {}", resp.status()),
        });
    }

    let targets: Vec<BrowserTarget> = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(BrowserError::Cancelled),
        res = tokio::time::timeout_at(deadline, resp.json()) => match res {
            Ok(Ok(list)) => list,
            Ok(Err(e)) => return Err(BrowserError::ProtocolError { detail: format!("invalid /json/list JSON: {e}") }),
            Err(_) => return Err(BrowserError::Timeout { timeout_ms: timeout.as_millis() as u64 }),
        }
    };

    Ok(targets
        .into_iter()
        .filter(|t| t.target_type == "page" && !t.web_socket_debugger_url.is_empty())
        .collect())
}

type WsStream = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Lightweight WebSocket CDP client for a single browser page target.
pub struct CdpSession {
    sink: SplitSink<WsStream, Message>,
    stream: SplitStream<WsStream>,
    next_id: u64,
    page_events_enabled: bool,
    saw_page_loaded: bool,
    network_events_enabled: bool,
    inflight_requests: HashSet<String>,
    /// 0 = untried, 1 = `Runtime.addBinding("__seadiveDomPush")` active, 2 = unsupported (poll fallback).
    dom_binding_state: u8,
    dom_rev: u64,
}

impl CdpSession {
    /// Connects to a validated loopback CDP WebSocket endpoint.
    pub async fn connect(
        ws_url: &str,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<Self, BrowserError> {
        validate_loopback_ws_url(ws_url)?;
        if cancel.is_cancelled() {
            return Err(BrowserError::Cancelled);
        }

        let (ws, _) = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(BrowserError::Cancelled),
            res = tokio::time::timeout(timeout, connect_async_with_config(ws_url, None, true)) => match res {
                Ok(Ok(pair)) => pair,
                Ok(Err(e)) => return Err(BrowserError::CdpUnavailable { detail: e.to_string() }),
                Err(_) => return Err(BrowserError::Timeout { timeout_ms: timeout.as_millis() as u64 }),
            }
        };

        let (sink, stream) = ws.split();
        Ok(Self {
            sink,
            stream,
            next_id: 1,
            page_events_enabled: false,
            saw_page_loaded: false,
            network_events_enabled: false,
            inflight_requests: HashSet::new(),
            dom_binding_state: 0,
            dom_rev: 0,
        })
    }

    fn record_cdp_event(&mut self, method: &str, params: Option<&serde_json::Value>) {
        match method {
            "Page.loadEventFired" | "Page.domContentEventFired" => {
                self.saw_page_loaded = true;
            }
            "Runtime.bindingCalled" => {
                let is_dom_push = params.and_then(|p| p.get("name")).and_then(Value::as_str)
                    == Some("__seadiveDomPush");
                if is_dom_push {
                    let parsed = params
                        .and_then(|p| p.get("payload"))
                        .and_then(Value::as_str)
                        .and_then(|s| s.parse::<u64>().ok())
                        .unwrap_or(0);
                    self.dom_rev = parsed.max(self.dom_rev.saturating_add(1));
                }
            }
            "Network.requestWillBeSent" => {
                let is_stream = params
                    .and_then(|p| p.get("type"))
                    .and_then(Value::as_str)
                    .is_some_and(|t| matches!(t, "WebSocket" | "EventSource" | "Ping"));
                if !is_stream
                    && let Some(req_id) = params
                        .and_then(|p| p.get("requestId"))
                        .and_then(Value::as_str)
                {
                    self.inflight_requests.insert(req_id.to_string());
                }
            }
            "Network.loadingFinished" | "Network.loadingFailed" => {
                if let Some(req_id) = params
                    .and_then(|p| p.get("requestId"))
                    .and_then(Value::as_str)
                {
                    self.inflight_requests.remove(req_id);
                }
            }
            _ => {}
        }
    }

    /// Sends a batch of CDP commands in a single WebSocket flush and collects their results.
    async fn send_command_batch(
        &mut self,
        commands: &[(&str, serde_json::Value)],
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<Vec<serde_json::Value>, BrowserError> {
        if cancel.is_cancelled() {
            return Err(BrowserError::Cancelled);
        }
        if commands.is_empty() {
            return Ok(Vec::new());
        }

        let mut expected_ids = Vec::with_capacity(commands.len());
        let mut results: Vec<Option<serde_json::Value>> = vec![None; commands.len()];

        for (method, params) in commands {
            let id = self.next_id;
            self.next_id = self.next_id.saturating_add(1);
            expected_ids.push(id);
            let payload = serde_json::json!({
                "id": id,
                "method": method,
                "params": params,
            })
            .to_string();
            tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(BrowserError::Cancelled),
                res = tokio::time::timeout(timeout, self.sink.feed(Message::Text(payload.into()))) => match res {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => return Err(BrowserError::CdpUnavailable { detail: e.to_string() }),
                    Err(_) => return Err(BrowserError::Timeout { timeout_ms: timeout.as_millis() as u64 }),
                }
            }
        }

        tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(BrowserError::Cancelled),
            res = tokio::time::timeout(timeout, self.sink.flush()) => match res {
                Ok(Ok(())) => {}
                Ok(Err(e)) => return Err(BrowserError::CdpUnavailable { detail: e.to_string() }),
                Err(_) => return Err(BrowserError::Timeout { timeout_ms: timeout.as_millis() as u64 }),
            }
        }

        let mut remaining_count = expected_ids.len();
        let deadline = tokio::time::Instant::now() + timeout;
        while remaining_count > 0 {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(BrowserError::Timeout {
                    timeout_ms: timeout.as_millis() as u64,
                });
            }

            let next_msg = tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(BrowserError::Cancelled),
                res = tokio::time::timeout(remaining, self.stream.next()) => match res {
                    Ok(Some(Ok(msg))) => msg,
                    Ok(Some(Err(e))) => return Err(BrowserError::CdpUnavailable { detail: e.to_string() }),
                    Ok(None) => return Err(BrowserError::CdpUnavailable { detail: "CDP socket closed".to_string() }),
                    Err(_) => return Err(BrowserError::Timeout { timeout_ms: timeout.as_millis() as u64 }),
                }
            };

            let Message::Text(text) = next_msg else {
                continue;
            };
            #[derive(Deserialize)]
            struct CdpWireFrame {
                #[serde(default)]
                id: Option<u64>,
                #[serde(default)]
                method: Option<String>,
                #[serde(default)]
                params: Option<serde_json::Value>,
                #[serde(default)]
                result: Option<serde_json::Value>,
                #[serde(default)]
                error: Option<serde_json::Value>,
            }
            let parsed: CdpWireFrame =
                serde_json::from_str(&text).map_err(|e| BrowserError::ProtocolError {
                    detail: format!("invalid CDP JSON frame: {e}"),
                })?;

            let Some(msg_id) = parsed.id else {
                if let Some(method) = parsed.method.as_deref() {
                    self.record_cdp_event(method, parsed.params.as_ref());
                }
                continue;
            };
            let Some(pos) = expected_ids.iter().position(|&id| id == msg_id) else {
                continue;
            };
            if let Some(err) = parsed.error {
                return Err(BrowserError::ProtocolError {
                    detail: err.to_string(),
                });
            }
            if results[pos].is_none() {
                results[pos] = Some(parsed.result.unwrap_or(serde_json::Value::Null));
                remaining_count -= 1;
            }
        }

        Ok(results.into_iter().flatten().collect())
    }

    /// Sends a raw CDP JSON-RPC method call and awaits its matching response ID.
    pub async fn send_command(
        &mut self,
        method: &str,
        params: serde_json::Value,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<serde_json::Value, BrowserError> {
        let mut batch = self
            .send_command_batch(&[(method, params)], timeout, cancel)
            .await?;
        batch.pop().ok_or_else(|| BrowserError::ProtocolError {
            detail: "missing CDP command response".to_string(),
        })
    }

    /// Navigates to `url` and waits until `document.readyState === "complete"`.
    pub async fn navigate(
        &mut self,
        url: &str,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<(), BrowserError> {
        validate_navigation_url(url)?;
        self.saw_page_loaded = false;
        self.inflight_requests.clear();
        let nav = self
            .send_command(
                "Page.navigate",
                serde_json::json!({ "url": url }),
                timeout,
                cancel,
            )
            .await?;
        if let Some(error_text) = nav
            .get("errorText")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Err(BrowserError::CdpUnavailable {
                detail: format!("navigation to `{url}` failed: {error_text}"),
            });
        }

        let deadline = tokio::time::Instant::now() + timeout;
        let nav_frame_id = nav
            .get("frameId")
            .and_then(Value::as_str)
            .map(str::to_string);
        let has_loader_id = nav.get("loaderId").and_then(Value::as_str).is_some();
        if has_loader_id && !self.page_events_enabled {
            let enable_timeout = deadline.saturating_duration_since(tokio::time::Instant::now());
            if !enable_timeout.is_zero()
                && self
                    .send_command("Page.enable", serde_json::json!({}), enable_timeout, cancel)
                    .await
                    .is_ok()
            {
                self.page_events_enabled = true;
            }
        }
        let initial_marker = if has_loader_id {
            self.send_command(
                "Runtime.evaluate",
                serde_json::json!({
                    "expression": "(location.href + '|' + String(performance.timeOrigin || 0))",
                    "returnByValue": true
                }),
                deadline.saturating_duration_since(tokio::time::Instant::now()),
                cancel,
            )
            .await
            .ok()
            .and_then(|v| {
                v.pointer("/result/value")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
        } else {
            None
        };
        let mut saw_change = !has_loader_id;
        let mut poll_delay_ms = 20u64;
        loop {
            if has_loader_id && self.saw_page_loaded {
                return Ok(());
            }
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(BrowserError::Timeout {
                    timeout_ms: timeout.as_millis() as u64,
                });
            }
            if has_loader_id && self.page_events_enabled {
                // Drain unrelated CDP events until the slice expires so frame/lifecycle bursts
                // do not trigger a `Runtime.evaluate` storm on the busy renderer main thread.
                let slice_deadline =
                    (tokio::time::Instant::now() + Duration::from_millis(250)).min(deadline);
                let event_hit = loop {
                    let wait_slice =
                        slice_deadline.saturating_duration_since(tokio::time::Instant::now());
                    if wait_slice.is_zero() {
                        break false;
                    }
                    let msg_res = tokio::select! {
                        biased;
                        () = cancel.cancelled() => return Err(BrowserError::Cancelled),
                        res = tokio::time::timeout(wait_slice, self.stream.next()) => res,
                    };
                    match msg_res {
                        Ok(Some(Ok(Message::Text(text)))) => {
                            #[derive(Deserialize)]
                            struct CdpNavEvent<'a> {
                                #[serde(default)]
                                method: Option<&'a str>,
                                #[serde(default)]
                                params: Option<Value>,
                            }
                            if let Ok(ev) = serde_json::from_str::<CdpNavEvent<'_>>(&text)
                                && let Some(method) = ev.method
                            {
                                let frame_id = ev
                                    .params
                                    .as_ref()
                                    .and_then(|p| p.get("frameId"))
                                    .and_then(Value::as_str);
                                let matched = match method {
                                    "Page.loadEventFired" | "Page.domContentEventFired" => {
                                        frame_id.is_none()
                                            || nav_frame_id.as_deref().is_none()
                                            || frame_id == nav_frame_id.as_deref()
                                    }
                                    "Page.frameStoppedLoading" => nav_frame_id
                                        .as_deref()
                                        .is_some_and(|fid| frame_id == Some(fid)),
                                    _ => {
                                        self.record_cdp_event(method, ev.params.as_ref());
                                        false
                                    }
                                };
                                if matched {
                                    self.saw_page_loaded = true;
                                    break true;
                                }
                            }
                        }
                        Ok(Some(Ok(_))) => continue,
                        Err(_) => break false,
                        Ok(Some(Err(e))) => {
                            return Err(BrowserError::CdpUnavailable {
                                detail: e.to_string(),
                            });
                        }
                        Ok(None) => {
                            return Err(BrowserError::CdpUnavailable {
                                detail: "CDP socket closed".to_string(),
                            });
                        }
                    }
                };
                if event_hit {
                    return Ok(());
                }
            }
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(BrowserError::Timeout {
                    timeout_ms: timeout.as_millis() as u64,
                });
            }
            let expr = if has_loader_id {
                "document.readyState + '\\n' + location.href + '|' + String(performance.timeOrigin || 0)"
            } else {
                "document.readyState"
            };
            match self
                .send_command(
                    "Runtime.evaluate",
                    serde_json::json!({ "expression": expr, "returnByValue": true }),
                    remaining,
                    cancel,
                )
                .await
            {
                Ok(eval) => {
                    let raw = eval
                        .pointer("/result/value")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let (state, marker) = raw.split_once('\n').unwrap_or((raw, ""));
                    if !saw_change {
                        let marker_url = marker.split_once('|').map_or(marker, |(u, _)| u);
                        let norm_marker = marker_url.trim_end_matches('/');
                        let norm_target = url.trim_end_matches('/');
                        let initial_url = initial_marker.as_deref().map(|m| {
                            m.split_once('|')
                                .map_or(m, |(u, _)| u)
                                .trim_end_matches('/')
                        });
                        if initial_marker.as_deref() != Some(marker)
                            || (norm_marker == norm_target && initial_url != Some(norm_target))
                        {
                            saw_change = true;
                        }
                    }
                    if (state == "complete" || state == "interactive") && saw_change {
                        return Ok(());
                    }
                }
                Err(BrowserError::Cancelled) => return Err(BrowserError::Cancelled),
                Err(err @ BrowserError::Timeout { .. }) => return Err(err),
                // During navigation the previous execution context is destroyed; retry until deadline.
                Err(BrowserError::ProtocolError { .. }) => {
                    saw_change = true;
                }
                Err(other) => return Err(other),
            }
            let sleep_for = Duration::from_millis(poll_delay_ms).min(remaining);
            poll_delay_ms = (poll_delay_ms * 2).min(60);
            if !(has_loader_id && self.page_events_enabled) {
                tokio::select! {
                    () = cancel.cancelled() => return Err(BrowserError::Cancelled),
                    () = tokio::time::sleep(sleep_for) => {}
                }
            }
        }
    }

    /// Extracts trimmed text from the first DOM element matching `selector` (or `ax:<id>`).
    pub async fn extract_text(
        &mut self,
        selector: &str,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<String, BrowserError> {
        if let Some(backend_id) = parse_ax_backend_node_id(selector) {
            let resolved = self
                .send_command(
                    "DOM.resolveNode",
                    serde_json::json!({ "backendNodeId": backend_id }),
                    timeout,
                    cancel,
                )
                .await?;
            let object_id = resolved
                .pointer("/object/objectId")
                .and_then(Value::as_str)
                .ok_or_else(|| BrowserError::TargetNotFound {
                    detail: format!("AX node `{selector}` could not be resolved"),
                })?;
            let res = self
                .send_command(
                    "Runtime.callFunctionOn",
                    serde_json::json!({
                        "objectId": object_id,
                        "functionDeclaration": "function() { return (this.innerText ?? this.textContent ?? this.value ?? '').trim(); }",
                        "returnByValue": true,
                    }),
                    timeout,
                    cancel,
                )
                .await?;
            check_eval_exception(&res, "extract_text")?;
            return res
                .pointer("/result/value")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_string())
                .ok_or_else(|| BrowserError::TargetNotFound {
                    detail: format!("AX node `{selector}` has no text"),
                });
        }
        validate_css_selector(selector)?;
        let quoted =
            serde_json::to_string(selector).map_err(|e| BrowserError::InvalidArgument {
                reason: e.to_string(),
            })?;
        let expr = format!(
            "(() => {{ {QUERY_DEEP_NODE_JS} const el = queryDeepNode({quoted}); return el ? (el.innerText ?? el.textContent ?? '') : null; }})()"
        );
        let res = self
            .send_command(
                "Runtime.evaluate",
                serde_json::json!({ "expression": expr, "returnByValue": true }),
                timeout,
                cancel,
            )
            .await?;
        check_eval_exception(&res, "extract_text")?;

        res.pointer("/result/value")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .ok_or_else(|| BrowserError::TargetNotFound {
                detail: format!("DOM element `{selector}` not found"),
            })
    }

    /// Clicks the center of the first DOM element matching `selector` via CDP Input events,
    /// or selects `<option>` directly on its parent `<select>` when targeting a native option.
    pub async fn click_selector(
        &mut self,
        selector: &str,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<(), BrowserError> {
        let Some((x, y)) = self
            .locate_or_select_element(selector, timeout, cancel)
            .await?
        else {
            return Ok(());
        };
        let batch = [
            (
                "Input.dispatchMouseEvent",
                serde_json::json!({
                    "type": "mouseMoved",
                    "x": x,
                    "y": y,
                    "button": "none",
                    "clickCount": 0,
                }),
            ),
            (
                "Input.dispatchMouseEvent",
                serde_json::json!({
                    "type": "mousePressed",
                    "x": x,
                    "y": y,
                    "button": "left",
                    "clickCount": 1,
                }),
            ),
            (
                "Input.dispatchMouseEvent",
                serde_json::json!({
                    "type": "mouseReleased",
                    "x": x,
                    "y": y,
                    "button": "left",
                    "clickCount": 1,
                }),
            ),
        ];
        self.send_command_batch(&batch, timeout, cancel).await?;
        Ok(())
    }

    /// Focuses `selector` and inserts `text` via CDP `Input.insertText` (or picks a matching
    /// `<option>` and dispatches `input`/`change` when targeting a `<select>` element).
    pub async fn type_selector(
        &mut self,
        selector: &str,
        text: &str,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<(), BrowserError> {
        if let Some(backend_id) = parse_ax_backend_node_id(selector) {
            if self
                .try_select_ax_option(backend_id, text, timeout, cancel)
                .await?
            {
                return Ok(());
            }
            let _ = self
                .send_command(
                    "DOM.scrollIntoViewIfNeeded",
                    serde_json::json!({ "backendNodeId": backend_id }),
                    timeout,
                    cancel,
                )
                .await;
            self.send_command(
                "DOM.focus",
                serde_json::json!({ "backendNodeId": backend_id }),
                timeout,
                cancel,
            )
            .await?;
            if text.is_empty() {
                let batch = [
                    (
                        "Input.dispatchKeyEvent",
                        serde_json::json!({ "type": "keyDown", "key": "Backspace", "windowsVirtualKeyCode": 8 }),
                    ),
                    (
                        "Input.dispatchKeyEvent",
                        serde_json::json!({ "type": "keyUp", "key": "Backspace", "windowsVirtualKeyCode": 8 }),
                    ),
                ];
                self.send_command_batch(&batch, timeout, cancel).await?;
            } else {
                self.send_command(
                    "Input.insertText",
                    serde_json::json!({ "text": text }),
                    timeout,
                    cancel,
                )
                .await?;
            }
            return Ok(());
        }
        validate_css_selector(selector)?;
        let quoted =
            serde_json::to_string(selector).map_err(|e| BrowserError::InvalidArgument {
                reason: e.to_string(),
            })?;
        let text_quoted =
            serde_json::to_string(text).map_err(|e| BrowserError::InvalidArgument {
                reason: e.to_string(),
            })?;
        let expr = format!(
            "(() => {{ {QUERY_DEEP_NODE_JS} const el = queryDeepNode({quoted}); if (!el) return false; \
             if (el.tagName === 'SELECT') {{ \
               const want = String({text_quoted}).trim().toLowerCase(); \
               const opts = Array.from(el.options || []); \
               const match = opts.find(o => o.value.toLowerCase() === want) || opts.find(o => (o.textContent || '').trim().toLowerCase() === want) || opts.find(o => (o.textContent || '').trim().toLowerCase().includes(want) || o.value.toLowerCase().includes(want)); \
               if (!match) return false; \
               el.value = match.value; \
               el.dispatchEvent(new Event('input', {{ bubbles: true, composed: true }})); \
               el.dispatchEvent(new Event('change', {{ bubbles: true, composed: true }})); \
               return 'selected'; \
             }} \
             el.focus(); \
             if (typeof el.select === 'function') {{ try {{ el.select(); }} catch (e) {{}} }} \
             else if (el.isContentEditable) {{ const r = document.createRange(); r.selectNodeContents(el); \
             const s = window.getSelection(); if (s) {{ s.removeAllRanges(); s.addRange(r); }} }} \
             return true; }})()"
        );
        let res = self
            .send_command(
                "Runtime.evaluate",
                serde_json::json!({ "expression": expr, "returnByValue": true }),
                timeout,
                cancel,
            )
            .await?;
        check_eval_exception(&res, "type_selector")?;
        match res.pointer("/result/value") {
            Some(Value::String(s)) if s == "selected" => return Ok(()),
            Some(Value::Bool(true)) => {}
            _ => {
                return Err(BrowserError::TargetNotFound {
                    detail: format!("DOM input `{selector}` not found"),
                });
            }
        }

        if text.is_empty() {
            let batch = [
                (
                    "Input.dispatchKeyEvent",
                    serde_json::json!({ "type": "keyDown", "key": "Backspace", "windowsVirtualKeyCode": 8 }),
                ),
                (
                    "Input.dispatchKeyEvent",
                    serde_json::json!({ "type": "keyUp", "key": "Backspace", "windowsVirtualKeyCode": 8 }),
                ),
            ];
            self.send_command_batch(&batch, timeout, cancel).await?;
        } else {
            self.send_command(
                "Input.insertText",
                serde_json::json!({ "text": text }),
                timeout,
                cancel,
            )
            .await?;
        }
        Ok(())
    }

    async fn try_select_ax_option(
        &mut self,
        backend_id: i64,
        text: &str,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<bool, BrowserError> {
        let Ok(resolved) = self
            .send_command(
                "DOM.resolveNode",
                serde_json::json!({ "backendNodeId": backend_id }),
                timeout,
                cancel,
            )
            .await
        else {
            return Ok(false);
        };
        let Some(object_id) = resolved.pointer("/object/objectId").and_then(Value::as_str) else {
            return Ok(false);
        };
        let res = self
            .send_command(
                "Runtime.callFunctionOn",
                serde_json::json!({
                    "objectId": object_id,
                    "arguments": [{ "value": text }],
                    "functionDeclaration": "function(val) { if (this.tagName !== 'SELECT') return false; const want = String(val).trim().toLowerCase(); const opts = Array.from(this.options || []); const m = opts.find(o => o.value.toLowerCase() === want) || opts.find(o => (o.textContent || '').trim().toLowerCase() === want) || opts.find(o => (o.textContent || '').trim().toLowerCase().includes(want) || o.value.toLowerCase().includes(want)); if (!m) return 'missing'; this.value = m.value; this.dispatchEvent(new Event('input', { bubbles: true, composed: true })); this.dispatchEvent(new Event('change', { bubbles: true, composed: true })); return true; }",
                    "returnByValue": true,
                }),
                timeout,
                cancel,
            )
            .await?;
        check_eval_exception(&res, "try_select_ax_option")?;
        match res.pointer("/result/value") {
            Some(Value::Bool(true)) => Ok(true),
            Some(Value::String(s)) if s == "missing" => Err(BrowserError::TargetNotFound {
                detail: format!("option `{text}` not found in <select> ax:{backend_id}"),
            }),
            _ => Ok(false),
        }
    }

    async fn try_click_ax_option(
        &mut self,
        backend_id: i64,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<bool, BrowserError> {
        let Ok(resolved) = self
            .send_command(
                "DOM.resolveNode",
                serde_json::json!({ "backendNodeId": backend_id }),
                timeout,
                cancel,
            )
            .await
        else {
            return Ok(false);
        };
        let Some(object_id) = resolved.pointer("/object/objectId").and_then(Value::as_str) else {
            return Ok(false);
        };
        let res = self
            .send_command(
                "Runtime.callFunctionOn",
                serde_json::json!({
                    "objectId": object_id,
                    "functionDeclaration": "function() { if (this.tagName !== 'OPTION' || !this.parentElement || this.parentElement.tagName !== 'SELECT') return false; const p = this.parentElement; p.value = this.value; p.dispatchEvent(new Event('input', { bubbles: true, composed: true })); p.dispatchEvent(new Event('change', { bubbles: true, composed: true })); return true; }",
                    "returnByValue": true,
                }),
                timeout,
                cancel,
            )
            .await?;
        Ok(res.pointer("/result/value").and_then(Value::as_bool) == Some(true))
    }

    async fn locate_or_select_element(
        &mut self,
        selector: &str,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<Option<(f64, f64)>, BrowserError> {
        if let Some(backend_id) = parse_ax_backend_node_id(selector) {
            let _ = self
                .send_command(
                    "DOM.scrollIntoViewIfNeeded",
                    serde_json::json!({ "backendNodeId": backend_id }),
                    timeout,
                    cancel,
                )
                .await;
            let model = match self
                .send_command(
                    "DOM.getBoxModel",
                    serde_json::json!({ "backendNodeId": backend_id }),
                    timeout,
                    cancel,
                )
                .await
            {
                Ok(m) => m,
                Err(err) => {
                    if self
                        .try_click_ax_option(backend_id, timeout, cancel)
                        .await?
                    {
                        return Ok(None);
                    }
                    return Err(err);
                }
            };
            let quad = model
                .pointer("/model/content")
                .and_then(Value::as_array)
                .filter(|q| q.len() >= 8)
                .ok_or_else(|| BrowserError::TargetNotFound {
                    detail: format!("AX node `{selector}` has no box model"),
                })?;
            let xs = [
                quad[0].as_f64().unwrap_or(0.0),
                quad[2].as_f64().unwrap_or(0.0),
                quad[4].as_f64().unwrap_or(0.0),
                quad[6].as_f64().unwrap_or(0.0),
            ];
            let ys = [
                quad[1].as_f64().unwrap_or(0.0),
                quad[3].as_f64().unwrap_or(0.0),
                quad[5].as_f64().unwrap_or(0.0),
                quad[7].as_f64().unwrap_or(0.0),
            ];
            let min_x = xs.iter().copied().fold(f64::INFINITY, f64::min);
            let max_x = xs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let min_y = ys.iter().copied().fold(f64::INFINITY, f64::min);
            let max_y = ys.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            if max_x <= min_x || max_y <= min_y {
                return Err(BrowserError::TargetNotFound {
                    detail: format!("AX node `{selector}` has empty geometry"),
                });
            }
            return Ok(Some(((min_x + max_x) / 2.0, (min_y + max_y) / 2.0)));
        }
        validate_css_selector(selector)?;
        let quoted =
            serde_json::to_string(selector).map_err(|e| BrowserError::InvalidArgument {
                reason: e.to_string(),
            })?;
        let expr = format!(
            "(() => {{ {QUERY_DEEP_JS} const hit = queryDeep({quoted}); if (!hit) return null; const el = hit.el; \
             if (el.tagName === 'OPTION' && el.parentElement && el.parentElement.tagName === 'SELECT') {{ \
               const p = el.parentElement; p.value = el.value; \
               p.dispatchEvent(new Event('input', {{ bubbles: true, composed: true }})); \
               p.dispatchEvent(new Event('change', {{ bubbles: true, composed: true }})); \
               return {{ selected: true }}; \
             }} \
             let r = el.getBoundingClientRect(); if (r.top + hit.oy < 0 || r.left + hit.ox < 0 || r.bottom + hit.oy > window.innerHeight || r.right + hit.ox > window.innerWidth) {{ el.scrollIntoView({{ block: 'center', inline: 'center', behavior: 'instant' }}); r = el.getBoundingClientRect(); }} \
             if (r.width <= 0 || r.height <= 0) return null; return {{ x: hit.ox + r.left + r.width / 2, y: hit.oy + r.top + r.height / 2 }}; }})()"
        );
        let res = self
            .send_command(
                "Runtime.evaluate",
                serde_json::json!({ "expression": expr, "returnByValue": true }),
                timeout,
                cancel,
            )
            .await?;
        check_eval_exception(&res, "locate_element_center")?;

        if res
            .pointer("/result/value/selected")
            .and_then(Value::as_bool)
            == Some(true)
        {
            return Ok(None);
        }
        let x = res.pointer("/result/value/x").and_then(|v| v.as_f64());
        let y = res.pointer("/result/value/y").and_then(|v| v.as_f64());
        match (x, y) {
            (Some(px), Some(py)) => Ok(Some((px, py))),
            _ => Err(BrowserError::TargetNotFound {
                detail: format!("DOM element `{selector}` not found or has no geometry"),
            }),
        }
    }

    /// Resolves a CSS `selector` bounding box into approximate desktop screen pixel coordinates.
    pub async fn locate_element_screen_rect(
        &mut self,
        selector: &str,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<seadive_core::Rect, BrowserError> {
        validate_css_selector(selector)?;
        let quoted =
            serde_json::to_string(selector).map_err(|e| BrowserError::InvalidArgument {
                reason: format!("invalid CSS selector `{selector}`: {e}"),
            })?;
        let expression = format!(
            "(() => {{\
                {QUERY_DEEP_JS}\
                const hit = queryDeep({quoted});\
                if (!hit) return null;\
                const el = hit.el;\
                let r = el.getBoundingClientRect();\
                if (r.top + hit.oy < 0 || r.left + hit.ox < 0 || r.bottom + hit.oy > window.innerHeight || r.right + hit.ox > window.innerWidth) {{\
                    el.scrollIntoView({{ block: 'center', inline: 'center', behavior: 'instant' }});\
                    r = el.getBoundingClientRect();\
                }}\
                if (!r || r.width <= 0 || r.height <= 0) return null;\
                const dpr = window.devicePixelRatio || 1;\
                const border = Math.max(0, (window.outerWidth - window.innerWidth) / 2);\
                const topChrome = Math.max(0, window.outerHeight - window.innerHeight - border);\
                return {{\
                    left: Math.round((window.screenX + border + hit.ox + r.left) * dpr),\
                    top: Math.round((window.screenY + topChrome + hit.oy + r.top) * dpr),\
                    right: Math.round((window.screenX + border + hit.ox + r.right) * dpr),\
                    bottom: Math.round((window.screenY + topChrome + hit.oy + r.bottom) * dpr)\
                }};\
            }})()"
        );
        let res = self
            .send_command(
                "Runtime.evaluate",
                serde_json::json!({
                    "expression": expression,
                    "returnByValue": true
                }),
                timeout,
                cancel,
            )
            .await?;
        check_eval_exception(&res, "locate_element_screen_rect")?;
        let parse_coord = |key: &str| -> Option<i32> {
            let val = res.pointer(key)?.as_f64()?;
            if !val.is_finite() {
                return None;
            }
            let clamped = val.round().clamp(f64::from(i32::MIN), f64::from(i32::MAX));
            #[allow(clippy::cast_possible_truncation)]
            Some(clamped as i32)
        };
        match (
            parse_coord("/result/value/left"),
            parse_coord("/result/value/top"),
            parse_coord("/result/value/right"),
            parse_coord("/result/value/bottom"),
        ) {
            (Some(left), Some(top), Some(right), Some(bottom)) => Ok(seadive_core::Rect {
                left,
                top,
                right: right.max(left.saturating_add(1)),
                bottom: bottom.max(top.saturating_add(1)),
            }),
            _ => Err(BrowserError::TargetNotFound {
                detail: format!("DOM element `{selector}` not found or has no geometry"),
            }),
        }
    }

    /// Inspects visible interactive DOM controls on the current page.
    pub async fn inspect_dom(
        &mut self,
        max_elements: usize,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<Vec<DomElementInfo>, BrowserError> {
        let (elements, _) = self
            .inspect_dom_with_state(max_elements, timeout, cancel)
            .await?;
        Ok(elements)
    }

    /// Inspects visible interactive DOM controls alongside compact page/media status in one CDP call.
    pub async fn inspect_dom_with_state(
        &mut self,
        max_elements: usize,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<(Vec<DomElementInfo>, Option<String>), BrowserError> {
        let cap = max_elements.clamp(1, 128);
        let expr = format!(
            r#"(() => {{
  const cap = {cap};
  const esc = (s) => CSS.escape(s);
  const roots = [];
  const collectRoots = (root, ox, oy) => {{
    roots.push({{ root, ox, oy }});
    for (const n of root.querySelectorAll('*')) {{
      if (n.shadowRoot) collectRoots(n.shadowRoot, ox, oy);
      if (n.tagName === 'IFRAME' || n.tagName === 'FRAME') {{
        try {{
          if (n.contentDocument) {{
            const fr = n.getBoundingClientRect();
            collectRoots(n.contentDocument, ox + fr.left, oy + fr.top);
          }}
        }} catch {{}}
      }}
    }}
  }};
  collectRoots(document, 0, 0);
  const countMaps = new WeakMap();
  const getAttrCounts = (root, attr) => {{
    let perRoot = countMaps.get(root);
    if (!perRoot) {{ perRoot = Object.create(null); countMaps.set(root, perRoot); }}
    let m = perRoot[attr];
    if (!m) {{
      m = new Map();
      for (const n of root.querySelectorAll('[' + attr + ']')) {{
        const v = n.getAttribute(attr);
        if (v) m.set(v, (m.get(v) || 0) + 1);
      }}
      perRoot[attr] = m;
    }}
    return m;
  }};
  const attrSel = (root, attr, val) => {{
    if (!val) return null;
    if (getAttrCounts(root, attr).get(val) !== 1) return null;
    return '[' + attr + '=' + JSON.stringify(val) + ']';
  }};
  const buildSelector = (el, root) => {{
    if (el.id) {{
      const s = '#' + esc(el.id);
      if (getAttrCounts(root, 'id').get(el.id) === 1 && (root.getElementById ? root.getElementById(el.id) : root.querySelector(s)) === el) return s;
    }}
    for (const attr of ['data-identifier', 'name', 'aria-label', 'placeholder', 'data-tooltip', 'gh']) {{
      const s = attrSel(root, attr, el.getAttribute(attr));
      if (s) return s;
    }}
    const role = el.getAttribute('role');
    const aria = el.getAttribute('aria-label');
    if (role && aria) {{
      const s = el.tagName.toLowerCase() + '[role=' + JSON.stringify(role) + '][aria-label=' + JSON.stringify(aria) + ']';
      try {{ if (root.querySelector(s) === el) return s; }} catch {{}}
    }}
    const parts = [];
    let cur = el;
    while (cur && cur.nodeType === 1 && parts.length < 5) {{
      let part = cur.tagName.toLowerCase();
      if (cur.id) {{
        parts.unshift('#' + esc(cur.id));
        break;
      }}
      const sibs = cur.parentElement ? Array.from(cur.parentElement.children).filter(c => c.tagName === cur.tagName) : [];
      if (sibs.length > 1) {{
        part += ':nth-of-type(' + (sibs.indexOf(cur) + 1) + ')';
      }}
      parts.unshift(part);
      cur = cur.parentElement;
    }}
    const full = parts.join(' > ');
    try {{ return root.querySelector(full) === el ? full : null; }} catch {{ return null; }}
  }};
  const isElemVisible = (el) => {{
    if (typeof el.checkVisibility === 'function') {{
      return el.checkVisibility({{ visibilityProperty: true }});
    }}
    const style = window.getComputedStyle(el);
    return style.display !== 'none' && style.visibility !== 'hidden';
  }};
  const toItem = (el, root) => {{
    const selector = buildSelector(el, root);
    if (!selector) return null;
    const label = (el.getAttribute('aria-label') || el.getAttribute('placeholder') || el.getAttribute('data-tooltip') || el.getAttribute('name') || el.getAttribute('data-identifier') || '').trim().slice(0, 80);
    const isPassword = el.tagName === 'INPUT' && ((el.type || '').toLowerCase() === 'password' || /password|cc-/.test((el.getAttribute('autocomplete') || '').toLowerCase()));
    const rawText = isPassword ? '' : (el.tagName === 'SELECT' ? (el.value + ' [' + Array.from(el.options || []).map(o => o.value || o.text).slice(0, 8).join('|') + ']') : (el.value || el.innerText || el.textContent || '')).replace(/\s+/g, ' ').trim().slice(0, 80);
    return {{
      selector,
      tag: el.tagName.toLowerCase(),
      role: (el.getAttribute('role') || '').slice(0, 32),
      label,
      text: rawText,
      input_type: (el.getAttribute('type') || '').slice(0, 24),
      visible: true
    }};
  }};
  const query = 'a,button,input,textarea,select,[role="button"],[role="textbox"],[role="combobox"],[role="link"],[role="menuitem"],[role="menuitemradio"],[role="tab"],[role="switch"],[role="option"],[contenteditable="true"],[data-identifier],[data-tooltip],[aria-label],[title],[class*="button"],[class*="btn"]';
  const stdQuery = 'a,button,input,textarea,select,[role="button"],[role="textbox"],[role="combobox"],[role="link"],[role="menuitem"],[role="menuitemradio"],[role="tab"],[role="switch"],[role="option"],[contenteditable="true"],[data-identifier],[data-tooltip]';
  const inView = [];
  const offView = [];
  const vw = window.innerWidth || 0;
  const vh = window.innerHeight || 0;
  for (const {{ root, ox, oy }} of roots) {{
    if (inView.length >= cap) break;
    for (const el of root.querySelectorAll(query)) {{
      if (inView.length >= cap) break;
      const r = el.getBoundingClientRect();
      if (r.width <= 1 || r.height <= 1) continue;
      const visibleInViewport = r.bottom + oy > 0 && r.right + ox > 0 && r.top + oy < vh && r.left + ox < vw;
      if (!visibleInViewport && offView.length >= cap) continue;
      const isStandard = el.matches(stdQuery);
      if (!isStandard && (r.width > 420 || r.height > 140 || el.children.length > 4)) continue;
      if (!isElemVisible(el)) continue;
      if (visibleInViewport) {{
        const item = toItem(el, root);
        if (item) inView.push(item);
      }} else {{
        offView.push({{ el, root }});
      }}
    }}
  }}
  const out = inView.length >= cap ? inView.slice(0, cap) : inView.slice();
  if (out.length < cap) {{
    for (const {{ el, root }} of offView) {{
      if (out.length >= cap) break;
      const item = toItem(el, root);
      if (item) out.push(item);
    }}
  }}
  const stateParts = ['ready=' + (document.readyState || 'unknown')];
  const mediaEls = Array.from(document.querySelectorAll('video,audio')).slice(0, 2);
  for (const m of mediaEls) {{
    const kind = m.tagName.toLowerCase();
    const st = m.ended ? 'ended' : (m.paused ? 'paused' : 'playing');
    const curT = Number.isFinite(m.currentTime) ? m.currentTime.toFixed(1) : '0';
    const durT = Number.isFinite(m.duration) && m.duration > 0 ? '/' + m.duration.toFixed(1) + 's' : '';
    stateParts.push(kind + ':' + st + '@' + curT + 's' + durT);
  }}
  const dpr = window.devicePixelRatio || 1;
  const border = Math.max(0, (window.outerWidth - window.innerWidth) / 2);
  const topChrome = Math.max(0, window.outerHeight - window.innerHeight - border);
  let bestCanvas = null;
  let bestArea = 0;
  for (const cv of document.querySelectorAll('canvas,svg')) {{
    const cr = cv.getBoundingClientRect();
    const minW = cv.tagName.toLowerCase() === 'svg' ? 240 : 100;
    const minH = cv.tagName.toLowerCase() === 'svg' ? 180 : 100;
    const area = cr.width * cr.height;
    if (cr.width >= minW && cr.height >= minH && area > bestArea) {{
      bestArea = area;
      bestCanvas = {{
        left: Math.round((window.screenX + border + cr.left) * dpr),
        top: Math.round((window.screenY + topChrome + cr.top) * dpr),
        right: Math.round((window.screenX + border + cr.right) * dpr),
        bottom: Math.round((window.screenY + topChrome + cr.bottom) * dpr)
      }};
    }}
  }}
  if (bestCanvas) {{
    stateParts.push('canvas=[' + bestCanvas.left + ',' + bestCanvas.top + '..' + bestCanvas.right + ',' + bestCanvas.bottom + ']');
  }}
  const h1 = document.querySelector('main h1, [role="main"] h1, h1');
  if (h1) {{
    const ht = (h1.innerText || h1.textContent || '').replace(/\s+/g, ' ').trim().slice(0, 100);
    if (ht) stateParts.push('h1=' + ht);
  }}
  const landmarks = [];
  for (const [sel, name] of [['header,[role="banner"]','header'],['nav,[role="navigation"]','nav'],['main,[role="main"]','main'],['aside,[role="complementary"]','aside'],['[role="dialog"],dialog[open]','dialog']]) {{
    const node = document.querySelector(sel);
    if (node) {{
      const st = window.getComputedStyle(node);
      const r = node.getBoundingClientRect();
      if (st.display !== 'none' && st.visibility !== 'hidden' && r.width > 10 && r.height > 10) landmarks.push(name);
    }}
  }}
  if (landmarks.length) stateParts.push('sections=' + landmarks.join(','));
  return {{
    elements: out,
    page_state: stateParts.join(' | ').slice(0, 320)
  }};
}})()"#
        );

        let mut res = self
            .send_command(
                "Runtime.evaluate",
                serde_json::json!({ "expression": expr, "returnByValue": true }),
                timeout,
                cancel,
            )
            .await?;

        check_eval_exception(&res, "inspect_dom_with_state")?;
        let raw_val = res
            .pointer_mut("/result/value")
            .map(serde_json::Value::take)
            .unwrap_or(serde_json::Value::Array(Vec::new()));
        if raw_val.is_array() {
            let elements: Vec<DomElementInfo> =
                serde_json::from_value(raw_val).map_err(|e| BrowserError::ProtocolError {
                    detail: format!("invalid DOM inspection payload: {e}"),
                })?;
            return Ok((elements, None));
        }

        #[derive(Deserialize)]
        struct RawDomPayload {
            #[serde(default)]
            elements: Vec<DomElementInfo>,
            #[serde(default)]
            page_state: Option<String>,
        }
        let mut parsed: RawDomPayload =
            serde_json::from_value(raw_val).map_err(|e| BrowserError::ProtocolError {
                detail: format!("invalid DOM inspection payload: {e}"),
            })?;
        // Supplement JS selector extraction with CDP `Accessibility.getFullAXTree` so Shadow DOM
        // and cross-origin iframe interactive controls are discovered via native `backendDOMNodeId`.
        if parsed.elements.len() < cap
            && let Ok(ax_res) = self
                .send_command(
                    "Accessibility.getFullAXTree",
                    serde_json::json!({}),
                    timeout.min(Duration::from_millis(350)),
                    cancel,
                )
                .await
            && let Some(nodes) = ax_res.get("nodes").and_then(Value::as_array)
        {
            append_ax_tree_elements(&mut parsed.elements, nodes, cap);
        }
        let state = parsed
            .page_state
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        Ok((parsed.elements, state))
    }

    /// Installs an idempotent task-scoped `MutationObserver` (plus CDP `Runtime.addBinding` push
    /// channel when supported) and returns `(revision, signature)`.
    pub async fn read_dom_change_marker(
        &mut self,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<(u64, String), BrowserError> {
        if self.dom_binding_state == 0 {
            let bind_res = self
                .send_command(
                    "Runtime.addBinding",
                    serde_json::json!({ "name": "__seadiveDomPush" }),
                    timeout.min(Duration::from_millis(250)),
                    cancel,
                )
                .await;
            self.dom_binding_state = if bind_res.is_ok() { 1 } else { 2 };
        }
        const EXPR: &str = r#"(() => {
  if (typeof window.__seadiveDomRev !== 'number') window.__seadiveDomRev = 1;
  const bump = () => {
    window.__seadiveDomRev = (window.__seadiveDomRev || 0) + 1;
    if (typeof window.__seadiveDomPush === 'function') {
      try { window.__seadiveDomPush(String(window.__seadiveDomRev)); } catch {}
    }
  };
  if (!window.__seadiveDomObs && typeof MutationObserver === 'function') {
    window.__seadiveDomObs = new MutationObserver(bump);
  }
  if (!window.__seadiveDomObsRoots) {
    window.__seadiveDomObsRoots = new WeakSet();
  }
  const roots = [];
  const collectRoots = (root) => {
    roots.push(root);
    if (!window.__seadiveDomObsRoots.has(root)) {
      window.__seadiveDomObsRoots.add(root);
      const target = root.nodeType === 9 ? (root.documentElement || root) : root;
      if (window.__seadiveDomObs && target) {
        try {
          window.__seadiveDomObs.observe(target, {
            childList: true,
            subtree: true,
            characterData: true,
            attributes: true,
            attributeFilter: ['disabled', 'hidden', 'open', 'aria-expanded', 'aria-selected', 'aria-checked', 'aria-hidden', 'value', 'checked', 'selected', 'href', 'src', 'data-state']
          });
        } catch {}
      }
      if (typeof root.addEventListener === 'function') {
        try { root.addEventListener('input', bump, true); } catch {}
        try { root.addEventListener('change', bump, true); } catch {}
      }
    }
    for (const n of root.querySelectorAll('*')) {
      if (n.shadowRoot) collectRoots(n.shadowRoot);
      if (n.tagName === 'IFRAME' || n.tagName === 'FRAME') {
        try { if (n.contentDocument) collectRoots(n.contentDocument); } catch {}
      }
    }
  };
  collectRoots(document);
  let n = 0;
  let formSig = '';
  let textLen = 0;
  for (const r of roots) {
    n += r.querySelectorAll('a,button,input,textarea,select,[role="button"],[role="dialog"],dialog[open]').length;
    if (r.nodeType === 9 && r.body && r.body.innerText) textLen += r.body.innerText.length;
    if (formSig.length < 512) {
      for (const f of r.querySelectorAll('select,input,textarea')) {
        if (formSig.length >= 512) break;
        const t = (f.type || '').toLowerCase();
        if (t === 'password') continue;
        const v = (t === 'checkbox' || t === 'radio') ? (f.checked ? '1' : '0') : String(f.value || '').slice(0, 24);
        const si = f.tagName === 'SELECT' ? String(f.selectedIndex) : '';
        formSig += (f.id || f.name || f.tagName) + '=' + v + ':' + si + ';';
      }
    }
  }
  const active = document.activeElement;
  const activeDesc = active ? (active.tagName + ':' + (active.id || '') + ':' + String((active.value || '').length)) : '';
  const sig = (location.href || '') + '|' + (document.title || '') + '|' + n + '|' + textLen + '|' + activeDesc + '|' + formSig;
  return { rev: window.__seadiveDomRev, sig };
})()"#;
        let res = self
            .send_command(
                "Runtime.evaluate",
                serde_json::json!({ "expression": EXPR, "returnByValue": true }),
                timeout,
                cancel,
            )
            .await?;
        check_eval_exception(&res, "read_dom_change_marker")?;
        let rev = res
            .pointer("/result/value/rev")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        self.dom_rev = self.dom_rev.max(rev);
        let sig = res
            .pointer("/result/value/sig")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        Ok((self.dom_rev, sig))
    }

    /// Waits until the page's `MutationObserver` pushes a revision bump via `Runtime.addBinding`
    /// (0 ms push latency, zero polling traffic), falling back to adaptive polling if unsupported.
    pub async fn wait_for_dom_change(
        &mut self,
        since_rev: u64,
        since_sig: &str,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<(u64, String), BrowserError> {
        let deadline = tokio::time::Instant::now() + timeout;
        if self.dom_binding_state == 1 {
            if self.dom_rev != since_rev {
                return Ok((self.dom_rev, since_sig.to_string()));
            }
            // Wait for push `Runtime.bindingCalled` (0 ms latency, zero polling traffic) in a bounded
            // window so targets that silently ignore `addBinding` still fall back smoothly.
            let push_deadline =
                (tokio::time::Instant::now() + Duration::from_millis(120)).min(deadline);
            while tokio::time::Instant::now() < push_deadline {
                let remaining =
                    push_deadline.saturating_duration_since(tokio::time::Instant::now());
                let msg_res = tokio::select! {
                    biased;
                    () = cancel.cancelled() => return Err(BrowserError::Cancelled),
                    res = tokio::time::timeout(remaining, self.stream.next()) => res,
                };
                match msg_res {
                    Ok(Some(Ok(Message::Text(text)))) => {
                        if let Ok(ev) = serde_json::from_str::<Value>(&text)
                            && let Some(method) = ev.get("method").and_then(Value::as_str)
                        {
                            self.record_cdp_event(method, ev.get("params"));
                            if self.dom_rev != since_rev {
                                return Ok((self.dom_rev, since_sig.to_string()));
                            }
                        }
                    }
                    Ok(Some(Ok(_))) => continue,
                    Err(_) => break,
                    Ok(Some(Err(e))) => {
                        return Err(BrowserError::CdpUnavailable {
                            detail: e.to_string(),
                        });
                    }
                    Ok(None) => {
                        return Err(BrowserError::CdpUnavailable {
                            detail: "CDP socket closed".to_string(),
                        });
                    }
                }
            }
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(BrowserError::Timeout {
                    timeout_ms: timeout.as_millis() as u64,
                });
            }
        }
        let mut delay_ms = 15u64;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(BrowserError::Timeout {
                    timeout_ms: timeout.as_millis() as u64,
                });
            }
            match self.read_dom_change_marker(remaining, cancel).await {
                Ok((rev, sig)) if rev != since_rev || sig != since_sig => return Ok((rev, sig)),
                Ok(_) => {}
                Err(BrowserError::Cancelled) => return Err(BrowserError::Cancelled),
                Err(err @ BrowserError::Timeout { .. }) => return Err(err),
                Err(BrowserError::ProtocolError { .. }) => {}
                Err(other) => return Err(other),
            }
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(BrowserError::Timeout {
                    timeout_ms: timeout.as_millis() as u64,
                });
            }
            let sleep_for = Duration::from_millis(delay_ms).min(remaining);
            delay_ms = (delay_ms * 2).min(50);
            tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(BrowserError::Cancelled),
                () = tokio::time::sleep(sleep_for) => {}
            }
        }
    }

    /// Enables CDP `Network` tracking once for this session and waits until no non-streaming
    /// requests remain in flight for `quiet_window`.
    pub async fn wait_for_network_idle(
        &mut self,
        quiet_window: Duration,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<(), BrowserError> {
        let deadline = tokio::time::Instant::now() + timeout;
        if !self.network_events_enabled {
            self.send_command("Network.enable", serde_json::json!({}), timeout, cancel)
                .await?;
            self.network_events_enabled = true;
        }
        let mut quiet_since = tokio::time::Instant::now();
        loop {
            let now = tokio::time::Instant::now();
            if now >= deadline {
                return Err(BrowserError::Timeout {
                    timeout_ms: timeout.as_millis() as u64,
                });
            }
            let wait_for = if self.inflight_requests.is_empty() {
                let elapsed_quiet = now.saturating_duration_since(quiet_since);
                if elapsed_quiet >= quiet_window {
                    return Ok(());
                }
                (quiet_window - elapsed_quiet).min(deadline - now)
            } else {
                deadline - now
            };
            let msg_res = tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(BrowserError::Cancelled),
                res = tokio::time::timeout(wait_for, self.stream.next()) => res,
            };
            match msg_res {
                Ok(Some(Ok(Message::Text(text)))) => {
                    #[derive(Deserialize)]
                    struct CdpEventFrame {
                        #[serde(default)]
                        method: Option<String>,
                        #[serde(default)]
                        params: Option<serde_json::Value>,
                    }
                    if let Ok(ev) = serde_json::from_str::<CdpEventFrame>(&text)
                        && let Some(method) = ev.method.as_deref()
                    {
                        let was_empty = self.inflight_requests.is_empty();
                        self.record_cdp_event(method, ev.params.as_ref());
                        if !was_empty || !self.inflight_requests.is_empty() {
                            quiet_since = tokio::time::Instant::now();
                        }
                    }
                }
                Ok(Some(Ok(_))) => continue,
                Err(_) => {
                    if self.inflight_requests.is_empty() {
                        return Ok(());
                    }
                    return Err(BrowserError::Timeout {
                        timeout_ms: timeout.as_millis() as u64,
                    });
                }
                Ok(Some(Err(e))) => {
                    return Err(BrowserError::CdpUnavailable {
                        detail: e.to_string(),
                    });
                }
                Ok(None) => {
                    return Err(BrowserError::CdpUnavailable {
                        detail: "CDP socket closed".to_string(),
                    });
                }
            }
        }
    }

    /// Closes the CDP WebSocket session gracefully.
    pub async fn close(mut self) {
        let _ = self.sink.close().await;
    }
}

fn select_active_target(targets: &[BrowserTarget]) -> Result<&BrowserTarget, BrowserError> {
    targets
        .iter()
        .find(|t| t.url.starts_with("https://") || t.url.starts_with("http://"))
        .or_else(|| targets.first())
        .ok_or_else(|| BrowserError::TargetNotFound {
            detail: "no CDP page target available".to_string(),
        })
}

const CDP_POOL_TTL: Duration = Duration::from_secs(120);
const CDP_POOL_MAX_ENTRIES: usize = 16;

struct PooledCdpEntry {
    target: BrowserTarget,
    session: CdpSession,
    last_used: Instant,
}

#[derive(Default)]
struct CdpPoolState {
    entries: HashMap<(u16, String), PooledCdpEntry>,
    active_by_port: HashMap<u16, String>,
}

fn cdp_session_pool() -> &'static AsyncMutex<CdpPoolState> {
    static POOL: OnceLock<AsyncMutex<CdpPoolState>> = OnceLock::new();
    POOL.get_or_init(|| AsyncMutex::new(CdpPoolState::default()))
}

fn select_target_by_id(
    targets: &[BrowserTarget],
    target_id: Option<&str>,
) -> Result<BrowserTarget, BrowserError> {
    match target_id {
        Some(id) => targets.iter().find(|t| t.id == id).cloned(),
        None => select_active_target(targets).ok().cloned(),
    }
    .ok_or_else(|| BrowserError::TargetNotFound {
        detail: "no matching CDP page target available".to_string(),
    })
}

async fn take_pooled_entry(
    port: u16,
    target_id: Option<&str>,
    allow_active_shortcut: bool,
) -> Option<(BrowserTarget, CdpSession)> {
    let mut guard = cdp_session_pool().lock().await;
    let now = Instant::now();
    guard
        .entries
        .retain(|_, entry| now.duration_since(entry.last_used) < CDP_POOL_TTL);
    let live_ids: std::collections::HashSet<&str> = guard
        .entries
        .values()
        .map(|e| e.target.id.as_str())
        .collect();
    let stale_ports: Vec<u16> = guard
        .active_by_port
        .iter()
        .filter(|(_, id)| !live_ids.contains(id.as_str()))
        .map(|(&p, _)| p)
        .collect();
    for p in stale_ports {
        guard.active_by_port.remove(&p);
    }
    let resolved_id = match target_id {
        Some(id) => id.to_string(),
        None if allow_active_shortcut => guard.active_by_port.get(&port)?.clone(),
        None => return None,
    };
    let entry = guard.entries.remove(&(port, resolved_id))?;
    Some((entry.target, entry.session))
}

async fn store_pooled_session(port: u16, target: BrowserTarget, session: CdpSession) {
    let mut guard = cdp_session_pool().lock().await;
    let now = Instant::now();
    guard
        .entries
        .retain(|_, entry| now.duration_since(entry.last_used) < CDP_POOL_TTL);
    let live_ids: std::collections::HashSet<&str> = guard
        .entries
        .values()
        .map(|e| e.target.id.as_str())
        .collect();
    let stale_ports: Vec<u16> = guard
        .active_by_port
        .iter()
        .filter(|(_, id)| !live_ids.contains(id.as_str()))
        .map(|(&p, _)| p)
        .collect();
    for p in stale_ports {
        guard.active_by_port.remove(&p);
    }
    if guard.entries.len() >= CDP_POOL_MAX_ENTRIES
        && let Some(oldest_key) = guard
            .entries
            .iter()
            .min_by_key(|(_, entry)| entry.last_used)
            .map(|(k, _)| k.clone())
    {
        guard.entries.remove(&oldest_key);
    }
    guard.active_by_port.insert(port, target.id.clone());
    let target_id = target.id.clone();
    guard.entries.insert(
        (port, target_id),
        PooledCdpEntry {
            target,
            session,
            last_used: now,
        },
    );
}

/// Command executed against a pooled CDP page target via [`execute_pooled_target_command`].
#[derive(Debug, Clone, Copy)]
pub enum PooledBrowserCommand<'a> {
    /// Navigate to `url` and wait for `document.readyState === "complete"`.
    Navigate { url: &'a str },
    /// Extract trimmed text from the first element matching `selector`.
    ExtractText { selector: &'a str },
    /// Click the first element matching `selector` with pipelined CDP mouse events.
    ClickSelector { selector: &'a str },
    /// Focus `selector` and insert `text`.
    TypeSelector { selector: &'a str, text: &'a str },
    /// Extract compact interactive DOM controls and compact page state summary.
    InspectDom { max_elements: usize },
    /// Resolve `selector` bounding box into desktop screen coordinates.
    LocateElementScreenRect { selector: &'a str },
    /// Install/read task-scoped `MutationObserver` revision and semantic DOM signature.
    ReadDomMarker,
    /// Wait until DOM mutation revision or semantic signature advances past baseline.
    WaitForDomChange { since_rev: u64, since_sig: &'a str },
    /// Wait until non-streaming network requests stay idle for `quiet_ms`.
    WaitForNetworkIdle { quiet_ms: u64 },
}

/// Typed result returned by [`execute_pooled_target_command`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PooledCommandOutput {
    None,
    Text(String),
    Dom {
        elements: Vec<DomElementInfo>,
        page_state: Option<String>,
    },
    Rect(seadive_core::Rect),
    DomMarker {
        rev: u64,
        sig: String,
    },
}

async fn run_pooled_command(
    session: &mut CdpSession,
    command: PooledBrowserCommand<'_>,
    timeout: Duration,
    cancel: &CancelToken,
) -> Result<PooledCommandOutput, BrowserError> {
    match command {
        PooledBrowserCommand::Navigate { url } => {
            session.navigate(url, timeout, cancel).await?;
            Ok(PooledCommandOutput::None)
        }
        PooledBrowserCommand::ExtractText { selector } => {
            let text = session.extract_text(selector, timeout, cancel).await?;
            Ok(PooledCommandOutput::Text(text))
        }
        PooledBrowserCommand::ClickSelector { selector } => {
            session.click_selector(selector, timeout, cancel).await?;
            Ok(PooledCommandOutput::None)
        }
        PooledBrowserCommand::TypeSelector { selector, text } => {
            session
                .type_selector(selector, text, timeout, cancel)
                .await?;
            Ok(PooledCommandOutput::None)
        }
        PooledBrowserCommand::InspectDom { max_elements } => {
            let (elements, page_state) = session
                .inspect_dom_with_state(max_elements, timeout, cancel)
                .await?;
            Ok(PooledCommandOutput::Dom {
                elements,
                page_state,
            })
        }
        PooledBrowserCommand::LocateElementScreenRect { selector } => {
            let rect = session
                .locate_element_screen_rect(selector, timeout, cancel)
                .await?;
            Ok(PooledCommandOutput::Rect(rect))
        }
        PooledBrowserCommand::ReadDomMarker => {
            let (rev, sig) = session.read_dom_change_marker(timeout, cancel).await?;
            Ok(PooledCommandOutput::DomMarker { rev, sig })
        }
        PooledBrowserCommand::WaitForDomChange {
            since_rev,
            since_sig,
        } => {
            let (rev, sig) = session
                .wait_for_dom_change(since_rev, since_sig, timeout, cancel)
                .await?;
            Ok(PooledCommandOutput::DomMarker { rev, sig })
        }
        PooledBrowserCommand::WaitForNetworkIdle { quiet_ms } => {
            session
                .wait_for_network_idle(Duration::from_millis(quiet_ms.max(1)), timeout, cancel)
                .await?;
            Ok(PooledCommandOutput::None)
        }
    }
}

/// Executes `command` against a pooled CDP [`CdpSession`] for `(port, target_id)`, transparently
/// reconnecting once if the cached WebSocket connection was closed by the browser.
pub async fn execute_pooled_target_command(
    port: u16,
    target_id: Option<&str>,
    command: PooledBrowserCommand<'_>,
    timeout: Duration,
    cancel: &CancelToken,
) -> Result<(BrowserTarget, PooledCommandOutput), BrowserError> {
    // Action commands and explicit target_id calls hit the hot WebSocket immediately without an HTTP `/json/list` round-trip.
    let allow_active_shortcut = !matches!(command, PooledBrowserCommand::InspectDom { .. });
    if let Some((mut target, mut session)) =
        take_pooled_entry(port, target_id, allow_active_shortcut).await
    {
        match run_pooled_command(&mut session, command, timeout, cancel).await {
            Ok(val) => {
                if let PooledBrowserCommand::Navigate { url } = command {
                    target.url = url.to_string();
                }
                store_pooled_session(port, target.clone(), session).await;
                return Ok((target, val));
            }
            Err(BrowserError::CdpUnavailable { .. }) => {
                let _ = tokio::time::timeout(Duration::from_millis(250), session.close()).await;
            }
            Err(
                err @ (BrowserError::TargetNotFound { .. } | BrowserError::InvalidArgument { .. }),
            ) => {
                store_pooled_session(port, target, session).await;
                return Err(err);
            }
            Err(err) => {
                let _ = tokio::time::timeout(Duration::from_millis(250), session.close()).await;
                return Err(err);
            }
        }
    }

    let targets = discover_targets(port, timeout, cancel).await?;
    let mut selected = select_target_by_id(&targets, target_id)?;
    // Reuse an already-open WebSocket for the resolved target (e.g. `InspectDom` after `/json/list`)
    // instead of opening a duplicate handshake and leaking the previous socket.
    if let Some((_, mut pooled_session)) = take_pooled_entry(port, Some(&selected.id), false).await
    {
        match run_pooled_command(&mut pooled_session, command, timeout, cancel).await {
            Ok(val) => {
                if let PooledBrowserCommand::Navigate { url } = command {
                    selected.url = url.to_string();
                }
                store_pooled_session(port, selected.clone(), pooled_session).await;
                return Ok((selected, val));
            }
            Err(BrowserError::CdpUnavailable { .. }) => {
                let _ =
                    tokio::time::timeout(Duration::from_millis(250), pooled_session.close()).await;
            }
            Err(
                err @ (BrowserError::TargetNotFound { .. } | BrowserError::InvalidArgument { .. }),
            ) => {
                store_pooled_session(port, selected, pooled_session).await;
                return Err(err);
            }
            Err(err) => {
                let _ =
                    tokio::time::timeout(Duration::from_millis(250), pooled_session.close()).await;
                return Err(err);
            }
        }
    }
    let mut session =
        CdpSession::connect(&selected.web_socket_debugger_url, timeout, cancel).await?;
    match run_pooled_command(&mut session, command, timeout, cancel).await {
        Ok(val) => {
            if let PooledBrowserCommand::Navigate { url } = command {
                selected.url = url.to_string();
            }
            store_pooled_session(port, selected.clone(), session).await;
            Ok((selected, val))
        }
        Err(err @ (BrowserError::TargetNotFound { .. } | BrowserError::InvalidArgument { .. })) => {
            store_pooled_session(port, selected, session).await;
            Err(err)
        }
        Err(err) => {
            let _ = tokio::time::timeout(Duration::from_millis(250), session.close()).await;
            Err(err)
        }
    }
}

/// Probes `port` for the active web page target and returns compact interactive DOM controls.
pub async fn inspect_active_browser_dom(
    port: u16,
    max_elements: usize,
    timeout: Duration,
    cancel: &CancelToken,
) -> Result<BrowserDomSnapshot, BrowserError> {
    let (selected, output) = execute_pooled_target_command(
        port,
        None,
        PooledBrowserCommand::InspectDom { max_elements },
        timeout,
        cancel,
    )
    .await?;
    let PooledCommandOutput::Dom {
        elements,
        page_state,
    } = output
    else {
        return Err(BrowserError::ProtocolError {
            detail: "unexpected CDP command output for InspectDom".to_string(),
        });
    };

    Ok(BrowserDomSnapshot {
        port,
        target_id: selected.id,
        title: selected.title,
        url: selected.url,
        page_state,
        elements,
    })
}

/// Resolves a CSS selector on the active CDP tab into desktop screen coordinates.
pub async fn locate_active_browser_element_screen_rect(
    port: u16,
    selector: &str,
    timeout: Duration,
    cancel: &CancelToken,
) -> Result<seadive_core::Rect, BrowserError> {
    let (_, output) = execute_pooled_target_command(
        port,
        None,
        PooledBrowserCommand::LocateElementScreenRect { selector },
        timeout,
        cancel,
    )
    .await?;
    let PooledCommandOutput::Rect(rect) = output else {
        return Err(BrowserError::ProtocolError {
            detail: "unexpected CDP command output for LocateElementScreenRect".to_string(),
        });
    };
    Ok(rect)
}

/// Closes a Chromium page target directly via loopback CDP `/json/close/{target_id}`
/// (works even when the browser window does not hold focus) and evicts it from the pool.
pub async fn close_browser_target(
    port: u16,
    target_id: &str,
    timeout: Duration,
    cancel: &CancelToken,
) -> Result<(), BrowserError> {
    if port == 0 {
        return Err(BrowserError::InvalidArgument {
            reason: "CDP port must be non-zero".to_string(),
        });
    }
    let clean_id = target_id.trim();
    if clean_id.is_empty()
        || !clean_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(BrowserError::InvalidArgument {
            reason: format!("invalid CDP target id `{target_id}`"),
        });
    }
    if cancel.is_cancelled() {
        return Err(BrowserError::Cancelled);
    }

    // Evict pooled session first so we do not hold a dead WebSocket to the closing target.
    if let Some((_, session)) = take_pooled_entry(port, Some(clean_id), false).await {
        let _ = tokio::time::timeout(Duration::from_millis(150), session.close()).await;
    }

    let url = format!("http://127.0.0.1:{port}/json/close/{clean_id}");
    let client = loopback_http_client();
    let deadline = tokio::time::Instant::now() + timeout;
    let resp = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(BrowserError::Cancelled),
        res = tokio::time::timeout_at(deadline, client.get(&url).send()) => match res {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => return Err(BrowserError::CdpUnavailable { detail: e.to_string() }),
            Err(_) => return Err(BrowserError::Timeout { timeout_ms: timeout.as_millis() as u64 }),
        }
    };
    if !resp.status().is_success() {
        return Err(BrowserError::TargetNotFound {
            detail: format!("CDP /json/close/{clean_id} returned HTTP {}", resp.status()),
        });
    }
    Ok(())
}

const QUERY_DEEP_NODE_JS: &str = "const queryDeepNode = (sel, root = document) => { const direct = root.querySelector(sel); if (direct) return direct; for (const n of root.querySelectorAll('*')) { if (n.shadowRoot) { const hit = queryDeepNode(sel, n.shadowRoot); if (hit) return hit; } if (n.tagName === 'IFRAME' || n.tagName === 'FRAME') { try { if (n.contentDocument) { const hit = queryDeepNode(sel, n.contentDocument); if (hit) return hit; } } catch {} } } return null; };";
const QUERY_DEEP_JS: &str = "const queryDeep = (sel, root = document, ox = 0, oy = 0) => { const direct = root.querySelector(sel); if (direct) return { el: direct, ox, oy }; for (const n of root.querySelectorAll('*')) { if (n.shadowRoot) { const hit = queryDeep(sel, n.shadowRoot, ox, oy); if (hit) return hit; } if (n.tagName === 'IFRAME' || n.tagName === 'FRAME') { try { const doc = n.contentDocument; if (doc) { const fr = n.getBoundingClientRect(); const hit = queryDeep(sel, doc, ox + fr.left, oy + fr.top); if (hit) return hit; } } catch {} } } return null; };";

fn validate_css_selector(selector: &str) -> Result<(), BrowserError> {
    let trimmed = selector.trim();
    if trimmed.is_empty() {
        return Err(BrowserError::InvalidArgument {
            reason: "selector must not be empty".to_string(),
        });
    }
    let lower = trimmed.to_ascii_lowercase();
    let is_playwright = lower.contains(":has-text(")
        || lower.contains(":text(")
        || lower.contains(":text-is(")
        || lower.contains(":text-matches(")
        || lower.starts_with("text=")
        || lower.starts_with("xpath=")
        || lower.starts_with("css=")
        || lower.starts_with("role=");
    if is_playwright {
        return Err(BrowserError::InvalidArgument {
            reason: format!(
                "unsupported non-CSS selector `{trimmed}`; use a standard CSS selector or `ax:<id>` from DOM"
            ),
        });
    }
    Ok(())
}

fn parse_ax_backend_node_id(selector: &str) -> Option<i64> {
    selector.trim().strip_prefix("ax:")?.parse::<i64>().ok()
}

fn append_ax_tree_elements(out: &mut Vec<DomElementInfo>, nodes: &[Value], cap: usize) {
    let mut seen_names: HashSet<String> = out
        .iter()
        .map(|e| {
            let label = if !e.label.is_empty() {
                &e.label
            } else {
                &e.text
            };
            format!(
                "{}|{}",
                e.role.to_ascii_lowercase(),
                label.to_ascii_lowercase()
            )
        })
        .collect();

    for node in nodes {
        if out.len() >= cap {
            break;
        }
        if node.get("ignored").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let role = node
            .pointer("/role/value")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        if !matches!(
            role.as_str(),
            "button"
                | "link"
                | "textbox"
                | "searchbox"
                | "combobox"
                | "checkbox"
                | "radio"
                | "switch"
                | "tab"
                | "menuitem"
                | "menuitemcheckbox"
                | "menuitemradio"
                | "option"
                | "slider"
                | "spinbutton"
                | "treeitem"
        ) {
            continue;
        }
        let Some(backend_id) = node.get("backendDOMNodeId").and_then(Value::as_i64) else {
            continue;
        };
        let name = node
            .pointer("/name/value")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let val = node
            .pointer("/value/value")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if name.is_empty() && val.is_empty() {
            continue;
        }
        let key = format!("{role}|{}", name.to_ascii_lowercase());
        if !name.is_empty() && !seen_names.insert(key) {
            continue;
        }
        let tag = match role.as_str() {
            "button" => "button",
            "link" => "a",
            "textbox" | "searchbox" | "checkbox" | "radio" => "input",
            "combobox" => "select",
            _ => "div",
        };
        out.push(DomElementInfo {
            selector: format!("ax:{backend_id}"),
            tag: tag.to_string(),
            role,
            label: name.chars().take(80).collect(),
            text: val.chars().take(80).collect(),
            input_type: String::new(),
            visible: true,
            backend_dom_node_id: Some(backend_id),
        });
    }
}
