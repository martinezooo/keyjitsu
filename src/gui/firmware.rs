//! Firmware build/flash workflow and firmware-status controls.
//!
//! This module owns the irreversible path: compose desired state, persist its
//! identity, build QMK firmware, flash it, and confirm the reconnect marker.

use super::*;

impl App {
    pub(super) fn flash_in_progress(&self) -> bool {
        self.flash_rx.is_some()
            && matches!(
                self.flash_state,
                None | Some(FlashState::Downloading)
                    | Some(FlashState::WaitingForBootloader)
                    | Some(FlashState::Working { .. })
            )
    }

    pub(super) fn start_flash_job(
        &mut self,
        input: Option<String>,
        latest: bool,
        expected_state: Option<String>,
    ) {
        if self.setup_busy
            || self.flash_in_progress()
            || (self.build_busy && expected_state.is_none())
        {
            return;
        }
        self.diagnostics.record(
            "flash",
            "started",
            &format!(
                "mode={} expected_state={}",
                if latest {
                    "oryx_latest"
                } else if expected_state.is_some() {
                    "local_build"
                } else {
                    "file_or_url"
                },
                expected_state.as_deref().unwrap_or("unknown")
            ),
        );
        self.expected_firmware_generation = expected_state.as_ref().and(self.connection_generation);
        self.expected_firmware_state = expected_state;
        self.flash_write_completed = false;
        self.flash_state = None;
        self.flash_cancel = Arc::new(AtomicBool::new(false));
        let current_serial = latest
            .then(|| self.connected.as_ref().map(|(_, serial)| serial.clone()))
            .flatten();
        self.flash_rx = Some(worker::spawn_flash(
            input,
            latest,
            current_serial,
            self.flash_cancel.clone(),
            self.egui_ctx.clone(),
        ));
    }

    pub(super) fn confirm_expected_firmware(&mut self, generation: u64, reported: Option<&str>) {
        if !self.flash_write_completed {
            return;
        }
        if !is_post_flash_generation(self.expected_firmware_generation, generation) {
            return;
        }
        let Some(expected) = self.expected_firmware_state.take() else {
            return;
        };
        self.expected_firmware_generation = None;
        self.flash_write_completed = false;

        match confirm_firmware_state(&expected, reported) {
            FirmwareConfirmation::Confirmed => {
                self.diagnostics
                    .record("flash", "confirmed", &format!("state={expected}"));
                self.build_phase = "Firmware confirmed ✓".into();
                self.build_result =
                    Some(Ok("Firmware flashed and confirmed by the keyboard.".into()));
                self.trigger_keyjitsu_signature();
            }
            FirmwareConfirmation::Mismatch => {
                self.diagnostics.record(
                    "flash",
                    "state_mismatch",
                    &format!(
                        "expected={expected} reported={}",
                        reported.unwrap_or("none")
                    ),
                );
                self.build_phase = "Firmware not confirmed".into();
                self.build_result = Some(Err(
                    "The keyboard reconnected with a different firmware state. Pending changes were kept.".into(),
                ));
            }
        }
    }

    pub(super) fn flash_last_build(&mut self) {
        if self.build_busy || self.setup_busy || self.flash_in_progress() {
            return;
        }
        let Some(bin) = self.last_build_bin.clone() else {
            return;
        };
        let Some(state_id) = self.last_build_state_id.clone() else {
            return;
        };

        self.build_busy = true;
        self.build_open = true;
        self.build_phase = "Flashing built firmware…".into();
        self.build_progress = 0.97;
        self.build_result = None;
        self.start_flash_job(
            Some(bin.to_string_lossy().into_owned()),
            false,
            Some(state_id),
        );
    }

