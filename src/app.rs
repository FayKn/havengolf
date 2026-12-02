use std::path::PathBuf;

use anyhow::{Context, Result, ensure};
use chrono::Local;
use eframe::egui::{self, Color32, Frame, Margin, RichText, Stroke, Ui};
use uuid::Uuid;

use crate::{export, live, model::*, update};

mod connected;
mod evidence_html;
mod feedback;
mod portfolio_tools;
mod thumbnails;

use portfolio_tools::{Preview, PrimaryCollection, UploadDialog};
mod updates;

const INK: Color32 = Color32::from_rgb(39, 23, 42);
const MUTED: Color32 = Color32::from_rgb(101, 82, 103);
const ACCENT: Color32 = Color32::from_rgb(92, 48, 113);
const LIME: Color32 = Color32::from_rgb(220, 251, 107);
const SOFT: Color32 = Color32::from_rgb(239, 227, 244);
const PAPER: Color32 = Color32::from_rgb(250, 246, 239);
const SURFACE: Color32 = Color32::from_rgb(255, 252, 248);
const LINE: Color32 = Color32::from_rgb(219, 205, 215);
const NAV: Color32 = Color32::from_rgb(41, 22, 43);
const SUCCESS: Color32 = Color32::from_rgb(41, 106, 73);
const ERROR: Color32 = Color32::from_rgb(155, 37, 61);
const CANVAS: &str = live::HU_LAUNCH;

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Preferences,
    Portflow,
    Connect,
    Updates,
    Overview,
    Collection(Uuid),
    Evidence,
    Goals,
    Feedback,
    Snapshots,
    DraftSettings,
}

enum Editor {
    Collection(Collection),
    Evidence(Evidence),
    Goal(Goal),
    Feedback(Feedback),
    Snapshot(String),
}

#[derive(Clone, Copy)]
enum Remove {
    Collection(Uuid),
    Evidence(Uuid),
    Goal(Uuid),
    Feedback(Uuid),
    Snapshot(Uuid),
}

impl Remove {
    fn prompt(self) -> &'static str {
        match self {
            Self::Collection(_) => "Remove this collection? Its evidence will move to Unfiled.",
            Self::Evidence(_) => "Remove this evidence? Its feedback entries will stay in the log.",
            Self::Goal(_) => "Remove this goal and its evidence links?",
            Self::Feedback(_) => "Remove this feedback entry?",
            Self::Snapshot(_) => "Remove this saved snapshot?",
        }
    }

    fn apply(self, workspace: &mut Workspace) {
        match self {
            Self::Collection(id) => workspace.portfolio.remove_collection(id),
            Self::Evidence(id) => workspace.portfolio.remove_evidence(id),
            Self::Goal(id) => workspace.portfolio.remove_goal(id),
            Self::Feedback(id) => workspace.portfolio.feedback.retain(|entry| entry.id != id),
            Self::Snapshot(id) => workspace.snapshots.retain(|entry| entry.id != id),
        }
    }
}

enum Action {
    CollectionFeedback,
    EvidenceFeedback(String, String),
    UpdateChannel(update::Channel),
    SetPrimary(Option<PrimaryCollection>),
    PickUpload(String),
    EditEvidence(String, String),
    PreviewEvidence(String, String),
    ShowBrowser,
    CheckUpdates,
    DownloadUpdate,
    RestartForUpdate,
    ManagedSignIn,
    SignInWithBrowserTab,
    StartPairing,
    CopyPairing,
    CopyConnectionDiagnostics,
    SelectCollection(String),
    LoadEvidence(String),
    Disconnect,
    ExportCompanion,
    Page(Page),
    Edit(Editor),
    Remove(Remove),
    Export(Snapshot),
    OpenLink(String),
    Download(Attachment),
    Import,
    Backup,
}

pub struct App {
    live: live::Connection,
    updater: update::Updater,
    manual_setup: bool,
    managed_started: Option<std::time::Instant>,
    cover: Option<egui::TextureHandle>,
    companion_path: Option<PathBuf>,
    selected_collection: Option<String>,
    primary: Option<PrimaryCollection>,
    upload_dialog: Option<UploadDialog>,
    preview: Option<Preview>,
    thumbnails: thumbnails::Thumbnails,
    feedback_panel: feedback::FeedbackPanel,
    workspace: Workspace,
    path: Option<PathBuf>,
    page: Page,
    search: String,
    editor: Option<Editor>,
    remove: Option<Remove>,
    restore: Option<Workspace>,
    message: Option<(String, bool)>,
    load_failed: bool,
}

