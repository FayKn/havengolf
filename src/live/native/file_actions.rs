use std::{
    io::{Cursor, Read},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::{
    blocking::{Client, Response},
    header::{HeaderName, HeaderValue},
};
use serde_json::{Value, json};
use url::Url;

use super::{Session, identifier};
use crate::live::{Capture, EvidenceError, MediaError, Upload};

fn storage_url(value: &str) -> Option<Url> {
    let url = Url::parse(value).ok()?;
    let host = url.host_str()?;
    (url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && host.starts_with("portflow-")
        && (host.contains(".s3.") || host.contains(".s3-"))
        && host.ends_with(".amazonaws.com"))
    .then_some(url)
}

fn storage_client() -> Result<Client, MediaError> {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|_| MediaError::File)
}

fn read_body(response: Response, max: usize) -> Option<Vec<u8>> {
    if !response.status().is_success() {
        return None;
    }
    let mut buffer = Vec::new();
    response
        .take(max as u64 + 1)
        .read_to_end(&mut buffer)
        .ok()?;
    (buffer.len() <= max).then_some(buffer)
}

fn mime_type(filename: &str) -> &'static str {
    match filename
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "txt" => "text/plain",
        "md" => "text/markdown",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "mp4" => "video/mp4",
        "mp3" => "audio/mpeg",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

fn lookup_id(value: &Value) -> Option<String> {
    value
        .as_u64()
        .map(|id| id.to_string())
        .or_else(|| value.as_str().map(str::to_owned))
        .filter(|value| identifier(value))
}

impl Session {
    pub(super) fn post_json(
        &self,
        client: &Client,
        path: &str,
        body: Value,
        uncertain: bool,
    ) -> Result<Value, MediaError> {
        let url = self.origin.join(path).map_err(|_| MediaError::File)?;
        let response = client
            .post(url)
            .headers(self.headers.clone())
            .header("Accept", "application/json")
            .header("Content-Type", "application/json")
            .header("X-Requested-With", "XMLHttpRequest")
            .body(body.to_string())
            .send()
            .map_err(|_| {
                if uncertain {
                    MediaError::Unconfirmed
                } else {
                    MediaError::File
                }
            })?;
        let status = response.status();
        if matches!(status.as_u16(), 401 | 403) {
            return Err(MediaError::Session);
        }
        if status.as_u16() == 204 {
            return Ok(Value::Null);
        }
        let failure = if uncertain && (status.is_success() || status.is_server_error()) {
            MediaError::Unconfirmed
        } else {
            MediaError::File
        };
        read_body(response, 1024 * 1024)
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .ok_or(failure)
    }

