//! The HA adapter: the few Home Assistant endpoints the Shelly Wall Display's
//! native app calls before it shows the page. Nothing else uses this code.
//!
//! Firmware 2.6.2 only ever called `POST /auth/login_flow`; the other two are
//! kept in case a firmware or a native prompt completes the flow. No token is
//! ever checked: the LAN allowlist is the gate.

use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::Path;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use serde_json::{Value, json};
use tracing::{debug, trace};

use crate::app::App;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/auth/login_flow", post(login_flow))
        .route("/auth/login_flow/{flow_id}", post(login_flow_step))
        .route("/auth/token", post(token))
}

fn random_hex() -> String {
    let mut b = [0u8; 16];
    if getrandom::fill(&mut b).is_err() {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        b = t.to_le_bytes();
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The body as JSON whatever the `Content-Type` (the app sends `text/plain`).
fn lenient_json(body: &[u8]) -> Value {
    serde_json::from_slice(body).unwrap_or(Value::Null)
}

/// JSON with a fixed `Content-Length` (never chunked).
fn json_response(v: Value) -> Response {
    ([("content-type", "application/json")], v.to_string()).into_response()
}

async fn login_flow(body: Bytes) -> Response {
    let req = lenient_json(&body);
    trace!(target: "hadrs::adapter", "login_flow body={req}");
    debug!(target: "hadrs::adapter", "login_flow client_id={}", req["client_id"]);
    json_response(json!({
        "type": "form",
        "flow_id": random_hex(),
        "handler": ["homeassistant", null],
        "step_id": "init",
        "data_schema": [
            {"type": "string", "name": "username", "required": true},
            {"type": "string", "name": "password", "required": true}
        ],
        "errors": {},
        "description_placeholders": null,
        "last_step": null,
        "preview": null
    }))
}

async fn login_flow_step(Path(flow_id): Path<String>, body: Bytes) -> Response {
    // Credentials are accepted unread; never log them.
    let _ = body;
    debug!(target: "hadrs::adapter", "login_flow step {flow_id}");
    json_response(json!({
        "type": "create_entry",
        "flow_id": flow_id,
        "handler": ["homeassistant", null],
        "result": random_hex(),
        "description": null,
        "description_placeholders": null,
        "version": 1,
        "minor_version": 1,
        "title": "hadrs"
    }))
}

async fn token(_body: Bytes) -> Response {
    debug!(target: "hadrs::adapter", "token");
    json_response(json!({
        "access_token": "hadrs-not-checked",
        "token_type": "Bearer",
        "expires_in": 1800,
        "refresh_token": "hadrs-not-checked"
    }))
}
