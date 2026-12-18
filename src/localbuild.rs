//! Fully-local firmware builds: fetch Oryx's *generated* QMK source (anonymous,
//! no login), apply the user's key remaps to `keymap.c`, then compile with a
//! local `qmk` + `qmk_firmware` checkout. The resulting `.bin` is flashed by
//! the normal flash path.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use eframe::egui;

use crate::keymap;
use crate::oryx_api::cache_dir;

/// Refuse to cache an Oryx source download bigger than this (it's a small
/// keymap zip; anything larger is a truncated/garbage response).
const MAX_SOURCE_ZIP_BYTES: u64 = 8 * 1024 * 1024;
const MAX_SOURCE_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_SOURCE_EXTRACTED_BYTES: u64 = 32 * 1024 * 1024;
const MAX_SOURCE_FILES: usize = 256;
const SOURCE_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// How often to poll the `qmk compile` child while streaming its output.
const COMPILE_POLL: Duration = Duration::from_millis(120);

/// A remap coming from the GUI: layer + `LAYOUT` position + new keycode.
pub struct KeyEdit {
    pub layer: u8,
    pub position: usize,
    pub keycode: String,
}

pub use crate::keymap::GlowEdit;

/// A brand-new layer to append: its index + (LAYOUT position → keycode) list.
pub struct NewLayer {
    pub position: u8,
    pub keys: Vec<(usize, String)>,
}

pub struct BuildSpec {
    pub revision: String,
    pub edits: Vec<KeyEdit>,
    pub dances: Vec<crate::keymap::DanceSpec>,
    /// Immutable Oryx source positions to remove before applying logical edits.
    pub removed_layers: Vec<u8>,
    pub new_layers: Vec<NewLayer>,
    pub glow: Vec<GlowEdit>,
    pub firmware_serial: Option<String>,
}

/// What the local toolchain looks like right now.
pub struct BuildEnv {
    pub qmk_cli: bool,
    pub make: bool,
    pub managed: bool,
    pub msys_ready: bool,
    pub verified: bool,
    pub arm_gcc: bool,
    pub firmware_dir: Option<PathBuf>,
}

impl BuildEnv {
    pub fn is_ready(&self) -> bool {
        self.qmk_cli
            && self.arm_gcc
            && self.firmware_dir.is_some()
            && (!self.managed || (self.make && self.verified))
    }
}

/// Finder-launched apps often lack ~/.local/bin (pipx) and Homebrew in PATH.
/// Probe the usual macOS locations without requiring a shell profile.
pub(crate) fn system_tool_path(cmd: &str) -> Option<PathBuf> {
    let mut search_dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).collect())
        .unwrap_or_default();
    if let Some(home) = directories::UserDirs::new().map(|u| u.home_dir().to_path_buf()) {
        search_dirs.push(home.join(".local/bin"));
    }
    search_dirs.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/bin"),
    ]);
    search_dirs
        .into_iter()
        .flat_map(|dir| {
            let path = dir.join(cmd);
            #[cfg(target_os = "windows")]
            {
                [path, dir.join(format!("{cmd}.exe"))]
            }
            #[cfg(not(target_os = "windows"))]
            {
                [path]
            }
        })
        .find(|candidate| {
            candidate.is_file()
                && system_probe_allowed(cmd, candidate)
                && Command::new(candidate)
                    .arg("--version")
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false)
        })
}

// Avoid triggering the system developer-tools installation dialog just by
// opening Settings on a fresh Mac.
fn system_probe_allowed(cmd: &str, path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    if cmd == "make" && path == Path::new("/usr/bin/make") {
        return Command::new("/usr/bin/xcode-select")
            .arg("-p")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
    }
    let _ = (cmd, path);
    true
}

pub(crate) fn build_tool_path(managed: bool) -> std::ffi::OsString {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).collect())
        .unwrap_or_default();
    if let Some(home) = directories::UserDirs::new().map(|u| u.home_dir().to_path_buf()) {
        dirs.push(home.join(".local/bin"));
    }
    dirs.push(PathBuf::from("/opt/homebrew/bin"));
    dirs.push(PathBuf::from("/usr/local/bin"));
    if managed {
        let mut preferred = crate::managed_qmk::bin_dirs();
        preferred.extend(dirs);
        dirs = preferred;
    }
    std::env::join_paths(dirs).unwrap_or_else(|_| std::env::var_os("PATH").unwrap_or_default())
}

