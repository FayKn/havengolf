use chrono::DateTime;
use eframe::egui::{self, Align, Layout};

use super::*;

impl Page {
    pub(super) fn is_live(self) -> bool {
        matches!(
            self,
            Self::Dashboard | Self::CanvasCourses | Self::Portflow | Self::Connect
        )
    }

    pub(super) fn searchable(self) -> bool {
        !matches!(self, Self::Connect | Self::Dashboard)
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
        let greeting = canvas.map_or_else(
            || "Your Open-ICT dashboard".into(),
            |data| format!("Welcome, {}", data.name),
        );
        let headline = if canvas.is_some() {
            "Courses, deadlines and portfolio evidence"
        } else {
            "Bring your Canvas work and Portflow portfolio into one view."
        };

        hero(ui, &greeting, headline, |ui| {
            if canvas.is_some() {
                trigger(ui.button("Go to Portflow portfolio"), action, || {
                    Action::Page(Page::Portflow)
                });
            } else {
                trigger(primary(ui, "Connect HU Canvas"), action, || {
                    Action::Page(Page::Connect)
                });
            }
        });
        ui.add_space(14.0);

        if let Some(canvas) = canvas {
            ui.columns(3, |columns| {
                metric(&mut columns[0], canvas.courses.len(), "Canvas courses");
                metric(
                    &mut columns[1],
                    canvas.upcoming.len(),
                    "Upcoming items loaded",
                );
                if self.live.portfolio.loaded_collections {
                    metric(
                        &mut columns[2],
                        self.live.portfolio.collections.len(),
                        "Portflow collections",
                    );
                } else {
                    card(&mut columns[2], Color32::WHITE, |ui| {
                        ui.label(display("Portflow", 23.0));
                        muted(
                            ui,
                            if self.live.portfolio.profile.is_some() {
                                "Portfolio open"
                            } else {
                                "Launch from Canvas"
                            },
                        );
                    });
                }
            });
            ui.add_space(15.0);
            section(ui, "Upcoming in Canvas");
            self.upcoming(ui, canvas, action);
        } else {
            ui.columns(2, |columns| {
                card(&mut columns[0], Color32::WHITE, |ui| {
                    ui.label(display("Canvas", 21.0));
                    muted(
                        ui,
                        "See active courses and upcoming assignments from your HU account.",
                    );
                });
                card(&mut columns[1], Color32::WHITE, |ui| {
                    ui.label(display("Portflow", 21.0));
                    muted(
                        ui,
                        "See collections and evidence from the portfolio opened in Canvas.",
                    );
                });
            });
        }
    }

    pub(super) fn canvas_courses(&self, ui: &mut Ui, action: &mut Option<Action>) {
        header(
            ui,
            "Canvas courses",
            "Active enrollments from your Hogeschool Utrecht account.",
        );
        let Some(canvas) = &self.live.canvas else {
            self.connect_prompt(ui, action);
            return;
        };
        if canvas.courses_partial {
            muted(
                ui,
                "Canvas returned a partial course list. Refresh the paired tab to try again.",
            );
        }
        let mut found = false;
        for course in &canvas.courses {
            if self.matches(&[&course.title, &course.detail]) {
                data_row(ui, &course.title, &course.detail, course.url(), action);
                found = true;
            }
        }
        if !found {
            empty(ui, self.empty_result("No active courses were loaded."));
        }
        ui.add_space(16.0);
        section(ui, "Upcoming assignments and events");
        self.upcoming(ui, canvas, action);
    }

    fn upcoming(&self, ui: &mut Ui, canvas: &live::Canvas, action: &mut Option<Action>) {
        if canvas.upcoming_partial {
            muted(
                ui,
                "Showing up to 25 upcoming items. Open Canvas for the full calendar.",
            );
        }
        let mut found = false;
        for item in &canvas.upcoming {
            if self.matches(&[&item.title, &item.detail]) {
                let date = DateTime::parse_from_rfc3339(&item.detail)
                    .map(|date| {
                        date.with_timezone(&Local)
                            .format("%a %d %b · %H:%M")
                            .to_string()
                    })
                    .unwrap_or_else(|_| item.detail.clone());
                data_row(ui, &item.title, &date, item.url(), action);
                found = true;
            }
        }
        if !found {
            empty(ui, self.empty_result("No upcoming items were loaded."));
        }
    }

