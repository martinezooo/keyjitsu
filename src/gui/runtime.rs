//! Event ingestion and background-job reconciliation.
//!
//! Device, build, flash and update events are reduced here before rendering.
//! Keeping this out of page code makes event ordering and reconnect behavior
//! testable without mixing it with egui layout.

use super::*;

impl App {
    pub(super) fn drain_events(&mut self) {
        let key_count = self.geometry().len();
        while let Ok(ev) = self.erx.try_recv() {
            match ev {
                DevEvent::Connected {
                    model,
                    serial,
                    generation,
                } => {
                    self.connection_generation = Some(generation);
                    self.layout_error = None;
                    self.firmware_restore_error = None;
                    if let Ok(id) = LayoutId::from_serial(&serial) {
                        self.hydrate_heatmap(&id.hash, key_count);
                        self.hydrate_key_fx(&id.hash);

                        let state_marker = firmware_state::state_id_from_serial(&serial);
                        self.firmware_state = match state_marker {
                            Some(marker) => FirmwareState::load(marker),
                            None => FirmwareState::load_legacy_for_serial(&serial),
                        }
                        .filter(|state| {
                            state.layout_hash == id.hash && state.revision == id.revision
                        });
                        self.confirm_expected_firmware(generation, state_marker);

                        self.layout = crate::oryx_api::cached_layout(&id, "voyager");
                        self.hydrate_glow(&id.hash);

                        self.hydrate_custom_layers(&id.hash);
                        self.hydrate_staged(&id.hash);
                        self.drop_applied_from_staged();

                        let last_layout = serial.clone();
                        self.persist_config("remembering the connected layout", move |cfg| {
                            if cfg.last_layout.as_deref() != Some(last_layout.as_str()) {
                                cfg.last_layout = Some(last_layout);
                            }
                        });
                    } else {
                        self.layout = None;
                        self.firmware_state = None;
                    }
                    self.connected = Some((model, serial));
                    self.diagnostics.record(
                        "device",
                        "connected",
                        &format!(
                            "generation={generation} state={:?} marker={}",
                            self.device_state_kind(),
                            self.connected_state_marker().unwrap_or("none")
                        ),
                    );
                    self.edit_synced = None;
                    self.push_anim_base();
                }
                DevEvent::ConnectionFailed { stage, error } => {
                    self.diagnostics.record(
                        "device",
                        "connection_failed",
                        &format!("{stage}: {error}"),
                    );
                }
                DevEvent::LayoutLoaded { generation, layout } => {
                    if !layout_event_is_current(self.connection_generation, generation) {
                        continue;
                    }
                    self.diagnostics.record(
                        "device",
                        "layout_loaded",
                        &format!("generation={generation}"),
                    );
                    self.layout_error = None;
                    self.layout = Some(*layout);
                    if let Some(profile) = self.profile_state.as_ref() {
                        if !self.profile_matches_layout(profile) {
                            self.profile_error = Some(format!(
                                "active firmware profile targets {}/{}, not this keyboard revision",
                                profile.layout_hash, profile.revision
                            ));
                        } else if self
                            .profile_error
                            .as_deref()
                            .is_some_and(|e| e.starts_with("active firmware profile targets "))
                        {
                            self.profile_error = None;
                        }
                    }
                    if self.firmware_state.is_some() {
                        self.rebuild_synth_layers();
                    } else if !matches!(
                        self.device_state_kind(),
                        DeviceStateKind::MissingFirmwareState
                            | DeviceStateKind::UnknownDeviceIdentity
                    ) {
                        if let Some(hash) = self.layout_hash.clone() {
                            self.hydrate_custom_layers(&hash);
                        }
                    }
                    self.edit_synced = None;
                    self.push_anim_base();
                }
                DevEvent::LayoutFailed { generation, error } => {
                    if !layout_event_is_current(self.connection_generation, generation) {
                        continue;
                    }
                    self.diagnostics.record("device", "layout_failed", &error);
                    self.layout = None;
                    self.layout_error = Some(error);
                    self.edit_synced = None;
                }
                DevEvent::Disconnected { generation } => {
                    if !disconnect_event_is_current(self.connection_generation, generation) {
                        continue;
                    }
                    self.diagnostics.record(
                        "device",
                        "disconnected",
                        &format!("generation={generation}"),
                    );
                    self.connected = None;
                    self.connection_generation = None;
                    self.pressed.iter_mut().for_each(|p| *p = false);
                    self.combo_down.clear();
                    self.combo_log.clear();
                    self.last_press_at.clear();
                    self.peek_until = None;
                    if let Ok(mut anim) = self.anim.lock() {
                        anim.events.clear();
                    }
                    let heat_save_error = self
                        .heat
                        .as_mut()
                        .and_then(|heat| heat.save().err())
                        .map(|e| format!("saving heatmap: {e:#}"));
                    if let Some(e) = heat_save_error {
                        self.persist_error = Some(e);
                    }
                }
                DevEvent::Hid(Event::Layer(n)) => {
                    let changed = self.active_layer != n;
                    self.active_layer = n;
                    if self.follow {
                        self.view_layer = n;
                    }
                    if self.sync_glow {
                        self.needs_push = true; // physical board now shows another layer
                    }
                    if changed {
                        self.maybe_peek(n);
                        self.push_anim_base();
                    }
                }
                DevEvent::Hid(Event::KeyDown { col, row }) => {
                    // Peek shortcut: bind mode collects the whole combo (all
                    // keys held before the first release); otherwise holding
                    // the full chord shows the minimap.
                    if self.binding_overlay {
                        if !self.binding_draft.contains(&[row, col]) {
                            self.binding_draft.push([row, col]);
                        }
                    } else if !self.overlay_chord.is_empty()
                        && self.overlay_chord.contains(&[row, col])
                    {
                        let all_down = self.overlay_chord.iter().all(|&[r, c]| {
                            (r == row && c == col)
                                || self
                                    .geometry()
                                    .key_index(r, c)
                                    .is_some_and(|k| self.pressed.get(k).copied().unwrap_or(false))
                        });
                        if all_down {
                            self.peek_layer = self.active_layer;
                            self.peek_until = Some(Instant::now() + Duration::from_secs(3600));
                        }
                    }
                    if let Some(idx) = self.geometry().key_index(row, col) {
                        self.pressed[idx] = true;
                        self.combo_down.insert(idx, Instant::now());
                        // Keystroke HUD: surface the minimap the moment a key
                        // goes down (independent of only-non-base).
                        if self.minimap_settings(self.active_layer).show_combo
                            && self.minimap_settings(self.active_layer).enabled
                        {
                            self.peek_layer = self.active_layer;
                            self.peek_until = Some(Instant::now() + Duration::from_millis(1600));
                        }
                        let heat_save_error = if let Some(heat) = &mut self.heat {
                            heat.record(self.active_layer, idx, key_count);
                            heat.autosave().err()
                        } else {
                            None
                        };
                        if let Some(e) = heat_save_error {
                            self.persist_error = Some(format!("saving heatmap: {e:#}"));
                        }
                        // Keep the Assign picker bound to the key it opened for.
                        if !self.picker_open && self.selected_key != Some(idx) {
                            self.selected_key = Some(idx);
                            self.edit_color = self.current_key_srgb(self.view_layer, idx);
                            self.sync_editor_from_key(self.view_layer, idx);
                        }
                        // Resolve which effect this press fires (per-key first,
                        // global fallback) and queue it for the LED thread.
                        self.fire_key_fx(idx);
                    }
                }
                DevEvent::Hid(Event::KeyUp { col, row }) => {
                    // First release while binding commits the collected combo.
                    if self.binding_overlay && !self.binding_draft.is_empty() {
                        self.binding_overlay = false;
                        self.overlay_chord = std::mem::take(&mut self.binding_draft);
                        let chord = self.overlay_chord.clone();
                        self.persist_config("saving minimap shortcut", move |cfg| {
                            cfg.overlay_trigger = chord.first().copied();
                            cfg.overlay_chord = chord;
                        });
                    } else if self.overlay_chord.contains(&[row, col]) {
                        self.peek_until = Some(Instant::now());
                    }
                    if let Some(idx) = self.geometry().key_index(row, col) {
                        self.pressed[idx] = false;
                        self.record_combo(idx);
                    }
                }
                DevEvent::Hid(_) => {}
            }
        }
        let mut flash_job_finished = false;
        if let Some(rx) = &self.flash_rx {
            while let Ok(s) = rx.try_recv() {
                match &s {
                    FlashState::Downloading => {
                        self.diagnostics.record("flash", "acquiring_image", "")
                    }
                    FlashState::WaitingForBootloader => {
                        self.diagnostics
                            .record("flash", "waiting_for_bootloader", "")
                    }
                    FlashState::Working { phase, .. } => {
                        if !matches!(&self.flash_state, Some(FlashState::Working { phase: previous, .. }) if previous == phase)
                        {
                            self.diagnostics.record("flash", "stage", phase);
                        }
                    }
                    FlashState::Done => self.diagnostics.record("flash", "write_completed", ""),
                    FlashState::Failed(error) => self.diagnostics.record(
                        "flash",
                        if error == "canceled" {
                            "canceled"
                        } else {
                            "failed"
                        },
                        error,
                    ),
                }
                self.flash_state = Some(s);
            }
            flash_job_finished = flash_job_terminal(self.flash_state.as_ref());
            // Drive the build modal's phase/progress from the flash stage.
            match &self.flash_state {
                Some(FlashState::Downloading) => {
                    self.build_phase = "Downloading firmware…".into();
                    self.build_progress = self.build_progress.max(0.97);
                }
                Some(FlashState::WaitingForBootloader) => {
                    self.build_phase = "Press the Voyager's reset button…".into();
                    self.build_progress = self.build_progress.max(0.97);
                }
                Some(FlashState::Working { phase, fraction }) => {
                    self.build_phase = format!("Flashing: {phase}");
                    self.build_progress = 0.97 + 0.03 * fraction.clamp(0.0, 1.0);
                }
                Some(FlashState::Done) => {
                    self.build_busy = false;
                    self.build_progress = 1.0;
                    if self.expected_firmware_state.is_some() {
                        self.flash_write_completed = true;
                        self.build_phase = "Flashed - waiting for reconnect…".into();
                        self.build_result = Some(Ok(
                            "Firmware was written. Waiting for the keyboard to confirm the new state.".into(),
                        ));
                        if let (Some(generation), Some((_, serial))) =
                            (self.connection_generation, self.connected.clone())
                        {
                            let reported = firmware_state::state_id_from_serial(&serial);
                            self.confirm_expected_firmware(generation, reported);
                        }
                    } else {
                        self.build_phase = "Flashed ✓".into();
                        self.build_result =
                            Some(Ok("Firmware flashed - the keyboard will reconnect.".into()));
                    }
                }
                Some(FlashState::Failed(e)) => {
                    self.build_busy = false;
                    self.build_state_id = None;
                    self.expected_firmware_state = None;
                    self.expected_firmware_generation = None;
                    self.flash_write_completed = false;
                    self.build_phase = "Flash failed".into();
                    self.build_result = Some(Err(e.clone()));
                }
                None => {}
            }
        }
        if flash_job_finished {
            // Keep the terminal state for the UI, but stop re-processing it on
            // every frame. Otherwise a confirmed/mismatched reconnect result
            // is overwritten on the next frame by the stale FlashState::Done.
            self.flash_rx = None;
        }
        if let Some(rx) = &self.build_rx {
            let mut msgs = Vec::new();
            while let Ok(msg) = rx.try_recv() {
                msgs.push(msg);
            }
            for msg in msgs {
                match msg {
                    BuildMsg::Log(line) => {
                        self.diagnostics.output("build", &line);
                        self.note_build_phase(&line);
                        self.build_log.push_str(&line);
                        self.build_log.push('\n');
                    }
                    BuildMsg::Built(bin) => {
                        let state_id = self.build_state_id.take();
                        self.diagnostics.record(
                            "build",
                            "completed",
                            &format!(
                                "state={} bytes={}",
                                state_id.as_deref().unwrap_or("none"),
                                std::fs::metadata(&bin).map(|m| m.len()).unwrap_or(0)
                            ),
                        );
                        self.last_build_bin = Some(bin.clone());
                        self.last_build_state_id = state_id.clone();
                        if self.build_flash_after {
                            self.build_phase = "Compiled - flashing…".into();
                            self.build_progress = 0.97;
                            self.build_log.push_str("✓ compiled - flashing…\n");
                            self.start_flash_job(
                                Some(bin.to_string_lossy().into_owned()),
                                false,
                                state_id,
                            );
                        } else {
                            self.build_busy = false;
                            self.build_phase = "Done".into();
                            self.build_progress = 1.0;
                            self.build_result = Some(Ok(format!("Built {}", bin.display())));
                            self.build_log
                                .push_str(&format!("✓ built: {}\n", bin.display()));
                            self.trigger_keyjitsu_signature();
                        }
                    }
                    BuildMsg::Failed(e) => {
                        self.diagnostics.record(
                            "build",
                            if e == "canceled" {
                                "canceled"
                            } else {
                                "failed"
                            },
                            &e,
                        );
                        self.build_log.push_str(&format!("✗ {e}\n"));
                        self.build_busy = false;
                        self.build_state_id = None;
                        self.expected_firmware_state = None;
                        self.build_phase = "Failed".into();
                        self.build_result = Some(Err(e));
                    }
                }
            }
        }
    }

