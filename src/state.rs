//! The in-memory state cache: the only copy of HA and MQTT state hadrs keeps.
//! Renders read from here and never call a back end.

use std::collections::HashMap;
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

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
