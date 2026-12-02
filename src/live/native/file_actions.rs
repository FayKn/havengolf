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
    fn post_json(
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
        let failure = if uncertain && (status.is_success() || status.is_server_error()) {
            MediaError::Unconfirmed
        } else {
            MediaError::File
        };
        read_body(response, 1024 * 1024)
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .ok_or(failure)
    }

    pub(in crate::live) fn upload(
        &self,
        portfolio: &str,
        collection: &str,
        upload: Upload,
        cancelled: &AtomicBool,
    ) -> Result<(), MediaError> {
        if !identifier(portfolio) {
            return Err(MediaError::Collection);
        }
        let collection = collection
            .parse::<u64>()
            .map_err(|_| MediaError::Collection)?;
        let client = Self::client().map_err(|_| MediaError::File)?;
        let mime = mime_type(&upload.filename);
        let checksum = STANDARD.encode(md5::compute(&upload.bytes).0);
        let blob = self.post_json(
            &client,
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
        let path = format!("/api/v1/portfolios/{portfolio}/evidence");
        let evidence = self.post_json(
            &client,
            &path,
            json!({
                "name": upload.title,
                "version_type": "file",
                "collection_ids": [collection],
                "goal_ids": [],
                "activity_ids": [],
                "files": [{"signed_id": signed_id, "file_name": upload.filename, "type": mime}]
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

    pub(in crate::live) fn preview(
        &self,
        portfolio: &str,
        evidence: &str,
    ) -> Result<Capture, MediaError> {
        if !identifier(portfolio) || !identifier(evidence) {
            return Err(MediaError::Preview);
        }
        let client = Self::client().map_err(|_| MediaError::Preview)?;
        let path = format!("/api/v1/portfolios/{portfolio}/evidence/{evidence}/versions/latest");
        let (version, _) = self
            .get(
                &client,
                self.origin.join(&path).map_err(|_| MediaError::Preview)?,
            )
            .map_err(preview_error)?;
        let version = version.get("data").unwrap_or(&version);
        let files = version
            .get("files")
            .and_then(Value::as_array)
            .ok_or(MediaError::Preview)?;
        if let Some(text) = files.iter().find_map(|file| {
            file.pointer("/freeText/freeText")
                .or(file.pointer("/free_text/free_text"))
                .and_then(Value::as_str)
        }) {
            return Ok(Capture {
                text: text.chars().take(20000).collect(),
                image: None,
            });
        }
        for file in files.iter().take(8) {
            let Some(id) = file.get("id").and_then(lookup_id) else {
                continue;
            };
            let path =
                format!("/api/v1/portfolios/{portfolio}/evidence-version-files/{id}/preview-url");
            let (preview, _) = self
                .get(
                    &client,
                    self.origin.join(&path).map_err(|_| MediaError::Preview)?,
                )
                .map_err(preview_error)?;
            let preview = preview.get("data").unwrap_or(&preview);
            let Some(url) = [
                "previewUrl",
                "preview_url",
                "objectUrl",
                "object_url",
                "downloadUrl",
                "download_url",
            ]
            .into_iter()
            .filter_map(|key| preview.get(key).and_then(Value::as_str))
            .find_map(storage_url) else {
                continue;
            };
            let response = storage_client()?
                .get(url)
                .send()
                .map_err(|_| MediaError::Preview)?;
            let Some(bytes) = read_body(response, 24 * 1024 * 1024) else {
                continue;
            };
            if let Some(image) = render_image(&bytes) {
                return Ok(Capture {
                    text: String::new(),
                    image: Some(image),
                });
            }
            if file
                .pointer("/file/content_type")
                .or(file.pointer("/file/contentType"))
                .and_then(Value::as_str)
                .is_some_and(|kind| kind.starts_with("text/"))
                && let Ok(text) = String::from_utf8(bytes)
            {
                return Ok(Capture {
                    text: text.chars().take(20000).collect(),
                    image: None,
                });
            }
        }
        Err(MediaError::Preview)
    }
}

fn preview_error(error: EvidenceError) -> MediaError {
    match error {
        EvidenceError::Session => MediaError::Session,
        _ => MediaError::Preview,
    }
}

fn render_image(bytes: &[u8]) -> Option<String> {
    if bytes.starts_with(b"%PDF-") {
        return std::panic::catch_unwind(|| render_pdf(bytes))
            .ok()
            .flatten();
    }
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let scaled = reader.decode().ok()?.thumbnail(1000, 900).into_rgb8();
    encode_preview(&scaled)
}

fn render_pdf(bytes: &[u8]) -> Option<String> {
    use hayro::{
        PixmapSettings, RenderCache, RenderSettings, hayro_interpret::InterpreterSettings,
        hayro_syntax::Pdf, vello_cpu::color::palette::css::WHITE,
    };
    let pdf = Pdf::new(bytes.to_vec()).ok()?;
    let page = pdf.pages().iter().next()?;
    let (width, height) = page.render_dimensions();
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return None;
    }
    let scale = (1000.0 / width).min(940.0 / height);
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
    let rgba = image::RgbaImage::from_raw(
        bitmap.width().into(),
        bitmap.height().into(),
        bitmap.data_as_u8_slice().to_vec(),
    )?;
    encode_preview(&image::DynamicImage::ImageRgba8(rgba).into_rgb8())
}

fn encode_preview(image: &image::RgbImage) -> Option<String> {
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 83)
        .encode_image(image)
        .ok()?;
    let encoded = STANDARD.encode(jpeg);
    (encoded.len() <= 700000).then_some(encoded)
}
