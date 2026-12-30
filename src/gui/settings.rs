//! Settings/tools pages: application settings, performance, RGB, guard and autolayer.

use super::*;

#[cfg(target_os = "macos")]
fn update_install_blocker(setup: bool, build: bool, flash: bool) -> Option<&'static str> {
    if flash {
        Some("Finish flashing firmware before updating.")
    } else if build {
        Some("Finish building firmware before updating.")
    } else if setup {
        Some("Finish firmware setup before updating.")
    } else {
        None
    }
}

#[cfg(all(test, target_os = "macos"))]
mod updater_tests {
    use super::update_install_blocker;

    #[test]
    fn update_install_requires_idle_firmware_operations() {
        for setup in [false, true] {
            for build in [false, true] {
                for flash in [false, true] {
                    assert_eq!(
                        update_install_blocker(setup, build, flash).is_some(),
                        setup || build || flash
                    );
                }
            }
        }
        assert_eq!(
            update_install_blocker(true, true, true),
            Some("Finish flashing firmware before updating.")
        );
    }
}

impl App {
    pub(super) fn ui_tools(&mut self, ui: &mut egui::Ui) {
        centered_page(ui, 930.0, |ui| {
            page_header(ui, "Settings", "");

            let fw_pill = if self.setup_busy {
                ("Installing…".to_string(), pal::AMBER())
            } else if self.build_busy {
                ("Building…".to_string(), pal::AMBER())
            } else if self.env.is_ready() {
                ("Tools ready".to_string(), pal::GREEN())
            } else {
                ("Setup required".to_string(), pal::AMBER())
            };
            tool_card(
                ui,
                "⚙",
                "Firmware build",
                "",
                Some(fw_pill),
                self,
                |ui, app| app.ui_localbuild(ui),
            );

            tool_card(ui, "◉", "Application", "", None, self, |ui, app| {
                app.ui_app_card(ui)
            });

            let profile_pill = match list_profiles() {
                Ok(saved) => match self.active_profile.as_deref() {
                    Some(active) => (format!("Active · {active}"), pal::GREEN()),
                    None if saved.is_empty() => ("No saved layouts".to_string(), pal::TEXT_DIM()),
                    None => (
                        format!(
                            "{} saved layout{}",
                            saved.len(),
                            if saved.len() == 1 { "" } else { "s" }
                        ),
                        pal::TEXT_DIM(),
                    ),
                },
                Err(_) => ("Storage error".to_string(), pal::RED()),
            };
            tool_card(
                ui,
                "▤",
                "Saved firmware layouts",
                "",
                Some(profile_pill),
                self,
                |ui, app| app.ui_saved_layouts(ui),
            );

            let backup_pill = if self.migration_restart_ready {
                ("Ready to restore".to_string(), pal::AMBER())
            } else if let Some((ok, _)) = &self.migration_status {
                if *ok {
                    ("Last action succeeded".to_string(), pal::GREEN())
                } else {
                    ("Needs attention".to_string(), pal::RED())
                }
            } else {
                ("Portable ZIP".to_string(), pal::TEXT_DIM())
            };
            tool_card(
                ui,
                "⤓",
                "Portable backup",
                "",
                Some(backup_pill),
                self,
                |ui, app| app.ui_portable_backup(ui),
            );

            #[cfg(target_os = "macos")]
            {
                tool_card(ui, "⌨", "Keyboard guard", "", None, self, |ui, app| {
                    app.ui_guard(ui)
                });
            }

            tool_card(ui, "⌘", "Shortcut library", "", None, self, |ui, app| {
                egui::CollapsingHeader::new("Browse the library")
                    .id_salt("shortcut_library")
                    .default_open(false)
                    .show(ui, |ui| app.ui_shortcuts(ui));
            });
            ui.add_space(10.0);
        });
    }

