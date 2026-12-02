use std::{path::Path, sync::Arc, time::Instant};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use super::{Connection, EvidenceRequest};

pub(super) const PROTOCOL: u32 = 5;

#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Command {
    Read(EvidenceRequest),
    Upload {
        request_id: String,
        collection_id: String,
        collection_title: String,
        filename: String,
        title: String,
    },
    Preview {
        request_id: String,
        collection_id: String,
        collection_title: String,
        evidence_id: String,
        title: String,
    },
    ShowBrowser,
    CloseSignInTab,
}

impl Command {
    pub fn is_read(&self) -> bool {
        matches!(self, Self::Read(_))
    }
}

pub struct Upload {
    pub title: String,
    pub filename: String,
    pub(super) bytes: Arc<[u8]>,
}

impl Upload {
    pub fn size(&self) -> usize {
        self.bytes.len()
    }

    pub fn from_path(path: &Path) -> Result<Self> {
        let filename = path
            .file_name()
            .and_then(|name| name.to_str())
            .context("The file needs a usable name")?;
        ensure!(
            filename.len() <= 240 && !filename.contains(['/', '\\', '\0']),
            "The file name is too long or contains an unsupported character"
        );
        let title = path
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or(filename)
            .chars()
            .take(200)
            .collect();
        let bytes = crate::model::read_limited(path, crate::model::MAX_ATTACHMENT)?.into();
        Ok(Self {
            title,
            filename: filename.to_owned(),
            bytes,
        })
    }
}

pub(super) type UploadSlot = Option<(String, Arc<[u8]>)>;

pub(super) struct MediaOperation {
    pub id: String,
    pub collection: String,
    pub upload: bool,
    pub since: Instant,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaError {
    Collection,
    Form,
    File,
    Unconfirmed,
    Preview,
    Session,
    Goals,
    GoalSave,
    VersionSaved,
}

impl MediaError {
    pub fn message(&self) -> &'static str {
        match self {
            Self::Collection => "Couldn’t open the selected collection in Portflow.",
            Self::Form => "Couldn’t find Portflow’s file upload form.",
            Self::File => "Portflow didn’t accept the selected file.",
            Self::Unconfirmed => {
                "Portflow hasn’t confirmed the upload. Check the collection before retrying."
            }
            Self::Preview => "Portflow couldn’t render a preview for this evidence.",
            Self::Session => {
                "The Portflow session couldn’t complete the request. Sign in again and retry."
            }
            Self::Goals => "Couldn’t load the Portflow goals.",
            Self::GoalSave => "Portflow didn’t confirm the goal changes. Reopen Edit to check.",
            Self::VersionSaved => {
                "The new version was saved. Portflow didn’t confirm the goal changes."
            }
        }
    }
}

#[derive(Debug, Default, Deserialize)]
pub struct Capture {
    #[serde(skip)]
    pub version: Option<String>,
    pub text: String,
    pub image: Option<String>,
    #[serde(skip)]
    pub document: Option<PreviewDocument>,
    #[serde(skip)]
    pub raster: Option<image::RgbaImage>,
    #[serde(skip)]
    pub html: bool,
    #[serde(skip)]
    pub attachments: Vec<String>,
}

#[derive(Debug)]
pub enum PreviewDocument {
    Pdf { bytes: Arc<[u8]>, pages: usize },
    Sheets(Vec<PreviewSheet>),
    Slide(OfficeSlide),
}

#[derive(Debug)]
pub struct PreviewSheet {
    pub name: String,
    pub start_row: u32,
    pub start_column: u32,
    pub rows: Vec<Vec<String>>,
    pub truncated: bool,
}
#[derive(Debug)]
pub struct OfficeSlide {
    pub width: f32,
    pub height: f32,
    pub background: [u8; 3],
    pub text_boxes: Vec<SlideText>,
    pub pictures: Vec<SlidePicture>,
}

#[derive(Debug)]
pub struct SlidePicture {
    pub rect: [f32; 4],
    pub image: String,
}
#[derive(Debug)]
pub struct SlideText {
    pub rect: [f32; 4],
    pub size: f32,
    pub color: [u8; 3],
    pub text: String,
}

impl PreviewDocument {
    pub fn render_page(bytes: &[u8], page: usize) -> Option<image::RgbaImage> {
        std::panic::catch_unwind(|| super::native::render_pdf(bytes, page))
            .ok()
            .flatten()
    }
}
pub enum MediaResult {
    Uploaded(String),
    Edited(String, String),
    Preview(Capture),
    Failed(MediaError),
}

pub struct VersionOptions {
    pub latest: String,
    pub choices: Vec<(String, String)>,
}

