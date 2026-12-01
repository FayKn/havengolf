use chrono::Local;

use super::*;
use crate::update::{self, Channel, Status};

impl App {
    pub(super) fn updates(&self, ui: &mut Ui, action: &mut Option<Action>) {
        title(ui, "Updates");
        muted(
            ui,
            format!("HavenGolf {} is installed", update::installed()),
        );
        ui.add_space(13.0);

        card(ui, SOFT, |ui| {
            ui.label(editorial("Update channel", 34.0));
            ui.add_space(3.0);
            ui.horizontal_wrapped(|ui| {
                for channel in [Channel::Nightly, Channel::Stable] {
                    let is_selected = channel == self.updater.channel;
                    let button = egui::Button::new(display(channel.label(), 15.0))
                        .fill(if is_selected { LIME } else { SURFACE })
                        .stroke(Stroke::new(1.0_f32, if is_selected { LIME } else { LINE }))
                        .min_size(egui::vec2(100.0, 37.0));
                    trigger(
                        ui.add_enabled(!self.updater.busy_installing(), button)
                            .on_hover_text(channel.description()),
                        action,
                        || Action::UpdateChannel(channel),
                    );
                }
            });
            muted(ui, self.updater.channel.description());
        });

        if let Some(error) = &self.updater.last_error {
            ui.label(RichText::new(error).color(ERROR));
        }
        let status = &self.updater.status;
        card(ui, SURFACE, |ui| {
            match status {
                Status::Checking => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(display("Checking GitHub for updates", 18.0));
                    });
                }
                Status::Loaded(None) => {
                    ui.label(display("No published builds on this channel", 18.0));
                }
                Status::Failed(error) => {
                    ui.label(display("Could not check for updates", 18.0));
                    muted(ui, error);
                    trigger(ui.button("GitHub CLI setup  ↗"), action, || {
                        Action::OpenLink("https://cli.github.com/".into())
                    });
                }
                Status::Loaded(Some(release)) => {
                    self.release_label(ui, release);
                    match release.version.cmp(&update::installed()) {
                        std::cmp::Ordering::Equal => {
                            muted(ui, "You’re on the current build for this channel.")
                        }
                        ordering => {
                            if ordering.is_lt() {
                                muted(
                                    ui,
                                    "This channel is on an older build than the one installed.",
                                );
                            }
                            if release.downloadable() && update::install::supported() {
                                let label = if ordering.is_lt() {
                                    format!("Download older version {}", release.version)
                                } else {
                                    format!("Download {}", release.version)
                                };
                                trigger(primary(ui, &label), action, || Action::DownloadUpdate);
                            } else if release.downloadable() {
                                muted(
                                    ui,
                                    "In-app installation requires a packaged build from GitHub Releases.",
                                );
                            } else {
                                muted(
                                    ui,
                                    "GitHub has no verified archive for this system on this release.",
                                );
                            }
                        }
                    }
                }
                Status::Downloading(release, progress) => {
                    self.release_label(ui, release);
                    let message = if *progress >= 1.0 {
                        "Verifying archive"
                    } else {
                        "Downloading update"
                    };
                    ui.add(egui::ProgressBar::new(*progress).text(message));
                }
                Status::Ready(release, _) => {
                    self.release_label(ui, release);
                    muted(ui, "Downloaded and verified. Restart when you’re ready.");
                    trigger(primary(ui, "Restart to install  →"), action, || {
                        Action::RestartForUpdate
                    });
                }
                Status::Restarting => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(display("Restarting HavenGolf", 18.0));
                    });
                }
            }
            if !matches!(
                status,
                Status::Checking | Status::Restarting | Status::Downloading(..) | Status::Ready(..)
            ) {
                trigger(ui.button("Check again"), action, || Action::CheckUpdates);
            }
        });

        let release = match status {
            Status::Loaded(Some(release))
            | Status::Downloading(release, _)
            | Status::Ready(release, _) => Some(release),
            _ => None,
        };
        if let Some(release) = release {
            ui.add_space(12.0);
            card(ui, SURFACE, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(editorial("Release notes", 31.0));
                    trigger(
                        ui.add(egui::Button::new("View on GitHub  ↗").frame(false)),
                        action,
                        || Action::OpenLink(release.url()),
                    );
                });
                if release.notes.trim().is_empty() {
                    muted(ui, "This release has no notes.");
                } else {
                    ui.add(
                        egui::Label::new(release.notes.trim())
                            .wrap()
                            .selectable(true),
                    );
                }
            });
        }
    }

    fn release_label(&self, ui: &mut Ui, release: &update::Release) {
        ui.label(editorial(format!("HavenGolf {}", release.version), 34.0));
        let kind = if release.prerelease {
            "Prerelease"
        } else {
            "Stable release"
        };
        muted(
            ui,
            format!(
                "{kind} · {}",
                release.published.with_timezone(&Local).format("%d %B %Y")
            ),
        );
    }
}
