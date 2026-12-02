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
    pub file: Option<live::Upload>,
    pub evidence: Option<(String, String)>,
    pub goals: Option<live::GoalPicker>,
    pub goal_ticket: Option<uuid::Uuid>,
    pub goals_error: bool,
    pub goals_changed: bool,
}

pub(super) struct Preview {
    pub title: String,
    pub content: Option<Result<(String, Option<egui::TextureHandle>), String>>,
    pub document: Option<live::PreviewDocument>,
    pub page: usize,
    pub slide_images: Vec<([f32; 4], egui::TextureHandle)>,
    pub render: Option<std::sync::mpsc::Receiver<Option<String>>>,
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
                file: Some(file),
                evidence: None,
                goals: None,
                goal_ticket: self.live.load_goal_picker(None).ok(),
                goals_error: false,
                goals_changed: false,
            });
        }
        Ok(())
    }

    pub(super) fn open_evidence_editor(
        &mut self,
        collection_id: String,
        evidence_id: String,
    ) -> Result<()> {
        let collection_title = self
            .live
            .portfolio
            .collection_records()
            .into_iter()
            .find(|collection| collection.id == collection_id)
            .context("Select a Portflow collection")?
            .title
            .clone();
        let title = self
            .live
            .portfolio
            .evidence
            .get(&collection_id)
            .and_then(|list| list.entries.iter().find(|item| item.id == evidence_id))
            .context("Select evidence")?
            .title
            .clone();
        let ticket = self.live.load_goal_picker(Some(evidence_id.clone()))?;
        self.upload_dialog = Some(UploadDialog {
            collection_id,
            collection_title,
            file: None,
            evidence: Some((evidence_id, title)),
            goals: None,
            goal_ticket: Some(ticket),
            goals_error: false,
            goals_changed: false,
        });
        Ok(())
    }

    pub(super) fn watch_media(&mut self, ctx: &egui::Context) {
        if let Some(preview) = &mut self.preview
            && let Some(result) =
                preview
                    .render
                    .as_ref()
                    .and_then(|pending| match pending.try_recv() {
                        Ok(data) => Some(data),
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(None),
                        Err(std::sync::mpsc::TryRecvError::Empty) => None,
                    })
        {
            preview.render = None;
            preview.content = Some(
                result
                    .and_then(|image| preview_image(ctx, &image))
                    .map(|texture| (String::new(), Some(texture)))
                    .ok_or_else(|| "This PDF page could not be rendered.".into()),
            );
        }
        if let Some((ticket, result)) = self.live.goal_picker.take()
            && let Some(dialog) = &mut self.upload_dialog
            && dialog.goal_ticket == Some(ticket)
        {
            dialog.goal_ticket = None;
            match result {
                Ok(goals) => dialog.goals = Some(goals),
                Err(_) => dialog.goals_error = true,
            }
        }
        if let Some(result) = self.live.media_result.take() {
            match result {
                live::MediaResult::Uploaded(collection) => {
                    self.message = Some(("File evidence added to Portflow.".into(), false));
                    let _ = self.live.load_evidence(collection);
                }
                live::MediaResult::Edited(collection) => {
                    self.message = Some(("Evidence updated in Portflow.".into(), false));
                    let _ = self.live.load_evidence(collection);
                }
                live::MediaResult::Preview(capture) => {
                    if let Some(preview) = &mut self.preview {
                        let texture = capture.image.and_then(|data| preview_image(ctx, &data));
                        if let Some(live::PreviewDocument::Slide(slide)) = &capture.document {
                            preview.slide_images = slide
                                .pictures
                                .iter()
                                .filter_map(|picture| {
                                    Some((picture.rect, preview_image(ctx, &picture.image)?))
                                })
                                .collect();
                        }
                        preview.document = capture.document;
                        preview.content = Some(
                            if texture.is_some()
                                || !capture.text.is_empty()
                                || preview.document.is_some()
                            {
                                Ok((capture.text, texture))
                            } else {
                                Err(live::MediaError::Preview.message().into())
                            },
                        );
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
                let editing = dialog.evidence.is_some();
                ui.label(editorial(
                    if editing {
                        "Edit evidence"
                    } else {
                        "Upload evidence"
                    },
                    34.0,
                ));
                muted(ui, format!("Collection · {}", dialog.collection_title));
                if let Some((_, title)) = &dialog.evidence {
                    muted(ui, title);
                    if ui.button("Choose file for a new version").clicked()
                        && let Some(path) = rfd::FileDialog::new()
                            .set_title("Choose file for new evidence version")
                            .pick_file()
                    {
                        match live::Upload::from_path(&path) {
                            Ok(file) => dialog.file = Some(file),
                            Err(error) => self.message = Some((format!("{error:#}"), true)),
                        }
                    }
                }
                if let Some(file) = &mut dialog.file {
                    muted(ui, &file.filename);
                    if !editing {
                        text_field(ui, "Evidence title", &mut file.title);
                    }
                }
                if dialog.goal_ticket.is_some() {
                    ui.spinner();
                    muted(ui, "Loading Portflow goals…");
                }
                if dialog.goals_error {
                    muted(ui, "Portflow goals could not be loaded.");
                }
                if let Some(goals) = &mut dialog.goals {
                    ui.label(display("Goals", 16.0));
                    egui::ScrollArea::vertical()
                        .max_height(155.0)
                        .show(ui, |ui| {
                            for (id, name) in &goals.choices {
                                let mut checked = goals.selected.contains(id);
                                if ui.checkbox(&mut checked, name).changed() {
                                    dialog.goals_changed = true;
                                    if checked {
                                        goals.selected.push(*id);
                                    } else {
                                        goals.selected.retain(|selected| selected != id);
                                    }
                                }
                            }
                        });
                    if goals.choices.is_empty() {
                        muted(ui, "No goals available in this portfolio.");
                    }
                }
                ui.horizontal(|ui| {
                    let enabled = if editing {
                        dialog.file.is_some() || dialog.goals_changed
                    } else {
                        dialog.file.as_ref().is_some_and(|file| {
                            !file.title.trim().is_empty() && file.title.chars().count() <= 200
                        })
                    };
                    let label = if editing {
                        "Save changes"
                    } else {
                        "Upload to Portflow"
                    };
                    let submit = ui
                        .add_enabled_ui(enabled, |ui| primary(ui, label).clicked())
                        .inner;
                    (submit, ui.button("Cancel").clicked())
                })
                .inner
            });
            let (submit, cancel) = response.inner;
            if submit {
                let mut dialog = self.upload_dialog.take().unwrap();
                let goals = dialog.goals.take().map(|goals| goals.selected);
                let result = if let Some((evidence, _)) = dialog.evidence {
                    self.live.edit_evidence(
                        dialog.collection_id,
                        evidence,
                        dialog.file,
                        if dialog.goals_changed { goals } else { None },
                    )
                } else {
                    let mut file = dialog.file.unwrap();
                    file.title = file.title.trim().to_owned();
                    self.live
                        .upload(dialog.collection_id, file, goals.unwrap_or_default())
                };
                self.message = result.err().map(|error| (format!("{error:#}"), true));
            } else if cancel || response.should_close() {
                self.upload_dialog = None;
            }
        }

        if let Some(preview) = &mut self.preview {
            let response = egui::Modal::new(egui::Id::new("evidence preview")).show(ctx, |ui| {
                ui.set_width((ctx.screen_rect().width() - 115.0).clamp(420.0, 620.0));
                ui.label(editorial(&preview.title, 37.0));
                if let Some(live::PreviewDocument::Pdf { bytes, pages }) = &preview.document {
                    ui.horizontal(|ui| {
                        let previous = ui
                            .add_enabled(
                                preview.page > 0 && preview.render.is_none(),
                                egui::Button::new("Previous"),
                            )
                            .clicked();
                        ui.label(format!("Page {} of {}", preview.page + 1, pages));
                        let next = ui
                            .add_enabled(
                                preview.page + 1 < *pages && preview.render.is_none(),
                                egui::Button::new("Next"),
                            )
                            .clicked();
                        if previous || next {
                            preview.page = if previous {
                                preview.page - 1
                            } else {
                                preview.page + 1
                            };
                            let page = preview.page;
                            let bytes = bytes.clone();
                            let repaint = ctx.clone();
                            let (send, receive) = std::sync::mpsc::channel();
                            preview.render = Some(receive);
                            preview.content = None;
                            std::thread::spawn(move || {
                                let _ = send.send(live::PreviewDocument::render_page(&bytes, page));
                                repaint.request_repaint();
                            });
                        }
                    });
                }
                if let Some(live::PreviewDocument::Sheets(sheets)) = &preview.document {
                    egui::ComboBox::from_id_salt("worksheet")
                        .selected_text(&sheets[preview.page].name)
                        .show_ui(ui, |ui| {
                            for (index, sheet) in sheets.iter().enumerate() {
                                ui.selectable_value(&mut preview.page, index, &sheet.name);
                            }
                        });
                    let sheet = &sheets[preview.page];
                    let rows = &sheet.rows;
                    if sheet.truncated {
                        muted(ui, "Showing up to 2,000 rows and 80 columns.");
                    }
                    if rows.is_empty() {
                        muted(ui, "This worksheet is empty.");
                    }
                    egui::ScrollArea::both()
                        .id_salt(preview.page)
                        .max_height((ctx.screen_rect().height() - 230.0).max(130.0))
                        .max_width(ui.available_width())
                        .show_rows(
                            ui,
                            24.0,
                            if rows.is_empty() { 0 } else { rows.len() + 1 },
                            |ui, range| {
                                for index in range {
                                    if index == 0 {
                                        ui.horizontal(|ui| {
                                            ui.add_space(42.0);
                                            for index in 0..rows[0].len() {
                                                ui.add_sized(
                                                    [108.0, 24.0],
                                                    egui::Label::new(spreadsheet_column(
                                                        sheet.start_column as usize + index,
                                                    )),
                                                );
                                            }
                                        });
                                        continue;
                                    }
                                    let index = index - 1;
                                    ui.horizontal(|ui| {
                                        ui.add_sized(
                                            [42.0, 24.0],
                                            egui::Label::new(
                                                (sheet.start_row as usize + index + 1).to_string(),
                                            ),
                                        );
                                        for cell in &rows[index] {
                                            ui.add_sized(
                                                [108.0, 24.0],
                                                egui::Label::new(cell).truncate().selectable(true),
                                            )
                                            .on_hover_text(cell);
                                        }
                                    });
                                }
                            },
                        );
                } else if let Some(live::PreviewDocument::Slide(slide)) = &preview.document {
                    preview_slide(ui, slide, &preview.slide_images);
                } else {
                    let height = (ctx.screen_rect().height() - 230.0).max(130.0);
                    egui::ScrollArea::vertical()
                        .max_height(height)
                        .auto_shrink([true, false])
                        .show(ui, |ui| match &preview.content {
                            None if self.live.connected() => {
                                ui.spinner();
                                muted(ui, "Loading Portflow preview…");
                            }
                            None => {
                                muted(ui, "Connect to Portflow again to preview this evidence.")
                            }
                            Some(Ok((text, texture))) => {
                                if let Some(texture) = texture {
                                    let size = texture.size_vec2();
                                    let scale = (ui.available_width() / size.x)
                                        .min(height / size.y)
                                        .min(1.0);
                                    ui.add(
                                        egui::Image::from_texture(texture)
                                            .fit_to_exact_size(size * scale),
                                    );
                                } else {
                                    ui.add(egui::Label::new(text).wrap().selectable(true));
                                }
                            }
                            Some(Err(error)) => muted(ui, error),
                        });
                }
                ui.separator();
                ui.horizontal(|ui| {
                    (
                        ui.button("Close").clicked(),
                        self.live.can_show_browser()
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

fn spreadsheet_column(mut index: usize) -> String {
    let mut label = Vec::new();
    loop {
        label.push((b'A' + (index % 26) as u8) as char);
        if index < 26 {
            break;
        }
        index = index / 26 - 1;
    }
    label.into_iter().rev().collect()
}

fn preview_slide(
    ui: &mut Ui,
    slide: &live::OfficeSlide,
    images: &[([f32; 4], egui::TextureHandle)],
) {
    let factor = (ui.available_width() / slide.width)
        .min((ui.ctx().screen_rect().height() - 230.0).max(140.0) / slide.height);
    let (area, _) = ui.allocate_exact_size(
        egui::vec2(slide.width, slide.height) * factor,
        egui::Sense::hover(),
    );
    let painter = ui.painter_at(area);
    let rgb = |[r, g, b]: [u8; 3]| egui::Color32::from_rgb(r, g, b);
    painter.rect_filled(area, 0.0, rgb(slide.background));
    for (rect, image) in images {
        let [x, y, width, height] = *rect;
        if width > 0.0 && height > 0.0 {
            let image_area = egui::Rect::from_min_size(
                area.min + egui::vec2(x, y) * factor,
                egui::vec2(width, height) * factor,
            );
            painter.image(
                image.id(),
                image_area,
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        }
    }
    for text in &slide.text_boxes {
        let [x, y, width, height] = text.rect;
        let start = area.min + egui::vec2(x, y) * factor;
        let text_area =
            egui::Rect::from_min_size(start, egui::vec2(width.max(0.0), height.max(0.0)) * factor);
        let clipped = painter.with_clip_rect(area.intersect(text_area));
        let color = rgb(text.color);
        let font = egui::FontId::proportional((text.size * factor).clamp(7.0, 100.0));
        let galley = clipped.layout(text.text.clone(), font, color, text_area.width().max(1.0));
        clipped.galley(start, galley, color);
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