    pub(super) fn start_local_build(&mut self, flash_after: bool) {
        // Don't start a build while one is running, or on top of a flash that's
        // still writing to the device (would spawn a second concurrent flasher).
        if self.build_busy || self.setup_busy || self.flash_in_progress() {
            return;
        }
        if let Some(reason) = self.publish_blocker() {
            self.diagnostics.record("build", "blocked", &reason);
            self.build_open = true;
            self.build_phase = "Build blocked".into();
            self.build_result = Some(Err(reason));
            return;
        }
        let Some((_, serial)) = &self.connected else {
            return;
        };
        let Ok(id) = LayoutId::from_serial(serial) else {
            return;
        };
        if self.unsaved_glow_count() > 0 && !self.save_glow() {
            self.diagnostics
                .record("build", "blocked", "could not save pending glow changes");
            self.build_open = true;
            self.build_busy = false;
            self.build_phase = "Save failed".into();
            self.build_result = Some(Err(
                "Could not save the glow draft before building firmware.".into(),
            ));
            return;
        }

        self.build_state_id = None;
        self.expected_firmware_state = None;
        self.expected_firmware_generation = None;
        self.flash_write_completed = false;
        self.last_build_bin = None;
        self.last_build_state_id = None;
        self.build_result = None;

        let n_keys = self.geometry().len();
        let oryx = self.oryx_layer_count();
        let (mut full_edits, mut full_dances) = self.desired_firmware_maps();
        for code in full_edits.values_mut() {
            *code = crate::key_action::canonicalize_qmk_code(code);
        }
        for slots in full_dances.values_mut() {
            for slot in slots.iter_mut().flatten() {
                *slot = crate::key_action::canonicalize_qmk_code(slot);
            }
        }

        let invalid_edit = full_edits
            .keys()
            .chain(full_dances.keys())
            .find(|(layer, key)| *layer >= oryx || *key >= n_keys)
            .copied();
        let invalid_custom = self
            .custom_layers
            .iter()
            .enumerate()
            .find_map(|(layer, custom)| {
                let mut seen = std::collections::HashSet::new();
                custom.keys.iter().find_map(|entry| {
                    let key = entry.key as usize;
                    (key >= n_keys || entry.code.trim().is_empty() || !seen.insert(entry.key))
                        .then_some((oryx + layer as u8, key))
                })
            });
        if let Some((layer, key)) = invalid_edit.or(invalid_custom) {
            self.diagnostics
                .record("build", "blocked", "invalid draft key state");
            self.build_open = true;
            self.build_phase = "Invalid state".into();
            self.build_result = Some(Err(format!(
                "Cannot build: invalid key state at layer {layer}, key {key}."
            )));
            return;
        }

        let state = FirmwareState::new(
            id.hash.clone(),
            id.revision.clone(),
            full_edits
                .iter()
                .map(|(&(layer, key), code)| FirmwareEdit {
                    layer,
                    key: key as u16,
                    code: code.clone(),
                })
                .collect(),
            full_dances
                .iter()
                .map(|(&(layer, key), slots)| FirmwareDance {
                    layer,
                    key: key as u16,
                    slots: slots.clone(),
                })
                .collect(),
            self.removed_layers.clone(),
            self.custom_layers.clone(),
            self.glow_work
                .iter()
                .map(|(&(layer, key), &glow)| FirmwareGlow {
                    layer,
                    key: key as u16,
                    glow,
                })
                .collect(),
        );
        let state_id = match state.save() {
            Ok(id) => id,
            Err(e) => {
                self.diagnostics
                    .record("build", "state_save_failed", &format!("{e:#}"));
                self.build_open = true;
                self.build_busy = false;
                self.build_phase = "Failed".into();
                self.build_result =
                    Some(Err(format!("could not persist firmware identity: {e:#}")));
                return;
            }
        };
        self.diagnostics.record(
            "build",
            "started",
            &format!("state={state_id} flash_after={flash_after}"),
        );
        self.build_state_id = Some(state_id.clone());
        let firmware_serial = format!(
            "{}/{}{}{}",
            id.hash,
            id.revision,
            firmware_state::SERIAL_MARKER,
            state_id
        );

        // Translate the complete effective state (layer, visual key) into QMK
        // LAYOUT positions for the local source patcher.
        let edits: Vec<KeyEdit> = full_edits
            .iter()
            .filter(|(&(_, key), _)| key < n_keys)
            .map(|(&(layer, key), code)| KeyEdit {
                layer,
                position: self.geometry().keys[key].layout_pos as usize,
                keycode: code.clone(),
            })
            .collect();
        let dances: Vec<crate::keymap::DanceSpec> = full_dances
            .iter()
            .filter(|(&(_, key), _)| key < n_keys)
            .map(|(&(layer, key), slots)| crate::keymap::DanceSpec {
                layer,
                position: self.geometry().keys[key].layout_pos as usize,
                tap: slots[0].clone(),
                hold: slots[1].clone(),
                double_tap: slots[2].clone(),
                tap_hold: slots[3].clone(),
            })
            .collect();
        // User-authored layers → new LAYOUT blocks (keys visual→LAYOUT pos).
        let new_layers: Vec<localbuild::NewLayer> = self
            .custom_layers
            .iter()
            .enumerate()
            .map(|(i, cl)| localbuild::NewLayer {
                position: oryx + i as u8,
                keys: cl
                    .keys
                    .iter()
                    .map(|k| {
                        (
                            self.geometry().keys[k.key as usize].layout_pos as usize,
                            crate::key_action::canonicalize_qmk_code(&k.code),
                        )
                    })
                    .collect(),
            })
            .collect();
        let glow: Vec<localbuild::GlowEdit> = self
            .glow_work
            .iter()
            .filter(|((layer, key), glow)| {
                *key < n_keys
                    && (*layer < oryx || (*layer < self.layer_count() && glow.indicator.is_some()))
            })
            .map(|(&(layer, key), &glow)| localbuild::GlowEdit {
                layer,
                // Oryx `ledmap` follows visual key/LED order, not LAYOUT order.
                led: key,
                glow,
            })
            .collect();
        self.build_log.clear();
        if self.device_state_kind() == DeviceStateKind::OryxBaseline {
            self.diagnostics.record(
                "build",
                "warning",
                "building from Oryx baseline; untracked custom changes cannot be reconstructed",
            );
            self.build_log.push_str(
                "WARNING: building from the Oryx baseline. Existing untracked custom firmware changes cannot be reconstructed from the device.\n",
            );
        }
        self.build_busy = true;
        self.build_flash_after = flash_after;
        self.build_open = true;
        self.build_phase = "Starting…".into();
        self.build_progress = 0.02;
        self.build_compiles = 0;
        self.build_result = None;
        // Clear any terminal flash state from a PREVIOUS run so the modal
        // doesn't immediately read "Flashed ✓" over a build that's still going.
        self.flash_state = None;
        self.flash_rx = None;
        self.build_cancel = Arc::new(AtomicBool::new(false));
        self.build_rx = Some(localbuild::spawn_build(
            localbuild::BuildSpec {
                revision: id.revision.clone(),
                edits,
                dances,
                removed_layers: self.removed_layers.clone(),
                new_layers,
                glow,
                firmware_serial: Some(firmware_serial),
            },
            self.build_cancel.clone(),
            self.egui_ctx.clone(),
        ));
    }

