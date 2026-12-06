//! The guard: proves each request came through the proxy, resolves who it is
//! for (forward-auth user on HTTPS, allowlisted IP on LAN HTTP) and picks the
//! device profile. Any failed check is a 403.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use subtle::ConstantTimeEq;
use tracing::{debug, trace, warn};

use crate::app::App;
use crate::config::Config;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    Https,
    LanHttp,
}

impl Entry {
    pub fn as_str(self) -> &'static str {
        match self {
            Entry::Https => "https",
            Entry::LanHttp => "lan-http",
        }
    }
}

/// Who a request is for; inserted as a request extension by the guard.
#[derive(Clone, Debug)]
pub struct Client {
    pub entry: Entry,
    pub ip: IpAddr,
    /// Forward-auth user (HTTPS) or allowlist device name (LAN HTTP).
    pub who: String,
    pub device: usize,
}

/// Marks a request that arrived on the Unix socket (only the proxy can reach it).
#[derive(Clone, Copy, Debug)]
pub struct UnixPeer;

pub const SECRET_HEADER: &str = "x-hadrs-proxy-secret";
pub const ENTRY_HEADER: &str = "x-hadrs-entry";

/// Paths that are only for the Shelly's native (non-browser) client, which
/// sends no `Origin`.
fn native_path(p: &str) -> bool {
    p == "/auth/login_flow" || p.starts_with("/auth/login_flow/") || p == "/auth/token"
}

fn host_of(h: &str) -> &str {
    // `host[:port]`, or `[v6]:port`
    if let Some(r) = h.strip_prefix('[') {
        return r.split(']').next().unwrap_or("");
    }
    h.rsplit_once(':')
        .filter(|(_, p)| p.bytes().all(|b| b.is_ascii_digit()))
        .map(|(h, _)| h)
        .unwrap_or(h)
}

/// Scheme and host of an `Origin` or `Referer` value.
fn origin_parts(v: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = v.split_once("://")?;
    let auth = rest.split(['/', '?', '#']).next()?;
    Some((scheme, host_of(auth)))
}

pub fn pick_device(cfg: &Config, entry: Entry, ip: IpAddr, headers: &HeaderMap) -> usize {
    if entry == Entry::LanHttp
        && let Some(name) = cfg.allowlist.get(&ip)
        && let Some(i) = cfg.devices.iter().position(|d| &d.name == name)
    {
        return i;
    }
    if let Some(i) = cfg.devices.iter().position(|d| d.match_ip == Some(ip)) {
        return i;
    }
    if let Some(ua) = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        && let Some(i) = cfg
            .devices
            .iter()
            .position(|d| d.match_ua.as_deref().is_some_and(|m| ua.contains(m)))
    {
        return i;
    }
    cfg.default_device
}

fn header_str<'a>(h: &'a HeaderMap, name: &str) -> Option<&'a str> {
    h.get(name).and_then(|v| v.to_str().ok())
}

