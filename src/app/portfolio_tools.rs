use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};

use super::evidence_html::rich_html;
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
    pub files: Vec<live::Upload>,
    pub title: String,
    pub evidence: Option<(String, String)>,
    pub goals: Option<live::GoalPicker>,
    pub goal_ticket: Option<uuid::Uuid>,
    pub goals_error: bool,
    pub goals_changed: bool,
    pub attachment_error: Option<String>,
}

pub(super) struct Preview {
    pub title: String,
    pub collection: String,
    pub evidence: String,
    pub attachments: Vec<String>,
    pub attachment: usize,
    pub zoom: f32,
    pub html: Option<Vec<egui::text::LayoutJob>>,
    pub content: Option<Result<(String, Option<egui::TextureHandle>), String>>,
    pub document: Option<live::PreviewDocument>,
    pub page: usize,
    pub slide_images: Vec<([f32; 4], egui::TextureHandle)>,
    pub pdf: PdfPages,
    pub version: Option<String>,
    pub versions: Option<live::VersionOptions>,
    pub versions_ticket: Option<uuid::Uuid>,
    pub version_check_failed: bool,
}

impl App {
    fn preferences_path(&self) -> Result<PathBuf> {
        self.data_dir
            .as_deref()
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
        if let Some(paths) = rfd::FileDialog::new()
            .set_title("Choose evidence attachments")
            .pick_files()
        {
            let files = attachment_files(&[], paths)?;
            let title = files
                .first()
                .context("Choose at least one attachment")?
                .title
                .clone();
            self.upload_dialog = Some(UploadDialog {
                collection_id,
                collection_title,
                files,
                title,
                evidence: None,
                goals: None,
                goal_ticket: self.live.load_goal_picker(None).ok(),
                goals_error: false,
                goals_changed: false,
                attachment_error: None,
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
            files: Vec::new(),
            title: String::new(),
            evidence: Some((evidence_id, title)),
            goals: None,
            goal_ticket: Some(ticket),
            goals_error: false,
            goals_changed: false,
            attachment_error: None,
        });
        Ok(())
    }

    pub(super) fn watch_media(&mut self, ctx: &egui::Context) {
        if let Some((ticket, result)) = self.live.versions.take()
            && let Some(preview) = &mut self.preview
            && preview.versions_ticket == Some(ticket)
        {
            preview.versions_ticket = None;
            preview.version_check_failed = result.is_err();
            preview.versions = result.ok();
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
                live::MediaResult::Edited(collection, evidence) => {
                    self.linked_goals.invalidate(&evidence);
                    if let Some(preview) = &mut self.preview
                        && preview.evidence == evidence
                    {
                        preview.versions_ticket = self.live.load_versions(evidence.clone()).ok();
                    }
                    self.thumbnails.refresh(evidence);
                    self.message = Some(("Evidence updated in Portflow.".into(), false));
                    let _ = self.live.load_evidence(collection);
                }
                live::MediaResult::Preview(capture) => {
                    if let Some(preview) = &mut self.preview {
                        let texture = capture
                            .raster
                            .as_ref()
                            .map(|pixels| raster_texture(ctx, pixels))
                            .or_else(|| capture.image.and_then(|data| preview_image(ctx, &data)));
                        preview.version = capture.version;
                        if !capture.attachments.is_empty() {
                            preview.attachments = capture.attachments;
                        }
                        preview.html = capture.html.then(|| rich_html(&capture.text));
                        if let Some(live::PreviewDocument::Slide(slide)) = &capture.document {
                            preview.slide_images = slide
                                .pictures
                                .iter()
                                .filter_map(|picture| {
                                    Some((picture.rect, preview_image(ctx, &picture.image)?))
                                })
                                .collect();
                        }
                        if matches!(capture.document, Some(live::PreviewDocument::Pdf { .. }))
                            && let Some(texture) = &texture
                        {
                            preview.pdf.textures.insert(0, Some(texture.clone()));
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
                    if let Some(preview) = &mut self.preview
                        && preview.content.is_none()
                    {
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
            let frame = egui::Frame::popup(&ctx.style()).inner_margin(egui::Margin::same(18));
            let response = egui::Modal::new(egui::Id::new("upload evidence"))
                .frame(frame)
                .show(ctx, |ui| {
                    use egui_phosphor::regular::{FILE, PAPERCLIP, X};
                    ui.set_width(475.0);
                    let editing = dialog.evidence.is_some();
                    ui.label(editorial(
                        if editing {
                            "Edit evidence"
                        } else {
                            "Upload evidence"
                        },
                        34.0,
                    ));
                    muted(ui, &dialog.collection_title);
                    if let Some((_, title)) = &dialog.evidence {
                        muted(ui, title);
                    } else {
                        text_field(ui, "Evidence title", &mut dialog.title);
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label(display(
                            if editing {
                                "New version attachments"
                            } else {
                                "Attachments"
                            },
                            16.0,
                        ));
                        if ui.button(format!("{PAPERCLIP}  Add files")).clicked()
                            && let Some(paths) = rfd::FileDialog::new()
                                .set_title("Choose evidence attachments")
                                .pick_files()
                        {
                            match attachment_files(&dialog.files, paths) {
                                Ok(files) => {
                                    dialog.files.extend(files);
                                    dialog.attachment_error = None;
                                }
                                Err(error) => dialog.attachment_error = Some(format!("{error:#}")),
                            }
                        }
                    });
                    let mut remove = None;
                    egui::ScrollArea::vertical()
                        .id_salt("upload attachment list")
                        .max_height(122.0)
                        .show(ui, |ui| {
                            for (index, file) in dialog.files.iter().enumerate() {
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(FILE).color(MUTED));
                                    ui.add(egui::Label::new(&file.filename).truncate())
                                        .on_hover_text(&file.filename);
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui
                                                .button(X)
                                                .on_hover_text("Remove attachment")
                                                .clicked()
                                            {
                                                remove = Some(index);
                                            }
                                            let bytes = file.size();
                                            let size = if bytes < 1024 {
                                                format!("{bytes} B")
                                            } else {
                                                format!("{:.1} KiB", bytes as f32 / 1024.0)
                                            };
                                            muted(ui, size);
                                        },
                                    );
                                });
                            }
                        });
                    if let Some(index) = remove {
                        dialog.files.remove(index);
                        dialog.attachment_error = None;
                    }
                    if let Some(error) = &dialog.attachment_error {
                        ui.label(egui::RichText::new(error).color(ERROR));
                    }
                    ui.add_space(8.0);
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
                            !dialog.files.is_empty() || dialog.goals_changed
                        } else {
                            !dialog.files.is_empty()
                                && !dialog.title.trim().is_empty()
                                && dialog.title.chars().count() <= 200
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
                        dialog.files,
                        if dialog.goals_changed { goals } else { None },
                    )
                } else {
                    self.live.upload(
                        dialog.collection_id,
                        dialog.title.trim().to_owned(),
                        dialog.files,
                        goals.unwrap_or_default(),
                    )
                };
                self.message = result.err().map(|error| (format!("{error:#}"), true));
            } else if cancel || response.should_close() {
                self.upload_dialog = None;
            }
        }
    }

    pub(super) fn evidence_header(
        &self,
        ui: &mut Ui,
        action: &mut Option<Action>,
        id: &str,
        title: &str,
    ) {
        use egui_phosphor::regular::{ARROW_LEFT, PENCIL_SIMPLE};
        ui.horizontal_wrapped(|ui| {
            trigger(
                ui.button(format!("{ARROW_LEFT}  Portfolio")),
                action,
                || Action::Page(Page::Portflow),
            );
            if let Some(collection) = &self.selected_collection {
                trigger(
                    ui.add_enabled(
                        self.live.can_edit_evidence() && !self.live.media_busy(),
                        egui::Button::new(format!("{PENCIL_SIMPLE}  Edit evidence")),
                    ),
                    action,
                    || Action::EditEvidence(collection.clone(), id.to_owned()),
                );
            }
        });
        ui.label(editorial(title, 37.0));
    }

    pub(super) fn evidence_preview_page(&mut self, ui: &mut Ui, action: &mut Option<Action>) {
        let Some((id, title)) = self
            .preview
            .as_ref()
            .map(|preview| (preview.evidence.clone(), preview.title.clone()))
        else {
            return;
        };
        self.evidence_header(ui, action, &id, &title);
        if let Some(preview) = &mut self.preview {
            let mut selected = preview.attachment;
            let mut version = preview.version.clone();
            if let Some(versions) = &preview.versions {
                ui.horizontal_wrapped(|ui| {
                    let display = versions
                        .choices
                        .iter()
                        .find(|(id, _)| Some(id) == preview.version.as_ref())
                        .map_or("Cached version", |(_, label)| label);
                    ui.add_enabled_ui(!self.live.media_busy(), |ui| {
                        egui::ComboBox::from_id_salt("evidence versions")
                            .selected_text(display)
                            .show_ui(ui, |ui| {
                                for (id, label) in &versions.choices {
                                    let label = if id == &versions.latest {
                                        format!("{label} · latest")
                                    } else {
                                        label.clone()
                                    };
                                    ui.selectable_value(&mut version, Some(id.clone()), label);
                                }
                            });
                    });
                    if preview
                        .version
                        .as_ref()
                        .is_some_and(|id| id != &versions.latest)
                        && ui
                            .add_enabled(
                                !self.live.media_busy(),
                                egui::Button::new("Use latest version")
                                    .fill(Color32::from_rgb(255, 190, 110)),
                            )
                            .clicked()
                    {
                        version = Some(versions.latest.clone());
                    }
                });
            } else if preview.versions_ticket.is_some() {
                muted(ui, "Checking Portflow for the latest version…");
            } else if preview.version_check_failed && ui.button("Retry version check").clicked() {
                preview.versions_ticket = self.live.load_versions(preview.evidence.clone()).ok();
            }
            if version != preview.version {
                selected = 0;
            }
            use egui_phosphor::regular::{
                CORNERS_OUT, MAGNIFYING_GLASS_MINUS, MAGNIFYING_GLASS_PLUS, PAPERCLIP,
            };
            if !preview.attachments.is_empty() {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(PAPERCLIP).color(MUTED))
                        .on_hover_text("Attachments");
                    egui::ScrollArea::horizontal()
                        .id_salt("evidence attachments")
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                for (index, name) in preview.attachments.iter().enumerate() {
                                    let mut characters = name.chars();
                                    let mut label: String = characters.by_ref().take(35).collect();
                                    if characters.next().is_some() {
                                        label.push('…');
                                    }
                                    let tab = egui::SelectableLabel::new(index == selected, label);
                                    if ui
                                        .add_enabled(!self.live.media_busy(), tab)
                                        .on_hover_text(name)
                                        .clicked()
                                    {
                                        selected = index;
                                    }
                                }
                            });
                        });
                });
            }
            ui.separator();
            if matches!(preview.document, Some(live::PreviewDocument::Pdf { .. }))
                || preview
                    .content
                    .as_ref()
                    .is_some_and(|content| matches!(content, Ok((_, Some(_)))))
            {
                ui.horizontal(|ui| {
                    if ui
                        .button(MAGNIFYING_GLASS_MINUS)
                        .on_hover_text("Zoom out")
                        .clicked()
                    {
                        preview.zoom = (preview.zoom / 1.25).max(0.5);
                    }
                    if ui
                        .button(MAGNIFYING_GLASS_PLUS)
                        .on_hover_text("Zoom in")
                        .clicked()
                    {
                        preview.zoom = (preview.zoom * 1.25).min(6.0);
                    }
                    if ui.button(format!("{CORNERS_OUT}  Fit")).clicked() {
                        preview.zoom = 1.0;
                    }
                });
            }
            if ui.is_enabled() && ui.rect_contains_pointer(ui.available_rect_before_wrap()) {
                let delta = ui.input(|input| input.zoom_delta());
                if delta.is_finite() && delta > 0.0 && delta != 1.0 {
                    preview.zoom = (preview.zoom * delta).clamp(0.5, 6.0);
                }
            }
            let canvas_height = ui.available_height().max(130.0);
            if matches!(preview.document, Some(live::PreviewDocument::Pdf { .. })) {
                pdf_view(ui, preview);
            } else if let Some(live::PreviewDocument::Sheets(sheets)) = &preview.document {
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
                    .max_height(canvas_height)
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
                let height = canvas_height;
                let canvas_width = ui.available_width();
                egui::ScrollArea::both()
                    .id_salt(("preview canvas", preview.attachment, preview.page))
                    .max_width(canvas_width)
                    .max_height(height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| match &preview.content {
                        None if self.live.connected() => {
                            ui.spinner();
                            muted(ui, "Loading Portflow preview…");
                        }
                        None => muted(ui, "Connect to Portflow again to preview this evidence."),
                        Some(Ok((text, texture))) => {
                            if let Some(texture) = texture {
                                let size = texture.size_vec2();
                                let scale = (canvas_width / size.x).min(height / size.y).min(1.0);
                                let size = size * scale * preview.zoom;
                                ui.add_space(((height - size.y) * 0.5 - 4.0).max(0.0));
                                ui.horizontal(|ui| {
                                    ui.add_space(((canvas_width - size.x) * 0.5 - 4.0).max(0.0));
                                    ui.add(
                                        egui::Image::from_texture(texture).fit_to_exact_size(size),
                                    );
                                });
                            } else if let Some(blocks) = &preview.html {
                                ui.set_max_width(canvas_width);
                                ui.vertical_centered(|ui| {
                                    ui.vertical(|ui| {
                                        ui.set_max_width(710.0_f32.min(canvas_width));
                                        ui.spacing_mut().item_spacing.y = 12.0;
                                        for block in blocks {
                                            ui.add(
                                                egui::Label::new(block.clone())
                                                    .wrap()
                                                    .selectable(true),
                                            );
                                        }
                                        if blocks.is_empty() {
                                            muted(ui, "This document is empty.");
                                        }
                                    });
                                });
                            } else {
                                ui.set_max_width(canvas_width);
                                ui.add(egui::Label::new(text).wrap().selectable(true));
                            }
                        }
                        Some(Err(error)) => muted(ui, error),
                    });
            }
            if (selected != preview.attachment || version != preview.version)
                && !self.live.media_busy()
            {
                match self.live.preview(
                    preview.collection.clone(),
                    preview.evidence.clone(),
                    selected,
                    version.clone(),
                ) {
                    Ok(_) => {
                        if version != preview.version {
                            preview.attachments.clear();
                        }
                        preview.version = version;
                        preview.attachment = selected;
                        preview.content = None;
                        preview.document = None;
                        preview.html = None;
                        preview.page = 0;
                        preview.zoom = 1.0;
                        preview.pdf = PdfPages::default();
                        preview.slide_images.clear();
                    }
                    Err(error) => self.message = Some((format!("{error:#}"), true)),
                }
            }
        }
    }
}

