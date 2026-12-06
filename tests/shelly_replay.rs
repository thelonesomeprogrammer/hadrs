//! The Shelly Wall Display session as seen on firmware 2.6.2, replayed over a
//! real socket: one keep-alive connection for the WebView, a separate one for
//! the native app. Checks every response has a fixed Content-Length.

mod common;
use common::*;

use std::net::SocketAddr;
use std::sync::Arc;

use hadrs::app::{self, App, Handoff};
use hadrs::state::Cache;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

struct Resp {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Resp {
    fn h(&self, n: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(n))
            .map(|(_, v)| v.as_str())
    }
}

/// Send one request on a kept-alive connection and read one response.
async fn roundtrip(c: &mut BufReader<TcpStream>, req: &str, body: &[u8]) -> Resp {
    let mut head = req.replace('\n', "\r\n");
    head.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
    c.get_mut().write_all(head.as_bytes()).await.unwrap();
    c.get_mut().write_all(body).await.unwrap();
    let mut line = String::new();
    c.read_line(&mut line).await.unwrap();
    let status: u16 = line.split(' ').nth(1).unwrap().parse().unwrap();
    let mut headers = Vec::new();
    loop {
        let mut l = String::new();
        c.read_line(&mut l).await.unwrap();
        let l = l.trim_end();
        if l.is_empty() {
            break;
        }
        let (k, v) = l.split_once(':').unwrap();
        headers.push((k.trim().to_string(), v.trim().to_string()));
    }
    let r = Resp {
        status,
        headers,
        body: vec![],
    };
    assert!(r.h("transfer-encoding").is_none(), "never chunked: {req}");
    let len: usize = match r.h("content-length") {
        Some(v) => v.parse().unwrap(),
        None => {
            assert!(
                status == 204 || status == 304,
                "Content-Length missing on {status} for {req}"
            );
            0
        }
    };
    let mut body = vec![0; len];
    c.read_exact(&mut body).await.unwrap();
    Resp { body, ..r }
}

fn proxied(method: &str, path: &str, extra: &str) -> String {
    format!(
        "{method} {path} HTTP/1.1\nHost: hadrs.lan\nX-Hadrs-Proxy-Secret: {SECRET}\nX-Hadrs-Entry: lan-http\nX-Forwarded-For: {SHELLY}\n{extra}"
    )
}

const WEBVIEW: &str = "User-Agent: ShellyStargate/2.6.2-06f6da23;SAWD-0A1XX10EU1\nX-Requested-With: cloud.shelly.stargate\nAccept-Encoding: gzip, deflate\n";

#[tokio::test]
async fn replay_session() {
    let cache = Arc::new(Cache::new());
    cache.set_mqtt_up(true);
    cache.set_ha_up(true);
    let (tx, _ha_rx) = tokio::sync::mpsc::channel(8);
    // The test connects from loopback, so trust it as the "proxy".
    let src = EXAMPLE.replace(
        "trusted = [\"172.20.0.0/16\"]",
        "trusted = [\"127.0.0.1/32\"]",
    );
    let router = app::router(App::new(
        cfg(&src),
        cache.clone(),
        Handoff {
            ha: Some(tx),
            mqtt: None,
        },
    ));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(
            l,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap()
    });

    // 1. Native app: login_flow with JSON sent as text/plain.
    let mut native = BufReader::new(TcpStream::connect(addr).await.unwrap());
    let body = br#"{"client_id":"http://hadrs.lan/","handler":["homeassistant",null],"redirect_uri":"http://hadrs.lan/?auth_callback=1&wall_display=1"}"#;
    let r = roundtrip(
        &mut native,
        &proxied(
            "POST",
            "/auth/login_flow",
            "User-Agent: okhttp/4.12.0\nContent-Type: text/plain; charset=utf-8\n",
        ),
        body,
    )
    .await;
    assert_eq!(r.status, 200);
    let j: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
    assert_eq!(j["type"], "form");
    assert_eq!(j["step_id"], "init");
    assert_eq!(j["data_schema"][0]["name"], "username");
    let flow = j["flow_id"].as_str().unwrap().to_string();
    // The steps the app never sent on 2.6.2 still answer.
    let r = roundtrip(
        &mut native,
        &proxied(
            "POST",
            &format!("/auth/login_flow/{flow}"),
            "Content-Type: application/json\n",
        ),
        br#"{"username":"x","password":"y","client_id":"http://hadrs.lan/"}"#,
    )
    .await;
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&r.body).unwrap()["type"],
        "create_entry"
    );
    let r = roundtrip(
        &mut native,
        &proxied(
            "POST",
            "/auth/token",
            "Content-Type: application/x-www-form-urlencoded\n",
        ),
        b"grant_type=authorization_code&code=abc",
    )
    .await;
    assert!(
        serde_json::from_slice::<serde_json::Value>(&r.body).unwrap()["access_token"].is_string()
    );

    // 2. WebView: one keep-alive connection for everything.
    let mut wv = BufReader::new(TcpStream::connect(addr).await.unwrap());
    for _ in 0..3 {
        let r = roundtrip(&mut wv, &proxied("GET", "/", WEBVIEW), b"").await;
        assert_eq!(r.status, 200);
        assert_eq!(r.h("content-encoding"), Some("gzip"));
        let html = gunzip(&r.body);
        assert!(html.contains("<script>"), "T1 page for the Shelly");
        assert!(
            html.contains("touch-action:pan-y"),
            "no horizontal gestures"
        );
        assert!(r.body.len() < 15 * 1024, "page is {} B gzip", r.body.len());
    }
    let r = roundtrip(&mut wv, &proxied("GET", "/favicon.ico", WEBVIEW), b"").await;
    assert_eq!(r.status, 200);
    assert_eq!(&r.body[..4], &[0, 0, 1, 0]);

    // Polls with ETag.
    let r = roundtrip(&mut wv, &proxied("GET", "/?frag=1", WEBVIEW), b"").await;
    assert_eq!(r.status, 200);
    let etag = r.h("etag").unwrap().to_string();
    let r = roundtrip(
        &mut wv,
        &proxied(
            "GET",
            "/?frag=1",
            &format!("{WEBVIEW}If-None-Match: {etag}\n"),
        ),
        b"",
    )
    .await;
    assert_eq!(r.status, 304);

    // Tap: act → frag → perf, all on the same connection.
    let tap = format!(
        "{WEBVIEW}X-Hadrs-Fetch: 1\nOrigin: http://hadrs.lan\nReferer: http://hadrs.lan/\nContent-Type: application/x-www-form-urlencoded\n"
    );
    let r = roundtrip(
        &mut wv,
        &proxied("POST", "/act/kitchen_dimmer", &tap),
        b"value=20",
    )
    .await;
    assert_eq!(r.status, 204);
    let r = roundtrip(&mut wv, &proxied("GET", "/?frag=1", WEBVIEW), b"").await;
    assert_eq!(r.status, 200);
    let r = roundtrip(
        &mut wv,
        &proxied(
            "POST",
            "/perf",
            "Origin: http://hadrs.lan\nContent-Type: text/plain\n",
        ),
        br#"{"tap_ms":67}"#,
    )
    .await;
    assert_eq!(r.status, 204);

    // Endpoints the 2.6.2 firmware never asked for stay 404.
    for p in [
        "/manifest.json",
        "/api/",
        "/api/config",
        "/auth/providers",
        "/api/websocket",
    ] {
        assert_eq!(
            roundtrip(&mut wv, &proxied("GET", p, WEBVIEW), b"")
                .await
                .status,
            404,
            "{p}"
        );
    }
}
