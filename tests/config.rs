mod common;
use common::*;

fn err(src: &str) -> hadrs::config::ConfigError {
    match hadrs::config::parse(src, "hadrs.toml", &env) {
        Ok(_) => panic!("expected an error"),
        Err(e) => e,
    }
}

fn line_of(src: &str, needle: &str) -> usize {
    src[..src.find(needle).unwrap()].lines().count() + 1
}

#[test]
fn example_parses() {
    let c = cfg(EXAMPLE);
    assert_eq!(c.widgets.len(), 5);
    assert_eq!(c.devices.len(), 2);
    assert_eq!(c.devices[0].widgets.len(), 4);
    assert_eq!(c.devices[1].widgets.len(), 5);
    assert_eq!(c.allowlist.values().next().unwrap(), "hallway-panel");
    assert_eq!(format!("{:?}", c.proxy_secret), "Secret(***)");
}

#[test]
fn unknown_widget_in_device() {
    let src = EXAMPLE.replace("\"outdoor_temp\"]", "\"outdor_temp\"]");
    let e = err(&src);
    assert_eq!(e.key, "device.hallway-panel.widgets");
    assert!(e.msg.contains("outdor_temp"));
    assert!(e.to_string().starts_with("hadrs.toml:"));
    // Points at the device block.
    assert_eq!(e.line, line_of(&src, "[[device]]"));
}

#[test]
fn slider_without_min_max() {
    let src = EXAMPLE.replace("min = 0\nmax = 100\n", "");
    let e = err(&src);
    assert_eq!(e.key, "widget.kitchen_dimmer.min");
    let l = line_of(&src, "id = \"kitchen_dimmer\"");
    assert!((l - 1..=l).contains(&e.line), "line {} vs {l}", e.line);
}

#[test]
fn ha_widget_without_service() {
    let e = err(&EXAMPLE.replace("service = \"scene.turn_on\" ", ""));
    assert_eq!(e.key, "widget.movie_scene.ha.service");
}

#[test]
fn allowlist_subnet() {
    let e = err(&EXAMPLE.replace("\"192.168.1.110/32\"", "\"192.168.1.0/24\""));
    assert_eq!(e.key, "allowlist.\"192.168.1.0/24\"");
    assert!(e.msg.contains("single host"));
}

#[test]
fn missing_env() {
    let e = hadrs::config::parse(EXAMPLE, "hadrs.toml", &|k| {
        if k == "HA_TOKEN" { None } else { env(k) }
    })
    .unwrap_err();
    assert_eq!(e.key, "ha.token_env");
    assert!(e.msg.contains("HA_TOKEN"));
    assert_eq!(e.line, line_of(EXAMPLE, "[ha]"));
}

#[test]
fn syntax_and_unknown_keys_have_lines() {
    let src = EXAMPLE.replace("columns = 3", "colums = 3");
    let e = err(&src);
    assert!(e.msg.contains("colums"), "{e}");
    assert_eq!(e.line, line_of(&src, "colums"));
}

#[test]
fn bad_tier_and_adapter() {
    assert_eq!(
        err(&EXAMPLE.replace("tier = \"T1\"", "tier = \"T3\"")).key,
        "device.hallway-panel.tier"
    );
    assert_eq!(
        err(&EXAMPLE.replace("adapter = \"ha\"", "adapter = \"homey\"")).key,
        "device.hallway-panel.adapter"
    );
}

#[test]
fn duplicate_widget() {
    let src = format!(
        "{EXAMPLE}\n[[widget]]\nid = \"hall_lamp\"\nkind = \"button\"\nlabel = \"x\"\nha = {{ service = \"a.b\" }}\n"
    );
    assert!(err(&src).msg.contains("duplicate"));
}
