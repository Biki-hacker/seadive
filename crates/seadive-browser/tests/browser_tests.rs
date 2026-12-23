#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use seadive_browser::{
    BrowserError, CdpSession, PooledBrowserCommand, PooledCommandOutput, discover_targets,
    execute_pooled_target_command, inspect_active_browser_dom, is_cdp_fallback_eligible,
    validate_loopback_ws_url,
};
use seadive_runtime::CancelToken;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;

#[test]
fn rejects_non_loopback_cdp_endpoints_and_unsafe_urls() {
    assert!(validate_loopback_ws_url("ws://127.0.0.1:9222/devtools/page/1").is_ok());
    assert!(validate_loopback_ws_url("ws://localhost:9222/devtools/page/1").is_ok());
    assert!(matches!(
        validate_loopback_ws_url("ws://192.168.1.50:9222/devtools/page/1"),
        Err(BrowserError::UntrustedEndpoint { .. })
    ));
    assert!(matches!(
        validate_loopback_ws_url("wss://example.com/devtools/page/1"),
        Err(BrowserError::UntrustedEndpoint { .. })
    ));
}

#[tokio::test]
async fn cdp_unavailable_port_is_eligible_for_uia_fallback() {
    // Bind and immediately close to pick a guaranteed closed local port.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);

    let err = discover_targets(port, Duration::from_secs(3), &CancelToken::new())
        .await
        .expect_err("closed port must fail");
    assert!(matches!(
        err,
        BrowserError::CdpUnavailable { .. } | BrowserError::Timeout { .. }
    ));
    assert!(is_cdp_fallback_eligible(&err));
}

#[tokio::test]
async fn cdp_discovers_targets_navigates_extracts_clicks_and_types_over_websocket() {
    let ws_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ws_port = ws_listener.local_addr().unwrap().port();

    let http_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let http_port = http_listener.local_addr().unwrap().port();

    tokio::spawn(async move {
        if let Ok((mut sock, _)) = http_listener.accept().await {
            let mut req = [0u8; 4096];
            let _ = sock.read(&mut req).await;
            let body = serde_json::json!([
                {
                    "id": "page-1",
                    "type": "page",
                    "title": "Seadive Test Page",
                    "url": "https://example.com/",
                    "webSocketDebuggerUrl": format!("ws://127.0.0.1:{ws_port}/devtools/page/page-1")
                }
            ])
            .to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });

    tokio::spawn(async move {
        if let Ok((stream, _)) = ws_listener.accept().await {
            let mut ws = accept_async(stream).await.expect("ws handshake");
            while let Some(Ok(msg)) = ws.next().await {
                let Message::Text(txt) = msg else { continue };
                let req: serde_json::Value = serde_json::from_str(&txt).unwrap();
                let id = req["id"].as_u64().unwrap();
                let method = req["method"].as_str().unwrap();

                let result = match method {
                    "Page.navigate" => serde_json::json!({ "frameId": "f1" }),
                    "Runtime.evaluate" => {
                        let expr = req["params"]["expression"].as_str().unwrap_or("");
                        if expr.contains("readyState") {
                            serde_json::json!({ "result": { "value": "complete" } })
                        } else if expr.contains("getBoundingClientRect") {
                            serde_json::json!({ "result": { "value": { "x": 50.0, "y": 25.0 } } })
                        } else if expr.contains("focus") {
                            serde_json::json!({ "result": { "value": true } })
                        } else {
                            serde_json::json!({ "result": { "value": "Extracted DOM Text" } })
                        }
                    }
                    "Input.dispatchMouseEvent" | "Input.insertText" => serde_json::json!({}),
                    _ => serde_json::json!({}),
                };

                let reply = serde_json::json!({ "id": id, "result": result }).to_string();
                let _ = ws.send(Message::Text(reply.into())).await;
            }
        }
    });

    let cancel = CancelToken::new();
    let targets = discover_targets(http_port, Duration::from_secs(2), &cancel)
        .await
        .expect("discover targets");
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].id, "page-1");

    let mut session = CdpSession::connect(
        &targets[0].web_socket_debugger_url,
        Duration::from_secs(2),
        &cancel,
    )
    .await
    .expect("cdp connect");

    session
        .navigate("https://example.com/app", Duration::from_secs(2), &cancel)
        .await
        .expect("navigate completes");
    let text = session
        .extract_text("#heading", Duration::from_secs(2), &cancel)
        .await
        .expect("extract text");
    assert_eq!(text, "Extracted DOM Text");

    session
        .click_selector("#submit", Duration::from_secs(2), &cancel)
        .await
        .expect("click selector");
    session
        .type_selector("#search", "seadive query", Duration::from_secs(2), &cancel)
        .await
        .expect("type selector");
    session.close().await;
}

