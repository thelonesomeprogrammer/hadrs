//! Fake back ends for trying hadrs without a real Home Assistant or broker.
//!
//! `cargo run --example dev_backends` starts:
//! - a fake HA WebSocket on 127.0.0.1:18123 that applies `light.turn_on`,
//!   `homeassistant.toggle` and `scene.turn_on` to its own state and sends
//!   `subscribe_entities` diffs back, and
//! - an MQTT broker on 127.0.0.1:11883 with a fake Zigbee2MQTT lamp that
//!   echoes `.../set` back as state (after `DEV_LAMP_DELAY_MS`, default 0,
//!   to act like a real Zigbee lamp).
//!
//! Then run hadrs with `examples/dev.toml` (see the README).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use tokio_tungstenite::tungstenite::Message;

type Entities = Arc<Mutex<HashMap<String, Value>>>;

#[tokio::main]
async fn main() {
    start_broker();
    tokio::spawn(fake_z2m());
    let ents: Entities = Arc::new(Mutex::new(HashMap::from([
        (
            "light.kitchen".to_string(),
            json!({"s": "on", "a": {"brightness": 128, "friendly_name": "Kitchen"}}),
        ),
        (
            "sensor.power".to_string(),
            json!({"s": "412.37", "a": {"unit_of_measurement": "W"}}),
        ),
        (
            "scene.movie".to_string(),
            json!({"s": "2026-12-06T12:00:00", "a": {}}),
        ),
    ])));
    let (diffs, _) = broadcast::channel::<Value>(64);
    // A power reading that changes every few seconds.
    {
        let (ents, diffs) = (ents.clone(), diffs.clone());
        tokio::spawn(async move {
            let mut w = 400.0f64;
            loop {
                tokio::time::sleep(Duration::from_secs(3)).await;
                w = (w + 37.3) % 900.0 + 100.0;
                let s = format!("{w:.2}");
                ents.lock().unwrap().get_mut("sensor.power").unwrap()["s"] = json!(s);
                let _ = diffs.send(json!({"c": {"sensor.power": {"+": {"s": s}}}}));
            }
        });
    }
    let l = TcpListener::bind("127.0.0.1:18123").await.unwrap();
    println!("fake HA on ws://127.0.0.1:18123/api/websocket, MQTT on 127.0.0.1:11883");
    loop {
        let (s, _) = l.accept().await.unwrap();
        let (ents, diffs) = (ents.clone(), diffs.clone());
        tokio::spawn(async move {
            let Ok(mut ws) = tokio_tungstenite::accept_async(s).await else {
                return;
            };
            let t = |v: Value| Message::text(v.to_string());
            let _ = ws.send(t(json!({"type": "auth_required"}))).await;
            let mut rx = diffs.subscribe();
            let mut sub = 0u64;
            loop {
                tokio::select! {
                    m = ws.next() => {
                        let Some(Ok(Message::Text(m))) = m else { return };
                        let v: Value = serde_json::from_str(&m).unwrap_or_default();
                        let id = v["id"].clone();
                        match v["type"].as_str().unwrap_or("") {
                            "auth" => { let _ = ws.send(t(json!({"type": "auth_ok", "ha_version": "dev"}))).await; }
                            "config/entity_registry/list_for_display" => {
                                let _ = ws.send(t(json!({"id": id, "type": "result", "success": true, "result": {"entities": [{"ei": "sensor.power", "dp": 1}]}}))).await;
                            }
                            "subscribe_entities" => {
                                sub = id.as_u64().unwrap_or(0);
                                let a: serde_json::Map<String, Value> = ents.lock().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                                let _ = ws.send(t(json!({"id": id, "type": "result", "success": true, "result": null}))).await;
                                let _ = ws.send(t(json!({"id": sub, "type": "event", "event": {"a": a}}))).await;
                            }
                            "call_service" => {
                                let _ = ws.send(t(json!({"id": id, "type": "result", "success": true, "result": {}}))).await;
                                println!("call_service {} {}.{} {}", v["target"], v["domain"], v["service"], v["service_data"]);
                                apply(&ents, &diffs, &v);
                            }
                            _ => { let _ = ws.send(t(json!({"id": id, "type": "result", "success": true, "result": null}))).await; }
                        }
                    }
                    d = rx.recv() => {
                        let Ok(d) = d else { continue };
                        if sub != 0 { let _ = ws.send(t(json!({"id": sub, "type": "event", "event": d}))).await; }
                    }
                }
            }
        });
    }
}

