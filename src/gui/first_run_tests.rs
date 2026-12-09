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

    fn scroll(&mut self) -> egui::FullOutput {
        let pos = Pos2::new(self.screen.width() * 0.6, self.screen.height() * 0.75);
        self.frame(vec![InputEvent::PointerMoved(pos)]);
        self.frame(vec![InputEvent::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::new(0.0, -340.0),
            modifiers: egui::Modifiers::NONE,
        }]);
        for _ in 0..8 {
            self.frame(vec![]);
            std::thread::sleep(Duration::from_millis(12));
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

#[test]
#[ignore = "network/device integration; run explicitly in an empty disposable HOME"]
fn first_run_installs_qmk_from_real_settings_button() {
    // Refuse to run on a normal home directory or with existing user data.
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
    assert!(!crate::oryx_api::cache_dir().unwrap().exists());
    assert!(!home.join(".keyjitsu-qmk").exists());
    assert!(!home.join(".keyjitsu").exists());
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
    let settings = visible_text(&output, ui.screen)
        .into_iter()
        .find(|(label, _)| label.ends_with("  Settings"))
        .expect("Settings navigation must be visible")
        .1
        .center();
    println!("Click Settings at {settings:?}");
    output = ui.click(settings);
    assert!(
        matches!(ui.app.tab, Tab::Tools),
        "Settings click did not navigate"
    );
    log_visible(&output, ui.screen, "SETTINGS INITIAL VIEW");
    let mut setup = find_text(&output, ui.screen, "Set up build environment");
    let mut scrolls = 0;
    while setup.is_none() && scrolls < 6 {
        output = ui.scroll();
        scrolls += 1;
        setup = find_text(&output, ui.screen, "Set up build environment");
    }
    let setup = setup.expect("QMK setup button must be reachable");
    println!("Setup button reachable after {scrolls} scroll(s), at {setup:?}");
    log_visible(&output, ui.screen, "SETUP ACTION");
    let start = Instant::now();
    output = ui.click(setup);
    assert!(
        ui.app.setup_busy,
        "clicking the actual setup widget must launch the worker"
    );
    assert!(ui.app.setup_rx.is_some());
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

    // Settings must show completion on the very next rendered frame.
    output = ui.settle();
    log_visible(&output, ui.screen, "SETUP COMPLETE");
    assert!(
        find_text(&output, ui.screen, "Ready").is_some()
            || visible_text(&output, ui.screen)
                .iter()
                .any(|(s, _)| s.contains("Tools and source verified"))
    );
    println!("FIRST_RUN_GUI_PASS");
}
