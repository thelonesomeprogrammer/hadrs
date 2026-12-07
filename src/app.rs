//! Shared state, routes and handlers.
//!
//! Every response body is built in full before it is sent, so hyper sets a
//! fixed `Content-Length` and never chunks (the Shelly's native client gives
//! up on chunked responses). gzip is done here, not by a streaming layer.

use std::collections::HashMap;
use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use flate2::Compression;
use flate2::write::GzEncoder;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tracing::{debug, info, trace};

use crate::config::{Config, Kind, Tier};
use crate::guard::{self, Client};
use crate::render::{self, Profile};
use crate::state::Cache;
use crate::widget::{self, ActError, Action, FxCmd};

/// Where taps go.
#[derive(Default, Clone)]
pub struct Handoff {
    pub ha: Option<mpsc::Sender<Value>>,
    pub mqtt: Option<rumqttc::AsyncClient>,
}

#[derive(Debug, PartialEq)]
pub enum SendError {
    Down,
}

impl Handoff {
    /// Send one message, without waiting for any result.
    pub fn send(&self, cache: &Cache, a: &Action) -> Result<(), SendError> {
        match a {
            Action::Ha {
                domain,
                service,
                data,
                entity,
            } => {
                let tx = self.ha.as_ref().ok_or(SendError::Down)?;
                if !cache.ha_up() {
                    return Err(SendError::Down);
                }
                tx.try_send(crate::ha::call_service(
                    domain,
                    service,
                    data,
                    entity.as_deref(),
                ))
                .map_err(|_| SendError::Down)
            }
            Action::Mqtt {
                topic,
                payload,
                qos,
                retain,
            } => {
                let c = self.mqtt.as_ref().ok_or(SendError::Down)?;
                if !cache.mqtt_up() {
                    return Err(SendError::Down);
                }
                c.try_publish(
                    topic.clone(),
                    crate::mqtt::qos(*qos),
                    *retain,
                    payload.clone().into_bytes(),
                )
                .map_err(|_| SendError::Down)
            }
        }
    }
}

struct Rendered {
    version: u64,
    etag: String,
    plain: Bytes,
    gz: Bytes,
}

/// Key: (device, tier, forced T0, fragment)
type PageKey = (usize, Tier, bool, bool);

pub struct App {
    pub cfg: Config,
    pub cache: Arc<Cache>,
    pub handoff: Handoff,
    pub profiles: Vec<Profile>,
    rendered: Mutex<HashMap<PageKey, Arc<Rendered>>>,
    favicon: Bytes,
}

impl App {
    pub fn new(cfg: Config, cache: Arc<Cache>, handoff: Handoff) -> Arc<App> {
        let profiles = Profile::build_all(&cfg);
        let favicon = Bytes::from(favicon_ico(&cfg));
        Arc::new(App {
            cfg,
            cache,
            handoff,
            profiles,
            rendered: Mutex::new(HashMap::new()),
            favicon,
        })
    }

    pub fn healthy(&self) -> bool {
        (self.cfg.ha.is_none() || self.cache.ha_up())
            && (self.cfg.mqtt.is_none() || self.cache.mqtt_up())
    }

    /// From the content, so a change elsewhere in the cache that leaves
    /// this grid as it was still gets a 304.
    fn etag(body: &[u8], key: PageKey) -> String {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        body.hash(&mut h);
        let sum = h.finish();
        let (d, t, f, frag) = key;
        format!(
            "W/\"{sum:016x}.{d}.{}{}{}\"",
            t.as_str(),
            if f { "f" } else { "" },
            if frag { "g" } else { "p" }
        )
    }

    /// Render (or reuse) a page or grid for this cache version.
    fn rendered(&self, key: PageKey) -> Arc<Rendered> {
        let version = self.cache.version();
        if let Some(r) = self.rendered.lock().unwrap().get(&key)
            && r.version == version
        {
            return r.clone();
        }
        let (device, tier, forced_t0, frag) = key;
        let cx = render::Ctx {
            cfg: &self.cfg,
            cache: &self.cache,
            device,
            profile: &self.profiles[device],
            tier,
            forced_t0,
        };
        let html = if frag {
            render::grid(&cx)
        } else {
            let grid = self.rendered((device, tier, forced_t0, true));
            render::page(&cx, &grid.etag)
        };
        let plain = Bytes::from(html);
        let gz = Bytes::from(gzip(&plain));
        let r = Arc::new(Rendered {
            version,
            etag: Self::etag(&plain, key),
            plain,
            gz,
        });
        self.rendered.lock().unwrap().insert(key, r.clone());
        r
    }

    /// For benchmarks: render a page without the cache.
    pub fn render_uncached(&self, device: usize, tier: Tier, frag: bool) -> String {
        let cx = render::Ctx {
            cfg: &self.cfg,
            cache: &self.cache,
            device,
            profile: &self.profiles[device],
            tier,
            forced_t0: false,
        };
        if frag {
            render::grid(&cx)
        } else {
            render::page(&cx, "x")
        }
    }
}

