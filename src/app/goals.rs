use std::collections::{BTreeSet, HashMap};

use egui_phosphor::regular::{
    BOOK_OPEN, CALENDAR, CHALKBOARD_TEACHER, COMPASS, HANDSHAKE, HEAD_CIRCUIT, MICROSCOPE,
    PERSON_ARMS_SPREAD, PERSON_SIMPLE_RUN, TARGET, WARNING_CIRCLE,
};
use uuid::Uuid;

use super::*;

const PRODUCT: Color32 = Color32::from_rgb(140, 158, 187);
const SOCIAL: Color32 = Color32::from_rgb(162, 180, 144);
const PERSONAL: Color32 = Color32::from_rgb(212, 158, 129);

#[derive(Default)]
pub(super) struct LinkedGoals {
    scope: Option<String>,
    results: HashMap<String, Vec<String>>,
    pending: HashMap<Uuid, String>,
}

impl LinkedGoals {
    pub fn poll(&mut self, live: &mut live::Connection) {
        let scope = live.thumbnail_scope();
        if self.scope != scope {
            *self = Self {
                scope,
                ..Self::default()
            };
        }
        for (ticket, result) in live.linked_goals.drain(..) {
            if let Some(id) = self.pending.remove(&ticket) {
                self.results.insert(id, result.unwrap_or_default());
            }
        }
    }

    pub fn invalidate(&mut self, id: &str) {
        self.results.remove(id);
        self.pending.retain(|_, pending| pending != id);
    }

    pub fn names<'a>(&'a self, item: &'a live::PortflowRecord) -> Option<&'a [String]> {
        self.results
            .get(&item.id)
            .or(item.goals.as_ref())
            .map(Vec::as_slice)
    }

    pub fn load(&mut self, live: &live::Connection, item: &live::PortflowRecord) -> bool {
        if self.scope.is_none() || self.names(item).is_some() {
            return false;
        }
        if self.pending.len() < 3 && !self.pending.values().any(|id| id == &item.id) {
            if let Ok(ticket) = live.load_linked_goals(item.id.clone()) {
                self.pending.insert(ticket, item.id.clone());
            } else {
                return false;
            }
        }
        true
    }

    pub fn show(&mut self, ui: &mut Ui, live: &live::Connection, item: &live::PortflowRecord) {
        if !ui.is_rect_visible(ui.available_rect_before_wrap()) {
            return;
        }
        let Some(names) = self.names(item) else {
            self.load(live, item);
            return;
        };
        if names.is_empty() {
            return;
        }
        let mut shown = BTreeSet::new();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            for name in names {
                let lower = name.to_lowercase().replace(['‐', '–', '‑'], "-");
                let skill = LEF_SKILLS
                    .iter()
                    .find(|(title, _, _)| lower.contains(title));
                let Some((key, icon, fill)) = skill.copied() else {
                    if shown.insert(name.as_str()) {
                        let mut label: String = name.chars().take(26).collect();
                        if name.chars().count() > 26 {
                            label.push('…');
                        }
                        let response = ui.label(
                            RichText::new(format!("{TARGET}  {label}"))
                                .size(13.0)
                                .background_color(SOFT),
                        );
                        goal_tooltip(ui, &response, name);
                    }
                    continue;
                };
                if !shown.insert(key) {
                    continue;
                }
                let description = names
                    .iter()
                    .filter(|goal| {
                        goal.to_lowercase()
                            .replace(['‐', '–', '‑'], "-")
                            .contains(key)
                    })
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\n");
                let (rect, response) =
                    ui.allocate_exact_size(egui::vec2(23.0, 23.0), egui::Sense::hover());
                let painter = ui.painter();
                painter.circle_filled(rect.center(), 11.5, fill);
                if key == "kritisch oordelen" {
                    let center = rect.center();
                    let bubble = egui::Rect::from_center_size(
                        center - egui::vec2(0.0, 0.8),
                        egui::vec2(13.0, 11.0),
                    );
                    painter.rect_filled(bubble, 1, INK);
                    painter.add(egui::Shape::convex_polygon(
                        vec![
                            bubble.left_bottom(),
                            bubble.left_bottom() + egui::vec2(0.0, 3.2),
                            bubble.left_bottom() + egui::vec2(3.2, 0.0),
                        ],
                        INK,
                        Stroke::NONE,
                    ));
                    painter.line_segment(
                        [center - egui::vec2(0.0, 4.0), center - egui::vec2(0.0, 0.9)],
                        Stroke::new(1.3_f32, fill),
                    );
                    painter.circle_filled(center + egui::vec2(0.0, 1.4), 0.8, fill);
                } else {
                    painter.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        icon,
                        egui::FontId::proportional(15.0),
                        INK,
                    );
                }
                goal_tooltip(ui, &response, &description);
            }
        });
    }
}

fn goal_tooltip(ui: &Ui, badge: &egui::Response, description: &str) {
    // The card owns the click. Use the badge rectangle so it still owns its tooltip.
    if ui.is_enabled()
        && ui.rect_contains_pointer(badge.rect)
        && !ui.input(|input| input.pointer.any_down())
    {
        egui::show_tooltip_at_pointer(ui.ctx(), ui.layer_id(), badge.id, |ui| {
            ui.label(description);
        });
    }
}

// Dutch skill names and the categories and colors are from https://lef.hu.nl/.
const LEF_SKILLS: &[(&str, &str, Color32)] = &[
    ("overzicht creëren", COMPASS, PRODUCT),
    ("kritisch oordelen", WARNING_CIRCLE, PRODUCT),
    ("juiste kennis ontwikkelen", BOOK_OPEN, PRODUCT),
    ("kwalitatief product maken", MICROSCOPE, PRODUCT),
    ("flexibel opstellen", PERSON_ARMS_SPREAD, PERSONAL),
    ("pro-actief handelen", PERSON_SIMPLE_RUN, PERSONAL),
    ("reflecteren", HEAD_CIRCUIT, PERSONAL),
    ("plannen", CALENDAR, SOCIAL),
    ("boodschap delen", CHALKBOARD_TEACHER, SOCIAL),
    ("samenwerken", HANDSHAKE, SOCIAL),
];
