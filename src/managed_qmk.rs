//! A small, app-owned Voyager QMK source installation.
//!
//! This intentionally downloads immutable GitHub source archives rather than
//! cloning QMK's history or every submodule. Tools are installed privately.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use eframe::egui;
use sha2::{Digest, Sha256};

const ROOT_REV: &str = "717745325af7e8c92a1ec78faaa9abf8db321d5e";
const MANIFEST: &str = "keyjitsu-managed-qmk-v1\nroot 717745325af7e8c92a1ec78faaa9abf8db321d5e\nlib/chibios be44b3305f9a9fe5f2f49a4e7b978db322dc463e\nlib/chibios-contrib 77cb0a4f7589f89e724f5e6ecb1d76d514dd1212\nlib/lufa 549b97320d515bfca2f95c145a67bd13be968faa\nlib/printf c2e3b4e10d281e7f0f694d3ecbd9f320977288cc\nmodules/zsa 141fad22045d7c17ff08a0e56e9a71ca753a5d77\n";
const MAX_ARCHIVE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_EXTRACTED_BYTES: u64 = 700 * 1024 * 1024;
const MAX_FILES: usize = 80_000;

struct Archive {
    label: &'static str,
    owner: &'static str,
    repo: &'static str,
    revision: &'static str,
    sha256: &'static str,
    destination: &'static str,
}

const ARCHIVES: &[Archive] = &[
    Archive {
        label: "QMK firmware25",
        owner: "zsa",
        repo: "qmk_firmware",
        revision: ROOT_REV,
        sha256: "d68029a20a160e2433684913ee008bbb10ed2625a62db3fffa8904d9cfa19df0",
        destination: "",
    },
    Archive {
        label: "ChibiOS",
        owner: "qmk",
        repo: "ChibiOS",
        revision: "be44b3305f9a9fe5f2f49a4e7b978db322dc463e",
        sha256: "f3e3a382697730cad90da8dcb2d5108fdc0f3d184329c1b03dbdfb7b49b9cd9f",
        destination: "lib/chibios",
    },
    Archive {
        label: "ChibiOS-Contrib",
        owner: "qmk",
        repo: "ChibiOS-Contrib",
        revision: "77cb0a4f7589f89e724f5e6ecb1d76d514dd1212",
        sha256: "5218e2a241e4374c72ba69c8c59e1769b5d9af716171c9295f2d11aae0729753",
        destination: "lib/chibios-contrib",
    },
    Archive {
        label: "LUFA",
        owner: "qmk",
        repo: "lufa",
        revision: "549b97320d515bfca2f95c145a67bd13be968faa",
        sha256: "1481c980de36345fd7b88536a3beac67e45cf7d239832f7847b5c8dd7deb6ad1",
        destination: "lib/lufa",
    },
    Archive {
        label: "printf",
        owner: "qmk",
        repo: "printf",
        revision: "c2e3b4e10d281e7f0f694d3ecbd9f320977288cc",
        sha256: "7fd0aa06cea34ffe851a83228bdfa42e8ac0d867546fb7a97ee622da5c228309",
        destination: "lib/printf",
    },
    Archive {
        label: "ZSA modules",
        owner: "zsa",
        repo: "qmk_modules",
        revision: "141fad22045d7c17ff08a0e56e9a71ca753a5d77",
        sha256: "b2abe21d014220a78761113ea9eb3c88690df3f39b8f670730054632e125cd64",
        destination: "modules/zsa",
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallMode {
    Reuse,
    Managed,
    Repair,
}

impl InstallMode {
    fn force_private(self) -> bool {
        self != Self::Reuse
    }

    fn repair(self) -> bool {
        self == Self::Repair
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupStage {
    Preparing,
    Sources,
    Compiler,
    Python,
    Verify,
}

impl SetupStage {
    pub fn label(self) -> &'static str {
        match self {
            Self::Preparing => "Checking existing build tools…",
            Self::Sources => "Preparing Voyager firmware sources…",
            Self::Compiler => "Installing the ARM compiler…",
            Self::Python => "Installing Python and QMK tools…",
            Self::Verify => "Verifying with a local firmware build…",
        }
    }
}

pub enum SetupMsg {
    Stage(SetupStage),
    Log(String),
    Ready(PathBuf),
    Failed(String),
    Cancelled,
}

pub fn supported() -> bool {
    cfg!(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "x86_64")
    ))
}
fn root_dir() -> Result<PathBuf> {
    let home = directories::UserDirs::new()
        .context("could not locate home directory")?
        .home_dir()
        .to_path_buf();
    let root = home.join(".keyjitsu-qmk/v1");
    // Exclude the Windows drive prefix from the Make path check.
    if root.components().any(|component| match component {
        Component::Normal(name) => name
            .to_string_lossy()
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, ':' | '#' | '$' | '%' | '\'' | '"' | '`')),
        _ => false,
    }) {
        bail!("managed QMK requires a home directory without spaces or Make-special characters");
    }
    Ok(root)
}
pub fn firmware_dir() -> Result<PathBuf> {
    Ok(root_dir()?.join("firmware"))
}
pub fn bin_dirs() -> Vec<PathBuf> {
    root_dir()
        .map(|p| vec![p.join("venv/bin"), p.join("arm/bin")])
        .unwrap_or_default()
}
/// A damaged managed tree must never be treated as an unmanaged checkout.
pub fn owns_source(path: &Path) -> bool {
    firmware_dir().is_ok_and(|owned| {
        path == owned
            || match (path.canonicalize(), owned.canonicalize()) {
                (Ok(path), Ok(owned)) => path == owned,
                _ => false,
            }
    })
}