    fn transfer_file(
        &self,
        client: &Client,
        upload: &Upload,
        cancelled: &AtomicBool,
    ) -> Result<Value, MediaError> {
        if cancelled.load(Ordering::Relaxed) {
            return Err(MediaError::Session);
        }
        let mime = mime_type(&upload.filename);
        let checksum = STANDARD.encode(md5::compute(&upload.bytes).0);
        let blob = self.post_json(
            client,
            "/api/v1/direct-uploads",
            json!({
                "blob": {
                    "filename": upload.filename,
                    "content_type": mime,
                    "byte_size": upload.bytes.len(),
                    "checksum": checksum,
                }
            }),
            false,
        )?;
        let target = storage_url(
            blob.pointer("/direct_upload/url")
                .and_then(Value::as_str)
                .ok_or(MediaError::File)?,
        )
        .ok_or(MediaError::File)?;
        let signed_id = blob
            .get("signed_id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.len() <= 8192)
            .ok_or(MediaError::File)?;
        let headers = blob
            .pointer("/direct_upload/headers")
            .and_then(Value::as_object)
            .ok_or(MediaError::File)?;
        if cancelled.load(Ordering::Relaxed) {
            return Err(MediaError::Session);
        }
        let mut transfer = storage_client()?.put(target);
        for (name, value) in headers {
            let name = HeaderName::from_bytes(name.as_bytes()).map_err(|_| MediaError::File)?;
            if !matches!(
                name.as_str(),
                "content-type" | "content-md5" | "content-disposition"
            ) && !name.as_str().starts_with("x-amz-")
            {
                return Err(MediaError::File);
            }
            let value = HeaderValue::from_str(value.as_str().ok_or(MediaError::File)?)
                .map_err(|_| MediaError::File)?;
            transfer = transfer.header(name, value);
        }
        if !transfer
            .body(upload.bytes.to_vec())
            .send()
            .map_err(|_| MediaError::File)?
            .status()
            .is_success()
        {
            return Err(MediaError::File);
        }
        if cancelled.load(Ordering::Relaxed) {
            return Err(MediaError::Session);
        }
        Ok(json!({"signed_id": signed_id, "file_name": upload.filename, "type": mime}))
    }

    fn transfer_attachments(
        &self,
        client: &Client,
        uploads: &[Upload],
        cancelled: &AtomicBool,
    ) -> Result<Vec<Value>, MediaError> {
        if uploads.is_empty()
            || uploads.len() > 50
            || uploads.iter().map(|file| file.bytes.len()).sum::<usize>() > 50 * 1024 * 1024
        {
            return Err(MediaError::File);
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(125);
        let mut files = Vec::with_capacity(uploads.len());
        for upload in uploads {
            if std::time::Instant::now() >= deadline {
                return Err(MediaError::File);
            }
            files.push(self.transfer_file(client, upload, cancelled)?);
        }
        if std::time::Instant::now() >= deadline {
            return Err(MediaError::File);
        }
        Ok(files)
    }

    pub(in crate::live) fn upload(
        &self,
        portfolio: &str,
        collection: &str,
        title: &str,
        uploads: Vec<Upload>,
        goals: &[u64],
        cancelled: &AtomicBool,
    ) -> Result<(), MediaError> {
        if !identifier(portfolio) {
            return Err(MediaError::Collection);
        }
        let collection = collection
            .parse::<u64>()
            .map_err(|_| MediaError::Collection)?;
        let client = Self::client().map_err(|_| MediaError::File)?;
        let files = self.transfer_attachments(&client, &uploads, cancelled)?;
        let path = format!("/api/v1/portfolios/{portfolio}/evidence");
        let evidence = self.post_json(
            &client,
            &path,
            json!({
                "name": title,
                "version_type": "file",
                "collection_ids": [collection],
                "goal_ids": goals,
                "activity_ids": [],
                "files": files
            }),
            true,
        )?;
        if evidence
            .get("id")
            .or(evidence.pointer("/data/id"))
            .and_then(lookup_id)
            .is_none()
        {
            return Err(MediaError::Unconfirmed);
        }
        Ok(())
    }

    pub(in crate::live) fn update_evidence(
        &self,
        portfolio: &str,
        evidence: &str,
        uploads: Vec<Upload>,
        goals: Option<Vec<u64>>,
        cancelled: &AtomicBool,
    ) -> Result<(), MediaError> {
        if !identifier(portfolio) || !identifier(evidence) {
            return Err(MediaError::Collection);
        }
        let client = Self::client().map_err(|_| MediaError::File)?;
        let base = format!("/api/v1/portfolios/{portfolio}/evidence/{evidence}");
        let mut version_saved = false;
        if !uploads.is_empty() {
            let files = self.transfer_attachments(&client, &uploads, cancelled)?;
            self.post_json(
                &client,
                &format!("{base}/versions"),
                json!({
                    "version_type": "file", "files": files, "existing_files": []
                }),
                true,
            )?;
            version_saved = true;
        }
        if let Some(goals) = goals {
            let result = (|| {
                let sub_goals = self.goal_list(&client, &format!("{base}/sub-goals"))?;
                if cancelled.load(Ordering::Relaxed) {
                    return Err(MediaError::Session);
                }
                self.post_json(&client, &format!("{base}/link-to-goals-and-sub-goals"), json!({
                    "goal_ids": goals, "sub_goal_ids": sub_goals.into_iter().map(|(id, _)| id).collect::<Vec<_>>()
                }), true).map_err(|error| match error {
                    MediaError::Session => MediaError::Session,
                    _ => MediaError::GoalSave,
                })?;
                Ok(())
            })();
            if result.is_err() && version_saved {
                return Err(MediaError::VersionSaved);
            }
            result?;
        }
        Ok(())
    }

    pub(in crate::live) fn evidence_goals(
        &self,
        portfolio: &str,
        evidence: Option<&str>,
    ) -> Result<super::super::GoalPicker, MediaError> {
        if !identifier(portfolio) || evidence.is_some_and(|id| !identifier(id)) {
            return Err(MediaError::Collection);
        }
        let client = Self::client().map_err(|_| MediaError::File)?;
        let base = format!("/api/v1/portfolios/{portfolio}");
        let choices = self.goal_list(&client, &format!("{base}/goal-options"))?;
        let selected = match evidence {
            Some(id) => self
                .goal_list(&client, &format!("{base}/evidence/{id}/goals"))?
                .into_iter()
                .map(|(id, _)| id)
                .collect(),
            None => Vec::new(),
        };
        Ok(super::super::GoalPicker { choices, selected })
    }

    pub(in crate::live) fn linked_goals(
        &self,
        portfolio: &str,
        evidence: &str,
    ) -> Result<Vec<String>, MediaError> {
        if !identifier(portfolio) || !identifier(evidence) {
            return Err(MediaError::Collection);
        }
        let client = Self::client().map_err(|_| MediaError::Goals)?;
        let base = format!("/api/v1/portfolios/{portfolio}/evidence/{evidence}");
        let mut goals = self.goal_list(&client, &format!("{base}/goals"))?;
        if let Ok(sub_goals) = self.goal_list(&client, &format!("{base}/sub-goals")) {
            goals.extend(sub_goals);
        }
        Ok(goals
            .into_iter()
            .map(|(_, name)| name)
            .filter(|name| !name.is_empty())
            .collect())
    }

    fn goal_list(&self, client: &Client, path: &str) -> Result<Vec<(u64, String)>, MediaError> {
        let mut url = self.origin.join(path).map_err(|_| MediaError::Goals)?;
        let mut result = Vec::new();
        for page in 1..=24 {
            let (body, link) = self
                .get(client, url.clone())
                .map_err(|_| MediaError::Goals)?;
            let rows = body
                .as_array()
                .or_else(|| {
                    ["data", "goals", "sub_goals", "items", "value"]
                        .iter()
                        .find_map(|key| body.get(key)?.as_array())
                })
                .ok_or(MediaError::Goals)?;
            for row in rows {
                let row = row.get("goal").or(row.get("sub_goal")).unwrap_or(row);
                let id = row
                    .get("id")
                    .and_then(lookup_id)
                    .and_then(|id| id.parse().ok())
                    .ok_or(MediaError::Goals)?;
                let name = row
                    .get("name")
                    .or(row.get("title"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !result.iter().any(|(key, _)| *key == id) {
                    result.push((id, name.chars().take(200).collect()));
                }
            }
            match super::next_page(&url, &body, link.as_deref(), page) {
                Some(next) if next != url => url = next,
                Some(_) => return Err(MediaError::Goals),
                None => return Ok(result),
            }
        }
        Err(MediaError::Goals)
    }

    pub(in crate::live) fn preview(
        &self,
        portfolio: &str,
        evidence: &str,
        attachment: usize,
        requested: Option<&str>,
        cache: Option<&crate::live::cache::Cache>,
    ) -> Result<Capture, MediaError> {
        let client = Self::client().map_err(|_| MediaError::Preview)?;
        let cached_id = cache.and_then(|cache| cache.read_json::<String>("current.json"));
        let selected = requested
            .or(cached_id.as_deref())
            .filter(|id| identifier(id));
        let cached = selected.and_then(|id| cache?.read_json::<Value>(&format!("{id}.json")));
        let version = match (cached, selected, requested) {
            (Some(version), _, _) => version,
            (None, Some(id), Some(_)) => self.get_version(
                &client,
                &format!("/api/v1/portfolios/{portfolio}/evidence-versions/{id}"),
            )?,
            _ => self.latest_version(&client, portfolio, evidence)?,
        };
        let version_id = version.get("id").and_then(lookup_id);
        let files = version
            .get("files")
            .and_then(Value::as_array)
            .ok_or(MediaError::Preview)?;
        let attachments: Vec<String> = files
            .iter()
            .enumerate()
            .map(|(index, file)| {
                file.get("display_name")
                    .or(file.get("displayName"))
                    .and_then(Value::as_str)
                    .filter(|name| !name.trim().is_empty())
                    .or_else(|| {
                        file.pointer("/file/file_name")
                            .or(file.pointer("/file/fileName"))
                            .and_then(Value::as_str)
                    })
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        if file.get("free_text").or(file.get("freeText")).is_some() {
                            "Document".into()
                        } else {
                            format!("Attachment {}", index + 1)
                        }
                    })
            })
            .collect();
        let source_key = version_id
            .as_ref()
            .map(|id| format!("{id}-{attachment}.bin"));
        let mut capture = match files.get(attachment) {
            Some(file) => self.preview_attachment(
                &client,
                portfolio,
                file,
                false,
                cache.zip(source_key.as_deref()),
            )?,
            None => Capture::default(),
        };
        if let (Some(cache), Some(id)) = (cache, &version_id) {
            cache.write_json(&format!("{id}.json"), &version);
            cache.write_json("current.json", id);
        }
        capture.version = version_id;
        capture.attachments = attachments;
        Ok(capture)
    }

    pub(in crate::live) fn versions(
        &self,
        portfolio: &str,
        evidence: &str,
    ) -> Result<crate::live::VersionOptions, MediaError> {
        if !identifier(portfolio) || !identifier(evidence) {
            return Err(MediaError::Preview);
        }
        let client = Self::client().map_err(|_| MediaError::Preview)?;
        let latest = self.latest_version(&client, portfolio, evidence)?;
        let latest = latest
            .get("id")
            .and_then(lookup_id)
            .ok_or(MediaError::Preview)?;
        let path = format!("/api/v1/portfolios/{portfolio}/evidence/{evidence}/versions");
        let mut url = self.origin.join(&path).map_err(|_| MediaError::Preview)?;
        url.set_query(Some("page=1"));
        let mut choices = Vec::new();
        for page in 1..=24 {
            let Ok((body, link)) = self.get(&client, url.clone()) else {
                break;
            };
            let data = body.get("data").unwrap_or(&body);
            let Some(rows) = data.as_array().or_else(|| {
                ["items", "versions", "value"]
                    .iter()
                    .find_map(|key| data.get(key)?.as_array())
            }) else {
                break;
            };
            choices.extend(rows.iter().filter_map(|row| {
                let row = row
                    .get("evidence_version")
                    .or(row.get("evidenceVersion"))
                    .unwrap_or(row);
                let id = row.get("id").and_then(lookup_id)?;
                let number = ["version_number", "versionNumber", "number", "version"]
                    .into_iter()
                    .find_map(|key| row.get(key).and_then(lookup_id));
                let label = format!("Version {}", number.as_deref().unwrap_or(&id));
                Some((id, label))
            }));
            let Some(next) =
                super::next_page(&url, &body, link.as_deref(), page).filter(|next| *next != url)
            else {
                break;
            };
            url = next;
        }
        if !choices.iter().any(|(id, _)| id == &latest) {
            choices.insert(0, (latest.clone(), "Latest version".into()));
        }
        Ok(crate::live::VersionOptions { latest, choices })
    }

    pub(super) fn latest_version(
        &self,
        client: &Client,
        portfolio: &str,
        evidence: &str,
    ) -> Result<Value, MediaError> {
        if !identifier(portfolio) || !identifier(evidence) {
            return Err(MediaError::Preview);
        }
        let path = format!("/api/v1/portfolios/{portfolio}/evidence/{evidence}/versions/latest");
        self.get_version(client, &path)
    }

    fn get_version(&self, client: &Client, path: &str) -> Result<Value, MediaError> {
        let (version, _) = self
            .get(
                client,
                self.origin.join(path).map_err(|_| MediaError::Preview)?,
            )
            .map_err(|error| match error {
                EvidenceError::Session => MediaError::Session,
                _ => MediaError::Preview,
            })?;
        Ok(version.get("data").cloned().unwrap_or(version))
    }

    pub(in crate::live) fn thumbnail(
        &self,
        portfolio: &str,
        evidence: &str,
        cancelled: &AtomicBool,
        cache: Option<&crate::live::cache::Cache>,
    ) -> Result<Option<image::RgbaImage>, MediaError> {
        let client = Self::client().map_err(|_| MediaError::Preview)?;
        let version = self.latest_version(&client, portfolio, evidence)?;
        let files = version
            .get("files")
            .and_then(Value::as_array)
            .ok_or(MediaError::Preview)?;
        let version_id = version.get("id").and_then(lookup_id);
        let mut failure = None;
        for (index, file) in files.iter().enumerate().filter(|(_, file)| {
            matches!(
                file_extension(file).as_str(),
                "jpg" | "jpeg" | "png" | "pdf" | "doc" | "docx" | "ppt" | "pptx" | "pptm" | "odp"
            )
        }) {
            if cancelled.load(Ordering::Relaxed) {
                return Err(MediaError::Session);
            }
            let key = version_id.as_ref().map(|id| format!("{id}-{index}.bin"));
            match self.preview_attachment(&client, portfolio, file, true, cache.zip(key.as_deref()))
            {
                Ok(capture) => {
                    if let Some(raster) = capture.raster {
                        return Ok(Some(
                            image::DynamicImage::ImageRgba8(raster)
                                .thumbnail(156, 108)
                                .into_rgba8(),
                        ));
                    }
                }
                Err(MediaError::Session) => return Err(MediaError::Session),
                Err(error) => failure = Some(error),
            }
        }
        failure.map_or(Ok(None), Err)
    }

    fn preview_attachment(
        &self,
        client: &Client,
        portfolio: &str,
        file: &Value,
        small: bool,
        cached: Option<(&crate::live::cache::Cache, &str)>,
    ) -> Result<Capture, MediaError> {
        let mut capture = Capture::default();
        if let Some(html) = file
            .pointer("/free_text/free_text")
            .or(file.pointer("/freeText/freeText"))
            .and_then(Value::as_str)
        {
            capture.text = html.chars().take(240_000).collect();
            capture.html = true;
            return Ok(capture);
        }
        let extension = file_extension(file);
        let limit = if extension == "png" {
            PNG_PREVIEW_LIMIT
        } else {
            ATTACHMENT_PREVIEW_LIMIT
        };
        if let Some((cache, key)) = cached
            && let Some(bytes) = cache.read(key, limit as u64)
            && let Some(capture) = decode_attachment(&bytes, &extension, small)
        {
            return Ok(capture);
        }
        'preview: {
            let Some(id) = file.get("id").and_then(lookup_id) else {
                break 'preview;
            };
            let path =
                format!("/api/v1/portfolios/{portfolio}/evidence-version-files/{id}/preview-url");
            let (preview, _) = self
                .get(
                    client,
                    self.origin.join(&path).map_err(|_| MediaError::Preview)?,
                )
                .or_else(|error| match error {
                    EvidenceError::Session => Err(MediaError::Session),
                    _ if small => Err(MediaError::Preview),
                    _ => Ok((Value::Null, None)),
                })?;
            let preview = preview.get("data").unwrap_or(&preview);
            let spreadsheet =
                matches!(extension.as_str(), "xls" | "xlsx" | "xlsm" | "xlsb" | "ods");
            let mut keys = [
                "preview_url",
                "previewUrl",
                "object_url",
                "objectUrl",
                "download_url",
                "downloadUrl",
            ];
            if spreadsheet || matches!(extension.as_str(), "png" | "jpg" | "jpeg") {
                keys.rotate_right(2);
            }
            let storage = if small {
                Self::client().map_err(|_| MediaError::Preview)?
            } else {
                storage_client()?
            };
            let mut failed_download = false;
            for url in keys
                .into_iter()
                .filter_map(|key| preview.get(key)?.as_str())
                .filter_map(storage_url)
            {
                let Some(bytes) = storage.get(url).send().ok().and_then(|response| {
                    let png = response
                        .headers()
                        .get(reqwest::header::CONTENT_TYPE)
                        .and_then(|value| value.to_str().ok())
                        .is_some_and(|value| value.split(';').next() == Some("image/png"));
                    read_body(response, if png { PNG_PREVIEW_LIMIT } else { limit })
                }) else {
                    failed_download = true;
                    continue;
                };
                if let Some(capture) = decode_attachment(&bytes, &extension, small) {
                    if !small && let Some((cache, key)) = cached {
                        cache.write(key, &bytes);
                    }
                    return Ok(capture);
                }
            }
            if small && failed_download {
                return Err(MediaError::Preview);
            }
        }
        Ok(capture)
    }
}

const ATTACHMENT_PREVIEW_LIMIT: usize = 24 * 1024 * 1024;
const PNG_PREVIEW_LIMIT: usize = 96 * 1024 * 1024;
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

fn decode_attachment(bytes: &[u8], extension: &str, small: bool) -> Option<Capture> {
    let mut capture = Capture::default();
    if bytes.starts_with(b"%PDF-") {
        if small {
            capture.raster = std::panic::catch_unwind(|| render_pdf_at(bytes, 0, 156.0))
                .ok()
                .flatten();
        } else {
            let pdf = hayro::hayro_syntax::Pdf::new(bytes.to_vec()).ok()?;
            let pages = pdf.pages().len();
            capture.raster = crate::live::PreviewDocument::render_page(bytes, 0);
            if !matches!(extension, "ppt" | "pptx" | "pptm" | "odp") && pages > 1 {
                capture.document = Some(crate::live::PreviewDocument::Pdf {
                    bytes: bytes.into(),
                    pages,
                });
            }
        }
        return capture.raster.is_some().then_some(capture);
    }
    let edge = if small {
        156
    } else if bytes.starts_with(PNG_SIGNATURE) {
        4096
    } else {
        2600
    };
    if let Some(raster) = decode_image(bytes, edge) {
        capture.raster = Some(raster);
        return Some(capture);
    }
    if small {
        return None;
    }
    use crate::live::PreviewDocument;
    if matches!(extension, "xls" | "xlsx" | "xlsm" | "xlsb" | "ods")
        && let Some(sheets) = spreadsheet_preview(bytes)
    {
        capture.document = Some(PreviewDocument::Sheets(sheets));
    } else if matches!(extension, "pptx" | "pptm")
        && let Some(slide) = powerpoint_preview(bytes)
    {
        capture.document = Some(PreviewDocument::Slide(slide));
    } else {
        capture.text = office_text(bytes, extension).or_else(|| {
            if matches!(extension, "txt" | "md" | "csv") {
                std::str::from_utf8(bytes)
                    .ok()
                    .map(|text| text.chars().take(120_000).collect())
            } else {
                None
            }
        })?;
    }
    Some(capture)
}

fn file_extension(file: &Value) -> String {
    [
        "/file/file_name",
        "/file/fileName",
        "/file_name",
        "/fileName",
    ]
    .iter()
    .find_map(|path| file.pointer(path)?.as_str())
    .and_then(|name| name.rsplit_once('.'))
    .map_or_else(String::new, |(_, extension)| {
        extension.trim().to_ascii_lowercase()
    })
}

fn render_image(bytes: &[u8]) -> Option<String> {
    let image = image::DynamicImage::ImageRgba8(decode_image(bytes, 1000)?)
        .thumbnail(1000, 900)
        .into_rgb8();
    encode_preview(&image)
}

fn decode_image(bytes: &[u8], edge: u32) -> Option<image::RgbaImage> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let image = match reader.decode() {
        Ok(image) => image,
        Err(_) if bytes.starts_with(PNG_SIGNATURE) => return decode_large_png(bytes, edge),
        Err(_) => return None,
    };
    Some(if image.width().max(image.height()) > edge {
        image
            .resize(edge, edge, image::imageops::FilterType::Lanczos3)
            .into_rgba8()
    } else {
        image.into_rgba8()
    })
}

