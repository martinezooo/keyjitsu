//! Exercise the real egui layout and input handling without screen-recording or
//! accessibility permissions. This manual integration test downloads a private
//! toolchain, so the caller must explicitly supply an empty disposable HOME.

use super::*;
use egui::{epaint::Shape, Event as InputEvent, Pos2, RawInput, Rect, Vec2};

struct Harness {
    app: App,
    ctx: egui::Context,
    screen: Rect,
    started: Instant,
}

impl Harness {
    fn new(serial: Option<String>) -> Self {
        let ctx = egui::Context::default();
        let app = App::new(&ctx, serial);
        Self {
            app,
            ctx,
            screen: Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 760.0)),
            started: Instant::now(),
        }
    }

    fn frame(&mut self, events: Vec<InputEvent>) -> egui::FullOutput {
        let input = RawInput {
            screen_rect: Some(self.screen),
            max_texture_side: Some(4096),
            time: Some(self.started.elapsed().as_secs_f64()),
            events,
            ..Default::default()
        };
        let app = &mut self.app;
        self.ctx.run(input, |ctx| app.update_frame(ctx))
    }

    fn settle(&mut self) -> egui::FullOutput {
        self.frame(vec![]);
        self.frame(vec![])
    }

    fn click(&mut self, pos: Pos2) -> egui::FullOutput {
        self.frame(vec![InputEvent::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.frame(vec![InputEvent::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        self.settle()
    }
}

fn collect_text(shape: &Shape, clip: Rect, output: &mut Vec<(String, Rect)>) {
    match shape {
        Shape::Text(text) => {
            let rect = text.visual_bounding_rect().intersect(clip);
            if rect.is_positive() && text.opacity_factor > 0.0 {
                output.push((text.galley.job.text.clone(), rect));
            }
        }
        Shape::Vec(shapes) => {
            for shape in shapes {
                collect_text(shape, clip, output);
            }
        }
        _ => {}
    }
}

fn visible_text(output: &egui::FullOutput, screen: Rect) -> Vec<(String, Rect)> {
    let mut result = Vec::new();
    for shape in &output.shapes {
        collect_text(&shape.shape, shape.clip_rect.intersect(screen), &mut result);
    }
    result
}

fn find_text(output: &egui::FullOutput, screen: Rect, label: &str) -> Option<Pos2> {
    visible_text(output, screen)
        .into_iter()
        .find(|(text, _)| text == label)
        .map(|(_, rect)| rect.center())
}

fn log_visible(output: &egui::FullOutput, screen: Rect, stage: &str) {
    println!("=== {stage} ===");
    for (text, rect) in visible_text(output, screen) {
        if !text.trim().is_empty() {
            println!("[{:.0},{:.0}] {}", rect.center().x, rect.center().y, text);
        }
    }
}

fn qa_home() -> std::path::PathBuf {
    // Refuse to run on a real user home directory.
    let home = directories::UserDirs::new()
        .unwrap()
        .home_dir()
        .to_path_buf();
    let expected = std::env::var_os("KEYJITSU_QA_HOME").expect("set KEYJITSU_QA_HOME");
    assert_eq!(home, std::path::PathBuf::from(expected));
    assert!(home
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("keyjitsu-first-run-test."));
    assert!(home.join(".qa-disposable").is_file());
    home
}

fn disposable_home() -> std::path::PathBuf {
    let home = qa_home();
    assert!(!crate::oryx_api::cache_dir().unwrap().exists());
    assert!(!home.join(".keyjitsu-qmk").exists());
    assert!(!home.join(".keyjitsu").exists());
    home
}

fn no_device() -> Option<String> {
    Some("__keyjitsu_qa_no_device__".into())
}

#[test]
#[ignore = "editor integration; requires an empty disposable HOME"]
fn picker_reveals_clicked_binding_and_preserves_other_steps() {
    disposable_home();
    config::update(|cfg| {
        cfg.first_run_pending = false;
        cfg.skip_update_check_on_start = true;
    })
    .unwrap();
    let mut ui = Harness::new(no_device());
    ui.app.selected_key = Some(1);
    ui.app.view_layer = 0;
    ui.settle();
    ui.app.edit_slots = [Some("KC_A\nKC_CAPS_LOCK\nKC_Z".into()), None, None, None];
    ui.app.picker_search = "old query".into();
    let output = ui.settle();
    let binding = find_text(&output, ui.screen, "Caps Lock").unwrap();
    let output = ui.click(binding);
    assert!(ui.app.picker_open);
    assert!(ui.app.picker_search.is_empty());
    assert_eq!(keycodes::CATALOG[ui.app.picker_cat].name, "Navigation");
    assert_eq!(ui.app.picker_selection.current.as_deref(), Some("KC_CAPS"));
    assert!(!ui.app.picker_selection.reveal);
    assert!(ui.app.key_edits.is_empty());
    let replacement = find_text(&output, ui.screen, "Caps Word").unwrap();
    ui.click(replacement);
    assert_eq!(ui.app.key_edits[&(0, 1)], "KC_A\nCW_TOGG\nKC_Z");

    let output = ui.settle();
    let append = find_text(&output, ui.screen, "+").unwrap();
    ui.click(append);
    assert!(matches!(ui.app.picker_target, PickerTarget::Append));
    assert!(ui.app.picker_selection.current.is_none());
    ui.app.picker_search = "KC_F13".into();
    let output = ui.settle();
    let extra = find_text(&output, ui.screen, "F13").unwrap();
    ui.click(extra);
    assert_eq!(ui.app.key_edits[&(0, 1)], "KC_A\nCW_TOGG\nKC_Z\nKC_F13");

    ui.app.edit_slots[0] = Some("MO(0)".into());
    ui.app.picker_layer_arg = 1;
    let output = ui.settle();
    let binding = find_text(&output, ui.screen, &ui.app.slot_chip_label("MO(0)")).unwrap();
    ui.click(binding);
    assert_eq!(keycodes::CATALOG[ui.app.picker_cat].name, "Layers");
    assert_eq!(ui.app.picker_layer_arg, 0);
    assert_eq!(ui.app.picker_selection.current.as_deref(), Some("MO(0)"));
    ui.app.picker_open = false;

    ui.app.edit_slots[0] = Some("LGUI(LSFT(KC_F13))".into());
    let output = ui.settle();
    let binding = find_text(&output, ui.screen, "⌘⇧F13").unwrap();
    ui.click(binding);
    assert_eq!(ui.app.picker_cat, keycodes::CATALOG.len() + 1);
    assert_eq!(ui.app.picker_combo_mods, [false, true, false, true]);
    assert_eq!(ui.app.picker_combo_base, Some(("KC_F13", "F13")));
    ui.app.picker_open = false;

    // Reopen on a shortcut below the fold and verify the row is on screen.
    ui.app.edit_slots[0] = Some("LALT(KC_BSPC)".into());
    let output = ui.settle();
    let binding = find_text(&output, ui.screen, "⌥⌫").unwrap();
    ui.click(binding);
    let output = ui.settle();
    assert_eq!(ui.app.picker_cat, keycodes::CATALOG.len());
    assert!(find_text(
        &output,
        ui.screen,
        "Option + Backspace - Delete previous word"
    )
    .is_some());
}

#[test]
#[ignore = "editor integration; requires an empty disposable HOME"]
fn caps_indicator_keeps_both_colors_through_save_and_reload() {
    disposable_home();
    config::update(|cfg| {
        cfg.first_run_pending = false;
        cfg.skip_update_check_on_start = true;
    })
    .unwrap();
    let mut ui = Harness::new(no_device());
    ui.app.selected_key = Some(1);
    ui.app.view_layer = 0;
    let hash = ui.app.layout_hash.clone().unwrap();
    ui.app.set_glow(0, 1, [4, 5, 6].into());
    let output = ui.settle();
    let menu = find_text(&output, ui.screen, "None").unwrap();
    let output = ui.click(menu);
    let caps = find_text(&output, ui.screen, "Caps Lock").unwrap();
    let output = ui.click(caps);
    assert!(find_text(&output, ui.screen, "On").is_some());
    assert!(find_text(&output, ui.screen, "Off").is_some());
    let expected = KeyGlow {
        rgb: [4, 5, 6],
        indicator: Some(GlowIndicator::CapsLock([255, 96, 0])),
        ..KeyGlow::default()
    };
    assert_eq!(ui.app.glow_work[&(0, 1)], expected);
    assert!(ui.app.save_glow());
    ui.app.glow_work.clear();
    ui.app.hydrate_glow(&hash);
    assert_eq!(ui.app.glow_work[&(0, 1)], expected);
    assert_eq!(ui.app.unsaved_glow_count(), 0);
    ui.app.caps_lock_on = true;
    assert_eq!(ui.app.glow_rgb(0)[1], [255, 96, 0]);
    assert_eq!(ui.app.current_key_srgb(0, 1), [4, 5, 6]);
    ui.app.caps_lock_on = false;
    assert_eq!(ui.app.glow_rgb(0)[1], [4, 5, 6]);
    assert_eq!(
        ui.app.desired_firmware_state().unwrap().glow[0].glow,
        expected
    );
    assert!(ui.app.key_edits.is_empty());

    // Both rows have separate Normal and Colour controls.
    let output = ui.settle();
    let off_normal = find_text(&output, ui.screen, "Normal").unwrap();
    let output = ui.click(off_normal);
    assert!(ui.app.glow_work[&(0, 1)].normal_off);
    ui.app.caps_lock_on = false;
    assert_eq!(ui.app.glow_colors(0)[1], ui.app.layout_glow(0, 1));
    ui.app.caps_lock_on = true;
    assert_eq!(ui.app.glow_rgb(0)[1], [255, 96, 0]);
    let on_normal = visible_text(&output, ui.screen)
        .into_iter()
        .filter(|(text, _)| text == "Normal")
        .nth(1)
        .unwrap()
        .1
        .center();
    let output = ui.click(on_normal);
    let off_colour = find_text(&output, ui.screen, "Colour").unwrap();
    ui.click(off_colour);
    let normal_on = KeyGlow {
        normal_on: true,
        ..expected
    };
    assert_eq!(ui.app.glow_work[&(0, 1)], normal_on);
    assert!(ui.app.save_glow());
    ui.app.glow_work.clear();
    ui.app.hydrate_glow(&hash);
    assert_eq!(ui.app.glow_work[&(0, 1)], normal_on);
    ui.app.caps_lock_on = true;
    assert_eq!(ui.app.glow_colors(0)[1], ui.app.layout_glow(0, 1));
    ui.app.caps_lock_on = false;
    assert_eq!(ui.app.glow_rgb(0)[1], [4, 5, 6]);
}

#[test]
#[ignore = "editor integration; requires an empty disposable HOME"]
fn caps_assign_picker_and_default_indicator() {
    disposable_home();
    config::update(|cfg| {
        cfg.first_run_pending = false;
        cfg.skip_update_check_on_start = true;
    })
    .unwrap();
    let mut ui = Harness::new(no_device());
    ui.app.selected_key = Some(1);
    ui.app.view_layer = 0;
    ui.settle();
    for (query, label, code) in [
        ("capslock", "Caps Lock", "KC_CAPS"),
        ("caps word", "Caps Word", "CW_TOGG"),
    ] {
        ui.app.picker_open = true;
        ui.app.picker_slot = 0;
        ui.app.picker_search = query.into();
        let output = ui.settle();
        let button = find_text(&output, ui.screen, label).unwrap();
        ui.click(button);
        assert_eq!(ui.app.key_edits[&(0, 1)], code);
    }
    let output = ui.settle();
    let menu = find_text(&output, ui.screen, "None").unwrap();
    let output = ui.click(menu);
    let word = visible_text(&output, ui.screen)
        .into_iter()
        .rev()
        .find(|(text, _)| text == "Caps Word")
        .unwrap()
        .1
        .center();
    ui.click(word);
    let glow = ui.app.glow_work[&(0, 1)];
    assert!(matches!(glow.indicator, Some(GlowIndicator::CapsWord(_))));
    assert!(glow.normal_off);
    assert!(!glow.normal_on);
    ui.app.edit_slots[1] = Some("KC_LSFT".into());
    ui.app.stage_slots(0, 1);
    assert_eq!(ui.app.key_dances[&(0, 1)], ui.app.edit_slots);
    assert!(!ui.app.key_edits.contains_key(&(0, 1)));
}

#[test]
#[ignore = "editor integration; requires an empty disposable HOME"]
fn reset_unsupported_key_and_reassign() {
    disposable_home();
    config::update(|cfg| {
        cfg.first_run_pending = false;
        cfg.skip_update_check_on_start = true;
    })
    .unwrap();
    let mut ui = Harness::new(no_device());
    let (id, mut layout) = crate::oryx_api::bundled_default_voyager_layout().unwrap();
    let keys = &mut layout.revision.layers[0].keys;
    keys[0] = serde_json::from_value(serde_json::json!({
        "tap": {"code":"KC_TRANSPARENT", "macro":[{"code":"KC_A"}]},
        "hold": {"code":"MO", "layer":1}
    }))
    .unwrap();
    keys[1] = serde_json::from_value(serde_json::json!({
        "tap": {"code":"RGB", "color":"#ff0000"}
    }))
    .unwrap();
    ui.app.layout_hash = Some(id.hash.clone());
    ui.app.layout = Some(layout);
    ui.app.view_layer = 0;
    ui.app.selected_key = Some(0);
    ui.app.glow_work.insert((0, 0), [10, 20, 30].into());
    let output = ui.settle();
    assert!(!ui.app.assignment_editable(0, 0));
    let reset = find_text(&output, ui.screen, "Reset assignment").unwrap();
    let output = ui.click(reset);
    assert!(ui.app.assignment_editable(0, 0));
    assert!(ui.app.edit_slots.iter().all(Option::is_none));
    assert_eq!(ui.app.key_edits[&(0, 0)], "KC_NO");
    assert_eq!(ui.app.glow_work[&(0, 0)].rgb, [10, 20, 30]);
    assert!(!ui.app.assignment_editable(0, 1));
    let pick = find_text(&output, ui.screen, "- pick…").unwrap();
    ui.click(pick);
    assert!(ui.app.picker_open);
    ui.app.picker_search = "KC_F13".into();
    let output = ui.settle();
    let replacement = find_text(&output, ui.screen, "F13").unwrap();
    let output = ui.click(replacement);
    assert_eq!(ui.app.key_edits[&(0, 0)], "KC_F13");
    ui.app.hydrate_staged(&id.hash);
    assert!(ui.app.assignment_editable(0, 0));
    assert_eq!(ui.app.desired_firmware_maps().0[&(0, 0)], "KC_F13");
    let revert = find_text(&output, ui.screen, "Revert this key").unwrap();
    ui.click(revert);
    assert!(!ui.app.assignment_editable(0, 0));
    assert!(ui.app.key_edits.is_empty());

    ui.app.selected_key = Some(1);
    ui.app.profile_state = ui.app.desired_firmware_state();
    ui.app.active_profile = Some("Test".into());
    ui.app.reset_unsupported_assignment(0, 1);
    assert!(ui.app.assignment_editable(0, 1));
    ui.app.revert_key_assignment(0, 1);
    assert!(!ui.app.assignment_editable(0, 1));
    assert!(load_profile("Test").unwrap().edits.is_empty());

    for serial in ["unknown", "layout/rev~kj0123456789"] {
        ui.app.connected = Some(("Voyager".into(), serial.into()));
        ui.app.reset_unsupported_assignment(0, 1);
        assert!(ui.app.key_edits.is_empty());
        assert!(!ui.app.assignment_editable(0, 1));
    }
}

#[test]
#[ignore = "integration test; run explicitly in an empty disposable HOME"]
fn first_run_skip_is_persistent() {
    let home = disposable_home();
    let mut ui = Harness::new(no_device());
    ui.screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(980.0, 600.0));
    assert!(ui.app.show_welcome);
    assert!(config::load_checked().unwrap().first_run_pending);
    let output = ui.settle();
    log_visible(&output, ui.screen, "FIRST RUN AT MINIMUM WINDOW SIZE");
    assert!(find_text(&output, ui.screen, "Welcome to Keyjitsu").is_some());
    assert!(find_text(&output, ui.screen, "Firmware setup").is_some());
    assert!(find_text(&output, ui.screen, "Set up Keyjitsu").is_some());
    assert!(find_text(
        &output,
        ui.screen,
        "Required to apply key and layer changes."
    )
    .is_some());
    assert!(visible_text(&output, ui.screen)
        .iter()
        .any(|(label, _)| label.contains("Previews, heatmaps and live RGB remain available.")));
    assert!(find_text(&output, ui.screen, "Firmware tools (optional)").is_none());
    let skip = find_text(&output, ui.screen, "Continue with limited functionality")
        .expect("skip must be visible at minimum window size");
    let editor = ui.click(skip);
    assert!(!ui.app.show_welcome);
    let labels = visible_text(&editor, ui.screen);
    assert!(labels.iter().any(|(s, _)| s.contains("offline preview")));
    assert!(!labels.iter().any(|(s, _)| s.contains("active on keyboard")));
    let key = find_text(&editor, ui.screen, "P").expect("right-hand keys must be visible");
    let inspector = ui.click(key);
    assert!(ui.app.selected_key.is_some());
    assert!(find_text(&inspector, ui.screen, "Close").is_some());
    assert!(!ui.app.setup_busy);
    assert!(!config::load_checked().unwrap().first_run_pending);
    assert!(!home.join(".keyjitsu-qmk").exists());
    drop(ui);

    verify_restart(false);
    println!("FIRST_RUN_SKIP_PASS");
}

#[test]
#[ignore = "integration test; run explicitly in an empty disposable HOME"]
fn offline_preview_is_local() {
    disposable_home();
    let mut ui = Harness::new(no_device());
    ui.screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(980.0, 600.0));
    ui.app.show_welcome = false;
    ui.app.tab = Tab::Fx;
    ui.app.fx_sel = FxSel::Press(PressEffect::Ripple);
    let output = ui.settle();
    let title = find_text(&output, ui.screen, "On-screen preview").expect("preview visible");
    let hint = find_text(
        &output,
        ui.screen,
        "Click a key to preview the effect here.",
    )
    .unwrap();
    // Use a keycap in the preview, independent of the keyboard's position and scale.
    let key = output
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Rect(r)
                if r.rect.center().y > title.y
                    && r.rect.center().y < hint.y
                    && r.rect.center().x > title.x
                    && (r.rect.width() - r.rect.height()).abs() < 0.1
                    && r.rect.width() > 10.0 =>
            {
                Some(r.rect.center())
            }
            _ => None,
        })
        .expect("visible key in preview");
    let playing = ui.click(key);
    assert!(find_text(&playing, ui.screen, "Playing on screen…").is_some());
    assert!(ui.app.fx_test_run.is_none());
    assert!(ui.app.connected.is_none());
}