/// Preserve explicitly configured and existing QMK installations. Only
/// app-owned downloaded sources are tied to the pinned managed revision.
fn usable_qmk_source(path: &Path) -> bool {
    if crate::managed_qmk::owns_source(path) || path.join(".keyjitsu-managed-qmk").exists() {
        crate::managed_qmk::verify_source(path)
    } else {
        is_qmk_tree(path)
    }
}

pub fn detect_env() -> BuildEnv {
    let cfg = crate::config::load();
    let explicit = cfg
        .qmk_firmware_dir
        .map(PathBuf::from)
        .filter(|p| usable_qmk_source(p));
    let managed = crate::managed_qmk::firmware_dir()
        .ok()
        .filter(|p| crate::managed_qmk::verify_source(p));
    let mut candidates = Vec::new();
    if let Some(home) = directories::UserDirs::new().map(|u| u.home_dir().to_path_buf()) {
        candidates.push(home.join("qmk_firmware"));
        candidates.push(home.join("Documents/qmk_firmware"));
        candidates.push(home.join("src/qmk_firmware"));
    }
    let msys_ready = crate::windows_qmk::probe().is_some();
    let system_qmk = system_tool_path("qmk").is_some() || msys_ready;
    let system_arm = system_tool_path("arm-none-eabi-gcc").is_some() || msys_ready;
    let legacy = candidates.into_iter().find(|p| usable_qmk_source(p));
    let firmware_dir = if system_qmk && system_arm {
        explicit.clone()
    } else {
        None
    }
    .or_else(|| {
        if system_qmk && system_arm {
            legacy.clone().or(managed.clone())
        } else {
            managed.clone().or(explicit).or(legacy)
        }
    });
    let managed = firmware_dir
        .as_ref()
        .is_some_and(|p| crate::managed_qmk::verify_source(p));
    BuildEnv {
        qmk_cli: if managed && cfg!(target_os = "windows") {
            msys_ready
        } else if managed {
            tool_path("qmk", true).is_some()
        } else {
            system_qmk
        },
        arm_gcc: if managed && cfg!(target_os = "windows") {
            msys_ready
        } else if managed {
            tool_path("arm-none-eabi-gcc", true).is_some()
        } else {
            system_arm
        },
        make: msys_ready || system_tool_path("make").is_some(),
        managed,
        msys_ready,
        verified: !managed || crate::managed_qmk::verified(),
        firmware_dir,
    }
}

pub(crate) fn tool_path(cmd: &str, managed: bool) -> Option<PathBuf> {
    if managed {
        for dir in crate::managed_qmk::bin_dirs() {
            let candidate = dir.join(cmd);
            if candidate.is_file()
                && Command::new(&candidate)
                    .arg("--version")
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .is_ok_and(|s| s.success())
            {
                return Some(candidate);
            }
        }
    }
    system_tool_path(cmd)
}

pub(crate) fn is_qmk_tree(p: &Path) -> bool {
    p.join("Makefile").is_file() && p.join("keyboards/zsa/voyager").is_dir()
}

// ---------------------------------------------------------------------------
// Background build job

pub enum BuildMsg {
    Log(String),
    Built(PathBuf),
    Failed(String),
}

pub fn spawn_build(
    spec: BuildSpec,
    cancel: Arc<AtomicBool>,
    ctx: egui::Context,
) -> Receiver<BuildMsg> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let log = |s: String| {
            let _ = tx.send(BuildMsg::Log(s));
            ctx.request_repaint();
        };
        match build(&spec, &cancel, &log) {
            Ok(bin) => {
                let _ = tx.send(BuildMsg::Built(bin));
            }
            Err(e) => {
                let _ = tx.send(BuildMsg::Failed(format!("{e:#}")));
            }
        }
        ctx.request_repaint();
    });
    rx
}

fn valid_firmware_serial(serial: &str) -> bool {
    serial.len() <= 30
        && serial.is_ascii()
        && serial
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'~'))
}