impl App {
    pub fn new(ctx: &egui::Context, path: Option<PathBuf>) -> Self {
        let mut style = egui::Style {
            visuals: egui::Visuals::light(),
            ..Default::default()
        };
        style.visuals.override_text_color = Some(INK);
        style.visuals.panel_fill = PAPER;
        style.visuals.window_fill = SURFACE;
        style.visuals.extreme_bg_color = SURFACE;
        style.visuals.faint_bg_color = SOFT;
        style.visuals.selection.bg_fill = SOFT;
        style.visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
        style.visuals.widgets.inactive.weak_bg_fill = SURFACE;
        style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, LINE);
        style.visuals.widgets.hovered.weak_bg_fill = SOFT;
        style.visuals.widgets.active.weak_bg_fill = SOFT;
        style.visuals.interact_cursor = Some(egui::CursorIcon::PointingHand);
        style.interaction.selectable_labels = false;
        style.spacing.item_spacing = egui::vec2(10.0, 9.0);
        style.spacing.button_padding = egui::vec2(14.0, 8.0);
        style.spacing.interact_size.y = 36.0;
        style
            .text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(15.0));
        style
            .text_styles
            .insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
        let mut fonts = egui::FontDefinitions::default();
        for (name, data) in [
            (
                "fira",
                include_bytes!("../assets/fonts/FiraSans-Regular.otf").as_slice(),
            ),
            (
                "instrument",
                include_bytes!("../assets/fonts/InstrumentSerif-Regular.ttf").as_slice(),
            ),
            (
                "fira-semibold",
                include_bytes!("../assets/fonts/FiraSans-SemiBold.otf").as_slice(),
            ),
        ] {
            fonts
                .font_data
                .insert(name.into(), egui::FontData::from_static(data).into());
        }
        egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
        let proportional = fonts
            .families
            .get_mut(&egui::FontFamily::Proportional)
            .unwrap();
        proportional.insert(0, "fira".into());
        let mut headings = vec!["fira-semibold".into()];
        headings.extend(proportional.iter().cloned());
        fonts
            .families
            .insert(egui::FontFamily::Name("heading".into()), headings.clone());
        headings.insert(0, "instrument".into());
        fonts
            .families
            .insert(egui::FontFamily::Name("editorial".into()), headings);
        ctx.set_fonts(fonts);
        ctx.set_style(style);

        let mut app = Self {
            live: live::Connection::default(),
            updater: update::Updater::new(ctx),
            manual_setup: false,
            managed_started: None,
            cover: load_cover(ctx),
            companion_path: None,
            selected_collection: None,
            primary: None,
            upload_dialog: None,
            preview: None,
            thumbnails: thumbnails::Thumbnails::default(),
            feedback_panel: feedback::FeedbackPanel::default(),
            workspace: Workspace::default(),
            path,
            page: Page::Portflow,
            search: String::new(),
            editor: None,
            remove: None,
            restore: None,
            message: None,
            load_failed: false,
        };
        match app.path.as_deref().map(Workspace::load) {
            Some(Ok(workspace)) => app.workspace = workspace,
            Some(Err(error))
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|err| err.kind() == std::io::ErrorKind::NotFound) => {}
            Some(Err(error)) => {
                app.load_failed = true;
                app.message = Some((
                    format!(
                        "The saved workspace could not be read. Restore a backup to recover. {error:#}"
                    ),
                    true,
                ));
            }
            None => {
                app.message = Some((
                    "The operating system did not provide a data directory.".into(),
                    true,
                ))
            }
        }
        app.restore_primary();
        app.restore_feedback_panel();
        app
    }

    fn commit(&mut self, workspace: Workspace) -> Result<()> {
        workspace.save(
            self.path
                .as_deref()
                .context("No workspace directory is available")?,
        )?;
        self.workspace = workspace;
        Ok(())
    }

    fn apply(&mut self, action: Action, ctx: &egui::Context) -> Result<()> {
        match action {
            Action::CollectionFeedback => {
                let open =
                    !self.feedback_panel.collection_open || self.feedback_panel.evidence.is_some();
                self.set_feedback_panel_open(open);
                ctx.request_repaint();
            }
            Action::EvidenceFeedback(id, title) => {
                self.feedback_panel.evidence = Some((id, title));
                ctx.request_repaint();
            }
            Action::SetPrimary(primary) => {
                self.set_primary(primary)?;
                self.selected_collection = None;
            }
            Action::PickUpload(collection) => self.pick_upload(collection)?,
            Action::EditEvidence(collection, evidence) => {
                self.open_evidence_editor(collection, evidence.clone())?;
                self.thumbnails.refresh(evidence);
            }
            Action::PreviewEvidence(collection, evidence) => {
                let title = self.live.preview(collection.clone(), evidence.clone(), 0)?;
                self.thumbnails.refresh(evidence.clone());
                self.preview = Some(Preview {
                    title,
                    collection,
                    evidence,
                    attachments: Vec::new(),
                    attachment: 0,
                    zoom: 1.0,
                    html: None,
                    content: None,
                    document: None,
                    page: 0,
                    slide_images: Vec::new(),
                    render: None,
                });
            }
            Action::ShowBrowser => self.live.show_browser()?,
            Action::UpdateChannel(channel) => {
                self.updater.set_channel(channel, ctx)?;
                self.message = None;
            }
            Action::CheckUpdates => {
                self.updater.check(ctx);
                self.message = None;
            }
            Action::DownloadUpdate => self.updater.download(ctx)?,
            Action::RestartForUpdate => {
                ensure!(
                    !self.live.media_busy(),
                    "Wait for the current Portflow operation before restarting"
                );
                self.updater.restart(ctx)?;
            }
            Action::ManagedSignIn | Action::SignInWithBrowserTab => {
                self.page = Page::Connect;
                self.search.clear();
                self.message = None;
                let directory = self
                    .path
                    .as_deref()
                    .and_then(std::path::Path::parent)
                    .context("No application data folder is available")?;
                let windowless = matches!(action, Action::ManagedSignIn);
                if let Err(error) = self.live.start_managed(ctx, directory, windowless) {
                    self.manual_setup = true;
                    return Err(error);
                }
                self.selected_collection = None;
                self.feedback_panel.evidence = None;
                self.manual_setup = false;
                self.managed_started = Some(std::time::Instant::now());
            }
            Action::StartPairing => {
                self.managed_started = None;
                self.manual_setup = true;
                self.live.start(ctx)?;
                self.selected_collection = None;
                self.feedback_panel.evidence = None;
                self.page = Page::Connect;
                self.search.clear();
                self.copy_pairing(ctx)?;
            }
            Action::CopyPairing => self.copy_pairing(ctx)?,
            Action::CopyConnectionDiagnostics => {
                if let Some(report) = self.live.connection_diagnostics() {
                    ctx.copy_text(report);
                    self.message = Some(("Connection diagnostics copied.".into(), false));
                }
            }
            Action::SelectCollection(id) => {
                if self.page != Page::Portflow {
                    self.search.clear();
                    self.page = Page::Portflow;
                }
                if self.selected_collection.as_ref() != Some(&id) {
                    self.feedback_panel.evidence = None;
                }
                self.selected_collection = Some(id.clone());
                ctx.request_repaint();
                if self
                    .live
                    .portfolio
                    .evidence
                    .get(&id)
                    .is_none_or(|list| list.partial)
                    && !self.live.loading_evidence(&id)
                    && !self.live.media_busy()
                {
                    self.live.load_evidence(id)?;
                }
            }
            Action::LoadEvidence(id) => self.live.load_evidence(id)?,
            Action::Disconnect => {
                ensure!(
                    !self.live.media_busy(),
                    "Wait for the current Portflow operation before disconnecting"
                );
                self.live.stop();
                self.managed_started = None;
                self.selected_collection = None;
                self.feedback_panel.evidence = None;
                self.message = None;
            }
            Action::ExportCompanion => {
                if let Some(folder) = rfd::FileDialog::new()
                    .set_title("Choose where to save the browser companion")
                    .pick_folder()
                {
                    let path = live::export_companion(&folder)?;
                    self.companion_path = Some(path.clone());
                    open::that_detached(&path)
                        .context("Companion saved. Could not open its folder.")?;
                }
            }
            Action::Page(page) => {
                if page != Page::Portflow {
                    self.feedback_panel.evidence = None;
                }
                self.page = page;
                self.search.clear();
                if self.message.as_ref().is_some_and(|(_, error)| !error) {
                    self.message = None;
                }
            }
            Action::Edit(editor) => {
                ensure!(
                    !self.load_failed,
                    "Restore a backup before editing this workspace"
                );
                self.editor = Some(editor);
                self.message = None;
            }
            Action::Remove(remove) => {
                ensure!(
                    !self.load_failed,
                    "Restore a backup before editing this workspace"
                );
                self.remove = Some(remove);
            }
            Action::OpenLink(link) => open::that_detached(web_url(&link)?.as_str())
                .context("Could not open the browser")?,
            Action::Download(attachment) => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name(&attachment.name)
                    .save_file()
                {
                    write_atomic(&path, &attachment.bytes()?)?;
                    self.message = Some(("Attachment saved.".into(), false));
                }
            }
            Action::Export(snapshot) => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name("assessment.html")
                    .add_filter("HTML document", &["html"])
                    .save_file()
                {
                    write_atomic(&path, export::assessment(&snapshot).as_bytes())?;
                    self.message = Some(("Assessment export saved.".into(), false));
                }
            }
            Action::Backup => {
                ensure!(
                    !self.load_failed,
                    "Restore the workspace before exporting a backup"
                );
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name("havengolf-backup.json")
                    .add_filter("HavenGolf backup", &["json"])
                    .save_file()
                {
                    self.workspace.save(&path)?;
                    self.message = Some(("Workspace backup saved.".into(), false));
                }
            }
            Action::Import => {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("HavenGolf backup", &["json"])
                    .pick_file()
                {
                    self.restore = Some(Workspace::load(&path)?);
                }
            }
        }
        Ok(())
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.live.poll(ctx);
        if let Some(error) = self.live.browser_error.take() {
            self.page = Page::Connect;
            self.manual_setup = true;
            self.message = Some((error, true));
        }
        if self.live.managing_browser() {
            ctx.request_repaint_after(std::time::Duration::from_millis(300));
        }
        self.watch_media(ctx);
        self.thumbnails
            .poll(ctx, &mut self.live, self.path.as_deref());
        self.updater.poll();
        if let Some(started) = self.managed_started {
            if self.live.connected() {
                self.managed_started = None;
                if self.page == Page::Connect {
                    self.page = Page::Portflow;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
            } else if self.live.address().is_none() {
                self.managed_started = None;
            } else if !self.live.paired
                && !self.live.handoff_in_progress()
                && started.elapsed() > std::time::Duration::from_secs(45)
            {
                self.live
                    .record_connection_step("Timed out waiting for the browser companion");
                self.live.stop();
                self.managed_started = None;
                self.manual_setup = true;
                self.message = Some((
                    "The sign-in browser did not pair. You can connect an existing Portflow tab."
                        .into(),
                    true,
                ));
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs(1));
            }
        }
        if self.page == Page::Portflow && self.live.connected() && !self.live.media_busy() {
            let collections = self.live.portfolio.collection_records();
            let current = self
                .selected_collection
                .as_ref()
                .is_some_and(|id| collections.iter().any(|entry| &entry.id == id));
            if !current {
                let primary = self.primary.as_ref().filter(|primary| {
                    self.live.portfolio.id.as_ref() == Some(&primary.portfolio_id)
                });
                let preferred = primary.and_then(|primary| {
                    collections
                        .iter()
                        .find(|entry| entry.id == primary.collection_id)
                        .copied()
                });
                let default = if primary.is_none() || self.live.portfolio.loaded_collections {
                    collections.first().copied()
                } else {
                    None
                };
                if let Some(id) = preferred.or(default).map(|entry| entry.id.clone()) {
                    self.selected_collection = Some(id.clone());
                    self.feedback_panel.evidence = None;
                    if !self.live.portfolio.evidence.contains_key(&id) {
                        let _ = self.live.load_evidence(id);
                    }
                }
            }
        }
        if self.live.has_pending_read() {
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
        self.update_feedback();
        let mut action = None;
        let modal_open = self.editor.is_some()
            || self.remove.is_some()
            || self.restore.is_some()
            || self.preview.is_some()
            || self.upload_dialog.is_some();
        let sidebar = Frame::new()
            .fill(NAV)
            .inner_margin(Margin::symmetric(16, 23));
        egui::SidePanel::left("sidebar")
            .exact_width(194.0)
            .resizable(false)
            .frame(sidebar)
            .show(ctx, |ui| {
                ui.add_enabled_ui(!modal_open && !self.feedback_panel.sending(), |ui| {
                    self.navigation(ui, &mut action)
                });
            });
        self.show_feedback_panel(ctx, !modal_open);
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(PAPER)
                    .inner_margin(Margin::symmetric(34, 20)),
            )
            .show(ctx, |ui| {
                ui.add_enabled_ui(!modal_open && !self.feedback_panel.sending(), |ui| {
                    self.toolbar(ui, &mut action);
                    if let Some((message, error)) = &self.message {
                        ui.label(RichText::new(message).color(if *error {
                            ERROR
                        } else {
                            SUCCESS
                        }));
                    }
                    ui.add_space(12.0);
                    egui::ScrollArea::vertical()
                        .id_salt(("main", self.page_key()))
                        .show(ui, |ui| {
                            ui.set_max_width(ui.available_width().min(1100.0));
                            if self.page.is_live() || self.search.trim().is_empty() {
                                self.content(ui, &mut action);
                            } else {
                                self.results(ui, &mut action);
                            }
                        });
                });
            });
        if let Some(action) = action
            && let Err(error) = self.apply(action, ctx)
        {
            self.message = Some((format!("{error:#}"), true));
        }
        self.dialogs(ctx);
        self.portfolio_dialogs(ctx);
    }
}

