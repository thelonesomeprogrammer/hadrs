mod common;
use common::*;

use std::sync::Arc;

use hadrs::app::Handoff;
use hadrs::config::Tier;
use hadrs::state::{Cache, MqttValue};

fn body(b: Vec<u8>) -> String {
    String::from_utf8(b).unwrap()
}

#[tokio::test]
async fn fragment_is_the_grid_of_the_page() {
    let t = setup();
    let (_, page) = send(&t.router, lan("GET", "/"), "").await;
    let (_, frag) = send(&t.router, lan("GET", "/?frag=1"), "").await;
    let (page, frag) = (body(page), body(frag));
    assert!(frag.starts_with("<div id=\"g\">"));
    assert!(page.contains(&frag), "page embeds the exact fragment");
}

#[tokio::test]
async fn grid_order_follows_device_widgets() {
    let t = setup();
    let (_, frag) = send(&t.router, lan("GET", "/?frag=1"), "").await;
    let f = body(frag);
    let pos: Vec<usize> = ["Hall", "Kitchen", "Garage", "Outside"]
        .iter()
        .map(|l| f.find(l).unwrap())
        .collect();
    assert!(pos.windows(2).all(|w| w[0] < w[1]));
    assert!(!f.contains("Movie"));
}

#[tokio::test]
async fn etag_and_304() {
    let t = setup();
    let (r, _) = send(&t.router, lan("GET", "/?frag=1"), "").await;
    let etag = r.headers()["etag"].to_str().unwrap().to_string();
    let (r, b) = send(
        &t.router,
        lan("GET", "/?frag=1").header("if-none-match", &etag),
        "",
    )
    .await;
    assert_eq!(r.status(), 304);
    assert!(b.is_empty());
    // A state change gives a new ETag.
    t.app.cache.set_mqtt_up(true);
    let (r, _) = send(
        &t.router,
        lan("GET", "/?frag=1").header("if-none-match", &etag),
        "",
    )
    .await;
    assert_eq!(r.status(), 200);
    assert_ne!(r.headers()["etag"].to_str().unwrap(), etag);
}

#[tokio::test]
async fn t0_has_no_script_and_forms_redirect() {
    let cache = Arc::new(Cache::new());
    let h = hadrs_ha_stub(&cache);
    let t = setup_with(EXAMPLE, h.0, cache.clone());
    let (_, page) = send(&t.router, lan("GET", "/?t=0"), "").await;
    let page = body(page);
    assert!(!page.contains("<script"));
    assert!(page.contains("http-equiv=\"refresh\" content=\"10\""));
    assert!(page.contains("action=\"/act/kitchen_dimmer?t=0\""));
    // A plain form POST (no X-Hadrs-Fetch) gets 303 back to the page.
    let (r, _) = send(
        &t.router,
        lan("POST", "/act/kitchen_dimmer?t=0")
            .header("content-type", "application/x-www-form-urlencoded"),
        "value=10",
    )
    .await;
    assert_eq!(r.status(), 303);
    assert_eq!(r.headers()["location"], "/?t=0");
    let (r, _) = send(
        &t.router,
        lan("POST", "/act/kitchen_dimmer")
            .header("content-type", "application/x-www-form-urlencoded"),
        "value=10",
    )
    .await;
    assert_eq!(r.headers()["location"], "/");
}

/// A Handoff with an HA channel that is "up", plus its receiver.
fn hadrs_ha_stub(cache: &Arc<Cache>) -> (Handoff, tokio::sync::mpsc::Receiver<serde_json::Value>) {
    let (tx, rx) = tokio::sync::mpsc::channel(8);
    cache.set_ha_up(true);
    (
        Handoff {
            ha: Some(tx),
            mqtt: None,
        },
        rx,
    )
}

#[tokio::test]
async fn t1_page_has_small_script_and_noscript_refresh() {
    let t = setup();
    let (_, page) = send(&t.router, lan("GET", "/"), "").await;
    let page = body(page);
    assert!(page.contains("<noscript><meta http-equiv=\"refresh\""));
    assert!(page.contains("If-None-Match"));
    assert!(page.contains("P=10000"));
}

#[test]
fn budgets() {
    // A big config: 40 widgets with icons, the worst a panel is likely to see.
    let mut src = EXAMPLE.to_string();
    for i in 0..40 {
        src.push_str(&format!(
            "\n[[widget]]\nid = \"w{i}\"\nkind = \"slider\"\nlabel = \"Widget number {i}\"\nicon = \"bulb\"\nmin = 0\nmax = 100\nstep = 5\nmqtt = {{ topic = \"x/{i}/set\", payload = \"{{value}}\", state_topic = \"x/{i}\", unit = \"%\" }}\n"
        ));
    }
    let cache = Arc::new(Cache::new());
    cache.set_mqtt_up(true);
    for i in 0..40 {
        cache.mqtt_set(&format!("x/{i}"), MqttValue::new(b"55"));
    }
    let t = setup_with(&src, Handoff::default(), cache);
    let def = t.app.cfg.default_device;
    for tier in [Tier::T0, Tier::T1, Tier::T2] {
        let html = t.app.render_uncached(def, tier, false);
        let gz = hadrs::app::gzip(html.as_bytes()).len();
        assert!(gz < 30 * 1024, "{tier:?}: page is {gz} bytes gzip");
    }
    let script = hadrs::render::SCRIPT.len();
    assert!(script < 8 * 1024, "script is {script} bytes");
    println!(
        "script {script} B; example page {} B gzip",
        hadrs::app::gzip(t.app.render_uncached(0, Tier::T1, false).as_bytes()).len()
    );
}

