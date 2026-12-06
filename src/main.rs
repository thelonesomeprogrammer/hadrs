use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tracing::{error, info};

use hadrs::app::{self, App, Handoff};
use hadrs::guard::UnixPeer;
use hadrs::state::Cache;
use hadrs::{config, ha, logging, mqtt};

fn config_path() -> String {
    std::env::var("HADRS_CONFIG").unwrap_or_else(|_| "/config/hadrs.toml".into())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("tokio runtime");
    let code = match args.get(1).map(String::as_str) {
        None | Some("serve") => rt.block_on(serve()),
        Some("healthcheck") => rt.block_on(healthcheck()),
        Some("check") => match config::load(&config_path()) {
            Ok(_) => {
                println!("config ok");
                0
            }
            Err(e) => {
                eprintln!("{e}");
                2
            }
        },
        Some(o) => {
            eprintln!("usage: hadrs [serve|check|healthcheck]  (unknown {o:?})");
            2
        }
    };
    std::process::exit(code);
}

async fn serve() -> i32 {
    logging::init();
    #[allow(deprecated)] // ring has no post-quantum KX; fine for MQTT/HA on a LAN
    let _ = rustls::crypto::ring::default_provider().install_default();
    let path = config_path();
    let cfg = match config::load(&path) {
        Ok(c) => c,
        Err(e) => {
            error!("{e}");
            eprintln!("{e}");
            return 2;
        }
    };
    app::log_startup(&cfg);

    let cache = Arc::new(Cache::new());
    let mut handoff = Handoff::default();
    if let Some(h) = cfg.ha.clone() {
        handoff.ha = Some(ha::spawn(h, cfg.ha_entities(), cache.clone()));
    }
    if let Some(m) = cfg.mqtt.clone() {
        handoff.mqtt = Some(mqtt::spawn(m, cfg.mqtt_state_topics(), cache.clone()));
    }
    let listen = cfg.listen.clone();
    let app = App::new(cfg, cache, handoff);
    let router = app::router(app);

    let shutdown = async {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("signal");
        tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = term.recv() => {} }
        info!("shutting down");
    };

    let res = if let Some(p) = listen.strip_prefix("unix:") {
        let _ = std::fs::remove_file(p);
        let l = match tokio::net::UnixListener::bind(p) {
            Ok(l) => l,
            Err(e) => {
                error!("cannot listen on {listen}: {e}");
                return 1;
            }
        };
        info!("listening on {listen}");
        axum::serve(
            l,
            router.layer(axum::Extension(UnixPeer)).into_make_service(),
        )
        .with_graceful_shutdown(shutdown)
        .await
    } else {
        let l = match tokio::net::TcpListener::bind(&listen).await {
            Ok(l) => l,
            Err(e) => {
                error!("cannot listen on {listen}: {e}");
                return 1;
            }
        };
        info!("listening on {listen}");
        axum::serve(
            l,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(shutdown)
        .await
    };
    match res {
        Ok(()) => 0,
        Err(e) => {
            error!("server error: {e}");
            1
        }
    }
}

/// `GET /healthz` on loopback without an HTTP client (scratch has no curl).
async fn healthcheck() -> i32 {
    let listen = config::load(&config_path())
        .map(|c| c.listen)
        .unwrap_or_else(|_| "0.0.0.0:8123".into());
    let port = listen
        .rsplit(':')
        .next()
        .and_then(|p| p.parse::<u16>().ok())
        .unwrap_or(8123);
    let run = async {
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await?;
        s.write_all(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await?;
        let mut buf = Vec::new();
        s.read_to_end(&mut buf).await?;
        Ok::<_, std::io::Error>(buf)
    };
    match tokio::time::timeout(Duration::from_secs(3), run).await {
        Ok(Ok(b)) if b.starts_with(b"HTTP/1.1 200") => 0,
        Ok(Ok(b)) => {
            eprintln!(
                "{}",
                String::from_utf8_lossy(&b).lines().next().unwrap_or("")
            );
            1
        }
        Ok(Err(e)) => {
            eprintln!("{e}");
            1
        }
        Err(_) => {
            eprintln!("timeout");
            1
        }
    }
}
