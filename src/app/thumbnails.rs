use std::{
    collections::{BTreeSet, HashMap},
    io::Cursor,
    path::{Path, PathBuf},
};

use eframe::egui;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{LINE, MUTED, SOFT};
use crate::{live, model};

#[derive(Default)]
pub(super) struct Thumbnails {
    scope: Option<String>,
    directory: Option<PathBuf>,
    entries: HashMap<String, Option<egui::TextureHandle>>,
    refresh: BTreeSet<String>,
    pending: Option<(Uuid, String)>,
}

impl Thumbnails {
    pub fn refresh(&mut self, evidence: String) {
        self.refresh.insert(evidence);
    }

    pub fn poll(&mut self, ctx: &egui::Context, live: &mut live::Connection, data: Option<&Path>) {
        let scope = live.thumbnail_scope();
        if self.scope != scope {
            *self = Self {
                scope,
                directory: data
                    .and_then(Path::parent)
                    .map(|p| p.join("evidence-thumbnails")),
                ..Self::default()
            };
        }
        if let Some((ticket, result)) = live.thumbnail.take()
            && self
                .pending
                .as_ref()
                .is_some_and(|(active, _)| *active == ticket)
        {
            let (_, evidence) = self.pending.take().unwrap();
            match result {
                Ok(image) => {
                    let texture = image.as_ref().map(|pixels| {
                        ctx.load_texture(
                            "evidence thumbnail",
                            egui::ColorImage::from_rgba_unmultiplied(
                                [pixels.width() as usize, pixels.height() as usize],
                                pixels.as_raw(),
                            ),
                            egui::TextureOptions::LINEAR,
                        )
                    });
                    if let Some(path) = self.path(&evidence) {
                        let mut bytes = Cursor::new(Vec::new());
                        let encoded = image.is_none_or(|image| {
                            image.write_to(&mut bytes, image::ImageFormat::Png).is_ok()
                        });
                        if encoded {
                            let _ = model::write_atomic(&path, bytes.get_ref());
                        }
                    }
                    self.entries.insert(evidence, texture);
                }
                Err(_) => {
                    self.entries.entry(evidence).or_insert(None);
                }
            }
        }

        if self.pending.is_none()
            && !live.media_busy()
            && let Some(evidence) = self.refresh.pop_first()
        {
            self.start(live, evidence);
        }
    }

    fn path(&self, evidence: &str) -> Option<PathBuf> {
        let scope = self.scope.as_deref()?;
        let key = Sha256::digest(format!("{scope}/{evidence}"));
        Some(self.directory.as_ref()?.join(format!("{key:x}.png")))
    }

    fn start(&mut self, live: &live::Connection, evidence: String) {
        if let Ok(ticket) = live.load_thumbnail(evidence.clone()) {
            self.pending = Some((ticket, evidence));
        }
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        live: &live::Connection,
        entry: &live::PortflowRecord,
    ) {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(54.0, 40.0), egui::Sense::hover());
        if !ui.is_rect_visible(rect) {
            return;
        }

        if self.scope.is_some() && !self.entries.contains_key(&entry.id) {
            if let Some(bytes) = self
                .path(&entry.id)
                .and_then(|path| model::read_limited(&path, 100_000).ok())
            {
                let texture = (!bytes.is_empty())
                    .then(|| read_texture(ui.ctx(), &bytes))
                    .flatten();
                if bytes.is_empty() || texture.is_some() {
                    self.entries.insert(entry.id.clone(), texture);
                }
            }
            if !self.entries.contains_key(&entry.id)
                && self.pending.is_none()
                && self.refresh.is_empty()
                && !live.media_busy()
                && !matches!(
                    entry.format.as_str(),
                    "free_text" | "freeText" | "free-text" | "url"
                )
            {
                self.start(live, entry.id.clone());
            }
        }

        let painter = ui.painter();
        painter.rect_filled(rect, 5, SOFT);
        if let Some(Some(texture)) = self.entries.get(&entry.id) {
            let size = texture.size_vec2();
            let inner = rect.shrink(2.0);
            let scale = (inner.width() / size.x).min(inner.height() / size.y);
            painter.image(
                texture.id(),
                egui::Rect::from_center_size(rect.center(), size * scale),
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        } else {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                egui_phosphor::regular::FILE,
                egui::FontId::proportional(19.0),
                MUTED,
            );
        }
        painter.rect_stroke(
            rect,
            5,
            egui::Stroke::new(1.0_f32, LINE),
            egui::StrokeKind::Inside,
        );
    }
}

fn read_texture(ctx: &egui::Context, bytes: &[u8]) -> Option<egui::TextureHandle> {
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(156);
    limits.max_image_height = Some(108);
    reader.limits(limits);
    let pixels = reader.decode().ok()?.into_rgba8();
    Some(ctx.load_texture(
        "cached evidence thumbnail",
        egui::ColorImage::from_rgba_unmultiplied(
            [pixels.width() as usize, pixels.height() as usize],
            pixels.as_raw(),
        ),
        egui::TextureOptions::LINEAR,
    ))
}
