//! Hand-off against a mock HA WebSocket server and an in-process MQTT broker.

mod common;
use common::*;

use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use hadrs::app::Handoff;
use hadrs::state::Cache;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Mock HA: does auth, answers the registry and the subscription, sends the
/// initial state, then forwards every later message to `out`.
async fn mock_ha() -> (
    String,
    mpsc::UnboundedReceiver<Value>,
    mpsc::UnboundedSender<Value>,
) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let (out_tx, out_rx) = mpsc::unbounded_channel();
    let (push_tx, mut push_rx) = mpsc::unbounded_channel::<Value>();
    tokio::spawn(async move {
        let (s, _) = l.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(s).await.unwrap();
        let send = |v: Value| Message::text(v.to_string());
        ws.send(send(
            json!({"type": "auth_required", "ha_version": "2026.12.0"}),
        ))
        .await
        .unwrap();
        let mut sub_id = 0;
        loop {
            tokio::select! {
                m = ws.next() => {
                    let Some(Ok(Message::Text(t))) = m else { return };
                    let v: Value = serde_json::from_str(&t).unwrap();
                    match v["type"].as_str().unwrap() {
                        "auth" => {
                            assert_eq!(v["access_token"], "ha-token");
                            ws.send(send(json!({"type": "auth_ok", "ha_version": "2026.12.0"}))).await.unwrap();
                        }
                        "config/entity_registry/list_for_display" => {
                            ws.send(send(json!({"id": v["id"], "type": "result", "success": true,
                                "result": {"entities": [{"ei": "sensor.power", "dp": 1}, {"ei": "light.kitchen"}]}}))).await.unwrap();
                        }
                        "subscribe_entities" => {
                            sub_id = v["id"].as_u64().unwrap();
                            let ids = v["entity_ids"].clone();
                            ws.send(send(json!({"id": sub_id, "type": "result", "success": true, "result": null}))).await.unwrap();
                            ws.send(send(json!({"id": sub_id, "type": "event", "event": {"a": {
                                "light.kitchen": {"s": "on", "a": {"brightness": 128, "friendly_name": "K"}, "c": "x", "lc": 1.0},
                                "sensor.power": {"s": "123.456", "a": {"unit_of_measurement": "W"}, "c": "x", "lc": 1.0}
                            }}}))).await.unwrap();
                            out_tx.send(json!({"subscribed": ids})).unwrap();
                        }
                        _ => {
                            ws.send(send(json!({"id": v["id"], "type": "result", "success": true, "result": {}}))).await.unwrap();
                            out_tx.send(v).unwrap();
                        }
                    }
                }
                p = push_rx.recv() => {
                    let Some(ev) = p else { return };
                    ws.send(send(json!({"id": sub_id, "type": "event", "event": ev}))).await.unwrap();
                }
            }
        }
    });
    (url, out_rx, push_tx)
}

fn start_broker(port: u16) {
    let cfg = format!(
        r#"
id = 0
[router]
max_connections = 100
max_outgoing_packet_count = 200
max_segment_size = 104857600
max_segment_count = 10
[v4.1]
name = "v4-1"
listen = "127.0.0.1:{port}"
next_connection_delay_ms = 1
[v4.1.connections]
connection_timeout_ms = 60000
max_payload_size = 20480
max_inflight_count = 100
"#
    );
    let cfg: rumqttd::Config = toml::from_str(&cfg).unwrap();
    std::thread::spawn(move || {
        let mut b = rumqttd::Broker::new(cfg);
        b.start().unwrap();
    });
}

async fn wait_for(mut f: impl FnMut() -> bool) {
    for _ in 0..200 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("timed out");
}

const HA_CFG: &str = r#"
[server]
public_host = "dash.example.com"
lan_host = "hadrs.lan"
[proxy]
trusted = ["172.20.0.0/16"]
secret_env = "HADRS_PROXY_SECRET"
[ha]
url = "__URL__"
token_env = "HA_TOKEN"
[allowlist]
"192.168.1.110/32" = { name = "panel" }
[[device]]
name = "panel"
tier = "T1"
[[widget]]
id = "dimmer"
kind = "slider"
label = "Kitchen"
min = 0
max = 100
step = 10
ha = { entity = "light.kitchen", service = "light.turn_on", data = { brightness_pct = "{value}", transition = 0 }, attribute = "brightness", scale = [0, 255], unit = "%" }
[[widget]]
id = "lamp"
kind = "toggle"
label = "Lamp"
ha = { entity = "light.kitchen", service = "homeassistant.toggle" }
[[widget]]
id = "movie"
kind = "button"
label = "Movie"
ha = { service = "scene.turn_on", data = { entity_id = "scene.movie" } }
[[widget]]
id = "power"
kind = "sensor"
label = "Power"
ha = { entity = "sensor.power" }
"#;

