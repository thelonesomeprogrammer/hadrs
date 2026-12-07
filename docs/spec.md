# hadrs spec

Dec 6, 2026 · @tlp

hadrs is a fast, lightweight interface for edge devices. It renders a small page of configured widgets on the server, hands each tap to Home Assistant or MQTT, and owns nothing else. The Shelly Wall Display is the first device it ships for.

## Mission

> **A fast, lightweight interface for edge devices.**

Every decision in this spec is tested against that sentence. *Fast* means the device shows something useful and reacts to a tap with no perceptible wait. *Lightweight* means little to download, little to run on the device, and little to run on the server. *Interface* means hadrs shows state and passes commands on; it never becomes the smart home. *Edge devices* means wall panels, old tablets and phones, and small embedded screens with weak CPUs, old browsers and poor Wi-Fi.

### Principles that follow

1. **The server does the work; the device only paints.** Pages are rendered in full on the server. The device gets finished HTML, not an app.
2. **Hand off and be done.** A tap becomes one message to Home Assistant or MQTT. hadrs does not track, retry or confirm it; the back end owns the outcome.
3. **Never wait on a back end to draw.** State is cached in memory and kept live, so a render never makes an upstream call.
4. **Build for the weakest device in the room.** Every page works on the lowest capability tier; better devices get small extras, never a different app.
5. **Spend trust checks only where they buy safety.** Forward auth at the proxy guards everything over HTTPS. HTTP-only devices cannot use it, so a short LAN allowlist is their only gate, with no login round-trip.
6. **Declare, don't build.** Widgets and devices are configured, not coded, so adding a tile costs no JavaScript.
7. **Light on the server too.** One static binary, small memory footprint, no database, so it runs next to HA on a small home server or a Raspberry Pi class board.

## Goals

Each goal exists because the mission demands it; a feature that serves none of them does not belong in hadrs.

| # | Goal | Serves | Done when |
| --- | --- | --- | --- |
| G1 | **Instant first paint.** Useful page on screen fast on the weakest supported device. | Fast | First paint under 1 s on the Shelly Wall Display |
| G2 | **Instant hand-off.** A tap reaches HA or MQTT without the user waiting. | Fast, interface | Server reply under 150 ms on the device; 204 without waiting on the back end |
| G3 | **Tiny pages.** Little to download and nearly nothing to run on the device. | Lightweight, edge | HTML under 30 KB gzip; JS under 8 KB; every control still works with JS off |
| G4 | **Tiny server.** Runs beside HA on small hardware. | Lightweight | One static binary; idle memory under 30 MB; render p99 under 10 ms |
| G5 | **Interface only.** hadrs shows state and passes commands on, nothing more. | Interface | No database; state lives only in an in-memory cache of HA and MQTT |
| G6 | **LAN exception.** HTTP-only LAN devices, which cannot use Authelia, get in over the LAN HTTP entry if their IP is allowlisted; everything over HTTPS goes through forward auth at the proxy. | Fast, lightweight | Only allowlisted IPs pass the LAN HTTP entry; every HTTPS client needs forward auth; no client ever reaches hadrs without the proxy |
| G7 | **Device adapters.** A device that expects another protocol gets a thin adapter; the core stays the same. | Edge devices | The Shelly pairs through its built-in Home Assistant mode, via the HA adapter |
| G8 | **Declared widgets.** Tiles over HA entities and MQTT topics come from config. | Lightweight, interface | A new tile needs one config block and no code |

### Non-goals

- **Automations, history, recorder.** HA does these; copying them breaks *interface*.
- **Tracking action outcomes.** No retries, queues or confirmation; the back end owns the result.
- **History graphs, camera streams, rich cards.** Too heavy for *lightweight* on edge devices.
- **A dashboard editor UI.** Config file only; an editor is an app, not an interface.
- **Lovelace compatibility or a general HA API proxy.** The HA adapter emulates only what the Shelly needs.
- **Authentication, sessions and permissions.** Left to the reverse proxy and its forward-auth provider; hadrs only checks that a request came through the proxy.

## Target devices

hadrs serves any screen that can show a web page, sorted into three capability tiers; the Shelly Wall Display is the first device and the one the budgets are measured on.

### Capability tiers

