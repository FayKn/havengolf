use std::path::PathBuf;

use anyhow::{Context, Result, ensure};
use chrono::Local;
use eframe::egui::{self, Color32, Frame, Margin, RichText, Stroke, Ui};

use crate::{
    live,
    model::{read_limited, web_url, write_atomic},
    update,
};

mod connected;
mod evidence_html;
mod feedback;
mod goals;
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
    EvidencePreview,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum EvidenceSort {
    #[default]
    Portflow,
    Newest,
    Oldest,
}

#[derive(Default)]
struct BackSwipe {
    distance: f32,
    last_event: f64,
}

impl BackSwipe {
    fn update(&mut self, input: &egui::InputState, enabled: bool) -> bool {
        if input.pointer.button_pressed(egui::PointerButton::Extra1) {
            self.distance = 0.0;
            return true;
        }
        if !enabled
            || input.modifiers.any()
            || input.pointer.any_down()
            || input.zoom_delta() != 1.0
        {
            self.distance = 0.0;
            return false;
        }
        if input.time - self.last_event > 0.22 {
            self.distance = 0.0;
        }
        for event in &input.raw.events {
            if let egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta,
                ..
            } = event
            {
                if delta.x > delta.y.abs() * 1.6 {
                    self.distance += delta.x;
                    self.last_event = input.time;
                } else if delta.y.abs() > 0.0 || delta.x < 0.0 {
                    self.distance = 0.0;
                }
            }
        }
        if self.distance >= 90.0 {
            self.distance = 0.0;
            true
        } else {
            false
        }
    }
}

enum Action {
    CollectionFeedback,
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
    OpenLink(String),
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
    linked_goals: goals::LinkedGoals,
    feedback_panel: feedback::FeedbackPanel,
    data_dir: Option<PathBuf>,
    page: Page,
    search: String,
    evidence_sort: EvidenceSort,
    back_swipe: BackSwipe,
    message: Option<(String, bool)>,
}