#[tokio::test]
async fn ha_handoff() {
    let (url, mut out, push) = mock_ha().await;
    let cache = Arc::new(Cache::new());
    let c = cfg(&HA_CFG.replace("__URL__", &url));
    let tx = hadrs::ha::spawn(c.ha.clone().unwrap(), c.ha_entities(), cache.clone());
    let t = setup_with(
        &HA_CFG.replace("__URL__", &url),
        Handoff {
            ha: Some(tx),
            mqtt: None,
        },
        cache.clone(),
    );

    let sub = tokio::time::timeout(Duration::from_secs(5), out.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(sub["subscribed"], json!(["light.kitchen", "sensor.power"]));
    wait_for(|| cache.ha_up()).await;

    // Rendered from the cache: precision from the registry, scaled slider.
    let (_, f) = send(&t.router, lan("GET", "/?frag=1"), "").await;
    let f = String::from_utf8(f).unwrap();
    assert!(f.contains("123.5 W"), "{f}");
    assert!(f.contains(">50%<"), "{f}");
    assert!(f.contains("value=\"40\"") && f.contains("value=\"60\""));

    // Each widget kind sends exactly one call_service, 204 without waiting.
    let fetch = |u: &str| {
        lan("POST", u)
            .header("x-hadrs-fetch", "1")
            .header("content-type", "application/x-www-form-urlencoded")
    };
    let (r, _) = send(&t.router, fetch("/act/dimmer"), "value=60").await;
    assert_eq!(r.status(), 204);
    let m = out.recv().await.unwrap();
    assert_eq!(m["type"], "call_service");
    assert_eq!(
        (m["domain"].as_str(), m["service"].as_str()),
        (Some("light"), Some("turn_on"))
    );
    assert_eq!(
        m["service_data"],
        json!({"brightness_pct": 60, "transition": 0})
    );
    assert_eq!(m["target"], json!({"entity_id": "light.kitchen"}));

    let (r, _) = send(&t.router, fetch("/act/lamp"), "").await;
    assert_eq!(r.status(), 204);
    let m = out.recv().await.unwrap();
    assert_eq!(
        (m["domain"].as_str(), m["service"].as_str()),
        (Some("homeassistant"), Some("toggle"))
    );
    assert!(m.get("service_data").is_none());

    let (r, _) = send(&t.router, fetch("/act/movie"), "").await;
    assert_eq!(r.status(), 204);
    let m = out.recv().await.unwrap();
    assert_eq!(m["service_data"], json!({"entity_id": "scene.movie"}));
    assert!(m.get("target").is_none());

    // 400 and nothing sent.
    for (u, b) in [
        ("/act/dimmer", "value=55"),
        ("/act/dimmer", "value=200"),
        ("/act/dimmer", ""),
        ("/act/dimmer", "value=abc"),
        ("/act/nope", ""),
        ("/act/power", ""),
    ] {
        let (r, _) = send(&t.router, fetch(u), b).await;
        assert_eq!(r.status(), 400, "{u} {b}");
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(out.try_recv().is_err(), "nothing sent for refused taps");

    // A diff from HA updates the tile.
    push.send(json!({"c": {"light.kitchen": {"+": {"s": "off"}, "-": {"a": ["brightness"]}}}}))
        .unwrap();
    wait_for(|| cache.ha("light.kitchen").is_some_and(|e| e.state == "off")).await;
    let (_, f) = send(&t.router, lan("GET", "/?frag=1"), "").await;
    let f = String::from_utf8(f).unwrap();
    assert!(f.contains("class=\"t off\""), "{f}");

    // Back end gone: 503 at once, tile offline.
    drop(push);
    wait_for(|| !cache.ha_up()).await;
    let start = std::time::Instant::now();
    let (r, _) = send(&t.router, fetch("/act/lamp"), "").await;
    assert_eq!(r.status(), 503);
    assert!(start.elapsed() < Duration::from_millis(50));
    let (_, f) = send(&t.router, lan("GET", "/?frag=1"), "").await;
    assert!(String::from_utf8(f).unwrap().contains("t offline"));
}

#[tokio::test]
async fn mqtt_handoff() {
    let port = free_port();
    start_broker(port);
    // A retained state message is in the broker before hadrs starts.
    let (pubc, mut pel) =
        rumqttc::AsyncClient::new(rumqttc::MqttOptions::new("seed", "127.0.0.1", port), 10);
    tokio::spawn(async move {
        loop {
            if pel.poll().await.is_err() {
                tokio::time::sleep(Duration::from_millis(50)).await
            }
        }
    });
    pubc.publish(
        "zigbee2mqtt/hall_lamp",
        rumqttc::QoS::AtLeastOnce,
        true,
        r#"{"state":"OFF","linkquality":90}"#,
    )
    .await
    .unwrap();

    // A watcher that records every command publish.
    let (watch, mut wel) =
        rumqttc::AsyncClient::new(rumqttc::MqttOptions::new("watch", "127.0.0.1", port), 10);
    watch
        .subscribe("zigbee2mqtt/hall_lamp/set", rumqttc::QoS::AtMostOnce)
        .await
        .unwrap();
    watch
        .subscribe("garage/door/cmd", rumqttc::QoS::AtLeastOnce)
        .await
        .unwrap();
    let (seen_tx, mut seen) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        loop {
            match wel.poll().await {
                Ok(rumqttc::Event::Incoming(rumqttc::Packet::Publish(p))) => {
                    seen_tx
                        .send((
                            p.topic.clone(),
                            String::from_utf8_lossy(&p.payload).to_string(),
                            p.qos,
                            p.retain,
                        ))
                        .unwrap();
                }
                Ok(_) => {}
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        }
    });

    let src = EXAMPLE.replace(
        "host = \"mosquitto\"\nport = 1883",
        &format!("host = \"127.0.0.1\"\nport = {port}"),
    );
    let c = cfg(&src);
    let cache = Arc::new(Cache::new());
    let client = hadrs::mqtt::spawn(
        c.mqtt.clone().unwrap(),
        c.mqtt_state_topics(),
        cache.clone(),
    );
    let t = setup_with(
        &src,
        Handoff {
            ha: None,
            mqtt: Some(client),
        },
        cache.clone(),
    );

    // Retained state fills the cache.
    wait_for(|| cache.mqtt("zigbee2mqtt/hall_lamp").is_some()).await;
    tokio::time::sleep(Duration::from_millis(200)).await; // let the watcher's SUBACK land

    let fetch = |u: &str| lan("POST", u).header("x-hadrs-fetch", "1");
    let (r, _) = send(&t.router, fetch("/act/hall_lamp"), "").await;
    assert_eq!(r.status(), 204);
    let m = tokio::time::timeout(Duration::from_secs(5), seen.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (m.0.as_str(), m.1.as_str()),
        ("zigbee2mqtt/hall_lamp/set", "ON")
    );

    let (r, _) = send(&t.router, fetch("/act/garage_door"), "").await;
    assert_eq!(r.status(), 204);
    let m = tokio::time::timeout(Duration::from_secs(5), seen.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!((m.0.as_str(), m.1.as_str()), ("garage/door/cmd", "toggle"));
    assert_eq!(m.2, rumqttc::QoS::AtLeastOnce);

    // Sensor takes no action.
    let (r, _) = send(&t.router, fetch("/act/outdoor_temp"), "").await;
    assert_eq!(r.status(), 400);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(seen.try_recv().is_err(), "exactly one message per tap");

    // A state change shows up.
    pubc.publish(
        "zigbee2mqtt/hall_lamp",
        rumqttc::QoS::AtLeastOnce,
        true,
        r#"{"state":"ON"}"#,
    )
    .await
    .unwrap();
    wait_for(|| {
        cache
            .mqtt("zigbee2mqtt/hall_lamp")
            .is_some_and(|v| v.raw.contains("ON"))
    })
    .await;
    let (_, f) = send(&t.router, lan("GET", "/?frag=1"), "").await;
    assert!(String::from_utf8(f).unwrap().contains("class=\"t on\""));
}