pub fn has_installation() -> bool {
    root_dir().is_ok_and(|root| root.is_dir())
}

// A cheap completeness probe, not a cryptographic integrity check. Repair
// reinstalls the pinned archives when less obvious damage is suspected.
const REQUIRED_SOURCE_FILES: &[&str] = &[
    "Makefile",
    "builddefs/build_keyboard.mk",
    "quantum/quantum.c",
    "keyboards/zsa/voyager/keyboard.json",
    "keyboards/zsa/voyager/voyager.c",
    "keyboards/zsa/voyager/config.h",
    "keyboards/zsa/voyager/keymaps/default/keymap.c",
    "lib/chibios/os/hal/hal.mk",
    "lib/chibios/os/common/ext/ST/STM32F3xx/stm32f303xc.h",
    "lib/chibios-contrib/os/hal/hal.mk",
    "lib/lufa/LUFA/Drivers/USB/USB.h",
    "lib/printf/src/printf/printf.c",
    "modules/zsa/oryx/oryx.c",
    "modules/zsa/oryx/qmk_module.json",
];

pub fn verify_source(path: &Path) -> bool {
    fs::read_to_string(path.join(".keyjitsu-managed-qmk")).is_ok_and(|s| s == MANIFEST)
        && REQUIRED_SOURCE_FILES.iter().all(|rel| {
            fs::symlink_metadata(path.join(rel)).is_ok_and(|m| m.is_file() && m.len() > 0)
        })
}
pub fn verified() -> bool {
    root_dir().is_ok_and(|p| fs::read_to_string(p.join("verified")).is_ok_and(|s| s == MANIFEST))
}
pub fn configure_qmk(cmd: &mut Command, firmware: &Path) -> Result<()> {
    cmd.current_dir(firmware)
        .env("QMK_HOME", firmware)
        .env("XDG_CONFIG_HOME", root_dir()?.join("config"))
        .env_remove("QMK_USERSPACE")
        .env_remove("PYTHONPATH")
        .env_remove("PYTHONHOME");
    Ok(())
}
pub struct InstallLock {
    _file: File,
}
pub fn lock_environment() -> Result<InstallLock> {
    let root = root_dir()?;
    fs::create_dir_all(&root)?;
    let mut opts = OpenOptions::new();
    opts.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.share_mode(0);
    }
    let file = opts
        .open(root.join("install.lock"))
        .context("could not lock QMK environment (setup or compilation may already be running)")?;
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            bail!("QMK setup or compilation is already running");
        }
    }
    Ok(InstallLock { _file: file })
}
pub fn spawn_setup(
    mode: InstallMode,
    cancel: Arc<AtomicBool>,
    ctx: egui::Context,
) -> Receiver<SetupMsg> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let log = |line: String| {
            let _ = tx.send(SetupMsg::Log(line));
            ctx.request_repaint();
        };
        let stage = |stage| {
            let _ = tx.send(SetupMsg::Stage(stage));
            ctx.request_repaint();
        };
        match install_with_progress(mode, &cancel, &log, &stage) {
            Ok(path) => {
                let _ = tx.send(SetupMsg::Ready(path));
            }
            Err(_) if cancel.load(Ordering::SeqCst) => {
                let _ = tx.send(SetupMsg::Cancelled);
            }
            Err(error) => {
                let _ = tx.send(SetupMsg::Failed(format!("{error:#}")));
            }
        }
        ctx.request_repaint();
    });
    rx
}

