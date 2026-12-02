use std::collections::{BTreeMap, BTreeSet, VecDeque};

use eframe::egui;
use egui_phosphor::regular::{ARROW_CLOCKWISE, CHAT_CIRCLE, PAPER_PLANE_TILT, X};
use uuid::Uuid;

use super::{
    ACCENT, App, ERROR, LINE, MUTED, SUCCESS, SURFACE, display, editorial, muted, primary,
};
use crate::live::{
    self, FeedbackCommand, FeedbackEntry, FeedbackError, FeedbackResult, FeedbackTarget,
};

#[derive(Default)]
pub(super) struct FeedbackPanel {
    pub collection_open: bool,
    context: Option<(String, FeedbackTarget)>,
    entries: Option<Vec<FeedbackEntry>>,
    replies: BTreeMap<String, Vec<FeedbackEntry>>,
    reply_queue: VecDeque<String>,
    queued_replies: BTreeSet<String>,
    pending: Option<(Uuid, Operation)>,
    draft: Option<Draft>,
    notice: Option<(String, bool)>,
}

#[derive(Default)]
struct Draft {
    recipients: Option<Vec<(u64, String)>>,
    selected: Vec<u64>,
    question: String,
    unconfirmed: bool,
}

enum Operation {
    Read,
    Replies(String),
    Recipients,
    Send,
}

impl FeedbackPanel {
    pub fn sending(&self) -> bool {
        matches!(self.pending, Some((_, Operation::Send)))
    }

    fn perform(&mut self, live: &mut live::Connection, command: FeedbackCommand) {
        let Some((_, target)) = &self.context else {
            return;
        };
        let operation = match &command {
            FeedbackCommand::Read => Operation::Read,
            FeedbackCommand::Replies(id) => Operation::Replies(id.clone()),
            FeedbackCommand::Recipients => Operation::Recipients,
            FeedbackCommand::Send { .. } => Operation::Send,
        };
        match live.load_feedback(target.clone(), command) {
            Ok(ticket) => self.pending = Some((ticket, operation)),
            Err(error) => self.notice = Some((error.to_string(), true)),
        }
    }

    fn update(&mut self, live: &mut live::Connection, context: Option<(String, FeedbackTarget)>) {
        if self.context != context {
            self.context = context;
            self.pending = None;
            self.entries = None;
            self.replies.clear();
            self.reply_queue.clear();
            self.queued_replies.clear();
            self.draft = None;
            self.notice = None;
            self.perform(live, FeedbackCommand::Read);
        }

        let Some((ticket, result)) = live.feedback.take() else {
            return;
        };
        if !self
            .pending
            .as_ref()
            .is_some_and(|(active, _)| ticket == *active)
        {
            return;
        }
        let (_, operation) = self.pending.take().unwrap();
        match (operation, result) {
            (Operation::Read, Ok(FeedbackResult::Entries(entries))) => {
                self.replies.clear();
                self.reply_queue.clear();
                self.queued_replies.clear();
                self.queue_replies(&entries);
                self.entries = Some(entries);
            }
            (Operation::Replies(id), Ok(FeedbackResult::Entries(entries))) => {
                self.queue_replies(&entries);
                self.replies.insert(id, entries);
            }
            (Operation::Recipients, Ok(FeedbackResult::Recipients(mut recipients))) => {
                if let Some(draft) = &mut self.draft {
                    recipients.sort_unstable_by_key(|(id, _)| *id);
                    recipients.dedup_by_key(|(id, _)| *id);
                    recipients.sort_by_cached_key(|(_, name)| name.to_lowercase());
                    draft.recipients = Some(recipients);
                }
            }
            (Operation::Send, Ok(FeedbackResult::Sent)) => {
                self.draft = None;
                self.notice = Some(("Feedback request sent.".into(), false));
                self.perform(live, FeedbackCommand::Read);
            }
            (_, Err(error)) => {
                if let (FeedbackError::Unconfirmed, Some(draft)) = (error, &mut self.draft) {
                    draft.unconfirmed = true;
                }
                self.notice = Some((error.message().into(), true));
            }
            _ => {}
        }
        if self.pending.is_none()
            && let Some(id) = self.reply_queue.pop_front()
        {
            self.perform(live, FeedbackCommand::Replies(id));
        }
    }

    fn queue_replies(&mut self, entries: &[FeedbackEntry]) {
        for entry in entries {
            if entry.replies > 0 && self.queued_replies.insert(entry.id.clone()) {
                self.reply_queue.push_back(entry.id.clone());
            }
        }
    }
}