| Tier | Typical device | What it gets |
| --- | --- | --- |
| T0 paint-only | Very old WebViews, e-readers, locked-down kiosks | HTML and inline CSS. Controls are plain forms that POST and redirect back; state refreshes on reload or a `meta refresh`. |
| T1 basic script | Old Android WebViews, older tablets and phones | T0 plus one small inline script: `fetch` taps without reload (`X-Hadrs-Fetch: 1`), and the tile grid refreshed by polling `/?frag=1` on an interval. Verified on the Shelly. |
| T2 modern | Current phones, tablets, desktop browsers | The same page as T1 with small CSS extras; may hold an SSE stream instead of polling. Never a different app. |

The page is written for T0 and enhanced upward, so a wrongly detected tier still works.

### Device profiles

Each device is a profile in config: how to recognise it (IP, or User-Agent as a fallback), its tier, its layout (columns, tile size, font scale), which widgets it shows and in what order (widgets = \[...\], in grid order; every widget in config order if omitted), and which adapter it needs, if any. An unknown client gets the default profile at T0.

### First device: Shelly Wall Display

- **Why first:** a wall-mounted Android panel with a weak, old WebView, so it is the hardest case the mission targets.
- **How it connects:** only through its built-in Home Assistant mode (Settings → Network → Home Assistant → Add URL), so it needs the HA adapter.
- **Known constraints:** it pairs over plain HTTP only, so it cannot use Authelia; the WebView is old; the display swipes left and right between its own screens, which breaks horizontal sliders; its native client gave up on chunked JSON responses. Details are in the Shelly section.
- **Tier:** T1 verified: fetch taps and grid polling work on the unit (session 2). T0 is the fallback; a T0 comparison is pending. The unit is most likely the original 4" Wall Display on the legacy Android 7 line (MT6580, 1 GB RAM), the weakest Shelly panel, so it is the right device to set the budgets.

### Later candidates

- Old Android tablets in a kiosk browser (T1, no adapter).
- Phones on the LAN (T2, no adapter).
- Small ESP32 touch panels. They cannot run a browser, so they would need their own adapter with a compact text or JSON view; out of scope until the Shelly ships.

## Architecture

hadrs is one Rust binary: a small core that renders pages and hands off actions, plus thin device adapters for devices that expect another protocol. It sits behind the reverse proxy and in front of two back ends, Home Assistant and an MQTT broker.

&#91;embedded content: hadrs request path · device, reverse proxy, forward auth, hadrs, HA and MQTT\]

Devices talk only to a reverse proxy. On the HTTPS entry the proxy runs forward auth (Authelia in the reference setup) on every request; on the LAN HTTP entry it lets allowlisted IPs through without it. Only the proxy can reach hadrs, and only hadrs talks to HA and the broker.

### Components

| Component | Job | Crate |
| --- | --- | --- |
| Guard | Proves each request came through the proxy, resolves identity (forward-auth header on HTTPS, IP allowlist on LAN HTTP), picks the device profile | tower middleware |
| Renderer | Builds the whole page for the profile's tier and layout from the cache | maud |
| State cache | Live copy of allowed HA entities and MQTT state topics, in memory | tokio, `dashmap` or `RwLock<HashMap>` |
| Hand-off | Turns a tap into one HA `call_service` or one MQTT publish | tokio-tungstenite, rumqttc |
| Live updates | Grid fragment at `/?frag=1`, polled by T1 pages; optional SSE stream for T2 | axum |
| HA adapter | HA-shaped API and login handshake for the Shelly; nothing else uses it | axum routes |

**Stack:** axum on tokio, maud templates, tokio-tungstenite for HA, rumqttc for MQTT, built as one static (musl) binary. No database and no stored state: config is a TOML file and everything else lives in memory. Shipped as a Docker image.

## Widgets and action hand-off

Every tile is a widget declared in config, targeting either an HA entity or MQTT topics. A tap becomes one message to HA or the broker, hadrs answers 204, and hadrs is done with it.

### Widget kinds

| Kind | Input | HA target | MQTT target | State shown from |
| --- | --- | --- | --- | --- |
| `button` | tap | `call_service` (for example `script.turn_on`) | publish a fixed `payload` | nothing |
| `toggle` | tap | `the widget's service` (for example homeassistant.toggle) | `payload_toggle` if set, else `payload_on` or `payload_off` picked from the last known state | entity state or `state_topic` |
| `slider` | − and + buttons; each tap sends the next value, clamped to min and max | `call_service` with {value} filled into the widget's data template | the `payload` template with `{value}` filled in | the widget's attribute (scaled) or `state_topic` |
| `sensor` | none | none | none | entity state or `state_topic` |
| `fx` | − and + buttons and the title; they send `-`, `+` and `!` (for example previous effect, next effect, lights on/off) | `call_service` with `{value}` in the data template filled with `+`, `-` or `!` | publish `payload_up`, `payload_down` or `payload_press` (default `+`, `-`, `!`) | the widget's attribute (for example `effect`), the entity state, or `state_topic` |