pub fn install(mode: InstallMode, cancel: &AtomicBool, log: &dyn Fn(String)) -> Result<PathBuf> {
    install_with_progress(mode, cancel, log, &|_| {})
}

fn install_with_progress(
    mode: InstallMode,
    cancel: &AtomicBool,
    log: &dyn Fn(String),
    stage: &dyn Fn(SetupStage),
) -> Result<PathBuf> {
    check_cancel(cancel)?;
    stage(SetupStage::Preparing);
    if !supported() {
        bail!("Managed setup supports Apple Silicon macOS, x86_64 Linux and Windows x86_64 with QMK MSYS.");
    }
    let env = crate::localbuild::detect_env();
    check_cancel(cancel)?;
    if mode == InstallMode::Reuse && env.is_ready() {
        log("Using existing verified environment.".into());
        return env.firmware_dir.context("missing firmware path");
    }
    if cfg!(target_os = "windows") {
        if !env.msys_ready {
            bail!("Install the official QMK MSYS package from https://msys.qmk.fm/ and select Recheck. No manual qmk setup is needed.");
        }
    } else if crate::localbuild::system_tool_path("make").is_none() {
        bail!("GNU make is required. Install Apple's Command Line Tools on macOS, or make using your Linux package manager, then retry.");
    }
    let _lock = lock_environment()?;
    let root = root_dir()?;
    let firmware = firmware_dir()?;
    check_cancel(cancel)?;
    match fs::remove_file(root.join("verified")) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).context("invalidating previous build verification"),
    }
    stage(SetupStage::Sources);
    if mode.repair() || !verify_source(&firmware) {
        let stage = tempfile::Builder::new()
            .prefix("sources-")
            .tempdir_in(&root)?;
        let dest = stage.path().join("firmware");
        fs::create_dir(&dest)?;
        install_into(&dest, cancel, log)?;
        check_cancel(cancel)?;
        activate(&dest, &firmware)?;
    }
    check_cancel(cancel)?;
    if !cfg!(target_os = "windows")
        && (mode.force_private()
            || crate::localbuild::system_tool_path("arm-none-eabi-gcc").is_none())
    {
        stage(SetupStage::Compiler);
        let (host, hash) = if cfg!(target_os = "macos") {
            (
                "darwin-arm64",
                "fb6921db95d345dc7e5e487dd43b745e3a5b4d5c0c7ca4f707347148760317b4",
            )
        } else {
            (
                "x86_64",
                "95c011cee430e64dd6087c75c800f04b9c49832cc1000127a92a97f9c8d83af4",
            )
        };
        let url = format!("https://armkeil.blob.core.windows.net/developer/Files/downloads/gnu/13.3.rel1/binrel/arm-gnu-toolchain-13.3.rel1-{host}-arm-none-eabi.tar.xz");
        unpack_tool(
            &root,
            ToolArchive {
                name: "arm",
                executable: "bin/arm-none-eabi-gcc",
                url: &url,
                hash,
            },
            mode,
            cancel,
            log,
        )?;
    }
    if !cfg!(target_os = "windows")
        && (mode.force_private() || crate::localbuild::system_tool_path("qmk").is_none())
    {
        stage(SetupStage::Python);
        let (host, hash) = if cfg!(target_os = "macos") {
            (
                "aarch64-apple-darwin",
                "2b25be1af546be330b340b0a76b99f989daa6d92678fdffb87438e661e9d88fb",
            )
        } else {
            (
                "x86_64-unknown-linux-gnu",
                "74947fe2c03315cf07e82ab3acc703eddef01aba4d5232a98e4c6825ec116131",
            )
        };
        let url =
            format!("https://github.com/astral-sh/uv/releases/download/0.11.16/uv-{host}.tar.gz");
        unpack_tool(
            &root,
            ToolArchive {
                name: "uv",
                executable: "uv",
                url: &url,
                hash,
            },
            mode,
            cancel,
            log,
        )?;
        let qmk = root.join("venv/bin/qmk");
        if mode.repair()
            || !qmk.is_file()
            || !Command::new(&qmk)
                .arg("--version")
                .output()
                .is_ok_and(|o| o.status.success())
        {
            if mode.repair() {
                // A broken managed interpreter can still pass a version probe.
                // Keep it recoverable, then let uv provision a fresh runtime.
                check_cancel(cancel)?;
                preserve_previous(&root.join("python"))?;
            }
            log("Installing isolated Python and pinned QMK dependencies…".into());
            let stage = tempfile::Builder::new()
                .prefix("python-")
                .tempdir_in(&root)?;
            let venv = stage.path().join("venv");
            let requirements = stage.path().join("requirements.lock");
            fs::write(
                &requirements,
                include_str!("../resources/qmk-requirements.lock"),
            )?;
            let mut cmd = uv_command(&root);
            cmd.args([
                "venv",
                "--python",
                "3.12",
                "--managed-python",
                "--relocatable",
                "--no-project",
            ])
            .arg(&venv);
            crate::localbuild::run_streamed(&mut cmd, cancel, log)?;
            let mut cmd = uv_command(&root);
            cmd.args(["pip", "install", "--python"])
                .arg(venv.join("bin/python"))
                .args([
                    "--require-hashes",
                    "--only-binary",
                    ":all:",
                    "--default-index",
                    "https://pypi.org/simple",
                    "-r",
                ])
                .arg(&requirements);
            crate::localbuild::run_streamed(&mut cmd, cancel, log)?;
            check_cancel(cancel)?;
            activate(&venv, &root.join("venv"))?;
        }
    }
    check_cancel(cancel)?;
    stage(SetupStage::Verify);
    log("Verifying environment with a local Voyager firmware build (no flashing)…".into());
    let mut cmd = crate::localbuild::compile_command(&firmware, "default", true)?;
    let bin = firmware.join("zsa_voyager_default.bin");
    if bin.exists() {
        fs::remove_file(&bin)?;
    }
    crate::localbuild::run_streamed(&mut cmd, cancel, log)?;
    if fs::metadata(&bin).map(|m| m.len()).unwrap_or(0) == 0 {
        bail!("verification build did not produce firmware");
    }
    finalize_voyager_bin(&bin)?;
    check_cancel(cancel)?;
    crate::config::write_atomic(&root.join("verified"), MANIFEST.as_bytes())?;
    log("Voyager build verified. No firmware has been flashed.".into());
    Ok(firmware)
}

