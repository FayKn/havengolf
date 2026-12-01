use eframe::egui::{self, Align, Layout};

use super::*;

impl Page {
    pub(super) fn is_live(self) -> bool {
        matches!(
            self,
            Self::Dashboard | Self::Portflow | Self::Connect | Self::Updates
        )
    }

    pub(super) fn searchable(self) -> bool {
        !matches!(self, Self::Connect | Self::Dashboard | Self::Updates)
    }
}

impl App {
    pub(super) fn copy_pairing(&mut self, ctx: &egui::Context) -> Result<()> {
        let address = self.live.address().context("Start a connection first")?;
        ctx.copy_text(address.to_owned());
        self.message = Some(("Pairing address copied.".into(), false));
        Ok(())
    }

    pub(super) fn dashboard(&self, ui: &mut Ui, action: &mut Option<Action>) {
        let connected = self.live.connected();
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
                if connected {
                    trigger(primary(ui, "Browse collections  →"), action, || {
                        Action::Page(Page::Portflow)
                    });
                } else if self.managed_started.is_some() {
                    trigger(ui.button("Sign-in in progress"), action, || {
                        Action::Page(Page::Connect)
                    });
                } else {
                    trigger(primary(ui, "Sign in with HU  →"), action, || {
                        Action::ManagedSignIn
                    });
                    trigger(ui.button("Connection options"), action, || {
                        Action::Page(Page::Connect)
                    });
                }
            });
        };
        ui.add_space(11.0);
        split(ui, 0.52, |ui| introduction(ui, action), visual);
        ui.add_space(29.0);

        let portfolio = &self.live.portfolio;
        card(ui, SURFACE, |ui| {
            panel_head(ui, "Collections", Page::Portflow, action);
            let collections = portfolio.collection_records();
            if collections.is_empty() {
                let message = if !connected {
                    "Sign in to see your Portflow collections."
                } else if portfolio.loaded_collections {
                    "Portflow returned no collections."
                } else {
                    "Waiting for collections. Open Portfolio in the connected browser if they don’t appear."
                };
                panel_empty(ui, message);
            } else {
                for collection in collections.iter().take(6) {
                    let detail =
                        portfolio
                            .evidence
                            .get(&collection.id)
                            .map_or_else(String::new, |list| {
                                if list.partial {
                                    format!("{} evidence items loaded", list.entries.len())
                                } else {
                                    format!("{} evidence items", list.entries.len())
                                }
                            });
                    dashboard_row(ui, &collection.title, &detail, action, || {
                        Some(Action::SelectCollection(collection.id.clone()))
                    });
                }
            }
        });
    }

    pub(super) fn portflow(&self, ui: &mut Ui, action: &mut Option<Action>) {
        header(
            ui,
            "Portfolio",
            "Collections and evidence loaded from your paired Portflow tab.",
        );
        if !self.live.connected() {
            self.connect_prompt(ui, action);
            return;
        }
        let portfolio = &self.live.portfolio;
        if let Some(name) = &portfolio.profile
            && !name.is_empty()
        {
            muted(ui, format!("Signed in as {name}"));
        }
        let entries = portfolio.collection_records();
        let entries = entries
            .into_iter()
            .filter(|collection| {
                self.matches(&[&collection.title])
                    || portfolio
                        .evidence
                        .get(&collection.id)
                        .is_some_and(|entries| {
                            entries
                                .entries
                                .iter()
                                .any(|entry| self.matches(&[&entry.title, &entry.format]))
                        })
            })
            .collect::<Vec<_>>();

        let Some(first) = entries.first() else {
            empty(
                ui,
                self.empty_result(if portfolio.loaded_collections {
                    "Portflow returned no collections."
                } else {
                    "Open Portfolio in the paired browser tab to load your collections."
                }),
            );
            return;
        };
        let selected = entries
            .iter()
            .find(|collection| Some(&collection.id) == self.selected_collection.as_ref())
            .copied()
            .unwrap_or(first);
        let collection_list = |ui: &mut Ui, current_action: &mut Option<Action>| {
            card(ui, SURFACE, |ui| {
                ui.label(editorial("Collections", 31.0));
                for collection in &entries {
                    let is_selected = collection.id == selected.id;
                    let response = ui.add(
                        egui::Button::new(&collection.title)
                            .fill(if is_selected { SOFT } else { SURFACE })
                            .stroke(Stroke::NONE)
                            .min_size(egui::vec2(ui.available_width(), 32.0))
                            .corner_radius(6)
                            .truncate(),
                    );
                    trigger(
                        response.on_hover_text(&collection.title),
                        current_action,
                        || Action::SelectCollection(collection.id.clone()),
                    );
                }
            });
        };
        let details = |ui: &mut Ui, current_action: &mut Option<Action>| {
            card(ui, SURFACE, |ui| {
                ui.label(editorial(&selected.title, 38.0));
                let evidence = portfolio.evidence.get(&selected.id);
                if self.live.loading_evidence(&selected.id) {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        muted(ui, "Loading evidence from Portflow…");
                    });
                } else {
                    let label = if evidence.is_some() {
                        "Refresh evidence"
                    } else if self
                        .live
                        .failed_evidence
                        .as_ref()
                        .is_some_and(|(id, _)| id == &selected.id)
                    {
                        "Retry evidence"
                    } else {
                        "Load evidence"
                    };
                    trigger(ui.button(label), current_action, || {
                        Action::LoadEvidence(selected.id.clone())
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
                    let collection_matches = self.matches(&[&selected.title]);
                    for item in list.entries.iter().filter(|item| {
                        collection_matches || self.matches(&[&item.title, &item.format])
                    }) {
                        ui.separator();
                        ui.label(display(&item.title, 16.0));
                        if !item.format.is_empty() {
                            muted(ui, &item.format);
                        }
                    }
                }
            });
        };

        if ui.available_width() >= 650.0 {
            ui.horizontal_top(|ui| {
                let width = ui.available_width();
                ui.allocate_ui_with_layout(
                    egui::vec2(width * 0.32, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| collection_list(ui, action),
                );
                ui.allocate_ui_with_layout(
                    egui::vec2((width * 0.68 - ui.spacing().item_spacing.x).max(0.0), 0.0),
                    Layout::top_down(Align::Min),
                    |ui| details(ui, action),
                );
            });
        } else {
            collection_list(ui, action);
            details(ui, action);
        }
    }

    pub(super) fn connection(&self, ui: &mut Ui, action: &mut Option<Action>) {
        title(ui, "HU connection");
        muted(ui, "Sign in to open your HU Portflow workspace.");
        ui.add_space(14.0);
        card(ui, SOFT, |ui| {
            if let Some(name) = &self.live.portfolio.profile {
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
                    trigger(ui.button("Disconnect"), action, || Action::Disconnect);
                });
            } else if self.managed_started.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(editorial("Finish signing in", 34.0));
                });
                muted(
                    ui,
                    "Complete HU sign-in in the browser window. HavenGolf opens your portfolio when Portflow is ready.",
                );
                trigger(ui.button("Cancel sign-in"), action, || Action::Disconnect);
            } else {
                ui.label(editorial("Sign in with HU", 34.0));
                muted(
                    ui,
                    "Opens a dedicated Brave or Chromium window. Return here after signing in.",
                );
                trigger(primary(ui, "Open sign-in window  ↗"), action, || {
                    Action::ManagedSignIn
                });
            }
        });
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

    fn connect_prompt(&self, ui: &mut Ui, action: &mut Option<Action>) {
        card(ui, SOFT, |ui| {
            ui.label(editorial("Sign in with HU", 34.0));
            muted(
                ui,
                "Connect to load your Portflow collections and evidence.",
            );
            trigger(primary(ui, "Open sign-in window  ↗"), action, || {
                Action::ManagedSignIn
            });
        });
    }

    fn matches(&self, fields: &[&str]) -> bool {
        let needle = self.search.trim().to_lowercase();
        needle.is_empty()
            || fields
                .iter()
                .any(|field| field.to_lowercase().contains(&needle))
    }

    fn empty_result(&self, message: &'static str) -> &'static str {
        if self.search.trim().is_empty() {
            message
        } else {
            "No matches for this filter."
        }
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

fn panel_head(ui: &mut Ui, text: &str, page: Page, action: &mut Option<Action>) {
    ui.horizontal(|ui| {
        ui.label(editorial(text, 34.0));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            trigger(
                ui.add(egui::Button::new("View all  →").frame(false)),
                action,
                || Action::Page(page),
            );
        });
    });
}

fn panel_empty(ui: &mut Ui, text: &str) {
    ui.add_space(7.0);
    muted(ui, text);
    ui.add_space(16.0);
}

fn dashboard_row(
    ui: &mut Ui,
    title: &str,
    detail: &str,
    action: &mut Option<Action>,
    next: impl FnOnce() -> Option<Action>,
) {
    ui.separator();
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_max_width((ui.available_width() - 52.0).max(0.0));
            ui.label(display(title, 16.0));
            if !detail.is_empty() {
                muted(ui, detail);
            }
        });
        if let Some(next) = next() {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                trigger(
                    ui.add(egui::Button::new("→").frame(false))
                        .on_hover_text(title),
                    action,
                    || next,
                );
            });
        }
    });
}