// Keep only the preview raster and the decoder's current scanline in memory.
fn decode_large_png(bytes: &[u8], edge: u32) -> Option<image::RgbaImage> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    let mut reader = decoder.read_info().ok()?;
    let (width, height) = reader.info().size();
    if width.max(height) > 65_535 || u64::from(width) * u64::from(height) > 400_000_000 {
        return None;
    }
    let channels = match reader.output_color_type() {
        (color, png::BitDepth::Eight) => match color {
            png::ColorType::Grayscale => 1,
            png::ColorType::GrayscaleAlpha => 2,
            png::ColorType::Rgb => 3,
            png::ColorType::Rgba => 4,
            png::ColorType::Indexed => return None,
        },
        _ => return None,
    };
    let scale = f64::from(edge) / f64::from(width.max(height));
    let out_width = (f64::from(width) * scale.min(1.0)).round().max(1.0) as u32;
    let out_height = (f64::from(height) * scale.min(1.0)).round().max(1.0) as u32;
    let sample = |index, from, to| {
        ((2 * u64::from(index) + 1) * u64::from(from) / (2 * u64::from(to))) as u32
    };
    let xs: Vec<_> = (0..out_width)
        .map(|x| sample(x, width, out_width))
        .collect();
    let ys: Vec<_> = (0..out_height)
        .map(|y| sample(y, height, out_height))
        .collect();
    let mut image = image::RgbaImage::new(out_width, out_height);
    // Adam7 scanlines cover different coordinates in each pass.
    let passes: &[(u32, u32, u32, u32)] = if reader.info().interlaced {
        &[
            (0, 0, 8, 8),
            (4, 0, 8, 8),
            (0, 4, 4, 8),
            (2, 0, 4, 4),
            (0, 2, 2, 4),
            (1, 0, 2, 2),
            (0, 1, 1, 2),
        ]
    } else {
        &[(0, 0, 1, 1)]
    };
    for &(x_start, y_start, x_step, y_step) in passes {
        if x_start >= width {
            continue;
        }
        let mut next_y = 0;
        for y in (y_start..height).step_by(y_step as usize) {
            let source = reader.next_row().ok()??;
            while ys.get(next_y).is_some_and(|sample| *sample < y) {
                next_y += 1;
            }
            if ys.get(next_y) != Some(&y) {
                continue;
            }
            for (out_x, &x) in xs.iter().enumerate() {
                if x < x_start || !(x - x_start).is_multiple_of(x_step) {
                    continue;
                }
                let index = ((x - x_start) / x_step) as usize * channels;
                let rgba = match *source.data().get(index..index + channels)? {
                    [g] => [g, g, g, 255],
                    [g, a] => [g, g, g, a],
                    [r, g, b] => [r, g, b, 255],
                    [r, g, b, a] => [r, g, b, a],
                    _ => return None,
                };
                image.put_pixel(out_x as u32, next_y as u32, image::Rgba(rgba));
            }
        }
    }
    reader.finish().ok()?;
    Some(image)
}