// The Voyager uses the STM32 DFU format. QMK normally calls dfu-suffix
// during make; managed builds disable that external command and finish the
// binary here, so a separate system installation of dfu-util is unnecessary.
// These bytes are the standard DFU suffix fields (device, product, vendor,
// specification, signature, length), followed by an uncomplemented CRC-32.
// Verified byte-for-byte against dfu-suffix 0.11 for Voyager VID/PID.
const VOYAGER_DFU_FIELDS: [u8; 12] = [
    0xff, 0xff, 0x91, 0x07, 0x97, 0x32, 0x00, 0x01, b'U', b'F', b'D', 16,
];

fn dfu_crc(bytes: &[u8]) -> [u8; 4] {
    (!crc32fast::hash(bytes)).to_le_bytes()
}

fn ensure_voyager_suffix(image: &mut Vec<u8>) -> Result<bool> {
    if image.is_empty() {
        bail!("empty Voyager firmware image");
    }
    // A cached build might already have a suffix. Never append a second
    // suffix or silently accept one with an incorrect target or checksum.
    if image.len() >= 16 && &image[image.len() - 8..image.len() - 5] == b"UFD" {
        let start = image.len() - 16;
        if image[start..start + 12] != VOYAGER_DFU_FIELDS
            || image[image.len() - 4..] != dfu_crc(&image[..image.len() - 4])
            || start == 0
        {
            bail!("invalid or non-Voyager DFU suffix");
        }
        return Ok(false);
    }
    image.extend_from_slice(&VOYAGER_DFU_FIELDS);
    image.extend_from_slice(&dfu_crc(image));
    Ok(true)
}