#[tokio::test]
async fn navigate_surfaces_cdp_error_text_and_retries_destroyed_execution_context() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    // Case 1: Page.navigate reports errorText -> must fail instead of pretending success.
    let ws_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ws_port = ws_listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        if let Ok((stream, _)) = ws_listener.accept().await {
            let mut ws = accept_async(stream).await.expect("ws handshake");
            if let Some(Ok(Message::Text(txt))) = ws.next().await {
                let req: serde_json::Value = serde_json::from_str(&txt).unwrap();
                let id = req["id"].as_u64().unwrap();
                let reply = serde_json::json!({
                    "id": id,
                    "result": { "frameId": "f1", "errorText": "net::ERR_NAME_NOT_RESOLVED" }
                })
                .to_string();
                let _ = ws.send(Message::Text(reply.into())).await;
            }
        }
    });
    let mut session = CdpSession::connect(
        &format!("ws://127.0.0.1:{ws_port}/devtools/page/1"),
        Duration::from_secs(2),
        &CancelToken::new(),
    )
    .await
    .unwrap();
    let err = session
        .navigate(
            "https://bad.invalid/",
            Duration::from_secs(2),
            &CancelToken::new(),
        )
        .await
        .expect_err("navigation errorText must fail");
    match err {
        BrowserError::CdpUnavailable { detail } => {
            assert!(detail.contains("ERR_NAME_NOT_RESOLVED"), "detail: {detail}");
        }
        other => panic!("expected CdpUnavailable, got {other:?}"),
    }
    session.close().await;

    // Case 2: Runtime.evaluate hits destroyed execution context during navigation then succeeds.
    let ws_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ws_port = ws_listener.local_addr().unwrap().port();
    let eval_calls = Arc::new(AtomicUsize::new(0));
    let eval_calls_bg = Arc::clone(&eval_calls);
    tokio::spawn(async move {
        if let Ok((stream, _)) = ws_listener.accept().await {
            let mut ws = accept_async(stream).await.expect("ws handshake");
            while let Some(Ok(msg)) = ws.next().await {
                let Message::Text(txt) = msg else { continue };
                let req: serde_json::Value = serde_json::from_str(&txt).unwrap();
                let id = req["id"].as_u64().unwrap();
                let method = req["method"].as_str().unwrap_or("");
                let frame = if method == "Page.navigate" {
                    serde_json::json!({ "id": id, "result": { "frameId": "f1" } })
                } else if method == "Runtime.evaluate" {
                    let call = eval_calls_bg.fetch_add(1, Ordering::SeqCst);
                    if call == 0 {
                        serde_json::json!({
                            "id": id,
                            "error": { "code": -32000, "message": "Execution context was destroyed" }
                        })
                    } else {
                        serde_json::json!({
                            "id": id,
                            "result": { "result": { "value": "complete" } }
                        })
                    }
                } else {
                    serde_json::json!({ "id": id, "result": {} })
                };
                let _ = ws.send(Message::Text(frame.to_string().into())).await;
            }
        }
    });
    let mut session = CdpSession::connect(
        &format!("ws://127.0.0.1:{ws_port}/devtools/page/1"),
        Duration::from_secs(2),
        &CancelToken::new(),
    )
    .await
    .unwrap();
    session
        .navigate(
            "https://example.com/app",
            Duration::from_secs(2),
            &CancelToken::new(),
        )
        .await
        .expect("transient context destruction should be retried");
    assert_eq!(eval_calls.load(Ordering::SeqCst), 2);
    session.close().await;
}