fn attachment_files(existing: &[live::Upload], paths: Vec<PathBuf>) -> Result<Vec<live::Upload>> {
    ensure!(
        existing.len() + paths.len() <= 50,
        "Choose at most 50 attachments"
    );
    let mut total: usize = existing.iter().map(live::Upload::size).sum();
    let mut files = Vec::new();
    for path in paths {
        let file = live::Upload::from_path(&path)?;
        total += file.size();
        ensure!(
            total <= 50 * 1024 * 1024,
            "Attachments must total 50 MiB or less"
        );
        files.push(file);
    }
    Ok(files)
}

fn raster_texture(ctx: &egui::Context, image: &image::RgbaImage) -> egui::TextureHandle {
    ctx.load_texture(
        "evidence raster",
        egui::ColorImage::from_rgba_unmultiplied(
            [image.width() as usize, image.height() as usize],
            image.as_raw(),
        ),
        egui::TextureOptions::LINEAR,
    )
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

#[derive(Default)]
pub(super) struct PdfPages {
    textures: std::collections::BTreeMap<usize, Option<egui::TextureHandle>>,
    pending: Option<(usize, std::sync::mpsc::Receiver<Option<image::RgbaImage>>)>,
}

fn pdf_view(ui: &mut Ui, preview: &mut Preview) {
    let Some(live::PreviewDocument::Pdf { bytes, pages }) = &preview.document else {
        return;
    };
    let width = ui.available_width();
    let mut previous = false;
    let mut next = false;
    ui.horizontal(|ui| {
        previous = ui
            .add_enabled(preview.page > 0, egui::Button::new("Previous"))
            .clicked();
        ui.label(format!("Page {} of {pages}", preview.page + 1));
        next = ui
            .add_enabled(preview.page + 1 < *pages, egui::Button::new("Next"))
            .clicked();
    });
    let text_focused = text_edit_focused(ui.ctx());
    if !text_focused {
        ui.input_mut(|input| {
            previous |= input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft)
                || input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp);
            next |= input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight)
                || input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown);
        });
    }
    let viewport = ui.available_height().max(100.0);
    let height = (viewport - 28.0).max(85.0) * preview.zoom;
    let stride = height + ui.spacing().item_spacing.y;
    let mut scroll = egui::ScrollArea::both()
        .id_salt((
            "pdf",
            &preview.evidence,
            &preview.version,
            preview.attachment,
        ))
        .max_height(viewport)
        .auto_shrink([false, false]);
    if previous || next {
        let index = if previous {
            preview.page.saturating_sub(1)
        } else {
            (preview.page + 1).min(pages - 1)
        };
        scroll = scroll.vertical_scroll_offset(index as f32 * stride);
    }
    if let Some((index, receive)) = &preview.pdf.pending {
        use std::sync::mpsc::TryRecvError;
        match receive.try_recv() {
            Ok(image) => {
                preview.pdf.textures.insert(
                    *index,
                    image.as_ref().map(|image| raster_texture(ui.ctx(), image)),
                );
                preview.pdf.pending = None;
            }
            Err(TryRecvError::Disconnected) => {
                preview.pdf.textures.insert(*index, None);
                preview.pdf.pending = None;
            }
            Err(TryRecvError::Empty) => {}
        }
    }
    let output = scroll.show_rows(ui, height, *pages, |ui, range| {
        let center_width = (width - 20.0).max(40.0);
        let max_width = center_width * preview.zoom.max(1.0);
        for index in range {
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(max_width, height), egui::Sense::hover());
            let painter = ui.painter();
            match preview.pdf.textures.get(&index) {
                Some(Some(texture)) => {
                    let original = texture.size_vec2();
                    let scale = (max_width / original.x).min(height / original.y);
                    painter.image(
                        texture.id(),
                        egui::Rect::from_center_size(rect.center(), original * scale),
                        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }
                texture => {
                    painter.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        if texture.is_none() {
                            format!("Loading page {}…", index + 1)
                        } else {
                            format!("Page {} could not be rendered", index + 1)
                        },
                        egui::FontId::proportional(14.0),
                        MUTED,
                    );
                    if texture.is_none() && preview.pdf.pending.is_none() {
                        let bytes = bytes.clone();
                        let ctx = ui.ctx().clone();
                        let (send, receive) = std::sync::mpsc::channel();
                        preview.pdf.pending = Some((index, receive));
                        std::thread::spawn(move || {
                            let _ = send.send(live::PreviewDocument::render_page(&bytes, index));
                            ctx.request_repaint();
                        });
                    }
                }
            }
        }
    });
    preview.page = ((output.state.offset.y + viewport * 0.5) / stride).floor() as usize;
    preview.page = preview.page.min(pages - 1);
    let current = preview.page;
    preview
        .pdf
        .textures
        .retain(|index, _| index.abs_diff(current) <= 4);
}