pub(crate) fn finalize_voyager_bin(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.file_type().is_file() || metadata.len() > 2 * 1024 * 1024 {
        bail!("invalid Voyager firmware output file");
    }
    let mut image = fs::read(path)?;
    if ensure_voyager_suffix(&mut image)? {
        let mut output =
            tempfile::NamedTempFile::new_in(path.parent().context("firmware path has no parent")?)?;
        output.write_all(&image)?;
        output.as_file().sync_all()?;
        output.persist(path).context("writing Voyager DFU suffix")?;
    }
    Ok(())
}

fn uv_command(root: &Path) -> Command {
    let mut cmd = Command::new(root.join("uv/uv"));
    cmd.arg("--no-config")
        .env("UV_PYTHON_INSTALL_DIR", root.join("python"))
        .env("UV_CACHE_DIR", root.join("cache"))
        .env("UV_NO_PROGRESS", "1")
        .env_remove("UV_INDEX")
        .env_remove("UV_INDEX_URL")
        .env_remove("UV_EXTRA_INDEX_URL")
        .env_remove("UV_DEFAULT_INDEX")
        .env_remove("UV_PYTHON_DOWNLOADS_JSON_URL")
        .env_remove("UV_PYTHON_INSTALL_MIRROR")
        .env_remove("UV_INSECURE_HOST");
    cmd
}
fn preserve_previous(path: &Path) -> Result<Option<PathBuf>> {
    match fs::symlink_metadata(path) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("checking previous managed installation"),
    }
    let backup = tempfile::Builder::new()
        .prefix("previous-")
        .tempdir_in(path.parent().context("no parent")?)?
        .keep();
    let old = backup.join("saved");
    fs::rename(path, &old)?;
    Ok(Some(old))
}

fn activate(from: &Path, to: &Path) -> Result<()> {
    let old = preserve_previous(to)?;
    if let Err(error) = fs::rename(from, to) {
        if let Some(old) = old {
            fs::rename(&old, to).with_context(|| {
                format!(
                    "activation failed ({error}); previous installation preserved at {}",
                    old.display()
                )
            })?;
        }
        return Err(error.into());
    }
    Ok(())
}

struct ToolArchive<'a> {
    name: &'a str,
    executable: &'a str,
    url: &'a str,
    hash: &'a str,
}

