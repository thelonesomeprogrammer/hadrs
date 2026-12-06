#![allow(dead_code)]

use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, Response};
use http_body_util::BodyExt;
use tower::ServiceExt;

use hadrs::app::{self, App, Handoff};
use hadrs::config::{self, Config};
use hadrs::state::Cache;

pub const SECRET: &str = "s3cret-proxy";
pub const EXAMPLE: &str = include_str!("../../examples/hadrs.toml");
pub const PROXY: &str = "172.20.0.5:40000";
pub const SHELLY: &str = "192.168.1.110";

pub fn env(k: &str) -> Option<String> {
    match k {
        "HADRS_PROXY_SECRET" => Some(SECRET.into()),
        "HA_TOKEN" => Some("ha-token".into()),
        "MQTT_USER" => Some("u".into()),
        "MQTT_PASS" => Some("p".into()),
        _ => None,
    }
}

pub fn cfg(src: &str) -> Config {
    config::parse(src, "test.toml", &env).unwrap_or_else(|e| panic!("{e}"))
}

pub struct T {
    pub app: Arc<App>,
    pub router: Router,
}

pub fn setup_with(src: &str, handoff: Handoff, cache: Arc<Cache>) -> T {
    let app = App::new(cfg(src), cache, handoff);
    T {
        router: app::router(app.clone()),
        app,
    }
}

pub fn setup() -> T {
    let cache = Arc::new(Cache::new());
    setup_with(EXAMPLE, Handoff::default(), cache)
}

/// A request as the proxy sends it on the LAN HTTP entry for the Shelly.
pub fn lan(method: &str, uri: &str) -> axum::http::request::Builder {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "hadrs.lan")
        .header("x-hadrs-proxy-secret", SECRET)
        .header("x-hadrs-entry", "lan-http")
        .header("x-forwarded-for", SHELLY)
        .header("origin", "http://hadrs.lan")
}

/// A request on the HTTPS entry with a forward-auth user.
pub fn https(method: &str, uri: &str) -> axum::http::request::Builder {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "dash.example.com")
        .header("x-hadrs-proxy-secret", SECRET)
        .header("x-hadrs-entry", "https")
        .header("x-forwarded-for", "10.9.8.7")
        .header("remote-user", "alice")
        .header("origin", "https://dash.example.com")
}

pub async fn send_from(
    r: &Router,
    peer: &str,
    req: axum::http::request::Builder,
    body: impl Into<Body>,
) -> (Response<()>, Vec<u8>) {
    let mut req = req.body(body.into()).unwrap();
    req.extensions_mut()
        .insert(ConnectInfo(peer.parse::<SocketAddr>().unwrap()));
    let res = r.clone().oneshot(req).await.unwrap();
    let (parts, b) = res.into_parts();
    let bytes = b.collect().await.unwrap().to_bytes().to_vec();
    (Response::from_parts(parts, ()), bytes)
}

pub async fn send(
    r: &Router,
    req: axum::http::request::Builder,
    body: impl Into<Body>,
) -> (Response<()>, Vec<u8>) {
    send_from(r, PROXY, req, body).await
}

pub fn gunzip(b: &[u8]) -> String {
    use std::io::Read;
    let mut s = String::new();
    flate2::read::GzDecoder::new(b)
        .read_to_string(&mut s)
        .unwrap();
    s
}
