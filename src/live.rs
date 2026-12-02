use std::{
    collections::{BTreeMap, VecDeque},
    net::{Ipv4Addr, TcpListener},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use axum::{
    Json, Router,
    extract::{
        DefaultBodyLimit, Path as RoutePath, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, oneshot};
use uuid::Uuid;

mod browser;
mod cache;
mod feedback;
mod media;
mod native;

pub use feedback::{FeedbackCommand, FeedbackEntry, FeedbackError, FeedbackResult, FeedbackTarget};
pub use media::{
    Capture, GoalPicker, MediaError, MediaResult, OfficeSlide, PreviewDocument, PreviewSheet,
    SlidePicture, SlideText, Upload, VersionOptions,
};
use media::{Command, MediaOperation, PROTOCOL, UploadSlot};
type ThumbnailResult = std::result::Result<Option<image::RgbaImage>, MediaError>;

use browser::ManagedBrowser;

pub const HU_LAUNCH: &str = "https://canvas.hu.nl/accounts/1/external_tools/1134";
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PortflowRecord {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub goals: Option<Vec<String>>,
    #[serde(default)]
    pub latest_version_at: Option<i64>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Event {
    #[serde(skip)]
    LinkedGoals {
        ticket: Uuid,
        result: std::result::Result<Vec<String>, MediaError>,
    },

    #[serde(skip)]
    Versions {
        ticket: Uuid,
        result: std::result::Result<VersionOptions, MediaError>,
    },

    #[serde(skip)]
    Thumbnail {
        ticket: Uuid,
        result: ThumbnailResult,
    },
    #[serde(skip)]
    Feedback {
        ticket: Uuid,
        result: std::result::Result<FeedbackResult, FeedbackError>,
    },
    #[serde(skip)]
    GoalPicker {
        ticket: Uuid,
        result: std::result::Result<GoalPicker, MediaError>,
    },
    #[serde(skip)]
    EvidenceEdited {
        request_id: String,
        evidence: String,
    },
    LaunchPageOpened,
    Hello {
        #[serde(default)]
        protocol: u32,
        #[serde(default)]
        managed_browser: bool,
    },
    Disconnect,
    BrowserTabClosed,
    PortflowSession {
        origin: String,
        authorization: String,
        csrf: Option<String>,
    },
    #[serde(skip)]
    NativeVerified {
        attempt: Uuid,
        result: std::result::Result<(), EvidenceError>,
    },
    #[serde(skip)]
    NativeEvidence {
        request: EvidenceRequest,
        result: std::result::Result<EvidenceList, EvidenceError>,
    },
    BrowserSignInRequired,
    PortflowProfile {
        name: String,
    },
    PortflowCollections {
        portfolio_id: String,
        entries: Vec<PortflowRecord>,
        #[serde(default)]
        partial: bool,
    },
    PortflowCollection {
        portfolio_id: String,
        collection_id: String,
        collection: PortflowRecord,
    },
    PortflowEvidence {
        portfolio_id: String,
        collection_id: String,
        request_id: String,
        entries: Vec<PortflowRecord>,
        partial: bool,
    },
    PortflowEvidenceError {
        portfolio_id: String,
        collection_id: String,
        request_id: String,
        reason: EvidenceError,
    },
    PortflowUnavailable,
    PortflowUploaded {
        request_id: String,
    },
    PortflowPreview {
        request_id: String,
        capture: Capture,
    },
    PortflowMediaError {
        request_id: String,
        reason: MediaError,
    },
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceError {
    Session,
    Format,
    Request,
    Timeout,
}

impl EvidenceError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Session => {
                "The Portflow session changed. Reload the connected tab or sign in again."
            }
            Self::Format => "Portflow returned evidence in a format HavenGolf couldn’t read.",
            Self::Request => "Portflow couldn’t return this collection’s evidence. Try again.",
            Self::Timeout => {
                "The connected browser did not respond. Keep its Portflow tab open and retry."
            }
        }
    }
}

#[derive(Clone, Serialize)]
struct EvidenceRequest {
    portfolio_id: String,
    collection_id: String,
    request_id: String,
}

#[derive(Serialize, Deserialize)]
pub struct EvidenceList {
    pub entries: Vec<PortflowRecord>,
    pub partial: bool,
}

struct Pending {
    id: String,
    request: String,
    since: Instant,
}

#[derive(Default)]
pub struct Portfolio {
    pub profile: Option<String>,
    pub collections: Vec<PortflowRecord>,
    pub loaded_collections: bool,
    pub details: BTreeMap<String, PortflowRecord>,
    pub evidence: BTreeMap<String, EvidenceList>,
    pub id: Option<String>,
}

impl Portfolio {
    pub fn collection_records(&self) -> Vec<&PortflowRecord> {
        let mut entries = self.collections.iter().collect::<Vec<_>>();
        entries.extend(
            self.details
                .values()
                .filter(|detail| !self.collections.iter().any(|entry| entry.id == detail.id)),
        );
        entries
    }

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

enum BrowserMode {
    SignIn {
        windowless: bool,
    },
    Closing(Instant),
    Connecting(Instant),
    Background,
    EndingBackground(Instant),
    BrowserTab {
        monitor_exit: bool,
        close_at: Option<Instant>,
        force_quit_at: Option<Instant>,
    },
}

struct BrowserSession {
    browser: ManagedBrowser,
    child: std::process::Child,
    mode: BrowserMode,
}

impl Drop for BrowserSession {
    fn drop(&mut self) {
        if matches!(
            self.mode,
            BrowserMode::Connecting(_) | BrowserMode::Background | BrowserMode::EndingBackground(_)
        ) && self.child.try_wait().is_ok_and(|status| status.is_none())
        {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[derive(Default)]
pub struct Connection {
    bridge: Option<Bridge>,
    pub cache_directory: Option<PathBuf>,
    managed: Option<BrowserSession>,
    pub browser_error: Option<String>,
    pub paired: bool,
    pub needs_companion_update: bool,
    pub portfolio: Portfolio,
    pending_evidence: Option<Pending>,
    pub failed_evidence: Option<(String, EvidenceError)>,
    media: Option<MediaOperation>,
    pub media_result: Option<MediaResult>,
    pub linked_goals: Vec<(Uuid, std::result::Result<Vec<String>, MediaError>)>,
    version_ticket: Option<Uuid>,
    pub versions: Option<(Uuid, std::result::Result<VersionOptions, MediaError>)>,

    pub thumbnail: Option<(Uuid, ThumbnailResult)>,
    pub feedback: Option<(Uuid, std::result::Result<FeedbackResult, FeedbackError>)>,
    feedback_ticket: Option<Uuid>,
    pub goal_picker: Option<(Uuid, std::result::Result<GoalPicker, MediaError>)>,
    goal_ticket: Option<Uuid>,
    diagnostics: Vec<&'static str>,
    browser_closed: bool,
    native_session: Option<native::Session>,
    native_probe: Option<(Uuid, native::Session)>,
}

impl Connection {
    pub fn record_connection_step(&mut self, step: &'static str) {
        if self.diagnostics.last() != Some(&step) && self.diagnostics.len() < 24 {
            self.diagnostics.push(step);
        }
    }

    pub fn connection_diagnostics(&self) -> Option<String> {
        if self.diagnostics.is_empty() {
            return None;
        }
        Some(format!(
            "HavenGolf {} ({} {})\n{}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            self.diagnostics.join("\n")
        ))
    }

    pub fn start(&mut self, ctx: &eframe::egui::Context) -> Result<()> {
        self.stop();
        self.diagnostics.clear();
        self.record_connection_step("Existing-browser pairing started");
        self.bridge = Some(Bridge::start(ctx.clone(), None)?);
        Ok(())
    }

    pub fn start_managed(
        &mut self,
        ctx: &eframe::egui::Context,
        data_dir: &Path,
        windowless: bool,
    ) -> Result<()> {
        self.stop();
        self.diagnostics.clear();
        self.record_connection_step("Dedicated browser sign-in started");
        let browser = ManagedBrowser::prepare(data_dir)?;
        let bridge = Bridge::start(ctx.clone(), Some(&browser))?;
        let launch = bridge.launch.as_deref().context("Missing sign-in launch")?;
        let child = browser.open(launch, false)?;
        self.managed = Some(BrowserSession {
            browser,
            child,
            mode: BrowserMode::SignIn { windowless },
        });
        self.bridge = Some(bridge);
        self.record_connection_step("Dedicated browser process launched");
        Ok(())
    }

    pub fn stop(&mut self) {
        *self = Self {
            diagnostics: std::mem::take(&mut self.diagnostics),
            cache_directory: self.cache_directory.take(),
            ..Self::default()
        };
    }

    pub fn address(&self) -> Option<&str> {
        self.bridge.as_ref().map(|bridge| bridge.address.as_str())
    }

    pub fn connected(&self) -> bool {
        self.portfolio.profile.is_some()
            && self.managed.as_ref().is_none_or(|session| {
                matches!(
                    session.mode,
                    BrowserMode::Background | BrowserMode::BrowserTab { .. }
                )
            })
    }

    pub fn managing_browser(&self) -> bool {
        self.managed.is_some()
    }

    pub fn can_show_browser(&self) -> bool {
        self.browser_media_available()
            && self
                .managed
                .as_ref()
                .is_none_or(|session| matches!(session.mode, BrowserMode::BrowserTab { .. }))
    }

    pub fn browser_media_available(&self) -> bool {
        self.connected() && !self.browser_closed
    }

    pub fn media_available(&self) -> bool {
        self.connected() && (self.native_session.is_some() || !self.browser_closed)
    }

    fn browser_tab_closed(&mut self) {
        if self.native_session.is_none() && self.native_probe.is_none() {
            self.stop();
            return;
        }
        self.browser_closed = true;
        if !self.managed.as_ref().is_some_and(|session| {
            matches!(
                session.mode,
                BrowserMode::BrowserTab {
                    force_quit_at: Some(_),
                    ..
                }
            )
        }) {
            self.managed = None;
        }
        if self.native_session.is_none() {
            self.clear_requests();
            if self.media_busy() {
                self.clear_media();
                self.media_result = Some(MediaResult::Failed(MediaError::Session));
            }
        }
        self.record_connection_step("Portflow tab closed");
    }

    fn verify_native(&mut self, origin: &str, authorization: &str, csrf: Option<&str>) {
        let Some(session) = native::Session::new(origin, authorization, csrf) else {
            return;
        };
        if self
            .native_session
            .as_ref()
            .is_some_and(|active| active.same_credentials(&session))
            || self
                .native_probe
                .as_ref()
                .is_some_and(|(_, active)| active.same_credentials(&session))
        {
            return;
        }
        let Some(bridge) = &self.bridge else {
            return;
        };
        let attempt = Uuid::new_v4();
        let pending = session.clone();
        if bridge
            .run_native(move |_| Event::NativeVerified {
                attempt,
                result: session.verify(),
            })
            .is_ok()
        {
            self.native_probe = Some((attempt, pending));
        }
    }

    pub fn handoff_in_progress(&self) -> bool {
        self.managed.as_ref().is_some_and(|session| {
            matches!(
                session.mode,
                BrowserMode::Closing(_)
                    | BrowserMode::Connecting(_)
                    | BrowserMode::EndingBackground(_)
            )
        })
    }

    fn poll_browser(&mut self, ctx: &eframe::egui::Context) -> Result<()> {
        let ready_to_close =
            self.native_session.is_some() && self.portfolio.id.is_some() && !self.media_busy();
        let Some(session) = self.managed.as_mut() else {
            return Ok(());
        };
        let exited = session.child.try_wait()?.is_some();
        match session.mode {
            BrowserMode::SignIn { windowless }
                if self.portfolio.profile.is_some()
                    && (!windowless || self.portfolio.id.is_some()) =>
            {
                if windowless && !exited {
                    if let Some(bridge) = &self.bridge {
                        bridge.queue(Command::CloseSignInTab)?;
                        session.mode = BrowserMode::Closing(Instant::now());
                    }
                } else {
                    session.mode = BrowserMode::BrowserTab {
                        monitor_exit: !exited,
                        close_at: None,
                        force_quit_at: None,
                    };
                }
            }
            BrowserMode::Closing(_) if exited => {
                // A fresh bridge makes responses from the previous browser obsolete.
                let bridge = Bridge::start(ctx.clone(), Some(&session.browser))?;
                let launch = bridge
                    .launch
                    .as_deref()
                    .context("Missing windowless launch")?;
                let child = session.browser.open(launch, true)?;
                session.child = child;
                session.mode = BrowserMode::Connecting(Instant::now());
                self.portfolio = Portfolio::default();
                self.native_session = None;
                self.native_probe = None;
                self.paired = false;
                self.bridge = Some(bridge);
                self.record_connection_step("Windowless browser process launched");
            }
            BrowserMode::Closing(started) if started.elapsed() > Duration::from_secs(10) => {
                anyhow::bail!(
                    "The sign-in browser did not quit on its own. Connect using a browser tab."
                );
            }
            BrowserMode::Connecting(started) if started.elapsed() > Duration::from_secs(23) => {
                anyhow::bail!(
                    "Portflow did not reconnect windowlessly. Connect using a browser tab."
                );
            }
            BrowserMode::EndingBackground(started)
                if exited || started.elapsed() > Duration::from_secs(3) =>
            {
                anyhow::bail!(
                    "HU requires verification in a browser window. Pair an existing Portflow tab or use Open sign-in window."
                );
            }
            BrowserMode::BrowserTab {
                monitor_exit: true, ..
            }
            | BrowserMode::Background
                if exited =>
            {
                self.managed = None;
                self.browser_tab_closed();
            }
            BrowserMode::BrowserTab {
                ref mut close_at,
                ref mut force_quit_at,
                monitor_exit,
            } => {
                let now = Instant::now();
                if force_quit_at.is_some_and(|at| now >= at) {
                    if monitor_exit && session.child.kill().is_ok() {
                        let _ = session.child.wait();
                    }
                    self.managed = None;
                    self.browser_tab_closed();
                } else if ready_to_close && force_quit_at.is_none() {
                    let close = *close_at.get_or_insert(now + Duration::from_secs(5));
                    if now >= close {
                        if let Some(bridge) = &self.bridge {
                            bridge.queue(Command::CloseSignInTab)?;
                        }
                        if monitor_exit {
                            browser::quit_application(session.child.id());
                        }
                        *force_quit_at = Some(now + Duration::from_secs(3));
                    }
                }
            }
            BrowserMode::Connecting(_) if exited => {
                anyhow::bail!("The windowless browser closed. Connect using a browser tab.");
            }
            _ => {}
        }
        Ok(())
    }

    fn cache(&self, kind: &str, id: &str) -> Option<cache::Cache> {
        let root = self.cache_directory.as_ref()?;
        Some(cache::Cache::new(root, &self.thumbnail_scope()?, kind, id))
    }

    pub fn load_evidence(&mut self, id: String) -> Result<()> {
        let bridge = self.bridge.as_ref().context("Connect to Portflow first")?;
        let portfolio_id = self
            .portfolio
            .id
            .clone()
            .context("Open your Portflow portfolio first")?;
        anyhow::ensure!(
            self.connected()
                && (self
                    .portfolio
                    .collections
                    .iter()
                    .any(|entry| entry.id == id)
                    || self.portfolio.details.contains_key(&id)),
            "Select a collection from the connected Portflow portfolio"
        );
        let request_id = Uuid::new_v4().simple().to_string();
        let request = EvidenceRequest {
            portfolio_id,
            collection_id: id.clone(),
            request_id: request_id.clone(),
        };
        if let Some(session) = self.native_session.clone() {
            let cache = self.cache("collection", &id);
            if let Some(cache) = &cache
                && !self.portfolio.evidence.contains_key(&id)
                && let Some(entries) = cache.read_json("list.json")
            {
                self.portfolio.evidence.insert(id.clone(), entries);
            }
            bridge.run_native(move |cancelled| {
                let result = session.evidence(&request, cancelled);
                if let (Ok(list), Some(cache)) = (&result, &cache)
                    && !list.partial
                {
                    cache.write_json("list.json", list);
                }
                Event::NativeEvidence { request, result }
            })?;
        } else {
            anyhow::ensure!(
                !self.browser_closed,
                "Wait for HavenGolf to verify the Portflow session"
            );
            bridge.queue(Command::Read(request))?;
        }
        self.failed_evidence = None;
        self.pending_evidence = Some(Pending {
            id,
            request: request_id,
            since: Instant::now(),
        });
        Ok(())
    }

    fn collection_title(&self, id: &str) -> Result<&str> {
        self.portfolio
            .collection_records()
            .into_iter()
            .find(|entry| entry.id == id)
            .map(|entry| entry.title.as_str())
            .context("Select a collection from the connected Portflow portfolio")
    }

    pub fn loading_evidence(&self, id: &str) -> bool {
        self.pending_evidence
            .as_ref()
            .is_some_and(|loading| loading.id == id)
    }

    pub fn has_pending_read(&self) -> bool {
        self.pending_evidence.is_some()
    }

    fn accepts_evidence(&self, portfolio: &str, collection: &str, request: &str) -> bool {
        self.portfolio.id.as_deref() == Some(portfolio)
            && self
                .pending_evidence
                .as_ref()
                .is_some_and(|loading| loading.id == collection && loading.request == request)
    }

    fn clear_requests(&mut self) {
        self.pending_evidence = None;
        self.failed_evidence = None;
        if let Some(bridge) = &self.bridge
            && let Ok(mut queued) = bridge.commands.lock()
        {
            queued.retain(|command| !command.is_read());
        }
    }

    pub fn poll(&mut self, ctx: &eframe::egui::Context) {
        if let Some(media) = &self.media
            && media.since.elapsed() >= Duration::from_secs(150)
        {
            self.media_result = Some(MediaResult::Failed(if media.upload {
                MediaError::Unconfirmed
            } else {
                MediaError::Preview
            }));
            self.clear_media();
        }
        if self
            .pending_evidence
            .as_ref()
            .is_some_and(|loading| loading.since.elapsed() >= Duration::from_secs(30))
        {
            let failed = self.pending_evidence.take().map(|loading| loading.id);
            self.clear_requests();
            self.failed_evidence = failed.map(|id| (id, EvidenceError::Timeout));
        }
        while let Some(event) = self
            .bridge
            .as_ref()
            .and_then(|bridge| bridge.incoming.try_recv().ok())
        {
            match event {
                Event::LinkedGoals { ticket, result } => self.linked_goals.push((ticket, result)),
                Event::Versions { ticket, result } if Some(ticket) == self.version_ticket => {
                    self.versions = Some((ticket, result))
                }
                Event::Thumbnail { ticket, result } => self.thumbnail = Some((ticket, result)),
                Event::Feedback { ticket, result } if self.feedback_ticket == Some(ticket) => {
                    self.feedback = Some((ticket, result));
                }
                Event::GoalPicker { ticket, result } => {
                    if self.goal_ticket == Some(ticket) {
                        self.goal_picker = Some((ticket, result));
                    }
                }
                Event::EvidenceEdited {
                    request_id,
                    evidence,
                } if self
                    .media
                    .as_ref()
                    .is_some_and(|media| media.id == request_id) =>
                {
                    let collection = self.media.take().unwrap().collection;
                    self.clear_media();
                    self.media_result = Some(MediaResult::Edited(collection, evidence));
                }
                Event::LaunchPageOpened => {
                    self.record_connection_step("Browser opened the sign-in page")
                }
                Event::Hello {
                    protocol,
                    managed_browser,
                } => {
                    self.paired =
                        supports_companion(protocol, managed_browser, self.managing_browser());
                    self.needs_companion_update = !self.paired;
                    self.record_connection_step(if self.paired {
                        "Browser companion paired"
                    } else {
                        "Browser companion handshake rejected"
                    });
                }
                Event::Disconnect if !self.handoff_in_progress() => self.stop(),
                Event::BrowserTabClosed if !self.handoff_in_progress() => self.browser_tab_closed(),
                Event::PortflowSession {
                    origin,
                    authorization,
                    csrf,
                } if self.paired => {
                    self.verify_native(&origin, &authorization, csrf.as_deref());
                }
                Event::NativeVerified { attempt, result }
                    if self
                        .native_probe
                        .as_ref()
                        .is_some_and(|(active, _)| *active == attempt) =>
                {
                    let (_, session) = self.native_probe.take().unwrap();
                    if result.is_ok() {
                        let handoff = self.native_session.is_none();
                        self.native_session = Some(session);
                        self.record_connection_step("Desktop Portflow HTTP session verified");
                        if handoff {
                            // A browser read may have started before the desktop session was ready.
                            // Reissue it under the verified scope so the cached list can appear now.
                            if let Some(id) = self
                                .pending_evidence
                                .as_ref()
                                .map(|pending| pending.id.clone())
                            {
                                let _ = self.load_evidence(id);
                            }
                            for (id, list) in &self.portfolio.evidence {
                                if !list.partial
                                    && let Some(cache) = self.cache("collection", id)
                                    && cache.read("list.json", 4 * 1024 * 1024).is_none()
                                {
                                    cache.write_json("list.json", list);
                                }
                            }
                        }
                    } else {
                        self.record_connection_step(
                            "Could not verify an independent Portflow HTTP session",
                        );
                        if self.browser_closed && self.native_session.is_none() {
                            self.stop();
                        }
                    }
                }
                Event::NativeEvidence { request, result }
                    if self.accepts_evidence(
                        &request.portfolio_id,
                        &request.collection_id,
                        &request.request_id,
                    ) =>
                {
                    if let Err(EvidenceError::Session) = result {
                        self.native_session = None;
                        if self.browser_closed {
                            self.stop();
                            self.browser_error = Some(
                                "The Portflow session expired. Sign in again to refresh it.".into(),
                            );
                            continue;
                        }
                    }
                    match result {
                        Ok(list) => {
                            self.clear_requests();
                            self.portfolio.evidence.insert(request.collection_id, list);
                        }
                        Err(reason) => {
                            let id = request.collection_id.clone();
                            let fallback = !self.browser_closed
                                && self.bridge.as_ref().is_some_and(|bridge| {
                                    bridge.queue(Command::Read(request)).is_ok()
                                });
                            if fallback {
                                if let Some(pending) = &mut self.pending_evidence {
                                    pending.since = Instant::now();
                                }
                            } else {
                                self.clear_requests();
                                self.failed_evidence = Some((id, reason));
                            }
                        }
                    }
                }
                Event::PortflowProfile { name } if self.paired => {
                    self.portfolio.profile = Some(name);
                    self.record_connection_step("Portflow confirmed the session");
                }
                Event::BrowserSignInRequired => {
                    if let Some(session) = &mut self.managed
                        && matches!(
                            session.mode,
                            BrowserMode::Connecting(_) | BrowserMode::Background
                        )
                    {
                        session.mode = BrowserMode::EndingBackground(Instant::now());
                        self.record_connection_step(
                            "Windowless browser encountered a verification redirect",
                        );
                        self.portfolio = Portfolio::default();
                        self.clear_requests();
                        if self.media_busy() {
                            self.clear_media();
                            self.media_result = Some(MediaResult::Failed(MediaError::Session));
                        }
                    }
                }
                Event::PortflowCollections {
                    portfolio_id,
                    entries,
                    partial,
                } if self.paired => {
                    if self.portfolio.id.as_ref() != Some(&portfolio_id) {
                        self.clear_requests();
                    }
                    self.portfolio.set_portfolio(portfolio_id);
                    if partial {
                        for entry in entries {
                            if !self
                                .portfolio
                                .collections
                                .iter()
                                .any(|prior| prior.id == entry.id)
                            {
                                self.portfolio.collections.push(entry);
                            }
                        }
                    } else {
                        self.portfolio.collections = entries;
                        self.portfolio.loaded_collections = true;
                    }
                }
                Event::PortflowCollection {
                    portfolio_id,
                    collection_id,
                    collection,
                } if self.paired => {
                    self.portfolio.set_portfolio(portfolio_id);
                    self.portfolio.details.insert(collection_id, collection);
                }
                Event::PortflowEvidence {
                    portfolio_id,
                    collection_id,
                    request_id,
                    entries,
                    partial,
                } => {
                    if self.accepts_evidence(&portfolio_id, &collection_id, &request_id) {
                        self.clear_requests();
                        self.portfolio
                            .evidence
                            .insert(collection_id, EvidenceList { entries, partial });
                    }
                }
                Event::PortflowEvidenceError {
                    portfolio_id,
                    collection_id,
                    request_id,
                    reason,
                } => {
                    if self.accepts_evidence(&portfolio_id, &collection_id, &request_id) {
                        self.clear_requests();
                        self.failed_evidence = Some((collection_id, reason));
                    }
                }
                Event::PortflowUploaded { request_id }
                    if self
                        .media
                        .as_ref()
                        .is_some_and(|media| media.id == request_id && media.upload) =>
                {
                    let collection = self.media.take().unwrap().collection;
                    self.clear_media();
                    self.media_result = Some(MediaResult::Uploaded(collection));
                }
                Event::PortflowPreview {
                    request_id,
                    capture,
                } if self
                    .media
                    .as_ref()
                    .is_some_and(|media| media.id == request_id && !media.upload) =>
                {
                    self.clear_media();
                    self.media_result = Some(MediaResult::Preview(capture));
                }
                Event::PortflowMediaError { request_id, reason }
                    if self
                        .media
                        .as_ref()
                        .is_some_and(|media| media.id == request_id) =>
                {
                    self.clear_media();
                    self.media_result = Some(MediaResult::Failed(reason));
                }
                Event::PortflowUnavailable => {
                    self.native_session = None;
                    self.native_probe = None;
                    self.portfolio = Portfolio::default();
                    self.clear_requests();
                    if self.media_busy() {
                        self.clear_media();
                        self.media_result = Some(MediaResult::Failed(MediaError::Session));
                    }
                }
                _ => {}
            }
        }
        if let Some(session) = &mut self.managed
            && matches!(session.mode, BrowserMode::Connecting(_))
            && self.portfolio.profile.is_some()
        {
            session.mode = BrowserMode::Background;
        }
        if let Err(error) = self.poll_browser(ctx) {
            self.record_connection_step("Browser handoff failed");
            self.stop();
            self.browser_error = Some(format!("{error:#}"));
        }
    }
}

struct Bridge {
    address: String,
    launch: Option<String>,
    incoming: Receiver<Event>,
    commands: Arc<Mutex<VecDeque<Command>>>,
    upload: Arc<Mutex<UploadSlot>>,
    notify: Arc<Notify>,
    sender: SyncSender<Event>,
    repaint: eframe::egui::Context,
    cancelled: Arc<AtomicBool>,
    _shutdown: oneshot::Sender<()>,
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

#[derive(Clone)]
struct BridgeState {
    key: String,
    proof: Option<String>,
    sender: SyncSender<Event>,
    commands: Arc<Mutex<VecDeque<Command>>>,
    upload: Arc<Mutex<UploadSlot>>,
    notify: Arc<Notify>,
    repaint: eframe::egui::Context,
}

impl Bridge {
    fn run_native(&self, job: impl FnOnce(&AtomicBool) -> Event + Send + 'static) -> Result<()> {
        let sender = self.sender.clone();
        let repaint = self.repaint.clone();
        let cancelled = self.cancelled.clone();
        thread::Builder::new()
            .name("portflow-http".into())
            .spawn(move || {
                if cancelled.load(Ordering::Relaxed) {
                    return;
                }
                let result = job(&cancelled);
                if cancelled.load(Ordering::Relaxed) {
                    return;
                }
                let _ = sender.send(result);
                repaint.request_repaint();
            })?;
        Ok(())
    }

    fn queue(&self, command: Command) -> Result<()> {
        let mut queue = self
            .commands
            .lock()
            .map_err(|_| anyhow::anyhow!("Could not queue Portflow operation"))?;
        if command.is_read() {
            queue.retain(|item| !item.is_read());
        }
        anyhow::ensure!(
            queue.len() < 8,
            "The connected browser has too many pending operations"
        );
        queue.push_back(command);
        self.notify.notify_one();
        Ok(())
    }

    fn clear_upload(&self) {
        if let Ok(mut upload) = self.upload.lock() {
            *upload = None;
        }
    }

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
        let commands = Arc::new(Mutex::new(VecDeque::new()));
        let upload = Arc::new(Mutex::new(None));
        let notify = Arc::new(Notify::new());
        let state = BridgeState {
            key,
            proof,
            sender: sender.clone(),
            commands: commands.clone(),
            upload: upload.clone(),
            notify: notify.clone(),
            repaint: repaint.clone(),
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
                        .route("/sync/{key}/events", get(events))
                        .route("/sync/{key}/upload/{ticket}", get(upload_bytes))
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
            upload,
            notify,
            sender,
            repaint,
            cancelled: Arc::new(AtomicBool::new(false)),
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
    let _ = state.sender.try_send(Event::LaunchPageOpened);
    state.repaint.request_repaint();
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
    let unsupported = matches!(&event, Event::Hello { protocol, managed_browser }
        if !supports_companion(*protocol, *managed_browser, state.proof.is_some()));
    if state.sender.try_send(event).is_err() {
        return StatusCode::SERVICE_UNAVAILABLE;
    }
    state.repaint.request_repaint();
    if unsupported {
        StatusCode::UPGRADE_REQUIRED
    } else {
        StatusCode::NO_CONTENT
    }
}

fn supports_companion(protocol: u32, managed_browser: bool, expect_managed: bool) -> bool {
    protocol == PROTOCOL && managed_browser == expect_managed
}

async fn upload_bytes(
    State(state): State<BridgeState>,
    RoutePath((key, ticket)): RoutePath<(String, String)>,
) -> Response {
    if key != state.key {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let bytes = state.upload.lock().ok().and_then(|slot| {
        slot.as_ref()
            .and_then(|(id, bytes)| (id == &ticket).then(|| bytes.clone()))
    });
    let Some(bytes) = bytes else {
        return StatusCode::NOT_FOUND.into_response();
    };
    (
        [
            (header::CONTENT_TYPE, "application/octet-stream"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        bytes.to_vec(),
    )
        .into_response()
}

async fn events(
    State(state): State<BridgeState>,
    RoutePath(key): RoutePath<String>,
    socket: WebSocketUpgrade,
) -> Response {
    if key != state.key {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    socket
        .max_message_size(1024)
        .on_upgrade(move |mut socket| async move {
            loop {
                let command = state
                    .commands
                    .lock()
                    .ok()
                    .and_then(|mut slot| slot.pop_front());
                if let Some(command) = command {
                    let Ok(payload) = serde_json::to_string(&command) else {
                        break;
                    };
                    if socket.send(Message::Text(payload.into())).await.is_err() {
                        break;
                    }
                }
                if !wait_for_command(&mut socket, &state.notify).await {
                    break;
                }
            }
        })
}

async fn wait_for_command(socket: &mut WebSocket, notify: &Notify) -> bool {
    tokio::select! {
        _ = notify.notified() => true,
        message = socket.recv() => !matches!(message, None | Some(Err(_)) | Some(Ok(Message::Close(_)))),
    }
}

pub fn export_companion(parent: &Path) -> Result<std::path::PathBuf> {
    let directory = parent.join("HavenGolf Browser Companion");
    // Reserve a new directory so loading the companion can never overwrite user files.
    std::fs::create_dir(&directory)
        .context("Choose a folder without an existing HavenGolf Browser Companion directory")?;
    write_companion(&directory, None, false)?;
    Ok(directory)
}

fn write_companion(directory: &Path, managed_key: Option<&str>, background: bool) -> Result<()> {
    for (name, contents) in [
        ("bootstrap.js", include_str!("../browser/bootstrap.js")),
        ("popup.html", include_str!("../browser/popup.html")),
        ("popup.js", include_str!("../browser/popup.js")),
        ("worker.js", include_str!("../browser/worker.js")),
        ("observer.js", include_str!("../browser/observer.js")),
        ("relay.js", include_str!("../browser/relay.js")),
        (
            "evidence-actions.js",
            include_str!("../browser/evidence-actions.js"),
        ),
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
        manifest["permissions"]
            .as_array_mut()
            .context("Browser manifest has no permissions")?
            .push(serde_json::json!("debugger"));
        if background {
            manifest["permissions"]
                .as_array_mut()
                .context("Browser manifest has no permissions")?
                .extend([
                    serde_json::json!("declarativeNetRequest"),
                    serde_json::json!("webNavigation"),
                ]);
            manifest["declarative_net_request"] = serde_json::json!({
                "rule_resources": [{"id": "windowless", "enabled": true, "path": "windowless-rules.json"}],
            });
            crate::model::write_atomic(
                &directory.join("windowless-rules.json"),
                include_bytes!("../browser/windowless-rules.json"),
            )?;
        }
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
            format!("globalThis.havengolfManagedKey = {key:?};\nglobalThis.havengolfWindowless = {background};\n").as_bytes(),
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
            connection.poll(&eframe::egui::Context::default());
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
    fn portflow_can_connect_without_canvas_data_and_rejects_stale_evidence() -> Result<()> {
        let mut connection = Connection::default();
        connection.start(&eframe::egui::Context::default())?;
        let address = connection.address().unwrap().to_owned();
        let wrong = format!("{}/wrong", address.rsplit_once('/').unwrap().0);

        assert!(send(&wrong, r#"{"kind":"hello","protocol":5}"#)?.starts_with("HTTP/1.1 401"));
        assert!(send(&address, r#"{"kind":"hello"}"#)?.starts_with("HTTP/1.1 426"));
        poll_until(&mut connection, |connection| {
            connection.needs_companion_update
        });
        assert!(send(&address, r#"{"kind":"hello","protocol":5}"#)?.starts_with("HTTP/1.1 204"));
        poll_until(&mut connection, |connection| connection.paired);
        assert!(!connection.connected());

        assert!(
            send(
                &address,
                r#"{"kind":"portflow_profile","name":"Fixture Student"}"#
            )?
            .starts_with("HTTP/1.1 204")
        );
        assert!(send(&address, r#"{"kind":"portflow_collections","portfolio_id":"p1","entries":[{"id":"c1","title":"Test collectie"},{"id":"c2","title":"Open-ICT"}]}"#)?.starts_with("HTTP/1.1 204"));
        poll_until(&mut connection, |connection| {
            connection.connected() && connection.portfolio.loaded_collections
        });
        assert!(connection.load_evidence("unlisted".into()).is_err());
        connection.load_evidence("c1".into())?;
        let first = connection
            .pending_evidence
            .as_ref()
            .unwrap()
            .request
            .clone();
        connection.load_evidence("c2".into())?;
        let second = connection
            .pending_evidence
            .as_ref()
            .unwrap()
            .request
            .clone();
        assert_ne!(first, second);
        let receipt = |id: &str, ticket: &str| {
            serde_json::json!({
            "kind": "portflow_evidence", "portfolio_id": "p1", "collection_id": id, "request_id": ticket,
            "entries": [{"id":"e1","title":"Evidence","format":"file"}], "partial": false,
        }).to_string()
        };
        assert!(send(&address, &receipt("c1", &first))?.starts_with("HTTP/1.1 204"));
        assert!(send(&address, &receipt("c2", &second))?.starts_with("HTTP/1.1 204"));
        poll_until(&mut connection, |connection| {
            connection.portfolio.evidence.contains_key("c2")
        });
        assert!(!connection.portfolio.evidence.contains_key("c1"));
        assert!(!connection.has_pending_read());

        assert!(send(&address, r#"{"kind":"portflow_unavailable"}"#)?.starts_with("HTTP/1.1 204"));
        poll_until(&mut connection, |connection| !connection.connected());
        assert!(connection.portfolio.evidence.is_empty());
        connection.start(&eframe::egui::Context::default())?;
        assert_ne!(connection.address(), Some(address.as_str()));
        Ok(())
    }
}