pub fn build(spec: &BuildSpec, cancel: &Arc<AtomicBool>, log: &dyn Fn(String)) -> Result<PathBuf> {
    let revision = spec.revision.as_str();
    let edits = spec.edits.as_slice();
    let dances = spec.dances.as_slice();
    let removed_layers = spec.removed_layers.as_slice();
    let new_layers = spec.new_layers.as_slice();
    let glow = spec.glow.as_slice();
    let firmware_serial = spec.firmware_serial.as_deref();
    let env = detect_env();
    if !env.is_ready() {
        bail!("Firmware build environment incomplete. Open Settings → Firmware build and prepare local QMK.");
    }
    let managed = env.managed;
    let firmware = env.firmware_dir.context("firmware source is missing")?;
    // The setup and a managed build must not modify the same source tree.
    let _managed_lock = if managed {
        Some(crate::managed_qmk::lock_environment()?)
    } else {
        None
    };

    if managed && (!crate::managed_qmk::verify_source(&firmware) || !crate::managed_qmk::verified())
    {
        bail!("Managed firmware environment needs repair. Run setup again.");
    }

    log(format!(
        "Fetching generated source for revision {revision}…"
    ));
    let mut files = fetch_source_files(revision)?;

    let keymap_c = take_file(&mut files, "keymap.c")
        .ok_or_else(|| anyhow!("no keymap.c in the generated source"))?;
    let rules_mk = take_file(&mut files, "rules.mk")
        .ok_or_else(|| anyhow!("generated source has no rules.mk; refusing to rebuild from an incomplete source bundle"))?;
    // Source archives must not supply executable Make directives to the host.
    validate_generated_rules(&rules_mk)?;

    // Plain multi-step slots become generated custom keycodes.
    let mut macros: Vec<keymap::MacroSpec> = Vec::new();
    let mut macro_for = |code: &str| -> String {
        if !code.contains('\n') {
            return code.to_string();
        }
        let id = macros.len();
        let steps: Vec<String> = code.split('\n').map(str::to_string).collect();
        macros.push(keymap::MacroSpec { id, steps });
        format!("MACRO_KJ_{id}")
    };

    let mut patched = keymap_c;
    let mut removed_before = 0u8;
    let mut sorted_removed = removed_layers.to_vec();
    sorted_removed.sort_unstable();
    sorted_removed.dedup();
    for source in sorted_removed {
        let logical = source
            .checked_sub(removed_before)
            .ok_or_else(|| anyhow!("invalid removed layer order at Oryx layer {source}"))?;
        log(format!("Removing Oryx layer [{source}]…"));
        patched = keymap::remove_layer(&patched, logical)?;
        removed_before = removed_before.saturating_add(1);
    }

    log(format!(
        "Applying {} key change(s) to keymap.c…",
        edits.len()
    ));
    let km_edits: Vec<keymap::Edit> = edits
        .iter()
        .map(|e| keymap::Edit {
            layer: e.layer,
            position: e.position,
            keycode: macro_for(&e.keycode),
        })
        .collect();
    patched = keymap::apply_edits(&patched, &km_edits)?;
    for nl in new_layers {
        log(format!(
            "Adding layer [{}] ({} keys)…",
            nl.position,
            nl.keys.len()
        ));
        let keys: Vec<(usize, String)> = nl
            .keys
            .iter()
            .map(|(pos, code)| (*pos, macro_for(code)))
            .collect();
        patched = keymap::add_layer(&patched, nl.position, &keys)?;
    }
    if !dances.is_empty() {
        log(format!("Generating {} tap dance(s)…", dances.len()));
        patched = keymap::apply_dances(&patched, dances)?;
    }
    if !glow.is_empty() {
        log(format!(
            "Applying {} persistent glow override(s)…",
            glow.len()
        ));
        patched = keymap::apply_glow(&patched, glow)?;
    }
    if let Some(serial) = firmware_serial {
        // Oryx returns SERIAL_NUMBER inside a fixed 32-byte raw-HID report:
        // byte 0 is the event id and one byte is the stop marker, leaving at
        // most 30 visible serial bytes.
        if !valid_firmware_serial(serial) {
            bail!("invalid firmware serial (must be <= 30 safe ASCII bytes)");
        }
        let cfg = files
            .iter_mut()
            .find(|(n, _)| n == "config.h")
            .ok_or_else(|| anyhow!("generated source has no config.h for firmware identity"))?;
        let mut text = String::from_utf8_lossy(&cfg.1).into_owned();
        text.push_str(
            "\n// Keyjitsu: identify the exact authored state running on the keyboard.\n",
        );
        text.push_str("#undef SERIAL_NUMBER\n");
        text.push_str(&format!("#define SERIAL_NUMBER \"{}\"\n", serial));
        cfg.1 = text.into_bytes();
        log(format!("Embedded firmware state identity: {serial}"));
    }
    if !macros.is_empty() {
        log(format!("Generating {} multi-key macro(s)…", macros.len()));
        patched = keymap::apply_macros(&patched, &macros)?;
    }

    // Enable QMK features required by edits, dances and custom-layer keys.
    let all_codes: Vec<&str> = edits
        .iter()
        .map(|e| e.keycode.as_str())
        .chain(dances.iter().flat_map(|d| {
            [&d.tap, &d.hold, &d.double_tap, &d.tap_hold]
                .into_iter()
                .filter_map(|s| s.as_deref())
        }))
        .chain(
            new_layers
                .iter()
                .flat_map(|l| l.keys.iter().map(|(_, c)| c.as_str())),
        )
        .collect();
    let mut rules = rules_mk;
    let assigns_caps_word = all_codes.iter().any(|code| {
        code.lines()
            .any(|step| crate::keycodes::is_caps_word(step.trim()))
    });
    if assigns_caps_word
        || glow.iter().any(|g| {
            matches!(
                g.glow.indicator,
                Some(crate::config::GlowIndicator::CapsWord(_))
            )
        })
    {
        rules = set_rule(&rules, "CAPS_WORD_ENABLE", "yes");
    }
    if all_codes.iter().any(|c| crate::keycodes::needs_mousekey(c)) {
        rules = set_rule(&rules, "MOUSEKEY_ENABLE", "yes");
        log("Enabled MOUSEKEY_ENABLE (mouse keycode used)".into());
    }
    if all_codes.iter().any(|c| crate::keycodes::needs_extrakey(c)) {
        rules = set_rule(&rules, "EXTRAKEY_ENABLE", "yes");
        log("Enabled EXTRAKEY_ENABLE (media/system keycode used)".into());
    }
    if !dances.is_empty() {
        rules = set_rule(&rules, "TAP_DANCE_ENABLE", "yes");
        log("Enabled TAP_DANCE_ENABLE (tap dance generated)".into());
        // Our generated dances set a comfortable per-key tapping term via
        // get_tapping_term - which only fires when TAPPING_TERM_PER_KEY is
        // defined. Oryx sources with dances already define it; add it if not.
        if let Some(cfg) = files.iter_mut().find(|(n, _)| n == "config.h") {
            let text = String::from_utf8_lossy(&cfg.1);
            if !text.contains("TAPPING_TERM_PER_KEY") {
                let mut new = text.into_owned();
                new.push_str("\n#define TAPPING_TERM_PER_KEY\n");
                cfg.1 = new.into_bytes();
                log("Enabled TAPPING_TERM_PER_KEY (comfortable dance timing)".into());
            }
        }
    }

    // Drop the layout into a dedicated keymap so we never touch `default`.
    // Start clean so files from an older generated source cannot leak into a
    // later build when Oryx stops emitting one of them.
    let km_dir = prepare_keymap_dir(&firmware)?;
    for (name, bytes) in &files {
        std::fs::write(km_dir.join(name), bytes)
            .with_context(|| format!("writing {}", km_dir.join(name).display()))?;
    }
    std::fs::write(km_dir.join("keymap.c"), patched)
        .with_context(|| format!("writing {}", km_dir.join("keymap.c").display()))?;
    std::fs::write(km_dir.join("rules.mk"), rules)
        .with_context(|| format!("writing {}", km_dir.join("rules.mk").display()))?;
    log(format!(
        "Wrote {} source file(s) to {}",
        files.len() + 2,
        km_dir.display()
    ));

    if cancel.load(Ordering::SeqCst) {
        bail!("canceled");
    }

    // qmk writes this fixed output name into the firmware root. Remove any
    // previous build first so a successful command that fails to emit a fresh
    // artifact can never make an old firmware image look like the new result.
    let bin = firmware.join("zsa_voyager_keyjitsu.bin");
    clear_build_artifact(&bin)?;

    log("Compiling Voyager firmware…".into());
    let mut command = compile_command(&firmware, "keyjitsu", managed)?;
    run_streamed(&mut command, cancel, log)?;

    if !bin.is_file() {
        bail!("compile finished but {} was not produced", bin.display());
    }
    if managed {
        crate::managed_qmk::finalize_voyager_bin(&bin)?;
    }
    log(format!("Built {}", bin.display()));
    Ok(bin)
}