An MQTT `toggle` with no `payload_toggle` and no known state stays disabled until a state message arrives. The kinds stay few on purpose: each new kind adds markup and code to every page. HA widgets are fully explicit: each names its entity, service and data template, and a slider also names the attribute it reads and a scale (a light's brightness attribute runs 0 to 255, while brightness\_pct takes 0 to 100). hadrs has no built-in knowledge of HA domains. MQTT state topics take an optional field: when set, the payload is parsed as JSON and that key is used (as with Zigbee2MQTT, which publishes {"state":"ON",...}); without it, the raw payload is the value. An MQTT toggle is on when the value equals its payload\_on.

### Hand-off

1. The page POSTs `/act/{widget_id}` with an optional `value` (a plain form POST on T0, `fetch` on T1 and up).
2. hadrs looks up the widget and validates the value (range, step); a bad value or unknown widget gets 400 and nothing is sent.
3. hadrs sends one HA `call_service` or one MQTT publish (QoS and retain from the widget), without waiting for an HA result or a PUBACK.
4. hadrs replies 204 (T0: 303 back to the page). If HA or the broker is disconnected it replies 503 at once and the tile shows offline. There is no queue and no retry.

A tile changes only when new state arrives from HA or its `state_topic`. A widget with no state source shows a short pressed state and nothing else.

### Back-end connections

- **HA:** one WebSocket with a long-lived token for a dedicated HA user. It sends subscribe\_entities with the entity\_ids from widget config; the first message is the full initial state for those entities, later ones are small diffs (added, changed, removed). On reconnect it subscribes again and replaces the cache with the fresh initial state. The message format is not in HA's official docs (HA's own frontend uses it), so the parser ignores unknown keys and is tested against the running HA version.
- **MQTT:** one rumqttc client; credentials from env; TLS optional; automatic reconnect. Subscribes to every configured `state_topic` at startup so retained messages fill the cache before the first render.
- **Topics come only from config.** The browser sends a widget id, never a topic or service name.

## Page, routes and theme

The page is dark by default and looks like Home Assistant's default dark theme, but every visual choice is configurable per device, because edge devices differ in screen size, viewing distance and taste.

### Routes

| Route | Response |
| --- | --- |
| `GET /` | Full page for the device's profile; `?t=0` forces T0 |
| `GET /?frag=1` | The tile grid only, for T1 polling; ETag and 304 when nothing changed. With `&wait=N` and a matching `If-None-Match`, the request is held up to N ms (at most 30 000) and answered as soon as the grid changes |
| `POST /act/{widget_id}` | Optional form body `value=N`. With `X-Hadrs-Fetch: 1`: 204. Without: 303 back to `/`. 400 for an unknown widget or a bad value; 503 when the back end is down |
| `POST /perf` | Beacon from the page (`tap_ms` with `changed`, page timing); logged, never stored |
| `GET /favicon.ico` | Tiny cached icon |
| `GET /healthz` | 200 when HA and MQTT are connected, else 503; from loopback without the guard |
| `POST /auth/login_flow`, `/auth/login_flow/{id}`, `/auth/token` | Shelly adapter only (Shelly section) |

All other paths return 404.

`/?frag=1` returns exactly the grid element of the full page, rendered by the same template; the T1 script replaces the grid whole, so the two never drift apart.

### Tiles

Each tile has a label, a state text, an optional icon and its control: the whole tile for `toggle` and `button`, − and + buttons for `slider`, nothing for `sensor`. A tile is always in exactly one state, shown by a CSS class:

| State | When |
| --- | --- |
| `on` / `off` | Known state from HA or the state topic |
| `value` | Sliders and sensors with a known value |
| `unavailable` | HA reports `unavailable` or `unknown` |
| `offline` | hadrs has lost its connection to that back end |
| `pending` | No state has arrived since startup |

**Values are shown the way HA shows them.** HA sensors use the entity's `unit_of_measurement` and are rounded to the entity's display precision from HA's entity registry, read once at startup; non-numeric states show as text. MQTT sensors use the widget's `unit` and an optional `decimals`.

