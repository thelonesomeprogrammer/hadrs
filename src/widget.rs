//! Widget logic: what a tile shows, and what a tap sends. No I/O here.

use serde_json::{Map, Value};

use crate::config::{Backend, HaWidget, Kind, MqttWidget, Widget};
use crate::state::Cache;

/// The tile's one state class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TileState {
    On,
    Off,
    Value,
    Unavailable,
    Offline,
    Pending,
}

impl TileState {
    pub fn class(self) -> &'static str {
        match self {
            TileState::On => "on",
            TileState::Off => "off",
            TileState::Value => "value",
            TileState::Unavailable => "unavailable",
            TileState::Offline => "offline",
            TileState::Pending => "pending",
        }
    }
}

/// Everything the renderer needs for one tile.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub state: TileState,
    pub text: String,
    /// The control cannot be used (MQTT toggle with no known state, or offline).
    pub disabled: bool,
    /// Slider: the values the − and + buttons send (None at an end).
    pub minus: Option<f64>,
    pub plus: Option<f64>,
}

/// What one tap sends.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Ha {
        domain: String,
        service: String,
        data: Value,
        entity: Option<String>,
    },
    Mqtt {
        topic: String,
        payload: String,
        qos: u8,
        retain: bool,
    },
}

/// Which of an fx widget's three buttons was tapped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FxCmd {
    Up,
    Down,
    Press,
}

