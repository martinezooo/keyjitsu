//! First-run setup recommends the firmware tools required to apply layout changes.
//! Provisioning still requires consent; limited functionality remains available.

use super::*;

pub(super) const QMK_SETUP_SIZE: &str = "QMK tools · ~250–300 MB download · ~1.5 GiB on disk";

impl App {
    pub(super) fn ui_welcome(&mut self, ui: &mut egui::Ui) {
        // The scroll area has unbounded height. Position the welcome content
        // using the visible viewport, and leave room for setup/recovery errors.
        ui.add_space(((ui.clip_rect().height() - 404.0) * 0.5).clamp(0.0, 170.0));
        centered_page(ui, 1060.0, |ui| {
            let width = ui.available_width();
            if width < 850.0 {
                self.welcome_device(ui);
                ui.add_space(16.0);
                self.welcome_setup(ui);
                return;
            }

            ui.horizontal_top(|ui| {
                let left = (width - 40.0) * 0.51;
                ui.vertical(|ui| {
                    ui.set_width(left);
                    self.welcome_device(ui);
                });
                ui.add_space(32.0);
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    self.welcome_setup(ui);
                });
            });
        });
    }

    fn welcome_device(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if let Some(icon) = &self.app_icon {
                ui.add(egui::Image::new((icon.id(), egui::Vec2::splat(44.0))).corner_radius(10));
            }
            ui.heading(RichText::new("Welcome to Keyjitsu").size(31.0));
        });
        ui.label(
            RichText::new("Manage your Voyager locally. No account required.")
                .size(16.0)
                .color(pal::TEXT_MUTED()),
        );
        ui.add_space(18.0);
        let layer = self.device_layer(self.active_layer);
        draw_keyboard(
            ui,
            self.geometry(),
            layer.as_ref(),
            &self.glow_colors(self.active_layer),
            &self.pressed,
            None,
            None,
            None,
            1.0,
            false,
        );
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            status_dot(ui, self.connected.is_some());
            ui.label(
                RichText::new(if self.connected.is_some() {
                    "Voyager connected"
                } else {
                    "Connect your Voyager"
                })
                .strong()
                .size(17.0),
            );
        });
        if self.connected.is_none() {
            ui.weak("Plug in your keyboard and quit Keymapp, or continue offline.");
        } else {
            self.ui_firmware_recovery(ui);
        }
    }

    fn welcome_setup(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .fill(pal::CARD())
            .stroke(egui::Stroke::new(1.0_f32, pal::BORDER()))
            .corner_radius(16)
            .inner_margin(egui::Margin::same(24))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().interact_size.y = 36.0;
                ui.label(RichText::new("Firmware setup").strong().size(22.0));
                ui.label("Required to apply key and layer changes.");
                ui.add_space(8.0);
                if self.env.is_ready() && !self.setup_busy {
                    ui.horizontal(|ui| {
                        status_dot(ui, true);
                        ui.label(
                            RichText::new("Firmware tools ready")
                                .color(pal::GREEN())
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
                        ui.weak(QMK_SETUP_SIZE);
                    }
                    ui.weak("Setup does not flash your keyboard.");
                    ui.add_space(8.0);
                    self.ui_managed_setup(ui, "Set up Keyjitsu");
                }

                if !self.setup_busy {
                    ui.add_space(10.0);
                    if !self.env.is_ready() {
                        ui.separator();
                        ui.add_space(8.0);
                        ui.label("Previews, heatmaps and live RGB remain available.");
                    }
                    let label = if self.env.is_ready() {
                        "Continue to Keyjitsu"
                    } else {
                        "Continue with limited functionality"
                    };
                    let response = if self.env.is_ready() {
                        ui.add(
                            egui::Button::new(RichText::new(label).color(Color32::WHITE))
                                .fill(pal::VIOLET()),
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
                        ui.weak("Set up later in Settings → Firmware build.");
                    }
                }
            });
    }
}
