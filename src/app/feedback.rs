use std::{collections::BTreeMap, path::Path};

use eframe::egui;
use egui_phosphor::regular::{ARROW_CLOCKWISE, ARROW_LEFT, CHAT_CIRCLE, PAPER_PLANE_TILT, X};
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
    pub evidence: Option<(String, String)>,
    context: Option<(String, FeedbackTarget)>,
    entries: Option<Vec<FeedbackEntry>>,
    replies: BTreeMap<String, Vec<FeedbackEntry>>,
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
                self.entries = Some(entries);
                self.replies.clear();
            }
            (Operation::Replies(id), Ok(FeedbackResult::Entries(entries))) => {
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
        self.path
            .as_deref()
            .and_then(Path::parent)
            .map(|p| p.join("collection-feedback-open.json"))
    }

    pub(super) fn set_feedback_panel_open(&mut self, open: bool) {
        self.feedback_panel.collection_open = open;
        self.feedback_panel.evidence = None;
        if let Some(path) = self.feedback_panel_path() {
            let _ = super::write_atomic(&path, if open { b"true" } else { b"false" });
        }
    }

    pub(super) fn update_feedback(&mut self) {
        let context = (self.page == super::Page::Portflow && self.live.feedback_available())
            .then(|| {
                let key = self.live.thumbnail_scope()?;
                let collection = self.selected_collection.as_ref()?;
                let target = if let Some((id, _)) = &self.feedback_panel.evidence {
                    FeedbackTarget::Evidence(id.clone())
                } else if self.feedback_panel.collection_open {
                    FeedbackTarget::Collection(collection.clone())
                } else {
                    return None;
                };
                Some((key, target))
            })
            .flatten();
        self.feedback_panel.update(&mut self.live, context);
    }

    pub(super) fn show_feedback_panel(&mut self, ctx: &egui::Context, enabled: bool) {
        if self.page != super::Page::Portflow
            || !self.live.connected()
            || !(self.feedback_panel.collection_open || self.feedback_panel.evidence.is_some())
        {
            return;
        }
        let panel_width = (ctx.screen_rect().width() * 0.30).clamp(240.0, 360.0);
        let mut close = false;
        let mut back = false;
        let mut command = None;
        let panel = &mut self.feedback_panel;
        egui::SidePanel::right("portflow feedback")
            .exact_width(panel_width)
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(SURFACE)
                    .stroke(egui::Stroke::new(1.0_f32, LINE))
                    .inner_margin(egui::Margin::symmetric(16, 20)),
            )
            .show(ctx, |ui| {
                ui.add_enabled_ui(enabled, |ui| {
                    ui.horizontal(|ui| {
                        if panel.evidence.is_some() {
                            back = ui
                                .add_enabled(!panel.sending(), egui::Button::new(ARROW_LEFT))
                                .on_hover_text("Collection feedback")
                                .clicked();
                        }
                        let title = if panel.evidence.is_some() {
                            "Evidence feedback"
                        } else {
                            "Collection feedback"
                        };
                        ui.add(egui::Label::new(editorial(title, 30.0)).truncate());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            close = ui
                                .add_enabled(!panel.sending(), egui::Button::new(X))
                                .on_hover_text("Close feedback")
                                .clicked();
                        });
                    });
                    if let Some((_, title)) = &panel.evidence {
                        muted(ui, title);
                    } else if let Some(collection) = self
                        .live
                        .portfolio
                        .collection_records()
                        .into_iter()
                        .find(|collection| {
                            Some(&collection.id) == self.selected_collection.as_ref()
                        })
                    {
                        muted(ui, &collection.title);
                    }
                    ui.separator();
                    if !self.live.feedback_available() {
                        muted(ui, "Connect directly to Portflow to view feedback.");
                        return;
                    }

                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(
                                panel.pending.is_none(),
                                egui::Button::new(ARROW_CLOCKWISE),
                            )
                            .on_hover_text("Refresh feedback")
                            .clicked()
                        {
                            panel.notice = None;
                            command = Some(FeedbackCommand::Read);
                        }
                        if panel.draft.is_none()
                            && ui
                                .add_enabled_ui(
                                    panel.pending.is_none() && panel.context.is_some(),
                                    |ui| {
                                        primary(ui, &format!("{CHAT_CIRCLE}  Ask for feedback"))
                                            .clicked()
                                    },
                                )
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
                        ui.label(egui::RichText::new(notice).color(if *error {
                            ERROR
                        } else {
                            SUCCESS
                        }));
                    }

                    let sending = panel.sending();
                    let busy = panel.pending.is_some();
                    egui::ScrollArea::vertical()
                        .id_salt((
                            "feedback content",
                            self.selected_collection.as_deref(),
                            panel.evidence.as_ref().map(|(id, _)| id),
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
                                        feedback_entry(ui, entry);
                                        if let Some(replies) = panel.replies.get(&entry.id) {
                                            ui.indent("feedback replies", |ui| {
                                                if replies.is_empty() {
                                                    muted(ui, "No replies yet.");
                                                }
                                                for reply in replies {
                                                    feedback_entry(ui, reply);
                                                }
                                            });
                                        } else if entry.replies > 0
                                            && ui
                                                .add_enabled(
                                                    !busy,
                                                    egui::Button::new(format!(
                                                        "View replies ({})",
                                                        entry.replies
                                                    )),
                                                )
                                                .clicked()
                                        {
                                            command =
                                                Some(FeedbackCommand::Replies(entry.id.clone()));
                                        }
                                        ui.separator();
                                    });
                                }
                            }
                        });
                });
            });
        if close {
            self.set_feedback_panel_open(false);
            ctx.request_repaint();
        } else if back {
            self.set_feedback_panel_open(true);
            ctx.request_repaint();
        } else if let Some(command) = command {
            panel.perform(&mut self.live, command);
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
                .show(ui, |ui| {
                    for (id, name) in people {
                        let mut checked = draft.selected.contains(id);
                        if ui
                            .add_enabled(!sending, egui::Checkbox::new(&mut checked, name))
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