pub(in crate::live) fn render_pdf(bytes: &[u8], page_index: usize) -> Option<image::RgbaImage> {
    render_pdf_at(bytes, page_index, 2400.0)
}

fn render_pdf_at(bytes: &[u8], page_index: usize, edge: f32) -> Option<image::RgbaImage> {
    use hayro::{
        PixmapSettings, RenderCache, RenderSettings, hayro_interpret::InterpreterSettings,
        hayro_syntax::Pdf, vello_cpu::color::palette::css::WHITE,
    };
    let pdf = Pdf::new(bytes.to_vec()).ok()?;
    let page = pdf.pages().get(page_index)?;
    let (width, height) = page.render_dimensions();
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return None;
    }
    let scale = (edge / width).min(edge / height);
    if width * scale < 1.0 || height * scale < 1.0 {
        return None;
    }
    let bitmap = hayro::render(
        page,
        &RenderCache::new(),
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
        },
    );
    image::RgbaImage::from_raw(
        bitmap.width().into(),
        bitmap.height().into(),
        bitmap.data_as_u8_slice().to_vec(),
    )
}

fn encode_preview(image: &image::RgbImage) -> Option<String> {
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 83)
        .encode_image(image)
        .ok()?;
    let encoded = STANDARD.encode(jpeg);
    (encoded.len() <= 700000).then_some(encoded)
}