#[cfg(unix)]
#[test]
#[ignore = "integration test; run explicitly in an empty disposable HOME"]
fn performance_chart_keeps_one_minute() {
    disposable_home();
    let mut ui = Harness::new(no_device());
    ui.app.show_welcome = false;
    ui.app.tab = Tab::Perf;
    let now = Instant::now();
    ui.app.perf_history.clear();
    ui.app
        .perf_history
        .push_back((now - Duration::from_secs(61), 20.0));
    ui.app
        .perf_history
        .push_back((now - Duration::from_secs(1), 5.0));
    ui.app.perf_tick = now - Duration::from_secs(1);
    let output = ui.settle();
    assert_eq!(ui.app.perf_history.len(), 2);
    assert_eq!(ui.app.perf_history.front().unwrap().1, 5.0);
    assert!(find_text(&output, ui.screen, "Show CPU in sidebar").is_some());
}

#[test]
#[ignore = "network/device integration; run explicitly in an empty disposable HOME"]
fn first_run_installs_qmk_from_welcome() {
    let home = disposable_home();
    assert!(crate::managed_qmk::supported());
    assert!(localbuild::system_tool_path("qmk").is_none());
    assert!(localbuild::system_tool_path("arm-none-eabi-gcc").is_none());

    // A real physical keyboard can be selected explicitly for local QA; by
    // default the nonexistent serial avoids acquiring anyone's HID device.
    let connected_serial = std::env::var("KEYJITSU_QA_SERIAL").ok();
    let mut ui = Harness::new(Some(
        connected_serial
            .clone()
            .unwrap_or_else(|| "__keyjitsu_qa_no_device__".into()),
    ));
    assert!(matches!(ui.app.tab, Tab::Live));
    assert!(ui.app.show_welcome);
    assert!(!ui.app.env.is_ready());
    assert!(!ui.app.setup_busy);
    assert!(!ui.app.env.qmk_cli && !ui.app.env.arm_gcc);
    assert!(
        ui.app.layout.is_some(),
        "fresh start must have a usable bundled preview"
    );

    let mut output = ui.settle();
    if connected_serial.is_some() {
        let deadline = Instant::now() + Duration::from_secs(15);
        while ui.app.connected.is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
            output = ui.settle();
        }
        assert!(
            ui.app.connected.is_some(),
            "physical Voyager not connected to the app"
        );
        println!("Physical device connected: {}", ui.app.connection_title());
    }
    log_visible(&output, ui.screen, "NORMAL FIRST RUN");
    assert!(
        !home.join(".keyjitsu-qmk").exists(),
        "first launch must not download tools"
    );
    assert!(find_text(&output, ui.screen, "Welcome to Keyjitsu").is_some());
    if connected_serial.is_some() {
        assert!(find_text(&output, ui.screen, "Voyager connected").is_some());
    }
    let setup = find_text(&output, ui.screen, "Set up Keyjitsu")
        .expect("firmware setup must be available directly on the welcome page");
    assert!(find_text(&output, ui.screen, "Continue with limited functionality").is_some());
    println!("Setup button reachable directly on welcome page at {setup:?}");
    // Exercise a real cancel during the source download, then retry via
    // the same visible button. No system settings or real device change.
    output = ui.click(setup);
    let cancel_deadline = Instant::now() + Duration::from_secs(15);
    while !ui.app.setup_log.contains("Downloading QMK firmware25")
        && ui.app.setup_busy
        && Instant::now() < cancel_deadline
    {
        std::thread::sleep(Duration::from_millis(25));
        output = ui.settle();
    }
    assert!(ui.app.setup_busy && ui.app.setup_log.contains("Downloading QMK firmware25"));
    let cancel = find_text(&output, ui.screen, "Cancel setup").expect("cancel button visible");
    let canceled_at = Instant::now();
    ui.click(cancel);
    let deadline = canceled_at + Duration::from_secs(20);
    while ui.app.setup_busy && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
        ui.settle();
    }
    assert!(
        !ui.app.setup_busy && ui.app.setup_cancelled,
        "{:?}",
        ui.app.setup_result
    );
    assert!(!ui.app.env.is_ready());
    let root = home.join(".keyjitsu-qmk/v1");
    assert!(!root.join("verified").exists());
    assert!(!root.join("firmware").exists());
    assert!(!std::fs::read_dir(&root)
        .unwrap()
        .flatten()
        .any(|e| e.file_name().to_string_lossy().starts_with("sources-")));
    output = ui.settle();
    assert!(find_text(&output, ui.screen, "Setup canceled. Resume when ready.").is_some());
    let setup = find_text(&output, ui.screen, "Set up Keyjitsu").expect("retry action visible");
    println!(
        "GUI_SETUP_CANCEL_PASS elapsed={:.2}s",
        canceled_at.elapsed().as_secs_f32()
    );
    let start = Instant::now();
    output = ui.click(setup);
    assert!(
        ui.app.setup_busy,
        "clicking the actual setup widget must launch the worker"
    );
    assert!(ui.app.setup_rx.is_some());
    assert!(find_text(&output, ui.screen, "Cancel setup").is_some());
    assert!(find_text(&output, ui.screen, "Continue with limited functionality").is_none());
    log_visible(&output, ui.screen, "SETUP RUNNING");
    let deadline = start + Duration::from_secs(180);
    let mut last_line = String::new();
    while ui.app.setup_busy && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
        ui.settle();
        if let Some(line) = ui.app.setup_log.lines().last() {
            if line != last_line && !line.starts_with("Compiling:") {
                println!("Setup: {line}");
                last_line = line.to_owned();
            }
        }
    }
    if ui.app.setup_busy {
        ui.app.setup_cancel.store(true, Ordering::SeqCst);
        panic!("managed setup did not complete within the test deadline");
    }
    assert!(
        matches!(ui.app.setup_result, Some(Ok(_))),
        "{:?}",
        ui.app.setup_result
    );
    assert!(ui.app.env.is_ready());
    assert!(ui.app.env.managed);
    assert!(ui.app.env.verified);
    assert!(!ui.app.flash_in_progress());
    let bin = home.join(".keyjitsu-qmk/v1/firmware/zsa_voyager_default.bin");
    assert!(std::fs::metadata(&bin).unwrap().len() > 0);
    crate::managed_qmk::finalize_voyager_bin(&bin).unwrap();
    println!(
        "GUI_SETUP_PASS elapsed={:.1}s artifact={} bytes",
        start.elapsed().as_secs_f32(),
        std::fs::metadata(&bin).unwrap().len()
    );

    output = ui.settle();
    log_visible(&output, ui.screen, "SETUP COMPLETE");
    assert!(find_text(&output, ui.screen, "Firmware tools ready").is_some());
    let next = find_text(&output, ui.screen, "Continue to Keyjitsu")
        .expect("successful setup must provide a clear next action");
    ui.click(next);
    assert!(!ui.app.show_welcome);
    assert!(!config::load_checked().unwrap().first_run_pending);
    drop(ui);

    verify_restart(true);
    println!("FIRST_RUN_GUI_PASS");
}