impl App {
    fn page_key(&self) -> String {
        match self.page {
            Page::Preferences => "preferences".into(),
            Page::Portflow => "portflow".into(),
            Page::Connect => "connection".into(),
            Page::Updates => "updates".into(),
            Page::Collection(id) => id.to_string(),
            Page::Overview => "overview".into(),
            Page::Evidence => "evidence".into(),
            Page::Goals => "goals".into(),
            Page::Feedback => "feedback".into(),
            Page::Snapshots => "snapshots".into(),
            Page::DraftSettings => "settings".into(),
        }
    }

    fn navigation(&self, ui: &mut Ui, action: &mut Option<Action>) {
        egui::TopBottomPanel::bottom("sidebar settings")
            .frame(Frame::new().fill(NAV))
            .show_inside(ui, |ui| {
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    ui.add_space(2.0);
                    let label = if self.updater.available() {
                        "Settings  •"
                    } else {
                        "Settings"
                    };
                    if nav_button(ui, label, self.page.is_preferences()) {
                        *action = Some(Action::Page(Page::Preferences));
                    }
                    let (label, color) = if self.live.connected() {
                        ("Portflow connected", LIME)
                    } else {
                        ("Portflow disconnected", Color32::from_rgb(218, 196, 218))
                    };
                    ui.horizontal(|ui| {
                        let (dot, _) =
                            ui.allocate_exact_size(egui::vec2(9.0, 12.0), egui::Sense::hover());
                        ui.painter().circle_filled(dot.center(), 3.4, color);
                        ui.label(RichText::new(label).size(12.0).color(color));
                    });
                });
            });
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(34.0, 34.0), egui::Sense::hover());
            ui.painter().rect_filled(rect, 9.0, LIME);
            let center = rect.center();
            for offset in [-5.0, 4.0] {
                ui.painter().line_segment(
                    [
                        center + egui::vec2(-7.0, offset + 4.0),
                        center + egui::vec2(7.0, offset - 4.0),
                    ],
                    Stroke::new(2.5_f32, NAV),
                );
            }
            ui.label(editorial("HavenGolf", 30.0).color(SURFACE));
        });
        ui.add_space(36.0);
        if nav_button(ui, "Portfolio", self.page == Page::Portflow) {
            *action = Some(Action::Page(Page::Portflow));
        }
        ui.add_space(17.0);
        ui.separator();
        if self.page.is_live() {
            if nav_button(ui, "Local drafts", false) {
                *action = Some(Action::Page(Page::Overview));
            }
            return;
        }

        nav_group(ui, "LOCAL DRAFTS");
        for (page, label) in [
            (Page::Overview, "Draft overview"),
            (Page::Evidence, "Evidence"),
            (Page::Goals, "Learning goals"),
            (Page::Feedback, "Feedback log"),
            (Page::Snapshots, "Snapshots"),
            (Page::DraftSettings, "Workspace settings"),
        ] {
            if nav_button(ui, label, page == self.page && self.search.is_empty()) {
                *action = Some(Action::Page(page));
            }
        }
        ui.add_space(17.0);
        ui.horizontal(|ui| {
            nav_group(ui, "DRAFT COLLECTIONS");
            if ui.button("+").on_hover_text("New collection").clicked() {
                *action = Some(Action::Edit(new_collection()));
            }
        });
        egui::ScrollArea::vertical()
            .id_salt("collections")
            .show(ui, |ui| {
                for item in &self.workspace.portfolio.collections {
                    let page = Page::Collection(item.id);
                    if nav_button(ui, &item.title, page == self.page && self.search.is_empty()) {
                        *action = Some(Action::Page(page));
                    }
                }
            });
    }

    fn toolbar(&mut self, ui: &mut Ui, action: &mut Option<Action>) {
        ui.horizontal(|ui| {
            if self.page == Page::Portflow && self.live.connected() {
                self.collection_dropdown(ui, action);
            }
            if self.page.searchable() {
                let width = ui.available_width().clamp(50.0, 380.0);
                let search = ui.add(
                    egui::TextEdit::singleline(&mut self.search)
                        .desired_width(width)
                        .margin(egui::Margin::symmetric(10, 7))
                        .hint_text(if self.page.is_live() {
                            "Filter this view"
                        } else {
                            "Search drafts"
                        })
                        .id_salt("search"),
                );
                if ui.input(|input| input.modifiers.command && input.key_pressed(egui::Key::K)) {
                    search.request_focus();
                }
            } else {
                ui.label(display(Local::now().format("%A, %d %B").to_string(), 14.0));
            }
        });
        ui.add_space(8.0);
        ui.separator();
    }

    fn content(&mut self, ui: &mut Ui, action: &mut Option<Action>) {
        let portfolio = &self.workspace.portfolio;
        if self.page.is_preferences() {
            self.settings_navigation(ui, action);
        }
        match self.page {
            Page::Preferences => self.preferences(ui, action),
            Page::Portflow => self.portflow(ui, action),
            Page::Connect => self.connection(ui, action),
            Page::Updates => self.updates(ui, action),
            Page::Overview => {
                card(ui, SOFT, |ui| {
                    title(ui, "Draft workspace");
                    muted(
                        ui,
                        "Collect evidence, reflect on your work and prepare for assessment.",
                    );
                    ui.add_space(8.0);
                    trigger(primary(ui, "Add evidence"), action, || {
                        Action::Edit(new_evidence(None))
                    });
                    ui.add_space(8.0);
                });
                ui.add_space(12.0);
                ui.columns(3, |columns| {
                    metric(&mut columns[0], portfolio.collections.len(), "Collections");
                    metric(&mut columns[1], portfolio.evidence.len(), "Evidence items");
                    metric(
                        &mut columns[2],
                        portfolio
                            .goals
                            .iter()
                            .filter(|goal| goal.status == Progress::Demonstrated)
                            .count(),
                        "Goals demonstrated",
                    );
                });
                ui.add_space(18.0);
                ui.horizontal(|ui| {
                    ui.heading("Collections");
                    trigger(ui.button("New collection"), action, || {
                        Action::Edit(new_collection())
                    });
                });
                if portfolio.collections.is_empty() {
                    empty(ui, "Add a collection to organize evidence and reflections.");
                }
                let mut groups = portfolio.collections.iter().collect::<Vec<_>>();
                groups.sort_by(|a, b| a.section.cmp(&b.section).then(a.title.cmp(&b.title)));
                let mut section = None;
                for item in groups {
                    if section != Some(item.section.as_str()) && !item.section.is_empty() {
                        ui.label(RichText::new(&item.section).color(MUTED).strong());
                    }
                    section = Some(item.section.as_str());
                    self.collection_row(ui, item, action);
                }
            }
            Page::Collection(id) => {
                let Some(item) = portfolio.collections.iter().find(|item| item.id == id) else {
                    empty(ui, "This collection was removed.");
                    return;
                };
                if !item.section.is_empty() {
                    muted(ui, &item.section);
                }
                title(ui, &item.title);
                ui.horizontal(|ui| {
                    trigger(primary(ui, "Add evidence"), action, || {
                        Action::Edit(new_evidence(Some(id)))
                    });
                    trigger(ui.button("Edit collection"), action, || {
                        Action::Edit(Editor::Collection(item.clone()))
                    });
                    trigger(ui.button("Remove collection"), action, || {
                        Action::Remove(Remove::Collection(id))
                    });
                });
                card(ui, SURFACE, |ui| {
                    ui.heading("Collection reflection");
                    if item.reflection.is_empty() {
                        muted(
                            ui,
                            "Add a reflection about what this collection demonstrates.",
                        );
                    } else {
                        ui.label(&item.reflection);
                    }
                });
                ui.heading("Collection evidence");
                let evidence = portfolio
                    .evidence
                    .iter()
                    .filter(|entry| entry.collection == Some(id));
                if evidence.clone().next().is_none() {
                    empty(
                        ui,
                        "This collection is ready for its first piece of evidence.",
                    );
                }
                for entry in evidence.rev() {
                    self.evidence_row(ui, entry, action);
                }
            }
            Page::Evidence => {
                header(
                    ui,
                    "Evidence",
                    "Keep notes, web links and files. Connect them to a collection and learning goals.",
                );
                trigger(primary(ui, "Add evidence"), action, || {
                    Action::Edit(new_evidence(None))
                });
                if portfolio.evidence.is_empty() {
                    empty(ui, "No evidence yet.");
                }
                for entry in portfolio.evidence.iter().rev() {
                    self.evidence_row(ui, entry, action);
                }
            }
            Page::Goals => {
                header(
                    ui,
                    "Learning goals",
                    "Describe the skills you’re working on and track what your evidence demonstrates.",
                );
                trigger(primary(ui, "New goal"), action, || {
                    Action::Edit(Editor::Goal(Goal {
                        id: Uuid::new_v4(),
                        title: String::new(),
                        detail: String::new(),
                        status: Progress::Planned,
                    }))
                });
                if portfolio.goals.is_empty() {
                    empty(ui, "No learning goals yet.");
                }
                for goal in &portfolio.goals {
                    self.goal_row(ui, goal, action);
                }
            }
            Page::Feedback => {
                header(
                    ui,
                    "Feedback log",
                    "Record feedback you’ve received and connect it to evidence.",
                );
                trigger(primary(ui, "Record feedback"), action, || {
                    Action::Edit(Editor::Feedback(Feedback {
                        id: Uuid::new_v4(),
                        person: String::new(),
                        note: String::new(),
                        evidence: None,
                        recorded: now(),
                    }))
                });
                if portfolio.feedback.is_empty() {
                    empty(ui, "No feedback recorded yet.");
                }
                for feedback in portfolio.feedback.iter().rev() {
                    self.feedback_row(ui, feedback, action);
                }
            }
            Page::Snapshots => {
                header(
                    ui,
                    "Snapshots",
                    "Save a point-in-time copy of your workspace and export it as a self-contained HTML assessment.",
                );
                trigger(primary(ui, "Create snapshot"), action, || {
                    Action::Edit(Editor::Snapshot(String::new()))
                });
                if self.workspace.snapshots.is_empty() {
                    empty(ui, "No snapshots yet.");
                }
                for snapshot in self.workspace.snapshots.iter().rev() {
                    card(ui, SURFACE, |ui| {
                        ui.heading(&snapshot.title);
                        muted(
                            ui,
                            format!(
                                "{} · {} evidence items",
                                snapshot.created,
                                snapshot.portfolio.evidence.len()
                            ),
                        );
                        ui.horizontal(|ui| {
                            trigger(ui.button("Export HTML"), action, || {
                                Action::Export(snapshot.clone())
                            });
                            trigger(ui.button("Remove"), action, || {
                                Action::Remove(Remove::Snapshot(snapshot.id))
                            });
                        });
                    });
                }
            }
            Page::DraftSettings => {
                header(
                    ui,
                    "Workspace settings",
                    format!("HavenGolf {} · Local workspace", env!("CARGO_PKG_VERSION")),
                );
                card(ui, SURFACE, |ui| {
                    ui.heading("Backup and restore");
                    muted(
                        ui,
                        "A backup contains your collections, goals, evidence, feedback, attachments and snapshots.",
                    );
                    ui.horizontal(|ui| {
                        trigger(ui.button("Export backup"), action, || Action::Backup);
                        trigger(ui.button("Restore backup"), action, || Action::Import);
                    });
                    if let Some(path) = &self.path {
                        ui.add(
                            egui::Label::new(
                                RichText::new(path.display().to_string())
                                    .color(MUTED)
                                    .monospace(),
                            )
                            .selectable(true),
                        );
                    }
                });
                card(ui, SURFACE, |ui| {
                    ui.heading("HU Portflow");
                    muted(
                        ui,
                        "Open Canvas for your live portfolio. HavenGolf keeps its workspace on this device.",
                    );
                    trigger(ui.button("Open Canvas in browser"), action, || {
                        Action::OpenLink(CANVAS.into())
                    });
                });
            }
        }
        ui.add_space(16.0);
    }

    fn collection_row(&self, ui: &mut Ui, item: &Collection, action: &mut Option<Action>) {
        card(ui, SURFACE, |ui| {
            ui.heading(&item.title);
            let count = self
                .workspace
                .portfolio
                .evidence
                .iter()
                .filter(|entry| entry.collection == Some(item.id))
                .count();
            muted(
                ui,
                format!(
                    "{count} evidence {}",
                    if count == 1 { "item" } else { "items" }
                ),
            );
            trigger(ui.button("Open collection"), action, || {
                Action::Page(Page::Collection(item.id))
            });
        });
    }

    fn evidence_row(&self, ui: &mut Ui, entry: &Evidence, action: &mut Option<Action>) {
        let portfolio = &self.workspace.portfolio;
        card(ui, SURFACE, |ui| {
            ui.heading(&entry.title);
            let collection = portfolio
                .collections
                .iter()
                .find(|item| Some(item.id) == entry.collection);
            muted(ui, collection.map_or("Unfiled", |item| item.title.as_str()));
            if !entry.reflection.is_empty() {
                ui.label(&entry.reflection);
            }
            if !entry.goals.is_empty() {
                let goals = portfolio
                    .goals
                    .iter()
                    .filter(|goal| entry.goals.contains(&goal.id))
                    .map(|goal| goal.title.as_str())
                    .collect::<Vec<_>>();
                muted(ui, goals.join(" · "));
            }
            ui.horizontal_wrapped(|ui| {
                if !entry.url.is_empty() {
                    trigger(
                        ui.button("Open link").on_hover_text(&entry.url),
                        action,
                        || Action::OpenLink(entry.url.clone()),
                    );
                }
                if let Some(attachment) = &entry.attachment {
                    trigger(
                        ui.button("Save attachment").on_hover_text(&attachment.name),
                        action,
                        || Action::Download(attachment.clone()),
                    );
                }
                trigger(ui.button("Edit"), action, || {
                    Action::Edit(Editor::Evidence(entry.clone()))
                });
                trigger(ui.button("Remove"), action, || {
                    Action::Remove(Remove::Evidence(entry.id))
                });
            });
        });
    }

    fn goal_row(&self, ui: &mut Ui, goal: &Goal, action: &mut Option<Action>) {
        card(ui, SURFACE, |ui| {
            ui.heading(&goal.title);
            let count = self
                .workspace
                .portfolio
                .evidence
                .iter()
                .filter(|item| item.goals.contains(&goal.id))
                .count();
            muted(
                ui,
                format!("{} · {count} linked evidence", goal.status.label()),
            );
            if !goal.detail.is_empty() {
                ui.label(&goal.detail);
            }
            ui.horizontal(|ui| {
                trigger(ui.button("Edit"), action, || {
                    Action::Edit(Editor::Goal(goal.clone()))
                });
                trigger(ui.button("Remove"), action, || {
                    Action::Remove(Remove::Goal(goal.id))
                });
            });
        });
    }

    fn feedback_row(&self, ui: &mut Ui, feedback: &Feedback, action: &mut Option<Action>) {
        card(ui, SURFACE, |ui| {
            ui.heading(&feedback.person);
            let evidence = self
                .workspace
                .portfolio
                .evidence
                .iter()
                .find(|item| Some(item.id) == feedback.evidence);
            muted(
                ui,
                evidence.map_or_else(
                    || feedback.recorded.clone(),
                    |item| format!("{} · {}", feedback.recorded, item.title),
                ),
            );
            ui.label(&feedback.note);
            ui.horizontal(|ui| {
                trigger(ui.button("Edit"), action, || {
                    Action::Edit(Editor::Feedback(feedback.clone()))
                });
                trigger(ui.button("Remove"), action, || {
                    Action::Remove(Remove::Feedback(feedback.id))
                });
            });
        });
    }

    fn results(&self, ui: &mut Ui, action: &mut Option<Action>) {
        title(ui, "Search results");
        let query = self.search.trim().to_lowercase();
        let matches = |fields: &[&str]| {
            fields
                .iter()
                .any(|field| field.to_lowercase().contains(&query))
        };
        let portfolio = &self.workspace.portfolio;
        let mut count = 0;
        for item in portfolio
            .collections
            .iter()
            .filter(|item| matches(&[&item.title, &item.section, &item.reflection]))
        {
            self.collection_row(ui, item, action);
            count += 1;
        }
        for item in portfolio
            .evidence
            .iter()
            .filter(|item| matches(&[&item.title, &item.reflection, &item.url]))
        {
            self.evidence_row(ui, item, action);
            count += 1;
        }
        for item in portfolio
            .goals
            .iter()
            .filter(|item| matches(&[&item.title, &item.detail]))
        {
            self.goal_row(ui, item, action);
            count += 1;
        }
        for item in portfolio
            .feedback
            .iter()
            .filter(|item| matches(&[&item.person, &item.note]))
        {
            self.feedback_row(ui, item, action);
            count += 1;
        }
        if count == 0 {
            empty(ui, "No matching collections, evidence, goals or feedback.");
        }
    }
}

