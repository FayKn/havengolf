use std::{
    collections::BTreeMap,
    net::{Ipv4Addr, TcpListener},
    path::Path,
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path as RoutePath, State},
    http::{StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;
use uuid::Uuid;

mod browser;

use browser::ManagedBrowser;

pub const HU_LAUNCH: &str = "https://canvas.hu.nl/accounts/1/external_tools/1134";
pub const HU_CANVAS: &str = "https://canvas.hu.nl";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CanvasRecord {
    pub title: String,
    pub detail: String,
    pub path: String,
}

impl CanvasRecord {
    pub fn url(&self) -> Option<String> {
        if self.path.starts_with('/') && !self.path.starts_with("//") {
            let url = url::Url::parse(&format!("{HU_CANVAS}{}", self.path)).ok()?;
            if url.host_str() == Some("canvas.hu.nl") {
                return Some(url.into());
            }
        }
        None
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Canvas {
    account: String,
    pub name: String,
    pub courses: Vec<CanvasRecord>,
    pub upcoming: Vec<CanvasRecord>,
    pub courses_partial: bool,
    pub upcoming_partial: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortflowRecord {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Event {
    Hello,
    Disconnect,
    Canvas(Canvas),
    CanvasUnavailable,
    PortflowProfile {
        name: String,
    },
    PortflowCollections {
        portfolio_id: String,
        entries: Vec<PortflowRecord>,
    },
    PortflowCollection {
        portfolio_id: String,
        collection_id: String,
        collection: PortflowRecord,
    },
    PortflowEvidence {
        portfolio_id: String,
        collection_id: String,
        entries: Vec<PortflowRecord>,
    },
    PortflowEvidenceError {
        portfolio_id: String,
        collection_id: String,
    },
    PortflowUnavailable,
}

#[derive(Serialize)]
struct EvidenceRequest {
    portfolio_id: String,
    collection_id: String,
}

#[derive(Default)]
pub struct Portfolio {
    pub profile: Option<String>,
    pub collections: Vec<PortflowRecord>,
    pub loaded_collections: bool,
    pub details: BTreeMap<String, PortflowRecord>,
    pub evidence: BTreeMap<String, Vec<PortflowRecord>>,
    id: Option<String>,
}

impl Portfolio {
    fn set_portfolio(&mut self, id: String) {
        if self.id.as_ref() != Some(&id) {
            let profile = self.profile.take();
            *self = Self {
                id: Some(id),
                profile,
                ..Self::default()
            };
        }
    }
}

#[derive(Default)]
pub struct Connection {
    bridge: Option<Bridge>,
    pub paired: bool,
    pub canvas_unavailable: bool,
    pub canvas: Option<Canvas>,
    pub portfolio: Portfolio,
    pending_evidence: Option<(String, Instant)>,
    pub failed_evidence: Option<String>,
}

impl Connection {
    pub fn start(&mut self, ctx: &eframe::egui::Context) -> Result<()> {
        self.stop();
        self.bridge = Some(Bridge::start(ctx.clone(), None)?);
        Ok(())
    }

    pub fn start_managed(&mut self, ctx: &eframe::egui::Context, data_dir: &Path) -> Result<()> {
        let browser = ManagedBrowser::prepare(data_dir)?;
        let bridge = Bridge::start(ctx.clone(), Some(&browser))?;
        let launch = bridge.launch.as_deref().context("Missing sign-in launch")?;
        browser.open(launch)?;
        self.stop();
        self.bridge = Some(bridge);
        Ok(())
    }

    pub fn stop(&mut self) {
        *self = Self::default();
    }

    pub fn address(&self) -> Option<&str> {
        self.bridge.as_ref().map(|bridge| bridge.address.as_str())
    }

    pub fn load_evidence(&mut self, id: String) -> Result<()> {
        let bridge = self.bridge.as_ref().context("Connect HU Canvas first")?;
        let portfolio_id = self
            .portfolio
            .id
            .clone()
            .context("Open Portfolio in the paired browser tab")?;
        anyhow::ensure!(
            self.canvas.is_some()
                && self.portfolio.profile.is_some()
                && self
                    .portfolio
                    .collections
                    .iter()
                    .any(|entry| entry.id == id),
            "Load your Portflow collections before requesting evidence"
        );
        anyhow::ensure!(
            self.pending_evidence.is_none(),
            "Wait for the current collection to finish loading"
        );
        let mut queued = bridge
            .commands
            .lock()
            .map_err(|_| anyhow::anyhow!("Could not queue evidence read"))?;
        *queued = Some(EvidenceRequest {
            portfolio_id,
            collection_id: id.clone(),
        });
        self.failed_evidence = None;
        self.pending_evidence = Some((id, Instant::now()));
        Ok(())
    }

    pub fn loading_evidence(&self, id: &str) -> bool {
        self.pending_evidence
            .as_ref()
            .is_some_and(|(loading, _)| loading == id)
    }

    pub fn has_pending_read(&self) -> bool {
        self.pending_evidence.is_some()
    }

    fn clear_requests(&mut self) {
        self.pending_evidence = None;
        self.failed_evidence = None;
        if let Some(bridge) = &self.bridge
            && let Ok(mut queued) = bridge.commands.lock()
        {
            *queued = None;
        }
    }

    pub fn poll(&mut self) {
        if self
            .pending_evidence
            .as_ref()
            .is_some_and(|(_, since)| since.elapsed() >= Duration::from_secs(18))
        {
            let failed = self.pending_evidence.take().map(|(id, _)| id);
            self.clear_requests();
            self.failed_evidence = failed;
        }
        while let Some(event) = self
            .bridge
            .as_ref()
            .and_then(|bridge| bridge.incoming.try_recv().ok())
        {
            match event {
                Event::Hello => self.paired = true,
                Event::Disconnect => self.stop(),
                Event::Canvas(canvas) => {
                    if self
                        .canvas
                        .as_ref()
                        .is_some_and(|previous| previous.account != canvas.account)
                    {
                        self.portfolio = Portfolio::default();
                        self.clear_requests();
                    }
                    self.canvas_unavailable = false;
                    self.canvas = Some(canvas);
                }
                Event::CanvasUnavailable => {
                    self.canvas_unavailable = true;
                    self.canvas = None;
                    self.portfolio = Portfolio::default();
                    self.clear_requests();
                }
                Event::PortflowProfile { name } => self.portfolio.profile = Some(name),
                Event::PortflowCollections {
                    portfolio_id,
                    entries,
                } => {
                    if self.portfolio.id.as_ref() != Some(&portfolio_id) {
                        self.clear_requests();
                    }
                    self.portfolio.set_portfolio(portfolio_id);
                    self.portfolio.collections = entries;
                    self.portfolio.loaded_collections = true;
                }
                Event::PortflowCollection {
                    portfolio_id,
                    collection_id,
                    collection,
                } => {
                    self.portfolio.set_portfolio(portfolio_id);
                    self.portfolio.details.insert(collection_id, collection);
                }
                Event::PortflowEvidence {
                    portfolio_id,
                    collection_id,
                    entries,
                } => {
                    self.portfolio.set_portfolio(portfolio_id);
                    if self.loading_evidence(&collection_id) {
                        self.clear_requests();
                    }
                    self.portfolio.evidence.insert(collection_id, entries);
                }
                Event::PortflowEvidenceError {
                    portfolio_id,
                    collection_id,
                } => {
                    if self.portfolio.id.as_ref() == Some(&portfolio_id)
                        && self.loading_evidence(&collection_id)
                    {
                        self.clear_requests();
                        self.failed_evidence = Some(collection_id);
                    }
                }
                Event::PortflowUnavailable => {
                    self.portfolio = Portfolio::default();
                    self.clear_requests();
                }
            }
        }
    }
}

struct Bridge {
    address: String,
    launch: Option<String>,
    incoming: Receiver<Event>,
    commands: Arc<Mutex<Option<EvidenceRequest>>>,
    _shutdown: oneshot::Sender<()>,
}

#[derive(Clone)]
struct BridgeState {
    key: String,
    proof: Option<String>,
    sender: SyncSender<Event>,
    commands: Arc<Mutex<Option<EvidenceRequest>>>,
    repaint: eframe::egui::Context,
}

impl Bridge {
    fn start(repaint: eframe::egui::Context, browser: Option<&ManagedBrowser>) -> Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .context("Could not start the browser connection")?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let key = Uuid::new_v4().simple().to_string();
        let address = format!("http://127.0.0.1:{port}/sync/{key}");
        let proof = browser.map(|browser| browser.proof(&address));
        let launch = proof
            .as_ref()
            .map(|proof| format!("http://127.0.0.1:{port}/launch/{key}/{proof}"));
        let (sender, incoming) = mpsc::sync_channel(64);
        let (shutdown, closed) = oneshot::channel();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let commands = Arc::new(Mutex::new(None));
        let state = BridgeState {
            key,
            proof,
            sender,
            commands: commands.clone(),
            repaint,
        };
        thread::Builder::new()
            .name("browser-bridge".into())
            .spawn(move || {
                runtime.block_on(async move {
                    let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
                        return;
                    };
                    let service = Router::new()
                        .route("/launch/{key}/{proof}", get(launch_page))
                        .route("/sync/{key}", post(receive))
                        .route("/sync/{key}/command", post(command))
                        .layer(DefaultBodyLimit::max(1024 * 1024))
                        .with_state(state);
                    // Dropping the server immediately invalidates the pairing and closes its socket.
                    let task = tokio::spawn(async move {
                        let _ = axum::serve(listener, service).await;
                    });
                    let _ = closed.await;
                    task.abort();
                });
            })?;
        Ok(Self {
            address,
            launch,
            incoming,
            commands,
            _shutdown: shutdown,
        })
    }
}

async fn launch_page(
    State(state): State<BridgeState>,
    RoutePath((key, proof)): RoutePath<(String, String)>,
) -> Response {
    if key != state.key || state.proof.as_deref() != Some(&proof) {
        return StatusCode::NOT_FOUND.into_response();
    }
    const PAGE: &str = r#"<!doctype html><html lang="en"><meta charset="utf-8">
<title>HavenGolf · HU sign-in</title><style>body{margin:12vh auto;padding:24px;
max-width:520px;background:#f8f2eb;color:#27162b;font:17px/1.6 system-ui}
h1{font:48px Georgia,serif}</style><main id="havengolf-launch"><h1>HU sign-in</h1>
<p id="status">Opening Canvas. If this page stays open, use the existing-browser option in HavenGolf.</p></main></html>"#;
    (
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::REFERRER_POLICY, "no-referrer"),
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'",
            ),
        ],
        Html(PAGE),
    )
        .into_response()
}

async fn receive(
    State(state): State<BridgeState>,
    RoutePath(key): RoutePath<String>,
    Json(event): Json<Event>,
) -> StatusCode {
    if key != state.key {
        return StatusCode::UNAUTHORIZED;
    }
    if state.sender.try_send(event).is_err() {
        return StatusCode::SERVICE_UNAVAILABLE;
    }
    state.repaint.request_repaint();
    StatusCode::NO_CONTENT
}

async fn command(State(state): State<BridgeState>, RoutePath(key): RoutePath<String>) -> Response {
    if key != state.key {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Ok(mut commands) = state.commands.lock() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    match commands.take() {
        Some(command) => Json(command).into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    }
}

pub fn export_companion(parent: &Path) -> Result<std::path::PathBuf> {
    let directory = parent.join("HavenGolf Browser Companion");
    // Reserve a new directory so loading the companion can never overwrite user files.
    std::fs::create_dir(&directory)
        .context("Choose a folder without an existing HavenGolf Browser Companion directory")?;
    write_companion(&directory, None)?;
    Ok(directory)
}

fn write_companion(directory: &Path, managed_key: Option<&str>) -> Result<()> {
    for (name, contents) in [
        ("bootstrap.js", include_str!("../browser/bootstrap.js")),
        ("popup.html", include_str!("../browser/popup.html")),
        ("popup.js", include_str!("../browser/popup.js")),
        ("canvas.js", include_str!("../browser/canvas.js")),
        ("worker.js", include_str!("../browser/worker.js")),
        ("observer.js", include_str!("../browser/observer.js")),
        ("relay.js", include_str!("../browser/relay.js")),
    ] {
        crate::model::write_atomic(&directory.join(name), contents.as_bytes())?;
    }
    crate::model::write_atomic(
        &directory.join("icon.png"),
        include_bytes!("../browser/icon.png"),
    )?;
    let source = include_str!("../browser/manifest.json");
    if let Some(key) = managed_key {
        let mut manifest: serde_json::Value = serde_json::from_str(source)?;
        manifest["content_scripts"]
            .as_array_mut()
            .context("Browser manifest has no scripts")?
            .push(serde_json::json!({
                "matches": ["http://127.0.0.1/*"],
                "js": ["bootstrap.js"],
                "run_at": "document_end"
            }));
        crate::model::write_atomic(
            &directory.join("managed.js"),
            format!("globalThis.havengolfManagedKey = {key:?};\n").as_bytes(),
        )?;
        crate::model::write_atomic(
            &directory.join("manifest.json"),
            &serde_json::to_vec_pretty(&manifest)?,
        )?;
    } else {
        crate::model::write_atomic(
            &directory.join("managed.js"),
            include_bytes!("../browser/managed.js"),
        )?;
        crate::model::write_atomic(&directory.join("manifest.json"), source.as_bytes())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpStream,
        time::{Duration, Instant},
    };

    fn send(address: &str, body: &str) -> Result<String> {
        let url = url::Url::parse(address)?;
        let port = url.port().context("missing bridge port")?;
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
        stream.set_read_timeout(Some(Duration::from_secs(3)))?;
        write!(
            stream,
            "POST {} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            url.path(),
            body.len()
        )?;
        let mut response = String::new();
        stream.read_to_string(&mut response)?;
        Ok(response)
    }

    fn poll_until(connection: &mut Connection, condition: impl Fn(&Connection) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            connection.poll();
            if condition(connection) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "browser bridge did not deliver the event"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn loopback_connections_require_the_current_address_and_clear_account_data() -> Result<()> {
        let mut connection = Connection::default();
        connection.start(&eframe::egui::Context::default())?;
        let address = connection.address().unwrap().to_owned();
        let wrong = format!("{}/wrong", address.rsplit_once('/').unwrap().0);

        assert!(send(&wrong, r#"{"kind":"hello"}"#)?.starts_with("HTTP/1.1 401"));
        connection.poll();
        assert!(!connection.paired);
        assert!(send(&address, r#"{"kind":"hello"}"#)?.starts_with("HTTP/1.1 204"));
        poll_until(&mut connection, |connection| connection.paired);
        assert!(connection.canvas.is_none());

        assert!(
            send(
                &address,
                r#"{"kind":"portflow_profile","name":"Fixture Student"}"#
            )?
            .starts_with("HTTP/1.1 204")
        );
        assert!(send(&address, r#"{"kind":"canvas","account":"7","name":"Fixture Student","courses":[{"title":"Open-ICT","detail":"TEST-1","path":"/courses/1"}],"upcoming":[],"courses_partial":false,"upcoming_partial":false}"#)?.starts_with("HTTP/1.1 204"));
        poll_until(&mut connection, |connection| connection.canvas.is_some());
        assert_eq!(
            connection.canvas.as_ref().unwrap().courses[0]
                .url()
                .as_deref(),
            Some("https://canvas.hu.nl/courses/1")
        );
        assert_eq!(
            connection.portfolio.profile.as_deref(),
            Some("Fixture Student")
        );

        assert!(connection.load_evidence("unlisted".into()).is_err());
        assert!(send(&address, r#"{"kind":"portflow_collections","portfolio_id":"p1","entries":[{"id":"c1","title":"Test collectie"}]}"#)?.starts_with("HTTP/1.1 204"));
        poll_until(&mut connection, |connection| {
            connection.portfolio.loaded_collections
        });
        connection.load_evidence("c1".into())?;
        let command = format!("{address}/command");
        assert!(send(&format!("{wrong}/command"), "")?.starts_with("HTTP/1.1 401"));
        let response = send(&command, "")?;
        assert!(response.starts_with("HTTP/1.1 200"));
        assert!(response.contains(r#"{"portfolio_id":"p1","collection_id":"c1"}"#));
        assert!(send(&command, "")?.starts_with("HTTP/1.1 204"));
        assert!(connection.loading_evidence("c1"));

        assert!(send(&address, r#"{"kind":"portflow_evidence","portfolio_id":"p1","collection_id":"c1","entries":[{"id":"e1","title":"Fixture"}]}"#)?.starts_with("HTTP/1.1 204"));
        poll_until(&mut connection, |connection| {
            connection.portfolio.evidence.contains_key("c1")
        });
        assert!(!connection.has_pending_read());
        assert!(send(&address, r#"{"kind":"canvas_unavailable"}"#)?.starts_with("HTTP/1.1 204"));
        poll_until(&mut connection, |connection| connection.canvas_unavailable);
        assert!(connection.canvas.is_none());
        assert!(connection.portfolio.evidence.is_empty());

        connection.start(&eframe::egui::Context::default())?;
        assert_ne!(connection.address(), Some(address.as_str()));
        assert!(!connection.paired);
        Ok(())
    }
}
