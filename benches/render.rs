//! Render time of the example config's pages, with a warm cache.

use std::sync::Arc;

use criterion::{Criterion, criterion_group, criterion_main};
use hadrs::app::{App, Handoff};
use hadrs::config::{self, Tier};
use hadrs::state::{Cache, MqttValue};

fn env(k: &str) -> Option<String> {
    Some(format!("bench-{k}"))
}

fn bench(c: &mut Criterion) {
    let cfg = config::parse(include_str!("../examples/hadrs.toml"), "hadrs.toml", &env).unwrap();
    let cache = Arc::new(Cache::new());
    cache.set_mqtt_up(true);
    cache.set_ha_up(true);
    cache.mqtt_set(
        "zigbee2mqtt/hall_lamp",
        MqttValue::new(br#"{"state":"ON"}"#),
    );
    cache.mqtt_set(
        "zigbee2mqtt/outdoor_sensor",
        MqttValue::new(br#"{"temperature":4.2}"#),
    );
    let app = App::new(cfg, cache, Handoff::default());
    c.bench_function("page T1 (shelly)", |b| {
        b.iter(|| app.render_uncached(0, Tier::T1, false))
    });
    c.bench_function("grid fragment (shelly)", |b| {
        b.iter(|| app.render_uncached(0, Tier::T1, true))
    });
    c.bench_function("page T0 (default)", |b| {
        b.iter(|| app.render_uncached(1, Tier::T0, false))
    });
    c.bench_function("page T1 + gzip", |b| {
        b.iter(|| hadrs::app::gzip(app.render_uncached(0, Tier::T1, false).as_bytes()))
    });
}

criterion_group!(benches, bench);
criterion_main!(benches);