impl App {
    fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some(editor) = &mut self.editor {
            let response = egui::Modal::new(egui::Id::new("editor")).show(ctx, |ui| {
                ui.set_width(465.0);
                ui.heading(editor.title());
                egui::ScrollArea::vertical()
                    .max_height((ctx.screen_rect().height() - 190.0).max(170.0))
                    .show(ui, |ui| {
                        if let Err(error) = editor.fields(ui, &self.workspace.portfolio) {
                            self.message = Some((format!("{error:#}"), true));
                        }
                    });
                dialog_error(ui, &self.message);
                dialog_buttons(ui, "Save")
            });
            let (save, cancel) = response.inner;
            if save {
                let mut workspace = self.workspace.clone();
                let result = editor.save(&mut workspace).and_then(|next| {
                    self.commit(workspace)?;
                    if let Some(next) = next {
                        self.page = next;
                        self.search.clear();
                    }
                    Ok(())
                });
                match result {
                    Ok(()) => {
                        self.editor = None;
                        self.message = Some(("Saved to this workspace.".into(), false));
                    }
                    Err(error) => self.message = Some((format!("{error:#}"), true)),
                }
            } else if cancel || response.should_close() {
                self.editor = None;
                self.message = None;
            }
        }
        if let Some(remove) = self.remove {
            let response = egui::Modal::new(egui::Id::new("remove")).show(ctx, |ui| {
                ui.heading("Confirm removal");
                ui.label(remove.prompt());
                dialog_error(ui, &self.message);
                dialog_buttons(ui, "Remove")
            });
            let (confirm, cancel) = response.inner;
            if confirm {
                let mut workspace = self.workspace.clone();
                remove.apply(&mut workspace);
                match self.commit(workspace) {
                    Ok(()) => {
                        if let Remove::Collection(id) = remove
                            && self.page == Page::Collection(id)
                        {
                            self.page = Page::Overview;
                        }
                        self.remove = None;
                        self.message = Some(("Removed from this workspace.".into(), false));
                    }
                    Err(error) => self.message = Some((format!("{error:#}"), true)),
                }
            } else if cancel || response.should_close() {
                self.remove = None;
                self.message = None;
            }
        }
        if let Some(workspace) = &self.restore {
            let response = egui::Modal::new(egui::Id::new("restore")).show(ctx, |ui| {
                ui.heading("Replace current workspace?");
                ui.label(format!(
                    "This backup contains {} collections, {} evidence items and {} snapshots.",
                    workspace.portfolio.collections.len(),
                    workspace.portfolio.evidence.len(),
                    workspace.snapshots.len()
                ));
                dialog_error(ui, &self.message);
                dialog_buttons(ui, "Replace workspace")
            });
            let (confirm, cancel) = response.inner;
            if confirm {
                match self.commit(workspace.clone()) {
                    Ok(()) => {
                        self.restore = None;
                        self.load_failed = false;
                        self.page = Page::Overview;
                        self.search.clear();
                        self.message = Some(("Workspace restored.".into(), false));
                    }
                    Err(error) => self.message = Some((format!("{error:#}"), true)),
                }
            } else if cancel || response.should_close() {
                self.restore = None;
                self.message = None;
            }
        }
    }
}

