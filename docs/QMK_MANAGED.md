# Managed Voyager build environment

The managed source setup supports Apple Silicon macOS, x86_64 Linux and x86_64 Windows. macOS has been tested end to end; Linux and Windows installation and compilation smoke tests pass on GitHub Actions runners. Hardware flashing on Linux and Windows remains unverified. Existing QMK installations remain supported.

## Windows

Install [QMK MSYS](https://msys.qmk.fm/) using its official graphical installer. Then open Keyjitsu, select **Recheck**, and click **Set up build environment**. Keyjitsu detects the installed QMK MSYS tools, downloads only the Voyager source snapshot, and invokes the compiler through the installed MSYS shell. No manual QMK setup or PATH changes are needed. The official installer is a separate, user-controlled operation and is not launched or elevated by Keyjitsu.

The default QMK MSYS installation path and common Program Files locations are detected automatically; for a custom installation path, set QMK_MSYS_ROOT to the QMK MSYS directory before launching Keyjitsu. The source path must not contain spaces or Make-special characters.

## macOS and Linux

Choose **Set up Keyjitsu** on first launch, or select **Set up build environment** under Settings → Firmware build, or run `keyjitsu setup-qmk`. The app downloads only what is needed and reuses an existing working environment. `keyjitsu setup-qmk --managed` provisions private tools even if system tools are available. GNU make must be available (Apple Command Line Tools on macOS).

The ZSA firmware25 root and five dependencies (ChibiOS, ChibiOS-Contrib, LUFA, printf, and ZSA modules) are pinned by commit and SHA-256. The six archives total 71,390,983 bytes, and the extracted source tree is approximately 450 MiB, versus 1.9 GiB for the tested full Git checkout. Other QMK submodules and Git history are not needed for this Voyager target.

When missing, the ARM GNU compiler (13.3.Rel1) and uv (0.11.16) are downloaded from official distribution endpoints and checked against pinned SHA-256 values. The private Python 3.12 environment uses a hash-locked QMK dependency list. A fresh setup therefore downloads additional tools: the ARM archive is approximately 129 MB on macOS or 147 MB on Linux, plus Python and dependencies.

The app owns ~/.keyjitsu-qmk/v1 (under the user profile on Windows). It does not change PATH globally, install system packages, require sudo or overwrite ~/qmk_firmware. Downloads are staged before activation; ZIP entries are checked for unsafe paths, symlinks and size limits. An exclusive file lock on Unix or an exclusive Windows file handle prevents concurrent managed installation and compilation.

## Retry and repair

Cancel setup to stop the current operation. Incomplete downloads are discarded; completed, usable components can be reused by the next attempt. An interrupted or failed verification never creates a new verified marker. Network downloads have connection and socket timeouts as well as an archive transfer budget. The readiness check detects missing critical Voyager source files; it is not a full integrity scan.

If a managed installation needs a fresh copy, expand **Build environment details** in Settings and choose **Repair managed environment**, or run `keyjitsu setup-qmk --repair`. This reinstalls the pinned managed source archives and, on Unix, the private compiler, uv, Python and QMK environment. On Windows it reuses the separately installed QMK MSYS. Previous components are retained in `previous-*` directories inside the managed root; repair needs additional free disk space. It does not replace a user-managed QMK checkout, alter user settings or flash the keyboard. A canceled repair can be retried.

Setup builds the default Voyager firmware to verify the environment. It never flashes the keyboard. Local layout builds reuse the verified environment; managed archives use QMK's SKIP_GIT=yes option. Keyjitsu writes and validates the standard Voyager DFU suffix itself; managed compilation does not need a separate dfu-util installation.

A clean-home end-to-end installation was tested on macOS arm64, followed by a second setup (no downloads) and an actual Keyjitsu build-local using generated Oryx source. The complete private environment occupied about 1.5 GiB, including the compiler, Python and caches. This is compilation verification, not hardware flash validation.

## First-run checks

New data directories show the welcome page. Firmware setup is the primary action because it is required to apply permanent layout changes. Users may choose **Continue with limited functionality** for layout previews, heatmaps and live RGB. Both choices are saved; existing configurations without the first-run field do not show onboarding after an update. Firmware tools are not downloaded and the keyboard is never flashed as part of first launch. Setup requires an explicit action.

The ignored egui integration tests in src/gui/first_run_tests.rs exercise the real rendered text and input handling. Run each test in its own empty disposable home directory, with a marker named .qa-disposable and KEYJITSU_QA_HOME set to that directory. The installation test cancels an actual first-run download, checks cleanup, retries installation, and verifies reuse on a fresh process. It requires QMK and ARM GCC to be absent from the system tool search paths, and downloads the pinned toolchain. Optionally select a physical Voyager with KEYJITSU_QA_SERIAL; otherwise tests avoid acquiring a connected device. The skip test checks the minimum window size, persistence across restart, and access to the setup action from Settings. These tests do not flash firmware.