pub fn gzip(b: &[u8]) -> Vec<u8> {
    let mut e = GzEncoder::new(Vec::with_capacity(b.len() / 3 + 64), Compression::new(6));
    e.write_all(b).expect("gzip into Vec");
    e.finish().expect("gzip into Vec")
}

pub fn router(app: Arc<App>) -> Router {
    let mut r = Router::new()
        .route("/", get(index))
        .route("/act/{id}", post(act))
        .route("/perf", post(perf))
        .route("/favicon.ico", get(favicon))
        .route("/healthz", get(healthz));
    if app.cfg.uses_ha_adapter() {
        r = r.merge(crate::adapter_ha::routes());
    }
    r.fallback(not_found)
        .layer(middleware::from_fn(log_request))
        .layer(middleware::from_fn_with_state(
            app.clone(),
            guard::middleware,
        ))
        .with_state(app)
}

async fn log_request(req: Request, next: Next) -> Response {
    let start = Instant::now();
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let who = req
        .extensions()
        .get::<Client>()
        .map(|c| (c.who.clone(), c.device));
    let res = next.run(req).await;
    debug!(
        target: "hadrs::http",
        "{method} {path} {} {:.2}ms {}",
        res.status().as_u16(),
        start.elapsed().as_secs_f64() * 1000.0,
        who.map(|(w, d)| format!("{w}#{d}")).unwrap_or_else(|| "-".into())
    );
    res
}

async fn not_found() -> Response {
    (StatusCode::NOT_FOUND, "not found\n").into_response()
}

#[derive(Deserialize, Default)]
struct PageQuery {
    frag: Option<String>,
    t: Option<String>,
    /// Fragment polls only: hold a 304 for up to this many ms, answering as
    /// soon as the grid changes.
    wait: Option<u64>,
}

/// The longest a fragment poll is held.
const MAX_WAIT_MS: u64 = 30_000;

fn accepts_gzip(h: &HeaderMap) -> bool {
    h.get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .any(|e| {
            let mut p = e.trim().split(';');
            let name = p.next().unwrap_or("").trim();
            let q0 = p.any(|x| matches!(x.trim(), "q=0" | "q=0.0" | "q=0.00" | "q=0.000"));
            (name.eq_ignore_ascii_case("gzip") || name == "*") && !q0
        })
}

fn client_tier(app: &App, c: &Client, q: &PageQuery) -> (Tier, bool) {
    if q.t.as_deref() == Some("0") {
        (Tier::T0, true)
    } else {
        (app.cfg.devices[c.device].tier, false)
    }
}

async fn index(
    State(app): State<Arc<App>>,
    client: axum::Extension<Client>,
    Query(q): Query<PageQuery>,
    headers: HeaderMap,
) -> Response {
    let (tier, forced) = client_tier(&app, &client, &q);
    let frag = q.frag.as_deref() == Some("1");
    let key = (client.device, tier, forced, frag);
    let inm = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let fresh = |r: &Rendered| {
        inm.as_deref()
            .is_some_and(|v| v.split(',').any(|e| e.trim() == r.etag))
    };
    let mut r = app.rendered(key);
    // A held poll: wait for this grid to change, not just the cache.
    let wait = q.wait.filter(|_| frag).unwrap_or(0).min(MAX_WAIT_MS);
    if wait > 0 && fresh(&r) {
        let until = Instant::now() + Duration::from_millis(wait);
        while fresh(&r) {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() || !app.cache.changed_since(r.version, left).await {
                break;
            }
            r = app.rendered(key);
        }
    }
    let mut res = if fresh(&r) {
        StatusCode::NOT_MODIFIED.into_response()
    } else if accepts_gzip(&headers) {
        let mut res = r.gz.clone().into_response();
        res.headers_mut()
            .insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        res
    } else {
        r.plain.clone().into_response()
    };
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    h.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    if let Ok(v) = HeaderValue::from_str(&r.etag) {
        h.insert(header::ETAG, v);
    }
    res
}

#[derive(Deserialize, Default)]
struct ActQuery {
    t: Option<String>,
}