impl Editor {
    fn title(&self) -> &'static str {
        match self {
            Self::Collection(_) => "Collection",
            Self::Evidence(_) => "Evidence",
            Self::Goal(_) => "Learning goal",
            Self::Feedback(_) => "Feedback entry",
            Self::Snapshot(_) => "Create assessment snapshot",
        }
    }

    fn fields(&mut self, ui: &mut Ui, portfolio: &Portfolio) -> Result<()> {
        match self {
            Self::Collection(item) => {
                text_field(ui, "Title", &mut item.title);
                text_field(ui, "Section (optional)", &mut item.section);
                text_area(ui, "Reflection", &mut item.reflection);
            }
            Self::Evidence(item) => {
                text_field(ui, "Title", &mut item.title);
                text_area(ui, "Description or reflection", &mut item.reflection);
                text_field(ui, "Web link (optional)", &mut item.url);
                choose(
                    ui,
                    "Collection",
                    "Unfiled",
                    &mut item.collection,
                    portfolio
                        .collections
                        .iter()
                        .map(|entry| (entry.id, entry.title.as_str())),
                );
                ui.label("Attachment");
                ui.horizontal(|ui| -> Result<()> {
                    if ui
                        .button(if item.attachment.is_some() {
                            "Replace file"
                        } else {
                            "Attach file"
                        })
                        .clicked()
                        && let Some(path) = rfd::FileDialog::new().pick_file()
                    {
                        item.attachment = Some(Attachment::from_file(&path)?);
                    }
                    if item.attachment.is_some() && ui.button("Remove file").clicked() {
                        item.attachment = None;
                    }
                    Ok(())
                })
                .inner?;
                if let Some(attachment) = &item.attachment {
                    muted(ui, &attachment.name);
                } else {
                    muted(ui, "Attach a copy of a file up to 10 MiB.");
                }
                if !portfolio.goals.is_empty() {
                    ui.label("Linked learning goals");
                    for goal in &portfolio.goals {
                        let mut linked = item.goals.contains(&goal.id);
                        if ui.checkbox(&mut linked, &goal.title).changed() {
                            if linked {
                                item.goals.push(goal.id);
                            } else {
                                item.goals.retain(|id| *id != goal.id);
                            }
                        }
                    }
                }
            }
            Self::Goal(item) => {
                text_field(ui, "Title", &mut item.title);
                text_area(ui, "What will demonstrate this goal?", &mut item.detail);
                egui::ComboBox::from_id_salt("goal status")
                    .selected_text(item.status.label())
                    .show_ui(ui, |ui| {
                        for status in Progress::ALL {
                            ui.selectable_value(&mut item.status, status, status.label());
                        }
                    });
            }
            Self::Feedback(item) => {
                text_field(ui, "Feedback from", &mut item.person);
                text_area(ui, "Feedback received", &mut item.note);
                choose(
                    ui,
                    "Related evidence",
                    "None",
                    &mut item.evidence,
                    portfolio
                        .evidence
                        .iter()
                        .map(|entry| (entry.id, entry.title.as_str())),
                );
            }
            Self::Snapshot(title) => {
                muted(
                    ui,
                    "The snapshot captures all current collections, evidence, goals and feedback.",
                );
                text_field(ui, "Snapshot name", title);
            }
        }
        Ok(())
    }

    fn save(&self, workspace: &mut Workspace) -> Result<Option<Page>> {
        let portfolio = &mut workspace.portfolio;
        match self {
            Self::Collection(item) => {
                let mut item = item.clone();
                trim_required(&mut item.title, "collection title")?;
                item.section = item.section.trim().into();
                let id = item.id;
                upsert(&mut portfolio.collections, item, |item| item.id);
                return Ok(Some(Page::Collection(id)));
            }
            Self::Evidence(item) => {
                let mut item = item.clone();
                trim_required(&mut item.title, "evidence title")?;
                item.url = item.url.trim().into();
                if !item.url.is_empty() {
                    item.url = web_url(&item.url)?.into();
                }
                upsert(&mut portfolio.evidence, item, |item| item.id);
            }
            Self::Goal(item) => {
                let mut item = item.clone();
                trim_required(&mut item.title, "goal title")?;
                upsert(&mut portfolio.goals, item, |item| item.id);
            }
            Self::Feedback(item) => {
                let mut item = item.clone();
                trim_required(&mut item.person, "feedback source")?;
                trim_required(&mut item.note, "feedback note")?;
                upsert(&mut portfolio.feedback, item, |item| item.id);
            }
            Self::Snapshot(title) => {
                let mut title = title.clone();
                trim_required(&mut title, "snapshot name")?;
                workspace.snapshots.push(Snapshot {
                    id: Uuid::new_v4(),
                    title,
                    created: now(),
                    portfolio: portfolio.clone(),
                });
            }
        }
        Ok(None)
    }
}