**Stale check (T1 and T2).** After two missed polls in a row (or a dropped SSE stream on T2), the grid gets a `stale` class: dimmed, with a small offline marker. The page keeps retrying, and the first good response clears it. T0 has no check; if a meta refresh fails, the WebView's own error page stays until someone reloads.

### Theme

- **Presets:** `ha-dark` (the default) and `ha-light`. Their colours are copied from HA frontend's default themes (`primary-background-color`, `card-background-color`, `primary-text-color`, `secondary-text-color`, `primary-color` and the state colours), so hadrs sits naturally next to HA.
- **Overrides:** any colour, plus corner radius, font scale, tile size, column count and icons on or off, set globally in `[theme]` and per device in its profile.
- **Compiled at startup:** each device profile's theme is resolved once into a small inline CSS string. The page uses no CSS custom properties, so the oldest WebViews render it correctly.
- **Screen size** comes from the device profile; the Shelly's pixel size is still to be measured.

## Performance

Budgets are hard limits measured on the Shelly Wall Display, the weakest device; a change that breaks one is a bug, whatever it adds.

### Budgets

| Metric | Target | Hard limit | Goal |
| --- | --- | --- | --- |
| Requests before first paint | 1 | 2 | G1 |
| First paint after navigation (on the Shelly) | 400 ms | 1 s | G1 |
| Server reply to a tap | 50 ms | 150 ms | G2 |
| Back-end change to screen (SSE on T2; poll or refresh interval on T0 and T1) | 200 ms | 500 ms | G2 |
| HTML transfer size (gzip) | 15 KB | 30 KB | G3 |
| JavaScript shipped (T1) | 3 KB | 8 KB | G3 |
| Render time, server p99 | 2 ms | 10 ms | G4 |
| Server memory, idle | 15 MB | 30 MB | G4 |
| Binary size | 10 MB | 20 MB | G4 |

### On the device

- **One request to paint.** Critical CSS inlined; system fonts; icons as an inline SVG sprite with only the icons the page uses. No external scripts, fonts or images.
- **No framework.** One small inline script for T1 and up; T0 gets none.
- **Cheap CSS.** No `backdrop-filter`, blur, big shadows or animated layout. Fixed layout per device profile. `touch-action: manipulation` removes the tap delay.
- **Press feedback in CSS.** `:active` styling shows the tap was taken; the tile's real state only changes when the back end reports it.

### On the server

- **Render from memory.** The state cache means a render never makes an upstream call.
- **Compiled templates.** maud renders into a pre-sized buffer; the per-profile static parts (CSS, sprite) are built once at startup.
- **304 on no change.** Pages carry an ETag hashed from their content (rendered once per cache version), so a change the device does not show still gets a 304.
- **The poll after a tap waits for the result.** The T1 script polls `/?frag=1&wait=1500` right after a tap. The server holds it until this grid changes, so the new state shows as soon as HA or MQTT reports it, not at the next poll interval. `tap_ms` is measured to that grid, and `changed` says whether it came (0 means the 1.5 s ran out).

### On the wire

- **Brotli** is not used: the Shelly sends Accept-Encoding: gzip, deflate only. gzip for HTML and fragments; HTTP keep-alive (the Shelly kept one connection open for a whole session).
- **Fixed `Content-Length`** on every non-streaming response; never chunked.
- **Live updates as small fragments.** T1 pages poll /?frag=1, which returns only the tile grid; T2 may hold an SSE stream instead.
- **Few auth round-trips.** On the HTTPS entry every request costs a forward-auth check, so a page makes only the HTML request, its grid polls and its action POSTs. The LAN HTTP entry skips forward auth entirely (G6).

## Access

hadrs does no authentication of its own. It sits behind any reverse proxy, trusts identity only from that proxy, and refuses anything that did not come through it. Any proxy that meets the contract below works (Caddy, Traefik, nginx and others), and so does any forward-auth provider (Authelia, Authentik, oauth2-proxy). Caddy with Authelia is the reference setup.

### Two entries

| Entry | For | Gate |
| --- | --- | --- |
| HTTPS | Phones, laptops, any client that can do HTTPS | Forward auth at the proxy; the user arrives in a configured header (default `Remote-User`) |
| LAN HTTP | Devices that only speak plain HTTP, such as the Shelly | IP allowlist, enforced by hadrs and ideally also by the proxy. No forward auth: providers like Authelia refuse `http` targets and use HTTPS-only session cookies |