fn unpack_tool(
    root: &Path,
    archive: ToolArchive<'_>,
    mode: InstallMode,
    cancel: &AtomicBool,
    log: &dyn Fn(String),
) -> Result<()> {
    check_cancel(cancel)?;
    let ToolArchive {
        name,
        executable,
        url,
        hash,
    } = archive;
    let dest = root.join(name);
    let exe = dest.join(executable);
    if !mode.repair()
        && exe.is_file()
        && Command::new(&exe)
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    {
        return Ok(());
    }
    let stage = tempfile::Builder::new().prefix("tool-").tempdir_in(root)?;
    let archive = stage.path().join("package.tar");
    let unpack = stage.path().join("unpacked");
    fs::create_dir(&unpack)?;
    log(format!("Downloading {name} (pinned SHA-256)…"));
    let mut file = File::create(&archive)?;
    let (_, digest) = download_to(
        &download_agent(),
        url,
        &mut file,
        200 * 1024 * 1024,
        Duration::from_secs(300),
        cancel,
    )?;
    if digest != hash {
        bail!("{name} digest mismatch");
    }
    drop(file);
    log(format!("Extracting verified {name}…"));
    let mut cmd = Command::new("tar");
    cmd.args(["-xf"])
        .arg(&archive)
        .arg("-C")
        .arg(&unpack)
        .args(["--strip-components=1", "--no-same-owner"]);
    crate::localbuild::run_streamed(&mut cmd, cancel, log)?;
    let exe = unpack.join(executable);
    if !exe.is_file() || !exe.canonicalize()?.starts_with(unpack.canonicalize()?) {
        bail!("missing or invalid {name} executable");
    }
    if !Command::new(exe)
        .arg("--version")
        .output()?
        .status
        .success()
    {
        bail!("{name} version check failed");
    }
    check_cancel(cancel)?;
    activate(&unpack, &dest)?;
    Ok(())
}

fn install_into(firmware: &Path, cancel: &AtomicBool, log: &dyn Fn(String)) -> Result<()> {
    let mut downloaded = 0u64;
    let mut extracted = 0u64;
    let mut files = 0usize;
    for (index, archive) in ARCHIVES.iter().enumerate() {
        check_cancel(cancel)?;
        log(format!("[{}/6] Downloading {}…", index + 1, archive.label));
        let url = format!(
            "https://codeload.github.com/{}/{}/zip/{}",
            archive.owner, archive.repo, archive.revision
        );
        let bytes = download(&url, cancel)?;
        downloaded += bytes.len() as u64;
        let actual = format!("{:x}", Sha256::digest(&bytes));
        if actual != archive.sha256 {
            bail!("{} archive digest mismatch (got {actual})", archive.label);
        }
        log(format!(
            "Verified {} ({} MiB)",
            archive.label,
            bytes.len() / 1024 / 1024
        ));
        extract_zip(
            &bytes,
            &firmware.join(archive.destination),
            &mut extracted,
            &mut files,
            cancel,
        )
        .with_context(|| format!("extracting {}", archive.label))?;
    }
    fs::write(firmware.join(".keyjitsu-managed-qmk"), MANIFEST)?;
    if !verify_source(firmware) {
        bail!("extracted source is incomplete");
    }
    log(format!(
        "Verified six pinned archives: {} MiB downloaded, {} MiB extracted, {} files",
        downloaded / 1024 / 1024,
        extracted / 1024 / 1024,
        files
    ));
    Ok(())
}

fn download_agent() -> ureq::Agent {
    // Limit a stalled connect or individual socket read independently of the
    // overall archive budget so cancellation need not wait for a long download.
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(10))
        .timeout_write(Duration::from_secs(10))
        .build()
}

fn download_to(
    agent: &ureq::Agent,
    url: &str,
    output: &mut impl Write,
    max_bytes: u64,
    budget: Duration,
    cancel: &AtomicBool,
) -> Result<(u64, String)> {
    check_cancel(cancel)?;
    let started = Instant::now();
    let response = agent.get(url).set("Accept-Encoding", "identity").call();
    check_cancel(cancel)?;
    let response = response.with_context(|| format!("downloading {url}"))?;
    let expected = response
        .header("Content-Length")
        .and_then(|v| v.parse::<u64>().ok());
    if expected.is_some_and(|size| size > max_bytes) {
        bail!("archive exceeds download limit");
    }
    let mut reader = response.into_reader();
    let mut digest = Sha256::new();
    let mut total = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        check_cancel(cancel)?;
        if started.elapsed() > budget {
            bail!("archive download timed out");
        }
        let count = reader.read(&mut buffer);
        check_cancel(cancel)?;
        let count = count.context("reading archive download")?;
        if count == 0 {
            break;
        }
        total += count as u64;
        if total > max_bytes {
            bail!("archive exceeds download limit");
        }
        digest.update(&buffer[..count]);
        output.write_all(&buffer[..count])?;
    }
    if expected.is_some_and(|size| size != total) {
        bail!("archive download incomplete");
    }
    Ok((total, format!("{:x}", digest.finalize())))
}