    /// Update the build phase + progress estimate from a streamed log line.
    pub(super) fn note_build_phase(&mut self, line: &str) {
        let (phase, prog): (&str, f32) = if line.contains("Fetching generated source") {
            ("Fetching layout source…", 0.08)
        } else if line.contains("Applying")
            || line.contains("Adding layer")
            || line.contains("Generating")
            || line.starts_with("Enabled")
        {
            ("Patching firmware source…", 0.20)
        } else if line.contains("Compiling with qmk") {
            ("Compiling firmware…", 0.30)
        } else if line.contains("Compiling:") || line.contains("Compiling ") {
            self.build_compiles += 1;
            // Asymptotic ramp across the compile band (0.30 → 0.90).
            let c = self.build_compiles as f32;
            ("Compiling firmware…", 0.30 + 0.60 * (c / (c + 40.0)))
        } else if line.contains("Linking") {
            ("Linking…", 0.93)
        } else if line.contains("Creating") || line.contains("Copying") {
            ("Finishing…", 0.96)
        } else {
            return;
        };
        self.build_phase = phase.to_string();
        self.build_progress = self.build_progress.max(prog);
    }

    #[cfg(target_os = "macos")]
    pub(super) fn reload_autolayer_config_from_disk(&mut self) -> anyhow::Result<bool> {
        let cfg = config::load_snapshot()?;
        let mut changed = false;

        if cfg.autolayer_enabled != self.autolayer_enabled {
            self.autolayer_enabled = cfg.autolayer_enabled;
            changed = true;
        }

        // Never clobber a rule currently being edited in the GUI. Once the
        // user saves/discards it, the next poll may accept external changes.
        if !self.rules_dirty && cfg.autolayer_rules != self.rules {
            self.rules = cfg.autolayer_rules;
            changed = true;
        }

        if changed {
            // Dropping the old watcher releases its active layer. The normal
            // reconciliation below immediately starts a fresh watcher using
            // the new rules and re-evaluates the current frontmost app.
            self.autolayer = None;
        }

        Ok(changed)
    }