/// Run every check; `Err` carries the reason that is logged with the 403.
pub fn check(
    cfg: &Config,
    peer: Option<SocketAddr>,
    unix: bool,
    method: &Method,
    path: &str,
    h: &HeaderMap,
) -> Result<Client, &'static str> {
    // 1. The TCP peer is a trusted proxy.
    if !unix {
        let Some(peer) = peer else {
            return Err("unknown peer");
        };
        let ip = canonical(peer.ip());
        if !cfg.trusted.iter().any(|n| n.contains(&ip)) {
            return Err("peer is not a trusted proxy");
        }
    }
    // 2. Shared secret, in constant time.
    let secret = h.get(SECRET_HEADER).map(|v| v.as_bytes()).unwrap_or(b"");
    if !bool::from(secret.ct_eq(cfg.proxy_secret.expose().as_bytes())) || secret.is_empty() {
        return Err("missing or wrong proxy secret");
    }
    // Entry.
    let entry = match header_str(h, ENTRY_HEADER) {
        Some("https") => Entry::Https,
        Some("lan-http") => Entry::LanHttp,
        _ => return Err("missing or unknown X-Hadrs-Entry"),
    };
    // 3. Host matches the entry.
    let want = match entry {
        Entry::Https => &cfg.public_host,
        Entry::LanHttp => &cfg.lan_host,
    };
    let host = header_str(h, "host").map(host_of).unwrap_or("");
    if !host.eq_ignore_ascii_case(want) {
        return Err("Host does not match the entry");
    }
    // Client address: exactly one, set by the proxy.
    let xff: Vec<&str> = h
        .get_all("x-forwarded-for")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .collect();
    let ip = match xff.as_slice() {
        [one] => one
            .parse::<IpAddr>()
            .map(canonical)
            .map_err(|_| "X-Forwarded-For is not an IP")?,
        [] => return Err("missing X-Forwarded-For"),
        _ => return Err("X-Forwarded-For carries a client-sent value"),
    };
    // 4. Identity.
    let who = match entry {
        Entry::Https => match header_str(h, &cfg.user_header).map(str::trim) {
            Some(u) if !u.is_empty() => u.to_string(),
            _ => return Err("no forward-auth user on the https entry"),
        },
        Entry::LanHttp => match cfg.allowlist.get(&ip) {
            Some(name) => name.clone(),
            None => return Err("client IP is not on the LAN allowlist"),
        },
    };
    // 5. CSRF: POSTs come from our own page.
    if method == Method::POST && !native_path(path) {
        let scheme = match entry {
            Entry::Https => "https",
            Entry::LanHttp => "http",
        };
        let src = header_str(h, "origin")
            .filter(|o| *o != "null")
            .or_else(|| header_str(h, "referer"));
        match src.and_then(origin_parts) {
            Some((s, hst)) if s.eq_ignore_ascii_case(scheme) && hst.eq_ignore_ascii_case(want) => {}
            _ => return Err("POST from a foreign or missing Origin"),
        }
    }
    let device = pick_device(cfg, entry, ip, h);
    Ok(Client {
        entry,
        ip,
        who,
        device,
    })
}

fn canonical(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
        v4 => v4,
    }
}

pub async fn middleware(State(app): State<Arc<App>>, mut req: Request, next: Next) -> Response {
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0);
    let unix = req.extensions().get::<UnixPeer>().is_some();
    let path = req.uri().path().to_string();
    if req.method() == Method::GET
        && path == "/healthz"
        && peer.is_some_and(|p| p.ip().is_loopback())
    {
        return next.run(req).await;
    }
    if tracing::enabled!(target: "hadrs::http", tracing::Level::TRACE) {
        trace!(target: "hadrs::http", "{} {} headers={:?}", req.method(), path, redact(req.headers(), &app.cfg));
    }
    match check(&app.cfg, peer, unix, req.method(), &path, req.headers()) {
        Ok(c) => {
            req.extensions_mut().insert(c);
            next.run(req).await
        }
        Err(why) => {
            warn!(target: "hadrs::guard", peer = ?peer, xff = ?req.headers().get("x-forwarded-for"), "403 {} {}: {why}", req.method(), path);
            debug!(target: "hadrs::http", "{} {} 403", req.method(), path);
            (StatusCode::FORBIDDEN, "forbidden\n").into_response()
        }
    }
}

/// Headers for trace logs, with the proxy secret hidden.
fn redact(h: &HeaderMap, _cfg: &Config) -> Vec<(String, String)> {
    h.iter()
        .map(|(k, v)| {
            let v =
                if k.as_str() == SECRET_HEADER || k == header::AUTHORIZATION || k == header::COOKIE
                {
                    "***".to_string()
                } else {
                    v.to_str().unwrap_or("<binary>").to_string()
                };
            (k.as_str().to_string(), v)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts() {
        assert_eq!(host_of("hadrs.lan:80"), "hadrs.lan");
        assert_eq!(host_of("hadrs.lan"), "hadrs.lan");
        assert_eq!(host_of("[::1]:80"), "::1");
        assert_eq!(
            origin_parts("http://hadrs.lan/x?y"),
            Some(("http", "hadrs.lan"))
        );
        assert_eq!(
            origin_parts("https://dash.example.com"),
            Some(("https", "dash.example.com"))
        );
    }
}
