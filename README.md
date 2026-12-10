# Keyjitsu

[![CI](https://github.com/martinezooo/keyjitsu/actions/workflows/ci.yml/badge.svg?branch=master)](https://github.com/martinezooo/keyjitsu/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

**Local keyboard management for the [ZSA Voyager](https://www.zsa.io/voyager).** Edit layouts, customize RGB effects, track key usage and build firmware on your own computer. No account or telemetry.

**[Download Keyjitsu](https://github.com/martinezooo/keyjitsu/releases/latest)** · [Installation](#installation) · [What's new](https://github.com/martinezooo/keyjitsu/blob/master/CHANGELOG.md) · [Discussions](https://github.com/martinezooo/keyjitsu/discussions)

Keyjitsu guides you through the firmware setup, so you can remap keys and add layers without learning QMK commands.

![Keyjitsu layout editor](docs/app.png)

## Features

- **Layout editor:** view layers and live key activity, edit tap, hold, double tap and tap+hold actions, and add custom layers.
- **RGB and FX Studio:** customize per-key lighting, key-press effects and animations.
- **Heatmaps:** see key usage by layer, view rankings and export statistics to CSV.
- **Minimap:** a transparent, click-through layer reference that appears on layer changes or a configured key chord.
- **Firmware:** build and flash your layout directly from Keyjitsu.
- **Profiles and backups:** save configurations and transfer layouts, firmware-state records and statistics between computers.

On macOS, Keyjitsu also supports application-based layer switching (Autolayer), Keyboard Guard, a multi-monitor minimap, launch at login and verified in-app updates. FX Studio and performance monitoring are experimental.

## Installation

Download the package for your system from [the latest release](https://github.com/martinezooo/keyjitsu/releases/latest).

| Platform | Package | Status |
| --- | --- | --- |
| macOS (Apple Silicon) | DMG | Signed, notarized and hardware-tested |
| Linux (x86_64) | TAR.GZ | Experimental |
| Windows (x86_64) | ZIP | Experimental |

### macOS

Open the DMG and drag Keyjitsu into Applications. Existing users can check for updates in Settings. If you're still using beta.4 or earlier, install the current signed DMG manually once.

### Linux (experimental)

Extract the TAR.GZ and run `./keyjitsu` from the extracted directory. USB access may require appropriate udev rules.

### Windows (experimental)

Extract the ZIP and run `keyjitsu.exe`. This is a portable, unsigned Windows build.

Connect your Voyager and quit ZSA Keymapp before starting Keyjitsu. Only one application can use the keyboard's raw HID interface at a time.

Installation and firmware compilation are tested on Linux and Windows, but physical USB and flashing behavior still need hardware testing. Other keyboards and architectures are not officially supported.

## Firmware and Oryx

**Want to remap keys or add layers?** Choose **Set up Keyjitsu** when you first open the app. Keyjitsu prepares the tools needed to build your firmware and reuses an existing working setup when possible.

- On macOS and Linux, no manual QMK installation is required. GNU make is needed (Apple Command Line Tools on macOS). A fresh setup downloads about 250–300 MB and uses about 1.5 GB of disk space.
- On Windows, install [QMK MSYS](https://msys.qmk.fm/) first, then follow the setup in Keyjitsu.

You can skip setup if you only want layout previews, live RGB or heatmaps. Set it up later under **Settings → Firmware build**.

Setup does not flash your keyboard. When you're ready to apply layout changes, use **Build & flash** and press the Voyager reset button when prompted.

Keyjitsu starts from your [Oryx](https://configure.zsa.io) layout and keeps its changes locally. It does not update Oryx. Flashing a new layout from Oryx replaces Keyjitsu-only changes, so export a backup before switching between the two editors.

[More about firmware setup, repair and recovery](https://github.com/martinezooo/keyjitsu/blob/master/docs/USER_GUIDE.md#firmware-setup)

## Screenshots

### Heatmap

![Key usage heatmap and rankings](docs/heatmap.png)

### FX Studio

![RGB effect editor](docs/fx-studio.png)

See [key-press effects](docs/media/key-press-rgb.gif) and [RGB animations](docs/media/rgb-animation.gif) running on a physical Voyager.

### Minimap

![Transparent layer minimap on macOS](docs/peek.png)

## Privacy and storage

Your saved settings, layout edits, heatmaps and diagnostic logs stay on your computer. Keyjitsu uses the internet to fetch Oryx layouts and source files, download firmware tools and check for updates. No account or telemetry.

Use Settings to export a portable backup, restore matching firmware state or open local diagnostic logs. Diagnostic logs do not record key presses or typed text.

## CLI

Keyjitsu also has a command-line interface for device status, layouts, lighting, statistics, local builds and flashing. Run `keyjitsu --help` or see the [CLI reference](https://github.com/martinezooo/keyjitsu/blob/master/docs/USER_GUIDE.md#cli).

## Documentation and support

- [User guide](https://github.com/martinezooo/keyjitsu/blob/master/docs/USER_GUIDE.md): setup, updates, troubleshooting, backups and uninstalling.
- [Managed QMK environment](https://github.com/martinezooo/keyjitsu/blob/master/docs/QMK_MANAGED.md): technical details and manual setup.
- [Build from source and contribute](https://github.com/martinezooo/keyjitsu/blob/master/CONTRIBUTING.md)
- [Issues](https://github.com/martinezooo/keyjitsu/issues) for bugs and feature requests; [Discussions](https://github.com/martinezooo/keyjitsu/discussions) for questions and layout ideas.
- [Security policy](https://github.com/martinezooo/keyjitsu/blob/master/SECURITY.md) for private vulnerability reports.

Keyjitsu is free to use. If you find it useful, you can support the project on [GitHub Sponsors](https://github.com/sponsors/martinezooo) or [Ko-fi](https://ko-fi.com/martinezooo).

## License and acknowledgements

Keyjitsu is an independent project, not affiliated with or endorsed by ZSA. It uses ZSA's public [Oryx raw-HID protocol](https://github.com/zsa/qmk_modules), [zapp](https://github.com/zsa/zapp) and [QMK](https://qmk.fm/).

Keyjitsu's own code is licensed under the [MIT License](LICENSE). The linked zapp-core library is MIT + Commons Clause; its redistribution and commercial-use terms apply separately. The bundled Noto Sans Symbols 2 font uses the SIL Open Font License 1.1.