impl App {
    pub(super) fn restore_feedback_panel(&mut self) {
        self.feedback_panel.collection_open = self
            .feedback_panel_path()
            .and_then(|path| super::read_limited(&path, 32).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or(false);
    }

    fn feedback_panel_path(&self) -> Option<std::path::PathBuf> {
        self.data_dir
            .as_deref()
            .map(|p| p.join("collection-feedback-open.json"))
    }

    pub(super) fn set_feedback_panel_open(&mut self, open: bool) {
        self.feedback_panel.collection_open = open;
        if let Some(path) = self.feedback_panel_path() {
            let _ = super::write_atomic(&path, if open { b"true" } else { b"false" });
        }
    }

    pub(super) fn update_feedback(&mut self) {
        let context = self
            .live
            .feedback_available()
            .then(|| {
                let key = self.live.thumbnail_scope()?;
                let target = match self.page {
                    super::Page::EvidencePreview => {
                        FeedbackTarget::Evidence(self.preview.as_ref()?.evidence.clone())
                    }
                    super::Page::Portflow if self.feedback_panel.collection_open => {
                        FeedbackTarget::Collection(self.selected_collection.clone()?)
                    }
                    _ => return None,
                };
                Some((key, target))
            })
            .flatten();
        self.feedback_panel.update(&mut self.live, context);
    }

    pub(super) fn show_feedback_panel(&mut self, ctx: &egui::Context, enabled: bool) {
        let evidence = self.page == super::Page::EvidencePreview;
        if !self.live.connected()
            || !(evidence
                || self.page == super::Page::Portflow && self.feedback_panel.collection_open)
        {
            return;
        }
        let window_width = ctx.screen_rect().width();
        let panel_width = (window_width * 0.30).clamp(240.0, 360.0);
        let mut close = false;
        let panel = if evidence {
            egui::SidePanel::right("evidence feedback")
                .default_width(panel_width)
                .width_range(220.0..=(window_width - 465.0).max(220.0))
                .resizable(true)
        } else {
            egui::SidePanel::right("collection feedback")
                .exact_width(panel_width)
                .resizable(false)
        };
        panel
            .frame(
                egui::Frame::new()
                    .fill(SURFACE)
                    .stroke(egui::Stroke::new(1.0_f32, LINE))
                    .inner_margin(egui::Margin::symmetric(16, 20)),
            )
            .show(ctx, |ui| {
                ui.add_enabled_ui(enabled, |ui| {
                    if evidence {
                        ui.label(editorial("Evidence feedback", 30.0));
                    } else {
                        ui.horizontal(|ui| {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    close = ui
                                        .add_enabled(
                                            !self.feedback_panel.sending(),
                                            egui::Button::new(X),
                                        )
                                        .on_hover_text("Close feedback")
                                        .clicked();
                                    ui.add(
                                        egui::Label::new(editorial("Collection feedback", 30.0))
                                            .truncate(),
                                    );
                                },
                            );
                        });
                        if let Some(collection) =
                            self.live.portfolio.collection_records().into_iter().find(
                                |collection| {
                                    Some(&collection.id) == self.selected_collection.as_ref()
                                },
                            )
                        {
                            muted(ui, &collection.title);
                        }
                    }
                    ui.separator();
                    self.feedback_panel.show(ui, &mut self.live);
                });
            });
        if close {
            self.set_feedback_panel_open(false);
            ctx.request_repaint();
        }
    }
}

