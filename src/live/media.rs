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
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct Capture {
    pub text: String,
    pub image: Option<String>,
}

pub enum MediaResult {
    Uploaded(String),
    Preview(Capture),
    Failed(MediaError),
}

impl Connection {
    pub fn media_busy(&self) -> bool {
        self.media.is_some()
    }

    pub fn upload(&mut self, collection: String, upload: Upload) -> Result<()> {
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
                match session.upload(&portfolio, &target, upload, cancelled) {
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
            title: upload.title,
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

    pub fn preview(&mut self, collection: String, evidence: String) -> Result<String> {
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
            bridge.run_native(move |_| match session.preview(&portfolio, &evidence) {
                Ok(capture) => super::Event::PortflowPreview {
                    request_id: id,
                    capture,
                },
                Err(reason) => super::Event::PortflowMediaError {
                    request_id: id,
                    reason,
                },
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