/// A new process is a real application restart. Re-creating a HID worker on
/// a different thread within the same process can reuse IOKit's stale HID
/// run loop (observed on macOS with a physically connected keyboard).
fn verify_restart(ready: bool) {
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            "gui::first_run_tests::first_run_restart_check",
            "--nocapture",
        ])
        .env("KEYJITSU_QA_EXPECT_READY", if ready { "1" } else { "0" })
        .env_remove("KEYJITSU_QA_SERIAL")
        .status()
        .expect("start fresh application process");
    assert!(status.success(), "restart check failed: {status}");
}

#[test]
#[ignore = "child process of first-run integration tests; requires a disposable HOME"]
fn first_run_restart_check() {
    let home = qa_home();
    let ready =
        std::env::var("KEYJITSU_QA_EXPECT_READY").expect("set expected environment readiness");
    assert!(matches!(ready.as_str(), "0" | "1"));
    let ready = ready == "1";
    assert!(!config::load_checked().unwrap().first_run_pending);
    let mut ui = Harness::new(no_device());
    assert!(
        !ui.app.show_welcome,
        "onboarding dismissal must persist on restart"
    );
    let output = ui.settle();
    assert!(find_text(&output, ui.screen, "Welcome to Keyjitsu").is_none());
    assert_eq!(ui.app.env.is_ready(), ready);
    assert!(!ui.app.setup_busy);
    if ready {
        assert!(ui.app.env.managed && ui.app.env.verified);
        assert!(home.join(".keyjitsu-qmk/v1/verified").is_file());
    } else {
        ui.screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(980.0, 600.0));
        let output = ui.settle();
        let settings = visible_text(&output, ui.screen)
            .into_iter()
            .find(|(label, _)| label.ends_with("  Settings"))
            .expect("Settings navigation must be visible")
            .1
            .center();
        let mut output = ui.click(settings);
        assert!(matches!(ui.app.tab, Tab::Tools));
        log_visible(&output, ui.screen, "COMPACT SETTINGS AT MINIMUM SIZE");
        let setup = find_text(&output, ui.screen, "Set up build environment");
        assert!(setup.is_some(), "setup must be visible without scrolling");
        assert!(
            find_text(&output, ui.screen, "Check for updates").is_some(),
            "update check must be visible without scrolling"
        );
        let details = find_text(&output, ui.screen, "Build environment details")
            .expect("toolchain details must be discoverable");
        assert!(find_text(&output, ui.screen, "ARM compiler").is_none());
        output = ui.click(details);
        for _ in 0..15 {
            if find_text(&output, ui.screen, "ARM compiler").is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
            output = ui.settle();
        }
        assert!(find_text(&output, ui.screen, "ARM compiler").is_some());
        println!("COMPACT_SETTINGS_PASS");
        assert!(!home.join(".keyjitsu-qmk").exists());
    }
    println!("FIRST_RUN_RESTART_PASS ready={ready}");
}