#[tokio::test]
async fn inspect_active_browser_dom_extracts_interactive_elements_and_prefers_http_page() {
    let ws_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ws_port = ws_listener.local_addr().unwrap().port();

    let http_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let http_port = http_listener.local_addr().unwrap().port();

    tokio::spawn(async move {
        if let Ok((mut sock, _)) = http_listener.accept().await {
            let mut req = [0u8; 4096];
            let _ = sock.read(&mut req).await;
            let body = serde_json::json!([
                {
                    "id": "ext-1",
                    "type": "background_page",
                    "title": "Extension",
                    "url": "chrome-extension://abc/bg.html",
                    "webSocketDebuggerUrl": format!("ws://127.0.0.1:{ws_port}/devtools/page/ext-1")
                },
                {
                    "id": "tab-ntp",
                    "type": "page",
                    "title": "New Tab",
                    "url": "chrome://newtab/",
                    "webSocketDebuggerUrl": format!("ws://127.0.0.1:{ws_port}/devtools/page/tab-ntp")
                },
                {
                    "id": "tab-gmail",
                    "type": "page",
                    "title": "Inbox - Gmail",
                    "url": "https://mail.google.com/mail/u/0/#inbox",
                    "webSocketDebuggerUrl": format!("ws://127.0.0.1:{ws_port}/devtools/page/tab-gmail")
                }
            ])
            .to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });

    tokio::spawn(async move {
        if let Ok((stream, _)) = ws_listener.accept().await {
            let mut ws = accept_async(stream).await.expect("ws handshake");
            if let Some(Ok(Message::Text(txt))) = ws.next().await {
                let req: serde_json::Value = serde_json::from_str(&txt).unwrap();
                let id = req["id"].as_u64().unwrap();
                let reply = serde_json::json!({
                    "id": id,
                    "result": {
                        "result": {
                            "value": {
                                "elements": [
                                    {
                                        "selector": "[aria-label=\"Compose\"]",
                                        "tag": "div",
                                        "role": "button",
                                        "label": "Compose",
                                        "text": "Compose",
                                        "input_type": "",
                                        "visible": true
                                    }
                                ],
                                "page_state": "ready=complete | media: video paused t=0.0s | h1: Inbox"
                            }
                        }
                    }
                })
                .to_string();
                let _ = ws.send(Message::Text(reply.into())).await;
            }
        }
    });

    let snap =
        inspect_active_browser_dom(http_port, 16, Duration::from_secs(2), &CancelToken::new())
            .await
            .expect("inspect_active_browser_dom succeeds");
    assert_eq!(snap.target_id, "tab-gmail");
    assert_eq!(snap.url, "https://mail.google.com/mail/u/0/#inbox");
    assert_eq!(snap.elements.len(), 1);
    assert_eq!(snap.elements[0].selector, "[aria-label=\"Compose\"]");
    assert_eq!(
        snap.page_state.as_deref(),
        Some("ready=complete | media: video paused t=0.0s | h1: Inbox")
    );
}

#[tokio::test]
async fn pooled_cdp_session_reuses_socket_pipelines_click_and_reconnects_after_drop() {
    let http_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let http_port = http_listener.local_addr().unwrap().port();
    let http_hits = Arc::new(AtomicUsize::new(0));
    let http_hits_srv = Arc::clone(&http_hits);
    let ws_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ws_port = ws_listener.local_addr().unwrap().port();

    tokio::spawn(async move {
        while let Ok((mut sock, _)) = http_listener.accept().await {
            http_hits_srv.fetch_add(1, Ordering::SeqCst);
            let mut req_buf = [0u8; 512];
            let _ = sock.read(&mut req_buf).await;
            let body = serde_json::json!([{
                "id": "tab-pooled",
                "type": "page",
                "title": "Pooled",
                "url": "https://example.com",
                "webSocketDebuggerUrl": format!("ws://127.0.0.1:{ws_port}/devtools/page/tab-pooled")
            }])
            .to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });

    let accept_count = Arc::new(AtomicUsize::new(0));
    let dispatch_events = Arc::new(tokio::sync::Mutex::new(Vec::<String>::new()));
    let accept_count_srv = Arc::clone(&accept_count);
    let dispatch_events_srv = Arc::clone(&dispatch_events);

    tokio::spawn(async move {
        // Connection #1 handles first extract + pipelined click (locate + 3 mouse events), then closes.
        if let Ok((stream, _)) = ws_listener.accept().await {
            accept_count_srv.fetch_add(1, Ordering::SeqCst);
            let mut ws = accept_async(stream).await.expect("ws handshake 1");
            let mut handled = 0usize;
            while let Some(Ok(Message::Text(txt))) = ws.next().await {
                let req: serde_json::Value = serde_json::from_str(&txt).unwrap();
                let id = req["id"].as_u64().unwrap();
                let method = req["method"].as_str().unwrap_or("");
                if method == "Input.dispatchMouseEvent" {
                    let ev_type = req["params"]["type"].as_str().unwrap_or("").to_string();
                    dispatch_events_srv.lock().await.push(ev_type);
                    let reply = serde_json::json!({ "id": id, "result": {} }).to_string();
                    let _ = ws.send(Message::Text(reply.into())).await;
                } else {
                    let expr = req["params"]["expression"].as_str().unwrap_or("");
                    let val = if expr.contains("getBoundingClientRect") {
                        serde_json::json!({ "x": 120.0, "y": 240.0 })
                    } else {
                        serde_json::json!("hello-1")
                    };
                    let reply = serde_json::json!({
                        "id": id,
                        "result": { "result": { "value": val } }
                    })
                    .to_string();
                    let _ = ws.send(Message::Text(reply.into())).await;
                }
                handled += 1;
                if handled == 5 {
                    let _ = ws.close(None).await;
                    break;
                }
            }
        }

        // Connection #2 handles transparent reconnect after pooled socket drop.
        if let Ok((stream, _)) = ws_listener.accept().await {
            accept_count_srv.fetch_add(1, Ordering::SeqCst);
            let mut ws = accept_async(stream).await.expect("ws handshake 2");
            if let Some(Ok(Message::Text(txt))) = ws.next().await {
                let req: serde_json::Value = serde_json::from_str(&txt).unwrap();
                let id = req["id"].as_u64().unwrap();
                let reply = serde_json::json!({
                    "id": id,
                    "result": { "result": { "value": "reconnected-ok" } }
                })
                .to_string();
                let _ = ws.send(Message::Text(reply.into())).await;
            }
        }
    });

    let cancel = CancelToken::new();
    let (_, out1) = execute_pooled_target_command(
        http_port,
        Some("tab-pooled"),
        PooledBrowserCommand::ExtractText { selector: "#a" },
        Duration::from_secs(2),
        &cancel,
    )
    .await
    .expect("first pooled call succeeds");
    assert_eq!(out1, PooledCommandOutput::Text("hello-1".to_string()));
    assert_eq!(accept_count.load(Ordering::SeqCst), 1);

    // Second call reuses the same WebSocket connection and pipelines click_selector's 3 mouse events
    // with ZERO extra `/json/list` HTTP round-trips.
    execute_pooled_target_command(
        http_port,
        Some("tab-pooled"),
        PooledBrowserCommand::ClickSelector { selector: "#btn" },
        Duration::from_secs(2),
        &cancel,
    )
    .await
    .expect("second pooled click reuses connection");
    assert_eq!(accept_count.load(Ordering::SeqCst), 1);
    assert_eq!(http_hits.load(Ordering::SeqCst), 1);
    assert_eq!(
        *dispatch_events.lock().await,
        vec!["mouseMoved", "mousePressed", "mouseReleased"]
    );

    // Yield briefly so TCP FIN from server connection #1 settles, then verify auto-reconnect works.
    tokio::time::sleep(Duration::from_millis(20)).await;
    let (_, out2) = execute_pooled_target_command(
        http_port,
        Some("tab-pooled"),
        PooledBrowserCommand::ExtractText { selector: "#b" },
        Duration::from_secs(2),
        &cancel,
    )
    .await
    .expect("third call reconnects cleanly after stale socket close");
    assert_eq!(
        out2,
        PooledCommandOutput::Text("reconnected-ok".to_string())
    );
    assert_eq!(accept_count.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn navigate_with_loader_id_completes_on_page_load_event_without_eval_polling() {
    let ws_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ws_port = ws_listener.local_addr().unwrap().port();
    let eval_count = Arc::new(AtomicUsize::new(0));
    let eval_count_srv = Arc::clone(&eval_count);

    tokio::spawn(async move {
        if let Ok((stream, _)) = ws_listener.accept().await {
            let mut ws = accept_async(stream).await.expect("ws handshake");
            while let Some(Ok(Message::Text(txt))) = ws.next().await {
                let req: serde_json::Value = serde_json::from_str(&txt).unwrap();
                let id = req["id"].as_u64().unwrap();
                let method = req["method"].as_str().unwrap_or("");
                match method {
                    "Page.navigate" => {
                        let reply = serde_json::json!({
                            "id": id,
                            "result": { "frameId": "main", "loaderId": "ldr-1" }
                        });
                        let _ = ws.send(Message::Text(reply.to_string().into())).await;
                    }
                    "Page.enable" => {
                        let reply = serde_json::json!({ "id": id, "result": {} });
                        let _ = ws.send(Message::Text(reply.to_string().into())).await;
                        // Emit Page.loadEventFired right after enabling Page events.
                        let ev = serde_json::json!({
                            "method": "Page.loadEventFired",
                            "params": { "timestamp": 1.0 }
                        });
                        let _ = ws.send(Message::Text(ev.to_string().into())).await;
                    }
                    "Runtime.evaluate" => {
                        eval_count_srv.fetch_add(1, Ordering::SeqCst);
                        let reply = serde_json::json!({
                            "id": id,
                            "result": { "result": { "value": "https://example.com|1" } }
                        });
                        let _ = ws.send(Message::Text(reply.to_string().into())).await;
                    }
                    _ => {
                        let reply = serde_json::json!({ "id": id, "result": {} });
                        let _ = ws.send(Message::Text(reply.to_string().into())).await;
                    }
                }
            }
        }
    });

    let mut session = CdpSession::connect(
        &format!("ws://127.0.0.1:{ws_port}/devtools/page/1"),
        Duration::from_secs(2),
        &CancelToken::new(),
    )
    .await
    .unwrap();
    session
        .navigate(
            "https://example.com/fast",
            Duration::from_secs(2),
            &CancelToken::new(),
        )
        .await
        .expect("event-driven navigate completes cleanly");
    assert_eq!(
        eval_count.load(Ordering::SeqCst),
        1,
        "only initial marker eval should run; loadEventFired must finish without readyState polling"
    );
    session.close().await;
}

#[tokio::test]
async fn dom_observer_detects_revision_change_and_network_idle_waits_for_inflight_requests() {
    let ws_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ws_port = ws_listener.local_addr().unwrap().port();
    let rev_counter = Arc::new(AtomicUsize::new(1));
    let rev_srv = Arc::clone(&rev_counter);

    tokio::spawn(async move {
        if let Ok((stream, _)) = ws_listener.accept().await {
            let mut ws = accept_async(stream).await.expect("ws handshake");
            while let Some(Ok(Message::Text(txt))) = ws.next().await {
                let req: serde_json::Value = serde_json::from_str(&txt).unwrap();
                let id = req["id"].as_u64().unwrap();
                let method = req["method"].as_str().unwrap_or("");
                match method {
                    "Runtime.evaluate" => {
                        let expr = req["params"]["expression"].as_str().unwrap_or("");
                        assert!(
                            expr.contains("MutationObserver"),
                            "expected MutationObserver hook install in expr: {expr}"
                        );
                        let rev = rev_srv.fetch_add(1, Ordering::SeqCst);
                        let reply = serde_json::json!({
                            "id": id,
                            "result": {
                                "result": {
                                    "value": { "rev": rev, "sig": if rev >= 2 { "b" } else { "a" } }
                                }
                            }
                        });
                        let _ = ws.send(Message::Text(reply.to_string().into())).await;
                    }
                    "Network.enable" => {
                        let reply = serde_json::json!({ "id": id, "result": {} });
                        let _ = ws.send(Message::Text(reply.to_string().into())).await;
                        // Simulate one in-flight XHR completing after 40ms.
                        let started = serde_json::json!({
                            "method": "Network.requestWillBeSent",
                            "params": { "requestId": "req-1", "type": "Fetch" }
                        });
                        let _ = ws.send(Message::Text(started.to_string().into())).await;
                        tokio::time::sleep(Duration::from_millis(40)).await;
                        let finished = serde_json::json!({
                            "method": "Network.loadingFinished",
                            "params": { "requestId": "req-1" }
                        });
                        let _ = ws.send(Message::Text(finished.to_string().into())).await;
                    }
                    _ => {
                        let reply = serde_json::json!({ "id": id, "result": {} });
                        let _ = ws.send(Message::Text(reply.to_string().into())).await;
                    }
                }
            }
        }
    });

    let cancel = CancelToken::new();
    let mut session = CdpSession::connect(
        &format!("ws://127.0.0.1:{ws_port}/devtools/page/1"),
        Duration::from_secs(2),
        &cancel,
    )
    .await
    .unwrap();

    let (rev1, sig1) = session
        .read_dom_change_marker(Duration::from_secs(2), &cancel)
        .await
        .expect("initial DOM marker");
    assert_eq!(rev1, 1);

    let (rev2, sig2) = session
        .wait_for_dom_change(rev1, &sig1, Duration::from_secs(2), &cancel)
        .await
        .expect("detects DOM mutation");
    assert!(rev2 > rev1 || sig2 != sig1);

    let t0 = std::time::Instant::now();
    session
        .wait_for_network_idle(Duration::from_millis(50), Duration::from_secs(2), &cancel)
        .await
        .expect("waits until req-1 finishes plus quiet window");
    assert!(t0.elapsed() >= Duration::from_millis(75));
    session.close().await;
}

#[tokio::test]
async fn dom_change_marker_observes_shadow_roots_and_form_values_and_events_are_composed() {
    let ws_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ws_port = ws_listener.local_addr().unwrap().port();

    tokio::spawn(async move {
        if let Ok((stream, _)) = ws_listener.accept().await {
            let mut ws = accept_async(stream).await.expect("ws handshake");
            while let Some(Ok(Message::Text(txt))) = ws.next().await {
                let req: serde_json::Value = serde_json::from_str(&txt).unwrap();
                let id = req["id"].as_u64().unwrap();
                let method = req["method"].as_str().unwrap_or("");
                let reply = match method {
                    "Runtime.evaluate" => {
                        let expr = req["params"]["expression"].as_str().unwrap_or("");
                        if expr.contains("MutationObserver") {
                            assert!(
                                expr.contains("shadowRoot")
                                    && expr.contains("WeakSet")
                                    && expr.contains("addEventListener"),
                                "DOM marker must observe shadowRoots, deduplicate via WeakSet, and listen for input/change events: {expr}"
                            );
                            serde_json::json!({
                                "id": id,
                                "result": { "result": { "value": { "rev": 1, "sig": "s1" } } }
                            })
                        } else {
                            assert!(
                                expr.contains("composed: true"),
                                "select/option events must set composed:true to cross Shadow DOM boundaries: {expr}"
                            );
                            serde_json::json!({
                                "id": id,
                                "result": { "result": { "value": "selected" } }
                            })
                        }
                    }
                    _ => serde_json::json!({ "id": id, "result": {} }),
                };
                let _ = ws.send(Message::Text(reply.to_string().into())).await;
            }
        }
    });

    let cancel = CancelToken::new();
    let mut session = CdpSession::connect(
        &format!("ws://127.0.0.1:{ws_port}/devtools/page/1"),
        Duration::from_secs(2),
        &cancel,
    )
    .await
    .unwrap();

    let (rev, _) = session
        .read_dom_change_marker(Duration::from_secs(2), &cancel)
        .await
        .expect("marker succeeds");
    assert_eq!(rev, 1);

    session
        .type_selector("#t-severity", "critical", Duration::from_secs(2), &cancel)
        .await
        .expect("select succeeds with composed event");
    session.close().await;
}

#[tokio::test]
async fn rejects_playwright_pseudo_selectors_and_supports_ax_extract_and_select_and_shadow_dom() {
    let ws_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ws_port = ws_listener.local_addr().unwrap().port();

    tokio::spawn(async move {
        if let Ok((stream, _)) = ws_listener.accept().await {
            let mut ws = accept_async(stream).await.expect("ws handshake");
            while let Some(Ok(Message::Text(txt))) = ws.next().await {
                let req: serde_json::Value = serde_json::from_str(&txt).unwrap();
                let id = req["id"].as_u64().unwrap();
                let method = req["method"].as_str().unwrap_or("");
                let reply = match method {
                    "DOM.resolveNode" => serde_json::json!({
                        "id": id,
                        "result": { "object": { "objectId": "obj-41" } }
                    }),
                    "Runtime.callFunctionOn" => serde_json::json!({
                        "id": id,
                        "result": { "result": { "value": "Resolved AX text" } }
                    }),
                    "Runtime.evaluate" => {
                        let expr = req["params"]["expression"].as_str().unwrap_or("");
                        assert!(
                            expr.contains("shadowRoot") && expr.contains("contentDocument"),
                            "DOM query expression must pierce open shadowRoot and same-origin iframe: {expr}"
                        );
                        let val = if expr.contains("OPTION") {
                            serde_json::json!({ "selected": true })
                        } else if expr.contains("dispatchEvent") && expr.contains("SELECT") {
                            serde_json::json!("selected")
                        } else {
                            serde_json::json!({ "x": 10.0, "y": 20.0 })
                        };
                        serde_json::json!({
                            "id": id,
                            "result": { "result": { "value": val } }
                        })
                    }
                    _ => serde_json::json!({ "id": id, "result": {} }),
                };
                let _ = ws.send(Message::Text(reply.to_string().into())).await;
            }
        }
    });

    let cancel = CancelToken::new();
    let mut session = CdpSession::connect(
        &format!("ws://127.0.0.1:{ws_port}/devtools/page/1"),
        Duration::from_secs(2),
        &cancel,
    )
    .await
    .unwrap();

    for bad in [
        "button:has-text('New Ticket')",
        "text=\"Promo Code\"",
        "div:text('CARD-102')",
    ] {
        let err = session
            .click_selector(bad, Duration::from_secs(2), &cancel)
            .await
            .expect_err("playwright pseudo selector must be rejected");
        let msg = err.to_string();
        assert!(
            msg.contains("CSS") && msg.contains("ax:"),
            "error should guide model to CSS or ax:<id>, got: {msg}"
        );
    }

    let ax_txt = session
        .extract_text("ax:41", Duration::from_secs(2), &cancel)
        .await
        .expect("extract_text should resolve ax:<backendDOMNodeId>");
    assert_eq!(ax_txt, "Resolved AX text");

    session
        .type_selector("#t-severity", "low", Duration::from_secs(2), &cancel)
        .await
        .expect("type_selector should handle <select> via value/label");

    session
        .click_selector("option[value='docks']", Duration::from_secs(2), &cancel)
        .await
        .expect("click_selector should select <option> directly");

    session.close().await;
}