pub struct GoalPicker {
    pub choices: Vec<(u64, String)>,
    pub selected: Vec<u64>,
}

impl Connection {
    pub fn can_edit_evidence(&self) -> bool {
        self.connected() && self.native_session.is_some()
    }

    pub fn load_goal_picker(&mut self, evidence: Option<String>) -> Result<uuid::Uuid> {
        let session = self
            .native_session
            .clone()
            .context("Connect directly to Portflow first")?;
        let portfolio = self
            .portfolio
            .id
            .clone()
            .context("Open your Portflow portfolio first")?;
        let bridge = self.bridge.as_ref().context("Connect to Portflow first")?;
        let ticket = uuid::Uuid::new_v4();
        self.goal_ticket = Some(ticket);
        self.goal_picker = None;
        bridge.run_native(move |_| super::Event::GoalPicker {
            ticket,
            result: session.evidence_goals(&portfolio, evidence.as_deref()),
        })?;
        Ok(ticket)
    }

    pub fn edit_evidence(
        &mut self,
        collection: String,
        evidence: String,
        files: Vec<Upload>,
        goals: Option<Vec<u64>>,
    ) -> Result<()> {
        self.ensure_media(&collection)?;
        ensure!(
            self.portfolio
                .evidence
                .get(&collection)
                .is_some_and(|list| list.entries.iter().any(|entry| entry.id == evidence)),
            "Select evidence from this collection"
        );
        let session = self
            .native_session
            .clone()
            .context("Connect directly to Portflow first")?;
        let portfolio = self
            .portfolio
            .id
            .clone()
            .context("Open your Portflow portfolio first")?;
        let bridge = self.bridge.as_ref().context("Connect to Portflow first")?;
        let id = uuid::Uuid::new_v4().simple().to_string();
        let request_id = id.clone();
        bridge.run_native(move |cancelled| {
            match session.update_evidence(&portfolio, &evidence, files, goals, cancelled) {
                Ok(()) => super::Event::EvidenceEdited {
                    request_id,
                    evidence,
                },
                Err(reason) => super::Event::PortflowMediaError { request_id, reason },
            }
        })?;
        self.media = Some(MediaOperation {
            id,
            collection,
            upload: true,
            since: Instant::now(),
        });
        Ok(())
    }
    pub fn media_busy(&self) -> bool {
        self.media.is_some()
    }

    pub fn thumbnail_scope(&self) -> Option<String> {
        let host = self.native_session.as_ref()?.host();
        let portfolio = self.portfolio.id.as_deref()?;
        Some(format!("{host}/{portfolio}"))
    }

    pub fn load_thumbnail(&self, evidence: String) -> Result<uuid::Uuid> {
        let session = self
            .native_session
            .clone()
            .context("Connect to Portflow first")?;
        let portfolio = self
            .portfolio
            .id
            .clone()
            .context("Open your Portflow portfolio first")?;
        let bridge = self.bridge.as_ref().context("Connect to Portflow first")?;
        let ticket = uuid::Uuid::new_v4();
        let cache = self.cache("evidence", &evidence);
        bridge.run_native(move |cancelled| super::Event::Thumbnail {
            ticket,
            result: session.thumbnail(&portfolio, &evidence, cancelled, cache.as_ref()),
        })?;
        Ok(ticket)
    }

    pub fn upload(
        &mut self,
        collection: String,
        title: String,
        mut files: Vec<Upload>,
        goals: Vec<u64>,
    ) -> Result<()> {
        ensure!(!files.is_empty(), "Choose at least one attachment");
        self.ensure_media(&collection)?;
        let bridge = self.bridge.as_ref().context("Connect to Portflow first")?;
        let collection_title = self.collection_title(&collection)?.to_owned();
        let request_id = uuid::Uuid::new_v4().simple().to_string();
        if let Some(session) = self.native_session.clone() {
            let portfolio = self
                .portfolio
                .id
                .clone()
                .context("Open your Portflow portfolio first")?;
            let target = collection.clone();
            let id = request_id.clone();
            bridge.run_native(move |cancelled| {
                match session.upload(&portfolio, &target, &title, files, &goals, cancelled) {
                    Ok(()) => super::Event::PortflowUploaded { request_id: id },
                    Err(reason) => super::Event::PortflowMediaError {
                        request_id: id,
                        reason,
                    },
                }
            })?;
            self.media = Some(MediaOperation {
                id: request_id,
                collection,
                upload: true,
                since: Instant::now(),
            });
            return Ok(());
        }
        ensure!(
            files.len() == 1 && goals.is_empty(),
            "Sign in directly to Portflow to upload multiple files or link goals"
        );
        let upload = files.pop().unwrap();
        {
            let mut slot = bridge
                .upload
                .lock()
                .map_err(|_| anyhow::anyhow!("Could not stage upload"))?;
            *slot = Some((request_id.clone(), upload.bytes));
        }
        let command = Command::Upload {
            request_id: request_id.clone(),
            collection_id: collection.clone(),
            collection_title,
            filename: upload.filename,
            title,
        };
        if let Err(error) = bridge.queue(command) {
            bridge.clear_upload();
            return Err(error);
        }
        self.media = Some(MediaOperation {
            id: request_id,
            collection,
            upload: true,
            since: Instant::now(),
        });
        Ok(())
    }

