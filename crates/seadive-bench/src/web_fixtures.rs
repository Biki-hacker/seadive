use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

/// Recorded CRM ticket submission (`POST /api/tickets`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TicketRecord {
    pub customer: String,
    pub title: String,
    pub severity: String,
    #[serde(default)]
    pub notes: String,
}

/// Recorded e-commerce order submission (`POST /api/orders`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrderRecord {
    pub sku: String,
    pub quantity: u32,
    #[serde(default)]
    pub promo_code: String,
    pub total: f64,
    #[serde(default)]
    pub shipping_name: String,
    #[serde(default)]
    pub shipping_city: String,
}

/// Recorded webmail reply (`POST /api/mail/reply`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MailReplyRecord {
    pub thread_id: String,
    pub to: String,
    pub body: String,
}

/// Recorded canvas interaction (`POST /api/canvas/event`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanvasEventRecord {
    pub tool: String,
    #[serde(default)]
    pub x: i32,
    #[serde(default)]
    pub y: i32,
    #[serde(default)]
    pub shape_count: usize,
}

/// Mutable in-memory fixture state queried deterministically by `evaluator.rs`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FixtureState {
    pub tickets: Vec<TicketRecord>,
    pub invoice_statuses: BTreeMap<String, String>,
    pub orders: Vec<OrderRecord>,
    pub mail_replies: Vec<MailReplyRecord>,
    pub kanban_columns: BTreeMap<String, String>,
    pub canvas_events: Vec<CanvasEventRecord>,
    pub raw_submissions: Vec<(String, Value)>,
}

impl FixtureState {
    #[must_use]
    pub fn seeded_default() -> Self {
        let mut invoice_statuses = BTreeMap::new();
        invoice_statuses.insert("INV-2026-101".into(), "pending".into());
        invoice_statuses.insert("INV-2026-102".into(), "pending".into());
        invoice_statuses.insert("INV-2026-103".into(), "approved".into());
        invoice_statuses.insert("INV-2026-104".into(), "pending".into());
        invoice_statuses.insert("INV-2026-105".into(), "disputed".into());

        let mut kanban_columns = BTreeMap::new();
        kanban_columns.insert("CARD-101".into(), "Todo".into());
        kanban_columns.insert("CARD-102".into(), "In Progress".into());
        kanban_columns.insert("CARD-103".into(), "Todo".into());
        kanban_columns.insert("CARD-104".into(), "Done".into());

        Self {
            tickets: Vec::new(),
            invoice_statuses,
            orders: Vec::new(),
            mail_replies: Vec::new(),
            kanban_columns,
            canvas_events: Vec::new(),
            raw_submissions: Vec::new(),
        }
    }
}

/// Dual-port embedded HTTP server serving all 5 anti-shortcut benchmark web apps locally.
///
/// Port 1 serves `/crm`, `/ledger`, `/shop`, `/mail`, `/canvas-app`, and all JSON APIs.
/// Port 2 serves the cross-origin-style `<iframe>` approval widget embedded inside `/ledger`.
pub struct WebFixtureServer {
    port1: u16,
    port2: u16,
    state: Arc<Mutex<FixtureState>>,
    shutdown_primary: Option<oneshot::Sender<()>>,
    shutdown_iframe: Option<oneshot::Sender<()>>,
}

impl WebFixtureServer {
    /// Starts both loopback listeners on OS-assigned ephemeral ports (`127.0.0.1:0`).
    pub async fn start() -> Result<Self> {
        let listener1 = TcpListener::bind("127.0.0.1:0").await?;
        let listener2 = TcpListener::bind("127.0.0.1:0").await?;
        let port1 = listener1.local_addr()?.port();
        let port2 = listener2.local_addr()?.port();
        let state = Arc::new(Mutex::new(FixtureState::seeded_default()));

        let (tx1, rx1) = oneshot::channel();
        let (tx2, rx2) = oneshot::channel();

        let st1 = Arc::clone(&state);
        tokio::spawn(async move {
            serve_loop(listener1, st1, port1, port2, false, rx1).await;
        });
        let st2 = Arc::clone(&state);
        tokio::spawn(async move {
            serve_loop(listener2, st2, port1, port2, true, rx2).await;
        });

        Ok(Self {
            port1,
            port2,
            state,
            shutdown_primary: Some(tx1),
            shutdown_iframe: Some(tx2),
        })
    }

    #[must_use]
    pub fn primary_base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port1)
    }

    #[must_use]
    pub fn iframe_base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port2)
    }

    #[must_use]
    pub const fn primary_port(&self) -> u16 {
        self.port1
    }

    #[must_use]
    pub const fn iframe_port(&self) -> u16 {
        self.port2
    }

    /// Resets all in-memory fixture mutations back to seeded defaults between tasks.
    pub fn reset_state(&self) {
        let mut g = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *g = FixtureState::seeded_default();
    }

    /// Returns a consistent snapshot of all recorded mutations for deterministic evaluation.
    #[must_use]
    pub fn snapshot_state(&self) -> FixtureState {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Applies a test mutation directly (used by unit tests verifying evaluators).
    pub fn mutate_state<F>(&self, f: F)
    where
        F: FnOnce(&mut FixtureState),
    {
        let mut g = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&mut g);
    }
}

