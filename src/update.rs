mod github;
pub mod install;

use std::{
    fs::{self, File},
    path::PathBuf,
    sync::mpsc::{self, Receiver},
    thread,
};

use anyhow::{Context, Result, ensure};
use eframe::egui;
use semver::Version;
use serde::{Deserialize, Serialize};

pub use github::Release;

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    #[default]
    Nightly,
    Stable,
}

impl Channel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Nightly => "Nightly",
            Self::Stable => "Stable",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Nightly => "Most recently published build, including prereleases.",
            Self::Stable => "Most recently published build marked as a full release.",
        }
    }
}

pub enum Status {
    Checking,
    Loaded(Option<Release>),
    Failed(String),
    Downloading(Release, f32),
    Ready(Release, install::Staged),
    Restarting,
}

enum Message {
    Checked(Result<Option<Release>>),
    Progress(f32),
    Staged(Result<install::Staged>),
}

pub struct Updater {
    pub channel: Channel,
    pub status: Status,
    pub last_error: Option<String>,
    events: Option<Receiver<Message>>,
    _restart_gate: Option<File>,
}

impl Updater {
    pub fn new(ctx: &egui::Context) -> Self {
        let channel = data_dir()
            .and_then(|dir| crate::model::read_limited(&dir.join("update-channel.json"), 1024).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let last_error = receipt_path().and_then(|path| {
            let bytes = crate::model::read_limited(&path, 8192).ok()?;
            let _ = fs::remove_file(path);
            String::from_utf8(bytes).ok()
        });
        let mut updater = Self {
            channel,
            status: Status::Checking,
            last_error,
            events: None,
            _restart_gate: None,
        };
        updater.check(ctx);
        updater
    }

    pub fn set_channel(&mut self, channel: Channel, ctx: &egui::Context) -> Result<()> {
        if channel == self.channel {
            return Ok(());
        }
        ensure!(!self.busy_installing(), "Wait for the current download");
        let dir = data_dir().context("No application data folder is available")?;
        crate::model::write_atomic(
            &dir.join("update-channel.json"),
            &serde_json::to_vec(&channel)?,
        )?;
        self.channel = channel;
        self.check(ctx);
        Ok(())
    }

    pub fn check(&mut self, ctx: &egui::Context) {
        if self.busy_installing() {
            return;
        }
        let channel = self.channel;
        let (send, receive) = mpsc::channel();
        let ctx = ctx.clone();
        self.status = Status::Checking;
        self.events = Some(receive);
        thread::spawn(move || {
            let _ = send.send(Message::Checked(github::check(channel)));
            ctx.request_repaint();
        });
    }

    pub fn download(&mut self, ctx: &egui::Context) -> Result<()> {
        let Status::Loaded(Some(release)) = &self.status else {
            return Ok(());
        };
        ensure!(
            release.version != installed() && release.downloadable(),
            "There is no downloadable update"
        );
        let release = release.clone();
        self.status = Status::Downloading(release.clone(), 0.0);
        self.last_error = None;
        let (send, receive) = mpsc::channel();
        self.events = Some(receive);
        let ctx = ctx.clone();
        thread::spawn(move || {
            let result = install::stage(&release, |value| {
                let _ = send.send(Message::Progress(value));
                ctx.request_repaint();
            });
            let _ = send.send(Message::Staged(result));
            ctx.request_repaint();
        });
        Ok(())
    }

    pub fn poll(&mut self) {
        while let Some(event) = self
            .events
            .as_ref()
            .and_then(|events| events.try_recv().ok())
        {
            match event {
                Message::Checked(result) => {
                    self.status = match result {
                        Ok(release) => Status::Loaded(release),
                        Err(error) => Status::Failed(format!("{error:#}")),
                    };
                    self.events = None;
                }
                Message::Progress(value) => {
                    if let Status::Downloading(_, progress) = &mut self.status {
                        *progress = value;
                    }
                }
                Message::Staged(result) => {
                    let Status::Downloading(release, _) = &self.status else {
                        continue;
                    };
                    let release = release.clone();
                    self.status = match result {
                        Ok(stage) => Status::Ready(release, stage),
                        Err(error) => {
                            self.last_error = Some(format!("{error:#}"));
                            Status::Loaded(Some(release))
                        }
                    };
                    self.events = None;
                }
            }
        }
    }

    pub fn restart(&mut self, ctx: &egui::Context) -> Result<()> {
        if !matches!(self.status, Status::Ready(_, _)) {
            return Ok(());
        }
        let Status::Ready(release, stage) = std::mem::replace(&mut self.status, Status::Restarting)
        else {
            unreachable!("checked Ready above");
        };
        match stage.restart() {
            Ok(gate) => {
                self._restart_gate = Some(gate);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                Ok(())
            }
            Err(error) => {
                self.status = Status::Loaded(Some(release));
                Err(error)
            }
        }
    }

    pub fn busy_installing(&self) -> bool {
        matches!(self.status, Status::Downloading(..) | Status::Restarting)
    }

    pub fn available(&self) -> bool {
        match &self.status {
            Status::Loaded(Some(release)) => {
                release.version > installed() && release.downloadable()
            }
            Status::Ready(..) => true,
            _ => false,
        }
    }
}

pub fn installed() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).expect("Cargo provides a semver version")
}

pub fn data_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("io", "HavenGolf", "HavenGolf")
        .map(|dirs| dirs.data_local_dir().to_owned())
}

fn receipt_path() -> Option<PathBuf> {
    data_dir().map(|dir| dir.join("update-error.txt"))
}

pub(crate) fn save_receipt(error: String) {
    if let Some(path) = receipt_path() {
        let _ = crate::model::write_atomic(&path, error.as_bytes());
    }
}
