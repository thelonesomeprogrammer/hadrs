//! `tracing` to stdout. `HADRS_LOG` is the filter (default `info`),
//! `HADRS_LOG_FORMAT` is `pretty` (default) or `json`.

use tracing_subscriber::EnvFilter;

pub fn init() {
    let filter = EnvFilter::try_from_env("HADRS_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    let json = std::env::var("HADRS_LOG_FORMAT").is_ok_and(|v| v.eq_ignore_ascii_case("json"));
    let b = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stdout);
    if json {
        b.json().flatten_event(true).init();
    } else {
        b.init();
    }
}