/// Both setup verification and regular firmware builds use the same command.
pub(crate) fn compile_command(firmware: &Path, keymap: &str, managed: bool) -> Result<Command> {
    if cfg!(target_os = "windows") {
        if let Some(bash) = crate::windows_qmk::probe() {
            return crate::windows_qmk::compile_command(&bash, firmware, keymap, managed);
        }
        if managed {
            bail!("QMK MSYS is missing; install it and recheck.");
        }
    }
    let qmk = tool_path("qmk", managed).context("QMK CLI was not found")?;
    let mut command = Command::new(qmk);
    command
        .current_dir(firmware)
        .env("PATH", build_tool_path(managed))
        .args(["compile", "-kb", "zsa/voyager", "-km", keymap]);
    if managed {
        crate::managed_qmk::configure_qmk(&mut command, firmware)?;
        command.args(["-e", "SKIP_GIT=yes", "-e", "DFU_SUFFIX_ARGS="]);
    }
    Ok(command)
}

fn clear_build_artifact(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => {
            Err(e).with_context(|| format!("removing stale build artifact {}", path.display()))
        }
    }
}

fn prepare_keymap_dir(firmware: &Path) -> Result<PathBuf> {
    let km_dir = firmware.join("keyboards/zsa/voyager/keymaps/keyjitsu");
    match std::fs::remove_dir_all(&km_dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(e).with_context(|| format!("clearing {}", km_dir.display()));
        }
    }
    std::fs::create_dir_all(&km_dir).with_context(|| format!("creating {}", km_dir.display()))?;
    Ok(km_dir)
}