    pub(super) fn reconcile_background_jobs(&mut self, _ctx: &egui::Context) {
        #[cfg(target_os = "macos")]
        {
            if self.autolayer_config_checked.elapsed() >= Duration::from_millis(750) {
                self.autolayer_config_checked = Instant::now();
                let _ = self.reload_autolayer_config_from_disk();
            }
        }

        // Guard: seize while enabled AND a keyboard is connected.
        #[cfg(target_os = "macos")]
        {
            let want = self.guard_enabled && self.connected.is_some();
            if want && self.guard.is_none() {
                match crate::macos_kb::ensure_input_monitoring()
                    .and_then(|()| crate::macos_kb::seize_builtin())
                {
                    Ok(g) => {
                        self.guard_error = None;
                        self.clear_guard_verification();
                        self.guard = Some(g);
                        // hidutil verification only proves that the mapping is
                        // present, not that the built-in keyboard cannot leak.
                        self.guard_hidutil_ok = true;
                        self.guard_checked = Instant::now();
                    }
                    Err(e) => {
                        self.clear_guard_verification();
                        self.guard_error = Some(format!("{e:#}"));
                        self.guard_enabled = false;
                    }
                }
            } else if !want && self.guard.is_some() {
                self.guard = None;
                self.guard_hidutil_ok = false;
                self.clear_guard_verification();
            }

            // Ground-truth recheck: hidutil can silently drop a remap (a
            // sleep/wake cycle, an OS update) without our own flag ever
            // noticing. Re-verify periodically and try one silent reapply
            // before telling the UI it's broken.
            if self.guard.is_some() && self.guard_checked.elapsed() > Duration::from_secs(5) {
                self.guard_hidutil_ok = crate::macos_kb::recheck();
                if !self.guard_hidutil_ok {
                    self.clear_guard_verification();
                }
                self.guard_checked = Instant::now();
            }
        }

        #[cfg(target_os = "macos")]
        if self
            .glow_work
            .values()
            .any(|g| matches!(g.indicator, Some(GlowIndicator::CapsLock(_))))
        {
            let on = crate::macos_kb::caps_lock_on();
            if on != self.caps_lock_on {
                self.caps_lock_on = on;
                self.needs_push |= self.sync_glow;
                self.push_anim_base();
            }
        }

        // Glow: re-push to the physical keyboard when something changed - but
        // not while an RGB animation owns the LEDs (they'd fight).
        let anim_active = self
            .anim
            .lock()
            .map(|a| a.effect != Effect::Off || !a.events.is_empty())
            .unwrap_or(false);
        if self.sync_glow && !anim_active && self.connected.is_some() && self.needs_push {
            if self.push_glow() {
                self.needs_push = false;
            } else {
                self.connected = None;
                self.connection_generation = None;
            }
        }

        // Restart the watcher after reconnect so the current frontmost app
        // is applied to the new HID session even if the app itself did not change.
        let want_autolayer = self.autolayer_enabled && self.connected.is_some();
        if want_autolayer && self.autolayer.is_none() {
            #[cfg(target_os = "macos")]
            {
                self.autolayer = Some(worker::spawn_autolayer(
                    self.rules.clone(),
                    self.cmd_tx.clone(),
                    _ctx.clone(),
                ));
            }
        } else if !want_autolayer && self.autolayer.is_some() {
            self.autolayer = None;
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.update_frame(ctx);
    }

    /// Clear to fully transparent so the peek viewport's low-alpha content
    /// shows the desktop through it. The main window stays opaque because its
    /// panels paint solid fills over every pixel.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    /// Clean shutdown: hand the LEDs back to the firmware and restore the
    /// built-in keyboard, before threads are torn down by process exit. The
    /// anim thread's own release is racy at exit; this makes it reliable.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        let _ = self.cmd_tx.send(KbCmd::RgbRelease);
        #[cfg(target_os = "macos")]
        {
            self.guard = None;
            crate::macos_kb::force_restore_if_active();
        }
        if self.restart_for_import {
            let data_dir = crate::oryx_api::cache_dir();
            match data_dir {
                Ok(data_dir) => {
                    if let Err(error) = crate::portable_backup::apply_pending_import(&data_dir) {
                        crate::portable_backup::record_failure(
                            &data_dir,
                            format!("Backup restore failed: {error:#}"),
                        );
                    }
                    let relaunched = std::env::current_exe().and_then(|exe| {
                        std::process::Command::new(exe)
                            .arg("gui")
                            .spawn()
                            .map(|_| ())
                    });
                    if let Err(error) = relaunched {
                        crate::portable_backup::record_failure(
                            &data_dir,
                            format!(
                                "Backup was processed, but Keyjitsu could not restart: {error}"
                            ),
                        );
                    }
                }
                Err(error) => eprintln!("keyjitsu: cannot restore portable backup: {error:#}"),
            }
        }
    }
}
