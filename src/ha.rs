//! Home Assistant: one WebSocket that keeps the cache live and carries
//! `call_service` hand-offs.
//!
//! `subscribe_entities` is what HA's own frontend uses; its compressed format
//! is not in the official docs, so the parser ignores keys it does not know.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, anyhow, bail};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Map, Value, json};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tracing::{debug, error, info, trace, warn};

use crate::config::HaConfig;
use crate::state::{Cache, HaEntity};

/// Queue depth for hand-offs between the HTTP handler and the socket writer.
/// A full queue means the socket is stuck: the tap gets 503.
const QUEUE: usize = 32;

/// Start the HA connection task; returns the hand-off sender.
pub fn spawn(cfg: HaConfig, entities: Vec<String>, cache: Arc<Cache>) -> mpsc::Sender<Value> {
    let (tx, rx) = mpsc::channel(QUEUE);
    tokio::spawn(run(cfg, entities, cache, rx));
    tx
}

pub fn ws_url(url: &str) -> String {
    let u = url.trim_end_matches('/');
    let u = if let Some(r) = u.strip_prefix("https://") {
        format!("wss://{r}")
    } else if let Some(r) = u.strip_prefix("http://") {
        format!("ws://{r}")
    } else {
        u.to_string()
    };
    if u.ends_with("/api/websocket") {
        u
    } else {
        format!("{u}/api/websocket")
    }
}

async fn run(
    cfg: HaConfig,
    entities: Vec<String>,
    cache: Arc<Cache>,
    mut rx: mpsc::Receiver<Value>,
) {
    let url = ws_url(&cfg.url);
    let mut backoff = Duration::from_secs(1);
    loop {
        let started = tokio::time::Instant::now();
        match session(&url, cfg.token.expose(), &entities, &cache, &mut rx).await {
            Ok(()) => warn!(target: "hadrs::ha", "HA connection closed"),
            Err(e) => warn!(target: "hadrs::ha", "HA connection failed: {e:#}"),
        }
        cache.set_ha_up(false);
        if started.elapsed() > Duration::from_secs(30) {
            backoff = Duration::from_secs(1);
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(30));
        // No queue across outages: drop anything sent while we were down.
        while rx.try_recv().is_ok() {}
        info!(target: "hadrs::ha", "reconnecting to HA");
    }
}

async fn session(
    url: &str,
    token: &str,
    entities: &[String],
    cache: &Cache,
    rx: &mut mpsc::Receiver<Value>,
) -> anyhow::Result<()> {
    let (ws, _) = tokio::time::timeout(
        Duration::from_secs(10),
        tokio_tungstenite::connect_async(url),
    )
    .await
    .context("connect timed out")?
    .context("connect")?;
    let (mut sink, mut stream) = ws.split();

    async fn next_json(
        stream: &mut (
                 impl StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin
             ),
    ) -> anyhow::Result<Value> {
        loop {
            let m = tokio::time::timeout(Duration::from_secs(30), stream.next())
                .await
                .context("HA did not answer")?
                .ok_or_else(|| anyhow!("closed"))??;
            match m {
                Message::Text(t) => return Ok(serde_json::from_str(&t)?),
                Message::Close(_) => bail!("closed by HA"),
                _ => {}
            }
        }
    }

    // Auth.
    let hello = next_json(&mut stream).await?;
    if hello["type"] != "auth_required" {
        bail!("unexpected greeting: {}", hello["type"]);
    }
    sink.send(Message::text(
        json!({"type": "auth", "access_token": token}).to_string(),
    ))
    .await?;
    let auth = next_json(&mut stream).await?;
    match auth["type"].as_str() {
        Some("auth_ok") => {}
        Some("auth_invalid") => {
            error!(target: "hadrs::ha", "HA rejected the token: {}", auth["message"]);
            bail!("auth_invalid");
        }
        o => bail!("unexpected auth reply {o:?}"),
    }
    info!(target: "hadrs::ha", "connected to HA {}", auth["ha_version"].as_str().unwrap_or("?"));

    // Display precision, then the subscription.
    let mut id: u64 = 1;
    sink.send(Message::text(
        json!({"id": id, "type": "config/entity_registry/list_for_display"}).to_string(),
    ))
    .await?;
    let registry_id = id;
    id += 1;
    let sub_id = id;
    sink.send(Message::text(
        json!({"id": sub_id, "type": "subscribe_entities", "entity_ids": entities}).to_string(),
    ))
    .await?;
    id += 1;

    let mut first = true;
    loop {
        tokio::select! {
            m = stream.next() => {
                let m = match m { Some(m) => m?, None => return Ok(()) };
                let text = match m {
                    Message::Text(t) => t,
                    Message::Ping(p) => { sink.send(Message::Pong(p)).await?; continue }
                    Message::Close(_) => return Ok(()),
                    _ => continue,
                };
                let v: Value = match serde_json::from_str(&text) { Ok(v) => v, Err(e) => { debug!(target: "hadrs::ha", "bad JSON from HA: {e}"); continue } };
                trace!(target: "hadrs::ha", "recv {}", text.as_str());
                let mid = v["id"].as_u64();
                match v["type"].as_str() {
                    Some("result") if mid == Some(registry_id) => {
                        if v["success"] == true {
                            cache.set_precisions(parse_precision(&v["result"]));
                        } else {
                            warn!(target: "hadrs::ha", "could not read the entity registry; showing raw values");
                        }
                    }
                    Some("result") if mid == Some(sub_id) => {
                        if v["success"] != true { bail!("subscribe_entities refused: {}", v["error"]); }
                    }
                    Some("result") => {
                        if v["success"] == false {
                            warn!(target: "hadrs::ha", "HA call {} failed: {}", mid.unwrap_or(0), v["error"]);
                        }
                    }
                    Some("event") if mid == Some(sub_id) => {
                        apply_event(cache, &v["event"], first);
                        if first { first = false; cache.set_ha_up(true); }
                    }
                    _ => {}
                }
            }
            out = rx.recv() => {
                let Some(mut msg) = out else { return Ok(()) };
                msg["id"] = json!(id);
                id += 1;
                debug!(target: "hadrs::ha", "call_service {} {}.{}", msg["target"]["entity_id"], msg["domain"].as_str().unwrap_or(""), msg["service"].as_str().unwrap_or(""));
                sink.send(Message::text(msg.to_string())).await?;
            }
        }
    }
}