    /// Why "Build & flash" cannot run right now, in plain words (None = it can).
    /// The publish bar shows this next to the disabled button so the user never
    /// has to guess.
    pub(super) fn publish_blocker(&self) -> Option<String> {
        if self.setup_busy {
            return Some("Managed QMK setup is running.".into());
        }
        if self.build_busy {
            return Some("A firmware build is already running.".into());
        }
        if self.flash_in_progress() {
            return Some("Flashing is in progress.".into());
        }
        if self.connected.is_none() {
            return Some("Connect Voyager and quit Keymapp.".into());
        }
        match self.device_state_kind() {
            DeviceStateKind::MissingFirmwareState => {
                return Some("Firmware state missing. Restore a matching backup.".into());
            }
            DeviceStateKind::UnknownDeviceIdentity => {
                return Some("Unrecognized firmware. Building is blocked.".into());
            }
            _ => {}
        }
        let matching_layout = self
            .connected
            .as_ref()
            .and_then(|(_, serial)| LayoutId::from_serial(serial).ok())
            .is_some_and(|id| {
                self.layout.as_ref().is_some_and(|layout| {
                    layout.hash_id == id.hash && layout.revision.hash_id == id.revision
                })
            });
        if !matching_layout {
            return Some("Matching Oryx layout unavailable. Reconnect and try again.".into());
        }
        if self.active_profile.is_some()
            && !self
                .profile_state
                .as_ref()
                .is_some_and(|state| self.profile_matches_layout(state))
        {
            return Some("Select a firmware profile matching this keyboard.".into());
        }
        if !self.env.is_ready() {
            let mut missing = Vec::new();
            if !self.env.qmk_cli {
                missing.push("QMK build tools");
            }
            if self.env.managed && !self.env.make {
                missing.push("make");
            }
            if self.env.managed && !self.env.verified {
                missing.push("setup verification");
            }
            if !self.env.arm_gcc {
                missing.push("arm-gcc");
            }
            if self.env.firmware_dir.is_none() {
                missing.push("qmk_firmware tree");
            }
            return Some(format!(
                "Firmware setup required. Missing: {}. See Settings → Firmware build.",
                missing.join(", ")
            ));
        }
        None
    }