impl FeedbackPanel {
    fn show(&mut self, ui: &mut egui::Ui, live: &mut live::Connection) {
        if !live.feedback_available() {
            muted(ui, "Connect directly to Portflow to view feedback.");
            return;
        }
        let mut command = None;
        let panel = self;
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(panel.pending.is_none(), egui::Button::new(ARROW_CLOCKWISE))
                .on_hover_text("Refresh feedback")
                .clicked()
            {
                panel.notice = None;
                command = Some(FeedbackCommand::Read);
            }
            if panel.draft.is_none()
                && ui
                    .add_enabled_ui(panel.pending.is_none() && panel.context.is_some(), |ui| {
                        primary(ui, &format!("{CHAT_CIRCLE}  Ask for feedback")).clicked()
                    })
                    .inner
            {
                panel.draft = Some(Draft::default());
                panel.notice = None;
                command = Some(FeedbackCommand::Recipients);
            }
            if panel.pending.is_some() {
                ui.spinner();
            }
        });
        if let Some((notice, error)) = &panel.notice {
            ui.label(egui::RichText::new(notice).color(if *error { ERROR } else { SUCCESS }));
        }

        let sending = panel.sending();
        let busy = panel.pending.is_some();
        egui::ScrollArea::vertical()
            .id_salt((
                "feedback content",
                panel.context.as_ref().map(|(_, target)| match target {
                    FeedbackTarget::Evidence(id) | FeedbackTarget::Collection(id) => id,
                }),
            ))
            .show(ui, |ui| {
                if let Some(draft) = panel.draft.as_mut() {
                    composer(ui, draft, busy, sending, &mut command);
                    if ui
                        .add_enabled(!sending, egui::Button::new("Cancel request"))
                        .clicked()
                    {
                        panel.draft = None;
                        panel.notice = None;
                    }
                    ui.separator();
                }
                if let Some(entries) = &panel.entries {
                    if entries.is_empty() {
                        muted(ui, "No feedback yet.");
                    }
                    for entry in entries {
                        ui.push_id(&entry.id, |ui| {
                            feedback_thread(ui, entry, &panel.replies, 0);
                            ui.separator();
                        });
                    }
                }
            });
        if let Some(command) = command {
            panel.perform(live, command);
        }
    }
}

fn feedback_thread(
    ui: &mut egui::Ui,
    entry: &FeedbackEntry,
    replies: &BTreeMap<String, Vec<FeedbackEntry>>,
    depth: usize,
) {
    feedback_entry(ui, entry);
    if depth < 8
        && let Some(children) = replies.get(&entry.id)
    {
        for child in children {
            ui.indent(&child.id, |ui| {
                feedback_thread(ui, child, replies, depth + 1)
            });
        }
    }
}

fn composer(
    ui: &mut egui::Ui,
    draft: &mut Draft,
    busy: bool,
    sending: bool,
    command: &mut Option<FeedbackCommand>,
) {
    ui.label(display("Recipients", 16.0));
    match &draft.recipients {
        Some(people) if people.is_empty() => muted(ui, "No people have access to this item yet."),
        Some(people) => {
            egui::ScrollArea::vertical()
                .id_salt("feedback recipients")
                .max_height(105.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let width = ui.available_width();
                    ui.set_min_width(width);
                    for (id, name) in people {
                        let mut checked = draft.selected.contains(id);
                        if ui
                            .add_enabled_ui(!sending, |ui| {
                                ui.with_layout(
                                    egui::Layout::top_down_justified(egui::Align::Min),
                                    |ui| ui.checkbox(&mut checked, name),
                                )
                                .inner
                            })
                            .inner
                            .changed()
                        {
                            if checked {
                                draft.selected.push(*id);
                            } else {
                                draft.selected.retain(|person| person != id);
                            }
                        }
                    }
                });
            ui.label(display("What would you like feedback on?", 16.0));
            ui.add_enabled(
                !sending,
                egui::TextEdit::multiline(&mut draft.question)
                    .desired_rows(4)
                    .desired_width(f32::INFINITY)
                    .char_limit(10_000),
            );
            let can_send = !busy
                && !draft.unconfirmed
                && !draft.selected.is_empty()
                && !draft.question.trim().is_empty();
            if ui
                .add_enabled_ui(can_send, |ui| {
                    primary(ui, &format!("{PAPER_PLANE_TILT}  Send request")).clicked()
                })
                .inner
            {
                *command = Some(FeedbackCommand::Send {
                    people: draft.selected.clone(),
                    question: draft.question.clone(),
                });
            }
        }
        None if busy => muted(ui, "Loading people with access…"),
        None => {
            if ui.button("Retry loading recipients").clicked() {
                *command = Some(FeedbackCommand::Recipients);
            }
        }
    }
}

fn feedback_entry(ui: &mut egui::Ui, entry: &FeedbackEntry) {
    ui.horizontal_wrapped(|ui| {
        ui.label(display(&entry.author, 16.0));
        if !entry.date.is_empty() {
            ui.label(egui::RichText::new(&entry.date).color(MUTED).size(12.0));
        }
    });
    if entry.request {
        ui.label(egui::RichText::new("Feedback request").color(ACCENT));
        if !entry.recipients.is_empty() {
            muted(ui, format!("To {}", entry.recipients.join(", ")));
        }
    }
    if entry.hidden {
        muted(ui, "Hidden in Portflow");
    } else {
        for block in super::evidence_html::rich_html(&entry.text) {
            ui.add(egui::Label::new(block).wrap().selectable(true));
        }
    }
}