fn now() -> String {
    Local::now().format("%d %b %Y, %H:%M %:z").to_string()
}

fn upsert<T>(items: &mut Vec<T>, entry: T, id: impl Fn(&T) -> Uuid) {
    let identity = id(&entry);
    if let Some(item) = items.iter_mut().find(|item| id(item) == identity) {
        *item = entry;
    } else {
        items.push(entry);
    }
}

fn trim_required(value: &mut String, field: &str) -> Result<()> {
    ensure!(!value.trim().is_empty(), "Enter a {field}.");
    *value = value.trim().into();
    Ok(())
}

fn choose<'a>(
    ui: &mut Ui,
    label: &str,
    empty: &str,
    selected: &mut Option<Uuid>,
    items: impl Iterator<Item = (Uuid, &'a str)>,
) {
    let current = items.collect::<Vec<_>>();
    let name = current
        .iter()
        .find(|(id, _)| Some(*id) == *selected)
        .map_or(empty, |(_, title)| *title);
    ui.label(label);
    egui::ComboBox::from_id_salt(label)
        .selected_text(name)
        .show_ui(ui, |ui| {
            ui.selectable_value(selected, None, empty);
            for (id, title) in current {
                ui.selectable_value(selected, Some(id), title);
            }
        });
}

fn text_field(ui: &mut Ui, label: &str, field: &mut String) {
    let label = ui.label(label);
    ui.add(egui::TextEdit::singleline(field).desired_width(f32::INFINITY))
        .labelled_by(label.id);
}