    /// One persistent publication bar for the Layout workspace. Every change
    /// description comes from the same canonical diff used by the build.
    pub(super) fn ui_publish_bar(&mut self, ui: &mut egui::Ui) {
        let pending_items = self.pending_firmware_change_items();
        let pending = pending_items.len();
        let blocker = if pending > 0 {
            self.publish_blocker()
        } else {
            None
        };
        let mut jump: Option<(u8, Option<usize>)> = None;
        let glow_unsaved = self.unsaved_glow_count();
        let unknown_state = matches!(
            self.device_state_kind(),
            DeviceStateKind::MissingFirmwareState | DeviceStateKind::UnknownDeviceIdentity
        );
        let flashing = matches!(
            self.flash_state,
            Some(
                FlashState::Working { .. }
                    | FlashState::WaitingForBootloader
                    | FlashState::Downloading
            )
        );

        ui.horizontal(|ui| {
            let (title, detail, color) = if flashing {
                (
                    "Writing firmware",
                    "Keep Keyjitsu open and the keyboard connected.",
                    pal::AMBER(),
                )
            } else if unknown_state {
                match self.device_state_kind() {
                    DeviceStateKind::MissingFirmwareState => (
                        "Firmware state missing",
                        "Voyager connected. Restore a matching backup.",
                        pal::AMBER(),
                    ),
                    _ => (
                        "Unrecognized firmware",
                        "Voyager connected. Building is blocked.",
                        pal::AMBER(),
                    ),
                }
            } else if pending > 0 {
                match &blocker {
                    Some(reason) => (
                        "Draft ready · action required",
                        reason.as_str(),
                        pal::AMBER(),
                    ),
                    None => (
                        "Draft ready",
                        "Review changes before publishing.",
                        pal::AMBER(),
                    ),
                }
            } else if self.firmware_state_verified() {
                (
                    "Keyboard is up to date",
                    "No unpublished firmware changes.",
                    pal::GREEN(),
                )
            } else if self.device_state_kind() == DeviceStateKind::RecoveredLocalBuild {
                (
                    "Local state restored",
                    "No unpublished firmware changes.",
                    pal::GREEN(),
                )
            } else {
                (
                    "No unpublished changes",
                    "Select a key or layer to start editing.",
                    pal::TEXT_MUTED(),
                )
            };

            status_dot(ui, color == pal::GREEN());
            // Leave room for the Review / Build buttons on the right; long
            // reasons truncate here and show in full on hover.
            let text_w = (ui.available_width() - 400.0).max(180.0);
            ui.vertical(|ui| {
                ui.set_max_width(text_w);
                ui.add(
                    egui::Label::new(RichText::new(title).strong().size(12.5).color(color))
                        .truncate(),
                );
                ui.add(
                    egui::Label::new(RichText::new(detail).size(10.5).color(pal::TEXT_DIM()))
                        .truncate(),
                )
                .on_hover_text(detail);
            });

            if pending > 0 {
                ui.add_space(8.0);
                // Clicking walks through the changed keys one by one: it
                // switches to the right layer and selects the key. The ▾ menu
                // lists them all for direct access.
                let review = ui
                    .button(
                        RichText::new(format!(
                            "Review {pending} change{}",
                            if pending == 1 { "" } else { "s" }
                        ))
                        .strong()
                        .color(pal::AMBER()),
                    )
                    .on_hover_text("Jump to the next changed key.");
                if review.clicked() {
                    let targets: Vec<_> = pending_items.iter().filter_map(|c| c.target).collect();
                    if !targets.is_empty() {
                        let idx = self.review_cursor % targets.len();
                        jump = Some(targets[idx]);
                        self.review_cursor = idx + 1;
                    }
                }
                ui.menu_button(RichText::new("▾").strong().color(pal::AMBER()), |ui| {
                    ui.set_min_width(340.0);
                    ui.label(
                        RichText::new("Next firmware build")
                            .strong()
                            .color(pal::TEXT()),
                    );
                    ui.label(
                        RichText::new("Click a change to jump to it.")
                            .size(10.5)
                            .color(pal::TEXT_DIM()),
                    );
                    ui.separator();
                    for change in &pending_items {
                        match change.target {
                            Some(target) => {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(format!("• {}", change.label))
                                                .color(pal::TEXT_MUTED()),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                                {
                                    jump = Some(target);
                                    ui.close();
                                }
                            }
                            None => {
                                ui.label(
                                    RichText::new(format!("• {}", change.label))
                                        .color(pal::TEXT_MUTED()),
                                );
                            }
                        }
                    }
                });
            }

            if glow_unsaved > 0 {
                let save_label = if self.active_profile.is_some() {
                    "Save profile"
                } else {
                    "Save draft"
                };
                if ui.small_button(save_label).clicked() {
                    let _ = self.save_glow();
                }
                if ui.small_button("Discard glow").clicked() {
                    self.discard_glow();
                }
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.device_state_kind() == DeviceStateKind::MissingFirmwareState {
                    if ui.button("Restore state…").clicked() {
                        self.tab = Tab::Tools;
                    }
                } else if pending > 0 {
                    let ready = blocker.is_none() && !unknown_state;
                    let why = blocker.clone().unwrap_or_else(|| {
                        "Device state is unknown, so building is paused.".into()
                    });
                    if ui
                        .add_enabled(
                            ready,
                            egui::Button::new(
                                RichText::new("Build & flash")
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(pal::VIOLET())
                            .min_size(egui::vec2(126.0, 32.0)),
                        )
                        .on_disabled_hover_text(why)
                        .clicked()
                    {
                        self.start_local_build(true);
                    }
                }
            });
        });
        if let Some(target) = jump {
            self.jump_to_change(target);
        }
    }

