//! Non-rendering application state and runtime behavior.
//!
//! This module owns transformations between Oryx baseline data, confirmed
//! firmware state, pending edits, custom layers, persisted glow/FX state and
//! runtime gesture state. UI modules should ask this layer for state instead
//! of rebuilding their own interpretation of the keyboard.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DeviceStateKind {
    /// No keyboard is attached; the UI can only show the last cached snapshot.
    OfflineSnapshot,
    /// The connected serial identifies an Oryx revision, but there is no
    /// Keyjitsu state marker proving that local/custom changes are represented.
    OryxBaseline,
    /// Pre-marker Keyjitsu firmware whose exact local build state was explicitly
    /// recovered and persisted for this same Oryx serial/revision.
    RecoveredLocalBuild,
    /// The connected firmware reports a Keyjitsu state id and the exact state
    /// is available locally.
    VerifiedFirmware,
    /// The firmware reports a Keyjitsu state id, but its exact state is missing
    /// locally. Never substitute the Oryx baseline for this case.
    MissingFirmwareState,
    /// A keyboard is connected, but its reported firmware/layout identity
    /// cannot be parsed into an Oryx layout id.
    UnknownDeviceIdentity,
}

fn shift_autolayer_rules_after_delete(rules: &mut Vec<AutolayerRule>, deleted: u8) -> bool {
    let before = rules.clone();
    rules.retain(|rule| rule.layer != deleted);
    for rule in rules.iter_mut() {
        if rule.layer > deleted {
            rule.layer -= 1;
        }
    }
    *rules != before
}

impl App {
    pub(super) fn connected_state_marker(&self) -> Option<&str> {
        self.connected
            .as_ref()
            .and_then(|(_, serial)| firmware_state::state_id_from_serial(serial))
    }

    pub(super) fn device_state_kind(&self) -> DeviceStateKind {
        let Some((_, serial)) = &self.connected else {
            return DeviceStateKind::OfflineSnapshot;
        };
        if LayoutId::from_serial(serial).is_err() {
            return DeviceStateKind::UnknownDeviceIdentity;
        }
        match (self.connected_state_marker(), self.firmware_state.as_ref()) {
            (Some(_), Some(_)) => DeviceStateKind::VerifiedFirmware,
            (Some(_), None) => DeviceStateKind::MissingFirmwareState,
            (None, Some(_)) => DeviceStateKind::RecoveredLocalBuild,
            (None, None) => DeviceStateKind::OryxBaseline,
        }
    }

    pub(super) fn restore_firmware_state_from_path(
        &mut self,
        path: &std::path::Path,
    ) -> Result<()> {
        if self.device_state_kind() != DeviceStateKind::MissingFirmwareState {
            return Err(anyhow!(
                "No missing firmware state for the connected keyboard."
            ));
        }
        if self.setup_busy || self.build_busy || self.flash_in_progress() {
            return Err(anyhow!("Finish the current firmware operation first."));
        }
        if self.unsaved_glow_count() > 0 || self.persist_error.is_some() {
            return Err(anyhow!(
                "Save pending changes before restoring firmware state."
            ));
        }
        // Refuse to rehydrate from a damaged config. Keep current drafts.
        config::load_checked()?;
        let serial = self.connected.as_ref().unwrap().1.clone();
        let state = crate::portable_backup::matching_firmware_state(path, &serial)?;
        state.restore_matching_backup(&serial)?;
        let hash = state.layout_hash.clone();
        self.firmware_state = Some(state);
        self.hydrate_glow(&hash);
        self.hydrate_custom_layers(&hash);
        self.drop_applied_from_staged();
        self.edit_synced = None;
        self.push_anim_base();
        self.firmware_restore_error = None;
        self.diagnostics.record(
            "device",
            "firmware_state_restored",
            "matching state restored without flashing",
        );
        Ok(())
    }

    pub(super) fn firmware_state_verified(&self) -> bool {
        self.device_state_kind() == DeviceStateKind::VerifiedFirmware
    }

