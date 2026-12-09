# Managed Voyager build environment

Automatic setup supports Apple Silicon macOS and x86_64 Linux (Linux needs end-to-end testing). Existing QMK installations are still accepted on all platforms; Windows automatic provisioning is not implemented.

Select **Set up build environment** under Settings → Firmware build, or run `keyjitsu setup-qmk`. The app downloads only what is needed and reuses an existing working environment. `keyjitsu setup-qmk --managed` provisions private tools even if system tools are available. GNU make must be available (Apple Command Line Tools on macOS).

The ZSA firmware25 root and five dependencies (ChibiOS, ChibiOS-Contrib, LUFA, printf, and ZSA modules) are pinned by commit and SHA-256. The six archives total 71,390,983 bytes, and the extracted source tree is approximately 450 MiB, versus 1.9 GiB for the tested full Git checkout. Other QMK submodules and Git history are not needed for this Voyager target.

When missing, the ARM GNU compiler (13.3.Rel1) and uv (0.11.16) are downloaded from official distribution endpoints and checked against pinned SHA-256 values. The private Python 3.12 environment uses a hash-locked QMK dependency list. A fresh setup therefore downloads additional tools: the ARM archive is approximately 129 MB on macOS or 147 MB on Linux, plus Python and dependencies.

The app owns ~/.keyjitsu-qmk/v1. It does not change PATH globally, install system packages, require sudo or overwrite ~/qmk_firmware. Downloads are staged before activation; ZIP entries are checked for unsafe paths, symlinks and size limits. An exclusive file lock prevents concurrent managed installation and compilation.

Setup builds the default Voyager firmware to verify the environment. It never flashes the keyboard. Local layout builds reuse the verified environment; managed archives use QMK's SKIP_GIT=yes option.

A clean-home end-to-end installation was tested on macOS arm64, followed by a second setup (no downloads) and an actual Keyjitsu build-local using generated Oryx source. The complete private environment occupied about 1.5 GiB, including the compiler, Python and caches. This is compilation verification, not hardware flash validation.