impl FxCmd {
    /// What the form posts as `value`, and the default payload.
    pub fn symbol(self) -> &'static str {
        match self {
            FxCmd::Up => "+",
            FxCmd::Down => "-",
            FxCmd::Press => "!",
        }
    }

    pub fn parse(s: &str) -> Option<FxCmd> {
        match s {
            "+" => Some(FxCmd::Up),
            "-" => Some(FxCmd::Down),
            "!" => Some(FxCmd::Press),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ActError {
    /// The value is missing, out of range or off-step; nothing is sent.
    BadValue(&'static str),
    /// The widget takes no action, or cannot pick a payload yet.
    NotActionable(&'static str),
}

/// Format a number without trailing zeros (`50`, `0.5`).
pub fn fmt_num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        let s = format!("{v:.6}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn fmt_fixed(v: f64, decimals: u32) -> String {
    format!("{v:.*}", decimals as usize)
}

fn with_unit(text: String, unit: Option<&str>) -> String {
    match unit {
        Some(u) if !u.is_empty() && !text.is_empty() => {
            if u == "%" || u.starts_with('°') {
                format!("{text}{u}")
            } else {
                format!("{text} {u}")
            }
        }
        _ => text,
    }
}

fn cap(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

fn snap(w: &Widget, v: f64) -> f64 {
    let n = ((v - w.min) / w.step).round();
    (w.min + n * w.step).clamp(w.min, w.max)
}

fn slider_steps(w: &Widget, cur: f64) -> (Option<f64>, Option<f64>) {
    let cur = snap(w, cur);
    let minus = if cur > w.min {
        Some(snap(w, (cur - w.step).max(w.min)))
    } else {
        None
    };
    let plus = if cur < w.max {
        Some(snap(w, (cur + w.step).min(w.max)))
    } else {
        None
    };
    (minus, plus)
}

/// Is `v` a value this slider accepts?
pub fn check_value(w: &Widget, v: f64) -> Result<f64, ActError> {
    if !v.is_finite() || v < w.min - 1e-9 || v > w.max + 1e-9 {
        return Err(ActError::BadValue("out of range"));
    }
    let n = (v - w.min) / w.step;
    if (n - n.round()).abs() > 1e-6 {
        return Err(ActError::BadValue("not on a step"));
    }
    Ok(snap(w, v))
}

/// Build the view of a widget from the cache.
pub fn view(w: &Widget, cache: &Cache) -> View {
    match &w.backend {
        Backend::Ha(h) => view_ha(w, h, cache),
        Backend::Mqtt(m) => view_mqtt(w, m, cache),
    }
}

fn offline() -> View {
    View {
        state: TileState::Offline,
        text: "Offline".into(),
        disabled: true,
        minus: None,
        plus: None,
    }
}

fn simple(state: TileState, text: impl Into<String>) -> View {
    View {
        state,
        text: text.into(),
        disabled: false,
        minus: None,
        plus: None,
    }
}

fn view_ha(w: &Widget, h: &HaWidget, cache: &Cache) -> View {
    if !cache.ha_up() {
        return offline();
    }
    let Some(entity) = &h.entity else {
        // A button with no entity: nothing to show but the press.
        return simple(TileState::Value, "");
    };
    let precision = cache.precision(entity);
    cache.with_ha(entity, |e| {
        let Some(e) = e else {
            let mut v = simple(TileState::Pending, "…");
            v.disabled = w.kind == Kind::Slider;
            return v;
        };
        if e.state == "unavailable" || e.state == "unknown" {
            let mut v = simple(TileState::Unavailable, cap(&e.state));
            v.disabled = w.kind == Kind::Slider;
            return v;
        }
        let unit = h
            .unit
            .as_deref()
            .or_else(|| e.attrs.get("unit_of_measurement").and_then(Value::as_str));
        match w.kind {
            Kind::Toggle => simple(
                if e.state == "on" {
                    TileState::On
                } else {
                    TileState::Off
                },
                cap(&e.state),
            ),
            Kind::Button => simple(TileState::Value, ""),
            Kind::Fx => {
                // The attribute (for example a light's `effect`) or the state.
                let text = match &h.attribute {
                    Some(a) => match e.attrs.get(a) {
                        Some(Value::String(s)) => s.clone(),
                        Some(Value::Null) | None => String::new(),
                        Some(o) => o.to_string(),
                    },
                    None => e.state.clone(),
                };
                simple(TileState::Value, with_unit(text, unit))
            }
            Kind::Sensor => {
                let text = match e.state.parse::<f64>() {
                    Ok(n) if n.is_finite() => match precision {
                        Some(p) => fmt_fixed(n, p),
                        None => e.state.clone(),
                    },
                    _ => e.state.clone(),
                };
                simple(TileState::Value, with_unit(text, unit))
            }
            Kind::Slider => {
                let raw = match &h.attribute {
                    Some(a) => e.attrs.get(a).and_then(Value::as_f64),
                    None => e.state.parse::<f64>().ok(),
                };
                // A light that is off has no brightness attribute: show min.
                let cur = match raw {
                    Some(r) => match h.scale {
                        Some((s0, s1)) => w.min + (r - s0) / (s1 - s0) * (w.max - w.min),
                        None => r,
                    },
                    None => w.min,
                };
                let cur = snap(w, cur);
                let (minus, plus) = slider_steps(w, cur);
                let state = if raw.is_none() && e.state == "off" {
                    TileState::Off
                } else {
                    TileState::Value
                };
                let unit = h.unit.as_deref();
                View {
                    state,
                    text: with_unit(fmt_num(cur), unit),
                    disabled: false,
                    minus,
                    plus,
                }
            }
        }
    })
}

fn view_mqtt(w: &Widget, m: &MqttWidget, cache: &Cache) -> View {
    if !cache.mqtt_up() {
        return offline();
    }
    let value = m
        .state_topic
        .as_deref()
        .map(|t| cache.mqtt(t).and_then(|v| v.read(m.field.as_deref())));
    match (w.kind, value) {
        // A button with no state topic shows only the press.
        (Kind::Button | Kind::Fx, None) => simple(TileState::Value, ""),
        (Kind::Toggle, None) => simple(TileState::Value, ""),
        (_, Some(None)) => {
            let mut v = simple(TileState::Pending, "…");
            v.disabled = w.kind == Kind::Toggle && m.payload_toggle.is_none();
            if w.kind == Kind::Slider {
                (v.minus, v.plus) = slider_steps(w, w.min);
            }
            v
        }
        (Kind::Toggle, Some(Some(s))) => {
            if Some(&s) == m.payload_on.as_ref() {
                simple(TileState::On, "On")
            } else if Some(&s) == m.payload_off.as_ref() || m.payload_off.is_none() {
                simple(TileState::Off, "Off")
            } else {
                let mut v = simple(TileState::Unavailable, s);
                v.disabled = m.payload_toggle.is_none();
                v
            }
        }
        (Kind::Slider, Some(Some(s))) => {
            let cur = s.trim().parse::<f64>().map(|n| snap(w, n)).unwrap_or(w.min);
            let (minus, plus) = slider_steps(w, cur);
            View {
                state: TileState::Value,
                text: with_unit(fmt_num(cur), m.unit.as_deref()),
                disabled: false,
                minus,
                plus,
            }
        }
        (Kind::Sensor | Kind::Button | Kind::Fx, Some(Some(s))) => {
            let text = match (s.trim().parse::<f64>(), m.decimals) {
                (Ok(n), Some(d)) if n.is_finite() => fmt_fixed(n, d),
                _ => s,
            };
            simple(TileState::Value, with_unit(text, m.unit.as_deref()))
        }
        (Kind::Sensor | Kind::Slider, None) => simple(TileState::Pending, "…"),
    }
}

/// Fill `{value}` into a template; a string that is exactly `"{value}"`
/// becomes a JSON number.
pub fn fill(t: &Value, v: f64) -> Value {
    match t {
        Value::String(s) if s == "{value}" => serde_json::Number::from_f64(v)
            .map(|n| {
                if v.fract() == 0.0 && v.abs() < 9e15 {
                    Value::from(v as i64)
                } else {
                    Value::Number(n)
                }
            })
            .unwrap_or(Value::Null),
        Value::String(s) => Value::String(s.replace("{value}", &fmt_num(v))),
        Value::Array(a) => Value::Array(a.iter().map(|x| fill(x, v)).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| (k.clone(), fill(x, v)))
                .collect::<Map<_, _>>(),
        ),
        o => o.clone(),
    }
}

/// Fill `{value}` into a template with text (always a JSON string).
pub fn fill_str(t: &Value, v: &str) -> Value {
    match t {
        Value::String(s) => Value::String(s.replace("{value}", v)),
        Value::Array(a) => Value::Array(a.iter().map(|x| fill_str(x, v)).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| (k.clone(), fill_str(x, v)))
                .collect::<Map<_, _>>(),
        ),
        o => o.clone(),
    }
}

/// Turn a tap on one of an fx widget's buttons into the message to send.
pub fn action_fx(w: &Widget, cmd: FxCmd) -> Result<Action, ActError> {
    if w.kind != Kind::Fx {
        return Err(ActError::BadValue("not an fx widget"));
    }
    match &w.backend {
        Backend::Ha(h) => {
            let (domain, service) = h
                .service
                .clone()
                .ok_or(ActError::NotActionable("no service"))?;
            Ok(Action::Ha {
                domain,
                service,
                data: fill_str(&h.data, cmd.symbol()),
                entity: h.entity.clone(),
            })
        }
        Backend::Mqtt(m) => {
            let topic = m.topic.clone().ok_or(ActError::NotActionable("no topic"))?;
            let set = match cmd {
                FxCmd::Up => &m.payload_up,
                FxCmd::Down => &m.payload_down,
                FxCmd::Press => &m.payload_press,
            };
            Ok(Action::Mqtt {
                topic,
                payload: set.clone().unwrap_or_else(|| cmd.symbol().to_string()),
                qos: m.qos,
                retain: m.retain,
            })
        }
    }
}

/// Turn a tap into the one message to send. Checks the value first.
pub fn action(w: &Widget, value: Option<f64>, cache: &Cache) -> Result<Action, ActError> {
    let value = match w.kind {
        Kind::Sensor => return Err(ActError::NotActionable("a sensor takes no action")),
        Kind::Fx => return Err(ActError::BadValue("missing value (+, - or !)")),
        Kind::Slider => Some(check_value(
            w,
            value.ok_or(ActError::BadValue("missing value"))?,
        )?),
        _ => None,
    };
    match &w.backend {
        Backend::Ha(h) => {
            let (domain, service) = h
                .service
                .clone()
                .ok_or(ActError::NotActionable("no service"))?;
            let data = match value {
                Some(v) => fill(&h.data, v),
                None => h.data.clone(),
            };
            Ok(Action::Ha {
                domain,
                service,
                data,
                entity: h.entity.clone(),
            })
        }
        Backend::Mqtt(m) => {
            let topic = m.topic.clone().ok_or(ActError::NotActionable("no topic"))?;
            let payload = match w.kind {
                Kind::Button => m.payload.clone().unwrap_or_default(),
                Kind::Slider => m
                    .payload
                    .as_deref()
                    .unwrap_or("{value}")
                    .replace("{value}", &fmt_num(value.unwrap_or(0.0))),
                Kind::Toggle => match &m.payload_toggle {
                    Some(p) => p.clone(),
                    None => {
                        let cur = m
                            .state_topic
                            .as_deref()
                            .and_then(|t| cache.mqtt(t))
                            .and_then(|v| v.read(m.field.as_deref()));
                        match cur {
                            None => return Err(ActError::NotActionable("no known state yet")),
                            Some(s) if Some(&s) == m.payload_on.as_ref() => {
                                m.payload_off.clone().unwrap_or_default()
                            }
                            Some(_) => m.payload_on.clone().unwrap_or_default(),
                        }
                    }
                },
                Kind::Sensor | Kind::Fx => unreachable!(),
            };
            Ok(Action::Mqtt {
                topic,
                payload,
                qos: m.qos,
                retain: m.retain,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{HaEntity, MqttValue};
    use serde_json::json;

    fn slider_ha() -> Widget {
        Widget {
            id: "k".into(),
            kind: Kind::Slider,
            label: "K".into(),
            icon: None,
            min: 0.0,
            max: 100.0,
            step: 10.0,
            backend: Backend::Ha(HaWidget {
                entity: Some("light.k".into()),
                service: Some(("light".into(), "turn_on".into())),
                data: json!({"brightness_pct": "{value}"}),
                attribute: Some("brightness".into()),
                scale: Some((0.0, 255.0)),
                unit: Some("%".into()),
            }),
        }
    }

    #[test]
    fn slider_scales_and_steps() {
        let c = Cache::new();
        c.set_ha_up(true);
        let mut a = Map::new();
        a.insert("brightness".into(), json!(128));
        c.ha_update(|m| {
            m.insert(
                "light.k".into(),
                HaEntity {
                    state: "on".into(),
                    attrs: a,
                },
            );
        });
        let w = slider_ha();
        let v = view(&w, &c);
        assert_eq!(v.text, "50%");
        assert_eq!((v.minus, v.plus), (Some(40.0), Some(60.0)));
        assert_eq!(
            action(&w, Some(60.0), &c).unwrap(),
            Action::Ha {
                domain: "light".into(),
                service: "turn_on".into(),
                data: json!({"brightness_pct": 60}),
                entity: Some("light.k".into())
            }
        );
        assert_eq!(
            action(&w, Some(55.0), &c),
            Err(ActError::BadValue("not on a step"))
        );
        assert_eq!(
            action(&w, Some(110.0), &c),
            Err(ActError::BadValue("out of range"))
        );
        assert_eq!(
            action(&w, None, &c),
            Err(ActError::BadValue("missing value"))
        );
    }

    #[test]
    fn slider_at_end_has_no_plus() {
        let c = Cache::new();
        c.set_ha_up(true);
        let mut a = Map::new();
        a.insert("brightness".into(), json!(255));
        c.ha_update(|m| {
            m.insert(
                "light.k".into(),
                HaEntity {
                    state: "on".into(),
                    attrs: a,
                },
            );
        });
        let v = view(&slider_ha(), &c);
        assert_eq!((v.minus, v.plus), (Some(90.0), None));
    }

    #[test]
    fn mqtt_toggle_picks_payload_from_state() {
        let c = Cache::new();
        c.set_mqtt_up(true);
        let w = Widget {
            id: "t".into(),
            kind: Kind::Toggle,
            label: "T".into(),
            icon: None,
            min: 0.0,
            max: 0.0,
            step: 1.0,
            backend: Backend::Mqtt(MqttWidget {
                topic: Some("z/t/set".into()),
                payload: None,
                payload_on: Some("ON".into()),
                payload_off: Some("OFF".into()),
                payload_toggle: None,
                payload_up: None,
                payload_down: None,
                payload_press: None,
                state_topic: Some("z/t".into()),
                field: Some("state".into()),
                unit: None,
                decimals: None,
                qos: 0,
                retain: false,
            }),
        };
        assert!(view(&w, &c).disabled);
        assert!(matches!(
            action(&w, None, &c),
            Err(ActError::NotActionable(_))
        ));
        c.mqtt_set("z/t", MqttValue::new(br#"{"state":"ON","brightness":3}"#));
        assert_eq!(view(&w, &c).state, TileState::On);
        assert_eq!(
            action(&w, None, &c).unwrap(),
            Action::Mqtt {
                topic: "z/t/set".into(),
                payload: "OFF".into(),
                qos: 0,
                retain: false
            }
        );
        c.mqtt_set("z/t", MqttValue::new(br#"{"state":"OFF"}"#));
        assert_eq!(
            action(&w, None, &c).unwrap(),
            Action::Mqtt {
                topic: "z/t/set".into(),
                payload: "ON".into(),
                qos: 0,
                retain: false
            }
        );
    }

    #[test]
    fn fill_keeps_text_and_numbers() {
        assert_eq!(
            fill(
                &json!({"a": "{value}", "b": "x{value}", "c": [ "{value}" ]}),
                2.5
            ),
            json!({"a": 2.5, "b": "x2.5", "c": [2.5]})
        );
        assert_eq!(fmt_num(10.0), "10");
        assert_eq!(fmt_num(0.1 + 0.2), "0.3");
    }

    #[test]
    fn fx_sends_plus_minus_bang() {
        let c = Cache::new();
        c.set_mqtt_up(true);
        let w = Widget {
            id: "fx".into(),
            kind: Kind::Fx,
            label: "FX".into(),
            icon: None,
            min: 0.0,
            max: 0.0,
            step: 1.0,
            backend: Backend::Mqtt(MqttWidget {
                topic: Some("led/fx".into()),
                payload: None,
                payload_on: None,
                payload_off: None,
                payload_toggle: None,
                payload_up: None,
                payload_down: None,
                payload_press: Some("random".into()),
                state_topic: Some("led/fx/state".into()),
                field: None,
                unit: None,
                decimals: None,
                qos: 0,
                retain: false,
            }),
        };
        let p = |cmd| match action_fx(&w, cmd).unwrap() {
            Action::Mqtt { payload, .. } => payload,
            a => panic!("{a:?}"),
        };
        assert_eq!(p(FxCmd::Up), "+");
        assert_eq!(p(FxCmd::Down), "-");
        assert_eq!(p(FxCmd::Press), "random");
        assert_eq!(FxCmd::parse("!"), Some(FxCmd::Press));
        assert_eq!(FxCmd::parse("x"), None);
        assert!(matches!(action(&w, None, &c), Err(ActError::BadValue(_))));
        assert_eq!(view(&w, &c).state, TileState::Pending);
        c.mqtt_set("led/fx/state", MqttValue::new(b"Rainbow"));
        assert_eq!(view(&w, &c).text, "Rainbow");
    }

    #[test]
    fn fx_ha_fills_symbol_as_text() {
        let w = Widget {
            id: "fx".into(),
            kind: Kind::Fx,
            label: "FX".into(),
            icon: None,
            min: 0.0,
            max: 0.0,
            step: 1.0,
            backend: Backend::Ha(HaWidget {
                entity: Some("light.strip".into()),
                service: Some(("script".into(), "fx".into())),
                data: json!({"step": "{value}"}),
                attribute: Some("effect".into()),
                scale: None,
                unit: None,
            }),
        };
        assert_eq!(
            action_fx(&w, FxCmd::Down).unwrap(),
            Action::Ha {
                domain: "script".into(),
                service: "fx".into(),
                data: json!({"step": "-"}),
                entity: Some("light.strip".into())
            }
        );
    }

    #[test]
    fn offline_wins() {
        let c = Cache::new();
        assert_eq!(view(&slider_ha(), &c).state, TileState::Offline);
    }
}