Both entries reach the same pages. There are no per-user permissions, sessions or tokens in hadrs: anyone who gets in sees and controls every widget.

### Proxy contract

Any proxy in front of hadrs must:

1. **Be the only way in.** hadrs listens on an internal network or a Unix socket, with no published port.
2. **Strip** the identity header, `X-Hadrs-Proxy-Secret` and `X-Hadrs-Entry` from every incoming request.
3. **Add** `X-Hadrs-Proxy-Secret` (a shared secret) and `X-Hadrs-Entry: https` or `X-Hadrs-Entry: lan-http`.
4. **Set `X-Forwarded-For`** from the real client address, never passing on a client-sent value.
5. **On the HTTPS entry,** run forward auth and pass the authenticated user in the identity header.
6. **On the LAN HTTP entry,** run no forward auth, and ideally let only allowlisted IPs through.
7. **Not buffer responses,** and keep idle connections open longer than the poll interval.

### Guard

A tower middleware in hadrs runs before routing. It answers 403 and logs the peer when any check fails:

1. The TCP peer is in `trusted_proxies`.
2. `X-Hadrs-Proxy-Secret` matches, compared in constant time.
3. `Host` matches the entry: `public_host` for `https`, `lan_host` for `lan-http`.
4. Identity: on `https`, a non-empty identity header (an empty value counts as missing); on `lan-http`, a client IP on the allowlist, with identity headers ignored.
5. On every POST, `Origin` matches the entry's host (CSRF protection; the Shelly sends `Origin` on taps).

`GET /healthz` from loopback skips the guard, so a container health check works.

### The LAN exception

The LAN HTTP entry goes around forward auth entirely, because HTTP-only devices cannot use it. The allowlist is therefore the only gate on that entry, and the reason it exists.

- It applies only on the LAN HTTP entry. An allowlisted IP on the HTTPS entry still goes through forward auth.
- Each allowlisted IP has a device name, used in logs and to pick its device profile.
- Single hosts only (`/32`, `/128`) with DHCP reservations. Never a subnet, guest Wi-Fi or a VPN range.
- hadrs always checks the list itself. If the proxy also checks it, both lists must match.
- Known trade-off: traffic on this entry crosses the LAN unencrypted. That is acceptable for a few fixed panels on a home LAN; anything that can do HTTPS uses the HTTPS entry.

### Reference setup: Caddy and Authelia

Authelia (HTTPS entry only):

```yaml
access_control:
  default_policy: deny
  rules:
    - domain: 'dash.example.com'
      subject: ['group:users']
      policy: one_factor
```

Caddy, both entries:

```
dash.example.com {
	request_header -Remote-User
	request_header -Remote-Groups
	request_header -Remote-Email
	request_header -Remote-Name
	request_header -X-Hadrs-Proxy-Secret
	request_header -X-Hadrs-Entry

	forward_auth authelia:9091 {
		uri /api/authz/forward-auth
		copy_headers Remote-User Remote-Groups Remote-Email Remote-Name
	}

	reverse_proxy hadrs:8123 {
		header_up X-Hadrs-Proxy-Secret {env.HADRS_PROXY_SECRET}
		header_up X-Hadrs-Entry https
		flush_interval -1
	}
}

http://hadrs.lan {
	@allowlisted remote_ip 192.168.1.110/32

	handle @allowlisted {
		request_header -Remote-User
		request_header -X-Hadrs-Proxy-Secret
		request_header -X-Hadrs-Entry

		reverse_proxy hadrs:8123 {
			header_up X-Hadrs-Proxy-Secret {env.HADRS_PROXY_SECRET}
			header_up X-Hadrs-Entry lan-http
			flush_interval -1
		}
	}

	handle {
		respond 403
	}
}
```