    pub fn load_linked_goals(&self, evidence: String) -> Result<uuid::Uuid> {
        let session = self
            .native_session
            .clone()
            .context("Connect directly to Portflow first")?;
        let portfolio = self
            .portfolio
            .id
            .clone()
            .context("Open your Portflow portfolio first")?;
        let bridge = self.bridge.as_ref().context("Connect to Portflow first")?;
        let ticket = uuid::Uuid::new_v4();
        bridge.run_native(move |_| super::Event::LinkedGoals {
            ticket,
            result: session.linked_goals(&portfolio, &evidence),
        })?;
        Ok(ticket)
    }

    pub fn load_versions(&mut self, evidence: String) -> Result<uuid::Uuid> {
        let session = self
            .native_session
            .clone()
            .context("Connect directly to Portflow first")?;
        let portfolio = self
            .portfolio
            .id
            .clone()
            .context("Open your Portflow portfolio first")?;
        let bridge = self.bridge.as_ref().context("Connect to Portflow first")?;
        let ticket = uuid::Uuid::new_v4();
        bridge.run_native(move |_| super::Event::Versions {
            ticket,
            result: session.versions(&portfolio, &evidence),
        })?;
        self.version_ticket = Some(ticket);
        self.versions = None;
        Ok(ticket)
    }

    pub fn preview(
        &mut self,
        collection: String,
        evidence: String,
        attachment: usize,
        version: Option<String>,
    ) -> Result<String> {
        self.ensure_media(&collection)?;
        let collection_title = self.collection_title(&collection)?.to_owned();
        let title = self
            .portfolio
            .evidence
            .get(&collection)
            .and_then(|list| list.entries.iter().find(|item| item.id == evidence))
            .context("Select evidence from this collection")?
            .title
            .clone();
        let bridge = self.bridge.as_ref().context("Connect to Portflow first")?;
        let request_id = uuid::Uuid::new_v4().simple().to_string();
        if let Some(session) = self.native_session.clone() {
            let portfolio = self
                .portfolio
                .id
                .clone()
                .context("Open your Portflow portfolio first")?;
            let id = request_id.clone();
            let cache = self.cache("evidence", &evidence);
            bridge.run_native(move |_| {
                match session.preview(
                    &portfolio,
                    &evidence,
                    attachment,
                    version.as_deref(),
                    cache.as_ref(),
                ) {
                    Ok(capture) => super::Event::PortflowPreview {
                        request_id: id,
                        capture,
                    },
                    Err(reason) => super::Event::PortflowMediaError {
                        request_id: id,
                        reason,
                    },
                }
            })?;
            self.media = Some(MediaOperation {
                id: request_id,
                collection,
                upload: false,
                since: Instant::now(),
            });
            return Ok(title);
        }
        bridge.queue(Command::Preview {
            request_id: request_id.clone(),
            collection_id: collection.clone(),
            collection_title,
            evidence_id: evidence,
            title: title.clone(),
        })?;
        self.media = Some(MediaOperation {
            id: request_id,
            collection,
            upload: false,
            since: Instant::now(),
        });
        Ok(title)
    }

    pub fn show_browser(&self) -> Result<()> {
        ensure!(
            self.can_show_browser(),
            "A visible Portflow tab is unavailable"
        );
        self.bridge
            .as_ref()
            .context("Connect to Portflow first")?
            .queue(Command::ShowBrowser)
    }

    fn ensure_media(&self, collection: &str) -> Result<()> {
        ensure!(
            self.media_available(),
            "Sign in to Portflow to preview or upload files"
        );
        ensure!(
            !self.media_busy(),
            "Wait for the current Portflow operation"
        );
        let _ = self.collection_title(collection)?;
        Ok(())
    }

    pub(super) fn clear_media(&mut self) {
        self.media = None;
        if let Some(bridge) = &self.bridge {
            bridge.clear_upload();
        }
    }
}
