//! First-run setup recommends the firmware tools required to apply layout changes.
//! Provisioning still requires consent; limited functionality remains available.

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
                    ui.label("Connect Voyager and quit Keymapp, or continue offline.");
                }
                DeviceStateKind::MissingFirmwareState => {
                    ui.colored_label(pal::AMBER, "Saved firmware state missing.");
                    ui.label("Restore a portable backup in Settings to enable firmware builds.");
                }
                DeviceStateKind::UnknownDeviceIdentity => {
                    ui.colored_label(pal::AMBER, "Unknown firmware state.");
                    ui.label("Building is blocked to protect your layout.");
                }
                _ => {}
            }

            ui.add_space(18.0);
            ui.separator();
            ui.add_space(12.0);
            ui.label(RichText::new("Firmware setup").strong().size(16.0));
            ui.label("Required to apply key and layer changes.");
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
                    ui.weak("Verified local environment.");
                } else {
                    ui.weak("Using existing QMK tools.");
                }
            } else {
                if cfg!(target_os = "windows") {
                    ui.weak("One-time setup. QMK MSYS is required on Windows.");
                } else {
                    ui.weak("First setup: ~250–300 MB download · ~1.5 GB on disk.");
                }
                ui.weak("Setup does not flash your keyboard.");
                self.ui_managed_setup(ui, "Set up Keyjitsu");
            }

            ui.add_space(20.0);
            if !self.setup_busy {
                let label = if self.env.is_ready() {
                    "Continue to Keyjitsu"
                } else {
                    "Continue with limited functionality"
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
                    ui.weak("Previews, heatmaps and live RGB remain available. Set up later in Settings → Firmware build.");
                }
            }
        });
    }
}