#[test]
fn every_preset_and_tier_renders_without_custom_properties() {
    for preset in ["ha-dark", "ha-light"] {
        let src = EXAMPLE.replace("preset = \"ha-dark\"", &format!("preset = \"{preset}\""));
        let t = setup_with(&src, Handoff::default(), Arc::new(Cache::new()));
        for d in 0..t.app.cfg.devices.len() {
            for tier in [Tier::T0, Tier::T1, Tier::T2] {
                let html = t.app.render_uncached(d, tier, false);
                assert!(html.starts_with("<!DOCTYPE html>"));
                assert!(!html.contains("var(--"), "{preset} {tier:?}");
                assert_eq!(html.contains("<script>"), tier != Tier::T0);
            }
        }
    }
    let light = setup_with(
        &EXAMPLE.replace("preset = \"ha-dark\"", "preset = \"ha-light\""),
        Handoff::default(),
        Arc::new(Cache::new()),
    );
    assert!(light.app.profiles[1].css[0].contains("#fafafa"));
}

#[test]
fn device_override_changes_only_that_device() {
    let base = setup_with(EXAMPLE, Handoff::default(), Arc::new(Cache::new()));
    let src = EXAMPLE.replace(
        "theme = { font_scale = 1.2, icons = false }",
        "theme = { font_scale = 1.5, icons = false, accent = \"#ff0000\" }",
    );
    let changed = setup_with(&src, Handoff::default(), Arc::new(Cache::new()));
    assert_ne!(base.app.profiles[0].css, changed.app.profiles[0].css);
    assert!(changed.app.profiles[0].css[1].contains("#ff0000"));
    assert_eq!(base.app.profiles[1].css, changed.app.profiles[1].css);
}

#[tokio::test]
async fn states_shown() {
    let cache = Arc::new(Cache::new());
    let t = setup_with(EXAMPLE, Handoff::default(), cache.clone());
    let (_, f) = send(&t.router, lan("GET", "/?frag=1"), "").await;
    let f = body(f);
    assert!(f.contains("t offline"), "nothing connected: offline");
    cache.set_mqtt_up(true);
    cache.set_ha_up(true);
    let (_, f) = send(&t.router, lan("GET", "/?frag=1"), "").await;
    let f = body(f);
    assert!(f.contains("t pending"));
    // MQTT toggle with no state and no payload_toggle is disabled.
    assert!(f.contains("class=\"t pending\" type=\"submit\" disabled"));
    cache.mqtt_set(
        "zigbee2mqtt/hall_lamp",
        MqttValue::new(br#"{"state":"ON"}"#),
    );
    cache.mqtt_set(
        "zigbee2mqtt/outdoor_sensor",
        MqttValue::new(br#"{"temperature":4.36}"#),
    );
    let (_, f) = send(&t.router, lan("GET", "/?frag=1"), "").await;
    let f = body(f);
    assert!(f.contains("class=\"t on\""));
    assert!(f.contains("4.4°C"));
}

#[tokio::test]
async fn held_poll_answers_when_the_grid_changes() {
    use std::time::{Duration, Instant};
    let t = setup();
    let (r, _) = send(&t.router, lan("GET", "/?frag=1"), "").await;
    let etag = r.headers()["etag"].to_str().unwrap().to_string();

    // No change: held for the whole wait, then 304.
    let t0 = Instant::now();
    let (r, _) = send(
        &t.router,
        lan("GET", "/?frag=1&wait=300").header("if-none-match", &etag),
        "",
    )
    .await;
    assert_eq!(r.status(), 304);
    assert!(t0.elapsed() >= Duration::from_millis(300));

    // A change to an entity this device does not show keeps it held.
    let cache = t.app.cache.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        cache.ha_update(|m| {
            m.insert(
                "scene.movie".into(),
                hadrs::state::HaEntity {
                    state: "x".into(),
                    attrs: Default::default(),
                },
            );
        });
        tokio::time::sleep(Duration::from_millis(150)).await;
        // This one changes the grid (MQTT tiles leave Offline).
        cache.set_mqtt_up(true);
    });
    let t0 = Instant::now();
    let (r, b) = send(
        &t.router,
        lan("GET", "/?frag=1&wait=5000").header("if-none-match", &etag),
        "",
    )
    .await;
    let took = t0.elapsed();
    assert_eq!(r.status(), 200);
    assert!(!b.is_empty());
    assert!(
        took >= Duration::from_millis(200),
        "held past the unrelated change: {took:?}"
    );
    assert!(
        took < Duration::from_secs(2),
        "answered on the change: {took:?}"
    );
    assert_ne!(r.headers()["etag"].to_str().unwrap(), etag);
}

#[tokio::test]
async fn wait_is_ignored_without_a_matching_etag() {
    use std::time::{Duration, Instant};
    let t = setup();
    let t0 = Instant::now();
    let (r, _) = send(&t.router, lan("GET", "/?frag=1&wait=5000"), "").await;
    assert_eq!(r.status(), 200);
    assert!(t0.elapsed() < Duration::from_secs(1));
}