    /// Shared, actionable recovery path for Settings and first run.
    pub(super) fn ui_firmware_recovery(&mut self, ui: &mut egui::Ui) {
        match self.device_state_kind() {
            DeviceStateKind::MissingFirmwareState => {
                ui.colored_label(pal::AMBER(), "Firmware state missing");
                ui.weak("Restore a matching backup to edit this firmware. No flashing.");
                let idle = !self.setup_busy && !self.build_busy && !self.flash_in_progress();
                if ui
                    .add_enabled(idle, egui::Button::new("Restore firmware state…"))
                    .on_hover_text(
                        "Choose a trusted Keyjitsu backup ZIP or firmware-state JSON file.",
                    )
                    .clicked()
                {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Keyjitsu backup", &["zip", "json"])
                        .pick_file()
                    {
                        self.firmware_restore_error = self
                            .restore_firmware_state_from_path(&path)
                            .err()
                            .map(|error| format!("{error:#}"));
                    }
                }
                if let Some(error) = &self.firmware_restore_error {
                    ui.colored_label(pal::RED(), error);
                }
            }
            DeviceStateKind::UnknownDeviceIdentity => {
                ui.colored_label(pal::AMBER(), "Unrecognized firmware");
                ui.weak("Building is blocked to protect your layout.");
            }
            _ => {}
        }
    }

    pub(super) fn ui_localbuild(&mut self, ui: &mut egui::Ui) {
        let recovery_needed = matches!(
            self.device_state_kind(),
            DeviceStateKind::MissingFirmwareState | DeviceStateKind::UnknownDeviceIdentity
        );
        if recovery_needed {
            ui.horizontal(|ui| {
                status_dot(ui, true);
                ui.label("Voyager connected");
            });
            self.ui_firmware_recovery(ui);
            ui.add_space(6.0);
        } else if self.connected.is_some() {
            ui.horizontal(|ui| {
                status_dot(ui, true);
                ui.label(match self.device_state_kind() {
                    DeviceStateKind::VerifiedFirmware => "Voyager connected · Firmware verified",
                    DeviceStateKind::RecoveredLocalBuild => {
                        "Voyager connected · Local state restored"
                    }
                    _ => "Voyager connected · Oryx layout",
                });
            });
        }
        if self.setup_busy || !self.env.is_ready() {
            if !self.setup_busy {
                ui.label("Required for permanent layout changes.");
                if !cfg!(target_os = "windows") && crate::managed_qmk::supported() {
                    ui.weak(onboarding::QMK_SETUP_SIZE);
                }
            }
            self.ui_managed_setup(ui, "Set up build environment");
            self.ui_build_environment_details(ui);
            return;
        }

        // Ready - power-user actions. Everything here runs locally; the only
        // network is an anonymous read of the generated QMK source.
        ui.add_space(4.0);
        let pending = self.pending_firmware_count();
        let blocker = self.publish_blocker();
        if let Some(reason) = &blocker {
            if !recovery_needed || self.setup_busy || self.build_busy || self.flash_in_progress() {
                ui.colored_label(pal::AMBER(), reason);
            }
        } else if pending > 0 {
            ui.colored_label(
                pal::AMBER(),
                format!(
                    "{pending} pending change{}",
                    if pending == 1 { "" } else { "s" }
                ),
            );
        } else {
            ui.weak("No pending changes");
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let can = blocker.is_none();
            let why = blocker.clone().unwrap_or_default();
            if ui
                .add_enabled(
                    can,
                    egui::Button::new(RichText::new("⚙ Build firmware").color(Color32::WHITE))
                        .fill(pal::VIOLET()),
                )
                .on_disabled_hover_text(why.clone())
                .clicked()
            {
                self.start_local_build(false);
            }
            if ui
                .add_enabled(
                    can,
                    egui::Button::new(RichText::new("⚡ Build & flash").color(Color32::WHITE))
                        .fill(pal::VIOLET()),
                )
                .on_disabled_hover_text(why)
                .clicked()
            {
                self.start_local_build(true);
            }
            if ui.button("🔦 Flash a file / Oryx URL…").clicked() {
                self.show_flash = true;
            }
            if ui.button("📂 Open firmware folder").clicked() {
                if let Some(d) = &self.env.firmware_dir {
                    match crate::platform::reveal_path(
                        &d.join("keyboards/zsa/voyager/keymaps/keyjitsu"),
                    ) {
                        Ok(()) => self.file_action_error = None,
                        Err(e) => {
                            self.file_action_error =
                                Some(format!("could not open firmware folder: {e:#}"));
                        }
                    }
                }
            }
            if ui.button("↻ Recheck").clicked() {
                self.env = localbuild::detect_env();
            }
            if self.build_busy {
                ui.spinner();
                if ui.button("✕ cancel").clicked() {
                    self.build_cancel.store(true, Ordering::SeqCst);
                }
            }
        });

