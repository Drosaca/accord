//! Accord server: binds 127.0.0.1 only, serves the embedded UI and the JSON API.
mod api;

use axum::http::header;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use std::net::{Ipv4Addr, SocketAddr};

const INDEX: &str = include_str!("../ui/index.html");
const APP_CSS: &str = include_str!("../ui/app.css");
const LINTER_CSS: &str = include_str!("../ui/linter.css");
const ANALYSE_JS: &str = include_str!("../ui/analyse.js");
const CSV_JS: &str = include_str!("../ui/csv.js");
const DATA_JS: &str = include_str!("../ui/data.js");
const DATA_CSS: &str = include_str!("../ui/data.css");
const SAVES_JS: &str = include_str!("../ui/saves.js");
const LINTER_JS: &str = include_str!("../ui/linter.js");

fn asset(ct: &'static str, body: &'static str) -> impl IntoResponse {
    ([(header::CONTENT_TYPE, ct), (header::CACHE_CONTROL, "no-store")], body)
}

/// Full application: embedded UI files plus the API router.
fn app(state: api::AppState) -> Router {
    Router::new()
        .route("/", get(|| async { asset("text/html; charset=utf-8", INDEX) }))
        .route("/index.html", get(|| async { asset("text/html; charset=utf-8", INDEX) }))
        .route("/app.css", get(|| async { asset("text/css; charset=utf-8", APP_CSS) }))
        .route("/linter.css", get(|| async { asset("text/css; charset=utf-8", LINTER_CSS) }))
        .route("/analyse.js", get(|| async { asset("text/javascript; charset=utf-8", ANALYSE_JS) }))
        .route("/csv.js", get(|| async { asset("text/javascript; charset=utf-8", CSV_JS) }))
        .route("/data.js", get(|| async { asset("text/javascript; charset=utf-8", DATA_JS) }))
        .route("/data.css", get(|| async { asset("text/css; charset=utf-8", DATA_CSS) }))
        .route("/saves.js", get(|| async { asset("text/javascript; charset=utf-8", SAVES_JS) }))
        .route("/linter.js", get(|| async { asset("text/javascript; charset=utf-8", LINTER_JS) }))
        .merge(api::router(state))
        .layer(axum::middleware::from_fn(api::local_only))
}

/// Port used unless `--port` is given. The browser keeps the My linter saves per address, port included:
/// a port that changed at each start would hide them.
const DEFAULT_PORT: u16 = 27182;

/// Bind on loopback only; port 0 picks a free port.
async fn bind_local(port: u16) -> std::io::Result<tokio::net::TcpListener> {
    tokio::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port))).await
}

async fn serve(listener: tokio::net::TcpListener) -> std::io::Result<()> {
    axum::serve(listener, app(api::AppState::embedded())).await
}

fn open_browser(url: &str) {
    let result = if cfg!(target_os = "windows") {
        std::process::Command::new("cmd").args(["/C", "start", "", url]).spawn()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(url).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(url).spawn()
    };
    if result.is_err() {
        eprintln!("Could not open the browser; open the address manually.");
    }
}

#[tokio::main]
async fn main() {
    let mut port = None;
    let mut browser = true;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--no-browser" => browser = false,
            "--port" => match args.next().and_then(|v| v.parse().ok()) {
                Some(p) => port = Some(p),
                None => {
                    eprintln!("--port expects a port number");
                    std::process::exit(2);
                }
            },
            _ => {
                eprintln!("Usage: accord [--port N] [--no-browser]");
                std::process::exit(2);
            }
        }
    }
    let bound = match port {
        Some(p) => bind_local(p).await,
        None => match bind_local(DEFAULT_PORT).await {
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                eprintln!("Port {DEFAULT_PORT} is in use (is Accord already running?): using a free port.");
                eprintln!("Your My linter saves are only visible at http://127.0.0.1:{DEFAULT_PORT}/.");
                bind_local(0).await
            }
            r => r,
        },
    };
    let listener = match bound {
        Ok(l) => l,
        Err(e) => {
            eprintln!("Could not open the port: {e}");
            std::process::exit(1);
        }
    };
    let url = format!("http://{}/", listener.local_addr().expect("local addr"));
    println!("Accord is available at {url}");
    if browser {
        open_browser(&url);
    }
    if let Err(e) = serve(listener).await {
        eprintln!("Server error: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    async fn get_raw(addr: SocketAddr, path: &str) -> String {
        get_host(addr, path, "127.0.0.1").await
    }
    async fn get_host(addr: SocketAddr, path: &str, host: &str) -> String {
        let host = host.to_string();
        let path = path.to_string();
        tokio::task::spawn_blocking(move || {
            use std::io::{Read, Write};
            let mut s = std::net::TcpStream::connect(addr).unwrap();
            let req = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
            s.write_all(req.as_bytes()).unwrap();
            let mut out = Vec::new();
            s.read_to_end(&mut out).unwrap();
            String::from_utf8_lossy(&out).into_owned()
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn test_binds_localhost_only() {
        let listener = bind_local(0).await.unwrap();
        let addr = listener.local_addr().unwrap();
        assert!(addr.ip().is_loopback());
        assert_eq!(addr.ip().to_string(), "127.0.0.1");
        assert_ne!(addr.port(), 0);
        let task = tokio::spawn(serve(listener));

        let page = get_raw(addr, "/").await;
        assert!(page.starts_with("HTTP/1.1 200"), "{page}");
        assert!(page.to_lowercase().contains("content-type: text/html"));
        assert!(page.contains("<html"));

        let css = get_raw(addr, "/app.css").await;
        assert!(css.to_lowercase().contains("content-type: text/css"));
        let js = get_raw(addr, "/linter.js").await;
        assert!(js.to_lowercase().contains("content-type: text/javascript"));
        assert!(get_host(addr, "/", "evil.example").await.starts_with("HTTP/1.1 403"));
        assert!(get_host(addr, "/api/state", "evil.example").await.starts_with("HTTP/1.1 403"));
        assert!(get_raw(addr, "/test_ui.py").await.starts_with("HTTP/1.1 404"));

        let st = get_raw(addr, "/api/state").await;
        assert!(st.starts_with("HTTP/1.1 200"), "{st}");
        let body = st.split("\r\n\r\n").nth(1).unwrap();
        let v: serde_json::Value = serde_json::from_str(body.trim()).unwrap_or_else(|_| {
            // chunked encoding: take the JSON object between the outermost braces
            let a = body.find('{').unwrap();
            let b = body.rfind('}').unwrap();
            serde_json::from_str(&body[a..=b]).unwrap()
        });
        assert!(v.get("sonar").is_some());
        task.abort();
    }
}
