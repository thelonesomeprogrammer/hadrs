//! `hadrs.toml`: parsing, validation and the resolved runtime config.
//!
//! The whole file is checked at startup; the first problem stops hadrs with
//! `file:line: key: message`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::net::IpAddr;

use ipnet::IpNet;
use serde::Deserialize;
use serde_json::Value;
use toml::Spanned;

// ---------------------------------------------------------------- raw TOML

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    server: Spanned<RawServer>,
    proxy: Spanned<RawProxy>,
    ha: Option<Spanned<RawHa>>,
    mqtt: Option<Spanned<RawMqtt>>,
    #[serde(default)]
    allowlist: BTreeMap<String, Spanned<RawAllow>>,
    #[serde(default)]
    theme: ThemeOverrides,
    #[serde(default)]
    device: Vec<Spanned<RawDevice>>,
    #[serde(default)]
    widget: Vec<Spanned<RawWidget>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawServer {
    #[serde(default = "default_listen")]
    listen: String,
    public_host: String,
    lan_host: String,
}

fn default_listen() -> String {
    "0.0.0.0:8123".into()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProxy {
    trusted: Vec<Spanned<String>>,
    secret_env: String,
    #[serde(default = "default_user_header")]
    user_header: String,
}

fn default_user_header() -> String {
    "Remote-User".into()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawHa {
    url: String,
    token_env: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMqtt {
    host: String,
    #[serde(default = "default_mqtt_port")]
    port: u16,
    #[serde(default = "default_client_id")]
    client_id: String,
    username_env: Option<String>,
    password_env: Option<String>,
    #[serde(default)]
    tls: bool,
}

fn default_mqtt_port() -> u16 {
    1883
}
fn default_client_id() -> String {
    "hadrs".into()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAllow {
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDevice {
    name: String,
    match_ip: Option<IpAddr>,
    match_ua: Option<String>,
    tier: Option<String>,
    #[serde(default = "default_poll")]
    poll_s: u32,
    adapter: Option<String>,
    columns: Option<u32>,
    #[serde(default)]
    no_horizontal_gestures: bool,
    #[serde(default)]
    theme: ThemeOverrides,
    widgets: Option<Vec<String>>,
}

fn default_poll() -> u32 {
    10
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawWidget {
    id: String,
    kind: String,
    label: String,
    icon: Option<String>,
    min: Option<f64>,
    max: Option<f64>,
    step: Option<f64>,
    ha: Option<RawHaTarget>,
    mqtt: Option<RawMqttTarget>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawHaTarget {
    entity: Option<String>,
    service: Option<String>,
    data: Option<Value>,
    attribute: Option<String>,
    scale: Option<[f64; 2]>,
    unit: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMqttTarget {
    topic: Option<String>,
    payload: Option<String>,
    payload_on: Option<String>,
    payload_off: Option<String>,
    payload_toggle: Option<String>,
    payload_up: Option<String>,
    payload_down: Option<String>,
    payload_press: Option<String>,
    state_topic: Option<String>,
    field: Option<String>,
    unit: Option<String>,
    decimals: Option<u32>,
    #[serde(default)]
    qos: u8,
    #[serde(default)]
    retain: bool,
}

/// Theme fields; every one overrides the preset (or the global `[theme]`).
#[derive(Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ThemeOverrides {
    pub preset: Option<String>,
    pub background: Option<String>,
    pub card: Option<String>,
    pub text: Option<String>,
    pub text_secondary: Option<String>,
    pub accent: Option<String>,
    pub on: Option<String>,
    pub off: Option<String>,
    pub unavailable: Option<String>,
    pub offline: Option<String>,
    pub radius_px: Option<u32>,
    pub font_scale: Option<f64>,
    pub tile_px: Option<u32>,
    pub columns: Option<u32>,
    pub icons: Option<bool>,
}

impl ThemeOverrides {
    /// `self` with every field `over` sets replaced.
    pub fn merged(&self, over: &ThemeOverrides) -> ThemeOverrides {
        macro_rules! m { ($($f:ident),*) => { ThemeOverrides { $($f: over.$f.clone().or_else(|| self.$f.clone()),)* } } }
        m!(
            preset,
            background,
            card,
            text,
            text_secondary,
            accent,
            on,
            off,
            unavailable,
            offline,
            radius_px,
            font_scale,
            tile_px,
            columns,
            icons
        )
    }
}

// ---------------------------------------------------------------- resolved

/// A secret read from the environment. Never printed.
#[derive(Clone)]
pub struct Secret(String);

impl Secret {
    pub fn new(s: impl Into<String>) -> Self {
        Secret(s.into())
    }
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(***)")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Tier {
    T0,
    T1,
    T2,
}

impl Tier {
    pub fn as_str(self) -> &'static str {
        match self {
            Tier::T0 => "T0",
            Tier::T1 => "T1",
            Tier::T2 => "T2",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Button,
    Toggle,
    Slider,
    Sensor,
    /// Three buttons: − sends `-`, + sends `+`, the title sends `!`.
    Fx,
}

#[derive(Debug, Clone)]
pub struct HaWidget {
    pub entity: Option<String>,
    /// (domain, service)
    pub service: Option<(String, String)>,
    pub data: Value,
    pub attribute: Option<String>,
    pub scale: Option<(f64, f64)>,
    pub unit: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MqttWidget {
    pub topic: Option<String>,
    pub payload: Option<String>,
    pub payload_on: Option<String>,
    pub payload_off: Option<String>,
    pub payload_toggle: Option<String>,
    /// fx: what +, − and the title send (default `+`, `-`, `!`).
    pub payload_up: Option<String>,
    pub payload_down: Option<String>,
    pub payload_press: Option<String>,
    pub state_topic: Option<String>,
    pub field: Option<String>,
    pub unit: Option<String>,
    pub decimals: Option<u32>,
    pub qos: u8,
    pub retain: bool,
}

#[derive(Debug, Clone)]
pub enum Backend {
    Ha(HaWidget),
    Mqtt(MqttWidget),
}

#[derive(Debug, Clone)]
pub struct Widget {
    pub id: String,
    pub kind: Kind,
    pub label: String,
    pub icon: Option<String>,
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub backend: Backend,
}

#[derive(Debug, Clone)]
pub struct Device {
    pub name: String,
    pub match_ip: Option<IpAddr>,
    pub match_ua: Option<String>,
    pub tier: Tier,
    pub poll_s: u32,
    pub adapter_ha: bool,
    pub columns: u32,
    pub no_horizontal_gestures: bool,
    /// Global `[theme]` merged with the device's own overrides.
    pub theme: ThemeOverrides,
    /// Indices into `Config::widgets`, in grid order.
    pub widgets: Vec<usize>,
}

#[derive(Debug, Clone)]
pub struct HaConfig {
    pub url: String,
    pub token: Secret,
}

#[derive(Debug, Clone)]
pub struct MqttConfig {
    pub host: String,
    pub port: u16,
    pub client_id: String,
    pub username: Option<String>,
    pub password: Option<Secret>,
    pub tls: bool,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub listen: String,
    pub public_host: String,
    pub lan_host: String,
    pub trusted: Vec<IpNet>,
    pub proxy_secret: Secret,
    pub user_header: String,
    pub ha: Option<HaConfig>,
    pub mqtt: Option<MqttConfig>,
    /// LAN HTTP allowlist: client IP → device name.
    pub allowlist: HashMap<IpAddr, String>,
    pub widgets: Vec<Widget>,
    pub widget_index: HashMap<String, usize>,
    pub devices: Vec<Device>,
    /// Index of the `default` device.
    pub default_device: usize,
}

impl Config {
    pub fn widget(&self, id: &str) -> Option<&Widget> {
        self.widget_index.get(id).map(|&i| &self.widgets[i])
    }

    /// HA entity ids any widget reads or targets.
    pub fn ha_entities(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .widgets
            .iter()
            .filter_map(|w| match &w.backend {
                Backend::Ha(h) => h.entity.clone(),
                _ => None,
            })
            .collect();
        v.sort();
        v.dedup();
        v
    }

    /// MQTT state topics to subscribe to.
    pub fn mqtt_state_topics(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .widgets
            .iter()
            .filter_map(|w| match &w.backend {
                Backend::Mqtt(m) => m.state_topic.clone(),
                _ => None,
            })
            .collect();
        v.sort();
        v.dedup();
        v
    }

    pub fn uses_ha_adapter(&self) -> bool {
        self.devices.iter().any(|d| d.adapter_ha)
    }
}

// ---------------------------------------------------------------- errors

#[derive(Debug, Clone, PartialEq)]
pub struct ConfigError {
    pub file: String,
    pub line: usize,
    pub key: String,
    pub msg: String,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}: {}", self.file, self.line, self.key, self.msg)
    }
}

impl std::error::Error for ConfigError {}

struct Ctx<'a> {
    file: &'a str,
    src: &'a str,
}

impl Ctx<'_> {
    fn line(&self, offset: usize) -> usize {
        self.src[..offset.min(self.src.len())]
            .bytes()
            .filter(|&b| b == b'\n')
            .count()
            + 1
    }
    fn err(&self, offset: usize, key: impl Into<String>, msg: impl Into<String>) -> ConfigError {
        ConfigError {
            file: self.file.into(),
            line: self.line(offset),
            key: key.into(),
            msg: msg.into(),
        }
    }
}

// ---------------------------------------------------------------- loading

/// Load from disk, reading secrets from the process environment.
pub fn load(path: &str) -> Result<Config, ConfigError> {
    let src = std::fs::read_to_string(path).map_err(|e| ConfigError {
        file: path.into(),
        line: 0,
        key: "-".into(),
        msg: format!("cannot read: {e}"),
    })?;
    parse(&src, path, &|k| std::env::var(k).ok())
}

/// Parse and validate `src`; `env` looks up environment variables.
pub fn parse(
    src: &str,
    file: &str,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<Config, ConfigError> {
    let cx = Ctx { file, src };
    let raw: Raw = toml::from_str(src).map_err(|e| {
        let off = e.span().map(|s| s.start).unwrap_or(0);
        cx.err(off, "-", e.message().trim().to_string())
    })?;

    let need_env = |off: usize, key: &str, name: &str| -> Result<String, ConfigError> {
        match env(name) {
            Some(v) if !v.is_empty() => Ok(v),
            _ => Err(cx.err(off, key, format!("environment variable {name} is not set"))),
        }
    };

    // [server]
    let so = raw.server.span().start;
    let server = raw.server.into_inner();
    for (k, v) in [
        ("server.public_host", &server.public_host),
        ("server.lan_host", &server.lan_host),
    ] {
        if v.is_empty() || v.contains('/') || v.contains(':') {
            return Err(cx.err(so, k, "must be a bare host name"));
        }
    }

    // [proxy]
    let po = raw.proxy.span().start;
    let proxy = raw.proxy.into_inner();
    let mut trusted = Vec::new();
    for t in &proxy.trusted {
        let s = t.get_ref();
        let net = s
            .parse::<IpNet>()
            .or_else(|_| s.parse::<IpAddr>().map(IpNet::from))
            .map_err(|_| {
                cx.err(
                    t.span().start,
                    "proxy.trusted",
                    format!("{s:?} is not an IP or CIDR"),
                )
            })?;
        trusted.push(net);
    }
    if trusted.is_empty() && !server.listen.starts_with("unix:") {
        return Err(cx.err(po, "proxy.trusted", "needs at least one proxy address"));
    }
    let proxy_secret = Secret(need_env(po, "proxy.secret_env", &proxy.secret_env)?);
    if proxy.user_header.is_empty()
        || axum::http::HeaderName::try_from(proxy.user_header.as_str()).is_err()
    {
        return Err(cx.err(po, "proxy.user_header", "not a valid header name"));
    }

    // [ha]
    let ha = match raw.ha {
        None => None,
        Some(h) => {
            let off = h.span().start;
            let h = h.into_inner();
            if !(h.url.starts_with("http://")
                || h.url.starts_with("https://")
                || h.url.starts_with("ws://")
                || h.url.starts_with("wss://"))
            {
                return Err(cx.err(
                    off,
                    "ha.url",
                    "must start with http://, https://, ws:// or wss://",
                ));
            }
            Some(HaConfig {
                url: h.url,
                token: Secret(need_env(off, "ha.token_env", &h.token_env)?),
            })
        }
    };

    // [mqtt]
    let mqtt = match raw.mqtt {
        None => None,
        Some(m) => {
            let off = m.span().start;
            let m = m.into_inner();
            let username = m
                .username_env
                .as_deref()
                .map(|n| need_env(off, "mqtt.username_env", n))
                .transpose()?;
            let password = m
                .password_env
                .as_deref()
                .map(|n| need_env(off, "mqtt.password_env", n))
                .transpose()?
                .map(Secret);
            Some(MqttConfig {
                host: m.host,
                port: m.port,
                client_id: m.client_id,
                username,
                password,
                tls: m.tls,
            })
        }
    };

    // [allowlist]
    let mut allowlist = HashMap::new();
    for (k, v) in &raw.allowlist {
        let off = v.span().start;
        let key = format!("allowlist.\"{k}\"");
        let ip = if let Ok(net) = k.parse::<IpNet>() {
            if net.prefix_len() != net.max_prefix_len() {
                return Err(cx.err(
                    off,
                    key,
                    "must be a single host (/32 or /128), never a subnet",
                ));
            }
            net.addr()
        } else if let Ok(ip) = k.parse::<IpAddr>() {
            ip
        } else {
            return Err(cx.err(off, key, "not an IP address"));
        };
        let name = v.get_ref().name.clone();
        if name.is_empty() {
            return Err(cx.err(off, key, "needs a device name"));
        }
        allowlist.insert(ip, name);
    }

    // [theme]
    check_theme(&cx, 0, "theme", &raw.theme)?;

    // [[widget]]
    let mut widgets = Vec::new();
    let mut widget_index = HashMap::new();
    for sw in &raw.widget {
        let off = sw.span().start;
        let w = sw.get_ref();
        let key = |f: &str| format!("widget.{}.{f}", w.id);
        if w.id.is_empty()
            || !w
                .id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(cx.err(
                off,
                "widget.id",
                format!("{:?}: use letters, digits, _ and -", w.id),
            ));
        }
        if widget_index.contains_key(&w.id) {
            return Err(cx.err(off, "widget.id", format!("duplicate widget id {:?}", w.id)));
        }
        let kind = match w.kind.as_str() {
            "button" => Kind::Button,
            "toggle" => Kind::Toggle,
            "slider" => Kind::Slider,
            "sensor" => Kind::Sensor,
            "fx" => Kind::Fx,
            o => {
                return Err(cx.err(
                    off,
                    key("kind"),
                    format!("unknown kind {o:?} (button, toggle, slider, sensor, fx)"),
                ));
            }
        };
        let (min, max, step) = if kind == Kind::Slider {
            let (Some(min), Some(max)) = (w.min, w.max) else {
                return Err(cx.err(off, key("min"), "a slider needs min and max"));
            };
            let step = w.step.unwrap_or(1.0);
            if min >= max || !min.is_finite() || !max.is_finite() {
                return Err(cx.err(off, key("max"), "max must be greater than min"));
            }
            if step.is_nan() || step <= 0.0 || step > max - min {
                return Err(cx.err(
                    off,
                    key("step"),
                    "step must be positive and no larger than max - min",
                ));
            }
            (min, max, step)
        } else {
            (0.0, 0.0, 1.0)
        };
        if let Some(icon) = &w.icon
            && !crate::icons::exists(icon)
        {
            return Err(cx.err(
                off,
                key("icon"),
                format!(
                    "unknown icon {icon:?} (built-in: {})",
                    crate::icons::NAMES.join(", ")
                ),
            ));
        }
        let backend = match (&w.ha, &w.mqtt) {
            (Some(_), Some(_)) => {
                return Err(cx.err(off, &w.id, "set either ha or mqtt, not both"));
            }
            (None, None) => return Err(cx.err(off, &w.id, "needs an ha or mqtt target")),
            (Some(h), None) => {
                if ha.is_none() {
                    return Err(cx.err(off, key("ha"), "HA widget but no [ha] section"));
                }
                if h.entity.is_none() && !matches!(kind, Kind::Button | Kind::Fx) {
                    return Err(cx.err(off, key("ha.entity"), "missing entity"));
                }
                let service = match (&h.service, kind) {
                    (None, Kind::Sensor) => None,
                    (None, _) => {
                        return Err(cx.err(
                            off,
                            key("ha.service"),
                            "missing service (for example light.turn_on)",
                        ));
                    }
                    (Some(_), Kind::Sensor) => {
                        return Err(cx.err(off, key("ha.service"), "a sensor takes no service"));
                    }
                    (Some(s), _) => match s.split_once('.') {
                        Some((d, s)) if !d.is_empty() && !s.is_empty() => {
                            Some((d.to_string(), s.to_string()))
                        }
                        _ => {
                            return Err(cx.err(
                                off,
                                key("ha.service"),
                                format!("{s:?} is not domain.service"),
                            ));
                        }
                    },
                };
                let data = h.data.clone().unwrap_or(Value::Object(Default::default()));
                if !data.is_object() {
                    return Err(cx.err(off, key("ha.data"), "must be a table"));
                }
                if kind == Kind::Slider && !contains_value(&data) {
                    return Err(cx.err(
                        off,
                        key("ha.data"),
                        "a slider's data needs a \"{value}\" placeholder",
                    ));
                }
                if kind == Kind::Fx && !contains_value(&data) {
                    return Err(cx.err(
                        off,
                        key("ha.data"),
                        "an fx widget's data needs a \"{value}\" placeholder (filled with +, - or !)",
                    ));
                }
                let scale = match h.scale {
                    Some([a, b]) if a == b => {
                        return Err(cx.err(off, key("ha.scale"), "the two ends must differ"));
                    }
                    Some([a, b]) => Some((a, b)),
                    None => None,
                };
                Backend::Ha(HaWidget {
                    entity: h.entity.clone(),
                    service,
                    data,
                    attribute: h.attribute.clone(),
                    scale,
                    unit: h.unit.clone(),
                })
            }
            (None, Some(m)) => {
                if mqtt.is_none() {
                    return Err(cx.err(off, key("mqtt"), "MQTT widget but no [mqtt] section"));
                }
                if m.qos > 2 {
                    return Err(cx.err(off, key("mqtt.qos"), "must be 0, 1 or 2"));
                }
                if kind != Kind::Sensor && m.topic.as_deref().unwrap_or("").is_empty() {
                    return Err(cx.err(off, key("mqtt.topic"), "missing topic"));
                }
                if let Some(t) = &m.topic
                    && (t.contains('+') || t.contains('#'))
                {
                    return Err(cx.err(off, key("mqtt.topic"), "no wildcards in a publish topic"));
                }
                match kind {
                    Kind::Sensor if m.state_topic.is_none() => {
                        return Err(cx.err(
                            off,
                            key("mqtt.state_topic"),
                            "a sensor needs a state_topic",
                        ));
                    }
                    Kind::Button if m.payload.is_none() => {
                        return Err(cx.err(off, key("mqtt.payload"), "a button needs a payload"));
                    }
                    Kind::Slider if !m.payload.as_deref().unwrap_or("").contains("{value}") => {
                        return Err(cx.err(
                            off,
                            key("mqtt.payload"),
                            "a slider needs a payload template with {value}",
                        ));
                    }
                    Kind::Toggle => {
                        if m.payload_toggle.is_none()
                            && (m.payload_on.is_none() || m.payload_off.is_none())
                        {
                            return Err(cx.err(
                                off,
                                key("mqtt.payload_on"),
                                "a toggle needs payload_on and payload_off, or payload_toggle",
                            ));
                        }
                        if m.payload_toggle.is_none() && m.state_topic.is_none() {
                            return Err(cx.err(
                                off,
                                key("mqtt.state_topic"),
                                "a toggle without payload_toggle needs a state_topic",
                            ));
                        }
                        if m.state_topic.is_some() && m.payload_on.is_none() {
                            return Err(cx.err(
                                off,
                                key("mqtt.payload_on"),
                                "needed to tell on from off",
                            ));
                        }
                    }
                    _ => {}
                }
                Backend::Mqtt(MqttWidget {
                    topic: m.topic.clone(),
                    payload: m.payload.clone(),
                    payload_on: m.payload_on.clone(),
                    payload_off: m.payload_off.clone(),
                    payload_toggle: m.payload_toggle.clone(),
                    payload_up: m.payload_up.clone(),
                    payload_down: m.payload_down.clone(),
                    payload_press: m.payload_press.clone(),
                    state_topic: m.state_topic.clone(),
                    field: m.field.clone(),
                    unit: m.unit.clone(),
                    decimals: m.decimals,
                    qos: m.qos,
                    retain: m.retain,
                })
            }
        };
        widget_index.insert(w.id.clone(), widgets.len());
        widgets.push(Widget {
            id: w.id.clone(),
            kind,
            label: w.label.clone(),
            icon: w.icon.clone(),
            min,
            max,
            step,
            backend,
        });
    }

    // [[device]]
    let mut devices: Vec<Device> = Vec::new();
    let mut names = HashSet::new();
    for sd in &raw.device {
        let off = sd.span().start;
        let d = sd.get_ref();
        let key = |f: &str| format!("device.{}.{f}", d.name);
        if d.name.is_empty() || !names.insert(d.name.clone()) {
            return Err(cx.err(
                off,
                "device.name",
                format!("missing or duplicate device name {:?}", d.name),
            ));
        }
        let tier = match d.tier.as_deref() {
            None | Some("T0") => Tier::T0,
            Some("T1") => Tier::T1,
            Some("T2") => Tier::T2,
            Some(o) => return Err(cx.err(off, key("tier"), format!("{o:?} is not T0, T1 or T2"))),
        };
        let adapter_ha = match d.adapter.as_deref() {
            None => false,
            Some("ha") => true,
            Some(o) => {
                return Err(cx.err(
                    off,
                    key("adapter"),
                    format!("unknown adapter {o:?} (only \"ha\")"),
                ));
            }
        };
        if d.poll_s == 0 || d.poll_s > 3600 {
            return Err(cx.err(off, key("poll_s"), "must be 1 to 3600"));
        }
        check_theme(&cx, off, &key("theme"), &d.theme)?;
        let theme = raw.theme.merged(&d.theme);
        let columns = d.columns.or(theme.columns).unwrap_or(3);
        if columns == 0 || columns > 12 {
            return Err(cx.err(off, key("columns"), "must be 1 to 12"));
        }
        let ws = match &d.widgets {
            None => (0..widgets.len()).collect(),
            Some(list) => {
                let mut v = Vec::new();
                for id in list {
                    match widget_index.get(id) {
                        Some(&i) => v.push(i),
                        None => {
                            return Err(cx.err(
                                off,
                                key("widgets"),
                                format!("unknown widget id {id:?}"),
                            ));
                        }
                    }
                }
                v
            }
        };
        devices.push(Device {
            name: d.name.clone(),
            match_ip: d.match_ip,
            match_ua: d.match_ua.clone(),
            tier,
            poll_s: d.poll_s,
            adapter_ha,
            columns,
            no_horizontal_gestures: d.no_horizontal_gestures,
            theme,
            widgets: ws,
        });
    }
    let default_device = match devices.iter().position(|d| d.name == "default") {
        Some(i) => i,
        None => {
            let theme = raw.theme.clone();
            devices.push(Device {
                name: "default".into(),
                match_ip: None,
                match_ua: None,
                tier: Tier::T0,
                poll_s: 10,
                adapter_ha: false,
                columns: theme.columns.unwrap_or(3),
                no_horizontal_gestures: false,
                theme,
                widgets: (0..widgets.len()).collect(),
            });
            devices.len() - 1
        }
    };

    Ok(Config {
        listen: server.listen,
        public_host: server.public_host.to_ascii_lowercase(),
        lan_host: server.lan_host.to_ascii_lowercase(),
        trusted,
        proxy_secret,
        user_header: proxy.user_header,
        ha,
        mqtt,
        allowlist,
        widgets,
        widget_index,
        devices,
        default_device,
    })
}

fn contains_value(v: &Value) -> bool {
    match v {
        Value::String(s) => s.contains("{value}"),
        Value::Array(a) => a.iter().any(contains_value),
        Value::Object(o) => o.values().any(contains_value),
        _ => false,
    }
}

fn check_theme(cx: &Ctx, off: usize, key: &str, t: &ThemeOverrides) -> Result<(), ConfigError> {
    if let Some(p) = &t.preset
        && crate::theme::preset(p).is_none()
    {
        return Err(cx.err(
            off,
            format!("{key}.preset"),
            format!("unknown preset {p:?} (ha-dark, ha-light)"),
        ));
    }
    for (name, c) in [
        ("background", &t.background),
        ("card", &t.card),
        ("text", &t.text),
        ("text_secondary", &t.text_secondary),
        ("accent", &t.accent),
        ("on", &t.on),
        ("off", &t.off),
        ("unavailable", &t.unavailable),
        ("offline", &t.offline),
    ] {
        if let Some(c) = c
            && !crate::theme::valid_color(c)
        {
            return Err(cx.err(
                off,
                format!("{key}.{name}"),
                format!("{c:?} is not a #rgb or #rrggbb colour"),
            ));
        }
    }
    if let Some(f) = t.font_scale
        && !(0.5..=3.0).contains(&f)
    {
        return Err(cx.err(off, format!("{key}.font_scale"), "must be 0.5 to 3.0"));
    }
    if let Some(p) = t.tile_px
        && !(40..=400).contains(&p)
    {
        return Err(cx.err(off, format!("{key}.tile_px"), "must be 40 to 400"));
    }
    if let Some(r) = t.radius_px
        && r > 64
    {
        return Err(cx.err(off, format!("{key}.radius_px"), "must be 0 to 64"));
    }
    Ok(())
}