/// Pull a source file out of the list by basename, as UTF-8.
fn take_file(files: &mut Vec<(String, Vec<u8>)>, name: &str) -> Option<String> {
    let idx = files.iter().position(|(n, _)| n == name)?;
    let (_, bytes) = files.remove(idx);
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Accept only inert QMK feature assignments from Oryx source. Make expands
/// functions such as $(shell ...) while reading rules.mk, before compiling.
fn validate_generated_rules(rules: &str) -> Result<()> {
    for (index, raw) in rules.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if raw.bytes().any(|b| matches!(b, b'$' | b'`' | b'\\')) {
            bail!(
                "unsafe Make expansion or line continuation in Oryx rules.mk line {}",
                index + 1
            );
        }
        let (lhs, rhs) = line
            .split_once('=')
            .ok_or_else(|| anyhow!("unsupported Oryx rules.mk directive at line {}", index + 1))?;
        let lhs = lhs.trim();
        let append = lhs.ends_with('+');
        let key = if append {
            lhs.trim_end_matches('+').trim_end()
        } else {
            lhs
        };
        let value = rhs.split('#').next().unwrap_or("").trim();
        let key_is_ident = !key.is_empty()
            && key
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
        if !key_is_ident || (append && key != "SRC") {
            bail!("unsupported Oryx rules.mk setting at line {}", index + 1);
        }
        let valid = if key.ends_with("_ENABLE")
            || matches!(
                key,
                "RGB_MATRIX_CUSTOM_KB" | "I2C_DRIVER_REQUIRED" | "FORCE_NKRO"
            ) {
            matches!(value, "yes" | "no")
        } else if key == "PRECISION_TRACKPAD_DRIVER" {
            value == "navigator_trackpad"
        } else if matches!(
            key,
            "POINTING_DEVICE_DRIVER" | "DEBOUNCE_TYPE" | "RGB_MATRIX_DRIVER"
        ) {
            !value.is_empty()
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        } else if key == "SRC" {
            !value.is_empty()
                && value.split_whitespace().all(|name| {
                    name.ends_with(".c")
                        && name.len() <= 128
                        && name
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
                        && !name.starts_with('.')
                })
        } else {
            false
        };
        if !valid {
            bail!(
                "unsafe or unsupported Oryx rules.mk value for {key} at line {}",
                index + 1
            );
        }
    }
    Ok(())
}

/// Set `KEY = value` in a `rules.mk`, replacing the line if present (any value)
/// or appending it. Matches `KEY = ...` allowing arbitrary spacing.
fn set_rule(rules: &str, key: &str, value: &str) -> String {
    let mut found = false;
    let mut out: Vec<String> = rules
        .lines()
        .map(|line| {
            let trimmed = line.trim_start();
            if trimmed
                .strip_prefix(key)
                .is_some_and(|rest| rest.trim_start().starts_with('='))
            {
                found = true;
                format!("{key} = {value}")
            } else {
                line.to_string()
            }
        })
        .collect();
    if !found {
        out.push(format!("{key} = {value}"));
    }
    let mut s = out.join("\n");
    s.push('\n');
    s
}

/// All files inside the generated `*_source/` directory of Oryx's zip, as
/// `(basename, bytes)`. Non-source extras (the prebuilt .bin, build.log,
/// README) are skipped.
fn validate_source_basename(name: &str) -> Result<()> {
    if name.is_empty()
        || name.len() > 128
        || name == "."
        || name == ".."
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        bail!("unsafe generated source filename {name:?}");
    }
    Ok(())
}

fn validate_revision_id(revision: &str) -> Result<()> {
    // Keep the revision safe both as an URL segment and as part of a cache
    // filename. Oryx revision ids are short opaque identifiers; accepting
    // punctuation here only creates filesystem/URL ambiguity.
    if revision.is_empty()
        || revision.len() > 128
        || !revision
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        bail!("invalid revision id {revision:?}");
    }
    Ok(())
}