fn spreadsheet_preview(bytes: &[u8]) -> Option<Vec<crate::live::PreviewSheet>> {
    use calamine::Reader;
    if let Ok(mut archive) = zip::ZipArchive::new(Cursor::new(bytes)) {
        if archive.len() > 4000 {
            return None;
        }
        let total = (0..archive.len()).try_fold(0_u64, |total, index| {
            total.checked_add(archive.by_index_raw(index).ok()?.size())
        })?;
        if total > 96 * 1024 * 1024 {
            return None;
        }
    }
    let mut workbook = calamine::open_workbook_auto_from_rs(Cursor::new(bytes)).ok()?;
    let mut sheets = Vec::new();
    for name in workbook.sheet_names().into_iter().take(100) {
        let Ok(range) = workbook.worksheet_range(&name) else {
            continue;
        };
        let (start_row, start_column) = range.start().unwrap_or_default();
        let rows = range
            .rows()
            .take(2000)
            .map(|row| {
                row.iter()
                    .take(80)
                    .map(|cell| cell.to_string().chars().take(500).collect())
                    .collect()
            })
            .collect();
        sheets.push(crate::live::PreviewSheet {
            name,
            start_row,
            start_column,
            rows,
            truncated: range.height() > 2000 || range.width() > 80,
        });
    }
    (!sheets.is_empty()).then_some(sheets)
}