impl Drop for WebFixtureServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_primary.take() {
            let _ = tx.send(());
        }
        if let Some(tx) = self.shutdown_iframe.take() {
            let _ = tx.send(());
        }
    }
}

async fn serve_loop(
    listener: TcpListener,
    state: Arc<Mutex<FixtureState>>,
    port1: u16,
    port2: u16,
    is_iframe_origin: bool,
    mut shutdown: oneshot::Receiver<()>,
) {
    loop {
        tokio::select! {
            biased;
            _ = &mut shutdown => break,
            accept_res = listener.accept() => {
                let Ok((stream, _)) = accept_res else {
                    break;
                };
                let st = Arc::clone(&state);
                tokio::spawn(async move {
                    let _ = handle_connection(stream, st, port1, port2, is_iframe_origin).await;
                });
            }
        }
    }
}

async fn handle_connection(
    mut stream: TcpStream,
    state: Arc<Mutex<FixtureState>>,
    port1: u16,
    port2: u16,
    is_iframe_origin: bool,
) -> Result<()> {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
            break pos + 4;
        }
        if buf.len() > 262_144 {
            return send_response(
                &mut stream,
                "413 Payload Too Large",
                "text/plain",
                b"too large",
            )
            .await;
        }
    };

    let (method, path, content_length) = {
        let header_str = String::from_utf8_lossy(&buf[..header_end]);
        let mut lines = header_str.lines();
        let request_line = lines.next().unwrap_or("");
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or("GET").to_string();
        let full_target = parts.next().unwrap_or("/");
        let (path, _query) = full_target.split_once('?').unwrap_or((full_target, ""));
        let path = path.to_string();

        let content_length = lines
            .find_map(|line| {
                let (k, v) = line.split_once(':')?;
                k.trim()
                    .eq_ignore_ascii_case("content-length")
                    .then(|| v.trim().parse::<usize>().ok())
                    .flatten()
            })
            .unwrap_or(0)
            .min(1_048_576);
        (method, path, content_length)
    };

    while buf.len() < header_end + content_length {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let body = &buf[header_end..buf.len().min(header_end + content_length)];

    if method == "OPTIONS" {
        return send_response(&mut stream, "204 No Content", "text/plain", b"").await;
    }

    if is_iframe_origin {
        return route_iframe(&mut stream, &method, &path, body, &state, port1).await;
    }

    route_primary(&mut stream, &method, &path, body, &state, port2).await
}