The `http://` prefix turns off automatic HTTPS for the LAN site. See [Authelia's Caddy guide](https://www.authelia.com/integration/proxies/caddy/) for its proxy settings. A Traefik or nginx setup meets the same contract with its own forward-auth, IP allowlist and header middlewares.

## Use case: Shelly Wall Display

The Shelly only shows a web dashboard through its built-in Home Assistant mode, so hadrs ships an HA adapter that answers the few HA endpoints the display checks, then hands the WebView the normal hadrs page. The adapter is the only HA-shaped code in hadrs; nothing in the core depends on it.

Everything below comes from a throwaway probe build, written only to record the display's behaviour and not the base of hadrs, run against your unit on 2026-12-06 (`session-2.jsonl`, `session-3-login.jsonl`). It replaces the endpoint list first taken from the Homey emulator ([andiwirz/com.walldisplay.dashboard](https://github.com/andiwirz/com.walldisplay.dashboard)), which firmware 2.6.2 mostly does not use.

### Target unit

| Field | Value |
| --- | --- |
| Model | SAWD-0A1XX10EU1, the original 4" Shelly Wall Display (listed as SAWD1): MediaTek MT6580, 1 GB RAM, legacy line, Android 7 |
| Firmware | `20260520-144343/2.6.2-06f6da23` (2.6.2) |
| User-Agent (WebView) | `ShellyStargate/2.6.2-06f6da23;SAWD-0A1XX10EU1`, with `X-Requested-With: cloud.shelly.stargate` |
| User-Agent (native app) | `okhttp/4.12.0` |
| Address | 192.168.1.110 |

Firmware notes from the [Wall Display changelog](https://github.com/ShellyGroup/Wall-Display-Changelog) that bear on hadrs:

- **2.6.0** deprecated the built-in Home Assistant page on App Store capable models and told users to install the HA app instead. **2.7.0** un-deprecated it and added a WebView cache clear under Settings → Home Assistant. Update to 2.7.0 or later before testing the adapter.
- **2.8.3** fixed HA dashboards that loaded slowly and kept reporting errors on modern devices. Prefer 2.8.3 or later so firmware bugs are not mistaken for hadrs slowness.
- **2.4.3** added an option to turn off horizontal swipe on the HA page. With it off, the no-horizontal-gestures rule below can be relaxed.
- The changelog splits hardware into **legacy** (Wall Display, Wall Display X2: Android 7, armv7) and **modern** (XL, X2i, X1i, U1, D1: Android 11+, arm64). A legacy unit has the older WebView and is the true worst case for the budgets.

### Measured on the unit

Script mode (T1) works on this WebView: 27 taps, each producing exactly one request, with no drops, duplicates or overlaps, at a median of 67 ms from tap to new grid shown.

| Measure | Value |
| --- | --- |
| Tap to new grid shown (`tap_ms`, n=27) | min 48, median 67, mean 65, max 78 ms |
| Server handling time | 0.04 ms or less; the rest is network, WebView XHR and DOM swap |
| Fastest gap between two taps | 126 ms, handled without overlap |
| Grid polling | `GET /?frag=1` every 10.0 s (±20 ms), kept up during and after taps |
| Connections | WebView: one keep-alive TCP connection for the whole session. Native app: its own separate connection |
| WebSocket | Never opened |
| Compression accepted | `gzip, deflate`; no brotli |
| Credentials sent | None: no cookies, no `Authorization` |

Each tap runs: `POST /act/<id>` with `X-Hadrs-Fetch: 1` (answered 204) → `GET /?frag=1` about 30 ms later → `POST /perf {"tap_ms":N}`. Taps also send `Origin` and `Referer`, which the CSRF check can use.

### Setup as observed (firmware 2.6.2)

1. The user adds the server URL on the display (Settings → Network → Home Assistant → Add URL). Hostnames work.
2. The native app (`okhttp/4.12.0`) POSTs `/auth/login_flow` straight away. It does not ask for `/manifest.json`, `/api/discovery_info` or `/auth/providers` first. The body is JSON sent as `Content-Type: text/plain`: `{"client_id":"<base URL>","handler":["homeassistant",null],"redirect_uri":"<base URL>?auth_callback=1&wall_display=1"}`.
3. hadrs answers with an HA-style form (username and password schema).
4. About 60 ms later the WebView loads `/`, not the `redirect_uri`. It loaded `/` three times (the second looked like a reload) and asked for `/favicon.ico`.
5. The app never sent the credentials step (`/auth/login_flow/<id>`) or `/auth/token`. The page showed and polling began without any login.

Why the flow stops is not yet known: the app may expect the user to type credentials in a native prompt, or it may treat auth as optional when `/` loads. For hadrs it does not matter: the allowlist is the gate, so the page loads either way.

### Adapter endpoints

| Path | Method | Seen on 2.6.2 | hadrs response |
| --- | --- | --- | --- |
| `/auth/login_flow` | POST | Yes, native app | HA-style form JSON (`type: form`, `flow_id`, `handler`, `data_schema` with username and password, `step_id: init`). Parse the body as JSON whatever the `Content-Type`. Fixed `Content-Length` |
| `/auth/login_flow/{flow_id}` | POST | No | Accept anything; return `create_entry` with a one-time code. Kept in case a firmware or a native prompt completes the flow |
| `/auth/token` | POST | No | Return a fixed dummy token that hadrs never checks (the allowlist is the gate). Same reason |
| `/favicon.ico` | GET | Yes, WebView | A tiny cached icon, so the request is not a 404 |
| `/manifest.json`, `/api/`, `/api/config`, `/api/discovery_info`, `/auth/providers`, `/auth/authorize`, `/api/websocket` | various | No | Not built. Add a stub only if a later session shows a request |

### Shelly-specific rules

- **Plain HTTP only.** The Shelly uses `http://`. Authelia refuses `http` targets and its session cookie is HTTPS-only, so the display must be on the LAN allowlist and use the LAN HTTP entry. There is no Authelia fallback.
- **gzip, never brotli.** The WebView only accepts `gzip, deflate`.
- **Never chunk.** Fixed `Content-Length` on every response to the native app; the emulator's notes reported an X2i giving up on chunked JSON.
- **Tolerant body parsing.** The native app sends JSON as `text/plain`.
- **No horizontal gestures** in the Shelly profile; the display swipes between its own screens. Stepper buttons and tap targets only, unless horizontal swipe is turned off on the HA page.
- **Expect one connection.** The WebView reuses a single keep-alive connection for polls and taps; keep idle timeouts above the poll interval so it is not dropped.

## Config, testing and milestones

### Config (`hadrs.toml`)

```toml
[server]
listen = "0.0.0.0:8123"            # internal network only
public_host = "dash.example.com"   # HTTPS entry
lan_host = "hadrs.lan"             # LAN HTTP entry

[proxy]
trusted = ["172.20.0.0/16"]        # proxy addresses
secret_env = "HADRS_PROXY_SECRET"
user_header = "Remote-User"        # set by the forward-auth provider

[ha]
url = "http://homeassistant:8123"
token_env = "HA_TOKEN"

[mqtt]
host = "mosquitto"
port = 1883
client_id = "hadrs"
username_env = "MQTT_USER"
password_env = "MQTT_PASS"

[allowlist]                         # LAN HTTP entry only
"192.168.1.110/32" = { name = "hallway-panel" }

[theme]
preset = "ha-dark"                 # built-in: ha-dark, ha-light
# any field below overrides the preset
# accent = "#..."
# radius_px = 12
# font_scale = 1.0
# icons = true

[[device]]
name = "hallway-panel"
match_ip = "192.168.1.110"
tier = "T1"                        # verified faster than T0
poll_s = 10                        # grid refresh (T1 poll, T0 meta refresh)
adapter = "ha"
columns = 2
no_horizontal_gestures = true
theme = { font_scale = 1.2, icons = false }   # per-device overrides
widgets = ["hall_lamp", "kitchen_dimmer", "garage_door", "outdoor_temp"]   # grid order

[[device]]
name = "default"                   # no widgets list: every widget, in config order
tier = "T0"
poll_s = 10
columns = 3

# MQTT widget on a Zigbee2MQTT device: JSON state, read with field
[[widget]]
id = "hall_lamp"
kind = "toggle"
label = "Hall"
mqtt = { topic = "zigbee2mqtt/hall_lamp/set", payload_on = "ON", payload_off = "OFF", state_topic = "zigbee2mqtt/hall_lamp", field = "state" }

# HA widgets are explicit: entity + service + data template (+ attribute and scale for sliders)
[[widget]]
id = "kitchen_dimmer"
kind = "slider"
label = "Kitchen"
min = 0
max = 100
step = 10
ha = { entity = "light.kitchen", service = "light.turn_on", data = { brightness_pct = "{value}" }, attribute = "brightness", scale = [0, 255] }

[[widget]]
id = "movie_scene"
kind = "button"
label = "Movie"
ha = { entity = "scene.movie", service = "scene.turn_on" }

[[widget]]
id = "garage_door"
kind = "button"
label = "Garage"
mqtt = { topic = "garage/door/cmd", payload = "toggle", qos = 1, state_topic = "garage/door/state" }

[[widget]]
id = "outdoor_temp"
kind = "sensor"
label = "Outside"
mqtt = { state_topic = "zigbee2mqtt/outdoor_sensor", field = "temperature", unit = "°C", decimals = 1 }
```

### Config validation

hadrs checks the whole config at startup and exits non-zero on the first problem. Every error names the file, the line, the key and what is wrong, for example: an unknown widget id in a device's `widgets`, a slider without `min` and `max`, an HA widget without `service`, an allowlist entry that is not a single host, or an environment variable the config names but that is not set. No hot reload: a config change means a restart.

### Logging

hadrs logs with `tracing` to stdout, and the operator picks the detail with a filter in `HADRS_LOG` (for example `info`, or `hadrs=debug,hadrs::http=trace`). `HADRS_LOG_FORMAT` chooses `pretty` or `json`.

| Level | What is logged |
| --- | --- |
| `error` | Back-end failures, config errors |
| `warn` | Guard refusals, back-end reconnects |
| `info` (default) | Startup, config summary, back-end connections |
| `debug` | One line per request (method, path, status, time, device), each hand-off, `/perf` beacons |
| `trace` | Full request headers and bodies: the device-study log used for the Shelly sessions |

Secrets (proxy secret, HA token, MQTT password) are never logged, at any level.

### Deployment

- **One Docker image.** Multi-stage build; a static musl binary on a scratch or distroless base; runs as non-root.
- **Config** is read from `/config/hadrs.toml` (override with `HADRS_CONFIG`). Secrets come from the environment variables the config names, such as `HA_TOKEN`, `MQTT_USER`, `MQTT_PASS` and `HADRS_PROXY_SECRET`.
- **No volume** is needed: hadrs keeps no state.
- **Health check:** the image's `HEALTHCHECK` runs `hadrs healthcheck`, which calls `/healthz` on loopback (scratch images have no curl).
- **Network:** listens on 8123 inside the container and publishes no port; the proxy reaches it on a shared Docker network. Any proxy works; the Caddy and Authelia setup in the Access section is only an example.

### Testing

- **Budgets in CI.** Render benchmark (criterion) against the p99 limit; the build fails if a page exceeds 30 KB gzip or the script exceeds 8 KB; idle memory checked in an integration run.
- **On-device timing.** The page posts `performance.timing` and `tap_ms` to `/perf`, so G1 and G2 are measured where they matter.
- **Tap to new state.** `examples/dev_backends` with `DEV_LAMP_DELAY_MS=250` acts like a slow Zigbee lamp. A tap on Hall should flip the tile in about 260 ms; before the held poll it took up to the 10 s poll interval.
- **Tier tests.** Every page and action works with JS disabled (T0).
- **Hand-off tests.** Against a test MQTT broker and a mock HA: each widget kind sends exactly one message with the expected target; 204 without waiting; 503 when the back end is down; 400 with nothing sent for an unknown widget or out-of-range value.
- **Guard tests.** Refused: non-proxy peer, missing or wrong secret, missing or empty identity header on `https`, wrong `Host` for the entry, non-allowlisted IP on `lan-http`, client-sent `X-Forwarded-For`, POST with a foreign `Origin`. Accepted: allowlisted IP on `lan-http` with no identity header.
- **Shelly replay.** The probe session logs replayed against the adapter and page routes as an integration test.
- **Theme tests.** Every preset renders with each tier, and a device override changes only that device's CSS.

### Milestones

1. **Core page.** Config, state cache from HA, maud renderer for T0 and T1 (grid polling), themes, the guard with both entries, logging, Docker image. Works in any browser.
2. **Hand-off.** Widgets over HA and MQTT, `/act`, slider steppers.
3. **Shelly adapter.** The `/auth/login_flow` stub and favicon; replay the probe session logs against it; run on the display through the reference setup's LAN HTTP entry.
4. **Speed pass.** Measure first paint and every budget on the Shelly.
5. **HTTPS entry.** Forward auth tested end to end with the reference setup (Caddy and Authelia), plus the proxy-contract tests.

The probe build that produced the measurements is not milestone 1; hadrs starts from this spec.

### Open questions

- How does T0 (`/?t=0`: forms, 303, meta refresh) compare with T1 on tap latency? T1 faster
- Resolved: the Shelly uses plain HTTP, so it goes through the LAN HTTP entry and never through Authelia.
- Resolved: the Shelly accepts hostnames, so the LAN HTTP entry is `http://hadrs.lan`.
- Resolved: the native app does not hand a token to the WebView; the WebView sends no cookies and no `Authorization`.
