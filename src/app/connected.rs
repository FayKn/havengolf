use chrono::DateTime;
use eframe::egui::{self, Align, Layout};

use super::*;

impl Page {
    pub(super) fn is_live(self) -> bool {
        matches!(
            self,
            Self::Dashboard | Self::CanvasCourses | Self::Portflow | Self::Connect | Self::Updates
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
        let canvas = self.live.canvas.as_ref();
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
            ui.label(editorial("Your workspace", font_size));
            ui.label(
                RichText::new("Coursework and evidence from your HU Canvas and Portflow accounts.")
                    .size(17.0)
                    .color(MUTED),
            );
            ui.add_space(15.0);
            ui.horizontal_wrapped(|ui| {
                if canvas.is_some() {
                    trigger(primary(ui, "Browse courses  →"), action, || {
                        Action::Page(Page::CanvasCourses)
                    });
                    trigger(ui.button("View portfolio"), action, || {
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

        let upcoming = |ui: &mut Ui, action: &mut Option<Action>| {
            card(ui, SOFT, |ui| {
                panel_head(ui, "Upcoming work", Page::CanvasCourses, action);
                match canvas {
                    Some(data) if !data.upcoming.is_empty() => {
                        for record in data.upcoming.iter().take(4) {
                            dashboard_row(
                                ui,
                                &record.title,
                                &local_date(&record.detail),
                                action,
                                || record.url().map(Action::OpenLink),
                            );
                        }
                    }
                    Some(_) => panel_empty(ui, "No upcoming assignments or events in Canvas."),
                    None => panel_empty(ui, "Sign in to see Canvas due dates here."),
                }
            });
        };
        let collections = |ui: &mut Ui, action: &mut Option<Action>| {
            card(ui, SURFACE, |ui| {
                panel_head(ui, "Portfolio", Page::Portflow, action);
                let portfolio = &self.live.portfolio;
                if canvas.is_none() {
                    panel_empty(ui, "Your Portflow collections will appear here.");
                } else if portfolio.collections.is_empty() {
                    panel_empty(
                        ui,
                        if portfolio.loaded_collections {
                            "Portflow returned no collections."
                        } else {
                            "Open Portfolio in the HU sign-in window to load collections."
                        },
                    );
                } else {
                    for collection in portfolio.collections.iter().take(4) {
                        dashboard_row(ui, &collection.title, "", action, || {
                            Some(Action::SelectCollection(collection.id.clone()))
                        });
                    }
                }
            });
        };

        // These panels share an action queue, so the two columns are drawn in order.
        if ui.available_width() >= 680.0 {
            ui.columns(2, |columns| {
                upcoming(&mut columns[0], action);
                collections(&mut columns[1], action);
            });
        } else {
            upcoming(ui, action);
            collections(ui, action);
        }
    }

    pub(super) fn canvas_courses(&self, ui: &mut Ui, action: &mut Option<Action>) {
        header(
            ui,
            "Courses",
            "Active enrollments from your HU Canvas account.",
        );
        let Some(canvas) = &self.live.canvas else {
            self.connect_prompt(ui, action);
            return;
        };

        let list = |ui: &mut Ui, current_action: &mut Option<Action>| {
            card(ui, SURFACE, |ui| {
                ui.label(editorial("Active courses", 34.0));
                if canvas.courses_partial {
                    muted(
                        ui,
                        "Canvas returned a partial course list. Reload the connected tab to try again.",
                    );
                }
                let mut found = false;
                for course in &canvas.courses {
                    if self.matches(&[&course.title, &course.detail]) {
                        dashboard_row(ui, &course.title, &course.detail, current_action, || {
                            course.url().map(Action::OpenLink)
                        });
                        found = true;
                    }
                }
                if !found {
                    panel_empty(ui, self.empty_result("No active courses were loaded."));
                }
            });
        };
        let upcoming = |ui: &mut Ui, current_action: &mut Option<Action>| {
            card(ui, SOFT, |ui| {
                ui.label(editorial("Upcoming work", 34.0));
                if canvas.upcoming_partial {
                    muted(ui, "Showing up to 25 upcoming items.");
                }
                let mut found = false;
                for item in &canvas.upcoming {
                    if self.matches(&[&item.title, &item.detail]) {
                        dashboard_row(
                            ui,
                            &item.title,
                            &local_date(&item.detail),
                            current_action,
                            || item.url().map(Action::OpenLink),
                        );
                        found = true;
                    }
                }
                if !found {
                    panel_empty(ui, self.empty_result("No upcoming items were loaded."));
                }
            });
        };
        if ui.available_width() >= 680.0 {
            ui.columns(2, |columns| {
                list(&mut columns[0], action);
                upcoming(&mut columns[1], action);
            });
        } else {
            list(ui, action);
            upcoming(ui, action);
        }
    }

    pub(super) fn portflow(&self, ui: &mut Ui, action: &mut Option<Action>) {
        header(
            ui,
            "Portfolio",
            "Collections and evidence loaded from your paired Portflow tab.",
        );
        if self.live.canvas.is_none() {
            self.connect_prompt(ui, action);
            return;
        }
        let portfolio = &self.live.portfolio;
        if portfolio.profile.is_none() {
            card(ui, SURFACE, |ui| {
                ui.label(display("Waiting for Portflow", 22.0));
                muted(
                    ui,
                    "In the paired browser tab, open Portflow from Canvas. If it’s already open, use Refresh paired tab in the browser companion.",
                );
            });
            return;
        }
        if let Some(name) = &portfolio.profile
            && !name.is_empty()
        {
            muted(ui, format!("Signed in as {name}"));
        }
        let entries = if portfolio.loaded_collections {
            portfolio.collections.iter().collect::<Vec<_>>()
        } else {
            portfolio.details.values().collect::<Vec<_>>()
        };
        let entries = entries
            .into_iter()
            .filter(|collection| {
                self.matches(&[&collection.title])
                    || portfolio
                        .evidence
                        .get(&collection.id)
                        .is_some_and(|entries| {
                            entries.iter().any(|entry| self.matches(&[&entry.title]))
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
                } else if portfolio.loaded_collections {
                    let label = if evidence.is_some() {
                        "Refresh evidence"
                    } else {
                        "Load evidence"
                    };
                    trigger(
                        ui.add_enabled(!self.live.has_pending_read(), egui::Button::new(label)),
                        current_action,
                        || Action::LoadEvidence(selected.id.clone()),
                    );
                }
                if self.live.failed_evidence.as_ref() == Some(&selected.id) {
                    ui.label(
                        RichText::new(
                            "Evidence could not be loaded. Refresh the paired tab and retry.",
                        )
                        .color(ERROR),
                    );
                }
                match evidence {
                    Some(entries) if entries.is_empty() => {
                        muted(ui, "No evidence in this collection.")
                    }
                    Some(entries) => {
                        let collection_matches = self.matches(&[&selected.title]);
                        for item in entries
                            .iter()
                            .filter(|item| collection_matches || self.matches(&[&item.title]))
                        {
                            ui.separator();
                            ui.label(&item.title);
                        }
                    }
                    None if !portfolio.loaded_collections => muted(
                        ui,
                        "Open Portfolio in the paired tab to make collection reads available.",
                    ),
                    None => {}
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
        muted(
            ui,
            "Sign in to load Canvas and Portflow into your workspace.",
        );
        ui.add_space(14.0);
        card(ui, SOFT, |ui| {
            if let Some(canvas) = &self.live.canvas {
                ui.label(editorial(format!("Connected as {}", canvas.name), 34.0));
                muted(
                    ui,
                    if self.live.portfolio.profile.is_some() {
                        "Canvas and Portflow are available."
                    } else {
                        "Canvas is ready. Open Portflow in the connected browser window."
                    },
                );
                ui.horizontal_wrapped(|ui| {
                    trigger(primary(ui, "Back to Today"), action, || {
                        Action::Page(Page::Dashboard)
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
                    "Complete your HU sign-in in the browser window. HavenGolf will open your workspace when Canvas is ready.",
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
        if self.live.canvas.is_some() {
            return;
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
            muted(ui, "Connect to load your courses and collections.");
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

fn local_date(value: &str) -> String {
    DateTime::parse_from_rfc3339(value)
        .map(|date| {
            date.with_timezone(&Local)
                .format("%a %d %b · %H:%M")
                .to_string()
        })
        .unwrap_or_else(|_| value.to_owned())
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
