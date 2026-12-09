//! Optional first-run setup. Firmware provisioning must be explicitly requested;
//! a new user can explore the keyboard without installing a compiler.

use super::*;

impl App {
    pub(super) fn ui_welcome(&mut self, ui: &mut egui::Ui) {
        let space = ((ui.available_height() - 390.0) / 3.0).clamp(16.0, 100.0);
        ui.add_space(space);
        centered_page(ui, 650.0, |ui| {
            ui.label(
                RichText::new("Welcome to Keyjitsu")
                    .strong()
                    .size(29.0)
                    .color(pal::TEXT),
            );
            ui.label(
                RichText::new("Your Voyager, managed locally. No account required.")
                    .size(14.0)
                    .color(pal::TEXT_MUTED),
            );
            ui.add_space(18.0);

            ui.horizontal(|ui| {
                status_dot(ui, self.connected.is_some());
                ui.label(
                    RichText::new(if self.connected.is_some() {
                        "Voyager connected"
                    } else {
                        "Connect your Voyager"
                    })
                    .strong()
                    .size(16.0),
                );
            });
            match self.device_state_kind() {
                DeviceStateKind::OfflineSnapshot => {
                    ui.label("Plug in the keyboard and quit Keymapp, or explore the default layout offline.");
                }
                DeviceStateKind::MissingFirmwareState => {
                    ui.colored_label(
                        pal::AMBER,
                        "This Voyager has Keyjitsu firmware, but its saved state is missing.",
                    );
                    ui.label("Restore your portable backup in Settings to recover custom changes. Building stays blocked until the device state is known.");
                }
                DeviceStateKind::UnknownDeviceIdentity => {
                    ui.colored_label(
                        pal::AMBER,
                        "The connected firmware could not be identified.",
                    );
                    ui.label("Keyjitsu will not overwrite an unknown firmware state.");
                }
                _ => {
                    ui.label("You can explore layouts, heatmaps and lighting without installing build tools.");
                }
            }

            ui.add_space(18.0);
            ui.separator();
            ui.add_space(12.0);
            ui.label(
                RichText::new("Firmware tools (optional)")
                    .strong()
                    .size(16.0),
            );
            ui.label("Install these tools only if you want to compile custom firmware. Setup does not flash your keyboard.");
            ui.add_space(8.0);
            if self.env.is_ready() && !self.setup_busy {
                ui.horizontal(|ui| {
                    status_dot(ui, true);
                    ui.label(
                        RichText::new("Firmware tools ready")
                            .color(pal::GREEN)
                            .strong(),
                    );
                });
                if self.env.managed {
                    ui.weak("The local build environment is verified and will be reused.");
                } else {
                    ui.weak("Your existing QMK environment will be reused.");
                }
            } else {
                if cfg!(target_os = "windows") {
                    ui.weak("A one-time QMK MSYS installation is needed on Windows.");
                } else {
                    ui.weak("A full setup downloads roughly 250–300 MB and uses around 1.5 GB on disk. Existing tools are reused.");
                }
                self.ui_managed_setup(ui, "Set up firmware tools");
            }

            ui.add_space(20.0);
            if !self.setup_busy {
                let label = if self.env.is_ready() {
                    "Continue to Keyjitsu"
                } else {
                    "Skip for now"
                };
                let response = if self.env.is_ready() {
                    ui.add(
                        egui::Button::new(RichText::new(label).color(Color32::WHITE))
                            .fill(pal::VIOLET),
                    )
                } else {
                    ui.button(label)
                };
                if response.clicked() {
                    // A persistence failure must not trap the user on this page.
                    // The existing save-error indicator explains the problem.
                    self.persist_config("saving first-run preference", |cfg| {
                        cfg.first_run_pending = false
                    });
                    self.show_welcome = false;
                    self.tab = Tab::Live;
                    self.egui_ctx.request_repaint();
                }
                if !self.env.is_ready() {
                    ui.weak("You can install the tools later in Settings → Firmware build.");
                }
            }
        });
    }
}
