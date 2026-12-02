use eframe::egui::{self, Align, Layout};

use super::*;

impl App {
    pub(super) fn copy_pairing(&mut self, ctx: &egui::Context) -> Result<()> {
        let address = self.live.address().context("Start a connection first")?;
        ctx.copy_text(address.to_owned());
        self.message = Some(("Pairing address copied.".into(), false));
        Ok(())
    }

    fn sign_in_cover(&self, ui: &mut Ui, action: &mut Option<Action>) {
        let visual = |ui: &mut Ui| {
            if let Some(cover) = &self.cover {
                let width = ui.available_width();
                let height = (width * 0.63).clamp(170.0, 269.0);
                let ratio = width / height;
                let image_ratio = cover.size_vec2().x / cover.size_vec2().y;
                let (x, y) = if ratio < image_ratio {
                    (ratio / image_ratio, 1.0)
                } else {
                    (1.0, image_ratio / ratio)
                };
                let uv = egui::Rect::from_center_size(egui::pos2(0.5, 0.5), egui::vec2(x, y));
                ui.add(
                    egui::Image::from_texture(cover)
                        .fit_to_exact_size(egui::vec2(width, height))
                        .maintain_aspect_ratio(false)
                        .uv(uv)
                        .corner_radius(10),
                );
            }
        };
        let introduction = |ui: &mut Ui, action: &mut Option<Action>| {
            ui.add_space(12.0);
            let font_size = if ui.available_width() >= 380.0 {
                85.0
            } else {
                67.0
            };
            ui.label(editorial("Your portfolio", font_size));
            ui.label(
                RichText::new("Your Portflow collections and evidence for Open-ICT.")
                    .size(17.0)
                    .color(MUTED),
            );
            ui.add_space(15.0);
            ui.horizontal_wrapped(|ui| {
                if self.managed_started.is_some() {
                    trigger(ui.button("Sign-in in progress"), action, || {
                        Action::Page(Page::Connect)
                    });
                } else {
                    trigger(primary(ui, "Sign in with HU  →"), action, || {
                        Action::SignInWithBrowserTab
                    });
                    trigger(ui.button("Connection options"), action, || {
                        Action::Page(Page::Connect)
                    });
                }
            });
        };
        ui.add_space(11.0);
        split(ui, 0.52, |ui| introduction(ui, action), visual);
    }

    pub(super) fn collection_dropdown(&self, ui: &mut Ui, action: &mut Option<Action>) {
        use egui_phosphor::regular::FOLDER;
        let entries = self.live.portfolio.collection_records();
        let name = entries
            .iter()
            .find(|entry| Some(&entry.id) == self.selected_collection.as_ref())
            .or_else(|| entries.first())
            .map_or("Collections", |entry| entry.title.as_str());
        egui::ComboBox::from_id_salt("portfolio collection")
            .width((ui.available_width() * 0.30).clamp(120.0, 245.0))
            .selected_text(format!("{FOLDER}  {name}"))
            .truncate()
            .show_ui(ui, |ui| {
                for entry in entries {
                    trigger(
                        ui.selectable_label(
                            Some(&entry.id) == self.selected_collection.as_ref(),
                            &entry.title,
                        ),
                        action,
                        || Action::SelectCollection(entry.id.clone()),
                    );
                }
            });
    }