        if let Some(e) = &self.file_action_error {
            ui.colored_label(pal::RED(), e);
        }

        if let Some(bin) = self.last_build_bin.clone() {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.colored_label(pal::GREEN(), "Built");
                if ui
                    .link(
                        RichText::new(bin.file_name().unwrap_or_default().to_string_lossy())
                            .size(11.5)
                            .monospace(),
                    )
                    .on_hover_text(bin.display().to_string())
                    .clicked()
                {
                    match crate::platform::reveal_path(&bin) {
                        Ok(()) => self.file_action_error = None,
                        Err(e) => {
                            self.file_action_error =
                                Some(format!("could not open build location: {e:#}"));
                        }
                    }
                }
                let can_flash = self.last_build_state_id.is_some()
                    && !self.build_busy
                    && !self.flash_in_progress();
                if ui
                    .add_enabled(can_flash, egui::Button::new("Flash this build"))
                    .clicked()
                {
                    self.flash_last_build();
                }
            });
        }
        if !self.build_log.is_empty() {
            egui::CollapsingHeader::new("Build log").show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(140.0)
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(&self.build_log)
                                .monospace()
                                .size(11.0)
                                .color(pal::TEXT_MUTED()),
                        );
                    });
            });
        }
        self.ui_build_environment_details(ui);
    }

    fn ui_build_environment_details(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new("Build environment details").show(ui, |ui| {
            for (ready, label) in [
                (self.env.qmk_cli, "QMK tools"),
                (self.env.firmware_dir.is_some(), "Voyager sources"),
                (self.env.arm_gcc, "ARM compiler"),
                (self.connected.is_some(), "Voyager connected"),
            ] {
                ui.horizontal(|ui| {
                    status_dot(ui, ready);
                    ui.label(label);
                });
            }
            if self.env.managed {
                ui.horizontal(|ui| {
                    status_dot(ui, self.env.make);
                    ui.label("Build system");
                });
                ui.label(if self.env.verified {
                    "Managed environment verified"
                } else {
                    "Verification pending"
                });
            }
            if let Some(path) = &self.env.firmware_dir {
                ui.label(
                    RichText::new(path.display().to_string())
                        .size(11.0)
                        .monospace(),
                );
            }
            if crate::managed_qmk::supported() && crate::managed_qmk::has_installation() {
                let idle = !self.setup_busy && !self.build_busy && !self.flash_in_progress()
                    && if cfg!(target_os = "windows") { self.env.msys_ready } else { self.env.make };
                if ui.add_enabled(idle, egui::Button::new("Repair managed environment"))
                    .on_hover_text("Reinstall the pinned sources and private tools. Previous copies are kept, requiring extra disk space. No flashing.")
                    .clicked()
                {
                    self.start_managed_setup(crate::managed_qmk::InstallMode::Repair);
                }
            }
            if let Some(Ok(message)) = &self.setup_result {
                ui.weak(message);
            }
        });
    }

    /// One setup flow shared by onboarding and Settings.
    pub(super) fn ui_managed_setup(&mut self, ui: &mut egui::Ui, action: &str) {
        if self.setup_busy {
            let cancelling = self.setup_cancel.load(Ordering::SeqCst);
            ui.horizontal_wrapped(|ui| {
                ui.spinner();
                ui.label(if cancelling {
                    "Cancelling setup…"
                } else {
                    self.setup_stage.label()
                });
                if ui
                    .add_enabled(!cancelling, egui::Button::new("Cancel setup"))
                    .clicked()
                {
                    self.setup_cancel.store(true, Ordering::SeqCst);
                }
            });
        } else {
            let supported = crate::managed_qmk::supported();
            let prerequisites = if cfg!(target_os = "windows") {
                self.env.msys_ready
            } else {
                self.env.make
            };
            if !supported {
                ui.label("Automatic setup unavailable. Use an existing QMK installation.");
                ui.hyperlink_to(
                    "Manual QMK installation guide",
                    "https://docs.qmk.fm/newbs_getting_started",
                );
            } else if cfg!(target_os = "windows") && !prerequisites {
                ui.label("Install QMK MSYS, then recheck.");
                ui.hyperlink_to("Get QMK MSYS", "https://msys.qmk.fm/");
            } else if !prerequisites {
                #[cfg(target_os = "macos")]
                {
                    ui.label("Apple Command Line Tools are needed for local compilation.");
                    if ui.button("Install Apple Command Line Tools…").clicked() {
                        if let Err(e) = std::process::Command::new("/usr/bin/xcode-select")
                            .arg("--install")
                            .spawn()
                        {
                            self.setup_result =
                                Some(Err(format!("Could not start Apple installer: {e}")));
                        }
                    }
                }
                #[cfg(not(target_os = "macos"))]
                ui.label("Install GNU make, then recheck.");
            }
            ui.horizontal_wrapped(|ui| {
                let allowed =
                    supported && prerequisites && !self.build_busy && !self.flash_in_progress();
                if ui
                    .add_enabled(
                        allowed,
                        egui::Button::new(RichText::new(action).color(Color32::WHITE))
                            .fill(pal::VIOLET()),
                    )
                    .on_hover_text("Install firmware build tools without flashing the keyboard.")
                    .clicked()
                {
                    self.start_managed_setup(crate::managed_qmk::InstallMode::Reuse);
                }
                if ui.button("Recheck").clicked() {
                    self.env = localbuild::detect_env();
                }
            });
            if self.setup_cancelled {
                ui.label("Setup canceled. Resume when ready.");
            } else if let Some(Err(message)) = &self.setup_result {
                ui.colored_label(
                    pal::AMBER(),
                    "Setup incomplete. Retry or continue with limited functionality.",
                );
                egui::CollapsingHeader::new("Setup error details").show(ui, |ui| {
                    ui.label(message);
                });
            }
        }

        if !self.setup_log.is_empty() {
            egui::CollapsingHeader::new("Installation details")
                .default_open(false)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(120.0)
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(&self.setup_log)
                                    .monospace()
                                    .size(11.0)
                                    .color(pal::TEXT_MUTED()),
                            );
                        });
                });
        }
    }

    fn start_managed_setup(&mut self, mode: crate::managed_qmk::InstallMode) {
        if self.setup_busy || self.build_busy || self.flash_in_progress() {
            return;
        }
        self.diagnostics
            .record("setup", "started", &format!("{mode:?}"));
        self.setup_busy = true;
        self.setup_cancelled = false;
        self.last_build_bin = None;
        self.last_build_state_id = None;
        self.setup_stage = crate::managed_qmk::SetupStage::Preparing;
        self.setup_log.clear();
        self.setup_result = None;
        self.setup_cancel = Arc::new(AtomicBool::new(false));
        self.setup_rx = Some(crate::managed_qmk::spawn_setup(
            mode,
            self.setup_cancel.clone(),
            self.egui_ctx.clone(),
        ));
    }

    pub(super) fn poll_managed_setup(&mut self) {
        let mut messages = Vec::new();
        let mut disconnected = false;
        if let Some(rx) = &self.setup_rx {
            loop {
                match rx.try_recv() {
                    Ok(message) => messages.push(message),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        for message in messages {
            match message {
                crate::managed_qmk::SetupMsg::Stage(stage) => {
                    self.diagnostics.record("setup", "stage", stage.label());
                    self.setup_stage = stage;
                }
                crate::managed_qmk::SetupMsg::Log(line) => {
                    self.diagnostics.output("setup", &line);
                    self.setup_log.push_str(&line);
                    self.setup_log.push('\n');
                }
                crate::managed_qmk::SetupMsg::Ready(path) => {
                    self.setup_busy = false;
                    self.setup_rx = None;
                    self.env = localbuild::detect_env();
                    let suffix = if self.env.is_ready() {
                        "Tools and source verified; local builds are ready."
                    } else {
                        "Pinned source verified. Install the remaining tool shown above."
                    };
                    self.diagnostics.record(
                        "setup",
                        if self.env.is_ready() {
                            "ready"
                        } else {
                            "incomplete"
                        },
                        suffix,
                    );
                    let message = format!("{} {suffix}", path.display());
                    self.setup_result = Some(if self.env.is_ready() {
                        Ok(message)
                    } else {
                        Err(message)
                    });
                }
                crate::managed_qmk::SetupMsg::Cancelled => {
                    self.diagnostics.record("setup", "canceled", "");
                    self.setup_busy = false;
                    self.setup_rx = None;
                    self.env = localbuild::detect_env();
                    self.setup_cancelled = true;
                    self.setup_result = None;
                }
                crate::managed_qmk::SetupMsg::Failed(error) => {
                    self.diagnostics.record("setup", "failed", &error);
                    self.setup_busy = false;
                    self.setup_rx = None;
                    self.env = localbuild::detect_env();
                    self.setup_result = Some(Err(error));
                }
            }
        }
        if disconnected && self.setup_busy {
            self.diagnostics
                .record("setup", "failed", "worker stopped unexpectedly");
            self.setup_busy = false;
            self.setup_rx = None;
            self.env = localbuild::detect_env();
            self.setup_result = Some(Err("Setup worker stopped unexpectedly. Retry setup.".into()));
        }
    }

    pub(super) fn flash_controls(&mut self, ui: &mut egui::Ui) {
        ui.weak("Replace the keyboard firmware from a file or Oryx. For layout edits, use Build & flash.");
        if let Some((_, serial)) = &self.connected {
            ui.label(format!("Current layout: {serial}"));
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Oryx URL or .bin file");
            ui.text_edit_singleline(&mut self.flash_input);
        });

        let busy = matches!(
            self.flash_state,
            Some(FlashState::Downloading)
                | Some(FlashState::WaitingForBootloader)
                | Some(FlashState::Working { .. })
        );
        let operations_idle = !self.setup_busy && !self.build_busy;
        if !operations_idle {
            ui.weak("Finish the current firmware operation first.");
        }
        ui.horizontal(|ui| {
            let can_latest = self.connected.is_some() && !busy && operations_idle;
            if ui
                .add_enabled(can_latest, egui::Button::new("Flash latest from Oryx"))
                .on_hover_text(
                    "updates to the newest revision of the layout already on the keyboard",
                )
                .clicked()
            {
                self.start_flash_job(None, true, None);
            }
            let can_input = !self.flash_input.trim().is_empty() && !busy && operations_idle;
            if ui
                .add_enabled(can_input, egui::Button::new("Flash file or URL"))
                .clicked()
            {
                self.start_flash_job(Some(self.flash_input.trim().to_string()), false, None);
            }
            let flash_is_writing = flash_is_writing(self.flash_state.as_ref());
            if busy
                && flash_can_cancel(self.flash_state.as_ref())
                && ui.button("✕ cancel").clicked()
            {
                self.flash_cancel.store(true, Ordering::SeqCst);
            } else if flash_is_writing {
                ui.label(
                    RichText::new("Writing firmware - do not unplug")
                        .size(11.0)
                        .color(pal::TEXT_DIM()),
                );
            }
        });
        ui.add_space(8.0);

        match &self.flash_state {
            None => {
                ui.weak("When prompted, press the reset button on the left half of Voyager.");
            }
            Some(FlashState::Downloading) => {
                ui.label("Downloading firmware…");
                ui.add(ProgressBar::new(0.0).animate(true));
            }
            Some(FlashState::WaitingForBootloader) => {
                ui.label(RichText::new("Press the RESET button on the keyboard now").strong());
                ui.add(ProgressBar::new(0.0).animate(true));
            }
            Some(FlashState::Working { phase, fraction }) => {
                ui.label(*phase);
                ui.add(ProgressBar::new(*fraction).show_percentage());
            }
            Some(FlashState::Done) => {
                ui.colored_label(pal::GREEN(), "Flash complete. Reconnecting…");
            }
            Some(FlashState::Failed(e)) => {
                ui.colored_label(pal::RED(), e);
            }
        }
    }
}
