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
use std::time::Duration;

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
pub fn verify_source(path: &Path) -> bool {
    fs::read_to_string(path.join(".keyjitsu-managed-qmk")).is_ok_and(|s| s == MANIFEST)
        && crate::localbuild::is_qmk_tree(path)
        && [
            "lib/chibios/os/hal",
            "lib/chibios-contrib/os",
            "lib/lufa/LUFA",
            "lib/printf/src",
            "modules/zsa/oryx",
        ]
        .iter()
        .all(|rel| path.join(rel).is_dir())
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
pub fn spawn_setup(cancel: Arc<AtomicBool>, ctx: egui::Context) -> Receiver<SetupMsg> {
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
        match install_with_progress(false, &cancel, &log, &stage) {
            Ok(path) => {
                let _ = tx.send(SetupMsg::Ready(path));
            }
            Err(error) => {
                let _ = tx.send(SetupMsg::Failed(format!("{error:#}")));
            }
        }
        ctx.request_repaint();
    });
    rx
}

pub fn install(force: bool, cancel: &AtomicBool, log: &dyn Fn(String)) -> Result<PathBuf> {
    install_with_progress(force, cancel, log, &|_| {})
}

fn install_with_progress(
    force: bool,
    cancel: &AtomicBool,
    log: &dyn Fn(String),
    stage: &dyn Fn(SetupStage),
) -> Result<PathBuf> {
    stage(SetupStage::Preparing);
    if !supported() {
        bail!("Managed setup supports Apple Silicon macOS, x86_64 Linux and Windows x86_64 with QMK MSYS.");
    }
    let env = crate::localbuild::detect_env();
    if !force && env.is_ready() {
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
    let _ = fs::remove_file(root.join("verified"));
    stage(SetupStage::Sources);
    if !verify_source(&firmware) {
        let stage = tempfile::Builder::new()
            .prefix("sources-")
            .tempdir_in(&root)?;
        let dest = stage.path().join("firmware");
        fs::create_dir(&dest)?;
        install_into(&dest, cancel, log)?;
        activate(&dest, &firmware)?;
    }
    check_cancel(cancel)?;
    if !cfg!(target_os = "windows")
        && (force || crate::localbuild::system_tool_path("arm-none-eabi-gcc").is_none())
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
            "arm",
            "bin/arm-none-eabi-gcc",
            &url,
            hash,
            cancel,
            log,
        )?;
    }
    if !cfg!(target_os = "windows")
        && (force || crate::localbuild::system_tool_path("qmk").is_none())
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
        unpack_tool(&root, "uv", "uv", &url, hash, cancel, log)?;
        let qmk = root.join("venv/bin/qmk");
        if !qmk.is_file()
            || !Command::new(&qmk)
                .arg("--version")
                .output()
                .is_ok_and(|o| o.status.success())
        {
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
    fs::write(root.join("verified"), MANIFEST)?;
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
fn activate(from: &Path, to: &Path) -> Result<()> {
    if to.exists() || fs::symlink_metadata(to).is_ok() {
        let backup = tempfile::Builder::new()
            .prefix("previous-")
            .tempdir_in(to.parent().context("no parent")?)?
            .keep();
        let old = backup.join("saved");
        fs::rename(to, &old)?;
        if let Err(e) = fs::rename(from, to) {
            let _ = fs::rename(&old, to);
            return Err(e.into());
        }
    } else {
        fs::rename(from, to)?;
    }
    Ok(())
}
fn unpack_tool(
    root: &Path,
    name: &str,
    executable: &str,
    url: &str,
    hash: &str,
    cancel: &AtomicBool,
    log: &dyn Fn(String),
) -> Result<()> {
    let dest = root.join(name);
    let exe = dest.join(executable);
    if exe.is_file()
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
    let response = ureq::get(url).timeout(Duration::from_secs(300)).call()?;
    let mut reader = response.into_reader();
    let mut file = File::create(&archive)?;
    let mut digest = Sha256::new();
    let mut total = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        check_cancel(cancel)?;
        let n = reader.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > 200 * 1024 * 1024 {
            bail!("tool archive exceeds size limit");
        }
        digest.update(&buffer[..n]);
        file.write_all(&buffer[..n])?;
    }
    if format!("{:x}", digest.finalize()) != hash {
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

fn download(url: &str, cancel: &AtomicBool) -> Result<Vec<u8>> {
    let response = ureq::get(url)
        .timeout(Duration::from_secs(90))
        .call()
        .with_context(|| format!("downloading {url}"))?;
    let mut reader = response.into_reader();
    let mut out = Vec::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        check_cancel(cancel)?;
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        out.extend_from_slice(&buffer[..count]);
        if out.len() as u64 > MAX_ARCHIVE_BYTES {
            bail!("archive exceeds download limit");
        }
    }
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