fn apply(ents: &Entities, diffs: &broadcast::Sender<Value>, v: &Value) {
    let entity = v["target"]["entity_id"].as_str().unwrap_or("").to_string();
    let mut e = ents.lock().unwrap();
    let Some(cur) = e.get_mut(&entity) else {
        return;
    };
    match (v["domain"].as_str(), v["service"].as_str()) {
        (Some("light"), Some("turn_on")) => {
            let pct = v["service_data"]["brightness_pct"]
                .as_f64()
                .unwrap_or(100.0);
            if pct <= 0.0 {
                cur["s"] = json!("off");
                cur["a"].as_object_mut().unwrap().remove("brightness");
                let _ = diffs
                    .send(json!({"c": {entity: {"+": {"s": "off"}, "-": {"a": ["brightness"]}}}}));
            } else {
                let b = (pct * 255.0 / 100.0).round();
                cur["s"] = json!("on");
                cur["a"]["brightness"] = json!(b);
                let _ =
                    diffs.send(json!({"c": {entity: {"+": {"s": "on", "a": {"brightness": b}}}}}));
            }
        }
        (Some("homeassistant"), Some("toggle")) => {
            let on = cur["s"] == "on";
            cur["s"] = json!(if on { "off" } else { "on" });
            if on {
                let _ = diffs
                    .send(json!({"c": {entity: {"+": {"s": "off"}, "-": {"a": ["brightness"]}}}}));
            } else {
                cur["a"]["brightness"] = json!(255);
                let _ = diffs
                    .send(json!({"c": {entity: {"+": {"s": "on", "a": {"brightness": 255}}}}}));
            }
        }
        _ => {}
    }
}

fn start_broker() {
    let cfg: rumqttd::Config = toml::from_str(
        r#"
id = 0
[router]
max_connections = 100
max_outgoing_packet_count = 200
max_segment_size = 104857600
max_segment_count = 10
[v4.1]
name = "v4-1"
listen = "127.0.0.1:11883"
next_connection_delay_ms = 1
[v4.1.connections]
connection_timeout_ms = 60000
max_payload_size = 20480
max_inflight_count = 100
"#,
    )
    .unwrap();
    std::thread::spawn(move || rumqttd::Broker::new(cfg).start().unwrap());
}

/// A Zigbee2MQTT-like lamp and a temperature sensor.
async fn fake_z2m() {
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (c, mut el) = rumqttc::AsyncClient::new(
        rumqttc::MqttOptions::new("fake-z2m", "127.0.0.1", 11883),
        16,
    );
    c.subscribe("zigbee2mqtt/hall_lamp/set", rumqttc::QoS::AtMostOnce)
        .await
        .unwrap();
    c.subscribe("garage/door/cmd", rumqttc::QoS::AtMostOnce)
        .await
        .unwrap();
    let q = rumqttc::QoS::AtLeastOnce;
    c.publish(
        "zigbee2mqtt/hall_lamp",
        q,
        true,
        r#"{"state":"OFF","linkquality":90}"#,
    )
    .await
    .unwrap();
    c.publish(
        "zigbee2mqtt/outdoor_sensor",
        q,
        true,
        r#"{"temperature":4.36,"humidity":81}"#,
    )
    .await
    .unwrap();
    c.publish("garage/door/state", q, true, "closed")
        .await
        .unwrap();
    let mut door_open = false;
    let lamp_delay = Duration::from_millis(
        std::env::var("DEV_LAMP_DELAY_MS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
    );
    loop {
        match el.poll().await {
            Ok(rumqttc::Event::Incoming(rumqttc::Packet::Publish(p))) => {
                let body = String::from_utf8_lossy(&p.payload).to_string();
                println!("mqtt {} {}", p.topic, body);
                if p.topic == "zigbee2mqtt/hall_lamp/set" {
                    // Real Zigbee lamps report back 100-500 ms later.
                    let c = c.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(lamp_delay).await;
                        c.publish(
                            "zigbee2mqtt/hall_lamp",
                            q,
                            true,
                            format!(r#"{{"state":"{body}","linkquality":90}}"#),
                        )
                        .await
                        .unwrap();
                    });
                } else if p.topic == "garage/door/cmd" {
                    door_open = !door_open;
                    c.publish(
                        "garage/door/state",
                        q,
                        true,
                        if door_open { "open" } else { "closed" },
                    )
                    .await
                    .unwrap();
                }
            }
            Ok(_) => {}
            Err(e) => {
                eprintln!("fake z2m: {e}");
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    }
}