fn text_area(ui: &mut Ui, label: &str, field: &mut String) {
    let label = ui.label(label);
    ui.add(
        egui::TextEdit::multiline(field)
            .desired_width(f32::INFINITY)
            .desired_rows(3),
    )
    .labelled_by(label.id);
}

fn dialog_buttons(ui: &mut Ui, label: &str) -> (bool, bool) {
    ui.separator();
    ui.horizontal(|ui| (primary(ui, label).clicked(), ui.button("Cancel").clicked()))
        .inner
}

fn dialog_error(ui: &mut Ui, message: &Option<(String, bool)>) {
    if let Some((message, true)) = message {
        ui.label(RichText::new(message).color(ERROR));
    }
}

fn new_collection() -> Editor {
    Editor::Collection(Collection {
        id: Uuid::new_v4(),
        title: String::new(),
        section: String::new(),
        reflection: String::new(),
    })
}

fn new_evidence(collection: Option<Uuid>) -> Editor {
    Editor::Evidence(Evidence {
        id: Uuid::new_v4(),
        title: String::new(),
        reflection: String::new(),
        url: String::new(),
        collection,
        goals: Vec::new(),
        attachment: None,
    })
}

fn trigger(response: egui::Response, action: &mut Option<Action>, next: impl FnOnce() -> Action) {
    if response.clicked() {
        *action = Some(next());
    }
}