impl App {
    pub fn new(ctx: &egui::Context, data_dir: Option<PathBuf>) -> Self {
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
            linked_goals: goals::LinkedGoals::default(),
            feedback_panel: feedback::FeedbackPanel::default(),
            data_dir,
            page: Page::Portflow,
            search: String::new(),
            evidence_sort: EvidenceSort::default(),
            back_swipe: BackSwipe::default(),
            message: None,
        };
        app.live.cache_directory = app.data_dir.clone();
        app.restore_primary();
        app.restore_feedback_panel();
        app
    }

    fn apply(&mut self, action: Action, ctx: &egui::Context) -> Result<()> {
        match action {
            Action::CollectionFeedback => {
                self.set_feedback_panel_open(!self.feedback_panel.collection_open);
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
                let title = self
                    .live
                    .preview(collection.clone(), evidence.clone(), 0, None)?;
                self.thumbnails.refresh(evidence.clone());
                self.page = Page::EvidencePreview;
                self.preview = Some(Preview {
                    title,
                    collection,
                    evidence: evidence.clone(),
                    attachments: Vec::new(),
                    attachment: 0,
                    zoom: 1.0,
                    html: None,
                    content: None,
                    document: None,
                    page: 0,
                    slide_images: Vec::new(),
                    pdf: Default::default(),
                    version: None,
                    versions: None,
                    versions_ticket: self.live.load_versions(evidence.clone()).ok(),
                    version_check_failed: false,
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
                    .data_dir
                    .as_deref()
                    .context("No application data folder is available")?;
                let windowless = matches!(action, Action::ManagedSignIn);
                if let Err(error) = self.live.start_managed(ctx, directory, windowless) {
                    self.manual_setup = true;
                    return Err(error);
                }
                self.selected_collection = None;
                self.manual_setup = false;
                self.managed_started = Some(std::time::Instant::now());
            }
            Action::StartPairing => {
                self.managed_started = None;
                self.manual_setup = true;
                self.live.start(ctx)?;
                self.selected_collection = None;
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
            Action::LoadEvidence(id) => {
                if let Some(list) = self.live.portfolio.evidence.get(&id) {
                    for entry in &list.entries {
                        self.linked_goals.invalidate(&entry.id);
                    }
                }
                self.live.load_evidence(id)?;
            }
            Action::Disconnect => {
                ensure!(
                    !self.live.media_busy(),
                    "Wait for the current Portflow operation before disconnecting"
                );
                self.live.stop();
                self.managed_started = None;
                self.selected_collection = None;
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
                self.preview = None;
                self.page = page;
                if self.message.as_ref().is_some_and(|(_, error)| !error) {
                    self.message = None;
                }
            }
            Action::OpenLink(link) => open::that_detached(web_url(&link)?.as_str())
                .context("Could not open the browser")?,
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
        self.linked_goals.poll(&mut self.live);
        self.watch_media(ctx);
        self.thumbnails
            .poll(ctx, &mut self.live, self.data_dir.as_deref());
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
                    if !self.live.portfolio.evidence.contains_key(&id) {
                        let _ = self.live.load_evidence(id);
                    }
                }
            }
        }
        if self.live.has_pending_read() {
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
        let modal_open = self.upload_dialog.is_some();
        if !modal_open && !self.feedback_panel.sending() && self.page != Page::Portflow {
            let at_fit = self.preview.as_ref().is_none_or(|preview| {
                preview.zoom <= 1.0
                    && !matches!(preview.document, Some(live::PreviewDocument::Sheets(_)))
            });
            let back = ctx.input(|input| self.back_swipe.update(input, at_fit));
            if back {
                let page = match self.page {
                    Page::Connect | Page::Updates => Page::Preferences,
                    _ => Page::Portflow,
                };
                let _ = self.apply(Action::Page(page), ctx);
            }
        } else {
            self.back_swipe.distance = 0.0;
        }

        let focus_search = !modal_open && !self.feedback_panel.sending() && search_shortcut(ctx);
        if focus_search && self.page != Page::Portflow {
            let _ = self.apply(Action::Page(Page::Portflow), ctx);
        }
        self.update_feedback();
        let mut action = None;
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
                    self.toolbar(ui, &mut action, focus_search);
                    if let Some((message, error)) = &self.message {
                        ui.label(RichText::new(message).color(if *error {
                            ERROR
                        } else {
                            SUCCESS
                        }));
                    }
                    ui.add_space(12.0);
                    if self.page == Page::EvidencePreview {
                        self.content(ui, &mut action);
                    } else {
                        egui::ScrollArea::vertical()
                            .id_salt(("main", self.page_key()))
                            .show(ui, |ui| {
                                ui.set_max_width(ui.available_width().min(1100.0));
                                self.content(ui, &mut action);
                            });
                    }
                });
            });
        if let Some(action) = action
            && let Err(error) = self.apply(action, ctx)
        {
            self.message = Some((format!("{error:#}"), true));
        }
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
            Page::EvidencePreview => "evidence".into(),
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
        if nav_button(
            ui,
            "Portfolio",
            matches!(self.page, Page::Portflow | Page::EvidencePreview),
        ) {
            *action = Some(Action::Page(Page::Portflow));
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, action: &mut Option<Action>, focus_search: bool) {
        if self.page == Page::EvidencePreview {
            return;
        }
        ui.horizontal(|ui| {
            if self.page == Page::Portflow && self.live.connected() {
                self.collection_dropdown(ui, action);
            }
            if self.page == Page::Portflow {
                let width = ui.available_width().clamp(50.0, 380.0);
                let search = ui.add(
                    egui::TextEdit::singleline(&mut self.search)
                        .desired_width(width)
                        .margin(egui::Margin::symmetric(10, 7))
                        .hint_text("Filter evidence")
                        .id_salt("search"),
                );
                if focus_search {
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
        if self.page.is_preferences() {
            self.settings_navigation(ui, action);
        }
        match self.page {
            Page::Preferences => self.preferences(ui, action),
            Page::Portflow => self.portflow(ui, action),
            Page::Connect => self.connection(ui, action),
            Page::Updates => self.updates(ui, action),
            Page::EvidencePreview => self.evidence_preview_page(ui, action),
        }
    }
}

impl Page {
    fn is_preferences(self) -> bool {
        matches!(self, Self::Preferences | Self::Connect | Self::Updates)
    }
}

fn search_shortcut(ctx: &egui::Context) -> bool {
    let typing = text_edit_focused(ctx);
    ctx.input_mut(|input| {
        let slash = !typing && input.consume_key(egui::Modifiers::NONE, egui::Key::Slash);
        if slash {
            input
                .events
                .retain(|event| !matches!(event, egui::Event::Text(text) if text == "/"));
        }
        slash || input.consume_key(egui::Modifiers::COMMAND, egui::Key::K)
    })
}

fn text_edit_focused(ctx: &egui::Context) -> bool {
    ctx.memory(|memory| memory.focused())
        .is_some_and(|id| egui::TextEdit::load_state(ctx, id).is_some())
}

fn text_field(ui: &mut Ui, label: &str, field: &mut String) {
    let label = ui.label(label);
    ui.add(egui::TextEdit::singleline(field).desired_width(f32::INFINITY))
        .labelled_by(label.id);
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

fn empty(ui: &mut Ui, description: &str) {
    card(ui, SURFACE, |ui| muted(ui, description));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn back_swipe_accumulates_horizontal_travel_and_preserves_panning() {
        let ctx = egui::Context::default();
        let mut swipe = BackSwipe::default();
        let mut frame = |time, delta, enabled| {
            let input = egui::RawInput {
                time: Some(time),
                events: vec![egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            };
            let mut back = false;
            let _ = ctx.run(input, |ctx| {
                back = ctx.input(|input| swipe.update(input, enabled))
            });
            back
        };

        assert!(!frame(1.0, egui::vec2(50.0, 3.0), true));
        assert!(frame(1.1, egui::vec2(45.0, 0.0), true));
        assert!(!frame(1.2, egui::vec2(105.0, 80.0), true));
        assert!(!frame(1.3, egui::vec2(105.0, 0.0), false));
        assert!(!frame(1.4, egui::vec2(50.0, 0.0), true));
        assert!(!frame(1.8, egui::vec2(50.0, 0.0), true));
    }
}