fn fetch_source_files(revision: &str) -> Result<Vec<(String, Vec<u8>)>> {
    validate_revision_id(revision)?;
    // Cache the zip so rebuilds are offline - but only once it's validated as a
    // real zip, so a truncated download / captive-portal HTML page can't poison
    // the cache and make every future build of this revision fail.
    let cache = cache_dir()?.join(format!("source-{revision}.zip"));
    let bytes = if let Ok(b) = std::fs::read(&cache) {
        b
    } else {
        let url = format!("https://oryx.zsa.io/source/{revision}");
        let mut b = Vec::new();
        ureq::get(&url)
            .timeout(SOURCE_REQUEST_TIMEOUT)
            .call()
            .with_context(|| format!("downloading generated source from {url}"))?
            .into_reader()
            // +1 byte: if we read exactly the cap the body was truncated.
            .take(MAX_SOURCE_ZIP_BYTES + 1)
            .read_to_end(&mut b)?;
        if b.len() as u64 > MAX_SOURCE_ZIP_BYTES {
            bail!("generated source from {url} is larger than {MAX_SOURCE_ZIP_BYTES} bytes - refusing to cache a truncated download");
        }
        // Validate BEFORE caching.
        zip::ZipArchive::new(std::io::Cursor::new(&b[..])).with_context(|| {
            format!("downloaded source from {url} is not a valid zip (not caching)")
        })?;
        if let Err(e) = crate::config::write_atomic(&cache, &b) {
            eprintln!("keyjitsu: could not cache generated source {revision}: {e:#}");
        }
        b
    };

    let mut zip = match zip::ZipArchive::new(std::io::Cursor::new(bytes)) {
        Ok(z) => z,
        Err(e) => {
            // A cached file that won't open is stale/corrupt - drop it so the
            // next build re-downloads instead of failing forever.
            if let Err(remove) = std::fs::remove_file(&cache) {
                if remove.kind() != std::io::ErrorKind::NotFound {
                    return Err(anyhow!(
                        "cached source is invalid ({e}) and could not be removed: {remove}"
                    ));
                }
            }
            return Err(anyhow!(
                "cached source is not a valid zip ({e}). Removed it, retry the build"
            ));
        }
    };
    let mut out = Vec::new();
    let mut extracted_bytes = 0u64;
    for i in 0..zip.len() {
        let f = zip.by_index(i).context("reading source zip")?;
        if !f.is_file() {
            continue;
        }
        let name = f
            .name()
            .context("reading source zip entry name")?
            .into_owned();
        // Only the compilable source, not build.log / README / the prebuilt bin.
        let is_source = name.contains("_source/")
            && (name.ends_with(".c")
                || name.ends_with(".h")
                || name.ends_with(".mk")
                || name.ends_with(".json"));
        if !is_source {
            continue;
        }
        if out.len() >= MAX_SOURCE_FILES {
            bail!("generated source contains more than {MAX_SOURCE_FILES} source files");
        }
        if f.size() > MAX_SOURCE_FILE_BYTES {
            bail!("generated source file {name:?} is larger than {MAX_SOURCE_FILE_BYTES} bytes");
        }
        extracted_bytes = extracted_bytes
            .checked_add(f.size())
            .context("generated source size overflow")?;
        if extracted_bytes > MAX_SOURCE_EXTRACTED_BYTES {
            bail!("generated source expands beyond {MAX_SOURCE_EXTRACTED_BYTES} bytes");
        }

        let base = name.rsplit('/').next().unwrap_or(&name).to_string();
        validate_source_basename(&base)?;
        if out.iter().any(|(existing, _)| existing == &base) {
            bail!("generated source contains duplicate filename {base:?}");
        }
        let mut bytes = Vec::new();
        f.take(MAX_SOURCE_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .with_context(|| format!("reading generated source file {name:?}"))?;
        if bytes.len() as u64 > MAX_SOURCE_FILE_BYTES {
            bail!(
                "generated source file {name:?} exceeded {MAX_SOURCE_FILE_BYTES} bytes while reading"
            );
        }
        out.push((base, bytes));
    }
    if out.is_empty() {
        bail!("no source files found in the generated zip");
    }
    Ok(out)
}

/// Run a command, streaming combined stdout+stderr to `log`, killable via
/// `cancel`. Output is read on helper threads so the main loop can poll both
/// process exit and the cancel flag.
fn finish_log_readers(
    readers: Vec<std::thread::JoinHandle<()>>,
    line_rx: &Receiver<String>,
    log: &dyn Fn(String),
) -> Result<()> {
    for reader in readers {
        reader
            .join()
            .map_err(|_| anyhow!("qmk output reader thread panicked"))?;
    }
    while let Ok(line) = line_rx.try_recv() {
        log(line);
    }
    Ok(())
}

pub(crate) fn run_streamed(
    cmd: &mut Command,
    cancel: &AtomicBool,
    log: &dyn Fn(String),
) -> Result<()> {
    if cancel.load(Ordering::SeqCst) {
        bail!("canceled");
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("failed to start qmk (is it on PATH?)")?;

    let (line_tx, line_rx) = channel::<String>();
    let readers: [Option<Box<dyn Read + Send>>; 2] = [
        child
            .stdout
            .take()
            .map(|o| Box::new(o) as Box<dyn Read + Send>),
        child
            .stderr
            .take()
            .map(|e| Box::new(e) as Box<dyn Read + Send>),
    ];
    let mut reader_threads = Vec::new();
    for reader in readers.into_iter().flatten() {
        let tx = line_tx.clone();
        reader_threads.push(std::thread::spawn(move || {
            for line in BufReader::new(reader).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        }));
    }
    drop(line_tx);

    loop {
        while let Ok(line) = line_rx.try_recv() {
            log(line);
        }
        if cancel.load(Ordering::SeqCst) {
            if child
                .try_wait()
                .context("checking qmk compile before cancellation")?
                .is_none()
            {
                #[cfg(unix)]
                {
                    // Kill the isolated child process group, including make/compiler children.
                    let result = unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
                    if result != 0
                        && std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
                    {
                        child.kill().context("terminating build process")?;
                    }
                }
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    let root = std::env::var_os("SystemRoot")
                        .map(PathBuf::from)
                        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
                    let result = Command::new(root.join("System32/taskkill.exe"))
                        .args(["/F", "/T", "/PID", &child.id().to_string()])
                        .creation_flags(0x08000000)
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                    if !result.is_ok_and(|s| s.success()) && child.try_wait()?.is_none() {
                        child.kill().context("terminating build process")?;
                    }
                }
                #[cfg(not(any(unix, windows)))]
                child.kill().context("terminating qmk compile")?;
                child.wait().context("waiting for canceled qmk compile")?;
            }
            finish_log_readers(reader_threads, &line_rx, log)?;
            bail!("canceled");
        }
        match child.try_wait().context("waiting for qmk")? {
            Some(status) => {
                finish_log_readers(reader_threads, &line_rx, log)?;
                if !status.success() {
                    bail!("qmk compile failed (exit {:?})", status.code());
                }
                return Ok(());
            }
            None => std::thread::sleep(COMPILE_POLL),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{
        clear_build_artifact, prepare_keymap_dir, set_rule, valid_firmware_serial,
        validate_generated_rules, validate_revision_id, validate_source_basename, BuildEnv,
    };

    #[test]
    fn build_environment_requires_cli_compiler_and_checkout() {
        let env = |qmk_cli, arm_gcc, firmware_dir, managed, make| BuildEnv {
            qmk_cli,
            arm_gcc,
            firmware_dir,
            managed,
            msys_ready: false,
            verified: true,
            make,
        };
        assert!(env(true, true, Some(PathBuf::from("/qmk")), false, false).is_ready());
        assert!(!env(false, true, Some(PathBuf::from("/qmk")), false, true).is_ready());
        assert!(!env(true, false, Some(PathBuf::from("/qmk")), false, true).is_ready());
        assert!(!env(true, true, None, false, true).is_ready());
        assert!(!env(true, true, Some(PathBuf::from("/qmk")), true, false).is_ready());
        assert!(env(true, true, Some(PathBuf::from("/qmk")), true, true).is_ready());
    }

    #[test]
    fn incomplete_managed_snapshot_cannot_fall_back_to_legacy() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("keyboards/zsa/voyager")).unwrap();
        std::fs::write(dir.path().join("Makefile"), b"fixture").unwrap();
        assert!(super::usable_qmk_source(dir.path()));
        std::fs::write(dir.path().join(".keyjitsu-managed-qmk"), b"damaged").unwrap();
        assert!(!super::usable_qmk_source(dir.path()));
    }

    #[cfg(unix)]
    #[test]
    fn cancellation_stops_spawned_compiler_group() {
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        };
        use std::time::{Duration, Instant};
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            flag.store(true, Ordering::SeqCst);
        });
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args(["-c", "sleep 30 & wait"]);
        let start = Instant::now();
        assert_eq!(
            super::run_streamed(&mut cmd, &cancel, &|_| {})
                .unwrap_err()
                .to_string(),
            "canceled"
        );
        assert!(start.elapsed() < Duration::from_secs(3));
        thread.join().unwrap();
    }

    #[test]
    fn stale_firmware_artifact_is_removed_before_compile() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("zsa_voyager_keyjitsu.bin");
        std::fs::write(&bin, b"old firmware").unwrap();

        clear_build_artifact(&bin).unwrap();
        assert!(!bin.exists());
        clear_build_artifact(&bin).unwrap();
    }

    #[test]
    fn generated_keymap_directory_starts_clean() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("keyboards/zsa/voyager/keymaps/keyjitsu");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("stale.c"), b"old").unwrap();

        let fresh = prepare_keymap_dir(dir.path()).unwrap();

        assert_eq!(fresh, old);
        assert!(fresh.is_dir());
        assert!(!fresh.join("stale.c").exists());
    }

    #[test]
    fn generated_source_basenames_cannot_escape_keymap_directory() {
        assert!(validate_source_basename("keymap.c").is_ok());
        assert!(validate_source_basename("rules.mk").is_ok());
        assert!(validate_source_basename("config_extra.h").is_ok());
        assert!(validate_source_basename("..\\evil.c").is_err());
        assert!(validate_source_basename("../evil.c").is_err());
        assert!(validate_source_basename("sub/evil.c").is_err());
        assert!(validate_source_basename("sub\\evil.c").is_err());
        assert!(validate_source_basename("..").is_err());
    }

    #[test]
    fn generated_source_revision_is_safe_for_url_and_cache_paths() {
        assert!(validate_revision_id("wODgzD").is_ok());
        assert!(validate_revision_id("rev-1_test").is_ok());
        assert!(validate_revision_id("").is_err());
        assert!(validate_revision_id("../../escape").is_err());
        assert!(validate_revision_id("rev/other").is_err());
        assert!(validate_revision_id("rev?query").is_err());
        assert!(validate_revision_id(&"a".repeat(129)).is_err());
    }

    #[test]
    fn firmware_serial_accepts_only_safe_ascii() {
        assert!(valid_firmware_serial("layout/rev~kj0123456789"));
        assert!(!valid_firmware_serial("layout/rev\"oops"));
        assert!(!valid_firmware_serial("layout/rev\\oops"));
        assert!(!valid_firmware_serial("layout/rév~kj0123456789"));
        assert!(!valid_firmware_serial(&"x".repeat(31)));
    }

    #[test]
    fn replaces_existing_rule_regardless_of_value() {
        let r = "MOUSEKEY_ENABLE = no\nORYX_ENABLE = yes\n";
        let out = set_rule(r, "MOUSEKEY_ENABLE", "yes");
        assert!(out.contains("MOUSEKEY_ENABLE = yes"));
        assert!(!out.contains("MOUSEKEY_ENABLE = no"));
        assert!(out.contains("ORYX_ENABLE = yes"));
    }

    #[test]
    fn appends_missing_rule() {
        let out = set_rule("ORYX_ENABLE = yes\n", "EXTRAKEY_ENABLE", "yes");
        assert!(out.contains("ORYX_ENABLE = yes"));
        assert!(out.contains("EXTRAKEY_ENABLE = yes"));
    }

    #[test]
    fn generated_rules_accept_only_inert_oryx_assignments() {
        let rules = r#"
# Generated by Oryx
ORYX_ENABLE = yes
RGB_MATRIX_DRIVER = aw20216s
PRECISION_TRACKPAD_ENABLE = yes
PRECISION_TRACKPAD_DRIVER = navigator_trackpad
SRC += matrix.c rgb.c
"#;
        assert!(validate_generated_rules(rules).is_ok());
    }

    #[test]
    fn generated_rules_reject_make_execution_and_unknown_directives() {
        assert!(validate_generated_rules("SRC += $(shell touch /tmp/pwned).c\n").is_err());
        assert!(validate_generated_rules("include ../../host.mk\n").is_err());
        assert!(validate_generated_rules("UNKNOWN_FLAG = yes\n").is_err());
        assert!(validate_generated_rules("PRECISION_TRACKPAD_DRIVER = ../other\n").is_err());
        assert!(validate_generated_rules("PRECISION_TRACKPAD_DRIVER = $(DRIVER)\n").is_err());
        assert!(validate_generated_rules("SRC += ../escape.c\n").is_err());
    }
}