fn primary(ui: &mut Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(display(label, 15.0).color(INK))
            .fill(LIME)
            .stroke(Stroke::NONE)
            .corner_radius(5),
    )
}

fn nav_group(ui: &mut Ui, label: &str) {
    ui.label(display(label, 11.0).color(Color32::from_rgb(217, 192, 221)));
}

fn nav_button(ui: &mut Ui, label: &str, selected: bool) -> bool {
    let text = if selected {
        INK
    } else {
        Color32::from_rgb(238, 221, 240)
    };
    let fill = if selected { LIME } else { NAV };
    let width = ui.available_width();
    let response = ui.add(
        egui::Button::new(display(label, 15.0).color(text))
            .fill(fill)
            .stroke(Stroke::NONE)
            .corner_radius(6)
            .min_size(egui::vec2(width, 41.0))
            .truncate(),
    );
    response.clicked()
}

fn display(value: impl Into<String>, size: f32) -> RichText {
    RichText::new(value.into())
        .family(egui::FontFamily::Name("heading".into()))
        .size(size)
}

fn editorial(value: impl Into<String>, size: f32) -> RichText {
    RichText::new(value.into())
        .family(egui::FontFamily::Name("editorial".into()))
        .size(size)
}

fn title(ui: &mut Ui, value: &str) {
    ui.heading(editorial(value, 57.0));
}

fn load_cover(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let source = image::load_from_memory_with_format(
        include_bytes!("../assets/portfolio-cover.png"),
        image::ImageFormat::Png,
    )
    .ok()?
    .into_rgba8();
    let size = [source.width() as usize, source.height() as usize];
    Some(ctx.load_texture(
        "portfolio cover",
        egui::ColorImage::from_rgba_unmultiplied(size, source.as_raw()),
        egui::TextureOptions::LINEAR,
    ))
}

fn muted(ui: &mut Ui, value: impl Into<String>) {
    ui.label(RichText::new(value.into()).color(MUTED));
}

fn header(ui: &mut Ui, heading: &str, description: impl Into<String>) {
    title(ui, heading);
    muted(ui, description);
    ui.add_space(8.0);
}

fn card(ui: &mut Ui, color: Color32, content: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(color)
        .stroke(Stroke::new(1.0_f32, LINE))
        .corner_radius(10)
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            content(ui);
        });
}

fn metric(ui: &mut Ui, value: usize, label: &str) {
    card(ui, SURFACE, |ui| {
        ui.label(RichText::new(value.to_string()).size(27.0).strong());
        muted(ui, label);
    });
}

fn empty(ui: &mut Ui, description: &str) {
    card(ui, SURFACE, |ui| muted(ui, description));
}
