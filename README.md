# hadrs

A fast, lightweight interface for edge devices. hadrs renders a small page of
configured widgets on the server, hands each tap to Home Assistant or MQTT, and
owns nothing else. The Shelly Wall Display is the first device it ships for.

The full design is in [`docs/spec.md`](docs/spec.md).

## What is built

Milestones 1 to 3 of the spec:

- **Core page.** Config with validation, live HA and MQTT state cache, maud
  renderer for T0 (forms, 303, meta refresh) and T1/T2 (one ~2 KB ES5 script:
  XHR taps, `/?frag=1` polling with ETag/304, stale marker, `/perf` beacons),
  `ha-dark`/`ha-light` themes with global and per-device overrides, the guard
  with both entries, `tracing` logs, Docker image.
- **Hand-off.** `POST /act/{id}` sends one HA `call_service` or one MQTT
  publish and answers 204 (or 303) at once; 400 for an unknown widget or a bad
  value; 503 when the back end is down. Sliders are −/+ steppers. `fx` tiles
  send `-`, `+` or `!` (title tap) for effect lights.
- **Tap to new state.** The poll after a tap (`/?frag=1&wait=1500`) is held
  until the grid changes, so the new state shows as soon as the back end
  reports it instead of at the next poll.
- **Shelly adapter.** `/auth/login_flow`, `/auth/login_flow/{id}`,
  `/auth/token` and `/favicon.ico`, mounted when a device has `adapter = "ha"`.

Measured here (x86-64, not yet on the Shelly): release binary 3.4 MB static
(musl), about 3 MB RSS idle with HA and MQTT connected, page render about 2 µs
(45 µs with gzip, cached per state version), Shelly page about 1.5 KB gzip.

## Run

```bash
cargo build --release
```

```bash
HADRS_CONFIG=examples/hadrs.toml HADRS_PROXY_SECRET=... HA_TOKEN=... MQTT_USER=... MQTT_PASS=... target/release/hadrs
```

Subcommands: `hadrs` (or `hadrs serve`), `hadrs check` (validate the config
and exit), `hadrs healthcheck` (GET `/healthz` on loopback; used by the image).

Environment: `HADRS_CONFIG` (default `/config/hadrs.toml`), `HADRS_LOG`
(tracing filter, default `info`), `HADRS_LOG_FORMAT` (`pretty` or `json`), and
the secret variables your config names.

### Try it without HA or a broker

```bash
cargo run --release --example dev_backends
```

```bash
HADRS_PROXY_SECRET=dev HA_TOKEN=dev HADRS_CONFIG=examples/dev.toml cargo run --release
```

`dev_backends` starts a fake HA WebSocket (127.0.0.1:18123) and an MQTT broker
(127.0.0.1:11883) with a fake Zigbee2MQTT lamp (`DEV_LAMP_DELAY_MS=250` makes it
report back slowly, like a real one). hadrs then listens on
127.0.0.1:8124 and trusts loopback as its proxy, so requests need the proxy
headers, for example:

```bash
curl -H 'Host: hadrs.lan' -H 'X-Hadrs-Proxy-Secret: dev' -H 'X-Hadrs-Entry: lan-http' -H 'X-Forwarded-For: 192.168.1.110' http://127.0.0.1:8124/
```

## Deploy

`docker build -t hadrs .` builds a static binary on `scratch`, running as
uid 65534, with a `HEALTHCHECK`.

`deploy/` is set up for hadrs joining an existing Docker network that the
reverse proxy, Home Assistant, Mosquitto and Authelia already share:

1. Copy `deploy/` to the server. Copy `.env.example` to `.env` and fill it in:
   the network name, a proxy secret (`openssl rand -hex 32`), the HA token and
   the MQTT credentials.
2. Edit `hadrs.toml`: `proxy.trusted` (the proxy's address on that network),
   the HA and broker container names, the allowlist, devices and widgets.
3. `docker compose up -d`. hadrs publishes no port.
4. Add the two site blocks from `deploy/Caddyfile` to the existing Caddy
   config, and give Caddy the same `HADRS_PROXY_SECRET`. A Traefik or nginx
   setup needs the same headers (see the proxy contract below).

The LAN entry's `remote_ip` allowlist needs the panel's real IP at the proxy.
Ports Docker publishes over IPv4 keep it by default. Over IPv6 through the
userland proxy, or behind another NAT, the proxy sees the Docker gateway
instead. Check the hadrs `warn` log for the address it refused.

## Proxy contract

The proxy must be the only way in, strip `Remote-User` (or your
`user_header`), `X-Hadrs-Proxy-Secret` and `X-Hadrs-Entry` from client
requests, add the shared secret and `X-Hadrs-Entry: https` or `lan-http`, set
`X-Forwarded-For` to the real client address only, run forward auth on the
HTTPS entry, and not buffer responses. The guard checks, in order: peer in
`proxy.trusted`, secret (constant time), `Host` for the entry, exactly one
`X-Forwarded-For` address, identity (user header on `https`, allowlisted IP on
`lan-http`), and `Origin` (or `Referer`) on every POST. Loopback `GET /healthz`
skips the guard.

## Config notes beyond the spec example

- Widgets: `icon` (built-in: bulb, power, thermo, garage, play, fan, lock,
  drop, blind, plug); HA widgets take an optional display `unit`.
- Devices: `match_ua` (User-Agent substring) as a fallback after the allowlist
  and `match_ip`.
- Theme: `background`, `card`, `text`, `text_secondary`, `accent`, `on`,
  `off`, `unavailable`, `offline`, `radius_px`, `font_scale`, `tile_px`,
  `columns`, `icons`.
- `[mqtt] tls = true` uses the system CA store (bundled in the image).
- `server.listen = "unix:/path"` listens on a Unix socket instead of TCP.

## Decisions to know about

- **No SSE yet.** The spec makes it optional for T2; T2 polls like T1.
- **Origin on POST.** Required (Origin, or Referer as a fallback) on every POST
  except the adapter's `/auth/*` routes, which the Shelly's native app calls
  without an `Origin`.
- **`X-Forwarded-For` must hold exactly one address.** A list means a
  client-sent value got through the proxy, so it is refused.
- **Any configured widget can be acted on** from any device, as the spec says
  everyone who gets in controls every widget; a device's `widgets` list only
  picks what its page shows.
- **Config errors** point at the line of the section or `[[widget]]` /
  `[[device]]` block that is wrong, with the key and the problem.

## Tests

```bash
cargo test
```

```bash
cargo bench --bench render
```

Covers the guard refusal and acceptance cases, tiers (T0 has no script and
works with forms), fragment/page equality, ETag/304, every preset × tier, page
and script budgets, config errors, hand-off against a mock HA WebSocket and an
in-process MQTT broker, and a replay of the Shelly session over a real socket
(checks `Content-Length` on every response and no chunking).