fn download(url: &str, cancel: &AtomicBool) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    download_to(
        &download_agent(),
        url,
        &mut out,
        MAX_ARCHIVE_BYTES,
        Duration::from_secs(90),
        cancel,
    )?;
    Ok(out)
}

fn extract_zip(
    bytes: &[u8],
    destination: &Path,
    total: &mut u64,
    files: &mut usize,
    cancel: &AtomicBool,
) -> Result<()> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
    for index in 0..zip.len() {
        check_cancel(cancel)?;
        let mut entry = zip.by_index(index)?;
        let entry_name = entry.name()?.into_owned();
        if entry
            .unix_mode()
            .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            bail!("archive contains a symbolic link: {entry_name}");
        }
        let enclosed = entry
            .enclosed_name()
            .ok_or_else(|| anyhow!("unsafe archive path {entry_name}"))?;
        let relative: PathBuf = enclosed.components().skip(1).collect();
        if relative.as_os_str().is_empty() {
            continue;
        }
        if relative
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        {
            bail!("unsafe archive path");
        }
        let output = destination.join(relative);
        if entry.is_dir() {
            fs::create_dir_all(&output)?;
            continue;
        }
        *files += 1;
        *total = total
            .checked_add(entry.size())
            .context("extracted size overflow")?;
        if *files > MAX_FILES || *total > MAX_EXTRACTED_BYTES {
            bail!("archives exceed extraction limits");
        }
        if let Some(parent) = output.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&output)?;
        let expected = entry.size();
        if std::io::copy(&mut (&mut entry).take(expected + 1), &mut file)? != expected {
            bail!("archive entry size mismatch");
        }
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&output, fs::Permissions::from_mode(mode & 0o777))?;
        }
    }
    Ok(())
}

