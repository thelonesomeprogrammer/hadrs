mod common;
use common::*;

async fn status(t: &T, peer: &str, req: axum::http::request::Builder) -> u16 {
    send_from(&t.router, peer, req, "")
        .await
        .0
        .status()
        .as_u16()
}

#[tokio::test]
async fn accepted() {
    let t = setup();
    // Allowlisted IP on lan-http with no identity header.
    assert_eq!(status(&t, PROXY, lan("GET", "/")).await, 200);
    assert_eq!(status(&t, PROXY, https("GET", "/")).await, 200);
    // Host with a port still matches.
    assert_eq!(
        status(&t, PROXY, lan("GET", "/").header("host", "hadrs.lan:80")).await,
        200
    );
}

#[tokio::test]
async fn refused() {
    let t = setup();
    let cases: Vec<(&str, &str, axum::http::request::Builder)> = vec![
        ("non-proxy peer", "192.168.1.110:5555", lan("GET", "/")),
        ("missing secret", PROXY, {
            let mut b = lan("GET", "/");
            b.headers_mut().unwrap().remove("x-hadrs-proxy-secret");
            b
        }),
        ("wrong secret", PROXY, {
            let mut b = lan("GET", "/");
            b.headers_mut()
                .unwrap()
                .insert("x-hadrs-proxy-secret", "nope".parse().unwrap());
            b
        }),
        ("missing user on https", PROXY, {
            let mut b = https("GET", "/");
            b.headers_mut().unwrap().remove("remote-user");
            b
        }),
        ("empty user on https", PROXY, {
            let mut b = https("GET", "/");
            b.headers_mut()
                .unwrap()
                .insert("remote-user", "".parse().unwrap());
            b
        }),
        ("wrong host for lan", PROXY, {
            let mut b = lan("GET", "/");
            b.headers_mut()
                .unwrap()
                .insert("host", "dash.example.com".parse().unwrap());
            b
        }),
        ("wrong host for https", PROXY, {
            let mut b = https("GET", "/");
            b.headers_mut()
                .unwrap()
                .insert("host", "hadrs.lan".parse().unwrap());
            b
        }),
        ("non-allowlisted on lan", PROXY, {
            let mut b = lan("GET", "/");
            b.headers_mut()
                .unwrap()
                .insert("x-forwarded-for", "192.168.1.111".parse().unwrap());
            b
        }),
        ("allowlisted IP still needs auth on https", PROXY, {
            let mut b = https("GET", "/");
            b.headers_mut().unwrap().remove("remote-user");
            b.headers_mut()
                .unwrap()
                .insert("x-forwarded-for", SHELLY.parse().unwrap());
            b
        }),
        ("client-sent XFF", PROXY, {
            let mut b = lan("GET", "/");
            b.headers_mut().unwrap().insert(
                "x-forwarded-for",
                "192.168.1.110, 192.168.1.66".parse().unwrap(),
            );
            b
        }),
        (
            "two XFF headers",
            PROXY,
            lan("GET", "/").header("x-forwarded-for", "1.2.3.4"),
        ),
        ("missing XFF", PROXY, {
            let mut b = lan("GET", "/");
            b.headers_mut().unwrap().remove("x-forwarded-for");
            b
        }),
        ("unknown entry", PROXY, {
            let mut b = lan("GET", "/");
            b.headers_mut()
                .unwrap()
                .insert("x-hadrs-entry", "http".parse().unwrap());
            b
        }),
        ("foreign origin", PROXY, {
            let mut b = lan("POST", "/act/movie_scene");
            b.headers_mut()
                .unwrap()
                .insert("origin", "http://evil.example".parse().unwrap());
            b
        }),
        ("https origin on lan entry", PROXY, {
            let mut b = lan("POST", "/act/movie_scene");
            b.headers_mut()
                .unwrap()
                .insert("origin", "https://hadrs.lan".parse().unwrap());
            b
        }),
        ("missing origin and referer", PROXY, {
            let mut b = https("POST", "/perf");
            b.headers_mut().unwrap().remove("origin");
            b
        }),
        (
            "healthz from proxy without headers",
            PROXY,
            axum::http::Request::builder().uri("/healthz"),
        ),
    ];
    for (name, peer, req) in cases {
        assert_eq!(status(&t, peer, req).await, 403, "{name}");
    }
}

#[tokio::test]
async fn referer_is_a_fallback_for_origin() {
    let t = setup();
    let mut b = https("POST", "/perf");
    b.headers_mut().unwrap().remove("origin");
    let b = b.header("referer", "https://dash.example.com/?t=0");
    assert_eq!(status(&t, PROXY, b).await, 204);
}

#[tokio::test]
async fn healthz_from_loopback_skips_guard() {
    let t = setup();
    let req = axum::http::Request::builder().uri("/healthz");
    // No back end connected yet: 503, but not 403.
    assert_eq!(status(&t, "127.0.0.1:9", req).await, 503);
    t.app.cache.set_ha_up(true);
    t.app.cache.set_mqtt_up(true);
    assert_eq!(
        status(
            &t,
            "127.0.0.1:9",
            axum::http::Request::builder().uri("/healthz")
        )
        .await,
        200
    );
}

#[tokio::test]
async fn unknown_paths_404_after_guard() {
    let t = setup();
    assert_eq!(status(&t, PROXY, lan("GET", "/manifest.json")).await, 404);
    assert_eq!(
        status(&t, "10.0.0.1:1", lan("GET", "/manifest.json")).await,
        403
    );
}

#[tokio::test]
async fn device_profile_picked() {
    let t = setup();
    let (_, b) = send(&t.router, lan("GET", "/"), "").await;
    let s = String::from_utf8(b).unwrap();
    assert!(s.contains("<script>"), "shelly is T1");
    // HTTPS client from an unknown IP gets the default profile at T0.
    let (_, b) = send(&t.router, https("GET", "/"), "").await;
    let s = String::from_utf8(b).unwrap();
    assert!(!s.contains("<script"), "default is T0");
    assert!(s.contains("Movie"), "default shows every widget");
}