/// `{"entities":[{"ei":"sensor.x","dp":1}, ...]}` → entity → precision.
pub fn parse_precision(result: &Value) -> HashMap<String, u32> {
    let mut m = HashMap::new();
    if let Some(list) = result["entities"].as_array() {
        for e in list {
            if let (Some(ei), Some(dp)) = (e["ei"].as_str(), e["dp"].as_u64()) {
                m.insert(ei.to_string(), dp as u32);
            }
        }
    }
    m
}

fn entity_from(o: &Value) -> Option<HaEntity> {
    Some(HaEntity {
        state: o
            .get("s")?
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| o["s"].to_string()),
        attrs: o
            .get("a")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default(),
    })
}

/// Apply one `subscribe_entities` event. The first after (re)subscribing
/// replaces the HA part of the cache.
pub fn apply_event(cache: &Cache, ev: &Value, replace: bool) {
    let mut full: Option<HashMap<String, HaEntity>> = replace.then(HashMap::new);
    let apply = |m: &mut HashMap<String, HaEntity>| {
        if let Some(a) = ev.get("a").and_then(Value::as_object) {
            for (id, o) in a {
                if let Some(e) = entity_from(o) {
                    m.insert(id.clone(), e);
                }
            }
        }
        if let Some(c) = ev.get("c").and_then(Value::as_object) {
            for (id, d) in c {
                let Some(e) = m.get_mut(id) else { continue };
                if let Some(plus) = d.get("+") {
                    if let Some(s) = plus.get("s") {
                        e.state = s
                            .as_str()
                            .map(str::to_string)
                            .unwrap_or_else(|| s.to_string());
                    }
                    if let Some(a) = plus.get("a").and_then(Value::as_object) {
                        for (k, v) in a {
                            e.attrs.insert(k.clone(), v.clone());
                        }
                    }
                }
                if let Some(minus) = d.get("-")
                    && let Some(keys) = minus.get("a").and_then(Value::as_array)
                {
                    for k in keys.iter().filter_map(Value::as_str) {
                        e.attrs.remove(k);
                    }
                }
            }
        }
        if let Some(r) = ev.get("r").and_then(Value::as_array) {
            for id in r.iter().filter_map(Value::as_str) {
                m.remove(id);
            }
        }
    };
    match full.as_mut() {
        Some(m) => {
            apply(m);
            cache.ha_replace(full.unwrap());
        }
        None => cache.ha_update(apply),
    }
}

/// The `call_service` message for an action (id is set by the writer).
pub fn call_service(domain: &str, service: &str, data: &Value, entity: Option<&str>) -> Value {
    let mut m = Map::new();
    m.insert("type".into(), json!("call_service"));
    m.insert("domain".into(), json!(domain));
    m.insert("service".into(), json!(service));
    if data.as_object().is_some_and(|o| !o.is_empty()) {
        m.insert("service_data".into(), data.clone());
    }
    if let Some(e) = entity {
        m.insert("target".into(), json!({"entity_id": e}));
    }
    Value::Object(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compressed_events() {
        let c = Cache::new();
        apply_event(
            &c,
            &json!({"a": {"light.k": {"s": "on", "a": {"brightness": 10, "x": 1}, "c": "ctx", "lu": 1.0}}}),
            true,
        );
        assert_eq!(c.ha("light.k").unwrap().state, "on");
        apply_event(
            &c,
            &json!({"c": {"light.k": {"+": {"s": "off", "a": {"y": 2}}, "-": {"a": ["brightness"]}}}}),
            false,
        );
        let e = c.ha("light.k").unwrap();
        assert_eq!(e.state, "off");
        assert_eq!(e.attrs.get("brightness"), None);
        assert_eq!(e.attrs.get("y"), Some(&json!(2)));
        apply_event(&c, &json!({"r": ["light.k"], "zz": 1}), false);
        assert!(c.ha("light.k").is_none());
    }

    #[test]
    fn urls() {
        assert_eq!(
            ws_url("http://homeassistant:8123"),
            "ws://homeassistant:8123/api/websocket"
        );
        assert_eq!(
            ws_url("https://ha.example/"),
            "wss://ha.example/api/websocket"
        );
    }
}