fn check_cancel(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::SeqCst) {
        bail!("canceled");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_source_probe_rejects_missing_critical_file() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(".keyjitsu-managed-qmk"), MANIFEST).unwrap();
        for rel in REQUIRED_SOURCE_FILES {
            let path = dir.path().join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"fixture").unwrap();
        }
        assert!(verify_source(dir.path()));
        fs::remove_file(dir.path().join(REQUIRED_SOURCE_FILES[3])).unwrap();
        assert!(!verify_source(dir.path()));
    }

    fn local_http_agent() -> ureq::Agent {
        ureq::AgentBuilder::new()
            .try_proxy_from_env(false)
            .timeout_connect(Duration::from_secs(1))
            .timeout_read(Duration::from_millis(200))
            .timeout_write(Duration::from_secs(1))
            .build()
    }

    fn http_fixture(
        serve: impl FnOnce(std::net::TcpStream) + Send + 'static,
    ) -> (String, std::thread::JoinHandle<()>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let thread = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            stream
                .set_write_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") && request.len() < 8192 {
                let mut byte = [0];
                if stream.read_exact(&mut byte).is_err() {
                    return;
                }
                request.push(byte[0]);
            }
            serve(stream);
        });
        (format!("http://{address}/archive"), thread)
    }

    #[test]
    fn download_rejects_truncated_and_oversized_archives() {
        let agent = local_http_agent();
        let cancel = AtomicBool::new(false);
        for response in [
            &b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\nConnection: close\r\n\r\nshort"[..],
            &b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\n"[..],
        ] {
            let (url, server) = http_fixture(move |mut stream| {
                let _ = stream.write_all(response);
            });
            let mut out = Vec::new();
            assert!(
                download_to(&agent, &url, &mut out, 16, Duration::from_secs(2), &cancel).is_err()
            );
            server.join().unwrap();
        }
        let (url, server) = http_fixture(|mut stream| {
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc")
                .unwrap();
        });
        let mut out = Vec::new();
        let (size, digest) =
            download_to(&agent, &url, &mut out, 16, Duration::from_secs(2), &cancel).unwrap();
        server.join().unwrap();
        assert_eq!(size, 3);
        assert_eq!(out, b"abc");
        assert_eq!(digest, format!("{:x}", Sha256::digest(b"abc")));
    }

    #[test]
    fn cancel_during_stalled_download_releases_worker() {
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let (url, server) = http_fixture(move |mut stream| {
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 32\r\nConnection: close\r\n\r\na")
                .unwrap();
            std::thread::sleep(Duration::from_millis(40));
            flag.store(true, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(300));
        });
        let start = Instant::now();
        let error = download_to(
            &local_http_agent(),
            &url,
            &mut Vec::new(),
            64,
            Duration::from_secs(3),
            &cancel,
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "canceled");
        assert!(start.elapsed() < Duration::from_secs(2));
        server.join().unwrap();
        let error = install(InstallMode::Repair, &cancel, &|_| {}).unwrap_err();
        assert_eq!(error.to_string(), "canceled");
    }

    #[test]
    fn activation_preserves_previous_installation() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("firmware");
        fs::create_dir(&old).unwrap();
        fs::write(old.join("marker"), b"previous").unwrap();
        let replacement = dir.path().join("replacement");
        fs::create_dir(&replacement).unwrap();
        fs::write(replacement.join("marker"), b"new").unwrap();
        activate(&replacement, &old).unwrap();
        assert_eq!(fs::read(old.join("marker")).unwrap(), b"new");
        let saved = fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .find(|e| e.file_name().to_string_lossy().starts_with("previous-"))
            .unwrap()
            .path();
        assert_eq!(fs::read(saved.join("saved/marker")).unwrap(), b"previous");
    }

    #[test]
    fn voyager_suffix_matches_dfu_util_fixture_and_is_idempotent() {
        let mut image = b"Keyjitsu DFU fixture".to_vec();
        assert!(ensure_voyager_suffix(&mut image).unwrap());
        assert_eq!(
            &image[b"Keyjitsu DFU fixture".len()..],
            &[
                0xff, 0xff, 0x91, 0x07, 0x97, 0x32, 0x00, 0x01, 0x55, 0x46, 0x44, 0x10, 0xb6, 0xf7,
                0x46, 0xcf
            ]
        );
        let before = image.clone();
        assert!(!ensure_voyager_suffix(&mut image).unwrap());
        assert_eq!(image, before);
        image[0] ^= 1;
        assert!(ensure_voyager_suffix(&mut image).is_err());
    }

    #[test]
    fn rejects_empty_and_wrong_target_firmware() {
        assert!(ensure_voyager_suffix(&mut Vec::new()).is_err());
        let mut image = b"fixture".to_vec();
        ensure_voyager_suffix(&mut image).unwrap();
        image[9] ^= 1;
        let length = image.len();
        let crc = dfu_crc(&image[..length - 4]);
        image[length - 4..].copy_from_slice(&crc);
        assert!(ensure_voyager_suffix(&mut image).is_err());
    }

    #[test]
    fn manifest_names_only_the_required_voyager_sources() {
        assert_eq!(MANIFEST.lines().count(), 7);
        assert!(MANIFEST.contains("lib/lufa 549b973"));
        assert!(!MANIFEST.contains("googletest"));
        assert!(!MANIFEST.contains("pico-sdk"));
    }

    #[test]
    fn pinned_archive_digests_are_sha256() {
        assert_eq!(ARCHIVES.len(), 6);
        assert!(ARCHIVES.iter().all(|archive| archive.sha256.len() == 64));
    }
}