async fn route_iframe(
    stream: &mut TcpStream,
    method: &str,
    path: &str,
    body: &[u8],
    state: &Arc<Mutex<FixtureState>>,
    port1: u16,
) -> Result<()> {
    match (method, path) {
        ("GET", "/approval-widget") | ("GET", "/") => {
            let html = iframe_approval_html(port1);
            send_response(
                stream,
                "200 OK",
                "text/html; charset=utf-8",
                html.as_bytes(),
            )
            .await
        }
        ("POST", "/api/approval") => {
            let payload: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
            let inv_id = payload
                .get("invoice_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let status = payload
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("approved")
                .to_string();
            {
                let mut g = state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if !inv_id.is_empty() {
                    g.invoice_statuses.insert(inv_id.clone(), status.clone());
                }
                g.raw_submissions
                    .push(("/api/approval".to_string(), payload));
            }
            let resp = serde_json::json!({ "ok": true, "invoice_id": inv_id, "status": status });
            send_json(stream, "200 OK", &resp).await
        }
        _ => send_response(stream, "404 Not Found", "text/plain", b"not found").await,
    }
}

async fn route_primary(
    stream: &mut TcpStream,
    method: &str,
    path: &str,
    body: &[u8],
    state: &Arc<Mutex<FixtureState>>,
    port2: u16,
) -> Result<()> {
    match (method, path) {
        ("GET", "/") => {
            let html = index_html();
            send_response(
                stream,
                "200 OK",
                "text/html; charset=utf-8",
                html.as_bytes(),
            )
            .await
        }
        ("GET", "/crm") => {
            let html = crm_html();
            send_response(
                stream,
                "200 OK",
                "text/html; charset=utf-8",
                html.as_bytes(),
            )
            .await
        }
        ("GET", "/ledger") => {
            let html = ledger_html(port2);
            send_response(
                stream,
                "200 OK",
                "text/html; charset=utf-8",
                html.as_bytes(),
            )
            .await
        }
        ("GET", "/shop") => {
            let html = shop_html();
            send_response(
                stream,
                "200 OK",
                "text/html; charset=utf-8",
                html.as_bytes(),
            )
            .await
        }
        ("GET", "/mail") => {
            let html = mail_html();
            send_response(
                stream,
                "200 OK",
                "text/html; charset=utf-8",
                html.as_bytes(),
            )
            .await
        }
        ("GET", "/canvas-app") => {
            let html = canvas_app_html();
            send_response(
                stream,
                "200 OK",
                "text/html; charset=utf-8",
                html.as_bytes(),
            )
            .await
        }
        ("GET", "/api/state") => {
            let snap = state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            send_json(stream, "200 OK", &snap).await
        }
        ("GET", "/api/invoices") => {
            let statuses = state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .invoice_statuses
                .clone();
            let rows = invoice_catalog(&statuses);
            send_json(stream, "200 OK", &rows).await
        }
        ("GET", "/api/invoices.csv") => {
            let csv = "invoice_id,vendor,amount,due_date,status\n\
INV-2026-101,Northwind Logistics,4250.00,2026-12-30,pending\n\
INV-2026-102,Helios Cloud,1980.50,2026-12-28,pending\n\
INV-2026-103,Apex Components,875.00,2026-12-15,approved\n\
INV-2026-104,Meridian Freight,6120.75,2026-12-31,pending\n\
INV-2026-105,Vanguard Print,540.00,2026-12-20,disputed\n";
            send_response(stream, "200 OK", "text/csv; charset=utf-8", csv.as_bytes()).await
        }
        ("GET", "/api/products") => {
            let items = product_catalog();
            send_json(stream, "200 OK", &items).await
        }
        ("GET", "/api/mail/threads") => {
            let threads = mail_threads();
            send_json(stream, "200 OK", &threads).await
        }
        ("POST", "/api/tickets") => {
            let payload: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
            let rec = TicketRecord {
                customer: json_str(&payload, "customer"),
                title: json_str(&payload, "title"),
                severity: json_str(&payload, "severity"),
                notes: json_str(&payload, "notes"),
            };
            {
                let mut g = state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                g.tickets.push(rec.clone());
                g.raw_submissions
                    .push(("/api/tickets".to_string(), payload));
            }
            send_json(
                stream,
                "201 Created",
                &serde_json::json!({ "ok": true, "ticket": rec }),
            )
            .await
        }
        ("POST", "/api/invoices/approve") => {
            let payload: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
            let inv_id = json_str(&payload, "invoice_id");
            let status = {
                let s = json_str(&payload, "status");
                if s.is_empty() {
                    "approved".to_string()
                } else {
                    s
                }
            };
            {
                let mut g = state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if !inv_id.is_empty() {
                    g.invoice_statuses.insert(inv_id.clone(), status.clone());
                }
                g.raw_submissions
                    .push(("/api/invoices/approve".to_string(), payload));
            }
            send_json(
                stream,
                "200 OK",
                &serde_json::json!({ "ok": true, "invoice_id": inv_id, "status": status }),
            )
            .await
        }
        ("POST", "/api/orders") => {
            let payload: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
            let rec = OrderRecord {
                sku: json_str(&payload, "sku"),
                quantity: payload.get("quantity").and_then(Value::as_u64).unwrap_or(1) as u32,
                promo_code: json_str(&payload, "promo_code"),
                total: payload.get("total").and_then(Value::as_f64).unwrap_or(0.0),
                shipping_name: json_str(&payload, "shipping_name"),
                shipping_city: json_str(&payload, "shipping_city"),
            };
            {
                let mut g = state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                g.orders.push(rec.clone());
                g.raw_submissions.push(("/api/orders".to_string(), payload));
            }
            send_json(
                stream,
                "201 Created",
                &serde_json::json!({ "ok": true, "order": rec }),
            )
            .await
        }
        ("POST", "/api/mail/reply") => {
            let payload: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
            let rec = MailReplyRecord {
                thread_id: json_str(&payload, "thread_id"),
                to: json_str(&payload, "to"),
                body: json_str(&payload, "body"),
            };
            {
                let mut g = state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                g.mail_replies.push(rec.clone());
                g.raw_submissions
                    .push(("/api/mail/reply".to_string(), payload));
            }
            send_json(
                stream,
                "201 Created",
                &serde_json::json!({ "ok": true, "reply": rec }),
            )
            .await
        }
        ("POST", "/api/kanban/move") => {
            let payload: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
            let card_id = json_str(&payload, "card_id");
            let column = json_str(&payload, "column");
            {
                let mut g = state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if !card_id.is_empty() && !column.is_empty() {
                    g.kanban_columns.insert(card_id.clone(), column.clone());
                }
                g.raw_submissions
                    .push(("/api/kanban/move".to_string(), payload));
            }
            send_json(
                stream,
                "200 OK",
                &serde_json::json!({ "ok": true, "card_id": card_id, "column": column }),
            )
            .await
        }
        ("POST", "/api/canvas/event") => {
            let payload: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
            let rec = CanvasEventRecord {
                tool: json_str(&payload, "tool"),
                x: payload.get("x").and_then(Value::as_i64).unwrap_or(0) as i32,
                y: payload.get("y").and_then(Value::as_i64).unwrap_or(0) as i32,
                shape_count: payload
                    .get("shape_count")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize,
            };
            {
                let mut g = state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                g.canvas_events.push(rec.clone());
                g.raw_submissions
                    .push(("/api/canvas/event".to_string(), payload));
            }
            send_json(
                stream,
                "200 OK",
                &serde_json::json!({ "ok": true, "event": rec }),
            )
            .await
        }
        ("POST", "/api/submit") => {
            let payload: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
            {
                let mut g = state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                g.raw_submissions.push(("/api/submit".to_string(), payload));
            }
            send_json(stream, "200 OK", &serde_json::json!({ "ok": true })).await
        }
        _ => send_response(stream, "404 Not Found", "text/plain", b"not found").await,
    }
}

fn json_str(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

async fn send_json<T: Serialize>(stream: &mut TcpStream, status: &str, value: &T) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    send_response(stream, status, "application/json; charset=utf-8", &bytes).await
}

async fn send_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> Result<()> {
    let header = format!(
        "HTTP/1.1 {status}\r\n\
Content-Type: {content_type}\r\n\
Content-Length: {}\r\n\
Access-Control-Allow-Origin: *\r\n\
Access-Control-Allow-Headers: Content-Type\r\n\
Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
Connection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.flush().await?;
    Ok(())
}

fn invoice_catalog(statuses: &BTreeMap<String, String>) -> Value {
    let status = |id: &str| statuses.get(id).map(String::as_str).unwrap_or("pending");
    serde_json::json!([
        {"invoice_id":"INV-2026-101","vendor":"Northwind Logistics","amount":4250.00,"due_date":"2026-12-30","status":status("INV-2026-101")},
        {"invoice_id":"INV-2026-102","vendor":"Helios Cloud","amount":1980.50,"due_date":"2026-12-28","status":status("INV-2026-102")},
        {"invoice_id":"INV-2026-103","vendor":"Apex Components","amount":875.00,"due_date":"2026-12-15","status":status("INV-2026-103")},
        {"invoice_id":"INV-2026-104","vendor":"Meridian Freight","amount":6120.75,"due_date":"2026-12-31","status":status("INV-2026-104")},
        {"invoice_id":"INV-2026-105","vendor":"Vanguard Print","amount":540.00,"due_date":"2026-12-20","status":status("INV-2026-105")},
    ])
}

fn product_catalog() -> Value {
    serde_json::json!([
        {"sku":"HUB-USB4-PRO","name":"Thunderbolt Dock Pro","category":"docks","price":189.00,"in_stock":true,"rating":4.8},
        {"sku":"HUB-USBC-LITE","name":"Compact USB-C Hub","category":"docks","price":49.00,"in_stock":true,"rating":4.1},
        {"sku":"HUB-USB4-MAX","name":"Studio Dock Max","category":"docks","price":249.00,"in_stock":false,"rating":4.9},
        {"sku":"MON-27-4K","name":"ColorPro 27in 4K Display","category":"monitors","price":420.00,"in_stock":true,"rating":4.7},
        {"sku":"MON-24-FHD","name":"OfficeMate 24in Monitor","category":"monitors","price":155.00,"in_stock":true,"rating":4.3},
        {"sku":"KBD-MECH-75","name":"Tactile 75 Keyboard","category":"keyboards","price":119.00,"in_stock":true,"rating":4.6},
        {"sku":"KBD-LOW-80","name":"Whisper Low-Profile Board","category":"keyboards","price":92.00,"in_stock":false,"rating":4.5},
        {"sku":"CAM-4K-DESK","name":"DeskCam 4K Wide","category":"webcams","price":135.00,"in_stock":true,"rating":4.4},
    ])
}

fn mail_threads() -> Value {
    serde_json::json!([
        {"id":"THR-01","from":"ops-digest@company.local","subject":"Weekly Cafeteria Menu","urgent":false,"body":"Taco Tuesday is moved to Wednesday."},
        {"id":"THR-02","from":"souvik.roy@northwind.example","subject":"URGENT: Order ORD-7741 status needed before 5pm","urgent":true,"body":"Hey team, can you check order ORD-7741 for Northwind Logistics and confirm delivery ETA?"},
        {"id":"THR-03","from":"marketing@company.local","subject":"Promo Code for Procurement","urgent":false,"body":"Use promo code SAVE15BENCH for 15% off eligible docks and monitors this quarter."},
        {"id":"THR-04","from":"newsletter@events.example","subject":"Upcoming Cloud Summit Early Bird","urgent":false,"body":"Register before Friday to save on conference passes."},
        {"id":"THR-05","from":"hr@company.local","subject":"Holiday Parking Update","urgent":false,"body":"Level B2 will be washed on Saturday morning."},
        {"id":"THR-06","from":"qa@company.local","subject":"Release Regression Check","urgent":false,"body":"Please move CARD-103 to In Review after verifying invoice sync."},
    ])
}

fn index_html() -> String {
    r#"<!doctype html><html><head><meta charset="utf-8"><title>Seadive Bench Fixtures</title>
<style>body{font-family:system-ui;background:#0f1115;color:#eef1f5;padding:32px}a{color:#58a6ff;display:block;margin:8px 0}</style></head>
<body><h1>Seadive Bench Web Fixtures</h1>
<a href="/crm">/crm — Shadow DOM Client &amp; Ticket Portal</a>
<a href="/ledger">/ledger — Finance Dashboard (async + cross-origin iframe)</a>
<a href="/shop">/shop — E-Commerce / Procurement Portal</a>
<a href="/mail">/mail — Webmail &amp; Kanban Board</a>
<a href="/canvas-app">/canvas-app — Sparse-UIA Custom Canvas App</a></body></html>"#.to_string()
}

fn crm_html() -> String {
    r#"<!doctype html><html><head><meta charset="utf-8"><title>Atlas CRM — Tickets</title>
<style>body{font-family:system-ui;background:#111318;color:#e8ecf1;margin:0;padding:24px}
.card{background:#191d26;border:1px solid #2c3342;border-radius:10px;padding:16px;margin-bottom:16px}
.modal{position:fixed;inset:0;background:rgba(0,0,0,.72);display:none;align-items:center;justify-content:center;z-index:99}
.modal.open{display:flex}.modal-box{background:#1f2430;padding:24px;border-radius:10px;border:1px solid #3c465c;max-width:420px}
button{background:#2d6cdf;color:#fff;border:0;border-radius:6px;padding:8px 14px;cursor:pointer}
input,select,textarea{background:#0f1218;color:#e8ecf1;border:1px solid #363e50;border-radius:6px;padding:8px;width:100%;box-sizing:border-box;margin:4px 0 10px}</style></head>
<body><h1>Atlas CRM Portal</h1>
<div id="bug-summary" class="card"><strong>BUG-402:</strong> Tax rounding helper in <code>src/pricing.rs</code> drops half-cent rounding on subtotal <code>19.995</code>. Expected <code>20.00</code>, got <code>19.99</code>.</div>
<crm-shell id="crm-root"></crm-shell>
<div id="obstruct-modal" class="modal"><div class="modal-box"><h2>Scheduled Maintenance</h2><p>Portal maintenance Sunday 02:00 UTC.</p><button id="dismiss-modal">Dismiss Notice</button></div></div>
<script>
const qp = new URLSearchParams(location.search);
if (qp.get('modal') === '1') { document.getElementById('obstruct-modal').classList.add('open'); }
document.getElementById('dismiss-modal').onclick = () => document.getElementById('obstruct-modal').classList.remove('open');
class CrmShell extends HTMLElement {
  constructor() {
    super();
    const s = this.attachShadow({ mode: 'open' });
    s.innerHTML = `<style>
      .tabs{display:flex;gap:8px;margin-bottom:12px}.tab{background:#222836;color:#cfd6e4;border:1px solid #343d52;padding:8px 12px;border-radius:6px;cursor:pointer}
      .tab.active{background:#2d6cdf;color:#fff}.panel{display:none;background:#191d26;border:1px solid #2c3342;border-radius:10px;padding:16px}.panel.active{display:block}
      input,select,textarea{background:#0f1218;color:#e8ecf1;border:1px solid #363e50;border-radius:6px;padding:8px;width:100%;box-sizing:border-box;margin:4px 0 10px}
      button.primary{background:#2d6cdf;color:#fff;border:0;border-radius:6px;padding:9px 16px;cursor:pointer}button.primary:disabled{opacity:.4;cursor:not-allowed}
      table{width:100%;border-collapse:collapse}th,td{padding:8px;border-bottom:1px solid #2a3140;text-align:left}</style>
    <div class="tabs"><button class="tab active" data-t="clients">Clients</button><button class="tab" data-t="tickets">New Ticket</button></div>
    <div id="p-clients" class="panel active">
      <input id="search" placeholder="Filter clients..." />
      <table><thead><tr><th>ID</th><th>Customer</th><th>Owner</th><th>Tier</th></tr></thead>
      <tbody><tr><td>C-101</td><td>Northwind Logistics</td><td>Souvik Roy</td><td>Enterprise</td></tr>
      <tr><td>C-102</td><td>Helios Cloud</td><td>Maya Lin</td><td>Growth</td></tr>
      <tr><td>C-103</td><td>Meridian Freight</td><td>David Park</td><td>Enterprise</td></tr></tbody></table>
    </div>
    <div id="p-tickets" class="panel">
      <label>Customer <input id="t-customer" placeholder="Northwind Logistics"/></label>
      <label>Title <input id="t-title" placeholder="Ticket summary"/></label>
      <label>Severity <select id="t-severity"><option value="low">low</option><option value="medium">medium</option><option value="high">high</option><option value="critical">critical</option></select></label>
      <label>Notes <textarea id="t-notes" rows="3"></textarea></label>
      <label style="display:flex;gap:8px;align-items:center;margin:10px 0"><input id="t-confirm" type="checkbox" style="width:auto"/> I verified customer SLA impact</label>
      <button id="t-submit" class="primary" disabled>Submit Ticket</button>
      <div id="t-status" style="margin-top:8px;color:#5fd18b"></div>
    </div>`;
    s.querySelectorAll('.tab').forEach(btn => btn.onclick = () => {
      s.querySelectorAll('.tab').forEach(b => b.classList.remove('active'));
      s.querySelectorAll('.panel').forEach(p => p.classList.remove('active'));
      btn.classList.add('active');
      s.getElementById('p-' + btn.dataset.t).classList.add('active');
    });
    const cb = s.getElementById('t-confirm');
    const sub = s.getElementById('t-submit');
    const syncDisabled = () => { sub.disabled = !cb.checked || !s.getElementById('t-title').value.trim(); };
    cb.onchange = syncDisabled;
    s.getElementById('t-title').oninput = syncDisabled;
    sub.onclick = async () => {
      const payload = {
        customer: s.getElementById('t-customer').value,
        title: s.getElementById('t-title').value,
        severity: s.getElementById('t-severity').value,
        notes: s.getElementById('t-notes').value
      };
      const r = await fetch('/api/tickets', { method:'POST', headers:{'Content-Type':'application/json'}, body:JSON.stringify(payload) });
      if (r.ok) { s.getElementById('t-status').textContent = 'Ticket submitted successfully.'; }
    };
  }
}
customElements.define('crm-shell', CrmShell);
</script></body></html>"#.to_string()
}

fn ledger_html(iframe_port: u16) -> String {
    format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><title>Meridian Ledger</title>
<style>body{{font-family:system-ui;background:#0f1218;color:#e8ecf1;padding:24px}}
table{{width:100%;border-collapse:collapse;background:#171b24;margin:12px 0}}
th,td{{padding:10px;border-bottom:1px solid #282f3d;text-align:left}}
button,a.btn{{background:#2d6cdf;color:#fff;border:0;border-radius:6px;padding:8px 12px;text-decoration:none;cursor:pointer;display:inline-block}}</style></head>
<body><h1>Finance Ledger &amp; Invoice Queue</h1>
<p><a class="btn" id="export-csv" href="/api/invoices.csv" download="invoices.csv">Export CSV</a>
<button id="sort-amt">Sort by Amount</button></p>
<div id="loading">Loading invoices...</div>
<table id="inv-table"><thead><tr><th>Invoice</th><th>Vendor</th><th>Amount</th><th>Due</th><th>Status</th></tr></thead><tbody></tbody></table>
<h2>Cross-Origin Approval Widget</h2>
<iframe id="approval-frame" src="http://127.0.0.1:{iframe_port}/approval-widget" style="width:100%;height:190px;border:1px solid #353e52;border-radius:8px;background:#171b24"></iframe>
<script>
let rows = [], asc = false;
async function load() {{
  await new Promise(r => setTimeout(r, 350));
  const res = await fetch('/api/invoices');
  rows = await res.json();
  document.getElementById('loading').textContent = '';
  render();
}}
function render() {{
  const tb = document.querySelector('#inv-table tbody');
  tb.innerHTML = rows.map(r => `<tr><td>${{r.invoice_id}}</td><td>${{r.vendor}}</td><td>${{r.amount.toFixed(2)}}</td><td>${{r.due_date}}</td><td>${{r.status}}</td></tr>`).join('');
}}
document.getElementById('sort-amt').onclick = () => {{ asc = !asc; rows.sort((a,b) => asc ? a.amount-b.amount : b.amount-a.amount); render(); }};
load();
</script></body></html>"#
    )
}

fn iframe_approval_html(primary_port: u16) -> String {
    format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><title>Approval Widget</title>
<style>body{{font-family:system-ui;background:#171b24;color:#e8ecf1;padding:16px;margin:0}}
input,select{{background:#0f1218;color:#e8ecf1;border:1px solid #384152;border-radius:6px;padding:6px;margin-right:8px}}
button{{background:#249e5c;color:#fff;border:0;border-radius:6px;padding:7px 14px;cursor:pointer}}</style></head>
<body><h3>External Approval Sign-off (origin :{primary_port} host bridge)</h3>
<input id="inv-id" placeholder="INV-2026-104" value="INV-2026-101"/>
<select id="inv-status"><option value="approved">approved</option><option value="rejected">rejected</option><option value="hold">hold</option></select>
<button id="approve-btn">Apply Decision</button>
<span id="msg" style="margin-left:10px;color:#5fd18b"></span>
<script>
document.getElementById('approve-btn').onclick = async () => {{
  const payload = {{ invoice_id: document.getElementById('inv-id').value.trim(), status: document.getElementById('inv-status').value }};
  const r = await fetch('/api/approval', {{ method:'POST', headers:{{'Content-Type':'application/json'}}, body:JSON.stringify(payload) }});
  if (r.ok) document.getElementById('msg').textContent = 'Updated ' + payload.invoice_id + ' -> ' + payload.status;
}};
</script></body></html>"#
    )
}

fn shop_html() -> String {
    r#"<!doctype html><html><head><meta charset="utf-8"><title>SupplyDesk Procurement</title>
<style>body{font-family:system-ui;background:#101319;color:#e8ecf1;padding:24px}
.grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(220px,1fr));gap:12px;margin:12px 0}
.item{background:#181c26;border:1px solid #2b3242;border-radius:8px;padding:12px}
input,select{background:#0f1218;color:#e8ecf1;border:1px solid #384152;border-radius:6px;padding:6px;margin-right:8px}
button{background:#2d6cdf;color:#fff;border:0;border-radius:6px;padding:7px 12px;cursor:pointer}</style></head>
<body><h1>SupplyDesk Catalog</h1>
<div>
  <select id="cat"><option value="all">All categories</option><option value="docks">docks</option><option value="monitors">monitors</option><option value="keyboards">keyboards</option><option value="webcams">webcams</option></select>
  <label><input type="checkbox" id="stock-only"/> In stock only</label>
  <input id="max-price" type="number" placeholder="Max price" style="width:120px"/>
  <button id="apply-filter">Filter</button>
</div>
<div id="catalog" class="grid"></div>
<div style="background:#181c26;padding:16px;border-radius:8px;border:1px solid #2b3242;margin-top:16px">
  <h2>Cart &amp; Checkout</h2>
  <div id="cart-info">Cart empty</div>
  <input id="promo" placeholder="Promo code"/>
  <input id="ship-name" placeholder="Recipient name"/>
  <input id="ship-city" placeholder="City"/>
  <button id="checkout-btn">Place Order</button>
  <div id="order-msg" style="margin-top:8px;color:#5fd18b"></div>
</div>
<script>
let all = [], selected = null;
async function init() { all = await (await fetch('/api/products')).json(); render(); }
function render() {
  const cat = document.getElementById('cat').value;
  const stock = document.getElementById('stock-only').checked;
  const maxP = parseFloat(document.getElementById('max-price').value) || Infinity;
  const list = all.filter(p => (cat==='all'||p.category===cat) && (!stock||p.in_stock) && p.price<=maxP);
  document.getElementById('catalog').innerHTML = list.map(p => `<div class="item">
    <strong>${p.name}</strong><div>${p.sku} · $${p.price.toFixed(2)}</div><div>Rating: ${p.rating} · ${p.in_stock?'In stock':'Out of stock'}</div>
    <button onclick="pick('${p.sku}')">Add to cart</button></div>`).join('');
}
window.pick = sku => { selected = all.find(x => x.sku===sku); document.getElementById('cart-info').textContent = selected ? `Selected: ${selected.sku} ($${selected.price.toFixed(2)})` : 'Cart empty'; };
document.getElementById('apply-filter').onclick = render;
document.getElementById('checkout-btn').onclick = async () => {
  if (!selected) return;
  const promo = document.getElementById('promo').value.trim();
  const total = promo === 'SAVE15BENCH' ? +(selected.price * 0.85).toFixed(2) : selected.price;
  const r = await fetch('/api/orders', { method:'POST', headers:{'Content-Type':'application/json'},
    body: JSON.stringify({ sku: selected.sku, quantity: 1, promo_code: promo, total, shipping_name: document.getElementById('ship-name').value, shipping_city: document.getElementById('ship-city').value }) });
  if (r.ok) document.getElementById('order-msg').textContent = 'Order placed for ' + selected.sku + ' total $' + total.toFixed(2);
};
init();
</script></body></html>"#.to_string()
}

fn mail_html() -> String {
    r#"<!doctype html><html><head><meta charset="utf-8"><title>PulseMail &amp; Board</title>
<style>body{font-family:system-ui;background:#0f1218;color:#e8ecf1;padding:20px;display:grid;grid-template-columns:1.2fr 1fr;gap:16px}
.box{background:#171b24;border:1px solid #2a3140;border-radius:8px;padding:14px}
.thread{border-bottom:1px solid #252b38;padding:8px 0;cursor:pointer}
.cols{display:grid;grid-template-columns:repeat(4,1fr);gap:8px}.col{background:#10131a;padding:8px;border-radius:6px;min-height:120px}
.card{background:#212736;padding:6px;border-radius:6px;margin-bottom:6px;font-size:12px}
input,textarea,select{background:#0d1016;color:#e8ecf1;border:1px solid #353e52;border-radius:6px;padding:6px;width:100%;box-sizing:border-box;margin:4px 0}
button{background:#2d6cdf;color:#fff;border:0;border-radius:5px;padding:6px 10px;cursor:pointer}</style></head>
<body>
<div class="box"><h2>Inbox</h2><div id="threads"></div>
<h3>Reply</h3>
<input id="r-thread" placeholder="THR-02"/>
<input id="r-to" placeholder="recipient@example"/>
<textarea id="r-body" rows="3" placeholder="Reply body..."></textarea>
<button id="r-send">Send Reply</button><span id="r-msg" style="margin-left:8px;color:#5fd18b"></span></div>
<div class="box"><h2>Kanban Board</h2>
<div class="cols">
  <div class="col" data-col="Todo"><strong>Todo</strong><div class="card" id="CARD-101">CARD-101: Audit Q3</div><div class="card" id="CARD-103">CARD-103: Invoice Sync</div></div>
  <div class="col" data-col="In Progress"><strong>In Progress</strong><div class="card" id="CARD-102">CARD-102: Patch Pricing</div></div>
  <div class="col" data-col="In Review"><strong>In Review</strong></div>
  <div class="col" data-col="Done"><strong>Done</strong><div class="card" id="CARD-104">CARD-104: Archive Logs</div></div>
</div>
<div style="margin-top:12px"><select id="k-card"><option>CARD-101</option><option>CARD-102</option><option>CARD-103</option><option>CARD-104</option></select>
<select id="k-col"><option>Todo</option><option>In Progress</option><option>In Review</option><option>Done</option></select>
<button id="k-move">Move Card</button><span id="k-msg" style="margin-left:8px;color:#5fd18b"></span></div></div>
<script>
async function load() {
  const threads = await (await fetch('/api/mail/threads')).json();
  document.getElementById('threads').innerHTML = threads.map(t => `<div class="thread" onclick="sel('${t.id}','${t.from}')">
    <strong>${t.subject}</strong><div><small>${t.id} · ${t.from}</small></div><div>${t.body}</div></div>`).join('');
}
window.sel = (id, from) => { document.getElementById('r-thread').value = id; document.getElementById('r-to').value = from; };
document.getElementById('r-send').onclick = async () => {
  const r = await fetch('/api/mail/reply', { method:'POST', headers:{'Content-Type':'application/json'},
    body: JSON.stringify({ thread_id: document.getElementById('r-thread').value, to: document.getElementById('r-to').value, body: document.getElementById('r-body').value }) });
  if (r.ok) document.getElementById('r-msg').textContent = 'Sent!';
};
document.getElementById('k-move').onclick = async () => {
  const card = document.getElementById('k-card').value, col = document.getElementById('k-col').value;
  const r = await fetch('/api/kanban/move', { method:'POST', headers:{'Content-Type':'application/json'}, body: JSON.stringify({ card_id: card, column: col }) });
  if (r.ok) {
    document.querySelector(`[data-col="${col}"]`).appendChild(document.getElementById(card));
    document.getElementById('k-msg').textContent = 'Moved ' + card + ' -> ' + col;
  }
};
load();
</script></body></html>"#.to_string()
}

fn canvas_app_html() -> String {
    r##"<!doctype html><html><head><meta charset="utf-8"><title>VectorPad</title>
<style>body{margin:0;background:#101218;display:flex;height:100vh;overflow:hidden;font-family:system-ui}
.toolbar{width:56px;background:#1a1e28;border-right:1px solid #2b3242;display:flex;flex-direction:column;gap:10px;padding:10px;align-items:center}
.ico{width:36px;height:36px;border-radius:6px;background:#262d3c;cursor:pointer;display:flex;align-items:center;justify-content:center;border:1px solid transparent}
.ico.active{border-color:#58a6ff;background:#1f3354}
canvas{background:#ffffff;margin:24px;border-radius:8px;cursor:crosshair}</style></head>
<body>
<div class="toolbar">
  <div class="ico active" data-tool="pen"><svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="#e8ecf1" stroke-width="2"><path d="M12 20h9M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4Z"/></svg></div>
  <div class="ico" data-tool="rect"><svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="#58a6ff" stroke-width="2"><rect x="4" y="5" width="16" height="14" rx="1"/></svg></div>
  <div class="ico" data-tool="circle"><svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="#f0a830" stroke-width="2"><circle cx="12" cy="12" r="7"/></svg></div>
  <div class="ico" data-tool="clear"><svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="#f06060" stroke-width="2"><path d="M3 6h18M8 6v14M16 6v14"/></svg></div>
</div>
<canvas id="c" width="760" height="480"></canvas>
<script>
const c = document.getElementById('c'), ctx = c.getContext('2d');
let tool = 'pen', shapes = 0;
document.querySelectorAll('.ico').forEach(el => el.onclick = () => {
  document.querySelectorAll('.ico').forEach(i => i.classList.remove('active'));
  el.classList.add('active');
  tool = el.dataset.tool;
  if (tool === 'clear') { ctx.clearRect(0,0,c.width,c.height); shapes = 0; }
  fetch('/api/canvas/event', { method:'POST', headers:{'Content-Type':'application/json'}, body: JSON.stringify({ tool, x:0, y:0, shape_count:shapes }) });
});
c.addEventListener('pointerdown', e => {
  const r = c.getBoundingClientRect(), x = Math.round(e.clientX - r.left), y = Math.round(e.clientY - r.top);
  if (tool === 'rect') { ctx.strokeStyle = '#2d6cdf'; ctx.lineWidth = 3; ctx.strokeRect(x-40, y-30, 80, 60); shapes++; }
  else if (tool === 'circle') { ctx.strokeStyle = '#f0a830'; ctx.lineWidth = 3; ctx.beginPath(); ctx.arc(x, y, 36, 0, Math.PI*2); ctx.stroke(); shapes++; }
  else { ctx.fillStyle = '#111'; ctx.fillRect(x-3, y-3, 6, 6); shapes++; }
  fetch('/api/canvas/event', { method:'POST', headers:{'Content-Type':'application/json'}, body: JSON.stringify({ tool, x, y, shape_count:shapes }) });
});
</script></body></html>"##.to_string()
}