async fn act(
    State(app): State<Arc<App>>,
    client: axum::Extension<Client>,
    Path(id): Path<String>,
    Query(q): Query<ActQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    trace!(target: "hadrs::http", "act {id} body={:?}", String::from_utf8_lossy(&body));
    let fetch = headers.get("x-hadrs-fetch").is_some_and(|v| v == "1");
    let Some(w) = app.cfg.widget(&id) else {
        return (StatusCode::BAD_REQUEST, "unknown widget\n").into_response();
    };
    let form: HashMap<String, String> = serde_urlencoded::from_bytes(&body).unwrap_or_default();
    let result = if w.kind == Kind::Fx {
        // fx posts its button as `value`: +, - or !.
        match form.get("value").and_then(|s| FxCmd::parse(s.trim())) {
            Some(cmd) => widget::action_fx(w, cmd),
            None => Err(ActError::BadValue("value must be +, - or !")),
        }
    } else {
        let value = match form
            .get("value")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            None => None,
            Some(s) => match s.parse::<f64>() {
                Ok(v) => Some(v),
                Err(_) => return (StatusCode::BAD_REQUEST, "bad value\n").into_response(),
            },
        };
        widget::action(w, value, &app.cache)
    };
    let action = match result {
        Ok(a) => a,
        Err(ActError::BadValue(why)) | Err(ActError::NotActionable(why)) => {
            debug!(target: "hadrs::act", "{id}: refused: {why}");
            // A known widget whose back end is down is a 503, not a 400.
            if matches!(
                widget::view(w, &app.cache).state,
                widget::TileState::Offline
            ) {
                return (StatusCode::SERVICE_UNAVAILABLE, "back end offline\n").into_response();
            }
            return (StatusCode::BAD_REQUEST, format!("{why}\n")).into_response();
        }
    };
    if app.handoff.send(&app.cache, &action).is_err() {
        debug!(target: "hadrs::act", "{id}: back end down, 503");
        return (StatusCode::SERVICE_UNAVAILABLE, "back end offline\n").into_response();
    }
    debug!(target: "hadrs::act", "{id} by {}: {:?}", client.who, action);
    if fetch {
        StatusCode::NO_CONTENT.into_response()
    } else {
        let to = if q.t.as_deref() == Some("0") {
            "/?t=0"
        } else {
            "/"
        };
        (StatusCode::SEE_OTHER, [(header::LOCATION, to)]).into_response()
    }
}

async fn perf(client: axum::Extension<Client>, body: Bytes) -> Response {
    let body = &body[..body.len().min(1024)];
    match serde_json::from_slice::<Value>(body) {
        Ok(v) => debug!(target: "hadrs::perf", "{} {}", client.who, v),
        Err(_) => {
            debug!(target: "hadrs::perf", "{} raw {:?}", client.who, String::from_utf8_lossy(body))
        }
    }
    StatusCode::NO_CONTENT.into_response()
}

async fn favicon(State(app): State<Arc<App>>) -> Response {
    (
        [
            (header::CONTENT_TYPE, "image/x-icon"),
            (header::CACHE_CONTROL, "public, max-age=604800"),
        ],
        app.favicon.clone(),
    )
        .into_response()
}

async fn healthz(State(app): State<Arc<App>>) -> Response {
    if app.healthy() {
        (StatusCode::OK, "ok\n").into_response()
    } else {
        let j = json!({"ha": app.cfg.ha.as_ref().map(|_| app.cache.ha_up()), "mqtt": app.cfg.mqtt.as_ref().map(|_| app.cache.mqtt_up())});
        (StatusCode::SERVICE_UNAVAILABLE, format!("{j}\n")).into_response()
    }
}

/// A 16×16 32-bit ICO: a filled circle in the default theme's accent colour.
fn favicon_ico(cfg: &Config) -> Vec<u8> {
    let t = crate::theme::resolve(&cfg.devices[cfg.default_device].theme);
    let hex = t.accent.trim_start_matches('#');
    let hex = if hex.len() == 3 {
        hex.chars().flat_map(|c| [c, c]).collect()
    } else {
        hex.to_string()
    };
    let rgb = u32::from_str_radix(&hex, 16).unwrap_or(0x03a9f4);
    let (r, g, b) = ((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
    let mut px = Vec::with_capacity(16 * 16 * 4);
    for y in (0..16).rev() {
        for x in 0..16 {
            let (dx, dy) = (x as f32 - 7.5, y as f32 - 7.5);
            let inside = dx * dx + dy * dy <= 56.0;
            px.extend_from_slice(&[b, g, r, if inside { 255 } else { 0 }]);
        }
    }
    let mask = [0u8; 16 * 4];
    let size = 40 + px.len() + mask.len();
    let mut v = Vec::with_capacity(22 + size);
    v.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
    v.extend_from_slice(&[16, 16, 0, 0, 1, 0, 32, 0]);
    v.extend_from_slice(&(size as u32).to_le_bytes());
    v.extend_from_slice(&22u32.to_le_bytes());
    // BITMAPINFOHEADER (height doubled for the AND mask)
    v.extend_from_slice(&40u32.to_le_bytes());
    v.extend_from_slice(&16i32.to_le_bytes());
    v.extend_from_slice(&32i32.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&32u16.to_le_bytes());
    v.extend_from_slice(&[0u8; 24]);
    v.extend_from_slice(&px);
    v.extend_from_slice(&mask);
    v
}

pub fn log_startup(cfg: &Config) {
    info!(
        "config: {} widgets, {} devices, {} allowlisted, ha={}, mqtt={}, adapter_ha={}",
        cfg.widgets.len(),
        cfg.devices.len(),
        cfg.allowlist.len(),
        cfg.ha.is_some(),
        cfg.mqtt.is_some(),
        cfg.uses_ha_adapter()
    );
}
