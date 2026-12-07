//! The in-memory state cache: the only copy of HA and MQTT state hadrs keeps.
//! Renders read from here and never call a back end.

use std::collections::HashMap;
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use tokio::sync::Notify;

use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq)]
pub struct HaEntity {
    pub state: String,
    pub attrs: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MqttValue {
    pub raw: String,
    /// The payload parsed as JSON, when it is JSON.
    pub json: Option<Value>,
}

impl MqttValue {
    pub fn new(payload: &[u8]) -> Self {
        let raw = String::from_utf8_lossy(payload).into_owned();
        let json = serde_json::from_str(&raw).ok();
        MqttValue { raw, json }
    }

    /// The value a widget reads: `field` of a JSON object, else the payload.
    /// Strings come back unquoted; numbers and bools as their text.
    pub fn read(&self, field: Option<&str>) -> Option<String> {
        match field {
            None => Some(self.raw.clone()),
            Some(f) => match self.json.as_ref()?.get(f)? {
                Value::Null => None,
                Value::String(s) => Some(s.clone()),
                v => Some(v.to_string()),
            },
        }
    }
}

#[derive(Default)]
pub struct Cache {
    ha: RwLock<HashMap<String, HaEntity>>,
    mqtt: RwLock<HashMap<String, MqttValue>>,
    precision: RwLock<HashMap<String, u32>>,
    version: AtomicU64,
    /// Woken on every version bump; held fragment polls wait on it.
    changed: Notify,
    ha_up: AtomicBool,
    mqtt_up: AtomicBool,
}

impl Cache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Changes whenever anything a page shows changes; drives the ETag.
    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Acquire)
    }

    fn bump(&self) {
        self.version.fetch_add(1, Ordering::AcqRel);
        self.changed.notify_waiters();
    }

    /// Wait until the version is no longer `v`, or `max` has passed.
    /// Returns whether it changed.
    pub async fn changed_since(&self, v: u64, max: Duration) -> bool {
        let n = self.changed.notified();
        let mut n = std::pin::pin!(n);
        // Register before checking, so a bump between the check and the
        // await is not missed.
        n.as_mut().enable();
        if self.version() != v {
            return true;
        }
        let _ = tokio::time::timeout(max, n).await;
        self.version() != v
    }

    pub fn ha_up(&self) -> bool {
        self.ha_up.load(Ordering::Acquire)
    }
    pub fn mqtt_up(&self) -> bool {
        self.mqtt_up.load(Ordering::Acquire)
    }
    pub fn set_ha_up(&self, up: bool) {
        if self.ha_up.swap(up, Ordering::AcqRel) != up {
            self.bump();
        }
    }
    pub fn set_mqtt_up(&self, up: bool) {
        if self.mqtt_up.swap(up, Ordering::AcqRel) != up {
            self.bump();
        }
    }

    pub fn ha(&self, entity: &str) -> Option<HaEntity> {
        self.ha.read().unwrap().get(entity).cloned()
    }

    pub fn with_ha<R>(&self, entity: &str, f: impl FnOnce(Option<&HaEntity>) -> R) -> R {
        f(self.ha.read().unwrap().get(entity))
    }

    pub fn mqtt(&self, topic: &str) -> Option<MqttValue> {
        self.mqtt.read().unwrap().get(topic).cloned()
    }

    pub fn precision(&self, entity: &str) -> Option<u32> {
        self.precision.read().unwrap().get(entity).copied()
    }

    pub fn set_precisions(&self, p: HashMap<String, u32>) {
        *self.precision.write().unwrap() = p;
        self.bump();
    }

    /// Replace all HA state (initial state after a (re)subscribe).
    pub fn ha_replace(&self, all: HashMap<String, HaEntity>) {
        *self.ha.write().unwrap() = all;
        self.bump();
    }

    /// Apply a batch of HA changes under one lock and one version bump.
    pub fn ha_update(&self, f: impl FnOnce(&mut HashMap<String, HaEntity>)) {
        f(&mut self.ha.write().unwrap());
        self.bump();
    }

    pub fn mqtt_set(&self, topic: &str, v: MqttValue) {
        let mut m = self.mqtt.write().unwrap();
        if m.get(topic) == Some(&v) {
            return;
        }
        m.insert(topic.to_string(), v);
        drop(m);
        self.bump();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Instant;

    #[tokio::test]
    async fn changed_since_wakes_on_bump_and_times_out() {
        let c = Arc::new(Cache::new());
        let v = c.version();
        let t = Instant::now();
        assert!(!c.changed_since(v, Duration::from_millis(50)).await);
        assert!(t.elapsed() >= Duration::from_millis(50));

        let c2 = c.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(30)).await;
            c2.set_mqtt_up(true);
        });
        let t = Instant::now();
        assert!(c.changed_since(v, Duration::from_secs(5)).await);
        assert!(t.elapsed() < Duration::from_secs(1));
        // Already changed: returns at once.
        assert!(c.changed_since(v, Duration::from_secs(5)).await);
    }
}
