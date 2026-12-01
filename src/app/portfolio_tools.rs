use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};

use super::*;

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct PrimaryCollection {
    pub portfolio_id: String,
    pub collection_id: String,
    pub title: String,
}

pub(super) struct UploadDialog {
    pub collection_id: String,
    pub collection_title: String,
    pub file: live::Upload,
}

pub(super) struct Preview {
    pub title: String,
    pub content: Option<Result<(String, Option<egui::TextureHandle>), String>>,
}

impl App {
    fn preferences_path(&self) -> Result<PathBuf> {
        self.path
            .as_deref()
            .and_then(std::path::Path::parent)
            .map(|dir| dir.join("primary-collection.json"))
            .context("No application data folder is available")
    }

    pub(super) fn restore_primary(&mut self) {
        self.primary = self
            .preferences_path()
            .ok()
            .and_then(|path| read_limited(&path, 8192).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    }

    pub(super) fn set_primary(&mut self, primary: Option<PrimaryCollection>) -> Result<()> {
        write_atomic(&self.preferences_path()?, &serde_json::to_vec(&primary)?)?;
        self.primary = primary;
        Ok(())
    }

    pub(super) fn settings_navigation(&self, ui: &mut Ui, action: &mut Option<Action>) {
        ui.horizontal_wrapped(|ui| {
            for (page, label) in [
                (Page::Preferences, "General"),
                (Page::Connect, "Portflow connection"),
                (
                    Page::Updates,
                    if self.updater.available() {
                        "Updates  •"
                    } else {
                        "Updates"
                    },
                ),
            ] {
                let button =
                    egui::Button::new(label).fill(if self.page == page { SOFT } else { SURFACE });
                trigger(ui.add(button), action, || Action::Page(page));
            }
        });
        ui.separator();
        ui.add_space(5.0);
    }

    pub(super) fn preferences(&self, ui: &mut Ui, action: &mut Option<Action>) {
        title(ui, "Settings");
        card(ui, SURFACE, |ui| {
            ui.label(editorial("Primary collection", 34.0));
            muted(
                ui,
                "HavenGolf opens this collection first after connecting to Portflow.",
            );
            let profile = self
                .live
                .portfolio
                .id
                .as_deref()
                .filter(|_| self.live.connected());
            let current = self
                .primary
                .as_ref()
                .map_or("First available collection", |entry| entry.title.as_str());
            egui::ComboBox::from_id_salt("primary collection")
                .selected_text(current)
                .width(280.0)
                .show_ui(ui, |ui| {
                    trigger(
                        ui.selectable_label(self.primary.is_none(), "First available collection"),
                        action,
                        || Action::SetPrimary(None),
                    );
                    if let Some(portfolio_id) = profile {
                        for collection in self.live.portfolio.collection_records() {
                            let selected = self.primary.as_ref().is_some_and(|entry| {
                                entry.portfolio_id == portfolio_id
                                    && entry.collection_id == collection.id
                            });
                            trigger(
                                ui.selectable_label(selected, &collection.title),
                                action,
                                || {
                                    Action::SetPrimary(Some(PrimaryCollection {
                                        portfolio_id: portfolio_id.to_owned(),
                                        collection_id: collection.id.clone(),
                                        title: collection.title.clone(),
                                    }))
                                },
                            );
                        }
                    }
                });
            if profile.is_none() {
                muted(ui, "Connect to Portflow to choose a collection.");
            }
        });
    }

    pub(super) fn pick_upload(&mut self, collection_id: String) -> Result<()> {
        let collection_title = self
            .live
            .portfolio
            .collection_records()
            .into_iter()
            .find(|collection| collection.id == collection_id)
            .context("Select a live Portflow collection")?
            .title
            .clone();
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Choose file evidence")
            .pick_file()
        {
            let file = live::Upload::from_path(&path)?;
            self.upload_dialog = Some(UploadDialog {
                collection_id,
                collection_title,
                file,
            });
        }
        Ok(())
    }

    pub(super) fn watch_media(&mut self, ctx: &egui::Context) {
        if let Some(result) = self.live.media_result.take() {
            match result {
                live::MediaResult::Uploaded(collection) => {
                    self.message = Some(("File evidence added to Portflow.".into(), false));
                    let _ = self.live.load_evidence(collection);
                }
                live::MediaResult::Preview(capture) => {
                    if let Some(preview) = &mut self.preview {
                        let texture = capture.image.and_then(|data| preview_image(ctx, &data));
                        preview.content = Some(if texture.is_some() || !capture.text.is_empty() {
                            Ok((capture.text, texture))
                        } else {
                            Err(live::MediaError::Preview.message().into())
                        });
                    }
                }
                live::MediaResult::Failed(reason) => {
                    if let Some(preview) = &mut self.preview {
                        preview.content = Some(Err(reason.message().into()));
                    } else {
                        self.message = Some((reason.message().into(), true));
                    }
                }
            }
        }
        if self.live.media_busy() {
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
    }

    pub(super) fn portfolio_dialogs(&mut self, ctx: &egui::Context) {
        if let Some(dialog) = &mut self.upload_dialog {
            let response = egui::Modal::new(egui::Id::new("upload evidence")).show(ctx, |ui| {
                ui.set_width(390.0);
                ui.label(editorial("Upload evidence", 34.0));
                muted(ui, format!("Collection · {}", dialog.collection_title));
                muted(ui, &dialog.file.filename);
                text_field(ui, "Evidence title", &mut dialog.file.title);
                ui.horizontal(|ui| {
                    let enabled = !dialog.file.title.trim().is_empty()
                        && dialog.file.title.chars().count() <= 200;
                    let submit = ui
                        .add_enabled_ui(enabled, |ui| primary(ui, "Upload to Portflow").clicked())
                        .inner;
                    (submit, ui.button("Cancel").clicked())
                })
                .inner
            });
            let (submit, cancel) = response.inner;
            if submit {
                let mut dialog = self.upload_dialog.take().unwrap();
                dialog.file.title = dialog.file.title.trim().to_owned();
                self.message = self
                    .live
                    .upload(dialog.collection_id, dialog.file)
                    .err()
                    .map(|error| (format!("{error:#}"), true));
            } else if cancel || response.should_close() {
                self.upload_dialog = None;
            }
        }

        if let Some(preview) = &self.preview {
            let response = egui::Modal::new(egui::Id::new("evidence preview")).show(ctx, |ui| {
                ui.set_width((ctx.screen_rect().width() - 115.0).clamp(420.0, 620.0));
                ui.label(editorial(&preview.title, 37.0));
                egui::ScrollArea::vertical()
                    .max_height((ctx.screen_rect().height() - 205.0).max(130.0))
                    .show(ui, |ui| match &preview.content {
                        None if self.live.connected() => {
                            ui.spinner();
                            muted(ui, "Loading Portflow preview…");
                        }
                        None => muted(ui, "Connect to Portflow again to preview this evidence."),
                        Some(Ok((text, texture))) => {
                            if let Some(texture) = texture {
                                let width = ui.available_width().min(texture.size_vec2().x);
                                ui.add(egui::Image::from_texture(texture).max_width(width));
                            } else {
                                ui.add(egui::Label::new(text).wrap().selectable(true));
                            }
                        }
                        Some(Err(error)) => muted(ui, error),
                    });
                ui.separator();
                ui.horizontal(|ui| {
                    (
                        ui.button("Close").clicked(),
                        self.live.connected()
                            && !self.live.managing_browser()
                            && ui.button("Show Portflow browser  ↗").clicked(),
                    )
                })
                .inner
            });
            if response.inner.1
                && let Err(error) = self.live.show_browser()
            {
                self.message = Some((format!("{error:#}"), true));
            }
            if response.inner.0 || response.should_close() {
                self.preview = None;
            }
        }
    }
}

fn preview_image(ctx: &egui::Context, input: &str) -> Option<egui::TextureHandle> {
    if input.len() > 700000 {
        return None;
    }
    let bytes = STANDARD.decode(input).ok()?;
    let mut image = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    if !matches!(
        image.format(),
        Some(image::ImageFormat::Png | image::ImageFormat::Jpeg)
    ) {
        return None;
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(1200);
    limits.max_image_height = Some(960);
    limits.max_alloc = Some(8 * 1024 * 1024);
    image.limits(limits);
    let rgba = image.decode().ok()?.into_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Some(ctx.load_texture(
        "evidence preview",
        egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()),
        egui::TextureOptions::LINEAR,
    ))
}
