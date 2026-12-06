//! MQTT: one rumqttc client. State topics fill the cache; hand-offs are
//! one non-blocking publish each, without waiting for a PUBACK.

use std::sync::Arc;
use std::time::Duration;

use rumqttc::{AsyncClient, Event, MqttOptions, Packet, QoS, Transport};
use tracing::{debug, info, trace, warn};

use crate::config::MqttConfig;
use crate::state::{Cache, MqttValue};

pub fn qos(q: u8) -> QoS {
    match q {
        1 => QoS::AtLeastOnce,
        2 => QoS::ExactlyOnce,
        _ => QoS::AtMostOnce,
    }
}

pub fn spawn(cfg: MqttConfig, topics: Vec<String>, cache: Arc<Cache>) -> AsyncClient {
    let mut o = MqttOptions::new(cfg.client_id.clone(), cfg.host.clone(), cfg.port);
    o.set_keep_alive(Duration::from_secs(30));
    o.set_clean_session(true);
    if let (Some(u), Some(p)) = (&cfg.username, &cfg.password) {
        o.set_credentials(u.clone(), p.expose().to_string());
    } else if let Some(u) = &cfg.username {
        o.set_credentials(u.clone(), "");
    }
    if cfg.tls {
        o.set_transport(Transport::tls_with_default_config());
    }
    let (client, mut el) = AsyncClient::new(o, 64);
    let sub = client.clone();
    tokio::spawn(async move {
        let mut backoff = Duration::from_millis(500);
        loop {
            match el.poll().await {
                Ok(Event::Incoming(Packet::ConnAck(_))) => {
                    info!(target: "hadrs::mqtt", "connected to MQTT {}:{}", cfg.host, cfg.port);
                    backoff = Duration::from_millis(500);
                    for t in &topics {
                        if let Err(e) = sub.try_subscribe(t.clone(), QoS::AtMostOnce) {
                            warn!(target: "hadrs::mqtt", "subscribe {t}: {e}");
                        }
                    }
                    // Retained messages arrive right after the SUBACK; the
                    // tiles show `pending` until each lands.
                    cache.set_mqtt_up(true);
                }
                Ok(Event::Incoming(Packet::Publish(p))) => {
                    trace!(target: "hadrs::mqtt", "recv {} {}", p.topic, String::from_utf8_lossy(&p.payload));
                    cache.mqtt_set(&p.topic, MqttValue::new(&p.payload));
                }
                Ok(Event::Incoming(Packet::Disconnect)) => {
                    cache.set_mqtt_up(false);
                }
                Ok(_) => {}
                Err(e) => {
                    if cache.mqtt_up() {
                        warn!(target: "hadrs::mqtt", "MQTT connection lost: {e}");
                    } else {
                        debug!(target: "hadrs::mqtt", "MQTT connect failed: {e}");
                    }
                    cache.set_mqtt_up(false);
                    tokio::time::sleep(backoff).await;
                    backoff = (backoff * 2).min(Duration::from_secs(30));
                }
            }
        }
    });
    client
}
