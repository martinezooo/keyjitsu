//! Reuse the official Windows QMK MSYS distribution without running qmk setup,
//! sourcing user shell profiles, changing global PATH or installing drivers.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

// QMK MSYS 1.12 places the QMK toolchain and CLI in these directories.
// Keep the script constant; firmware and keymap paths are environment values,
// never interpolated into shell code.
const SHELL_ENV: &str = r#"
export PATH=/opt/qmk/bin:/opt/uv/tools/bin:/mingw64/bin:/ucrt64/bin:/usr/bin:/bin
export QMK_DISTRIB_DIR=/opt/qmk MAKE=make PYTHONUTF8=1 SHELL=/usr/bin/bash
unset PYTHONPATH PYTHONHOME QMK_USERSPACE QMK_PATH_PREFIX
"#;

fn shell(bash: &Path) -> Command {
    let mut cmd = Command::new(bash);
    cmd.args(["--noprofile", "--norc", "-c"])
        .env("MSYSTEM", "MINGW64")
        .env("MSYS2_PATH_TYPE", "strict")
        .env("CHERE_INVOKING", "1")
        .env_remove("BASH_ENV")
        .env_remove("ENV");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    cmd
}

fn candidates() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(root) = std::env::var_os("QMK_MSYS_ROOT") {
        roots.push(PathBuf::from(root));
    }
    if let Some(drive) = std::env::var_os("SystemDrive") {
        let mut drive = drive;
        drive.push("\\");
        roots.push(PathBuf::from(drive).join("QMK_MSYS"));
    }
    for key in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
        if let Some(dir) = std::env::var_os(key) {
            roots.push(PathBuf::from(dir).join("QMK_MSYS"));
        }
    }
    roots
}

pub fn probe() -> Option<PathBuf> {
    if !cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        return None;
    }
    for root in candidates() {
        let bash = root.join("usr/bin/bash.exe");
        if !root.is_absolute() || !root.join("etc/qmk-release").is_file() || !bash.is_file() {
            continue;
        }
        let script =
            format!("{SHELL_ENV}\nqmk --version && arm-none-eabi-gcc --version && make --version");
        let ok = shell(&bash)
            .arg(script)
            .current_dir(&root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if ok {
            return Some(bash);
        }
    }
    None
}

pub fn compile_command(
    bash: &Path,
    firmware: &Path,
    keymap: &str,
    managed: bool,
) -> Result<Command> {
    anyhow::ensure!(
        matches!(keymap, "default" | "keyjitsu"),
        "unsupported build target"
    );
    let firmware = firmware
        .canonicalize()
        .context("locating firmware source")?;
    let script = format!(
        r#"{SHELL_ENV}
set -e
cd -- "$(cygpath -u "$KEYJITSU_FIRMWARE")"
export QMK_HOME="$(cygpath -w "$PWD")"
if [ "$KEYJITSU_MANAGED" = 1 ]; then
    exec qmk compile -kb zsa/voyager -km "$KEYJITSU_KEYMAP" -e SKIP_GIT=yes -e DFU_SUFFIX_ARGS=
else
    exec qmk compile -kb zsa/voyager -km "$KEYJITSU_KEYMAP"
fi
"#
    );
    let mut cmd = shell(bash);
    // canonicalize on Windows yields a verbatim path; cygpath handles normal
    // drive paths more consistently, so use the original absolute path when
    // possible (the caller only supplies an existing firmware directory).
    let path = firmware.to_string_lossy();
    let path = path.strip_prefix(r"\\?\").unwrap_or(&path);
    cmd.arg(script)
        .env("KEYJITSU_FIRMWARE", path)
        .env("KEYJITSU_KEYMAP", keymap)
        .env("KEYJITSU_MANAGED", if managed { "1" } else { "0" })
        .env_remove("QMK_HOME")
        .current_dir(&firmware);
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keymap_values_are_not_shell_code() {
        assert!(compile_command(Path::new("bash"), Path::new("."), "bad; echo bad", true).is_err());
    }
}