fn office_text(bytes: &[u8], extension: &str) -> Option<String> {
    let path = match extension {
        "docx" | "docm" => "word/document.xml",
        _ => return None,
    };
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
    let xml = read_office_xml(&mut archive, path)?;
    let doc = roxmltree::Document::parse(&xml).ok()?;
    let mut output = String::new();
    for paragraph in doc.descendants().filter(|node| node.has_tag_name("p")) {
        for run in paragraph
            .descendants()
            .filter(|node| node.has_tag_name("t"))
        {
            if let Some(text) = run.text() {
                output.push_str(text);
            }
        }
        output.push('\n');
        if output.len() >= 120_000 {
            break;
        }
    }
    (!output.trim().is_empty()).then_some(output)
}

fn powerpoint_preview(bytes: &[u8]) -> Option<crate::live::OfficeSlide> {
    use crate::live::{OfficeSlide, SlideText};

    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
    let presentation = read_office_xml(&mut archive, "ppt/presentation.xml")?;
    let presentation = roxmltree::Document::parse(&presentation).ok()?;
    let root = presentation.root_element();
    let dimensions = root.children().find(|node| node.has_tag_name("sldSz"))?;
    let number = |node: roxmltree::Node<'_, '_>, name| {
        node.attribute(name)?
            .parse::<f32>()
            .ok()
            .filter(|value| value.is_finite())
    };
    let width = number(dimensions, "cx")?.max(1.0);
    let height = number(dimensions, "cy")?.max(1.0);
    let id = root
        .children()
        .find(|node| node.has_tag_name("sldIdLst"))?
        .children()
        .find(|node| node.has_tag_name("sldId"))?
        .attributes()
        .find(|attr| attr.name() == "id" && attr.namespace().is_some())?
        .value();
    let relations = read_office_xml(&mut archive, "ppt/_rels/presentation.xml.rels")?;
    let relations = roxmltree::Document::parse(&relations).ok()?;
    let target = relations
        .root_element()
        .children()
        .find(|node| node.attribute("Id") == Some(id))?
        .attribute("Target")?;
    let path = target
        .strip_prefix('/')
        .map(str::to_owned)
        .unwrap_or_else(|| format!("ppt/{target}"));
    if !path.starts_with("ppt/slides/") || path.contains("..") {
        return None;
    }
    let xml = read_office_xml(&mut archive, &path)?;
    let document = roxmltree::Document::parse(&xml).ok()?;
    let color = |node: roxmltree::Node<'_, '_>| {
        let value = node
            .descendants()
            .find(|node| node.has_tag_name("srgbClr"))?
            .attribute("val")?;
        let rgb = u32::from_str_radix(value, 16).ok()?;
        Some([(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8])
    };
    let background = document
        .descendants()
        .find(|node| node.has_tag_name("bg"))
        .and_then(color)
        .unwrap_or([255; 3]);
    let mut pictures = Vec::new();
    if let Some((directory, filename)) = path.rsplit_once('/')
        && let Some(relations) =
            read_office_xml(&mut archive, &format!("{directory}/_rels/{filename}.rels"))
        && let Ok(relations) = roxmltree::Document::parse(&relations)
    {
        for picture in document
            .descendants()
            .filter(|node| node.has_tag_name("pic"))
            .take(16)
        {
            let Some(embed) = picture
                .descendants()
                .find(|node| node.has_tag_name("blip"))
                .and_then(|node| node.attributes().find(|attr| attr.name() == "embed"))
                .map(|attr| attr.value())
            else {
                continue;
            };
            let Some(media) = relations
                .root_element()
                .children()
                .find(|node| {
                    node.attribute("Id") == Some(embed)
                        && node.attribute("TargetMode") != Some("External")
                })
                .and_then(|node| node.attribute("Target"))
                .and_then(|target| {
                    target
                        .strip_prefix("../media/")
                        .or_else(|| target.strip_prefix("/ppt/media/"))
                })
                .filter(|target| !target.contains(['/', '\\']) && *target != "..")
            else {
                continue;
            };
            let Some(transform) = picture
                .children()
                .find(|node| node.has_tag_name("spPr"))
                .and_then(|node| node.children().find(|node| node.has_tag_name("xfrm")))
            else {
                continue;
            };
            let rect = (|| {
                let position = transform.children().find(|node| node.has_tag_name("off"))?;
                let extent = transform.children().find(|node| node.has_tag_name("ext"))?;
                Some([
                    number(position, "x")?,
                    number(position, "y")?,
                    number(extent, "cx")?,
                    number(extent, "cy")?,
                ])
            })();
            let Some(rect) = rect else {
                continue;
            };
            let Ok(file) = archive.by_name(&format!("ppt/media/{media}")) else {
                continue;
            };
            let mut raw = Vec::new();
            if file
                .take(10 * 1024 * 1024 + 1)
                .read_to_end(&mut raw)
                .is_err()
                || raw.len() > 10 * 1024 * 1024
            {
                continue;
            }
            if let Some(image) = render_image(&raw) {
                pictures.push(crate::live::SlidePicture { rect, image });
            }
        }
    }
    let mut text_boxes = Vec::new();
    for shape in document
        .descendants()
        .filter(|node| node.has_tag_name("sp"))
        .take(160)
    {
        let Some(body) = shape.children().find(|node| node.has_tag_name("txBody")) else {
            continue;
        };
        let text = body
            .children()
            .filter(|node| node.has_tag_name("p"))
            .map(|paragraph| {
                paragraph
                    .descendants()
                    .filter(|node| node.has_tag_name("t"))
                    .filter_map(|node| node.text())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        if text.trim().is_empty() {
            continue;
        }
        let transform = shape
            .children()
            .find(|node| node.has_tag_name("spPr"))
            .and_then(|props| props.children().find(|node| node.has_tag_name("xfrm")));
        let position =
            transform.and_then(|node| node.children().find(|node| node.has_tag_name("off")));
        let extent =
            transform.and_then(|node| node.children().find(|node| node.has_tag_name("ext")));
        let run = body.descendants().find(|node| node.has_tag_name("rPr"));
        let rect = [
            position
                .and_then(|node| number(node, "x"))
                .unwrap_or(width * 0.06),
            position
                .and_then(|node| number(node, "y"))
                .unwrap_or(height * (0.08 + 0.16 * text_boxes.len() as f32)),
            extent
                .and_then(|node| number(node, "cx"))
                .unwrap_or(width * 0.88),
            extent
                .and_then(|node| number(node, "cy"))
                .unwrap_or(height * 0.16),
        ];
        text_boxes.push(SlideText {
            rect,
            size: run
                .and_then(|node| number(node, "sz"))
                .unwrap_or(if text_boxes.is_empty() {
                    3200.0
                } else {
                    2000.0
                })
                * 127.0,
            color: run.and_then(color).unwrap_or([27, 24, 31]),
            text: text.chars().take(4000).collect(),
        });
    }
    (!text_boxes.is_empty() || !pictures.is_empty()).then_some(OfficeSlide {
        width,
        height,
        background,
        text_boxes,
        pictures,
    })
}

fn read_office_xml(archive: &mut zip::ZipArchive<Cursor<&[u8]>>, path: &str) -> Option<String> {
    let mut xml = String::new();
    archive
        .by_name(path)
        .ok()?
        .take(4 * 1024 * 1024 + 1)
        .read_to_string(&mut xml)
        .ok()?;
    (xml.len() <= 4 * 1024 * 1024).then_some(xml)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_png_wider_than_the_full_image_decoder_limit() {
        let mut bytes = Vec::new();
        let width = 12_000;
        let height = 60;
        let mut image = vec![0_u8; width * height * 4];
        for (index, pixel) in image.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            if index % width < width / 2 {
                pixel.copy_from_slice(&[21, 100, 110, 255]);
            } else {
                pixel.copy_from_slice(&[190, 80, 31, 127]);
            }
        }
        let mut encoder = png::Encoder::new(&mut bytes, width as u32, height as u32);
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&image).unwrap();
        writer.finish().unwrap();
        let preview = decode_image(&bytes, 4096).unwrap();
        assert_eq!(preview.dimensions(), (4096, 20));
        assert_eq!(*preview.get_pixel(500, 7), image::Rgba([21, 100, 110, 255]));
        assert_eq!(*preview.get_pixel(3500, 7), image::Rgba([190, 80, 31, 127]));
    }

    use std::io::Write;

    fn office_file(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (path, xml) in entries {
            archive
                .start_file(*path, zip::write::SimpleFileOptions::default())
                .unwrap();
            archive.write_all(xml.as_bytes()).unwrap();
        }
        archive.finish().unwrap().into_inner()
    }

    #[test]
    fn word_preview_reads_all_paragraphs_from_the_document() {
        let file = office_file(&[(
            "word/document.xml",
            r#"<w:document xmlns:w="urn:word"><w:body><w:p><w:r><w:t>First</w:t></w:r></w:p><w:p><w:r><w:t>Second</w:t></w:r></w:p></w:body></w:document>"#,
        )]);
        assert_eq!(
            office_text(&file, "docx").as_deref(),
            Some("First\nSecond\n")
        );
    }

    #[test]
    fn powerpoint_preview_uses_the_first_slide_in_presentation_order() {
        let file = office_file(&[
            (
                "ppt/presentation.xml",
                r#"<p:presentation xmlns:p="urn:presentation" xmlns:r="urn:relationships"><p:sldIdLst><p:sldId id="257" r:id="rId2"/><p:sldId id="256" r:id="rId1"/></p:sldIdLst><p:sldSz cx="12000000" cy="6000000"/></p:presentation>"#,
            ),
            (
                "ppt/_rels/presentation.xml.rels",
                r#"<Relationships><Relationship Id="rId2" Target="slides/slide2.xml"/><Relationship Id="rId1" Target="slides/slide1.xml"/></Relationships>"#,
            ),
            (
                "ppt/slides/slide2.xml",
                r#"<p:sld xmlns:p="urn:presentation" xmlns:a="urn:drawing"><p:sp><p:txBody><a:p><a:r><a:t>First slide</a:t></a:r></a:p></p:txBody></p:sp></p:sld>"#,
            ),
        ]);
        let slide = powerpoint_preview(&file).unwrap();
        assert_eq!(slide.width / slide.height, 2.0);
        assert_eq!(slide.text_boxes[0].text, "First slide");
    }
}