    pub(super) fn portflow(&mut self, ui: &mut Ui, action: &mut Option<Action>) {
        if !self.live.connected() {
            self.sign_in_cover(ui, action);
            return;
        }
        let portfolio = &self.live.portfolio;
        let entries = portfolio.collection_records();
        let Some(selected) = entries
            .iter()
            .find(|entry| Some(&entry.id) == self.selected_collection.as_ref())
            .or_else(|| entries.first())
            .copied()
        else {
            empty(
                ui,
                if portfolio.loaded_collections {
                    "Portflow returned no collections."
                } else {
                    "Loading Portflow collections…"
                },
            );
            return;
        };
        let query = self.search.trim().to_lowercase();
        let matches = |value: &str| value.to_lowercase().contains(&query);
        let mut details = |ui: &mut Ui, current_action: &mut Option<Action>| {
            card(ui, SURFACE, |ui| {
                use egui_phosphor::regular::{ARROW_CLOCKWISE, CHAT_CIRCLE, UPLOAD_SIMPLE};
                let evidence = portfolio.evidence.get(&selected.id);
                ui.horizontal_wrapped(|ui| {
                    ui.label(editorial(&selected.title, 38.0));
                    trigger(
                        ui.add_enabled(
                            !self.live.media_busy() && self.live.media_available(),
                            egui::Button::new(format!("{UPLOAD_SIMPLE}  Upload evidence"))
                                .fill(LIME),
                        ),
                        current_action,
                        || Action::PickUpload(selected.id.clone()),
                    );
                    trigger(
                        ui.add_enabled(
                            !self.live.media_busy() && !self.live.loading_evidence(&selected.id),
                            egui::Button::new(format!("{ARROW_CLOCKWISE}  Refresh")),
                        ),
                        current_action,
                        || Action::LoadEvidence(selected.id.clone()),
                    );
                    trigger(
                        ui.selectable_label(
                            self.feedback_panel.collection_open,
                            format!("{CHAT_CIRCLE}  Collection feedback"),
                        ),
                        current_action,
                        || Action::CollectionFeedback,
                    );
                });
                if self.live.media_busy() && self.preview.is_none()
                    || self.live.loading_evidence(&selected.id)
                {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        muted(ui, "Working in Portflow…");
                    });
                }
                if let Some((id, reason)) = &self.live.failed_evidence
                    && id == &selected.id
                {
                    ui.label(RichText::new(reason.message()).color(ERROR));
                }
                if let Some(list) = evidence {
                    if list.partial {
                        muted(ui, "Showing a partial list from Portflow.");
                    } else if list.entries.is_empty() {
                        muted(ui, "This collection has no evidence.");
                    } else {
                        muted(ui, format!("{} evidence items", list.entries.len()));
                    }
                    egui::ComboBox::from_id_salt("evidence sort")
                        .selected_text(match self.evidence_sort {
                            EvidenceSort::Portflow => "Portflow order",
                            EvidenceSort::Newest => "Newest version first",
                            EvidenceSort::Oldest => "Oldest version first",
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.evidence_sort,
                                EvidenceSort::Portflow,
                                "Portflow order",
                            );
                            ui.selectable_value(
                                &mut self.evidence_sort,
                                EvidenceSort::Newest,
                                "Newest version first",
                            );
                            ui.selectable_value(
                                &mut self.evidence_sort,
                                EvidenceSort::Oldest,
                                "Oldest version first",
                            );
                        });
                    let mut entries: Vec<_> = list.entries.iter().collect();
                    if self.evidence_sort != EvidenceSort::Portflow {
                        entries.sort_by(|first, second| {
                            match (first.latest_version_at, second.latest_version_at) {
                                (Some(a), Some(b))
                                    if self.evidence_sort == EvidenceSort::Newest =>
                                {
                                    b.cmp(&a)
                                }
                                (Some(a), Some(b)) => a.cmp(&b),
                                (Some(_), None) => std::cmp::Ordering::Less,
                                (None, Some(_)) => std::cmp::Ordering::Greater,
                                (None, None) => std::cmp::Ordering::Equal,
                            }
                        });
                    }
                    let collection_matches = matches(&selected.title);
                    let mut checking_goals = false;
                    let mut found = false;
                    for item in entries {
                        let found_in_metadata =
                            collection_matches || matches(&item.title) || matches(&item.format);
                        if !found_in_metadata {
                            checking_goals |= self.linked_goals.load(&self.live, item);
                            if !self
                                .linked_goals
                                .names(item)
                                .is_some_and(|goals| goals.iter().any(|name| matches(name)))
                            {
                                continue;
                            }
                        }
                        found = true;
                        ui.push_id(&item.id, |ui| {
                            let enabled = !self.live.media_busy() && self.live.media_available();
                            let sense = if enabled {
                                egui::Sense::click()
                            } else {
                                egui::Sense::hover()
                            };
                            let response = ui
                                .scope_builder(egui::UiBuilder::new().sense(sense), |ui| {
                                    Frame::new()
                                        .fill(PAPER)
                                        .stroke(Stroke::new(1.0_f32, LINE))
                                        .corner_radius(6)
                                        .inner_margin(Margin::symmetric(10, 7))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.horizontal(|ui| {
                                                self.thumbnails.show(ui, &self.live, item);
                                                ui.vertical(|ui| {
                                                    ui.add(
                                                        egui::Label::new(display(
                                                            &item.title,
                                                            16.0,
                                                        ))
                                                        .truncate(),
                                                    )
                                                    .on_hover_text(&item.title);
                                                    if let Some(date) = item
                                                        .latest_version_at
                                                        .and_then(|timestamp| {
                                                            chrono::DateTime::from_timestamp(
                                                                timestamp, 0,
                                                            )
                                                        })
                                                    {
                                                        ui.label(
                                                            RichText::new(
                                                                date.with_timezone(&chrono::Local)
                                                                    .format("%d %b %Y")
                                                                    .to_string(),
                                                            )
                                                            .color(MUTED)
                                                            .size(12.0),
                                                        );
                                                    }
                                                    self.linked_goals.show(ui, &self.live, item);
                                                });
                                            });
                                        });
                                })
                                .response;
                            if enabled {
                                let response =
                                    response.on_hover_cursor(egui::CursorIcon::PointingHand);
                                response.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::WidgetType::Button,
                                        true,
                                        &item.title,
                                    )
                                });
                                if response.contains_pointer() || response.has_focus() {
                                    ui.painter().rect_stroke(
                                        response.rect,
                                        6,
                                        Stroke::new(1.0_f32, ACCENT),
                                        egui::StrokeKind::Inside,
                                    );
                                }
                                trigger(response, current_action, || {
                                    Action::PreviewEvidence(selected.id.clone(), item.id.clone())
                                });
                            }
                        });
                    }
                    if checking_goals {
                        muted(ui, "Checking linked goals…");
                    } else if !found && !list.entries.is_empty() {
                        muted(ui, "No evidence matches your filter.");
                    }
                }
            });
        };

        details(ui, action);
    }

    pub(super) fn connection(&self, ui: &mut Ui, action: &mut Option<Action>) {
        title(ui, "HU connection");
        muted(ui, "Sign in to open your HU Portflow workspace.");
        ui.add_space(14.0);
        card(ui, SOFT, |ui| {
            if let Some(name) = self
                .live
                .portfolio
                .profile
                .as_ref()
                .filter(|_| self.live.connected())
            {
                let heading = if name.is_empty() {
                    "Portflow connected".to_owned()
                } else {
                    format!("Connected as {name}")
                };
                ui.label(editorial(heading, 34.0));
                ui.horizontal_wrapped(|ui| {
                    trigger(primary(ui, "Open portfolio"), action, || {
                        Action::Page(Page::Portflow)
                    });
                    if self.live.can_show_browser() {
                        trigger(ui.button("Show Portflow browser  ↗"), action, || {
                            Action::ShowBrowser
                        });
                    }
                    trigger(ui.button("Disconnect"), action, || Action::Disconnect);
                });
            } else if self.managed_started.is_some() {
                let handoff = self.live.handoff_in_progress();
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(editorial(
                        if handoff {
                            "Opening Portflow"
                        } else {
                            "Finish signing in"
                        },
                        34.0,
                    ));
                });
                muted(
                    ui,
                    if handoff {
                        "Moving your Portflow session into HavenGolf."
                    } else {
                        "Complete HU sign-in in your browser."
                    },
                );
                trigger(ui.button("Cancel sign-in"), action, || Action::Disconnect);
            } else {
                ui.label(editorial("Sign in with HU", 34.0));
                muted(
                    ui,
                    "The dedicated sign-in tab closes when the desktop session is ready.",
                );
                ui.horizontal_wrapped(|ui| {
                    trigger(primary(ui, "Open sign-in window  ↗"), action, || {
                        Action::SignInWithBrowserTab
                    });
                    trigger(ui.button("Try windowless connection"), action, || {
                        Action::ManagedSignIn
                    });
                });
            }
        });
        if self.live.connection_diagnostics().is_some() {
            trigger(ui.button("Copy connection diagnostics"), action, || {
                Action::CopyConnectionDiagnostics
            });
        }
        if self.live.connected() {
            return;
        }
        if self.live.needs_companion_update {
            ui.label(RichText::new("Load the companion included with this HavenGolf version in your browser, then pair again.").color(ERROR));
        }

        ui.add_space(16.0);
        egui::CollapsingHeader::new(display("Use an existing browser", 16.0))
            .open(self.manual_setup.then_some(true))
            .show(ui, |ui| {
                muted(ui, "Load the bundled HavenGolf Browser Companion folder using Developer mode in Brave, Chrome, or Edge.");
                trigger(ui.button("Save companion folder"), action, || Action::ExportCompanion);
                if let Some(path) = &self.companion_path {
                    ui.add(egui::Label::new(RichText::new(path.display().to_string()).color(MUTED)).selectable(true));
                }
                ui.add_space(6.0);
                muted(ui, "Start pairing, then paste the copied address in the companion on your signed-in HU Portflow tab.");
                ui.horizontal_wrapped(|ui| {
                    if self.managed_started.is_none() && self.live.address().is_some() {
                        trigger(ui.button("Copy pairing address"), action, || Action::CopyPairing);
                        trigger(ui.button("Cancel pairing"), action, || Action::Disconnect);
                    } else {
                        trigger(ui.button("Start pairing"), action, || Action::StartPairing);
                    }
                    trigger(ui.button("Open HU Portflow  ↗"), action, || Action::OpenLink(CANVAS.into()));
                });
            });
    }
}

fn split(ui: &mut Ui, left_fraction: f32, left: impl FnOnce(&mut Ui), right: impl FnOnce(&mut Ui)) {
    if ui.available_width() >= 670.0 {
        ui.horizontal_top(|ui| {
            let width = ui.available_width() - ui.spacing().item_spacing.x;
            ui.allocate_ui_with_layout(
                egui::vec2(width * left_fraction, 0.0),
                Layout::top_down(Align::Min),
                left,
            );
            ui.allocate_ui_with_layout(
                egui::vec2(width * (1.0 - left_fraction), 0.0),
                Layout::top_down(Align::Min),
                right,
            );
        });
    } else {
        left(ui);
        ui.add_space(14.0);
        right(ui);
    }
}