    pub(super) fn geometry(&self) -> &'static Geometry {
        geometry::voyager()
    }

    /// Number of layers in the immutable Oryx source, before draft removals.
    fn oryx_source_layer_count(&self) -> u8 {
        self.layout
            .as_ref()
            .and_then(|l| l.revision.layers.iter().map(|layer| layer.position).max())
            .map(|max| max.saturating_add(1))
            .unwrap_or(0)
    }

    fn base_layer_count_for(&self, removed: &[u8]) -> u8 {
        self.oryx_source_layer_count()
            .saturating_sub(removed.len().min(u8::MAX as usize) as u8)
    }

    fn source_layer_for(removed: &[u8], logical: u8, source_count: u8) -> Option<u8> {
        (0..source_count)
            .filter(|source| !removed.contains(source))
            .nth(logical as usize)
    }

    /// Number of Oryx-backed layers in the desired draft. The name is kept
    /// because the rest of the UI treats this as the custom-layer boundary.
    pub(super) fn oryx_layer_count(&self) -> u8 {
        self.base_layer_count_for(&self.removed_layers)
    }

    pub(super) fn layer_def(&self, n: u8) -> Option<&Layer> {
        let oryx = self.oryx_layer_count();
        if n < oryx {
            let source =
                Self::source_layer_for(&self.removed_layers, n, self.oryx_source_layer_count())?;
            self.layout
                .as_ref()
                .and_then(|l| l.revision.layers.iter().find(|la| la.position == source))
        } else {
            self.synth_layers.get((n - oryx) as usize)
        }
    }

    fn key_from_firmware_state(
        &self,
        state: &FirmwareState,
        layer: u8,
        key: usize,
    ) -> Option<OryxKey> {
        let oryx = self.base_layer_count_for(&state.removed_layers);
        if layer >= oryx {
            let custom = state.custom_layers.get((layer - oryx) as usize)?;
            return Some(
                custom
                    .keys
                    .iter()
                    .find(|entry| entry.key as usize == key)
                    .map(|entry| synth_key(&entry.code))
                    .unwrap_or_default(),
            );
        }
        if let Some(dance) = state
            .dances
            .iter()
            .find(|dance| dance.layer == layer && dance.key as usize == key)
        {
            return Some(synth_slots(&dance.slots));
        }
        if let Some(edit) = state
            .edits
            .iter()
            .find(|edit| edit.layer == layer && edit.key as usize == key)
        {
            return Some(synth_key(&edit.code));
        }
        let source =
            Self::source_layer_for(&state.removed_layers, layer, self.oryx_source_layer_count())?;
        self.layout
            .as_ref()
            .and_then(|layout| {
                layout
                    .revision
                    .layers
                    .iter()
                    .find(|candidate| candidate.position == source)
            })
            .and_then(|layer| layer.keys.get(key))
            .cloned()
    }

    /// Best available runtime projection for a physical key on the device.
    pub(super) fn device_key(&self, layer: u8, key: usize) -> Option<OryxKey> {
        if matches!(
            self.device_state_kind(),
            DeviceStateKind::MissingFirmwareState | DeviceStateKind::UnknownDeviceIdentity
        ) {
            return Some(unknown_device_key());
        }
        match self.firmware_state.as_ref() {
            Some(state) => self.key_from_firmware_state(state, layer, key),
            None => self
                .layout
                .as_ref()
                .and_then(|layout| {
                    layout
                        .revision
                        .layers
                        .iter()
                        .find(|candidate| candidate.position == layer)
                })
                .and_then(|layer| layer.keys.get(key))
                .cloned(),
        }
    }

    pub(super) fn profile_matches_layout(&self, state: &FirmwareState) -> bool {
        self.layout.as_ref().is_some_and(|layout| {
            state.layout_hash == layout.hash_id && state.revision == layout.revision.hash_id
        })
    }

    /// Base of the editable firmware draft. An active profile is a complete
    /// target state, so omissions in that profile intentionally mean "use the
    /// Oryx baseline" rather than "keep whatever override is on the device".
    fn desired_base_key(&self, layer: u8, key: usize) -> Option<OryxKey> {
        if let Some(profile) = self
            .profile_state
            .as_ref()
            .filter(|state| self.profile_matches_layout(state))
        {
            if layer >= self.oryx_layer_count() {
                return self.layer_def(layer).and_then(|l| l.keys.get(key)).cloned();
            }
            return self.key_from_firmware_state(profile, layer, key);
        }
        if self
            .firmware_state
            .as_ref()
            .is_some_and(|state| state.removed_layers != self.removed_layers)
        {
            return self.layer_def(layer).and_then(|l| l.keys.get(key)).cloned();
        }
        self.device_key(layer, key)
    }

    /// Resolve the physical keys spelling KEYJITSU on the firmware's base
    /// layer and start the tiny signature animation. If a custom layout moves
    /// a letter, the animation follows the letter instead of a hard-coded LED.
    pub(super) fn trigger_keyjitsu_signature(&mut self) {
        if self.connected.is_none() {
            return;
        }
        let Some(layer) = self.device_layer(0) else {
            return;
        };
        let mut keys = [0usize; 8];
        for (slot, code) in [
            "KC_K", "KC_E", "KC_Y", "KC_J", "KC_I", "KC_T", "KC_S", "KC_U",
        ]
        .into_iter()
        .enumerate()
        {
            let Some(key) = layer.keys.iter().position(|key| {
                key.tap
                    .as_ref()
                    .and_then(|action| action.qmk_code())
                    .as_deref()
                    == Some(code)
            }) else {
                return;
            };
            keys[slot] = key;
        }
        if let Ok(mut anim) = self.anim.lock() {
            anim.start_keyjitsu_signature(keys);
        }
    }

    pub(super) fn device_layer(&self, layer: u8) -> Option<Layer> {
        if matches!(
            self.device_state_kind(),
            DeviceStateKind::MissingFirmwareState | DeviceStateKind::UnknownDeviceIdentity
        ) {
            let mut out = self.layer_def(layer).cloned().unwrap_or_else(|| Layer {
                title: Some(
                    match self.device_state_kind() {
                        DeviceStateKind::MissingFirmwareState => "Firmware state missing",
                        _ => "Unrecognized firmware",
                    }
                    .into(),
                ),
                position: layer,
                color: None,
                keys: vec![unknown_device_key(); self.geometry().len()],
            });
            if out.keys.len() < self.geometry().len() {
                out.keys.resize(self.geometry().len(), unknown_device_key());
            }
            for key in &mut out.keys {
                *key = unknown_device_key();
            }
            return Some(out);
        }

        let actual_removed = self
            .firmware_state
            .as_ref()
            .map(|state| state.removed_layers.as_slice())
            .unwrap_or(&[]);
        let oryx = self.base_layer_count_for(actual_removed);
        if layer >= oryx {
            let state = self.firmware_state.as_ref()?;
            let custom = state.custom_layers.get((layer - oryx) as usize)?;
            return Some(self.synth_custom_layer(layer, custom));
        }

        let source = Self::source_layer_for(actual_removed, layer, self.oryx_source_layer_count())?;
        let mut out = self
            .layout
            .as_ref()?
            .revision
            .layers
            .iter()
            .find(|candidate| candidate.position == source)?
            .clone();
        out.position = layer;
        for key in 0..out.keys.len() {
            if let Some(device) = self.device_key(layer, key) {
                out.keys[key] = device;
            }
        }
        Some(out)
    }

    /// Editing projection = best available baseline plus explicit pending edits.
    /// A missing marked firmware state is never replaced by an Oryx guess.
    pub(super) fn editing_key(&self, layer: u8, key: usize) -> Option<OryxKey> {
        if matches!(
            self.device_state_kind(),
            DeviceStateKind::MissingFirmwareState | DeviceStateKind::UnknownDeviceIdentity
        ) {
            return self.device_key(layer, key);
        }
        if layer >= self.oryx_layer_count() {
            return self.layer_def(layer).and_then(|l| l.keys.get(key)).cloned();
        }
        if let Some(slots) = self.key_dances.get(&(layer, key)) {
            let mut out = synth_slots(slots);
            let label = slots
                .iter()
                .flatten()
                .map(|code| self.slot_chip_label(code).replace('\n', " then "))
                .collect::<Vec<_>>()
                .join(" / ");
            if !label.is_empty() {
                out.custom_label = Some(label);
            }
            return Some(out);
        }
        if let Some(code) = self.key_edits.get(&(layer, key)) {
            let mut out = synth_key(code);
            out.custom_label = Some(self.slot_chip_label(code).replace('\n', " then "));
            return Some(out);
        }
        self.desired_base_key(layer, key)
    }

    pub(super) fn editing_layer(&self, layer: u8) -> Option<Layer> {
        if matches!(
            self.device_state_kind(),
            DeviceStateKind::MissingFirmwareState | DeviceStateKind::UnknownDeviceIdentity
        ) {
            return self.device_layer(layer);
        }
        if layer >= self.oryx_layer_count() {
            return self.layer_def(layer).cloned();
        }
        let mut out = if self
            .firmware_state
            .as_ref()
            .is_some_and(|state| state.removed_layers != self.removed_layers)
        {
            let mut desired = self.layer_def(layer)?.clone();
            desired.position = layer;
            desired
        } else {
            self.device_layer(layer)?
        };
        for key in 0..out.keys.len() {
            if let Some(editing) = self.editing_key(layer, key) {
                out.keys[key] = editing;
            }
        }
        Some(out)
    }

    pub(super) fn assignments_available(&self) -> bool {
        !matches!(
            self.device_state_kind(),
            DeviceStateKind::MissingFirmwareState | DeviceStateKind::UnknownDeviceIdentity
        )
    }

    pub(super) fn assignment_editable(&self, layer: u8, key: usize) -> bool {
        // Once explicitly replaced, the staged assignment is the editable one.
        self.assignments_available()
            && self
                .editing_key(layer, key)
                .is_none_or(|k| k.assignment_roundtrip_safe())
    }

    pub(super) fn reset_unsupported_assignment(&mut self, layer: u8, key: usize) {
        if !self.assignments_available() || self.assignment_editable(layer, key) {
            return;
        }
        // Replace the entire binding. Partial conversion could silently retain
        // a tap/hold from the Oryx action while losing its macro or RGB data.
        self.key_edits.insert((layer, key), "KC_NO".into());
        self.edit_slots = [None, None, None, None];
        self.slot_added = [false; 4];
        self.picker_open = false;
        self.save_staged();
    }

    pub(super) fn profile_replaces_oryx_action(&self, layer: u8, key: usize) -> bool {
        self.active_profile.is_some()
            && self
                .profile_state
                .as_ref()
                .is_some_and(|p| self.profile_matches_layout(p))
            && self
                .layer_def(layer)
                .and_then(|l| l.keys.get(key))
                .is_some_and(|k| !k.assignment_roundtrip_safe())
    }

    pub(super) fn revert_key_assignment(&mut self, layer: u8, key: usize) {
        self.key_edits.remove(&(layer, key));
        self.key_dances.remove(&(layer, key));
        // Active profiles autosave replacements. Restoring an Oryx action
        // means removing the profile override as well.
        if self.profile_replaces_oryx_action(layer, key) {
            if let Some(profile) = &mut self.profile_state {
                profile
                    .edits
                    .retain(|e| (e.layer, e.key as usize) != (layer, key));
                profile
                    .dances
                    .retain(|d| (d.layer, d.key as usize) != (layer, key));
            }
        }
        self.save_staged();
        self.sync_editor_from_key(layer, key);
    }

    /// Physical positions participating in configured Oryx combos on this
    /// layer. Combos are revision-level relations, not key assignments.
    pub(super) fn combo_member_mask(&self, layer: u8) -> Vec<bool> {
        let mut mask = vec![false; self.geometry().len()];
        let Some(layout) = &self.layout else {
            return mask;
        };
        let Some(source_layer) =
            Self::source_layer_for(&self.removed_layers, layer, self.oryx_source_layer_count())
        else {
            return mask;
        };
        for combo in layout
            .revision
            .combos
            .iter()
            .filter(|combo| combo.layer_idx == source_layer)
        {
            for &key in &combo.key_indices {
                if let Some(member) = mask.get_mut(key) {
                    *member = true;
                }
            }
        }
        mask
    }

    /// Human-readable configured combos involving one physical key.
    /// Uses the same centralized action/legend conversion as Live and the
    /// editor so a modifier trigger cannot silently degrade to its base key.
    pub(super) fn combo_summaries_for_key(&self, layer: u8, key: usize) -> Vec<String> {
        let Some(layout) = &self.layout else {
            return Vec::new();
        };
        let Some(source_layer) =
            Self::source_layer_for(&self.removed_layers, layer, self.oryx_source_layer_count())
        else {
            return Vec::new();
        };
        layout
            .revision
            .combos
            .iter()
            .filter(|combo| combo.layer_idx == source_layer && combo.key_indices.contains(&key))
            .map(|combo| {
                let chord = combo
                    .key_indices
                    .iter()
                    .map(|&idx| {
                        self.editing_key(layer, idx)
                            .map(|key| legend::full_labels_for(&key).tap)
                            .filter(|label| !label.is_empty())
                            .unwrap_or_else(|| format!("key {idx}"))
                    })
                    .collect::<Vec<_>>()
                    .join(" + ");
                let trigger = combo
                    .trigger_action()
                    .map(|action| legend::action_label(&action))
                    .filter(|label| !label.is_empty())
                    .unwrap_or_else(|| "unassigned".to_string());
                format!("{chord} → {trigger}")
            })
            .collect()
    }

    pub(super) fn desired_firmware_maps(&self) -> (FirmwareEdits, FirmwareDances) {
        let base = self
            .profile_state
            .as_ref()
            .filter(|state| self.profile_matches_layout(state))
            .or(self.firmware_state.as_ref());
        merge_firmware_maps(base, &self.key_edits, &self.key_dances)
    }

    pub(super) fn actual_firmware_maps(&self) -> (FirmwareEdits, FirmwareDances) {
        merge_firmware_maps(
            self.firmware_state.as_ref(),
            &FirmwareEdits::new(),
            &FirmwareDances::new(),
        )
    }

    pub(super) fn desired_firmware_state(&self) -> Option<FirmwareState> {
        let layout = self.layout.as_ref()?;
        if self.active_profile.is_some()
            && !self
                .profile_state
                .as_ref()
                .is_some_and(|state| self.profile_matches_layout(state))
        {
            return None;
        }
        let (edits, dances) = self.desired_firmware_maps();
        Some(FirmwareState::new(
            layout.hash_id.clone(),
            layout.revision.hash_id.clone(),
            edits
                .into_iter()
                .map(|((layer, key), code)| FirmwareEdit {
                    layer,
                    key: key as u16,
                    code,
                })
                .collect(),
            dances
                .into_iter()
                .map(|((layer, key), slots)| FirmwareDance {
                    layer,
                    key: key as u16,
                    slots,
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
        ))
    }

    pub(super) fn apply_firmware_profile_target(&mut self) {
        self.key_edits.clear();
        self.key_dances.clear();
        if let Some(profile) = self
            .profile_state
            .as_ref()
            .filter(|state| self.profile_matches_layout(state))
        {
            self.removed_layers = profile.removed_layers.clone();
            self.custom_layers = profile.custom_layers.clone();
            self.glow_work = profile
                .glow
                .iter()
                .map(|g| ((g.layer, g.key as usize), g.glow))
                .collect();
        } else {
            self.removed_layers = self
                .firmware_state
                .as_ref()
                .map(|state| state.removed_layers.clone())
                .unwrap_or_default();
            self.custom_layers = self
                .firmware_state
                .as_ref()
                .map(|state| state.custom_layers.clone())
                .unwrap_or_default();
            self.glow_work = self.device_glow_map();
        }
        self.glow_saved = self.glow_work.clone();
        self.rebuild_synth_layers();
        self.edit_synced = None;
        self.push_anim_base();
        if self.sync_glow {
            self.needs_push = true;
        }
    }

    pub(super) fn layer_count(&self) -> u8 {
        (self.oryx_layer_count() + self.custom_layers.len() as u8).max(1)
    }

    /// True if layer `n` is one the user authored (editable in place, no Oryx
    /// source behind it). Requires a loaded layout (else there's no baseline).
    pub(super) fn is_custom_layer(&self, n: u8) -> bool {
        self.layout.is_some() && n >= self.oryx_layer_count()
    }

    /// Index into `custom_layers` for layer `n`, if it's a custom one.
    pub(super) fn custom_index(&self, n: u8) -> Option<usize> {
        let oryx = self.oryx_layer_count();
        (n >= oryx)
            .then(|| (n - oryx) as usize)
            .filter(|&i| i < self.custom_layers.len())
    }

    pub(super) fn hydrate_custom_layers(&mut self, hash: &str) {
        if let Some(profile) = self
            .profile_state
            .as_ref()
            .filter(|state| state.layout_hash == hash && self.profile_matches_layout(state))
        {
            self.removed_layers = profile.removed_layers.clone();
            self.custom_layers = profile.custom_layers.clone();
            self.rebuild_synth_layers();
            return;
        }
        let cfg = config::load();
        self.removed_layers = cfg
            .removed_layer_sets
            .iter()
            .find(|set| set.layout == hash)
            .map(|set| set.layers.clone())
            .unwrap_or_else(|| {
                self.firmware_state
                    .as_ref()
                    .filter(|state| state.layout_hash == hash)
                    .map(|state| state.removed_layers.clone())
                    .unwrap_or_default()
            });
        if let Some(set) = cfg.custom_layer_sets.iter().find(|s| s.layout == hash) {
            self.custom_layers = set.layers.clone();
        } else {
            let legacy: Vec<_> = cfg
                .custom_layers
                .into_iter()
                .filter(|c| c.layout == hash)
                .collect();
            self.custom_layers = if !legacy.is_empty() {
                legacy
            } else {
                self.firmware_state
                    .as_ref()
                    .filter(|state| state.layout_hash == hash)
                    .map(|state| state.custom_layers.clone())
                    .unwrap_or_default()
            };
        }
        self.rebuild_synth_layers();
    }

    pub(super) fn save_custom_layers(&mut self) {
        if self.active_profile.is_some() {
            self.rebuild_synth_layers();
            let _ = self.save_active_profile_target();
            return;
        }
        let Some(hash) = self.layout_hash.clone() else {
            return;
        };
        let layers = self.custom_layers.clone();
        let removed_layers = self.removed_layers.clone();
        self.persist_config("saving custom layers", move |cfg| {
            cfg.custom_layers.retain(|c| c.layout != hash);
            cfg.custom_layer_sets.retain(|s| s.layout != hash);
            cfg.custom_layer_sets.push(config::CustomLayerSet {
                layout: hash.clone(),
                layers,
            });
            cfg.removed_layer_sets.retain(|set| set.layout != hash);
            cfg.removed_layer_sets.push(config::RemovedLayerSet {
                layout: hash,
                layers: removed_layers,
            });
        });
        self.rebuild_synth_layers();
    }

    pub(super) fn persist_layout_scoped_state(&mut self) {
        let Some(hash) = self.layout_hash.clone() else {
            return;
        };
        let minimap_layers = self.minimap_layers.clone();
        let state = LayoutScopedState {
            custom_layers: self.custom_layers.clone(),
            removed_layers: self.removed_layers.clone(),
            glow_overrides: self
                .glow_work
                .iter()
                .map(|(&(layer, key), &glow)| GlowOverride {
                    layout: hash.clone(),
                    layer,
                    key: key as u16,
                    glow,
                })
                .collect(),
            key_fx: self
                .key_fx
                .iter()
                .map(
                    |(&(layer, key), (trigger, effect, color, custom))| config::KeyFx {
                        layout: hash.clone(),
                        layer,
                        key: key as u16,
                        trigger: *trigger,
                        effect: *effect,
                        color: *color,
                        custom: custom.clone(),
                    },
                )
                .collect(),
            staged_edits: self
                .key_edits
                .iter()
                .map(|(&(layer, key), code)| StagedEdit {
                    layout: hash.clone(),
                    layer,
                    key: key as u16,
                    code: code.clone(),
                })
                .collect(),
            staged_dances: self
                .key_dances
                .iter()
                .map(|(&(layer, key), slots)| StagedDance {
                    layout: hash.clone(),
                    layer,
                    key: key as u16,
                    slots: slots.clone(),
                })
                .collect(),
        };
        let saved = self.persist_config("saving layer changes", move |cfg| {
            replace_layout_scoped_state(cfg, &hash, state);
            cfg.minimap_layers = minimap_layers;
        });
        if saved {
            self.glow_saved = self.glow_work.clone();
        }
        self.rebuild_synth_layers();
    }

    /// Append a new empty custom layer and view it.
    /// Add a blank custom layer or duplicate the effective contents of an
    /// existing one. Duplication refuses actions the custom-layer firmware
    /// path cannot round-trip instead of silently simplifying them.
    pub(super) fn add_custom_layer_from(&mut self, name: String, source: Option<u8>) {
        let Some(hash) = self.layout_hash.clone() else {
            return;
        };
        let mut keys = Vec::new();
        if let Some(source) = source {
            let Some(layer) = self.editing_layer(source) else {
                self.persist_error = Some(format!(
                    "could not duplicate layer {source}: layout unavailable"
                ));
                return;
            };
            for (key, def) in layer.keys.iter().enumerate() {
                if !def.assignment_roundtrip_safe()
                    || def.double_tap.is_some()
                    || def.tap_hold.is_some()
                {
                    self.persist_error = Some(format!(
                        "could not duplicate {}: key {key} uses behavior custom layers cannot represent yet",
                        self.layer_name(source)
                    ));
                    return;
                }
                let tap = def
                    .tap
                    .as_ref()
                    .and_then(crate::oryx_api::KeyAction::qmk_code);
                let hold = def
                    .hold
                    .as_ref()
                    .and_then(crate::oryx_api::KeyAction::qmk_code);
                let code = match (tap, hold) {
                    (None, None) => None,
                    (Some(tap), None) => Some(tap),
                    (None, Some(hold)) => Some(hold),
                    (Some(tap), Some(hold)) => match crate::key_action::hold_wrap(&hold, &tap) {
                        Some(code) => Some(code),
                        None => {
                            self.persist_error = Some(format!(
                                "could not duplicate {}: key {key} has a hold action custom layers cannot represent yet",
                                self.layer_name(source)
                            ));
                            return;
                        }
                    },
                };
                if let Some(code) = code {
                    if !matches!(code.as_str(), "KC_NO" | "KC_TRANSPARENT" | "KC_TRNS") {
                        keys.push(config::CustomKey {
                            key: key as u16,
                            code,
                        });
                    }
                }
            }
        }
        self.custom_layers.push(config::CustomLayer {
            layout: hash,
            name,
            keys,
        });
        self.save_custom_layers();
        self.view_layer = self.layer_count() - 1;
        self.follow = false;
    }

    /// Remove any layer from the desired firmware draft. Oryx-backed layers
    /// are identified by their immutable source position; custom layers are
    /// removed from the appended layer list. Everything keyed by the logical
    /// layer number is then shifted exactly once.
    pub(super) fn remove_layer(&mut self, del: u8) {
        if self.layer_count() <= 1 || del >= self.layer_count() {
            return;
        }

        let (before_edits, before_dances) = self.desired_firmware_maps();
        if let Some(i) = self.custom_index(del) {
            self.custom_layers.remove(i);
        } else {
            let Some(source) =
                Self::source_layer_for(&self.removed_layers, del, self.oryx_source_layer_count())
            else {
                return;
            };
            self.removed_layers.push(source);
            self.removed_layers.sort_unstable();
            self.removed_layers.dedup();
        }

        // 1. (layer, key)-keyed maps: drop the deleted layer, shift higher down.
        fn shift<V>(map: &mut HashMap<(u8, usize), V>, del: u8) {
            let taken = std::mem::take(map);
            *map = taken
                .into_iter()
                .filter(|((l, _), _)| *l != del)
                .map(|((l, k), v)| ((if l > del { l - 1 } else { l }, k), v))
                .collect();
        }
        shift(&mut self.glow_work, del);
        shift(&mut self.glow_saved, del);
        shift(&mut self.key_fx, del);
        super::peek::shift_minimap_layers_after_delete(&mut self.minimap_layers, del);
        let autolayer_rules_changed = shift_autolayer_rules_after_delete(&mut self.rules, del);
        self.peek_layer = if self.peek_layer > del {
            self.peek_layer - 1
        } else if self.peek_layer == del {
            del.saturating_sub(1)
        } else {
            self.peek_layer
        };

        // 2. Layer-switch keycode strings pointing above `del` shift down.
        for cl in &mut self.custom_layers {
            for k in &mut cl.keys {
                k.code = renumber_layer_ref(&k.code, del);
            }
        }
        self.key_edits = before_edits
            .into_iter()
            .filter(|((layer, _), _)| *layer != del)
            .map(|((layer, key), code)| {
                (
                    (if layer > del { layer - 1 } else { layer }, key),
                    renumber_layer_ref(&code, del),
                )
            })
            .collect();
        self.key_dances = before_dances
            .into_iter()
            .filter(|((layer, _), _)| *layer != del)
            .map(|((layer, key), mut slots)| {
                for slot in slots.iter_mut().flatten() {
                    *slot = renumber_layer_ref(slot, del);
                }
                ((if layer > del { layer - 1 } else { layer }, key), slots)
            })
            .collect();

        // Persist all layout-scoped state in one atomic config replacement.
        // A crash or disk error can no longer leave layer numbers renumbered in
        // only some of custom layers, glow/effects, or staged firmware changes.
        self.persist_layout_scoped_state();
        if autolayer_rules_changed {
            let rules = self.rules.clone();
            if self.persist_config("renumbering autolayer rules", move |cfg| {
                cfg.autolayer_rules = rules;
            }) {
                self.rules_dirty = false;
                self.autolayer = None;
            }
        }
        self.view_layer = self.view_layer.min(self.layer_count().saturating_sub(1));
        self.edit_synced = None; // re-hydrate the editor for the new indices
    }

    pub(super) fn rename_custom_layer(&mut self, n: u8, name: String) {
        if let Some(i) = self.custom_index(n) {
            self.custom_layers[i].name = name;
            self.save_custom_layers();
        }
    }

    /// Assign a keycode to a key on a custom layer (persisted). Empty/KC_NO
    /// clears it.
    pub(super) fn set_custom_key(&mut self, n: u8, key: usize, code: &str) {
        let Some(i) = self.custom_index(n) else {
            return;
        };
        let cl = &mut self.custom_layers[i];
        cl.keys.retain(|k| k.key != key as u16);
        if !code.is_empty() && code != "KC_NO" && code != "KC_TRANSPARENT" && code != "KC_TRNS" {
            cl.keys.push(config::CustomKey {
                key: key as u16,
                code: code.to_string(),
            });
        }
        self.save_custom_layers();
    }

    pub(super) fn synth_custom_layer(&self, position: u8, custom: &config::CustomLayer) -> Layer {
        let mut keys: Vec<OryxKey> = (0..self.geometry().len())
            .map(|_| OryxKey::default())
            .collect();
        for entry in &custom.keys {
            if let Some(slot) = keys.get_mut(entry.key as usize) {
                *slot = synth_key(&entry.code);
            }
        }
        Layer {
            title: Some(custom.name.clone()),
            position,
            color: None,
            keys,
        }
    }

    /// Build display layers from the desired custom-layer state.
    pub(super) fn rebuild_synth_layers(&mut self) {
        let oryx = self.oryx_layer_count();
        self.synth_layers = self
            .custom_layers
            .iter()
            .enumerate()
            .map(|(i, custom)| self.synth_custom_layer(oryx + i as u8, custom))
            .collect();
    }

    // --- glow editor ---------------------------------------------------

    /// With no keyboard attached, show the last layout we saw (from cache)
    /// instead of a grid of blank keys. Cache-only, so it never blocks on the
    /// network. A first run with no cache uses ZSA's bundled Voyager default.
    pub(super) fn load_last_layout(&mut self) {
        if self.layout.is_some() {
            return;
        }
        // Prefer the last device identity; fall back to any cached Voyager layout.
        let remembered = config::load().last_layout;
        let found = remembered
            .as_deref()
            .and_then(|serial| {
                LayoutId::from_serial(serial).ok().and_then(|id| {
                    crate::oryx_api::cached_layout(&id, "voyager")
                        .map(|l| (Some(serial.to_string()), id, l))
                })
            })
            .or_else(|| crate::oryx_api::any_cached_layout("voyager").map(|(id, l)| (None, id, l)));
        let (serial, id, layout) = match found {
            Some(found) => found,
            None => match crate::oryx_api::bundled_default_voyager_layout() {
                Ok((id, layout)) => (None, id, layout),
                Err(error) => {
                    self.layout_error = Some(format!(
                        "could not load bundled Voyager default layout: {error:#}"
                    ));
                    return;
                }
            },
        };

        let state_marker = serial
            .as_deref()
            .and_then(firmware_state::state_id_from_serial);
        self.firmware_state = match (serial.as_deref(), state_marker) {
            (_, Some(marker)) => FirmwareState::load(marker),
            (Some(serial), None) => FirmwareState::load_legacy_for_serial(serial),
            (None, None) => None,
        }
        .filter(|state| state.layout_hash == id.hash && state.revision == id.revision);
        self.layout = Some(layout);
        self.hydrate_glow(&id.hash); // also sets self.layout_hash
        self.hydrate_key_fx(&id.hash);
        self.hydrate_custom_layers(&id.hash);
        self.hydrate_staged(&id.hash);
        self.drop_applied_from_staged();
        self.hydrate_heatmap(&id.hash, self.geometry().len());
        self.push_anim_base();
    }

    pub(super) fn hydrate_heatmap(&mut self, hash: &str, key_count: usize) {
        match HeatmapStore::load(hash, key_count) {
            Ok(heat) => {
                self.heat = Some(heat);
                self.heat_error = None;
            }
            Err(e) => {
                self.heat = None;
                self.heat_error = Some(format!("{e:#}"));
            }
        }
    }

    /// Load the firmware's confirmed glow plus an optional saved profile draft.
    /// `glow_saved` is the last locally saved draft; device truth stays in
    /// `firmware_state.glow` and is compared separately for build status.
    pub(super) fn hydrate_glow(&mut self, hash: &str) {
        if let Some(profile) = self
            .profile_state
            .as_ref()
            .filter(|state| state.layout_hash == hash && self.profile_matches_layout(state))
        {
            let work = profile
                .glow
                .iter()
                .map(|g| ((g.layer, g.key as usize), g.glow))
                .collect::<HashMap<_, _>>();
            self.layout_hash = Some(hash.to_string());
            self.glow_saved = work.clone();
            self.glow_work = work;
            if !self.glow_work.is_empty() && self.sync_glow {
                self.needs_push = true;
            }
            return;
        }
        let cfg = config::load();
        let device: HashMap<(u8, usize), KeyGlow> = self
            .firmware_state
            .as_ref()
            .filter(|state| state.layout_hash == hash)
            .map(|state| {
                state
                    .glow
                    .iter()
                    .map(|g| ((g.layer, g.key as usize), g.glow))
                    .collect()
            })
            .unwrap_or_default();
        let draft: HashMap<(u8, usize), KeyGlow> = cfg
            .glow_overrides
            .iter()
            .filter(|o| o.layout == hash)
            .map(|o| ((o.layer, o.key as usize), o.glow))
            .collect();
        let has_explicit_draft = cfg.glow_draft_layouts.iter().any(|layout| layout == hash)
            || cfg.glow_overrides.iter().any(|entry| entry.layout == hash);
        let work = if has_explicit_draft { draft } else { device };
        self.layout_hash = Some(hash.to_string());
        self.glow_saved = work.clone();
        self.glow_work = work;
        if !self.glow_work.is_empty() && self.sync_glow {
            self.needs_push = true;
        }
    }

    pub(super) fn device_glow_map(&self) -> HashMap<(u8, usize), KeyGlow> {
        self.firmware_state
            .as_ref()
            .map(|state| {
                state
                    .glow
                    .iter()
                    .map(|g| ((g.layer, g.key as usize), g.glow))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The layout's own glow color for a key: its explicit `glowColor`, or the
    /// layer's default color (that's how the firmware lights plain keys).
    pub(super) fn layout_glow(&self, layer: u8, key: usize) -> Option<Color32> {
        let l = self.layer_def(layer)?;
        l.keys
            .get(key)?
            .glow_color
            .as_deref()
            .and_then(parse_hex)
            .or_else(|| l.color.as_deref().and_then(parse_hex))
    }

    /// Effective glow (override wins over layout) for every key of a layer.
    pub(super) fn glow_colors(&self, layer: u8) -> Vec<Option<Color32>> {
        (0..self.geometry().len())
            .map(|i| {
                self.glow_work
                    .get(&(layer, i))
                    .and_then(|glow| {
                        let active = self.caps_lock_on
                            && matches!(glow.indicator, Some(GlowIndicator::CapsLock(_)));
                        glow.override_color(active)
                    })
                    .map(|[r, g, b]| Color32::from_rgb(r, g, b))
                    .or_else(|| self.layout_glow(layer, i))
            })
            .collect()
    }

    pub(super) fn current_key_srgb(&self, layer: u8, key: usize) -> [u8; 3] {
        if let Some(c) = self.glow_work.get(&(layer, key)) {
            c.rgb
        } else if let Some(c) = self.layout_glow(layer, key) {
            [c.r(), c.g(), c.b()]
        } else {
            [0, 0, 0]
        }
    }

    pub(super) fn set_glow(&mut self, layer: u8, key: usize, glow: KeyGlow) {
        self.glow_work.insert((layer, key), glow);
        if self.sync_glow && layer == self.active_layer {
            self.needs_push = true;
        }
        self.push_anim_base();
    }

    pub(super) fn clear_glow(&mut self, layer: u8, key: usize) {
        self.glow_work.remove(&(layer, key));
        if self.sync_glow && layer == self.active_layer {
            self.needs_push = true;
        }
        self.push_anim_base();
    }

    // --- per-key press effects -----------------------------------------

    pub(super) fn hydrate_key_fx(&mut self, hash: &str) {
        let cfg = config::load();
        self.key_fx = cfg
            .key_fx
            .iter()
            .filter(|f| f.layout == hash)
            .map(|f| {
                (
                    (f.layer, f.key as usize),
                    (f.trigger, f.effect, f.color, f.custom.clone()),
                )
            })
            .collect();
    }

    /// If a reconnect proves that staged edits are already present in the
    /// running firmware, they are no longer pending. This also heals the case
    /// where the app was killed after flashing but before it could clear them.
    pub(super) fn drop_applied_from_staged(&mut self) {
        let Some(state) = self.firmware_state.clone() else {
            return;
        };

        let mut pending_edits = self.key_edits.clone();
        pending_edits
            .retain(|&(layer, key), code| staged_edit_is_pending(&state, layer, key, code));
        let mut pending_dances = self.key_dances.clone();
        pending_dances
            .retain(|&(layer, key), slots| staged_dance_is_pending(&state, layer, key, slots));

        let layout_hash = state.layout_hash.clone();
        let custom_layers = state.custom_layers.clone();
        let removed_layers = state.removed_layers.clone();
        let edits: Vec<_> = pending_edits
            .iter()
            .map(|(&(layer, key), code)| StagedEdit {
                layout: layout_hash.clone(),
                layer,
                key: key as u16,
                code: code.clone(),
            })
            .collect();
        let dances: Vec<_> = pending_dances
            .iter()
            .map(|(&(layer, key), slots)| StagedDance {
                layout: layout_hash.clone(),
                layer,
                key: key as u16,
                slots: slots.clone(),
            })
            .collect();
        if self.persist_config("confirming applied firmware state", move |cfg| {
            reconcile_confirmed_layout_config(
                cfg,
                &layout_hash,
                &custom_layers,
                &removed_layers,
                edits,
                dances,
            );
        }) {
            self.key_edits = pending_edits;
            self.key_dances = pending_dances;
        }
    }

    /// Load this layout's staged (not-yet-built) remaps and tap dances into the
    /// working maps, so pending changes survive a restart / profile switch.
    pub(super) fn hydrate_staged(&mut self, hash: &str) {
        let cfg = config::load();
        self.key_edits = cfg
            .staged_edits
            .iter()
            .filter(|e| e.layout == hash)
            .map(|e| ((e.layer, e.key as usize), e.code.clone()))
            .collect();
        self.key_dances = cfg
            .staged_dances
            .iter()
            .filter(|d| d.layout == hash)
            .map(|d| ((d.layer, d.key as usize), d.slots.clone()))
            .collect();
    }

    /// Persist this layout's staged remaps + tap dances. Mirrors [`Self::save_glow`]:
    /// they used to live only in memory until the next build, so a restart
    /// silently dropped them.
    pub(super) fn save_staged(&mut self) {
        let Some(hash) = self.layout_hash.clone() else {
            return;
        };
        let edits: Vec<_> = self
            .key_edits
            .iter()
            .map(|(&(layer, key), code)| StagedEdit {
                layout: hash.clone(),
                layer,
                key: key as u16,
                code: code.clone(),
            })
            .collect();
        let dances: Vec<_> = self
            .key_dances
            .iter()
            .map(|(&(layer, key), slots)| StagedDance {
                layout: hash.clone(),
                layer,
                key: key as u16,
                slots: slots.clone(),
            })
            .collect();
        self.persist_config("saving pending key changes", move |cfg| {
            replace_staged_config(cfg, &hash, edits, dances);
        });
        if self.active_profile.is_some() {
            let _ = self.save_active_profile_target();
        }
    }

    /// Persist the current key_fx map for this layout.
    pub(super) fn save_key_fx(&mut self) {
        let Some(hash) = self.layout_hash.clone() else {
            return;
        };
        let entries: Vec<_> = self
            .key_fx
            .iter()
            .map(
                |(&(layer, key), (trigger, effect, color, custom))| config::KeyFx {
                    layout: hash.clone(),
                    layer,
                    key: key as u16,
                    trigger: *trigger,
                    effect: *effect,
                    color: *color,
                    custom: custom.clone(),
                },
            )
            .collect();
        self.persist_config("saving per-key effects", move |cfg| {
            cfg.key_fx.retain(|f| f.layout != hash);
            cfg.key_fx.extend(entries);
        });
    }

    /// Persist user effects and keep an already-running custom sequence in sync
    /// with edits made in FX Studio.
    pub(super) fn save_custom_fx(&mut self) {
        let rgb = if let Ok(mut a) = self.anim.lock() {
            if a.effect == Effect::Custom {
                if let Some(custom) = self
                    .custom_fx
                    .iter()
                    .find(|c| c.preset.is_none() && c.name == a.custom_name)
                {
                    a.custom = custom.steps.clone();
                    a.speed = custom.speed;
                    a.custom_replace_base =
                        matches!(custom.background, config::FxBackgroundMode::Blackout);
                    Some(config::RgbState {
                        effect: a.effect,
                        color: a.color,
                        speed: a.speed,
                        brightness: a.brightness,
                        press_effect: a.press_effect,
                        press_color: a.press_color,
                        custom_name: a.custom_name.clone(),
                    })
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        let custom_fx = self.custom_fx.clone();
        self.persist_config("saving custom effects", move |cfg| {
            cfg.custom_fx = custom_fx;
            if let Some(rgb) = rgb {
                cfg.rgb = rgb;
            }
        });
    }

    pub(super) fn rename_custom_fx(&mut self, index: usize, name: String) {
        let Some(old) = self.custom_fx.get(index).map(|c| c.name.clone()) else {
            return;
        };
        if old == name || name.trim().is_empty() {
            return;
        }
        self.custom_fx[index].name = name.clone();
        let mut key_refs_changed = false;
        for (_, _, _, custom) in self.key_fx.values_mut() {
            if custom.as_deref() == Some(old.as_str()) {
                *custom = Some(name.clone());
                key_refs_changed = true;
            }
        }
        let rgb = if let Ok(mut a) = self.anim.lock() {
            if a.custom_name == old {
                a.custom_name = name.clone();
            }
            Some(config::RgbState {
                effect: a.effect,
                color: a.color,
                speed: a.speed,
                brightness: a.brightness,
                press_effect: a.press_effect,
                press_color: a.press_color,
                custom_name: a.custom_name.clone(),
            })
        } else {
            None
        };
        self.save_custom_fx();
        if key_refs_changed {
            self.save_key_fx();
        }
        if let Some(rgb) = rgb {
            self.persist_config("renaming active custom effect", move |cfg| cfg.rgb = rgb);
        }
    }

    pub(super) fn remove_custom_fx(&mut self, index: usize) {
        if index >= self.custom_fx.len() {
            return;
        }
        let removed = self.custom_fx.remove(index).name;
        let mut key_refs_changed = false;
        self.key_fx.retain(|_, (_, effect, _, custom)| {
            if custom.as_deref() == Some(removed.as_str()) {
                *custom = None;
                key_refs_changed = true;
            }
            *effect != PressEffect::None || custom.is_some()
        });
        let rgb = if let Ok(mut a) = self.anim.lock() {
            if a.custom_name == removed {
                a.custom_name.clear();
                a.custom.clear();
                a.custom_replace_base = false;
                if a.effect == Effect::Custom {
                    a.effect = Effect::Off;
                }
            }
            Some(config::RgbState {
                effect: a.effect,
                color: a.color,
                speed: a.speed,
                brightness: a.brightness,
                press_effect: a.press_effect,
                press_color: a.press_color,
                custom_name: a.custom_name.clone(),
            })
        } else {
            None
        };
        self.save_custom_fx();
        if key_refs_changed {
            self.save_key_fx();
        }
        if let Some(rgb) = rgb {
            self.persist_config("removing active custom effect", move |cfg| cfg.rgb = rgb);
        }
    }

    /// Translate a custom-effect step by one grid unit; keys that would land
    /// off the board are dropped (a line "walks off" the edge).
    pub(super) fn shift_step(&mut self, fx: usize, step: usize, dx: f32, dy: f32) {
        let pos: Vec<(f32, f32)> = {
            let g = self.geometry();
            g.keys.iter().map(|k| (k.x, k.y)).collect()
        };
        let Some(s) = self
            .custom_fx
            .get_mut(fx)
            .and_then(|c| c.steps.get_mut(step))
        else {
            return;
        };
        let mut out: Vec<u16> = s
            .keys
            .iter()
            .filter_map(|&k| {
                let &(x, y) = pos.get(k as usize)?;
                let (tx, ty) = (x + dx, y + dy);
                pos.iter()
                    .position(|&(px, py)| (px - tx).abs() < 0.45 && (py - ty).abs() < 0.45)
                    .map(|j| j as u16)
            })
            .collect();
        out.sort_unstable();
        out.dedup();
        s.keys = out;
        self.save_custom_fx();
    }

    /// Classify a just-released key into a gesture and append to the combo
    /// log: single/double tap, and whether the final press was a hold. A
    /// second tap of the same key within the window upgrades the last entry.
    pub(super) fn record_combo(&mut self, idx: usize) {
        let now = Instant::now();
        let down = self.combo_down.remove(&idx);
        let held = down
            .map(|d| now.duration_since(d).as_millis() > HOLD_MS)
            .unwrap_or(false);
        let down_at = down.unwrap_or(now);
        let hold_ms = down.map(|d| now.duration_since(d).as_millis()).unwrap_or(0);
        // Double-tap is measured PRESS-to-PRESS (like a double-click), so the
        // hold time of the first tap doesn't eat the window.
        let gap_to_prev = self.combo_log.back().and_then(|e| {
            down.map(|d| {
                (
                    e.key,
                    e.count,
                    d.saturating_duration_since(e.down_at).as_millis(),
                )
            })
        });
        let merged = combo_merges(gap_to_prev, idx);
        if merged {
            let gap = gap_to_prev.map(|(_, _, g)| g).unwrap_or(0);
            if let Some(last) = self.combo_log.back_mut() {
                last.count = 2;
                last.held = held;
                last.hold_ms = hold_ms;
                last.gap_ms = gap;
                last.at = now;
            }
        } else {
            self.combo_log.push_back(ComboEntry {
                key: idx,
                count: 1,
                held,
                hold_ms,
                gap_ms: 0,
                down_at,
                at: now,
            });
            while self.combo_log.len() > 10 {
                self.combo_log.pop_front();
            }
        }
        // Keep the HUD up so the just-finalized chip (⇩ / ×2) stays visible.
        if self.minimap_settings(self.active_layer).show_combo
            && self.minimap_settings(self.active_layer).enabled
        {
            self.peek_layer = self.active_layer;
            self.peek_until = Some(now + Duration::from_millis(1600));
        }
    }

    /// Recent combo chips (oldest→newest) with their measured timings:
    /// finalized presses (dropped after ~2.5s) plus any key currently held,
    /// shown live with a counting-up hold duration.
    pub(super) fn combo_recent(&self) -> Vec<ComboChip> {
        let now = Instant::now();
        let label = |k: usize| {
            self.device_key(self.active_layer, k)
                .map(|key| labels_for(&key).tap)
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| format!("k{k}"))
        };
        let mut out: Vec<ComboChip> = self
            .combo_log
            .iter()
            .filter(|e| now.duration_since(e.at) < Duration::from_millis(2500))
            .rev()
            .take(6)
            .map(|e| ComboChip {
                label: label(e.key),
                count: e.count,
                held: e.held,
                live: false,
                ms: e.hold_ms,
                gap_ms: e.gap_ms,
            })
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        // Live "holding" chips for keys still physically down past threshold,
        // with the hold duration counting up in real time.
        let mut live: Vec<(usize, u128)> = self
            .combo_down
            .iter()
            .filter(|(_, &d)| {
                let ms = now.duration_since(d).as_millis();
                ms > HOLD_MS && ms < 8000 // ignore stale (a missed KeyUp)
            })
            .map(|(&k, &d)| (k, now.duration_since(d).as_millis()))
            .collect();
        live.sort_by_key(|&(_, ms)| ms);
        for (k, ms) in live {
            out.push(ComboChip {
                label: label(k),
                count: 1,
                held: true,
                live: true,
                ms,
                gap_ms: 0,
            });
        }
        out
    }

    /// On a key press: fire its per-key effect (honoring the double-press
    /// trigger) or fall back to the global press effect.
    pub(super) fn fire_key_fx(&mut self, idx: usize) {
        let now = Instant::now();
        let is_double = self
            .last_press_at
            .insert(idx, now)
            .is_some_and(|prev| now.duration_since(prev) < Duration::from_millis(400));

        let per_key = self.key_fx.get(&(self.active_layer, idx)).cloned();
        let fired = match per_key {
            Some((FxTrigger::Press, effect, color, custom)) => Some((effect, color, custom)),
            Some((FxTrigger::DoublePress, effect, color, custom)) if is_double => {
                Some((effect, color, custom))
            }
            _ => None,
        };

        // A per-key "★ custom" assignment plays the sequence once.
        let custom_program = fired.as_ref().and_then(|(_, _, custom)| {
            custom
                .as_deref()
                .and_then(|name| self.custom_fx.iter().find(|c| c.name == name))
        });
        let seq = custom_program.map(|c| std::sync::Arc::new(c.steps.clone()));
        let replace_base = custom_program
            .is_some_and(|c| matches!(c.background, config::FxBackgroundMode::Blackout));

        let Ok(mut a) = self.anim.lock() else { return };
        let (effect, color) = match &fired {
            Some((e, c, _)) => (*e, *c),
            // Global fallback (FX Studio → board RGB → on key press).
            None if a.press_effect != PressEffect::None => (a.press_effect, a.press_color),
            None => return,
        };
        if effect == PressEffect::None && seq.is_none() {
            return;
        }
        // Seed from the wall clock so sparkle/matrix patterns differ per press.
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos() as u64 ^ (idx as u64) << 32)
            .unwrap_or(idx as u64);
        a.events.push(FxEvent {
            key: idx,
            effect,
            color,
            at: now,
            seed,
            seq,
            replace_base,
        });
    }

    // --- performance sampler -------------------------------------------

    pub(super) fn perf_state(&self) -> perf::PerfState {
        let (anim, press_fx) = self
            .anim
            .lock()
            .map(|a| (a.effect != Effect::Off, !a.events.is_empty()))
            .unwrap_or((false, false));
        perf::PerfState {
            anim,
            press_fx,
            peek: self.minimap_locked || self.peek_until.is_some_and(|u| Instant::now() < u),
            glow_sync: self.sync_glow,
            connected: self.connected.is_some(),
        }
    }

    pub(super) fn set_anim_effect(&self, effect: Effect) {
        if let Ok(mut a) = self.anim.lock() {
            a.effect = effect;
        }
    }

    pub(super) fn persist_config(
        &mut self,
        context: &str,
        mutate: impl FnOnce(&mut config::Config),
    ) -> bool {
        match config::update(mutate) {
            Ok(()) => {
                self.persist_error = None;
                true
            }
            Err(e) => {
                self.persist_error = Some(format!("{context}: {e:#}"));
                false
            }
        }
    }
}

#[cfg(test)]
mod autolayer_layer_ref_tests {
    use super::*;

    #[test]
    fn deleted_layer_drops_its_rule_and_shifts_higher_rules() {
        let mut rules = vec![
            AutolayerRule {
                bundle: "one".into(),
                command: None,
                layer: 1,
            },
            AutolayerRule {
                bundle: "deleted".into(),
                command: None,
                layer: 3,
            },
            AutolayerRule {
                bundle: "higher".into(),
                command: None,
                layer: 4,
            },
        ];
        assert!(shift_autolayer_rules_after_delete(&mut rules, 3));
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0].layer, 1);
        assert_eq!(rules[1].layer, 3);
    }
}