    pub(super) fn ui_saved_layouts(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui
                .add(
                    egui::Button::new(RichText::new("Save current layout…").color(Color32::WHITE))
                        .fill(pal::VIOLET()),
                )
                .clicked()
            {
                self.prof_new_open = true;
                self.profile_draft.clear();
            }
            ui.label(
                RichText::new("Restore target:")
                    .size(11.5)
                    .color(pal::TEXT_DIM()),
            );
            self.layout_profile_controls(ui);
        });
        self.layout_profile_editor(ui);
    }

    pub(super) fn ui_portable_backup(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new("Backup contents").show(ui, |ui| {
            ui.label("Settings, effects, layouts, firmware state, heatmaps and cached Oryx data.");
            ui.weak("Excludes logs, recordings and signing files.");
        });
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add(
                    egui::Button::new(RichText::new("Export backup…").color(Color32::WHITE))
                        .fill(pal::VIOLET()),
                )
                .clicked()
            {
                if let Some(destination) = rfd::FileDialog::new()
                    .add_filter("Keyjitsu backup", &["zip"])
                    .set_file_name(crate::portable_backup::suggested_file_name())
                    .save_file()
                {
                    let destination_label = destination.display().to_string();
                    let result = crate::oryx_api::cache_dir().and_then(|data_dir| {
                        let count = crate::portable_backup::export_to(&destination, &data_dir)?;
                        crate::platform::reveal_path(&destination)?;
                        Ok(count)
                    });
                    self.migration_status = Some(match result {
                        Ok(count) => (
                            true,
                            format!(
                                "Backup saved: {destination_label} ({count} data file{}).",
                                if count == 1 { "" } else { "s" },
                            ),
                        ),
                        Err(error) => (false, format!("Backup failed: {error:#}")),
                    });
                }
            }
            if ui.button("Restore from backup…").clicked() {
                if let Some(source) = rfd::FileDialog::new()
                    .add_filter("Keyjitsu backup", &["zip"])
                    .pick_file()
                {
                    let result = crate::oryx_api::cache_dir().and_then(|data_dir| {
                        crate::portable_backup::stage_import(&source, &data_dir)
                    });
                    match result {
                        Ok(count) => {
                            self.migration_restart_ready = true;
                            self.migration_status = Some((
                                true,
                                format!(
                                    "Backup verified ({count} file{}). Restart to restore. Conflicts are preserved.",
                                    if count == 1 { "" } else { "s" }
                                ),
                            ));
                        }
                        Err(error) => {
                            self.migration_restart_ready = false;
                            self.migration_status =
                                Some((false, format!("Backup rejected: {error:#}")));
                        }
                    }
                }
            }
            if ui.button("Open data folder").clicked() {
                let result = crate::oryx_api::cache_dir().and_then(|path| {
                    std::fs::create_dir_all(&path)?;
                    crate::platform::reveal_path(&path)
                });
                if let Err(error) = result {
                    self.profile_error =
                        Some(format!("could not open Keyjitsu data folder: {error:#}"));
                }
            }
        });
        if let Some((ok, message)) = &self.migration_status {
            ui.add_space(4.0);
            ui.colored_label(if *ok { pal::GREEN() } else { pal::RED() }, message);
        }
        if self.migration_restart_ready {
            ui.add_space(4.0);
            if ui
                .add(
                    egui::Button::new(RichText::new("Restart and restore").color(Color32::WHITE))
                        .fill(pal::VIOLET()),
                )
                .clicked()
            {
                self.restart_for_import = true;
                self.egui_ctx
                    .send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    /// Performance as its own page using the same page shell as the rest of the app.
    pub(super) fn ui_perf_page(&mut self, ui: &mut egui::Ui) {
        centered_page(ui, 880.0, |ui| {
            page_header(ui, "Performance", "");
            if !perf::CPU_SUPPORTED {
                card(ui, "Unavailable", |ui| {
                    ui.label("Process CPU sampling is not available on this platform.");
                });
                return;
            }
            card(ui, "Keyjitsu CPU usage", |ui| self.ui_performance(ui));
        });
    }

    /// Autolayer as its own page.
    pub(super) fn ui_auto_page(&mut self, ui: &mut egui::Ui) {
        centered_page(ui, 920.0, |ui| {
            page_header(ui, "Autolayer", "Switch layers when you change apps.");
            let pill = if !cfg!(target_os = "macos") {
                ("macOS only".to_string(), pal::TEXT_DIM())
            } else if self.autolayer_enabled && self.connected.is_none() {
                ("On · waiting for Voyager".to_string(), pal::AMBER())
            } else if self.autolayer_enabled {
                (
                    format!(
                        "On · {} rule{}",
                        self.rules.len(),
                        if self.rules.len() == 1 { "" } else { "s" }
                    ),
                    pal::GREEN(),
                )
            } else {
                ("Off".to_string(), pal::TEXT_DIM())
            };
            tool_card(ui, "⇆", "App rules", "", Some(pill), self, |ui, app| {
                app.ui_autolayer(ui);
            });
        });
    }

    pub(super) fn ui_app_card(&mut self, ui: &mut egui::Ui) {
        let mut light = pal::light();
        if toggle_row(ui, "Light mode", &mut light) {
            setup_style(ui.ctx(), light);
            self.persist_config("saving theme preference", move |cfg| cfg.light_mode = light);
        }

        #[cfg(target_os = "macos")]
        {
            let mut on = crate::platform::autostart_enabled();
            if toggle_row(ui, "Start at login", &mut on) {
                self.autostart_error = crate::platform::set_autostart(on)
                    .err()
                    .map(|e| format!("{e:#}"));
            }
            if let Some(e) = &self.autostart_error {
                ui.colored_label(pal::RED(), format!("Startup failed: {e}"));
            }
            egui::CollapsingHeader::new("Startup details").show(ui, |ui| {
                if let Some(p) = crate::platform::autostart_location() {
                    ui.label(
                        RichText::new(p.display().to_string())
                            .monospace()
                            .size(11.0),
                    );
                }
                ui.weak("Toggle Start at login off and on after moving the app.");
            });
            ui.add_space(8.0);
        }

        ui.separator();
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Updates").strong().color(pal::TEXT()));
            ui.label(
                RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION")))
                    .size(13.0)
                    .color(pal::TEXT_DIM()),
            );
        });
        if toggle_row(
            ui,
            "Check for updates on startup",
            &mut self.auto_update_check,
        ) {
            let skip = !self.auto_update_check;
            self.persist_config("saving update preference", move |cfg| {
                cfg.skip_update_check_on_start = skip;
            });
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let busy = self.update_rx.is_some();
            if ui
                .add_enabled(!busy, egui::Button::new("Check for updates"))
                .clicked()
            {
                self.diagnostics.record("update", "check_started", "manual");
                self.update_rx = Some(spawn_update_check());
                self.update_state = None;
                #[cfg(target_os = "macos")]
                {
                    self.update_ready = None;
                    self.update_download_error = None;
                }
            }
            if busy {
                ui.spinner();
                ui.label(RichText::new("Checking…").size(11.5).color(pal::TEXT_DIM()));
            }
        });
        match &self.update_state {
            Some(UpdateCheck::UpToDate) => {
                ui.colored_label(pal::GREEN(), "Up to date");
            }
            Some(UpdateCheck::Available {
                tag,
                url,
                asset: _asset,
            }) => {
                let (tag, url) = (tag.clone(), url.clone());
                #[cfg(target_os = "macos")]
                let asset = _asset.clone();
                #[cfg(target_os = "macos")]
                let missing_asset = _asset.is_none();
                ui.colored_label(
                    pal::AMBER(),
                    format!("Version {} available", update::version_label(&tag)),
                );
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Open release page").clicked() {
                        if let Err(e) = crate::platform::open_url(&url) {
                            self.update_state = Some(UpdateCheck::Error(format!(
                                "could not open release page: {e:#}"
                            )));
                        }
                    }
                    #[cfg(target_os = "macos")]
                    if let Some(asset) = asset {
                        if self.update_ready.is_none()
                            && self.update_download_rx.is_none()
                            && ui.button("Download and verify update").clicked()
                        {
                            self.diagnostics.record(
                                "update",
                                "download_started",
                                update::version_label(&tag),
                            );
                            self.update_download_error = None;
                            self.update_download_rx = Some(crate::macos_updater::spawn_download(
                                asset.download_url,
                                asset.sha256,
                                tag.clone(),
                            ));
                        }
                    }
                });
                #[cfg(target_os = "macos")]
                if missing_asset {
                    ui.label(
                        RichText::new("Manual installation required.")
                            .size(11.0)
                            .color(pal::TEXT_DIM()),
                    );
                }
            }
            Some(UpdateCheck::Error(e)) => {
                ui.colored_label(pal::RED(), "Update check failed. Try again.");
                egui::CollapsingHeader::new("Check error details").show(ui, |ui| {
                    ui.label(e);
                });
            }
            None => {}
        }
        #[cfg(target_os = "macos")]
        {
            if self.update_download_rx.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Verifying update…");
                });
            }
            if let Some(error) = &self.update_download_error {
                ui.colored_label(pal::RED(), "Update failed. Current app unchanged.");
                egui::CollapsingHeader::new("Update error details").show(ui, |ui| {
                    ui.label(error);
                });
            }
            if let Some(ready) = &self.update_ready {
                ui.colored_label(
                    pal::GREEN(),
                    format!(
                        "Version {} verified",
                        update::version_label(&ready.release_tag)
                    ),
                );
                ui.label(
                    RichText::new("Restarts Keyjitsu. Your data is preserved.")
                        .size(11.0)
                        .color(pal::TEXT_DIM()),
                );
                let blocker = update_install_blocker(
                    self.setup_busy,
                    self.build_busy,
                    self.flash_in_progress() || flash_is_writing(self.flash_state.as_ref()),
                );
                if let Some(reason) = blocker {
                    ui.colored_label(pal::AMBER(), reason);
                }
                if ui
                    .add_enabled(
                        blocker.is_none(),
                        egui::Button::new("Install update and restart"),
                    )
                    .clicked()
                {
                    let staged = ready.clone();
                    self.diagnostics.record(
                        "update",
                        "install_requested",
                        update::version_label(&staged.release_tag),
                    );
                    match crate::macos_updater::begin_install(&staged) {
                        Ok(()) => {
                            self.diagnostics.record("update", "helper_started", "");
                            self.egui_ctx
                                .send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        Err(error) => {
                            self.diagnostics.record(
                                "update",
                                "install_failed",
                                &format!("{error:#}"),
                            );
                            self.update_download_error = Some(format!("{error:#}"));
                        }
                    }
                }
            }
        }
        egui::CollapsingHeader::new("Diagnostics").show(ui, |ui| {
            ui.weak("Local logs only. No keystroke logging.");
            if let Some(directory) = self
                .diagnostics
                .directory()
                .map(std::path::Path::to_path_buf)
            {
                if ui
                    .add_enabled(directory.is_dir(), egui::Button::new("Open logs"))
                    .clicked()
                {
                    if let Err(error) = crate::platform::reveal_path(&directory) {
                        self.diagnostics
                            .record("app", "open_logs_failed", &format!("{error:#}"));
                    }
                }
            }
            if self.diagnostics.error().is_some() {
                ui.colored_label(pal::AMBER(), "Diagnostic log unavailable.");
            }
        });
    }

    fn cpu_chart(&self, ui: &mut egui::Ui) {
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), 128.0),
            egui::Sense::hover(),
        );
        let painter = ui.painter_at(rect);
        let plot = rect.shrink2(egui::vec2(4.0, 10.0));
        let ceiling = (self
            .perf_history
            .iter()
            .map(|(_, v)| *v)
            .fold(10.0_f32, f32::max)
            / 10.0)
            .ceil()
            * 10.0;
        for fraction in [0.0, 0.5, 1.0] {
            let y = plot.bottom() - fraction * plot.height();
            painter.hline(
                plot.left()..=plot.right() - 52.0,
                y,
                egui::Stroke::new(1.0_f32, pal::BORDER()),
            );
            painter.text(
                egui::pos2(plot.right(), y),
                egui::Align2::RIGHT_CENTER,
                format!("{:.0}%", ceiling * fraction),
                egui::FontId::proportional(12.0),
                pal::TEXT_DIM(),
            );
        }
        let mut last = None;
        for &(time, value) in &self.perf_history {
            let age = self.perf_tick.duration_since(time).as_secs_f32();
            let point = egui::pos2(
                plot.right() - 52.0 - age / 60.0 * (plot.width() - 52.0),
                plot.bottom() - value / ceiling * plot.height(),
            );
            if let Some((prev_time, prev)) = last {
                // Leave gaps across sleep and long pauses in rendering.
                if time.duration_since(prev_time) < Duration::from_secs(3) {
                    painter
                        .line_segment([prev, point], egui::Stroke::new(2.0_f32, pal::VIOLET_HI()));
                }
            }
            last = Some((time, point));
        }
        if let Some((_, point)) = last {
            painter.circle_filled(point, 4.0, pal::CYAN());
        } else {
            painter.text(
                plot.center_top() + egui::vec2(0.0, plot.height() * 0.25),
                egui::Align2::CENTER_CENTER,
                "Waiting for the first CPU sample…",
                egui::FontId::proportional(14.0),
                pal::TEXT_MUTED(),
            );
        }
    }

    pub(super) fn ui_performance(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let reading = if self.perf_history.is_empty() {
                "—".to_owned()
            } else {
                format!("{:.1}%", self.perf_live)
            };
            ui.label(
                RichText::new(reading)
                    .strong()
                    .size(32.0)
                    .color(pal::TEXT()),
            );
            ui.weak("of one core · last 60 seconds");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                status_pill(ui, &self.perf_state().label(), pal::TEXT_MUTED());
            });
        });
        self.cpu_chart(ui);
        ui.add_space(6.0);
        if toggle_row(ui, "Show CPU in sidebar", &mut self.show_cpu_header) {
            let show = self.show_cpu_header;
            self.persist_config("saving CPU display preference", move |cfg| {
                cfg.show_cpu_header = show;
            });
        }
        ui.add_space(6.0);

        ui.separator();
        ui.add_space(6.0);
        if let Some(run) = &self.perf_run {
            let now = Instant::now();
            let (phase, remaining) = if run.phases.is_empty() {
                (
                    "5-min sample".to_string(),
                    run.end_at.saturating_duration_since(now),
                )
            } else {
                (
                    format!("compare · {}", run.phases[run.phase_i].label),
                    run.phase_until.saturating_duration_since(now),
                )
            };
            let n = run.samples.len();
            let mut stop = false;
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new(format!("Recording · {phase}")).color(pal::VIOLET_HI()));
                ui.weak(format!("{}s left · {n} samples", remaining.as_secs()));
                stop = ui.button("Stop").clicked();
            });
            if stop {
                self.finish_perf();
            }
        } else {
            ui.columns(2, |cols| {
                if cols[0]
                    .add(
                        egui::Button::new(
                            RichText::new("Start 5-min sample").color(Color32::WHITE),
                        )
                        .fill(pal::VIOLET()),
                    )
                    .clicked()
                {
                    self.start_perf_observe();
                }
                cols[0].weak("Record average and peak CPU as you work.");
                if cols[1].button("Compare modes").clicked() {
                    self.start_perf_compare();
                }
                cols[1].weak("Cycle through lighting and minimap modes for 12 seconds each.");
            });
        }

        if let Some(sum) = &self.perf_last {
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(6.0);
            ui.label(RichText::new("Last results").strong());
            ui.weak(format!("{} samples over {}s", sum.n, sum.secs));
            ui.horizontal(|ui| {
                ui.label(format!("overall avg {:.1}%", sum.avg));
                ui.separator();
                ui.label(format!("peak {:.1}%", sum.max));
            });
            ui.add_space(6.0);
            let scale = sum.modes.iter().map(|m| m.max).fold(1.0f32, f32::max);
            egui::Grid::new("perf_modes")
                .num_columns(3)
                .spacing([14.0, 6.0])
                .striped(true)
                .show(ui, |ui| {
                    ui.strong("mode");
                    ui.strong("avg");
                    ui.strong("peak");
                    ui.end_row();
                    for m in &sum.modes {
                        ui.label(&m.label).on_hover_text(format!("{} samples", m.n));
                        // avg as a small bar + number
                        ui.horizontal(|ui| {
                            perf_bar(ui, m.avg / scale, pal::VIOLET());
                            ui.label(format!("{:.1}%", m.avg));
                        });
                        ui.horizontal(|ui| {
                            perf_bar(ui, m.max / scale, pal::AMBER());
                            ui.label(format!("{:.1}%", m.max));
                        });
                        ui.end_row();
                    }
                });
        }
    }

    pub(super) fn ui_rgb_effects(&mut self, ui: &mut egui::Ui) {
        if self.connected.is_none() {
            ui.weak("Connect the keyboard to change active RGB.");
            return;
        }

        let Ok(mut a) = self.anim.lock() else { return };
        let before = (
            a.effect,
            a.color,
            a.speed,
            a.brightness,
            a.press_effect,
            a.press_color,
            a.custom_name.clone(),
            a.custom_replace_base,
        );

        let render_board = |ui: &mut egui::Ui, a: &mut Anim| {
            ui.label(RichText::new("BOARD").size(10.5).color(pal::TEXT_DIM()));
            ui.add_space(3.0);
            let sel_text = if a.effect == Effect::Custom {
                format!("★ {}", a.custom_name)
            } else {
                a.effect.label().to_string()
            };
            egui::ComboBox::from_id_salt("rgbfx")
                .width(210.0)
                .selected_text(sel_text)
                .show_ui(ui, |ui| {
                    for (effect, label) in Effect::ALL {
                        if ui.selectable_value(&mut a.effect, effect, label).changed()
                            && effect != Effect::Custom
                        {
                            a.custom_name.clear();
                            a.custom.clear();
                            a.custom_replace_base = false;
                        }
                    }
                    let sequence_fx = self
                        .custom_fx
                        .iter()
                        .filter(|c| c.preset.is_none())
                        .collect::<Vec<_>>();
                    if !sequence_fx.is_empty() {
                        ui.separator();
                    }
                    for custom in sequence_fx {
                        let selected = a.effect == Effect::Custom && a.custom_name == custom.name;
                        if ui
                            .selectable_label(selected, format!("★ {}", custom.name))
                            .clicked()
                        {
                            a.effect = Effect::Custom;
                            a.custom = custom.steps.clone();
                            a.custom_name = custom.name.clone();
                            a.speed = custom.speed;
                            a.custom_replace_base =
                                matches!(custom.background, config::FxBackgroundMode::Blackout);
                        }
                    }
                });
            ui.add_space(6.0);
            if a.effect.uses_color() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Color").size(11.0).color(pal::TEXT_DIM()));
                    ui.color_edit_button_srgb(&mut a.color);
                });
            }
            if a.effect != Effect::Off {
                ui.label(RichText::new("Speed").size(10.5).color(pal::TEXT_DIM()));
                ui.add_sized(
                    [210.0, 18.0],
                    egui::Slider::new(&mut a.speed, 0.2..=3.0).show_value(false),
                );
            }
            ui.label(
                RichText::new("Brightness")
                    .size(10.5)
                    .color(pal::TEXT_DIM()),
            );
            ui.add_sized(
                [210.0, 18.0],
                egui::Slider::new(&mut a.brightness, 0.05..=1.0).show_value(false),
            );
        };

        let render_press = |ui: &mut egui::Ui, a: &mut Anim| {
            ui.label(
                RichText::new("ON KEY PRESS")
                    .size(10.5)
                    .color(pal::TEXT_DIM()),
            );
            ui.add_space(3.0);
            egui::ComboBox::from_id_salt("pressfx")
                .width(210.0)
                .selected_text(a.press_effect.label())
                .show_ui(ui, |ui| {
                    for (effect, label) in rgb_anim::PressEffect::ALL {
                        ui.selectable_value(&mut a.press_effect, effect, label);
                    }
                });
            if a.press_effect != rgb_anim::PressEffect::None {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Color").size(11.0).color(pal::TEXT_DIM()));
                    ui.color_edit_button_srgb(&mut a.press_color);
                });
            }
            ui.add_space(4.0);
            ui.label(
                RichText::new("Global fallback for keys without their own Layout assignment.")
                    .size(10.5)
                    .color(pal::TEXT_DIM()),
            );
        };

        if ui.available_width() >= 520.0 {
            ui.columns(2, |cols| {
                render_board(&mut cols[0], &mut a);
                render_press(&mut cols[1], &mut a);
            });
        } else {
            render_board(ui, &mut a);
            ui.add_space(10.0);
            ui.separator();
            ui.add_space(8.0);
            render_press(ui, &mut a);
        }

        let owns_leds = a.effect != Effect::Off;
        let after = (
            a.effect,
            a.color,
            a.speed,
            a.brightness,
            a.press_effect,
            a.press_color,
            a.custom_name.clone(),
            a.custom_replace_base,
        );
        let rgb = (after != before).then(|| config::RgbState {
            effect: a.effect,
            color: a.color,
            speed: a.speed,
            brightness: a.brightness,
            press_effect: a.press_effect,
            press_color: a.press_color,
            custom_name: a.custom_name.clone(),
        });
        drop(a);

        if owns_leds {
            self.sync_glow = false;
        }
        if let Some(rgb) = rgb {
            self.persist_config("saving RGB settings", move |cfg| {
                cfg.rgb = rgb;
            });
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn clear_guard_verification(&mut self) {
        self.guard_test_rx = None;
        self.guard_test_result = None;
        self.guard_test_started = None;
    }

    #[cfg(target_os = "macos")]
    pub(super) fn set_guard_enabled(&mut self, enabled: bool) {
        if self.guard_enabled == enabled {
            return;
        }
        self.guard_enabled = enabled;
        self.guard_error = None;
        self.clear_guard_verification();
        if !enabled {
            // Drop immediately so the built-in keyboard is restored on the
            // same click instead of waiting for the next reconciliation tick.
            self.guard = None;
            self.guard_hidutil_ok = false;
        }
        self.persist_config("saving keyboard guard preference", move |cfg| {
            cfg.guard_enabled = enabled;
        });
    }

    #[cfg(target_os = "macos")]
    pub(super) fn guard_indicator(&self) -> (String, Color32, String) {
        use crate::macos_guard_test::GuardTestOutcome;

        if !self.guard_enabled {
            return (
                "Guard · off".into(),
                pal::TEXT_DIM(),
                "Built-in keyboard guard is off.".into(),
            );
        }
        if let Some(e) = &self.guard_error {
            return (
                "Guard · failed".into(),
                pal::RED(),
                format!("Guard failed: {e}"),
            );
        }
        if self.guard.is_none() {
            return if self.connected.is_some() {
                (
                    "Guard · starting".into(),
                    pal::AMBER(),
                    "Guard is enabled and waiting for the remap to engage.".into(),
                )
            } else {
                (
                    "Guard · armed".into(),
                    pal::TEXT_DIM(),
                    "Guard is enabled and will engage when the Voyager connects.".into(),
                )
            };
        }
        if !self.guard_hidutil_ok {
            return (
                "Guard · failed".into(),
                pal::RED(),
                "hidutil no longer reports the remap as applied.".into(),
            );
        }

        match self.guard_test_result {
            Some(GuardTestOutcome::Blocked) => (
                "Guard · verified".into(),
                pal::GREEN(),
                "Functional test confirmed that no key press reached macOS during the test window.".into(),
            ),
            Some(GuardTestOutcome::Leaked) => (
                "Guard · leak detected".into(),
                pal::RED(),
                "A functional test detected a key press getting through the built-in keyboard guard.".into(),
            ),
            Some(GuardTestOutcome::PermissionNeeded) => (
                "Guard · unverified".into(),
                pal::AMBER(),
                "The remap is applied, but Input Monitoring permission is needed for a functional test.".into(),
            ),
            None => (
                "Guard · unverified".into(),
                pal::AMBER(),
                "hidutil reports the remap as applied, but that does not prove the built-in keyboard is blocked. Run Test the guard in Settings.".into(),
            ),
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn ui_guard(&mut self, ui: &mut egui::Ui) {
        #[cfg(target_os = "macos")]
        {
            let mut enabled = self.guard_enabled;
            if toggle_row(
                ui,
                "Disable built-in keyboard while connected",
                &mut enabled,
            ) {
                self.set_guard_enabled(enabled);
            }
            let (label, color, hover) = self.guard_indicator();
            let details = if let Some(g) = &self.guard {
                format!("{hover}\nDevice: {}", g.describe())
            } else {
                hover
            };
            ui.colored_label(color, label).on_hover_text(details);
            if let Some(e) = &self.guard_error {
                ui.colored_label(pal::RED(), e);
            }
            if self.guard.is_some() {
                self.ui_guard_test(ui);
            }
            egui::CollapsingHeader::new("Manual recovery").show(ui, |ui| {
                ui.weak("Keys are restored on disconnect, disable, quit or reboot. After a force quit, use this command:");
                let mut cmd = crate::macos_kb::restore_command();
                ui.add(
                    egui::TextEdit::singleline(&mut cmd)
                        .desired_width(f32::INFINITY)
                        .font(egui::TextStyle::Monospace),
                );
            });
        }
        #[cfg(not(target_os = "macos"))]
        ui.weak("(macOS only)");
    }

    /// The functional self-test: hidutil can report its remap as fully
    /// applied while the built-in keyboard still leaks key presses through a
    /// lower HID layer hidutil cannot reach (confirmed on real hardware).
    /// This listens system-wide for a moment to give a real yes/no answer.
    #[cfg(target_os = "macos")]
    pub(super) fn ui_guard_test(&mut self, ui: &mut egui::Ui) {
        use crate::macos_guard_test::GuardTestOutcome;
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(4.0);
        ui.label(
            RichText::new("Guard test")
                .strong()
                .size(12.5)
                .color(pal::TEXT()),
        );
        ui.label(
            RichText::new("Verify that the built-in keyboard is blocked.")
                .size(11.0)
                .color(pal::TEXT_DIM()),
        );
        ui.add_space(4.0);
        if self.guard_test_rx.is_some() {
            let left = self
                .guard_test_started
                .map(|t| 6u64.saturating_sub(t.elapsed().as_secs()))
                .unwrap_or(0);
            ui.horizontal(|ui| {
                ui.spinner();
                ui.colored_label(
                    pal::AMBER(),
                    format!("Press a built-in keyboard key ({left}s)."),
                );
            });
            return;
        }
        match self.guard_test_result {
            Some(GuardTestOutcome::Blocked) => {
                ui.colored_label(pal::GREEN(), "No key presses reached macOS.");
                if ui.button("Test again").clicked() {
                    self.start_guard_test();
                }
            }
            Some(GuardTestOutcome::Leaked) => {
                ui.colored_label(
                    pal::RED(),
                    "A key press got through. Guard is not fully effective.",
                );
                ui.label(
                    RichText::new("Do not rely on the guard alone. Avoid accidental presses on the built-in keyboard.")
                        .size(11.0)
                        .color(pal::TEXT_MUTED()),
                );
                if ui.button("Test again").clicked() {
                    self.start_guard_test();
                }
            }
            Some(GuardTestOutcome::PermissionNeeded) => {
                ui.colored_label(pal::AMBER(), "Input Monitoring permission required.");
                ui.horizontal(|ui| {
                    if ui.button("Open Input Monitoring settings").clicked() {
                        if let Err(e) = crate::platform::open_url(
                            "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent",
                        ) {
                            self.guard_error =
                                Some(format!("could not open Input Monitoring settings: {e:#}"));
                        }
                    }
                    if ui.button("Test again").clicked() {
                        self.start_guard_test();
                    }
                });
                ui.label(
                    RichText::new("Enable Keyjitsu, restart it, then test again.")
                        .size(11.0)
                        .color(pal::TEXT_MUTED()),
                );
            }
            None => {
                if ui
                    .add(
                        egui::Button::new(RichText::new("⚡ Test the guard").color(Color32::WHITE))
                            .fill(pal::VIOLET()),
                    )
                    .clicked()
                {
                    self.start_guard_test();
                }
            }
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn start_guard_test(&mut self) {
        self.guard_test_result = None;
        self.guard_test_started = Some(Instant::now());
        self.guard_test_rx = Some(crate::macos_guard_test::spawn_test(Duration::from_secs(6)));
    }

    pub(super) fn ui_autolayer(&mut self, ui: &mut egui::Ui) {
        #[cfg(target_os = "macos")]
        {
            if toggle_row(ui, "Enable autolayer", &mut self.autolayer_enabled) {
                let enabled = self.autolayer_enabled;
                self.persist_config("saving autolayer preference", move |cfg| {
                    cfg.autolayer_enabled = enabled;
                });
            }
            // Live feedback: what the frontmost app is and whether a rule hits.
            if self.autolayer_enabled {
                if let Some(front) = crate::cmd_autolayer::frontmost_app() {
                    let hit = self
                        .rules
                        .iter()
                        .find(|r| crate::cmd_autolayer::rule_matches_app(&front, r));
                    ui.horizontal(|ui| {
                        ui.weak("frontmost:");
                        ui.label(
                            RichText::new(&front.bundle)
                                .size(11.5)
                                .monospace()
                                .color(pal::TEXT_MUTED()),
                        );
                        match hit {
                            Some(r) => ui.colored_label(
                                pal::GREEN(),
                                format!("→ {}", self.layer_name(r.layer)),
                            ),
                            None => ui.weak("→ base"),
                        };
                    });
                }
            }
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);

            let names: Vec<String> = (0..self.layer_count())
                .map(|n| self.layer_name(n))
                .collect();
            let mut remove: Option<usize> = None;
            if self.rules.is_empty() && names.len() > 1 {
                ui.label(RichText::new("Choose your first app").strong().size(18.0));
                ui.weak("Pick a running app, choose the layer to activate and save the rule.");
                ui.add_space(6.0);
            }
            egui::Grid::new("rules")
                .num_columns(4)
                .spacing([10.0, 6.0])
                .show(ui, |ui| {
                    if !self.rules.is_empty() {
                        ui.strong("App bundle ID contains");
                        ui.strong("Command contains (optional)");
                        ui.strong("Switch to layer");
                        ui.strong("");
                        ui.end_row();
                    }
                    for (i, rule) in self.rules.iter_mut().enumerate() {
                        if ui
                            .add(egui::TextEdit::singleline(&mut rule.bundle).desired_width(210.0))
                            .changed()
                        {
                            self.rules_dirty = true;
                        }
                        let mut command = rule.command.clone().unwrap_or_default();
                        if ui
                            .add(egui::TextEdit::singleline(&mut command).desired_width(220.0))
                            .changed()
                        {
                            rule.command = (!command.trim().is_empty()).then_some(command);
                            self.rules_dirty = true;
                        }
                        egui::ComboBox::from_id_salt(("rule_layer", i))
                            .selected_text(
                                names
                                    .get(rule.layer as usize)
                                    .cloned()
                                    .unwrap_or_else(|| format!("Layer {}", rule.layer)),
                            )
                            .show_ui(ui, |ui| {
                                for (n, nm) in names.iter().enumerate() {
                                    if ui
                                        .selectable_value(
                                            &mut rule.layer,
                                            n as u8,
                                            format!("{n} · {nm}"),
                                        )
                                        .changed()
                                    {
                                        self.rules_dirty = true;
                                    }
                                }
                            });
                        if ui.button("✕").clicked() {
                            remove = Some(i);
                        }
                        ui.end_row();
                    }
                });
            if let Some(i) = remove {
                self.rules.remove(i);
                self.rules_dirty = true;
            }
            ui.add_space(6.0);

            // Add a rule from a running app (no need to know bundle ids).
            if self.layer_count() <= 1 {
                ui.weak("Add a non-base layer before creating Autolayer rules.");
            } else {
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("add_running")
                        .selected_text("＋ Add from running app…")
                        .width(240.0)
                        .show_ui(ui, |ui| {
                            for (name, bundle) in crate::cmd_autolayer::running_apps() {
                                if ui
                                    .selectable_label(false, format!("{name}  ·  {bundle}"))
                                    .clicked()
                                {
                                    self.rules.push(AutolayerRule {
                                        bundle,
                                        command: None,
                                        layer: 1,
                                    });
                                    self.rules_dirty = true;
                                }
                            }
                        });
                    if ui.button("＋ Blank rule").clicked() {
                        self.rules.push(AutolayerRule {
                            bundle: String::new(),
                            command: None,
                            layer: 1,
                        });
                        self.rules_dirty = true;
                    }
                });
            }

            if self.rules_dirty {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Save & apply").color(Color32::WHITE))
                                .fill(pal::VIOLET()),
                        )
                        .clicked()
                    {
                        let rules = self.rules.clone();
                        if self.persist_config("saving autolayer rules", move |cfg| {
                            cfg.autolayer_rules = rules;
                        }) {
                            self.rules_dirty = false;
                            self.autolayer = None;
                        }
                    }
                    status_pill(ui, "unsaved rules", pal::AMBER());
                });
            }

            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let reload = ui
                    .add_enabled(!self.rules_dirty, egui::Button::new("Reload config"))
                    .on_hover_text("Reload rules without restarting.");
                if reload.clicked() {
                    if let Err(e) = self.reload_autolayer_config_from_disk() {
                        self.persist_error = Some(format!("reloading Autolayer config: {e:#}"));
                    }
                }
                ui.weak("External config changes reload automatically.");
            });
        }
        #[cfg(not(target_os = "macos"))]
        ui.weak("(macOS only)");
    }
}