    pub(super) fn portflow(&self, ui: &mut Ui, action: &mut Option<Action>) {
        header(
            ui,
            "Portflow portfolio",
            "Collections and evidence loaded from your paired Portflow tab.",
        );
        if self.live.canvas.is_none() {
            self.connect_prompt(ui, action);
            return;
        }
        let portfolio = &self.live.portfolio;
        if portfolio.profile.is_none() {
            card(ui, Color32::WHITE, |ui| {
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
            card(ui, Color32::WHITE, |ui| {
                ui.label(display("Collections", 19.0));
                for collection in &entries {
                    let is_selected = collection.id == selected.id;
                    let response = ui.add(
                        egui::Button::new(&collection.title)
                            .fill(if is_selected { SOFT } else { Color32::WHITE })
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
            card(ui, Color32::WHITE, |ui| {
                ui.label(display(&selected.title, 24.0));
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
        header(
            ui,
            "HU connection",
            "Use your browser’s Canvas sign-in to connect this desktop session.",
        );
        card(ui, Color32::WHITE, |ui| {
            ui.label(display("Session status", 22.0));
            let (canvas, color) = if let Some(canvas) = &self.live.canvas {
                (format!("Canvas connected as {}", canvas.name), SUCCESS)
            } else if self.live.canvas_unavailable {
                (
                    "Canvas sign-in needs attention. Sign in, then refresh the paired tab.".into(),
                    ERROR,
                )
            } else if self.live.paired {
                ("Browser paired · waiting for Canvas profile".into(), ACCENT)
            } else if self.live.address().is_some() {
                ("Waiting for the browser companion to pair".into(), ACCENT)
            } else {
                ("Desktop session disconnected".into(), MUTED)
            };
            ui.label(display(canvas, 15.0).color(color));
            if self.live.canvas.is_some() {
                muted(
                    ui,
                    if self.live.portfolio.profile.is_some() {
                        "Portflow profile verified."
                    } else {
                        "Waiting for the Portflow profile in the Canvas frame."
                    },
                );
            }
            ui.horizontal_wrapped(|ui| {
                if self.live.address().is_some() {
                    if self.live.canvas.is_none() {
                        trigger(ui.button("Copy pairing address"), action, || {
                            Action::CopyPairing
                        });
                    } else {
                        trigger(primary(ui, "Go to dashboard"), action, || {
                            Action::Page(Page::Dashboard)
                        });
                    }
                    trigger(ui.button("Disconnect desktop"), action, || {
                        Action::Disconnect
                    });
                } else {
                    trigger(primary(ui, "Start pairing"), action, || {
                        Action::StartPairing
                    });
                }
            });
        });
        if self.live.canvas.is_some() {
            return;
        }
        ui.add_space(8.0);
        card(ui, Color32::WHITE, |ui| {
            ui.label(display("Install the browser companion once", 21.0));
            muted(
                ui,
                "Save the companion folder. In Chrome, Brave, or Edge, open the browser’s Extensions page, turn on Developer mode, and choose Load unpacked. Select the saved folder.",
            );
            trigger(ui.button("Save companion folder"), action, || {
                Action::ExportCompanion
            });
            if let Some(path) = &self.companion_path {
                ui.add(
                    egui::Label::new(RichText::new(path.display().to_string()).color(MUTED))
                        .selectable(true),
                );
            }
        });
        card(ui, Color32::WHITE, |ui| {
            ui.label(display("Pair your HU Portflow tab", 21.0));
            muted(
                ui,
                "Start pairing to copy an address and open HU Canvas. Complete HU sign-in. In the Portflow tab, open the HavenGolf browser companion, paste the address, and select Pair this tab.",
            );
            muted(
                ui,
                "If your default browser is Firefox or Safari, open the HU Portflow page in the Chromium browser where you installed the companion.",
            );
            trigger(ui.button("Open HU Portflow"), action, || {
                Action::OpenLink(CANVAS.into())
            });
        });
    }

    fn connect_prompt(&self, ui: &mut Ui, action: &mut Option<Action>) {
        card(ui, SOFT, |ui| {
            ui.label(display("Connect HU Canvas", 23.0));
            muted(
                ui,
                "Pair your signed-in HU Portflow tab with HavenGolf to load this view.",
            );
            trigger(primary(ui, "Open connection setup"), action, || {
                Action::Page(Page::Connect)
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

fn section(ui: &mut Ui, value: &str) {
    ui.label(display(value, 23.0));
}

fn data_row(
    ui: &mut Ui,
    title: &str,
    detail: &str,
    url: Option<String>,
    action: &mut Option<Action>,
) {
    card(ui, Color32::WHITE, |ui| {
        ui.horizontal(|ui| {
            if let Some(url) = url {
                ui.allocate_ui_with_layout(
                    egui::vec2(95.0, 34.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        trigger(ui.button("Open  ↗"), action, || Action::OpenLink(url));
                    },
                );
            }
            ui.vertical(|ui| {
                ui.label(display(title, 17.0));
                if !detail.is_empty() {
                    muted(ui, detail);
                }
            });
        });
    });
}

fn hero(ui: &mut Ui, heading: &str, subheading: &str, content: impl FnOnce(&mut Ui)) {
    let background = ui.painter().add(egui::Shape::Noop);
    let rings = ui.painter().add(egui::Shape::Noop);
    let response = Frame::new()
        .inner_margin(Margin::symmetric(25, 22))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(145.0);
            // Give the title room to wrap around the background motif on small windows.
            ui.vertical(|ui| {
                ui.set_max_width(ui.available_width() * 0.82);
                ui.label(display(heading, 37.0).color(Color32::WHITE));
                ui.label(
                    RichText::new(subheading)
                        .color(Color32::from_rgb(207, 220, 255))
                        .size(16.0),
                );
                ui.add_space(12.0);
                content(ui);
            });
        });
    let rect = response.response.rect;
    let base = Color32::from_rgb(31, 45, 99);
    let center = egui::pos2(rect.right() - 90.0, rect.center().y);
    let ornaments = (0..5).map(|index| {
        let scale = index as f32 * 23.0;
        egui::Shape::circle_stroke(
            center,
            23.0 + scale,
            Stroke::new(1.0_f32, Color32::from_rgb(72, 92, 161)),
        )
    });
    ui.painter()
        .set(background, egui::Shape::rect_filled(rect, 14.0, base));
    ui.painter()
        .with_clip_rect(rect.shrink(8.0))
        .set(rings, egui::Shape::Vec(ornaments.collect()));
}