#[test]
#[ignore = "GUI integration; requires an empty disposable HOME"]
fn main_window_close_respects_background_and_flash() {
    disposable_home();
    let mut ui = Harness::new(no_device());
    for (writing, quit) in [(false, false), (true, false), (true, true), (false, true)] {
        #[cfg(target_os = "macos")]
        {
            ui.app.tray_quit_armed = quit;
        }
        ui.app.flash_state = writing.then_some(FlashState::Working {
            phase: "Writing firmware",
            fraction: 0.5,
        });
        let mut input = RawInput {
            screen_rect: Some(ui.screen),
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .events
            .push(egui::ViewportEvent::Close);
        let output = ui.ctx.run(input, |ctx| ui.app.update_frame(ctx));
        let commands = &output.viewport_output[&egui::ViewportId::ROOT].commands;
        let hide = cfg!(target_os = "macos") && (!quit || writing);
        assert_eq!(
            commands.contains(&egui::ViewportCommand::CancelClose),
            hide || writing
        );
        assert_eq!(
            commands.contains(&egui::ViewportCommand::Visible(false)),
            hide
        );
        assert_eq!(ui.app.flash_close_blocked, writing && !hide);
        #[cfg(target_os = "macos")]
        if hide {
            assert!(!ui.app.tray_quit_armed);
            crate::macos_status::request_open_for_test();
            let reopened = ui.frame(vec![]);
            let commands = &reopened.viewport_output[&egui::ViewportId::ROOT].commands;
            assert!(commands.contains(&egui::ViewportCommand::Visible(true)));
            assert!(commands.contains(&egui::ViewportCommand::Minimized(false)));
            assert!(commands.contains(&egui::ViewportCommand::Focus));
        }
    }
}

/// Test the actual disabled update control; the candidate is deliberately
/// nonexistent and cannot modify an installed app even if this test regresses.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "GUI integration; requires an empty disposable HOME"]
fn update_button_blocks_firmware_operations() {
    let home = disposable_home();
    let mut ui = Harness::new(no_device());
    ui.app.update_rx = None;
    ui.app.update_state = None;
    ui.app.update_ready = Some(crate::macos_updater::PreparedUpdate {
        staged_app: home.join("nonexistent-candidate.app"),
        target_app: home.join("nonexistent-target.app"),
        release_tag: "signed-macos-v0.10.0-beta.9-abc1234".into(),
    });

    fn frame(ui: &mut Harness, events: Vec<InputEvent>) -> egui::FullOutput {
        let input = RawInput {
            screen_rect: Some(ui.screen),
            max_texture_side: Some(4096),
            time: Some(ui.started.elapsed().as_secs_f64()),
            events,
            ..Default::default()
        };
        let app = &mut ui.app;
        ui.ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| app.ui_app_card(ui));
        })
    }

    for (setup, build, flash, reason) in [
        (true, false, false, "Finish firmware setup before updating."),
        (
            false,
            true,
            false,
            "Finish building firmware before updating.",
        ),
        (
            false,
            false,
            true,
            "Finish flashing firmware before updating.",
        ),
    ] {
        ui.app.setup_busy = setup;
        ui.app.build_busy = build;
        ui.app.flash_state = flash.then_some(FlashState::WaitingForBootloader);
        // flash_in_progress uses the receiver as well as the current phase.
        let (_sender, receiver) = std::sync::mpsc::channel::<FlashState>();
        ui.app.flash_rx = flash.then_some(receiver);
        frame(&mut ui, vec![]);
        let output = frame(&mut ui, vec![]);
        assert!(find_text(&output, ui.screen, reason).is_some());
        let pos = find_text(&output, ui.screen, "Install update and restart")
            .expect("update action remains visible while blocked");
        frame(&mut ui, vec![InputEvent::PointerMoved(pos)]);
        for pressed in [true, false] {
            let output = frame(
                &mut ui,
                vec![InputEvent::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            assert!(!output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .contains(&egui::ViewportCommand::Close));
        }
        assert!(
            ui.app.update_download_error.is_none(),
            "blocked button invoked installer"
        );
        println!("UPDATE_BLOCKED: {reason}");
    }

    ui.app.setup_busy = false;
    ui.app.build_busy = false;
    ui.app.flash_state = None;
    ui.app.flash_rx = None;
    let output = frame(&mut ui, vec![]);
    assert!(find_text(&output, ui.screen, "Install update and restart").is_some());
    assert!(!visible_text(&output, ui.screen)
        .iter()
        .any(|(s, _)| s.contains("before updating.")));
    println!("UPDATE_GUARD_GUI_PASS");
}

/// The file dialog is intentionally not automated; exercise the real page,
/// exact-state reader and recovery handler in a disposable profile.
#[test]
#[ignore = "GUI integration; requires an empty disposable HOME"]
fn firmware_state_recovery_is_selective() {
    let home = disposable_home();
    let mut ui = Harness::new(no_device());
    let layout = ui.app.layout.as_ref().expect("bundled Voyager layout");
    let hash = layout.hash_id.clone();
    let revision = layout.revision.hash_id.clone();
    let state = FirmwareState::new(
        hash.clone(),
        revision.clone(),
        vec![FirmwareEdit {
            layer: 0,
            key: 1,
            code: "KC_F12".into(),
        }],
        vec![],
        vec![],
        vec![],
        vec![FirmwareGlow {
            layer: 0,
            key: 1,
            glow: [13, 29, 47].into(),
        }],
    );
    let marker = state.state_id().unwrap();
    let serial = format!("{hash}/{revision}~kj{marker}");
    let source = home.join("fixture");
    let states = source.join("firmware-states");
    std::fs::create_dir_all(&states).unwrap();
    let state_path = states.join(format!("{marker}.json"));
    std::fs::write(&state_path, serde_json::to_vec_pretty(&state).unwrap()).unwrap();
    std::fs::write(
        source.join("config.json"),
        br#"{"schema_version":1,"show_cpu_header":false}"#,
    )
    .unwrap();
    let archive = home.join("fixture.zip");
    crate::portable_backup::export_to(&archive, &source).unwrap();

    config::update(|cfg| {
        cfg.first_run_pending = false;
        cfg.show_cpu_header = true;
    })
    .unwrap();
    ui.app.show_welcome = false;
    ui.app.tab = Tab::Tools;
    ui.app.connected = Some(("Voyager".into(), serial.clone()));
    // The real idle worker may deliver its initial generation-0 disconnect.
    // Our simulated connection is newer and must survive that stale event.
    ui.app.connection_generation = Some(1);
    ui.app.firmware_state = None;
    // The test checks GUI enablement, not compilation. No real device or
    // toolchain is acquired and neither build nor flash is invoked.
    ui.app.env = localbuild::BuildEnv {
        qmk_cli: true,
        arm_gcc: true,
        make: true,
        managed: false,
        msys_ready: false,
        verified: true,
        firmware_dir: Some(home.join("fake-qmk")),
    };
    assert_eq!(
        ui.app.device_state_kind(),
        DeviceStateKind::MissingFirmwareState
    );
    let output = ui.settle();
    println!(
        "STATE AFTER FRAME: {:?}, tab settings={}, welcome={}",
        ui.app.device_state_kind(),
        matches!(ui.app.tab, Tab::Tools),
        ui.app.show_welcome
    );
    log_visible(&output, ui.screen, "FIRMWARE RECOVERY SETTINGS");
    assert!(find_text(&output, ui.screen, "Voyager connected").is_some());
    assert!(find_text(&output, ui.screen, "Firmware state missing").is_some());
    assert!(find_text(&output, ui.screen, "Restore firmware state…").is_some());
    assert!(ui.app.publish_blocker().is_some());

    let primary = crate::oryx_api::cache_dir()
        .unwrap()
        .join("firmware-states")
        .join(format!("{marker}.json"));
    let durable = home
        .join(".keyjitsu/firmware-states")
        .join(format!("{marker}.json"));
    let wrong = home.join("wrong.json");
    std::fs::write(&wrong, b"{}").unwrap();
    assert!(ui.app.restore_firmware_state_from_path(&wrong).is_err());
    assert!(!primary.exists() && !durable.exists());
    assert!(ui.app.firmware_state.is_none());

    // A damaged record must be preserved, not silently discarded.
    std::fs::create_dir_all(primary.parent().unwrap()).unwrap();
    std::fs::write(&primary, b"damaged original").unwrap();
    ui.app.restore_firmware_state_from_path(&archive).unwrap();
    assert_eq!(
        ui.app.device_state_kind(),
        DeviceStateKind::VerifiedFirmware
    );
    assert_eq!(ui.app.firmware_state.as_ref(), Some(&state));
    assert_eq!(
        FirmwareState::load_checked(&marker).unwrap(),
        Some(state.clone())
    );
    assert_eq!(
        std::fs::read(primary.with_extension("json.corrupt")).unwrap(),
        b"damaged original"
    );
    assert_eq!(
        std::fs::read(&primary).unwrap(),
        std::fs::read(&durable).unwrap()
    );
    assert!(config::load_checked().unwrap().show_cpu_header);
    assert_eq!(ui.app.device_glow_map()[&(0, 1)].rgb, [13, 29, 47]);
    assert_eq!(ui.app.glow_work[&(0, 1)].rgb, [13, 29, 47]);
    assert!(ui.app.publish_blocker().is_none());
    assert!(!ui.app.flash_in_progress());
    let output = ui.settle();
    assert!(find_text(&output, ui.screen, "Voyager connected · Firmware verified").is_some());
    assert!(find_text(&output, ui.screen, "Restore firmware state…").is_none());

    // A malformed marker is not a normal Oryx baseline. A valid unmarked
    // serial is still usable by a genuinely new Oryx user.
    ui.app.firmware_state = None;
    ui.app.connected = Some(("Voyager".into(), format!("{hash}/{revision}~kjbad")));
    assert_eq!(
        ui.app.device_state_kind(),
        DeviceStateKind::UnknownDeviceIdentity
    );
    assert!(ui.app.publish_blocker().is_some());
    ui.app.connected = Some(("Voyager".into(), format!("{hash}/{revision}")));
    assert_eq!(ui.app.device_state_kind(), DeviceStateKind::OryxBaseline);
    assert!(ui.app.publish_blocker().is_none());
    ui.app.layout = None;
    assert!(ui.app.publish_blocker().is_some());
    ui.app.start_local_build(false);
    assert!(!ui.app.build_busy);
    assert!(matches!(ui.app.build_result, Some(Err(_))));
    println!("FIRMWARE_RECOVERY_GUI_PASS");
}

/// Optional local QA using a previously provisioned disposable QMK home and
/// a trusted exact-state backup. Compiles without touching the actual HID
/// device or flashing. The matching Oryx layout/source cache may be supplied
/// in that home before running the test.
#[test]
#[ignore = "integration test; requires a disposable HOME with verified managed QMK and a matching backup"]
fn recovered_firmware_build_preserves_identity() {
    let home = qa_home();
    let serial = std::env::var("KEYJITSU_QA_FIRMWARE_SERIAL").expect("set QA firmware serial");
    let backup = std::path::PathBuf::from(
        std::env::var_os("KEYJITSU_QA_STATE_BACKUP").expect("set QA backup file"),
    );
    let marker = firmware_state::state_id_from_serial(&serial)
        .unwrap()
        .to_string();
    let id = LayoutId::from_serial(&serial).unwrap();
    let state = crate::portable_backup::matching_firmware_state(&backup, &serial).unwrap();
    assert!(
        !state.needs_action_normalization(),
        "fixture requires normalization"
    );
    let primary = crate::oryx_api::cache_dir()
        .unwrap()
        .join("firmware-states")
        .join(format!("{marker}.json"));
    let durable = home
        .join(".keyjitsu/firmware-states")
        .join(format!("{marker}.json"));
    assert!(
        !primary.exists() && !durable.exists(),
        "use an unimported state"
    );
    config::update(|cfg| {
        cfg.last_layout = Some(serial.clone());
        cfg.first_run_pending = false;
    })
    .unwrap();
    let mut ui = Harness::new(no_device());
    assert!(ui.app.env.is_ready() && ui.app.env.managed && ui.app.env.verified);
    ui.app.connected = Some(("Voyager".into(), serial.clone()));
    ui.app.connection_generation = Some(1);
    let layout = ui.app.layout.as_ref().unwrap();
    assert_eq!(layout.hash_id, id.hash);
    assert_eq!(layout.revision.hash_id, id.revision);
    assert_eq!(
        ui.app.device_state_kind(),
        DeviceStateKind::MissingFirmwareState
    );
    ui.app.restore_firmware_state_from_path(&backup).unwrap();
    assert_eq!(ui.app.firmware_state.as_ref(), Some(&state));
    assert_eq!(
        ui.app.pending_firmware_count(),
        0,
        "restore must not invent edits"
    );
    assert!(ui.app.publish_blocker().is_none());
    ui.app.start_local_build(false);
    assert!(ui.app.build_busy, "{:?}", ui.app.build_result);
    assert_eq!(
        ui.app.build_state_id.as_deref(),
        Some(marker.as_str()),
        "compiled state differs from the restored state"
    );
    let start = Instant::now();
    while ui.app.build_busy && start.elapsed() < Duration::from_secs(120) {
        std::thread::sleep(Duration::from_millis(100));
        ui.settle();
    }
    if ui.app.build_busy {
        ui.app.build_cancel.store(true, Ordering::SeqCst);
        panic!("firmware build exceeded test deadline");
    }
    assert!(
        matches!(ui.app.build_result, Some(Ok(_))),
        "{}",
        ui.app.build_log
    );
    assert_eq!(ui.app.last_build_state_id.as_deref(), Some(marker.as_str()));
    assert!(!ui.app.flash_in_progress());
    let bin = ui.app.last_build_bin.as_ref().unwrap();
    assert!(std::fs::metadata(bin).unwrap().len() > 0);
    println!(
        "RECOVERED_FIRMWARE_BUILD_PASS elapsed={:.1}s size={} marker_matches=true",
        start.elapsed().as_secs_f32(),
        std::fs::metadata(bin).unwrap().len()
    );
}

/// A dropped setup worker must not leave the application stuck in its busy
/// state. The user can retry with the ordinary setup button.
#[test]
#[ignore = "GUI integration; requires an empty disposable HOME"]
fn setup_worker_disconnect_recovers_ui() {
    disposable_home();
    let mut ui = Harness::new(no_device());
    let (tx, rx) = std::sync::mpsc::channel::<crate::managed_qmk::SetupMsg>();
    ui.app.setup_busy = true;
    ui.app.setup_rx = Some(rx);
    drop(tx);
    let output = ui.settle();
    assert!(!ui.app.setup_busy);
    assert!(ui.app.setup_rx.is_none());
    assert!(matches!(ui.app.setup_result, Some(Err(_))));
    assert!(find_text(&output, ui.screen, "Set up Keyjitsu").is_some());
    assert!(find_text(
        &output,
        ui.screen,
        "Setup incomplete. Retry or continue with limited functionality."
    )
    .is_some());
    println!("SETUP_WORKER_DISCONNECT_PASS");
}

/// Release gate for the actual editor/build path. The test uses a matching
/// trusted state and an isolated managed environment. USB flash/reconnect
/// notifications are synthetic; no hardware writer is started. Both real
/// compiled artifacts and their state records remain available for manual QA.
#[test]
#[ignore = "release integration; requires a disposable HOME with managed QMK and a matching state backup"]
fn release_editor_build_reconnect_and_restore() {
    let home = qa_home();
    let serial = std::env::var("KEYJITSU_QA_FIRMWARE_SERIAL").expect("set QA firmware serial");
    let backup = std::path::PathBuf::from(
        std::env::var_os("KEYJITSU_QA_STATE_BACKUP").expect("set QA backup file"),
    );
    let id = LayoutId::from_serial(&serial).unwrap();
    let original = crate::portable_backup::matching_firmware_state(&backup, &serial).unwrap();
    let marker = original.state_id().unwrap();
    assert!(!original.needs_action_normalization());
    let saved = config::load_checked().unwrap();
    assert!(saved.active_profile.is_none());
    assert!(saved.staged_edits.is_empty() && saved.staged_dances.is_empty());
    assert!(saved.custom_layer_sets.is_empty() && saved.removed_layer_sets.is_empty());
    original.restore_matching_backup(&serial).unwrap();
    config::update(|cfg| {
        cfg.last_layout = Some(serial.clone());
        cfg.first_run_pending = false;
    })
    .unwrap();
    let output_dir = home.join("release-qa-artifacts");
    std::fs::create_dir(&output_dir).unwrap();
    let mut ui = Harness::new(no_device());
    assert!(ui.app.env.is_ready() && ui.app.env.managed && ui.app.env.verified);
    let (device_tx, device_rx) = std::sync::mpsc::channel::<DevEvent>();
    ui.app.erx = device_rx;
    let connect = |generation, serial: &str| {
        device_tx
            .send(DevEvent::Connected {
                model: "Voyager".into(),
                serial: serial.to_string(),
                generation,
            })
            .unwrap();
    };
    connect(1, &serial);
    ui.settle();
    assert_eq!(
        ui.app.device_state_kind(),
        DeviceStateKind::VerifiedFirmware
    );
    assert_eq!(ui.app.firmware_state.as_ref(), Some(&original));
    assert_eq!(ui.app.pending_firmware_count(), 0);

    fn build(ui: &mut Harness, expected: &str, destination: &std::path::Path) {
        assert!(ui.app.publish_blocker().is_none());
        ui.app.start_local_build(false);
        assert!(ui.app.build_busy, "{:?}", ui.app.build_result);
        assert_eq!(ui.app.build_state_id.as_deref(), Some(expected));
        let start = Instant::now();
        while ui.app.build_busy && start.elapsed() < Duration::from_secs(120) {
            std::thread::sleep(Duration::from_millis(100));
            ui.settle();
        }
        if ui.app.build_busy {
            ui.app.build_cancel.store(true, Ordering::SeqCst);
            panic!("release test build timed out");
        }
        assert!(
            matches!(ui.app.build_result, Some(Ok(_))),
            "{}",
            ui.app.build_log
        );
        assert_eq!(ui.app.last_build_state_id.as_deref(), Some(expected));
        assert!(!ui.app.flash_in_progress());
        let bin = ui.app.last_build_bin.as_ref().unwrap();
        std::fs::copy(bin, destination).unwrap();
        let image =
            crate::cmd_flash::acquire_firmware(Some(destination.to_str().unwrap()), false, None)
                .unwrap();
        crate::cmd_flash::validate_voyager_flash_pair(0x3297, 0x0791, &image).unwrap();
        assert!(crate::cmd_flash::validate_voyager_flash_pair(0x3297, 0x1791, &image).is_err());
        let bytes = std::fs::read(destination).unwrap();
        let utf16: Vec<u8> = expected.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(
            bytes
                .windows(expected.len())
                .any(|w| w == expected.as_bytes())
                || bytes.windows(utf16.len()).any(|w| w == utf16.as_slice()),
            "state marker missing from compiled firmware"
        );
        println!(
            "RELEASE_BUILD_PASS elapsed={:.1}s size={}",
            start.elapsed().as_secs_f32(),
            bytes.len()
        );
    }

    let restore_bin = output_dir.join("restore.bin");
    build(&mut ui, &marker, &restore_bin);
    std::fs::write(
        output_dir.join("restore-state.json"),
        serde_json::to_vec_pretty(&original).unwrap(),
    )
    .unwrap();
    // Select a plain letter/number outside configured combos, not a layer,
    // modifier, bootloader or other essential control.
    let combos = ui.app.combo_member_mask(0);
    let (key, previous_code) = (0..ui.app.geometry().len())
        .find_map(|key| {
            let assignment = ui.app.device_key(0, key)?;
            if combos[key]
                || !ui.app.assignment_editable(0, key)
                || assignment.hold.is_some()
                || assignment.double_tap.is_some()
                || assignment.tap_hold.is_some()
            {
                return None;
            }
            let code = assignment.tap.as_ref()?.qmk_code()?;
            let plain = code.strip_prefix("KC_")?;
            (plain.len() == 1 && plain.as_bytes()[0].is_ascii_alphanumeric()).then_some((key, code))
        })
        .expect("a plain remappable key");
    ui.app.edit_slots = [Some("KC_F13".into()), None, None, None];
    ui.app.stage_slots(0, key);
    assert_eq!(ui.app.pending_firmware_count(), 1);
    let staged = config::load_checked().unwrap();
    assert_eq!(staged.staged_edits.len(), 1);
    assert_eq!(staged.staged_edits[0].code, "KC_F13");
    let target = ui.app.desired_firmware_state().unwrap();
    let target_marker = target.state_id().unwrap();
    assert_ne!(target_marker, marker);
    let target_serial = format!("{}/{}~kj{}", id.hash, id.revision, target_marker);
    let test_bin = output_dir.join("test.bin");
    build(&mut ui, &target_marker, &test_bin);
    assert_ne!(
        std::fs::read(&restore_bin).unwrap(),
        std::fs::read(&test_bin).unwrap()
    );
    assert_eq!(
        FirmwareState::load_checked(&target_marker).unwrap(),
        Some(target.clone())
    );
    std::fs::write(
        output_dir.join("test-state.json"),
        serde_json::to_vec_pretty(&target).unwrap(),
    )
    .unwrap();

    fn simulate_flash(ui: &mut Harness, expected: &str) -> std::sync::mpsc::Sender<FlashState> {
        let (tx, rx) = std::sync::mpsc::channel();
        ui.app.expected_firmware_generation = ui.app.connection_generation;
        ui.app.expected_firmware_state = Some(expected.to_string());
        ui.app.flash_write_completed = false;
        ui.app.flash_state = None;
        ui.app.flash_rx = Some(rx);
        ui.app.build_busy = true;
        tx
    }
    let flash = simulate_flash(&mut ui, &target_marker);
    flash.send(FlashState::WaitingForBootloader).unwrap();
    ui.settle();
    assert!(ui.app.flash_in_progress());
    flash.send(FlashState::Failed("canceled".into())).unwrap();
    ui.settle();
    assert!(!ui.app.flash_in_progress());
    assert_eq!(ui.app.pending_firmware_count(), 1);
    assert!(matches!(ui.app.build_result, Some(Err(_))));
    assert_eq!(config::load_checked().unwrap().staged_edits.len(), 1);

    // Reconnect may arrive before the writer reports completion. An old
    // firmware marker must not discard the staged edit.
    let flash = simulate_flash(&mut ui, &target_marker);
    connect(2, &serial);
    flash.send(FlashState::Done).unwrap();
    ui.settle();
    assert!(matches!(ui.app.build_result, Some(Err(_))));
    assert_eq!(ui.app.pending_firmware_count(), 1);
    assert_eq!(ui.app.firmware_state.as_ref(), Some(&original));
    assert_eq!(config::load_checked().unwrap().staged_edits.len(), 1);

    // A successful write is not enough: only a newer matching connection
    // confirms the target and removes the applied staged edit.
    let flash = simulate_flash(&mut ui, &target_marker);
    flash.send(FlashState::Done).unwrap();
    ui.settle();
    assert!(ui.app.flash_write_completed);
    assert_eq!(ui.app.pending_firmware_count(), 1);
    device_tx
        .send(DevEvent::Disconnected { generation: 2 })
        .unwrap();
    connect(3, &target_serial);
    ui.settle();
    assert!(!ui.app.flash_write_completed);
    assert!(ui.app.expected_firmware_state.is_none());
    assert!(matches!(ui.app.build_result, Some(Ok(_))));
    assert_eq!(
        ui.app.device_state_kind(),
        DeviceStateKind::VerifiedFirmware
    );
    assert_eq!(ui.app.firmware_state.as_ref(), Some(&target));
    assert_eq!(ui.app.pending_firmware_count(), 0);
    assert!(config::load_checked().unwrap().staged_edits.is_empty());

    // Restore the original firmware in the same simulated event model.
    let flash = simulate_flash(&mut ui, &marker);
    flash.send(FlashState::Done).unwrap();
    ui.settle();
    connect(4, &serial);
    ui.settle();
    assert_eq!(ui.app.firmware_state.as_ref(), Some(&original));
    assert_eq!(ui.app.pending_firmware_count(), 0);
    assert_eq!(
        ui.app.device_state_kind(),
        DeviceStateKind::VerifiedFirmware
    );
    assert_eq!(
        ui.app
            .device_key(0, key)
            .unwrap()
            .tap
            .unwrap()
            .qmk_code()
            .as_deref(),
        Some(previous_code.as_str())
    );
    std::fs::write(output_dir.join("test-info.txt"), format!(
        "Layer: 0\nVisual key index (zero-based): {key}\nQMK layout position: {}\nOriginal: {previous_code}\nTest: KC_F13\nOriginal marker: {marker}\nTest marker: {target_marker}\n",
        ui.app.geometry().keys[key].layout_pos
    )).unwrap();
    println!("RELEASE_EDITOR_RECONNECT_PASS (simulated USB events; no hardware flash)");
}

#[test]
#[ignore = "GUI integration; requires an empty disposable HOME"]
fn drag_only_from_empty_area() {
    disposable_home();
    let mut ui = Harness::new(no_device());
    let output = ui.settle();
    let button = find_text(&output, ui.screen, "Continue with limited functionality").unwrap();
    for (pos, drag) in [(egui::pos2(5., 5.), true), (button, false)] {
        ui.frame(vec![InputEvent::PointerMoved(pos)]);
        for pressed in [true, false] {
            let frame = ui.frame(vec![InputEvent::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
            let commands = &frame.viewport_output[&egui::ViewportId::ROOT].commands;
            assert_eq!(
                commands.contains(&egui::ViewportCommand::StartDrag),
                drag && pressed
            );
        }
    }
    assert!(!ui.app.show_welcome);
}

#[test]
#[ignore = "GUI integration; requires an empty disposable HOME"]
fn theme_toggle_persists_at_minimum_size() {
    // Match a real relaunch. The macOS HID manager belongs to the original
    // worker's run loop, so don't recreate workers in the same process.
    let light = std::env::var_os("KEYJITSU_QA_THEME_RESTART").is_some();
    if light {
        qa_home();
    } else {
        disposable_home();
        config::update(|cfg| {
            cfg.first_run_pending = false;
            cfg.skip_update_check_on_start = true;
        })
        .unwrap();
    }
    {
        let mut ui = Harness::new(no_device());
        ui.screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(980., 600.));
        let layout = ui.settle();
        assert!(find_text(&layout, ui.screen, "Light mode").is_none());
        assert!(find_text(&layout, ui.screen, "Theme · dark").is_none());
        assert!(find_text(&layout, ui.screen, "Theme · light").is_none());
        ui.app.tab = Tab::Tools;
        let output = ui.settle();
        let label =
            find_text(&output, ui.screen, "Light mode").expect("visible appearance setting");
        let pos = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Circle(knob)
                    if knob.center.x > label.x && (knob.center.y - label.y).abs() < 5.0 =>
                {
                    Some(knob.center)
                }
                _ => None,
            })
            .expect("light mode switch beside its label");
        assert_eq!(ui.ctx.style().visuals.dark_mode, !light);
        ui.click(pos);
        assert_eq!(ui.ctx.style().visuals.dark_mode, light);
        assert_eq!(config::load_checked().unwrap().light_mode, !light);
    }
    if !light {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "gui::first_run_tests::theme_toggle_persists_at_minimum_size",
            ])
            .env("KEYJITSU_QA_THEME_RESTART", "1")
            .status()
            .unwrap();
        assert!(status.success());
        assert!(!config::load_checked().unwrap().light_mode);
    }
}
